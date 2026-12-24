//! The session values that a run on the server leaves in the tab of its event.
//!
//! A browser can lack stored rows that a handler reads. A replay of the
//! handler on the browser's image could then write another value, or none
//! (CLIENT-54).

use super::*;
use crate::{
    Reference, RowKey, VerifiedPlan, cfc,
    runtime::{Destination, Run},
};

/// Every session value that the committed run of one event wrote.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionResult {
    pub event: Vec<u8>,
    /// The instance that holds the fields. A handler can call the verb of
    /// another one.
    pub instance: [u8; 32],
    /// The plan that declares the fields.
    pub plan: PlanHash,
    pub values: Vec<(FieldUse, views::Field)>,
}

/// Whether the browser runs the handler on values that it holds.
fn predicts(plan: &ExecutablePlan, id: HandlerId) -> bool {
    fn bound(node: &TemplateNode, id: HandlerId) -> bool {
        let (events, children) = match node {
            TemplateNode::Element {
                events, children, ..
            }
            | TemplateNode::Component {
                events, children, ..
            } => (Some(events), children.as_slice()),
            TemplateNode::Guest { events, .. } => (Some(events), &[][..]),
            TemplateNode::Fragment { children } => (None, children.as_slice()),
            _ => return false,
        };
        events.is_some_and(|events| {
            events.values().any(|event| {
                matches!(event.target, EventBindingTarget::Handler { handler } if handler == id)
                    && matches!(event.prediction, Prediction::Predict { .. })
            })
        }) || children.iter().any(|child| bound(child, id))
    }
    let effects = &plan.handlers[&id].effects;
    // Only a handler that writes through its parameters is predicted.
    !effects.writes_through_parameters.is_empty()
        && plan.templates.values().any(|t| bound(&t.root, id))
}

/// Collects what `run` wrote to the session fields of `instance`. Returns
/// nothing if the browser predicts the handler, if the handler cannot write a
/// session field, or if a value cannot leave the server and come back.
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
    if !writes_session(plan, def, world) || predicts(plan, handler) {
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
    partition: u32,
    values: PlanTable<FieldUse, views::Field>,
    /// The fields whose values a new session of the server does not have. The
    /// browser cannot send them before it has the plan.
    lost: PlanKeys<FieldUse>,
}

impl Unshown {
    /// Marks the start of a new session on the server.
    pub(super) fn reconnect(&mut self) {
        self.lost.extend(self.values.keys().cloned());
    }
}

