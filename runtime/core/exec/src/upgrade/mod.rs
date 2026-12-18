//! Server-side plan evolution. A space has one publication point for a
//! lineage. Private generations hold the new layouts until that point.
//! All entry points take trusted executor inputs, including the locks,
//! binding contracts and reserved ingress from the admission queue.

mod cutover;
pub mod follow;
mod function;
mod labels;
#[cfg(not(target_arch = "wasm32"))]
pub mod succession;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::FactoredLabel;
use commonfabric_core_store::{
    binding::{self, Row, Store},
    events::PrincipalId,
    instances::{Instance, Labeled, Source, StateKey},
    labels::LabelStore,
    members::{Members, Role},
    schema::{Index, RelationKey, Value as Stored, outcome::Disposition},
    sequencer::{
        BatchHandler, BatchLimits, BatchOptions, BatchReport, QueuedEvent, RowId, Sequencer,
        SequencerState,
    },
};
use commonfabric_core_verify::{VerifiedPlan, upgrade::*, verify_plan};

use crate::{Datum, Refusal, space_instance::role};
pub use cutover::UpgradeSpace;
pub use succession::{UpgradeEngine, can_upgrade_plan};

/// A retained link keeps its producer contract across a consumer edit.
/// Type numbers are local to a plan, so compare the referenced shapes.
pub(crate) fn retained_links_fit(
    store: &Store,
    old: &commonfabric_core_verify::PlanSchema<'_>,
    new: &VerifiedPlan<'_>,
) -> binding::Result<bool> {
    store.read(|snapshot| {
        snapshot.retained_bindings_fit(old.header.lineage, |id, binding| {
            if !matches!(binding.source, Source::Reference(_) | Source::Query { .. }) {
                return true;
            }
            let Some((before, after)) = old.inputs.get(&id).zip(new.inputs.get(&id)) else {
                return false;
            };
            crate::space_instance::compatible(new.executable(), after, binding)
                && old.accepts_export(before.ty, new, after.ty)
        })
    })
}

/// Trusted diagnostics. A host applies its disclosure policy before release.
#[derive(Debug)]
pub enum Error {
    Unauthorized,
    MissingSource,
    InvalidSource,
    InvalidSignature,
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

#[derive(Debug, Eq, PartialEq)]
pub enum PendingEventRoute {
    RunUnderNewPlan,
    RefusePlanChanged,
}

impl PendingEventRoute {
    pub fn refusal(&self) -> Option<Disposition> {
        (*self == Self::RefusePlanChanged).then_some(Disposition::PlanChanged)
    }
}

/// Checks the actual argument record in both type tables. Type IDs are
/// local to a plan. Execution still checks the caller and argument labels.
pub fn route_pending_event_after_cutover(
    old_plan: &VerifiedPlan<'_>,
    new_plan: &VerifiedPlan<'_>,
    handler_id: HandlerId,
    argument: &Datum,
) -> PendingEventRoute {
    let accepts = |plan: &VerifiedPlan<'_>| {
        plan.session_handler(handler_id).is_some_and(|handler| {
            crate::eval::types::check(plan, handler.argument_row_type, argument).is_ok()
        })
    };
    if old_plan.header.lineage == new_plan.header.lineage && accepts(old_plan) && accepts(new_plan)
    {
        PendingEventRoute::RunUnderNewPlan
    } else {
        PendingEventRoute::RefusePlanChanged
    }
}
