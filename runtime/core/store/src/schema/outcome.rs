//! Portable receipts shared by the event log, the sequencer and CRAB.

use super::{Value, projection::Place};
#[cfg(any(feature = "server", feature = "client"))]
use serde::{Deserialize, Serialize};

/// Only the space and the caller's own partition can appear in a receipt.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub struct Positions {
    pub space: u64,
    pub user: Option<u64>,
}

/// An allocation made by one invocation (CALL-12).
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Deserialize))]
#[cfg_attr(feature = "server", serde(from = "StoredMinted"))]
pub struct Minted {
    pub site: [u8; 32],
    pub ordinal: u64,
    /// Only the event log holds the place. No outcome that is sent states it.
    pub place: Option<Place>,
    pub id: [u8; 32],
}

/// The log keeps an ordinal and its place in one number. A report that people
/// read states the ordinal alone.
#[cfg(feature = "server")]
#[derive(Serialize, Deserialize)]
struct StoredMinted {
    site: [u8; 32],
    ordinal: u64,
    id: [u8; 32],
}

#[cfg(feature = "server")]
impl From<StoredMinted> for Minted {
    fn from(stored: StoredMinted) -> Self {
        let (place, ordinal) = Place::split(stored.ordinal);
        Self {
            site: stored.site,
            ordinal,
            place,
            id: stored.id,
        }
    }
}

#[cfg(feature = "server")]
impl Serialize for Minted {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let ordinal = if serializer.is_human_readable() {
            self.ordinal
        } else {
            Place::join(self.place, self.ordinal)
        };
        StoredMinted {
            site: self.site,
            ordinal,
            id: self.id,
        }
        .serialize(serializer)
    }
}

/// A result has its own visibility, independent of the disposition.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub enum Shown<T> {
    Value(T),
    Withheld,
}

/// Stable CALL-14 class codes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
#[repr(u8)]
pub enum ReasonClass {
    Invalid = 0,
    NotFound = 1,
    Expired = 2,
    Dependency = 3,
    Handler = 4,
    Policy = 5,
    Guard = 6,
    Evidence = 7,
    Budget = 8,
    Unavailable = 9,
    StaleRender = 10,
}

impl ReasonClass {
    /// The static CALL-14 identifier used by text presentation surfaces.
    pub fn name(self) -> &'static str {
        match self {
            Self::Invalid => "invalid",
            Self::NotFound => "not-found",
            Self::Expired => "expired",
            Self::Dependency => "dependency",
            Self::Handler => "handler",
            Self::Policy => "policy",
            Self::Guard => "guard",
            Self::Evidence => "evidence",
            Self::Budget => "budget",
            Self::Unavailable => "unavailable",
            Self::StaleRender => "stale-render",
        }
    }
}

/// A commit check's site and label identifiers (LABEL-88).
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    any(feature = "server", feature = "client"),
    derive(Serialize, Deserialize)
)]
pub struct PolicyDetail {
    pub function: u32,
    pub instruction: u32,
    pub source: u32,
    pub destination: u32,
}

/// The bounds a `budget` reason can name (CALL-14). The codes are stable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    any(feature = "server", feature = "client"),
    derive(Serialize, Deserialize),
    serde(rename_all = "kebab-case")
)]
#[repr(u8)]
pub enum Limit {
    /// Bytes of one event's arguments and evidence.
    EventBytes = 0,
    /// Fuel of one handler run or one read.
    Fuel = 1,
    /// Database pages one commit may change.
    CommitPages = 2,
    /// Elements of one array value.
    Elements = 3,
    /// Bytes of the values one run may hold.
    ValueBytes = 4,
    /// Rows one read or handler may load from a relation without an index.
    Rows = 5,
    /// Hops of an event that a rule or another space produced (SERVER-27).
    Hops = 6,
    CallDepth = 7,
    ValueDepth = 8,
}

impl Limit {
    pub const ALL: [Self; 9] = [
        Self::EventBytes,
        Self::Fuel,
        Self::CommitPages,
        Self::Elements,
        Self::ValueBytes,
        Self::Rows,
        Self::Hops,
        Self::CallDepth,
        Self::ValueDepth,
    ];

    /// The static identifier used by text presentation surfaces.
    pub fn name(self) -> &'static str {
        match self {
            Self::EventBytes => "event-bytes",
            Self::Fuel => "fuel",
            Self::CommitPages => "commit-pages",
            Self::Elements => "elements",
            Self::ValueBytes => "value-bytes",
            Self::Rows => "rows",
            Self::Hops => "hops",
            Self::CallDepth => "call-depth",
            Self::ValueDepth => "value-depth",
        }
    }
}

