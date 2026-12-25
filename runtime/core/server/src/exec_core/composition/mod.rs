//! Server-side execution of independently installed instances in one space.

use super::*;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::{
    self as exec, Datum, Reference, Row as LiveRow, RowKey, VerifiedPlan, World,
    cfc::Session,
    eval::{EvalCounters, EventOrigin, QueryOutput},
    runtime::{Destination, Run, WritePolicy, collaborative::TextState},
};
use commonfabric_core_kernel::{Clearance, LabelDictionary, MemoPosition};
use commonfabric_core_verify::upgrade::Arguments;

mod members;
pub use commonfabric_core_compiler::PlanLock as Lock;
pub use members::*;

/// Bounds one run of a handler in a frame.
const FUEL: u64 = 16_777_216;

/// What a run staged and its disposition for the caller, or the disposition of
/// a run that staged nothing. The label is that of the result or the detail.
type Invocation = (Result<(Run, Disposition), Disposition>, Option<Label>);

/// Resolves a structural contract against this declaration's own installed lock.
pub struct Declaration<'a> {
    pub plan: VerifiedPlan<'a>,
    pub lock: &'a PlanLock,
    pub name: &'a str,
}

impl Declaration<'_> {
    pub fn input(&self, name: &str) -> HostResult<InputId> {
        let key = format!("input:{}.{}", self.name, name);
        let id = InputId(*self.lock.exports.active.get(&key).ok_or("Missing input")?);
        self.plan.inputs.get(&id).ok_or("Uninstalled input")?;
        Ok(id)
    }

    /// Finds an input by the number that it has in a contract of the pattern.
    pub fn contract_input(&self, id: ExportFieldId) -> HostResult<InputId> {
        let input = self.lock.contract_input(self.name, id);
        Ok(input
            .filter(|input| self.plan.inputs.contains_key(input))
            .ok_or("Missing input")?)
    }

    /// Whether the pattern has a field that needs a value from its creator and that
    /// `bound` does not supply. `State::new` has the same rule.
    fn lacks_input<T>(&self, bound: &PlanTable<InputId, T>) -> bool {
        self.plan.relations.iter().any(|(id, relation)| {
            let path = format!("{}/{}", self.name, relation.scope_name());
            let state = self.lock.relations.active.get(&path) == Some(&id.0);
            state
                && self.lock.fields[&id.0].active.iter().any(|(name, &field)| {
                    let column = relation.fields.get(&FieldId(field));
                    let input = self.input(name);
                    column.is_none_or(|c| c.default.is_none() && !c.ty.optional)
                        && input.is_ok_and(|id| {
                            self.plan.inputs[&id].wish.is_none() && !bound.contains_key(&id)
                        })
                })
        })
    }

    pub fn relation(&self, name: &str) -> HostResult<RelationId> {
        let key = format!("{}.{name}", self.name);
        let id = RelationId(
            *self
                .lock
                .relations
                .active
                .get(&key)
                .ok_or("Missing relation")?,
        );
        self.plan.relations.get(&id).ok_or("Uninstalled relation")?;
        Ok(id)
    }

    pub fn field(&self, relation: RelationId, name: &str) -> HostResult<FieldId> {
        let id = FieldId(
            *self
                .lock
                .fields
                .get(&relation.0)
                .and_then(|f| f.active.get(name))
                .ok_or("Missing field")?,
        );
        self.plan
            .relations
            .get(&relation)
            .and_then(|r| r.fields.get(&id))
            .ok_or("Uninstalled field")?;
        Ok(id)
    }

    pub fn output(&self, name: &str) -> HostResult<ViewId> {
        self.plan
            .interface
            .outputs
            .iter()
            .find(|(_, o)| o.name.current == Text::from(name))
            .map(|(&id, _)| id)
            .ok_or_else(|| "Missing output".into())
    }

    pub fn handler(&self, name: &str) -> HostResult<HandlerId> {
        let module = self.name.split_once('#').ok_or("Bad declaration")?.0;
        let id = HandlerId(
            *self
                .lock
                .handlers
                .active
                .get(&format!("{module}#{name}"))
                .ok_or("Missing handler")?,
        );
        self.plan.handlers.get(&id).ok_or("Uninstalled handler")?;
        Ok(id)
    }
}

fn roster(value: &Datum) -> HostResult<Vec<String>> {
    fn principal(d: &Datum) -> HostResult<String> {
        let Value::Principal(p) = &*d.value else {
            return Err("Expected principal".into());
        };
        Ok(String::from_utf16(&p.to_utf16())?)
    }
    match &*value.value {
        Value::Array(items) => items.iter().map(principal).collect(),
        _ => Ok(vec![principal(value)?]),
    }
}

type Slot = (RowKey, FieldId);
#[derive(Clone)]
struct Local {
    datum: Datum,
    position: Option<(Slot, u64)>,
}
type PartitionValues = BTreeMap<Slot, Local>;

