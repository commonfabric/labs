//! Typed value slots are local to a block. Branches receive explicit
//! arguments and calls receive captured values before authored arguments.
use super::arrays::is_logical;
use super::iteration::Repeat;
use super::removal::{RowPlace, RowUses};
use super::*;
pub(super) use crate::places::{Allocations, Projection};
use crate::{limits::Budget, places::Sites};
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
pub(super) struct Value {
    pub id: ValueId,
    pub ty: TypeId,
    pub trace: Trace,
    pub allocations: Allocations,
}

impl Value {
    /// The result of a function whose end is never reached.
    fn unreachable(ty: TypeId) -> Self {
        Self {
            id: ValueId(0),
            ty,
            trace: Trace::new(),
            allocations: Allocations::empty(),
        }
    }

    /// Each influence reference and allocation ID costs one 64-bit entry
    /// on every target, including when copying a shared value for a write.
    pub(super) fn fact_work(&self) -> usize {
        flow::TRACE_ENTRY_WORK * (self.trace.len() + self.allocations.ids.len())
    }

    pub(super) fn make_mut<'a>(
        value: &'a mut Rc<Self>,
        file: &str,
        budget: &mut Budget,
    ) -> Result<&'a mut Self> {
        if Rc::strong_count(value) > 1 {
            budget.charge(file, value.fact_work())?;
        }
        Ok(Rc::make_mut(value))
    }

    pub(super) fn merge(&mut self, other: &Self) -> bool {
        let before = self.trace.len();
        self.trace.extend(other.trace.iter().cloned());
        self.allocations.merge(&other.allocations) || before != self.trace.len()
    }

    pub(super) fn with_allocations(mut self, allocations: Allocations) -> Self {
        self.allocations = allocations;
        self
    }
}

#[derive(Clone)]
pub(super) enum Binding {
    State,
    Field(String),
    Context,
    ContextField(String),
    Event,
    EventField(String),
    // A fork shares unchanged values with its parent. Pointer equality
    // lets a join skip their trace and allocation sets entirely.
    Local(Rc<Value>),
    // The slot has a write history independent of the value it holds.
    Mutable(LocalId, Rc<Value>, usize),
    EventPath(String, Vec<String>),
    Verb(HandlerId),
    Dialog(Map<String, Binding>),
    ProtectedComparatorCapture,
}

impl Binding {
    fn value(&self) -> Option<&Value> {
        match self {
            Self::Local(v) | Self::Mutable(_, v, _) => Some(v),
            _ => None,
        }
    }
}

/// What an expression reads from the frame around it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Captures {
    Nothing,
    /// The parameters of the frame. A query can take them as its own.
    Inputs,
    /// The result of an instruction in the frame.
    Computed,
}

const NO_VALUE: &str = "This function ends with a change and gives no value here. Return the \
                        value in a statement after the change, as in \
                        `(s) => { s.count = 3; return s.count; }`";

#[derive(Clone)]
pub(super) struct Frame {
    pub file: String,
    pub id: FunctionId,
    pub env: Map<Key, Binding>,
    pub slots: Map<String, Value>,
    pub snapshots: Map<String, Value>,
    pub context: Map<String, Value>,
    pub event: Option<Value>,
    pub events: Map<String, (FieldId, TypeId)>,
    pub types: Vec<TypeId>,
    pub block: Block,
    pub path: Vec<u32>,
    pub calls: Vec<(String, Rc<crate::explanation::SourceRange>)>,
    pub branch: Trace,
    /// What the earlier passes of the loops around this block added to `branch`.
    pub(super) earlier: Rc<Trace>,
    pub pure: bool,
    /// The frame belongs to a function that runs each of its statements in
    /// turn. A view computes an output from the instructions that it needs.
    pub(super) in_turn: bool,
    pub returns: Option<TypeId>,
    /// The function is a handler that returns `open(...)` in several places, or
    /// before its end. The functions that it calls have their own frames.
    pub(super) opens: bool,
    pub(super) return_trace: Trace,
    pub(super) return_allocations: Allocations,
    pub inline_callback: bool,
    pub in_loop: bool,
    pub(super) exits: Exits,
    // Helpers and branches advance the caller's write order. A helper's
    // declaration can appear on either side of the call that writes.
    write_count: usize,
    pub(super) last_unknown_write: usize,
    initializer_writes: Map<u32, usize>,
    // Snapshot-backed mappers must leave their source collections unchanged.
    pub(super) array_from_sources: Set<usize>,
    // Sibling blocks reuse value slots, so collection identities span the function.
    pub(super) next_allocation: Rc<Cell<usize>>,
    // A field has its own identity. An array index or map key can select
    // any of the values stored in the collection.
    heap: Sites<Rc<Influence>>,
    pub(super) rows: RowUses,
    pub ready: Set<InputId>,
}

pub(super) const UNREACHABLE: &str =
    "unreachable statement after `return`, `throw`, `break` or `continue`";

/// The blocks that `break` and `continue` leave, each named by the length of
/// its path. A block without the target refuses the statement.
#[derive(Clone, Copy, Default)]
pub(super) struct Exits {
    pub on_break: Option<usize>,
    pub on_continue: Option<usize>,
}

pub(super) fn allocates_collection(op: &Operation) -> bool {
    matches!(
        op,
        Operation::ArrayNew { .. }
            | Operation::ArrayConcat { .. }
            | Operation::ArraySlice { .. }
            | Operation::ArraySplice { .. }
            | Operation::SetValues { .. }
            | Operation::MapEntries { .. }
            | Operation::SetNew { .. }
            | Operation::MapNew { .. }
    )
}

impl Frame {
    pub fn empty(file: &str, id: FunctionId, pure: bool) -> Self {
        let block = Block {
            parameters: vec![],
            result: None,
            instructions: vec![],
            exit: Exit::Return { value: None },
        };
        Self {
            file: file.into(),
            id,
            block,
            pure,
            in_turn: !pure,
            returns: None,
            opens: false,
            return_trace: Trace::new(),
            return_allocations: Allocations::empty(),
            inline_callback: false,
            in_loop: false,
            exits: Exits::default(),
            write_count: 0,
            last_unknown_write: 0,
            initializer_writes: Map::new(),
            array_from_sources: Set::new(),
            ready: Set::new(),
            next_allocation: Rc::default(),
            heap: Sites::default(),
            rows: RowUses::default(),
            env: Map::new(),
            slots: Map::new(),
            snapshots: Map::new(),
            context: Map::new(),
            event: None,
            events: Map::new(),
            types: vec![],
            path: vec![],
            calls: vec![],
            branch: Trace::new(),
            earlier: Rc::default(),
        }
    }

    /// Reports whether code that uses `binding` needs a value that this
    /// frame computes. Parameters have the first value IDs.
    pub(super) fn captures(&self, binding: &Binding) -> Captures {
        let parameters = self.block.parameters.len() as u32;
        match binding {
            Binding::Local(value) if value.id.0 >= parameters => Captures::Computed,
            Binding::Mutable(..) => Captures::Computed,
            Binding::Dialog(fields) => fields
                .values()
                .map(|field| self.captures(field))
                .max()
                .unwrap_or(Captures::Nothing)
                .max(Captures::Inputs),
            _ => Captures::Inputs,
        }
    }

    pub fn param(&mut self, ty: TypeId) -> Value {
        let id = ValueId(self.types.len() as u32);
        self.types.push(ty);
        self.block.parameters.push(ty);
        Value {
            id,
            ty,
            trace: Trace::new(),
            allocations: Default::default(),
        }
    }

    // Helpers and comparators use separate value slots but share allocation
    // identities, including the contents of records and nested collections.
    pub(super) fn take_call_heap(&mut self, caller: &mut Frame) {
        self.write_count = caller.write_count;
        self.next_allocation = caller.next_allocation.clone();
        self.array_from_sources = caller.array_from_sources.clone();
        self.heap = std::mem::take(&mut caller.heap);
    }

    pub(super) fn restore_call_heap(
        &mut self,
        caller: &mut Frame,
        budget: &mut Budget,
    ) -> Result<()> {
        caller.write_count = self.write_count;
        caller.last_unknown_write = caller.last_unknown_write.max(self.last_unknown_write);
        for binding in caller.env.values_mut() {
            if let Binding::Local(value) | Binding::Mutable(_, value, _) = binding
                && !value.allocations.ids.is_empty()
            {
                let writes = self
                    .heap
                    .writes(&value.allocations)
                    .map(Set::len)
                    .sum::<usize>();
                budget.charge(
                    &self.file,
                    flow::TRACE_ENTRY_WORK * (value.allocations.ids.len() + writes),
                )?;
                if writes != 0 {
                    self.refresh(Value::make_mut(value, &self.file, budget)?);
                }
            }
        }
        caller.heap = std::mem::take(&mut self.heap);
        Ok(())
    }

    fn fresh_site(&self) -> usize {
        crate::places::fresh_site(&self.next_allocation)
    }

    pub(super) fn fresh_allocation(&self) -> Allocations {
        Allocations::one(self.fresh_site())
    }

    pub fn push(&mut self, ty: TypeId, operation: Operation, trace: Trace) -> Value {
        let id = ValueId(self.types.len() as u32);
        self.types.push(ty);
        let allocations = match operation {
            Operation::RecordNew { .. } | Operation::UnionNew { .. } => self.fresh_allocation(),
            ref op if allocates_collection(op) => self.fresh_allocation(),
            Operation::OptionalNone => Allocations::empty(),
            _ => Allocations::default(),
        };
        self.block.instructions.push(Instruction {
            operation,
            result: Some(ty),
        });
        Value {
            id,
            ty,
            trace,
            allocations,
        }
    }

    pub(super) fn union(&mut self, ty: TypeId, tag: u32, payload: Value) -> Value {
        let op = Operation::UnionNew {
            tag,
            value: payload.id,
        };
        let union = self.push(ty, op, payload.trace);
        self.store(
            &union.allocations,
            Projection::Variant(tag),
            &payload.allocations,
        );
        union
    }

    pub(super) fn store(&mut self, container: &Allocations, at: Projection, value: &Allocations) {
        self.heap.store(container, at, value);
    }

    pub(super) fn project(&self, container: &Allocations, at: Projection) -> Allocations {
        self.heap.project(container, at)
    }

    /// Includes writes made through aliases since the value was captured.
    pub(super) fn refresh(&self, value: &mut Value) {
        self.include_writes(&mut value.trace, &value.allocations);
    }

    pub(super) fn include_writes(&self, trace: &mut Trace, allocations: &Allocations) {
        for writes in self.heap.writes(allocations) {
            trace.extend(writes.iter().cloned());
        }
    }

    /// Includes authored writes to fresh locals. Internal pushes that build
    /// the result of a map or filter leave the allocation unmarked.
    pub(super) fn has_writes(&self) -> bool {
        self.write_count != 0
    }

    /// Checks the result and captures against the heap at initializer entry.
    /// Writes during evaluation also prevent replay of a stateful callback.
    pub(super) fn replay_safe(&self, graph: &mut Graph, key: &Key, source: Span) -> Result<bool> {
        let before = self
            .initializer_writes
            .get(&source.start)
            .copied()
            .unwrap_or_default();
        if self.write_count == before {
            return Ok(true);
        }
        let written = |id: &usize| self.heap.changed(*id, before);
        let changed = |key: &Key| match self.env.get(key) {
            Some(Binding::Mutable(_, _, site)) if written(site) => true,
            Some(Binding::Local(value) | Binding::Mutable(_, value, _)) => {
                value.allocations.ids.iter().any(written)
            }
            _ => false,
        };
        Ok(self.last_unknown_write <= before
            && !changed(key)
            && !graph.captures(key, source)?.iter().any(changed))
    }

    /// Notes that the write just made took elements out of `array`.
    pub(super) fn array_removal(&mut self, array: &Value) {
        self.heap.mark_removal(&array.allocations, self.write_count);
    }

    /// Whether `array` lost elements since the write number `before`.
    pub(super) fn removed_since(&self, array: &Value, before: usize) -> bool {
        let mut ids = array.allocations.ids.iter();
        ids.any(|&id| self.heap.removed(id, before))
    }

    /// Whether `array` changed since the write number `before`.
    pub(super) fn array_changed(&self, array: &Value, before: usize) -> bool {
        let mut ids = array.allocations.ids.iter();
        ids.any(|&id| self.heap.changed(id, before))
    }

    pub(super) fn writes_so_far(&self) -> usize {
        self.write_count
    }

    /// Marks the boundary between captured allocations and callback locals.
    pub(super) fn callback_start(&self) -> (usize, usize) {
        (self.next_allocation.get(), self.write_count)
    }

    pub(super) fn wrote_capture(
        &self,
        (first_local, before): (usize, usize),
        budget: &mut Budget,
    ) -> Result<bool> {
        if self.write_count <= before {
            return Ok(false);
        }
        if self.last_unknown_write > before {
            return Ok(true);
        }
        self.heap
            .wrote_capture(first_local, before, &self.file, budget)
    }

    /// Reports whether a binding holds a value that changed since `before`.
    /// A write to an unknown allocation can reach any binding.
    pub(super) fn changed_since(&self, key: &Key, before: usize) -> bool {
        let value = match self.env.get(key) {
            Some(Binding::Mutable(_, value, site)) => {
                if self.heap.changed(*site, before) {
                    return true;
                }
                value
            }
            Some(Binding::Local(value)) => value,
            _ => return false,
        };
        let ids = &value.allocations.ids;
        self.last_unknown_write > before && !ids.is_empty()
            || ids.iter().any(|&id| self.heap.changed(id, before))
    }

    pub(super) fn collection_write(
        &mut self,
        collection: &mut Value,
        budget: &mut Budget,
    ) -> Result<()> {
        self.write_count += 1;
        if collection.allocations.escapes() {
            self.last_unknown_write = self.write_count;
        }
        collection.trace.extend(self.branch.iter().cloned());
        let affected = self.heap.mutate(
            &collection.allocations,
            &collection.trace,
            self.write_count,
            &self.file,
            budget,
        )?;
        if collection.trace.is_empty() {
            return Ok(());
        }
        let local = match self.definition(collection.id) {
            Some(Operation::LocalGet { local }) => Some(*local),
            _ => None,
        };
        let work = flow::TRACE_ENTRY_WORK * collection.trace.len();
        for binding in self.env.values_mut() {
            // Parameters can have a local slot without a known allocation.
            let value = match binding {
                Binding::Local(value) if value.id == collection.id => value,
                Binding::Mutable(id, value, _) if Some(*id) == local => value,
                Binding::Local(value) | Binding::Mutable(_, value, _)
                    if !value.allocations.ids.is_disjoint(&affected) =>
                {
                    value
                }
                _ => continue,
            };
            budget.charge(&self.file, work)?;
            Value::make_mut(value, &self.file, budget)?
                .trace
                .extend(collection.trace.iter().cloned());
        }
        Ok(())
    }

    /// Captured locals whose traces grew through assignment at this site.
    /// A write through an alias alone does not establish that the local
    /// receives the branch on every lowering pass.
    pub(super) fn assigned_since(&self, incoming: &Frame) -> Set<LocalId> {
        self.env
            .iter()
            .filter_map(|(key, binding)| {
                let Binding::Mutable(id, value, site) = binding else {
                    return None;
                };
                let Binding::Mutable(_, original, _) = incoming.env.get(key)? else {
                    return None;
                };
                (value.trace.len() > original.trace.len()
                    && self.heap.changed(*site, incoming.write_count))
                .then_some(*id)
            })
            .collect()
    }

    fn binding_work(&self) -> usize {
        self.env
            .values()
            .filter_map(Binding::value)
            .map(Value::fact_work)
            .sum()
    }

    /// Charges the heap copy before cloning the frame. Write traces stay shared.
    pub(super) fn clone_with_budget(&self, budget: &mut Budget) -> Result<Self> {
        self.heap.charge(&self.file, budget)?;
        Ok(self.clone())
    }

    // Join captured bindings without exporting child-local value slots.
    // Loops repeat the transfer while the entry facts grow.
    pub(super) fn merge_bindings(&mut self, inner: &Frame, budget: &mut Budget) -> Result<bool> {
        budget.charge(
            &self.file,
            flow::TRACE_ENTRY_WORK
                * (inner.return_trace.len() + inner.return_allocations.ids.len()),
        )?;
        budget.charge(&self.file, inner.rows.work())?;
        self.rows.merge(
            &inner.rows,
            self.types.len(),
            inner.path.len(),
            inner.left(),
        );
        self.write_count = self.write_count.max(inner.write_count);
        self.last_unknown_write = self.last_unknown_write.max(inner.last_unknown_write);
        self.return_trace.extend(inner.return_trace.iter().cloned());
        let mut changed = self.return_allocations.merge(&inner.return_allocations);
        changed |= self.heap.merge(&inner.heap, &self.file, budget)?;

        for (key, binding) in &mut self.env {
            let (target, value) = match (binding, inner.env.get(key)) {
                (Binding::Mutable(id, target, _), Some(Binding::Mutable(other, value, _)))
                    if id == other =>
                {
                    (target, value)
                }
                (Binding::Local(target), Some(Binding::Local(value))) if target.id == value.id => {
                    (target, value)
                }
                _ => continue,
            };
            if !Rc::ptr_eq(target, value) {
                budget.charge(&self.file, value.fact_work())?;
                changed |= Value::make_mut(target, &self.file, budget)?.merge(value);
            }
        }
        Ok(changed)
    }

    /// Leaves the enclosing block whose path has `target` entries.
    pub(super) fn leave(&self, target: usize) -> Exit {
        Exit::Branch {
            target: Branch {
                kind: BranchKind::Leave,
                depth: ((self.path.len() - target) / 2) as u32,
                arguments: vec![],
            },
        }
    }

    /// The length of the path of the outermost block that the exit leaves.
    /// The function itself has the length zero.
    fn left(&self) -> usize {
        match &self.block.exit {
            Exit::Return { .. } | Exit::Fault { .. } | Exit::InvalidValue => 0,
            Exit::Branch { target } if target.kind == BranchKind::Leave => {
                self.path.len() - 2 * target.depth as usize
            }
            _ => self.path.len(),
        }
    }

    /// Reports whether a nested block has already ended in `return`, `throw`,
    /// `break` or `continue`. The code after such a statement never runs.
    pub(super) fn ended(&self) -> bool {
        !self.path.is_empty() && !matches!(self.block.exit, Exit::Yield { .. })
    }

    /// Effect-only instructions do not consume SSA IDs.
    pub(super) fn definition(&self, value: ValueId) -> Option<&Operation> {
        let index = value.0 as usize;
        if index < self.block.parameters.len() {
            return None;
        }
        let offset = self.types.len().checked_sub(index + 1)?;
        self.block
            .instructions
            .iter()
            .rev()
            .filter(|i| i.result.is_some())
            .nth(offset)
            .map(|i| &i.operation)
    }

    pub fn site(&self) -> InstructionSite {
        InstructionSite {
            function: self.id,
            block_path: self.path.clone(),
            instruction: self.block.instructions.len() as u32,
        }
    }

    pub(super) fn effect(&mut self, operation: Operation) {
        self.block.instructions.push(Instruction {
            operation,
            result: None,
        });
    }

    /// What a pattern `{ name }` for `b` binds.
    fn part(&self, b: &Binding, name: &str) -> Result<Binding> {
        Ok(match b {
            Binding::Dialog(m) => m
                .get(name)
                .cloned()
                .ok_or_else(|| self.fail("unknown dialog output"))?,
            Binding::State => Binding::Field(name.into()),
            Binding::Context => Binding::ContextField(name.into()),
            Binding::Event => Binding::EventField(name.into()),
            Binding::EventField(root) => Binding::EventPath(root.clone(), vec![name.into()]),
            Binding::EventPath(root, path) => {
                let mut path = path.clone();
                path.push(name.into());
                Binding::EventPath(root.clone(), path)
            }
            _ => return Err(self.fail("destructure the event or state parameter")),
        })
    }

