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

/// What a control sends of the row that it stands in.
#[derive(Clone, Copy)]
pub(super) enum Sent {
    Column(FieldId),
    Computed(FunctionId),
}

/// The fields of the tab from which the page computes what a control in `view`
/// sends. Where the plan does not show it, these are all fields that the view
/// reads.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(super) fn shown_by(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    view: ViewId,
    sent: Sent,
) -> PlanKeys<FieldUse> {
    Trace::sent(plan, policy, view, sent)
        .unwrap_or_else(|| views::session_fields(plan, policy, std::iter::once(view)))
}

/// A value that the outer block of a function computes, or a variable.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Node {
    Slot(ValueId),
    /// One field of a row or a record.
    Part(ValueId, u32),
    Local(LocalId),
    /// The answer to a query. The code does not show what it depends on.
    Query,
}

/// The nodes from which each node of a function can get its value.
#[derive(Default)]
struct Sources(PlanTable<Node, PlanSet<Node>>);

impl Sources {
    /// Reads the outer block of a function. Returns `None` if a nested block
    /// can end the function.
    fn of(plan: &ExecutablePlan, body: &Block) -> Option<Self> {
        let plain = |ty: TypeId| {
            matches!(
                plan.types.get(ty.0 as usize),
                Some(
                    TypeDef::Unit
                        | TypeDef::Bool
                        | TypeDef::Number
                        | TypeDef::Int
                        | TypeDef::Decimal { .. }
                        | TypeDef::String
                        | TypeDef::Principal
                        | TypeDef::Time
                        | TypeDef::Date
                        | TypeDef::Enum { .. }
                        | TypeDef::Reference { .. }
                )
            )
        };
        // The types of the slots, in their order.
        let mut types = body.parameters.clone();
        let mut sources = Self::default();
        for instruction in &body.instructions {
            let mut found = Found::default();
            found.visit(plan, &instruction.operation)?;
            let mut from = found.reads;
            match &instruction.operation {
                Operation::RowGet { row, field } => {
                    from.insert(Node::Part(*row, field.0));
                }
                Operation::RecordGet { record, field } => {
                    from.insert(Node::Part(*record, *field));
                }
                operation => operation.clone().visit_operands(|slot| {
                    from.insert(Node::Slot(*slot));
                }),
            }
            if let Some(ty) = instruction.result {
                let slot = ValueId(types.len() as u32);
                sources.add(Node::Slot(slot), &from);
                types.push(ty);
            }
            for &local in &found.sets {
                sources.add(local, &from);
            }
            if !found.changes {
                continue;
            }
            // Each list or map that it takes can now hold the other values.
            // The same one can also be in what it was taken from.
            let holds = |node: &Node| match node {
                Node::Slot(slot) | Node::Part(slot, _) => {
                    !types.get(slot.0 as usize).is_some_and(|ty| plain(*ty))
                }
                Node::Local(_) => true,
                Node::Query => false,
            };
            let mut changed = PlanSet::new();
            let mut pending: Vec<_> = from.iter().copied().filter(holds).collect();
            while let Some(node) = pending.pop() {
                if !changed.insert(node) {
                    continue;
                }
                if let Node::Part(slot, _) = node {
                    pending.push(Node::Slot(slot));
                }
                let origins = sources.0.get(&node).into_iter().flatten();
                pending.extend(origins.copied().filter(holds));
            }
            for &node in &changed {
                sources.add(node, &from);
            }
        }
        Some(sources)
    }

    fn add(&mut self, node: Node, from: &PlanSet<Node>) {
        self.0.entry(node).or_default().extend(from.iter().copied());
    }
}

/// What an operation does besides computing a value from its operands.
#[derive(Default)]
struct Found {
    reads: PlanSet<Node>,
    sets: PlanSet<Node>,
    /// Whether it changes a list, a map or a set.
    changes: bool,
}

impl Found {
    /// Adds what the operation does, also in its blocks and in the functions
    /// that it calls. Returns `None` if a block can end the function.
    fn visit(&mut self, plan: &ExecutablePlan, operation: &Operation) -> Option<()> {
        use Operation::*;
        let mut called = PlanSet::new();
        // The variables and the exits of a called function are its own.
        let mut pending = vec![(operation, false)];
        while let Some((operation, inner)) = pending.pop() {
            match operation {
                LocalGet { local } if !inner => {
                    self.reads.insert(Node::Local(*local));
                }
                LocalSet { local, .. } if !inner => {
                    self.sets.insert(Node::Local(*local));
                }
                Query { .. }
                | QueryRef { .. }
                | OutputRead { .. }
                | TextSearch { .. }
                | Nearest { .. } => {
                    self.reads.insert(Node::Query);
                }
                ArrayPush { .. }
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
                | SetClear { .. } => self.changes = true,
                Call { function, .. } if called.insert(*function) => {
                    let body = &plan.functions.get(function.0 as usize)?.body;
                    pending.extend(body.instructions.iter().map(|i| (&i.operation, true)));
                }
                _ => {}
            }
            let mut blocks = Vec::new();
            operation.push_blocks(&mut blocks);
            for block in blocks {
                if !inner && matches!(block.exit, Exit::Return { .. }) {
                    return None;
                }
                pending.extend(block.instructions.iter().map(|i| (&i.operation, inner)));
            }
        }
        Some(())
    }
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

/// What to follow of a row.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Part {
    /// The reference to a stored row, whatever its fields hold.
    Itself,
    Field(u32),
    All,
}

