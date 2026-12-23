//! Stored events and notices (RUN-8 to RUN-10). `sent` holds what a caller
//! is sent of a stored event.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ids::{
        AttemptId, CallId, EventId, ProfileName, ProviderName, RunId, SessionId, Timestamp, TurnId,
    },
    label::{Label, Listed},
    prompt::RecordedPart,
    run::{
        ChildRecord, Decision, InputSummary, ModelAttempt, ModelMessage, RunStatus, TerminalReport,
        ToolCallRaw, ToolCallRecord,
    },
    schema::Stamp,
    tool::ToolDescriptor,
    usage::UsageRecord,
};

//
// Bodies of stored events
//

/// The body of the event that a session opened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionOpened {
    /// The name of the session's profile, where it was opened from a named
    /// one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileName>,
}

/// The body of the event that a session closed. It is the last event of a
/// session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionClosed {}

/// The body of the event that a turn started.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnStarted {
    /// The turn.
    pub turn: TurnId,
    /// The run that executes it.
    pub run: RunId,
    /// The turn's prompt parts.
    pub parts: Vec<RecordedPart>,
}

/// Who wrote the parts of a `turn.message` event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum MessageSource {
    /// A caller sent them with `turn.message` (RUN-7).
    Caller,
    /// The loop wrote them: a reminder of what the run owes, or the notice
    /// that two model requests remain (AGENT-15, AGENT-10). Such a part is
    /// context, and no caller sent it.
    Loop,
}

/// The body of the event that prompt parts were added to a run in flight:
/// by a caller with `turn.message`, or by the loop as a note of its own.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnMessage {
    /// Who wrote the parts.
    pub source: MessageSource,
    /// The parts, which the model receives with its next request.
    pub parts: Vec<RecordedPart>,
}

/// The body of the event that a caller asked that a run be canceled. The
/// event names the turn and the run. It is stored when the request arrives
/// and before the request is answered, so a run whose process ended after
/// that is canceled when it is resumed, and is not continued (AGENT-18).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CancelRequested {}

/// The body of the event that a run reached a terminal state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunEnded {
    /// The run's terminal report.
    pub report: TerminalReport,
}

/// The body of the event that a run's status changed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatusChanged {
    /// The new status.
    pub status: RunStatus,
}

/// The body of the event that a tool call has an outcome.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolCallOutcome {
    /// The record of the call.
    pub record: ToolCallRecord,
    /// The whole input and the outcome as the provider returned it. It is in
    /// the store and in an export, and is never sent to a caller (RUN-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<ToolCallRaw>,
}

/// The body of the event that a provider described one of the session's
/// tools again, after the plan behind it changed (TOOL-18). The tool keeps
/// its name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolDescribed {
    /// A provider that changes its opening sink loses the offer for the
    /// rest of this session, including after a restore.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sink_changed: bool,
    /// The provider.
    pub provider: ProviderName,
    /// The tool's descriptor from now on.
    pub descriptor: ToolDescriptor,
}

/// The body of the event that a child run started.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChildStarted {
    /// The child, with no terminal state.
    pub child: ChildRecord,
    /// The atoms the provider that asked for the child listed in its
    /// ceiling from its start (AGENT-60), recorded from revision 8.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listed: Vec<crate::Listed>,
    /// Why the child may read a person's clauses beyond its parent's
    /// ceiling, where the provider that asked for it says it may, recorded
    /// from revision 9.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exceeding: Option<Exceeding>,
}

/// Why a child may read clauses of a person's beyond its parent's ceiling,
/// as the provider that asks for it states: what it returns reaches its
/// parent only through a rule that releases it, or under its own label,
/// which the parent reads only where its ceiling admits it (CFC
/// §13.13.19.4, AGENT-60).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "for", rename_all = "kebab-case")]
pub enum Exceeding {
    /// The child can only return what it read, to a rule that releases it,
    /// as the model call that answers a need does (CFC §13.13.19.13). Its
    /// asker may list `User(person)` for it, the atom the rule releases on.
    Release {
        /// The person, as a DID.
        person: String,
    },
    /// The child is the main agent of a browsing run, or of a reading run,
    /// that its parent's browsing provider starts, whose ceiling admits the
    /// person's account data and released values at every site whatever its
    /// starter's admits (BD22). Its own mediators list them site by site.
    Run {
        /// The person, as a DID.
        person: String,
    },
}

