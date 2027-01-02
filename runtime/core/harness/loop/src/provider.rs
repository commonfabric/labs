//! The trait a tool provider implements (TOOL-1 to TOOL-12).
//!
//! A provider supplies a set of tools to a session and returns, with each
//! result, everything the loop needs in order to show it to a model and to
//! record it. The loop knows no tool by name: it reads a tool's descriptor
//! and its provider's entry of the profile, and nothing else.

use std::sync::Arc;

use harness_records::{
    Boundary, CallContext, CallId, Class, DescribedTool, Digest, EffectClass, Failure, FileRef,
    Health, HeldValue, ParentRef, ProviderEntry, Referent, SecretDigest, SessionId,
    SnapshotProfile, ToolName, ToolOutcome,
};
use serde_json::Value;

use crate::signal::{BoxFuture, Canceled};

/// A failure that is not an outcome: of a provider in its setup, its
/// containment, its mediation, or its persistence, or of a gateway's
/// configuration. It fails the run or refuses the session. Its detail
/// reaches the operator and never a model (AGENT-14, AH-TOOL-6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    /// The boundary that failed.
    pub boundary: Boundary,
    /// The class of the failure.
    pub class: Class,
    /// What failed, in words a caller may be shown.
    pub message: String,
    /// The operator's detail.
    pub detail: Option<String>,
}

impl From<Fault> for Failure {
    fn from(fault: Fault) -> Self {
        Self {
            class: fault.class,
            boundary: fault.boundary,
            message: fault.message,
            detail: fault.detail,
            limit: None,
            owed: Vec::new(),
            field: None,
        }
    }
}

/// What a provider is opened with: its entry of the session's configuration
/// and the parts of the session it serves (TOOL-1). The entry holds the
/// digest of each secret. The secret itself is given to the provider when
/// [`Providers::provider`] makes it.
#[derive(Clone, Copy, Debug)]
pub struct Opening<'a> {
    /// The session.
    pub session: &'a SessionId,
    /// The session's profile: its ceiling, its enforcement mode, its mounts,
    /// its working directory, and its network posture.
    pub profile: &'a SnapshotProfile,
    /// The provider's entry of the profile.
    pub entry: &'a ProviderEntry<SecretDigest>,
    /// The directory on the host that the working directory resolves to.
    pub workspace: &'a str,
    /// The run that started the session, for a child (AGENT-39).
    pub parent: Option<&'a ParentRef>,
    /// How many firings of rules lead from an act of a person to the session's
    /// request (VIEW-70), or zero for a session that has none.
    pub hops: u32,
}

/// The files of a session, as a tool call may use them (AGENT-48).
pub trait Files: Send + Sync {
    /// Stores `bytes` as a file of the session, named by the digest of its
    /// content, and returns when it is durable. A provider stores an
    /// attachment and a large raw output this way and names the file in its
    /// outcome.
    fn put(
        &self,
        bytes: Vec<u8>,
        media_type: Option<String>,
    ) -> BoxFuture<'_, Result<FileRef, Fault>>;

    /// The content of a file a call's context named, such as a value the
    /// session holds behind a handle.
    fn read(&self, digest: &Digest) -> Result<Vec<u8>, Fault>;
}

/// Receives what a tool reports while a call runs, which the callers that
/// follow the run are sent as notices (RUN-8).
pub trait Progress: Send + Sync {
    /// The tool reports `message`.
    fn report(&self, message: &str);
}

/// A reference position of a call's input, resolved (AGENT-36).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    /// The position, as a JSON Pointer into the input. For a position that
    /// holds a list of references, the pointer names the list's element.
    pub pointer: String,
    /// What the handle at that position names.
    pub referent: Referent,
    /// The value the session holds behind the handle, with its label, where
    /// the session holds the value itself and its model may not be shown it.
    /// A tool sends such a value under its own checks, with that label
    /// (AGENT-38).
    pub held: Option<HeldValue>,
}

/// The run's clock and the views this provider has shown in this run.
/// A provider may select evidence only from a view the loop admitted.
pub trait Observations: Send + Sync {
    fn now(&self) -> harness_records::Timestamp;
    fn label_assumed(&self) -> bool;

    /// Visits this provider's successful views newest first, stopping
    /// when the visitor returns true.
    fn visit(&self, visitor: &mut dyn FnMut(Observation<'_>) -> bool) -> Result<(), Fault>;
}

/// A view and its private source record.
pub struct Observation<'a> {
    pub tool: &'a str,
    pub shown: &'a harness_records::ShownView,
    pub label: &'a harness_records::Label,
    pub origin: &'a harness_records::StatedOrigin,
    pub raw: &'a Value,
}

/// One call of a tool.
#[derive(Clone, Copy)]
pub struct Call<'a> {
    /// Present for a provider running inside the loop.
    pub observations: Option<&'a dyn Observations>,
    /// The call's context: its identifier, the session's and the run's, the
    /// ceiling, the conversation's label as it stood at the response that
    /// made the call, the evidence of the turn's direct commands, and a
    /// deadline. Nothing else of the session is given to a provider
    /// (TOOL-5).
    pub context: &'a CallContext,
    /// The input label posted to a command with a declared sink.
    pub ifc: Option<&'a harness_records::WriteLabel>,
    /// The tool.
    pub tool: &'a ToolName,
    /// The input, checked against the tool's schema, with the referent's
    /// identity at each reference position (AGENT-36).
    pub input: &'a Value,
    /// The reference positions of the input, resolved.
    pub references: &'a [Reference],
    /// The signal that the call is canceled.
    pub canceled: &'a Canceled,
    /// The session's files.
    pub files: &'a dyn Files,
    /// Where the tool reports its progress.
    pub progress: &'a dyn Progress,
}

