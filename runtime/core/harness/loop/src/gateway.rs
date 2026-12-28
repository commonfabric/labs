//! The trait a model gateway's adapter implements (AGENT-20 to AGENT-25).
//!
//! The loop sends one attempt of a model request through [`Gateway::send`],
//! records the attempt as an event, and decides whether to send the request
//! again from what the failure states (AGENT-17). An adapter holds the wire
//! format, the credential, and the price table. It holds no part of a run.

use std::{num::NonZeroU32, sync::Arc};

use harness_records::{
    Attachment, AttemptId, Attribution, CallId, Class, CredentialBinding, Digest, Label,
    ModelChoice, PromptRole, RunId, SessionId, ShownOutcome, ToolName, Usage, WireFormat,
};
use serde_json::Value;

use crate::{
    provider::Fault,
    signal::{BoxFuture, Canceled},
};

/// A model service's own tool that the selected model supports, such as a
/// search the service runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeTool {
    /// The tool's name, as a profile's `native_tools` lists it.
    pub name: String,
    /// The label the configuration gives the destination that the tool sends
    /// a request's content to. A profile that turns the tool on sends a
    /// request only while the conversation's label flows to it (AGENT-56).
    pub destination: Label,
}

/// What an adapter and the model it was selected for support, and what the
/// configuration states of the model service (AGENT-20).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelSupport {
    /// The adapter's name, as the capability description lists it.
    pub adapter: String,
    /// The wire format the adapter speaks to the gateway, which the
    /// configuration states (AGENT-21).
    pub format: WireFormat,
    /// The model's context size in tokens, where the adapter knows it.
    pub context_tokens: Option<u64>,
    /// The model service's own tools the model supports.
    pub native_tools: Vec<NativeTool>,
    /// The names of the controls the adapter passes to the model service,
    /// such as a reasoning effort.
    pub controls: Vec<String>,
    /// Whether the model service compacts a context itself. An adapter that
    /// reports it serves a request whose purpose is [`Purpose::Summary`]
    /// with the service's own compaction (AGENT-19).
    pub compacts: bool,
    /// The label the gateway's entry of the configuration gives the model
    /// service. A session whose ceiling is not within it is refused, and
    /// every request is sent only while the conversation's label flows to it
    /// (AGENT-26, AGENT-56).
    pub service: Label,
    /// The owner of the credential the adapter uses, and where the
    /// credential came from (AGENT-22).
    pub credential: CredentialBinding,
}

/// Why the loop sends a model request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A step of a run: the model may respond with tool calls.
    Step,
    /// A replacement of context: the response's text is a summary of the
    /// request's context, and it holds no tool call (AGENT-19).
    Summary,
}

/// A tool as a model request offers it.
#[derive(Clone, Debug, PartialEq)]
pub struct OfferedTool {
    /// The tool's name.
    pub name: ToolName,
    /// The description for the model. A provider wrote it, so the adapter
    /// marks it as quoted material (AGENT-8).
    pub description: String,
    /// The JSON Schema of the input.
    pub input_schema: Value,
}

/// A tool call of a model's message in the context.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextCall {
    /// The call's identifier, which its outcome names.
    pub call: CallId,
    /// The tool, as the model named it.
    pub tool: String,
    /// The input, as the model wrote it.
    pub input: Value,
}

