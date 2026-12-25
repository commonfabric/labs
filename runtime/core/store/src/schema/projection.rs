//! Edits over either decoded wire fields or executable view fields.
use commonfabric_core_ir::{
    identity::Id,
    plan::{PlanTable, RelationId, SiteId, UnavailableReason},
};
use commonfabric_core_kernel::Label;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit<Field> {
    Existence(Label),
    /// Why the list has no rows, or that it has rows again (VIEW-79).
    Reason(Option<UnavailableReason>),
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

/// Where a run created a row: the plan, and the calls and the arms that led to
/// the instruction. The server compares the place that a session predicted with
/// the one of its own run (CLIENT-46).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Place(u64);

impl Place {
    /// Tells a number that holds a place from a plain ordinal.
    const MARK: u64 = 1 << 63;
    /// The bits that are left for the ordinal beside a place.
    const ORDINAL: u64 = (1 << 24) - 1;

    /// Takes the place from a digest of what led to it.
    pub fn new(digest: [u8; 32]) -> Self {
        let [a, b, c, d, e, f, g, h, ..] = digest;
        let bits = u64::from_le_bytes([a, b, c, d, e, f, g, h]);
        Self(bits & !Self::ORDINAL | Self::MARK)
    }

    /// Writes an ordinal and its place as one number. An ordinal that needs
    /// more bits stands alone, and its row cannot be named by its place.
    pub fn join(place: Option<Self>, ordinal: u64) -> u64 {
        match place {
            Some(Self(bits)) if ordinal <= Self::ORDINAL => bits | ordinal,
            _ => ordinal,
        }
    }

    pub fn split(number: u64) -> (Option<Self>, u64) {
        if number & Self::MARK == 0 {
            (None, number)
        } else {
            (Some(Self(number & !Self::ORDINAL)), number & Self::ORDINAL)
        }
    }
}

/// How a run came to create a row or an instance.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Creation {
    pub site: SiteId,
    /// Counts what the run created at the site before.
    pub ordinal: u64,
    /// Absent if the instruction does not tell what it created apart, as in a
    /// loop, whose passes share their instructions.
    pub place: Option<Place>,
}

/// Identifies a row allocated by an earlier gesture in this session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AllocationCause {
    pub event: Vec<u8>,
    pub creation: Creation,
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