impl Exceeding {
    /// The person whose clauses the child may read.
    pub fn person(&self) -> &str {
        match self {
            Self::Release { person } | Self::Run { person } => person,
        }
    }

    /// Whether the child may read the clauses of `atom` beyond its parent's
    /// ceiling: for a release, `User(person)`, and for a run, the person's
    /// account data and released values at a site.
    pub fn admits(&self, atom: &commonfabric_core_kernel::Atom) -> bool {
        use commonfabric_core_kernel::Atom;
        match (self, atom) {
            (Self::Release { person }, Atom::User(user)) => user == person,
            (Self::Run { person }, Atom::Resource { class, subject, .. }) => {
                subject == person
                    && matches!(class.as_str(), "web-account-data" | "released-to-site")
            }
            _ => false,
        }
    }
}

/// The body of the event that a child run reached a terminal state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChildCompleted {
    /// The child, with its terminal state.
    pub child: ChildRecord,
}

/// How a context was replaced (AGENT-19).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ReplacementMethod {
    /// The model service compacted the context itself.
    Service,
    /// A model request asked for a summary.
    Summary,
}

/// The body of the event that a session's context was replaced (AGENT-19,
/// AH-LIFE-6).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContextReplaced {
    /// How it was replaced.
    pub method: ReplacementMethod,
    /// The summary the context now holds as context, where the method made
    /// one the harness can read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// What only the run's raw records hold of the replacement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<ContextReplacedRaw>,
}

/// The parts of a replacement of the context that only the run's raw
/// records hold.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContextReplacedRaw {
    /// What the model service returned in place of the context it
    /// compacted, in the adapter's own form. The adapter sends it back with
    /// the next request, and the harness does not read it (AGENT-19).
    #[serde(
        default,
        deserialize_with = "crate::raw::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub continuation: Option<Value>,
}

/// The kind of a stored event (RUN-9).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum EventKind {
    /// A session opened.
    SessionOpened,
    /// A session closed.
    SessionClosed,
    /// A turn started.
    TurnStarted,
    /// Prompt parts were added to a run in flight.
    TurnMessage,
    /// A caller asked that a run be canceled.
    CancelRequested,
    /// A run completed.
    RunCompleted,
    /// A run failed.
    RunFailed,
    /// A run was canceled.
    RunCancelled,
    /// A run's status changed.
    StatusChanged,
    /// An attempt of a model request ended.
    ModelAttempt,
    /// A model returned a complete message.
    ModelMessage,
    /// A tool call has an outcome.
    ToolCallOutcome,
    /// A provider described a tool again.
    ToolDescribed,
    /// A child run started.
    ChildStarted,
    /// A child run reached a terminal state.
    ChildCompleted,
    /// The gate or a check of a label decided something.
    Decision,
    /// The session's context was replaced.
    ContextReplaced,
    /// Usage was recorded.
    Usage,
}

/// The kind and the body of a stored event (RUN-9).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "body", rename_all = "kebab-case")]
pub enum EventBody {
    /// A session opened.
    SessionOpened(SessionOpened),
    /// A session closed.
    SessionClosed(SessionClosed),
    /// A turn started.
    TurnStarted(TurnStarted),
    /// Prompt parts were added to a run in flight.
    TurnMessage(TurnMessage),
    /// A caller asked that a run be canceled.
    CancelRequested(CancelRequested),
    /// A run completed.
    RunCompleted(Box<RunEnded>),
    /// A run failed.
    RunFailed(Box<RunEnded>),
    /// A run was canceled.
    RunCancelled(Box<RunEnded>),
    /// A run's status changed.
    StatusChanged(StatusChanged),
    /// An attempt of a model request ended.
    ModelAttempt(ModelAttempt),
    /// A model returned a complete message.
    ModelMessage(ModelMessage),
    /// A tool call has an outcome.
    ToolCallOutcome(Box<ToolCallOutcome>),
    /// A provider described a tool again.
    ToolDescribed(Box<ToolDescribed>),
    /// A child run started.
    ChildStarted(ChildStarted),
    /// A child run reached a terminal state.
    ChildCompleted(ChildCompleted),
    /// The gate or a check of a label decided something.
    Decision(Decision),
    /// The session's context was replaced.
    ContextReplaced(ContextReplaced),
    /// Usage was recorded.
    Usage(UsageRecord),
}