/// Holds the committed rows of one instance. Per-session slots are discarded on disconnect.
#[derive(Clone)]
pub struct State {
    pub id: Id,
    hash: PlanHash,
    base: World,
    private_fields: BTreeMap<Slot, commonfabric_core_kernel::TimedLabel>,
    revision: u64,
    users: BTreeMap<String, PartitionValues>,
    sessions: BTreeMap<(String, Vec<u8>), PartitionValues>,
    arguments: BTreeMap<InputId, Datum>,
    /// The collections that the creating instance passed by reference.
    lent: BTreeSet<RelationId>,
}

/// The value that an optional column stores, which is its payload. A creation
/// joins the labels of its arguments, so the wrapper holds no label of its own.
fn payload(value: Datum) -> Datum {
    match &*value.value {
        Value::Some(inner) => inner.clone(),
        _ => value,
    }
}

impl State {
    /// Builds singleton bindings from trusted installation inputs and plan defaults.
    pub fn new(
        decl: &Declaration,
        id: Id,
        mut inputs: BTreeMap<InputId, Datum>,
        labels: &LabelDictionary,
    ) -> HostResult<Self> {
        let plan = decl.plan.executable();
        if decl.lock.lineage != crate::auth::hex(&plan.header.lineage.0) {
            return Err("Lock lineage mismatch".into());
        }
        let mut base = World::default();
        for (&r, rel) in &plan.relations {
            let path = format!("{}/{}", decl.name, rel.scope_name());
            if decl.lock.relations.active.get(&path) != Some(&r.0) {
                continue;
            }
            let key = client::session_key(*id.as_bytes(), r, 0);
            let mut fields = BTreeMap::new();
            for (name, &raw) in &decl.lock.fields[&r.0].active {
                let f = FieldId(raw);
                let col = rel.fields.get(&f).ok_or("Unknown state field")?;
                let input = decl.input(name)?;
                let value = if let Some(v) = inputs.remove(&input) {
                    payload(v)
                } else if let Some(c) = col.default {
                    let Constant::Value { value, .. } = &plan.constants[c.0 as usize] else {
                        return Err("Bad default".into());
                    };
                    commonfabric_core_exec::eval::constant_datum(value, &labels.public())
                } else if col.ty.optional || plan.inputs[&input].wish.is_some() {
                    Datum::new(Value::Undefined, labels.public())
                } else {
                    return Err(format!("Missing {}.{name}", decl.name).into());
                };
                if !client::valid_input(plan, &col.ty, &value) {
                    return Err(format!("Invalid {}.{name}", decl.name).into());
                }
                fields.insert(f, value);
                let address = (key.clone(), f);
                if col.storage == StorageClass::CollaborativeText {
                    base.text.insert(address.clone(), TextState::default());
                }
                base.inputs.insert(input, address.clone());
                if let Some(&state) = decl
                    .lock
                    .exports
                    .active
                    .get(&format!("state:{}.{}", decl.name, name))
                {
                    base.inputs.insert(InputId(state), address);
                }
            }
            base.rows.insert(
                key,
                LiveRow {
                    existence: labels.public(),
                    fields,
                },
            );
        }
        for (&input, def) in &plan.inputs {
            if let TypeDef::Reference {
                kind: RefKind::Collection { row_type },
            } = plan.types[def.ty.0 as usize]
                && !inputs.contains_key(&input)
            {
                let handle =
                    client::session_key(*id.as_bytes(), RelationId(row_type.0), input.0).id;
                inputs.insert(
                    input,
                    Datum::new(Value::Reference(Reference::Handle(handle)), labels.public()),
                );
            }
        }
        for (&input, value) in &inputs {
            let def = plan.inputs.get(&input).ok_or("Unknown bound input")?;
            if !client::valid_input(
                plan,
                &FieldType {
                    ty: def.ty,
                    optional: false,
                    requires_integrity: def.requires_integrity,
                },
                value,
            ) {
                return Err("Invalid bound argument".into());
            }
        }
        Ok(Self {
            id,
            private_fields: Default::default(),
            revision: 0,
            hash: decl.plan.hash(),
            base,
            users: Default::default(),
            sessions: Default::default(),
            arguments: inputs,
            lent: Default::default(),
        })
    }

    /// Reads the collections that this instance was lent from the world of
    /// the instance that owns them.
    pub fn with_lent_rows(mut self, owner: &World) -> Self {
        let lent = std::mem::take(&mut self.lent);
        self.base
            .rows
            .retain(|key, _| !lent.contains(&key.relation));
        self.base
            .row_order
            .retain(|key, _| !lent.contains(&key.relation));
        for (key, row) in owner.rows.iter() {
            if lent.contains(&key.relation) {
                self.base.rows.insert(key.clone(), row.clone());
                if let Some(order) = owner.row_order.get(key) {
                    self.base.row_order.insert(key.clone(), order.clone());
                }
            }
        }
        self.lent = lent;
        self
    }

