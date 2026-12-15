//! What a tool provider describes, is given, and returns (TOOL-2 to TOOL-12).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ids::{CallId, Class, Digest, RunId, SessionId, Timestamp, ToolName},
    label::Label,
    prompt::PromptEvidence,
    usage::Usage,
};

/// What the loop does with the label of a provider's outcome (TOOL-8). The
/// session's configuration sets it, and nothing a provider returns changes
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum TrustKind {
    /// The loop accepts the label. An outcome with no label is withheld under
    /// an enforcing mode.
    Mediator,
    /// The loop ignores the label and assigns the one the kernel gives an
    /// external ingest of the origin the provider states.
    LabeledByOrigin,
    /// The loop joins the label with the default label the configuration
    /// gives the provider.
    Unvouched,
}

/// The effect class of one call (TOOL-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum EffectClass {
    /// The call changes nothing.
    Read,
    /// The call changes something the deployment holds.
    Change,
    /// The call changes something outside the deployment.
    External,
}

/// The effect class a descriptor states for a tool (TOOL-2, TOOL-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ToolEffect {
    /// Every call changes nothing.
    Read,
    /// Every call changes something the deployment holds.
    Change,
    /// Every call changes something outside the deployment.
    External,
    /// The class depends on the input, and the provider states it for each
    /// call before the gate.
    ByInput,
}

/// Where a tool runs (TOOL-11).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RunsIn {
    /// In the sandbox.
    Sandbox,
    /// In the harness's process, on the machine outside the sandbox.
    Process,
    /// In a service.
    Service,
}

/// Something a run owes before it may end (AGENT-15), as a tool's descriptor
/// declares it and as a record names it. A profile declares it as a
/// `ProfileOwed`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Owed {
    /// A result that satisfies a JSON Schema, supplied with `submit_result`.
    Result {
        /// The JSON Schema of the result.
        schema: Value,
    },
    /// A receipt that a tool provider names.
    Receipt {
        /// The receipt's name.
        name: String,
    },
}

/// A position of a tool's input that takes a reference (TOOL-2, AGENT-36).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReferencePosition {
    /// The position, as a JSON Pointer into the input.
    pub pointer: String,
    /// The kind of referent the position accepts, where it accepts one kind
    /// (TOOL-43).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// The descriptor of a tool (TOOL-2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ToolDescriptor {
    /// The tool's name.
    pub name: ToolName,
    /// A title for a person.
    pub title: String,
    /// The description for the model. It reaches a model as quoted material
    /// (AGENT-8).
    pub description: String,
    /// The JSON Schema of the input.
    pub input_schema: Value,
    /// The effect class.
    pub effect: ToolEffect,
    /// The positions of the input that are references.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<ReferencePosition>,
    /// Whether a call may run beside other reads (AGENT-13).
    pub concurrent: bool,
    /// For how many milliseconds a call is repeatable: sending it again with
    /// the same identifier in that time causes its effect once. Absent for a
    /// tool that is not repeatable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repeatable_for_ms: Option<u64>,
    /// Where the tool runs.
    pub runs_in: RunsIn,
    /// What a run that uses the tool comes to owe.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owes: Vec<Owed>,
    /// The bound on the size of a model view, in bytes (AGENT-53).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view_bytes: Option<u64>,
}

/// The context of a call: everything of the session a provider is given
/// (TOOL-5). The signal that a call is canceled travels beside it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CallContext {
    /// The call's identifier.
    pub call: CallId,
    /// The session's identifier.
    pub session: SessionId,
    /// The run's identifier.
    pub run: RunId,
    /// The session's ceiling.
    pub ceiling: Label,
    /// The conversation's label as it stood at the response that made the
    /// call (AGENT-29).
    pub conversation: Label,
    /// The evidence of the turn's direct commands.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<PromptEvidence>,
    /// In a child, the `delegate` call of the parent's run that started it
    /// (AGENT-55). Absent outside a child.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegate: Option<CallId>,
    /// When the call is to have an outcome.
    pub deadline: Timestamp,
}

