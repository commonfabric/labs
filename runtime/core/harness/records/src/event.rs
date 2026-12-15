//! Stored events, what a caller is sent of them, and notices (RUN-8 to
//! RUN-10).

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use std::borrow::Cow;

use crate::{
    ids::{
        AttemptId, CallId, EventId, ProfileName, ProviderName, RunId, SessionId, Timestamp, TurnId,
    },
    label::Label,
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

/// The body of the event that prompt parts were added to a run in flight
/// with `turn.message`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnMessage {
    /// The parts, which the model receives with its next request.
    pub parts: Vec<RecordedPart>,
}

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
    /// The event's label: that of the prompt part or of the model view the
    /// event holds. An event that holds neither has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<Label>,
    /// The conversation's label after the event.
    pub conversation: Label,
}

/// A stored event of a session (RUN-8, RUN-9, AGENT-45).
///
/// A caller is sent the same record without its `labels` and without the
/// `raw` member of anything in its body: what the model was shown, and never
/// the raw record of a tool's output, an address, or what a decision was
/// made on (RUN-10).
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
// What a caller is sent
//

/// The mark of an event whose content is withheld. It is written `true`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Withheld;

impl Serialize for Withheld {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_bool(true)
    }
}

impl<'de> Deserialize<'de> for Withheld {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if bool::deserialize(deserializer)? {
            Ok(Self)
        } else {
            Err(D::Error::custom(
                "`withheld` is written `true` or is absent",
            ))
        }
    }
}

impl JsonSchema for Withheld {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "Withheld".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "boolean", "const": true })
    }
}

/// An event whose label is above the ceiling of the caller it is sent to:
/// its kind and its position, and nothing of its content (RUN-10).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WithheldEvent {
    /// The event's identifier.
    pub id: EventId,
    /// The session.
    pub session: SessionId,
    /// The event's position.
    pub position: u64,
    /// When the event was recorded.
    pub time: Timestamp,
    /// The turn the event belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<TurnId>,
    /// The run the event belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunId>,
    /// The event's kind.
    pub kind: EventKind,
    /// The mark that the content is withheld.
    pub withheld: Withheld,
}

/// A stored event as a caller is sent it (RUN-10).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SentEvent {
    /// The event, without its labels and its raw members.
    Shown(Box<Event>),
    /// The event's kind and position alone.
    Withheld(WithheldEvent),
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
