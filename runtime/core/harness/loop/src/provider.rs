//! The trait a tool provider implements (TOOL-1 to TOOL-12).
//!
//! A provider supplies a set of tools to a session and returns, with each
//! result, everything the loop needs in order to show it to a model and to
//! record it. The loop knows no tool by name: it reads a tool's descriptor
//! and its provider's entry of the profile, and nothing else.

use std::sync::Arc;

use harness_records::{
    Boundary, CallContext, CallId, Class, DescribedTool, Digest, EffectClass, Failure, FileRef,
    Health, HeldValue, Label, ParentRef, ProfileName, ProviderEntry, Referent, SecretDigest,
    SessionId, SnapshotProfile, ToolName, ToolOutcome,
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
    /// For a referent that is a file of the session, each anonymous web
    /// fetch of this run whose bytes the file holds, which a stored copy of
    /// the file states (§18.3.4). Any other reference's is empty.
    pub fetches: Vec<Fetch>,
}

/// An anonymous web fetch (CFC §5.6.1) the host's own web fetcher made, as
/// the store recorded its outcome.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetch {
    /// When the bytes were received, as RFC 3339.
    pub received_at: String,
    /// The address asked for.
    pub url: String,
    /// The target of each redirect the fetch followed, in order, the address
    /// that answered excluded.
    pub redirects: Vec<String>,
    /// The address that answered.
    pub final_url: String,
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

/// A direct command of the turn, as a mediator reads it (AGENT-57): the
/// part's words, its label, who gave it, as its evidence's subject, the
/// capture its evidence names, and the digits of each payment card number
/// its words held, in order, which the loop holds in memory alone
/// (AGENT-59). A command of a turn this process did not accept holds no
/// digits, so nothing can enter its numbers.
#[derive(Clone, PartialEq, Eq)]
pub struct Command {
    pub words: String,
    pub label: Label,
    pub subject: String,
    pub capture: String,
    pub cards: Vec<String>,
}

/// Shows a command's card numbers by their last four digits alone.
impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let endings: Vec<&str> = self
            .cards
            .iter()
            .map(|d| &d[d.len().saturating_sub(4)..])
            .collect();
        f.debug_struct("Command")
            .field("words", &self.words)
            .field("label", &self.label)
            .field("subject", &self.subject)
            .field("capture", &self.capture)
            .field("cards ending", &endings)
            .finish()
    }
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
    /// The words of the turn's direct commands, each with its label, oldest
    /// first, for a mediator that has to judge what the person asked
    /// (AGENT-57). It is empty for a provider of any other trust kind.
    pub commands: &'a [Command],
    /// What the model context the call was made from held beside those
    /// words and the text the harness fixed, for a mediator (AGENT-57). A
    /// provider of any other trust kind is told that it held both.
    pub beyond: Beyond,
}

/// What a run's model context holds beside the words of its turn's direct
/// commands and the text the harness fixed (CFC BD33).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Beyond {
    /// A prompt part without accepted evidence whose caller stated no label
    /// for it, so that nothing says whose it is.
    pub unlabeled: bool,
    /// Anything else, which carries its own label: a part without accepted
    /// evidence whose caller labeled it, an earlier turn's context, or a
    /// tool's outcome.
    pub labeled: bool,
}

impl Beyond {
    /// What a provider that is no mediator is told.
    pub const BOTH: Self = Self {
        unlabeled: true,
        labeled: true,
    };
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

    /// The address a call of `tool` with `input` requests, where the call is
    /// an anonymous fetch (CFC §5.6.1): it sends its address alone, with no
    /// cookie, credential, client certificate or body, to public addresses
    /// alone. Whether the answer is `Some` depends on `tool` alone: the loop
    /// asks with a null input to learn whether a run can fetch.
    fn anonymous_fetch(&self, _tool: &ToolName, _input: &Value) -> Option<String> {
        None
    }

