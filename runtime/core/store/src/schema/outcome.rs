//! Portable receipts shared by the event log, the sequencer and CRAB.

use super::{Role, Value, projection::Place};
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

/// Why a session may not do an act, whatever the role of its person is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
#[repr(u8)]
pub enum SessionReason {
    /// The session or a delegation that it uses ended.
    Ended = 0,
    /// The access that the session was given does not cover the act.
    Scope = 1,
    /// A reason of a later server, which this client does not know. No server
    /// states it.
    Other = 255,
}

impl SessionReason {
    pub const ALL: [Self; 2] = [Self::Ended, Self::Scope];

    /// The static identifier used by text presentation surfaces.
    pub fn name(self) -> &'static str {
        match self {
            Self::Ended => "ended",
            Self::Scope => "scope",
            Self::Other => "other",
        }
    }
}

/// An act that no label forbids and that the infrastructure cannot do yet. Each
/// entry names the change in `docs/plans/runtime-layers/` that builds the act or
/// removes the restriction. The codes are on the wire and the names in the format
/// of the log, so an entry stays here after its change is built.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
#[repr(u8)]
pub enum Unsupported {
    /// A change that a rehearsal branch cannot hold (changes 4c and 9 of plan
    /// 5).
    Branch = 0,
    /// A call to another space from a rule or a called handler, or together with
    /// other changes (changes 2 and 3 of plan 9). Also a call from the handler of a
    /// response, or to an instance that the same event creates.
    Call = 1,
    /// An argument of a call that is a reference, a file or a vector, or that has
    /// declared readers (changes 4 and 5 of plan 9).
    Argument = 2,
    /// A value of a tab in an event that no page of this instance sent (change
    /// 4b of plan 5).
    TabValue = 3,
    /// A file that belongs to another space (change 5 of plan 9).
    File = 4,
    /// A change to a field that shows a value of another instance, or a link to a
    /// field in the user or the session scope. No plan changes such a link.
    Linked = 5,
    /// A new instance from a rule or a response.
    Instance = 6,
    /// A new instance whose plan has a field that the space's table lacks or
    /// stores with another type, or a row that does not fit its table. No plan
    /// changes this.
    Tables = 7,
    /// A request to a service that this server does not offer (change 2a of plan
    /// 6).
    Service = 8,
    /// An event that only the queue of agent requests takes from its worker
    /// (change 7 of plan 6).
    AgentQueue = 9,
    /// An event that only the pattern for proposals takes (plan 7).
    Proposal = 10,
    /// An entry of a later server, which this client does not know. No server
    /// states it.
    Other = 255,
}

impl Unsupported {
    pub const ALL: [Self; 11] = [
        Self::Branch,
        Self::Call,
        Self::Argument,
        Self::TabValue,
        Self::File,
        Self::Linked,
        Self::Instance,
        Self::Tables,
        Self::Service,
        Self::AgentQueue,
        Self::Proposal,
    ];

    /// The static identifier used by text presentation surfaces.
    pub fn name(self) -> &'static str {
        match self {
            Self::Branch => "branch",
            Self::Call => "call",
            Self::Argument => "argument",
            Self::TabValue => "tab-value",
            Self::File => "file",
            Self::Linked => "linked",
            Self::Instance => "instance",
            Self::Tables => "tables",
            Self::Service => "service",
            Self::AgentQueue => "agent-queue",
            Self::Proposal => "proposal",
            Self::Other => "other",
        }
    }
}

/// The CALL-14 classes. What `Role`, `Session` and `Unsupported` state follows
/// from the plan, the session or the build. It says nothing about data, so unlike
/// a [`Detail`] it needs no label.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub enum ReasonClass {
    Invalid,
    NotFound,
    Expired,
    Dependency,
    Handler,
    Policy,
    Guard,
    Evidence,
    Budget,
    Unavailable,
    StaleRender,
    /// The person lacks this role, which the act needs.
    Role(Role),
    Session(SessionReason),
    Unsupported(Unsupported),
    /// The code of a class that this build does not know. A sender's reply can state it. No
    /// check of this build does, and it cannot be written to a record.
    #[cfg_attr(feature = "server", serde(skip))]
    Unknown(u8),
}

impl ReasonClass {
    pub const ENDED: Self = Self::Session(SessionReason::Ended);
    pub const SCOPE: Self = Self::Session(SessionReason::Scope);

    /// The stable code of the class on the wire.
    pub fn code(self) -> u8 {
        match self {
            Self::Invalid => 0,
            Self::NotFound => 1,
            Self::Expired => 2,
            Self::Dependency => 3,
            Self::Handler => 4,
            Self::Policy => 5,
            Self::Guard => 6,
            Self::Evidence => 7,
            Self::Budget => 8,
            Self::Unavailable => 9,
            Self::StaleRender => 10,
            Self::Role(_) => 11,
            Self::Session(_) => 12,
            Self::Unsupported(_) => 13,
            Self::Unknown(code) => code,
        }
    }

    /// Why a person who has `role` may not do an act that needs `required`.
    /// Only a person who may read the space learns that it has such an act
    /// (DATA-61).
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub fn missing_role(role: Option<Role>, required: Role) -> Self {
        if role.is_some_and(Role::can_read) {
            Self::Role(required)
        } else {
            Self::NotFound
        }
    }