    /// Registers an installation-specific audience for a stored flag before
    /// the first event. Both the read floor and the write sink carry it.
    pub fn with_flag_audience(
        mut self,
        decl: &Declaration,
        input: InputId,
        audience: commonfabric_core_kernel::TimedLabel,
    ) -> HostResult<Self> {
        let address = self.base.inputs.get(&input).ok_or("Unbound flag")?;
        if self.revision != 0
            || self.hash != decl.plan.hash()
            || !matches!(
                decl.plan.types[decl.plan.inputs[&input].ty.0 as usize],
                TypeDef::Bool
            )
        {
            return Err("Invalid flag audience".into());
        }
        self.private_fields.insert(address.clone(), audience);
        Ok(self)
    }

    pub fn disconnect(&mut self, actor: &BrowserSession) {
        self.sessions
            .remove(&(actor.principal.clone(), actor.id.clone()));
        self.revision += 1;
    }

    /// Projects only the current actor's partitions, resolving policy at the supplied epoch.
    pub fn snapshot(
        &self,
        decl: &Declaration,
        actor: &BrowserSession,
        time: u64,
        position: MemoPosition,
        labels: &mut LabelDictionary,
    ) -> HostResult<Frame> {
        self.snapshot_for(
            decl,
            actor,
            &BrowserPolicy {
                time,
                position,
                ..Default::default()
            },
            labels,
        )
    }

    /// Resolves provider policies in the viewer's space and partition.
    pub fn snapshot_for(
        &self,
        decl: &Declaration,
        actor: &BrowserSession,
        viewer: &BrowserPolicy,
        labels: &mut LabelDictionary,
    ) -> HostResult<Frame> {
        if self.hash != decl.plan.hash() || actor.principal.is_empty() || actor.id.is_empty() {
            return Err("Invalid session or plan".into());
        }
        let plan = decl.plan.executable();
        let mut policy = BrowserPolicy {
            instance: *self.id.as_bytes(),
            position: viewer.position,
            time: viewer.time,
            viewer_role: viewer.viewer_role,
            partition: viewer.partition,
            policy_space: viewer.policy_space,
            space_members: viewer.space_members.clone(),
            access: viewer.access.clone(),
            ..Default::default()
        };
        policy
            .access
            .facts
            .push(Atom::User(actor.principal.clone()));
        let mut classes = BTreeMap::new();
        let mut roles = BTreeMap::new();
        for (&id, def) in &plan.policies {
            for param in def
                .confidentiality
                .clauses
                .iter()
                .flat_map(|c| &c.alternatives)
                .flat_map(|a| &a.parameters)
            {
                if let AtomParameter::Input { input } = param {
                    let (row, field) = self.base.inputs.get(input).ok_or("Missing role")?;
                    roles.insert(*input, roster(&self.base.rows[row].fields[field])?);
                }
            }
            let class = u32::try_from(classes.len() + 1)?;
            classes.insert(
                class,
                labels.intern(audience(def, &actor.principal, &roles)?)?,
            );
            policy.bindings.insert(id, class);
            let floor = checked(integrity_floor(&def.integrity, &actor.principal))?;
            if !floor.is_empty() {
                policy.floors.insert(id, floor);
            }
        }
        let (session, _) = checked(policy.session(actor, 0, labels))?;
        let mut world = checked(client::materialize(&policy, plan, [], labels, &classes))?;
        world.inputs = self.base.inputs.clone();
        world.rows = self.base.rows.clone();
        world.row_order = self.base.row_order.clone();
        // A confidentiality floor on a certified singleton is part of that field's
        // label. Joining with an unrelated, uncertified value would discard its evidence.
        for (input, (key, field)) in &self.base.inputs {
            let Some(requirement) = plan.inputs[input].requires_integrity else {
                continue;
            };
            let value = &world.rows[key].fields[field];
            let floor = world
                .integrity
                .get(&requirement)
                .ok_or("Missing integrity floor")?;
            if !labels.satisfies_integrity_id(floor, &value.label)? {
                continue;
            }
            let declared = world
                .field_labels
                .get_mut(&(key.relation, *field))
                .ok_or("Missing field floor")?;
            let shape = labels.resolve(declared)?;
            let certified = commonfabric_core_kernel::FactoredLabel::new(
                Label {
                    confidentiality: shape.confidentiality().to_vec(),
                    integrity: labels.resolve(&value.label)?.integrity().to_vec(),
                },
                shape.exchange_units().to_vec(),
            )?;
            *declared = labels.intern(certified)?;
        }
        for ((key, field), audience) in &self.private_fields {
            let floor = world
                .field_labels
                .get_mut(&(key.relation, *field))
                .ok_or("Unknown flag")?;
            *floor = labels.join_ids(floor, audience)?;
            let sink = world
                .destinations
                .get_mut(&Destination::Field(key.relation, *field))
                .ok_or("Missing flag destination")?;
            sink.ceiling = labels.join_ids(&sink.ceiling, audience)?;
        }
        let mut hidden = Vec::new();
        for (key, row) in &world.rows {
            if plan.interface.listing_relations.contains(&key.relation)
                && !labels.can_access_id(session.clearance(), &row.existence)?
            {
                hidden.push(key.clone());
            }
        }
        for key in &hidden {
            world.rows.remove(key);
            world.row_order.remove(key);
            world.omitted.insert(key.clone(), ());
        }
        if !hidden.is_empty() {
            let mut visible = world
                .row_order
                .iter()
                .map(|(key, (n, _))| (key.relation, *n, key.clone()))
                .collect::<Vec<_>>();
            visible.sort();
            let mut counts = BTreeMap::<RelationId, u64>::new();
            for (r, _, key) in visible {
                let n = counts.entry(r).or_default();
                world.row_order.get_mut(&key).unwrap().0 = *n;
                *n += 1;
            }
        }
        let mut positions = vec![];
        world.text = self.base.text.clone();
        world.positions = self.base.positions.clone();
        for (row, data) in &mut *world.rows {
            if plan.relations[&row.relation].scope != Scope::PerSpace {
                world
                    .partitions
                    .insert(row.clone(), policy.partition.to_le_bytes().to_vec());
            }
            for (field, v) in &mut data.fields {
                let column = FieldUse {
                    relation: row.relation,
                    field: *field,
                };
                let rel = &plan.relations[&row.relation];
                let slot = (row.clone(), *field);
                let values = match plan
                    .interface
                    .field_scopes
                    .get(&column)
                    .copied()
                    .unwrap_or(rel.scope)
                {
                    Scope::PerSpace => continue,
                    Scope::PerSession => self
                        .sessions
                        .get(&(actor.principal.clone(), actor.id.clone())),
                    Scope::PerUser => self.users.get(&actor.principal),
                };
                if let Some(stored) = values.and_then(|m| m.get(&slot)) {
                    *v = stored.datum.clone();
                    if let Some((source, version)) = &stored.position {
                        positions.push((slot, source.clone(), *version));
                    }
                }
            }
        }
        for (holder, source, version) in positions {
            checked(world.restore_position(holder, &source, version))?;
        }
        Frame::prepare(plan, &mut world, labels)?;
        Ok(Frame {
            read_only: false,
            origin: EventOrigin::default(),
            world,
            hidden,
            session,
            revision: self.revision,
            arguments: self.arguments.clone(),
            actor: actor.clone(),
            instance: self.id,
            hash: self.hash,
        })
    }

