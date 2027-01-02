//! Structured execution, fuel charging, and monotonic run labels.

use crate::try_map;
use std::{borrow::Cow, cell::RefCell, collections::HashMap, rc::Rc};

use commonfabric_core_ir::{identity::content_hash, plan::*};
use commonfabric_core_kernel::{LabelDictionary, LedBy, Observed, TimedLabel};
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
mod positions;
mod seek;
use crate::eval::{EvalCounters, Evaluator};
#[cfg(not(target_arch = "wasm32"))]
mod projection;
#[cfg(not(target_arch = "wasm32"))]
mod repeated;
mod state;
pub(crate) use positions::Positions;
use positions::Searched;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use projection::Projection;
#[cfg(not(target_arch = "wasm32"))]
pub use repeated::{CallCounts, RepeatedCalls};

use commonfabric_core_ir::plan::MAX_CALLS;
const MAX_FRAMES: usize = 64;

// A step propagates faults through many instruction arms. Keep the
// payload out of the success path and allocate only on the first failure.
struct Failure(Box<FailureKind>);

enum FailureKind {
    Run(RunFault),
    /// A resource fault that names its bound.
    Bound(Limit, u64),
    /// An operand that a view leaves a gap for.
    Unavailable(UnavailableReason),
    /// A read through a reference to a row that is gone, or that the browser
    /// does not have.
    RemovedRow,
    Policy(PolicyError),
    Missing(&'static str),
    Denied(RunFault, commonfabric_core_kernel::Denied),
    Evidence(RunFault),
    Handler,
    #[cfg(not(target_arch = "wasm32"))]
    Observed(commonfabric_core_store::schema::outcome::Reason),
}

impl From<crate::Refusal> for Failure {
    fn from(error: crate::Refusal) -> Self {
        use crate::{Internal, Refusal};
        match error {
            Refusal::Denied(denied) => Self::denied(RunFault::ReadRefused, denied),
            Refusal::Evidence => Self::evidence(),
            Refusal::Fault(Internal::Kernel(cause)) => cause.into(),
            Refusal::Fault(Internal::Missing(part)) => Self(Box::new(FailureKind::Missing(part))),
            Refusal::Missing => RunFault::MissingRow.into(),
            Refusal::Limit => Self::limit(),
            Refusal::InvalidInput => Self::invalid_value(),
            Refusal::Unavailable => Self::unavailable(),
            Refusal::Handler => Self(Box::new(FailureKind::Handler)),
            #[cfg(not(target_arch = "wasm32"))]
            Refusal::Observed(reason) => Self(Box::new(FailureKind::Observed(*reason))),
            #[cfg(not(target_arch = "wasm32"))]
            Refusal::Unsupported => {
                use commonfabric_core_store::schema::outcome::{Reason, Unsupported};
                Self(Box::new(FailureKind::Observed(Reason::unsupported(
                    Unsupported::Call,
                ))))
            }
            #[cfg(target_arch = "wasm32")]
            Refusal::Unsupported => Self::read_refused(),
        }
    }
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
    fn from(fault: PolicyError) -> Self {
        Self(Box::new(FailureKind::Policy(fault)))
    }
}

impl Failure {
    fn denied(fault: RunFault, denied: commonfabric_core_kernel::Denied) -> Self {
        Self(Box::new(FailureKind::Denied(fault, denied)))
    }

    fn evidence() -> Self {
        Self(Box::new(FailureKind::Evidence(RunFault::ReadRefused)))
    }

    fn refusal(self) -> crate::Refusal {
        match *self.0 {
            FailureKind::Policy(error) => error.into(),
            FailureKind::Missing(part) => crate::Refusal::fault(part),
            FailureKind::Denied(_, denied) => crate::Refusal::Denied(denied),
            FailureKind::Bound(..) => crate::Refusal::Limit,
            FailureKind::Unavailable(_) => crate::Refusal::Unavailable,
            FailureKind::Evidence(_) => crate::Refusal::Evidence,
            FailureKind::Handler => crate::Refusal::Handler,
            FailureKind::RemovedRow => crate::Refusal::Missing,
            #[cfg(not(target_arch = "wasm32"))]
            FailureKind::Observed(reason) => crate::Refusal::Observed(Box::new(reason)),
            FailureKind::Run(_) => crate::Refusal::fault("observation"),
        }
    }

    /// The reason that a view gives where this failure ends an expression.
    fn reason(&self) -> Option<UnavailableReason> {
        match &*self.0 {
            FailureKind::Unavailable(reason) => Some(*reason),
            FailureKind::Handler | FailureKind::RemovedRow => Some(UnavailableReason::Error),
            FailureKind::Run(fault) if fault.is_computation() => Some(UnavailableReason::Error),
            _ => None,
        }
    }

