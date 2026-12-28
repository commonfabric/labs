//! Sequenced history operations for a single, exclusively held space.
//! The host supplies authenticated identities, reserved ingress IDs and time.
//! Reports and branch data are for the trusted executor, before release checks.

#![forbid(unsafe_code)]

mod branch;
mod declarations;
pub(crate) use branch::{replay_branch_inputs, step_blobs};
mod policy;
mod recovery;
mod rewind;
mod undo;

use std::fmt;

use commonfabric_core_ir::plan::LineageId;
use commonfabric_core_kernel::KernelFault;
use serde::{Deserialize, Serialize};

use crate::{
    binding::{self, Snapshot, Store},
    events::PrincipalId,
    labels::{self, PolicyKey},
    log::{self, LoggedArgument},
    members::Role,
    schema::RelationKey,
    sequencer::{
        BatchLimits, BatchOptions, DeriveHook, EventOverlay, OverlayView, QueuedEvent, RowId,
        Sequencer,
    },
};

pub use branch::{
    Branch, BranchEvent, BranchPolicyOverrides, BranchReader, MergeReport, RecordedBranchEffect,
    merge_branch,
};
pub use policy::FloorFailure;
pub use recovery::{RecoveryRefusalReport, RecoveryReport, recover, recover_event};
pub use rewind::{HOST, RewindReport, rewind_to_timestamp_ms};
pub use undo::{SkipReason, UndoReport, undo, undo_event};

/// A whole row (field absent) or one permanent field slot.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Location {
    #[serde(with = "log::RelationWire")]
    pub relation: RelationKey,
    pub id: RowId,
    pub field: Option<u32>,
}

/// Admission of a fresh history input. Only supply an author resolver when
/// the authenticated write attests authorship for this principal.
#[derive(Clone, Copy)]
pub struct Input {
    pub actor: PrincipalId,
    pub ingress: u64,
    pub now_ms: i64,
    pub plan_hash: [u8; 32],
    pub author: Option<fn(PrincipalId) -> String>,
}

/// A rejected request or a failure of its durable transaction.
#[derive(Debug)]
pub enum Error {
    Store(binding::Error),
    Labels(labels::Error),
    Unauthorized(PrincipalId),
    OutsideHistory {
        target: u64,
        floor: u64,
        head: u64,
    },
    NoEventAtGenesis,
    PolicyUnavailable(PolicyKey),
    PolicyLoosening(PolicyKey),
    AmbiguousPlan(RelationKey),
    /// This build cannot decode a plan that declares the rows of the lineage.
    Undecoded(LineageId),
    WriteDenied(Location),
    /// The row does not fit the fields that a later version gave its table.
    LayoutChanged(Location),
    /// No version that the space installed declares the column.
    Undeclared(Location),
    Floors(Vec<FloorFailure>),
    RecoveryRefused(RecoveryRefusalReport),
    StaleBranch,
    /// A persisted branch journal is malformed.
    InvalidBranch,
    /// The event requires operations the branch cannot record.
    UnsupportedOverlay,
}

impl fmt::Display for Location {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "relation {}", self.relation.relation.0)?;
        match self.field {
            Some(field) => write!(f, ", field {field}"),
            None => Ok(()),
        }
    }
}

/// Names relations and fields by number. A server logs these texts, so they hold
/// no row, no value and no person.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(e) => e.fmt(f),
            Self::Labels(e) => e.fmt(f),
            Self::Unauthorized(_) => f.write_str("The person may not do this"),
            Self::OutsideHistory {
                target,
                floor,
                head,
            } => write!(f, "Batch {target} is not between {floor} and {head}"),
            Self::NoEventAtGenesis => f.write_str("The first batch has no event"),
            Self::PolicyUnavailable((_, policy)) => {
                write!(f, "Policy {} cannot be checked here", policy.0)
            }
            Self::PolicyLoosening((_, policy)) => write!(f, "Policy {} would loosen", policy.0),
            Self::AmbiguousPlan(relation) => {
                write!(
                    f,
                    "No single plan declares relation {}",
                    relation.relation.0
                )
            }
            Self::Undecoded(_) => f.write_str("A plan that declares the rows does not decode"),
            Self::WriteDenied(at) => write!(f, "Write denied at {at}"),
            Self::LayoutChanged(at) => write!(f, "The row no longer fits the fields at {at}"),
            Self::Undeclared(at) => write!(f, "No installed version declares {at}"),
            Self::Floors(failures)
            | Self::RecoveryRefused(RecoveryRefusalReport { failures, .. }) => {
                f.write_str("Required integrity is missing")?;
                match failures.first() {
                    Some(failure) => write!(f, " at {}", failure.location),
                    None => Ok(()),
                }
            }
            Self::StaleBranch => f.write_str("The branch does not exist"),
            Self::InvalidBranch => f.write_str("The branch log is invalid"),
            Self::UnsupportedOverlay => f.write_str("The branch cannot record these changes"),
        }
    }
}

impl std::error::Error for Error {}

