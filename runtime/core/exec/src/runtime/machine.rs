//! Structured execution, fuel charging, and monotonic run labels.

use crate::try_map;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_oplib::{
    Fuel,
    collections::{MAX_DEPTH, MAX_ELEMENTS, MAX_VALUE_BYTES},
};

use super::{Datum, FaultObservation, Limit, PolicyError, Run, RunFault, Value};

use super::value::{LocalCollection, ScanRows};
mod collaborative;
mod collections;
mod isolation;
mod operations;
mod seek;
use crate::eval::{EvalCounters, Evaluator};
#[cfg(not(target_arch = "wasm32"))]
mod projection;
mod state;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use projection::Projection;

const MAX_CALLS: usize = 16;
const MAX_FRAMES: usize = 64;

// A step propagates faults through many instruction arms. Keep the
// payload out of the success path and allocate only on the first failure.
struct Failure(Box<FailureKind>);

enum FailureKind {
    Run(RunFault),
    /// A resource fault that names its bound.
    Bound(Limit, u64),
    /// An operand that is a failed value.
    Unavailable,
    Policy,
}

impl From<RunFault> for Failure {
    fn from(value: RunFault) -> Self {
        Self(Box::new(FailureKind::Run(value)))
    }
}

impl From<super::numeric::NumericFault> for Failure {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn from(value: super::numeric::NumericFault) -> Self {
        value.run_fault().into()
    }
}

impl From<PolicyError> for Failure {
    fn from(_: PolicyError) -> Self {
        Self(Box::new(FailureKind::Policy))
    }
}

