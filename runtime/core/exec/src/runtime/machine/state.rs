//! Read-your-writes rows and kernel-checked staging.

use std::collections::BTreeMap;

use commonfabric_core_ir::{
    identity::{Cause, Id, mint, mint_in_event},
    plan::*,
};
use commonfabric_core_kernel::{
    Access, FactoredLabel, IntegrityAtom, IntegrityPattern, Label, LabelDictionary, LedBy,
    Observed, TimedLabel, decisions::authorize_write, integrity_satisfies_floor,
    ref_writes::Writer,
};
use commonfabric_core_store::schema::projection::{Creation, Place};

use super::{Datum, Failure, FailureKind, Frame, Machine, RunFault, Slot, Step, Value};
use crate::{
    eval::EventOrigin,
    runtime::{
        Change, Destination, Lent, Read, Reference, Requirement, Row, RowKey, ScanRows,
        SnapshotReader, Staged, World,
    },
};

impl<'e> Machine<'_, 'e, '_> {
    /// The rules for writes to a list that another instance lends. A browser has
    /// none: the server decides about such a write.
    fn lent(&self, relation: RelationId) -> Option<&'e Lent> {
        #[cfg(not(target_arch = "wasm32"))]
        return self.environment.world.lent.get(&relation);
        #[cfg(target_arch = "wasm32")]
        {
            let _ = relation;
            None
        }
    }
}