impl EventBody {
    /// The kind of event this is the body of.
    pub fn kind(&self) -> EventKind {
        match self {
            Self::SessionOpened(_) => EventKind::SessionOpened,
            Self::SessionClosed(_) => EventKind::SessionClosed,
            Self::TurnStarted(_) => EventKind::TurnStarted,
            Self::TurnMessage(_) => EventKind::TurnMessage,
            Self::CancelRequested(_) => EventKind::CancelRequested,
            Self::RunCompleted(_) => EventKind::RunCompleted,
            Self::RunFailed(_) => EventKind::RunFailed,
            Self::RunCancelled(_) => EventKind::RunCancelled,
            Self::StatusChanged(_) => EventKind::StatusChanged,
            Self::ModelAttempt(_) => EventKind::ModelAttempt,
            Self::ModelMessage(_) => EventKind::ModelMessage,
            Self::ToolCallOutcome(_) => EventKind::ToolCallOutcome,
            Self::ToolDescribed(_) => EventKind::ToolDescribed,
            Self::ChildStarted(_) => EventKind::ChildStarted,
            Self::ChildCompleted(_) => EventKind::ChildCompleted,
            Self::Decision(_) => EventKind::Decision,
            Self::ContextReplaced(_) => EventKind::ContextReplaced,
            Self::Usage(_) => EventKind::Usage,
        }
    }
}

//
// Stored events
//

/// The labels the store keeps with an event (RUN-10, AGENT-28).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EventLabels {
    /// The model has seen a view whose confidentiality was assumed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub label_assumed: bool,
    /// The event's label: that of the prompt part or of the model view the
    /// event holds. An event that holds neither has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Label>,
    /// The conversation's label after the event.
    pub conversation: Label,
    /// The atoms mediators had listed in the session's ceiling when the
    /// event was recorded, in order, each a clause of the ceiling of its own
    /// (AGENT-60). Within a session they only grow.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listed: Vec<Listed>,
}

/// A stored event of a session (RUN-8, RUN-9, AGENT-45). It is in the store
/// and in an export. A caller is sent a `SentEvent`, which has no member for
/// a label, for a raw record, or for what a decision was made on (RUN-10).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Event {
    /// The record's schema.
    pub schema: Stamp<Event>,
    /// The event's identifier.
    pub id: EventId,
    /// The session.
    pub session: SessionId,
    /// The event's position in the session's log. Positions rise by one.
    pub position: u64,
    /// When the event was recorded.
    pub time: Timestamp,
    /// The turn the event belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnId>,
    /// The run the event belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunId>,
    /// The kind and the body.
    #[serde(flatten)]
    pub body: EventBody,
    /// The event's label and the conversation's. They are in the store and
    /// in an export, and are never sent to a caller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<EventLabels>,
}

//
// Notices
//

/// The kind and the body of a notice (RUN-8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "body", rename_all = "kebab-case")]
pub enum NoticeBody {
    /// A part of a model's response in progress (AGENT-25).
    ModelPart {
        /// The attempt the response belongs to.
        attempt: AttemptId,
        /// The text that arrived.
        text: String,
    },
    /// A tool call started.
    ToolCallStarted {
        /// The call.
        call: CallId,
        /// The tool, as the model named it.
        tool: String,
        /// A summary of the input.
        input: InputSummary,
    },
    /// A tool's progress.
    ToolProgress {
        /// The call.
        call: CallId,
        /// What the tool reports.
        message: String,
    },
}

/// A notice: sent to the callers that follow at that moment, not stored, and
/// with no position (RUN-8). Everything a notice says is in a stored event
/// that follows it or in `session.get`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Notice {
    /// The session.
    pub session: SessionId,
    /// The run.
    pub run: RunId,
    /// The kind and the body.
    #[serde(flatten)]
    pub body: NoticeBody,
}
