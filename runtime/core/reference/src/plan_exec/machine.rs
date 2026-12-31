//! Structured execution, fuel charging, and monotonic run labels.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_oplib::{
    Fuel,
    collections::{MAX_DEPTH, MAX_ELEMENTS, MAX_VALUE_BYTES},
};

use super::{Datum, Environment, FaultObservation, PolicyError, Run, RunFault, Staged, Value};

use super::value::LocalCollection;
mod collections;
mod operations;
mod query;
mod search;
mod state;

const MAX_CALLS: usize = 16;
const MAX_FRAMES: usize = 64;

pub(super) enum Failure {
    Run(RunFault),
    Policy(PolicyError),
}

impl From<RunFault> for Failure {
    fn from(value: RunFault) -> Self {
        Self::Run(value)
    }
}

impl From<PolicyError> for Failure {
    fn from(value: PolicyError) -> Self {
        Self::Policy(value)
    }
}

type Step<T> = Result<T, Failure>;

/// A slot can alias a run-owned mutable collection. Values at the boundary
/// are immutable snapshots, including values staged for delivery.
#[derive(Clone)]
struct Slot {
    datum: Datum,
    mutable: Option<Rc<RefCell<LocalCollection>>>,
    /// The integrity that an instruction needs to use this state input.
    requires: Option<PolicyId>,
}

impl Slot {
    fn immutable(datum: Datum) -> Self {
        Self {
            datum,
            mutable: None,
            requires: None,
        }
    }

    /// Resolves a live alias of a local collection.
    fn of(datum: Datum) -> Self {
        let mutable = datum.alias.as_ref().and_then(std::rc::Weak::upgrade);
        // A live alias owns its data in the cell. Keeping another strong
        // reference here would force a full copy on the next mutation.
        match mutable {
            Some(cell) => Self::alias(datum, cell),
            None => Self::immutable(datum),
        }
    }

    fn alias(datum: Datum, cell: Rc<RefCell<LocalCollection>>) -> Self {
        Self {
            datum: Datum::new(Value::Undefined, datum.label),
            mutable: Some(cell),
            requires: None,
        }
    }
}

enum FrameKind {
    Function,
    Block,
    Loop,
}

type Locals = Rc<RefCell<Vec<Option<Slot>>>>;

struct Frame<'a> {
    function: FunctionId,
    block: &'a Block,
    kind: FrameKind,
    locals: Locals,
    path: Vec<u32>,
    slots: Vec<Slot>,
    next: usize,
    call_operands: Option<TimedLabel>,
}

impl<'a> Frame<'a> {
    fn new(
        function: FunctionId,
        block: &'a Block,
        kind: FrameKind,
        locals: Locals,
        path: Vec<u32>,
        arguments: Vec<Slot>,
    ) -> Step<Self> {
        if arguments.len() != block.parameters.len() {
            return Err(RunFault::InvalidPlan.into());
        }
        Ok(Self {
            function,
            block,
            kind,
            locals,
            path,
            slots: arguments,
            next: 0,
            call_operands: None,
        })
    }

    fn slot(&self, value: ValueId) -> Step<Slot> {
        self.slots
            .get(value.0 as usize)
            .cloned()
            .ok_or(RunFault::InvalidPlan.into())
    }
}

struct Machine<'p, 'e, 'k> {
    plan: &'p ExecutablePlan,
    environment: &'e Environment<'e>,
    labels: &'k mut LabelDictionary,
    fuel: Fuel,
    fuel_label: Option<TimedLabel>,
    branch: Option<TimedLabel>,
    operands: Option<TimedLabel>,
    changes: Vec<Staged>,
    rows: BTreeMap<super::RowKey, Option<super::Row>>,
    represented_rows: BTreeMap<super::RowKey, String>,

    /// Fields of new rows that name who may write them and hold the default
    /// that the plan declares, because the handler gave no value.
    defaults: std::collections::BTreeSet<(super::RowKey, FieldId)>,

    ordinals: BTreeMap<SiteId, u64>,
    occurrence_ordinal: u64,
    handler: Option<HandlerId>,
    allocated: usize,
    collections: Vec<Rc<RefCell<LocalCollection>>>,
    /// The next function only hands the fields of its record to a caller.
    hands_over: bool,
    #[cfg(test)]
    ignore_branch: bool,
}

