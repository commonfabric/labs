//! Presses that wait for the answer to an earlier one (CLIENT-141).
//!
//! An event that has no answer yet can change a field of the tab. The page
//! does not show the new value before the answer. A press that uses the field
//! would therefore use its old value.

use super::*;
use crate::RowKey;

/// Where a person pressed: the mounted instance, and the event in its template.
pub(super) type Control = (InstanceRef, u32);

/// A press that is no event yet. The host makes the same gesture again when
/// the presses before it have their answers.
pub(super) struct Waiting {
    pub id: Vec<u8>,
    pub subscription: u32,
    pub space: Vec<u8>,
    pub instance: Vec<u8>,
    pub plan: PlanHash,
    pub number: u32,
    pub control: Control,

    /// The arguments that the page showed.
    pub fields: PlanTable<u32, Datum>,

    /// Those that the page computed from a field that can still change.
    pub open: PlanKeys<u32>,

    /// The value that the control showed, if it can still change.
    pub shown: Option<Datum>,

    /// The fields of the tab at the time of the press.
    pub values: Values,

    /// The fields of the tab that it uses.
    pub uses: PlanKeys<FieldUse>,

    /// The fields of the tab that its handler can change.
    pub writes: PlanKeys<FieldUse>,
    pub handler: Option<HandlerId>,

    /// The presses that this one waits for.
    pub earlier: Vec<Vec<u8>>,

    /// The earlier press that this one repeats.
    pub repeats: Option<Vec<u8>>,

    /// Whether the press that it repeats was refused.
    pub over: bool,
}

/// What the host learns about a press that waits.
pub struct Wait {
    pub subscription: u32,

    /// Names the press when the host makes the gesture again.
    pub number: u32,

    /// The identifier of the event that the press can still make.
    pub id: Vec<u8>,

    /// Whether the person made one of the earlier presses in the same way.
    pub repeats: bool,

    /// The earlier presses, by the identifiers of their events.
    pub earlier: Vec<Vec<u8>>,
}

impl Waiting {
    /// Follows what an answer did to the values that the press uses.
    pub fn follow(&mut self, answered: &SessionOverlay) {
        if answered.ordinal >= u64::from(self.number)
            || (&answered.space, &answered.instance, answered.plan)
                != (&self.space, &self.instance, self.plan)
        {
            return;
        }
        for edit in &answered.edits {
            if let RowChange::Set(key, field, value) = &edit.change
                && let Some(kept) = self.values.get_mut(&(key.clone(), *field))
                && kept.0 < answered.ordinal
            {
                *kept = (answered.ordinal, value.clone());
            }
        }
    }

    /// Gives `world` the values at the time of the press for the fields that
    /// the person has set since.
    pub fn restore(
        &self,
        world: &mut World,
        local: &[SessionOverlay],
        request: &BrowserSubscription,
    ) {
        for ((key, field), (_, value)) in &self.values {
            if set_at(local, request, key, *field) > u64::from(self.number)
                && let Some(row) = world.rows.get_mut(key)
            {
                row.fields.insert(*field, value.clone());
            }
        }
    }
}

/// The values of the tab's own fields, each with the number of the gesture that
/// set it. The number is zero for a value that no gesture of this page set.
pub(super) type Values = PlanTable<(RowKey, FieldId), (u64, Datum)>;

/// The number of the last gesture that gave the field its value.
fn set_at(
    local: &[SessionOverlay],
    request: &BrowserSubscription,
    key: &RowKey,
    field: FieldId,
) -> u64 {
    let sets = |edit: &Staged| matches!(&edit.change, RowChange::Set(row, set, _) if row == key && *set == field);
    (local.iter())
        .filter(|edits| edits.belongs(request) && edits.edits.iter().any(sets))
        .map(|edits| edits.ordinal)
        .max()
        .unwrap_or(0)
}