    /// Whether the run reached a bound, so that no more of it may follow.
    fn is_limit(&self) -> bool {
        use RunFault::{CallDepth, FuelExhausted, ResourceLimit};
        matches!(
            &*self.0,
            FailureKind::Bound(..) | FailureKind::Run(CallDepth | FuelExhausted | ResourceLimit)
        )
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn policy_unavailable() -> Self {
        RunFault::PolicyUnavailable.into()
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn read_refused() -> Self {
        RunFault::ReadRefused.into()
    }

    fn removed_row() -> Self {
        Self(Box::new(FailureKind::RemovedRow))
    }

    fn is_removed_row(&self) -> bool {
        matches!(*self.0, FailureKind::RemovedRow)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn unavailable() -> Self {
        Self::gap(UnavailableReason::Error)
    }

    fn gap(reason: UnavailableReason) -> Self {
        Self(Box::new(FailureKind::Unavailable(reason)))
    }

    /// Whether an operand can still arrive.
    fn waits(&self) -> bool {
        matches!(
            *self.0,
            FailureKind::Unavailable(UnavailableReason::Syncing)
        )
    }

    /// Returns the failure of an operand that can still arrive. Any other one
    /// ranks first (VIEW-80), so it ends the operation.
    fn waiting(self) -> Step<Self> {
        if self.waits() { Ok(self) } else { Err(self) }
    }

    fn nested(reason: &crate::availability::Reason) -> Self {
        match UnavailableReason::from(reason) {
            UnavailableReason::Refused => Self::read_refused(),
            reason => Self::gap(reason),
        }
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
    /// The integrity that an instruction needs to use this state input.
    requires: Option<PolicyId>,
}

impl Slot {
    fn immutable(datum: Datum) -> Self {
        Self {
            datum,
            mutable: None,
            scan_item: false,
            requires: None,
        }
    }

    /// Keeps a snapshot of membership and order across loop iterations.
    fn scan(rows: ScanRows, label: TimedLabel) -> Self {
        let datum = Datum::new(Value::Undefined, label);
        let local = LocalCollection {
            datum: datum.clone(),
            index: None,
            capacity: 0,
            deepest: None,
            depth: Default::default(),
            rows: Some(rows),
        };
        Self::alias(datum, Rc::new(RefCell::new(local)))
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
            scan_item: false,
            requires: None,
        }
    }
}

type Locals = RefCell<Vec<Option<Slot>>>;

struct Frame<'a> {
    function: FunctionId,
    block: &'a Block,
    /// The variables of the function, if it has any.
    locals: Option<Rc<Locals>>,
    /// How many blocks of the same function are around this one.
    depth: usize,
    slots: Vec<Slot>,
    next: usize,
    control_dependent: bool,
    /// Whether this is the function of a view itself.
    view: bool,
    /// What decided that the function of a view goes on after its instructions
    /// that can end it. One that gives no value can (VIEW-79).
    reached: Option<TimedLabel>,
}

impl<'a> Frame<'a> {
    fn new(
        function: FunctionId,
        block: &'a Block,
        locals: Option<Rc<Locals>>,
        depth: usize,
        arguments: Vec<Slot>,
    ) -> Step<Self> {
        if arguments.len() != block.parameters.len() {
            return Err(Failure::invalid_plan());
        }
        Ok(Self {
            function,
            block,
            locals,
            depth,
            slots: arguments,
            next: 0,
            control_dependent: false,
            view: false,
            reached: None,
        })
    }

    fn unconditional(&self) -> bool {
        self.depth == 0 && !self.control_dependent
    }

    fn locals(&self) -> Step<&Locals> {
        self.locals.as_deref().ok_or_else(Failure::invalid_plan)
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

impl Value {
    /// Visits each child in the same order as `children`.
    fn visit_children_mut(&mut self, mut visit: impl FnMut(&mut Datum) -> Step<()>) -> Step<()> {
        match self {
            Self::Record(fields) => fields.values_mut().try_for_each(visit),
            Self::Object(fields) => fields.iter_mut().try_for_each(|(_, v)| visit(v)),
            Self::Array(items) | Self::Set(items) => items.iter_mut().try_for_each(visit),
            Self::Map(entries) => entries.iter_mut().try_for_each(|(key, value)| {
                visit(key)?;
                visit(value)
            }),
            Self::Some(v) | Self::Union { payload: v, .. } => visit(v),
            Self::Reference(super::Reference::Pattern { bindings, .. }) => {
                bindings.values_mut().try_for_each(visit)
            }
            _ => Err(Failure::invalid_value()),
        }
    }
}

impl InputFuel {
    /// Gives each occurrence in the event its own credit (CORE-111). A view
    /// can share a value between arguments. The handler can use one argument
    /// many times, but only its first use can spend that argument's credit.
    fn collect(&mut self, datum: &mut Datum, left: &mut usize) -> Step<()> {
        let (bytes, admitted) = match &*datum.value {
            Value::Bytes(data) | Value::Opaque(data) => (data.0.len(), data.0.len() as u64),
            Value::Text(text) | Value::Principal(text) => {
                // The event encoding counts UTF-16 units, even for an
                // unpaired surrogate. Only payload bytes earn credit.
                (text.index_key().len(), 2 * text.units() as u64)
            }
            _ if datum.children().next().is_none() => return Ok(()),
            _ => {
                return Rc::make_mut(&mut datum.value)
                    .visit_children_mut(|child| self.collect(child, left));
            }
        };
        // Bound the expanded payload before copying a shared leaf.
        *left = left.checked_sub(bytes).ok_or_else(Failure::value_bytes)?;
        // A value in the snapshot can also supply an event field. Reading
        // the snapshot directly must not spend the event's credit.
        Rc::make_mut(&mut datum.value);
        self.allow(datum, admitted.saturating_mul(super::HANDLER_FUEL_PER_BYTE));
        Ok(())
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
            Value::Text(text) => (text.index_key().len(), text.units()),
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
    /// What the session sent with the event. `environment` already holds these
    /// values in its rows.
    supplied: Option<&'e PlanTable<(crate::RowKey, FieldId), Datum>>,
    labels: &'k mut LabelDictionary,
    fuel: Fuel,
    input: InputFuel,
    fuel_label: Observed,
    shared: Option<(FunctionId, TimedLabel)>,
    branch: Observed,
    operands: Observed,
    overlay: super::Overlay,
    represented_rows: super::RowTable<String>,

    /// Fields of new rows for which the engine supplied a default. Writer
    /// conditions and command evidence distinguish those from handler writes.
    defaults: super::Seen<(crate::RowKey, FieldId)>,

    handler: Option<HandlerId>,
    handler_inputs: Option<Vec<TimedLabel>>,
    ingress: u64,
    ordinals: PlanTable<SiteId, u64>,
    occurrence_ordinal: u64,
    /// The place of the instruction that runs, if it creates a row or calls a
    /// function that does (CLIENT-46).
    place: Option<[u8; 32]>,
    allocated: usize,
    collections: Vec<Rc<RefCell<LocalCollection>>>,
    /// The instruction and the arm of each open block, for the functions that
    /// run one after the other. A block that ended can still have its entry.
    path: Vec<u32>,
    /// Where the entries of the innermost function start in `path`.
    path_start: usize,
    /// Empty vectors of frames and calls that ended, for the next ones.
    spare_slots: Vec<Vec<Slot>>,
    spare_stacks: Vec<Vec<Frame<'p>>>,
    /// `undefined`, `false` and `true`, from the first use on.
    simple: [Option<Rc<Value>>; 3],
    /// Constants that the run has used, each at the place of its last digits.
    constants: [Option<(ConstantId, Rc<Value>)>; 16],
    legacy_reasons: bool,
    /// A failed expression leaves the others of the same view available.
    isolated: bool,
    /// What decided that a view's function gives its values.
    reached: Option<TimedLabel>,
    trace_reads: bool,
    positions: Option<Positions>,
    writes: KnownWrites,
    #[cfg(not(target_arch = "wasm32"))]
    projection: Option<Projection>,
    #[cfg(not(target_arch = "wasm32"))]
    display_reads: Option<Rc<crate::runtime::DisplayReads>>,
    handed: Option<Handed>,
    /// The calls whose results this run uses again.
    #[cfg(not(target_arch = "wasm32"))]
    repeated: Option<Rc<repeated::Calls>>,
    /// Set by a call that depends on more than its arguments.
    #[cfg(not(target_arch = "wasm32"))]
    varies: std::cell::Cell<bool>,
}

/// What the statements of each function of a view can do, once something has
/// asked for it. All rows of a query share it, and the first one pays for it.
pub(crate) type KnownWrites = Rc<RefCell<PlanTable<FunctionId, Rc<Writes>>>>;

/// A value for another function's frame, and the rows of a scan.
type HandedValue = (Datum, Option<ScanRows>);

/// Receives the fields of the record that ends a function. A record would
/// refuse a long list and drop the evidence of a value from before an exit. Has
/// the label of what decided that the function came to its end, if it could end
/// before.
#[derive(Default, Clone)]
pub(crate) struct Handed(pub Rc<RefCell<(Vec<HandedValue>, Option<TimedLabel>)>>);

#[derive(Default, Clone)]
pub(crate) struct QueryInputs {
    pub handed: Option<Handed>,
    pub scans: Vec<(usize, ScanRows)>,
    pub trace_reads: bool,
    pub positions: Option<Positions>,
    pub writes: KnownWrites,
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
        branch: Observed,
        legacy_reasons: bool,
        inputs: QueryInputs,
    },
}

pub(crate) fn execute(
    evaluator: &Evaluator<'_>,
    world: &super::World,
    function: FunctionId,
    mut args: Vec<Datum>,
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
        ExecutionOrigin::Editor(_) | ExecutionOrigin::Setter(_) => (0, Observed::default(), false),
        ExecutionOrigin::Event(ingress, _) => {
            let trigger = evaluator.trigger.map(|label| labels.observed(label));
            let trigger = trigger.transpose()?;
            (ingress, trigger.unwrap_or_default(), false)
        }
        ExecutionOrigin::Pure => (0, Observed::default(), false),
        ExecutionOrigin::Query {
            branch,
            legacy_reasons,
            inputs,
        } => {
            query = inputs;
            (0, branch, legacy_reasons)
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    let repeated = evaluator
        .repeated_calls
        .filter(|_| handler.is_none() && editor.is_none() && query.display_reads.is_none())
        .and_then(|calls| {
            calls.of(
                evaluator.plan.hash(),
                labels.public().class_id(),
                evaluator.session,
            )
        });
    let mut vm = Machine {
        plan: evaluator.plan(),
        environment: &environment,
        snapshot: evaluator.world,
        supplied: evaluator.session_inputs,
        labels,
        fuel: Fuel::new(budget),
        input: InputFuel::default(),
        fuel_label: Observed::default(),
        shared: None,
        branch,
        operands: Observed::default(),
        overlay: Default::default(),
        handler,
        handler_inputs: None,
        represented_rows: Default::default(),
        defaults: Default::default(),
        ingress,
        ordinals: PlanTable::new(),
        occurrence_ordinal: 0,
        // The place in one plan says nothing about another. The event names the
        // handler, so the places of two handlers are never compared.
        place: handler.map(|_| evaluator.plan.hash().0),
        allocated: 0,
        collections: Vec::new(),
        path: Vec::new(),
        path_start: 0,
        spare_slots: Vec::new(),
        spare_stacks: Vec::new(),
        simple: Default::default(),
        constants: Default::default(),
        trace_reads: query.trace_reads,
        positions: query.positions,
        writes: query.writes,
        #[cfg(not(target_arch = "wasm32"))]
        projection: query.projection,
        #[cfg(not(target_arch = "wasm32"))]
        repeated,
        #[cfg(not(target_arch = "wasm32"))]
        display_reads: query.display_reads,
        handed: query.handed,
        legacy_reasons,
        isolated: evaluator.isolated && handler.is_none(),
        reached: None,
        #[cfg(not(target_arch = "wasm32"))]
        varies: Default::default(),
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
            if let Some(event) = args.first_mut()
                && let Err(failure) = vm.input.collect(event, &mut { MAX_VALUE_BYTES })
            {
                // A nested payload can determine whether the event fits.
                let label = event.joined_label(vm.labels)?;
                vm.operand(&label)?;
                vm.branch_on()?;
                return Err(failure);
            }
        }
        let mut inputs = crate::map_vec(args, Slot::immutable);
        if let Some(id) = handler {
            vm.mark_state(id, inputs.get_mut(1..).unwrap_or_default())?;
        }
        for (index, rows) in query.scans {
            let arg = &mut inputs[index];
            *arg = Slot::scan(rows, arg.datum.label.clone());
        }
        let value =
            if handler.is_none() && vm.environment.plan.endorsed_operation(function).is_some() {
                vm.nested_call(function, inputs, evaluator.depth, Observed::default())?
            } else {
                vm.evaluate(function, inputs, evaluator.depth)?
            };
        let mut snapshot = vm.freeze(value, 0)?;
        if let Some(label) = vm.reached.take() {
            snapshot = vm.reached(snapshot, &label)?;
        }
        vm.commit()?;
        vm.with_branch(snapshot)
    })();
    let mut reached = None;
    let result = match result {
        Ok(value) => Ok(value),
        // Nothing in the function could go on without the value.
        Err(failure) if vm.isolated && failure.reason().is_some() => {
            let label = vm.operation_label().map_err(Failure::refusal)?;
            vm.observe(&label).map_err(Failure::refusal)?;
            let reason = failure
                .reason()
                .ok_or(crate::Refusal::fault("failed value"))?;
            Ok(Datum::new(Value::Reason(reason), label))
        }
        Err(Failure(cause)) => {
            #[cfg(not(target_arch = "wasm32"))]
            let mut reason = None;
            let (fault, bound) = match *cause {
                FailureKind::Policy(error) => return Err(error.into()),
                FailureKind::Missing(part) => return Err(crate::Refusal::fault(part)),
                FailureKind::Unavailable(_) => return Err(crate::Refusal::Unavailable),
                FailureKind::Denied(fault, _denied) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        reason = Some(commonfabric_core_store::schema::outcome::Reason::label(
                            _denied, None,
                        ));
                    }
                    (fault, None)
                }
                #[cfg(not(target_arch = "wasm32"))]
                FailureKind::Observed(observed) => {
                    reason = Some(observed);
                    (RunFault::ReadRefused, None)
                }
                FailureKind::Handler => {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        reason = Some(commonfabric_core_store::schema::outcome::Reason::handler());
                    }
                    (RunFault::ReadRefused, None)
                }
                FailureKind::Evidence(fault) => {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        reason = Some(commonfabric_core_store::schema::outcome::Reason::evidence());
                    }
                    (fault, None)
                }
                FailureKind::Run(RunFault::FuelExhausted) => {
                    (RunFault::FuelExhausted, Some((Limit::Fuel, budget)))
                }
                FailureKind::Run(RunFault::CallDepth) => (
                    RunFault::CallDepth,
                    Some((Limit::CallDepth, MAX_CALLS as u64)),
                ),
                FailureKind::RemovedRow => (RunFault::MissingRow, None),
                FailureKind::Run(fault) => (fault, None),
                FailureKind::Bound(limit, value) => (RunFault::ResourceLimit, Some((limit, value))),
            };
            vm.overlay.staged.clear();
            let label = vm.operation_label().map_err(Failure::refusal)?;
            vm.observe(&label).map_err(Failure::refusal)?;
            reached = bound;
            Err(FaultObservation {
                fault,
                label,
                #[cfg(not(target_arch = "wasm32"))]
                reason,
            })
        }
    };
    let fuel_label = vm.labels.computed(&vm.fuel_label);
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
        branch_label: vm.labels.computed(&vm.branch),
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
    /// The instruction and the arm of each block of the function that is around
    /// the frame, from the outermost to the frame's own.
    fn path(&self, frame: &Frame<'_>) -> &[u32] {
        &self.path[self.path_start..][..2 * frame.depth]
    }