    /// Whether this provider is the host's own web fetcher, whose outcomes
    /// record the anonymous fetches it made itself (§18.3.4). Only such a
    /// provider's outcomes give a file of the session a fetch's evidence.
    fn records_fetches(&self) -> bool {
        false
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

    /// The session is closing and will not open again: what the provider
    /// holds for it beyond this process ends (TOOL-1). The loop calls this
    /// before it records the close, and then closes the provider.
    fn end(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    /// Whether `end` ends anything the provider holds beyond the process: a
    /// session closed from its log opens again only a provider that does.
    fn holds_beyond_process(&self) -> bool {
        false
    }

    /// Closes the provider for the session.
    fn close(&self) -> BoxFuture<'_, ()>;

    /// Whether a call of `tool` may ask the loop for child runs. The loop
    /// runs such a call alone, by [`Provider::consult`] (AGENT-57).
    fn consults(&self, _tool: &ToolName) -> bool {
        false
    }

    /// Whether a message to the run (RUN-7) interrupts a call of `tool` that
    /// consults: a message the run's model has not read cancels each child
    /// the call runs, and the provider is asked again with the canceled
    /// return, so the model reads the message with the call's outcome
    /// (AGENT-57).
    fn yields_to_messages(&self, _tool: &ToolName) -> bool {
        false
    }

    /// Runs a call of a tool that [`Provider::consults`]: it returns the
    /// call's outcome, or the child runs it needs first. The loop runs those
    /// and calls it again with their returns, in the order asked, until it
    /// returns an outcome. `returns` is empty on the first call.
    fn consult<'a>(
        &'a self,
        call: Call<'a>,
        _returns: &'a [ChildReturn],
    ) -> BoxFuture<'a, Result<Consulted, Fault>> {
        Box::pin(async move { Ok(Consulted::Outcome(Box::new(self.invoke(call).await?))) })
    }

    /// The atoms a mediator lists in its session's ceiling, from the
    /// site-typed arguments of its own operations and for the session's
    /// person alone, which only grow (AGENT-60). The loop adds them to the
    /// ceiling before it mediates each outcome of the provider.
    fn listed(&self) -> Vec<commonfabric_core_kernel::Atom> {
        Vec::new()
    }
}

/// A child run a provider asks the loop for (AGENT-57).
#[derive(Clone, Debug)]
pub struct ChildRequest {
    /// One of the session's child profiles.
    pub profile: ProfileName,
    /// The child's prompt, as context, each part with the label the
    /// provider states for it as a mediator.
    pub parts: Vec<(String, Label)>,
    /// The references of the call, by position in [`Call::references`],
    /// that the child is to hold as handles.
    pub references: Vec<usize>,
    /// Referents the provider names for the child alone, which the child
    /// holds as handles, each with the value behind it where there is one.
    pub referents: Vec<(Referent, Option<HeldValue>)>,
    /// The schema the child owes in place of its profile's.
    pub schema: Option<Value>,
    /// Atoms added to the child's ceiling, each within the parent's but a
    /// web page's caveats and those `exceeding` admits.
    pub ceiling: Vec<commonfabric_core_kernel::Atom>,
    /// Why the child may read a person's clauses beyond the parent's
    /// ceiling, where it may: what it returns reaches the parent only
    /// through a rule that releases it, or under its own label (CFC
    /// §13.13.19.4). The loop starts a child for a release only where it can
    /// do nothing but return what it read.
    pub exceeding: Option<harness_records::Exceeding>,
}

/// What a child run that a provider asked for returned.
#[derive(Clone, Debug)]
pub struct ChildReturn {
    /// The result the child submitted, checked against the schema it owed,
    /// or `None` where it failed or returned none.
    pub result: Option<Value>,
    /// The text of the child's last message, where it completed with one.
    pub message: Option<String>,
    /// The class of the child's failure, where it failed.
    pub failed: Option<Class>,
    /// The child's conversation label, which its return carries.
    pub label: Label,
}

/// What a call that consults returns to the loop.
pub enum Consulted {
    /// The call's outcome.
    Outcome(Box<ToolOutcome>),
    /// The child runs the call needs before it can have an outcome.
    Children(Vec<ChildRequest>),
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