impl Failure {
    /// The reason that a view gives where this failure ends an expression.
    fn reason(&self) -> Option<UnavailableReason> {
        match &*self.0 {
            FailureKind::Unavailable => Some(UnavailableReason::Error),
            FailureKind::Run(fault) if fault.is_computation() => Some(UnavailableReason::Error),
            _ => None,
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn policy_unavailable() -> Self {
        RunFault::PolicyUnavailable.into()
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn read_refused() -> Self {
        RunFault::ReadRefused.into()
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn unavailable() -> Self {
        Self(Box::new(FailureKind::Unavailable))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn write_refused(site: &InstructionSite) -> Self {
        RunFault::WriteRefused(site.clone()).into()
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn invalid_value() -> Self {
        RunFault::InvalidValue.into()
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn invalid_plan() -> Self {
        RunFault::InvalidPlan.into()
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn limit() -> Self {
        RunFault::ResourceLimit.into()
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn elements() -> Self {
        Self(Box::new(FailureKind::Bound(
            Limit::Elements,
            MAX_ELEMENTS as u64,
        )))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn value_depth() -> Self {
        Self(Box::new(FailureKind::Bound(
            Limit::ValueDepth,
            MAX_DEPTH as u64,
        )))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn value_bytes() -> Self {
        Self(Box::new(FailureKind::Bound(
            Limit::ValueBytes,
            MAX_VALUE_BYTES as u64,
        )))
    }
}

type Step<T> = Result<T, Failure>;

/// A slot can alias a run-owned mutable collection. Values at the boundary
/// are immutable snapshots, including values staged for delivery.
#[derive(Clone)]
struct Slot {
    datum: Datum,
    mutable: Option<Rc<RefCell<LocalCollection>>>,
    scan_item: bool,
}

impl Slot {
    fn immutable(datum: Datum) -> Self {
        Self {
            datum,
            mutable: None,
            scan_item: false,
        }
    }

    /// Keeps a snapshot of membership and order across loop iterations.
    fn scan(rows: ScanRows, label: TimedLabel) -> Self {
        let datum = Datum::new(Value::Undefined, label);
        let local = LocalCollection {
            datum: datum.clone(),
            index: None,
            capacity: 0,
            rows: Some(rows),
        };
        Self::alias(datum, Rc::new(RefCell::new(local)))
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
            scan_item: false,
        }
    }
}

type Locals = Rc<RefCell<Vec<Option<Slot>>>>;
// Only identity lookups matter. Iteration order never affects evaluation or fuel.
type FreezeMemo = HashMap<(*const Value, bool), (Rc<Value>, u64)>;

struct Frame<'a> {
    function: FunctionId,
    block: &'a Block,
    locals: Locals,
    path: Vec<u32>,
    slots: Vec<Slot>,
    next: usize,
    control_dependent: bool,
}

impl<'a> Frame<'a> {
    fn new(
        function: FunctionId,
        block: &'a Block,
        locals: Locals,
        path: Vec<u32>,
        arguments: Vec<Slot>,
    ) -> Step<Self> {
        if arguments.len() != block.parameters.len() {
            return Err(Failure::invalid_plan());
        }
        Ok(Self {
            function,
            block,
            locals,
            path,
            slots: arguments,
            next: 0,
            control_dependent: false,
        })
    }

    fn unconditional(&self) -> bool {
        self.path.is_empty() && !self.control_dependent
    }

    fn slot(&self, value: ValueId) -> Step<&Slot> {
        self.slots
            .get(value.0 as usize)
            .ok_or_else(Failure::invalid_plan)
    }
}

/// What the event still pays for each text and byte value that it carries. Only
/// the first use that stores or parses one spends it, and `JSON.parse` hands
/// what is left to the items that it gives as text. Keeping the Rc alive
/// prevents reuse of its address during a run. Only identity lookups matter.
#[derive(Default)]
struct InputFuel {
    leaves: HashMap<*const Value, (Rc<Value>, u64)>,
    used: u64,
}

impl InputFuel {
    fn new(event: Option<&Datum>) -> Self {
        let mut input = Self::default();
        if let Some(event) = event {
            input.collect(event);
        }
        input
    }

    fn collect(&mut self, value: &Datum) {
        let admitted = match &*value.value {
            Value::Bytes(data) | Value::Opaque(data) => data.0.len() as u64,
            Value::Text(text) | Value::Principal(text) => {
                // The event encoding counts UTF-16 units, even for an
                // unpaired surrogate. Only payload bytes earn credit.
                2 * text.length(&mut Fuel::new(u64::MAX)).unwrap_or_default() as u64
            }
            _ => {
                for child in value.children() {
                    self.collect(child);
                }
                return;
            }
        };
        self.allow(value, admitted.saturating_mul(super::HANDLER_FUEL_PER_BYTE));
    }

    fn allow(&mut self, value: &Datum, amount: u64) {
        if amount > 0 {
            let value = value.value.clone();
            self.leaves.insert(Rc::as_ptr(&value), (value, amount));
        }
    }

    fn allowed(&self, value: &Datum) -> u64 {
        self.leaves
            .get(&Rc::as_ptr(&value.value))
            .map_or(0, |(_, amount)| *amount)
    }

    fn spend(&mut self, value: &Datum, bytes: u64) -> u64 {
        let Some((_, amount)) = self.leaves.get_mut(&Rc::as_ptr(&value.value)) else {
            return 0;
        };
        let paid = std::mem::take(amount).min(bytes);
        self.used += paid;
        paid
    }

    /// The work of reading a text or bytes: the walk before the operation, and
    /// one unit for each UTF-16 code unit or byte.
    fn reading(value: &Value) -> u64 {
        let (bytes, units) = match value {
            Value::Text(text) => (
                text.index_key().len(),
                text.length(&mut Fuel::new(u64::MAX)).unwrap_or_default(),
            ),
            Value::Bytes(bytes) => (bytes.0.len(), bytes.0.len()),
            Value::Opaque(item) => (
                item.0.len(),
                std::str::from_utf8(&item.0).map_or(0, |text| text.encode_utf16().count()),
            ),
            _ => return 0,
        };
        (bytes + units) as u64
    }

    /// Divides what a parsed text could still pay among the items in `value`
    /// that are text themselves, so the event also pays for decoding them.
    fn pass_on(&mut self, mut rest: u64, value: &Datum) {
        let mut stack = vec![value];
        while let Some(datum) = stack.pop() {
            if matches!(*datum.value, Value::Opaque(_)) {
                let share = rest.min(Self::reading(&datum.value));
                rest -= share;
                self.allow(datum, share);
            }
            stack.extend(datum.value.children());
        }
    }
}

struct Machine<'p, 'e, 'k> {
    plan: &'p ExecutablePlan,
    environment: &'e Evaluator<'e>,
    // Supplied session inputs carry the actor's evidence for reads. They
    // are not prior committed values that a draft clear must preserve.
    snapshot: &'e super::World,
    labels: &'k mut LabelDictionary,
    fuel: Fuel,
    input: InputFuel,
    fuel_label: Option<TimedLabel>,
    shared: Option<(FunctionId, TimedLabel)>,
    branch: Option<TimedLabel>,
    operands: Option<TimedLabel>,
    overlay: super::Overlay,
    provenance: FieldProvenance,
    represented_rows: super::RowTable<String>,
    // A staged field keeps the label of its verified event input across
    // admission. Two writes may share a value but have different authors.
    passed_on: PlanTable<(usize, FieldId), TimedLabel>,
    handler: Option<HandlerId>,
    handler_inputs: Option<Vec<TimedLabel>>,
    ingress: u64,
    ordinals: PlanTable<SiteId, u64>,
    occurrence_ordinal: u64,
    allocated: usize,
    collections: Vec<Rc<RefCell<LocalCollection>>>,
    legacy_reasons: bool,
    /// A failed expression leaves the others of the same view available.
    isolated: bool,
    trace_reads: bool,
    #[cfg(not(target_arch = "wasm32"))]
    projection: Option<Projection>,
    #[cfg(not(target_arch = "wasm32"))]
    display_reads: Option<Rc<crate::runtime::DisplayReads>>,
    handed: Option<Handed>,
}

/// A value for another function's frame, and the rows of a scan.
type HandedValue = (Datum, Option<ScanRows>);

/// Receives the fields of the record that ends a function. A record would
/// refuse a long list and drop the evidence of a value from before an exit.
#[derive(Default, Clone)]
pub(crate) struct Handed(pub Rc<RefCell<Vec<HandedValue>>>);

#[derive(Default, Clone)]
pub(crate) struct QueryInputs {
    pub handed: Option<Handed>,
    pub scans: Vec<(usize, ScanRows)>,
    pub trace_reads: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub projection: Option<Projection>,
    #[cfg(not(target_arch = "wasm32"))]
    pub display_reads: Option<Rc<crate::runtime::DisplayReads>>,
}

/// Selects the inherited control label and host state for a function run.
pub(crate) enum ExecutionOrigin {
    Event(u64, HandlerId),
    #[cfg(not(target_arch = "wasm32"))]
    Editor(InputId),
    #[cfg(not(target_arch = "wasm32"))]
    Setter(InputId),
    Pure,
    Query {
        branch: TimedLabel,
        legacy_reasons: bool,
        inputs: QueryInputs,
    },
}

pub(crate) fn execute(
    evaluator: &Evaluator<'_>,
    world: &super::World,
    function: FunctionId,
    args: Vec<Datum>,
    origin: ExecutionOrigin,
    labels: &mut LabelDictionary,
    budget: u64,
) -> Result<(Run, Option<FunctionId>), crate::Refusal> {
    let environment = Evaluator {
        world,
        session_inputs: None,
        ..*evaluator
    };
    let handler = match origin {
        ExecutionOrigin::Event(_, id) => Some(id),
        _ => None,
    };
    #[cfg(not(target_arch = "wasm32"))]
    let editor = match origin {
        ExecutionOrigin::Editor(input) => Some((input, false)),
        ExecutionOrigin::Setter(input) => Some((input, true)),
        _ => None,
    };
    let mut query = QueryInputs {
        trace_reads: true,
        ..Default::default()
    };
    let (ingress, branch, legacy_reasons) = match origin {
        #[cfg(not(target_arch = "wasm32"))]
        ExecutionOrigin::Editor(_) | ExecutionOrigin::Setter(_) => (0, None, false),
        ExecutionOrigin::Event(ingress, _) => (ingress, evaluator.trigger.cloned(), false),
        ExecutionOrigin::Pure => (0, None, false),
        ExecutionOrigin::Query {
            branch,
            legacy_reasons,
            inputs,
        } => {
            query = inputs;
            (0, Some(branch), legacy_reasons)
        }
    };
    let mut vm = Machine {
        plan: evaluator.plan(),
        environment: &environment,
        snapshot: evaluator.world,
        labels,
        fuel: Fuel::new(budget),
        input: InputFuel::new(handler.and(args.first())),
        fuel_label: None,
        shared: None,
        branch,
        operands: None,
        overlay: Default::default(),
        handler,
        handler_inputs: None,
        provenance: FieldProvenance::default(),
        represented_rows: Default::default(),
        passed_on: PlanTable::new(),
        ingress,
        ordinals: PlanTable::new(),
        occurrence_ordinal: 0,
        allocated: 0,
        collections: Vec::new(),
        trace_reads: query.trace_reads,
        #[cfg(not(target_arch = "wasm32"))]
        projection: query.projection,
        #[cfg(not(target_arch = "wasm32"))]
        display_reads: query.display_reads,
        handed: query.handed,
        legacy_reasons,
        isolated: evaluator.isolated && handler.is_none(),
    };
    #[cfg(not(target_arch = "wasm32"))]
    if let (Some(_), Some(counters)) = (handler, evaluator.allocations) {
        (vm.ordinals, vm.occurrence_ordinal) = counters.0.take();
    }
    let result = (|| {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((input, setter)) = editor {
            vm.stage_editor(input, args, setter)?;
            vm.commit()?;
            return vm.with_branch(Datum::new(Value::Undefined, vm.labels.public()));
        }
        if let Some(id) = handler {
            if vm.environment.plan.endorsed_operation(function).is_some() {
                vm.handler_inputs = Some(vm.witness_inputs(args.iter().cloned())?);
            }
            vm.check_event(id, args.first())?;
        }
        let mut inputs = crate::map_vec(args, Slot::immutable);
        for (index, rows) in query.scans {
            let arg = &mut inputs[index];
            let selected = arg.datum.selected;
            *arg = Slot::scan(rows, arg.datum.label.clone());
            arg.datum.selected = selected;
        }
        let value =
            if handler.is_none() && vm.environment.plan.endorsed_operation(function).is_some() {
                vm.nested_call(function, inputs, evaluator.depth, None, false)?
            } else {
                vm.evaluate(function, inputs, evaluator.depth, false)?
            };
        let snapshot = vm.freeze(value, 0)?;
        vm.commit()?;
        vm.with_branch(snapshot)
    })();
    let mut reached = None;
    let result = match result {
        Ok(value) => Ok(value),
        // Nothing in the function could go on without the failed value.
        Err(failure) if vm.isolated && failure.reason().is_some() => {
            let label = vm.operation_label().map_err(|_| crate::Refusal::Refused)?;
            vm.observe(&label).map_err(|_| crate::Refusal::Refused)?;
            let reason = failure.reason().ok_or(crate::Refusal::Refused)?;
            Ok(Datum::new(Value::Reason(reason), label))
        }
        Err(Failure(cause)) => {
            let (fault, bound) = match *cause {
                FailureKind::Policy | FailureKind::Unavailable => {
                    return Err(crate::Refusal::Refused);
                }
                FailureKind::Run(RunFault::FuelExhausted) => {
                    (RunFault::FuelExhausted, Some((Limit::Fuel, budget)))
                }
                FailureKind::Run(RunFault::CallDepth) => (
                    RunFault::CallDepth,
                    Some((Limit::CallDepth, MAX_CALLS as u64)),
                ),
                FailureKind::Run(fault) => (fault, None),
                FailureKind::Bound(limit, value) => (RunFault::ResourceLimit, Some((limit, value))),
            };
            vm.overlay.staged.clear();
            let label = vm.operation_label().map_err(|_| crate::Refusal::Refused)?;
            vm.observe(&label).map_err(|_| crate::Refusal::Refused)?;
            reached = bound;
            Err(FaultObservation { fault, label })
        }
    };
    let fuel_label = vm.fuel_label.unwrap_or_else(|| vm.labels.public());
    // Freezing, later instructions and commit can add dependencies after
    // a nested return. Recheck both observations at the admission boundary.
    let shared = result.as_ref().ok().and_then(|value| {
        environment
            .result_bound(function, vm.labels)
            .map(|bound| (function, bound))
            .or(vm.shared)
            .filter(|(_, bound)| *bound == value.label && *bound == fuel_label)
            .map(|(source, _)| source)
    });
    #[cfg(not(target_arch = "wasm32"))]
    if let (Some(_), Some(counters)) = (handler, evaluator.allocations) {
        counters.0.set((vm.ordinals, vm.occurrence_ordinal));
    }
    let run = Run {
        branch_label: vm.branch.unwrap_or_else(|| vm.labels.public()),
        result,
        changes: vm.overlay.staged,
        observations: vm.overlay.reads,
        fuel_used: budget.saturating_add(vm.input.used) - vm.fuel.remaining(),
        fuel_label,
        bound: reached,
    };
    Ok((run, shared))
}

impl<'p> Machine<'p, '_, '_> {
    /// Accumulates a dependency, validating even the first label.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn accumulate(
        labels: &mut LabelDictionary,
        target: &mut Option<TimedLabel>,
        label: &TimedLabel,
    ) -> Step<()> {
        *target = Some(match target {
            Some(left) => Self::join(labels, left, label)?,
            None => {
                labels.resolve(label)?;
                label.clone()
            }
        });
        Ok(())
    }

    /// Converts kernel errors at the join boundary. A policy failure
    /// refuses the whole run, including any pending fault observation.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn join(
        labels: &mut LabelDictionary,
        left: &TimedLabel,
        right: &TimedLabel,
    ) -> Step<TimedLabel> {
        labels.join_ids(left, right).map_err(Failure::from)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn join_into(
        labels: &mut LabelDictionary,
        left: Option<&TimedLabel>,
        right: &mut TimedLabel,
    ) -> Step<()> {
        if let Some(left) = left {
            *right = Self::join(labels, left, right)?;
        } else {
            labels.resolve(right)?;
        }
        Ok(())
    }

    fn observe(&mut self, label: &TimedLabel) -> Step<()> {
        Self::accumulate(self.labels, &mut self.fuel_label, label)
    }

    fn operand(&mut self, label: &TimedLabel) -> Step<()> {
        self.observe(label)?;
        Self::accumulate(self.labels, &mut self.operands, label)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn operation_label(&mut self) -> Step<TimedLabel> {
        match (&self.branch, &self.operands) {
            (Some(a), Some(b)) => Self::join(self.labels, a, b),
            (Some(label), None) | (None, Some(label)) => Ok(label.clone()),
            (None, None) => Ok(self.labels.public()),
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn branch_on(&mut self) -> Step<()> {
        if self.operands.is_some() {
            self.branch = Some(self.operation_label()?);
        }
        Ok(())
    }

    fn with_branch(&mut self, mut value: Datum) -> Step<Datum> {
        Self::join_into(self.labels, self.branch.as_ref(), &mut value.label)?;
        Ok(value)
    }

    fn datum(&mut self, slot: &Slot) -> Step<Datum> {
        let mut datum = slot.datum.clone();
        if let Some(cell) = &slot.mutable {
            let local = cell.borrow();
            if local.rows.is_some() {
                self.observe_scan(slot, &local)?;
                // A scan stands for more rows than an array value may hold.
                return Err(Failure::elements());
            }
            let current = &local.datum;
            datum.replace_data(current);
            datum.alias = Some(Rc::downgrade(cell));
            datum.label = Self::join(self.labels, &datum.label, &current.label)?;
            if datum.selected {
                datum = self.without_authorship(datum)?;
            }
        }
        self.operand(&datum.label)?;
        Ok(datum)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn arg(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<Datum> {
        let value = self.datum(frame.slot(id)?)?;
        self.available(value)
    }

    /// Stops a computation of a view whose input failed (VIEW-80).
    fn available(&self, value: Datum) -> Step<Datum> {
        if self.isolated && value.failed() {
            return Err(Failure::unavailable());
        }
        Ok(value)
    }

    /// Stops at a value of another instance that failed. A view goes on with
    /// the parts that did not fail. Nothing else runs on a value of which a
    /// part failed (VIEW-84), since a comparison would answer for that part.
    fn whole(&mut self, value: &Datum) -> Step<()> {
        if matches!(*value.value, Value::Reason(_)) {
            self.available(value.clone())?;
        } else if self.isolated || !value.has_failure() {
            return Ok(());
        }
        let label = value.joined_label(self.labels)?;
        self.use_read_label(&label)?;
        Err(Failure::read_refused())
    }

    /// Reads both operands in instruction order before any control observation.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn pair(&mut self, frame: &Frame<'_>, left: ValueId, right: ValueId) -> Step<(Datum, Datum)> {
        Ok((self.arg(frame, left)?, self.arg(frame, right)?))
    }

    /// Includes a potentially faulting operand in the control label.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn branch_arg(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<Datum> {
        let value = self.arg(frame, id)?;
        self.branch_on()?;
        Ok(value)
    }

    fn args(&mut self, frame: &Frame<'_>, ids: &[ValueId]) -> Step<Vec<Datum>> {
        try_map(ids, |&id| self.arg(frame, id))
    }

    fn frozen_arg(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<Datum> {
        let value = self.arg(frame, id)?;
        let value = if frame.unconditional() {
            value
        } else {
            self.without_authorship(value)?
        };
        let mutable = value.has_aliases();
        let value = self.freeze(value, 0)?;
        // A collection inside this value can have become unavailable since the
        // value was made.
        if self.isolated && mutable && value.has_failure() {
            self.inspect(&value, false)?;
        }
        Ok(value)
    }

    fn frozen_args(&mut self, frame: &Frame<'_>, ids: &[ValueId]) -> Step<Vec<Datum>> {
        try_map(ids, |&id| self.frozen_arg(frame, id))
    }

    fn transfer(&mut self, mut slot: Slot) -> Step<Slot> {
        if let Some(cell) = &slot.mutable {
            slot.datum.label =
                Self::join(self.labels, &slot.datum.label, &cell.borrow().datum.label)?;
        }
        self.operand(&slot.datum.label)?;
        Self::join_into(self.labels, self.branch.as_ref(), &mut slot.datum.label)?;
        Ok(slot)
    }

    fn branch_arguments(&mut self, frame: &Frame<'_>, ids: &[ValueId]) -> Step<Vec<Slot>> {
        try_map(ids, |&id| self.transfer(frame.slot(id)?.clone()))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn charge(&mut self, units: u64) -> Step<()> {
        self.fuel.charge(units).map_err(super::numeric::fault)?;
        Ok(())
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn allocate(&mut self, bytes: usize) -> Step<()> {
        self.allocated = self
            .allocated
            .checked_add(bytes)
            .ok_or_else(Failure::value_bytes)?;
        if self.allocated > MAX_VALUE_BYTES {
            return Err(Failure::value_bytes());
        }
        Ok(())
    }

    /// Lets an event pay for reading the text that it carries. Returns what the
    /// text could still pay.
    fn parses(&mut self, text: &Datum) -> u64 {
        let allowed = self.input.allowed(text);
        let paid = self.input.spend(text, InputFuel::reading(&text.value));
        self.fuel = Fuel::new(self.fuel.remaining().saturating_add(paid));
        allowed - paid
    }

    /// Bounds value walks and charges for a deep observation before inspecting children.
    fn inspect(&mut self, value: &Datum, storing: bool) -> Step<()> {
        let mut stack = vec![(value, 0, false)];
        while let Some((value, depth, inherited)) = stack.pop() {
            if inherited {
                let label = self.labels.without_authorship(&value.label)?;
                self.operand(&label)?;
            } else {
                self.operand(&value.label)?;
            }
            let selected = inherited || value.selected;
            self.branch_on()?;
            if self.isolated && value.failed() {
                return Err(Failure::unavailable());
            }
            let bytes = match &*value.value {
                Value::Text(text) | Value::Principal(text) => text.index_key().len(),
                Value::Bytes(bytes) | Value::Opaque(bytes) => bytes.0.len(),
                Value::Vector { components, .. } => components.len().saturating_mul(4),
                _ => 0,
            };
            let bytes = bytes as u64;
            let paid = if storing && bytes != 0 {
                self.input.spend(value, bytes)
            } else {
                0
            };
            self.charge(1 + bytes - paid)?;
            if depth > MAX_DEPTH {
                return Err(Failure::value_depth());
            }
            if stack.len() > MAX_ELEMENTS * MAX_DEPTH {
                return Err(Failure::elements());
            }
            for child in value.children() {
                stack.push((child, depth + 1, selected));
            }
        }
        Ok(())
    }

    fn allocate_value(&mut self, value: &Value) -> Step<()> {
        if value.exceeds_depth() {
            self.branch_on()?;
            return Err(Failure::value_depth());
        }
        if matches!(value, Value::Text(text) if !text.fits_value_limit()) {
            self.branch_on()?;
            return Err(Failure::value_bytes());
        }
        self.allocate(value.allocation_bytes())
    }

    /// Counts the values inside a new one, which `allocate_value` leaves out.
    #[cfg(not(target_arch = "wasm32"))]
    fn allocate_children(&mut self, value: &Value) -> Step<()> {
        let mut parents = vec![value];
        while let Some(value) = parents.pop() {
            for child in value.children() {
                self.allocate(child.value.allocation_bytes())?;
                parents.push(&child.value);
            }
        }
        Ok(())
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn result(&mut self, value: Value, mutable: bool) -> Step<Slot> {
        self.allocate_value(&value)?;
        let label = self.operation_label()?;
        self.new_slot(Datum::new(value, label), mutable)
    }

    /// Publishes a computed value after the common depth and allocation checks.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn immutable_result(&mut self, value: Value) -> Step<Option<Slot>> {
        self.result(value, false).map(Some)
    }

    /// Publishes the result of a library operation. An array is new, so the
    /// function can change it.
    fn library_result(&mut self, value: Value) -> Step<Option<Slot>> {
        let mutable = matches!(value, Value::Array(_));
        self.result(value, mutable).map(Some)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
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
        self.freeze_inner(value, depth, &mut FreezeMemo::new())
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
            // A failed instruction leaves a reason in place of a collection.
            if matches!(*value.value, Value::Reason(_)) {
                return Ok(Datum::new((*value.value).clone(), value.label));
            }
            None
        } else if value.pending_selection {
            Some((Rc::as_ptr(&value.value), value.selected))
        } else {
            return Ok(value);
        };
        if depth >= MAX_DEPTH {
            return Err(Failure::value_depth());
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

    /// Keeps a value's label and a scan's rows for another function's frame.
    fn hand_over(&mut self, slot: &Slot) -> Step<HandedValue> {
        if let Some(cell) = &slot.mutable
            && let local = cell.borrow()
            && let Some(rows) = &local.rows
        {
            self.observe_scan(slot, &local)?;
            let mut value = slot.datum.clone();
            value.replace_data(&Datum::new(Value::Array(Vec::new()), self.labels.public()));
            value.label = Self::join(self.labels, &value.label, &local.datum.label)?;
            return Ok((value, Some(rows.clone())));
        }
        let value = self.datum(slot)?;
        Ok((self.freeze(value, 0)?, None))
    }

    /// Selection belongs to this path. Other aliases still see the same data.
    fn without_authorship(&mut self, mut value: Datum) -> Step<Datum> {
        self.strip_authorship(&mut value)?;
        Ok(value)
    }

    fn strip_authorship(&mut self, value: &mut Datum) -> Step<()> {
        value.strip_authorship(self.labels)?;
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
        let mut data = (*value.value).clone();
        match &mut data {
            Value::Record(fields) => {
                for child in fields.values_mut() {
                    *child = visit(self, child.clone())?;
                }
            }
            Value::Object(fields) => {
                for (_, child) in fields {
                    *child = visit(self, child.clone())?;
                }
            }
            Value::Array(values) | Value::Set(values) => {
                for child in values {
                    *child = visit(self, child.clone())?;
                }
            }
            Value::Map(entries) => {
                for (key, value) in entries {
                    *key = visit(self, key.clone())?;
                    *value = visit(self, value.clone())?;
                }
            }
            Value::Some(child) | Value::Union { payload: child, .. } => {
                *child = visit(self, child.clone())?
            }
            Value::Reference(super::Reference::Pattern { bindings, .. }) => {
                for child in bindings.values_mut() {
                    *child = visit(self, child.clone())?;
                }
            }
            _ => return Err(Failure::invalid_value()),
        }
        self.allocate_value(&data)?;
        let mut snapshot = Datum::new(data, value.label);
        snapshot.query_cursor = value.query_cursor;
        snapshot.selected = value.selected;
        if matches!(*value.value, Value::Record(_)) {
            self.copy_position(&value.value, &snapshot.value);
        }
        Ok(snapshot)
    }

    fn control_bool(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<bool> {
        let value = self.branch_arg(frame, id)?;
        match &*value.value {
            Value::Bool(value) => Ok(*value),
            _ => Err(Failure::invalid_value()),
        }
    }

    fn verified_operation(
        &self,
        function: FunctionId,
    ) -> Step<Option<commonfabric_core_kernel::Operation>> {
        let Some(op) = self.environment.plan.endorsed_operation(function) else {
            return Ok(None);
        };
        let operation =
            std::str::from_utf8(op.symbol.index_key()).map_err(|_| Failure::invalid_plan())?;
        Ok(Some(commonfabric_core_kernel::Operation::Verified {
            code_hash: op.module,
            operation: operation.into(),
        }))
    }

    /// Collects each consumed location before the ordinary join drops value-bound evidence.
    fn witness_inputs(&mut self, values: impl IntoIterator<Item = Datum>) -> Step<Vec<TimedLabel>> {
        let mut inputs = vec![];
        let mut pending: Vec<_> = values.into_iter().collect();
        while let Some(value) = pending.pop() {
            self.charge(1)?;
            inputs.push(value.label.clone());
            for child in value.children() {
                pending.push(self.child(&value, child)?);
            }
        }
        Ok(inputs)
    }

    /// Carries an exact result and work bound out of an executed call.
    /// The machine still computes all operand, control and fuel labels.
    fn nested_call(
        &mut self,
        function: FunctionId,
        args: Vec<Slot>,
        calls: usize,
        dependencies: Option<TimedLabel>,
        caller_control_dependent: bool,
    ) -> Step<Datum> {
        let transform = if let Some(identity) = self.verified_operation(function)?
            && self.plan.functions[function.0 as usize].effects == EffectSummary::default()
            && args
                .iter()
                .all(|slot| slot.mutable.is_none() && !slot.datum.has_aliases())
        {
            let inputs = self.witness_inputs(args.iter().map(|slot| slot.datum.clone()))?;
            Some((identity, inputs))
        } else {
            None
        };
        let mut result = self.evaluate(function, args, calls, caller_control_dependent)?;
        if let Some(label) = dependencies {
            self.operand(&label)?;
            result.label = self.operation_label()?;
        }
        if let Some((identity, inputs)) = transform {
            result.label = self.labels.transformed(&result.label, &inputs, &identity)?;
            // The computation cannot authorize caller control flow or its work observation.
            Self::join_into(self.labels, self.branch.as_ref(), &mut result.label)?;
        }
        if let Some(bound) = self.environment.result_bound(function, self.labels)
            && result.label == bound
            && self.fuel_label.as_ref() == Some(&bound)
        {
            self.shared = Some((function, bound));
        }
        Ok(result)
    }

    fn evaluate(
        &mut self,
        function: FunctionId,
        args: Vec<Slot>,
        calls: usize,
        caller_control_dependent: bool,
    ) -> Step<Datum> {
        if calls >= MAX_CALLS {
            return Err(RunFault::CallDepth.into());
        }
        let def = self
            .plan
            .functions
            .get(function.0 as usize)
            .ok_or_else(Failure::invalid_plan)?;
        self.allocate(def.locals.len().saturating_mul(32))?;
        self.charge(2)?;
        let locals = Rc::new(RefCell::new(vec![None; def.locals.len()]));
        let mut root = Frame::new(function, &def.body, locals, vec![], args)?;
        root.control_dependent = caller_control_dependent;
        let handed = self.handed.take();
        let mut stack = vec![root];
        #[cfg(not(target_arch = "wasm32"))]
        let mut prefix = if let Some(project) = self.projection.take() {
            let entry = self.branch.clone().ok_or_else(Failure::invalid_plan)?;
            let fuel = self.fuel.remaining();
            project.resume(self, &mut stack[0])?;
            (stack[0].next == 0).then_some((project, entry, fuel))
        } else {
            None
        };
        loop {
            let step = self.run(
                function,
                &mut stack,
                calls,
                handed.as_ref(),
                #[cfg(not(target_arch = "wasm32"))]
                &mut prefix,
            );
            match step {
                Err(failure) if self.isolated && calls == self.environment.depth => {
                    self.isolate(&mut stack, failure)?;
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        prefix = None;
                    }
                }
                step => return step,
            }
        }
    }

    /// Runs until the function returns or an instruction fails.
    fn run<'a>(
        &mut self,
        function: FunctionId,
        stack: &mut Vec<Frame<'a>>,
        calls: usize,
        handed: Option<&Handed>,
        #[cfg(not(target_arch = "wasm32"))] prefix: &mut Option<(Projection, TimedLabel, u64)>,
    ) -> Step<Datum> {
        loop {
            self.operands = None;
            self.charge(1)?;
            let top = stack.last_mut().ok_or_else(Failure::invalid_plan)?;
            if let Some(instruction) = top.block.instructions.get(top.next) {
                let pc = top.next as u32;
                top.next += 1;
                let nested = match &instruction.operation {
                    Operation::Block { arm } => Some((0, &arm.body, &arm.arguments)),
                    Operation::If { condition, yes, no } => {
                        let choice = self.control_bool(top, *condition)?;
                        let arm = if choice { yes } else { no };
                        Some((u32::from(!choice), &arm.body, &arm.arguments))
                    }
                    Operation::Switch {
                        value,
                        arms,
                        default,
                    } => {
                        let data = self.branch_arg(top, *value)?;
                        let (Value::Enum(tag) | Value::Union { tag, .. }) = &*data.value else {
                            return Err(Failure::invalid_value());
                        };
                        let index = arms
                            .iter()
                            .position(|(key, _)| key == tag)
                            .unwrap_or(arms.len());
                        let arm = arms
                            .get(tag)
                            .or(default.as_deref())
                            .ok_or_else(Failure::invalid_plan)?;
                        Some((index as u32, &arm.body, &arm.arguments))
                    }
                    Operation::Loop { initial, body } => Some((0, body.as_ref(), initial)),
                    _ => None,
                };
                if let Some((arm, body, inputs)) = nested {
                    // A captured immutable string crosses the arm unchanged.
                    // Selection of the arm's result still joins control flow.
                    let args = try_map(inputs, |&id| {
                        let mut slot = top.slot(id)?.clone();
                        if !matches!(instruction.operation, Operation::Loop { .. })
                            && slot.mutable.is_none()
                            && matches!(&*slot.datum.value, Value::Text(_))
                            && let Some(branch) = self.branch.clone()
                        {
                            self.operand(&slot.datum.label)?;
                            slot.datum.label = self.labels.observe(&slot.datum.label, &branch)?;
                            Ok(slot)
                        } else {
                            self.transfer(slot)
                        }
                    })?;
                    if matches!(instruction.operation, Operation::Loop { .. }) {
                        self.charge(1)?;
                    }
                    let mut path = top.path.clone();
                    path.push(pc);
                    path.push(arm);
                    let child = Frame::new(function, body, top.locals.clone(), path, args)?;
                    if stack.len() + calls >= MAX_FRAMES {
                        return Err(Failure(Box::new(FailureKind::Bound(
                            Limit::CallDepth,
                            MAX_FRAMES as u64,
                        ))));
                    }
                    self.charge(1)?;
                    stack.push(child);
                    continue;
                }
                if let (Some(handed), Operation::RecordNew { fields }) =
                    (handed, &instruction.operation)
                    && top.path.is_empty()
                    && top.next == top.block.instructions.len()
                {
                    self.charge(fields.len() as u64)?;
                    // The copies replace the values this function allocated.
                    self.allocated = 0;
                    *handed.0.borrow_mut() =
                        try_map(fields, |entry| self.hand_over(top.slot(entry.value)?))?;
                    return Ok(Datum::new(Value::Undefined, self.operation_label()?));
                }
                let output = if let Operation::Call {
                    function: callee,
                    arguments,
                } = &instruction.operation
                {
                    let inputs = self.branch_arguments(top, arguments)?;
                    for (index, input) in inputs.iter().enumerate() {
                        if let Err(failure) = self.available(input.datum.clone())
                            && !self.guards(*callee, index)?
                        {
                            return Err(failure);
                        }
                    }
                    let result = self.nested_call(
                        *callee,
                        inputs,
                        calls + 1,
                        self.operands.clone(),
                        !top.unconditional(),
                    )?;
                    Some(Slot::selected(result))
                } else if let Operation::ReasonOf { input } = instruction.operation {
                    let root = stack.first().ok_or_else(Failure::invalid_plan)?;
                    let output = self.reason_of(root, input, calls)?;
                    self.publish(
                        stack.last_mut().ok_or_else(Failure::invalid_plan)?,
                        Some(output),
                    )?;
                    continue;
                } else {
                    self.operation(top, instruction, calls + 1)?
                };
                self.publish(top, output)?;
                continue;
            }
            // A failure from here on belongs to the block and not to an instruction.
            top.next = top.block.instructions.len() + 1;
            let exit = &top.block.exit;
            let target = match exit {
                Exit::BranchIf { condition, yes, no } => {
                    Some(if self.control_bool(top, *condition)? {
                        yes
                    } else {
                        no
                    })
                }
                Exit::Branch { target } => Some(target),
                _ => None,
            };
            let (leave, output) = if let Some(target) = target {
                let args = self.branch_arguments(top, &target.arguments)?;
                let at = stack
                    .len()
                    .checked_sub(target.depth as usize + 1)
                    .ok_or_else(Failure::invalid_plan)?;
                if target.kind == BranchKind::Continue {
                    self.charge(2)?;
                    stack.truncate(at + 1);
                    stack[at].next = 0;
                    stack[at].slots = args;
                    continue;
                }
                (at, args.into_iter().next())
            } else {
                match exit {
                    Exit::InvalidValue => return Err(Failure::invalid_value()),
                    Exit::Fault { reason } => {
                        // The throw is unconditional here. Only its text depends on this operand.
                        let data = self.arg(top, *reason)?;
                        let Value::Text(message) = &*data.value else {
                            return Err(Failure::invalid_value());
                        };
                        return Err(RunFault::FailedAssertion(message.clone()).into());
                    }
                    Exit::Return { value } | Exit::Yield { value } => {
                        let mut args = self.branch_arguments(top, value.as_slice())?;
                        if matches!(exit, Exit::Return { .. })
                            && !top.unconditional()
                            && let Some(slot) = args.first_mut()
                        {
                            slot.datum = self.without_authorship(slot.datum.clone())?;
                        }
                        (
                            if matches!(exit, Exit::Return { .. }) {
                                0
                            } else {
                                stack.len() - 1
                            },
                            args.pop(),
                        )
                    }
                    _ => return Err(Failure::invalid_plan()),
                }
            };
            stack.truncate(leave);
            if let Some(parent) = stack.last_mut() {
                self.publish(parent, output)?;
                #[cfg(not(target_arch = "wasm32"))]
                // Resuming a saved prefix starts with an unconditional frame.
                if parent.next == 4
                    && parent.unconditional()
                    && let Some((project, entry, fuel)) = prefix.take()
                {
                    project.save(self, parent, entry, fuel);
                }
            } else {
                let datum = match output {
                    Some(slot) => self.datum(&slot)?,
                    None => Datum::new(Value::Undefined, self.operation_label()?),
                };
                return self.with_branch(datum);
            }
        }
    }

    /// Strip selection-dependent evidence before any consumer can use the
    /// result. A mutable slot holds a handle until its contents are read.
    fn publish(&mut self, frame: &mut Frame<'_>, output: Option<Slot>) -> Step<()> {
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

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn query(
        &mut self,
        id: QueryId,
        args: Vec<Datum>,
        cardinality: &Cardinality,
        depth: usize,
    ) -> Step<Datum> {
        self.branch_on()?;
        let branch = self.branch.clone().unwrap_or_else(|| self.labels.public());
        let mut world = std::borrow::Cow::Borrowed(self.environment.world);
        if !self.overlay.staged.is_empty() {
            super::apply_rows(
                world.to_mut(),
                &self.overlay.staged,
                self.environment.session.partition(),
            );
        }
        let evaluator = Evaluator {
            world: &world,
            depth,
            isolated: self.isolated,
            ..*self.environment
        };
        let mut counters = EvalCounters {
            observations: Some(Default::default()),
            ..Default::default()
        };
        let result = evaluator.query_with_branch(
            id,
            &args,
            branch,
            self.labels,
            self.fuel.remaining(),
            &mut counters,
        );
        self.charge(counters.fuel_used)?;
        if let Some(trace) = counters.observations.take() {
            self.overlay.reads.extend_reads(trace);
        }
        if let Some(label) = counters.query_fault_label.take() {
            self.operand(&label)?;
            self.branch_on()?;
        }
        // A refused read and a source that is not there yet stop the view.
        if self.isolated && counters.take_failure().is_some() {
            return Err(Failure::unavailable());
        }
        let output = result.map_err(|e| match e {
            crate::Refusal::Limit => match counters.limit {
                Some((Limit::Fuel, _)) => RunFault::FuelExhausted.into(),
                Some((limit, value)) => Failure(Box::new(FailureKind::Bound(limit, value))),
                None => Failure::limit(),
            },
            _ => RunFault::ReadRefused.into(),
        })?;
        self.use_read_label(&output.existence)?;
        if matches!(cardinality, Cardinality::Many) && output.rows.len() > MAX_ELEMENTS {
            self.branch_on()?;
            return Err(Failure::elements());
        }
        if self.handler_inputs.is_some() {
            let rows = self.witness_inputs(output.rows.iter().map(|row| row.record.clone()))?;
            if let Some(inputs) = &mut self.handler_inputs {
                inputs.extend(rows);
            }
        }
        let label = self.operation_label()?;
        let mut records = Vec::with_capacity(output.rows.len());
        for row in output.rows {
            let mut record = self.with_branch(row.record)?;
            record.query_cursor = output.cursors.get(&row.id).cloned().map(Rc::new);
            records.push(record);
        }
        let value = match cardinality {
            Cardinality::Many => Value::Array(records),
            Cardinality::OptionalRow if records.len() <= 1 => {
                records.pop().map(Value::Some).unwrap_or(Value::Undefined)
            }
            _ => return Err(Failure::invalid_value()),
        };
        Ok(Datum::new(value, label))
    }
}