/// On whom a pending call waits (TOOL-6).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PendingOn {
    /// A person has to approve or perform something.
    Person,
    /// The provider has not finished.
    Provider,
}

/// The disposition of a tool outcome (TOOL-6).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum Disposition {
    /// The call did what was asked.
    Ok,
    /// The call failed.
    Failed {
        /// The class of the failure.
        class: Class,
        /// Whether the model can correct the call (AGENT-14).
        correctable: bool,
    },
    /// The call was refused.
    Refused {
        /// The class of the refusal.
        class: Class,
    },
    /// The outcome's content may not be shown to the model.
    Withheld {
        /// The class the model is shown with the fixed text (AGENT-27).
        class: Class,
    },
    /// The call has no outcome yet.
    Pending {
        /// On whom it waits.
        on: PendingOn,
    },
}

/// A file under the work root, named by the digest of its content
/// (AGENT-48).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FileRef {
    /// The digest of the file's content, which is its name.
    pub digest: Digest,
    /// The file's size in bytes.
    pub bytes: u64,
    /// The media type of the content, where it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
}

/// Content that is either in the record or in a file beside the store
/// (AGENT-48).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Content {
    /// The content itself.
    Inline(Value),
    /// The file that holds the content.
    File(FileRef),
}

/// One run of a model view's text (TOOL-7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Span {
    /// Text.
    Text(String),
    /// The referent at this position of the outcome's list of referents. The
    /// loop puts the referent's handle here.
    Referent(u32),
}

/// A position of a model view's typed fields that names a referent
/// (TOOL-7).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FieldReferent {
    /// The position, as a JSON Pointer into `fields`. The loop puts the
    /// referent's handle there.
    pub pointer: String,
    /// The referent's position in the outcome's list of referents.
    pub referent: u32,
}

/// An attachment of a model view (AGENT-48).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Attachment {
    /// The digest of the attachment's bytes, which names its file.
    pub digest: Digest,
    /// The media type.
    pub media_type: String,
    /// The size in bytes.
    pub bytes: u64,
}

/// What the model may be shown of an outcome, as a provider returns it
/// (TOOL-6, TOOL-7). It holds no address and no identifier.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelView {
    /// The text, with each referent named by its position.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text: Vec<Span>,
    /// Typed fields.
    #[serde(
        default,
        deserialize_with = "crate::raw::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub fields: Option<Value>,
    /// The positions of `fields` that name a referent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub field_referents: Vec<FieldReferent>,
    /// Attachments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
}

/// Something a model view names (TOOL-6).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Referent {
    /// The referent's identity, such as an address. A model is never shown
    /// it.
    pub identity: String,
    /// The kind of thing it is.
    pub kind: String,
    /// The space that holds it, where it is in one (TOOL-43).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// The referent's label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    /// A summary of its shape.
    pub shape: String,
}

/// Something durable a call created outside the session (TOOL-6, AH-TOOL-9).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Resource {
    /// The kind of resource.
    pub kind: String,
    /// How it is found.
    pub locator: String,
    /// How long it is kept.
    pub retention: String,
    /// How it is removed.
    pub removal: String,
}

/// The outcome of a tool call, as a provider returns it (TOOL-6).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolOutcome {
    /// The disposition.
    pub disposition: Disposition,
    /// What the model may be shown, within the tool's bound on size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<ModelView>,
    /// The whole output, for the run's records and not for the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<Content>,
    /// The label of the model view. What the loop does with it depends on the
    /// provider's trust kind (TOOL-8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    /// The things the view names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub referents: Vec<Referent>,
    /// What a model call inside the provider consumed, if there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// Anything durable the call created outside the session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<Resource>,
}

/// Whether what a provider depends on is reachable (TOOL-10).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Health {
    /// Whether the provider can serve calls.
    pub reachable: bool,
    /// What is not reachable, for an operator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}