/// Optional observations permitted for the corresponding class.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(
    any(feature = "server", feature = "client"),
    derive(Serialize, Deserialize)
)]
pub enum Detail {
    Position(u32),
    Window(u64),
    Dependency(Vec<u8>),
    Handler(Vec<u16>),
    Policy(PolicyDetail),
    Row([u8; 32]),
    Field(u32),
    /// The bound that was reached and its value.
    Limit {
        limit: Limit,
        value: u64,
    },
}

/// A class and its independently disclosable detail. A missing or unreadable
/// target never has a detail.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "server", serde(try_from = "StoredReason"))]
pub struct Reason {
    class: ReasonClass,
    detail: Option<Detail>,
}

#[cfg(feature = "server")]
#[derive(Deserialize)]
struct StoredReason {
    class: ReasonClass,
    detail: Option<Detail>,
}

#[cfg(feature = "server")]
impl TryFrom<StoredReason> for Reason {
    type Error = &'static str;

    fn try_from(stored: StoredReason) -> Result<Self, Self::Error> {
        let reason = stored
            .detail
            .map_or_else(|| Self::new(stored.class), Self::detailed);
        if reason.class != stored.class {
            return Err("Invalid refusal detail");
        }
        Ok(reason)
    }
}

impl Reason {
    pub fn new(class: ReasonClass) -> Self {
        Self {
            class,
            detail: None,
        }
    }

    pub fn detailed(detail: Detail) -> Self {
        let class = match detail {
            Detail::Position(_) => ReasonClass::Invalid,
            Detail::Window(_) => ReasonClass::Expired,
            Detail::Dependency(_) => ReasonClass::Dependency,
            Detail::Handler(_) => ReasonClass::Handler,
            Detail::Policy(_) => ReasonClass::Policy,
            Detail::Row(_) => ReasonClass::Guard,
            Detail::Field(_) => ReasonClass::Evidence,
            Detail::Limit { .. } => ReasonClass::Budget,
        };
        Self {
            class,
            detail: Some(detail),
        }
    }

    pub fn class(&self) -> ReasonClass {
        self.class
    }

    pub fn detail(&self) -> Option<&Detail> {
        self.detail.as_ref()
    }
}

/// The observations released for a settled event.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub enum Disposition {
    Committed {
        positions: Positions,
        result: Shown<Value>,
        minted: Vec<Minted>,
    },
    Refused {
        reason: Reason,
    },
    Fault,
    PlanChanged,
    Undisclosed,
}

/// A single session dictionary entry. Durable receipts retain the shape
/// with identifier zero until the delivery check assigns a session ID.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub struct ObservationLabel {
    pub id: u32,
    pub label: commonfabric_core_kernel::Label,
}

/// The most names that one reply gives for the fields whose value it lost.
pub const MAX_LOST_NAMES: usize = 8;
/// The most UTF-8 bytes in one of them.
pub const MAX_LOST_NAME_BYTES: usize = 128;

/// A value that a commit did not keep (CALL-31).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NotKept {
    /// The place that the event wrote, under the plan of its instance. A
    /// server has it until it knows whether the receiver may have the name,
    /// and a reply says nothing of it.
    Field {
        plan: [u8; 32],
        relation: u32,
        field: u32,
        row: [u8; 32],
    },
    Named(String),
    Unnamed,
}

/// System installations have no client retry key. Request IDs are transport
/// correlation only and never participate in retry lookup.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub struct Outcome {
    pub event: Option<Vec<u8>>,
    pub request: Option<u32>,
    pub generation: u64,
    pub disposition: Disposition,
    /// The values that the event wrote and the commit dropped, because the
    /// installed version has no field for them (LIFE-15). The log does not keep
    /// this. Its outcomes are read by position, and a new part would make them
    /// unreadable for a server of the release before.
    #[cfg_attr(feature = "server", serde(skip))]
    pub not_kept: Vec<NotKept>,
    /// The visible committed value or the visible refusal detail (CALL-28).
    #[cfg_attr(
        feature = "server",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub observation: Option<Box<ObservationLabel>>,
}

impl Outcome {
    /// Tells the receiver only that the event has an outcome (CALL-16).
    pub fn withhold(&mut self) {
        self.disposition = Disposition::Undisclosed;
        self.not_kept.clear();
        self.observation = None;
    }
}
