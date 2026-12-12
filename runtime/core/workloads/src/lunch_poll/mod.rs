//! Engine-independent inputs, observations, and meaning checks for one Lunch Poll.

pub mod meaning;

use std::collections::BTreeMap;

use commonfabric_core_kernel::FactoredLabel;

/// An authenticated session's viewer within the poll fixture.
#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd,
)]
pub struct Viewer(pub u8);

/// A fixture handle for an option, assigned in insertion order.
#[derive(
    serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd,
)]
pub struct OptionId(pub u8);

/// The three marks in the authored ballot.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Eq, PartialEq)]
pub enum Color {
    Green,
    Yellow,
    Red,
}

/// The materialized value of a mark, including the admitted time and UTC day.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Eq, PartialEq)]
pub struct Mark {
    pub color: Color,
    pub at: i64,
    pub day: i64,
}

/// The four hidden-field branches from T-LABEL-1.
#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, Debug, Eq, PartialEq)]
pub enum Probe {
    EarlyReturn,
    OneArmAssignment,
    Assertion,
    Fuel,
}

/// The fixture's authored handlers and roster/policy lifecycle operations.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
pub enum Action {
    Join,
    Leave,
    ClaimHost,
    AddOption {
        id: OptionId,
        title: String,
        restricted: bool,
    },
    RemoveOption(OptionId),
    Reset,
    Cast(OptionId, Color),
    Clear(OptionId),
    Grant {
        viewer: Viewer,
        active: bool,
    },
    PairedCast(Probe, OptionId, Color),
}

/// An authenticated invocation. Body identity remains untrusted event data.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub session: Viewer,
    pub named_principal: Option<Viewer>,
    pub retry_key: Option<u64>,
    pub at: i64,
    pub action: Action,
}

impl Request {
    /// Constructs the fixture's ordinary single-session event.
    pub fn new(session: Viewer, at: i64, action: Action) -> Self {
        Self {
            session,
            named_principal: None,
            retry_key: None,
            at,
            action,
        }
    }

    /// Interprets the fixture's timestamps as seconds since the Unix epoch.
    pub fn day(&self) -> i64 {
        self.at.div_euclid(86_400)
    }
}

/// The visible reason delivered for a refused event.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Refusal {
    JoinBeforeVoting,
    JoinBeforeClaiming,
    ProfileUnavailable,
    HostOnly,
    OptionUnavailable,
    PrincipalMismatch,
    Withheld,
    Fault(String),
}

/// The caller's result after clearance and commit checks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    Accepted,
    Refused(Refusal),
}

/// Observable run data, including any reported deterministic timing buckets.
/// Fuel and timing are optional observations at the delivery boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Receipt {
    pub outcome: Outcome,
    pub visible_fuel: Option<u64>,
    pub reported_timing: Option<u64>,
}

/// Labels are semantic values so comparison survives dictionary reconstruction.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Labeled<T> {
    pub value: T,
    pub label: FactoredLabel,
}

/// An option and its three color counts in the ranked tally.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
pub struct TallyRow {
    pub option: OptionId,
    pub title: String,
    pub green: u64,
    pub yellow: u64,
    pub red: u64,
}

/// The view's delivered rows, order and winner, with visibility on each shape.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct View {
    pub tally: Vec<Labeled<TallyRow>>,
    pub tally_label: FactoredLabel,
    pub winner: Option<OptionId>,
    pub own_marks: Vec<Labeled<(OptionId, Mark)>>,
    pub own_marks_label: FactoredLabel,
    pub voting_enabled: bool,
    pub host_controls: bool,
}

/// A subscriber's projection at the completed turn and each applied frame
/// since its prior read, in delivery order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Observations {
    pub view: View,
    pub deliveries: Vec<View>,
}

/// A trusted durable vote observation for restart and commit checks.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StoredVote {
    pub id: [u8; 32],
    pub owner: Viewer,
    pub voter: Viewer,
    pub mark: Labeled<(OptionId, Mark)>,
    pub existence_label: FactoredLabel,
    pub field_labels: BTreeMap<VoteField, FactoredLabel>,
}

/// Semantic names for the durable vote columns.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum VoteField {
    Voter,
    Option,
    Color,
    Time,
    Day,
}

/// The two identities recorded at admission, after crossing the request boundary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AdmissionAudit {
    pub actor: Viewer,
    pub named_principal: Option<Viewer>,
}

