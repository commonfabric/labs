//! Profiles (RUN-13) and everything one holds.
//!
//! A profile is checked against its schema before a session is accepted, and
//! a field outside the schema refuses it (RUN-14). Every type of this module
//! therefore refuses a field it does not know, unlike the records and the
//! protocol's messages.

use std::path::{Component, Path, PathBuf};
use std::{borrow::Cow, collections::BTreeMap, fmt, num::NonZeroU32};

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    ids::{Digest, ProfileName, ProviderName, ToolName},
    label::Label,
    raw::ResultSchema,
    tool::{Owed, TrustKind},
};

/// The first line of the text that shows a model the schema of the result its
/// run owes, whoever writes that text (AGENT-15).
pub const RESULT_SCHEMA_HEADING: &str = "Result schema (JSON):";

/// How many times the loop reminds a model that stops while its run owes
/// something, where the profile states no number (AGENT-15).
pub const DEFAULT_OWED_REMINDERS: u32 = 2;

/// How many child runs of a run go on at the same time, where the profile
/// states no number (AGENT-13).
pub const DEFAULT_CHILD_RUNS_AT_ONCE: NonZeroU32 = NonZeroU32::new(4).unwrap();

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
    /// How many times one model request is sent before the run fails: the
    /// first attempt and each retry (AGENT-17).
    pub model_attempts: NonZeroU32,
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

/// A share of a whole: a number greater than 0 and at most 1.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct Share(f64);

/// A number that is not a share.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InvalidShare(pub f64);

impl fmt::Display for InvalidShare {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} is not a share, which is greater than 0 and at most 1",
            self.0
        )
    }
}

impl std::error::Error for InvalidShare {}

impl Share {
    /// Returns `value` as a share, or the refusal where it is not greater
    /// than 0 and at most 1.
    pub fn new(value: f64) -> Result<Self, InvalidShare> {
        Self::try_from(value)
    }

    /// The share as a number.
    pub fn get(self) -> f64 {
        self.0
    }
}

impl TryFrom<f64> for Share {
    type Error = InvalidShare;

    fn try_from(value: f64) -> Result<Self, InvalidShare> {
        if value > 0.0 && value <= 1.0 {
            Ok(Self(value))
        } else {
            Err(InvalidShare(value))
        }
    }
}

impl From<Share> for f64 {
    fn from(share: Share) -> f64 {
        share.0
    }
}

impl JsonSchema for Share {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "Share".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({ "type": "number", "exclusiveMinimum": 0, "maximum": 1 })
    }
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
        share: Share,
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

impl Mount {
    /// A mount path in a recorded profile is absolute and has no parent traversal.
    pub fn clean(path: &Path) -> bool {
        path.is_absolute() && !path.components().any(|c| matches!(c, Component::ParentDir))
    }

    /// Locate the most specific mount of a guest path without consulting
    /// the host filesystem. A replay has only the recorded table.
    pub fn locate<'a, 'b>(entries: &'a [Mount], path: &'b Path) -> Option<(&'a Mount, &'b Path)> {
        if !Self::clean(path) {
            return None;
        }
        entries
            .iter()
            .filter_map(|m| path.strip_prefix(&m.target).ok().map(|rest| (m, rest)))
            .max_by_key(|(m, _)| Path::new(&m.target).components().count())
    }

    /// The mount and guest path named by a file tool.
    pub fn file<'a>(
        entries: &'a [Mount],
        cwd: &str,
        name: &str,
        change: bool,
    ) -> Option<(&'a Mount, PathBuf)> {
        let path = Path::new(cwd).join(name);
        let (mount, rest) = Self::locate(entries, &path)?;
        if rest == Path::new("") || (change && !mount.writable) || name.contains('\0') {
            return None;
        }
        // Remove redundant separators and current-directory components
        // after locate has excluded every parent traversal.
        Some((mount, path.components().collect()))
    }

    /// Only a well-formed shell request receives the whole mount table.
    pub fn valid_shell(input: &Value) -> bool {
        fn valid_terminal(s: &str) -> bool {
            s.len() <= 32
                && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        }

        input["command"].as_str().is_some_and(|s| !s.contains('\0'))
            && input
                .get("terminal")
                .and_then(Value::as_str)
                .is_none_or(valid_terminal)
    }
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

/// Who can read what a tool receives (AGENT-56).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Recipient {
    /// Only the configured service. Later requests cannot recover the input.
    Deployment,
    /// Anyone who may see the input or retrieve it later.
    Everyone,
}