    /// Commits the admitted overlay. Scoped fields retain only their defaults in shared rows.
    pub fn commit(&mut self, decl: &Declaration, frame: Frame, run: &Run) -> HostResult<()> {
        if frame.read_only
            || self.revision != frame.revision
            || frame.instance != self.id
            || frame.hash != self.hash
            || self.hash != decl.plan.hash()
            || run.result.is_err()
        {
            return Err("Invalid transaction".into());
        }
        let plan = decl.plan.executable();
        let mut world = frame.world;
        // Append against the committed order, including confidential occurrences.
        // Only the viewer projection uses dense positions after filtering.
        world.row_order = self.base.row_order.clone();
        for key in frame.hidden {
            world.rows.insert(key.clone(), self.base.rows[&key].clone());
        }
        apply_rows(&mut world, &run.changes, &0u32.to_le_bytes());
        for entry in &run.changes {
            if let Change::Remove(key) = &entry.change {
                for values in self.users.values_mut().chain(self.sessions.values_mut()) {
                    values.retain(|(row, _), _| row != key);
                }
            }
        }
        for (row, data) in &mut *world.rows {
            let rel = &plan.relations[&row.relation];
            for (&field, v) in &mut data.fields {
                let column = FieldUse {
                    relation: row.relation,
                    field,
                };
                let values = match plan
                    .interface
                    .field_scopes
                    .get(&column)
                    .copied()
                    .unwrap_or(rel.scope)
                {
                    Scope::PerSpace => continue,
                    Scope::PerSession => self
                        .sessions
                        .entry((frame.actor.principal.clone(), frame.actor.id.clone()))
                        .or_default(),
                    Scope::PerUser => self.users.entry(frame.actor.principal.clone()).or_default(),
                };
                let initial = rel.fields[&field]
                    .default
                    .and_then(|c| match &plan.constants[c.0 as usize] {
                        Constant::Value { value, .. } => Some(
                            commonfabric_core_exec::eval::constant_datum(value, &data.existence),
                        ),
                        _ => None,
                    })
                    .unwrap_or_else(|| Datum::new(Value::Undefined, data.existence.clone()));
                let slot = (row.clone(), field);
                let position = world.positions.remove(&slot).map(|source| {
                    let state = world.text.get_mut(&source).unwrap();
                    state.anchors.retain(|(_, holder, _), _| holder != &slot);
                    (source, state.version())
                });
                values.insert(
                    slot,
                    Local {
                        datum: std::mem::replace(v, initial),
                        position,
                    },
                );
            }
        }

        self.revision += 1;
        self.base.rows = world.rows;
        self.base.row_order = world.row_order;
        self.base.text = world.text;
        self.base.positions = world.positions;
        Ok(())
    }
}

