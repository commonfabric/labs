//! The control protocol: the one protocol by which a program opens a session
//! and follows its work (RUN-6 to RUN-11).
//!
//! A message is one JSON object: a request, a response, an event, or a
//! notice. A reader skips a field it does not know.

use std::{borrow::Cow, collections::BTreeMap, fmt, num::NonZeroU32};

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _, de::IgnoredAny};
use serde_json::{Value, json};

use crate::{
    event::Notice,
    ids::{
        CallId, Class, IdempotencyKey, ProfileName, RequestId, RunId, SessionId, Timestamp,
        ToolName, TurnId,
    },
    label::Label,
    profile::{
        ContextReplacement, EnforcementMode, Limits, NetworkPosture, Profile, ProfileChoice, Share,
    },
    prompt::PromptPart,
    raw::{CallerRecord, RawJson},
    run::{Boundary, InputSummary, RunStatus},
    schema::{Record, SchemaRevision, Stamp},
    sent::{SentEvent, SentPart},
    snapshot::{ParentRef, ReducedAssurance, SuppliedAttribution},
    tool::PendingOn,
    usage::Money,
};

//
// Parameters and results of the methods (RUN-7)
//

/// The secret a connection presents (RUN-12).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct ConnectionSecret(pub String);

impl fmt::Debug for ConnectionSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The secret is not printed, which keeps it out of logs and of
        // failure messages.
        formatter.write_str("ConnectionSecret(..)")
    }
}

/// The parameters of `connect`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectParams {
    /// The secret `serve` wrote beside its socket. A caller on standard
    /// input and output is the process that started the harness and
    /// presents none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret: Option<ConnectionSecret>,
    /// The keys of the sessions the connection asks to see: the idempotency
    /// keys those sessions were opened with.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<IdempotencyKey>,
}

/// A session that a key of `connect` named.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyedSession {
    /// The key.
    pub key: IdempotencyKey,
    /// The session that was opened with it.
    pub session: SessionId,
}

/// The result of `connect`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ConnectResult {
    /// The sessions the presented keys named, which the connection now
    /// sees. A key that named no session is not listed.
    pub sessions: Vec<KeyedSession>,
}

/// The parameters of `describe`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DescribeParams {
    /// A profile to describe a session of. With one, the harness opens the
    /// profile's providers and the description says what such a session
    /// would be offered (RUN-2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileChoice>,
    /// Where the profile is sent with the request: every child profile it
    /// names that the configuration's profiles do not hold, by name, as
    /// `session.open` takes them (RUN-13).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub child_profiles: BTreeMap<ProfileName, Profile>,
}

/// A profile's limits, as a description states them. A description skips a
/// member it does not know, where a profile's `Limits` refuses one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DescribedLimits {
    /// The greatest number of model requests.
    pub model_requests: u64,
    /// The greatest number of tool calls.
    pub tool_calls: u64,
    /// The greatest elapsed time, in milliseconds.
    pub elapsed_ms: u64,
    /// The greatest number of bytes of output.
    pub output_bytes: u64,
    /// How many times one model request is sent before the run fails.
    pub model_attempts: NonZeroU32,
    /// The greatest size of the context, in tokens, where the profile
    /// states one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_tokens: Option<u64>,
    /// The greatest cost, where the profile states one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost: Option<Money>,
}

impl From<&Limits> for DescribedLimits {
    fn from(limits: &Limits) -> Self {
        Self {
            model_requests: limits.model_requests,
            tool_calls: limits.tool_calls,
            elapsed_ms: limits.elapsed_ms,
            output_bytes: limits.output_bytes,
            model_attempts: limits.model_attempts,
            context_tokens: limits.context_tokens,
            cost: limits.cost.as_ref().map(|cost| Money {
                amount: cost.amount,
                currency: cost.currency.clone(),
            }),
        }
    }
}

