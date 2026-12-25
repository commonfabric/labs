//! The session values that a run on the server leaves in the tab of its event.
//!
//! A browser can lack stored rows that a handler reads. A replay of the
//! handler on the browser's image could then write another value, or none
//! (CLIENT-54).

use super::*;
use crate::{
    Reference, RowKey, cfc,
    runtime::{Destination, Run},
};

/// Every session value that the committed run of one event wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionResult {
    pub event: Vec<u8>,
    /// The instance that holds the fields, if the handler called its verb.
    /// Otherwise the fields are those of the instance that got the event.
    pub called: Option<[u8; 32]>,
    /// The plan that declares the fields.
    pub plan: PlanHash,
    pub values: Vec<(FieldUse, views::Field)>,
}

/// Collects what `run` wrote to the session fields of `instance`. Returns
/// nothing if the handler cannot write a session field, or if a value cannot
/// leave the server and come back. The browser may have predicted the handler,
/// but the server does not know with which rows.
pub fn session_values(
    plan: &ExecutablePlan,
    handler: HandlerId,
    world: &World,
    run: &Run,
    instance: [u8; 32],
    partition: u32,
    labels: &LabelDictionary,
) -> Option<Vec<(FieldUse, views::Field)>> {
    let def = plan.handlers.get(&handler)?;
    if !writes_session(plan, def, world) {
        return None;
    }
    let mut values = PlanTable::new();
    for (slot, value) in written(plan, run, instance, partition) {
        values.insert(slot.clone(), pack(plan, &slot, value, labels).ok()??);
    }
    returned_fields(world, values, labels)
}

/// Adds the session fields of `instance` that `run` wrote to those that earlier
/// runs of the same event left in `fields`, for a server that keeps them for the
/// session. It leaves out a value that cannot be kept.
pub fn called_writes(
    plan: &ExecutablePlan,
    run: &Run,
    instance: [u8; 32],
    partition: u32,
    labels: &LabelDictionary,
    mut fields: PlanTable<FieldUse, views::Field>,
) -> Result<PlanTable<FieldUse, views::Field>, Refusal> {
    for (slot, value) in written(plan, run, instance, partition) {
        match pack(plan, &slot, value, labels)? {
            Some(value) => fields.insert(slot, value),
            None => fields.remove(&slot),
        };
    }
    Ok(fields)
}

/// The writes of `run` to the session fields of `instance`, in their order.
fn written<'a>(
    plan: &'a ExecutablePlan,
    run: &'a Run,
    instance: [u8; 32],
    partition: u32,
) -> impl Iterator<Item = (FieldUse, &'a Datum)> {
    run.changes.iter().filter_map(move |entry| {
        let RowChange::Set(key, field, value) = &entry.change else {
            return None;
        };
        let relation = &plan.relations[&key.relation];
        let held = relation.scope == Scope::PerSession
            && !relation.presence()
            && *key == session_key(instance, key.relation, partition);
        held.then(|| {
            let slot = FieldUse {
                relation: key.relation,
                field: *field,
            };
            (slot, value)
        })
    })
}

/// Returns nothing for a value whose packed form is not the whole value.
fn pack(
    plan: &ExecutablePlan,
    slot: &FieldUse,
    value: &Datum,
    labels: &LabelDictionary,
) -> Result<Option<views::Field>, Refusal> {
    let inner = match &*value.value {
        Value::Some(inner) => inner,
        _ => value,
    };
    // The packed form of a pattern reference has no bound inputs.
    if matches!(*inner.value, Value::Reference(Reference::Pattern { .. })) {
        return Ok(None);
    }
    let ty = &plan.relations[&slot.relation].fields[&slot.field].ty;
    let packed = views::Field::pack(plan, ty, value, labels)?;
    // A browser's own run creates the rows of a tab list, with other
    // identities than this run. The server keeps no such row.
    let of_tab = |id| plan.relations[id].scope == Scope::PerSession;
    let local = packed.references.values().any(of_tab);
    Ok((!local).then_some(packed))
}