/// An instance-local snapshot used by the space writer before publishing a transaction.
pub struct Frame {
    read_only: bool,
    /// Who sent the event that `run()` executes, as in `Evaluator`.
    pub origin: EventOrigin,
    pub world: World,
    pub session: Session,
    arguments: BTreeMap<InputId, Datum>,
    revision: u64,
    hidden: Vec<RowKey>,
    actor: BrowserSession,
    instance: Id,
    hash: PlanHash,
}

impl Frame {
    pub(crate) fn bound_arguments(&self) -> &BTreeMap<InputId, Datum> {
        &self.arguments
    }

    /// Supplies state inputs that no row of the instance holds, such as the
    /// wishes that a profile answers for its person.
    pub(crate) fn bind_arguments(&mut self, inputs: BTreeMap<InputId, Datum>) {
        self.arguments.extend(inputs);
    }

    pub(crate) fn prepare(
        plan: &ExecutablePlan,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> HostResult<()> {
        world
            .scoped_fields
            .extend(plan.interface.field_scopes.keys().cloned());
        Self::prepare_creations(plan, world, labels)
    }

    /// Sets each creation site's write ceiling from the verified plan and captured rows.
    pub fn prepare_creations(
        plan: &ExecutablePlan,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> HostResult<()> {
        for &site in plan.sub_plans.keys() {
            let mut ceiling = labels.public();
            if let Some(captures) = plan.interface.verb_captures.get(&site) {
                for capture in captures.values() {
                    let TypeDef::Reference {
                        kind: RefKind::RowRef { row_type },
                    } = plan.types[plan.inputs[&capture.input].ty.0 as usize]
                    else {
                        return Err("Invalid capture".into());
                    };
                    let (&rel, _) = plan
                        .relations
                        .iter()
                        .find(|(_, r)| r.row_type == row_type)
                        .ok_or("Invalid captured relation")?;
                    ceiling = labels.join_ids(&ceiling, &world.existence[&rel])?;
                }
            }
            world.destinations.insert(
                Destination::Instance(site),
                WritePolicy {
                    ceiling,
                    integrity: None,
                },
            );
        }
        Ok(())
    }

    /// Attaches a verified directory snapshot to the same provider operations
    /// used for native instance composition.
    pub fn directory(
        hash: PlanHash,
        instance: Id,
        actor: BrowserSession,
        session: Session,
        world: World,
        revision: u64,
    ) -> Self {
        Self {
            read_only: false,
            origin: EventOrigin::default(),
            world,
            session,
            arguments: Default::default(),
            revision,
            hidden: vec![],
            actor,
            instance,
            hash,
        }
    }

    pub fn run(
        &self,
        decl: &Declaration,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        handler: HandlerId,
        event: Datum,
        ingress: u64,
    ) -> HostResult<Run> {
        checked(
            self.evaluate(
                decl,
                identity,
                labels,
                handler,
                event,
                |eval, args, labels| eval.run_handler(handler, args, ingress, labels, FUEL),
            )
            .and_then(|run| run),
        )
    }

    /// Runs `handler` for a caller with the clearance `viewer`, who gets the
    /// disposition that a direct call gives. An error is that of a state input
    /// with no value.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn invoke(
        &self,
        decl: &Declaration,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        handler: HandlerId,
        event: Datum,
        ingress: u64,
        viewer: &Clearance,
    ) -> Result<Invocation, exec::Refusal> {
        self.evaluate(
            decl,
            identity,
            labels,
            handler,
            event,
            |eval, args, labels| eval.invoke_labeled(handler, args, ingress, labels, FUEL, viewer),
        )
    }

    /// Calls `run` with the event and the state inputs of `handler`.
    fn evaluate<T>(
        &self,
        decl: &Declaration,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        handler: HandlerId,
        event: Datum,
        run: impl FnOnce(&Evaluator, Vec<Datum>, &mut LabelDictionary) -> T,
    ) -> Result<T, exec::Refusal> {
        if self.read_only || self.hash != decl.plan.hash() {
            return Err(exec::Refusal::Refused);
        }
        let def = decl
            .plan
            .handlers
            .get(&handler)
            .ok_or(exec::Refusal::Missing)?;
        let bindings = Default::default();
        let authority = Default::default();
        let mut eval = Evaluator::new(
            &decl.plan,
            &self.world,
            &self.session,
            identity,
            &bindings,
            &authority,
        );
        eval.origin = self.origin;
        let mut args = vec![event];
        for &input in def.state.values() {
            args.push(match self.arguments.get(&input) {
                Some(value) => value.clone(),
                None => eval.input(input, labels)?,
            });
        }
        Ok(run(&eval, args, labels))
    }

    pub fn read_view(
        &self,
        decl: &Declaration,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        view: ViewId,
        counters: &mut EvalCounters,
    ) -> HostResult<QueryOutput> {
        if self.hash != decl.plan.hash() {
            return Err("Plan changed".into());
        }
        checked(
            Evaluator::new(
                &decl.plan,
                &self.world,
                &self.session,
                identity,
                &Default::default(),
                &Default::default(),
            )
            .read_view(view, &[], None, labels, 16_777_216, counters),
        )
    }
}

/// The rows that a creation writes out for the new instance's own lists.
pub type FirstRows = BTreeMap<RelationId, Vec<PlanTable<FieldId, Datum>>>;

/// Separates the lists that a creating handler wrote out from the arguments
/// that the new instance binds. The verifier admits a record for a list
/// input only as `relation -> rows`, with permanent column IDs (DATA-32).
///
/// The caller holds no label for a new instance, so a value that is not
/// public has no place to go and refuses the creation. A row stores the
/// integrity that a `push` keeps for ordinary values, which is none.
pub fn first_rows(
    plan: &ExecutablePlan,
    arguments: &PlanTable<InputId, Datum>,
    labels: &LabelDictionary,
) -> HostResult<(PlanTable<InputId, Datum>, FirstRows)> {
    fn public(value: &Datum, labels: &LabelDictionary) -> HostResult<()> {
        if !labels.is_public(&value.label) {
            return Err("Protected creation requires a labeled instance".into());
        }
        value.children().try_for_each(|value| public(value, labels))
    }
    let mut bound = PlanTable::new();
    let mut lists = FirstRows::new();
    for (&input, argument) in arguments {
        let (Some(_), Value::Record(relations)) = (plan.list_input(input), &*argument.value) else {
            bound.insert(input, argument.clone());
            continue;
        };
        public(argument, labels)?;
        for (&relation, list) in relations {
            let Value::Array(items) = &*list.value else {
                return Err("Invalid first rows".into());
            };
            let mut rows = Vec::with_capacity(items.len());
            for item in items.iter() {
                let Value::Record(columns) = &*item.value else {
                    return Err("Invalid first row".into());
                };
                let mut row = PlanTable::new();
                for (&field, value) in columns {
                    let mut stored = payload(value.clone());
                    stored.label = labels.public();
                    row.insert(FieldId(field), stored);
                }
                rows.push(row);
            }
            if lists.insert(RelationId(relation), rows).is_some() {
                return Err("Two arguments supply one list".into());
            }
        }
    }
    Ok((bound, lists))
}

impl State {
    /// Supplies an ordered collection during instance creation, using the provider's permanent field IDs.
    pub fn with_collection(
        mut self,
        decl: &Declaration,
        relation: RelationId,
        rows: Vec<PlanTable<FieldId, Datum>>,
        identity: &SpaceIdentity,
        labels: &LabelDictionary,
    ) -> HostResult<Self> {
        let def = decl
            .plan
            .relations
            .get(&relation)
            .ok_or("Missing collection")?;
        if self.hash != decl.plan.hash()
            || self.base.rows.keys().any(|key| key.relation == relation)
            || !matches!(def.kind, RowKind::Record)
        {
            return Err("Invalid collection binding".into());
        }
        for (i, mut fields) in rows.into_iter().enumerate() {
            for (field, column) in &def.fields {
                if !fields.contains_key(field)
                    && let Some(c) = column.default
                    && let Constant::Value { value, .. } = &decl.plan.constants[c.0 as usize]
                {
                    fields.insert(
                        *field,
                        commonfabric_core_exec::eval::constant_datum(value, &labels.public()),
                    );
                }
                if !fields.get(field).map_or(column.ty.optional, |v| {
                    client::valid_input(decl.plan.executable(), &column.ty, v)
                }) {
                    return Err("Invalid collection field".into());
                }
            }
            if fields.keys().any(|f| !def.fields.contains_key(f)) {
                return Err("Unknown field".into());
            }
            let id = mint(
                identity,
                &Cause::Occurrence {
                    collection: self.id,
                    ingress: relation.0.into(),
                    ordinal: i as u64,
                },
            );
            let key = RowKey { relation, id };
            self.base
                .row_order
                .insert(key.clone(), (i as u64, labels.public()));
            self.base.rows.insert(
                key,
                LiveRow {
                    fields,
                    existence: labels.public(),
                },
            );
        }
        Ok(self)
    }

