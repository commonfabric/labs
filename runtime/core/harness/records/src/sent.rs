//! What a caller is sent of a session's records (RUN-10).
//!
//! Each type here is the stored record of the same name without the members
//! a caller is never sent: a label, the raw record of a tool's input and
//! output, the labels and the evidence a decision was made on, how a
//! resource is found, what a run read, and the operator's detail of a failure. A stored record is not part of any of these types, so
//! a message of the control protocol has nowhere to hold such a member. The
//! conversions from the stored records copy the members both forms have and
//! decide nothing.

use std::borrow::Cow;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use serde_json::Value;

use crate::{
    event::{
        CancelRequested, ChildCompleted, ChildStarted, ContextReplaced, Event, EventBody,
        EventKind, MessageSource, ReplacementMethod, RunEnded, SessionClosed, SessionOpened,
        StatusChanged, ToolDescribed,
    },
    ids::{
        AttemptId, CallId, Class, EventId, ProviderName, ResponseId, RunId, SessionId, Timestamp,
        TurnId,
    },
    loop_tools::Ending,
    profile::{EnforcementMode, LimitName},
    prompt::{PartContent, PromptRole, RecordedPart},
    run::{
        Boundary, CallResource, Check, ChildRecord, Decision, Failure, InputSummary, ModelAttempt,
        ModelCall, ModelMessage, RunOutcome, ShownOutcome, Subject, TerminalReport, ToolCallRecord,
        Verdict,
    },
    snapshot::ReducedAssurance,
    tool::{EffectClass, Owed, Resource},
    usage::{RunUsage, UsageRecord},
};

//
// Parts of records
//

/// One part of a prompt as a caller is sent it: the role the loop gave it,
/// and its text or its image.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentPart {
    /// The role the loop gave the part.
    pub role: PromptRole,
    /// The part's text or its image.
    #[serde(flatten)]
    pub content: PartContent,
}

impl From<&RecordedPart> for SentPart {
    fn from(part: &RecordedPart) -> Self {
        Self {
            role: part.role,
            content: part.content.clone(),
        }
    }
}

/// A decision as a caller is sent it: what was decided, and not what it was
/// decided on (AGENT-34).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentDecision {
    /// The policy reason for a command gate decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// An enforcing mode that would refuse this operation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// Which check decided.
    pub check: Check,
    /// What it decided about.
    pub subject: Subject,
    /// What it decided.
    pub verdict: Verdict,
    /// The class of a refusal or of a withholding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<Class>,
}

impl From<&Decision> for SentDecision {
    fn from(decision: &Decision) -> Self {
        Self {
            reason: decision.reason.clone(),
            warning: decision.warning.clone(),
            check: decision.check,
            subject: decision.subject.clone(),
            verdict: decision.verdict,
            class: decision.class.clone(),
        }
    }
}

/// A complete message of a model as a caller is sent it: its text, and a
/// summary of the input of each tool call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentModelMessage {
    /// The response's identifier.
    pub response: ResponseId,
    /// The attempt that returned it.
    pub attempt: AttemptId,
    /// The message's text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The tool calls, in the order the response gives.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<ModelCall>,
}

impl From<&ModelMessage> for SentModelMessage {
    fn from(message: &ModelMessage) -> Self {
        Self {
            response: message.response.clone(),
            attempt: message.attempt.clone(),
            text: message.text.clone(),
            calls: message.calls.clone(),
        }
    }
}

/// The record of a tool call as a caller is sent it (AGENT-51): what the
/// model was shown of the outcome, and what was decided about the call.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentToolCall {
    /// The call's identifier.
    pub call: CallId,
    /// The response that made the call.
    pub response: ResponseId,
    /// The call's ordinal in the response, counted from 0.
    pub ordinal: u32,
    /// The tool's name, as the model wrote it.
    pub tool: String,
    /// The provider of the tool, where the session has the tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<ProviderName>,
    /// The effect class of the call, where the session has the tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effect: Option<EffectClass>,
    /// A summary of the input.
    pub input: InputSummary,
    /// The outcome as the model was shown it.
    pub outcome: ShownOutcome,
    /// When the call started.
    pub started: Timestamp,
    /// When the call ended.
    pub ended: Timestamp,
    /// What the gate and the check of the outcome's label decided.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<SentDecision>,
    /// The `delegate` call of the parent's run that started this run, for a
    /// call of a child that is not a read (AGENT-55).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegate: Option<CallId>,
    /// The receipts the call supplied, by name (AGENT-15).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receipts: Vec<String>,
}