/// The form of `fields` that a browser may hold. Returns nothing if the browser
/// could not restore the confidentiality of one of them.
pub fn returned_fields(
    world: &World,
    fields: PlanTable<FieldUse, views::Field>,
    labels: &LabelDictionary,
) -> Option<Vec<(FieldUse, views::Field)>> {
    let mut returned = Vec::with_capacity(fields.len());
    for (slot, mut packed) in fields {
        // The browser holds the value from now on, and cannot vouch for it. A
        // later event carries it without its label, so a value is returned only
        // if every read of the field adds the same confidentiality again.
        let declared = world.field_labels.get(&(slot.relation, slot.field))?;
        let declared = labels.resolve(declared).ok()?;
        for label in &mut packed.labels {
            label.integrity.clear();
            let mut clauses = label.confidentiality.iter();
            if !clauses.all(|clause| declared.confidentiality().contains(clause)) {
                return None;
            }
        }
        returned.push((slot, packed));
    }
    Some(returned)
}

type Fields = PlanTable<(RowKey, FieldId), Datum>;

/// Values that the server's run of a called verb left in an instance whose plan
/// this browser does not have. They wait for the first view of the instance.
pub(super) struct Unshown {
    ordinal: u64,
    space: Vec<u8>,
    partition: u32,
    /// The instance, its plan and the values, one for each field.
    left: SessionResult,
    /// The fields whose values a new session of the server does not have. The
    /// browser cannot send them before it has the plan.
    lost: PlanKeys<FieldUse>,
}

impl Unshown {
    /// Marks the start of a new session on the server.
    pub(super) fn reconnect(&mut self) {
        self.lost
            .extend(self.left.values.iter().map(|(slot, _)| slot.clone()));
    }
}

impl BrowserCore {
    /// Takes the values that the server's run left in the session fields of an
    /// instance whose verb the handler of `event` called.
    pub(super) fn called_session(
        &mut self,
        index: usize,
        plans: &PlanMap<PlanHash, Rc<InstalledPlan>>,
        result: SessionResult,
    ) -> Option<SessionOverlay> {
        let event = &self.pending[index];
        let (ordinal, space) = (event.ordinal, event.space.clone());
        let partition = self.snapshots[&event.subscription].policy.partition;
        if plans.contains_key(&result.plan) {
            return self.overlay(plans, ordinal, space, partition, &result);
        }
        let earlier = self.unshown.iter_mut().find(|unshown| {
            let left = &unshown.left;
            unshown.space == space && left.called == result.called && left.plan == result.plan
        });
        let Some(unshown) = earlier else {
            self.unshown.push(Unshown {
                ordinal,
                space,
                partition,
                left: result,
                lost: PlanKeys::new(),
            });
            return None;
        };
        // Outcomes arrive in the order of their events.
        unshown.ordinal = ordinal;
        for (slot, value) in result.values {
            unshown.lost.remove(&slot);
            unshown.left.values.retain(|(held, _)| *held != slot);
            unshown.left.values.push((slot, value));
        }
        None
    }

    /// Makes the values of instances final whose plan has arrived.
    pub(super) fn adopt_unshown(&mut self, plans: &PlanMap<PlanHash, Rc<InstalledPlan>>) {
        for unshown in std::mem::take(&mut self.unshown) {
            if !plans.contains_key(&unshown.left.plan) {
                self.unshown.push(unshown);
                continue;
            }
            let (ordinal, partition) = (unshown.ordinal, unshown.partition);
            if let Some(overlay) =
                self.overlay(plans, ordinal, unshown.space, partition, &unshown.left)
            {
                self.finalize(overlay);
            }
        }
    }

    fn overlay(
        &mut self,
        plans: &PlanMap<PlanHash, Rc<InstalledPlan>>,
        ordinal: u64,
        space: Vec<u8>,
        partition: u32,
        result: &SessionResult,
    ) -> Option<SessionOverlay> {
        let plan = plans[&result.plan].verified();
        let instance = result.called?;
        let edits = result.restore(&plan, instance, partition, &mut self.labels);
        Some(SessionOverlay {
            ordinal,
            space,
            instance: instance.to_vec(),
            plan: result.plan,
            edits: edits.ok()?,
            returned: true,
            uncertain: Default::default(),
        })
    }