/// Returns the values that `world` has for the tab's own fields.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(super) fn tab_values(
    plan: &ExecutablePlan,
    world: &World,
    local: &[SessionOverlay],
    request: &BrowserSubscription,
) -> Values {
    let own = |row: &RowKey| {
        (plan.relations.get(&row.relation))
            .is_some_and(|def| def.scope == Scope::PerSession && !def.presence())
    };
    (world.inputs.values())
        .filter(|(row, _)| own(row))
        .filter_map(|(row, field)| {
            let value = world.rows.get(row)?.fields.get(field)?.clone();
            let set = set_at(local, request, row, *field);
            Some(((row.clone(), *field), (set, value)))
        })
        .collect()
}

/// What a press uses of the tab.
pub(super) struct Press<'a> {
    pub request: &'a BrowserSubscription,
    pub number: u32,
    /// The fields from which the page computed what the press sends.
    pub shown: &'a PlanKeys<FieldUse>,
    /// The fields that its handler reads.
    pub read: &'a PlanKeys<FieldUse>,
    /// The fields of the tab that its handler can change.
    pub writes: &'a PlanKeys<FieldUse>,
    pub handler: Option<HandlerId>,
    pub values: &'a Values,
}

impl BrowserCore {
    /// The earlier presses that can still change what a press uses, and the
    /// fields of the tab that they can change.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn waits_for(
        &self,
        plan: &ExecutablePlan,
        press: &Press,
    ) -> (Vec<Vec<u8>>, PlanKeys<FieldUse>) {
        // A field that the person has set since cannot change any more.
        let open = |writes: &PlanKeys<FieldUse>, used: &PlanKeys<FieldUse>, from: u64| {
            used.iter().any(|slot| {
                writes.contains(slot)
                    && !press.values.iter().any(|((key, field), (set, _))| {
                        key.relation == slot.relation && *field == slot.field && *set > from
                    })
            })
        };
        let events = self.pending.iter().filter(|event| {
            event.ordinal < u64::from(press.number)
                && same_target(press.request, event)
                && (open(&event.session_writes, press.shown, event.ordinal)
                    || !event.known && open(&event.session_writes, press.read, event.ordinal))
        });
        let waiting = self.waiting.iter().filter(|earlier| {
            earlier.number < press.number
                && earlier.space == press.request.space
                && earlier.instance == press.request.instance
                && earlier.plan == press.request.plan
                && (open(&earlier.writes, press.shown, earlier.number.into())
                    || open(&earlier.writes, press.read, earlier.number.into())
                    // The later one must not take away what this one uses.
                    || earlier.uses.iter().any(|slot| press.writes.contains(slot))
                    || match (earlier.handler, press.handler) {
                        (Some(a), Some(b)) => meet(plan, a, b),
                        _ => true,
                    })
        });
        let events = events.map(|event| (&event.id, &event.session_writes));
        let waiting = waiting.map(|earlier| (&earlier.id, &earlier.writes));
        let mut ids = Vec::new();
        let mut changing = PlanKeys::new();
        for (id, writes) in events.chain(waiting) {
            ids.push(id.clone());
            changing.extend(writes.iter().cloned());
        }
        (ids, changing)
    }
}

/// The stored values that a handler uses in one way. A relation whose rows it
/// lists, creates or removes counts as the field `ROWS`.
type Uses = PlanKeys<FieldUse>;
const ROWS: FieldId = FieldId(u32::MAX);