impl From<&ToolCallRecord> for SentToolCall {
    fn from(record: &ToolCallRecord) -> Self {
        Self {
            call: record.call.clone(),
            response: record.response.clone(),
            ordinal: record.ordinal,
            tool: record.tool.clone(),
            provider: record.provider.clone(),
            effect: record.effect,
            input: record.input.clone(),
            outcome: record.outcome.clone(),
            started: record.started,
            ended: record.ended,
            decisions: record.decisions.iter().map(SentDecision::from).collect(),
            delegate: record.delegate.clone(),
            receipts: record.receipts.clone(),
        }
    }
}

/// A resource as a caller is sent it: its kind, how long it is kept, and how
/// it is removed, and not how it is found (RUN-10).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentResource {
    /// The kind of resource.
    pub kind: String,
    /// How long it is kept.
    pub retention: String,
    /// How it is removed.
    pub removal: String,
}

impl From<&Resource> for SentResource {
    fn from(resource: &Resource) -> Self {
        Self {
            kind: resource.kind.clone(),
            retention: resource.retention.clone(),
            removal: resource.removal.clone(),
        }
    }
}

/// A resource one of a run's outcomes named, with the call that named it, as
/// a caller is sent it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentCallResource {
    /// The call whose outcome named the resource.
    pub call: CallId,
    /// The resource.
    pub resource: SentResource,
}

impl From<&CallResource> for SentCallResource {
    fn from(named: &CallResource) -> Self {
        Self {
            call: named.call.clone(),
            resource: SentResource::from(&named.resource),
        }
    }
}

/// A failure of a run as a caller is sent it: without the operator's detail,
/// which is free text and stays in the store and in an export (AGENT-14,
/// RUN-10).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentFailure {
    /// The class of the failure.
    pub class: Class,
    /// The boundary that failed.
    pub boundary: Boundary,
    /// What failed, in words a caller may be shown.
    pub message: String,
    /// The limit the run ended at (AGENT-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<LimitName>,
    /// What the run still owed when it failed for owing it (AGENT-15).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owed: Vec<Owed>,
}

impl From<&Failure> for SentFailure {
    fn from(failure: &Failure) -> Self {
        Self {
            class: failure.class.clone(),
            boundary: failure.boundary,
            message: failure.message.clone(),
            limit: failure.limit,
            owed: failure.owed.clone(),
        }
    }
}

/// How a run ended, as a caller is sent it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum SentRunOutcome {
    /// The run completed.
    Completed {
        /// The result the run supplied with `submit_result`. A result of
        /// `null` is written `null`, and the member is absent where the run
        /// supplied none.
        #[serde(
            default,
            deserialize_with = "crate::raw::present",
            skip_serializing_if = "Option::is_none"
        )]
        result: Option<Value>,
        /// The model's last message.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        /// How the turn ended, as the model stated it with `finish`
        /// (AGENT-16).
        ending: Ending,
    },
    /// The run failed.
    Failed {
        /// The failure.
        failure: SentFailure,
    },
    /// The run was canceled.
    Cancelled,
}

impl From<&RunOutcome> for SentRunOutcome {
    fn from(outcome: &RunOutcome) -> Self {
        match outcome {
            RunOutcome::Completed {
                result,
                message,
                ending,
            } => Self::Completed {
                result: result.clone(),
                message: message.clone(),
                ending: *ending,
            },
            RunOutcome::Failed { failure } => Self::Failed {
                failure: SentFailure::from(failure),
            },
            RunOutcome::Cancelled => Self::Cancelled,
        }
    }
}