    /// The session fields that a handler can read through the verbs of other
    /// instances whose values this browser holds. The server runs those verbs,
    /// and the event carries the values, defaults included (CLIENT-53). A value
    /// whose confidentiality the server could not add again stays here, and the
    /// event says so if the server may hold an older one. It also names the
    /// values that only an earlier session of the server had.
    ///
    /// `named` has the instances that the handler can call, if this browser knows
    /// them. The second result has the values of the other instances, whose verbs
    /// it can only call if one in `named` passes the call on.
    pub(super) fn called_fields(
        &mut self,
        space: &[u8],
        policy: &BrowserPolicy,
        plan: PlanHash,
        handler: HandlerId,
        named: Option<Vec<[u8; 32]>>,
    ) -> Result<(Fields, Vec<SpareValue>), Refusal> {
        // Each instance with its plan, and the subscription that shows it as a page.
        let mut holders = Vec::<([u8; 32], PlanHash, Option<u32>)>::new();
        let mut hold = |instance, plan, page| {
            if !holders
                .iter()
                .any(|held| (held.0, held.1) == (instance, plan))
            {
                holders.push((instance, plan, page));
            }
        };
        for (&id, snapshot) in &self.snapshots {
            let request = &snapshot.request;
            if request.space == space
                && let Ok(instance) = request.instance.as_slice().try_into()
            {
                hold(instance, request.plan, Some(id));
            }
        }
        for (member, &hash) in &policy.members {
            hold(*member.as_bytes(), hash, None);
        }
        for state in self.session_local.iter().filter(|s| s.space == space) {
            if let Ok(instance) = state.instance.as_slice().try_into() {
                hold(instance, state.plan, None);
            }
        }
        let (called, onward) =
            self.called_reads(plan, handler, holders.iter().map(|held| held.1).collect());
        // An instance whose plan is not here can export the verb of another one.
        let direct = named.as_ref().is_some_and(|named| {
            named.iter().all(|named| {
                let mut known = false;
                for (instance, hash, _) in &holders {
                    if instance == named {
                        known = self.plans.contains_key(hash) && !onward.contains(hash);
                        if !known {
                            break;
                        }
                    }
                }
                known
            })
        });
        // Names a field whose value this browser may not send.
        let lacking = Datum::new(
            Value::Reason(UnavailableReason::Refused),
            self.labels.public(),
        );
        let mut carried = PlanTable::new();
        let (mut edits, mut defaults) = (vec![], vec![]);
        for (instance, hash, page) in holders {
            let needed = named.as_ref().is_some_and(|n| n.contains(&instance));
            let read = called.iter().any(|(of, _)| *of == hash);
            if !read || direct && !needed && page.is_some() {
                continue;
            }
            let page = page.map(|id| self.page_world(id)).transpose()?;
            let here = |id| {
                let shown = self.snapshots.get(&id);
                shown.is_some_and(|shown| shown.request.space == space)
            };
            let painted = || self.trees.drawn(hash, &instance, here);
            let world = page.as_ref().or_else(painted);
            let edited = edited(&self.session_local, &self.pending, (space, &instance, hash));
            // Somebody can have changed the reference since the page showed it.
            // The server then refuses the event if the instance is drawn here. For
            // any other instance, the event names the values that this browser
            // holds.
            if direct && !needed && (world.is_some() || edited.is_empty()) {
                continue;
            }
            let plan = self.plans[&hash].clone();
            let plan = plan.verified();
            for (of, slot) in &called {
                if *of != hash {
                    continue;
                }
                let key = session_key(instance, slot.relation, policy.partition);
                let ty = &plan.relations[&slot.relation].fields[&slot.field].ty;
                // A painted page can lack the latest edit.
                let mut latest = edited.iter().rev();
                let edit = latest.find_map(|(edit, returned)| match &edit.change {
                    RowChange::Set(row, field, value) if *row == key && *field == slot.field => {
                        Some((value, *returned))
                    }
                    _ => None,
                });
                let held = edit.map(|(value, _)| value).or_else(|| {
                    let row = world?.rows.get(&key)?;
                    row.fields.get(&slot.field)
                });
                let at = (slot.relation, slot.field);
                let value = match world {
                    Some(world) => cfc::project_field(world, at, ty, held, &mut self.labels).ok(),
                    None => held.cloned(),
                };
                let declared = world.and_then(|w| w.field_labels.get(&at));
                let returned = edit.is_some_and(|(_, returned)| returned);
                let value =
                    value.filter(|value| returned || redeclared(value, declared, &self.labels));
                let Some(mut value) = value else {
                    if edit.is_some() {
                        carried.insert((key, slot.field), lacking.clone());
                    }
                    continue;
                };
                field_payload(&plan, ty, &mut value, &mut self.labels)?;
                if needed || direct {
                    let value = if needed { value } else { lacking.clone() };
                    carried.insert((key, slot.field), value);
                    continue;
                }
                let spare = match edit {
                    Some(_) => &mut edits,
                    None => &mut defaults,
                };
                spare.push(SpareValue {
                    row: key,
                    field: slot.field,
                    value,
                    drawn: world.is_some(),
                });
            }
        }
        for unshown in self.unshown.iter().filter(|left| left.space == space) {
            let Some(instance) = unshown.left.called else {
                continue;
            };
            for slot in &unshown.lost {
                let key = session_key(instance, slot.relation, unshown.partition);
                carried.insert((key, slot.field), lacking.clone());
            }
        }
        Ok((carried, edits))
    }

