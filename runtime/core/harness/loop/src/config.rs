//! What the binary gives the loop: the store, the factories of providers
//! and gateways, the configuration the loop reads, and its bounds.

use std::{num::NonZeroU32, sync::Arc};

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

/// The loop's bounds that no profile states.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    /// The greatest number of attempts of one model request (AGENT-17).
    pub model_attempts: NonZeroU32,
    /// The bound on the summary of a call's input in an event (AGENT-51).
    pub input_summary_bytes: u64,
    /// The bound on a model view whose tool states none (AGENT-53).
    pub view_bytes: u64,
    /// The size above which an input or an output is a file beside the
    /// store and not a part of an event's row (AGENT-48).
    pub inline_bytes: u64,
    /// The bound on what a child returns (AGENT-42).
    pub child_return_bytes: u64,
    /// How many times a model that stops while its run owes something is
    /// reminded, where the profile states no number (AGENT-15).
    pub owed_reminders: u32,
    /// The bytes of context the loop counts as one token where the model
    /// service has not counted them (AGENT-19).
    pub bytes_per_token: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            model_attempts: NonZeroU32::new(3).expect("3 is not zero"),
            input_summary_bytes: 256,
            view_bytes: 64 * 1024,
            inline_bytes: 64 * 1024,
            child_return_bytes: 64 * 1024,
            owed_reminders: 2,
            bytes_per_token: 4,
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