/// One item of a session's model context, in the order the model is shown
/// them. An adapter writes each in its wire format and adds nothing.
#[derive(Clone, Debug, PartialEq)]
pub enum ContextItem {
    /// A part of a prompt, with the role the loop gave it (AGENT-8,
    /// AGENT-50). The adapter keeps the roles apart in the request. A part
    /// is text or an image: a part that is text has no attachment, and a
    /// part that is an image has an empty text and one attachment.
    Prompt {
        /// The role.
        role: PromptRole,
        /// The text.
        text: String,
        /// The part's image. The adapter reads its bytes from the request's
        /// attachments by its digest, as it reads an outcome's. Its type
        /// and its size are within the profile's bounds (AGENT-48).
        attachments: Vec<Attachment>,
    },
    /// A message of the model.
    Model {
        /// The message's text.
        text: Option<String>,
        /// The message's tool calls, in order.
        calls: Vec<ContextCall>,
        /// What the adapter returned with the message so that it can send
        /// the message back, in the adapter's own form.
        continuation: Option<Value>,
    },
    /// The outcome of a tool call as the model is shown it: after the check
    /// of its label, with a handle at each referent, and cut to its tool's
    /// bound (AGENT-27, AGENT-32, AGENT-53). Its text is quoted material.
    Outcome {
        /// The call.
        call: CallId,
        /// The tool, as the model named it.
        tool: String,
        /// The outcome.
        outcome: ShownOutcome,
    },
    /// The summary that replaced the context before it. It is context and
    /// authorizes nothing (AGENT-19).
    Summary {
        /// The summary.
        text: String,
    },
}

/// Reads the bytes of an attachment that a context item names (AGENT-48).
pub trait Attachments: Send + Sync {
    /// The content of the session's file of this digest.
    fn read(&self, digest: &Digest) -> Result<Vec<u8>, Fault>;
}

/// One attempt of a model request. It borrows the session's context, so
/// building it copies nothing, and an adapter encodes it once.
#[derive(Clone, Copy)]
pub struct ModelRequest<'a> {
    /// The session.
    pub session: &'a SessionId,
    /// The run.
    pub run: &'a RunId,
    /// The attempt's identifier.
    pub attempt: &'a AttemptId,
    /// The attempt's number among those of its request, counted from 1.
    pub number: NonZeroU32,
    /// Why the request is sent.
    pub purpose: Purpose,
    /// The model, its controls, and the native tools the profile turns on.
    pub model: &'a ModelChoice,
    /// The instructions the profile gives the model.
    pub instructions: Option<&'a str>,
    /// What the harness tells the model of the result the run owes
    /// (AGENT-15). It has the instructions' authority and follows them as a
    /// message of its own: the schema in it often differs between runs whose
    /// instructions are the same, and a service that reuses a prompt it has
    /// read reuses the part before the first difference.
    pub owed_result: Option<&'a str>,
    /// The tools the session offers. Empty for a summary.
    pub tools: &'a [OfferedTool],
    /// The context.
    pub context: &'a [ContextItem],
    /// The attribution the request carries to the gateway. It travels with
    /// the request, and no variable of the process holds it (AGENT-24).
    pub attribution: &'a Attribution,
    /// The attachments the context names.
    pub attachments: &'a dyn Attachments,
    /// The signal that the run is canceled. The loop also drops the future
    /// that `send` returned (AGENT-18).
    pub canceled: &'a Canceled,
}

/// A tool call of a model's response.
#[derive(Clone, Debug, PartialEq)]
pub struct RequestedCall {
    /// The tool the model named.
    pub tool: String,
    /// The input the model wrote. Where the model wrote no JSON, the adapter
    /// returns what it wrote as a string, which no tool's schema accepts.
    pub input: Value,
}

/// The complete message of a model, with what the model service reported
/// (AGENT-20).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelResponse {
    /// The message's text.
    pub text: Option<String>,
    /// The tool calls, in the order the response gives.
    pub calls: Vec<RequestedCall>,
    /// What the adapter needs in order to send the message back in a later
    /// request, in its own form. The loop stores it and returns it in the
    /// context.
    pub continuation: Option<Value>,
    /// The model the service says answered, where it says so. A service
    /// often reports a more specific name than the one the profile selects,
    /// and a name that differs is not a failure. The loop records it in the
    /// attempt's usage record beside the selected model.
    pub model: Option<String>,
    /// What the native tools the service ran for this response returned as
    /// evidence, in the adapter's own form: for a search, its sources. The
    /// loop stores it with the message's raw record and returns it in no
    /// context; what the service needs in a later request is in
    /// `continuation`.
    pub native_evidence: Option<Value>,
    /// The usage the model service reported, with a counter it did not
    /// report absent, and with the cost the adapter estimated from the
    /// configured price table (AGENT-23).
    pub usage: Option<Usage>,
    /// The size in tokens of the context after this response, as the model
    /// service counted it, where its counters state that. The adapter knows
    /// which counters to add. The loop compares it with the threshold of
    /// AGENT-19 and adds no counters itself (AH-USAGE-3).
    pub context_tokens: Option<u64>,
}

