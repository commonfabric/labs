//! What a run records: its status, its model requests, its tool calls, the
//! decisions about them, its children, and its terminal report.

use std::num::{NonZeroU32, NonZeroU64};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    event::ToolCallOutcome,
    ids::{
        AttemptId, CallId, Class, Handle, ProfileName, ProviderName, ResponseId, RunId, SessionId,
        Timestamp, TurnId,
    },
    label::Label,
    loop_tools::Ending,
    profile::{EnforcementMode, LimitName},
    prompt::PromptEvidence,
    schema::Stamp,
    snapshot::ReducedAssurance,
    tool::{
        Attachment, Content, Disposition, EffectClass, Owed, PendingOn, Referent, Resource,
        SourceRead, ToolOutcome,
    },
    usage::RunUsage,
};

//
// Status and failure
//

/// The terminal state of a run (AGENT-9, AH-LIFE-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TerminalState {
    /// The run completed.
    Completed,
    /// The run failed.
    Failed,
    /// The run was canceled.
    Cancelled,
}

/// A call a run waits on, with on whom it waits (TOOL-12).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Awaited {
    /// The pending call.
    pub call: CallId,
    /// On whom it waits.
    pub on: PendingOn,
}

/// The status of a run (AGENT-9).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum RunStatus {
    /// The run exists and has sent no model request.
    Created,
    /// The run is running.
    Running,
    /// The run is running and waits on a person or on a tool provider that
    /// has not returned.
    Awaiting {
        /// What it waits on.
        awaited: Vec<Awaited>,
    },
    /// The run completed.
    Completed,
    /// The run failed.
    Failed,
    /// The run was canceled.
    Cancelled,
}

/// The boundary that failed (RUN-23, AH-DIAG-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Boundary {
    /// The model gateway.
    Gateway,
    /// The configuration.
    Configuration,
    /// The sandbox.
    Sandbox,
    /// A mediator.
    Mediator,
    /// A tool.
    Tool,
    /// A child run.
    Child,
    /// The store.
    Store,
    /// The caller.
    Caller,
    /// The run itself: it ended at a limit, it ended while it owed
    /// something, or its model answered with nothing (AGENT-10, AGENT-15,
    /// AGENT-17).
    Run,
}

/// A failure of a run, and what `cf-harness run` prints on standard error as
/// one JSON object (RUN-23).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Failure {
    /// The class of the failure.
    pub class: Class,
    /// The boundary that failed.
    pub boundary: Boundary,
    /// What failed, in words a caller may be shown.
    pub message: String,
    /// The operator's detail, which no model is shown (AGENT-14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// The limit the run ended at (AGENT-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<LimitName>,
    /// What the run still owed when it failed for owing it (AGENT-15).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owed: Vec<Owed>,
    /// The field at fault, where one field is: the field of a profile, or
    /// of a request to open a session, that refuses the session (RUN-14).
    // A boxed string keeps a failure small enough to be the error of a
    // result.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<Box<str>>,
}

//
// Decisions
//

/// Which check made a decision (AGENT-34).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Check {
    /// The gate: whether a call that is not a read has the authority of a
    /// direct command (AGENT-30).
    Gate,
    /// Whether a label is within a ceiling (AGENT-27, AGENT-39, AGENT-40,
    /// AGENT-50).
    Ceiling,
    /// Whether the recipient may receive the outgoing content (AGENT-56).
    Destination,
}

/// What a decision was about.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Subject {
    /// A tool call, or its outcome.
    Call(CallId),
    /// One part of the returned view, by position in the provider's list.
    OutcomePart {
        /// The call that returned this part.
        call: CallId,
        /// Index in the outcome's parts.
        index: u32,
    },
    /// The host's declaration for the whole prompt.
    Prompt,
    /// The prompt part at this position of the turn's or the message's
    /// parts.
    PromptPart(u32),
    /// A handle a parent named for a child.
    Handle(Handle),
    /// A child run of this profile.
    Child(ProfileName),
    /// A model request.
    ModelRequest(AttemptId),
}

/// What was decided.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// The check passed.
    Allowed,
    /// The subject was refused.
    Refused,
    /// The subject's content was withheld from the model.
    Withheld,
    /// The check did not pass and the session's mode enforces nothing, so
    /// the gap is recorded and the subject went on.
    Gap,
}

/// What a label was in a comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LabelRole {
    /// The label of the value that was tested.
    Value,
    /// The ceiling it was tested against.
    Ceiling,
    /// The conversation's label.
    Conversation,
    /// The destination label in events through revision 7.
    Destination,
}

/// One label a decision compared.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ComparedLabel {
    /// What the label was in the comparison.
    pub role: LabelRole,
    /// The label.
    pub label: Label,
}

