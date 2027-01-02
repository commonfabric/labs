//! Values, snapshot access, and atomic execution of verifier-issued functions.

#[cfg(not(target_arch = "wasm32"))]
mod invocation;
mod keyed;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use keyed::ProviderIndexes;
pub use keyed::{KeyRange, Seek, SeekResult};
pub use lent::{Lent, Requirement, Unmet};
mod lent;
mod machine;
mod membership;
pub use membership::{MemberSnapshot, MemberSubject, SpaceMember};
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
        pub(crate) type RowTable<V> = std::collections::BTreeMap<RowKey, V>;
    }
}

// Membership only. The index accepts unsorted insertions and never supplies
// the order in which values or their labels are visited.
#[cfg(target_arch = "wasm32")]
pub(crate) use commonfabric_core_kernel::index::Seen;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use std::collections::BTreeSet as Seen;

pub mod collaborative;
#[cfg(not(target_arch = "wasm32"))]
mod together;
#[cfg(not(target_arch = "wasm32"))]
pub use together::{Together, admit_calls, caused_by};
mod value;
mod withheld;
mod world;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use machine::Projection;
#[cfg(not(target_arch = "wasm32"))]
pub use machine::{CallCounts, RepeatedCalls};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct DisplayReads {
    pub slots: Vec<bool>,
    pub display: commonfabric_core_kernel::Clearance,
}
pub use commonfabric_core_kernel::links::direct_event;
pub(crate) use commonfabric_core_kernel::links::is_direct_event;
pub(crate) use machine::{ExecutionOrigin, Handed, KnownWrites, Positions, QueryInputs, execute};
pub(crate) use value::ScanRows;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use value::join_nested_labels;

pub use commonfabric_core_oplib::collections::MAX_MEDIA_TYPE;
pub use value::{Datum, Reference, RowKey, Value, file_evidence};
pub use withheld::{Source as WithheldSource, Withheld};
pub use world::*;

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::TimedLabel;
pub use commonfabric_core_store::schema::outcome::Limit;
use commonfabric_core_store::schema::projection::Creation;

/// Base instruction budget for an ordinary verb. A host can pass a tighter
/// budget for a rule or a bounded subrun.
pub const HANDLER_BASE_FUEL: u64 = 1_000_000;

/// CORE-111 upper bound on additional work to store or parse each admitted
/// payload byte.
/// Binary costs one unit per byte. A two-byte UTF-16 code unit costs at most
/// three units in the storage key, including an unpaired surrogate.
pub const HANDLER_FUEL_PER_BYTE: u64 = 2;

/// Read observations used to rebase optimistic events.
#[derive(Default, Clone, Debug, Eq, PartialEq)]
pub struct Observations {
    pub rows: PlanKeys<RowKey>,
    pub fields: PlanTable<(RowKey, FieldId), Datum>,
    pub ranges: Vec<KeyRange>,
    pub scans: PlanKeys<RelationId>,
    pub allocations: PlanTable<Id, Creation>,
    /// The instances whose exports the run read. The value says whether none
    /// of these exports had a confidentiality of its own where it is declared.
    pub members: PlanTable<Id, bool>,
    /// The instances that references in fields named.
    pub instances: PlanTable<(RowKey, FieldId), Id>,
    /// Whether the run read who belongs to its own space.
    pub people: bool,
    /// Whether the handler read the event clock on the path it took.
    pub time: bool,
    /// A prediction reached a scan or seek without its complete input.
    pub missing_list: bool,
    /// Whether the run read anything else that its own space stores. Every
    /// read counts, except those that the machine knows to be something else.
    pub stored: bool,
}

struct TextBinding {
    // Keep the allocation live while its address identifies this binding.
    _value: std::rc::Rc<Value>,
    source: collaborative::Address,
    write: collaborative::TextWrite,
}

struct PositionBinding {
    source: collaborative::Address,
    version: u64,
}