    /// What the class states beside its name, as a static identifier.
    pub fn case(self) -> Option<&'static str> {
        match self {
            Self::Session(SessionReason::Other) | Self::Unsupported(Unsupported::Other) => None,
            Self::Role(role) => Some(role.name()),
            Self::Session(reason) => Some(reason.name()),
            Self::Unsupported(act) => Some(act.name()),
            _ => None,
        }
    }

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
            Self::Role(_) => "role",
            Self::Session(_) => "session",
            Self::Unsupported(_) => "unsupported",
            Self::Unknown(_) => "unknown",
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
    /// Paid requests of a space in a day (EFFECT-87).
    DailyCalls = 9,
    /// Maximum lifetime of this kind of delegation, in milliseconds (IDENT-8).
    DelegationLifetimeMs = 10,
}

impl Limit {
    pub const ALL: [Self; 11] = [
        Self::EventBytes,
        Self::Fuel,
        Self::CommitPages,
        Self::Elements,
        Self::ValueBytes,
        Self::Rows,
        Self::Hops,
        Self::CallDepth,
        Self::ValueDepth,
        Self::DailyCalls,
        Self::DelegationLifetimeMs,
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
            Self::DailyCalls => "daily-calls",
            Self::DelegationLifetimeMs => "delegation-lifetime-ms",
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

/// A single session dictionary entry. The log uses the same two fields
/// before the session assigns its own ID.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub struct ObservationLabel {
    pub id: u32,
    pub label: commonfabric_core_kernel::Label,
}

impl ObservationLabel {
    // A durable entry has ID zero for a single label. For a split label
    // the low bits count the disposition clauses at the front of the
    // kernel join. The full label still protects the result on rollback.
    // Session entries start at 0x8000_0000 and never use this range.
    const SPLIT: u32 = 0x4000_0000;

    /// The disposition and result carry only their common hereditary
    /// evidence. The result also carries every limit of the disposition.
    pub fn with_result(&mut self, result: &commonfabric_core_kernel::Label) {
        let mut joined = commonfabric_core_kernel::join_labels(&self.label, result);
        // The kernel join starts with the disposition. Keep that prefix
        // intact and omit repeated limits so a retry gets the same entry.
        let prefix = &self.label.confidentiality;
        let mut index = 0;
        joined.confidentiality.retain(|clause| {
            index += 1;
            index <= prefix.len() || !prefix.contains(clause)
        });
        if joined.confidentiality.len() > prefix.len()
            && let Ok(count) = u32::try_from(prefix.len())
            && count < Self::SPLIT
        {
            self.id = Self::SPLIT | count;
        }
        self.label = joined;
    }

    /// Adds what a called verb read to the disposition. Its result is not part
    /// of the outcome, so the label of that result is left out.
    pub fn with_call(&mut self, called: &Self) {
        let whole = self.label.clone();
        let split = self.disposition_label();
        let mut own = Self {
            id: 0,
            label: split.clone().unwrap_or_else(|| whole.clone()),
        };
        let called = called
            .disposition_label()
            .unwrap_or_else(|| called.label.clone());
        own.with_result(&called);
        own.id = 0;
        if split.is_some() {
            own.with_result(&whole);
        }
        *self = own;
    }

    /// Restricts a stored observation to the disposition (CALL-15). An
    /// unrecognized boundary leaves all the limits in place.
    pub fn disposition_label(&self) -> Option<commonfabric_core_kernel::Label> {
        let count = self.id.checked_sub(Self::SPLIT)?;
        if count >= Self::SPLIT {
            return None;
        }
        Some(commonfabric_core_kernel::Label {
            confidentiality: self.label.confidentiality.get(..count as usize)?.to_vec(),
            integrity: self.label.integrity.clone(),
        })
    }

    /// A late refusal delivers no part of the provisional result.
    pub fn discard_result(&mut self) {
        if let Some(label) = self.disposition_label() {
            self.label = label;
            self.id = 0;
        }
    }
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
    /// The disposition and any value or refusal detail shown with it (CALL-28).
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_names_only_the_cases_the_reader_knows() {
        assert_eq!(
            SessionReason::ALL.map(|reason| ReasonClass::Session(reason).case()),
            ["ended", "scope"].map(Some)
        );
        assert_eq!(
            Unsupported::ALL.map(|act| ReasonClass::Unsupported(act).case()),
            [
                "branch",
                "call",
                "argument",
                "tab-value",
                "file",
                "linked",
                "instance",
                "tables",
                "service",
                "agent-queue",
                "proposal"
            ]
            .map(Some)
        );
        assert_eq!(ReasonClass::Session(SessionReason::Other).case(), None);
        assert_eq!(ReasonClass::Unsupported(Unsupported::Other).case(), None);
    }

    #[test]
    fn a_refusal_without_detail_keeps_its_wire_code_and_display_name() {
        use ReasonClass::*;
        for (code, (class, name)) in [
            (Invalid, "invalid"),
            (NotFound, "not-found"),
            (Expired, "expired"),
            (Dependency, "dependency"),
            (Handler, "handler"),
            (Policy, "policy"),
            (Guard, "guard"),
            (Evidence, "evidence"),
            (Budget, "budget"),
            (Unavailable, "unavailable"),
            (StaleRender, "stale-render"),
            (Role(super::Role::Reader), "role"),
            (Session(SessionReason::Ended), "session"),
            (Unsupported(super::Unsupported::Call), "unsupported"),
        ]
        .into_iter()
        .enumerate()
        {
            let reason = Reason::new(class);
            assert_eq!(reason.class().code() as usize, code);
            assert_eq!(reason.class().name(), name);
            assert!(reason.detail().is_none());
        }
    }

    #[test]
    fn an_unknown_class_keeps_its_number() {
        for code in [14, 200] {
            let class = ReasonClass::Unknown(code);
            assert_eq!((class.code(), class.name()), (code, "unknown"));
        }
    }
}