/// An attempt that returned no message. Its detail and its usage are
/// boxed, so that a result of [`Gateway::send`] stays small whichever it
/// holds.
#[derive(Clone, Debug, PartialEq)]
pub struct GatewayFailure {
    /// True only when the adapter stopped this request because it observed
    /// cancellation. A completed failure remains an attempt even if the run
    /// was canceled in the same poll.
    pub canceled: bool,
    /// The class of the failure. The adapter states it, and a class the
    /// loop does not name is the adapter's own.
    pub class: Class,
    /// What failed, in words a caller may be shown.
    pub message: String,
    /// The operator's detail, which no model and no caller is shown.
    pub detail: Option<Box<str>>,
    /// Whether the request may be sent again, and after how many
    /// milliseconds. The run fails at once where it has no more time left
    /// than that. An adapter states it where the connection failed,
    /// where the stream ended before its last event, and where the service
    /// answered with status 408, 429, or 500 or above. Any other failure
    /// states `None` and fails the run at once (AGENT-17). A response cut at
    /// the service's limit on output is such a failure: it is not sent
    /// again (AGENT-20).
    pub retry_after_ms: Option<u64>,
    /// The usage the model service reported before the attempt failed.
    pub usage: Option<Box<Usage>>,
}

impl GatewayFailure {
    /// Reports an interrupted request before the adapter obtained a result.
    pub fn canceled() -> Self {
        Self {
            canceled: true,
            class: Class::gateway(),
            message: "The model request was canceled.".into(),
            detail: None,
            retry_after_ms: None,
            usage: None,
        }
    }
}

/// Receives the parts of a response in progress, which the callers that
/// follow the run are sent as notices (AGENT-25).
pub trait Parts: Send + Sync {
    /// The first part of a response arrived, whatever it holds. A refusal by
    /// a status is no response of a model. The service may have done work it
    /// charges for from here on, so the attempt has a usage record also
    /// where the service reports none (AGENT-23).
    fn arrived(&self);

    /// A part of the response's text arrived.
    fn text(&self, text: &str);
}

/// A gateway adapter, selected for one session (AGENT-20).
pub trait Gateway: Send + Sync {
    /// What the adapter and the selected model support. It is read once,
    /// when the session is opened, and recorded in the snapshot.
    fn support(&self) -> ModelSupport;

    /// Sends one attempt of a request, passes the parts of the response to
    /// `parts` as they arrive, and returns the complete message. The adapter
    /// sends the attempt to one gateway with one credential, and a failure
    /// moves the request to no other (AGENT-22). It does not send the
    /// request again itself: the loop does, so that each attempt is an
    /// event.
    fn send<'a>(
        &'a self,
        request: ModelRequest<'a>,
        parts: &'a dyn Parts,
    ) -> BoxFuture<'a, Result<ModelResponse, GatewayFailure>>;
}

/// Selects the gateway adapter of a session from the configuration.
pub trait Gateways: Send + Sync {
    /// The adapter for the model a profile chooses, with the credential of
    /// `credential_owner`. A profile that names no gateway entry or no model
    /// of the configuration is refused with the class `configuration`
    /// (AGENT-6).
    fn gateway(
        &self,
        model: &ModelChoice,
        credential_owner: Option<&str>,
    ) -> Result<Arc<dyn Gateway>, Fault>;
}
