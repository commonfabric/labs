//! Which statements of a view change something. One that does not is part of no
//! expression, so its failure ends the function (VIEW-79). The code alone decides
//! this. What a collection holds in a run can depend on private data.

use super::{
    map::{Lookup, Visited},
    *,
};
use std::collections::BTreeMap;

/// Bounds the analysis of one function. With more work, every statement counts as
/// one that can end it.
pub const MAX_WRITE_STEPS: u64 = 100_000;

/// The statements of one function that can end it, and those that change
/// something that is there without them.
pub struct Writes {
    changes: PlanKeys<*const Instruction>,
    ends: PlanKeys<*const Instruction>,
    complete: bool,
    steps: u64,
}

impl Writes {
    /// Follows every collection through a block, which is the body of a function
    /// or a part of one, and through the functions that it calls.
    pub fn of(functions: &[Function], types: &[TypeDef], body: &Block) -> Self {
        let mut run = Run::new(functions, types);
        let parameters = body.parameters.iter();
        let mut held: Vec<_> = parameters.map(|ty| run.received(*ty)).collect();
        for (at, instruction) in body.instructions.iter().enumerate() {
            run.at = at;
            let result = loop {
                run.grew = false;
                run.walked.clear();
                let result = run.instruction(instruction, &held, None);
                if !run.grew || run.exhausted() {
                    break result;
                }
            };
            held.extend(instruction.result.map(|_| result));
        }
        let mut writes = Self {
            complete: !run.exhausted(),
            steps: run.steps,
            changes: run.changes,
            ends: PlanKeys::new(),
        };
        for instruction in &body.instructions {
            if instruction.operation.may_leave_block() || writes.passes_failure(instruction) {
                writes.ends.insert(instruction);
            }
        }
        writes
    }

    /// The work that the analysis has done.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// Reports whether this instruction, or one in it, can assign a variable or
    /// change a collection that was made before it. With too much code to follow,
    /// nothing counts as a change, so each statement can end the function.
    pub fn changes(&self, instruction: &Instruction) -> bool {
        self.complete && self.changes.contains(&std::ptr::from_ref(instruction))
    }

    /// Reports whether the function can end at this instruction of its own block,
    /// also in a run where it does not.
    pub fn can_end(&self, instruction: &Instruction) -> bool {
        self.ends.contains(&std::ptr::from_ref(instruction))
    }

    /// Reports whether a statement that is part of no expression can fail in this
    /// instruction. Its failure passes through all that is around it, up to an
    /// instruction with a result. Nothing makes an assignment fail.
    fn passes_failure(&self, instruction: &Instruction) -> bool {
        let operation = &instruction.operation;
        let leaves = operation.may_leave_block();
        if matches!(operation, Operation::LocalSet { .. })
            || instruction.result.is_some() && !leaves
        {
            return false;
        }
        // A jump makes what is around it unavailable.
        if operation.may_throw() || !leaves && !self.changes(instruction) {
            return true;
        }
        let mut blocks = Vec::new();
        operation.push_blocks(&mut blocks);
        let mut inner = blocks.iter().flat_map(|block| &block.instructions);
        inner.any(|instruction| self.passes_failure(instruction))
    }
}

/// The code that makes a collection or a record: the position of the instruction
/// that runs in the outermost block, and the instruction in it.
type Site = (usize, *const Instruction);

/// The nodes that a value can be, or have in it without another node between.
type Held = PlanKeys<usize>;

/// The node of everything from before the code.
const RECEIVED: usize = 0;

/// A record cannot change. It is a node so that its fields are kept apart.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Kind {
    Collection,
    Record,
}

/// What different runs of the same code give different values. The number is the
/// position of the instruction that runs, so that two calls of a function in the
/// function's own block are kept apart.
#[derive(PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Variable {
    Local(Option<(usize, FunctionId)>, LocalId),
    Parameter(usize, *const Block, usize),
    Result(usize, *const Block),
}

/// What some code can do to collections.
#[derive(Clone, Default, PartialEq)]
struct Done {
    written: Held,
    made: Held,
}

impl Done {
    fn extend(&mut self, other: &Self) {
        self.written.extend(&other.written);
        self.made.extend(&other.made);
    }
}

