//! Spec-based execution of the structured plan function representation.

mod library;
mod machine;
mod numeric;
mod observe;
mod value;
mod world;

pub use commonfabric_core_ir::plan::EventOrigin;
pub use library::LibraryOp;
pub use observe::{Projected, Visible, VisibleRun};
pub use value::{Datum, Reference, RowKey, Value};
pub use world::*;

use std::collections::BTreeMap;

use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::{Clearance, LabelDictionary, TimedLabel};

/// Authenticated inputs and the execution profile used for one run.
pub struct Environment<'a> {
    pub origin: EventOrigin,
    /// RULING-PENDING(LABEL-112) Names who wrote a delegate's event.
    pub delegate: Option<&'a str>,
    pub world: &'a World,
    pub clearance: &'a Clearance,
    pub reader: Option<&'a dyn SnapshotReader>,
    pub library: &'a BTreeMap<LibraryOpId, LibraryOp>,
    pub identity: &'a SpaceIdentity,
    pub ingress: u64,
}

/// An execution fault with a fixed code and, where applicable, diagnostic data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RunFault {
    FuelExhausted,
    CallDepth,
    ResourceLimit,
    InvalidPlan,
    InvalidValue,
    UnknownLibraryOperation,
    Range,
    Syntax,
    DivisionByZero,
    IntegerOverflow,
    MissingRow,
    NullInStoredValue,
    FailedAssertion(Text),
    ReadRefused,
    WriteRefused(InstructionSite),
    PolicyUnavailable,
}

/// A raw result, accessible to trusted differential tests and replay tools.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Run {
    pub result: Result<Datum, FaultObservation>,
    pub changes: Vec<Staged>,
    pub fuel_used: u64,
    pub fuel_label: TimedLabel,
}

/// A fault and the label governing its delivery.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FaultObservation {
    pub fault: RunFault,
    pub label: TimedLabel,
}

/// A kernel lookup or join failed. The caller must refuse the entire run.
pub type PolicyError = commonfabric_core_kernel::KernelFault;

/// Runs a function of the executable plan and stages its observations.
pub fn interpret(
    plan: &ExecutablePlan,
    function: FunctionId,
    arguments: Vec<Datum>,
    environment: &Environment<'_>,
    labels: &mut LabelDictionary,
    budget: u64,
) -> Result<Run, PolicyError> {
    machine::execute(
        plan,
        function,
        arguments,
        environment,
        labels,
        budget,
        false,
    )
}

/// Evaluates a verified query against the supplied snapshot and viewer.
pub fn interpret_query(
    plan: &ExecutablePlan,
    query: QueryId,
    arguments: Vec<Datum>,
    environment: &Environment<'_>,
    labels: &mut LabelDictionary,
    budget: u64,
) -> Result<Run, PolicyError> {
    machine::execute(
        plan,
        machine::Entry::Query(query),
        arguments,
        environment,
        labels,
        budget,
        false,
    )
}

/// Runs a handler with arguments in its verified signature order.
pub fn interpret_handler(
    plan: &ExecutablePlan,
    handler: HandlerId,
    arguments: Vec<Datum>,
    environment: &Environment<'_>,
    labels: &mut LabelDictionary,
    budget: u64,
) -> Result<Run, PolicyError> {
    machine::execute(
        plan,
        machine::Entry::Handler(handler),
        arguments,
        environment,
        labels,
        budget,
        false,
    )
}

#[cfg(test)]
mod tests;
