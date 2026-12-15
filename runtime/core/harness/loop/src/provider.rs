//! The trait a tool provider implements (TOOL-1 to TOOL-12).
//!
//! A provider supplies a set of tools to a session and returns, with each
//! result, everything the loop needs in order to show it to a model and to
//! record it. The loop knows no tool by name: it reads a tool's descriptor
//! and its provider's entry of the profile, and nothing else.

use std::sync::Arc;

use harness_records::{
    Boundary, CallContext, CallId, Class, Digest, EffectClass, Failure, FileRef, Health, HeldValue,
    ParentRef, ProviderEntry, Referent, SecretDigest, SessionId, SnapshotProfile, ToolName,
    ToolOutcome,
};
use serde_json::Value;

use crate::{
    owed_to_records::{Described, StatedOrigin},
    signal::{BoxFuture, Canceled},
};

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

/// One call of a tool.
#[derive(Clone, Copy)]
pub struct Call<'a> {
    /// The call's context: its identifier, the session's and the run's, the
    /// ceiling, the conversation's label as it stood at the response that
    /// made the call, the evidence of the turn's direct commands, and a
    /// deadline. Nothing else of the session is given to a provider
    /// (TOOL-5).
    pub context: &'a CallContext,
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

/// What a provider returns for a call: the outcome of TOOL-6, with the
/// members that [`crate::owed_to_records`] lists as missing from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Returned {
    /// The outcome.
    pub outcome: ToolOutcome,
    /// The origin the provider states for the outcome's content. The loop
    /// reads it for a provider whose trust kind is labeled by origin, and
    /// for no other (TOOL-8).
    pub origin: Option<StatedOrigin>,
    /// The receipts the outcome supplies, by name. A run that owed one of
    /// them owes it no longer (AGENT-15).
    pub receipts: Vec<String>,
    /// The descriptors of tools of the session that the provider describes
    /// again, because the plan behind them changed. A descriptor of a name
    /// the session does not hold from this provider is ignored (TOOL-18,
    /// TOOL-4).
    pub described: Vec<Described>,
}

impl From<ToolOutcome> for Returned {
    fn from(outcome: ToolOutcome) -> Self {
        Self {
            outcome,
            origin: None,
            receipts: Vec::new(),
            described: Vec::new(),
        }
    }
}

/// A tool provider, made for one session (TOOL-1).
///
/// A provider holds its own state. It reads no other provider's state, no
/// transcript, and nothing of the store, and it calls no other provider.
/// Every method takes `&self`: the loop calls `invoke` for several reads at
/// the same time (AGENT-13).
pub trait Provider: Send + Sync {
    /// Opens the provider for a session and returns the tools it describes.
    /// It is called once when the session is accepted, and again when the
    /// session's providers are opened for a later turn or for a resume
    /// (TOOL-1).
    fn open<'a>(&'a self, opening: Opening<'a>) -> BoxFuture<'a, Result<Vec<Described>, Fault>>;

    /// Whether what the provider depends on is reachable (TOOL-10).
    fn health(&self) -> BoxFuture<'_, Health>;

    /// The authority the provider's tools that run outside the sandbox use,
    /// in words for the snapshot (TOOL-11, AH-TOOL-7).
    fn authority(&self) -> Option<String>;

    /// The effect class of one call, for a tool whose descriptor says that
    /// its class depends on its input. The loop calls it before the gate
    /// (TOOL-4).
    fn effect_of(&self, tool: &ToolName, input: &Value) -> EffectClass;

    /// Runs a call and returns its outcome, which may be `pending`. An
    /// error is a failure of the provider's setup, containment, mediation,
    /// or persistence, and fails the run (AGENT-14).
    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<Returned, Fault>>;

    /// The outcome of a call made earlier, by its identifier, or `None`
    /// where the provider holds none. The loop passes the call again as it
    /// was recorded, so a provider needs no memory of it. A provider returns
    /// an outcome for every repeatable tool while the tool's stated time
    /// lasts, and for every call it returned `pending` for (TOOL-12,
    /// AGENT-47).
    fn outcome<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<Option<Returned>, Fault>>;

    /// Completes when a call the provider returned `pending` for has another
    /// outcome, and returns it. The loop waits on it while the run is
    /// `awaiting`, and stops waiting when the run is canceled or the
    /// profile's deadline for a pending call passes (TOOL-12).
    fn settled<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<Returned, Fault>>;

    /// Cancels a call, and completes when every process the call started
    /// has ended (AGENT-18).
    fn cancel<'a>(&'a self, call: &'a CallId) -> BoxFuture<'a, ()>;

    /// Closes the provider for the session.
    fn close(&self) -> BoxFuture<'_, ()>;
}

/// Makes the providers of a session from the configuration.
pub trait Providers: Send + Sync {
    /// The provider for one entry of a profile, not yet opened. A child's
    /// providers are made for it by this method and share nothing with its
    /// parent's (AGENT-39).
    fn provider(&self, entry: &ProviderEntry) -> Result<Arc<dyn Provider>, Fault>;
}
