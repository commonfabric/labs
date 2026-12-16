//! What the binary gives the loop: the store, the factories of providers
//! and gateways, the configuration the loop reads, and its bounds.

use std::sync::Arc;

use commonfabric_core_kernel as kernel;
use harness_records::{
    Destination, Label, Notice, Profile, ProfileName, PromptEvidence, SessionId,
};
use harness_store::Store;

use crate::{gateway::Gateways, provider::Providers, signal::Clock};

/// The host's own capture of a direct command on a surface, which the
/// kernel compares with the evidence a part arrived with (AGENT-50).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    /// What the surface bound: the kernel's name, the subject, the surface,
    /// the role, and the digest of the part's bytes.
    pub bound: kernel::PromptSlotBound,
    /// The integrity the configuration requires of the surface.
    pub floor: Vec<kernel::IntegrityPattern>,
}

/// The surfaces the configuration names as able to give a command authority
/// (RUN-26).
pub trait Surfaces: Send + Sync {
    /// The capture that the surface `evidence` names made of a direct
    /// command, checked with the key the configuration gives that surface.
    /// `None` where the configuration names no such surface, or the key
    /// does not verify what the surface sent.
    fn capture(&self, session: &SessionId, evidence: &PromptEvidence) -> Option<Capture>;
}

/// The profiles of the configuration (AGENT-44).
pub trait Profiles: Send + Sync {
    /// The profile of this name.
    fn profile(&self, name: &ProfileName) -> Option<Profile>;
}

/// The labels the configuration gives the destinations a tool's input may
/// leave the deployment for (AGENT-56).
pub trait Destinations: Send + Sync {
    /// The label of a destination. A call to a destination with none is
    /// refused under an enforcing mode.
    fn label(&self, destination: &Destination) -> Option<Label>;
}

/// Receives the notices of runs, which the callers that follow a session
/// are sent and the store never holds (RUN-8, AGENT-25).
pub trait Notices: Send + Sync {
    /// A run has a notice.
    fn notice(&self, notice: Notice);
}

/// A defect a build of the harness has on purpose, so that the conformance
/// kit's tests see a scenario fail (T-HTEST-1, T-HTEST-2, T-HTEST-8). Only a
/// build with the feature `faults` can have one.
#[cfg(feature = "faults")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Defect {
    /// An outcome is shown whatever its label is (AGENT-27).
    LabelCheckSkipped,
    /// A handle is minted for an address in a view's text (AGENT-35).
    HandleMintedFromText,
    /// A withheld outcome's view holds the value (AGENT-27).
    WithheldValueShown,
    /// A tool call starts before its response is durable (AGENT-46).
    SyncSkipped,
    /// Each step takes 5 ms longer.
    StepSlowed,
    /// The harness lets go of a run 200 ms after its end is durable, which
    /// is no defect: a caller may act on the end in that time (RUN-3).
    RunLetGoLate,
}

/// The loop's bounds that a deployment's configuration states and no
/// profile does. What a profile states is in the profile: how many times a
/// model request is sent is `Limits::model_attempts`, and how many times a
/// model is reminded of what its run owes is `Profile::owed_reminders`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// The bound on the summary of a call's input in an event (AGENT-51).
    pub input_summary_bytes: u64,
    /// The bound on a model view whose tool states none (AGENT-53).
    pub view_bytes: u64,
    /// The size above which an input or an output is a file beside the
    /// store and not a part of an event's row (AGENT-48).
    pub inline_bytes: u64,
    /// The bound on what a child returns (AGENT-42).
    pub child_return_bytes: u64,
    /// The bytes of context the loop counts as one token where the model
    /// service has not counted them (AGENT-19).
    pub bytes_per_token: u64,
    /// The defect this build has on purpose.
    #[cfg(feature = "faults")]
    pub defect: Option<Defect>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            input_summary_bytes: 256,
            view_bytes: 64 * 1024,
            inline_bytes: 64 * 1024,
            child_return_bytes: 64 * 1024,
            bytes_per_token: 4,
            #[cfg(feature = "faults")]
            defect: None,
        }
    }
}

/// Everything a [`crate::Harness`] is made from.
#[derive(Clone)]
pub struct Setup {
    /// The store.
    pub store: Store,
    /// Makes a session's tool providers.
    pub providers: Arc<dyn Providers>,
    /// Selects a session's gateway adapter.
    pub gateways: Arc<dyn Gateways>,
    /// The configuration's profiles.
    pub profiles: Arc<dyn Profiles>,
    /// The surfaces that can give a command authority.
    pub surfaces: Arc<dyn Surfaces>,
    /// The labels of destinations.
    pub destinations: Arc<dyn Destinations>,
    /// Where notices go.
    pub notices: Arc<dyn Notices>,
    /// The clock.
    pub clock: Arc<dyn Clock>,
    /// The loop's bounds.
    pub options: Options,
}