/// Whether one of two handlers changes a stored value that the other one uses.
/// A handler that does something its plan does not state meets every other.
fn meet(plan: &ExecutablePlan, a: HandlerId, b: HandlerId) -> bool {
    let uses = |id: HandlerId| -> Option<(Uses, Uses)> {
        let def = plan.handlers.get(&id)?;
        let effects = &def.effects;
        if !effects.sends.is_empty()
            || !effects.creates_instances.is_empty()
            || !effects.effects.is_empty()
            || !effects.reads.queries.is_empty()
        {
            return None;
        }
        let rows = |relation: &RelationId| FieldUse {
            relation: *relation,
            field: ROWS,
        };
        let mut writes: Uses = effects.writes.iter().cloned().collect();
        writes.extend(through(plan, def, &effects.writes_through_parameters));
        writes.extend(effects.creates.iter().chain(&effects.removes).map(rows));
        let mut reads: Uses = effects.reads.fields.iter().cloned().collect();
        reads.extend(through(plan, def, &effects.reads.through_parameters));
        reads.extend(effects.reads.relations.iter().map(rows));
        Some((reads, writes))
    };
    let (Some((reads, writes)), Some((other_reads, other_writes))) = (uses(a), uses(b)) else {
        return true;
    };
    let stored = |field: &&FieldUse| {
        (plan.relations.get(&field.relation)).is_none_or(|def| def.scope != Scope::PerSession)
    };
    (writes.iter().filter(stored))
        .any(|field| other_reads.contains(field) || other_writes.contains(field))
        || (other_writes.iter().filter(stored)).any(|field| reads.contains(field))
}

/// The fields that a handler uses through its state. The type of a reference
/// tells which relations can hold its row.
pub(super) fn through(
    plan: &ExecutablePlan,
    def: &HandlerDef,
    uses: &PlanTable<ParameterId, PlanKeys<FieldId>>,
) -> Vec<FieldUse> {
    let mut result = Vec::new();
    for (param, fields) in uses {
        let input = def.state.get(param).and_then(|id| plan.inputs.get(id));
        let Some(TypeDef::Reference {
            kind: RefKind::Writable { row_type, .. } | RefKind::RowRef { row_type },
        }) = input.and_then(|input| plan.types.get(input.ty.0 as usize))
        else {
            continue;
        };
        for (&relation, target) in &plan.relations {
            if target.row_type == *row_type {
                result.extend(fields.iter().map(|&field| FieldUse { relation, field }));
            }
        }
    }
    result
}

/// Whether a run in the browser read something that the space stores. The page
/// can have an older value of it, or none. `world` has empty rows for the
/// stored fields that the handler can write.
pub(super) fn reads_space(plan: &ExecutablePlan, run: &crate::runtime::Run, world: &World) -> bool {
    let reads = &run.observations;
    let of_space = |id: &RelationId| plan.relations[id].scope != Scope::PerSession;
    let found = |row: &RowKey| of_space(&row.relation) && !reads.allocations.contains_key(&row.id);
    let own = |row: &RowKey| world.inputs.values().any(|(own, _)| own == row);
    let ranges = reads.ranges.iter().map(|range| &range.relation);
    reads.fields.keys().any(|(row, _)| found(row))
        || reads.rows.iter().any(|row| found(row) && !own(row))
        || reads.scans.iter().chain(ranges).any(of_space)
        || !reads.members.is_empty()
        || reads.people
}

/// The fields of the tab from which the page computes `column` of a view, or
/// any column. Where the function of the view does not show it, these are all
/// fields that the view reads.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(super) fn shown_by(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    view: ViewId,
    column: Option<FieldId>,
) -> PlanKeys<FieldUse> {
    column
        .and_then(|column| trace(plan, policy, view, column))
        .unwrap_or_else(|| views::session_fields(plan, policy, std::iter::once(view)))
}