    /// Checks a statically named creation site and its shared collection inputs.
    pub fn instantiate(
        &self,
        source: &Declaration,
        provider: &Declaration,
        entry: &commonfabric_core_exec::runtime::Staged,
        identity: &SpaceIdentity,
        labels: &LabelDictionary,
    ) -> HostResult<State> {
        let Change::CreateInstance { target, instance } = &entry.change else {
            return Err("Expected creation".into());
        };
        let (
            Value::Reference(Reference::Pattern { use_id, bindings }),
            Value::Reference(Reference::Handle(id)),
        ) = (&*target.value, &*instance.value)
        else {
            return Err("Invalid creation".into());
        };
        let site = source
            .plan
            .sub_plans
            .get(use_id)
            .ok_or("Unknown creation site")?;
        if self.hash != source.plan.hash()
            || entry.destination != Destination::Instance(*use_id)
            || site.target
                != (SubPlanTarget::Plan {
                    hash: provider.plan.hash(),
                })
        {
            return Err("Wrong provider".into());
        }
        let (bindings, lists) = first_rows(&provider.plan, bindings, labels)?;
        let mut state = State::new(provider, *id, bindings.clone(), labels)?;
        for (relation, rows) in lists {
            state = state.with_collection(provider, relation, rows, identity, labels)?;
        }
        for (&input, binding) in &bindings {
            if let TypeDef::Reference {
                kind: RefKind::Collection { row_type },
            } = provider.plan.types[provider.plan.inputs[&input].ty.0 as usize]
            {
                let relation = provider
                    .plan
                    .relations
                    .iter()
                    .find(|(_, r)| r.row_type == row_type)
                    .ok_or("Missing collection")?
                    .0;
                // The rows that hold the instance's own inputs are not lent.
                if state
                    .base
                    .inputs
                    .values()
                    .any(|(key, _)| key.relation == *relation)
                    || !self.arguments.values().any(|v| v.value == binding.value)
                    || source.plan.relations.get(relation).is_none_or(|r| {
                        r.fields
                            .keys()
                            .ne(provider.plan.relations[relation].fields.keys())
                    })
                {
                    return Err("Invalid collection source".into());
                }
                state.lent.insert(*relation);
            }
        }
        Ok(state.with_lent_rows(&self.base))
    }
}

impl Frame {
    /// Resolves the recipient's own handler ID by the name in the sender contract.
    /// `number` gives each pattern reference of the event the number by which the
    /// recipient's world knows it.
    pub fn receive(
        &mut self,
        source: &Declaration,
        provider: &Declaration,
        entry: &commonfabric_core_exec::runtime::Staged,
        labels: &mut LabelDictionary,
        mut number: impl FnMut(
            SubPlanUseId,
            PlanHash,
            &BTreeMap<InputId, Datum>,
            &LabelDictionary,
        ) -> SubPlanUseId,
    ) -> HostResult<(HandlerId, Datum)> {
        let Change::SendMember(target, interface, verb, event) = &entry.change else {
            return Err("Expected member send".into());
        };
        if self.hash != provider.plan.hash()
            || entry.destination != Destination::Member(*interface, *verb)
            || *target.value != Value::Reference(Reference::Handle(self.instance))
        {
            return Err("Wrong destination".into());
        }
        let Receiver {
            arguments: received,
            export,
            ..
        } = provider
            .receiver(source, *interface, *verb)
            .filter(|receiver| receiver.fits)
            .ok_or("Incompatible verb")?;
        let sent =
            Arguments::required(&source.plan, *interface, *verb).ok_or("Missing contract")?;
        let mut event =
            commonfabric_core_exec::members::member_argument(&provider.plan, sent, received, event)
                .map_err(|_| "Invalid verb argument")?;
        let (TypeDef::Row { fields }, Value::Record(values)) = (
            &provider.plan.types[export.argument_row_type.0 as usize],
            &*event.value,
        ) else {
            return Err("Invalid verb argument".into());
        };
        let mut numbered = BTreeMap::new();
        for (field, ty) in fields {
            if let TypeDef::Reference {
                kind: RefKind::PatternRef { interface },
            } = provider.plan.types[ty.ty.0 as usize]
            {
                let value = values.get(&field.0).ok_or("Missing configured reference")?;
                if ty.optional && matches!(*value.value, Value::Undefined) {
                    continue;
                }
                let Value::Reference(Reference::Pattern { use_id, bindings }) = &*value.value
                else {
                    return Err("Expected pattern".into());
                };
                let target = source.plan.sub_plans.get(use_id).map(|s| &s.target);
                let Some(SubPlanTarget::Plan { hash }) = target else {
                    return Err("Unknown pattern import".into());
                };
                let use_id = number(*use_id, *hash, bindings, labels);
                let bindings = bindings.clone();
                let reference = Value::Reference(Reference::Pattern { use_id, bindings });
                let value = Datum::new(reference, value.label.clone());
                let configured = &mut self.world.configured;
                configured.insert((interface, use_id), value.clone());
                numbered.insert(field.0, value);
            }
        }
        if !numbered.is_empty() {
            let mut values = values.clone();
            values.extend(numbered);
            event = Datum::new(Value::Record(values), event.label.clone());
        }
        let selection = labels.join_ids(&entry.label, &target.label)?;
        event.label = labels.join_ids(&event.label, &selection)?;
        Ok((export.handler, event))
    }
}

/// The verb of a provider that a call names.
pub struct Receiver<'a> {
    pub arguments: Arguments<'a>,
    pub export: &'a ExportVerb,