/// The terminal report of a run as a caller is sent it (RUN-10). It names
/// each resource by its kind, how long it is kept, and how it is removed,
/// and a failure without the operator's detail. It does not say what the run
/// read, which can be more private than its result.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SentReport {
    /// The session.
    pub session: SessionId,
    /// The turn.
    pub turn: TurnId,
    /// The run.
    pub run: RunId,
    /// How the run ended.
    pub outcome: SentRunOutcome,
    /// When the run was created.
    pub started: Timestamp,
    /// When the run reached its terminal state.
    pub ended: Timestamp,
    /// The session's enforcement mode (AGENT-33).
    pub mode: EnforcementMode,
    /// Each way in which the session ran with reduced assurance (RUN-24).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reduced_assurance: Vec<ReducedAssurance>,
    /// The run's usage, without its children and with them.
    pub usage: RunUsage,
    /// The run's children.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ChildRecord>,
    /// Every resource the run's outcomes named (TOOL-6).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<SentCallResource>,
}

impl From<&TerminalReport> for SentReport {
    fn from(report: &TerminalReport) -> Self {
        Self {
            session: report.session.clone(),
            turn: report.turn.clone(),
            run: report.run.clone(),
            outcome: SentRunOutcome::from(&report.outcome),
            started: report.started,
            ended: report.ended,
            mode: report.mode,
            reduced_assurance: report.reduced_assurance.clone(),
            usage: report.usage.clone(),
            children: report.children.clone(),
            resources: report
                .resources
                .iter()
                .map(SentCallResource::from)
                .collect(),
        }
    }
}

//
// Bodies of sent events
//

/// The body of the event that a turn started, as a caller is sent it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentTurnStarted {
    /// The turn.
    pub turn: TurnId,
    /// The run that executes it.
    pub run: RunId,
    /// The turn's prompt parts.
    pub parts: Vec<SentPart>,
}

/// The body of the event that prompt parts were added to a run in flight,
/// as a caller is sent it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentTurnMessage {
    /// Who wrote the parts.
    pub source: MessageSource,
    /// The parts.
    pub parts: Vec<SentPart>,
}

/// The body of the event that a session's context was replaced, as a caller
/// is sent it: without what the model service returned in place of the
/// context.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentContextReplaced {
    /// How it was replaced.
    pub method: ReplacementMethod,
    /// The summary the context now holds as context, where the method made
    /// one the harness can read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

impl From<&ContextReplaced> for SentContextReplaced {
    fn from(replaced: &ContextReplaced) -> Self {
        Self {
            method: replaced.method,
            summary: replaced.summary.clone(),
        }
    }
}

/// The body of the event that a run reached a terminal state, as a caller
/// is sent it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SentRunEnded {
    /// The run's terminal report.
    pub report: SentReport,
}

impl From<&RunEnded> for SentRunEnded {
    fn from(ended: &RunEnded) -> Self {
        Self {
            report: SentReport::from(&ended.report),
        }
    }
}

/// The body of the event that a tool call has an outcome, as a caller is
/// sent it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SentToolCallOutcome {
    /// The record of the call.
    pub record: SentToolCall,
}

/// The kind and the body of a stored event, as a caller is sent them
/// (RUN-9, RUN-10).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "body", rename_all = "kebab-case")]
pub enum SentEventBody {
    /// A session opened.
    SessionOpened(SessionOpened),
    /// A session closed.
    SessionClosed(SessionClosed),
    /// A turn started.
    TurnStarted(SentTurnStarted),
    /// Prompt parts were added to a run in flight.
    TurnMessage(SentTurnMessage),
    /// A caller asked that a run be canceled.
    CancelRequested(CancelRequested),
    /// A run completed.
    RunCompleted(Box<SentRunEnded>),
    /// A run failed.
    RunFailed(Box<SentRunEnded>),
    /// A run was canceled.
    RunCancelled(Box<SentRunEnded>),
    /// A run's status changed.
    StatusChanged(StatusChanged),
    /// An attempt of a model request ended.
    ModelAttempt(ModelAttempt),
    /// A model returned a complete message.
    ModelMessage(SentModelMessage),
    /// A tool call has an outcome.
    ToolCallOutcome(Box<SentToolCallOutcome>),
    /// A provider described a tool again.
    ToolDescribed(Box<ToolDescribed>),
    /// A child run started.
    ChildStarted(ChildStarted),
    /// A child run reached a terminal state.
    ChildCompleted(ChildCompleted),
    /// The gate or a check of a label decided something.
    Decision(SentDecision),
    /// The session's context was replaced.
    ContextReplaced(SentContextReplaced),
    /// Usage was recorded.
    Usage(UsageRecord),
}