/// Commit evidence from the durable boundary of a submitted turn.
/// Handler writes count accepted row changes before coalescing. Physical
/// relation writes count the coalesced changes. Rows written includes metadata.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Commit {
    pub receipts: Vec<Receipt>,
    /// The backend's exposed per-run observations, including visible changes.
    pub visible_runs: Vec<Vec<u8>>,
    /// The durable admission records in execution order.
    pub audit: Vec<AdmissionAudit>,
    pub transactions: u64,
    pub syncs: u64,
    pub rows_written: u64,
    pub handler_row_writes: usize,
    pub physical_relation_writes: usize,
    /// Logical live index entries installed or replaced by the row writes.
    pub index_entries_written: usize,
    pub change_index_entries_written: usize,
    pub logged_events: usize,
    pub recorded_events: usize,
    pub batch_records: usize,
}

/// Setup and transport errors are distinct from an authored refusal.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SubjectError {
    NotImplemented,
    Backend(String),
}

/// One fixture profile and its initial membership and clearance.
#[derive(Clone, Copy, Debug)]
pub struct ProfileSeed {
    pub viewer: Viewer,
    pub joined: bool,
    pub restricted_grant: bool,
    pub hidden_field: i64,
}

/// A listed option in the fixture's starting ballot.
#[derive(Clone, Copy, Debug)]
pub struct OptionSeed {
    pub id: OptionId,
    pub title: &'static str,
    pub restricted: bool,
}

/// The starting rows of a test before it invokes any authored handlers.
#[derive(Clone, Copy, Debug)]
pub struct Seed<'a> {
    pub profiles: &'a [ProfileSeed],
    pub options: &'a [OptionSeed],
    pub host: Viewer,
    pub tally_window: u32,
}

/// The Lunch Poll surface driven by the same meaning checks on each backend.
/// Subscription reads drain delivered frames through the last completed turn.
/// They use the existing subscriptions, with no fresh reads or resubscription.
pub trait LunchPollSubject {
    /// Installs the fixture's starting ballot, membership, and authority.
    fn seed_profiles(&mut self, seed: Seed<'_>) -> Result<(), SubjectError>;

    /// Commits queued invocations in their submitted order as one turn.
    fn submit_batch(&mut self, requests: &[Request]) -> Result<Commit, SubjectError>;

    /// Adds an option through the host's control.
    fn add_option(&mut self, request: Request) -> Result<Commit, SubjectError> {
        self.submit_batch(&[request])
    }

    /// Invokes the roster's join control.
    fn join(&mut self, request: Request) -> Result<Commit, SubjectError> {
        self.submit_batch(&[request])
    }

    /// Invokes the roster's host transfer control.
    fn claim_host(&mut self, request: Request) -> Result<Commit, SubjectError> {
        self.submit_batch(&[request])
    }

    /// Submits a cast from the authenticated session.
    fn cast_vote(&mut self, request: Request) -> Result<Commit, SubjectError> {
        self.submit_batch(&[request])
    }

    /// Clears the authenticated session's mark on one option.
    fn clear_vote(&mut self, request: Request) -> Result<Commit, SubjectError> {
        self.submit_batch(&[request])
    }

    /// Applies a fixture authority change at the next delivery position.
    fn grant_or_revoke(&mut self, request: Request) -> Result<Commit, SubjectError> {
        self.submit_batch(&[request])
    }

    /// Attaches the viewer's subscriber to the shared tally and view controls.
    fn subscribe_tally(&mut self, viewer: Viewer) -> Result<(), SubjectError>;

    /// Attaches the viewer's subscriber to their own parameterized projection.
    fn subscribe_own_mark(&mut self, viewer: Viewer) -> Result<(), SubjectError>;

    /// Detaches the viewer and discards their applied projection.
    fn unsubscribe(&mut self, viewer: Viewer) -> Result<(), SubjectError>;

    /// Closes all durable state, opens it again, and resumes existing subscribers.
    fn reopen_from_disk(&mut self) -> Result<(), SubjectError>;

    /// Returns the projection already delivered to this subscriber.
    fn read_observations(&mut self, viewer: Viewer) -> Result<Observations, SubjectError>;

    /// Inspects the durable vote relation through the trusted test interface.
    fn durable_votes(&mut self) -> Result<Vec<StoredVote>, SubjectError>;

    /// Reads the persisted dictionary in class ID order, resolving each entry.
    fn durable_label_classes(&mut self) -> Result<Vec<FactoredLabel>, SubjectError>;

    /// Counts executions of the shared tally since seeding, including delivery.
    fn tally_eval_count(&mut self) -> Result<u64, SubjectError>;
}