/// A profile's network posture, as a description states it. A description
/// skips a member it does not know, where a profile's `NetworkPosture`
/// refuses one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "posture", rename_all = "kebab-case")]
pub enum DescribedNetwork {
    /// No network.
    None,
    /// The stated destinations and no other.
    Constrained {
        /// The destinations.
        destinations: Vec<String>,
    },
    /// General network access.
    General,
}

impl From<&NetworkPosture> for DescribedNetwork {
    fn from(posture: &NetworkPosture) -> Self {
        match posture {
            NetworkPosture::None {} => Self::None,
            NetworkPosture::Constrained { destinations } => Self::Constrained {
                destinations: destinations.clone(),
            },
            NetworkPosture::General {} => Self::General,
        }
    }
}

/// When the loop replaces a session's context, as a description states it.
/// A description skips a member it does not know, where a profile's
/// `ContextReplacement` refuses one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "when", rename_all = "kebab-case")]
pub enum DescribedContextReplacement {
    /// Never.
    Never,
    /// When the next request would pass a share of the model's context size.
    AtShare {
        /// The share, greater than 0 and at most 1.
        share: Share,
    },
}

impl From<&ContextReplacement> for DescribedContextReplacement {
    fn from(replacement: &ContextReplacement) -> Self {
        match replacement {
            ContextReplacement::Never {} => Self::Never,
            ContextReplacement::AtShare { share } => Self::AtShare { share: *share },
        }
    }
}

/// A child profile, with what AH-DEL-2 names for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChildProfileDescription {
    /// The profile's name.
    pub name: ProfileName,
    /// The tools a child of the profile is offered.
    pub tools: Vec<ToolName>,
    /// Those of its tools that do not run in the sandbox.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools_outside_sandbox: Vec<ToolName>,
    /// Its network posture.
    pub network: DescribedNetwork,
    /// Its skills.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<String>,
    /// Its limits.
    pub limits: DescribedLimits,
    /// The JSON Schema its return is checked against, where it has one
    /// (AGENT-42).
    #[serde(
        default,
        deserialize_with = "crate::raw::present",
        skip_serializing_if = "Option::is_none"
    )]
    pub return_schema: Option<Value>,
}

/// What a session of one profile would be offered (RUN-2, AH-CAP-2). Each
/// list is apart from the others.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProfileDescription {
    /// The tools that run in the sandbox.
    pub tools: Vec<ToolName>,
    /// The tools that do not run in the sandbox (TOOL-11).
    pub tools_outside_sandbox: Vec<ToolName>,
    /// The child profiles.
    pub child_profiles: Vec<ChildProfileDescription>,
    /// The model service's own tools.
    pub native_tools: Vec<String>,
    /// When the loop replaces the context (AH-LIFE-7).
    pub context_replacement: DescribedContextReplacement,
}

/// The capability description (RUN-2, AH-CAP-1). A caller decides what it
/// may use from the names it lists, and no version number is compared.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CapabilityDescription {
    /// The record's schema.
    pub schema: Stamp<CapabilityDescription>,
    /// The features of the control protocol.
    pub features: Vec<String>,
    /// The methods of the control protocol. One the harness does not list is
    /// refused with the class `unsupported`.
    pub methods: Vec<String>,
    /// The loop's tools.
    pub loop_tools: Vec<ToolName>,
    /// The built-in providers.
    pub providers: Vec<String>,
    /// The gateway adapters.
    pub adapters: Vec<String>,
    /// The enforcement modes.
    pub enforcement_modes: Vec<EnforcementMode>,
    /// The fields of a profile that may repeat.
    pub repeatable_profile_fields: Vec<String>,
    /// The schemas of records, with their revisions.
    pub schemas: Vec<SchemaRevision>,
    /// What a session of the given profile would be offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileDescription>,
}

