//! Edits over either decoded wire fields or executable view fields.
use commonfabric_core_ir::{
    identity::Id,
    plan::{PlanTable, RelationId, UnavailableReason},
};
use commonfabric_core_kernel::Label;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit<Field> {
    Existence(Label),
    Remove(Id),
    Place {
        id: Id,
        at: u32,
    },
    Update {
        support: Option<RelationId>,
        id: Id,
        label: Option<Label>,
        fields: PlanTable<u32, Option<Field>>,
    },
}

/// Identifies a row allocated by an earlier gesture in this session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllocationCause {
    pub event: Vec<u8>,
    pub site: commonfabric_core_ir::plan::SiteId,
    pub ordinal: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub wrapped: bool,
    /// Why the column has no value. It then has one label and no `value`.
    pub reason: Option<UnavailableReason>,
    pub value: Option<super::Value>,
    pub labels: Vec<Label>,
    pub references: PlanTable<[u8; 32], RelationId>,
}