struct Run<'p> {
    functions: &'p [Function],
    types: &'p [TypeDef],
    holds: Lookup<TypeId, bool>,
    steps: u64,
    at: usize,
    kinds: Vec<Kind>,
    index: Lookup<(Site, Kind), usize>,
    /// What is in each node, by field for a record.
    parts: Vec<BTreeMap<Option<u32>, Held>>,
    values: Lookup<Variable, Held>,
    /// The blocks that the analysis is in, in the current function.
    blocks: Vec<&'p Block>,
    /// Whether something new was found, which code before can depend on.
    grew: bool,
    /// The functions that were followed since then.
    walked: Visited<FunctionId>,
    done: Done,
    // One slot per called function. Its summary is shared by all passes
    // over the same outer instruction and expires at the next instruction.
    called: Vec<(usize, Done)>,
    /// The instructions outside of the called functions that change something.
    changes: PlanKeys<*const Instruction>,
}

impl<'p> Run<'p> {
    fn new(functions: &'p [Function], types: &'p [TypeDef]) -> Self {
        Self {
            functions,
            types,
            holds: Lookup::new(),
            steps: 0,
            at: 0,
            kinds: vec![Kind::Collection],
            index: Lookup::new(),
            parts: vec![BTreeMap::new()],
            values: Lookup::new(),
            blocks: Vec::new(),
            grew: false,
            walked: Visited::new(),
            done: Done::default(),
            called: Vec::new(),
            changes: PlanKeys::new(),
        }
    }

    fn exhausted(&self) -> bool {
        self.steps > MAX_WRITE_STEPS
    }

    /// Adds to what is known, and notes whether that was new.
    fn add(&mut self, to: Variable, held: &Held) {
        self.steps += held.len() as u64;
        if held.is_empty() {
            return;
        }
        let known = self.values.entry(to).or_default();
        let before = known.len();
        known.extend(held);
        self.grew |= known.len() != before;
    }

    fn read(&self, from: &Variable) -> Held {
        self.values.get(from).cloned().unwrap_or_default()
    }

    /// The node of the record or the collection that this instruction makes.
    fn node(&mut self, instruction: &Instruction, kind: Kind) -> usize {
        let name = ((self.at, std::ptr::from_ref(instruction)), kind);
        let node = *self.index.entry(name).or_insert_with(|| {
            self.kinds.push(kind);
            self.parts.push(BTreeMap::new());
            self.kinds.len() - 1
        });
        self.done.made.insert(node);
        node
    }

    /// What a parameter of the outermost block can be, or a variable that was
    /// assigned before that block. All of them can hold the same collections.
    fn received(&mut self, ty: TypeId) -> Held {
        let held = Held::from([RECEIVED]);
        if !self.holds(ty) {
            return Held::new();
        }
        self.put(RECEIVED, None, &held);
        held
    }

    fn put(&mut self, node: usize, part: Option<u32>, held: &Held) {
        self.steps += held.len() as u64;
        let known = self.parts[node].entry(part).or_default();
        let before = known.len();
        known.extend(held);
        self.grew |= known.len() != before;
    }

    /// What is in this part of these nodes, or in all their parts.
    fn part(&mut self, nodes: &Held, part: Option<u32>) -> Held {
        let mut held = Held::new();
        for node in nodes {
            for (name, inner) in &self.parts[*node] {
                if part.is_none() || name.is_none() || *name == part {
                    held.extend(inner);
                    self.steps += 1 + inner.len() as u64;
                }
            }
        }
        held
    }

    /// These nodes and everything in them.
    fn reach(&mut self, mut nodes: Held) -> Held {
        loop {
            let inner = self.part(&nodes, None);
            if inner.is_subset(&nodes) || self.exhausted() {
                return nodes;
            }
            nodes.extend(inner);
        }
    }

    fn write(&mut self, to: &Held, held: &Held) {
        for node in to {
            if self.kinds[*node] == Kind::Collection {
                self.done.written.insert(*node);
                self.put(*node, None, held);
            }
        }
    }

    fn holds(&mut self, ty: TypeId) -> bool {
        let types = self.types;
        let holds = || Changes::new(&[], types).holds(ty);
        *self.holds.entry(ty).or_insert_with(holds)
    }