/// A tool provider, made for one session (TOOL-1).
///
/// A provider holds its own state. It reads no other provider's state, no
/// transcript, and nothing of the store, and it calls no other provider.
/// Every method takes `&self`: the loop calls `invoke` for several reads at
/// the same time (AGENT-13).
pub trait Provider: Send + Sync {
    /// A local selection from this provider's admitted observations makes
    /// no host request. Its reference inherits the conversation's label.
    fn selects_observation(&self, _tool: &ToolName) -> bool {
        false
    }

    /// Additional inputs the provider can reach, such as files mounted
    /// in a process that has a network.
    fn call_inputs<'a>(
        &'a self,
        _tool: &'a ToolName,
        _input: &'a Value,
        _context: &'a CallContext,
    ) -> BoxFuture<'a, Result<Option<harness_records::Label>, Fault>> {
        Box::pin(async { Ok(None) })
    }

    /// Opens the provider for a session and returns the tools it describes.
    /// It is called once when the session is accepted, and again when the
    /// session's providers are opened for a later turn or for a resume
    /// (TOOL-1).
    fn open<'a>(&'a self, opening: Opening<'a>)
    -> BoxFuture<'a, Result<Vec<DescribedTool>, Fault>>;

    /// Whether what the provider depends on is reachable (TOOL-10).
    fn health(&self) -> BoxFuture<'_, Health>;

    /// The authority the provider's tools that run outside the sandbox use,
    /// in words for the snapshot (TOOL-11, AH-TOOL-7).
    fn authority(&self) -> Option<String>;

    /// The person whose delegation the provider authenticated at opening.
    fn delegation_issuer(&self) -> Option<&str> {
        None
    }

    /// Inputs the host sent to a stateful origin. The loop includes them
    /// in the ingest stamp independently of anything the origin states.
    fn retained_inputs(&self) -> Option<harness_records::Label> {
        None
    }

    /// The effect class of one call, for a tool whose descriptor says that
    /// its class depends on its input. The loop calls it before the gate
    /// (TOOL-4).
    fn effect_of(&self, tool: &ToolName, input: &Value) -> EffectClass;

    /// Runs a call and returns its outcome, which may be `pending`. The
    /// outcome states, beside what TOOL-6 lists, the origin of its content
    /// for a provider that is labeled by origin (TOOL-8), the receipts it
    /// supplies (AGENT-15), and the tools the provider describes again
    /// (TOOL-18). An error is a failure of the provider's setup,
    /// containment, mediation, or persistence, and fails the run
    /// (AGENT-14).
    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>>;

    /// The outcome of a call made earlier, by its identifier, or `None`
    /// where the provider holds none. The loop passes the call again as it
    /// was recorded, so a provider needs no memory of it. A provider returns
    /// an outcome for every repeatable tool while the tool's stated time
    /// lasts, and for every call it returned `pending` for (TOOL-12,
    /// AGENT-47).
    fn outcome<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<Option<ToolOutcome>, Fault>>;

    /// Completes when a call the provider returned `pending` for has another
    /// outcome, and returns it. The loop waits on it while the run is
    /// `awaiting`, and stops waiting when the run is canceled or the
    /// profile's deadline for a pending call passes (TOOL-12).
    fn settled<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>>;

    /// Cancels a call, and completes when every process the call started
    /// has ended (AGENT-18).
    fn cancel<'a>(&'a self, call: &'a CallId) -> BoxFuture<'a, ()>;

    /// A local process must be reaped even if the bound for querying
    /// the outcome has passed (AGENT-18).
    fn owns_processes(&self) -> bool {
        false
    }

    /// Closes the provider for the session.
    fn close(&self) -> BoxFuture<'_, ()>;
}

/// Makes the providers of a session from the configuration.
pub trait Providers: Send + Sync {
    /// Checks mandatory configuration even for optional providers, whose
    /// runtime dependencies may be unavailable at open (RUN-14).
    fn validate(&self, _entry: &ProviderEntry) -> Result<(), Fault> {
        Ok(())
    }

    /// Checks provider-specific bounds on each delegation, both at session
    /// open and against the parent's stored profile at the call (AGENT-39).
    fn validate_child(
        &self,
        _parent: &SnapshotProfile,
        _child: &SnapshotProfile,
    ) -> Result<(), Fault> {
        Ok(())
    }

    /// The provider for one entry of a profile, not yet opened. A child's
    /// providers are made for it by this method and share nothing with its
    /// parent's (AGENT-39).
    fn provider(&self, entry: &ProviderEntry) -> Result<Arc<dyn Provider>, Fault>;
}
