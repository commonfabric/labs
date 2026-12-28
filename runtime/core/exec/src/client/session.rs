//! The session values that a run on the server leaves in the tab of its event.
//!
//! A browser can lack stored rows that a handler reads. A replay of the
//! handler on the browser's image could then write another value, or none
//! (CLIENT-54).

use super::*;
use crate::{
    Reference, RowKey,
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

/// Values that the server's run of a called verb left in an instance. They wait
/// for its plan, which this browser can lack until it first shows the instance.
pub(super) struct Unshown {
    ordinal: u64,
    space: Vec<u8>,
    partition: u32,
    left: SessionResult,
    /// A new session of the server does not have the values, and the browser
    /// cannot send them before it has the plan.
    pub lost: bool,
}

impl BrowserCore {
    /// Takes the values that the server's run left in the session fields of an
    /// instance whose verb the handler of a pending event called.
    pub(super) fn called_session(&mut self, index: usize, left: SessionResult) {
        let event = &self.pending[index];
        // Outcomes arrive in the order of their events.
        self.unshown.retain_mut(|earlier| {
            let held = &mut earlier.left;
            if earlier.space == event.space && held.called == left.called && held.plan == left.plan
            {
                held.values
                    .retain(|(held, _)| left.values.iter().all(|(slot, _)| slot != held));
            }
            !held.values.is_empty()
        });
        self.unshown.push(Unshown {
            ordinal: event.ordinal,
            space: event.space.clone(),
            partition: self.snapshots[&event.subscription].policy.partition,
            left,
            lost: false,
        });
    }

    /// Makes the values of instances final whose plan is here.
    pub(super) fn adopt_unshown(&mut self, plans: &PlanMap<PlanHash, SharedPlan>) {
        for unshown in std::mem::take(&mut self.unshown) {
            let left = &unshown.left;
            let Some(plan) = plans.get(&left.plan) else {
                self.unshown.push(unshown);
                continue;
            };
            let plan = plan.verified();
            if let Some(instance) = left.called
                && let Ok(edits) =
                    left.restore(&plan, instance, unshown.partition, &mut self.labels)
            {
                self.finalize(SessionOverlay {
                    ordinal: unshown.ordinal,
                    space: unshown.space,
                    instance: instance.to_vec(),
                    plan: left.plan,
                    edits,
                    returned: true,
                    uncertain: Default::default(),
                });
            }
        }
    }

    /// The session fields that this tab has changed and that a verb of their
    /// instance can read. The server runs the verbs that a handler calls, and the
    /// event names these fields (CLIENT-53). `run` is this browser's run of the
    /// handler, if it could make one. A field has its value if the server may have
    /// it and the run called the instance. All have theirs if this browser cannot
    /// know the called instances: without a run, after one that read stored values,
    /// or if a called instance can pass the call on.
    pub(super) fn called_fields(
        &mut self,
        space: &[u8],
        policy: &BrowserPolicy,
        run: Option<Run>,
    ) -> Result<SessionFields, Refusal> {
        let mut called = vec![];
        let mut known = false;
        if let Some(run) = run
            && run.result.is_ok()
        {
            // This browser can lack what the run read from the space, and then
            // the run used a default.
            known = !run.observations.stored;
            for entry in &run.changes {
                if let RowChange::SendMember(target, ..) = &entry.change
                    && let Value::Reference(Reference::Handle(id)) = &*target.value
                {
                    called.push(*id.as_bytes());
                    let plan = policy.members.get(id);
                    known &= plan.is_some_and(|plan| {
                        self.plans.get(plan).is_some_and(|plan| {
                            let plan = plan.verified();
                            let mut verbs = plan.interface.verbs.values();
                            plan.interface.delegate.is_none()
                                && !verbs.any(|verb| calls_member(&plan, verb.handler))
                        })
                    });
                }
            }
        }
        let mut edits = vec![];
        let mut collect =
            |ordinal, of: &[u8], instance: &[u8], plan, entries: &[Staged], returned| {
                if of == space
                    && let Ok(instance) = <[u8; 32]>::try_from(instance)
                {
                    for entry in entries {
                        if let RowChange::Set(row, field, value) = &entry.change
                            && *row == session_key(instance, row.relation, policy.partition)
                        {
                            let slot = (row.clone(), *field);
                            edits.push((ordinal, instance, plan, slot, value.clone(), returned));
                        }
                    }
                }
            };
        for state in &self.session_local {
            let (space, instance) = (&state.space, &state.instance);
            collect(
                state.ordinal,
                space,
                instance,
                state.plan,
                &state.edits,
                state.returned,
            );
        }
        for event in &self.pending {
            let (space, instance) = (&event.space, &event.instance);
            collect(
                event.ordinal,
                space,
                instance,
                event.plan,
                &event.edits,
                false,
            );
        }
        // Names a field without its value.
        let lacking = Datum::new(
            Value::Reason(UnavailableReason::Refused),
            self.labels.public(),
        );
        let mut fields = SessionFields::new();
        // An earlier event can still be pending after the person types
        // again. Keep writes of the same run in their original order.
        edits.sort_by_key(|edit| edit.0);
        for (_, instance, hash, slot, mut value, returned) in edits {
            let Some(plan) = self.plans.get(&hash).cloned() else {
                continue;
            };
            let plan = plan.verified();
            let (relation, field) = (slot.0.relation, slot.1);
            let mut verbs = plan.interface.verbs.values();
            if !verbs.any(|verb| {
                let reads = &plan.handlers[&verb.handler].effects.reads;
                let mut columns = reads.through_parameters.values();
                // This browser can lack the inputs of the instance, so a parameter
                // could stand for any relation.
                reads.fields.contains(&FieldUse { relation, field })
                    || columns.any(|fields| fields.contains(&field))
            }) {
                continue;
            }
            if (!known || called.contains(&instance))
                && (returned || self.redeclared(space, instance, hash, &slot, &value)?)
            {
                let ty = &plan.relations[&relation].fields[&field].ty;
                field_payload(&plan, ty, &mut value, &mut self.labels)?;
            } else {
                value = lacking.clone();
            }
            fields.insert(slot, value);
        }
        for unshown in &self.unshown {
            let left = &unshown.left;
            if unshown.lost
                && unshown.space == space
                && let Some(instance) = left.called
            {
                for (slot, _) in &left.values {
                    let key = session_key(instance, slot.relation, unshown.partition);
                    fields.insert((key, slot.field), lacking.clone());
                }
            }
        }
        Ok(fields)
    }

    /// Whether a read of a field on the server adds the confidentiality of
    /// `value` again. A value with none needs no page that declares the field.
    fn redeclared(
        &mut self,
        space: &[u8],
        instance: [u8; 32],
        plan: PlanHash,
        (row, field): &(RowKey, FieldId),
        value: &Datum,
    ) -> Result<bool, Refusal> {
        let needed = views::joined(value, &self.labels)?.confidentiality;
        if needed.is_empty() {
            return Ok(true);
        }
        let shown = |id: u32| {
            let shown = self.snapshots.get(&id);
            shown.is_some_and(|shown| shown.request.space == space)
        };
        let page = self.snapshots.iter().find(|(_, shown)| {
            let request = &shown.request;
            request.space == space && request.instance == instance && request.plan == plan
        });
        let at = (row.relation, *field);
        let declared = match (self.trees.drawn(plan, &instance, shown), page) {
            (Some(world), _) => world.field_labels.get(&at).cloned(),
            (None, Some((&id, _))) => self.page_world(id)?.field_labels.get(&at).cloned(),
            _ => None,
        };
        let Some(declared) = declared else {
            return Ok(false);
        };
        let declared = self.labels.resolve(&declared);
        Ok(declared.is_ok_and(|declared| {
            let mut clauses = needed.iter();
            clauses.all(|clause| declared.confidentiality().contains(clause))
        }))
    }
}

/// Whether the handler can call the verb of an instance that a reference names.
pub(super) fn calls_member(plan: &ExecutablePlan, handler: HandlerId) -> bool {
    let mut targets = plan.handlers[&handler].effects.sends.iter();
    targets.any(|target| matches!(target, EventTarget::Member { .. }))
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