pub(super) enum Entry {
    Function(FunctionId),
    Query(QueryId),
    Handler(HandlerId),
}
impl From<FunctionId> for Entry {
    fn from(id: FunctionId) -> Self {
        Self::Function(id)
    }
}

pub(super) fn execute(
    plan: &ExecutablePlan,
    function: impl Into<Entry>,
    mut arguments: Vec<Datum>,
    environment: &Environment<'_>,
    labels: &mut LabelDictionary,
    budget: u64,
    #[cfg_attr(not(test), allow(unused_variables))] ignore_branch: bool,
) -> Result<Run, PolicyError> {
    let entry = function.into();
    let mut machine = Machine {
        handler: match entry {
            Entry::Handler(id) => Some(id),
            _ => None,
        },
        plan,
        environment,
        labels,
        fuel: Fuel::new(budget),
        fuel_label: None,
        branch: None,
        operands: None,
        changes: Vec::new(),
        rows: BTreeMap::new(),
        represented_rows: BTreeMap::new(),
        defaults: Default::default(),
        ordinals: BTreeMap::new(),
        occurrence_ordinal: 0,
        allocated: 0,
        collections: Vec::new(),
        hands_over: false,
        #[cfg(test)]
        ignore_branch,
    };
    let result = match entry {
        Entry::Handler(id) => match plan.handlers.get(&id) {
            Some(handler) => machine
                .check_event(id, handler, arguments.first_mut())
                .and_then(|()| {
                    let mut slots: Vec<_> = arguments.into_iter().map(Slot::immutable).collect();
                    machine.mark_state(handler, slots.get_mut(1..).unwrap_or_default())?;
                    machine.evaluate(handler.function, slots, 0)
                }),
            None => Err(RunFault::InvalidPlan.into()),
        },
        Entry::Function(id) => {
            machine.evaluate(id, arguments.into_iter().map(Slot::immutable).collect(), 0)
        }
        Entry::Query(id) => machine
            .query_rows(id, arguments, 0)
            .and_then(|(rows, label)| machine.query_array(rows, label)),
    }
    .and_then(|result| {
        let result = machine.freeze(result, 0)?;
        machine.commit()?;
        machine.with_branch(result)
    });
    let result = match result {
        Ok(value) => Ok(value),
        Err(Failure::Policy(error)) => return Err(error),
        Err(Failure::Run(fault)) => {
            machine.changes.clear();
            let label = machine.operation_label()?;
            machine.observe(&label)?;
            Err(FaultObservation { fault, label })
        }
    };
    Ok(Run {
        result,
        changes: machine.changes,
        fuel_used: budget - machine.fuel.remaining(),
        fuel_label: machine
            .fuel_label
            .unwrap_or_else(|| machine.labels.public()),
    })
}

impl<'p> Machine<'p, '_, '_> {
    fn joined(
        &mut self,
        left: Option<&TimedLabel>,
        right: &TimedLabel,
    ) -> Result<TimedLabel, PolicyError> {
        // The join of a single input with itself takes away the claims about that
        // input alone.
        self.labels.join_ids(left.unwrap_or(right), right)
    }

    fn observe(&mut self, label: &TimedLabel) -> Result<(), PolicyError> {
        let previous = self.fuel_label.clone();
        self.fuel_label = Some(self.joined(previous.as_ref(), label)?);
        Ok(())
    }

    fn operand(&mut self, label: &TimedLabel) -> Step<()> {
        self.observe(label)?;
        let previous = self.operands.clone();
        self.operands = Some(self.joined(previous.as_ref(), label)?);
        Ok(())
    }

    /// The label of a value that the operation computes. A join drops the
    /// claims about a single value, such as who wrote it (LABEL-108).
    fn operation_label(&mut self) -> Result<TimedLabel, PolicyError> {
        let (a, b) = match (&self.branch, &self.operands) {
            (Some(a), Some(b)) => (a, b),
            (Some(label), None) | (None, Some(label)) => (label, label),
            (None, None) => return Ok(self.labels.public()),
        };
        self.labels.join_ids(a, b)
    }