/// The labels and the evidence a decision was made on (AGENT-34,
/// AH-CFC-16).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DecisionBasis {
    /// Who receives the outgoing content, for a destination decision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient: Option<crate::Recipient>,
    /// The labels compared.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<ComparedLabel>,
    /// The evidence of direct commands the gate was given.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<PromptEvidence>,
}

/// A decision of the gate or of a check of a label (AGENT-34).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Decision {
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
    /// What it was decided on. It is in the store and in an export, and is
    /// never sent to a caller (RUN-10, AH-CFC-17).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<DecisionBasis>,
}

//
// Model requests
//

/// How an attempt of a model request ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum AttemptResult {
    /// The model service responded.
    Responded {
        /// The response.
        response: ResponseId,
    },
    /// The attempt failed.
    Failed {
        /// The class of the failure.
        class: Class,
        /// Whether the request is tried again.
        retried: bool,
    },
}

/// One attempt of a model request (AGENT-17, AH-LIFE-5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelAttempt {
    /// The attempt.
    pub attempt: AttemptId,
    /// The step of the run the request belongs to, counted from 1.
    pub step: NonZeroU64,
    /// The attempt's number among those of its request, counted from 1.
    pub number: NonZeroU32,
    /// The gateway entry.
    pub gateway: String,
    /// The gateway adapter.
    pub adapter: String,
    /// The model.
    pub model: String,
    /// When the attempt started.
    pub started: Timestamp,
    /// When the attempt ended.
    pub ended: Timestamp,
    /// How it ended.
    pub result: AttemptResult,
}

/// A summary of a tool call's input, within a stated bound (AGENT-51).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InputSummary {
    /// The summary.
    pub text: String,
    /// The size of the whole input in bytes.
    pub bytes: u64,
    /// The bound on the summary's size in bytes.
    pub bound: u64,
}

/// A tool call of a model's message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelCall {
    /// The call's identifier.
    pub call: CallId,
    /// The tool the model named, which may be none of the session's.
    pub tool: String,
    /// A summary of the input.
    pub input: InputSummary,
}

/// The parts of a model's message that only the run's raw records hold.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelMessageRaw {
    /// The whole input of each tool call, in the order of the calls
    /// (AGENT-51).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub inputs: Vec<Content>,
    /// What the adapter needs in order to send the message back to the model
    /// service in a later request, in the adapter's own form.
    #[serde(
        default,
        deserialize_with = "crate::raw::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub continuation: Option<Value>,
    /// What the native tools the model service ran for this message
    /// returned as evidence, in the adapter's own form: for a search, its
    /// sources. No model request holds it, and no caller is sent it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_evidence: Option<Content>,
    /// The position after the last `turn.message` event of a caller whose
    /// parts were in the request this message answers. A part that arrived
    /// later enters the context after this message, so a context read from
    /// the log is the context the model was sent (RUN-7, AGENT-47). Absent
    /// where the request held no such part that an earlier request did not
    /// hold.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<u64>,
    /// The size in tokens of the context, this message included, as the
    /// model service counted it, where it did. A context read from the log
    /// is measured from it as the run that received it was (AGENT-19).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
}

/// A complete message of a model (AGENT-25).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelMessage {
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
    /// What only the raw records hold. It is in the store and in an export,
    /// and is never sent to a caller (RUN-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<ModelMessageRaw>,
}

//
// Tool calls
//

/// Where a model view was cut to its tool's bound (AGENT-53).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Cut {
    /// The size of what the model was shown, in bytes.
    pub shown_bytes: u64,
    /// The size of the whole view, in bytes.
    pub whole_bytes: u64,
}

impl Cut {
    /// The text a view is cut from: its text, a blank line, and its fields.
    pub fn whole(text: String, fields: Option<&Value>) -> String {
        match fields {
            None => text,
            Some(fields) if text.is_empty() => fields.to_string(),
            Some(fields) => format!("{text}\n\n{fields}"),
        }
    }

    /// The text a cut view ends with. It is not counted in `shown_bytes`.
    pub fn note(&self) -> String {
        let (shown, whole) = (self.shown_bytes, self.whole_bytes);
        format!("\n[The output was cut: {shown} of its {whole} bytes are shown.]")
    }
}

/// A model view as the model was shown it: with a handle at each referent
/// and no identifier (AGENT-32).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShownView {
    /// The text.
    pub text: String,
    /// Typed fields.
    #[serde(
        default,
        deserialize_with = "crate::raw::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub fields: Option<Value>,
    /// Attachments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    /// Where the view was cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut: Option<Cut>,
}

/// The fixed text of a withheld outcome's view (AGENT-27).
pub const WITHHELD_TEXT: &str = "The outcome is withheld from this conversation.";

/// What a view's text ends with for each attachment that is left out of it
/// (AGENT-48).
pub const ATTACHMENT_DROPPED: &str =
    "\n[An attachment is not shown: its type or its size is outside the bounds of this session.]";