impl From<binding::Error> for Error {
    fn from(e: binding::Error) -> Self {
        Self::Store(e)
    }
}

impl From<labels::Error> for Error {
    fn from(e: labels::Error) -> Self {
        Self::Labels(e)
    }
}

impl From<KernelFault> for Error {
    fn from(e: KernelFault) -> Self {
        Self::Labels(e.into())
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Resolves the populated SPACE-15 ACL in one read. Unprovisioned stores
/// have no authenticated owner or fallback writer here.
fn role(store: &Store, actor: PrincipalId) -> Result<Option<Role>> {
    Ok(store
        .members()
        .entries(actor)?
        .and_then(|(own, everyone)| own.max(everyone.map(|role| role.min(Role::Writer)))))
}

// LABEL-86. Only an owner may install policy or recover the whole space.
fn authorize(store: &Store, actor: PrincipalId, required: Role) -> Result<()> {
    if role(store, actor)? >= Some(required) {
        Ok(())
    } else {
        Err(Error::Unauthorized(actor))
    }
}

// LIFE-25. The floor itself is usable, including the prior values of its batch.
fn at_batch<T>(
    store: &Store,
    target: u64,
    read: impl FnOnce(&Snapshot<'_>, u64, u64) -> Result<T>,
) -> Result<T> {
    store.reader()?.read(|s| {
        let floor = log::history_floor(s)?;
        let head = log::head_batch(s.db())?;
        if !(floor..=head).contains(&target) {
            return Ok(Err(Error::OutsideHistory {
                target,
                floor,
                head,
            }));
        }
        Ok(read(s, s.db().identity()?.generation, head))
    })?
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    rmp_serde::to_vec(value)
        .map_err(|_| binding::Error::Format("Cannot encode history record").into())
}

const UNDO_TARGET: &[u8] = b"history/undo";
const RECOVER_TARGET: &[u8] = b"history/recover";
const POLICY_TARGET: &[u8] = b"history/policy";
pub(super) const REWIND_TARGET: &[u8] = b"history/rewind";

/// Identifies a direct history commit with no handler plan. Each operation
/// records one target batch or branch ID as an unlabeled big-endian u64.
pub(crate) fn is_builtin_history(record: &log::BatchRecord) -> bool {
    matches!(record.events.as_slice(), [event]
        if event.plan_hash == [0; 32]
        && matches!(
            event.target.as_slice(),
            UNDO_TARGET | RECOVER_TARGET | POLICY_TARGET | REWIND_TARGET
        )
        && matches!(event.arguments.as_slice(), [arg] if arg.label == 0 && arg.value.len() == 8))
}

// LIFE-20. History never submits an effect or reverses an authority change.
// LABEL-51. Only new classes and explicitly merged declarations share this transaction.
// An operation that writes rows back exactly as recorded has no policy to persist.
fn commit(
    store: &mut Store,
    input: Input,
    operation: &[u8],
    target: u64,
    mut overlay: EventOverlay,
    policy: Option<policy::Policy>,
) -> Result<u64> {
    let mut event = QueuedEvent {
        ingress: input.ingress,
        principal: input.actor.0,
        target: operation.to_vec(),
        retry_key: None,
        plan_hash: input.plan_hash,
        arguments: vec![LoggedArgument {
            value: target.to_be_bytes().to_vec(),
            label: 0,
        }],
        evidence: None,
        admitted_at_ms: input.now_ms,
        random_seed: [0; 32],
        provenance: None,
    };
    if let Some(policy) = &policy {
        overlay.plane_records = policy.records()?;
    }
    let mut writes = Some(overlay);
    let mut sequencer = Sequencer::open(store, BatchLimits::default())?;
    event.admitted_at_ms = event.admitted_at_ms.max(sequencer.coarse_time_ms());
    let options = BatchOptions {
        coarse_time_ms: event.admitted_at_ms,
        write_plane: policy.map(|policy| -> crate::sequencer::PlaneWriter<'_> {
            Box::new(move |writer, _| policy.persist(writer))
        }),
        ..Default::default()
    };
    let report = sequencer.submit(
        vec![event],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            writes
                .take()
                .ok_or(binding::Error::Format("History input ran twice"))
        },
        options,
    )?;
    Ok(report.require_accepted()?.durable.batch)
}

/// Includes the policy dictionary in the same writer turn as the released report.
fn commit_event(
    store: &mut Store,
    event: &crate::space::SpaceEvent<'_>,
    mut overlay: EventOverlay,
    policy: policy::Policy,
    derive: Option<&mut dyn DeriveHook>,
    result: crate::space::SpaceResult,
) -> Result<()> {
    overlay.plane_records = policy.records()?;
    let mut seq = Sequencer::open(store, BatchLimits::default())?;
    seq.submit_space(
        event,
        overlay,
        BatchOptions {
            write_plane: Some(Box::new(move |writer, _| policy.persist(writer))),
            derive,
            ..Default::default()
        },
        |_| Ok(result),
    )?
    .require_accepted()?;
    Ok(())
}
