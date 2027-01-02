//! Read-your-writes rows and kernel-checked staging.

use std::collections::BTreeMap;

use commonfabric_core_ir::{
    identity::{Cause, Id, mint_in_event},
    plan::*,
};
use commonfabric_core_kernel::{
    Access, FactoredLabel, IntegrityAtom, IntegrityPattern, Label, TimedLabel,
    integrity_satisfies_floor, links,
};

use super::{Datum, Frame, Machine, RunFault, Slot, Staged, Step, Value};
use crate::plan_exec::{Change, Destination, Read, Reference, Row, RowKey, World};

impl Machine<'_, '_, '_> {
    pub(super) fn reference(value: &Datum) -> Step<&Reference> {
        match &*value.value {
            Value::Reference(reference) => Ok(reference),
            _ => Err(RunFault::InvalidValue.into()),
        }
    }

    pub(super) fn row_key(value: &Datum) -> Step<&RowKey> {
        match Self::reference(value)? {
            Reference::Row(row) => Ok(row),
            _ => Err(RunFault::InvalidValue.into()),
        }
    }

    pub(super) fn handle(value: &Datum) -> Step<Id> {
        match Self::reference(value)? {
            Reference::Handle(id) => Ok(*id),
            _ => Err(RunFault::InvalidValue.into()),
        }
    }

    pub(super) fn row(&self, key: &RowKey) -> Option<&Row> {
        match self.rows.get(key) {
            Some(row) => row.as_ref(),
            None => self.environment.world.rows.get(key),
        }
    }

    pub(super) fn use_read_label(&mut self, label: &TimedLabel) -> Step<()> {
        self.operand(label)?;
        self.branch_on()?;
        if !self
            .labels
            .can_access_id(self.environment.clearance, label)?
        {
            return Err(RunFault::ReadRefused.into());
        }
        Ok(())
    }

    /// Resolves the existence label shared by present and absent observations.
    pub(super) fn relation_existence(&mut self, relation: RelationId) -> Step<TimedLabel> {
        let world = self.environment.world;
        let declared = world
            .existence
            .get(&relation)
            .ok_or(RunFault::PolicyUnavailable)?;
        // RULING-PENDING(LABEL-80)
        let ceiling = world.existence_ceilings.get(&relation).or_else(|| {
            world
                .destinations
                .get(&Destination::Membership(relation))
                .map(|policy| &policy.ceiling)
        });
        Ok(match ceiling {
            Some(ceiling) => self.labels.join_ids(declared, ceiling)?,
            None => declared.clone(),
        })
    }

    pub(super) fn existence(&mut self, key: &RowKey, link: &Datum) -> Step<Option<Row>> {
        let declared = self.declared_existence(key)?;
        let label = self.labels.join_ids(&declared, &link.label)?;
        self.use_read_label(&label)?;
        if !self.observe_row(key, &label)? {
            return Ok(None);
        }
        Ok(self.row(key).cloned())
    }

    /// Adds the label of the row, or of its removal, to the `label` of the read.
    /// A row that this reader may not know of reads as one that is gone, so the
    /// answer is false.
    fn observe_row(&mut self, key: &RowKey, label: &TimedLabel) -> Step<bool> {
        let Some(actual) = self.last_existence(key) else {
            return Ok(true);
        };
        let clearance = self.environment.clearance;
        if !self.labels.can_access_id(clearance, &actual)? {
            return Ok(false);
        }
        let label = self.labels.join_ids(label, &actual)?;
        self.use_read_label(&label)?;
        Ok(true)
    }

    /// The label of the row, or of its removal.
    fn last_existence(&self, key: &RowKey) -> Option<TimedLabel> {
        let removals = self.changes.iter().rev();
        let mut removals = removals.filter_map(|entry| match &entry.change {
            Change::Remove(row) if row == key => Some(&entry.label),
            _ => None,
        });
        let row = self.row(key).map(|row| &row.existence);
        let actual = row.or_else(|| removals.next());
        let actual = actual.or_else(|| self.environment.world.tombstones.get(key));
        actual.cloned()
    }

    /// The declared label for a read of one row. Where the store says whose the row
    /// is, a clause that names the acting person does not apply.
    fn declared_existence(&mut self, key: &RowKey) -> Step<TimedLabel> {
        let world = self.environment.world;
        let common = world.common_labels.get(&(key.relation, None));
        if let Some((common, actual)) = common.zip(self.last_existence(key))
            && self
                .labels
                .can_access_id(self.environment.clearance, &actual)?
            && self.names_readers(&actual)?
        {
            return Ok(common.clone());
        }
        self.relation_existence(key.relation)
    }

    /// Whether a stored label says who may read.
    fn names_readers(&mut self, label: &TimedLabel) -> Step<bool> {
        let public = self.labels.public();
        Ok(!self.labels.can_write_ids(label, &public)?)
    }

    /// Whether an earlier event or this one removed the row that a read did not
    /// find, or this reader may not know of it.
    pub(super) fn removed(&self, key: &RowKey) -> bool {
        self.row(key).is_some()
            || self.environment.world.tombstones.contains_key(key)
            || self
                .changes
                .iter()
                .any(|entry| matches!(&entry.change, Change::Remove(row) if row == key))
    }

    pub(super) fn exists(&mut self, link: &Datum) -> Step<bool> {
        let key = Self::row_key(link)?;
        let declared = self.declared_existence(key)?;
        let label = self.labels.join_ids(&declared, &link.label)?;
        // RULING-PENDING(LABEL-80)
        // A membership floor checks evidence at admission. The snapshot has
        // no common witness guaranteed for every present and absent answer.
        let label = self.labels.join_ids(&label, &self.labels.public())?;
        self.use_read_label(&label)?;
        Ok(self.observe_row(key, &label)? && self.row(key).is_some())
    }

    pub(super) fn read_field(&mut self, key: &RowKey, field: FieldId, link: &Datum) -> Step<Datum> {
        let world = self.environment.world;
        let mut declared = world
            .field_labels
            .get(&(key.relation, field))
            .ok_or(RunFault::PolicyUnavailable)?;
        let row = self.existence(key, link)?.ok_or(RunFault::MissingRow)?;
        if let Some(common) = world.common_labels.get(&(key.relation, Some(field)))
            && (self.names_readers(&row.existence)?
                || match row.fields.get(&field) {
                    Some(value) => self.names_readers(&value.label)?,
                    None => false,
                })
        {
            declared = common;
        }
        let definition = self
            .plan
            .relations
            .get(&key.relation)
            .and_then(|relation| relation.fields.get(&field))
            .ok_or(RunFault::InvalidPlan)?;
        let mut value = row
            .fields
            .get(&field)
            .cloned()
            .unwrap_or_else(|| Datum::new(Value::Undefined, declared.clone()));
        // The value's own label includes what its field declares. Neither led
        // to the value, so its evidence may release both (§5.3.5).
        let led_by = self.operation_label()?;
        self.use_read_label(declared)?;
        self.use_read_label(&value.label)?;
        self.check_field_integrity(&definition.ty, &value.label)?;
        self.remember_representation(&value)?;
        let own = self.labels.declare(&value.label, declared)?;
        value.label = self.labels.observe(&own, &led_by)?;
        Ok(value)
    }

    /// Checks the event before any user code can ignore or project away a requirement.
    pub(super) fn check_event(
        &mut self,
        id: HandlerId,
        handler: &HandlerDef,
        mut event: Option<&mut Datum>,
    ) -> Step<()> {
        if let Some(floors) = self.plan.interface.event_floors.get(&id) {
            let event = event.as_deref_mut().ok_or(RunFault::InvalidValue)?;
            let Value::Record(fields) = std::rc::Rc::make_mut(&mut event.value) else {
                return Err(RunFault::InvalidValue.into());
            };
            for (field, policy) in floors {
                let floor = self
                    .environment
                    .world
                    .policies
                    .get(policy)
                    .ok_or(RunFault::PolicyUnavailable)?;
                let value = fields.get_mut(&field.0).ok_or(RunFault::InvalidValue)?;
                value.label = self.labels.declare(&value.label, floor)?;
                self.use_read_label(floor)?;
            }
        }
        let event = event.as_deref();
        let requirement = handler
            .exported_verb
            .map(|id| {
                self.plan
                    .interface
                    .verbs
                    .get(&id)
                    .ok_or(RunFault::InvalidPlan)
            })
            .transpose()?
            .and_then(|verb| verb.caller_requirements);
        if let Some(id) = requirement {
            self.check_integrity(Some(id), &event.ok_or(RunFault::InvalidValue)?.label)?;
        }
        let Some(TypeDef::Row { fields }) =
            self.plan.types.get(handler.argument_row_type.0 as usize)
        else {
            return Ok(());
        };
        let Some(Value::Record(values)) = event.map(|v| &*v.value) else {
            return Err(RunFault::InvalidValue.into());
        };
        for (id, field) in fields {
            self.check_event_field(field, values.get(&id.0))?;
        }
        Ok(())
    }

    /// Marks the state inputs that require integrity. The instruction that uses
    /// one tests it, however the value got there (LABEL-93). A wish with no
    /// binding was checked when it resolved.
    pub(super) fn mark_state(&self, handler: &HandlerDef, slots: &mut [Slot]) -> Step<()> {
        let (plan, world) = (self.plan, self.environment.world);
        for (input, slot) in handler.state.values().zip(slots) {
            let def = plan.inputs.get(input).ok_or(RunFault::InvalidPlan)?;
            if def.wish.is_none() || world.inputs.contains_key(input) {
                slot.requires = def.requires_integrity;
            }
        }
        Ok(())
    }

    /// Tests a state input before an instruction uses it. An absent value meets
    /// every requirement here, while a view refuses one whose label lacks the
    /// integrity.
    pub(super) fn check_use(&mut self, requirement: Option<PolicyId>, value: &Datum) -> Step<()> {
        // RULING-PENDING(LABEL-93) Absence is an observation too.
        self.branch_on()?;
        if matches!(*value.value, Value::Undefined) {
            return Ok(());
        }
        self.check_integrity(requirement, &value.label)?;
        self.remember_representation(value)
    }

    fn check_event_field(&mut self, field: &FieldType, value: Option<&Datum>) -> Step<()> {
        let Some(value) = value else {
            return if field.optional {
                Ok(())
            } else {
                Err(RunFault::InvalidValue.into())
            };
        };
        if field.optional && matches!(*value.value, Value::Undefined) {
            return Ok(());
        }
        self.check_field_integrity(field, &value.label)?;
        if field.requires_integrity.is_some() {
            self.remember_representation(value)?;
        }
        if let Some(TypeDef::Record { fields }) = self.plan.types.get(field.ty.0 as usize) {
            let inner = match &*value.value {
                Value::Some(child) => &*child.value,
                value => value,
            };
            let Value::Record(values) = inner else {
                return Err(RunFault::InvalidValue.into());
            };
            self.charge(1)?;
            for (id, field) in fields {
                self.check_event_field(field, values.get(id))?;
            }
        }
        Ok(())
    }

    /// Retains evidence only for the exact reference witnessed in this run.
    fn remember_representation(&mut self, value: &Datum) -> Step<()> {
        let inner = match &*value.value {
            Value::Some(child) => &*child.value,
            value => value,
        };
        if let Value::Reference(Reference::Row(key)) = inner {
            for atom in self.labels.resolve(&value.label)?.integrity() {
                if let IntegrityAtom::RepresentsPrincipal { subject } = atom {
                    let prior = self.represented_rows.insert(key.clone(), subject.clone());
                    if prior.is_some_and(|other| other != *subject) {
                        return Err(RunFault::ReadRefused.into());
                    }
                }
            }
        }
        Ok(())
    }

    /// Applies the field's integrity requirement to its stored evidence.
    pub(super) fn check_field_integrity(
        &mut self,
        field: &FieldType,
        label: &TimedLabel,
    ) -> Step<()> {
        self.check_integrity(field.requires_integrity, label)
    }

    /// Withholds a required-integrity argument or field at the read boundary.
    pub(super) fn check_integrity(
        &mut self,
        requirement: Option<PolicyId>,
        label: &TimedLabel,
    ) -> Step<()> {
        if let Some(requirement) = requirement {
            self.operand(label)?;
            self.branch_on()?;
            if !self.meets_requirement(requirement, label)? {
                return Err(RunFault::ReadRefused.into());
            }
        }
        Ok(())
    }

    fn principal(&mut self) -> Step<Text> {
        let value = self
            .environment
            .world
            .context
            .get(&ContextValue::Principal)
            .ok_or(RunFault::PolicyUnavailable)?;
        self.use_read_label(&value.label)?;
        match &*value.value {
            Value::Principal(principal) => Ok(principal.clone()),
            _ => Err(RunFault::InvalidValue.into()),
        }
    }

    fn subject(&mut self, atom: &PolicyAtom) -> Step<String> {
        let text = match atom.parameters.as_slice() {
            [AtomParameter::Principal { value }] => value.clone(),
            [
                AtomParameter::Context {
                    value: ContextValue::Principal,
                },
            ] => self.principal()?,
            _ => return Err(RunFault::InvalidPlan.into()),
        };
        String::from_utf16(&text.to_utf16()).map_err(|_| RunFault::InvalidValue.into())
    }

    /// Checks subject-bearing claims against the stored value before any computation.
    pub(super) fn meets_requirement(&mut self, id: PolicyId, label: &TimedLabel) -> Step<bool> {
        if let Some(policy) = self.plan.policies.get(&id)
            && let Some(value) = self.matches_claim(&policy.integrity, label)?
        {
            return Ok(value);
        }
        let floor = self
            .environment
            .world
            .integrity
            .get(&id)
            .ok_or(RunFault::PolicyUnavailable)?;
        Ok(self.labels.satisfies_integrity_id(floor, label)?)
    }

    fn matches_claim(&mut self, expr: &IntegrityExpr, label: &TimedLabel) -> Step<Option<bool>> {
        self.charge(1)?;
        match expr {
            IntegrityExpr::Atom { atom } => {
                let pattern = match atom.kind {
                    atom_kind::AUTHORED_BY => IntegrityPattern::AuthoredBy {
                        sender: Some(self.subject(atom)?),
                        message_id: None,
                    },
                    atom_kind::REPRESENTS_PRINCIPAL => IntegrityPattern::RepresentsPrincipal {
                        subject: self.subject(atom)?,
                    },
                    atom_kind::AUTHORED_FOR => IntegrityPattern::AuthoredFor {
                        principal: self.subject(atom)?,
                    },
                    _ => return Ok(None),
                };
                Ok(Some(integrity_satisfies_floor(
                    self.labels.resolve(label)?.integrity(),
                    &[pattern],
                    &Default::default(),
                )))
            }
            IntegrityExpr::All { terms } | IntegrityExpr::Any { terms } => {
                let all = matches!(expr, IntegrityExpr::All { .. });
                let mut unknown = false;
                for term in terms {
                    match self.matches_claim(term, label)? {
                        Some(value) if value != all => return Ok(Some(value)),
                        None => unknown = true,
                        _ => {}
                    }
                }
                Ok((!unknown).then_some(all))
            }
            IntegrityExpr::None => Ok(None),
        }
    }

    /// Resolves declared current-principal claims for this exact write.
    fn attest(
        &mut self,
        key: &RowKey,
        field: FieldId,
        value: &Datum,
        label: TimedLabel,
        creating: bool,
    ) -> Step<TimedLabel> {
        let column = self
            .plan
            .relations
            .get(&key.relation)
            .and_then(|r| r.fields.get(&field))
            .ok_or(RunFault::InvalidPlan)?;
        let policy = column
            .floor
            .map(|id| self.plan.policies.get(&id).ok_or(RunFault::InvalidPlan))
            .transpose()?;
        let mut written = value;
        while let Value::Some(inner) | Value::Union { payload: inner, .. } = &*written.value {
            written = inner;
        }
        let actor = self.environment.world.context.get(&ContextValue::Principal);
        let other = |atom: &IntegrityAtom| {
            atom.author().is_some_and(|name| {
            !matches!(actor.map(|a| &*a.value), Some(Value::Principal(p)) if *p == Text::from(name))
        })
        };
        let mut evidence = Vec::new();
        // SPEC-PENDING https://github.com/commonfabric/specs/pull/50
        for (atom, kind) in policy
            .and_then(|p| p.authorship.as_ref())
            .into_iter()
            .map(|a| match a.kind {
                atom_kind::AUTHORED_FOR => (a, atom_kind::AUTHORED_FOR),
                _ => (a, atom_kind::AUTHORED_BY),
            })
            .chain(
                policy
                    .and_then(|p| p.represented_principal.as_ref())
                    .into_iter()
                    .map(|a| (a, atom_kind::REPRESENTS_PRINCIPAL)),
            )
        {
            if atom.kind != kind
                || !matches!(
                    atom.parameters.as_slice(),
                    [AtomParameter::Context {
                        value: ContextValue::Principal
                    }]
                )
            {
                return Err(RunFault::InvalidPlan.into());
            }
            let subject = self.subject(atom)?;
            let handler = self
                .handler
                .and_then(|id| self.plan.handlers.get(&id))
                .ok_or(RunFault::PolicyUnavailable)?;
            let declared = if creating {
                handler.effects.creates.contains(&key.relation)
            } else {
                handler.effects.writes.contains(&FieldUse {
                    relation: key.relation,
                    field,
                }) || handler
                    .effects
                    .writes_through_parameters
                    .values()
                    .any(|fields| fields.contains(&field))
            };
            if !declared || !self.writer_allowed(&Destination::Field(key.relation, field))? {
                return Err(RunFault::PolicyUnavailable.into());
            }
            let claim = if kind != atom_kind::REPRESENTS_PRINCIPAL {
                match (self.environment.origin, self.environment.delegate) {
                    (EventOrigin::Session, _) => Some(IntegrityAtom::AuthoredBy {
                        sender: subject,
                        message_id: None,
                    }),
                    // §4.9.6: a delegate wrote the value for the principal.
                    (EventOrigin::Delegate, Some(delegate)) => Some(IntegrityAtom::AuthoredFor {
                        principal: subject,
                        delegate: delegate.into(),
                    }),
                    _ => None,
                }
            } else {
                // SPEC-PENDING https://github.com/commonfabric/specs/pull/75
                match &*written.value {
                    Value::Undefined if column.ty.optional => continue,
                    Value::Principal(p) if *p == Text::from(subject.as_str()) => {}
                    Value::Reference(Reference::Row(row))
                        if self.represented_rows.get(row) == Some(&subject) => {}
                    _ => return Err(RunFault::PolicyUnavailable.into()),
                }
                // A rule's firing composed the row, so nothing shows that the
                // principal it runs as put these fields together.
                (self.environment.origin != EventOrigin::Engine)
                    .then_some(IntegrityAtom::RepresentsPrincipal { subject })
            };
            if !self
                .labels
                .resolve(&written.label)?
                .integrity()
                .iter()
                .any(other)
            {
                evidence.extend(claim);
            }
        }
        let firing = self.environment.origin == EventOrigin::Engine;
        let text = matches!(*written.value, Value::Text(_));
        evidence.extend(
            self.labels
                .resolve(&written.label)?
                .integrity()
                .iter()
                .filter(|atom| {
                    firing && atom.is_of_one_value()
                        || other(atom)
                        || text && links::is_direct_event(atom)
                })
                .cloned(),
        );
        if evidence.is_empty() {
            return Ok(label);
        }
        let observed = self.labels.resolve(&label)?;
        evidence.extend_from_slice(observed.integrity());
        evidence.sort();
        evidence.dedup();
        let value = FactoredLabel::new(
            Label {
                confidentiality: observed.confidentiality().to_vec(),
                integrity: evidence,
            },
            observed.exchange_units().to_vec(),
        )?;
        Ok(self.labels.intern(value)?)
    }

    fn writer_allowed(&self, destination: &Destination) -> Step<bool> {
        let policy = match destination {
            Destination::Field(relation, field) => {
                self.plan
                    .relations
                    .get(relation)
                    .and_then(|r| r.fields.get(field))
                    .ok_or(RunFault::InvalidPlan)?
                    .write_ceiling
            }
            Destination::Membership(relation) => {
                self.plan
                    .relations
                    .get(relation)
                    .ok_or(RunFault::InvalidPlan)?
                    .policies
                    .authorized_writers
            }
            _ => None,
        };
        let Some(writers) = policy
            .map(|id| self.plan.policies.get(&id).ok_or(RunFault::InvalidPlan))
            .transpose()?
            .and_then(|p| p.authorized_writers.as_ref())
        else {
            return Ok(true);
        };
        Ok(writers.clauses.iter().all(|clause| {
            clause.alternatives.iter().any(|atom| {
                let [AtomParameter::Int { value }] = atom.parameters.as_slice() else {
                    return false;
                };
                atom.kind == atom_kind::HANDLER
                    && self.handler.is_some_and(|id| i64::from(id.0) == *value)
            })
        }))
    }

    /// Turns a withheld guard operand into the corresponding reason.
    pub(super) fn guarded_integrity(
        &mut self,
        requirement: Option<PolicyId>,
        value: Datum,
    ) -> Step<Datum> {
        match self.check_integrity(requirement, &value.label) {
            Ok(()) => Ok(value),
            Err(super::Failure::Run(RunFault::ReadRefused)) => Ok(Datum::new(
                Value::Reason(UnavailableReason::Refused),
                self.operation_label()?,
            )),
            Err(error) => Err(error),
        }
    }

    pub(super) fn read(&mut self, request: Read) -> Step<Datum> {
        self.branch_on()?;
        let reader = self.environment.reader.ok_or(RunFault::PolicyUnavailable)?;
        let read = match reader.read(
            request,
            self.environment.world,
            &self.changes,
            &mut self.fuel,
        ) {
            Ok(value) => value,
            Err(failed) => {
                self.operand(&failed.label)?;
                self.branch_on()?;
                return Err(failed.fault.into());
            }
        };
        self.operand(&read.work_label)?;
        self.branch_on()?;
        self.use_read_label(&read.value.label)?;
        let mut value = read.value;
        value.label = self.operation_label()?;
        Ok(value)
    }

    pub(super) fn stage(
        &mut self,
        frame: &Frame<'_>,
        destination: Destination,
        change: Change,
    ) -> Step<()> {
        if self
            .plan
            .functions
            .get(frame.function.0 as usize)
            .ok_or(RunFault::InvalidPlan)?
            .kind
            != FunctionKind::Handler
        {
            return Err(RunFault::InvalidPlan.into());
        }
        if let Change::MoveAfter(key, _) = &change {
            // A moved interval depends on the snapshot order, including its hidden contributors.
            let world = self.environment.world;
            for (_, (_, label)) in world
                .row_order
                .range(RowKey::start(key.relation)..)
                .take_while(|(row, _)| row.relation == key.relation)
            {
                self.use_read_label(label)?;
                self.charge(1)?;
            }
        }
        let site = InstructionSite {
            function: frame.function,
            block_path: frame.path.clone(),
            instruction: (frame.next - 1) as u32,
        };
        if let Change::Create(key, _)
        | Change::Set(key, ..)
        | Change::Remove(key)
        | Change::MoveAfter(key, ..) = &change
        {
            let relation = self
                .plan
                .relations
                .get(&key.relation)
                .ok_or(RunFault::InvalidPlan)?;
            if let RowKind::Statement { .. } = relation.kind {
                let owner = relation.owner_column.ok_or(RunFault::InvalidPlan)?;
                let row = match &change {
                    Change::Create(_, row) => row,
                    _ => self.row(key).ok_or(RunFault::MissingRow)?,
                };
                let issuer = row
                    .fields
                    .get(&owner)
                    .cloned()
                    .ok_or(RunFault::InvalidValue)?;
                self.use_read_label(&issuer.label)?;
                if matches!(&change, Change::Set(_, field, _) if *field == owner)
                    || *issuer.value != Value::Principal(self.principal()?)
                {
                    return Err(RunFault::WriteRefused(site).into());
                }
            }
        }
        let label = self.operation_label()?;
        self.changes.push(Staged {
            change,
            destination,
            label,
            site,
        });
        Ok(())
    }

    /// Checks the destination’s write requirements or the recipient of an effect.
    /// A declared `default` in a new row needs no writer (§8.15.4).
    fn admit(
        &mut self,
        destination: &Destination,
        label: &TimedLabel,
        default: bool,
        site: &InstructionSite,
    ) -> Step<()> {
        if let Destination::Effect(effect) = destination {
            let environment = self.environment;
            let recipient = environment.world.services.get(effect);
            let recipient = *recipient.ok_or(RunFault::PolicyUnavailable)?;
            let asking = environment.clearance;
            return match self.labels.may_send(asking, label, recipient)? {
                Access::Allowed => Ok(()),
                Access::Refused(_) => Err(RunFault::WriteRefused(site.clone()).into()),
            };
        }
        let policy = self
            .environment
            .world
            .destinations
            .get(destination)
            .ok_or(RunFault::PolicyUnavailable)?;
        let existence_ceiling = match destination {
            Destination::Membership(relation) => {
                self.environment.world.existence_ceilings.get(relation)
            }
            _ => None,
        };
        if let Destination::Field(relation, field) = destination
            && policy.integrity.is_none()
        {
            let relation = self
                .plan
                .relations
                .get(relation)
                .ok_or(RunFault::InvalidPlan)?;
            let field = relation.fields.get(field).ok_or(RunFault::InvalidPlan)?;
            if let Some(id) = field.write_requirement(&relation.policies)
                && self
                    .plan
                    .policies
                    .get(&id)
                    .ok_or(RunFault::InvalidPlan)?
                    .integrity
                    != IntegrityExpr::None
            {
                return Err(RunFault::PolicyUnavailable.into());
            }
        }
        let allowed = (default || self.writer_allowed(destination)?)
            && (match existence_ceiling {
                Some(ceiling) => self.labels.can_write_ids(label, ceiling)?,
                None => true,
            })
            && self.labels.can_write_ids(label, &policy.ceiling)?
            && match &policy.integrity {
                Some(floor) => self.labels.satisfies_integrity_id(floor, label)?,
                None => true,
            };
        if !allowed {
            return Err(RunFault::WriteRefused(site.clone()).into());
        }
        Ok(())
    }

    /// Checks the whole batch under the dependencies of atomic admission.
    pub(super) fn commit(&mut self) -> Step<()> {
        self.operands = None;
        let mut changes = std::mem::take(&mut self.changes);
        let world = self.environment.world;
        for entry in &changes {
            self.operand(&entry.label)?;
            if let Change::Create(_, row) = &entry.change {
                for value in row.fields.values() {
                    self.operand(&value.label)?;
                }
            }
        }
        let attempted = self.operation_label()?;
        let mut replaced = vec![];
        let mut known = BTreeMap::new();
        for (index, entry) in changes.iter().enumerate() {
            let (key, field) = match &entry.change {
                Change::Set(key, field, _) => (key, Some(*field)),
                Change::Remove(key) | Change::MoveAfter(key, _) => (key, None),
                _ => continue,
            };
            if let Some(place) = self.known_to(key, field)? {
                known.insert(index, place);
            }
            if let Change::Set(key, field, _) = &entry.change
                && self.plan.observes_replaced(key.relation, *field)
                && let Some(previous) = previous_field_label(world, key, *field)
            {
                if !self.plan.replaces_unseen(key.relation, *field) {
                    self.operand(previous)?;
                }
                replaced.push((index, previous));
            }
        }
        // Whoever may read a replaced value finds it gone. That may tell them
        // only what everybody who knows the place may know, or everybody who
        // may read the value.
        let decided = self.operation_label()?;
        for (index, previous) in replaced {
            match known.get_mut(&index) {
                Some(place) if self.labels.can_write_ids(&decided, &place.label)? => {}
                Some(place) => {
                    self.operand(&place.label)?;
                    self.operand(previous)?;
                    if let Some(stored) = &place.stored {
                        place.label = self.labels.join_ids(&place.label, stored)?;
                    }
                }
                None => self.operand(previous)?,
            }
        }
        self.branch_on()?;
        let admission = self.branch.clone();
        let overwrite = admission
            .as_ref()
            .map(|label| self.overwrite_label(label, &attempted))
            .transpose()?;
        for (index, entry) in changes.iter_mut().enumerate() {
            entry.label = self.joined(admission.as_ref(), &entry.label)?;
            self.charge(1)?;
            // RULING-PENDING(LABEL-131)
            // SPEC-PENDING https://github.com/commonfabric/specs/pull/173
            if let Some(place) = known.get(&index)
                && place.owned
                && !self.labels.can_write_ids(&entry.label, &place.label)?
            {
                return Err(RunFault::WriteRefused(entry.site.clone()).into());
            }
            if let Change::Remove(key) = &entry.change {
                let relation = self
                    .plan
                    .relations
                    .get(&key.relation)
                    .ok_or(RunFault::InvalidPlan)?;
                for &field in relation.fields.keys() {
                    if !self.writer_allowed(&Destination::Field(key.relation, field))? {
                        return Err(RunFault::WriteRefused(entry.site.clone()).into());
                    }
                }
            }
            if let Change::Set(key, field, value) = &mut entry.change {
                let label = self.joined(overwrite.as_ref(), &value.label)?;
                let label = self.attest(key, *field, value, label, false)?;
                self.admit(&entry.destination, &label, false, &entry.site)?;
                // A replacement can reveal admission to readers of the old
                // field, even if the write ceiling accepts the new label.
                let declared = world
                    .field_labels
                    .get(&(key.relation, *field))
                    .ok_or(RunFault::PolicyUnavailable)?;
                let existence = self.relation_existence(key.relation)?;
                let readable_at = self.labels.join_ids(declared, &existence)?;
                if !self.labels.can_write_ids(&entry.label, &readable_at)? {
                    return Err(RunFault::WriteRefused(entry.site.clone()).into());
                }
                let row = world.rows.get(key).map(|row| &row.existence);
                value.label = self.keep_readers(key.relation, Some(*field), row, label)?;
            } else {
                self.admit(&entry.destination, &entry.label, false, &entry.site)?;
            }
            if let Change::Create(key, row) = &mut entry.change {
                let existence = self.joined(admission.as_ref(), &row.existence)?;
                row.existence = self.keep_readers(key.relation, None, None, existence)?;
                for (field, value) in &mut row.fields {
                    let label = self.joined(admission.as_ref(), &value.label)?;
                    value.label = self.attest(key, *field, value, label, true)?;
                    self.charge(1)?;
                    let default = self.defaults.contains(&(key.clone(), *field));
                    self.admit(
                        &Destination::Field(key.relation, *field),
                        &value.label,
                        default,
                        &entry.site,
                    )?;
                    let label = value.label.clone();
                    let place = (!default).then_some(*field);
                    value.label = self.keep_readers(key.relation, place, None, label)?;
                }
            }
        }
        for entry in &mut changes {
            match &mut entry.change {
                Change::Create(..) | Change::Set(..) => {}
                change => {
                    for value in change.payloads() {
                        *value = self.with_branch(value.clone())?;
                    }
                }
            }
        }
        self.changes = changes;
        Ok(())
    }

    /// Combines admission confidentiality with attempted integrity (§8.12.4.1).
    fn overwrite_label(
        &mut self,
        admission: &TimedLabel,
        attempted: &TimedLabel,
    ) -> Step<TimedLabel> {
        let observed = self.labels.resolve(admission)?;
        let integrity = self.labels.resolve(attempted)?.integrity();
        if observed.integrity() == integrity {
            return Ok(admission.clone());
        }
        let label = FactoredLabel::new(
            Label {
                confidentiality: observed.confidentiality().to_vec(),
                integrity: integrity.to_vec(),
            },
            observed.exchange_units().to_vec(),
        )?;
        Ok(self.labels.intern(label)?)
    }

    /// Who may know that a place changes, where its declared readers name the acting
    /// person: whoever the label of the row admits, among the readers that are the
    /// same for everybody.
    fn known_to(&mut self, key: &RowKey, field: Option<FieldId>) -> Step<Option<Known>> {
        let world = self.environment.world;
        let common = self.plan.common_readers(key.relation, field);
        let Some((common, row)) = common.zip(world.rows.get(key)) else {
            return Ok(None);
        };
        let stored = field.and_then(|field| row.fields.get(&field));
        let stored = stored.map(|value| value.label.clone());
        let owned = self.names_readers(&row.existence)?
            || match &stored {
                Some(stored) => self.names_readers(stored)?,
                None => false,
            };
        let mut label = row.existence.clone();
        for policy in common.policies {
            let readers = world.policies.get(&policy);
            let readers = readers.ok_or(RunFault::PolicyUnavailable)?;
            label = self.labels.join_ids(&label, readers)?;
        }
        Ok(Some(Known {
            label,
            stored,
            owned,
        }))
    }

    /// Adds the readers that the place declares through the acting person
    /// (LABEL-130). Admission comes first, so they do not limit the event's
    /// other writes.
    fn keep_readers(
        &mut self,
        relation: RelationId,
        field: Option<FieldId>,
        row: Option<&TimedLabel>,
        mut label: TimedLabel,
    ) -> Step<TimedLabel> {
        let world = self.environment.world;
        let plan = self.plan;
        // A personal field's declaration protects the stored value and the
        // receipt. It says nothing about the event's other writes.
        if let Some(field) = field
            && !plan.shared_place(relation, Some(field))
        {
            let declared = world
                .field_labels
                .get(&(relation, field))
                .ok_or(RunFault::PolicyUnavailable)?;
            self.observe(declared)?;
            return Ok(self.labels.declare(&label, declared)?);
        }
        let mut bind_collection = true;
        if let Some(row) = row
            && let Some(collection) = plan.stored_readers(relation, None).next()
        {
            let readers = world
                .policies
                .get(&collection)
                .ok_or(RunFault::PolicyUnavailable)?;
            // A row keeps its own restrictions even when its label alone
            // does not cover the collection's declared readers.
            label = self.labels.declare(&label, row)?;
            bind_collection = !self.labels.can_write_ids(readers, row)?;
        }
        for policy in plan.readers_for_write(relation, field, bind_collection) {
            let readers = world
                .policies
                .get(&policy)
                .ok_or(RunFault::PolicyUnavailable)?;
            label = self.labels.declare(&label, readers)?;
        }
        Ok(label)
    }

    pub(super) fn storable(value: &Datum) -> Step<()> {
        let mut stack = vec![value];
        while let Some(value) = stack.pop() {
            match &*value.value {
                Value::Map(_) | Value::Set(_) | Value::Reason(_) => {
                    return Err(RunFault::InvalidValue.into());
                }
                _ => stack.extend(value.children()),
            }
        }
        Ok(())
    }

    pub(super) fn write_field(
        &mut self,
        frame: &Frame<'_>,
        key: &RowKey,
        field: FieldId,
        link: &Datum,
        value: Datum,
    ) -> Step<()> {
        let mut value = self.freeze(value, 0)?;
        self.inspect(&value, true)?;
        self.branch_on()?;
        Self::storable(&value)?;
        let mut row = self.existence(key, link)?.ok_or(RunFault::MissingRow)?;
        let field_info = self
            .plan
            .relations
            .get(&key.relation)
            .and_then(|r| r.fields.get(&field))
            .ok_or(RunFault::InvalidPlan)?;
        if *value.value == Value::Undefined && !field_info.ty.optional {
            return Err(RunFault::InvalidValue.into());
        }
        let attempted = self.operation_label()?;
        value.label = self.attest(key, field, &value, attempted, false)?;
        row.fields.insert(field, value.clone());
        self.stage(
            frame,
            Destination::Field(key.relation, field),
            Change::Set(key.clone(), field, value),
        )?;
        self.rows.insert(key.clone(), Some(row));
        Ok(())
    }

    pub(super) fn create_row(
        &mut self,
        frame: &Frame<'_>,
        relation: RelationId,
        site: SiteId,
        record: &Datum,
    ) -> Step<Value> {
        let record = self.freeze(record.clone(), 0)?;
        self.inspect(&record, true)?;
        self.branch_on()?;
        Self::storable(&record)?;
        let Value::Record(fields) = &*record.value else {
            return Err(RunFault::InvalidValue.into());
        };
        let definition = self
            .plan
            .relations
            .get(&relation)
            .ok_or(RunFault::InvalidPlan)?;
        if !matches!(definition.source, RelationSource::Stored)
            || fields
                .keys()
                .any(|field| !definition.fields.contains_key(&FieldId(*field)))
        {
            return Err(RunFault::InvalidPlan.into());
        }
        let key = RowKey {
            relation,
            id: self.created_id(site)?,
        };
        let mut values = std::collections::BTreeMap::new();
        let existence = self.operation_label()?;
        let owner = matches!(definition.kind, RowKind::Statement { .. })
            .then_some(definition.owner_column)
            .flatten();
        for (field, definition) in &definition.fields {
            self.charge(1)?;
            // LANG-19 treats undefined as omission after observing the record's labels.
            let initial = fields
                .get(&field.0)
                .filter(|v| *v.value != Value::Undefined);
            let mut value = match (initial, definition.default) {
                _ if owner == Some(*field) => {
                    Datum::new(Value::Principal(self.principal()?), self.operation_label()?)
                }
                (Some(value), _) => value.clone(),
                (None, Some(constant)) => {
                    if definition.write_ceiling.is_some() || definition.floor.is_some() {
                        self.defaults.insert((key.clone(), *field));
                    }
                    self.constant(constant)?
                }
                // An omitted optional field has no writer until its first assignment.
                (None, None) if definition.ty.optional => continue,
                (None, None) => Datum::new(Value::Undefined, existence.clone()),
            };
            if *value.value == Value::Undefined && !definition.ty.optional {
                return Err(RunFault::InvalidValue.into());
            }
            Self::storable(&value)?;
            let attempted = self.labels.join_ids(&existence, &value.label)?;
            value.label = self.attest(&key, *field, &value, attempted, true)?;
            values.insert(*field, value);
        }
        if self.row(&key).is_some() {
            return Err(RunFault::InvalidValue.into());
        }
        let row = Row {
            existence,
            fields: values,
        };
        self.stage(
            frame,
            Destination::Membership(relation),
            Change::Create(key.clone(), row.clone()),
        )?;
        self.rows.insert(key.clone(), Some(row));
        Ok(Value::Reference(Reference::Row(key)))
    }

    pub(super) fn remove_row(&mut self, frame: &Frame<'_>, link: &Datum) -> Step<()> {
        let row = Self::row_key(link)?;
        self.existence(row, link)?.ok_or(RunFault::MissingRow)?;
        self.stage(
            frame,
            Destination::Membership(row.relation),
            Change::Remove(row.clone()),
        )?;
        self.rows.insert(row.clone(), None);
        Ok(())
    }

    /// The public time of the event in whole seconds (SERVER-16).
    fn event_time(&self) -> Step<i64> {
        let context = &self.environment.world.context;
        match context.get(&ContextValue::Time).map(|time| &*time.value) {
            Some(Value::Time(seconds)) => Ok(*seconds),
            _ => Err(RunFault::PolicyUnavailable.into()),
        }
    }

    pub(super) fn created_id(&mut self, site: SiteId) -> Step<Id> {
        let time = self.event_time()?;
        let ordinal = self.ordinals.entry(site).or_default();
        let id = mint_in_event(
            self.environment.identity,
            time,
            &Cause::Created {
                ingress: self.environment.ingress,
                site,
                ordinal: *ordinal,
            },
        );
        *ordinal = ordinal.checked_add(1).ok_or(RunFault::ResourceLimit)?;
        Ok(id)
    }

    pub(super) fn occurrence(&mut self, collection: Id) -> Step<Datum> {
        let ordinal = self.occurrence_ordinal;
        self.occurrence_ordinal = ordinal.checked_add(1).ok_or(RunFault::ResourceLimit)?;
        let time = self.event_time()?;
        let id = mint_in_event(
            self.environment.identity,
            time,
            &Cause::Occurrence {
                collection,
                ingress: self.environment.ingress,
                ordinal,
            },
        );
        Ok(Datum::new(
            Value::Reference(Reference::Handle(id)),
            self.operation_label()?,
        ))
    }
}

/// Who may know that a place changes (LABEL-131).
struct Known {
    label: TimedLabel,
    /// The label of the value that the store has there.
    stored: Option<TimedLabel>,
    /// Whether the store says whose the row or the value is. A default of the
    /// pattern has no owner, and neither has what was stored without readers.
    owned: bool,
}

/// Returns the label of a field in the snapshot before any staged changes.
fn previous_field_label<'a>(
    world: &'a World,
    key: &RowKey,
    field: FieldId,
) -> Option<&'a TimedLabel> {
    let row = world.rows.get(key)?;
    row.fields
        .get(&field)
        .map(|value| &value.label)
        .or_else(|| world.field_labels.get(&(key.relation, field)))
}