impl From<Recipient> for commonfabric_core_kernel::Recipient {
    fn from(to: Recipient) -> Self {
        match to {
            Recipient::Deployment => Self::Service,
            Recipient::Everyone => Self::Everyone,
        }
    }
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

/// Where the model reads the schema of the result its run owes (AGENT-15).
/// The words of a schema are its author's, so the place follows from who
/// wrote it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SchemaPlace {
    /// After the profile's instructions and with their authority. The author
    /// of the profile wrote the schema.
    Instructions,
    /// In a part of the prompt that the caller sends, with that part's label.
    /// Somebody else wrote the schema, so the instructions say that there is
    /// one and hold none of its words.
    Prompt,
}

/// Something a run owes before it may end, as a profile declares it
/// (AGENT-15). It is `Owed` with a profile's refusal of a field it does not
/// know.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ProfileOwed {
    /// A result that satisfies a JSON Schema, supplied with `submit_result`.
    Result {
        /// The JSON Schema of the result.
        schema: ResultSchema,
        /// Where the model reads the schema. A session opened with a profile
        /// that does not say is shown it after the instructions, and its
        /// snapshot says so. A snapshot that does not say was written before
        /// a schema had a place, and its model is shown none of the schema.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shown: Option<SchemaPlace>,
    },
    /// A receipt that a tool provider names.
    Receipt {
        /// The receipt's name.
        name: String,
    },
}

impl From<ProfileOwed> for Owed {
    fn from(owed: ProfileOwed) -> Self {
        match owed {
            ProfileOwed::Result { schema, .. } => Self::Result {
                schema: schema.value().clone(),
            },
            ProfileOwed::Receipt { name } => Self::Receipt { name },
        }
    }
}

/// A secret as a profile holds it: the secret itself. It is written
/// `{"value": "..."}`.
///
/// The types of a profile that hold a secret take the secret's type as a
/// parameter, and the name of a secret's schema is what the names of their
/// schemas start with: nothing for a profile, and `Snapshot` for the profile
/// of a snapshot.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretValue {
    /// The secret.
    pub value: String,
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The secret is not printed, which keeps it out of logs and of
        // failure messages.
        formatter.write_str("SecretValue(..)")
    }
}

impl JsonSchema for SecretValue {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "type": "object",
            "properties": { "value": { "description": "The secret.", "type": "string" } },
            "required": ["value"],
            "additionalProperties": false,
        })
    }
}

/// A secret as a snapshot holds it: the digest of the secret, and never the
/// secret (AH-INV-2). It is written `{"digest": "..."}`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecretDigest {
    /// The digest of the secret.
    pub digest: Digest,
}

