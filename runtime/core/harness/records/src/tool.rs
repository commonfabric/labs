//! What a tool provider describes, is given, and returns (TOOL-2 to TOOL-12).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use commonfabric_core_kernel as kernel;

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
///
/// The classes are ordered by how far a call's effect reaches: `read`, then
/// `change`, then `external`. A call passes under a class when its own class
/// is not greater (AGENT-55).
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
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
    #[serde(alias = "write")]
    Change,
    /// Every call changes something outside the deployment.
    External,
    /// The class depends on the input, and the provider states it for each
    /// call before the gate.
    ByInput,
}

impl ToolEffect {
    /// The widest class a call of the tool can have: the class the
    /// descriptor states, and `external` for a tool whose class depends on
    /// the input.
    pub fn widest(self) -> EffectClass {
        match self {
            Self::Read => EffectClass::Read,
            Self::Change => EffectClass::Change,
            Self::External | Self::ByInput => EffectClass::External,
        }
    }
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

impl ToolDescriptor {
    /// The loop owns this argument only on closed objects where the
    /// provider cannot accept it. The provider receives its own schema.
    pub fn offers_release(&self) -> bool {
        let schema = &self.input_schema;
        schema["type"] == "object"
            && schema["additionalProperties"] == false
            && schema.get("properties").is_none_or(|properties| {
                properties
                    .as_object()
                    .is_some_and(|p| !p.contains_key("cf_release"))
            })
    }

    /// The zero-based index of the direct command selected by the one-based argument.
    pub fn release(&self, input: &Value) -> Option<usize> {
        self.offers_release().then_some(())?;
        let release = input.get("cf_release")?.as_object()?;
        if release.len() != 2 || release.get("reason")?.as_str()?.trim().is_empty() {
            return None;
        }
        usize::try_from(release.get("command")?.as_u64()?)
            .ok()?
            .checked_sub(1)
    }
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

impl Referent {
    /// Commits the input address and kind without disclosing either in the caller record.
    pub fn request_digest(&self) -> Digest {
        Digest::of(
            &serde_json::to_vec(&(&self.identity, &self.kind, &self.space, &self.shape))
                .expect("string tuple"),
        )
    }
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

/// What a tool read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Source {
    /// Rows of a query.
    Query {
        /// The query's address.
        address: String,
        /// The input it was given.
        #[serde(default, skip_serializing_if = "Value::is_null")]
        input: Value,
        /// The position of the space's log that the rows were read at. Absent
        /// where the tool does not know it, or read rows at several.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        position: Option<u64>,
        /// The position of the reader's own log in that space, where the
        /// query read rows of it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        user_position: Option<u64>,
        /// How many rows earlier results of the same read showed.
        before: u64,
        /// How many rows this result holds.
        rows: u64,
        /// Whether rows follow that neither this result nor an earlier one
        /// shows.
        more: bool,
    },
    /// A page of the web.
    Page {
        /// The URL that answered.
        url: String,
        /// The digest of what was read.
        digest: Digest,
    },
    /// A file.
    File {
        /// The file's path, as the tool's input names it.
        path: String,
        /// The digest of the file.
        digest: Digest,
    },
}

/// A source that the view of an outcome shows (TOOL-6). The view itself does
/// not hold it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SourceRead {
    /// The source.
    #[serde(flatten)]
    pub source: Source,
    /// Whether the view shows all of it.
    pub whole: bool,
}

impl SourceRead {
    /// The page at `url`, all of which the view shows.
    pub fn page(url: String, digest: Digest) -> Self {
        Self {
            source: Source::Page { url, digest },
            whole: true,
        }
    }

    /// The file at `path`, whose content is `bytes`. The view shows all of it.
    pub fn file(path: String, bytes: &[u8]) -> Self {
        let digest = Digest::of(bytes);
        Self {
            source: Source::File { path, digest },
            whole: true,
        }
    }
}

/// Where content came from, as a provider states it: the origin the kernel
/// reads for an external ingest (TOOL-8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum IngestSource {
    /// A message of a channel.
    Channel {
        /// The channel.
        channel: String,
        /// Who the channel delivers to.
        audience: String,
        /// Who sent the message.
        sender: String,
    },
    /// A fetch of a URL.
    UrlFetch {
        /// The URL that was asked for.
        url: String,
        /// The URL that answered, after every redirect.
        final_url: String,
    },
    /// A revision of a repository.
    Pinned {
        /// The repository's URL.
        url: String,
        /// The commit.
        commit_sha: String,
    },
    /// A tool of a skill.
    Tool {
        /// The skill.
        skill: String,
        /// The endpoint that answered.
        endpoint: String,
        /// Who the endpoint answers.
        audience: String,
    },
}

impl From<IngestSource> for kernel::IngestOrigin {
    fn from(source: IngestSource) -> Self {
        match source {
            IngestSource::Channel {
                channel,
                audience,
                sender,
            } => Self::Channel {
                channel,
                audience,
                sender,
            },
            IngestSource::UrlFetch { url, final_url } => Self::UrlFetch { url, final_url },
            IngestSource::Pinned { url, commit_sha } => {
                Self::Pinned(kernel::PinnedSource { url, commit_sha })
            }
            IngestSource::Tool {
                skill,
                endpoint,
                audience,
            } => Self::Tool {
                skill,
                endpoint,
                audience,
            },
        }
    }
}