    /// The session fields of each plan in `held` that the verbs which a handler
    /// calls can read, directly or through further calls. This browser can lack
    /// the inputs of a called instance, so a field that a parameter of the verb
    /// could stand for counts as read. The second result has the plans that can
    /// pass a call on to another instance.
    fn called_reads(
        &self,
        plan: PlanHash,
        handler: HandlerId,
        held: Vec<PlanHash>,
    ) -> (Vec<(PlanHash, FieldUse)>, Vec<PlanHash>) {
        let mut called = vec![];
        let delegates = |hash: &&PlanHash| {
            let plan = self.plans.get(*hash);
            plan.is_some_and(|plan| plan.verified().interface.delegate.is_some())
        };
        let mut onward: Vec<_> = held.iter().filter(delegates).copied().collect();
        let mut seen = vec![];
        let mut pending = vec![(plan, handler, false)];
        while let Some((hash, id, sent)) = pending.pop() {
            if seen.contains(&(hash, id, sent)) {
                continue;
            }
            seen.push((hash, id, sent));
            let Some(reader) = self.plans.get(&hash) else {
                continue;
            };
            let reader = reader.verified();
            let def = &reader.handlers[&id];
            if sent {
                let reads = &def.effects.reads;
                for (&relation, def) in &reader.relations {
                    if def.scope != Scope::PerSession || def.presence() {
                        continue;
                    }
                    for &field in def.fields.keys() {
                        let slot = FieldUse { relation, field };
                        let mut columns = reads.through_parameters.values();
                        let read =
                            reads.fields.contains(&slot) || columns.any(|c| c.contains(&field));
                        if read && !called.contains(&(hash, slot.clone())) {
                            called.push((hash, slot));
                        }
                    }
                }
                if calls_member(&reader, id) {
                    onward.push(hash);
                }
            }
            for target in &def.effects.sends {
                let EventTarget::Member { interface, verb } = *target else {
                    continue;
                };
                for &member in &held {
                    if let Some(provider) = self.plans.get(&member)
                        && let Some(id) =
                            called_verb(&reader, interface, verb, &provider.verified())
                    {
                        pending.push((member, id, true));
                    }
                }
            }
        }
        (called, onward)
    }
}