/// A list that a query passes to a function, one of its rows, or a value.
#[derive(Clone, Copy)]
enum Given<'a> {
    List(NodeId),
    Row(NodeId),
    Value(&'a QueryArgument),
    /// A field of what a function returns for the lists and the values before
    /// the first of these.
    Shared(FunctionId, u32),
}

/// Follows a value back through a query to the fields of the tab. Each method
/// returns `None` where the plan does not show what a value depends on.
struct Trace<'a> {
    plan: &'a ExecutablePlan,
    policy: &'a BrowserPolicy,
    query: &'a QueryDef,
    /// What it has followed of each node, and whether as a whole list.
    seen: PlanSet<(NodeId, Part, bool)>,
    found: PlanKeys<FieldUse>,
}

impl<'a> Trace<'a> {
    fn sent(
        plan: &'a ExecutablePlan,
        policy: &'a BrowserPolicy,
        view: ViewId,
        sent: Sent,
    ) -> Option<PlanKeys<FieldUse>> {
        let query = plan.queries.get(&plan.views.get(&view)?.query)?;
        let mut trace = Self {
            plan,
            policy,
            query,
            seen: PlanSet::new(),
            found: PlanKeys::new(),
        };
        // The person saw this row. A field that only decides which rows the
        // page shows does not count.
        let row = query.output.node;
        match sent {
            Sent::Column(field) => trace.node(row, Part::Field(field.0), false)?,
            Sent::Computed(function) => trace.result(function, Part::All, &[Given::Row(row)])?,
        }
        Some(trace.found)
    }

    /// Follows one row of a node, or its whole `list` with all that decides
    /// which rows it has.
    fn node(&mut self, id: NodeId, part: Part, list: bool) -> Option<()> {
        if !self.seen.insert((id, part, list)) {
            return Some(());
        }
        match &self.query.nodes.get(id.0 as usize)?.operator {
            Operator::Scan { relation } => self.stored(*relation, part),
            Operator::PointRead {
                relation,
                reference,
            } => {
                self.argument(reference)?;
                self.stored(*relation, part)
            }
            Operator::Filter { from, predicate } => {
                if list {
                    self.result(*predicate, Part::All, &[Given::Row(from.node)])?;
                }
                self.node(from.node, part, list)
            }
            Operator::Sort { from, compare } => {
                if list {
                    self.result(*compare, Part::All, &[Given::Row(from.node); 2])?;
                }
                self.node(from.node, part, list)
            }
            Operator::Map { from, function, .. } => {
                if list {
                    self.node(from.node, Part::All, true)?;
                }
                self.result(*function, part, &[Given::Row(from.node)])
            }
            Operator::Window { from, spec } => {
                if list {
                    let anchor = match &spec.anchor {
                        WindowAnchor::Cursor { value } => Some(value),
                        _ => None,
                    };
                    (anchor.into_iter().chain(&spec.offset).chain([&spec.count]))
                        .try_for_each(|value| self.argument(value))?;
                }
                self.node(from.node, part, list)
            }
            Operator::Union { sources } => {
                (sources.iter()).try_for_each(|source| self.node(source.node, part, list))
            }
            Operator::Apply { sources, function } => {
                self.result(*function, part, &Self::given(sources, &[]))
            }
            Operator::ApplyWithArguments {
                sources,
                arguments,
                function,
                ..
            } => self.result(*function, part, &Self::given(sources, arguments)),
            Operator::Project {
                from,
                sources,
                arguments,
                function,
                filter,
                first,
            } => {
                // The function receives the row last.
                let mut given = Self::given(sources, arguments);
                given.push(Given::Row(from.node));
                // Another row can become the first one.
                let list = list || *first;
                if list {
                    self.node(from.node, Part::All, true)?;
                }
                if !*filter {
                    return self.result(*function, part, &given);
                }
                if list {
                    self.result(*function, Part::All, &given)?;
                }
                self.node(from.node, part, false)
            }
            _ => None,
        }
    }