impl From<&EventBody> for SentEventBody {
    fn from(body: &EventBody) -> Self {
        let parts = |parts: &[RecordedPart]| parts.iter().map(SentPart::from).collect();
        let ended = |ended: &RunEnded| Box::new(SentRunEnded::from(ended));
        match body {
            EventBody::SessionOpened(body) => Self::SessionOpened(body.clone()),
            EventBody::SessionClosed(body) => Self::SessionClosed(body.clone()),
            EventBody::TurnStarted(body) => Self::TurnStarted(SentTurnStarted {
                turn: body.turn.clone(),
                run: body.run.clone(),
                parts: parts(&body.parts),
            }),
            EventBody::TurnMessage(body) => Self::TurnMessage(SentTurnMessage {
                source: body.source,
                parts: parts(&body.parts),
            }),
            EventBody::CancelRequested(body) => Self::CancelRequested(body.clone()),
            EventBody::RunCompleted(body) => Self::RunCompleted(ended(body)),
            EventBody::RunFailed(body) => Self::RunFailed(ended(body)),
            EventBody::RunCancelled(body) => Self::RunCancelled(ended(body)),
            EventBody::StatusChanged(body) => Self::StatusChanged(body.clone()),
            EventBody::ModelAttempt(body) => Self::ModelAttempt(body.clone()),
            EventBody::ModelMessage(body) => Self::ModelMessage(SentModelMessage::from(body)),
            EventBody::ToolCallOutcome(body) => {
                Self::ToolCallOutcome(Box::new(SentToolCallOutcome {
                    record: SentToolCall::from(&body.record),
                }))
            }
            EventBody::ToolDescribed(body) => Self::ToolDescribed(body.clone()),
            EventBody::ChildStarted(body) => Self::ChildStarted(body.clone()),
            EventBody::ChildCompleted(body) => Self::ChildCompleted(body.clone()),
            EventBody::Decision(body) => Self::Decision(SentDecision::from(body)),
            EventBody::ContextReplaced(body) => {
                Self::ContextReplaced(SentContextReplaced::from(body))
            }
            EventBody::Usage(body) => Self::Usage(body.clone()),
        }
    }
}

//
// Sent events
//

/// A stored event with its content, as a caller is sent it (RUN-10): what
/// the model was shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShownEvent {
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
    pub body: SentEventBody,
}

impl From<&Event> for ShownEvent {
    fn from(event: &Event) -> Self {
        Self {
            id: event.id.clone(),
            session: event.session.clone(),
            position: event.position,
            time: event.time,
            turn: event.turn.clone(),
            run: event.run.clone(),
            body: SentEventBody::from(&event.body),
        }
    }
}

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

impl From<&Event> for WithheldEvent {
    fn from(event: &Event) -> Self {
        Self {
            id: event.id.clone(),
            session: event.session.clone(),
            position: event.position,
            time: event.time,
            turn: event.turn.clone(),
            run: event.run.clone(),
            kind: event.body.kind(),
            withheld: Withheld,
        }
    }
}

/// A stored event as a caller is sent it (RUN-10).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum SentEvent {
    /// The event with what the model was shown.
    Shown(Box<ShownEvent>),
    /// The event's kind and position alone.
    Withheld(WithheldEvent),
}
