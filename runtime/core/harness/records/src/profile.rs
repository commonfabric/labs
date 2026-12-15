//! Profiles (RUN-13) and everything one holds.
//!
//! A profile is checked against its schema before a session is accepted, and
//! a field outside the schema refuses it (RUN-14). Every type of this module
//! therefore refuses a field it does not know, unlike the records and the
//! protocol's messages.

use std::{collections::BTreeMap, fmt};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    ids::{Digest, ProfileName, ProviderName, ToolName},
    label::Label,
    tool::{Owed, TrustKind},
};

/// The fields of a profile that may repeat, which the capability description
/// lists (RUN-2, AH-CAP-2).
pub const REPEATABLE_PROFILE_FIELDS: &[&str] = &[
    "providers",
    "loop_tools",
    "child_profiles",
    "mounts",
    "skills",
    "owes",
];

/// How strictly a session applies labels (AGENT-33, AH-CFC-14).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum EnforcementMode {
    /// Nothing about labels is enforced.
    Disabled,
    /// Gaps are recorded and nothing is withheld.
    Observe,
    /// A label is required where the selected policy calls for one.
    EnforceExplicit,
    /// Every observation and every change requires its evidence.
    EnforceStrict,
}

/// One of the four tools the loop implements itself (AGENT-16).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LoopTool {
    /// Ends the turn.
    Finish,
    /// Supplies a result checked against the schema the run owes.
    SubmitResult,
    /// Sends a message to the caller.
    ReportProgress,
    /// Starts a child run.
    Delegate,
}

/// The model a session uses and the gateway entry it is reached through.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelChoice {
    /// The name of the gateway entry in the configuration.
    pub gateway: String,
    /// The model's name, as the gateway knows it.
    pub model: String,
    /// The controls the adapter passes to the model service, such as a
    /// reasoning effort (AH-INV-2).
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub controls: Map<String, Value>,
    /// The model service's own tools the profile turns on, such as a search
    /// the service runs (TOOL-29).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_tools: Vec<String>,
}

/// A limit on a run's cost.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CostLimit {
    /// The greatest amount.
    pub amount: f64,
    /// The currency of the amount.
    pub currency: String,
}

/// The limits of a run (AGENT-10).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    /// The greatest number of model requests.
    pub model_requests: u64,
    /// The greatest number of tool calls.
    pub tool_calls: u64,
    /// The greatest elapsed time, in milliseconds.
    pub elapsed_ms: u64,
    /// The greatest number of bytes of output.
    pub output_bytes: u64,
    /// The greatest size of the context, in tokens. Absent, the limit is the
    /// context size the adapter reports for the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// The greatest cost. Absent, the run has no limit on cost.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<CostLimit>,
}

/// The name of a limit, which a run that ends at one fails with
/// (AGENT-10, AH-LIFE-4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LimitName {
    /// The limit on model requests.
    ModelRequests,
    /// The limit on tool calls.
    ToolCalls,
    /// The limit on elapsed time.
    ElapsedTime,
    /// The limit on bytes of output.
    OutputBytes,
    /// The limit on the size of the context.
    ContextSize,
    /// The limit on cost.
    Cost,
}

/// When the loop replaces a session's context (AGENT-19).
///
/// A variant of a profile's tagged enum that holds nothing is written
/// `Never {}`: serde refuses an unknown field beside the tag of such a
/// variant, and skips one beside the tag of a unit variant.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "when", rename_all = "kebab-case", deny_unknown_fields)]
pub enum ContextReplacement {
    /// Never. A run whose context is full fails with the limit on the
    /// context's size.
    Never {},
    /// When the next request would pass a share of the model's context size.
    AtShare {
        /// The share, greater than 0 and at most 1.
        share: f64,
    },
}

/// A mount of the sandbox (TOOL-21, AH-CONT-2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Mount {
    /// The directory on the host.
    pub source: String,
    /// The path the sandbox sees it at.
    pub target: String,
    /// Whether a tool may write under it.
    pub writable: bool,
    /// The label of what the mount holds, where it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
}

/// The network posture of a profile (TOOL-24, AH-CONT-4).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "posture", rename_all = "kebab-case", deny_unknown_fields)]
pub enum NetworkPosture {
    /// No network.
    None {},
    /// The stated destinations and no other.
    Constrained {
        /// The destinations.
        destinations: Vec<String>,
    },
    /// General network access, which is reduced assurance (RUN-24).
    General {},
}

/// Where a tool's input goes when it leaves the deployment (AGENT-56).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Destination {
    /// The open internet.
    OpenInternet {},
    /// A tool endpoint.
    ToolEndpoint {},
    /// A site.
    Site {
        /// The site.
        site: String,
    },
}