/// The edits of the session fields of one instance, given with its space and
/// plan, that this browser has settled and sent. The latest is last. Each says
/// whether the server's run wrote it.
fn edited<'a>(
    settled: &'a [SessionOverlay],
    sent: &'a [Pending],
    (space, instance, plan): (&[u8], &[u8; 32], PlanHash),
) -> Vec<(&'a Staged, bool)> {
    let mut found = vec![];
    for state in settled {
        if state.space == space && state.instance == instance && state.plan == plan {
            found.extend(state.edits.iter().map(|edit| (edit, state.returned)));
        }
    }
    for event in sent {
        if event.space == space && event.instance == instance && event.plan == plan {
            found.extend(event.edits.iter().map(|edit| (edit, false)));
        }
    }
    found
}

/// Whether the handler can call the verb of an instance that a reference names.
pub(super) fn calls_member(plan: &ExecutablePlan, handler: HandlerId) -> bool {
    let mut targets = plan.handlers[&handler].effects.sends.iter();
    targets.any(|target| matches!(target, EventTarget::Member { .. }))
}

/// The handler of `provider` that a call of the verb can run, by the name of the
/// export. The server checks the types and the policies of the call.
fn called_verb(
    reader: &ExecutablePlan,
    interface: InterfaceId,
    verb: VerbId,
    provider: &ExecutablePlan,
) -> Option<HandlerId> {
    let contract = reader.interface.requires.get(&interface)?;
    let mut name = &contract.verbs.get(&verb)?.name;
    // The provider can name the export of a contract that it declares itself.
    if let Some(provided) = provider.interface.provides.get(&interface) {
        let mut verbs = provided.verbs.values();
        name = verbs
            .find(|verb| verb.name.accepts(name))
            .map_or(name, |verb| &verb.name);
    }
    let mut exports = provider.interface.verbs.values();
    Some(exports.find(|export| export.name.accepts(name))?.handler)
}

/// Whether a read of a field with the label `declared` adds the confidentiality
/// of `value` again.
fn redeclared(value: &Datum, declared: Option<&TimedLabel>, labels: &LabelDictionary) -> bool {
    let held = declared.and_then(|label| labels.resolve(label).ok());
    labels.resolve(&value.label).is_ok_and(|label| {
        let mut clauses = label.confidentiality().iter();
        clauses.all(|clause| held.is_some_and(|held| held.confidentiality().contains(clause)))
    }) && value
        .children()
        .all(|child| redeclared(child, declared, labels))
}

impl SessionResult {
    /// Restores the writes under the keys that this browser uses for them.
    pub(super) fn restore(
        &self,
        plan: &ExecutablePlan,
        owner: [u8; 32],
        partition: u32,
        labels: &mut LabelDictionary,
    ) -> Result<Vec<Staged>, Refusal> {
        let mut edits = Vec::with_capacity(self.values.len());
        for (slot, value) in &self.values {
            let field = plan
                .relations
                .get(&slot.relation)
                .filter(|def| def.scope == Scope::PerSession && !def.presence())
                .and_then(|def| def.fields.get(&slot.field))
                .ok_or(Refusal::InvalidInput)?;
            let value = value.restore(plan, &field.ty, labels)?;
            let key = session_key(owner, slot.relation, partition);
            edits.push(Staged {
                bound_verbs: Default::default(),
                text: None,
                label: labels.public(),
                destination: Destination::Field(slot.relation, slot.field),
                site: InstructionSite {
                    function: FunctionId(0),
                    block_path: vec![],
                    instruction: 0,
                },
                change: RowChange::Set(key, slot.field, value),
            });
        }
        Ok(edits)
    }

    /// Whether `edit` writes a field that the server's run decides.
    pub(super) fn replaces(
        plan: &ExecutablePlan,
        edit: &Staged,
        owner: [u8; 32],
        partition: u32,
    ) -> bool {
        matches!(&edit.change, RowChange::Set(key, ..) if {
            let relation = &plan.relations[&key.relation];
            relation.scope == Scope::PerSession
                && !relation.presence()
                && *key == session_key(owner, key.relation, partition)
        })
    }
}
