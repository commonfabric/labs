//! Server-side plan evolution. A space has one publication point for a
//! lineage. Private generations hold the new layouts until that point.
//! All entry points take trusted executor inputs, including the locks,
//! binding contracts and reserved ingress from the admission queue.

mod bindings;
mod cutover;
pub mod follow;
mod function;
mod labels;
mod writer_audit;
pub use writer_audit::{immediate_writer_changes, record_writer_changes};
#[cfg(not(target_arch = "wasm32"))]
pub mod succession;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::time::Duration;

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::FactoredLabel;
use commonfabric_core_store::{
    binding::{self, Row, Store},
    events::PrincipalId,
    instances::{Instance, Labeled, Source, StateKey},
    labels::LabelStore,
    members::{Members, Role},
    schema::{Index, RelationKey, Value as Stored},
    sequencer::{
        BatchHandler, BatchLimits, BatchOptions, BatchReport, QueuedEvent, RowId, Sequencer,
        SequencerState,
    },
};
use commonfabric_core_verify::{VerifiedPlan, upgrade::*, verify_plan};

use crate::{Datum, Refusal, space_instance::role};
pub use cutover::{PublishedGeneration, UpgradeSpace};
pub use succession::{UpgradeEngine, can_upgrade_plan};

pub(crate) use bindings::{Moves, Versions, broken_binding, broken_branch_binding, passed_list};
pub use bindings::{UnmatchedCall, rehearsal_bindings_fit, unmatched_calls};
pub use labels::{FieldDefault, missing_defaults};

/// The version of what decides whether a space takes a release: the comparison
/// with the installed plan and the migration of the rows. A follow tries a
/// refused release again where an earlier version refused it (FOLLOW-24). Raise
/// it in a change that can accept a release which was refused before.
pub const COMPARISON: u32 = 7;

fn require_bindings(
    store: &Store,
    removed: &dyn Fn(Id) -> bool,
    input: &UpgradeCheckInput<'_>,
) -> Result<()> {
    let moves = Moves::installed(input.current, input.candidate);
    if let Some(broken) = broken_binding(store, removed, &moves)? {
        return Err(Error::Rejected(broken.reason));
    }
    Ok(())
}

/// Trusted diagnostics, which can name rows. `Display` gives what an owner may see.
#[derive(Debug)]
pub enum Error {
    Unauthorized,
    MissingSource,
    InvalidSource,
    Downgrade,
    StalePlan,
    Rejected(UpgradeRejection),
    Integrity {
        target: Target,
        row: RowId,
        policy: PolicyId,
    },
    UnsupportedPolicy(PolicyId),
    InvalidLabel(u32),
    IncompatibleRows(RowId),
    UnsupportedIndex(Target),
    Evaluation(Refusal),
    Store(binding::Error),
    Labels(commonfabric_core_store::labels::Error),
    InvalidGeneration,
    Pending,
    Aborted,
}

/// The reason that a space's owners may see. It names no row, because a row can
/// belong to someone whose rows the owners may not know of.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Integrity { target, policy, .. } => f
                .debug_struct("Integrity")
                .field("target", target)
                .field("policy", policy)
                .finish(),
            Self::IncompatibleRows(_) => f.write_str("IncompatibleRows"),
            error => write!(f, "{error:?}"),
        }
    }
}

impl From<binding::Error> for Error {
    fn from(e: binding::Error) -> Self {
        Self::Store(e)
    }
}

impl From<commonfabric_core_store::labels::Error> for Error {
    fn from(e: commonfabric_core_store::labels::Error) -> Self {
        Self::Labels(e)
    }
}

impl From<Refusal> for Error {
    fn from(e: Refusal) -> Self {
        Self::Evaluation(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Admission facts for the single cutover input. The host reserves ingress
/// before scheduling the first turn and supplies the compiled source, if any.
pub struct UpgradeEvent<'a> {
    pub actor: PrincipalId,
    pub ingress: u64,
    pub now_ms: i64,
    pub source: Option<&'a binding::SourceBundleRecord>,
}

#[derive(Clone, Copy, Debug)]
pub struct MigrationTurnBudget {
    pub max_rows: u32,
    pub duration: Duration,
    pub cutover_bound: usize,
}

impl Default for MigrationTurnBudget {
    fn default() -> Self {
        Self {
            max_rows: 128,
            duration: Duration::from_millis(1),
            cutover_bound: 8,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Succession {
    pub predecessor: PlanHash,
    pub successor: PlanHash,
    pub same_bundle: bool,
}

#[derive(Debug)]
pub struct UpgradeReport {
    pub succession: Succession,
    pub rows_rewritten: usize,
    pub turns_run: usize,
    pub re_migrated_rows: usize,
    pub kept_sites: BTreeSet<SiteId>,
    pub added_sites: BTreeSet<SiteId>,
    pub retired_sites_count: usize,
    pub maintenance: Vec<Target>,
    pub cutover_batch: u64,
}