impl Machine<'_, '_, '_> {
    pub(super) fn reference(value: &Datum) -> Step<&Reference> {
        match &*value.value {
            Value::Reference(reference) => Ok(reference),
            _ => Err(Failure::invalid_value()),
        }
    }

    pub(super) fn row_key(value: &Datum) -> Step<&RowKey> {
        match Self::reference(value)? {
            Reference::Row(row) => Ok(row),
            _ => Err(Failure::invalid_value()),
        }
    }

    pub(super) fn handle(value: &Datum) -> Step<Id> {
        match Self::reference(value)? {
            Reference::Handle(id) => Ok(*id),
            _ => Err(Failure::invalid_value()),
        }
    }

    /// The row that a reference leads to. A row that this reader may not know of
    /// reads as one that is gone (DATA-15).
    pub(super) fn row(&self, key: &RowKey) -> Option<&Row> {
        let gone = self
            .environment
            .gone
            .is_some_and(|gone| gone.contains_key(key));
        let world = self.environment.world;
        if (gone || world.tombstones.contains_key(key) || world.omitted.contains_key(key))
            && !self.overlay.rows.contains_key(key)
        {
            return None;
        }
        self.scanned_row(key)
    }

    /// The row that a scan of its list comes to.
    fn scanned_row(&self, key: &RowKey) -> Option<&Row> {
        self.row_with(key, || self.environment.world.rows.get(key))
    }

    /// A scan already has the stored row. References and changes made during
    /// this run take precedence over it just as they do for a single read.
    fn row_with<'a>(
        &'a self,
        key: &RowKey,
        stored: impl FnOnce() -> Option<&'a Row>,
    ) -> Option<&'a Row> {
        if let Some(target) = self.environment.world.references.get(key) {
            return target.get(self.environment.session).ok();
        }
        match self.overlay.rows.get(key) {
            Some(row) => row.as_ref(),
            None if self.environment.in_scope(key) => {
                stored().or_else(|| self.overlay.fetched.get(key))
            }
            // A partial world omits the partition of a sought row. The
            // seek checked its partition before admitting it to this run.
            None => self.overlay.fetched.get(key),
        }
    }

    /// Observes the label of data that the run's own space stores.
    pub(super) fn use_read_label(&mut self, label: &TimedLabel) -> Step<()> {
        self.overlay.reads.stored = true;
        self.use_label(label)
    }

    /// Observes the label of data that is not stored in the run's own space.
    pub(super) fn use_label(&mut self, label: &TimedLabel) -> Step<()> {
        if let Some(inputs) = &mut self.handler_inputs
            && inputs.last() != Some(label)
        {
            inputs.push(label.clone());
        }
        self.operand(label)?;
        self.branch_on()?;
        if !self
            .labels
            .can_access_id(self.environment.session.clearance(), label)?
        {
            return Err(Failure::read_refused());
        }
        Ok(())
    }

    /// Resolves the existence label shared by a present and an absent row.
    pub(super) fn row_existence(&mut self, key: &RowKey) -> Step<TimedLabel> {
        if self.environment.world.omitted.contains_key(key) {
            return Err(Failure::read_refused());
        }
        crate::cfc::row_membership(self.environment.world, key, self.labels)
            .map_err(|_| Failure::policy_unavailable())
    }

    /// Resolves the existence label of a read of the whole collection.
    pub(super) fn relation_existence(&mut self, relation: RelationId) -> Step<TimedLabel> {
        // Only shared lists can change between a hold and a window.
        // Personal scans stay confirmed-only. Their session writes can
        // still name a row created by the same press (CLIENT-46).
        if self.handler.is_some()
            && self.plan.relations[&relation].scope == Scope::PerSpace
            && self
                .environment
                .world
                .prediction_lists
                .as_ref()
                .is_some_and(|held| !held.contains(&relation))
        {
            self.overlay.reads.missing_list = true;
            return Err(RunFault::MissingRow.into());
        }
        if self.environment.world.withholds_any(relation) {
            return Err(Failure::read_refused());
        }
        crate::cfc::membership(self.environment.world, relation, self.labels)
            .map_err(|_| Failure::policy_unavailable())
    }

    /// Records the row dependency before resolving its membership label.
    fn link_label(&mut self, key: &RowKey, link: &Datum) -> Step<TimedLabel> {
        // A row that the host left out has the label of a row that is gone.
        let row = crate::cfc::membership_bound(self.environment.world, key.relation, self.labels)
            .map_err(|_| Failure::policy_unavailable())?;
        Self::join(self.labels, &row, &link.label)
    }

    /// Observes whether the row exists. A row that this reader may not know of
    /// gives the failure of a row that is gone, under the same label (DATA-15).
    fn observe_existence(&mut self, key: &RowKey, link: &Datum) -> Step<()> {
        if self.trace_reads {
            self.overlay.reads.rows.insert(key.clone());
        }
        let last_existence = self
            .row(key)
            .map(|row| &row.existence)
            .or_else(|| {
                self.overlay
                    .staged
                    .iter()
                    .rev()
                    .find_map(|entry| match &entry.change {
                        Change::Remove(row) if row == key => Some(&entry.label),
                        _ => None,
                    })
            })
            .or_else(|| {
                let world = self.environment.world;
                let removed = world.tombstones.get(key);
                removed.filter(|_| self.environment.in_scope(key))
            })
            .or_else(|| self.environment.gone?.get(key))
            .cloned();
        // The join can drop the evidence that releases the row's own label.
        // That refuses the read, and it does not make the row look removed.
        let clearance = self.environment.session.clearance();
        let known = match &last_existence {
            Some(actual) => self.labels.can_access_id(clearance, actual)?,
            None => false,
        };
        let world = self.environment.world;
        let label = match (
            &last_existence,
            world.common_labels.get(&(key.relation, None)),
        ) {
            (Some(actual), Some(common)) if known && self.names_readers(actual)? => {
                Self::join(self.labels, common, &link.label)?
            }
            _ => self.link_label(key, link)?,
        };
        self.use_read_label(&label)?;
        if let Some(target) = self.environment.world.references.get(key) {
            target
                .get(self.environment.session)
                .map_err(|_| Failure::read_refused())?;
        }
        if let Some(actual) = last_existence {
            if !known {
                return Err(Failure::removed_row());
            }
            let label = Self::join(self.labels, &label, &actual)?;
            self.use_read_label(&label)?;
        }
        Ok(())
    }

    /// Whether an earlier event or this one removed the missing row. A browser
    /// cannot tell, and does not have every row.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn removed(&self, key: &RowKey) -> bool {
        let world = self.environment.world;
        let gone = &self.environment.gone;
        world.partial
            || world.omitted.contains_key(key)
            || world.tombstones.contains_key(key)
            || gone.is_some_and(|gone| gone.contains_key(key))
            || self
                .overlay
                .staged
                .iter()
                .any(|entry| matches!(&entry.change, Change::Remove(row) if row == key))
    }

    pub(super) fn existence(&mut self, key: &RowKey, link: &Datum) -> Step<&Row> {
        self.observe_existence(key, link)?;
        // Updating the observation leaves the overlay and snapshot unchanged.
        // Borrow the authenticated row so field reads copy only that field.
        match self.row(key) {
            Some(row) => Ok(row),
            None if self.removed(key) => Err(Failure::removed_row()),
            None => Err(RunFault::MissingRow.into()),
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn scan_references(&mut self, relation: RelationId) -> Step<Slot> {
        self.overlay.reads.scans.insert(relation);
        let label = self.relation_existence(relation)?;
        self.use_read_label(&label)?;
        let world = self.environment.world;
        let mut keys = Vec::new();
        let mut records = crate::runtime::RowTable::default();
        let start = RowKey::start(relation);
        // Probe only a bounded prefix of this partition. A full prefix
        // selects key-only accounting. The traversal below still observes
        // every membership and order label, including for an early match.
        let cursor = world.rows.len().saturating_add(self.overlay.rows.len()) > super::MAX_ELEMENTS
            && world
                .rows
                .range(start.clone()..)
                .take_while(|(key, _)| key.relation == relation)
                .filter(|(key, _)| {
                    self.environment.in_scope(key)
                        && !matches!(self.overlay.rows.get(key), Some(None))
                })
                .map(|_| ())
                .chain(
                    self.overlay
                        .rows
                        .range(start.clone()..)
                        .take_while(|(key, _)| key.relation == relation)
                        .filter(|(key, row)| row.is_some() && !world.rows.contains_key(key))
                        .map(|_| ()),
                )
                .nth(super::MAX_ELEMENTS)
                .is_some();
        let snapshot = world
            .rows
            .range(start.clone()..)
            .take_while(|(key, _)| key.relation == relation);
        for (key, row) in snapshot {
            if !self.environment.in_scope(key) {
                continue;
            }
            self.charge(1)?;
            keys.push(key.clone());
            if let Some(value) = self.scan_reference(key, Some(row), cursor)? {
                records.insert(key.clone(), value);
            }
        }
        let mut bound = std::ops::Bound::Included(start);
        while let Some((key, _)) = {
            self.overlay
                .rows
                .range((bound, std::ops::Bound::Unbounded))
                .next()
        } {
            if key.relation != relation {
                break;
            }
            let key = key.clone();
            bound = std::ops::Bound::Excluded(key.clone());
            self.charge(1)?;
            if !world.rows.contains_key(&key)
                && let Some(value) = self.scan_reference(&key, None, cursor)?
            {
                records.insert(key, value);
            }
        }
        let sort_cost =
            |n: usize| (n as u64).saturating_mul(u64::from(usize::BITS - n.leading_zeros()));
        self.charge(sort_cost(records.len()))?;
        world.sort_keys(&mut keys);
        self.charge(self.overlay.staged.len() as u64)?;
        let mut reordered = false;
        for i in 0..self.overlay.staged.len() {
            let entry = &self.overlay.staged[i];
            if let Change::Create(key, _) | Change::MoveAfter(key, _) = &entry.change
                && key.relation == relation
            {
                let label = entry.label.clone();
                self.use_read_label(&label)?;
                if !reordered {
                    self.charge(sort_cost(keys.len()) + keys.len() as u64)?;
                    self.allocate(keys.len().saturating_mul(128))?;
                    reordered = true;
                }
                if matches!(self.overlay.staged[i].change, Change::Create(..)) {
                    self.charge(1)?;
                    self.allocate(128)?;
                } else {
                    self.charge(keys.len() as u64)?;
                }
                self.overlay.staged[i].change.reorder(&mut keys);
            }
        }
        if reordered {
            self.allocate(records.len().saturating_mul(128))?;
        }
        let len = records.len();
        let entries = keys
            .into_iter()
            .filter_map(|key| records.remove(&key).map(|label| (key, label)));
        if len > super::MAX_ELEMENTS {
            let mut rows = Vec::with_capacity(len);
            rows.extend(entries);
            return Ok(Slot::scan(
                ScanRows::Keys(rows.into()),
                self.operation_label()?,
            ));
        }
        let items = entries
            .map(|(key, label)| Datum::new(Value::Reference(Reference::Row(key)), label))
            .collect();
        self.result(Value::Array(items), false)
    }

    fn scan_reference(
        &mut self,
        key: &RowKey,
        stored: Option<&Row>,
        cursor: bool,
    ) -> Step<Option<TimedLabel>> {
        let Some(row) = self.row_with(key, || stored) else {
            return Ok(None);
        };
        let label = row.existence.clone();
        // Keep the reference cost for materialized scans. The cursor
        // copies no fields and pays for field reads on demand.
        let fields = if cursor { 0 } else { row.fields.len() };
        self.charge(fields as u64 + 1)?;
        self.allocate(fields.saturating_mul(64).saturating_add(256))?;
        if let Some((_, order)) = self.environment.world.row_order.get(key) {
            self.use_read_label(order)?;
        }
        self.use_read_label(&label)?;
        self.operation_label().map(Some)
    }

    pub(super) fn exists(&mut self, link: &Datum) -> Step<bool> {
        let key = Self::row_key(link)?;
        match self.observe_existence(key, link) {
            Err(failure) if failure.is_removed_row() => Ok(false),
            observed => observed.map(|()| self.row(key).is_some()),
        }
    }

    /// Reads the field from the current overlay. A handler cannot read a pattern
    /// that is not resolved, not even in a guard (VIEW-84). Elsewhere the reason
    /// stands in place of the pattern: a guard and a comparison with `undefined`
    /// answer, and every other use fails.
    pub(super) fn read_field(&mut self, key: &RowKey, field: FieldId, link: &Datum) -> Step<Datum> {
        let stored = self.overlay.reads.stored;
        let value = self.read_stored_field(key, field, link)?;
        let column = FieldUse {
            relation: key.relation,
            field,
        };
        if self.handler.is_some() && crate::client::unresolved(self.plan, &column, &value) {
            return Err(Failure::read_refused());
        }
        let supplied = self
            .supplied
            .is_some_and(|inputs| inputs.contains_key(&(key.clone(), field)));
        let instance = value.instance();
        if let Some(instance) = instance {
            let place = (key.clone(), field);
            self.overlay.reads.instances.insert(place, instance);
        }
        // The host knows which space the named instance is in.
        if supplied || instance.is_some() {
            self.overlay.reads.stored = stored;
        }
        Ok(value)
    }

    fn read_stored_field(&mut self, key: &RowKey, field: FieldId, link: &Datum) -> Step<Datum> {
        let column = FieldUse {
            relation: key.relation,
            field,
        };
        if self.plan.interface.field_scopes.contains_key(&column)
            && !self.environment.world.scoped_fields.contains(&column)
        {
            return Err(Failure::policy_unavailable());
        }
        let world = self.environment.world;
        let mut declared = world
            .field_labels
            .get(&(key.relation, field))
            .ok_or_else(Failure::policy_unavailable)?
            .clone();
        let row = self.existence(key, link)?;
        let existence = row.existence.clone();
        let stored = row.fields.get(&field).cloned();
        if let Some(common) = world.common_labels.get(&(key.relation, Some(field)))
            && (self.names_readers(&existence)?
                || match &stored {
                    Some(value) => self.names_readers(&value.label)?,
                    None => false,
                })
        {
            declared = common.clone();
        }
        let mut value = stored.unwrap_or_else(|| Datum::new(Value::Undefined, declared.clone()));
        let definition = self
            .plan
            .relations
            .get(&key.relation)
            .and_then(|relation| relation.fields.get(&field))
            .ok_or_else(Failure::invalid_plan)?;
        if self.isolated && crate::cfc::lost(self.plan, column, Some(&value)) {
            self.use_read_label(&declared)?;
            self.use_read_label(&value.label)?;
            return Err(Failure::unavailable());
        }
        // RULING-PENDING(LABEL-95) Moving a stored position can reveal
        // a later edit whose label differs from the original selection.
        if let Some((address, version)) = self.position_binding(&(key.clone(), field)) {
            let address = address.clone();
            let (source, column) = &address;
            self.observe_existence(source, link)?;
            let source_floor = self
                .environment
                .world
                .field_labels
                .get(&(source.relation, *column))
                .ok_or_else(Failure::read_refused)?;
            self.use_read_label(source_floor)?;
            let label = self
                .row(source)
                .and_then(|r| r.fields.get(column))
                .ok_or_else(Failure::read_refused)?
                .label
                .clone();
            self.use_read_label(&label)?;
            // A direct copy of an anchored selection into a new row keeps the
            // current source and version. Equal numeric offsets alone confer no binding.
            if let Some(version) = version {
                let payload = match &*value.value {
                    Value::Some(inner) => &inner.value,
                    _ => &value.value,
                };
                if matches!(**payload, Value::Record(_)) {
                    self.bind_text(
                        payload,
                        address.clone(),
                        crate::runtime::collaborative::TextWrite::Position {
                            source: address,
                            version,
                        },
                    );
                }
            }
        }
        // The value's own label includes what its field declares. Neither led
        // to the value, so its evidence may release both (§5.3.5).
        let led_by = self.led_by()?;
        self.use_read_label(&declared)?;
        self.use_read_label(&value.label)?;
        if self.trace_reads {
            self.overlay
                .reads
                .fields
                .insert((key.clone(), field), value.clone());
        }
        self.check_field_integrity(&definition.ty, &value.label)?;
        self.remember_representation(&value)?;
        let own = self.labels.declare(&value.label, &declared)?;
        value.label = self.labels.passed_on(&[&own], LedBy::Data(&led_by))?;
        Ok(value)
    }

    /// Checks the event before any user code can ignore or project away a requirement.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn check_event(&mut self, id: HandlerId, event: Option<&Datum>) -> Step<()> {
        let handler = &self.plan.handlers[&id];
        // RULING-PENDING(LABEL-94) A gesture identifies this exact invocation.
        if let Some(&policy) = self.plan.interface.trusted_actions.get(&id) {
            let reviewed = self
                .environment
                .world
                .reviewed_events
                .get(&(id, policy))
                .ok_or_else(Failure::read_refused)?;
            if Some(reviewed) != event {
                return Err(Failure::read_refused());
            }
            #[cfg(target_arch = "wasm32")]
            return Err(Failure::policy_unavailable());
            #[cfg(not(target_arch = "wasm32"))]
            {
                let contract = self.plan.policies[&policy]
                    .condition(atom_kind::UI_ACTION)
                    .and_then(|atom| atom.ui_contract())
                    .ok_or_else(Failure::invalid_plan)?;
                let Value::Record(values) = &*reviewed.value else {
                    return Err(Failure::invalid_value());
                };
                let mut rows = values
                    .values()
                    .filter_map(|value| Self::row_key(value).ok());
                let row = rows.next().ok_or_else(Failure::invalid_value)?;
                if rows.next().is_some()
                    || !self.environment.session.reviewed(
                        self.environment.plan.hash(),
                        Some(id),
                        self.ingress,
                        row,
                        &contract,
                    )
                {
                    return Err(Failure::policy_unavailable());
                }
            }
        }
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
            self.check_integrity(Some(id), &event.ok_or_else(Failure::invalid_value)?.label)?;
        }
        let Some(TypeDef::Row { fields }) =
            self.plan.types.get(handler.argument_row_type.0 as usize)
        else {
            return Ok(());
        };
        let Some(Value::Record(values)) = event.map(|v| &*v.value) else {
            return Err(Failure::invalid_value());
        };
        if let Some(floors) = self.plan.interface.event_floors.get(&id) {
            for (field, policy) in floors {
                let floor = self
                    .environment
                    .world
                    .policies
                    .get(policy)
                    .ok_or_else(Failure::policy_unavailable)?;
                let actual = values.get(&field.0).ok_or_else(Failure::invalid_value)?;
                if !self.labels.can_write_ids(floor, &actual.label)? {
                    return Err(Failure::read_refused());
                }
                self.use_label(floor)?;
            }
        }
        // RULING-PENDING(LABEL-93) Read the referenced evidence before dispatch.
        if let Some(checks) = self.plan.interface.member_requirements.get(&id) {
            for (field, check) in checks {
                let row = values.get(&field.0).ok_or_else(Failure::invalid_value)?;
                let instance = self.read_field(Self::row_key(row)?, check.via, row)?;
                let world = self.environment.world;
                let slot = (
                    Self::handle(&instance)?,
                    check.interface,
                    Some(check.export),
                );
                world.withheld.read_member(&slot);
                let member = world
                    .member_values
                    .get(&slot)
                    .filter(|member| member.reason().is_none())
                    .ok_or_else(Failure::read_refused)?;
                let plain = world.plain_members.contains(&slot);
                self.overlay.reads.read_member(slot.0, plain);
                self.use_label(&member.label)?;
                self.check_integrity(Some(check.policy), &member.label)?;
            }
        }
        for (id, field) in fields {
            self.check_event_field(field, values.get(&id.0))?;
        }
        Ok(())
    }

    /// Marks the state inputs that require integrity. The instruction that uses
    /// one tests it, however the value got there (LABEL-93). A wish with no
    /// binding was checked when it resolved.
    pub(super) fn mark_state(&self, id: HandlerId, slots: &mut [Slot]) -> Step<()> {
        let (plan, world) = (self.plan, self.environment.world);
        for (input, slot) in plan.handlers[&id].state.values().zip(slots) {
            let def = plan.inputs.get(input).ok_or_else(Failure::invalid_plan)?;
            if def.wish.is_none() || world.inputs.contains_key(input) {
                slot.requires = def.requires_integrity;
            }
        }
        Ok(())
    }

    /// Tests a state input before an instruction uses it. An absent value meets
    /// every requirement here, while a view refuses one whose label lacks the
    /// integrity.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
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
                Err(Failure::invalid_value())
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
                return Err(Failure::invalid_value());
            };
            self.charge(1)?;
            for (id, field) in fields {
                self.check_event_field(field, values.get(id))?;
            }
        }
        Ok(())
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn resolve<'a>(labels: &'a LabelDictionary, label: &'a TimedLabel) -> Step<&'a FactoredLabel> {
        labels.resolve(label).map_err(Failure::from)
    }

    /// Retains evidence only for the exact reference witnessed in this run.
    fn remember_representation(&mut self, value: &Datum) -> Step<()> {
        let inner = match &*value.value {
            Value::Some(child) => &*child.value,
            value => value,
        };
        if let Value::Reference(Reference::Row(key)) = inner {
            for atom in Self::resolve(self.labels, &value.label)?.integrity() {
                if let IntegrityAtom::RepresentsPrincipal { subject } = atom {
                    let prior = self.represented_rows.insert(key.clone(), subject.clone());
                    if prior.is_some_and(|other| other != *subject) {
                        return Err(Failure::read_refused());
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
                return Err(Failure::read_refused());
            }
        }
        Ok(())
    }

    fn principal(&mut self) -> Step<Text> {
        let value = self
            .environment
            .session
            .parameter(&ParameterSource::Viewer, self.labels)
            .ok_or_else(Failure::policy_unavailable)?;
        self.use_label(&value.label)?;
        match &*value.value {
            Value::Principal(principal) => Ok(principal.clone()),
            _ => Err(Failure::invalid_value()),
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
            _ => return Err(Failure::invalid_plan()),
        };
        String::from_utf16(&text.to_utf16()).map_err(|_| Failure::invalid_value())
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
            .ok_or_else(Failure::policy_unavailable)?;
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
                    Self::resolve(self.labels, label)?.integrity(),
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

    /// Checks mandatory clauses for the actual target before producing any
    /// witnesses. A signed review never grants authority over a sibling row.
    /// `field` is none for the membership of the relation.
    fn conditions(
        &mut self,
        key: &RowKey,
        field: Option<FieldId>,
        id: Option<PolicyId>,
    ) -> Step<Vec<IntegrityAtom>> {
        let lent = self.lent(key.relation);
        let plan = lent.map_or(self.plan, Lent::plan);
        let Some(policy) = id.map(|id| &plan.policies[&id]) else {
            return Ok(vec![]);
        };
        let unmet = || {
            if let Some(lent) = lent {
                lent.refuse(field, Requirement::Rule);
            }
            Failure::policy_unavailable()
        };
        let mut evidence = vec![];
        if let Some(owner) = policy.condition(atom_kind::OWNER_PRINCIPAL) {
            let subject = self.subject(owner)?;
            let subject = subject.as_str().into();
            let session = &self.environment.session;
            let owns = match lent {
                Some(lent) => session.acts_for(lent.owner(), &subject),
                None => session.owns(&subject),
            };
            if !owns {
                return Err(unmet());
            }
        }
        if let Some(action) = policy.condition(atom_kind::UI_ACTION) {
            #[cfg(target_arch = "wasm32")]
            {
                let _ = (action, key);
                return Err(Failure::policy_unavailable());
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                let contract = action.ui_contract().ok_or_else(Failure::invalid_plan)?;
                if !self.environment.session.reviewed(
                    self.environment.plan.hash(),
                    self.handler,
                    self.ingress,
                    key,
                    &contract,
                ) {
                    return Err(unmet());
                }
                evidence.extend(contract.required_event_integrity);
            }
        }
        if let Some(add) = policy.condition(atom_kind::ADD_INTEGRITY) {
            evidence.extend(
                add.parameters
                    .first()
                    .and_then(AtomParameter::certifications)
                    .ok_or_else(Failure::invalid_plan)?,
            );
        }
        if !evidence.is_empty() && self.handler.is_none() {
            return Err(Failure::policy_unavailable());
        }
        self.charge(evidence.len() as u64)?;
        Ok(evidence
            .into_iter()
            .map(|policy_id| IntegrityAtom::PolicyCertified {
                policy_id,
                enforcer: None,
            })
            .collect())
    }

    /// The evidence that the write conditions of a field give a value. A new row
    /// starts with the declared default of a field that the handler left out.
    /// Nobody writes that value, so it needs neither the named writer, the press
    /// nor the owner (§8.15.4). `None` is such a default in an event that lacks
    /// one of them. A later write to the field in the same event is not `creating`
    /// and meets every condition.
    fn write_evidence(
        &mut self,
        key: &RowKey,
        field: FieldId,
        ceiling: Option<PolicyId>,
        creating: bool,
    ) -> Step<Option<Vec<IntegrityAtom>>> {
        let writer = self.writer_allowed(&Destination::Field(key.relation, field));
        if creating && self.is_default(key, field) {
            // SPEC-PENDING https://github.com/commonfabric/specs/pull/176
            let evidence = if writer {
                match self.conditions(key, Some(field), ceiling) {
                    Err(Failure(kind))
                        if matches!(*kind, FailureKind::Run(RunFault::PolicyUnavailable)) =>
                    {
                        None
                    }
                    evidence => Some(evidence?),
                }
            } else {
                None
            };
            // The default is stored without them, so there is nothing to report.
            if let Some(lent) = self.lent(key.relation) {
                lent.take_unmet();
            }
            return Ok(evidence);
        }
        let evidence = self.conditions(key, Some(field), ceiling)?;
        if !evidence.is_empty() && !writer {
            return Err(Failure::policy_unavailable());
        }
        Ok(Some(evidence))
    }

    fn is_default(&self, key: &RowKey, field: FieldId) -> bool {
        !self.defaults.is_empty() && self.defaults.contains(&(key.clone(), field))
    }

    /// Checks the write and collects its evidence. Approval of a command
    /// belongs to the press, whoever wrote the text (LABEL-129).
    fn label_write(
        &mut self,
        key: &RowKey,
        field: FieldId,
        datum: &mut Datum,
        creating: bool,
        site: Option<&InstructionSite>,
    ) -> Step<()> {
        let plan = self.lent(key.relation).map_or(self.plan, Lent::plan);
        let column = &plan.relations[&key.relation].fields[&field];
        let proof = self.write_evidence(key, field, column.write_ceiling, creating)?;
        let unwritten = proof.is_none();
        let mut evidence = proof.unwrap_or_default();
        if column.ty.requires_integrity.is_some()
            && let Some(site) = site
        {
            let copied = self.copied_integrity(site, datum)?;
            if !copied.is_empty() && !self.writer_allowed(&Destination::Field(key.relation, field))
            {
                return Err(Failure::policy_unavailable());
            }
            evidence.extend(copied);
        }
        self.attest(key, field, datum, creating, unwritten, &mut evidence)?;
        // Only an intact reference carries the upload witness. Derived
        // strings and numbers pass through the ordinary integrity join.
        fn collect_files(value: &Value, evidence: &mut Vec<IntegrityAtom>) {
            if let Value::Blob(file) = value {
                evidence.extend(crate::runtime::file_evidence(file));
            }
            for child in value.children() {
                collect_files(&child.value, evidence);
            }
        }
        collect_files(&datum.value, &mut evidence);
        #[cfg(not(target_arch = "wasm32"))]
        if !(creating && self.is_default(key, field)) {
            evidence.extend(self.command(
                FieldUse {
                    relation: key.relation,
                    field,
                },
                datum,
            )?);
        }
        self.add_evidence(datum, evidence)
    }

    /// Resolves declared current-principal claims for this exact write.
    fn attest(
        &mut self,
        key: &RowKey,
        field: FieldId,
        datum: &Datum,
        creating: bool,
        unwritten: bool,
        evidence: &mut Vec<IntegrityAtom>,
    ) -> Step<()> {
        let plan = self.lent(key.relation).map_or(self.plan, Lent::plan);
        let column = &plan.relations[&key.relation].fields[&field];
        let policy = column.floor.map(|id| &plan.policies[&id]);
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
            // Nobody made this claim about a default that nobody wrote.
            if unwritten {
                return Err(Failure::policy_unavailable());
            }
            if atom.kind != kind
                || !matches!(
                    atom.parameters.as_slice(),
                    [AtomParameter::Context {
                        value: ContextValue::Principal
                    }]
                )
            {
                return Err(Failure::invalid_plan());
            }
            let subject = self.subject(atom)?;
            let handler = self
                .handler
                .and_then(|id| self.plan.handlers.get(&id))
                .ok_or_else(Failure::policy_unavailable)?;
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
            if !declared || !self.writer_allowed(&Destination::Field(key.relation, field)) {
                crate::cfc::Cause::Policy.refused();
                return Err(Failure::policy_unavailable());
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
                match &*written(datum).value {
                    Value::Undefined if column.ty.optional => continue,
                    Value::Principal(p) if *p == Text::from(subject.as_str()) => {}
                    Value::Reference(Reference::Row(row))
                        if self.represented_rows.get(row) == Some(&subject) => {}
                    _ => return Err(Failure::policy_unavailable()),
                }
                // A rule's firing composed the row, so nothing shows that the
                // principal it runs as put these fields together.
                (self.environment.origin != EventOrigin::Engine)
                    .then_some(IntegrityAtom::RepresentsPrincipal { subject })
            };
            let claims = Self::resolve(self.labels, &written(datum).label)?.integrity();
            if !claims.iter().any(|atom| {
                atom.author()
                    .is_some_and(|name| name.as_bytes() != self.environment.session.principal_key())
            }) {
                evidence.extend(claim);
            }
        }
        Ok(())
    }

    /// The claim that the person who pressed a control gave this text as a
    /// command. An equal text is enough, because the person approved the text
    /// itself and not where the handler takes it from.
    #[cfg(not(target_arch = "wasm32"))]
    fn command(&mut self, column: FieldUse, value: &Datum) -> Step<Option<IntegrityAtom>> {
        let Some(handler) = self.handler else {
            return Ok(None);
        };
        let environment = &self.environment;
        let (session, plan) = (&environment.session, &environment.plan);
        if !session.commands_in(plan, handler, self.ingress, &column) {
            return Ok(None);
        }
        let Value::Text(text) = &*written(value).value else {
            return Ok(None);
        };
        self.charge(text.index_key().len() as u64)?;
        Ok(self.environment.session.command(text))
    }

    /// A firing passes on the claims about one value. A session cannot
    /// replace another person's authorship with its own (§3.1.6.2).
    fn passed_claims(&self, value: &Datum) -> Step<Vec<IntegrityAtom>> {
        let firing = self.environment.origin == EventOrigin::Engine;
        let actor = self.environment.session.principal_key();
        Ok(Self::resolve(self.labels, &written(value).label)?
            .integrity()
            .iter()
            .filter(|atom| {
                firing && atom.is_of_one_value()
                    || atom.author().is_some_and(|name| name.as_bytes() != actor)
            })
            .cloned()
            .collect())
    }

    /// The claims passed on with the value and the mark of a typed text.
    fn passed_on(&self, value: &Datum) -> Step<Vec<IntegrityAtom>> {
        let mut kept = self.passed_claims(value)?;
        let written = written(value);
        if matches!(*written.value, Value::Text(_)) {
            kept.extend(
                Self::resolve(self.labels, &written.label)?
                    .integrity()
                    .iter()
                    .filter(|atom| crate::runtime::is_direct_event(atom))
                    .cloned(),
            );
        }
        Ok(kept)
    }

    fn add_evidence(&mut self, datum: &mut Datum, mut evidence: Vec<IntegrityAtom>) -> Step<()> {
        if evidence.is_empty() {
            return Ok(());
        }
        let observed = Self::resolve(self.labels, &datum.label)?;
        evidence.extend_from_slice(observed.integrity());
        stable_sort_by(&mut evidence, Ord::cmp);
        evidence.dedup();
        let value = FactoredLabel::new(
            Label {
                confidentiality: observed.confidentiality().to_vec(),
                integrity: evidence,
            },
            observed.exchange_units().to_vec(),
        )?;
        datum.label = self.labels.intern(value)?;
        Ok(())
    }

    fn writer_allowed(&self, destination: &Destination) -> bool {
        let (lent, field, policy) = match destination {
            Destination::Field(relation, field) => {
                let lent = self.lent(*relation);
                let plan = lent.map_or(self.plan, Lent::plan);
                let policy = plan.relations[relation].fields[field].write_ceiling;
                (lent, Some(*field), policy)
            }
            Destination::Membership(relation) => {
                let lent = self.lent(*relation);
                let plan = lent.map_or(self.plan, Lent::plan);
                let policy = plan.relations[relation].policies.authorized_writers;
                (lent, None, policy)
            }
            _ => return true,
        };
        let plan = lent.map_or(self.plan, Lent::plan);
        let Some(writers) = policy.and_then(|id| plan.policies[&id].authorized_writers.as_ref())
        else {
            return true;
        };
        // The owner of a lent list names a handler by the plan that holds it (LABEL-103).
        let writer_plan = self.environment.plan().hash();
        let named = lent.is_none_or(|lent| lent.names(writer_plan));
        let allowed = writers.clauses.iter().all(|clause| {
            clause.alternatives.iter().any(|atom| {
                // Mandatory conditions are checked against the row by conditions().
                if matches!(
                    atom.kind,
                    atom_kind::UI_ACTION | atom_kind::ADD_INTEGRITY | atom_kind::OWNER_PRINCIPAL
                ) {
                    return true;
                }
                let (Some(id), Some((writer, contract))) = (self.handler, atom.writer()) else {
                    return false;
                };
                if let Some(_contract) = contract {
                    #[cfg(target_arch = "wasm32")]
                    return false;
                    #[cfg(not(target_arch = "wasm32"))]
                    if !self.environment.session.permits_template(
                        self.environment.plan().hash(),
                        id,
                        self.ingress,
                        &_contract,
                    ) {
                        return false;
                    }
                }
                let artifact = writer_plan.0;
                named
                    && authorize_write(
                        &Writer {
                            artifact,
                            symbol: id.0,
                        },
                        &[Writer {
                            artifact,
                            symbol: writer.0,
                        }],
                    )
            })
        });
        if let Some(lent) = lent
            && !allowed
        {
            let writer = writers
                .clauses
                .iter()
                .flat_map(|clause| &clause.alternatives)
                .find_map(|atom| atom.writer().map(|(writer, _)| writer));
            lent.refuse(field, Requirement::Writer(writer));
        }
        allowed
    }

    // Evaluate operands and observe the branch even when the host has
    // no reader. Only an installed reader needs the request payload.
    pub(super) fn read(&mut self, request: impl FnOnce() -> Read) -> Step<Datum> {
        self.branch_on()?;
        let reader = self
            .environment
            .snapshot_reader()
            .ok_or_else(Failure::policy_unavailable)?;
        self.read_from(reader, request())
    }

    fn read_from(&mut self, reader: &dyn SnapshotReader, request: Read) -> Step<Datum> {
        let read = match reader.read(
            request,
            self.environment.world,
            &self.overlay.staged,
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
        if self.plan.functions[frame.function.0 as usize].kind != FunctionKind::Handler {
            return Err(Failure::invalid_plan());
        }
        if let Change::Create(key, _) | Change::Set(key, ..) | Change::Remove(key) = &change {
            for column in self
                .plan
                .interface
                .field_scopes
                .keys()
                .filter(|c| c.relation == key.relation)
            {
                if !self.environment.world.scoped_fields.contains(column) {
                    return Err(Failure::policy_unavailable());
                }
            }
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
            block_path: self.path(frame).to_vec(),
            instruction: (frame.next - 1) as u32,
        };
        if let Change::Create(key, _)
        | Change::Set(key, ..)
        | Change::Remove(key)
        | Change::MoveAfter(key, ..) = &change
        {
            let relation = &self.plan.relations[&key.relation];
            if let RowKind::Statement { .. } = relation.kind {
                let owner = relation.owner_column.ok_or_else(Failure::invalid_plan)?;
                let row = match &change {
                    Change::Create(_, row) => row,
                    _ => self.row(key).ok_or(RunFault::MissingRow)?,
                };
                let issuer = row
                    .fields
                    .get(&owner)
                    .cloned()
                    .ok_or_else(Failure::invalid_value)?;
                self.use_read_label(&issuer.label)?;
                if matches!(&change, Change::Set(_, field, _) if *field == owner)
                    || *issuer.value != Value::Principal(self.principal()?)
                {
                    return Err(RunFault::WriteRefused(site).into());
                }
            }
        }
        let label = self.operation_label()?;
        self.overlay.staged.push(Staged {
            bound_verbs: PlanTable::new(),
            text: None,
            change,
            destination,
            label,
            site,
        });
        Ok(())
    }

    /// Checks writer authority, confidentiality and the declared integrity floor.
    /// A declared `default` in a new row needs no writer.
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
            let recipient = *recipient.ok_or_else(Failure::policy_unavailable)?;
            let asking = environment.session.clearance();
            return match self.labels.may_send(asking, label, recipient)? {
                Access::Allowed => Ok(()),
                Access::Refused(_) => Err(Failure::write_refused(site)),
            };
        }
        let lent = match destination {
            Destination::Field(relation, _) | Destination::Membership(relation) => {
                self.lent(*relation)
            }
            _ => None,
        };
        let plan = lent.map_or(self.plan, Lent::plan);
        let policy = lent
            .map_or(self.environment.world, Lent::rules)
            .destinations
            .get(destination)
            .ok_or_else(Failure::policy_unavailable)?;
        let existence_ceiling = match destination {
            Destination::Membership(relation) => {
                let rules = lent.map_or(self.environment.world, Lent::rules);
                rules.existence_ceilings.get(relation)
            }
            _ => None,
        };
        if let Destination::Field(relation, field) = destination
            && policy.integrity.is_none()
        {
            let relation = &plan.relations[relation];
            let definition = &relation.fields[field];
            let requirement = definition.write_requirement(&relation.policies);
            if requirement.is_some_and(|id| plan.policies[&id].integrity != IntegrityExpr::None) {
                if let Some(lent) = lent {
                    lent.refuse(Some(*field), Requirement::Rule);
                }
                crate::cfc::Cause::Integrity.refused();
                return Err(Failure::policy_unavailable());
            }
        }
        let allowed = (default || self.writer_allowed(destination))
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
            if let Some(lent) = lent {
                let field = match destination {
                    Destination::Field(_, field) => Some(*field),
                    _ => None,
                };
                lent.refuse(field, Requirement::Rule);
            }
            return Err(Failure::write_refused(site));
        }
        Ok(())
    }

    /// Only the installed entry handler can witness its own field writes.
    fn stamp_field(&mut self, site: &InstructionSite, value: &mut Datum) -> Step<()> {
        if let Some(inputs) = &self.handler_inputs
            && self
                .handler
                .is_some_and(|h| self.plan.handlers[&h].function == site.function)
            && let Some(operation) = self.verified_operation(site.function)?
        {
            let passed = self.passed_on(value)?;
            value.label = self.labels.stamp(&value.label, inputs, &operation)?;
            self.add_evidence(value, passed)?;
        }
        Ok(())
    }

    /// Checks the whole batch under the dependencies of atomic admission.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn commit(&mut self) -> Step<()> {
        self.operands = Observed::default();
        let mut changes = std::mem::take(&mut self.overlay.staged);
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
        // The handlers of one event commit together, so each change also shows that
        // the other ones did not fail.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(decided) = self.environment.together {
            self.labels.depend(&mut self.branch, decided)?;
        }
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
                && self
                    .lent(key.relation)
                    .map_or(self.plan, Lent::plan)
                    .observes_replaced(key.relation, *field)
                && let Some(previous) = previous_field_label(self.snapshot, key, *field)
                    .cloned()
                    .or_else(|| {
                        self.overlay
                            .fetched
                            .get(key)?
                            .fields
                            .get(field)
                            .map(|v| v.label.clone())
                    })
            {
                let plan = self.lent(key.relation).map_or(self.plan, Lent::plan);
                if !plan.replaces_unseen(key.relation, *field) {
                    self.operand(&previous)?;
                }
                replaced.push((index, previous));
            }
        }
        // Whoever may read a replaced value finds it gone. That may tell them
        // only what everybody who knows the place may know, or everybody who
        // may read the value.
        // RULING-PENDING(LABEL-131)
        let decided = self.operation_label()?;
        for (index, previous) in &replaced {
            match known.get_mut(index) {
                Some(place) if self.labels.can_write_ids(&decided, &place.label)? => {}
                Some(place) => {
                    self.operand(&place.label)?;
                    self.operand(previous)?;
                    if let Some(stored) = &place.stored {
                        place.label = Self::join(self.labels, &place.label, stored)?;
                    }
                }
                None => self.operand(previous)?,
            }
        }
        self.branch_on()?;
        // A confirmed server transaction has already admitted its durable
        // writes. Keep their dependencies above, but only the browser's
        // session edits can leave this replay, under full local admission.
        if self.environment.committed_session {
            changes.retain(|entry| entry.is_session(self.plan));
            // Nobody else knows the places of a session.
            known.clear();
        }
        let admission = self.branch.clone();
        let mut overwrite = Observed::default();
        if !admission.is_empty() {
            let label = self.labels.computed(&admission);
            let label = self.overwrite_label(&label, &attempted)?;
            self.labels.depend(&mut overwrite, &label)?;
        }
        for (index, entry) in changes.iter_mut().enumerate() {
            Self::join_into(self.labels, &admission, &mut entry.label)?;
            self.charge(1)?;
            // RULING-PENDING(LABEL-131)
            // SPEC-PENDING https://github.com/commonfabric/specs/pull/173
            if let Some(place) = known.get(&index)
                && place.owned
                && !self.labels.can_write_ids(&entry.label, &place.label)?
            {
                return Err(Failure::write_refused(&entry.site));
            }
            if let Change::Set(key, ..)
            | Change::Create(key, _)
            | Change::Remove(key)
            | Change::MoveAfter(key, _) = &entry.change
            {
                let plan = self.lent(key.relation).map_or(self.plan, Lent::plan);
                let relation = &plan.relations[&key.relation];
                if world.references.contains_key(key) {
                    return Err(Failure::read_refused());
                }
                self.conditions(key, None, relation.policies.authorized_writers)?;
                if relation
                    .policies
                    .authorized_writers
                    .is_some_and(|id| plan.policies[&id].has_write_conditions())
                    && !self.writer_allowed(&Destination::Membership(key.relation))
                {
                    return Err(Failure::write_refused(&entry.site));
                }
                if matches!(entry.change, Change::Remove(_)) {
                    for (&field, column) in &relation.fields {
                        if column
                            .write_ceiling
                            .is_some_and(|id| plan.policies[&id].authorized_writers.is_some())
                        {
                            self.conditions(key, Some(field), column.write_ceiling)?;
                            if !self.writer_allowed(&Destination::Field(key.relation, field)) {
                                return Err(Failure::write_refused(&entry.site));
                            }
                        }
                    }
                }
            }
            if let Change::Set(key, field, value) = &mut entry.change {
                self.join_write(&overwrite, value)?;
                self.stamp_field(&entry.site, value)?;
                self.label_write(key, *field, value, false, Some(&entry.site))?;
                self.admit(&entry.destination, &value.label, false, &entry.site)?;
                // A replacement can reveal admission to readers of the old
                // field, even if the write ceiling accepts the new label.
                let lent = self.lent(key.relation);
                let declared = lent
                    .map_or(world, Lent::rules)
                    .field_labels
                    .get(&(key.relation, *field))
                    .ok_or_else(Failure::policy_unavailable)?;
                let mut existence = self.row_existence(key)?;
                if let Some(lent) = lent {
                    existence = crate::cfc::row_membership(lent.rules(), key, self.labels)
                        .map_err(|_| Failure::policy_unavailable())?;
                }
                let readable_at = Self::join(self.labels, declared, &existence)?;
                if !self.labels.can_write_ids(&entry.label, &readable_at)? {
                    return Err(Failure::write_refused(&entry.site));
                }
                let row = self
                    .snapshot
                    .rows
                    .get(key)
                    .or_else(|| self.overlay.fetched.get(key));
                let row = row.map(|row| row.existence.clone());
                self.keep_readers(key.relation, Some(*field), row.as_ref(), &mut value.label)?;
            } else {
                self.admit(&entry.destination, &entry.label, false, &entry.site)?;
            }
            if let Change::Create(key, row) = &mut entry.change {
                Self::join_into(self.labels, &admission, &mut row.existence)?;
                self.keep_readers(key.relation, None, None, &mut row.existence)?;
                for (field, value) in row.fields.iter_mut() {
                    self.join_write(&self.branch.clone(), value)?;
                    self.stamp_field(&entry.site, value)?;
                    self.label_write(key, *field, value, true, None)?;
                    self.charge(1)?;
                    let default = self.is_default(key, *field);
                    self.admit(
                        &Destination::Field(key.relation, *field),
                        &value.label,
                        default,
                        &entry.site,
                    )?;
                    // A default belongs to the row. Nobody wrote the field.
                    let place = (!default).then_some(*field);
                    self.keep_readers(key.relation, place, None, &mut value.label)?;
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
        self.overlay.staged = changes;
        Ok(())
    }

    /// Whether a stored label says who may read.
    fn names_readers(&mut self, label: &TimedLabel) -> Step<bool> {
        let public = self.labels.public();
        Ok(!self.labels.can_write_ids(label, &public)?)
    }

    /// Who may know that a place changes, where its declared readers name the acting
    /// person: whoever the label of the row admits, among the readers that are the
    /// same for everybody. Returns nothing where the declared readers say this, and
    /// for a row that the event itself adds.
    fn known_to(&mut self, key: &RowKey, field: Option<FieldId>) -> Step<Option<Known>> {
        let lent = self.lent(key.relation);
        let plan = lent.map_or(self.plan, Lent::plan);
        let world = lent.map_or(self.environment.world, Lent::rules);
        let Some(common) = plan.common_readers(key.relation, field) else {
            return Ok(None);
        };
        let row = self.snapshot.rows.get(key);
        let Some(row) = row.or_else(|| self.overlay.fetched.get(key)) else {
            return Ok(None);
        };
        let mut label = row.existence.clone();
        let stored = field.and_then(|field| row.fields.get(&field));
        let stored = stored.map(|value| value.label.clone());
        let owned = self.names_readers(&label)?
            || match &stored {
                Some(stored) => self.names_readers(stored)?,
                None => false,
            };
        for policy in common.policies {
            let readers = world.policies.get(&policy);
            let readers = readers.ok_or_else(Failure::policy_unavailable)?;
            label = Self::join(self.labels, &label, readers)?;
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
    // RULING-PENDING(LABEL-130)
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/173
    fn keep_readers(
        &mut self,
        relation: RelationId,
        field: Option<FieldId>,
        row: Option<&TimedLabel>,
        label: &mut TimedLabel,
    ) -> Step<()> {
        let lent = self.lent(relation);
        let plan = lent.map_or(self.plan, Lent::plan);
        let world = lent.map_or(self.environment.world, Lent::rules);
        // A personal field's declaration protects the stored value and the
        // receipt. It says nothing about the event's other writes.
        if let Some(field) = field
            && !plan.shared_place(relation, Some(field))
        {
            let declared = world
                .field_labels
                .get(&(relation, field))
                .ok_or_else(Failure::policy_unavailable)?;
            self.observe(declared)?;
            *label = self.labels.declare(label, declared)?;
            return Ok(());
        }
        let mut bind_collection = true;
        if let Some(row) = row
            && let Some(collection) = plan.stored_readers(relation, None).next()
        {
            let readers = world
                .policies
                .get(&collection)
                .ok_or_else(Failure::policy_unavailable)?;
            // A row keeps its own restrictions even when its label alone
            // does not cover the collection's declared readers.
            *label = self.labels.declare(label, row)?;
            bind_collection = !self.labels.can_write_ids(readers, row)?;
        }
        for policy in plan.readers_for_write(relation, field, bind_collection) {
            let readers = world
                .policies
                .get(&policy)
                .ok_or_else(Failure::policy_unavailable)?;
            *label = self.labels.declare(label, readers)?;
        }
        Ok(())
    }

    // Admission observes the whole batch. Preserve what the value passes on
    // across that join. Policy claims must pass through attest().
    fn join_write(&mut self, led_by: &Observed, value: &mut Datum) -> Step<()> {
        let kept = self.passed_on(value)?;
        Self::join_into(self.labels, led_by, &mut value.label)?;
        self.add_evidence(value, kept)
    }

    /// For a direct copy, recover the value's certifications from the
    /// authenticated source and the read. Any computation or branch uses
    /// only the ordinary join. A matching value alone proves no provenance.
    fn copied_integrity(
        &mut self,
        site: &InstructionSite,
        datum: &Datum,
    ) -> Step<Vec<IntegrityAtom>> {
        let Some(id) = self.handler else {
            return Ok(vec![]);
        };
        let handler = &self.plan.handlers[&id];
        if handler.function != site.function || !site.block_path.is_empty() {
            return Ok(vec![]);
        }
        let body = &self.plan.functions[site.function.0 as usize].body;
        let index = site.instruction as usize;
        let Operation::FieldSet { value, .. } = body.instructions[index].operation else {
            return Ok(vec![]);
        };
        let Some(slot) = (value.0 as usize).checked_sub(body.parameters.len()) else {
            return Ok(vec![]);
        };
        self.charge(body.instructions.len() as u64)?;
        if !body.instructions.iter().all(|i| {
            matches!(
                i.operation,
                Operation::FieldGet { .. } | Operation::FieldSet { .. }
            )
        }) {
            return Ok(vec![]);
        }
        let Some(source) = body.instructions[..index]
            .iter()
            .filter(|i| i.result.is_some())
            .nth(slot)
        else {
            return Ok(vec![]);
        };
        let Operation::FieldGet { reference } = source.operation else {
            return Ok(vec![]);
        };
        let Some(address) = handler
            .state
            .get(&ParameterId(reference.0))
            .and_then(|input| self.snapshot.inputs.get(input))
        else {
            return Ok(vec![]);
        };
        let Some(read) = self.overlay.reads.fields.get(address) else {
            return Ok(vec![]);
        };
        let Some(original) = self
            .snapshot
            .rows
            .get(&address.0)
            .and_then(|row| row.fields.get(&address.1))
        else {
            return Ok(vec![]);
        };
        if !std::rc::Rc::ptr_eq(&original.value, &read.value)
            || !std::rc::Rc::ptr_eq(&read.value, &datum.value)
        {
            return Ok(vec![]);
        }
        Ok(commonfabric_core_kernel::join_integrity(
            Self::resolve(self.labels, &original.label)?.integrity(),
            Self::resolve(self.labels, &read.label)?.integrity(),
        ))
    }

    /// Combines admission confidentiality with attempted integrity (§8.12.4.1).
    pub(super) fn overwrite_label(
        &mut self,
        admission: &TimedLabel,
        attempted: &TimedLabel,
    ) -> Step<TimedLabel> {
        let observed = Self::resolve(self.labels, admission)?;
        let integrity = Self::resolve(self.labels, attempted)?.integrity();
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

    pub(super) fn storable(value: &Datum) -> Step<()> {
        let mut stack = vec![value];
        while let Some(value) = stack.pop() {
            match &*value.value {
                Value::Map(_) | Value::Set(_) | Value::Reason(_) => {
                    return Err(Failure::invalid_value());
                }
                _ => stack.extend(value.children()),
            }
        }
        Ok(())
    }

    /// Observes the entire frozen payload before checking storage constraints.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn prepare_write(&mut self, value: Datum) -> Step<Datum> {
        let value = self.freeze(value, 0)?;
        self.inspect(&value, true)?;
        self.branch_on()?;
        Self::storable(&value)?;
        Ok(value)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn write_field(
        &mut self,
        frame: &Frame<'_>,
        key: &RowKey,
        field: FieldId,
        link: &Datum,
        value: Datum,
    ) -> Step<()> {
        let mut value = self.prepare_write(value)?;
        let stored = self.overlay.reads.stored;
        let mut row = self.existence(key, link)?.clone();
        let relation = self
            .plan
            .relations
            .get(&key.relation)
            .ok_or_else(Failure::invalid_plan)?;
        // The space does not store the rows of a session.
        if relation.scope == Scope::PerSession {
            self.overlay.reads.stored = stored;
        }
        let field_info = relation
            .fields
            .get(&field)
            .ok_or_else(Failure::invalid_plan)?;
        if *value.value == Value::Undefined && !field_info.ty.optional {
            return Err(Failure::invalid_value());
        }
        let kept = self.passed_on(&value)?;
        value.label = self.operation_label()?;
        self.add_evidence(&mut value, kept)?;
        self.label_write(key, field, &mut value, false, None)?;
        let text = self.text_write(
            (key.clone(), field),
            &value,
            field_info.storage == StorageClass::CollaborativeText,
            row.fields.get(&field),
        )?;
        row.fields.insert(field, value.clone());
        self.stage(
            frame,
            Destination::Field(key.relation, field),
            Change::Set(key.clone(), field, value),
        )?;
        self.overlay
            .staged
            .last_mut()
            .ok_or_else(Failure::invalid_plan)?
            .text = text;
        self.overlay.rows.insert(key.clone(), Some(row));
        Ok(())
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn create_row(
        &mut self,
        frame: &Frame<'_>,
        relation: RelationId,
        site: SiteId,
        record: Datum,
    ) -> Step<Value> {
        // Preparing the write itself observes the payload for storage checks.
        let record = self.prepare_write(record)?;
        let Value::Record(fields) = &*record.value else {
            return Err(Failure::invalid_value());
        };
        let definition = self
            .plan
            .relations
            .get(&relation)
            .ok_or_else(Failure::invalid_plan)?;
        if !matches!(definition.source, RelationSource::Stored)
            || fields
                .keys()
                .any(|field| !definition.fields.contains_key(&FieldId(*field)))
        {
            return Err(Failure::invalid_plan());
        }
        let key = RowKey {
            relation,
            id: self.created_id(site)?,
        };
        let lent = self.lent(relation).map(Lent::plan);
        let mut values = PlanTable::new();
        let existence = self.operation_label()?;
        let issuer = if matches!(definition.kind, RowKind::Statement { .. }) {
            definition.owner_column
        } else {
            None
        };
        for (field, definition) in &definition.fields {
            self.charge(1)?;
            // LANG-19 treats undefined as omission on creation. prepare_write
            // has already observed its label, even when no field is written.
            let initial = fields
                .get(&field.0)
                .filter(|v| *v.value != Value::Undefined);
            // A newer owner can give a field a default that the card does not have.
            let (source, column) = lent.map_or((self.plan, definition), |plan| {
                (plan, &plan.relations[&relation].fields[field])
            });
            let mut value = match (initial, column.default, definition.default) {
                _ if issuer == Some(*field) => {
                    Datum::new(Value::Principal(self.principal()?), self.operation_label()?)
                }
                (Some(value), _, _) => value.clone(),
                (None, Some(constant), _) => {
                    // A command can be declared on the list even when its text
                    // column has no write condition of its own.
                    if column.write_ceiling.is_some()
                        || column.floor.is_some()
                        || !self.plan.interface.commands.is_empty()
                    {
                        self.defaults.insert((key.clone(), *field));
                    }
                    self.constant_of(source, constant)?
                }
                // A default of the card alone is a write under the owner's rules.
                (None, None, Some(constant)) => self.constant(constant)?,
                // An omitted optional field has no writer until its first assignment.
                (None, None, None) if definition.ty.optional => continue,
                (None, None, None) => Datum::new(Value::Undefined, existence.clone()),
            };
            if *value.value == Value::Undefined && !definition.ty.optional {
                return Err(Failure::invalid_value());
            }
            Self::storable(&value)?;
            let kept = self.passed_on(&value)?;
            value.label = Self::join(self.labels, &existence, &value.label)?;
            self.add_evidence(&mut value, kept)?;
            self.label_write(&key, *field, &mut value, true, None)?;
            values.insert(*field, value);
        }
        if self.scanned_row(&key).is_some() {
            return Err(Failure::invalid_value());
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
        if !self.overlay.text_values.is_empty() {
            let mut created = Vec::new();
            for (field, value) in &row.fields {
                if let Some(crate::runtime::collaborative::TextWrite::Position {
                    source,
                    version,
                }) = self.text_write((key.clone(), *field), value, false, None)?
                {
                    created.push((*field, source, version));
                }
            }
            if !created.is_empty() {
                self.overlay
                    .staged
                    .last_mut()
                    .ok_or_else(Failure::invalid_plan)?
                    .text = Some(crate::runtime::collaborative::TextWrite::Created(created));
            }
        }
        self.overlay.rows.insert(key.clone(), Some(row));
        Ok(Value::Reference(Reference::Row(key)))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn remove_row(&mut self, frame: &Frame<'_>, link: &Datum) -> Step<()> {
        let row = Self::row_key(link)?;
        self.existence(row, link)?;
        self.stage(
            frame,
            Destination::Membership(row.relation),
            Change::Remove(row.clone()),
        )?;
        self.overlay.rows.insert(row.clone(), None);
        Ok(())
    }

    fn allocation(&mut self, site: SiteId) -> Step<(Cause<'static>, u64)> {
        let counter = self.ordinals.entry(site).or_default();
        let ordinal = *counter;
        *counter = ordinal.checked_add(1).ok_or_else(Failure::limit)?;
        let cause = Cause::Created {
            ingress: self.ingress,
            site,
            ordinal,
        };
        Ok((cause, ordinal))
    }

    /// The public time of the event in whole seconds (SERVER-16).
    fn event_time(&self) -> Step<i64> {
        let context = &self.environment.world.context;
        match context.get(&ContextValue::Time).map(|time| &*time.value) {
            Some(Value::Time(seconds)) => Ok(*seconds),
            _ => Err(Failure::policy_unavailable()),
        }
    }

    // The space key and ingress seed one counter stream across all handlers
    // in the event. A retry starts with fresh ordinals. Draws never mint rows.
    const RANDOM_SITE: SiteId = SiteId(*b"commonfabric/event-randomness/v1");

    pub(super) fn random(&mut self) -> Step<Value> {
        let (cause, _) = self.allocation(Self::RANDOM_SITE)?;
        let draw = mint(self.environment.identity, &cause);
        let bits = u64::from_be_bytes(draw.as_bytes()[..8].try_into().unwrap()) >> 11;
        Ok(Value::Number(Number::new(
            bits as f64 / (1u64 << 53) as f64,
        )))
    }

    pub(super) fn created_id(&mut self, site: SiteId) -> Step<Id> {
        if site == Self::RANDOM_SITE {
            return Err(Failure::invalid_plan());
        }
        let (cause, ordinal) = self.allocation(site)?;
        let id = mint_in_event(self.environment.identity, self.event_time()?, &cause);
        let created = Creation {
            site,
            ordinal,
            place: self.place.take().map(Place::new),
        };
        self.overlay.reads.allocations.insert(id, created);
        Ok(id)
    }

    pub(super) fn occurrence(&mut self, collection: Id) -> Step<Datum> {
        let ordinal = self.occurrence_ordinal;
        self.occurrence_ordinal = ordinal.checked_add(1).ok_or_else(Failure::limit)?;
        let id = mint_in_event(
            self.environment.identity,
            self.event_time()?,
            &Cause::Occurrence {
                collection,
                ingress: self.ingress,
                ordinal,
            },
        );
        Ok(Datum::new(
            Value::Reference(Reference::Handle(id)),
            self.operation_label()?,
        ))
    }
}

/// The value that somebody wrote. An optional field, or one of several types,
/// wraps it.
fn written(mut value: &Datum) -> &Datum {
    while let Value::Some(inner) | Value::Union { payload: inner, .. } = &*value.value {
        value = inner;
    }
    value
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