    pub fn bind(&mut self, p: &BindingPattern, b: Binding) -> Result<()> {
        match p {
            BindingPattern::BindingIdentifier(id) => {
                let s = id
                    .symbol_id
                    .get()
                    .ok_or_else(|| self.fail("missing lexical binding"))?;
                self.env.insert((self.file.clone(), s), b);
            }
            _ => return Err(self.fail("use a fixed binding")),
        }
        Ok(())
    }

    pub fn fail(&self, msg: &str) -> Error {
        Error::error(&self.file, "PLAN-61", msg)
    }
}

pub(super) const NEVER_ONE_ROW: &str = "One side is a stored row, and the other is a copy or a row of \
                                        another list, so they are never the same. If a field \
                                        should hold the row itself, its type has to be an \
                                        `interface` that only one list uses. Otherwise compare \
                                        a field of both, as in `a.name === b.name`";
pub(super) const TWO_RECORDS: &str = "These two records have different types and cannot be compared or added. \
                                      Use a field of both, as in `a.name === b.name`";

const RECORD_IS_FIXED: &str = "A record cannot be changed. Assign a new one, such as \
                               `{ ...record, field: value }`, to a `let`.";

/// Says what to write if a call gives a row to a parameter with a record as its
/// default.
const ROW_OR_DEFAULT: &str = "The default of this parameter is a record, and the call gives a \
                              stored row that can be absent. Choose at the call, as in \
                              `row ? show(row) : show()`.";