/// Whether a value in the code can depend on more than the operands that lead
/// to it, because the code changes a variable or a local collection, reads a
/// query, or returns early.
fn hides_operands(plan: &ExecutablePlan, body: &Block) -> bool {
    use Operation::*;
    let mut nested = Vec::new();
    for instruction in &body.instructions {
        instruction.operation.push_blocks(&mut nested);
    }
    while let Some(block) = nested.pop() {
        if matches!(block.exit, Exit::Return { .. }) {
            return true;
        }
        for instruction in &block.instructions {
            instruction.operation.push_blocks(&mut nested);
        }
    }
    let mut seen = PlanSet::new();
    let mut pending = vec![body];
    while let Some(body) = pending.pop() {
        let mut calls = Vec::new();
        let found = body.contains_op(|operation| {
            match operation {
                Call { function, .. } => calls.push(*function),
                LocalSet { .. }
                | Query { .. }
                | ArrayPush { .. }
                | ArrayPop { .. }
                | ArrayShift { .. }
                | ArraySet { .. }
                | ArraySplice { .. }
                | ArrayReverse { .. }
                | ArrayFill { .. }
                | ArraySort { .. }
                | MapSet { .. }
                | MapDelete { .. }
                | MapClear { .. }
                | SetAdd { .. }
                | SetDelete { .. }
                | SetClear { .. } => return true,
                _ => {}
            }
            false
        });
        if found {
            return true;
        }
        for id in calls {
            if seen.insert(id) {
                let Some(called) = plan.functions.get(id.0 as usize) else {
                    return true;
                };
                pending.push(&called.body);
            }
        }
    }
    false
}

/// The fields of the tab in the queries that a handler reads.
pub(super) fn queried(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    def: &HandlerDef,
) -> Vec<FieldUse> {
    let queries = def.effects.reads.queries.iter();
    let inputs = queries
        .filter_map(|id| plan.queries.get(id))
        .flat_map(|query| &query.inputs);
    inputs
        .filter_map(|input| match input {
            ViewInput::Binding { input } => policy.inputs.get(input),
            _ => None,
        })
        .filter(|field| of_tab(plan, field))
        .cloned()
        .collect()
}

/// Whether the field belongs to the tab alone.
fn of_tab(plan: &ExecutablePlan, field: &FieldUse) -> bool {
    (plan.relations.get(&field.relation))
        .is_some_and(|def| def.scope == Scope::PerSession && !def.presence())
}

/// The fields of the tab that lead to a column, or `None` where the function of
/// the view does not show them.
fn trace(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    view: ViewId,
    column: FieldId,
) -> Option<PlanKeys<FieldUse>> {
    let query = plan.queries.get(&plan.views.get(&view)?.query)?;
    let Operator::ApplyWithArguments {
        sources,
        arguments,
        function,
        ..
    } = &query.nodes.get(query.output.node.0 as usize)?.operator
    else {
        return None;
    };
    let body = &plan.functions.get(function.0 as usize)?.body;
    let Exit::Return { value: Some(rows) } = body.exit else {
        return None;
    };
    if hides_operands(plan, body) {
        return None;
    }
    let record = views::single_record(body, rows)?;
    let (_, Operation::RecordNew { fields }) = views::producer(body, record)? else {
        return None;
    };
    let mut pending = vec![fields.iter().find(|entry| entry.field == column.0)?.value];
    let mut seen = PlanSet::new();
    let mut found = PlanKeys::new();
    while let Some(slot) = pending.pop() {
        if !seen.insert(slot) {
            continue;
        }
        let index = slot.0 as usize;
        if index < body.parameters.len() {
            let argument = arguments.get(index.checked_sub(sources.len())?)?;
            let id = match argument {
                QueryArgument::Parameter { id }
                | QueryArgument::GuardedParameter { id, .. }
                | QueryArgument::ComputeWithParameter { id, .. } => id,
                QueryArgument::Constant { .. } => continue,
                _ => return None,
            };
            let parameter = query.parameters.iter().find(|given| given.id == *id)?;
            if let ParameterSource::Input { input } = parameter.source
                && let Some(field) = policy.inputs.get(&input)
                && of_tab(plan, field)
            {
                found.insert(field.clone());
            }
            continue;
        }
        let (_, operation) = views::producer(body, slot)?;
        (operation.clone()).visit_operands(|operand| pending.push(*operand));
    }
    Some(found)
}
