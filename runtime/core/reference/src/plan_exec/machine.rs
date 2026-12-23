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
}

impl Slot {
    fn immutable(datum: Datum) -> Self {
        Self {
            datum,
            mutable: None,
        }
    }

    fn selected(datum: Datum) -> Self {
        let mutable = datum.alias.as_ref().and_then(std::rc::Weak::upgrade);
        // A live alias owns its data in the cell. Keeping another strong
        // reference here would force a full copy on the next mutation.
        match mutable {
            Some(cell) => Self::alias(datum, cell),
            None => Self::immutable(datum),
        }
    }

    fn alias(datum: Datum, cell: Rc<RefCell<LocalCollection>>) -> Self {
        let mut handle = Datum::new(Value::Undefined, datum.label);
        handle.selected = datum.selected;
        Self {
            datum: handle,
            mutable: Some(cell),
        }
    }
}

enum FrameKind {
    Function,
    Block,
    Loop,
}

type Locals = Rc<RefCell<Vec<Option<Slot>>>>;
type FreezeMemo = BTreeMap<(*const Value, bool), (Rc<Value>, u64)>;

struct Frame<'a> {
    function: FunctionId,
    block: &'a Block,
    kind: FrameKind,
    locals: Locals,
    path: Vec<u32>,
    slots: Vec<Slot>,
    next: usize,
    control_dependent: bool,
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
            control_dependent: false,
            call_operands: None,
        })
    }

    fn unconditional(&self) -> bool {
        self.path.is_empty() && !self.control_dependent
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
    provenance: FieldProvenance,
    represented_rows: BTreeMap<super::RowKey, String>,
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
        provenance: FieldProvenance::default(),
        represented_rows: BTreeMap::new(),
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
                .and_then(|()| machine.check_state(handler, arguments.get(1..).unwrap_or_default()))
                .and_then(|()| {
                    machine.evaluate(
                        handler.function,
                        arguments.into_iter().map(Slot::immutable).collect(),
                        0,
                        false,
                    )
                }),
            None => Err(RunFault::InvalidPlan.into()),
        },
        Entry::Function(id) => machine.evaluate(
            id,
            arguments.into_iter().map(Slot::immutable).collect(),
            0,
            false,
        ),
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
        Ok(match left {
            Some(left) => self.labels.join_ids(left, right)?,
            None => {
                self.labels.resolve(right)?;
                right.clone()
            }
        })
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

    fn operation_label(&mut self) -> Result<TimedLabel, PolicyError> {
        match (&self.branch, &self.operands) {
            (Some(a), Some(b)) => self.labels.join_ids(a, b),
            (Some(label), None) | (None, Some(label)) => Ok(label.clone()),
            (None, None) => Ok(self.labels.public()),
        }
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
        let branch = self.branch.clone();
        value.label = self.joined(branch.as_ref(), &value.label)?;
        Ok(value)
    }

    fn datum(&mut self, slot: &Slot) -> Step<Datum> {
        let mut datum = slot.datum.clone();
        if let Some(cell) = &slot.mutable {
            let current = &cell.borrow().datum;
            datum.replace_data(current);
            datum.alias = Some(Rc::downgrade(cell));
            datum.label = self.labels.join_ids(&datum.label, &current.label)?;
            if datum.selected {
                datum = self.without_authorship(datum)?;
            }
        }
        self.operand(&datum.label)?;
        Ok(datum)
    }

    fn arg(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<Datum> {
        self.datum(&frame.slot(id)?)
    }

    fn args(&mut self, frame: &Frame<'_>, ids: &[ValueId]) -> Step<Vec<Datum>> {
        ids.iter().map(|id| self.arg(frame, *id)).collect()
    }

    fn frozen_arg(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<Datum> {
        let value = self.arg(frame, id)?;
        let value = if frame.unconditional() {
            value
        } else {
            self.without_authorship(value)?
        };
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
        let mut stack = vec![(value, 0, false)];
        while let Some((value, depth, inherited)) = stack.pop() {
            if inherited {
                let label = self.labels.without_authorship(&value.label)?;
                self.operand(&label)?;
            } else {
                self.operand(&value.label)?;
            }
            let selected = inherited || value.selected;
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
            stack.extend(value.children().map(|child| (child, depth + 1, selected)));
        }
        Ok(())
    }

    fn allocate_value(&mut self, value: &Value) -> Step<()> {
        if value.exceeds_depth() {
            self.branch_on()?;
            return Err(RunFault::ResourceLimit.into());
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

    /// A direct projection retains the field's evidence only on an unselected path.
    fn select_field(&mut self, parent: &Datum, value: &Datum) -> Step<Option<Slot>> {
        let mut slot = Slot::selected(self.child(parent, value)?);
        let field = self.datum(&slot)?;
        let observation = self.operation_label()?;
        slot.datum.label = self.labels.observe(&field.label, &observation)?;
        Ok(Some(slot))
    }

    /// A lookup selects the entire value, including fields projected later.
    fn select(&mut self, parent: &Datum, value: &Datum) -> Step<Option<Slot>> {
        let mut slot = Slot::selected(self.child(parent, value)?);
        self.datum(&slot)?;
        slot.datum.label = self.operation_label()?;
        slot.datum = self.without_authorship(slot.datum)?;
        Ok(Some(slot))
    }

    /// Resolves aliases and deferred selections together before data leaves
    /// the run. The depth limit also bounds cycles through local collections.
    fn freeze(&mut self, value: Datum, depth: usize) -> Step<Datum> {
        self.freeze_inner(value, depth, &mut BTreeMap::new())
    }

    fn freeze_inner(
        &mut self,
        mut value: Datum,
        depth: usize,
        memo: &mut FreezeMemo,
    ) -> Step<Datum> {
        let key = if value.has_aliases() {
            value = self.datum(&Slot::selected(value))?;
            self.branch_on()?;
            self.charge(1)?;
            None
        } else if value.pending_selection {
            Some((Rc::as_ptr(&value.value), value.selected))
        } else {
            return Ok(value);
        };
        if depth >= MAX_DEPTH {
            return Err(RunFault::ResourceLimit.into());
        }
        // Immutable children keep their shape. Each occurrence retains its
        // own label and query cursor, even when the payload is shared.
        if let Some(key) = key
            && let Some((snapshot, fuel)) = memo.get(&key)
        {
            self.charge(*fuel)?;
            value.value = snapshot.clone();
            value.pending_selection = false;
            return Ok(value);
        }
        // Each occurrence pays for the entire subtree, including nested memo hits.
        let before = self.fuel.remaining();
        let selected = value.selected;
        let snapshot = self.map_children(value, |vm, child| {
            let child = vm.inherit_selection(selected, child)?;
            vm.freeze_inner(child, depth + 1, memo)
        })?;
        if let Some(key) = key {
            let fuel = before.saturating_sub(self.fuel.remaining());
            memo.insert(key, (snapshot.value.clone(), fuel));
        }
        Ok(snapshot)
    }

    /// Selection belongs to this path. Other aliases still see the same data.
    fn without_authorship(&mut self, mut value: Datum) -> Step<Datum> {
        self.strip_authorship(&mut value)?;
        Ok(value)
    }

    fn strip_authorship(&mut self, value: &mut Datum) -> Step<()> {
        value.label = self.labels.without_authorship(&value.label)?;
        value.mark_selected();
        Ok(())
    }

    /// Carries the parent's selection across one edge of a shared value.
    fn child(&mut self, parent: &Datum, child: &Datum) -> Step<Datum> {
        self.inherit_selection(parent.selected, child.clone())
    }

    fn inherit_selection(&mut self, selected: bool, value: Datum) -> Step<Datum> {
        if selected {
            self.without_authorship(value)
        } else {
            Ok(value)
        }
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
        snapshot.selected = value.selected;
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
        caller_control_dependent: bool,
    ) -> Step<Datum> {
        if outer_calls >= MAX_CALLS {
            return Err(RunFault::CallDepth.into());
        }
        let hands_over = std::mem::take(&mut self.hands_over);
        let allocated = self.allocated;
        let mut root = self.function_frame(function, args)?;
        root.control_dependent = caller_control_dependent;
        let mut frames = vec![root];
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
                        callee.control_dependent = !frame.unconditional();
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
                    let mut value = self.exit_value(frame, *value)?;
                    if !frame.unconditional()
                        && let Some(slot) = &mut value
                    {
                        slot.datum = self.without_authorship(slot.datum.clone())?;
                    }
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
            }
            if let Some(label) = &frames[target].call_operands {
                self.operand(label)?;
                if let Some(slot) = &mut value {
                    slot.datum.label = self.operation_label()?;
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
            arm.arguments
                .iter()
                .map(|&id| {
                    let mut slot = frame.slot(id)?;
                    let datum = self.datum(&slot)?;
                    slot.datum.label = if slot.mutable.is_none()
                        && matches!(&*datum.value, Value::Text(_))
                        && let Some(branch) = &self.branch
                    {
                        self.labels.observe(&datum.label, branch)?
                    } else {
                        self.with_branch(datum)?.label
                    };
                    Ok(slot)
                })
                .collect::<Step<Vec<_>>>()?,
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

    /// Strip selection-dependent evidence before any consumer can use the
    /// result. A mutable slot holds a handle until its contents are read.
    fn complete(&mut self, frame: &mut Frame<'_>, output: Option<Slot>) -> Step<()> {
        let instruction = &frame.block.instructions[frame.next - 1];
        if instruction.operation.merges_values() && frame.unconditional() {
            frame.control_dependent = instruction.operation.may_exit_function();
        }
        if instruction.result.is_some() {
            let mut slot = match output {
                Some(slot) => slot,
                None => self.result(Value::Undefined, false)?,
            };
            if instruction.operation.merges_values()
                || (!frame.unconditional() && slot.mutable.is_none())
            {
                slot.datum = self.without_authorship(slot.datum)?;
            }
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