#[derive(Default)]
struct Overlay {
    text_values: std::collections::HashMap<*const Value, TextBinding>,
    // A clear shadows the snapshot until the next assignment to this field.
    staged_positions: std::collections::HashMap<(RelationId, Id, FieldId), Option<PositionBinding>>,
    fetched_order: RowTable<u64>,
    fetched: RowTable<Row>,
    local_indexes: keyed::Indexes,
    seeks: keyed::Updates,
    staged: Vec<Staged>,
    rows: RowTable<Option<Row>>,
    reads: Observations,
}

impl Observations {
    /// Merges reads from a nested evaluation without adopting its allocations.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn extend_reads(&mut self, other: Self) -> PlanTable<Id, Creation> {
        self.rows.extend(other.rows);
        self.fields.extend(other.fields);
        self.ranges.extend(other.ranges);
        self.scans.extend(other.scans);
        for (instance, plain) in other.members {
            self.read_member(instance, plain);
        }
        self.instances.extend(other.instances);
        self.people |= other.people;
        self.time |= other.time;
        self.missing_list |= other.missing_list;
        self.stored |= other.stored;
        other.allocations
    }

    fn read_member(&mut self, instance: Id, plain: bool) {
        *self.members.entry(instance).or_insert(true) &= plain;
    }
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
    FailedAssertion(Text),
    ReadRefused,
    WriteRefused(InstructionSite),
    PolicyUnavailable,
}

impl RunFault {
    /// Reports whether the function's own data caused the fault. A bound that
    /// was reached, a refused read and an invalid plan have other causes.
    pub(crate) fn is_computation(&self) -> bool {
        matches!(
            self,
            Self::FailedAssertion(_)
                | Self::DivisionByZero
                | Self::IntegerOverflow
                | Self::Range
                | Self::Syntax
        )
    }
}

/// A raw result, accessible to trusted differential tests and replay tools.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Run {
    /// Control dependencies at the end of the handler (CALL-15).
    pub branch_label: TimedLabel,
    pub result: Result<Datum, FaultObservation>,
    pub changes: Vec<Staged>,
    pub observations: Observations,
    pub fuel_used: u64,
    pub fuel_label: TimedLabel,
    /// The bound a fuel or resource fault reached, where the run knows it.
    /// It is delivered under the fault's label.
    pub bound: Option<(Limit, u64)>,
}

/// A fault and the label governing its delivery.
#[derive(Clone, Eq, PartialEq)]
pub struct FaultObservation {
    #[cfg(not(target_arch = "wasm32"))]
    pub reason: Option<commonfabric_core_store::schema::outcome::Reason>,
    pub fault: RunFault,
    pub label: TimedLabel,
}

impl std::fmt::Debug for FaultObservation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut observation = f.debug_struct("FaultObservation");
        observation
            .field("fault", &self.fault)
            .field("label", &self.label);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(reason) = &self.reason {
            observation.field("reason", reason);
        }
        observation.finish()
    }
}

/// A kernel lookup or join failed. The caller must refuse the entire run.
pub type PolicyError = commonfabric_core_kernel::KernelFault;

/// Returns the single field updated by a local setter handler, if any.
pub fn setter_field(plan: &ExecutablePlan, handler: HandlerId) -> Option<FieldId> {
    let definition = plan.handlers.get(&handler)?;
    let body = &plan.functions.get(definition.function.0 as usize)?.body;
    body.instructions
        .iter()
        .find_map(|inst| match inst.operation {
            Operation::RowSet { field, .. } => Some(field),
            Operation::FieldSet { reference, .. } => {
                let input = definition.state.get(&ParameterId(reference.0))?;
                match plan.types.get(plan.inputs.get(input)?.ty.0 as usize)? {
                    TypeDef::Reference {
                        kind: RefKind::Writable { field, .. },
                    } => Some(*field),
                    _ => None,
                }
            }
            _ => None,
        })
}