/// The parameters of `session.open`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionOpenParams {
    /// The submitter's prompt declaration, fixed across the conversation.
    #[serde(
        default,
        deserialize_with = "crate::label::prompt",
        skip_serializing_if = "Option::is_none",
        alias = "promptConfidentiality"
    )]
    #[schemars(with = "crate::Confidentiality")]
    pub prompt_confidentiality: Option<crate::Confidentiality>,
    /// The profile's name, or the profile.
    pub profile: ProfileChoice,
    /// Where the profile is sent with the request: every child profile it
    /// names that the configuration's profiles do not hold, by name
    /// (RUN-13).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub child_profiles: BTreeMap<ProfileName, Profile>,
    /// A key under which a second opening returns the first session and
    /// starts nothing (RUN-4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<IdempotencyKey>,
    /// The owner of the model credential the session uses (RUN-11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credential_owner: Option<String>,
    /// The attribution the caller supplies (AGENT-24).
    // Boxed, so that a call of the control protocol stays small whichever
    // method it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<Box<SuppliedAttribution>>,
    /// The caller's record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<CallerRecord>,
}

/// The prompt declaration in a runner manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PromptDeclaration {
    /// The prompt's confidentiality, absent if unknown.
    #[serde(
        default,
        deserialize_with = "crate::label::prompt",
        skip_serializing_if = "Option::is_none"
    )]
    #[schemars(with = "crate::Confidentiality")]
    pub prompt_confidentiality: Option<crate::Confidentiality>,
}

/// The parameters of a method that names a session:
/// `session.get`, `session.close`, and `turn.cancel`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionParams {
    /// A manifest supplied on resume, checked by session.get.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<PromptDeclaration>,
    /// The session.
    pub session: SessionId,
}

/// The parameters of `session.list`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionListParams {}

/// Whether a session is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum SessionStatus {
    /// The session is open.
    Open,
    /// The session is closed. Its records stay.
    Closed,
    /// The session's log could not be read, and it is not resumed (RUN-25).
    Failed,
}

/// A tool call in flight.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CallInFlight {
    /// The call.
    pub call: CallId,
    /// The tool, as the model named it.
    pub tool: String,
    /// A summary of the input.
    pub input: InputSummary,
    /// When the call started.
    pub started: Timestamp,
    /// On whom the call waits, where its provider returned `pending`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending: Option<PendingOn>,
}

/// The run a session has in flight, or its last one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunState {
    /// The turn.
    pub turn: TurnId,
    /// The run.
    pub run: RunId,
    /// The run's status.
    pub status: RunStatus,
    /// The turn's prompt parts.
    pub parts: Vec<SentPart>,
    /// The calls in flight.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<CallInFlight>,
}

/// A session's state (RUN-7). It holds the session's ceiling and no other
/// label, and nothing else of the snapshot that an export alone holds: no
/// profile, no mount, no credential, and no secret (RUN-10).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionState {
    /// The session.
    pub session: SessionId,
    /// Whether it is open.
    pub status: SessionStatus,
    /// When it was opened.
    pub opened: Timestamp,
    /// The name of its profile, where it was opened from a named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileName>,
    /// The session's ceiling: its profile's, with every atom its mediators
    /// have listed in it so far (AGENT-60), such as a page's caveats that a
    /// value it was shown carries.
    pub ceiling: Label,
    /// The session's enforcement mode.
    pub mode: EnforcementMode,
    /// Each way in which the session runs with reduced assurance (RUN-24).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reduced_assurance: Vec<ReducedAssurance>,
    /// The caller's record the session was opened with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<CallerRecord>,
    /// The run that started the session, for a child.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ParentRef>,
    /// The run in flight or, with none in flight, the session's last run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunState>,
    /// The position the session's next event takes.
    pub next_position: u64,
}

/// The result of `session.open`, `session.get`, and `session.close`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionResult {
    /// The session's state.
    pub session: SessionState,
}