/// A secret of a profile. A profile a caller sends holds the value, and a
/// snapshot holds only the digest (AH-INV-2).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Secret {
    /// The secret itself.
    Value(String),
    /// The digest of the secret.
    Digest(Digest),
}

impl fmt::Debug for Secret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // A secret's value is kept out of logs and of failure messages.
        match self {
            Self::Value(_) => formatter.write_str("Secret::Value(..)"),
            Self::Digest(digest) => write!(formatter, "Secret::Digest({digest})"),
        }
    }
}

/// Where a tool endpoint is reached (TOOL-40, TOOL-41).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum EndpointAddress {
    /// The path of a Unix socket.
    Unix(String),
    /// A loopback address with a port, such as `127.0.0.1:7801`.
    Loopback(String),
}

/// A tool endpoint: a program outside the harness that supplies tools
/// (TOOL-39).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ToolEndpoint {
    /// Where to connect.
    pub connect: EndpointAddress,
    /// The secret every request to the endpoint carries (TOOL-41).
    pub secret: Secret,
    /// The spaces whose addresses the endpoint may be sent (TOOL-43).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub spaces: Vec<String>,
    /// An object of the caller's own, which is sent with every call and
    /// never read. A product's identifiers travel here (TOOL-46).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Map<String, Value>>,
}

/// What supplies a provider's tools.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ProviderSource {
    /// A provider built into the binary.
    BuiltIn {
        /// The provider's name, as the capability description lists it.
        provider: String,
        /// The provider's own settings, which the provider checks when it is
        /// opened.
        #[serde(default, skip_serializing_if = "Map::is_empty")]
        settings: Map<String, Value>,
    },
    /// A tool endpoint.
    ToolEndpoint(ToolEndpoint),
}

/// A profile's entry for one provider (RUN-13).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProviderEntry {
    /// The name the profile gives the provider.
    pub name: ProviderName,
    /// What supplies the provider's tools.
    pub source: ProviderSource,
    /// The provider's trust kind (TOOL-8).
    pub trust: TrustKind,
    /// Whether the session requires the provider. A session is refused when
    /// a required provider does not open or is not healthy (RUN-14).
    pub required: bool,
    /// The tools allowed from the provider (TOOL-4).
    pub tools: Vec<ToolName>,
    /// The label joined with every outcome's label, for an unvouched
    /// provider (TOOL-8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_label: Option<Label>,
    /// The mediator that bounds what the provider's tools change, where a
    /// tool does not attach the conversation's label itself (AGENT-29).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mediator: Option<String>,
    /// Where a tool's input goes, where it leaves the deployment (AGENT-56).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub destination: Option<Destination>,
}

/// The bounds an attachment is tested against before a model is shown it
/// (AGENT-48, AH-OBS-2).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachmentBounds {
    /// The media types allowed.
    pub media_types: Vec<String>,
    /// The greatest size in bytes.
    pub max_bytes: u64,
}

/// A profile: the data a session is opened from (RUN-13).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    /// The instructions the model is given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instructions: Option<String>,
    /// The model and the gateway entry.
    pub model: ModelChoice,
    /// The limits of a run.
    pub limits: Limits,
    /// The ceiling: a bound on the label of anything the model may be shown
    /// (AGENT-26).
    pub ceiling: Label,
    /// The enforcement mode.
    pub enforcement: EnforcementMode,
    /// When the loop replaces the context.
    pub context_replacement: ContextReplacement,
    /// The providers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<ProviderEntry>,
    /// The loop's tools the session is offered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loop_tools: Vec<LoopTool>,
    /// The profiles a run may start a child with (AGENT-39).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub child_profiles: Vec<ProfileName>,
    /// The mounts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<Mount>,
    /// The working directory, as a path inside the mounts.
    pub working_directory: String,
    /// The network posture.
    pub network: NetworkPosture,
    /// The skills.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// What a run owes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub owes: Vec<Owed>,
    /// How many times the loop reminds a model that stops while its run owes
    /// something. Absent, the loop reminds it twice (AGENT-15).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owed_reminders: Option<u32>,
    /// The bounds on an attachment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<AttachmentBounds>,
    /// After how many milliseconds with no run in flight the session's
    /// providers are closed (TOOL-1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_ms: Option<u64>,
    /// For how many milliseconds a pending call may wait before it fails
    /// with the class `timeout` (TOOL-12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_ms: Option<u64>,
}

/// The named profiles `serve` reads from a file (RUN-13).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileSet {
    /// The profiles, by name.
    pub profiles: BTreeMap<ProfileName, Profile>,
}

/// The profile a session is opened from: a name, or the profile itself where
/// the configuration allows the connection to send one (RUN-13).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ProfileChoice {
    /// The name of a profile in the configuration.
    Name(ProfileName),
    /// The profile.
    Inline(Box<Profile>),
}