    /// The label of a value that the operation passes on unchanged. It keeps its
    /// integrity. What led to it adds only confidentiality (§8.9.2).
    fn passed(&mut self, value: &TimedLabel) -> Result<TimedLabel, PolicyError> {
        let observation = self.operation_label()?;
        self.labels.observe(value, &observation)
    }

    fn branch_on(&mut self) -> Step<()> {
        #[cfg(test)]
        if self.ignore_branch {
            return Ok(());
        }
        if let Some(label) = &self.operands {
            self.branch = Some(match &self.branch {
                Some(branch) => self.labels.join_ids(branch, label)?,
                None => label.clone(),
            });
        }
        Ok(())
    }

    fn with_branch(&mut self, mut value: Datum) -> Step<Datum> {
        if let Some(branch) = &self.branch {
            value.label = self.labels.observe(&value.label, branch)?;
        }
        Ok(value)
    }

    fn datum(&mut self, slot: &Slot) -> Step<Datum> {
        let mut datum = slot.datum.clone();
        if let Some(cell) = &slot.mutable {
            let current = &cell.borrow().datum;
            datum.replace_data(current);
            datum.alias = Some(Rc::downgrade(cell));
            // The handle adds only confidentiality to what it leads to.
            datum.label = self.labels.observe(&current.label, &datum.label)?;
        }
        self.operand(&datum.label)?;
        Ok(datum)
    }

    /// Reads the value of a slot for an instruction that uses it. A slot that is
    /// only handed on goes through `datum`.
    fn used(&mut self, slot: &Slot) -> Step<Datum> {
        let value = self.datum(slot)?;
        if slot.requires.is_some() {
            self.check_use(slot.requires, &value)?;
        }
        Ok(value)
    }