/// One session, as `session.list` returns it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSummary {
    /// The session.
    pub session: SessionId,
    /// Whether it is open.
    pub status: SessionStatus,
    /// The name of its profile, where it was opened from a named one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<ProfileName>,
    /// When it was opened.
    pub opened: Timestamp,
    /// The run in flight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunId>,
}

/// The result of `session.list`: the sessions the connection may see
/// (RUN-12).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SessionListResult {
    /// The sessions.
    pub sessions: Vec<SessionSummary>,
}

/// The parameters of `turn.start`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnStartParams {
    /// The submitter's prompt declaration, fixed across the conversation.
    #[serde(
        default,
        deserialize_with = "crate::label::prompt",
        skip_serializing_if = "Option::is_none",
        alias = "promptConfidentiality"
    )]
    #[schemars(with = "crate::Confidentiality")]
    pub prompt_confidentiality: Option<crate::Confidentiality>,
    /// The session.
    pub session: SessionId,
    /// The prompt parts.
    pub parts: Vec<PromptPart>,
    /// A key under which a second start returns the first turn (RUN-4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idempotency_key: Option<IdempotencyKey>,
}

/// The parameters of `turn.message`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnMessageParams {
    /// The submitter's prompt declaration, fixed across the conversation.
    #[serde(
        default,
        deserialize_with = "crate::label::prompt",
        skip_serializing_if = "Option::is_none",
        alias = "promptConfidentiality"
    )]
    #[schemars(with = "crate::Confidentiality")]
    pub prompt_confidentiality: Option<crate::Confidentiality>,
    /// The session.
    pub session: SessionId,
    /// The prompt parts to add to the run in flight.
    pub parts: Vec<PromptPart>,
}

/// The result of `turn.start`, `turn.message`, and `turn.cancel`: the turn
/// and the run the method acted on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TurnResult {
    /// The turn.
    pub turn: TurnId,
    /// The run.
    pub run: RunId,
}

/// The parameters of `events.read`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EventsReadParams {
    /// The session.
    pub session: SessionId,
    /// The position of the first event to return.
    pub from: u64,
    /// The greatest number of events to return.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    /// A ceiling of the caller's own. An event whose label is above it is
    /// sent with its content withheld (RUN-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ceiling: Option<Label>,
}

/// The result of `events.read`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EventsReadResult {
    /// The events, in order of position.
    pub events: Vec<SentEvent>,
    /// The position after the last event returned.
    pub next: u64,
}

/// The parameters of `events.follow`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EventsFollowParams {
    /// The session.
    pub session: SessionId,
    /// The position of the first event to send. A caller that reconnects
    /// states the position after the last it holds (RUN-8).
    pub from: u64,
    /// A ceiling of the caller's own, as for `events.read`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ceiling: Option<Label>,
}

/// The result of `events.follow`: the follow started. Each event and each
/// notice sent for it names the request, and `events.stop` ends it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EventsFollowResult {}

/// The parameters of `events.stop`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EventsStopParams {
    /// The `events.follow` request whose follow ends.
    pub follow: RequestId,
}

/// The result of `events.stop`. No event of the follow is sent after it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EventsStopResult {
    /// The position after the last event the follow sent, which a later
    /// `events.follow` states as `from` to go on.
    pub next: u64,
}

/// The parameters of `export`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExportParams {
    /// The session.
    pub session: SessionId,
    /// The directory to write, which the connection may write.
    pub directory: String,
}

/// The result of `export`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExportResult {
    /// The directory that was written.
    pub directory: String,
    /// The files written, as paths relative to the directory.
    pub files: Vec<String>,
}

/// The parameters of `file.put`. The file's bytes follow the request as they
/// are: the next `bytes` bytes on a socket, or the next binary message on a
/// WebSocket, which holds exactly `bytes` bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FilePutParams {
    /// The session whose file it is.
    pub session: SessionId,
    /// The media type of the bytes.
    pub media_type: String,
    /// How many bytes follow.
    pub bytes: u64,
}

/// The result of `file.put`: the file, as a prompt part that is an image
/// names it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FilePutResult {
    /// The file.
    pub file: crate::Attachment,
}