/// The origin a provider states for an outcome's content. The loop reads it
/// for a provider whose trust kind is labeled by origin, and assigns the
/// label the kernel gives an external ingest of it (TOOL-8).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StatedOrigin {
    /// Where the content came from.
    pub origin: IngestSource,
    /// The origin the provider authenticated, which the kernel compares with
    /// `origin`. A fetch of a URL authenticates none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authenticated: Option<IngestSource>,
    /// When the provider received the content, as RFC 3339 in UTC.
    pub received_at: String,
    /// The SHA-256 digest of the content.
    pub value_digest: Digest,
}

/// A tool as a provider describes it: the descriptor's members, and the
/// label of the description. A description enters the model's context, so
/// its label joins the conversation's, and a tool whose description is above
/// the ceiling is not offered (AGENT-28).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(from = "CatalogRow")]
pub struct DescribedTool {
    /// Only a change may carry a host-declared sink.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sink: Option<crate::Sink>,
    /// The descriptor.
    #[serde(flatten)]
    pub descriptor: ToolDescriptor,
    /// The label of the description. What the loop does with it depends on
    /// the provider's trust kind, as for an outcome's label (TOOL-8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
}

#[derive(Deserialize, JsonSchema)]
struct CatalogRow {
    #[serde(flatten)]
    descriptor: ToolDescriptor,
    label: Option<Label>,
    #[schemars(with = "Option<crate::Sink>")]
    sink: Option<Value>,
}

impl From<CatalogRow> for DescribedTool {
    fn from(row: CatalogRow) -> Self {
        let sink = row
            .sink
            .filter(|_| row.descriptor.effect == ToolEffect::Change)
            .and_then(|value| crate::Sink::try_from(value).ok());
        Self {
            descriptor: row.descriptor,
            label: row.label,
            sink,
        }
    }
}

impl From<ToolDescriptor> for DescribedTool {
    fn from(descriptor: ToolDescriptor) -> Self {
        Self {
            descriptor,
            sink: None,
            label: None,
        }
    }
}

/// The bytes of an attachment in standard base64 with padding.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct AttachmentData(pub String);

impl std::fmt::Debug for AttachmentData {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "AttachmentData({} characters)", self.0.len())
    }
}

/// A JSON Pointer into the fields or the position of a span in the text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum PartPlace {
    /// A whole field, including the fields inside it.
    Field(String),
    /// One span, before substitution and cutting.
    Text(u32),
}

/// A part whose content can be withheld without hiding its existence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutcomePart {
    /// Where this part appears.
    pub at: PartPlace,
    /// Index in the outcome's label table.
    pub label: u32,
    /// The source of this part, when it differs from the enclosing source.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<StatedOrigin>,
}

/// The outcome of a tool call, as a provider returns it (TOOL-6).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolOutcome {
    /// The provider used a fallback for at least one observation in the
    /// view. Even a public fallback does not establish its confidentiality.
    #[serde(
        default,
        alias = "labelAssumed",
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub label_assumed: bool,
    /// The disposition.
    pub disposition: Disposition,
    /// What the model may be shown, within the tool's bound on size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<ModelView>,
    /// In an endpoint response, one base64 string per attachment in
    /// `view.attachments`, in order. Each decodes to the stated byte count
    /// and SHA-256 digest. The harness stores the files and omits this field
    /// from the recorded outcome.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachment_data: Vec<AttachmentData>,
    /// The whole output, for the run's records and not for the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<Content>,
    /// The label of the model view. What the loop does with it depends on the
    /// provider's trust kind (TOOL-8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
    /// Labels shared by the parts of this result.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<Label>,
    /// The outer label covers the order, count and existence of these parts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<OutcomePart>,
    /// The things the view names.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub referents: Vec<Referent>,
    /// What a model call inside the provider consumed, if there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
    /// Anything durable the call created outside the session.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub resources: Vec<Resource>,
    /// The sources that the view shows. A tool that cannot tell what it
    /// read, as a shell command cannot, names none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceRead>,
    /// The origin the provider states for the outcome's content, which the
    /// loop reads for a provider that is labeled by origin and for no other
    /// (TOOL-8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<StatedOrigin>,
    /// The receipts the outcome supplies, by name. A run that owed one of
    /// them owes it no longer (AGENT-15).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receipts: Vec<String>,
    /// The tools of the session that the provider describes again, because
    /// the plan behind them changed (TOOL-18). The loop ignores one whose
    /// name the session does not hold from this provider (TOOL-4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub described: Vec<DescribedTool>,
}

impl ToolOutcome {
    /// An outcome with the disposition `disposition` and nothing else.
    pub fn of(disposition: Disposition) -> Self {
        Self {
            label_assumed: false,
            disposition,
            view: None,
            attachment_data: Vec::new(),
            raw: None,
            label: None,
            labels: Vec::new(),
            parts: Vec::new(),
            referents: Vec::new(),
            usage: None,
            resources: Vec::new(),
            sources: Vec::new(),
            origin: None,
            receipts: Vec::new(),
            described: Vec::new(),
        }
    }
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