    fn arg(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<Datum> {
        self.used(&frame.slot(id)?)
    }

    fn args(&mut self, frame: &Frame<'_>, ids: &[ValueId]) -> Step<Vec<Datum>> {
        ids.iter().map(|id| self.arg(frame, *id)).collect()
    }

    /// The operand `id` as a new part of a container.
    fn part(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<Datum> {
        let value = self.arg(frame, id)?;
        self.held(value)
    }

    /// Keep the evidence for the depth check without keeping a second owner of
    /// the array. A second owner would make the next append copy every entry.
    /// Reading the array itself goes through the alias.
    fn held(&mut self, mut value: Datum) -> Step<Datum> {
        if let Some(cell) = value.alias.as_ref().and_then(std::rc::Weak::upgrade)
            && matches!(*value.value, Value::Array(_))
        {
            // Budget for one array with one element, even when it can share.
            // How often the deepest element changes must not decide the cost.
            self.allocate(192)?;
            let local = cell.borrow();
            value.value = local
                .depth
                .get_or_init(|| {
                    thread_local!(static EMPTY: Rc<Value> = Rc::new(Value::Array(Vec::new())));
                    match &local.deepest {
                        Some(child) => Rc::new(Value::Array(vec![child.clone()])),
                        None => EMPTY.with(Rc::clone),
                    }
                })
                .clone();
        }
        Ok(value)
    }

    fn parts(&mut self, frame: &Frame<'_>, ids: &[ValueId]) -> Step<Vec<Datum>> {
        ids.iter().map(|id| self.part(frame, *id)).collect()
    }

    /// Reads values that the operation only puts into a new container. The label
    /// of each stays on it. It does not say how many there are, or where they
    /// are (LABEL-117).
    fn members<T>(&mut self, read: impl FnOnce(&mut Self) -> Step<T>) -> Step<T> {
        let shape = self.operands.clone();
        let members = read(self)?;
        self.operands = shape;
        Ok(members)
    }

    /// Reads values that the operation adds to a container. The container keeps
    /// only the evidence that they have too.
    fn added<T>(&mut self, read: impl FnOnce(&mut Self) -> Step<T>) -> Step<T> {
        let shape = self.operands.clone();
        let members = read(self)?;
        if let (Some(shape), Some(all)) = (shape, &mut self.operands) {
            *all = self.labels.shared_integrity(&shape, all)?;
        }
        Ok(members)
    }

    fn frozen_arg(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<Datum> {
        let value = self.arg(frame, id)?;
        self.freeze(value, 0)
    }

    fn frozen_args(&mut self, frame: &Frame<'_>, ids: &[ValueId]) -> Step<Vec<Datum>> {
        ids.iter().map(|id| self.frozen_arg(frame, *id)).collect()
    }

    fn branch_arguments(&mut self, frame: &Frame<'_>, ids: &[ValueId]) -> Step<Vec<Slot>> {
        ids.iter()
            .map(|id| {
                let mut slot = frame.slot(*id)?;
                let datum = self.datum(&slot)?;
                slot.datum.label = self.with_branch(datum)?.label;
                Ok(slot)
            })
            .collect()
    }

    fn charge(&mut self, units: u64) -> Step<()> {
        self.fuel.charge(units).map_err(super::numeric::fault)?;
        Ok(())
    }

    fn allocate(&mut self, bytes: usize) -> Step<()> {
        self.allocated = self
            .allocated
            .checked_add(bytes)
            .ok_or(RunFault::ResourceLimit)?;
        if self.allocated > MAX_VALUE_BYTES {
            return Err(RunFault::ResourceLimit.into());
        }
        Ok(())
    }

    /// Bounds value walks and charges for a deep observation before inspecting children.
    fn inspect(&mut self, value: &Datum, deep: bool) -> Step<()> {
        let mut stack = vec![(value, 0)];
        while let Some((value, depth)) = stack.pop() {
            self.operand(&value.label)?;
            if !deep {
                continue;
            }
            self.branch_on()?;
            let bytes = match &*value.value {
                Value::Text(text) | Value::Principal(text) => text.index_key().len(),
                Value::Bytes(bytes) | Value::Opaque(bytes) => bytes.0.len(),
                Value::Vector { components, .. } => components.len().saturating_mul(4),
                _ => 0,
            };
            self.charge(1 + bytes as u64)?;
            if depth > MAX_DEPTH || stack.len() > MAX_ELEMENTS * MAX_DEPTH {
                return Err(RunFault::ResourceLimit.into());
            }
            stack.extend(value.children().map(|child| (child, depth + 1)));
        }
        Ok(())
    }

    /// Refuses to put `child` into another value. What is nested in it decided
    /// its depth. Inspect the parts held when the height was recorded. The live
    /// array may since have lost the element that decided that height.
    fn too_deep(&mut self, child: &Datum) -> Step<()> {
        if let Some(seen) = self.fuel_label.clone() {
            self.operand(&seen)?;
        }
        self.inspect(child, true)?;
        Err(RunFault::ResourceLimit.into())
    }

    fn allocate_value(&mut self, value: &Value) -> Step<()> {
        if matches!(value, Value::Text(text) if !text.fits_value_limit()) {
            self.branch_on()?;
            return Err(RunFault::ResourceLimit.into());
        }
        if let Some(child) = value.children().find(|child| !child.fits_child()) {
            return self.too_deep(child);
        }
        self.allocate(value.allocation_bytes())
    }

    fn result(&mut self, value: Value, mutable: bool) -> Step<Slot> {
        self.allocate_value(&value)?;
        let label = self.operation_label()?;
        self.new_slot(Datum::new(value, label), mutable)
    }

    fn new_slot(&mut self, datum: Datum, mutable: bool) -> Step<Slot> {
        if !mutable {
            return Ok(Slot::immutable(datum));
        }
        self.allocate(256)?;
        let collection = Rc::new(RefCell::new(LocalCollection::new(datum.clone())));
        self.collections.push(collection.clone());
        Ok(Slot::alias(datum, collection))
    }

    /// Gives back a component of an operand, such as a field or an element.
    fn select(&mut self, value: &Datum) -> Step<Option<Slot>> {
        let mut slot = Slot::of(value.clone());
        // What the value's own label says did not lead to the choice.
        let observation = self.operation_label()?;
        let label = self.datum(&slot)?.label;
        slot.datum.label = self.labels.observe(&label, &observation)?;
        Ok(Some(slot))
    }

    /// Resolves aliases before data leaves the run. The depth limit also bounds
    /// cycles through local collections.
    fn freeze(&mut self, mut value: Datum, depth: usize) -> Step<Datum> {
        if !value.has_aliases() {
            return Ok(value);
        }
        value = self.datum(&Slot::of(value))?;
        self.branch_on()?;
        self.charge(1)?;
        if depth >= MAX_DEPTH {
            return Err(RunFault::ResourceLimit.into());
        }
        self.map_children(value, |vm, child| vm.freeze(child, depth + 1))
    }

    fn map_children(
        &mut self,
        value: Datum,
        mut visit: impl FnMut(&mut Self, Datum) -> Step<Datum>,
    ) -> Step<Datum> {
        self.charge(value.children().count() as u64)?;
        let mut child = |value: &Datum| visit(self, value.clone());
        let data = match &*value.value {
            Value::Record(fields) => Value::Record(
                fields
                    .iter()
                    .map(|(field, value)| Ok((*field, child(value)?)))
                    .collect::<Step<_>>()?,
            ),
            Value::Object(fields) => Value::Object(
                fields
                    .iter()
                    .map(|(field, value)| Ok((field.clone(), child(value)?)))
                    .collect::<Step<_>>()?,
            ),
            Value::Array(values) => Value::Array(values.iter().map(child).collect::<Step<_>>()?),
            Value::Set(values) => Value::Set(values.iter().map(child).collect::<Step<_>>()?),
            Value::Map(entries) => Value::Map(
                entries
                    .iter()
                    .map(|(key, value)| Ok((child(key)?, child(value)?)))
                    .collect::<Step<_>>()?,
            ),
            Value::Some(value) => Value::Some(child(value)?),
            Value::Union { tag, payload } => Value::Union {
                tag: *tag,
                payload: child(payload)?,
            },
            Value::Reference(super::Reference::Pattern { use_id, bindings }) => {
                Value::Reference(super::Reference::Pattern {
                    use_id: *use_id,
                    bindings: bindings
                        .iter()
                        .map(|(input, value)| Ok((*input, child(value)?)))
                        .collect::<Step<_>>()?,
                })
            }
            _ => return Err(RunFault::InvalidValue.into()),
        };
        self.allocate_value(&data)?;
        let mut snapshot = Datum::new(data, value.label);
        snapshot.query_cursor = value.query_cursor;
        Ok(snapshot)
    }

    fn control_bool(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<bool> {
        let value = self.arg(frame, id)?;
        self.branch_on()?;
        match &*value.value {
            Value::Bool(value) => Ok(*value),
            _ => Err(RunFault::InvalidValue.into()),
        }
    }

    fn function_frame(&mut self, id: FunctionId, args: Vec<Slot>) -> Step<Frame<'p>> {
        let function = self
            .plan
            .functions
            .get(id.0 as usize)
            .ok_or(RunFault::InvalidPlan)?;
        self.allocate(function.locals.len().saturating_mul(32))?;
        self.charge(1)?;
        Frame::new(
            id,
            &function.body,
            FrameKind::Function,
            Rc::new(RefCell::new(vec![None; function.locals.len()])),
            Vec::new(),
            args,
        )
    }

    /// Uses explicit frames for calls, nested blocks, and loop back edges.
    fn evaluate(
        &mut self,
        function: FunctionId,
        args: Vec<Slot>,
        outer_calls: usize,
    ) -> Step<Datum> {
        if outer_calls >= MAX_CALLS {
            return Err(RunFault::CallDepth.into());
        }
        let hands_over = std::mem::take(&mut self.hands_over);
        let allocated = self.allocated;
        let mut frames = vec![self.function_frame(function, args)?];
        let mut calls = outer_calls + 1;
        self.charge(1)?;
        loop {
            self.operands = None;
            let is_root = frames.len() == 1;
            let frame = frames.last_mut().ok_or(RunFault::InvalidPlan)?;
            self.charge(1)?;
            if let Some(instruction) = frame.block.instructions.get(frame.next) {
                frame.next += 1;
                let mut path = frame.path.clone();
                path.push((frame.next - 1) as u32);
                let operation = &instruction.operation;
                if let Operation::RecordNew { fields } = operation
                    && hands_over
                    && is_root
                    && frame.next == frame.block.instructions.len()
                {
                    // The copies replace the values this function allocated.
                    self.allocated = allocated;
                    let mut values = BTreeMap::new();
                    for entry in fields {
                        let value = self.arg(frame, entry.value)?;
                        values.insert(entry.field, self.freeze(value, 0)?);
                    }
                    return Ok(Datum::new(Value::Record(values), self.operation_label()?));
                }
                let nested = match operation {
                    Operation::Block { arm } => Some(self.arm(frame, arm, path, 0)?),
                    Operation::If { condition, yes, no } => {
                        let condition = self.control_bool(frame, *condition)?;
                        Some(self.arm(
                            frame,
                            if condition { yes } else { no },
                            path,
                            u32::from(!condition),
                        )?)
                    }
                    Operation::Switch {
                        value,
                        arms,
                        default,
                    } => {
                        let value = self.arg(frame, *value)?;
                        self.branch_on()?;
                        let tag = match &*value.value {
                            Value::Enum(tag) | Value::Union { tag, .. } => *tag,
                            _ => return Err(RunFault::InvalidValue.into()),
                        };
                        let (index, arm) = arms
                            .iter()
                            .enumerate()
                            .find(|(_, (case, _))| **case == tag)
                            .map(|(index, (_, arm))| (index, arm))
                            .or_else(|| default.as_deref().map(|arm| (arms.len(), arm)))
                            .ok_or(RunFault::InvalidPlan)?;
                        Some(self.arm(frame, arm, path, index as u32)?)
                    }
                    Operation::Loop { initial, body } => {
                        let args = self.branch_arguments(frame, initial)?;
                        self.charge(1)?;
                        path.push(0);
                        Some(Frame::new(
                            frame.function,
                            body,
                            FrameKind::Loop,
                            frame.locals.clone(),
                            path,
                            args,
                        )?)
                    }
                    Operation::Call {
                        function,
                        arguments,
                    } => {
                        if calls >= MAX_CALLS {
                            return Err(RunFault::CallDepth.into());
                        }
                        let args = self.branch_arguments(frame, arguments)?;
                        calls += 1;
                        let mut callee = self.function_frame(*function, args)?;
                        callee.call_operands = self.operands.clone();
                        Some(callee)
                    }
                    _ => None,
                };
                if let Some(nested) = nested {
                    if frames.len() >= MAX_FRAMES {
                        return Err(RunFault::ResourceLimit.into());
                    }
                    self.charge(1)?;
                    frames.push(nested);
                    continue;
                }
                if let Operation::ReasonOf { input } = operation {
                    let root = frames
                        .iter()
                        .rfind(|frame| matches!(frame.kind, FrameKind::Function))
                        .ok_or(RunFault::InvalidPlan)?;
                    let result = self.reason_of(root, *input)?;
                    self.complete(
                        frames.last_mut().ok_or(RunFault::InvalidPlan)?,
                        Some(result),
                    )?;
                    continue;
                }
                let result = self.operation(frame, instruction, calls)?;
                self.complete(frame, result)?;
                continue;
            }

            let (mut value, target, continuing) = match &frame.block.exit {
                Exit::Yield { value } => (self.exit_value(frame, *value)?, frames.len() - 1, false),
                Exit::Return { value } => {
                    let value = self.exit_value(frame, *value)?;
                    let index = frames
                        .iter()
                        .rposition(|frame| matches!(frame.kind, FrameKind::Function))
                        .ok_or(RunFault::InvalidPlan)?;
                    (value, index, false)
                }
                Exit::InvalidValue => return Err(RunFault::InvalidValue.into()),
                Exit::Fault { reason } => {
                    let reason = self.arg(frame, *reason)?;
                    self.branch_on()?;
                    return match &*reason.value {
                        Value::Text(reason) => {
                            Err(RunFault::FailedAssertion(reason.clone()).into())
                        }
                        _ => Err(RunFault::InvalidValue.into()),
                    };
                }
                Exit::Branch { target } => self.jump(&mut frames, target)?.unpack(),
                Exit::BranchIf { condition, yes, no } => {
                    let condition = self.control_bool(frame, *condition)?;
                    self.jump(&mut frames, if condition { yes } else { no })?
                        .unpack()
                }
            };
            if continuing {
                continue;
            }
            if matches!(frames[target].kind, FrameKind::Function) {
                calls -= 1;
                if let Some(slot) = &mut value {
                    self.used(slot)?;
                    slot.requires = None;
                }
            }
            if let Some(label) = &frames[target].call_operands {
                self.operand(label)?;
                if let Some(slot) = &mut value {
                    slot.datum.label = self.passed(&slot.datum.label)?;
                }
            }
            frames.truncate(target);
            if let Some(caller) = frames.last_mut() {
                self.complete(caller, value)?;
            } else {
                let value = match value {
                    Some(slot) => self.datum(&slot)?,
                    None => Datum::new(Value::Undefined, self.operation_label()?),
                };
                return self.with_branch(value);
            }
        }
    }

    fn arm(
        &mut self,
        frame: &Frame<'p>,
        arm: &'p Arm,
        mut path: Vec<u32>,
        index: u32,
    ) -> Step<Frame<'p>> {
        path.push(index);
        Frame::new(
            frame.function,
            &arm.body,
            FrameKind::Block,
            frame.locals.clone(),
            path,
            self.branch_arguments(frame, &arm.arguments)?,
        )
    }

    fn exit_value(&mut self, frame: &Frame<'p>, value: Option<ValueId>) -> Step<Option<Slot>> {
        value
            .map(|id| {
                let mut slot = frame.slot(id)?;
                let datum = self.datum(&slot)?;
                slot.datum.label = self.with_branch(datum)?.label;
                Ok(slot)
            })
            .transpose()
    }

    /// Adds the result to the frame's slots.
    fn complete(&mut self, frame: &mut Frame<'_>, output: Option<Slot>) -> Step<()> {
        let instruction = &frame.block.instructions[frame.next - 1];
        if instruction.result.is_some() {
            let slot = match output {
                Some(slot) => slot,
                None => self.result(Value::Undefined, false)?,
            };
            frame.slots.push(slot);
        }
        Ok(())
    }

    fn jump(&mut self, frames: &mut Vec<Frame<'p>>, branch: &Branch) -> Step<Jump> {
        let last = frames.len() - 1;
        let index = last
            .checked_sub(branch.depth as usize)
            .ok_or(RunFault::InvalidPlan)?;
        if frames[index + 1..]
            .iter()
            .any(|frame| matches!(frame.kind, FrameKind::Function))
        {
            return Err(RunFault::InvalidPlan.into());
        }
        let arguments = self.branch_arguments(&frames[last], &branch.arguments)?;
        match branch.kind {
            BranchKind::Continue if matches!(frames[index].kind, FrameKind::Loop) => {
                self.charge(2)?;
                if arguments.len() != frames[index].block.parameters.len() {
                    return Err(RunFault::InvalidPlan.into());
                }
                frames.truncate(index + 1);
                let frame = &mut frames[index];
                frame.next = 0;
                frame.slots = arguments;
                Ok(Jump::Continue)
            }
            BranchKind::Leave if arguments.len() <= 1 => {
                Ok(Jump::Leave(index, arguments.into_iter().next()))
            }
            _ => Err(RunFault::InvalidPlan.into()),
        }
    }
}

enum Jump {
    Continue,
    Leave(usize, Option<Slot>),
}

impl Jump {
    fn unpack(self) -> (Option<Slot>, usize, bool) {
        match self {
            Self::Continue => (None, 0, true),
            Self::Leave(index, value) => (value, index, false),
        }
    }
}