/// What a withheld outcome's view holds after [`WITHHELD_TEXT`] where the
/// session holds the value: the text before the value's handle, and the text
/// after it.
const HELD_TEXT: (&str, &str) = (
    " The session holds it as ",
    ", which a tool may be given where it takes a reference.",
);

impl ShownView {
    /// The view of a withheld outcome: the fixed text, and the handle that
    /// names the value the session holds, where it holds one (AGENT-27).
    pub fn withheld(held: Option<&Handle>) -> Self {
        let mut text = String::from(WITHHELD_TEXT);
        if let Some(handle) = held {
            text.push_str(HELD_TEXT.0);
            text.push_str(handle.as_str());
            text.push_str(HELD_TEXT.1);
        }
        Self {
            text,
            fields: None,
            attachments: Vec::new(),
            cut: None,
        }
    }

    /// The handle a view of a withheld outcome names, where the view is one
    /// and names one.
    pub fn held(&self) -> Option<Handle> {
        let rest = self.text.strip_prefix(WITHHELD_TEXT)?;
        let handle = rest.strip_prefix(HELD_TEXT.0)?.strip_suffix(HELD_TEXT.1)?;
        (self.fields.is_none() && self.attachments.is_empty() && self.cut.is_none())
            .then(|| Handle(handle.into()))
    }
}

/// The kind of the referent that names a value a session holds and its model
/// may not be shown (AGENT-38).
pub const HELD_KIND: &str = "held-value";

impl HeldValue {
    /// The identity of the value held for the withheld outcome of `call`. It
    /// is derived from the call and not from the value, so the handle the
    /// model is shown says nothing of the value (AGENT-27).
    pub fn identity(call: &CallId) -> String {
        format!("held:{call}")
    }

    /// A held part names only its call and position, never its content.
    pub fn part_identity(call: &CallId, index: u32) -> String {
        format!("part:{}:{call}:{index}", call.as_str().len())
    }
}

/// An outcome as the model was shown it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ShownOutcome {
    /// The disposition the model was shown.
    pub disposition: Disposition,
    /// The view the model was shown. For a withheld outcome it is the fixed
    /// text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<ShownView>,
}

/// The record of a tool call (AGENT-51, AH-TOOL-3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolCallRecord {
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
    /// The outcome.
    pub outcome: ShownOutcome,
    /// When the call started.
    pub started: Timestamp,
    /// When the call ended.
    pub ended: Timestamp,
    /// The decisions of the gate and of the check of the outcome's label.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<Decision>,
    /// The `delegate` call of the parent's run that started this run, for a
    /// call of a child that is not a read (AGENT-55).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegate: Option<CallId>,
    /// The receipts the call supplied, by name. A run resumed from the log
    /// reads them here, so it owes only what it owed when the process ended
    /// (AGENT-15).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receipts: Vec<String>,
}

/// The parts of a tool call that only the run's raw records hold (AGENT-51,
/// RUN-10).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolCallRaw {
    /// The original structured view when its parts need more than the inline bound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_view: Option<Content>,
    /// The whole input.
    pub input: Content,
    /// The outcome as the provider returned it. Absent where no provider was
    /// invoked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<ToolOutcome>,
    /// The label the loop gave the outcome under the provider's trust kind
    /// (TOOL-8). Absent where the outcome has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
}

//
// Handles
//

/// How a session came to hold a handle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HandleSource {
    /// The outcome of this call listed the referent (AGENT-35).
    Outcome(CallId),
    /// The parent named the handle in this `delegate` call (AGENT-40).
    Parent(CallId),
    /// The worker admitted this named request input (EFFECT-62).
    Request(String),
}

/// A value a session holds behind a handle and its model may not be shown:
/// a withheld result, or a child's return (AGENT-38).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HeldValue {
    /// Whether the harness had to assume the confidentiality of the value.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub label_assumed: bool,
    /// The value's label.
    pub label: Label,
    /// The value.
    pub content: Content,
}

/// One entry of a session's handle table (AGENT-37).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HandleEntry {
    /// The handle.
    pub handle: Handle,
    /// What it names.
    pub referent: Referent,
    /// How the session came to hold it.
    pub source: HandleSource,
    /// The value it names, where the session holds the value itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<HeldValue>,
}

/// A session's handle table. It is as sensitive as the addresses in it, and
/// no message of the control protocol holds an entry of it (AH-CFC-19,
/// RUN-10).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HandleTable {
    /// The record's schema.
    pub schema: Stamp<HandleTable>,
    /// The session.
    pub session: SessionId,
    /// The entries, in the order they were minted.
    pub entries: Vec<HandleEntry>,
}

//
// Children and the terminal report
//