    /// Whether the verb takes the arguments of the call and returns what the
    /// caller expects. Otherwise one of the two patterns has changed.
    pub fits: bool,
}

impl Declaration<'_> {
    /// Finds the verb that a sender's contract names, and whether both plans
    /// agree on its event and its result.
    pub fn receiver(
        &self,
        source: &Declaration,
        interface: InterfaceId,
        verb: VerbId,
    ) -> Option<Receiver<'_>> {
        let expected = source
            .plan
            .interface
            .requires
            .get(&interface)
            .and_then(|i| i.verbs.get(&verb))?;
        let sent = Arguments::required(&source.plan, interface, verb)?;
        let mut candidates = self
            .plan
            .interface
            .verbs
            .iter()
            .filter(|(_, v)| v.name.accepts(&expected.name));
        let (&id, export) = candidates.next()?;
        let arguments = Arguments::exported(&self.plan, id)?;
        if candidates.next().is_some() || export.caller_requirements.is_some() {
            return None;
        }
        let fits = self.accepts_event(arguments, source, sent)
            && source
                .plan
                .accepts_export(expected.result, &self.plan, export.result);
        Some(Receiver {
            arguments,
            export,
            fits,
        })
    }

    fn accepts_event(
        &self,
        local: Arguments<'_>,
        source: &Declaration,
        remote: Arguments<'_>,
    ) -> bool {
        commonfabric_core_verify::upgrade::accepts_arguments_with(
            &source.plan,
            remote,
            &self.plan,
            local,
            |field, other| {
                if field.requires_integrity.is_some() || other.requires_integrity.is_some() {
                    return false;
                }
                match (
                    &self.plan.types[field.ty.0 as usize],
                    &source.plan.types[other.ty.0 as usize],
                ) {
                    (
                        TypeDef::Reference {
                            kind: RefKind::Instance { interface: a },
                        },
                        TypeDef::Reference {
                            kind: RefKind::Instance { interface: b },
                        },
                    )
                    | (
                        TypeDef::Reference {
                            kind: RefKind::PatternRef { interface: a },
                        },
                        TypeDef::Reference {
                            kind: RefKind::PatternRef { interface: b },
                        },
                    ) => self.lock.exports.active.iter().any(|(path, &i)| {
                        path.starts_with("interface:")
                            && i == a.0
                            && source.lock.exports.active.get(path) == Some(&b.0)
                    }),
                    _ => self.plan.accepts_export(field.ty, &source.plan, other.ty),
                }
            },
        )
    }
}