    fn given(sources: &[QueryEdge], arguments: &'a [QueryArgument]) -> Vec<Given<'a>> {
        let lists = sources.iter().map(|from| Given::List(from.node));
        let values = arguments.iter().map(|argument| match argument {
            QueryArgument::Shared { function, field } => Given::Shared(*function, *field),
            argument => Given::Value(argument),
        });
        lists.chain(values).collect()
    }

    /// A field of a stored row counts if the row belongs to the tab.
    fn stored(&mut self, relation: RelationId, part: Part) -> Option<()> {
        let def = self.plan.relations.get(&relation)?;
        let Some(TypeDef::Row { fields }) = self.plan.types.get(def.row_type.0 as usize) else {
            return None;
        };
        for &field in fields.keys() {
            let place = FieldUse { relation, field };
            if (part == Part::All || part == Part::Field(field.0)) && of_tab(self.plan, &place) {
                self.found.insert(place);
            }
        }
        Some(())
    }

    fn argument(&mut self, argument: &QueryArgument) -> Option<()> {
        let id = match argument {
            QueryArgument::Parameter { id }
            | QueryArgument::GuardedParameter { id, .. }
            | QueryArgument::ComputeWithParameter { id, .. } => id,
            QueryArgument::Constant { .. } | QueryArgument::Compute { .. } => return Some(()),
            _ => return None,
        };
        let parameter = self.query.parameters.iter().find(|given| given.id == *id)?;
        if let ParameterSource::Input { input } = parameter.source
            && let Some(field) = self.policy.inputs.get(&input)
            && of_tab(self.plan, field)
        {
            self.found.insert(field.clone());
        }
        Some(())
    }

    /// Follows a part of the row that a function returns, or its whole result.
    fn result(&mut self, function: FunctionId, part: Part, all: &[Given<'_>]) -> Option<()> {
        let body = &self.plan.functions.get(function.0 as usize)?.body;
        let Exit::Return { value: Some(value) } = body.exit else {
            return None;
        };
        if body.parameters.len() != all.len() {
            return None;
        }
        let sources = Sources::of(self.plan, body)?;
        let mut pending = vec![match part {
            // A function that makes the only row of a view returns a list.
            Part::Field(field) => {
                Node::Part(views::single_record(body, value).unwrap_or(value), field)
            }
            _ => Node::Slot(value),
        }];
        // Whether the value is still the one that the function returns, and
        // not yet an operand of a computation.
        let mut returned = true;
        let mut seen = PlanSet::new();
        while let Some(node) = pending.pop() {
            if !seen.insert(node) {
                continue;
            }
            let (slot, part) = match node {
                Node::Query => return None,
                Node::Local(_) => (None, Part::All),
                Node::Slot(slot) if returned && pending.is_empty() => (Some(slot), Part::Itself),
                Node::Slot(slot) => (Some(slot), Part::All),
                Node::Part(slot, field) => (Some(slot), Part::Field(field)),
            };
            if let Some(slot) = slot
                && let Some(given) = all.get(slot.0 as usize)
            {
                match *given {
                    Given::List(node) => self.node(node, Part::All, true)?,
                    Given::Row(node) => self.node(node, part, false)?,
                    Given::Value(argument) => self.argument(argument)?,
                    Given::Shared(function, field) => {
                        let shared = |given: &Given<'_>| matches!(given, Given::Shared(..));
                        let before = all.split(shared).next().unwrap_or_default();
                        self.result(function, Part::Field(field), before)?;
                    }
                }
            }
            pending.extend(sources.0.get(&node).into_iter().flatten().copied());
            let made = slot.and_then(|slot| views::producer(body, slot));
            let within = match (made.map(|(_, operation)| operation), part) {
                (Some(Operation::RecordNew { fields }), Part::Field(field)) => {
                    (fields.iter().find(|entry| entry.field == field))
                        .map(|entry| Node::Slot(entry.value))
                }
                (
                    Some(
                        Operation::RowResolve { row: value, .. }
                        | Operation::Copy { value }
                        | Operation::OptionalSome { value }
                        | Operation::OptionalGet { value },
                    ),
                    Part::Field(field),
                ) => Some(Node::Part(*value, field)),
                _ => None,
            };
            // The row behind a reference can belong to the tab.
            if let Some((_, Operation::RowResolve { relation, .. })) = made
                && part != Part::Itself
            {
                self.stored(*relation, part)?;
            }
            if let Some(within) = within {
                pending.push(within);
                continue;
            }
            returned &= matches!(
                made,
                Some((
                    _,
                    Operation::RowResolve { .. }
                        | Operation::Copy { .. }
                        | Operation::OptionalSome { .. }
                ))
            );
            if let (Some(slot), Part::Field(_)) = (slot, part) {
                pending.extend((sources.0.get(&Node::Slot(slot))).into_iter().flatten());
            }
        }
        Some(())
    }
}