    /// Names the instruction at which the frames of a function stand, given the
    /// name of its call. Each pass of a loop reaches the same instructions, so
    /// what a loop creates has no name.
    fn place(&self, caller: [u8; 32], stack: &[Frame<'_>]) -> Option<[u8; 32]> {
        let (_, outer) = stack.split_last()?;
        let in_loop = outer.iter().any(|frame| {
            let instruction = &frame.block.instructions[frame.next - 1];
            matches!(instruction.operation, Operation::Loop { .. })
        });
        if in_loop {
            return None;
        }
        let mut way = caller.to_vec();
        for frame in stack {
            // The path tells the arms of one instruction apart.
            way.extend(self.path(frame).last().unwrap_or(&0).to_le_bytes());
            way.extend((frame.next as u32).to_le_bytes());
        }
        Some(content_hash(&way))
    }

    /// Ends the frames of a function after the first `len`. Their values are
    /// dropped now, since a copy that is still there makes a change of a
    /// collection cost more.
    fn leave(&mut self, stack: &mut Vec<Frame<'_>>, len: usize) {
        while stack.len() > len
            && let Some(frame) = stack.pop()
        {
            self.reuse(frame.slots);
        }
    }

    /// Drops the values, and keeps their memory for another frame.
    fn reuse(&mut self, mut slots: Vec<Slot>) {
        slots.clear();
        self.spare_slots.push(slots);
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
        led_by: &Observed,
        label: &mut TimedLabel,
    ) -> Step<()> {
        if led_by.is_empty() {
            labels.resolve(label)?;
            return Ok(());
        }
        let mut all = led_by.clone();
        labels.depend(&mut all, label)?;
        *label = labels.computed(&all);
        Ok(())
    }

    fn observe(&mut self, label: &TimedLabel) -> Step<()> {
        Ok(self.labels.depend(&mut self.fuel_label, label)?)
    }

    fn operand(&mut self, label: &TimedLabel) -> Step<()> {
        self.observe(label)?;
        Ok(self.labels.depend(&mut self.operands, label)?)
    }

    /// What led to the operation, with its operands.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn led_by(&mut self) -> Step<Observed> {
        Ok(self.labels.combined(&self.branch, &self.operands)?)
    }