impl State {
    /// Maps a confirmed editor submission through intervening versions before VM admission.
    pub fn edit(
        &mut self,
        decl: &Declaration,
        frame: Frame,
        identity: &SpaceIdentity,
        labels: &mut LabelDictionary,
        editor: (TemplateId, HoleId),
        submission: (u64, Vec<commonfabric_core_ir::collaborative::Change>),
    ) -> HostResult<u64> {
        let input = *decl
            .plan
            .interface
            .region_editors
            .get(&editor.0)
            .and_then(|e| e.get(&editor.1))
            .ok_or("Unbound editor")?;
        if frame.read_only
            || self.revision != frame.revision
            || self.id != frame.instance
            || self.hash != frame.hash
            || decl.plan.hash() != self.hash
            || !frame
                .world
                .may_receive_presence(labels, frame.session.clearance(), input)
        {
            return Err("Editor unavailable".into());
        }
        let address = &frame.world.inputs[&input];
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator = Evaluator::new(
            &decl.plan,
            &frame.world,
            &frame.session,
            identity,
            &bindings,
            &authority,
        );
        let (run, _) = mapped_edit(&evaluator, labels, input, submission)
            .map_err(|_| "Invalid editor submission")?;
        self.revision += 1;
        apply_rows(&mut self.base, &run.changes, &[]);
        Ok(self.base.text[address].version())
    }
}
mod capture;
pub use capture::Captured;
mod review;
pub use review::{Challenge, Confirmation};
mod setter;
pub use setter::{Setter, WriterGrant};
mod collection;
pub use collection::Collection;

/// Maps the submitted offsets at the checked field's durable version.
pub(crate) fn mapped_edit(
    evaluator: &Evaluator,
    labels: &mut LabelDictionary,
    input: InputId,
    (base, changes): (u64, Vec<commonfabric_core_ir::collaborative::Change>),
) -> Result<(Run, u64), crate::protocol::ReasonClass> {
    use crate::protocol::ReasonClass;
    use commonfabric_core_exec::runtime::collaborative::TextWrite;
    use commonfabric_core_ir::collaborative::Edit;
    let world = evaluator.world;
    let address = world.inputs.get(&input).ok_or(ReasonClass::NotFound)?;
    let Value::Text(previous) = &*world.rows[&address.0].fields[&address.1].value else {
        return Err(ReasonClass::Invalid);
    };
    let history = world.text.get(address).ok_or(ReasonClass::Invalid)?;
    let prior = history
        .edits
        .get(
            base.checked_sub(history.floor)
                .ok_or(ReasonClass::Expired)? as usize..,
        )
        .ok_or(ReasonClass::Invalid)?;
    let units = previous.to_utf16();
    let len = prior.first().map_or(units.len() as u32, Edit::input_len);
    let edit = Edit::new(len, changes)
        .and_then(|e| prior.iter().try_fold(e, |e, p| e.map(p, false)))
        .map_err(|_| ReasonClass::Invalid)?;
    let next = Text::from_utf16(&edit.apply(&units).map_err(|_| ReasonClass::Invalid)?);
    let mut run = evaluator.text_run(input, next, labels)?;
    run.changes[0].text = Some(TextWrite::Edit(edit));
    Ok((run, history.version() + 1))
}