/// A child run, as its parent's records name it (AGENT-43, AH-DEL-5).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChildRecord {
    /// The `delegate` call that started the child.
    pub call: CallId,
    /// The child's session.
    pub session: SessionId,
    /// The child's run.
    pub run: RunId,
    /// The child's profile.
    pub profile: ProfileName,
    /// The child's terminal state. Absent while the child runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<TerminalState>,
    /// Where the child's records are: the name of its directory under the
    /// work root, and under `children` in an export.
    pub records: String,
}

/// A resource one of a run's outcomes named, with the call that named it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CallResource {
    /// The call whose outcome named the resource.
    pub call: CallId,
    /// The resource.
    pub resource: Resource,
}

/// The most sources a terminal report lists.
const REPORTED_SOURCES: usize = 1000;

/// A source that the model of a run was shown, with the calls that read it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReportedSource {
    /// The source, and whether one of the calls showed the model all of it.
    #[serde(flatten)]
    pub read: SourceRead,
    /// The label of what the harness showed, including the visible parts.
    /// Absent when neither the view nor any visible part has a label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    /// The calls, in the order of their outcomes.
    pub calls: Vec<CallId>,
}

/// What a run read, apart from its children, each of which has a report of
/// its own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReportedSources {
    /// The sources, in the order in which they were first read. A source that
    /// was read again at the same revision is listed once.
    pub listed: Vec<ReportedSource>,
    /// How many more reads of a source there were. The events hold them.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub left_out: u64,
}

fn is_zero(count: &u64) -> bool {
    *count == 0
}

impl ReportedSources {
    /// Whether the run read nothing that a tool named.
    pub fn is_empty(&self) -> bool {
        self.listed.is_empty()
    }

    /// Adds the sources of `outcome`. One that was withheld showed the model
    /// nothing.
    pub fn add(&mut self, outcome: &ToolCallOutcome, observed: Option<&Label>) {
        let shown = &outcome.record.outcome;
        let (Some(view), Some(raw)) = (&shown.view, &outcome.raw) else {
            return;
        };
        let Some(returned) = &raw.outcome else {
            return;
        };
        if matches!(shown.disposition, Disposition::Withheld { .. }) {
            return;
        }
        let attached = returned.view.as_ref().map_or(0, |v| v.attachments.len());
        let whole = view.cut.is_none()
            && view.attachments.len() == attached
            && !outcome
                .record
                .decisions
                .iter()
                .any(|d| d.verdict == Verdict::Withheld);
        let label = observed.or(raw.label.as_ref());
        for source in &returned.sources {
            let read = SourceRead {
                whole: source.whole && whole,
                ..source.clone()
            };
            let known = self
                .listed
                .iter_mut()
                .find(|listed| listed.read.source == read.source && listed.label.as_ref() == label);
            if let Some(known) = known {
                known.read.whole |= read.whole;
                if known.calls.last() != Some(&outcome.record.call) {
                    known.calls.push(outcome.record.call.clone());
                }
            } else if self.listed.len() < REPORTED_SOURCES {
                self.listed.push(ReportedSource {
                    read,
                    label: label.cloned(),
                    calls: vec![outcome.record.call.clone()],
                });
            } else {
                self.left_out += 1;
            }
        }
    }
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum RunOutcome {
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
        /// How the turn ended, as the model stated it with `finish`. A run
        /// whose model stopped without calling `finish` ended `completed`
        /// (AGENT-16).
        ending: Ending,
    },
    /// The run failed.
    Failed {
        /// The failure.
        failure: Failure,
    },
    /// The run was canceled.
    Cancelled,
}

/// The terminal report of a run, as the store and an export hold it
/// (AH-ART-1, AH-USAGE-6). A caller is sent a `SentReport`, which does not
/// say how a resource is found (RUN-10).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TerminalReport {
    /// The record's schema.
    pub schema: Stamp<TerminalReport>,
    /// The session.
    pub session: SessionId,
    /// The turn.
    pub turn: TurnId,
    /// The run.
    pub run: RunId,
    /// How the run ended.
    pub outcome: RunOutcome,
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
    pub resources: Vec<CallResource>,
    /// What the run read (TOOL-6).
    #[serde(default, skip_serializing_if = "ReportedSources::is_empty")]
    pub sources: ReportedSources,
}

/// Policy codes shared by the command gate and independent replay.
pub mod write_reason {
    pub const FITS: &str = "cfc_enforce_explicit_write_fits_sink";
    pub const EXCEEDS: &str = "cfc_enforce_explicit_write_exceeds_sink";
    pub const UNKNOWN: &str = "cfc_enforce_explicit_write_label_unknown";
    pub const DIRECT: &str = "cfc_enforce_explicit_requires_direct_command";
    pub const OBSERVED: &str = "cfc_observe_write_fits_sink";
    pub const WARNING: &str = "enforce-strict would refuse this write without a direct command.";
}