//
// Requests
//

/// One method of the control protocol, with the names of the schemas of its
/// parameters and of its result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Method {
    /// The method's name.
    pub name: &'static str,
    /// The schema of the parameters.
    pub params: &'static str,
    /// The schema of the result.
    pub result: &'static str,
}

/// Why a request's method and parameters could not be decoded.
#[derive(Debug)]
pub enum CallError {
    /// The method is none of the protocol's. The request is refused with the
    /// class `unsupported` (RUN-6).
    UnknownMethod(String),
    /// The parameters are not those of the method.
    Params(serde_json::Error),
}

impl fmt::Display for CallError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownMethod(method) => {
                let shown: String = method.chars().take(80).collect();
                write!(
                    formatter,
                    "{shown:?} is not a method of the control protocol"
                )
            }
            Self::Params(error) => write!(formatter, "the parameters do not decode: {error}"),
        }
    }
}

impl std::error::Error for CallError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::UnknownMethod(_) => None,
            Self::Params(error) => Some(error),
        }
    }
}

/// Declares the methods once: the typed call, its encoding and decoding, and
/// the table the committed index lists.
macro_rules! methods {
    ($($(#[$doc:meta])* $variant:ident($params:ty) = $name:literal => $result:ty),* $(,)?) => {
        /// A method of the control protocol with its parameters (RUN-7).
        #[derive(Clone, Debug, PartialEq)]
        pub enum Call {
            $($(#[$doc])* $variant($params),)*
        }

        impl Call {
            /// The method's name.
            pub fn method(&self) -> &'static str {
                match self {
                    $(Self::$variant(_) => $name,)*
                }
            }

            fn params(&self) -> Result<RawJson, serde_json::Error> {
                match self {
                    $(Self::$variant(params) => RawJson::encode(params),)*
                }
            }

            fn decode(method: &str, params: &RawJson) -> Result<Self, CallError> {
                match method {
                    $($name => params.decode().map(Self::$variant).map_err(CallError::Params),)*
                    unknown => Err(CallError::UnknownMethod(unknown.into())),
                }
            }
        }

        /// The methods of the control protocol (RUN-7).
        pub const METHODS: &[Method] = &[
            $(Method {
                name: $name,
                params: <$params as Record>::NAME,
                result: <$result as Record>::NAME,
            },)*
        ];

        fn request_alternatives(generator: &mut SchemaGenerator) -> Vec<Value> {
            vec![$(json!({
                "properties": {
                    "method": { "type": "string", "const": $name },
                    "params": generator.subschema_for::<$params>(),
                },
            }),)*]
        }
    };
}

methods!(
    /// Presents the connection's secret and the keys of the sessions it asks
    /// to see. On a socket it is the first request (RUN-12).
    Connect(ConnectParams) = "connect" => ConnectResult,
    /// Returns the capability description.
    Describe(DescribeParams) = "describe" => CapabilityDescription,
    /// Opens a session.
    SessionOpen(SessionOpenParams) = "session.open" => SessionResult,
    /// Returns a session's state with its calls in flight.
    SessionGet(SessionParams) = "session.get" => SessionResult,
    /// Returns the sessions the connection may see.
    SessionList(SessionListParams) = "session.list" => SessionListResult,
    /// Ends a session, after canceling a run in flight.
    SessionClose(SessionParams) = "session.close" => SessionResult,
    /// Starts a turn from prompt parts.
    TurnStart(TurnStartParams) = "turn.start" => TurnResult,
    /// Adds prompt parts to a run in flight.
    TurnMessage(TurnMessageParams) = "turn.message" => TurnResult,
    /// Cancels the run in flight.
    TurnCancel(SessionParams) = "turn.cancel" => TurnResult,
    /// Returns a session's events from a position.
    EventsRead(EventsReadParams) = "events.read" => EventsReadResult,
    /// Sends a session's events from a position as they are recorded, until
    /// stopped.
    EventsFollow(EventsFollowParams) = "events.follow" => EventsFollowResult,
    /// Ends the follow a request started.
    EventsStop(EventsStopParams) = "events.stop" => EventsStopResult,
    /// Writes a session's records to a directory.
    Export(ExportParams) = "export" => ExportResult,
    /// Stores bytes as a file of a session, which an image of a prompt part
    /// may then name (AGENT-48).
    FilePut(FilePutParams) = "file.put" => FilePutResult,
);

/// A request: an identifier, a method, and parameters (RUN-6).
///
/// The parameters stay as text until `call()` decodes them, so a reader can
/// refuse a method it does not know by the request's identifier.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// The identifier, which the response repeats.
    pub id: RequestId,
    /// The method's name.
    pub method: String,
    /// The method's parameters, which are one JSON object.
    #[serde(deserialize_with = "crate::raw::object")]
    pub params: RawJson,
}

impl Request {
    /// Encodes `call` as a request.
    pub fn new(id: RequestId, call: &Call) -> Result<Self, serde_json::Error> {
        Ok(Self {
            id,
            method: call.method().into(),
            params: call.params()?,
        })
    }

    /// Decodes the method and its parameters.
    pub fn call(&self) -> Result<Call, CallError> {
        Call::decode(&self.method, &self.params)
    }
}

impl JsonSchema for Request {
    fn schema_name() -> Cow<'static, str> {
        "Request".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let id = generator.subschema_for::<RequestId>();
        let mut alternatives = request_alternatives(generator);
        // A request of a method the protocol does not list is a request all
        // the same: its reader responds with the class `unsupported`.
        let listed: Vec<&str> = METHODS.iter().map(|method| method.name).collect();
        alternatives.push(json!({
            "properties": { "method": { "not": { "enum": listed } } },
        }));
        json_schema!({
            "description": "A request: an identifier, a method, and parameters (RUN-6). The \
                parameters of a method the protocol lists are that method's. A request of any \
                other method is refused with the class `unsupported`.",
            "type": "object",
            "properties": {
                "id": id,
                "method": { "type": "string" },
                "params": { "type": "object" },
            },
            "required": ["id", "method", "params"],
            "oneOf": alternatives,
        })
    }
}

//
// Responses
//

/// An error of the control protocol, with a class (RUN-6).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProtocolError {
    /// The class.
    pub class: Class,
    /// What was refused, in words.
    pub message: String,
    /// The field at fault, where one field is (RUN-14).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// The boundary that failed, where one did (RUN-23).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<Boundary>,
}