    /// The label of a value that the operation computes (LABEL-108).
    fn operation_label(&mut self) -> Step<TimedLabel> {
        let led_by = self.led_by()?;
        Ok(self.labels.computed(&led_by))
    }

    /// The label of a value that the operation passes on unchanged.
    fn passed(&mut self, value: &TimedLabel) -> Step<TimedLabel> {
        let led_by = self.led_by()?;
        Ok(self.labels.passed_on(&[value], LedBy::Data(&led_by))?)
    }

    /// The label of a value that a handle or a container with the label `through`
    /// leads to.
    fn passed_through(&mut self, value: &TimedLabel, through: &TimedLabel) -> Step<TimedLabel> {
        let through = self.labels.observed(through)?;
        Ok(self.labels.passed_on(&[value], LedBy::Data(&through))?)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn branch_on(&mut self) -> Step<()> {
        self.branch = self.led_by()?;
        Ok(())
    }

    fn with_branch(&mut self, mut value: Datum) -> Step<Datum> {
        let led_by = LedBy::Data(&self.branch);
        value.label = self.labels.passed_on(&[&value.label], led_by)?;
        Ok(value)
    }

    /// Reads the value of a slot for an instruction that uses it.
    fn datum(&mut self, slot: &Slot) -> Step<Datum> {
        let value = self.peek(slot)?;
        if slot.requires.is_some() {
            self.check_use(slot.requires, &value)?;
        }
        Ok(value)
    }

    fn peek(&mut self, slot: &Slot) -> Step<Datum> {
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
            // The handle adds only confidentiality to what it leads to.
            datum.label = self.passed_through(&current.label, &datum.label)?;
        }
        self.operand(&datum.label)?;
        Ok(datum)
    }