    fn instruction(
        &mut self,
        instruction: &'p Instruction,
        held: &[Held],
        function: Option<(FunctionId, &'p Block)>,
    ) -> Held {
        self.steps += 1;
        if self.exhausted() {
            return Held::new();
        }
        let before = std::mem::take(&mut self.done);
        let mut result = self.operation(instruction, held, function);
        if !instruction.result.is_some_and(|ty| self.holds(ty)) {
            result.clear();
        }
        let Done { written, made } = &self.done;
        if function.is_none()
            && (!written.is_subset(made) || !instruction.operation.assigned_locals().is_empty())
        {
            self.changes.insert(instruction);
        }
        self.done.extend(&before);
        result
    }

    /// Follows an operation, and gives what its result can be.
    fn operation(
        &mut self,
        instruction: &'p Instruction,
        held: &[Held],
        function: Option<(FunctionId, &'p Block)>,
    ) -> Held {
        use Operation::*;
        let at = |id: &ValueId| held.get(id.0 as usize).cloned().unwrap_or_default();
        let all = |ids: &[ValueId]| ids.iter().flat_map(at).collect::<Held>();
        let passed = |ids: &[ValueId]| ids.iter().map(at).collect::<Vec<_>>();
        // A new collection with these elements.
        let new = |run: &mut Self, elements: Held| {
            let node = run.node(instruction, Kind::Collection);
            run.put(node, None, &elements);
            Held::from([node])
        };
        let local = |local: LocalId| Variable::Local(function.map(|(id, _)| (self.at, id)), local);
        match &instruction.operation {
            Block { arm } => self.enter(&arm.body, &passed(&arm.arguments), function),
            If { yes, no, .. } => {
                let mut held = self.enter(&yes.body, &passed(&yes.arguments), function);
                held.extend(self.enter(&no.body, &passed(&no.arguments), function));
                held
            }
            Switch { arms, default, .. } => {
                let mut held = Held::new();
                for arm in arms.values().chain(default.as_deref()) {
                    held.extend(self.enter(&arm.body, &passed(&arm.arguments), function));
                }
                held
            }
            Loop { initial, body } => self.enter(body, &passed(initial), function),
            Call {
                function,
                arguments,
            } => {
                let arguments = passed(arguments);
                // Such a function can change only what it makes itself.
                if arguments.iter().all(Held::is_empty)
                    && !instruction.result.is_some_and(|ty| self.holds(ty))
                {
                    return Held::new();
                }
                self.call(*function, &arguments)
            }
            LocalGet { local: id } => {
                let known = self.values.get(&local(*id)).cloned();
                known.unwrap_or_else(|| match instruction.result {
                    Some(ty) if function.is_none() => self.received(ty),
                    _ => Held::new(),
                })
            }
            LocalSet { local: id, value } => {
                self.add(local(*id), &at(value));
                Held::new()
            }
            RecordNew { fields } => {
                let node = self.node(instruction, Kind::Record);
                for entry in fields {
                    self.put(node, Some(entry.field), &at(&entry.value));
                }
                Held::from([node])
            }
            RecordWith { record, fields } => {
                let node = self.node(instruction, Kind::Record);
                for from in at(record) {
                    for (part, held) in self.parts[from].clone() {
                        if !fields.iter().any(|entry| Some(entry.field) == part) {
                            self.put(node, part, &held);
                        }
                    }
                }
                for entry in fields {
                    self.put(node, Some(entry.field), &at(&entry.value));
                }
                Held::from([node])
            }
            RecordGet { record, field } => self.part(&at(record), Some(*field)),
            OptionalSome { value }
            | OptionalGet { value }
            | UnionNew { value, .. }
            | UnionGet { union: value, .. } => at(value),
            ArrayNew { elements } => new(self, all(elements)),
            ArrayConcat { arrays } => {
                let elements = self.part(&all(arrays), None);
                new(self, elements)
            }
            ArraySlice { array: from, .. } | SetValues { set: from } | Copy { value: from } => {
                let elements = self.part(&at(from), None);
                new(self, elements)
            }
            MapNew { entries } => {
                let ids: Vec<_> = entries.iter().flat_map(|e| [e.key, e.value]).collect();
                new(self, all(&ids))
            }
            SetNew { values } => new(self, all(values)),
            MapEntries { map } => {
                let elements = self.part(&at(map), None);
                let pair = self.node(instruction, Kind::Record);
                self.put(pair, None, &elements);
                new(self, Held::from([pair]))
            }
            ArrayGet { array: from, .. } | MapGet { map: from, .. } => self.part(&at(from), None),
            ArrayPop { array } | ArrayShift { array } => {
                self.write(&at(array), &Held::new());
                self.part(&at(array), None)
            }
            ArraySplice { array, insert, .. } => {
                self.write(&at(array), &all(insert));
                let removed = self.part(&at(array), None);
                new(self, removed)
            }
            ArrayPush { array: to, value }
            | ArraySet {
                array: to, value, ..
            }
            | ArrayFill {
                array: to, value, ..
            }
            | SetAdd { set: to, value } => {
                self.write(&at(to), &at(value));
                at(to)
            }
            MapSet { map, key, value } => {
                self.write(&at(map), &all(&[*key, *value]));
                at(map)
            }
            ArrayReverse { array: to }
            | MapDelete { map: to, .. }
            | MapClear { map: to }
            | SetDelete { set: to, .. }
            | SetClear { set: to } => {
                self.write(&at(to), &Held::new());
                at(to)
            }
            ArraySort {
                array,
                compare,
                captures,
            } => {
                self.write(&at(array), &Held::new());
                let element = self.part(&at(array), None);
                let arguments = [element.clone(), element];
                let arguments = arguments.into_iter().chain(passed(captures));
                self.call(*compare, &arguments.collect::<Vec<_>>());
                at(array)
            }
            // A library operation gets copies.
            Library { .. } => new(self, Held::new()),
            // The result can be anything that an operand leads to.
            operation => {
                let mut held = Held::new();
                operation.clone().visit_operands(|id| held.extend(at(id)));
                let mut held = self.reach(held);
                held.extend(new(self, held.clone()));
                held
            }
        }
    }

    fn call(&mut self, id: FunctionId, arguments: &[Held]) -> Held {
        let functions = self.functions;
        let Some(function) = functions.get(id.0 as usize) else {
            self.steps = MAX_WRITE_STEPS + 1;
            return Held::new();
        };
        let body = &function.body;
        for (index, held) in arguments.iter().enumerate() {
            self.add(Variable::Parameter(self.at, body, index), held);
        }
        // The lookup above checked the function index before we grow the table.
        let index = id.0 as usize;
        if self.called.len() <= index {
            self.called.resize_with(index + 1, Default::default);
        }
        if self.called[index].0 != self.at {
            self.called[index] = (self.at, Done::default());
        }
        if self.walked.insert(id) {
            let before = std::mem::take(&mut self.done);
            let blocks = std::mem::take(&mut self.blocks);
            self.enter(body, &[], Some((id, body)));
            self.blocks = blocks;
            let done = std::mem::replace(&mut self.done, before);
            let known = &mut self.called[index].1;
            let before = known.clone();
            known.extend(&done);
            self.grew |= *known != before;
        }
        self.done.extend(&self.called[index].1);
        self.read(&Variable::Result(self.at, body))
    }

    fn enter(
        &mut self,
        block: &'p Block,
        arguments: &[Held],
        function: Option<(FunctionId, &'p Block)>,
    ) -> Held {
        self.steps += block.parameters.len() as u64;
        for (index, held) in arguments.iter().enumerate() {
            self.add(Variable::Parameter(self.at, block, index), held);
        }
        let parameters = 0..block.parameters.len();
        let mut held: Vec<_> = parameters
            .map(|index| self.read(&Variable::Parameter(self.at, block, index)))
            .collect();
        self.blocks.push(block);
        for instruction in &block.instructions {
            let result = self.instruction(instruction, &held, function);
            held.extend(instruction.result.map(|_| result));
        }
        let give = |run: &mut Self, to: &Block, value: &Option<ValueId>| {
            if let Some(held) = value.and_then(|id| held.get(id.0 as usize)) {
                run.add(Variable::Result(run.at, to), held);
            }
        };
        match &block.exit {
            Exit::Yield { value } => give(self, block, value),
            Exit::Return { value } => {
                if let Some((_, body)) = function {
                    give(self, body, value);
                }
            }
            Exit::Branch { target } => self.leave(target, &held),
            Exit::BranchIf { yes, no, .. } => {
                self.leave(yes, &held);
                self.leave(no, &held);
            }
            Exit::Fault { .. } | Exit::InvalidValue => {}
        }
        self.blocks.pop();
        self.read(&Variable::Result(self.at, block))
    }

    fn leave(&mut self, branch: &Branch, held: &[Held]) {
        let Some(to) = self.blocks.iter().rev().nth(branch.depth as usize) else {
            self.steps = MAX_WRITE_STEPS + 1;
            return;
        };
        let to = std::ptr::from_ref(*to);
        for (index, id) in branch.arguments.iter().enumerate() {
            let variable = match branch.kind {
                BranchKind::Continue => Variable::Parameter(self.at, to, index),
                BranchKind::Leave => Variable::Result(self.at, to),
            };
            if let Some(held) = held.get(id.0 as usize) {
                self.add(variable, held);
            }
        }
    }
}