/// A response: the request's identifier, and a result or an error (RUN-6).
///
/// The result stays as text, and `RawJson::decode()` reads it as the result
/// type of the request's method.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ResponseForm", into = "ResponseForm")]
pub struct Response {
    /// The identifier of the request this responds to.
    pub id: RequestId,
    /// The result, or the error.
    pub result: Result<RawJson, ProtocolError>,
}

impl Response {
    /// Encodes `result` as the response to the request `id`.
    pub fn result<T: Serialize + ?Sized>(
        id: RequestId,
        result: &T,
    ) -> Result<Self, serde_json::Error> {
        Ok(Self {
            id,
            result: Ok(RawJson::encode(result)?),
        })
    }

    /// The response that refuses the request `id`.
    pub fn error(id: RequestId, error: ProtocolError) -> Self {
        Self {
            id,
            result: Err(error),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct ResponseForm {
    id: RequestId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<RawJson>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<ProtocolError>,
}

impl TryFrom<ResponseForm> for Response {
    type Error = &'static str;

    fn try_from(form: ResponseForm) -> Result<Self, Self::Error> {
        let result = match (form.result, form.error) {
            (Some(result), None) if result.is_object() => Ok(result),
            (Some(_), None) => return Err("a response's result is one JSON object"),
            (None, Some(error)) => Err(error),
            _ => return Err("a response holds exactly one of `result` and `error`"),
        };
        Ok(Self {
            id: form.id,
            result,
        })
    }
}

impl From<Response> for ResponseForm {
    fn from(response: Response) -> Self {
        let (result, error) = match response.result {
            Ok(result) => (Some(result), None),
            Err(error) => (None, Some(error)),
        };
        Self {
            id: response.id,
            result,
            error,
        }
    }
}

impl JsonSchema for Response {
    fn schema_name() -> Cow<'static, str> {
        "Response".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let id = generator.subschema_for::<RequestId>();
        let error = generator.subschema_for::<ProtocolError>();
        json_schema!({
            "description": "A response: the request's identifier, and a result or an error \
                with a class (RUN-6). The result's schema is that of the request's method.",
            "type": "object",
            "properties": { "id": id },
            "required": ["id"],
            "oneOf": [
                { "properties": { "result": { "type": "object" } }, "required": ["result"] },
                { "properties": { "error": error }, "required": ["error"] },
            ],
        })
    }
}

//
// Events, notices, and the message
//

/// The message that carries a stored event to a caller that follows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct EventFrame {
    /// The `events.follow` request the event is sent for.
    pub follow: RequestId,
    /// The event.
    pub event: SentEvent,
}

/// The message that carries a notice to a caller that follows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NoticeFrame {
    /// The `events.follow` request the notice is sent for.
    pub follow: RequestId,
    /// The notice.
    pub notice: Notice,
}