impl<'a> Lower<'a, '_> {
    fn instance_input(&self, slot: &Slot) -> bool {
        self.plan.inputs.get(&slot.input).is_some_and(|input| {
            matches!(
                self.plan.types[input.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Instance { .. }
                }
            )
        })
    }

    /// Represents a possibly absent column by its payload type and presence bit.
    pub(super) fn sparse_field(&self, ty: TypeId) -> FieldType {
        if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize] {
            FieldType {
                optional: true,
                ..field_type(value)
            }
        } else {
            field_type(ty)
        }
    }

    pub(super) fn frame(&mut self, file: &str, pure: bool) -> Frame {
        let id = FunctionId(self.plan.functions.len() as u32);
        let frame = Frame::empty(file, id, pure);
        self.plan
            .functions
            .push(commonfabric_core_ir::plan::Function {
                signature: TypeId(0),
                body: frame.block.clone(),
                kind: FunctionKind::Pure,
                locals: vec![],
                effects: Default::default(),
                calls: Default::default(),
                result_label: LabelExpr::Dynamic,
            });
        frame
    }

    pub(super) fn finish(
        &mut self,
        frame: Frame,
        result: TypeId,
        handler: bool,
    ) -> Result<FunctionId> {
        let count = frame.block.parameters.len();
        if count > MAX_PARAMETERS {
            return Err(frame.fail(&format!(
                "this code receives {count} separate values, and it can receive at most {MAX_PARAMETERS}. Put some of them in one object, or use fewer"
            )));
        }
        let signature = self.ty(TypeDef::Signature {
            parameters: frame.block.parameters.clone(),
            result,
        });
        let (effects, calls) = flow::derive(&self.plan, &frame.block)?;
        let writes = !effects.effects.is_empty()
            || !effects.writes.is_empty()
            || !effects.removes.is_empty()
            || !effects.writes_through_parameters.is_empty()
            || !effects.creates.is_empty()
            || !effects.creates_instances.is_empty()
            || !effects.sends.is_empty()
            || !effects.context.is_empty();
        if frame.pure && writes {
            return Err(frame.fail("write in pure function"));
        }
        let id = frame.id;
        let f = &mut self.plan.functions[id.0 as usize];
        f.signature = signature;
        f.body = frame.block;
        f.calls = calls;
        f.effects = effects;
        if handler || writes || (!frame.pure && !f.effects.reads.relations.is_empty()) {
            f.kind = FunctionKind::Handler
        }
        f.result_label = flow::result(&f.body, &f.effects);
        self.plan.labels.insert(
            LabelTarget::FunctionResult { function: id },
            f.result_label.clone(),
        );
        Ok(id)
    }

    /// Omits each state argument that no instruction uses, as if the author
    /// had left the field out of the handler's state type. A browser holds
    /// only some of an instance's inputs and refuses a handler that asks for
    /// another. A captured row keeps its argument.
    fn compact_state(&self, f: &mut Frame) -> Result<Option<Map<ValueId, ValueId>>> {
        let candidates = f
            .slots
            .values()
            .map(|value| value.id)
            .filter(|id| (id.0 as usize) < f.block.parameters.len())
            .collect();
        view::compact_arguments(&mut f.block, candidates)
    }

    pub(super) fn handler(
        &mut self,
        key: &(String, u32),
        id: HandlerId,
        body: Body<'a>,
        args: &[Ty],
    ) -> Result<Trace> {
        let file = key.0.as_str();
        let mut f = self.frame(file, false);
        let replaced = self.graph.replaced_instances(file, body)?;
        let event = match &args[0] {
            Ty::Void | Ty::Undefined => Map::new(),
            t => t
                .fields()
                .cloned()
                .unwrap_or_else(|| Map::from([("value".into(), Field::new(t.clone()))])),
        };
        let mut fields = Map::new();
        for (i, (name, field)) in event.iter().enumerate() {
            if schema::attribute(field, "Confidential").is_some() {
                let owner = self
                    .lock
                    .handlers
                    .active
                    .iter()
                    .find(|(_, v)| **v == id.0)
                    .ok_or_else(|| Error::error("", "PLAN-45", "missing handler owner"))?
                    .0
                    .clone();
                let floor = self
                    .policy(&format!("{owner}.{name}"), field, "Confidential")?
                    .ok_or_else(|| Error::error("", "PLAN-45", "missing event policy"))?;
                self.plan
                    .interface
                    .event_floors
                    .entry(id)
                    .or_default()
                    .insert(FieldId(i as u32), floor);
            }
            if let Some((policy, _)) = field.attributes.iter().find(|(n, _)| {
                !matches!(
                    n.as_str(),
                    "Default"
                        | "PerSpace"
                        | "PerSession"
                        | "Presence"
                        | "PerUser"
                        | "Confidential"
                        | "RequiresMemberIntegrity"
                )
            }) {
                return Err(self.graph.error(
                    file,
                    body.params.span,
                    "PLAN-50",
                    crate::advice::unsupported(policy, name),
                ));
            }
            let ty = self.scalar(&field.ty)?;
            if let Some(Ty::Tuple(path)) = schema::attribute(field, "RequiresMemberIntegrity") {
                let [Ty::Literal(member), Ty::Literal(label), evidence] = path.as_slice() else {
                    return Err(f.fail("expected a member path and evidence"));
                };
                let rel = self.relation(ty)?;
                let name_str = std::str::from_utf8(member.index_key())
                    .map_err(|_| f.fail("invalid field name"))?;
                let via = FieldId(
                    *self.lock.fields[&rel.0]
                        .active
                        .get(name_str)
                        .ok_or_else(|| f.fail("unknown member"))?,
                );
                let slot = &self.plan.relations[&rel].fields[&via].ty;
                let TypeDef::Reference {
                    kind: RefKind::Instance { interface },
                } = self.plan.types[slot.ty.0 as usize]
                else {
                    return Err(f.fail("expected instance field"));
                };
                let (&export, _) = self.plan.interface.requires[&interface]
                    .outputs
                    .iter()
                    .find(|(_, e)| e.name.current == *label)
                    .ok_or_else(|| f.fail("unknown instance export"))?;
                let owner = self
                    .lock
                    .handlers
                    .active
                    .iter()
                    .find(|(_, v)| **v == id.0)
                    .ok_or_else(|| f.fail("unknown handler"))?
                    .0
                    .clone();
                let mut claim = Field::new(Ty::Void);
                claim
                    .attributes
                    .push(("RequiresIntegrity".into(), Some(evidence.clone())));
                let policy = self
                    .requirement(&format!("{owner}.{name}"), &claim)?
                    .ok_or_else(|| f.fail("missing requirement"))?;
                self.plan
                    .interface
                    .member_requirements
                    .entry(id)
                    .or_default()
                    .insert(
                        FieldId(i as u32),
                        MemberRequirement {
                            via,
                            interface,
                            export,
                            policy,
                        },
                    );
            }
            let field = self.sparse_field(ty);
            fields.insert(FieldId(i as u32), field);
            f.events.insert(name.clone(), (FieldId(i as u32), ty));
        }
        self.events.insert(
            id,
            f.events
                .iter()
                .map(|(n, (id, _))| (n.clone(), *id))
                .collect(),
        );
        let argument_row_type = self.ty(TypeDef::Row { fields });
        f.event = Some(f.param(argument_row_type));
        let mut state = Map::new();
        // A pattern with a default reads its field, so it comes after the last
        // parameter of the frame.
        let mut patterns = vec![];
        for (i, p) in body.params.items.iter().enumerate() {
            if p.initializer.is_some() || p.optional {
                return Err(self.graph.error(
                    &f.file,
                    p.span,
                    "PLAN-61",
                    "A handler always gets its event and its state, so its parameters have no \
                     default and no `?`. Give a default to a field, as in `{ title = \"\" }`.",
                ));
            }
            match i {
                0 if args[0].fields().is_none() && !event.is_empty() => {
                    patterns.push((&p.pattern, Binding::EventField("value".into())))
                }
                0 => patterns.push((&p.pattern, Binding::Event)),
                1 => {
                    for name in args[1]
                        .fields()
                        .ok_or_else(|| f.fail("expected handler state"))?
                        .keys()
                    {
                        let Some(slot) = self.state.get(name) else {
                            let owner = self
                                .lock
                                .handlers
                                .active
                                .iter()
                                .find(|(_, v)| **v == id.0)
                                .ok_or_else(|| f.fail("unknown handler"))?
                                .0
                                .clone();
                            let input = InputId(
                                *self
                                    .lock
                                    .exports
                                    .active
                                    .get(&format!("capture:{owner}.{name}"))
                                    .ok_or_else(|| f.fail("unknown handler state field"))?,
                            );
                            let ty = self.scalar(&args[1].fields().unwrap()[name].ty)?;
                            let relation = self.relation(ty)?;
                            let fields: Set<_> = self.plan.relations[&relation]
                                .fields
                                .keys()
                                .copied()
                                .collect();
                            self.plan.inputs.insert(
                                input,
                                InputDef {
                                    ty,
                                    kind: InputKind::Reference {
                                        reads: fields.clone(),
                                        writes: fields,
                                    },
                                    default: None,
                                    wish: None,
                                    scope: None,
                                    requires_integrity: None,
                                },
                            );
                            let v = f.param(ty);
                            state.insert(ParameterId(v.id.0), input);
                            f.snapshots.insert(name.clone(), v);
                            continue;
                        };
                        if slot.writable.is_none()
                            && self
                                .applications
                                .range(
                                    (f.file.clone(), body.body.span.start)
                                        ..(f.file.clone(), body.body.span.end),
                                )
                                .next()
                                .is_some()
                            && matches!(
                                self.plan.types[self.plan.inputs[&slot.input].ty.0 as usize],
                                TypeDef::Reference {
                                    kind: RefKind::Collection { .. }
                                }
                            )
                        {
                            let value = f.param(self.plan.inputs[&slot.input].ty);
                            state.insert(ParameterId(value.id.0), slot.input);
                            f.slots.insert(name.clone(), value);
                        }
                        if let Some(input) = slot.writable {
                            // A mounted child and a read-only handler receive the handle
                            // directly. Only a replacing entry needs the writable column.
                            let input = if self.plan.inputs[&slot.input].wish.is_some()
                                || (self.instance_input(slot)
                                    && (!self.entry || !replaced.contains(name)))
                                || matches!(
                                    self.plan.types[self.plan.inputs[&slot.input].ty.0 as usize],
                                    TypeDef::Reference {
                                        kind: RefKind::Verb { .. }
                                    }
                                ) {
                                slot.input
                            } else {
                                input
                            };
                            let v = f.param(self.plan.inputs[&input].ty);
                            state.insert(ParameterId(v.id.0), input);
                            f.slots.insert(name.clone(), v);
                        }
                    }
                    patterns.push((&p.pattern, Binding::State));
                }
                2 => patterns.push((&p.pattern, Binding::Context)),
                _ => return Err(f.fail("unsupported handler context")),
            }
        }
        for (pattern, binding) in patterns {
            self.bind_fields(&mut f, pattern, binding)?;
        }
        if let Some(state) = body.params.items.get(1) {
            self.snapshot(&mut f, state.span)?;
        }
        let mut opens = self.graph.facts.opened_handlers.contains(key);
        let several = self.graph.facts.handler_results.get(key).cloned();
        if let Some(result) = &several {
            f.returns = if opens {
                let ty = self.opened_type(&mut f, body)?;
                opens = ty.is_some();
                ty.map(|ty| match result {
                    Ty::Optional(_) => self.optional(ty),
                    _ => ty,
                })
            } else {
                Some(self.scalar(result)?)
            };
        }
        if opens {
            self.plan.interface.opened_handlers.insert(id);
        }
        let result = match self.body(&mut f, body)? {
            Some(value) => value.ty,
            None => self.ty(TypeDef::Unit),
        };
        let returned = if let Some(result) = several {
            result
        } else if let Some(expr) = body.last_returned()
            && self.plan.types[result.0 as usize] != TypeDef::Unit
        {
            self.graph.checked(file, expr.span())?.clone()
        } else {
            Ty::Void
        };
        self.tool_signatures.insert(id, (args[0].clone(), returned));
        if let Some(ids) = self.compact_state(&mut f)? {
            state = state
                .into_iter()
                .filter_map(|(param, input)| {
                    ids.get(&ValueId(param.0))
                        .map(|id| (ParameterId(id.0), input))
                })
                .collect();
        }
        let observations = std::mem::take(&mut f.branch);
        let function = self.finish(f, result, true)?;
        let effects = self.plan.functions[function.0 as usize].effects.clone();
        let handler = HandlerDef {
            function,
            argument_row_type,
            state,
            result,
            exported_verb: None,
            bound: false,
            effects,
        };
        if self.server_only(function) && self.changes_session(&handler) {
            return Err(self.plan_error(
                file,
                body.params.span,
                "This handler calls htmlToMarkdown or parseMail, so only the server runs it, and \
                 the server does not keep changes to `PerSession` state. Store the result in a \
                 `PerUser` or `PerSpace` field, and change `PerSession` state in another handler.",
            ));
        }
        self.plan.handlers.insert(id, handler);
        Ok(observations)
    }

    /// Finds the type of the row or instance that a handler opens. The checked
    /// type does not name the list of a row, so this lowers the body as far as
    /// the first `open` and drops what that added.
    fn opened_type(&mut self, f: &mut Frame, body: Body<'a>) -> Result<Option<TypeId>> {
        let before = self.checkpoint(f);
        f.opens = true;
        let mut first = f.clone_with_budget(self.graph.budget)?;
        first.returns = Some(self.ty(TypeDef::Unit));
        let lowered = self.body(&mut first, body);
        self.loop_assignments = None;
        self.restore(f, &before);
        match self.opened.take() {
            Some(ty) => Ok(Some(ty)),
            None => lowered.map(|_| None),
        }
    }

    pub(super) fn binding(&self, f: &Frame, e: &Expression) -> Option<Binding> {
        match e.get_inner_expression() {
            Expression::Identifier(id) => f.env.get(&self.graph.symbol(&f.file, id)?).cloned(),
            Expression::StaticMemberExpression(m) => match self.binding(f, &m.object)? {
                Binding::Dialog(fields) => fields.get(m.property.name.as_str()).cloned(),
                Binding::State => Some(Binding::Field(m.property.name.to_string())),
                Binding::Context => Some(Binding::ContextField(m.property.name.to_string())),
                Binding::Event => Some(Binding::EventField(m.property.name.to_string())),
                _ => None,
            },
            _ => None,
        }
    }

    /// Reads the value that a name stands for.
    fn read_binding(&mut self, f: &mut Frame, b: Binding, s: Span) -> Result<Value> {
        match b {
            Binding::Field(name) => self.read(f, &name, s),
            Binding::Local(v) => Ok(Rc::unwrap_or_clone(v)),
            Binding::Mutable(local, v, _) => Ok(f
                .push(v.ty, Operation::LocalGet { local }, v.trace.clone())
                .with_allocations(v.allocations.clone())),
            Binding::EventPath(name, path) => {
                let (field, ty) = f.events[&name];
                let row = f.event.as_ref().ok_or_else(|| f.fail("missing event"))?.id;
                let mut value = f.push(
                    ty,
                    Operation::RowGet { row, field },
                    [self.influence(f, &name, s, None, true)].into(),
                );
                for name in path {
                    value = self.member(f, value, &name, s)?
                }
                Ok(value)
            }
            Binding::ContextField(name) if f.pure && name == "time" => {
                Err(self.graph.error(&f.file, s, "LANG-47", TIME))
            }
            Binding::ContextField(name) if f.pure => {
                let mut value = f
                    .context
                    .get(&name)
                    .cloned()
                    .ok_or_else(|| f.fail("unbound pattern context"))?;
                value
                    .trace
                    .insert(self.influence(f, &name, s, None, name == "viewer"));
                if name == "utcDay" {
                    return Ok(f.push(
                        self.ty(TypeDef::Number),
                        Operation::ContextNumber { value: value.id },
                        value.trace,
                    ));
                }
                Ok(value)
            }
            Binding::ContextField(name) => {
                let trace = Trace::from([self.influence(f, &name, s, None, true)]);
                if matches!(name.as_str(), "issuer" | "sessionKey") {
                    let ty = self.ty(TypeDef::Principal);
                    return Ok(f.push(
                        ty,
                        Operation::Context {
                            value: if name == "sessionKey" {
                                ContextValue::SessionKey
                            } else {
                                ContextValue::Principal
                            },
                        },
                        trace,
                    ));
                }
                if !matches!(name.as_str(), "time" | "utcDay") {
                    return Err(self.graph.error(
                        &f.file,
                        s,
                        "PLAN-61",
                        "unsupported handler context member",
                    ));
                }
                let seconds = self.event_seconds(f, trace);
                let number = seconds.ty;
                if name == "time" {
                    return Ok(seconds);
                }
                let day = self.literal(
                    f,
                    TypeDef::Number,
                    Literal::Number {
                        value: Number::new(86400.),
                    },
                );
                let days = self.binary(f, seconds, "/", day)?;
                let floor = commonfabric_core_oplib::profile::BootstrapLibraryOp::MathFloor;
                Ok(f.push(
                    number,
                    Operation::Library {
                        op: LibraryOpId(floor as u32),
                        arguments: vec![days.id],
                        regex: None,
                    },
                    days.trace,
                ))
            }
            Binding::Event => self.whole_event(f, s),
            Binding::EventField(name) => self.event_field(f, &name, s),
            Binding::ProtectedComparatorCapture => Err(f.fail(
                "A comparator in an `Array.from` mapper cannot capture the source `Map` or `Set`.",
            )),
            _ => Err(f.fail("read a named scalar field")),
        }
    }

    /// Binds the names of a parameter that stands for an event,
    /// the state or the context. A name without a default reads its field where
    /// it is used. Other patterns read the field here.
    pub(super) fn bind_fields(
        &mut self,
        f: &mut Frame,
        p: &'a BindingPattern<'a>,
        b: Binding,
    ) -> Result<()> {
        let whole = matches!(b, Binding::Event | Binding::State | Binding::Context);
        let parts = whole
            || matches!(
                b,
                Binding::Dialog(_) | Binding::EventField(_) | Binding::EventPath(..)
            );
        match p {
            BindingPattern::BindingIdentifier(_) => f.bind(p, b),
            BindingPattern::ObjectPattern(o) if o.rest.is_none() && parts => {
                for prop in &o.properties {
                    let name = prop
                        .key
                        .static_name()
                        .filter(|_| !prop.computed)
                        .ok_or_else(|| {
                            let message = "Name the field to read, as in `{ title }`.";
                            self.graph.error(&f.file, prop.span, "PLAN-61", message)
                        })?;
                    let field = f.part(&b, &name)?;
                    self.bind_fields(f, &prop.value, field)?;
                }
                Ok(())
            }
            _ if whole => Err(self.graph.error(
                &f.file,
                p.span(),
                "PLAN-61",
                "Name each field of this parameter, as in `{ title, done }`, or give the \
                 parameter one name.",
            )),
            _ if matches!(b, Binding::Field(_)) => Err(self.graph.error(
                &f.file,
                p.span(),
                "PLAN-61",
                "A pattern for a state field cannot give a default or take the field apart. \
                 Declare the default in the state type, as in `count: Default<number, 0>`, and \
                 take the field apart in a `const`.",
            )),
            _ => {
                let value = self.read_binding(f, b, p.span())?;
                self.bind_value(f, p, value)
            }
        }
    }

    pub(super) fn influence(
        &self,
        f: &Frame,
        name: &str,
        span: Span,
        policy: Option<PolicyId>,
        dynamic: bool,
    ) -> Rc<Influence> {
        Rc::new(Influence {
            file: f.file.clone(),
            start: span.start,
            length: span.end - span.start,
            function: f.id.0,
            read: name.into(),
            location: flow::location(&self.graph.error(&f.file, span, "D18", "read")),
            calls: f
                .calls
                .iter()
                .map(|(location, _)| location.clone())
                .collect(),
            input: None,
            policy: policy.map(|id| id.0),
            dynamic,
        })
    }

    fn snapshot(&mut self, f: &mut Frame, span: Span) -> Result<()> {
        let fields = f
            .env
            .iter()
            .filter_map(|(key, b)| {
                if let Binding::Field(name) = b
                    && let Some(slot) = self.state.get(name)
                    && !slot.explicit_ref
                    && !(f.pure && self.instance_input(slot))
                    && slot.field.is_some()
                {
                    return Some((key.clone(), name.clone()));
                }
                None
            })
            .collect::<Vec<_>>();
        for (key, name) in fields {
            let value = self.read(f, &name, span)?;
            f.env.insert(key, Binding::Local(value.into()));
        }
        Ok(())
    }

    pub(super) fn read(&mut self, f: &mut Frame, name: &str, span: Span) -> Result<Value> {
        if let Some(v) = f.snapshots.get(name) {
            return Ok(v.clone());
        }
        let slot = self
            .state
            .get(name)
            .ok_or_else(|| f.fail("unknown state field"))?;
        let rel = &self.plan.relations[&slot.relation];
        let Some(field) = slot.field else {
            let trace: Trace = [self.influence(
                f,
                name,
                span,
                rel.policies.existence,
                rel.policies.write_ceiling != rel.policies.declared_floor,
            )]
            .into();
            if f.pure {
                let v = f
                    .slots
                    .get(name)
                    .ok_or_else(|| f.fail("missing collection binding"))?;
                // A projection source runs before its guard. Keep private membership
                // reads in the selected arm so other viewers never scan the rows.
                // Loops share the projection snapshot across all iterations.
                if !f.path.is_empty()
                    && !f.in_loop
                    && rel.policies.existence.is_some()
                    && matches!(rel.source, RelationSource::Stored)
                    && let TypeDef::Array { element } = self.plan.types[v.ty.0 as usize]
                {
                    let ty = v.ty;
                    let query = self.private_scan(slot.relation, element);
                    return Ok(f.push(
                        ty,
                        Operation::Query {
                            query,
                            arguments: vec![],
                            cardinality: Cardinality::Many,
                        },
                        trace,
                    ));
                }
                return Ok(Value { trace, ..v.clone() });
            }
            f.branch.extend(trace.iter().cloned());
            let relation = slot.relation;
            let row_type = rel.row_type;
            let element = self.ty(TypeDef::Reference {
                kind: RefKind::RowRef { row_type },
            });
            let array = self.ty(TypeDef::Array { element });
            return Ok(f.push(array, Operation::RowScan { relation }, trace));
        };
        // A handler without the list is refused as a whole (DATA-93).
        if f.pure && self.is_wished_list(slot.input) && !f.ready.contains(&slot.input) {
            return Err(f.fail("handle refusal before reading a wished collection"));
        }
        let def = &rel.fields[&field];
        let mut read = self.influence(
            f,
            name,
            span,
            def.floor,
            def.write_ceiling.is_some() && def.write_ceiling != def.floor,
        );
        Rc::make_mut(&mut read).input = Some(slot.input.0);
        let trace: Trace = [read].into();
        let v = f
            .slots
            .get(name)
            .ok_or_else(|| f.fail("unbound state field"))?;
        if f.pure
            || self.plan.inputs[&slot.input].wish.is_some()
            || matches!(
                self.plan.types[v.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Instance { .. } | RefKind::Verb { .. }
                }
            )
        {
            if !matches!(
                self.plan.types[v.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::FieldRef { .. }
                }
            ) {
                return Ok(Value { trace, ..v.clone() });
            }
        } else {
            f.branch.extend(trace.iter().cloned());
        }
        let ty = self.read_type(&def.ty.clone());
        Ok(f.push(ty, Operation::FieldGet { reference: v.id }, trace))
    }

    // A writable binding identifies a field, but the label of an event,
    // an indirect destination, or a path-dependent read needs the runtime.
    pub(super) fn read_label(&self, trace: &Trace) -> LabelExpr {
        if trace.is_empty() || trace.iter().any(|i| i.dynamic) {
            return LabelExpr::Dynamic;
        }
        let mut terms = vec![];
        for name in trace.iter().map(|i| &i.read).collect::<Set<_>>() {
            let Some(slot) = self.state.get(name) else {
                return LabelExpr::Dynamic;
            };
            let relation = slot.relation;
            terms.push(match slot.field {
                Some(field) => LabelExpr::Field {
                    field: FieldUse { relation, field },
                },
                None => LabelExpr::Existence { relation },
            });
        }
        LabelExpr::Join { terms }
    }

    pub(super) fn notice_total(&mut self, f: &Frame, rows: &Expression, at: Span) {
        if !f.pure {
            return;
        }
        let mut source = rows;
        while let Expression::CallExpression(call) = source.get_inner_expression()
            && let Some(member) = call.callee.as_member_expression()
            && matches!(
                member.static_property_name(),
                Some("filter" | "toSorted" | "toReversed" | "slice")
            )
        {
            source = member.object();
        }
        if let Some(Binding::Field(name)) = self.binding(f, source)
            && let Some(slot) = self.state.get(&name)
            && slot.field.is_none()
            && let Some(id) = self.plan.relations[&slot.relation].policies.existence
            && flow::restricts_readers(&self.plan.policies[&id])
        {
            self.notice(&f.file, at, "D18", &crate::advice::total(&name));
        }
    }

    pub(super) fn write_flow(
        &self,
        f: &Frame,
        span: Span,
        name: &str,
        value: Trace,
        policies: &RelationPolicies,
        def: Option<&FieldDef>,
    ) -> Sink {
        let site = f.site();
        let ceiling = [
            policies.declared_floor,
            policies.write_ceiling,
            def.and_then(|d| d.floor),
            def.and_then(|d| d.write_ceiling),
            def.and_then(|d| d.ty.requires_integrity),
        ]
        .into_iter()
        .flatten()
        .collect();
        Sink {
            write: true,
            membership: false,
            observes_replaced: false,
            direct: None,
            destination: Trace::new(),
            site,
            at: self.graph.error(&f.file, span, "D18", "unknown policy"),
            name: format!("write to {name}"),
            value,
            branch: f.branch.clone(),
            earlier: f.earlier.clone(),
            ceiling,
            // A collection's writers govern membership. Each field has its own.
            writers: def.map_or(policies.authorized_writers, |field| field.write_ceiling),
            dynamic: policies.authorized_writers.is_some(),
        }
    }

    pub(super) fn sink(
        &mut self,
        f: &Frame,
        span: Span,
        name: &str,
        value: Trace,
        policies: &RelationPolicies,
        def: Option<&FieldDef>,
    ) -> Result<&mut Sink> {
        let sink = self.write_flow(f, span, name, value, policies, def);
        let control = flow::control(&sink.branch, &sink.earlier, &f.file, self.graph.budget)?;
        let site = &sink.site;
        let labels = [
            (
                LabelTarget::SinkValue { site: site.clone() },
                self.read_label(&sink.value),
            ),
            (
                LabelTarget::SinkBranch { site: site.clone() },
                self.read_label(&control),
            ),
            (
                LabelTarget::SinkDestination { site: site.clone() },
                LabelExpr::Dynamic,
            ),
        ];
        self.plan.labels.extend(labels);
        self.sinks.push(sink);
        Ok(self.sinks.last_mut().unwrap())
    }

    fn write_value(
        &mut self,
        f: &mut Frame,
        name: &str,
        span: Span,
        e: &'a Expression<'a>,
    ) -> Result<()> {
        let slot = self
            .state
            .get(name)
            .ok_or_else(|| f.fail("unknown state field"))?;
        let field = slot.field.ok_or_else(|| f.fail("use a singleton field"))?;
        let def = self.plan.relations[&slot.relation].fields[&field]
            .ty
            .clone();
        let ty = self.read_type(&def);
        let value = self.expected(f, e, ty)?;
        self.write(f, name, span, value)
    }

    pub(super) fn write(
        &mut self,
        f: &mut Frame,
        name: &str,
        span: Span,
        value: Value,
    ) -> Result<()> {
        let reference = f
            .slots
            .get(name)
            .filter(|_| !f.pure)
            .ok_or_else(|| {
                self.graph
                    .error(&f.file, span, "PLAN-37", "write outside handler")
            })?
            .id;
        let slot = &self.state[name];
        let relation = slot.relation;
        let field = slot.field.ok_or_else(|| f.fail("use a singleton field"))?;
        let rel = &self.plan.relations[&relation];
        let (def, policies) = (rel.fields[&field].clone(), rel.policies.clone());
        let ty = self.read_type(&def.ty);
        let value = self.cast_value(f, value, ty, span)?;
        self.graph.budget.charge(&f.file, 8 * f.calls.len())?;
        let observes = self.plan.observes_replaced(relation, field);
        let sink = self.sink(f, span, name, value.trace, &policies, Some(&def))?;
        sink.observes_replaced = observes;
        sink.direct = Some(flow::Assignment {
            span,
            field: name.into(),
            calls: f.calls.iter().map(|(_, at)| at.clone()).collect(),
        });
        f.effect(Operation::FieldSet {
            reference,
            value: value.id,
        });
        Ok(())
    }

    /// Reads the event clock shared by all calls in one handler.
    pub(super) fn event_seconds(&mut self, f: &mut Frame, trace: Trace) -> Value {
        let ty = self.ty(TypeDef::Time);
        let time = f.push(
            ty,
            Operation::Context {
                value: ContextValue::Time,
            },
            trace,
        );
        let number = self.ty(TypeDef::Number);
        f.push(
            number,
            Operation::ContextNumber { value: time.id },
            time.trace,
        )
    }

    pub(super) fn literal(&mut self, f: &mut Frame, t: TypeDef, v: Literal) -> Value {
        let ty = self.ty(t);
        let constant = self.constant(ty, v);
        f.push(ty, Operation::Constant { constant }, Trace::new())
    }

    pub(super) fn expr(&mut self, f: &mut Frame, e: &'a Expression<'a>) -> Result<Value> {
        self.expression(f, e)
            .and_then(|value| self.narrow(f, e, value))
            .map_err(|error| self.locate(&f.file, e.span(), error))
    }

    /// Reads a handler argument with its event influence.
    fn event_field(&self, f: &mut Frame, name: &str, span: Span) -> Result<Value> {
        let &(field, ty) = f
            .events
            .get(name)
            .ok_or_else(|| f.fail("unknown event field"))?;
        let row = f.event.as_ref().ok_or_else(|| f.fail("missing event"))?.id;
        Ok(f.push(
            ty,
            Operation::RowGet { row, field },
            [self.influence(f, name, span, None, true)].into(),
        ))
    }

    /// The event as a record, for a use that is not a read of one field.
    fn whole_event(&mut self, f: &mut Frame, span: Span) -> Result<Value> {
        let checked = self.graph.checked(&f.file, span)?.clone();
        let ty = self.scalar(&checked)?;
        let (TypeDef::Record { fields: declared }, Some(given)) =
            (self.plan.types[ty.0 as usize].clone(), checked.fields())
        else {
            return Err(f.fail("read a field of the event"));
        };
        let names = self.names[&ty].clone();
        self.graph.budget.charge(&f.file, 64 * names.len())?;
        let mut fields = vec![];
        for (index, name) in (0..).zip(names.iter()) {
            let value = self.event_field(f, name, span)?;
            let want = self.read_type(&declared[&index]);
            let value = self
                .convert_checked_value(f, value, want, given.get(name).map(|field| &field.ty))
                .map_err(|error| self.locate(&f.file, span, error))?;
            fields.push((index, value));
        }
        self.record_of(f, ty, fields)
    }

    fn expression(&mut self, f: &mut Frame, e: &'a Expression<'a>) -> Result<Value> {
        self.graph.budget.charge(&f.file, 32)?;
        let e = e.get_inner_expression();
        let s = e.span();
        if let Some(b) = self.binding(f, e) {
            if let Some(value) = b.value() {
                self.graph.budget.charge(&f.file, value.fact_work())?;
            }
            return self.read_binding(f, b, s);
        }
        match e {
            Expression::ObjectExpression(_) | Expression::ArrayExpression(_) => {
                let t = self.graph.checked(&f.file, s)?.clone();
                let ty = self.made(&t)?;
                match self.plan.types[ty.0 as usize] {
                    TypeDef::Record { .. } | TypeDef::Array { .. } => {}
                    TypeDef::Reference {
                        kind: RefKind::RowRef { .. },
                    } => {
                        return Err(f.fail(
                            "this type names a stored row, which only a collection creates. Leave the type out to build a plain record",
                        ));
                    }
                    _ => return Err(f.fail("expected a record or array")),
                }
                let ty = match e.get_inner_expression() {
                    Expression::ObjectExpression(literal) => self.row_fields(f, literal, ty),
                    _ => ty,
                };
                let ty = self.kept(f, e, ty)?;
                self.expected(f, e, ty)
            }
            Expression::ChainExpression(c) => {
                if let ChainElement::CallExpression(call) = &c.expression
                    && let Some(member) = call.callee.as_member_expression()
                    && let Some(name) = self.header_name(f, call)
                {
                    return self.chain(f, member, Some(&name));
                }
                if let ChainElement::CallExpression(call) = &c.expression
                    && let Some(member) = call.callee.as_member_expression()
                    && matches!(self.graph.operation(&f.file, call)?,
                        Ty::Method(owner, _) if matches!(**owner, Ty::Match(_)))
                {
                    let index = call
                        .arguments
                        .first()
                        .and_then(Argument::as_expression)
                        .and_then(|e| self.group_number(f, e))
                        .ok_or_else(|| f.fail("read a group of a match by a constant number"))?;
                    return self.chain(f, member, Some(&index.to_string()));
                }
                let member = c
                    .expression
                    .as_member_expression()
                    .ok_or_else(|| f.fail("unsupported optional call"))?;
                self.chain(f, member, None)
            }
            Expression::NewExpression(n) => self.construct(f, n),
            Expression::Identifier(id)
                if matches!(id.name.as_str(), "Infinity" | "NaN")
                    && self.graph.symbol(&f.file, id).is_none() =>
            {
                Ok(self.literal(
                    f,
                    TypeDef::Number,
                    Literal::Number {
                        value: Number::new(if id.name == "NaN" {
                            f64::NAN
                        } else {
                            f64::INFINITY
                        }),
                    },
                ))
            }
            Expression::NumericLiteral(n) => Ok(self.literal(
                f,
                TypeDef::Number,
                Literal::Number {
                    value: Number::new(n.value),
                },
            )),
            Expression::BigIntLiteral(n) => {
                let value = n
                    .value
                    .as_str()
                    .parse()
                    .map_err(|_| f.fail("expected a signed 64-bit integer"))?;
                Ok(self.literal(f, TypeDef::Int, Literal::Int { value }))
            }
            Expression::BooleanLiteral(b) => {
                Ok(self.literal(f, TypeDef::Bool, Literal::Bool { value: b.value }))
            }
            Expression::TemplateLiteral(template) => {
                let mut parts = vec![];
                for (i, q) in template.quasis.iter().enumerate() {
                    let text = crate::frontend::template(q)
                        .ok_or_else(|| f.fail("invalid template escape"))?;
                    parts.push(self.literal(f, TypeDef::String, Literal::String { value: text }));
                    if let Some(e) = template.expressions.get(i) {
                        // The checker requires a printable scalar at each interpolation.
                        let v = self.expr(f, e)?;
                        let v = self.present(f, v)?;
                        parts.push(self.stringify(f, v)?);
                    }
                }
                Ok(if parts.len() == 1 {
                    parts.remove(0)
                } else {
                    self.library(f, Op::StringConcat, TypeDef::String, parts)
                })
            }
            Expression::NullLiteral(_) => {
                let ty = self.null_type();
                Ok(f.push(ty, Operation::Null, Trace::new()))
            }
            Expression::StringLiteral(l) => Ok(self.literal(
                f,
                TypeDef::String,
                Literal::String {
                    value: crate::frontend::literal(l),
                },
            )),
            Expression::UnaryExpression(u) => {
                if u.operator.as_str() == "-"
                    && let Expression::BigIntLiteral(n) = u.argument.get_inner_expression()
                {
                    let value = format!("-{}", n.value)
                        .parse()
                        .map_err(|_| f.fail("expected a signed 64-bit integer"))?;
                    return Ok(self.literal(f, TypeDef::Int, Literal::Int { value }));
                }
                let v = self.expr(f, &u.argument)?;
                let operation = match u.operator.as_str() {
                    "!" => {
                        let test = self.truthy(f, v)?;
                        return Ok(f.push(test.ty, Operation::Not { value: test.id }, test.trace));
                    }
                    "-" if self.plan.types[v.ty.0 as usize] == TypeDef::Number => {
                        Operation::NumberNegate { value: v.id }
                    }
                    "-" if self.plan.types[v.ty.0 as usize] == TypeDef::Int => {
                        Operation::IntNegate { value: v.id }
                    }
                    _ => return Err(f.fail("unsupported unary operation")),
                };
                Ok(f.push(v.ty, operation, v.trace))
            }
            Expression::BinaryExpression(b)
                if matches!(b.operator.as_str(), "===" | "!==")
                    && (self.undefined(f, &b.right) || self.undefined(f, &b.left)) =>
            {
                let tested = if self.undefined(f, &b.right) {
                    &b.left
                } else {
                    &b.right
                };
                let v = self.expr(f, tested)?;
                Ok(self.is_undefined(f, v, b.operator.as_str() == "==="))
            }
            Expression::BinaryExpression(b) => {
                let left = self.expr(f, &b.left)?;
                let right = if matches!(b.operator.as_str(), "===" | "!==") {
                    self.compared(f, &left, &b.right)?
                } else {
                    self.expr(f, &b.right)?
                };
                self.binary(f, left, b.operator.as_str(), right)
            }
            Expression::CallExpression(call) if matches!(self.graph.operation(&f.file,call)?,Ty::Author(n) if n=="open") =>
            {
                let v = self.expr(
                    f,
                    call.arguments[0]
                        .as_expression()
                        .ok_or_else(|| f.fail("expected a reference"))?,
                )?;
                let v = self.present(f, v)?;
                if self.member_records.contains(&v.ty) {
                    Ok(self.instance(f, v)?.0)
                } else {
                    Ok(v)
                }
            }
            Expression::ComputedMemberExpression(m)
                if self.graph.author(&f.file, m.expression.span(), "TITLE") =>
            {
                if let Expression::Identifier(id) = m.object.get_inner_expression()
                    && let Some(Expression::CallExpression(call)) = self
                        .graph
                        .symbol(&f.file, id)
                        .and_then(|k| self.graph.initializer(&k))
                    && self
                        .applications
                        .contains_key(&(f.file.clone(), call.span.start))
                {
                    return self.library_call(f, call, true);
                }
                let v = self.expr(f, &m.object)?;
                self.member(f, v, "[TITLE]", s)
            }
            Expression::ComputedMemberExpression(m) if matches!(m.expression.get_inner_expression(),Expression::Identifier(id) if self.graph.author(&f.file,id.span,"UI")) =>
            {
                let instance = self.expr(f, &m.object)?;
                let (member, _) = self.instance(f, instance)?;
                let op = LibraryOpId::member(LibraryOpId::MEMBER_VIEW, member.ty, ExportFieldId(0))
                    .ok_or_else(|| f.fail("member exceeds plan limits"))?;
                let boolean = self.ty(TypeDef::Bool);
                let mut trace = member.trace;
                trace.insert(self.influence(f, "[UI]", s, None, true));
                Ok(f.push(
                    self.optional(boolean),
                    Operation::Library {
                        op,
                        arguments: vec![member.id],
                        regex: None,
                    },
                    trace,
                ))
            }
            Expression::ComputedMemberExpression(m)
                if matches!(
                    self.graph
                        .checked(&f.file, m.object.get_inner_expression().span())?,
                    Ty::Tuple(_)
                ) =>
            {
                let Expression::NumericLiteral(index) = m.expression.get_inner_expression() else {
                    return Err(f.fail("use a constant tuple index"));
                };
                let v = self.expr(f, &m.object)?;
                self.tuple_field(f, &v, index.value as u32)
            }
            Expression::ComputedMemberExpression(m)
                if matches!(
                    self.graph
                        .checked(&f.file, m.object.get_inner_expression().span())?,
                    Ty::Match(_)
                ) =>
            {
                let index = self
                    .group_number(f, &m.expression)
                    .ok_or_else(|| f.fail("read a group of a match by a constant number"))?;
                let found = self.expr(f, &m.object)?;
                self.match_text(f, &found, index)
            }
            Expression::ComputedMemberExpression(m)
                if matches!(
                    self.graph
                        .checked(&f.file, m.object.get_inner_expression().span())?,
                    Ty::String | Ty::Text | Ty::Literal(_)
                ) =>
            {
                let text = self.method_operand(f, &m.object)?;
                let index = self.method_operand(f, &m.expression)?;
                let string = self.ty(TypeDef::String);
                let character = TypeDef::Optional { value: string };
                Ok(self.library(f, Op::StringIndex, character, vec![text, index]))
            }
            // The first segment of a text is always there. So is the first row
            // of a group, unless it is the group of `NaN`: then this read stops
            // as `throw` does.
            Expression::ComputedMemberExpression(m)
                if !matches!(self.graph.checked(&f.file, s)?, Ty::Optional(_)) =>
            {
                let list = self.read_list(f, &m.object, false, s)?;
                let TypeDef::Array { element } = self.plan.types[list.ty.0 as usize] else {
                    return Err(f.fail("expected an indexed array"));
                };
                let allocations = f.project(&list.allocations, Projection::Element);
                let first = self.literal(f, TypeDef::Int, Literal::Int { value: 0 });
                let get = Operation::ArrayGet {
                    array: list.id,
                    index: first.id,
                    out_of_range: OutOfRange::Fault,
                };
                Ok(f.push(element, get, list.trace)
                    .with_allocations(allocations))
            }
            Expression::ComputedMemberExpression(m) => {
                let mut array = self.read_list(f, &m.object, false, s)?;
                let index = self.method_operand(f, &m.expression)?;
                f.refresh(&mut array);
                self.element_at(f, array, index)
            }
            Expression::StaticMemberExpression(m)
                if m.property.name == "version"
                    && matches!(
                        self.graph
                            .checked(&f.file, m.object.get_inner_expression().span())?,
                        Ty::Text
                    ) =>
            {
                self.text_operation(f, &m.object, LibraryOpId::TEXT_VERSION, &[], s)
            }
            Expression::StaticMemberExpression(m)
                if m.property.name == "length" && self.is_measured(f, &m.object)? =>
            {
                self.notice_total(f, &m.object, s);
                let v = self.method_operand(f, &m.object)?;
                if matches!(self.plan.types[v.ty.0 as usize], TypeDef::Record { .. })
                    && let Ty::Tuple(items) = self
                        .graph
                        .checked(&f.file, m.object.get_inner_expression().span())?
                {
                    let len = items.len();
                    let mut result = self.literal(
                        f,
                        TypeDef::Number,
                        Literal::Number {
                            value: Number::new(len as f64),
                        },
                    );
                    result.trace = v.trace;
                    return Ok(result);
                }
                if self.plan.types[v.ty.0 as usize] == TypeDef::String {
                    return Ok(self.library(f, Op::StringLength, TypeDef::Number, vec![v]));
                }
                Ok(self.array_length(f, v))
            }
            Expression::CallExpression(c)
                if matches!(self.graph.operation(&f.file, c)?, Ty::Pattern(..)) =>
            {
                self.library_call(f, c, false)
            }
            Expression::CallExpression(c) if matches!(self.graph.operation(&f.file,c)?, Ty::Author(n) if n=="createSpace") =>
            {
                if f.pure {
                    return Err(f.fail("createSpace needs a handler"));
                }
                self.instantiate(f, c, None)
            }
            Expression::CallExpression(c) => {
                if matches!(self.graph.operation(&f.file, c)?, Ty::Function(..))
                    && let Some(member) = c.callee.as_member_expression()
                    && matches!(
                        self.graph.checked(&f.file, member.object().span()),
                        Ok(Ty::Instance(_))
                    )
                    && let Some((_, name)) = member.static_property_info()
                {
                    if !f.pure {
                        return Err(f.fail("call a provider query in a derived view"));
                    }
                    let receiver = self.expr(f, member.object())?;
                    let (receiver, interface) = self.instance(f, receiver)?;
                    let (&query, contract) = self.plan.interface.requires[&interface]
                        .queries
                        .iter()
                        .find(|(_, q)| q.name.current.index_key() == name.as_bytes())
                        .ok_or_else(|| f.fail("unknown provider query"))?;
                    let [arg] = c.arguments.as_slice() else {
                        return Err(f.fail("expected one query argument"));
                    };
                    let ty = contract.row_type;
                    let input = contract.parameters[0].ty;
                    let argument = self.expected(
                        f,
                        arg.as_expression()
                            .ok_or_else(|| f.fail("expected query argument"))?,
                        input,
                    )?;
                    let op = LibraryOpId::member(
                        LibraryOpId::MEMBER_QUERY,
                        receiver.ty,
                        ExportFieldId(query.0),
                    )
                    .ok_or_else(|| f.fail("query exceeds plan limits"))?;
                    let mut trace = receiver.trace;
                    trace.extend(argument.trace);
                    trace.insert(self.influence(f, name, c.span, None, true));
                    return Ok(f.push(
                        ty,
                        Operation::Library {
                            op,
                            arguments: vec![receiver.id, argument.id],
                            regex: None,
                        },
                        trace,
                    ));
                }
                if matches!(self.graph.operation(&f.file,c)?,Ty::Author(n) if n=="anchorsOf") {
                    let e = c
                        .arguments
                        .first()
                        .and_then(|a| a.as_expression())
                        .ok_or_else(|| f.fail("expected a text field"))?;
                    return self.text_operation(f, e, LibraryOpId::TEXT_ANCHORS, &[], s);
                }
                if let Ty::Method(receiver, n) = self.graph.operation(&f.file, c)?
                    && **receiver == Ty::Text
                    && matches!(n.as_str(), "range" | "anchor")
                    && let Some(m) = c.callee.as_member_expression()
                {
                    let op = if n == "range" {
                        LibraryOpId::TEXT_RANGE
                    } else {
                        LibraryOpId::TEXT_ANCHOR
                    };
                    return self.text_operation(f, m.object(), op, &c.arguments, s);
                }
                if let Ty::Method(receiver, n) = self.graph.operation(&f.file, c)?
                    && matches!(receiver.as_ref(), Ty::Writable(_))
                    && n == "get"
                    && let Some(m) = c.callee.as_member_expression()
                {
                    if let Some(Binding::Field(name)) = self.binding(f, m.object()) {
                        return self.read(f, &name, s);
                    }
                    return self.expr(f, m.object());
                }
                if let Ty::Method(receiver, method) = self.graph.operation(&f.file, c)?
                    && matches!(&**receiver, Ty::String | Ty::Text | Ty::Literal(_))
                    && let Some(m) = c.callee.as_member_expression()
                {
                    let method = method.clone();
                    return self.text_method(f, c, m, &method);
                }
                if !matches!(
                    self.graph.operation(&f.file, c)?,
                    Ty::Function(..) | Ty::Generic(..)
                ) {
                    return self.intrinsic(f, c);
                }
                self.call(f, c)?.ok_or_else(|| f.fail(NO_VALUE))
            }
            Expression::Identifier(id) => {
                if let Some(key) = self.graph.target(&f.file, id)
                    && let Some(init) = self.graph.initializer(&key)
                    && matches!(
                        init,
                        Expression::NumericLiteral(_)
                            | Expression::BigIntLiteral(_)
                            | Expression::BooleanLiteral(_)
                            | Expression::StringLiteral(_)
                    )
                {
                    return self.expr(f, init);
                }
                Err(self.graph.error(
                    &f.file,
                    s,
                    "PLAN-35",
                    format!(
                        "cannot capture `{}` here because it is not a scalar literal. \
                         You can compute it inside the callback, read it from state in a \
                         `map` or `filter`, or bind a constant scalar. A comparator reads \
                         only its two arguments.",
                        id.name
                    ),
                ))
            }
            Expression::ConditionalExpression(c) => {
                let condition = self.expr(f, &c.test)?;
                self.choose(
                    f,
                    &c.test,
                    condition,
                    [&c.consequent, &c.alternate],
                    s,
                    None,
                )
            }
            Expression::LogicalExpression(l) => {
                if self.is_condition(f, s) && self.undefined(f, &l.left) {
                    return match l.operator.as_str() {
                        "&&" => self.condition(f, &l.left),
                        _ => self.condition(f, &l.right),
                    };
                }
                if l.operator.as_str() == "&&" && self.undefined(f, &l.left) {
                    let ty = self.scalar(&self.graph.checked(&f.file, s)?.clone())?;
                    return Ok(f.push(ty, Operation::OptionalNone, Trace::new()));
                }
                if l.operator.as_str() != "&&" && self.undefined(f, &l.left) {
                    // The literal can leave out fields that the left side has.
                    if let Expression::ObjectExpression(_) = l.right.get_inner_expression()
                        && let ty @ Ty::Record(_) = self.graph.checked(&f.file, s)?.clone()
                    {
                        let ty = self.scalar(&ty)?;
                        return self.expected(f, &l.right, ty);
                    }
                    return self.expr(f, &l.right);
                }
                let left = self.expr(f, &l.left)?;
                self.logical(f, left, l)
            }
            Expression::StaticMemberExpression(m) => {
                let v = self.expr(f, &m.object)?;
                if self.is_row(&v) {
                    self.use_row(f, &m.object, s)?;
                }
                self.member(f, v, m.property.name.as_str(), s)
            }
            Expression::AssignmentExpression(_) | Expression::UpdateExpression(_) => {
                Err(self.graph.error(
                    &f.file,
                    s,
                    "PLAN-61",
                    "an assignment is a statement and not a value, write it on a line of its own",
                ))
            }
            _ => Err(self.graph.error(
                &f.file,
                s,
                "PLAN-61",
                "unsupported expression, use a scalar or a resolved helper",
            )),
        }
    }

    /// Whether `e.length` counts something. A record can have a field with this
    /// name, and a match has it as one of its parts.
    fn is_measured(&self, f: &Frame, e: &Expression) -> Result<bool> {
        let span = e.get_inner_expression().span();
        let of = self.graph.checked(&f.file, span)?.present();
        Ok(of.string_enum() || !matches!(of, Ty::Match(_) | Ty::Union(_)) && of.fields().is_none())
    }

    /// An arm with no instructions only needs the forwarded slots.
    pub(super) fn forwarding_arm(
        &mut self,
        f: &Frame,
        result: Option<TypeId>,
        exit: Exit,
    ) -> Result<Box<Arm>> {
        self.graph.budget.charge(
            &f.file,
            f.types.len() * (size_of::<TypeId>() + size_of::<ValueId>()),
        )?;
        Ok(Box::new(Arm {
            arguments: (0..f.types.len() as u32).map(ValueId).collect(),
            body: Block {
                parameters: f.types.clone(),
                result,
                instructions: vec![],
                exit,
            },
        }))
    }

    pub(super) fn branch_frame(&mut self, f: &Frame, index: u32) -> Result<Frame> {
        self.graph.budget.charge(
            &f.file,
            64 * (f.env.len() + 1) + flow::TRACE_ENTRY_WORK * f.branch.len()
                // Each forwarded value copies two type IDs and one arm argument.
                + f.types.len() * (2 * size_of::<TypeId>() + size_of::<ValueId>()),
        )?;
        f.heap.charge(&f.file, self.graph.budget)?;
        let mut inner = Frame {
            file: f.file.clone(),
            id: f.id,
            env: f.env.clone(),
            slots: f.slots.clone(),
            snapshots: f.snapshots.clone(),
            context: f.context.clone(),
            event: f.event.clone(),
            events: f.events.clone(),
            types: f.types.clone(),
            block: Block {
                parameters: f.types.clone(),
                result: None,
                instructions: vec![],
                exit: Exit::Yield { value: None },
            },
            path: f.path.clone(),
            calls: f.calls.clone(),
            branch: f.branch.clone(),
            earlier: f.earlier.clone(),
            pure: f.pure,
            in_turn: f.in_turn,
            returns: f.returns,
            opens: f.opens,
            return_trace: Trace::new(),
            return_allocations: Allocations::empty(),
            inline_callback: f.inline_callback,
            in_loop: f.in_loop,
            exits: f.exits,
            write_count: f.write_count,
            last_unknown_write: f.last_unknown_write,
            initializer_writes: Map::new(),
            array_from_sources: f.array_from_sources.clone(),
            ready: f.ready.clone(),
            next_allocation: f.next_allocation.clone(),
            heap: f.heap.clone(),
            rows: f.rows.clone(),
        };
        inner
            .path
            .extend([f.block.instructions.len() as u32, index]);
        Ok(inner)
    }

    pub(super) fn array_length(&mut self, f: &mut Frame, v: Value) -> Value {
        let int = self.ty(TypeDef::Int);
        let len = f.push(int, Operation::ArrayLen { array: v.id }, v.trace);
        let number = self.ty(TypeDef::Number);
        f.push(
            number,
            Operation::Convert {
                from: NumericType::Int,
                to: NumericType::Number,
                value: len.id,
                loss: ConversionLoss::Fault,
            },
            len.trace,
        )
    }

    /// Lowers a conditional expression. Where its context declares a type, both
    /// branches have that type.
    pub(super) fn choose(
        &mut self,
        f: &mut Frame,
        test: &'a Expression<'a>,
        condition: Value,
        branches: [&'a Expression<'a>; 2],
        span: Span,
        declared: Option<TypeId>,
    ) -> Result<Value> {
        let condition = self.truthy(f, condition)?;
        let joined = self.graph.checked(&f.file, span)?.clone();
        let absent = matches!(joined, Ty::Optional(_) | Ty::Nullable(_));
        // The checked type cannot always say which list a row is from, but the row that
        // a branch gives does.
        let unlinked = declared.is_none() && absent && self.unlinked_row(&joined);
        let plain = (declared.is_none() && absent).then(|| self.scalar(&joined));
        let mut optional = match &plain {
            Some(Ok(ty)) => {
                let mut ty = *ty;
                for branch in branches {
                    ty = self.kept(f, branch, ty)?;
                }
                Some(ty)
            }
            // A row that a branch gives has a type even if a record cannot have it.
            Some(Err(_)) if unlinked => None,
            Some(Err(error)) => return Err(error.clone()),
            None => declared,
        };
        let evaluate = |this: &mut Self,
                        index: usize,
                        optional: Option<TypeId>,
                        other: Option<TypeId>|
         -> Result<_> {
            let branch = branches[index];
            let mut inner = this.branch_frame(f, index as u32)?;
            inner.branch.extend(condition.trace.iter().cloned());
            this.narrow_wish(&mut inner, test, index == 0)?;
            let value = if this.undefined(f, branch) {
                let ty = optional.ok_or_else(|| f.fail("expected an optional result"))?;
                inner.push(ty, Operation::OptionalNone, Trace::new())
            } else if let Some(ty) = other
                && matches!(this.plan.types[ty.0 as usize], TypeDef::Array { .. })
                && matches!(branch.get_inner_expression(), Expression::ArrayExpression(a) if a.elements.is_empty())
            {
                // A stored collection can retain row references through a slice.
                this.expected(&mut inner, branch.get_inner_expression(), ty)?
            } else if f.path.is_empty()
                && let Expression::CallExpression(call) = branch.get_inner_expression()
                && let Ty::Author(name) = this.graph.operation(&f.file, call)?.clone()
                && matches!(
                    name.as_str(),
                    "fetch" | "fetchText" | "fetchJson" | "generateText" | "generateObject"
                )
            {
                this.request_value(&mut inner, call, &name, Some((f, &condition, index as u32)))?
            } else if let Some(ty) = declared {
                this.expected(&mut inner, branch, ty)?
            } else if matches!(
                branch.get_inner_expression(),
                Expression::ObjectExpression(_)
            ) && let Ty::Record(fields) = this.graph.checked(&f.file, span)?
            {
                let ty = this.scalar(&Ty::Record(fields.clone()))?;
                this.expected(&mut inner, branch, ty)?
            } else {
                this.expr(&mut inner, branch)?
            };
            Ok((inner, value))
        };
        let fit = |this: &mut Self,
                   index: usize,
                   inner: &mut Frame,
                   value: Value,
                   optional: Option<TypeId>|
         -> Result<_> {
            let branch = branches[index];
            let value = if let Some(ty) = optional {
                let source = this
                    .graph
                    .checked(&f.file, branch.get_inner_expression().span())?
                    .clone();
                this.convert_checked_value(inner, value, ty, Some(&source))?
            } else if matches!(
                this.plan.types[value.ty.0 as usize],
                TypeDef::Optional { .. }
            ) && this
                .graph
                .checked(&f.file, branch.get_inner_expression().span())?
                .printable()
            {
                this.present(inner, value)?
            } else {
                value
            };
            Ok(value)
        };
        let is_empty = |e: &Expression| match e.get_inner_expression() {
            Expression::ArrayExpression(a) => a.elements.is_empty(),
            Expression::NullLiteral(_) => unlinked,
            _ => unlinked && self.undefined(f, e),
        };
        let first = usize::from(is_empty(branches[0]));
        let (mut frame, value) = evaluate(self, first, optional, None)?;
        let mut second = None;
        if unlinked {
            let mut row = self.row_reference(value.ty);
            if row.is_none() && self.only_null(value.ty) {
                let (frame, value) = evaluate(self, 1 - first, optional, None)?;
                row = self.row_reference(value.ty);
                second = Some((frame, value));
            }
            optional = match (row, plain) {
                (Some(row), _) => Some(self.with_absence(&joined, row)),
                (None, Some(plain)) => Some(plain?),
                (None, None) => None,
            };
        }
        let value = fit(self, first, &mut frame, value, optional)?;
        let (mut other, last) = match second {
            Some(second) => second,
            None => evaluate(self, 1 - first, optional, Some(value.ty))?,
        };
        if declared.is_none()
            && let (Some(one), Some(two)) =
                (self.row_reference(value.ty), self.row_reference(last.ty))
            && one != two
        {
            return Err(self.graph.error(
                &f.file,
                span,
                "PLAN-61",
                "The branches give rows of two lists. In each branch, make a record of the \
                 fields that you need.",
            ));
        }
        let last = fit(self, 1 - first, &mut other, last, optional)?;
        let ((mut yes, mut a), (mut no, mut b)) = match first {
            0 => ((frame, value), (other, last)),
            _ => ((other, last), (frame, value)),
        };
        // The test can show that an optional value is present. The checker then
        // gives both branches one type, but the stored type stays optional.
        if a.ty != b.ty
            && !matches!(
                self.graph.checked(&f.file, span)?,
                Ty::Optional(_) | Ty::Nullable(_)
            )
            && self.payload(a.ty) == self.payload(b.ty)
        {
            a = self.present(&mut yes, a)?;
            b = self.present(&mut no, b)?;
        }
        if a.ty != b.ty {
            let checked = &self.graph.checked(&f.file, span)?.clone();
            if let Ty::Record(_) = checked {
                // One of the records can leave out optional fields.
                let ty = self.scalar(checked)?;
                let ty = self.with_fields(&f.file, ty, a.ty, &[])?;
                let ty = self.with_fields(&f.file, ty, b.ty, &[])?;
                for (arm, value, branch) in [
                    (&mut yes, &mut a, branches[0]),
                    (&mut no, &mut b, branches[1]),
                ] {
                    let place = branch.get_inner_expression().span();
                    let given = self.graph.checked(&f.file, place)?.clone();
                    *value = self
                        .convert_checked_value(arm, value.clone(), ty, Some(&given))
                        .map_err(|error| self.locate(&f.file, branch.span(), error))?;
                }
            } else if !checked.printable() {
                return Err(self.graph.error(
                    &f.file,
                    span,
                    "PLAN-61",
                    format!(
                        "Use the same type in both branches. Found `{}` and `{}`.",
                        self.type_name(a.ty),
                        self.type_name(b.ty)
                    ),
                ));
            }
            // An enum and a string literal can share a string result. Mixed
            // primitives retain their tags until the interpolation reads them.
            if matches!(checked, Ty::String)
                || matches!(checked,Ty::Union(items) if items.iter().all(|t|matches!(t,Ty::Literal(_))))
            {
                a = self.stringify(&mut yes, a)?;
                b = self.stringify(&mut no, b)?;
            } else if a.ty != b.ty {
                let ty = self.scalar(checked)?;
                a = self.cast_value(&mut yes, a, ty, branches[0].span())?;
                b = self.cast_value(&mut no, b, ty, branches[1].span())?;
            }
        }
        f.merge_bindings(&yes, self.graph.budget)?;
        f.merge_bindings(&no, self.graph.budget)?;
        let mut trace = condition.trace;
        trace.extend(a.trace);
        trace.extend(b.trace);
        if !f.pure {
            f.branch.extend(yes.branch.iter().cloned());
            f.branch.extend(no.branch.iter().cloned());
        }
        let mut result = f.push(
            a.ty,
            Operation::If {
                condition: condition.id,
                yes: Box::new(yes.arm(a.ty, Some(a.id))),
                no: Box::new(no.arm(b.ty, Some(b.id))),
            },
            trace,
        );
        result.allocations = a.allocations;
        result.allocations.merge(&b.allocations);
        Ok(result)
    }

    // A switch proves the tag before extracting a payload. A nested
    // conditional can also need a wider set of cases than either arm.
    pub(super) fn convert_scalar_cases(
        &mut self,
        f: &mut Frame,
        value: Value,
        target: TypeId,
    ) -> Result<Value> {
        let mut arms = Map::new();
        let mut cases = Vec::new();
        match &self.plan.types[value.ty.0 as usize] {
            TypeDef::Enum { cases: names } => {
                for (tag, name) in names.clone() {
                    // Tags are local to each enum. Match the source text in the target.
                    let (ty, literal) =
                        if matches!(self.plan.types[target.0 as usize], TypeDef::Enum { .. }) {
                            let tag = self.enum_tag(f, target, &name)?;
                            (target, Literal::Enum { tag })
                        } else {
                            (self.ty(TypeDef::String), Literal::String { value: name })
                        };
                    let constant = self.constant(ty, literal);
                    cases.push((tag, ty, Operation::Constant { constant }));
                }
            }
            TypeDef::Union { cases: types } if !self.variants.contains_key(&value.ty) => {
                for (&tag, &ty) in types {
                    cases.push((
                        tag,
                        ty,
                        Operation::UnionGet {
                            union: value.id,
                            tag,
                        },
                    ));
                }
            }
            _ => return Err(f.fail("expected a printable scalar")),
        }
        for (tag, ty, operation) in cases {
            let mut arm = self.branch_frame(f, tag)?;
            let payload = arm.push(ty, operation, value.trace.clone());
            let result = if matches!(self.plan.types[target.0 as usize], TypeDef::String) {
                self.stringify(&mut arm, payload)?
            } else {
                self.convert_value(&mut arm, payload, target)?
            };
            arms.insert(tag, arm.arm(target, Some(result.id)));
        }
        Ok(f.push(
            target,
            Operation::Switch {
                value: value.id,
                arms,
                default: None,
            },
            value.trace,
        ))
    }

    pub(super) fn method_operand(&mut self, f: &mut Frame, e: &'a Expression<'a>) -> Result<Value> {
        let value = self.expr(f, e)?;
        let value = self.present(f, value)?;
        self.widen_enum(f, value)
    }

    pub(super) fn widen_enum(&mut self, f: &mut Frame, value: Value) -> Result<Value> {
        if matches!(self.plan.types[value.ty.0 as usize], TypeDef::Enum { .. }) {
            self.stringify(f, value)
        } else {
            Ok(value)
        }
    }

    pub(super) fn stringify(&mut self, f: &mut Frame, value: Value) -> Result<Value> {
        Ok(match self.plan.types[value.ty.0 as usize] {
            TypeDef::String => value,
            TypeDef::Union { .. } | TypeDef::Enum { .. } => {
                let string = self.ty(TypeDef::String);
                self.convert_scalar_cases(f, value, string)?
            }
            TypeDef::Number => self.library(f, Op::NumberToString, TypeDef::String, vec![value]),
            TypeDef::Int => self.library(f, Op::IntToString, TypeDef::String, vec![value]),
            TypeDef::Bool => {
                let mut arm = |i, text: &str| -> Result<_> {
                    let mut frame = self.branch_frame(f, i)?;
                    let v = self.literal(
                        &mut frame,
                        TypeDef::String,
                        Literal::String { value: text.into() },
                    );
                    Ok(Box::new(frame.arm(v.ty, Some(v.id))))
                };
                let yes = arm(0, "true")?;
                let no = arm(1, "false")?;
                f.push(
                    self.ty(TypeDef::String),
                    Operation::If {
                        condition: value.id,
                        yes,
                        no,
                    },
                    value.trace,
                )
            }
            TypeDef::Opaque => return Err(f.fail(UNKNOWN)),
            _ => return Err(f.fail("expected a printable scalar")),
        })
    }

    pub(super) fn library(
        &mut self,
        f: &mut Frame,
        op: Op,
        ty: TypeDef,
        values: Vec<Value>,
    ) -> Value {
        self.library_regex(f, op, ty, values, None)
    }

    /// Marks an array that an operation of the library returned. Nothing else
    /// refers to it, so the function can change it. An array inside it stays as
    /// the library made it.
    pub(super) fn fresh_array(&self, f: &mut Frame, value: Value) -> Value {
        let TypeDef::Array { element } = self.plan.types[value.ty.0 as usize] else {
            return value;
        };
        let array = f.fresh_allocation();
        if matches!(
            self.plan.types[element.0 as usize],
            TypeDef::Array { .. }
                | TypeDef::Record { .. }
                | TypeDef::Union { .. }
                | TypeDef::Optional { .. }
        ) {
            f.store(&array, Projection::Element, &Allocations::default());
        }
        value.with_allocations(array)
    }

    pub(super) fn library_regex(
        &mut self,
        f: &mut Frame,
        op: Op,
        ty: TypeDef,
        values: Vec<Value>,
        regex: Option<ConstantId>,
    ) -> Value {
        let arguments = values.iter().map(|v| v.id).collect();
        let trace = values.into_iter().flat_map(|v| v.trace).collect();
        let ty = self.ty(ty);
        let result = f.push(
            ty,
            Operation::Library {
                op: LibraryOpId(op as u32),
                arguments,
                regex,
            },
            trace,
        );
        self.fresh_array(f, result)
    }

    /// The value of `e`, which is compared for equality with `left`.
    fn compared(&mut self, f: &mut Frame, left: &Value, e: &'a Expression<'a>) -> Result<Value> {
        if let TypeDef::Enum { cases } = &self.plan.types[left.ty.0 as usize]
            && let Expression::StringLiteral(l) = e.get_inner_expression()
        {
            let name = crate::frontend::literal(l);
            // An argument of a helper can have fewer cases than its parameter.
            // It then differs from the text of any other case.
            if let Some((&tag, _)) = cases.iter().find(|(_, text)| **text == name) {
                let constant = self.constant(left.ty, Literal::Enum { tag });
                return Ok(f.push(left.ty, Operation::Constant { constant }, Trace::new()));
            }
        }
        self.expr(f, e)
    }

    /// Whether `value` is `undefined`, or is not where not `equal`.
    fn is_undefined(&mut self, f: &mut Frame, value: Value, equal: bool) -> Value {
        // A helper is compiled for the types of its arguments, so a parameter
        // that may be absent can hold a type that never is.
        if !matches!(
            self.plan.types[value.ty.0 as usize],
            TypeDef::Optional { .. }
        ) {
            return self.literal(f, TypeDef::Bool, Literal::Bool { value: !equal });
        }
        let ty = self.ty(TypeDef::Bool);
        let some = f.push(
            ty,
            Operation::OptionalIsSome { value: value.id },
            value.trace,
        );
        if equal {
            f.push(ty, Operation::Not { value: some.id }, some.trace)
        } else {
            some
        }
    }

    /// Whether `left` equals the value of `e`.
    pub(super) fn equal(
        &mut self,
        f: &mut Frame,
        left: Value,
        e: &'a Expression<'a>,
    ) -> Result<Value> {
        if self.undefined(f, e) {
            return Ok(self.is_undefined(f, left, true));
        }
        let right = self.compared(f, &left, e)?;
        self.binary(f, left, "===", right)
    }

    /// The value that `++` and `--` add to or take from a value of type `ty`.
    fn one(&mut self, f: &mut Frame, ty: TypeId) -> Value {
        if self.plan.types[ty.0 as usize] == TypeDef::Int {
            return self.literal(f, TypeDef::Int, Literal::Int { value: 1 });
        }
        let value = Number::new(1.);
        self.literal(f, TypeDef::Number, Literal::Number { value })
    }

    pub(super) fn binary(&mut self, f: &mut Frame, a: Value, op: &str, b: Value) -> Result<Value> {
        if matches!(self.plan.types[a.ty.0 as usize], TypeDef::Optional { .. })
            || matches!(self.plan.types[b.ty.0 as usize], TypeDef::Optional { .. })
        {
            return self.compare_optional(f, a, op, b);
        }
        if self.admits_null(a.ty) || self.admits_null(b.ty) {
            if matches!(op, "===" | "!==") {
                return self.equal_null(f, a, op, b);
            }
            let a = self.present(f, a)?;
            let b = self.present(f, b)?;
            return self.binary(f, a, op, b);
        }
        // Tags are comparable only within the same enum.
        let (a, b) = if a.ty == b.ty && matches!(op, "===" | "!==") {
            (a, b)
        } else {
            (self.widen_enum(f, a)?, self.widen_enum(f, b)?)
        };
        let (left, right) = (a.id, b.id);
        if self.plan.types[a.ty.0 as usize] == TypeDef::String && a.ty == b.ty {
            let result = match op {
                "+" => self.library(f, Op::StringConcat, TypeDef::String, vec![a, b]),
                "<" | ">=" => self.library(f, Op::StringLess, TypeDef::Bool, vec![a, b]),
                ">" | "<=" => self.library(f, Op::StringGreater, TypeDef::Bool, vec![a, b]),
                "===" | "!==" => {
                    // Both strict comparisons are false only for equal strings.
                    let lt =
                        self.library(f, Op::StringLess, TypeDef::Bool, vec![a.clone(), b.clone()]);
                    let gt = self.library(f, Op::StringGreater, TypeDef::Bool, vec![a, b]);
                    f.push(
                        lt.ty,
                        Operation::BoolEq {
                            left: lt.id,
                            right: gt.id,
                        },
                        lt.trace,
                    )
                }
                _ => return Err(f.fail("unsupported string operator")),
            };
            return Ok(if matches!(op, ">=" | "<=" | "!==") {
                f.push(result.ty, Operation::Not { value: result.id }, result.trace)
            } else {
                result
            });
        }
        let mut trace = a.trace;
        trace.extend(b.trace);
        let arithmetic = match op {
            "+" => Some(Arithmetic::Add),
            "-" => Some(Arithmetic::Subtract),
            "*" => Some(Arithmetic::Multiply),
            "/" => Some(Arithmetic::Divide),
            "%" => Some(Arithmetic::Remainder),
            _ => None,
        };
        if a.ty != b.ty {
            return Err(f.fail(self.unlike(a.ty, b.ty)));
        }
        let number = match self.plan.types[a.ty.0 as usize] {
            TypeDef::Number => true,
            TypeDef::Int => false,
            _ if arithmetic.is_some() || matches!(op, "**" | "<<" | ">>") => {
                return Err(f.fail("use number arithmetic"));
            }
            _ => false,
        };
        if let Some(op) = arithmetic {
            let operation = if number {
                Operation::NumberArithmetic { op, left, right }
            } else {
                Operation::IntArithmetic { op, left, right }
            };
            return Ok(f.push(a.ty, operation, trace));
        }
        let library = match op {
            "**" if number => Some(Op::MathPower),
            "**" => Some(Op::IntPower),
            "<<" if !number => Some(Op::IntShiftLeft),
            ">>" if !number => Some(Op::IntShiftRight),
            _ => None,
        };
        if let Some(op) = library {
            let operation = Operation::Library {
                op: LibraryOpId(op as u32),
                arguments: vec![left, right],
                regex: None,
            };
            return Ok(f.push(a.ty, operation, trace));
        }
        let op = match op {
            "===" => Comparison::Equal,
            "!==" => Comparison::NotEqual,
            "<" => Comparison::Less,
            ">" => Comparison::Greater,
            "<=" => Comparison::LessEqual,
            ">=" => Comparison::GreaterEqual,
            _ => return Err(f.fail("unsupported comparison")),
        };
        let ty = self.ty(TypeDef::Bool);
        match self.plan.types[a.ty.0 as usize] {
            TypeDef::Bool
            | TypeDef::Enum { .. }
            | TypeDef::Principal
            | TypeDef::Blob
            | TypeDef::Reference { .. }
                if matches!(op, Comparison::Equal | Comparison::NotEqual) =>
            {
                let eq = if matches!(self.plan.types[a.ty.0 as usize], TypeDef::Bool) {
                    Operation::BoolEq { left, right }
                } else if matches!(self.plan.types[a.ty.0 as usize], TypeDef::Reference { .. }) {
                    Operation::RefEq { left, right }
                } else if self.plan.types[a.ty.0 as usize] == TypeDef::Blob {
                    Operation::BlobEq { left, right }
                } else if self.plan.types[a.ty.0 as usize] == TypeDef::Principal {
                    let set = f.push(
                        self.ty(TypeDef::Set { element: a.ty }),
                        Operation::SetNew { values: vec![left] },
                        trace.clone(),
                    );
                    Operation::SetHas {
                        set: set.id,
                        value: right,
                    }
                } else {
                    Operation::EnumEq { left, right }
                };
                let eq = f.push(ty, eq, trace);
                if op == Comparison::NotEqual {
                    Ok(f.push(ty, Operation::Not { value: eq.id }, eq.trace))
                } else {
                    Ok(eq)
                }
            }
            TypeDef::Int => Ok(f.push(ty, Operation::IntCompare { op, left, right }, trace)),
            TypeDef::Number => Ok(f.push(ty, Operation::NumberCompare { op, left, right }, trace)),
            TypeDef::Bytes => Err(f.fail(
                "bytes cannot be compared directly. Compare their text, as in \
                 a.toHex() === b.toHex()",
            )),
            TypeDef::Opaque => Err(f.fail(UNKNOWN)),
            _ => Err(f.fail("use a numeric or boolean comparison")),
        }
    }

    /// Retains the reference beside the normal string read. The read supplies
    /// the same flow trace and reference effects as an ordinary field access.
    fn text_operation(
        &mut self,
        f: &mut Frame,
        object: &'a Expression<'a>,
        op: LibraryOpId,
        args: &'a [Argument<'a>],
        span: Span,
    ) -> Result<Value> {
        let (op, reference, mut trace) = if let Some(Binding::Field(name)) = self.binding(f, object)
        {
            let slot = &self.state[&name];
            let field = slot.field.ok_or_else(|| f.fail("expected a text field"))?;
            if self.plan.relations[&slot.relation].fields[&field].storage
                != StorageClass::CollaborativeText
            {
                return Err(f.fail("expected a stored Text field"));
            }
            let reference = f
                .slots
                .get(&name)
                .ok_or_else(|| f.fail("missing text binding"))?
                .id;
            (op, reference, self.read(f, &name, span)?.trace)
        } else {
            let source = match object.get_inner_expression() {
                Expression::Identifier(id) => self
                    .graph
                    .symbol(&f.file, id)
                    .and_then(|key| self.graph.initializer(&key))
                    .ok_or_else(|| f.fail("expected a text source"))?,
                e => e,
            };
            let Expression::StaticMemberExpression(m) = source else {
                return Err(f.fail("expected a stored Text field"));
            };
            let instance = self.expr(f, &m.object)?;
            let TypeDef::Reference {
                kind: RefKind::Instance { interface },
            } = self.plan.types[instance.ty.0 as usize]
            else {
                return Err(f.fail("expected an instance"));
            };
            let (&field, _) = self.plan.interface.requires[&interface]
                .outputs
                .iter()
                .find(|(_, e)| e.name.current.index_key() == m.property.name.as_bytes())
                .ok_or_else(|| f.fail("expected a Text export"))?;
            let kind = match op {
                LibraryOpId::TEXT_VERSION => LibraryOpId::MEMBER_VERSION,
                LibraryOpId::TEXT_RANGE => LibraryOpId::MEMBER_RANGE,
                _ => return Err(f.fail("read-only text export")),
            };
            let op = LibraryOpId::member(kind, instance.ty, field)
                .ok_or_else(|| f.fail("member exceeds plan limits"))?;
            (op, instance.id, self.expr(f, object)?.trace)
        };
        let mut arguments = vec![reference];
        for arg in args {
            let e = arg
                .as_expression()
                .ok_or_else(|| f.fail("expected a positional argument"))?;
            let value = if op == LibraryOpId::TEXT_APPLY {
                let element = self.scalar(&Ty::text_change())?;
                let ty = self.ty(TypeDef::Array { element });
                self.expected(f, e, ty)?
            } else {
                self.expr(f, e)?
            };
            trace.extend(value.trace);
            arguments.push(value.id);
        }
        let ty = if op == LibraryOpId::TEXT_APPLY {
            self.ty(TypeDef::String)
        } else {
            self.scalar(&self.graph.checked(&f.file, span)?.clone())?
        };
        Ok(f.push(
            ty,
            Operation::Library {
                op,
                arguments,
                regex: None,
            },
            trace,
        ))
    }

    fn call(&mut self, f: &mut Frame, c: &'a CallExpression<'a>) -> Result<Option<Value>> {
        if !f.pure
            && c.arguments.is_empty()
            && matches!(self.binding(f, &c.callee), Some(Binding::ContextField(name)) if name == "random")
        {
            let trace = Trace::from([self.influence(f, "random", c.span, None, true)]);
            return Ok(Some(f.push(
                self.ty(TypeDef::Number),
                Operation::Context {
                    value: ContextValue::Random,
                },
                trace,
            )));
        }
        let fail = || {
            self.graph
                .error(&f.file, c.span, "PLAN-4", "call a resolved helper")
        };
        let Expression::Identifier(id) = c.callee.get_inner_expression() else {
            return Err(fail());
        };
        let key = self.graph.target(&f.file, id).ok_or_else(fail)?;
        let body = self.graph.helper(&key).ok_or_else(fail)?;
        let signature = self.graph.operation(&f.file, c)?.clone();
        let parameter = |index: usize| match &signature {
            Ty::Function(parameters, ..) => parameters.get(index),
            _ => None,
        };
        // The arguments come first, since one can call the same helper.
        let mut places = vec![];
        let mut values = vec![];
        for arg in &c.arguments {
            let arg = arg
                .as_expression()
                .ok_or_else(|| f.fail("use positional arguments"))?;
            if !f.pure {
                places.push(self.row_place(f, arg));
            }
            match self.binding(f, arg) {
                Some(Binding::State) => values.push(Binding::State),
                Some(Binding::Field(n))
                    if !f.pure
                        && self.state.get(&n).is_some_and(|s| s.field.is_none())
                        && self.probes_parameter(&key.0, body, values.len(), &c.arguments) =>
                {
                    values.push(Binding::Field(n))
                }
                Some(Binding::Field(n))
                    if matches!(parameter(values.len()), Some(Ty::Writable(_))) =>
                {
                    values.push(Binding::Field(n))
                }
                _ => {
                    if let Some(param) = body.params.items.get(values.len()) {
                        self.copies_rows(f, arg, &key.0, &param.pattern);
                    }
                    // `undefined` and `null` have no type of their own here.
                    let declared = parameter(values.len()).filter(|ty| {
                        self.undefined(f, arg)
                            || ty.admits_null()
                                && self
                                    .graph
                                    .checked(&f.file, arg.get_inner_expression().span())
                                    .is_ok_and(Ty::admits_null)
                    });
                    let v = match declared {
                        Some(ty) => {
                            let ty = self.scalar(ty)?;
                            self.expected(f, arg, ty)?
                        }
                        None => {
                            let v = self.expr(f, arg)?;
                            match parameter(values.len()) {
                                Some(declared) => {
                                    let place = arg.get_inner_expression().span();
                                    let checked = self.graph.checked(&f.file, place).ok().cloned();
                                    self.record_argument(f, v, declared, checked.as_ref())?
                                }
                                None => v,
                            }
                        }
                    };
                    values.push(self.helper_argument(f, v)?)
                }
            }
        }
        let mut inner = self.helper_frame(f, &key, c.span, &signature)?;
        inner.rows.arguments = places;
        self.invoke_helper(f, inner, key, body, values, &signature)
    }

    // Resolve row references in the caller so the helper receives their origin.
    pub(super) fn helper_argument(&self, f: &mut Frame, mut v: Value) -> Result<Binding> {
        if matches!(
            self.plan.types[v.ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::RowRef { .. }
            }
        ) {
            v = self.resolve_row(f, v)?.1;
        }
        Ok(Binding::Local(v.into()))
    }

    pub(super) fn helper_frame(
        &mut self,
        f: &Frame,
        key: &Key,
        span: Span,
        signature: &Ty,
    ) -> Result<Frame> {
        if self.active.len() >= 48 || !self.active.insert(key.clone()) {
            return Err(self.graph.error(
                &f.file,
                span,
                "PLAN-35",
                "use a bounded, acyclic helper graph",
            ));
        }
        if let Ty::Function(parameters, ..) = signature {
            self.graph.enter(key, parameters, &f.file, span)?;
        }
        let loc = flow::location(&self.graph.error(&f.file, span, "PLAN-35", "call"));
        let mut inner = self.frame(&key.0, f.pure);
        inner.in_turn = true;
        inner.branch = f.branch.clone();
        inner.earlier = f.earlier.clone();
        inner.calls = f.calls.clone();
        self.graph
            .budget
            .charge(&f.file, 48 + f.file.len() + 8 * f.calls.len())?;
        if !f.pure {
            inner.rows.line = self.graph.error(&f.file, span, "PLAN-35", "").line;
            inner.rows.call = span;
        }
        inner.calls.push((
            loc,
            Rc::new(crate::explanation::SourceRange::new(&f.file, span)),
        ));
        Ok(inner)
    }

    pub(super) fn invoke_helper(
        &mut self,
        f: &mut Frame,
        mut inner: Frame,
        key: Key,
        body: Body<'a>,
        mut values: Vec<Binding>,
        signature: &Ty,
    ) -> Result<Option<Value>> {
        // The helper's body reads a `null` and a record as the declared type.
        if let Ty::Function(params, ..) = signature {
            for (value, declared) in values.iter_mut().zip(params.iter()) {
                let Binding::Local(v) = value else { continue };
                let v = Rc::unwrap_or_clone(v.clone());
                let v = if declared.admits_null() && self.admits_null(v.ty) {
                    let ty = self.scalar(declared)?;
                    self.convert_value(f, v, ty)?
                } else {
                    self.record_argument(f, v, declared, None)?
                };
                *value = Binding::Local(v.into());
            }
        }
        inner.take_call_heap(f);
        let call = inner.rows.call;
        let mut arguments = vec![];
        let captures = self.graph.captures(&key, body.span())?;
        let mut links = vec![];
        let mut capture = |inner: &mut Frame, v: &Value| {
            let mut param = inner.param(v.ty);
            arguments.push(v.id);
            param.trace = v.trace.clone();
            param.allocations = v.allocations.clone();
            inner.refresh(&mut param);
            param
        };
        for k in captures {
            if let Some(b) = f.env.get(&k) {
                let b = if let Binding::Mutable(local, v, _) = b.clone() {
                    let value = f
                        .push(v.ty, Operation::LocalGet { local }, v.trace.clone())
                        .with_allocations(v.allocations.clone());
                    let own = capture(&mut inner, &value);
                    links.push((RowPlace::Local(local), RowPlace::Value(own.id)));
                    Binding::Local(own.into())
                } else if let Binding::Local(v) = b {
                    let own = capture(&mut inner, v);
                    links.push((RowPlace::Value(v.id), RowPlace::Value(own.id)));
                    Binding::Local(own.into())
                } else {
                    b.clone()
                };
                inner.env.insert(k, b);
            }
        }
        if inner
            .env
            .values()
            .any(|b| matches!(b, Binding::Context | Binding::ContextField(_)))
        {
            for (name, v) in &f.context {
                let p = capture(&mut inner, v);
                inner.context.insert(name.clone(), p);
            }
        }
        if inner
            .env
            .values()
            .chain(&values)
            .any(|b| matches!(b, Binding::State | Binding::Field(_)))
        {
            for (name, v) in &f.slots {
                let p = capture(&mut inner, v);
                inner.slots.insert(name.clone(), p);
            }
        }
        if let Some(v) = &f.event
            && inner
                .env
                .values()
                .any(|b| matches!(b, Binding::Event | Binding::EventField(_)))
        {
            inner.event = Some(capture(&mut inner, v));
            inner.events = f.events.clone();
        }
        if body.params.items.len() < values.len() {
            return Err(f.fail("helper argument count"));
        }
        // Destructuring emits field reads. Reserve every parameter slot first.
        let mut places = std::mem::take(&mut inner.rows.arguments).into_iter();
        for binding in &mut values {
            let place = places.next().flatten();
            if let Binding::Local(value) = binding {
                *value = capture(&mut inner, value).into();
                if let Some(place) = place {
                    links.push((place, RowPlace::Value(value.id)));
                }
            }
        }
        if !f.pure {
            self.graph
                .budget
                .charge(&f.file, f.rows.work() * (1 + links.len()))?;
            inner.rows.enter(&f.rows, &links);
        }
        let mut values = values.into_iter();
        for (index, p) in body.params.items.iter().enumerate() {
            // The checker allows a call to leave out the last arguments if they
            // can be absent.
            let binding = values.next();
            let declared = match signature {
                Ty::Function(params, ..) => params.get(index),
                _ => None,
            };
            let value = match (binding, declared) {
                (Some(Binding::Local(v)), _) => Some(Rc::unwrap_or_clone(v)),
                (Some(binding), _) => {
                    self.bind_fields(&mut inner, &p.pattern, binding)?;
                    continue;
                }
                (None, Some(declared)) if p.initializer.is_none() => {
                    let ty = self.scalar(declared)?;
                    Some(inner.push(ty, Operation::OptionalNone, Trace::new()))
                }
                (None, _) => None,
            };
            let value = match (&p.initializer, value) {
                (None, Some(value)) => value,
                (Some(default), value) => {
                    let declared = declared.ok_or_else(|| f.fail("helper argument count"))?;
                    let mut ty = self.scalar(&declared.without_absence())?;
                    if let Some(given) = &value {
                        if self.is_row(given)
                            && matches!(self.plan.types[ty.0 as usize], TypeDef::Record { .. })
                            && matches!(
                                self.plan.types[given.ty.0 as usize],
                                TypeDef::Optional { .. }
                            )
                        {
                            return Err(self.plan_error(&inner.file, p.span, ROW_OR_DEFAULT));
                        }
                        // The argument keeps the fields that only it has.
                        ty = self.with_fields(&inner.file, ty, given.ty, &[])?;
                    }
                    // A text that the checker knows to be one of a few keeps its type.
                    let given = value.as_ref().map(|v| &self.plan.types[v.ty.0 as usize]);
                    if let Some(&TypeDef::Optional { value }) = given
                        && matches!(self.plan.types[value.0 as usize], TypeDef::String)
                        && matches!(self.plan.types[ty.0 as usize], TypeDef::Enum { .. })
                    {
                        ty = value;
                    }
                    match value {
                        None => self.expected(&mut inner, default, ty)?,
                        Some(value) => {
                            self.value_or(&mut inner, value, (ty, None), p.span, |this, inner| {
                                this.expected(inner, default, ty)
                            })?
                        }
                    }
                }
                (None, None) => return Err(f.fail("helper argument count")),
            };
            self.bind_value(&mut inner, &p.pattern, value)?;
        }
        self.graph.budget.charge(
            &f.file,
            64 * (arguments.len() + inner.env.len() + 1)
                + inner.binding_work()
                + flow::TRACE_ENTRY_WORK * inner.branch.len(),
        )?;
        if let Ty::Function(_, ret, _) = signature
            && !matches!(ret.as_ref(), Ty::Void | Ty::Undefined)
        {
            let mut ty = self.scalar(ret)?;
            let (results, statements) = body.results();
            self.graph.budget.charge(&f.file, statements)?;
            for result in results {
                ty = self.kept(&inner, result, ty)?;
            }
            inner.returns = Some(ty);
        }
        let mut result = self.body(&mut inner, body)?;
        if !f.pure {
            self.graph
                .budget
                .charge(&f.file, inner.rows.work() * (1 + links.len()))?;
            f.rows.leave(&inner.rows, &links, call);
        }
        if inner.pure
            && let Some(value) = &mut result
        {
            value.trace.append(&mut inner.return_trace);
        }
        inner.restore_call_heap(f, self.graph.budget)?;
        if inner.pure {
            if inner.slots.is_empty() && inner.context.is_empty() {
                view::compact_frames(&mut inner.block)?;
            } else {
                // A capture supplies every slot of the state or context. Keep only
                // the inputs the helper uses so the caller depends on those alone.
                view::compact_helper(&self.plan.functions, &mut inner.block, &mut arguments)?;
            }
        } else if let Some(ids) = self.compact_state(&mut inner)? {
            view::prune(&mut arguments, &ids);
        }
        // The result exists only where the jumps in the helper let it return.
        let decided: Trace = inner.branch.difference(&f.branch).cloned().collect();
        if inner.pure
            && !decided.is_empty()
            && let Some(value) = &mut result
        {
            value.trace =
                flow::control(&value.trace, &decided, &f.file, self.graph.budget)?.into_owned();
        }
        // Statements that run after the call depend on its return as well.
        if f.in_turn || result.is_none() {
            f.branch.extend(decided);
        }
        let ty = result
            .as_ref()
            .map(|v| v.ty)
            .unwrap_or_else(|| self.ty(TypeDef::Unit));
        let file = inner.file.clone();
        let function = self
            .finish(inner, ty, false)
            .map_err(|error| self.locate(&file, body.params.span, error))?;
        if let Some([name]) = self.graph.sources[key.0.as_str()]
            .value_exports
            .get(&key.1)
            .map(Vec::as_slice)
        {
            self.operations
                .insert(function, (key.0.clone(), name.clone()));
        }
        self.active.remove(&key);
        let op = Operation::Call {
            function,
            arguments,
        };
        if let Some(v) = result {
            Ok(Some(
                f.push(ty, op, v.trace).with_allocations(v.allocations),
            ))
        } else {
            f.effect(op);
            Ok(None)
        }
    }

    pub(super) fn body(&mut self, f: &mut Frame, body: Body<'a>) -> Result<Option<Value>> {
        if body.expression
            && let [Statement::ExpressionStatement(st)] = body.body.statements.as_slice()
        {
            let e = &st.expression;
            let v = match f.returns {
                Some(ty) if self.returns_null(ty, e) || self.only_acts(f, e) => {
                    Some(self.returned(f, e, ty)?)
                }
                Some(_) => Some(self.expr(f, e)?),
                None if self.gives_nothing(f, e) => {
                    self.run_returned(f, e)?;
                    None
                }
                None => Some(self.expr(f, e)?),
            };
            if let Some(v) = &v {
                f.block.exit = Exit::Return { value: Some(v.id) };
            }
            return Ok(v);
        }
        match self.last_statements(f, &body.body.statements, true)? {
            Some(result) => Ok(result),
            None => self.end(f),
        }
    }

    /// Whether `e` acts and has no value here: a change, an event, or a call of
    /// a function without a result.
    fn only_acts(&self, f: &Frame, e: &Expression) -> bool {
        self.graph.facts.only_changes(&f.file, e)
            || matches!(e.get_inner_expression(), Expression::CallExpression(c)
                if matches!(self.graph.checked(&f.file, c.span), Ok(Ty::Void | Ty::Undefined)))
    }

    /// Lowers statements of a function outside its branches. Gives the result
    /// of the function if one of them ends it. `last` says that no statement
    /// of the function comes after them.
    fn last_statements(
        &mut self,
        f: &mut Frame,
        statements: &'a [Statement<'a>],
        last: bool,
    ) -> Result<Option<Option<Value>>> {
        for (index, st) in statements.iter().enumerate() {
            let last = last && index + 1 == statements.len();
            let result = match st {
                Statement::BlockStatement(b) => self.last_statements(f, &b.body, last)?,
                Statement::ReturnStatement(r) if f.returns.is_none() && self.no_value(f, r) => {
                    if let Some(e) = &r.argument {
                        self.run_returned(f, e)?;
                    }
                    f.block.exit = Exit::Return { value: None };
                    Some(None)
                }
                Statement::ReturnStatement(r) => Some(if let Some(e) = &r.argument {
                    let mut v = if let Some(ty) = f.returns {
                        // An earlier `return` has fixed the type of the result.
                        let ty = match self.returned.contains(&f.id) {
                            true => ty,
                            false => self.kept(f, e, ty)?,
                        };
                        self.returned(f, e, ty)?
                    } else {
                        self.expr(f, e)?
                    };
                    v.allocations.merge(&f.return_allocations);
                    f.block.exit = Exit::Return { value: Some(v.id) };
                    Some(v)
                } else {
                    self.end(f)?
                }),
                Statement::ThrowStatement(t) => {
                    self.throw(f, t)
                        .map_err(|error| self.locate(&f.file, t.span, error))?;
                    Some(f.returns.map(|ty| {
                        Value::unreachable(ty).with_allocations(f.return_allocations.clone())
                    }))
                }
                Statement::SwitchStatement(sw) if last => self
                    .returned_switch(f, sw)
                    .map_err(|error| self.locate(&f.file, sw.span, error))?
                    .map(Some),
                _ => {
                    self.statement(f, st)?;
                    None
                }
            };
            if result.is_some() {
                if let Some(next) = statements.get(index + 1) {
                    return Err(self.plan_error(&f.file, next.span(), UNREACHABLE));
                }
                return Ok(result);
            }
        }
        Ok(None)
    }

    /// Lowers the value of a `return` in a function that returns a `ty`.
    fn returned(&mut self, f: &mut Frame, e: &'a Expression<'a>, ty: TypeId) -> Result<Value> {
        let optional = matches!(self.plan.types[ty.0 as usize], TypeDef::Optional { .. });
        // A function with a declared result gives what JavaScript gives, which
        // is the new value. So a change is no end without a value here.
        if self.graph.facts.only_changes(&f.file, e) {
            return Err(self.plan_error(&f.file, e.span(), NO_VALUE));
        }
        if (f.opens || optional && !self.undefined(f, e)) && self.gives_nothing(f, e) {
            self.run_returned(f, e)?;
            return Ok(f.push(ty, Operation::OptionalNone, Trace::new()));
        }
        if !f.opens {
            if self.only_acts(f, e) {
                return Err(self.plan_error(&f.file, e.span(), NO_VALUE));
            }
            return self.expected(f, e, ty);
        }
        let value = self.expr(f, e)?;
        let payload = match self.plan.types[ty.0 as usize] {
            TypeDef::Unit => {
                // `opened_type` needs no more than this.
                self.opened = Some(value.ty);
                return Err(f.fail("the type of the first `open` is found"));
            }
            TypeDef::Optional { value } => value,
            _ => ty,
        };
        if value.ty != payload {
            let message = crate::types::OPENS_ONE_TYPE;
            return Err(self.graph.error(&f.file, e.span(), "Type error", message));
        }
        self.cast_value(f, value, ty, e.span())
    }

    /// Whether a `return` gives no value.
    fn no_value(&self, f: &Frame, r: &ReturnStatement) -> bool {
        r.argument.as_ref().is_none_or(|e| self.gives_nothing(f, e))
    }

    /// Whether an expression is `undefined`, or only acts.
    fn gives_nothing(&self, f: &Frame, e: &Expression) -> bool {
        self.undefined(f, e) || self.only_acts(f, e)
    }

    /// Lowers what a `return` runs if it [`gives nothing`](Self::gives_nothing).
    fn run_returned(&mut self, f: &mut Frame, e: &'a Expression<'a>) -> Result<()> {
        if self.undefined(f, e) {
            return Ok(());
        }
        self.action(f, e)
            .map_err(|error| self.locate(&f.file, e.span(), error))
    }

    /// Ends a function where it returns no value. The type checker has found
    /// that a function with a declared result reaches this place only where the
    /// result can be `undefined`.
    fn end(&mut self, f: &mut Frame) -> Result<Option<Value>> {
        let Some(ty) = f.returns else {
            return Ok(None);
        };
        let mut value = Value::unreachable(ty);
        if let TypeDef::Optional { .. } = self.plan.types[ty.0 as usize] {
            value = f.push(ty, Operation::OptionalNone, Trace::new());
            f.block.exit = Exit::Return {
                value: Some(value.id),
            };
        } else {
            f.block.exit = Exit::InvalidValue;
        }
        value.allocations.merge(&f.return_allocations);
        Ok(Some(value))
    }

    pub(super) fn statement(&mut self, f: &mut Frame, st: &'a Statement<'a>) -> Result<()> {
        self.lower_statement(f, st)
            .map_err(|error| self.locate(&f.file, st.span(), error))
    }

    fn lower_statement(&mut self, f: &mut Frame, st: &'a Statement<'a>) -> Result<()> {
        match st {
            Statement::FunctionDeclaration(_) => Ok(()),
            Statement::SwitchStatement(sw) => self.switch(f, sw),
            Statement::ForOfStatement(st) => self.for_of(f, st),
            Statement::ForStatement(_)
            | Statement::WhileStatement(_)
            | Statement::DoWhileStatement(_)
                if !f.in_turn =>
            {
                Err(self.graph.error(
                    &f.file,
                    st.span(),
                    "LANG-116",
                    "The body of a pattern cannot have this loop. Move the loop to a function at \
                     module scope that returns the result.",
                ))
            }
            Statement::ForStatement(st) => self.for_loop(f, st),
            Statement::WhileStatement(st) => self.repeat(
                f,
                Repeat {
                    test: Some(&st.test),
                    body: &st.body,
                    update: None,
                    body_first: false,
                },
            ),
            Statement::DoWhileStatement(st) => self.repeat(
                f,
                Repeat {
                    test: Some(&st.test),
                    body: &st.body,
                    update: None,
                    body_first: true,
                },
            ),
            Statement::BreakStatement(_) => {
                let target = f.exits.on_break.ok_or_else(|| {
                    f.fail("`break` leaves a loop or a `switch` of the same function")
                })?;
                f.block.exit = f.leave(target);
                Ok(())
            }
            Statement::ContinueStatement(_) => {
                let target = f
                    .exits
                    .on_continue
                    .ok_or_else(|| f.fail("`continue` belongs to a loop of the same function"))?;
                f.block.exit = f.leave(target);
                Ok(())
            }
            Statement::ReturnStatement(_) if f.inline_callback => {
                Err(f.fail("use a conditional expression or a final callback return"))
            }
            Statement::ReturnStatement(r) if f.returns.is_some() => {
                self.returned.insert(f.id);
                let ty = f.returns.unwrap();
                let v = if let Some(value) = &r.argument {
                    self.returned(f, value, ty)?
                } else {
                    f.push(ty, Operation::OptionalNone, Trace::new())
                };
                f.return_allocations.merge(&v.allocations);
                if f.pure {
                    self.early_returns.push(f.id);
                    let reads = f.branch.iter().chain(f.earlier.iter()).chain(&v.trace);
                    f.return_trace.extend(reads.cloned());
                }
                f.branch.extend(v.trace);
                f.block.exit = Exit::Return { value: Some(v.id) };
                Ok(())
            }
            Statement::EmptyStatement(_) => Ok(()),
            Statement::VariableDeclaration(v) => self.variables(f, v),
            Statement::ExpressionStatement(st) => self.action(f, &st.expression),
            Statement::BlockStatement(b) => self.statements(f, &b.body),
            Statement::ReturnStatement(r) if !f.path.is_empty() && self.no_value(f, r) => {
                if let Some(e) = &r.argument {
                    self.run_returned(f, e)?;
                }
                f.block.exit = Exit::Return { value: None };
                Ok(())
            }
            Statement::ThrowStatement(t) if !f.path.is_empty() => self.throw(f, t),
            Statement::IfStatement(i) => {
                let cond = self.expr(f, &i.test)?;
                let cond = self.truthy(f, cond)?;
                self.arms(f, cond, |this, inner, arm| {
                    this.narrow_wish(inner, &i.test, arm == 0)?;
                    match [Some(&i.consequent), i.alternate.as_ref()][arm] {
                        Some(st) => this.statement(inner, st),
                        None => Ok(()),
                    }
                })
            }
            _ => Err(self.graph.error(
                &f.file,
                st.span(),
                "PLAN-61",
                "unsupported statement, use const, if, a call or a state assignment",
            )),
        }
    }

    /// Lowers both sides of a decision. `lower` writes arm 0, which runs if
    /// `condition` is true, and arm 1.
    pub(super) fn arms(
        &mut self,
        f: &mut Frame,
        condition: Value,
        mut lower: impl FnMut(&mut Self, &mut Frame, usize) -> Result<()>,
    ) -> Result<()> {
        f.branch.extend(condition.trace);
        let mut arms = vec![];
        let mut after = f.branch.clone();
        let rows = f.rows.clone();
        for index in 0..2 {
            let mut inner = self.branch_frame(f, index as u32)?;
            inner.rows = rows.clone();
            lower(self, &mut inner, index)?;
            data::some_reads(&mut after, &inner.branch, &mut self.path_reads);
            f.merge_bindings(&inner, self.graph.budget)?;
            arms.push(Box::new(Arm {
                arguments: (0..f.types.len() as u32).map(ValueId).collect(),
                body: inner.block,
            }));
        }
        f.branch = after;
        f.effect(Operation::If {
            condition: condition.id,
            no: arms.pop().unwrap(),
            yes: arms.pop().unwrap(),
        });
        Ok(())
    }

    /// Lowers `??=`, `||=` and `&&=`. They evaluate and assign the right side
    /// only if the present value `old` calls for it.
    pub(super) fn assign_if(
        &mut self,
        f: &mut Frame,
        old: Value,
        op: &str,
        assign: impl FnOnce(&mut Self, &mut Frame) -> Result<()>,
    ) -> Result<()> {
        let condition = match (op, &self.plan.types[old.ty.0 as usize]) {
            ("??=", TypeDef::Optional { .. }) => f.push(
                self.ty(TypeDef::Bool),
                Operation::OptionalIsSome { value: old.id },
                old.trace,
            ),
            // The present value is always there.
            ("??=", _) => return Ok(()),
            _ => self.truthy(f, old)?,
        };
        let assigns = usize::from(op != "&&=");
        let mut assign = Some(assign);
        self.arms(f, condition, |this, inner, arm| {
            match assign.take_if(|_| arm == assigns) {
                Some(assign) => assign(this, inner),
                None => Ok(()),
            }
        })
    }

    /// Refuses the event with the message of the error.
    fn throw(&mut self, f: &mut Frame, t: &'a ThrowStatement<'a>) -> Result<()> {
        if let Expression::NewExpression(new) = t.argument.get_inner_expression()
            && let Expression::Identifier(id) = &new.callee
            && id.name == "Error"
            && self.graph.symbol(&f.file, id).is_none()
            && let [Argument::StringLiteral(message)] = new.arguments.as_slice()
        {
            let reason = self.literal(
                f,
                TypeDef::String,
                Literal::String {
                    value: crate::frontend::literal(message),
                },
            );
            f.block.exit = Exit::Fault { reason: reason.id };
            return Ok(());
        }
        Err(self.graph.error(
            &f.file,
            t.span,
            "PLAN-61",
            "throw an Error with a literal message",
        ))
    }

    pub(super) fn variables(
        &mut self,
        f: &mut Frame,
        v: &'a VariableDeclaration<'a>,
    ) -> Result<()> {
        for decl in &v.declarations {
            let e = decl
                .init
                .as_ref()
                .ok_or_else(|| f.fail("initialize the binding"))?
                .get_inner_expression();
            // A regular expression is a constant of the calls that use it.
            if matches!(e, Expression::ArrowFunctionExpression(_))
                || v.kind == VariableDeclarationKind::Const
                    && matches!(self.graph.checked(&f.file, e.span()), Ok(Ty::Regex(_)))
                || f.pure
                    && v.kind == VariableDeclarationKind::Const
                    && matches!(self.graph.checked(&f.file, e.span()), Ok(Ty::View))
            {
                continue;
            }
            if f.pure
                && v.kind == VariableDeclarationKind::Const
                && let Expression::CallExpression(c) = e
                && let Ty::Pattern(_, output) = self.graph.operation(&f.file, c)?
                && (self.sites.contains_key(&(f.file.clone(), c.span.start))
                    || output.fields().is_some_and(|fields| {
                        fields.contains_key("[UI]")
                            || fields.contains_key(UiTarget::WEB)
                            || fields.contains_key("[TITLE]")
                    }) && self
                        .applications
                        .contains_key(&(f.file.clone(), c.span.start)))
            {
                continue;
            }
            if let Expression::CallExpression(c) = e.get_inner_expression()
                && let Ty::Author(n) = self.graph.operation(&f.file, c)?
                && matches!(
                    n.as_str(),
                    "llmDialog"
                        | "generateText"
                        | "generateObject"
                        | "fetchText"
                        | "fetchJson"
                        | "fetch"
                )
            {
                if n == "llmDialog" {
                    let dialog = self.dialog(f, c)?;
                    self.bind_fields(f, &decl.id, dialog)?;
                } else {
                    let value = self.expr(f, e)?;
                    self.bind_value(f, &decl.id, value)?;
                }
                continue;
            }
            if f.pure && f.path.is_empty() && f.has_writes() {
                f.initializer_writes.insert(e.span().start, f.write_count);
            }
            let binding = if v.kind == VariableDeclarationKind::Let {
                let name = decl
                    .id
                    .get_binding_identifier()
                    .ok_or_else(|| f.fail("expected a mutable name"))?;
                let place = (f.file.clone(), name.span.start);
                let ty = self.scalar(&self.graph.facts.bindings[&place].clone())?;
                let ty = self.kept(f, e, ty)?;
                let value = self.expected(f, e, ty)?;
                let source = &self.graph.sources[f.file.as_str()];
                if name
                    .symbol_id
                    .get()
                    .is_some_and(|name| source.stable.contains(&name))
                {
                    // Nothing assigns it again, as in the body of every pattern.
                    Binding::Local(value.into())
                } else {
                    let locals = &mut self.plan.functions[f.id.0 as usize].locals;
                    let local = LocalId(locals.len() as u32);
                    locals.push(ty);
                    f.effect(Operation::LocalSet {
                        local,
                        value: value.id,
                    });
                    f.rows.assign(local);
                    Binding::Mutable(local, value.into(), f.fresh_site())
                }
            } else if let Some(id) = self.verb(f, e)? {
                Binding::Verb(id)
            } else if matches!(self.binding(f, e), Some(Binding::State)) {
                Binding::State
            } else if let Some(Binding::Field(name)) = self.binding(f, e)
                && self.state.get(&name).is_some_and(|s| {
                    s.explicit_ref
                        || ((f.pure || !self.entry)
                            && decl.id.get_binding_identifier().is_some()
                            && self.instance_input(s))
                })
            {
                Binding::Field(name)
            } else if decl.type_annotation.is_some()
                && let Some(id) = decl.id.get_binding_identifier()
                && let Some(declared) = self
                    .graph
                    .facts
                    .bindings
                    .get(&(f.file.clone(), id.span.start))
                && match declared {
                    Ty::Record(fields) => {
                        matches!(e.get_inner_expression(), Expression::ObjectExpression(_))
                            && fields.values().all(|field| field.attributes.is_empty())
                    }
                    // The checker keeps the declared type here.
                    _ => {
                        declared.admits_null()
                            && !matches!(declared.present(), Ty::Row(..) | Ty::Ref(_) | Ty::View)
                    }
                }
            {
                // The annotation supplies the enum and union tags that
                // a literal alone cannot encode in the record slots.
                let declared = declared.clone();
                let file = f.file.clone();
                self.copies_rows(f, e, &file, &decl.id);
                let ty = self.scalar(&declared)?;
                let ty = self.kept(f, e, ty)?;
                Binding::Local(self.expected(f, e, ty)?.into())
            } else {
                let file = f.file.clone();
                self.copies_rows(f, e, &file, &decl.id);
                let mut value = self.expr(f, e)?;
                if decl.type_annotation.is_some()
                    && self.variants.contains_key(&value.ty)
                    && let Some(id) = decl.id.get_binding_identifier()
                    && let Some(declared) = self
                        .graph
                        .facts
                        .bindings
                        .get(&(f.file.clone(), id.span.start))
                        .cloned()
                {
                    let ty = self.scalar(&declared)?;
                    let checked = self.graph.checked(&f.file, e.span())?.clone();
                    if let Some(narrowed) = self.narrowed_union(f, &value, ty, &checked)? {
                        value = narrowed;
                    }
                }
                Binding::Local(value.into())
            };
            if let Binding::Local(value) = binding {
                if matches!(decl.id, BindingPattern::ObjectPattern(_)) && self.is_row(&value) {
                    self.use_row(f, e, decl.span)?;
                }
                self.bind_value(f, &decl.id, Rc::unwrap_or_clone(value))?;
                continue;
            }
            self.bind_fields(f, &decl.id, binding)?;
            if matches!(decl.id, BindingPattern::ObjectPattern(_)) {
                self.snapshot(f, decl.span)?
            }
        }
        Ok(())
    }

    /// Resolves the owner once so assignments and writable setters check
    /// the same column policy and record the same destination influences.
    fn write_column(
        &mut self,
        f: &mut Frame,
        owner: &'a Expression<'a>,
        name: &str,
        span: Span,
        operator: &str,
        rhs: &'a Expression<'a>,
    ) -> Result<()> {
        if f.pure {
            if matches!(
                self.binding(f, owner),
                Some(Binding::Local(_) | Binding::Mutable(..))
            ) {
                return Err(self.graph.error(&f.file, span, "PLAN-34", RECORD_IS_FIXED));
            }
            return Err(self
                .graph
                .error(&f.file, span, "PLAN-37", "write outside handler"));
        }
        self.use_row(f, owner, span)?;
        let row = self.expr(f, owner)?;
        let row = self.present(f, row)?;
        if matches!(self.plan.types[row.ty.0 as usize], TypeDef::Record { .. }) {
            return Err(self.graph.error(&f.file, span, "PLAN-34", RECORD_IS_FIXED));
        }
        let (relation, row) = self.resolve_row(f, row)?;
        let (field, ty, _) = self.row_field(f, Columns::Stored(relation), name, span)?;
        let value = if operator == "=" {
            self.expected(f, rhs, ty)?
        } else {
            let old = self.member(f, row.clone(), name, span)?;
            let rhs = self.expr(f, rhs)?;
            self.binary(f, old, operator.trim_end_matches('='), rhs)?
        };
        self.set_column(f, (relation, &row), FieldId(field), (name, span), value)
    }

    /// Writes a value that has the type of the field.
    pub(super) fn set_column(
        &mut self,
        f: &mut Frame,
        (relation, row): (RelationId, &Value),
        field: FieldId,
        (name, span): (&str, Span),
        value: Value,
    ) -> Result<()> {
        let observes = self.plan.observes_replaced(relation, field);
        let relation = &self.plan.relations[&relation];
        let (def, policies) = (relation.fields[&field].clone(), relation.policies.clone());
        let sink = self.sink(f, span, name, value.trace, &policies, Some(&def))?;
        sink.observes_replaced = observes;
        sink.destination = row.trace.clone();
        f.effect(Operation::RowSet {
            row: row.id,
            field,
            value: value.id,
        });
        Ok(())
    }

    fn local_assignment(
        &mut self,
        f: &mut Frame,
        id: &IdentifierReference,
        op: &str,
        rhs: Option<&'a Expression<'a>>,
    ) -> Result<()> {
        let key = self
            .graph
            .symbol(&f.file, id)
            .ok_or_else(|| f.fail("unresolved assignment"))?;
        let Some(Binding::Mutable(local, old, site)) = f.env.get(&key).cloned() else {
            return Err(self.graph.error(
                &f.file,
                id.span,
                "PLAN-33",
                "Only a `let` of this function can be assigned here. Copy a parameter into a \
                 `let`. A nested function returns a value instead of assigning a variable of \
                 the function around it.",
            ));
        };
        let mut v = if let ("=", Some(e)) = (op, rhs) {
            self.expected(f, e, old.ty)?
        } else {
            let lhs = f.push(old.ty, Operation::LocalGet { local }, old.trace.clone());
            if is_logical(op) {
                return self.assign_if(f, lhs, op, |this, inner| {
                    this.local_assignment(inner, id, "=", rhs)
                });
            }
            let rhs = match rhs {
                Some(e) => self.expr(f, e)?,
                None => self.one(f, lhs.ty),
            };
            let op = match op {
                "++" => "+",
                "--" => "-",
                _ => op.trim_end_matches('='),
            };
            self.binary(f, lhs, op, rhs)?
        };
        v.trace.extend(f.branch.iter().cloned());
        f.effect(Operation::LocalSet { local, value: v.id });
        f.rows.assign(local);
        f.write_count += 1;
        f.heap.mark(site, f.write_count);
        f.env.insert(key, Binding::Mutable(local, v.into(), site));
        Ok(())
    }

    pub(super) fn action(&mut self, f: &mut Frame, e: &'a Expression<'a>) -> Result<()> {
        match e.get_inner_expression() {
            Expression::SequenceExpression(steps) => {
                for step in &steps.expressions {
                    self.action(f, step)
                        .map_err(|error| self.locate(&f.file, step.span(), error))?;
                }
                Ok(())
            }
            Expression::AssignmentExpression(a) => {
                if let AssignmentTarget::AssignmentTargetIdentifier(id) = &a.left {
                    return self.local_assignment(f, id, a.operator.as_str(), Some(&a.right));
                }
                let m = a
                    .left
                    .as_member_expression()
                    .ok_or_else(|| f.fail("write a named state field"))?;
                let op = a.operator.as_str();
                if let MemberExpression::ComputedMemberExpression(m) = m
                    && let Ty::Array(..) = self
                        .graph
                        .checked(&f.file, m.object.get_inner_expression().span())?
                {
                    return self.element_assignment(f, m, op, &a.right);
                }
                let (_, name) = m
                    .static_property_info()
                    .ok_or_else(|| f.fail("dynamic assignment"))?;
                if is_logical(op) {
                    return Err(self.plan_error(
                        &f.file,
                        a.span,
                        format!(
                            "`{op}` assigns a `let` or an element of a local array. Write an `if` \
                             statement for a field"
                        ),
                    ));
                }
                if !matches!(self.binding(f, m.object()), Some(Binding::State)) {
                    return self.write_column(
                        f,
                        m.object(),
                        name,
                        a.span,
                        a.operator.as_str(),
                        &a.right,
                    );
                }
                if a.operator.as_str() == "=" {
                    return self.write_value(f, name, a.span, &a.right);
                }
                let v = {
                    let old = self.read(f, name, a.span)?;
                    let rhs = self.expr(f, &a.right)?;
                    self.binary(f, old, a.operator.as_str().trim_end_matches('='), rhs)?
                };
                self.write(f, name, a.span, v)
            }
            Expression::UpdateExpression(u) => {
                if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = &u.argument {
                    return self.local_assignment(f, id, u.operator.as_str(), None);
                }
                let m = u
                    .argument
                    .as_member_expression()
                    .ok_or_else(|| f.fail("update a named state field"))?;
                let (_, name) = m
                    .static_property_info()
                    .ok_or_else(|| f.fail("dynamic update"))?;
                if !matches!(self.binding(f, m.object()), Some(Binding::State)) {
                    return Err(f.fail("update a bound state field"));
                }
                let old = self.read(f, name, u.span)?;
                let one = self.one(f, old.ty);
                let v = self.binary(
                    f,
                    old,
                    if u.operator.as_str() == "++" {
                        "+"
                    } else {
                        "-"
                    },
                    one,
                )?;
                self.write(f, name, u.span, v)
            }
            Expression::CallExpression(c) if matches!(self.graph.operation(&f.file, c)?, Ty::Method(owner, _) if matches!(&**owner, Ty::Builtin(n) if n == "space")) =>
            {
                let Ty::Method(_, method) = self.graph.operation(&f.file, c)? else {
                    unreachable!()
                };
                let action = match method.as_str() {
                    "give" => match c.arguments[1]
                        .as_expression()
                        .map(Expression::get_inner_expression)
                    {
                        Some(Expression::StringLiteral(role)) if role.value == "reader" => {
                            SpaceAction::GiveReader
                        }
                        Some(Expression::StringLiteral(role)) if role.value == "writer" => {
                            SpaceAction::GiveWriter
                        }
                        Some(Expression::StringLiteral(role)) if role.value == "owner" => {
                            SpaceAction::GiveOwner
                        }
                        _ => return Err(f.fail("give expects a literal role")),
                    },
                    "take" => SpaceAction::Take,
                    "leave" => SpaceAction::Leave,
                    "delete" => SpaceAction::Delete,
                    _ => return Err(f.fail("expected a space verb")),
                };
                let subject = match c
                    .arguments
                    .first()
                    .and_then(|a| a.as_expression())
                    .map(Expression::get_inner_expression)
                {
                    None => None,
                    Some(Expression::StringLiteral(name)) if name.value == "everyone" => None,
                    Some(value) => Some(self.expr(f, value)?),
                };
                self.sink(
                    f,
                    c.span,
                    "membership",
                    subject
                        .as_ref()
                        .map(|s| s.trace.clone())
                        .unwrap_or_default(),
                    &RelationPolicies::default(),
                    None,
                )?;
                f.effect(Operation::Space {
                    action,
                    subject: subject.map(|s| s.id),
                });
                Ok(())
            }
            Expression::CallExpression(c)
                if matches!(self.graph.operation(&f.file, c)?, Ty::Verb(_)) =>
            {
                if let Some(Binding::Field(name)) = self.binding(f, &c.callee) {
                    let target = self.read(f, &name, c.span)?;
                    let TypeDef::Reference {
                        kind: RefKind::Verb { signature },
                    } = self.plan.types[target.ty.0 as usize]
                    else {
                        return Err(f.fail("expected verb reference"));
                    };
                    let TypeDef::Signature { parameters, .. } =
                        &self.plan.types[signature.0 as usize]
                    else {
                        unreachable!()
                    };
                    let ty = parameters[0];
                    if !c.arguments.is_empty() {
                        return Err(f.fail("expected a void verb"));
                    }
                    let event = self.event_record(f, ty, Map::new());
                    let sink = self.sink(
                        f,
                        c.span,
                        "bound verb",
                        event.trace,
                        &RelationPolicies::default(),
                        None,
                    )?;
                    sink.dynamic = true;
                    sink.destination = target.trace;
                    f.effect(Operation::SendVerb {
                        reference: target.id,
                        event: event.id,
                    });
                    return Ok(());
                }
                let Expression::StaticMemberExpression(m) = c.callee.get_inner_expression() else {
                    return Err(self.graph.error(
                        &f.file,
                        c.span,
                        "LANG-41",
                        "write the instance and its verb, as in `board.add({ text })`. A \
                         handler cannot send an event to a handler of its own pattern yet. \
                         Move the work that both do to a function. If one event cannot do all \
                         the work, store how far it is and let `once` send the next event",
                    ));
                };
                let receiver = self.expr(f, &m.object)?;
                let (receiver, interface, verb, ty) =
                    self.member_verb(f, receiver, m.property.name.as_str())?;
                let args = self.event_values(f, interface, verb, ty, c)?;
                let event = self.event_record(f, ty, args);
                self.send_member(f, c.span, receiver, interface, verb, event)?;
                Ok(())
            }
            Expression::CallExpression(c) if matches!(self.graph.operation(&f.file,c)?,Ty::Author(n) if n=="fetch") => {
                self.enqueue_fetch(f, c)
            }
            Expression::CallExpression(c)
                if matches!(self.graph.operation(&f.file, c)?, Ty::Method(t, n)
                if match (t.as_ref(), n.as_str()) {
                    (Ty::Map(..), "set" | "delete") | (Ty::Set(_), "add" | "delete") => true,
                    (Ty::Array(..), "forEach") => true,
                    (Ty::Array(_, crate::types::Mode::Mutable), n) => arrays::changes_array(n),
                    _ => false,
                }) =>
            {
                self.intrinsic(f, c)?;
                Ok(())
            }
            Expression::CallExpression(c)
                if matches!(
                    self.graph.operation(&f.file, c)?,
                    Ty::Method(of, name)
                        if name == "assign" && matches!(&**of, Ty::Builtin(owner) if owner == "Object")
                ) =>
            {
                self.assign_fields(f, c)
            }
            Expression::CallExpression(c) if self.graph.writes(&f.file, c) => {
                let Some(m) = c.callee.as_member_expression() else {
                    return Err(f.fail("use a bound write operation"));
                };
                let Some(Binding::Field(name)) = self.binding(f, m.object()) else {
                    if let Ty::Method(receiver, method) = self.graph.operation(&f.file, c)?
                        && matches!(receiver.as_ref(), Ty::Writable(_))
                        && method == "set"
                        && let Expression::StaticMemberExpression(column) =
                            m.object().get_inner_expression()
                        && let [arg] = c.arguments.as_slice()
                        && let Some(rhs) = arg.as_expression()
                    {
                        let member = self.expr(f, &column.object)?;
                        if self.is_instance(member.ty) {
                            let (member, interface) = self.instance(f, member)?;
                            let contract = &self.plan.interface.requires[&interface];
                            let (&id, output) = contract
                                .outputs
                                .iter()
                                .find(|(_, e)| {
                                    e.name.current.index_key() == column.property.name.as_bytes()
                                })
                                .ok_or_else(|| f.fail("unknown writable export"))?;
                            let mut ty = output.ty.ty;
                            if let TypeDef::Optional { value } = self.plan.types[ty.0 as usize] {
                                ty = value
                            }
                            let TypeDef::Reference {
                                kind: RefKind::Writable { row_type, field },
                            } = self.plan.types[ty.0 as usize]
                            else {
                                return Err(f.fail("expected writable export"));
                            };
                            let TypeDef::Row { fields } = &self.plan.types[row_type.0 as usize]
                            else {
                                return Err(f.fail("invalid writable signature"));
                            };
                            let value = self.expected(f, rhs, fields[&field].ty)?;
                            let event = self.event_record(f, row_type, [(field, value)].into());
                            let verb = VerbId(u32::MAX - id.0);
                            let result = self.ty(TypeDef::Unit);
                            let setter = ContractVerb {
                                name: export(&format!("$set:{}", column.property.name)),
                                argument_row_type: row_type,
                                result,
                                caller_requirements: None,
                            };
                            let setter = MemberSetter {
                                field: id,
                                verb: setter,
                            };
                            if self
                                .plan
                                .interface
                                .member_setters
                                .entry(interface)
                                .or_default()
                                .insert(verb, setter.clone())
                                .is_some_and(|old| old != setter)
                            {
                                return Err(f.fail("ambiguous writable export"));
                            }
                            self.send_member(f, c.span, member, interface, verb, event)?;
                            return Ok(());
                        }
                        return self.write_column(
                            f,
                            &column.object,
                            column.property.name.as_str(),
                            c.span,
                            "=",
                            rhs,
                        );
                    }
                    return Err(f.fail("write a state field"));
                };
                if let Ty::Method(_, method) = self.graph.operation(&f.file, c)?
                    && matches!(method.as_str(), "remove" | "moveAfter")
                {
                    let move_after = method == "moveAfter";
                    let mut rows = vec![];
                    let mut destination = Trace::new();
                    for arg in &c.arguments {
                        let v = self.expr(
                            f,
                            arg.as_expression()
                                .ok_or_else(|| f.fail("expected reference"))?,
                        )?;
                        let v = self.present(f, v)?;
                        let (rel, row) = self.resolve_row(f, v)?;
                        if rel != self.state[&name].relation {
                            return Err(f.fail("wrong collection"));
                        }
                        destination.extend(row.trace);
                        rows.push(row.id)
                    }
                    let op = match rows.as_slice() {
                        [row] if !move_after => {
                            self.notice_removal(f, c.span, &name)?;
                            Operation::RowRemove { row: *row }
                        }
                        [row, previous] if move_after => Operation::RowMoveAfter {
                            row: *row,
                            previous: *previous,
                        },
                        _ => return Err(f.fail("invalid collection mutation")),
                    };
                    let mutation = self.sink(
                        f,
                        c.span,
                        &name,
                        Trace::new(),
                        &self.plan.relations[&self.state[&name].relation]
                            .policies
                            .clone(),
                        None,
                    )?;
                    mutation.membership = !move_after;
                    mutation.destination = destination;
                    f.effect(op);
                    if !move_after && let Some(row) = c.arguments[0].as_expression() {
                        self.remove_row(f, row, self.state[&name].relation);
                    }
                    return Ok(());
                }
                let [arg] = c.arguments.as_slice() else {
                    return Err(f.fail("write one value"));
                };
                let arg = arg
                    .as_expression()
                    .ok_or_else(|| f.fail("write one argument"))?;
                match self.graph.operation(&f.file, c)? {
                    Ty::Method(_, method) if method == "applyChanges" => {
                        let value = self.text_operation(
                            f,
                            m.object(),
                            LibraryOpId::TEXT_APPLY,
                            &c.arguments,
                            c.span,
                        )?;
                        self.write(f, &name, c.span, value)
                    }
                    Ty::Method(_, method) if method == "set" => {
                        self.write_value(f, &name, c.span, arg)
                    }
                    Ty::Method(_, method) if method == "push" => self.create(f, &name, c.span, arg),
                    _ => Err(f.fail("unsupported write operation")),
                }
            }
            Expression::CallExpression(c) => {
                self.call(f, c)?;
                Ok(())
            }
            _ => Err(f.fail("use a handler call or state assignment")),
        }
    }

    /// Resolves a source name to the stable column and its initializer type.
    pub(super) fn row_field(
        &mut self,
        f: &Frame,
        columns: Columns,
        name: &str,
        span: Span,
    ) -> Result<(u32, TypeId, Option<ConstantId>)> {
        let column = match columns {
            Columns::Stored(relation) => {
                self.lock.fields[&relation.0].active.get(name).map(|&id| {
                    let column = &self.plan.relations[&relation].fields[&FieldId(id)];
                    (id, column.ty.clone(), column.default)
                })
            }
            Columns::First(ty) => {
                let column = self.first_rows[&ty].columns.get(name).cloned();
                column.map(|(id, column, default)| {
                    let default = default.map(|default| self.constant(column.ty, default));
                    (id, column, default)
                })
            }
        };
        let (field, ty, default) = column
            .ok_or_else(|| self.plan_error(&f.file, span, format!("unknown row field `{name}`")))?;
        Ok((field, self.read_type(&ty), default))
    }

    /// The runtime must distinguish an omitted default from an explicit write
    /// of the same value for a command or a writer's readers (RUN-15, LABEL-130).
    fn needs_presence(&self, columns: Columns, field: FieldId) -> bool {
        let Columns::Stored(relation) = columns else {
            return false;
        };
        let column = FieldUse { relation, field };
        if let Some(policy) = self.plan.relations[&relation].fields[&field].floor
            && self.plan.policies[&policy].confidentiality.names_actor()
        {
            return true;
        }
        self.plan
            .interface
            .commands
            .values()
            .any(|columns| columns.contains(&column))
    }

    /// Evaluates the argument once and translates local record slots to
    /// durable field IDs. The caller fills omitted columns and checks the write.
    pub(super) fn creation_fields(
        &mut self,
        f: &mut Frame,
        columns: Columns,
        arg: &'a Expression<'a>,
    ) -> Result<(Vec<RecordEntry>, Trace)> {
        let span = arg.span();
        let checked = self.graph.checked(&f.file, span)?.clone();
        let permitted = checked
            .fields()
            .ok_or_else(|| self.plan_error(&f.file, span, "append a record value"))?;
        let mut fields = vec![];
        let mut trace = Trace::new();
        if let Expression::ObjectExpression(obj) = arg.get_inner_expression() {
            let mut children = Allocations::empty();
            for prop in &obj.properties {
                let ObjectPropertyKind::ObjectProperty(p) = prop else {
                    return Err(self.plan_error(&f.file, prop.span(), "use named fields"));
                };
                let key = p
                    .key
                    .static_name()
                    .filter(|_| !p.computed)
                    .ok_or_else(|| self.plan_error(&f.file, p.span, "use named fields"))?;
                if !permitted.contains_key(key.as_ref()) {
                    // An assertion can hide a field whose initializer still runs.
                    if !self.undefined(f, &p.value) {
                        self.expr(f, &p.value)?;
                    }
                    continue;
                }
                let (field, ty, default) = self.row_field(f, columns, &key, p.span)?;
                let value = if default.is_some()
                    && matches!(
                        self.graph
                            .checked(&f.file, p.value.get_inner_expression().span())?,
                        Ty::Optional(_) | Ty::Undefined
                    ) {
                    let optional = self.optional(ty);
                    let value = self.expected(f, &p.value, optional)?;
                    if self.needs_presence(columns, FieldId(field)) {
                        value
                    } else {
                        self.present_or(f, value, default)?
                    }
                } else {
                    self.expected(f, &p.value, ty)?
                };
                children.merge(&value.allocations);
                trace.extend(value.trace);
                fields.push(RecordEntry {
                    field,
                    value: value.id,
                });
            }
            f.include_writes(&mut trace, &children);
            return Ok((fields, trace));
        }

        let record = if matches!(self.binding(f, arg), Some(Binding::Event)) {
            None
        } else {
            Some(self.expr(f, arg)?)
        };
        self.copied_fields(f, columns, record, permitted, span)
    }

    /// Reads the columns of a new row from a record that already exists, or
    /// from the event when there is no `record`.
    pub(super) fn copied_fields(
        &mut self,
        f: &mut Frame,
        columns: Columns,
        record: Option<Value>,
        permitted: &Fields,
        span: Span,
    ) -> Result<(Vec<RecordEntry>, Trace)> {
        let mut fields = vec![];
        let mut trace = Trace::new();
        let names = if let Some(value) = &record {
            trace.extend(value.trace.iter().cloned());
            self.names
                .get(&value.ty)
                .cloned()
                .ok_or_else(|| self.plan_error(&f.file, span, "append a record value"))?
        } else {
            f.events.keys().cloned().collect()
        };
        self.graph.budget.charge(&f.file, 64 * names.len())?;
        // Preserve the original producers of direct event copies for the
        // authorship check, and leave omitted optional fields absent.
        let entries = match record.as_ref().and_then(|v| f.definition(v.id)) {
            Some(Operation::RecordNew { fields }) => Some(
                fields
                    .iter()
                    .map(|e| (e.field, e.value))
                    .collect::<Map<_, _>>(),
            ),
            _ => None,
        };
        for (index, key) in names.iter().enumerate() {
            // A narrowed alias keeps the original slot indices, but only
            // fields visible at the push site were checked for creation.
            let Some(source) = permitted.get(key) else {
                continue;
            };
            let (field, ty, default) = self.row_field(f, columns, key, span)?;
            let value = match (&record, &entries) {
                (_, Some(entries)) => {
                    let Some(&id) = entries.get(&(index as u32)) else {
                        continue;
                    };
                    // The enclosing record already contributed the full trace.
                    Value {
                        id,
                        ty: f.types[id.0 as usize],
                        trace: Trace::new(),
                        allocations: Default::default(),
                    }
                }
                (Some(record), None) => self.member(f, record.clone(), key, span)?,
                (None, None) => self.event_field(f, key, span)?,
            };
            let use_default = default.is_some()
                && matches!(
                    self.plan.types[value.ty.0 as usize],
                    TypeDef::Optional { .. }
                );
            let target = if use_default { self.optional(ty) } else { ty };
            let value = self
                .convert_checked_value(f, value, target, Some(&source.ty))
                .map_err(|error| self.locate(&f.file, span, error))?;
            let value = if use_default && !self.needs_presence(columns, FieldId(field)) {
                self.present_or(f, value, default)?
            } else {
                value
            };
            trace.extend(value.trace);
            fields.push(RecordEntry {
                field,
                value: value.id,
            });
        }
        Ok((fields, trace))
    }

    fn create(
        &mut self,
        f: &mut Frame,
        name: &str,
        span: Span,
        arg: &'a Expression<'a>,
    ) -> Result<()> {
        let slot = self
            .state
            .get(name)
            .filter(|s| s.field.is_none())
            .ok_or_else(|| f.fail("append to a row collection"))?;
        let relation = slot.relation;
        let row_type = self.plan.relations[&relation].row_type;
        let (mut fields, mut trace) = self.creation_fields(f, Columns::Stored(relation), arg)?;
        let rel = &self.plan.relations[&relation];
        let mut field_checks = false;
        for (&id, def) in &rel.fields {
            if !def.ty.optional && !fields.iter().any(|e| e.field == id.0) {
                // Only the runtime can fill in a default without treating it as
                // a handler write (LANG-120). A command declared on a list
                // covers even a column without its own write condition.
                if (def.write_ceiling.is_some()
                    || self.needs_presence(Columns::Stored(relation), id))
                    && def.default.is_some()
                    && rel.owner_column != Some(id)
                {
                    field_checks = true;
                    continue;
                }
                if rel.owner_column == Some(id) {
                    let v = f.push(
                        def.ty.ty,
                        Operation::Context {
                            value: ContextValue::Principal,
                        },
                        [self.influence(f, "issuer", span, None, true)].into(),
                    );
                    trace.extend(v.trace);
                    fields.push(RecordEntry {
                        field: id.0,
                        value: v.id,
                    });
                    continue;
                }
                let constant = def
                    .default
                    .ok_or_else(|| f.fail("provide every required row field"))?;
                let v = f.push(def.ty.ty, Operation::Constant { constant }, Trace::new());
                fields.push(RecordEntry {
                    field: id.0,
                    value: v.id,
                });
            }
        }
        // Creation admits membership and each initialized field atomically.
        // A field-specific writer, attestation or ceiling needs the commit
        // check even when membership alone would be statically public.
        field_checks |= fields.iter().any(|e| {
            let col = &rel.fields[&FieldId(e.field)];
            col.floor.is_some()
                || col.write_ceiling.is_some()
                || col.ty.requires_integrity.is_some()
        });
        let record = f
            .push(row_type, Operation::RecordNew { fields }, trace.clone())
            .id;
        let path = self
            .sites
            .get(&(f.file.clone(), span.start))
            .ok_or_else(|| {
                f.fail(
                    "A function outside a handler cannot add a row. Declare the function in the \
                     handler, or add the row in the handler with the values that the function \
                     returns",
                )
            })?;
        let site = self
            .lock
            .site_id(path)
            .map_err(|_| f.fail("missing allocation site"))?;
        let creation = self.sink(f, span, name, trace, &rel.policies.clone(), None)?;
        creation.membership = true;
        creation.dynamic |= field_checks;
        let ty = self.ty(TypeDef::Reference {
            kind: RefKind::RowRef { row_type },
        });
        f.push(
            ty,
            Operation::RowCreate {
                relation,
                site,
                record,
            },
            Trace::new(),
        );
        Ok(())
    }
}
