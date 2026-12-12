//! Values, snapshot access, and atomic execution of verifier-issued functions.

mod machine;
mod observe;
pub use observe::{Projected, Visible, VisibleRun};
pub(crate) mod numeric;

commonfabric_core_oplib::select_build! {
    browser {
        mod rows;
        pub use rows::RowTable;
    }
    full {
        #[cfg(test)]
        mod rows;
        type RowTable<V> = BTreeMap<RowKey, V>;
    }
}

mod value;
mod world;
pub(crate) use machine::{ExecutionOrigin, execute};
pub use value::{Datum, Reference, RowKey, Value};
pub use world::*;

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::TimedLabel;
use std::collections::BTreeMap;

/// Read observations used to rebase optimistic events.
#[derive(Default, Clone, Debug, Eq, PartialEq)]
pub struct Observations {
    pub rows: PlanKeys<RowKey>,
    pub fields: PlanTable<(RowKey, FieldId), Datum>,
    pub scans: PlanKeys<RelationId>,
    pub allocations: BTreeMap<Id, (SiteId, u64)>,
}

#[derive(Default)]
struct Overlay {
    staged: Vec<Staged>,
    rows: RowTable<Option<Row>>,
    reads: Observations,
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
    pub observations: Observations,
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