    /// Like `datum()`, except that it borrows a value that cannot change.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn datum_ref<'f>(&mut self, slot: &'f Slot) -> Step<Cow<'f, Datum>> {
        if slot.mutable.is_some() || slot.requires.is_some() {
            return self.datum(slot).map(Cow::Owned);
        }
        self.operand(&slot.datum.label)?;
        Ok(Cow::Borrowed(&slot.datum))
    }

    /// Reads an operand. Stops a computation of a view whose input failed
    /// (VIEW-80).
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn arg_ref<'f>(&mut self, frame: &'f Frame<'_>, id: ValueId) -> Step<Cow<'f, Datum>> {
        let value = self.datum_ref(frame.slot(id)?)?;
        self.available(&value)?;
        Ok(value)
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn arg(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<Datum> {
        self.arg_ref(frame, id).map(Cow::into_owned)
    }

    /// Stops a computation of a view whose input has no value (VIEW-80).
    fn available(&self, value: &Datum) -> Step<()> {
        if self.isolated
            && let Some(reason) = value.gap()
        {
            return Err(Failure::gap(reason));
        }
        Ok(())
    }

    /// Stops at a value of another instance that has none. A view goes on with
    /// the parts that have one. Nothing else runs on a value of which a part
    /// is missing (VIEW-84), since a comparison would answer for that part.
    fn whole(&mut self, value: &Datum, name: Option<&Text>) -> Step<()> {
        if matches!(*value.value, Value::Reason(_)) {
            self.available(value)?;
        } else if self.isolated || value.first_gap().is_none() {
            return Ok(());
        }
        let label = value.joined_label(self.labels)?;
        self.use_read_label(&label)?;
        if self.handler.is_some() && value.reason() == Some(UnavailableReason::Error) {
            return Err(Self::failed_member(name));
        }
        Err(Failure::read_refused())
    }

    /// Reads both operands in instruction order before any control observation.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn pair(&mut self, frame: &Frame<'_>, left: ValueId, right: ValueId) -> Step<(Datum, Datum)> {
        let (left, right) = self.pair_ref(frame, left, right)?;
        Ok((left.into_owned(), right.into_owned()))
    }

    /// Reads both operands without copying immutable values. A failure on the
    /// right takes precedence over a value still loading on the left (VIEW-80).
    fn pair_ref<'f>(
        &mut self,
        frame: &'f Frame<'_>,
        left: ValueId,
        right: ValueId,
    ) -> Step<(Cow<'f, Datum>, Cow<'f, Datum>)> {
        let left = self.arg_ref(frame, left);
        if left.as_ref().is_err_and(Failure::waits) {
            self.arg_ref(frame, right)?;
        }
        Ok((left?, self.arg_ref(frame, right)?))
    }

    /// Reads operands in instruction order. An operand that failed ranks before
    /// an earlier one that can still arrive (VIEW-80).
    fn each(
        &mut self,
        ids: &[ValueId],
        mut read: impl FnMut(&mut Self, ValueId) -> Step<Datum>,
    ) -> Step<Vec<Datum>> {
        let mut waits = None;
        let values = try_map(ids, |&id| {
            read(self, id).or_else(|failure| -> Step<Datum> {
                waits.get_or_insert(failure.waiting()?);
                Ok(Datum::new(Value::Undefined, self.labels.public()))
            })
        })?;
        waits.map_or(Ok(values), Err)
    }

    /// Includes a potentially faulting operand in the control label.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn branch_arg<'f>(&mut self, frame: &'f Frame<'_>, id: ValueId) -> Step<Cow<'f, Datum>> {
        let value = self.arg_ref(frame, id)?;
        self.branch_on()?;
        Ok(value)
    }

    fn args(&mut self, frame: &Frame<'_>, ids: &[ValueId]) -> Step<Vec<Datum>> {
        self.each(ids, |vm, id| vm.arg(frame, id))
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
        self.each(ids, |vm, id| vm.part(frame, id))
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
        let mut shape = self.operands.clone();
        let members = read(self)?;
        if !shape.is_empty() {
            self.labels.certify_together(&mut shape, &self.operands)?;
            self.operands = shape;
        }
        Ok(members)
    }

    /// Reads the key and the value that an operation adds to a map, as
    /// [`pair`](Self::pair) and [`added`](Self::added) do.
    fn entry(&mut self, frame: &Frame<'_>, key: ValueId, value: ValueId) -> Step<(Datum, Datum)> {
        let key = self.arg(frame, key);
        if key.as_ref().is_err_and(Failure::waits) {
            self.arg(frame, value)?;
        }
        Ok((key?, self.added(|vm| vm.part(frame, value))?))
    }

    fn frozen_arg(&mut self, frame: &Frame<'_>, id: ValueId) -> Step<Datum> {
        let value = self.arg(frame, id)?;
        let mutable = value.has_aliases();
        let value = self.freeze(value, 0)?;
        // A collection inside this value can have become unavailable since the
        // value was made.
        if self.isolated && mutable && value.first_gap().is_some() {
            self.inspect(&value, false)?;
        }
        Ok(value)
    }

    fn frozen_args(&mut self, frame: &Frame<'_>, ids: &[ValueId]) -> Step<Vec<Datum>> {
        self.each(ids, |vm, id| vm.frozen_arg(frame, id))
    }

    /// Reads a value that a block, a variable or a result receives.
    fn transfer(&mut self, slot: &Slot) -> Step<Slot> {
        let joined;
        let mut label = &slot.datum.label;
        if let Some(cell) = &slot.mutable {
            joined = self.passed_through(&cell.borrow().datum.label, label)?;
            label = &joined;
        }
        self.operand(label)?;
        let label = self.labels.passed_on(&[label], LedBy::Data(&self.branch))?;
        Ok(Slot {
            datum: slot.datum.with_label(label),
            mutable: slot.mutable.clone(),
            scan_item: slot.scan_item,
            requires: slot.requires,
        })
    }

    /// Reads the values that a block or a function starts with. `body` is what
    /// runs with them, so that its results fit behind them without a move.
    fn branch_arguments(
        &mut self,
        frame: &Frame<'_>,
        ids: &[ValueId],
        body: Option<&Block>,
    ) -> Step<Vec<Slot>> {
        // A long body can end early, and many of them can be open at once.
        const ROOM: usize = 64;
        let room = body.map_or(0, |body| body.instructions.len().min(ROOM));
        let mut slots = self.spare_slots.pop().unwrap_or_default();
        slots.reserve(ids.len() + room);
        for &id in ids {
            slots.push(self.transfer(frame.slot(id)?)?);
        }
        Ok(slots)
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

    /// Lets an event pay for reading the text or bytes that it carries.
    /// Returns the unused allowance for that input.
    fn parses(&mut self, input: &Datum) -> u64 {
        let allowed = self.input.allowed(input);
        let paid = self.input.spend(input, InputFuel::reading(&input.value));
        self.fuel = Fuel::new(self.fuel.remaining().saturating_add(paid));
        allowed - paid
    }

    /// Bounds value walks and charges for a deep observation before inspecting children.
    fn inspect(&mut self, value: &Datum, storing: bool) -> Step<()> {
        self.inspect_each(&[value], storing)
    }

    /// Inspects `values` in order. A part that failed ranks before one that can
    /// still arrive (VIEW-80).
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn inspect_each(&mut self, values: &[&Datum], storing: bool) -> Step<()> {
        let mut waits = None;
        let mut roots = values.iter().map(|&value| (value, 0));
        let mut stack = Vec::new();
        while let Some((value, depth)) = stack.pop().or_else(|| roots.next()) {
            self.operand(&value.label)?;
            self.branch_on()?;
            if self.isolated
                && let Some(reason) = value.gap()
            {
                waits = Some(Failure::gap(reason).waiting()?);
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
                stack.push((child, depth + 1));
            }
        }
        waits.map_or(Ok(()), Err)
    }

    /// Refuses to put `child` into another value. What is nested in it decided
    /// its depth. Inspect the parts held when the height was recorded. The live
    /// array may since have lost the element that decided that height.
    #[cold]
    fn too_deep(&mut self, child: &Datum) -> Step<()> {
        if !self.fuel_label.is_empty() {
            let seen = self.labels.computed(&self.fuel_label);
            self.operand(&seen)?;
        }
        self.inspect(child, false)?;
        Err(Failure::value_depth())
    }

    fn allocate_value(&mut self, value: &Value) -> Step<()> {
        if let Some(child) = value.children().find(|child| !child.fits_child()) {
            return self.too_deep(child);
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
        if mutable {
            return self.new_slot(Datum::new(value, label), true);
        }
        let place = match value {
            Value::Undefined => 0,
            Value::Bool(answer) => 1 + usize::from(answer),
            _ => return Ok(Slot::immutable(Datum::new(value, label))),
        };
        let value = self.simple[place].get_or_insert_with(|| Rc::new(value));
        Ok(Slot::immutable(Datum::leaf(value.clone(), label)))
    }

    /// Publishes a computed value after the common depth and allocation checks.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn immutable_result(&mut self, value: Value) -> Step<Option<Slot>> {
        self.result(value, false).map(Some)
    }

    /// Name the member that failed without disclosing its provider's error.
    fn failed_member(name: Option<&Text>) -> Failure {
        let mut message: Vec<u16> = "The value \"".encode_utf16().collect();
        message.extend(name.map(Text::to_utf16).unwrap_or_default());
        message.extend("\" of another instance is not available.".encode_utf16());
        RunFault::FailedAssertion(Text::from_utf16(&message)).into()
    }

    /// Reads a member that has no value. One that its provider failed to
    /// supply, or that can still arrive, makes only the expression around it in
    /// a view unavailable (VIEW-80). An event is refused by the name of a member
    /// that its provider failed to supply (VIEW-84). In any other run, such as a
    /// rule, and for any other reason it ends the read. Each carries the label of
    /// the reason (VIEW-83).
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn missing_member(
        &mut self,
        status: Option<&Datum>,
        name: Option<&Text>,
    ) -> Step<Option<Slot>> {
        if let Some(status) = status {
            self.use_label(&status.label)?;
            let reason = status.reason();
            if self.isolated
                && let Some(gap @ (UnavailableReason::Error | UnavailableReason::Syncing)) = reason
            {
                return self.immutable_result(Value::Reason(gap));
            }
            if reason == Some(UnavailableReason::Error) && self.handler.is_some() {
                return Err(Self::failed_member(name));
            }
        }
        // The host gives a missing and an unreadable member the same status.
        if self.handler.is_some()
            && status.is_none_or(|s| {
                matches!(
                    *s.value,
                    Value::Bool(true) | Value::Reason(UnavailableReason::Refused)
                )
            })
        {
            return Err(RunFault::MissingRow.into());
        }
        Err(Failure::read_refused())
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

    /// Gives back a component of an operand, such as a field or an element.
    fn select(&mut self, value: &Datum) -> Step<Option<Slot>> {
        let mut slot = Slot::of(value.clone());
        // What the value's own label says did not lead to the choice.
        let led_by = self.led_by()?;
        let label = self.datum_ref(&slot)?.label.clone();
        let led_by = LedBy::Data(&led_by);
        slot.datum.label = self.labels.passed_on(&[&label], led_by)?;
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
        // A failed instruction leaves a reason in place of a collection.
        if matches!(*value.value, Value::Reason(_)) {
            return Ok(Datum::new((*value.value).clone(), value.label));
        }
        if depth >= MAX_DEPTH {
            return Err(Failure::value_depth());
        }
        self.map_children(value, |vm, child| vm.freeze(child, depth + 1))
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

    fn map_children(
        &mut self,
        value: Datum,
        mut visit: impl FnMut(&mut Self, Datum) -> Step<Datum>,
    ) -> Step<Datum> {
        self.charge(value.children().count() as u64)?;
        let mut data = (*value.value).clone();
        data.visit_children_mut(|child| {
            *child = visit(self, child.clone())?;
            Ok(())
        })?;
        self.allocate_value(&data)?;
        let mut snapshot = Datum::new(data, value.label);
        snapshot.query_cursor = value.query_cursor;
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
            pending.extend(value.children().cloned());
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
        dependencies: Observed,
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
        let mut result = self.evaluate(function, args, calls)?;
        if !dependencies.is_empty() {
            let label = self.labels.computed(&dependencies);
            self.operand(&label)?;
            result.label = self.passed(&result.label)?;
        }
        if let Some((identity, inputs)) = transform {
            result.label = self.labels.transformed(&result.label, &inputs, &identity)?;
            // The computation cannot authorize caller control flow or its work observation.
            result = self.with_branch(result)?;
        }
        if let Some(bound) = self.environment.result_bound(function, self.labels)
            && result.label == bound
            && !self.fuel_label.is_empty()
            && self.labels.computed(&self.fuel_label) == bound
        {
            self.shared = Some((function, bound));
        }
        Ok(result)
    }

    #[cfg(target_arch = "wasm32")]
    fn evaluate(&mut self, function: FunctionId, args: Vec<Slot>, calls: usize) -> Step<Datum> {
        self.compute(function, args, calls)
    }

    fn compute(&mut self, function: FunctionId, args: Vec<Slot>, calls: usize) -> Step<Datum> {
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
        let locals =
            (!def.locals.is_empty()).then(|| Rc::new(RefCell::new(vec![None; def.locals.len()])));
        let mut root = Frame::new(function, &def.body, locals, 0, args)?;
        root.view = self.isolated && calls == self.environment.depth;
        let handed = self.handed.take();
        let caller = self.place.take();
        let mut stack = self.spare_stacks.pop().unwrap_or_default();
        stack.push(root);
        #[cfg(not(target_arch = "wasm32"))]
        let mut prefix = if let Some(project) = self.projection.take() {
            let entry = self.branch.clone();
            if entry.is_empty() {
                return Err(Failure::invalid_plan());
            }
            let fuel = self.fuel.remaining();
            project.resume(self, &mut stack[0])?;
            (stack[0].next == 0).then_some((project, entry, fuel))
        } else {
            None
        };
        let caller_start = std::mem::replace(&mut self.path_start, self.path.len());
        let result = loop {
            let step = self.run(
                function,
                &mut stack,
                calls,
                caller,
                handed.as_ref(),
                #[cfg(not(target_arch = "wasm32"))]
                &mut prefix,
            );
            match step {
                Err(failure) if stack.first().is_some_and(|root| root.view) => {
                    if let Err(failure) = self.isolate(&mut stack, failure) {
                        break Err(failure);
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        prefix = None;
                    }
                }
                step => break step,
            }
        };
        self.path.truncate(self.path_start);
        self.path_start = caller_start;
        self.leave(&mut stack, 0);
        self.spare_stacks.push(stack);
        result
    }

    /// Runs until the function returns or an instruction fails.
    fn run(
        &mut self,
        function: FunctionId,
        stack: &mut Vec<Frame<'p>>,
        calls: usize,
        caller: Option<[u8; 32]>,
        handed: Option<&Handed>,
        #[cfg(not(target_arch = "wasm32"))] prefix: &mut Option<(Projection, Observed, u64)>,
    ) -> Step<Datum> {
        loop {
            self.operands = Observed::default();
            self.charge(1)?;
            let top = stack.last_mut().ok_or_else(Failure::invalid_plan)?;
            if let Some(instruction) = top.block.instructions.get(top.next) {
                let pc = top.next as u32;
                top.next += 1;
                let mut resumed = None;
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
                    Operation::Loop { initial, body } => {
                        match self.search(top, instruction)? {
                            Searched::Runs => {}
                            Searched::Resumes(inputs) => resumed = Some(inputs),
                            Searched::Done => continue,
                        }
                        Some((0, body.as_ref(), initial))
                    }
                    _ => None,
                };
                if let Some((arm, body, inputs)) = nested {
                    let args = match resumed {
                        Some(args) => args,
                        None => self.branch_arguments(top, inputs, Some(body))?,
                    };
                    if matches!(instruction.operation, Operation::Loop { .. }) {
                        self.charge(1)?;
                    }
                    let around = self.path_start + 2 * top.depth;
                    let locals = top.locals.clone();
                    let child = Frame::new(function, body, locals, top.depth + 1, args)?;
                    if stack.len() + calls >= MAX_FRAMES {
                        return Err(Failure(Box::new(FailureKind::Bound(
                            Limit::CallDepth,
                            MAX_FRAMES as u64,
                        ))));
                    }
                    self.charge(1)?;
                    self.path.truncate(around);
                    self.path.extend([pc, arm]);
                    stack.push(child);
                    continue;
                }
                if let (Some(handed), Operation::RecordNew { fields }) =
                    (handed, &instruction.operation)
                    && top.depth == 0
                    && top.next == top.block.instructions.len()
                {
                    self.charge(fields.len() as u64)?;
                    // The copies replace the values this function allocated.
                    self.allocated = 0;
                    let reached = top.reached.clone();
                    let values = try_map(fields, |entry| self.hand_over(top.slot(entry.value)?))?;
                    handed.0.replace((values, reached));
                    return Ok(Datum::new(Value::Undefined, self.operation_label()?));
                }
                if let Some(caller) = caller
                    && match &instruction.operation {
                        Operation::RowCreate { .. } => true,
                        Operation::Call { function, .. } => {
                            let callee = &self.plan.functions[function.0 as usize];
                            !callee.effects.creates.is_empty()
                        }
                        _ => false,
                    }
                {
                    self.place = self.place(caller, stack);
                }
                let top = stack.last_mut().ok_or_else(Failure::invalid_plan)?;
                let output = if let Operation::Call {
                    function: callee,
                    arguments,
                } = &instruction.operation
                {
                    let body = self.plan.functions.get(callee.0 as usize);
                    let inputs =
                        self.branch_arguments(top, arguments, body.map(|callee| &callee.body))?;
                    if self.isolated && instruction.result.is_none() {
                        self.branch_on()?;
                    }
                    // A call that does not run has the first-ranked reason of all its
                    // inputs, also of one that the function would ask about.
                    let mut first: Option<Failure> = None;
                    let mut runs = true;
                    for (index, input) in inputs.iter().enumerate() {
                        if let Err(failure) = self.available(&input.datum) {
                            runs = runs && self.guards(*callee, index)?;
                            if first.as_ref().is_none_or(|f| f.waits() && !failure.waits()) {
                                first = Some(failure);
                            }
                        }
                    }
                    if let Some(failure) = first.filter(|_| !runs) {
                        return Err(failure);
                    }
                    let dependencies = self.operands.clone();
                    Some(Slot::of(self.nested_call(
                        *callee,
                        inputs,
                        calls + 1,
                        dependencies,
                    )?))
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
                let mut args = self.branch_arguments(top, &target.arguments, None)?;
                let at = stack
                    .len()
                    .checked_sub(target.depth as usize + 1)
                    .ok_or_else(Failure::invalid_plan)?;
                if target.kind == BranchKind::Continue {
                    self.charge(2)?;
                    self.leave(stack, at + 1);
                    stack[at].next = 0;
                    self.reuse(std::mem::replace(&mut stack[at].slots, args));
                    continue;
                }
                let output = args.drain(..).next();
                self.reuse(args);
                (at, output)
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
                        let output = match value {
                            Some(value) => Some(self.transfer(top.slot(*value)?)?),
                            None => None,
                        };
                        (
                            if matches!(exit, Exit::Return { .. }) {
                                0
                            } else {
                                stack.len() - 1
                            },
                            output,
                        )
                    }
                    _ => return Err(Failure::invalid_plan()),
                }
            };
            if leave == 0 && stack[0].view {
                self.reached = if stack.len() > 1 {
                    (!self.branch.is_empty()).then(|| self.labels.computed(&self.branch))
                } else {
                    stack[0].reached.clone()
                };
            }
            self.leave(stack, leave);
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

    /// Adds the result to the frame's slots.
    fn publish(&mut self, frame: &mut Frame<'_>, output: Option<Slot>) -> Step<()> {
        let instruction = &frame.block.instructions[frame.next - 1];
        if instruction.operation.merges_values() && frame.unconditional() {
            frame.control_dependent = instruction.operation.may_exit_function();
        }
        if instruction.result.is_some() {
            let slot = match output {
                Some(slot) => slot,
                None => self.result(Value::Undefined, false)?,
            };
            frame.slots.push(slot);
        }
        let public = self.labels.public();
        if frame.view
            && self.labels.computed(&self.branch) != public
            && self.can_end(frame.function, instruction)?
        {
            frame.reached = Some(self.labels.computed(&self.branch));
        }
        Ok(())
    }

    /// Gives the values of a row the label of what decided that the function
    /// gives them. Without a value, they would show that decision.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn reached(&mut self, value: Datum, label: &TimedLabel) -> Step<Datum> {
        match &*value.value {
            Value::Array(_) => self.map_children(value, |vm, row| vm.reached(row, label)),
            Value::Record(_) => self.map_children(value, |vm, mut column| {
                column.label = vm.labels.observe(&column.label, label)?;
                Ok(column)
            }),
            _ => Ok(value),
        }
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
        let mut branch = self.branch.clone();
        if branch.is_empty() {
            branch = self.labels.observed_public();
        }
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
        // The observation above includes the reason's label. Preserve a wait
        // across the nested call. A refused read still stops the view.
        if self.isolated
            && matches!(result, Err(crate::Refusal::Unavailable))
            && let Some(outcome) = counters.unavailable
        {
            return Err(Failure::nested(&outcome.reason));
        }
        let output = result.map_err(|e| match e {
            crate::Refusal::Limit => match counters.limit {
                Some((Limit::Fuel, _)) => RunFault::FuelExhausted.into(),
                Some((limit, value)) => Failure(Box::new(FailureKind::Bound(limit, value))),
                None => Failure::limit(),
            },
            crate::Refusal::Unavailable if self.isolated => Failure::read_refused(),
            error => Failure::from(error),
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

#[test]
fn a_nested_query_keeps_its_wait_but_a_denied_read_stops_the_view() {
    use crate::availability::Reason;

    for wait in [UnavailableReason::Pending, UnavailableReason::Syncing] {
        assert_eq!(Failure::nested(&Reason::from(wait)).reason(), Some(wait));
    }
    assert_eq!(Failure::nested(&Reason::Refused).reason(), None);
}