impl JsonSchema for SecretDigest {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        "Snapshot".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let digest = generator.subschema_for::<Digest>();
        json_schema!({
            "type": "object",
            "properties": { "digest": digest },
            "required": ["digest"],
            "additionalProperties": false,
        })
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
#[schemars(rename = "{S}ToolEndpoint")]
pub struct ToolEndpoint<S = SecretValue> {
    /// Where to connect.
    pub connect: EndpointAddress,
    /// The secret every request to the endpoint carries (TOOL-41).
    pub secret: S,
    /// Who learns the input, including values passed by handle.
    pub recipient: Recipient,
    /// An object of the caller's own, which is sent with every call and
    /// never read. A product's identifiers travel here (TOOL-46).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<Map<String, Value>>,
}

/// What supplies a provider's tools.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[schemars(rename = "{S}ProviderSource")]
pub enum ProviderSource<S = SecretValue> {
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
    ToolEndpoint(ToolEndpoint<S>),
}

/// A profile's entry for one provider (RUN-13).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(rename = "{S}ProviderEntry")]
pub struct ProviderEntry<S = SecretValue> {
    /// The name the profile gives the provider.
    pub name: ProviderName,
    /// What supplies the provider's tools.
    pub source: ProviderSource<S>,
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

impl<S> ProviderEntry<S> {
    /// A destination outside the deployment can expose the input even
    /// when a deployment service forwards the request (AGENT-56).
    pub fn recipient(&self) -> Option<Recipient> {
        match (&self.source, &self.destination) {
            (_, Some(_)) => Some(Recipient::Everyone),
            (ProviderSource::ToolEndpoint(endpoint), None) => Some(endpoint.recipient),
            (_, None) => None,
        }
    }
}

/// The recipient of a call and whether it changes something there (AGENT-56).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Leaving {
    pub to: Recipient,
    pub changes: bool,
}

impl<S> ProviderEntry<S> {
    /// A built-in change updates local state, such as a browser's current
    /// page. A change at a tool endpoint updates the endpoint. A Fabric
    /// verb with an outside effect passes the input to the deployment,
    /// which checks the eventual recipient when the effect leaves.
    pub fn leaving(
        &self,
        effect: crate::EffectClass,
        runs_in: crate::RunsIn,
        network: &NetworkPosture,
    ) -> Option<Leaving> {
        use crate::{EffectClass, RunsIn};
        let external = effect == EffectClass::External;
        let networked = runs_in == RunsIn::Sandbox && !matches!(network, NetworkPosture::None {});
        let to = self.recipient().or_else(|| {
            (networked || external).then_some(if matches!(&self.source, ProviderSource::BuiltIn { provider, .. } if provider == "fabric") {
                Recipient::Deployment
            } else {
                Recipient::Everyone
            })
        })?;
        let endpoint = matches!(self.source, ProviderSource::ToolEndpoint(_));
        Some(Leaving {
            to,
            changes: external || networked || endpoint && effect == EffectClass::Change,
        })
    }
}

impl Leaving {
    /// Applies the kernel's gate to the inputs held for this one call.
    pub fn may_leave(
        self,
        known: Option<&Label>,
        commands: &[crate::PromptEvidence],
        release: Option<usize>,
    ) -> Result<(), commonfabric_core_kernel::Check> {
        commonfabric_core_kernel::Recipient::from(self.to).may_leave(
            known.map(|v| &v.0),
            self.changes,
            commands.iter().map(|c| &c.influence.0),
            release,
        )
    }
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
///
/// `S` is the form of a secret. A profile holds each secret itself, and the
/// profile of a snapshot, `SnapshotProfile`, holds its digest.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(
    deny_unknown_fields,
    bound(serialize = "S: Serialize", deserialize = "S: Deserialize<'de>")
)]
#[schemars(rename = "{S}Profile")]
pub struct Profile<S = SecretValue> {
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
    /// Confidentiality of the material the host supplies in the prompt.
    #[serde(
        default,
        deserialize_with = "crate::label::prompt",
        skip_serializing_if = "Option::is_none",
        alias = "promptConfidentiality"
    )]
    #[schemars(with = "crate::Confidentiality")]
    pub prompt_confidentiality: Option<crate::Confidentiality>,
    /// The enforcement mode.
    pub enforcement: EnforcementMode,
    /// When the loop replaces the context.
    pub context_replacement: ContextReplacement,
    /// The providers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<ProviderEntry<S>>,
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
    pub owes: Vec<ProfileOwed>,
    /// How many times the loop reminds a model that stops while its run owes
    /// something. Absent, the loop reminds it `DEFAULT_OWED_REMINDERS` times
    /// (AGENT-15).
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
    /// How many child runs that only read may go on at the same time.
    /// Where the field is absent, four may (AGENT-13).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_runs_at_once: Option<NonZeroU32>,
}

/// A profile as a snapshot holds it: the profile a session was accepted
/// with, with the digest of each secret in place of the secret (AH-INV-2).
pub type SnapshotProfile = Profile<SecretDigest>;

impl<S> ToolEndpoint<S> {
    /// The endpoint with `convert` applied to its secret.
    pub fn map_secret<T>(self, convert: impl FnOnce(S) -> T) -> ToolEndpoint<T> {
        ToolEndpoint {
            connect: self.connect,
            secret: convert(self.secret),
            recipient: self.recipient,
            caller: self.caller,
        }
    }
}

impl<S> Profile<S> {
    /// The profile with `convert` applied to each secret. A harness makes
    /// the profile of a snapshot this way, with the function that digests a
    /// secret.
    pub fn map_secrets<T>(self, mut convert: impl FnMut(S) -> T) -> Profile<T> {
        let providers = self
            .providers
            .into_iter()
            .map(|entry| ProviderEntry {
                name: entry.name,
                source: match entry.source {
                    ProviderSource::BuiltIn { provider, settings } => {
                        ProviderSource::BuiltIn { provider, settings }
                    }
                    ProviderSource::ToolEndpoint(endpoint) => {
                        ProviderSource::ToolEndpoint(endpoint.map_secret(&mut convert))
                    }
                },
                trust: entry.trust,
                required: entry.required,
                tools: entry.tools,
                default_label: entry.default_label,
                mediator: entry.mediator,
                destination: entry.destination,
            })
            .collect();
        Profile {
            instructions: self.instructions,
            model: self.model,
            limits: self.limits,
            ceiling: self.ceiling,
            prompt_confidentiality: self.prompt_confidentiality,
            enforcement: self.enforcement,
            context_replacement: self.context_replacement,
            providers,
            loop_tools: self.loop_tools,
            child_profiles: self.child_profiles,
            mounts: self.mounts,
            working_directory: self.working_directory,
            network: self.network,
            skills: self.skills,
            owes: self.owes,
            owed_reminders: self.owed_reminders,
            attachments: self.attachments,
            idle_ms: self.idle_ms,
            pending_ms: self.pending_ms,
            child_runs_at_once: self.child_runs_at_once,
        }
    }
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