/// A message of the control protocol (RUN-6). On a Unix socket and on
/// standard input and output there is one message per line.
#[derive(Clone, Debug, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum Message {
    /// A request, which holds `method`.
    Request(Request),
    /// A response, which holds `result` or `error`.
    Response(Response),
    /// A stored event, under `event`.
    Event(Box<EventFrame>),
    /// A notice, under `notice`.
    Notice(NoticeFrame),
}

impl<'de> Deserialize<'de> for Message {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        /// The members that tell the four messages apart.
        #[derive(Deserialize)]
        struct Members {
            method: Option<IgnoredAny>,
            follow: Option<IgnoredAny>,
            result: Option<IgnoredAny>,
            error: Option<IgnoredAny>,
            event: Option<IgnoredAny>,
            notice: Option<IgnoredAny>,
        }

        type Reading = fn(&RawJson) -> Result<Message, serde_json::Error>;
        const READINGS: [Reading; 4] = [
            |raw| raw.decode().map(Message::Request),
            |raw| raw.decode().map(Message::Response),
            |raw| raw.decode().map(Message::Event),
            |raw| raw.decode().map(Message::Notice),
        ];

        // The text is read more than once so that a request's parameters and
        // a response's result keep the bytes they arrived in.
        let raw = RawJson::deserialize(deserializer)?;
        let members: Members = raw.decode().map_err(D::Error::custom)?;
        let framed = members.follow.is_some();
        // The message the members point to. A member that tells one message
        // apart can be an unknown member of another, which that one skips.
        let first = if members.method.is_some() {
            0
        } else if framed && members.event.is_some() {
            2
        } else if framed && members.notice.is_some() {
            3
        } else if members.result.is_some() || members.error.is_some() {
            1
        } else if members.event.is_some() {
            2
        } else if members.notice.is_some() {
            3
        } else {
            return Err(D::Error::custom(
                "a message holds one of `method`, `result`, `error`, `event`, and `notice`",
            ));
        };
        // A message is any of the four it decodes as, as its schema states.
        // One that is none of them is refused with the reason it is not the
        // message its members point to.
        let refusal = match READINGS[first](&raw) {
            Ok(message) => return Ok(message),
            Err(refusal) => refusal,
        };
        match READINGS.iter().find_map(|reading| reading(&raw).ok()) {
            Some(message) => Ok(message),
            None => Err(D::Error::custom(refusal)),
        }
    }
}