/// The space, the instance and the plan that declares the fields.
pub(super) type Holder = (Vec<u8>, [u8; 32], PlanHash);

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
        let holder = (space, result.instance, result.plan);
        let unshown = self.unshown.entry(holder).or_insert(Unshown {
            ordinal,
            partition,
            values: PlanTable::new(),
            lost: PlanKeys::new(),
        });
        // Outcomes arrive in the order of their events.
        unshown.ordinal = ordinal;
        for (slot, value) in result.values {
            unshown.lost.remove(&slot);
            unshown.values.insert(slot, value);
        }
        None
    }

    /// Makes the values of instances final whose plan has arrived.
    pub(super) fn adopt_unshown(&mut self, plans: &PlanMap<PlanHash, Rc<InstalledPlan>>) {
        for (holder, unshown) in std::mem::take(&mut self.unshown) {
            if !plans.contains_key(&holder.2) {
                self.unshown.insert(holder, unshown);
                continue;
            }
            let (space, instance, plan) = holder;
            let result = SessionResult {
                event: vec![],
                instance,
                plan,
                values: unshown.values.into_iter().collect(),
            };
            let (ordinal, partition) = (unshown.ordinal, unshown.partition);
            if let Some(overlay) = self.overlay(plans, ordinal, space, partition, &result) {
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
        let edits = result.restore(&plan, result.instance, partition, &mut self.labels);
        Some(SessionOverlay {
            ordinal,
            space,
            instance: result.instance.to_vec(),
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
        let mut holders = PlanTable::<([u8; 32], PlanHash), Option<u32>>::new();
        for state in self.session_local.iter().filter(|s| s.space == space) {
            if let Ok(instance) = state.instance.as_slice().try_into() {
                holders.insert((instance, state.plan), None);
            }
        }
        for (member, &hash) in &policy.members {
            holders.insert((*member.as_bytes(), hash), None);
        }
        for (&id, snapshot) in &self.snapshots {
            let request = &snapshot.request;
            if request.space == space
                && let Ok(instance) = request.instance.as_slice().try_into()
            {
                holders.insert((instance, request.plan), Some(id));
            }
        }
        let (called, onward) =
            self.called_reads(plan, handler, holders.keys().map(|h| h.1).collect());
        // An instance whose plan is not here can export the verb of another one.
        let direct = named.as_ref().is_some_and(|named| {
            named.iter().all(|named| {
                let plans = holders.keys().filter(|(held, _)| held == named);
                let mut plans = plans.map(|(_, hash)| hash).peekable();
                plans.peek().is_some()
                    && plans.all(|hash| self.plans.contains_key(hash) && !onward.contains(hash))
            })
        });
        let is_named = |instance: &[u8; 32]| {
            let named = named.as_ref();
            named.is_some_and(|named| named.contains(instance))
        };
        let pages = self.snapshots.iter();
        let pages = pages.filter(|(_, shown)| shown.request.space == space);
        let pages: PlanSet<u32> = pages.map(|(&id, _)| id).collect();
        // The person can have changed the reference since the page showed it. The
        // server then refuses the event if the instance is drawn here. For any
        // other instance, the event names the values that this browser holds.
        let painted = self.trees.instances(|id| pages.contains(&id));
        let mut unseen = PlanSet::new();
        let settled = self.session_local.iter();
        let settled = settled.map(|s| (&s.space, &s.instance, s.plan));
        let sent = self.pending.iter().map(|e| (&e.space, &e.instance, e.plan));
        for (from, instance, plan) in settled.chain(sent) {
            if from == space && !painted.contains(&(plan, instance)) {
                unseen.insert((plan, instance.clone()));
            }
        }
        let mut carried = PlanTable::new();
        let (mut edits, mut defaults) = (vec![], vec![]);
        for ((instance, hash), page) in holders {
            let needed = is_named(&instance);
            let shown = page.is_some() || !unseen.contains(&(hash, instance.to_vec()));
            if direct && !needed && shown {
                continue;
            }
            let Some(reads) = called.get(&hash).filter(|reads| !reads.is_empty()) else {
                continue;
            };
            let page = match page {
                Some(id) => {
                    let request = self.snapshots[&id].request.clone();
                    let policy = self.delivery_policy(id)?;
                    Some(self.world(&request, &policy)?)
                }
                None => None,
            };
            let world = page
                .as_ref()
                .or(self.trees.drawn(hash, &instance, |id| pages.contains(&id)));
            let drawn = world.is_some();
            // The latest edit of each field, which a painted page can lack.
            let settled = self
                .session_local
                .iter()
                .map(|s| (&s.space, &s.instance, s.plan, &s.edits, s.returned));
            let sent = self
                .pending
                .iter()
                .map(|e| (&e.space, &e.instance, e.plan, &e.edits, false));
            let mut edited = PlanTable::new();
            for (from, owner, plan, edits, returned) in settled.chain(sent) {
                if from != space || *owner != instance || plan != hash {
                    continue;
                }
                for edit in edits {
                    if let RowChange::Set(key, field, value) = &edit.change {
                        edited.insert((key.clone(), *field), (value.clone(), returned));
                    }
                }
            }
            let plan = self.plans[&hash].clone();
            let plan = plan.verified();
            let mut fields = Fields::new();
            let mut withheld = Fields::new();
            for slot in reads {
                let key = session_key(instance, slot.relation, policy.partition);
                let ty = &plan.relations[&slot.relation].fields[&slot.field].ty;
                let at = (key.clone(), slot.field);
                let edit = edited.get(&at);
                let held = edit.map(|(value, _)| value).or_else(|| {
                    let row = world?.rows.get(&key)?;
                    row.fields.get(&slot.field)
                });
                let value = match world {
                    Some(world) => {
                        let field = (slot.relation, slot.field);
                        cfc::project_field(world, field, ty, held, &mut self.labels).ok()
                    }
                    None => held.cloned(),
                };
                let declared = world.and_then(|w| w.field_labels.get(&(slot.relation, slot.field)));
                let returned = edit.is_some_and(|(_, returned)| *returned);
                if let Some(value) = value
                    && (returned || redeclared(&value, declared, &self.labels))
                {
                    fields.insert(at, value);
                } else if edit.is_some() {
                    let reason = Value::Reason(UnavailableReason::Refused);
                    withheld.insert(at, Datum::new(reason, self.labels.public()));
                }
            }
            let fields = session_payload(&plan, fields, &mut self.labels)?;
            carried.extend(withheld);
            if needed {
                carried.extend(fields);
                continue;
            }
            if direct {
                let reason = Value::Reason(UnavailableReason::Refused);
                let lacking = Datum::new(reason, self.labels.public());
                carried.extend(fields.into_keys().map(|at| (at, lacking.clone())));
                continue;
            }
            for (at, value) in fields {
                let spare = if edited.contains_key(&at) {
                    &mut edits
                } else {
                    &mut defaults
                };
                let (row, field) = at;
                spare.push(SpareValue {
                    row,
                    field,
                    value,
                    drawn,
                });
            }
        }
        edits.append(&mut defaults);
        // Which of these fields the verbs read is not known without the plan.
        // The server refuses the event if they read one.
        for ((of, instance, _), unshown) in &self.unshown {
            if of != space {
                continue;
            }
            for slot in &unshown.lost {
                let key = session_key(*instance, slot.relation, unshown.partition);
                let reason = Value::Reason(UnavailableReason::Refused);
                let value = Datum::new(reason, self.labels.public());
                carried.insert((key, slot.field), value);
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
        held: PlanSet<PlanHash>,
    ) -> (PlanTable<PlanHash, PlanKeys<FieldUse>>, PlanSet<PlanHash>) {
        let mut called = PlanTable::<PlanHash, PlanKeys<FieldUse>>::new();
        let delegates = |hash: &&PlanHash| {
            let plan = self.plans.get(*hash);
            plan.is_some_and(|plan| plan.verified().interface.delegate.is_some())
        };
        let mut onward: PlanSet<_> = held.iter().filter(delegates).copied().collect();
        let mut seen = PlanSet::new();
        let mut pending = vec![(plan, handler, false)];
        while let Some((hash, id, sent)) = pending.pop() {
            if !seen.insert((hash, id, sent)) {
                continue;
            }
            let Some(reader) = self.plans.get(&hash) else {
                continue;
            };
            let reader = reader.verified();
            let def = &reader.handlers[&id];
            if sent {
                let reads = &def.effects.reads;
                let slots = reader.relations.iter().flat_map(|(&relation, def)| {
                    let own = def.scope == Scope::PerSession && !def.presence();
                    let fields = own.then_some(def.fields.keys());
                    let fields = fields.into_iter().flatten();
                    fields.map(move |&field| FieldUse { relation, field })
                });
                let slots = slots.filter(|slot| {
                    let mut columns = reads.through_parameters.values();
                    reads.fields.contains(slot) || columns.any(|c| c.contains(&slot.field))
                });
                called.entry(hash).or_default().extend(slots);
                if calls_member(&reader, id) {
                    onward.insert(hash);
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

/// Whether the handler can call the verb of an instance that a reference names.
pub(super) fn calls_member(plan: &ExecutablePlan, handler: HandlerId) -> bool {
    let mut targets = plan.handlers[&handler].effects.sends.iter();
    targets.any(|target| matches!(target, EventTarget::Member { .. }))
}

/// The handler of `provider` that a call of the verb can run. A caller finds the
/// verb of an instance that a reference names by the name of the export.
fn called_verb(
    reader: &VerifiedPlan,
    interface: InterfaceId,
    verb: VerbId,
    provider: &VerifiedPlan,
) -> Option<HandlerId> {
    if let Ok(id) = reader.member_verb(interface, verb, provider) {
        return Some(id);
    }
    let name = &reader
        .interface
        .requires
        .get(&interface)?
        .verbs
        .get(&verb)?
        .name;
    let mut exports = provider.interface.verbs.iter();
    let (&export, _) = exports.find(|(_, export)| export.name.accepts(name))?;
    let mut handlers = provider.handlers.iter();
    let (&id, _) = handlers.find(|(_, def)| def.exported_verb == Some(export))?;
    Some(id)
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
