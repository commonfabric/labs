//! Sequences a space's admitted events and releases their effects after sync.

#![forbid(unsafe_code)]

mod change_index;
mod commit;
mod overlay;
pub mod text;

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, btree_map::Entry},
    ops::{Deref, DerefMut},
};

use commonfabric_core_ir::plan::ExecutablePlan;

use crate::binding::Row;
use crate::schema::outcome::{ReasonClass, Unsupported};
use crate::{
    LabelClassId,
    binding::{Error, Result, Snapshot, Store, Writer},
    image::{self, MemoryImage},
    log::{
        BatchRecord, EventOutcome, LoggedArgument, LoggedEvent, LoggedProvenance, PlaneRecord,
        RefusalReason, RemoteBasisEntry, read_batch,
    },
    schema::RelationKey,
};

use self::{
    commit::{PreparedBatch, ReplayPlan, claim_epoch, verify_head},
    overlay::{BatchRows, next_version},
};

pub use change_index::{
    ChangeWindow, IndexedChange, change_floor, index_change_floor, read_change_range, read_changes,
};
pub(crate) use change_index::{advance_floors, forget_redefined_indexes, trim_changes};
pub use overlay::{BatchView, OverlayView, RowChange, RowKey};

/// The runtime's fixed-width row identifier.
pub type RowId = [u8; 32];

/// The size a queued event with these parts counts against the batch bound.
pub fn queued_len(
    target: usize,
    retry_key: Option<&[u8]>,
    evidence: Option<&[u8]>,
    arguments: &[LoggedArgument],
) -> usize {
    let mut bytes: usize = 8 + 32 + 4 + 1 + 32 + 4 + 1 + 8 + 32;
    bytes = bytes.saturating_add(target);
    for value in [retry_key, evidence].into_iter().flatten() {
        bytes = bytes.saturating_add(4).saturating_add(value.len());
    }
    for argument in arguments {
        bytes = bytes.saturating_add(8).saturating_add(argument.value.len());
    }
    bytes
}

/// An admitted event and the complete inputs to its handler.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueuedEvent {
    pub ingress: u64,
    pub principal: [u8; 32],
    pub target: Vec<u8>,
    pub retry_key: Option<Vec<u8>>,
    pub plan_hash: [u8; 32],
    pub arguments: Vec<LoggedArgument>,
    pub evidence: Option<Vec<u8>>,
    pub admitted_at_ms: i64,
    pub random_seed: [u8; 32],
    /// What the session stated about the origin of the inputs, if the event is
    /// from the log.
    pub provenance: Option<Box<LoggedProvenance>>,
}

impl QueuedEvent {
    /// Restores execution inputs from the log. A retry key belongs to admission.
    fn from_logged(event: &LoggedEvent) -> Self {
        Self {
            ingress: event.ingress,
            principal: event.principal,
            target: event.target.clone(),
            retry_key: None,
            plan_hash: event.plan_hash,
            arguments: event.arguments.clone(),
            evidence: event.evidence.clone(),
            admitted_at_ms: event.admitted_at_ms,
            random_seed: event.random_seed,
            provenance: event.provenance.clone(),
        }
    }

    /// Returns the admission time in the unit of label deadlines, whole seconds
    /// since the Unix epoch. A time before the epoch returns zero.
    pub fn admitted_at_seconds(&self) -> u64 {
        self.admitted_at_ms.max(0) as u64 / 1000
    }

    /// Counts queue bytes using fixed-width scalar, length, and optional tags.
    pub fn byte_len(&self) -> usize {
        queued_len(
            self.target.len(),
            self.retry_key.as_deref(),
            self.evidence.as_deref(),
            &self.arguments,
        )
        .saturating_add(self.provenance.as_ref().map_or(0, |p| p.byte_len()))
    }

    pub(crate) fn into_logged(self, outcome: EventOutcome) -> LoggedEvent {
        LoggedEvent {
            ingress: self.ingress,
            principal: self.principal,
            target: self.target,
            plan_hash: self.plan_hash,
            arguments: self.arguments,
            evidence: self.evidence,
            admitted_at_ms: self.admitted_at_ms,
            random_seed: self.random_seed,
            outcome,
            signer_id: None,
            signature: None,
            provenance: self.provenance,
        }
    }
}

/// A durable effect request. Its key is minted by the handler (EFFECT-10).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
pub struct OutboxEntry {
    pub idempotency_key: [u8; 32],
    pub sink: Vec<u8>,
    pub payload: Vec<u8>,
    pub label: LabelClassId,
    pub principal: [u8; 32],
    pub expires_at_ms: i64,
}

/// An already admitted internal event, ready to queue after this batch syncs.
/// Ingress identifiers follow the firings' source-event and rule order.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Eq, PartialEq)]
pub struct RuleFiring {
    pub source_ingress: u64,
    pub rule: u32,
    pub ingress: u64,
    pub principal: [u8; 32],
    pub target: Vec<u8>,
}

/// A write to a shared occurrence's state in the acting principal's partition.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OwnedWrite {
    pub site: commonfabric_core_ir::identity::SiteId,
    pub lineage: commonfabric_core_ir::plan::LineageId,
    pub owner: commonfabric_core_ir::identity::Id,
    pub value: crate::instances::Labeled,
}

/// A part's editor history and sparse value advance together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PartEdit {
    pub field: text::Field,
    pub instance: [u8; 32],
    pub principal: Option<[u8; 32]>,
    pub write: OwnedWrite,
}

/// An event's uncommitted writes and effects. All are discarded on refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventOverlay {
    text: Vec<text::Operation>,
    /// Set only when the acting principal holds the sender role alone.
    pub sender_limits: Option<crate::binding::SenderLimits>,
    pub(crate) sender_origins: crate::binding::sender::Origins,
    pub upserts: Vec<(RelationKey, Row)>,
    pub deletes: Vec<(RelationKey, RowId)>,
    /// Asserts a client-observed pre-batch durable version or absence (`None`).
    /// A preceding mutation of the row in this batch invalidates the guard.
    pub version_guards: Vec<(RelationKey, RowId, Option<i64>)>,
    /// Shared occurrences whose personal columns change, and the acting
    /// person's partition. Only that partition advances.
    pub personal_columns: Vec<(RowKey, u32)>,
    /// Instances with a change in a part and the partitions that advance.
    pub parts: BTreeSet<([u8; 32], u32)>,
    /// Shared texts in a part, with their sparse addresses and history keys.
    pub part_text: Vec<PartEdit>,
    pub owned: Vec<OwnedWrite>,
    pub remove_owned: Vec<commonfabric_core_ir::identity::Id>,
    pub outbox: Vec<OutboxEntry>,
    pub rule_firings: Vec<RuleFiring>,
    pub plane_records: Vec<PlaneRecord>,
    /// Provisional class IDs referenced by this event's writes.
    pub classes: Vec<(LabelClassId, commonfabric_core_kernel::FactoredLabel)>,
    /// External instance handles read from Home wishes and persisted by this event.
    pub externals: Vec<crate::instances::ExternalInstance>,
    pub commit_decision: EventOutcome,
}

impl EventOverlay {
    /// Creates an empty overlay with a handler verdict.
    pub fn new(commit_decision: EventOutcome) -> Self {
        Self {
            text: Vec::new(),
            sender_limits: None,
            sender_origins: Default::default(),
            upserts: Vec::new(),
            deletes: Vec::new(),
            version_guards: Vec::new(),
            personal_columns: Vec::new(),
            parts: BTreeSet::new(),
            part_text: Vec::new(),
            owned: Vec::new(),
            remove_owned: Vec::new(),
            outbox: Vec::new(),
            rule_firings: Vec::new(),
            plane_records: Vec::new(),
            classes: Vec::new(),
            externals: Vec::new(),
            commit_decision,
        }
    }
}

/// Executes a handler against the accepted state of its predecessors.
pub trait BatchHandler {
    /// Returns a verdict with provisional effects. Store errors abort the turn.
    /// Handler faults and fuel exhaustion belong in a refused verdict.
    fn run(&mut self, event: &QueuedEvent, view: &mut OverlayView<'_>) -> Result<EventOverlay>;
}

impl<F> BatchHandler for F
where
    F: FnMut(&QueuedEvent, &mut OverlayView<'_>) -> Result<EventOverlay>,
{
    fn run(&mut self, event: &QueuedEvent, view: &mut OverlayView<'_>) -> Result<EventOverlay> {
        self(event, view)
    }
}

/// Checks a successful handler's provisional effects against the commit policy.
pub trait CommitChecker {
    /// Returns the refusal to log when the event does not pass the check.
    fn check(
        &mut self,
        event: &QueuedEvent,
        view: &OverlayView<'_>,
        overlay: &EventOverlay,
    ) -> std::result::Result<(), RefusalReason>;
}

impl<F> CommitChecker for F
where
    F: FnMut(
        &QueuedEvent,
        &OverlayView<'_>,
        &EventOverlay,
    ) -> std::result::Result<(), RefusalReason>,
{
    fn check(
        &mut self,
        event: &QueuedEvent,
        view: &OverlayView<'_>,
        overlay: &EventOverlay,
    ) -> std::result::Result<(), RefusalReason> {
        self(event, view, overlay)
    }
}

/// A derived relation's changes on an in-batch read.
#[derive(Default)]
pub struct DerivedRows {
    pub upserts: Vec<Row>,
    pub deletes: Vec<RowId>,
}

/// The row portion of a set of writes, applied in upsert-then-delete order.
#[derive(Default)]
pub struct RowWrites {
    pub upserts: Vec<(RelationKey, Row)>,
    pub deletes: Vec<(RelationKey, RowId)>,
}

/// The durable portion of batch derivation.
#[derive(Default)]
pub struct DerivedBatch {
    pub rows: RowWrites,
    pub rule_firings: Vec<RuleFiring>,
}

/// Computes derived relations from accepted changes and latest-state firings.
pub trait DeriveHook {
    /// Computes one relation's pending updates for a handler read (STORE-25).
    /// The result is a preview. Implementations must not publish its effects.
    fn flush(&mut self, relation: RelationKey, view: &BatchView<'_>) -> Result<DerivedRows>;

    /// Computes derived writes and firings for this accepted prefix (STORE-24).
    fn finish(&mut self, view: &BatchView<'_>) -> Result<DerivedBatch>;

    /// Writes derived indexes in the row transaction. After a WAL rollback
    /// `finish` replaces all pending changes before the next attempt.
    fn write_indexes(&mut self, _writer: &Writer<'_>) -> Result<()> {
        Ok(())
    }
}

/// The plane's transaction hook for dictionary, policy, and authority writes.
/// The hook writes through the supplied writer and leaves publication to the
/// durable commit. Ordinary relation writes belong in the overlay.
pub type PlaneWriter<'a> = Box<dyn FnOnce(&Writer<'_>, &[PlaneRecord]) -> Result<()> + 'a>;

#[derive(Default)]
struct Submission {
    events: Vec<QueuedEvent>,
    signer_keys: BTreeMap<u64, Box<commonfabric_core_identity::PublicKey>>,
}

/// How a call between spaces affects admission and retries in this batch.
#[derive(Clone, Copy)]
pub enum CallCommit {
    /// The outgoing calls hold the retry key until the last answer.
    Sending { ingress: u64 },
    /// The receiver keeps its receipt past the ordinary retry window.
    Receiving { through_ms: i64 },
    /// The other space has decided. A failed write must retry that answer.
    Settling,
}

/// Additional inputs and hooks for a single submission.
#[derive(Default)]
pub struct BatchOptions<'a> {
    /// Detached signatures for calls whose sanitized log omits the wire envelope.
    pub signatures: BTreeMap<u64, crate::log::LoggedSignature>,
    /// Verified invocation keys indexed by this submission's ingress IDs.
    pub signer_keys: BTreeMap<u64, Box<commonfabric_core_identity::PublicKey>>,
    /// IDENT-16 applies to a refusal as well, including a retry at the page limit.
    pub delegates: BTreeMap<u64, crate::space::Provenance>,
    pub coarse_time_ms: i64,
    pub remote_basis: Vec<RemoteBasisEntry>,
    /// Owners of new user partitions when the acting principal is different.
    pub partition_principals: BTreeMap<u32, [u8; 32]>,
    /// Commit policy check for live submissions.
    pub check: Option<&'a mut dyn CommitChecker>,
    pub derive: Option<&'a mut dyn DeriveHook>,
    pub write_plane: Option<PlaneWriter<'a>>,
    pub call: Option<CallCommit>,
}

/// Limits on the admitted inputs a host may submit in a single turn.
#[derive(Clone, Copy, Debug)]
pub struct BatchLimits {
    pub max_events: usize,
    pub max_bytes: usize,
}

impl Default for BatchLimits {
    fn default() -> Self {
        Self {
            max_events: 100,
            // Leave room for the admission envelope and labeled fields.
            max_bytes: 9 * 1024 * 1024,
        }
    }
}

/// A space's generation, batch number, and independent partition positions.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SpacePositions {
    pub generation: u64,
    pub batch: u64,
    pub space_position: u64,
    /// User partitions, with the space partition held in `space_position`.
    pub partition_positions: BTreeMap<u32, u64>,
}

/// The counts, acknowledgments, and effects released by a durable commit.
#[derive(Debug, Default)]
pub struct BatchReport {
    /// A WAL rollback shortened the accepted prefix after handlers ran.
    /// Projections built from the original prefix must be discarded.
    pub wal_retried: bool,
    pub events_processed: usize,
    pub accepted: usize,
    pub refused: usize,
    /// Upserts and deletes submitted by accepted handlers, before coalescing.
    pub handler_row_writes: usize,
    /// Page instances and partitions with changed application state.
    pub parts: BTreeSet<([u8; 32], u32)>,
    /// Net row keys published by this turn.
    pub changed: Vec<RowKey>,
    /// Owners removed at this cut, including creations deleted in the batch.
    pub removed: BTreeSet<RowId>,
    /// Durable relation writes attributable to accepted handlers.
    pub physical_row_writes: usize,
    /// Additional durable relation writes attributable only to derivation.
    pub derived_row_writes: usize,
    pub change_index_writes: usize,
    pub log_record_bytes: usize,
    pub outcomes: Vec<(u64, EventOutcome)>,
    pub durable: SpacePositions,
    pub outbox: Vec<OutboxEntry>,
    pub rule_firings: Vec<RuleFiring>,
}

impl BatchReport {
    /// Returns the report of a commit that its caller applies to its own
    /// state. The sequencer records a commit above the page bound as refused
    /// (STORE-83), and that is an error here.
    pub fn require_accepted(self) -> Result<Self> {
        if self.accepted == 0 {
            return Err(Error::WalBudgetExceeded);
        }
        Ok(self)
    }
}

#[derive(Clone, Copy)]
enum BatchMode<'a> {
    Live,
    Replay(&'a BatchRecord, &'a BTreeMap<[u8; 32], ReplayPlan>),
}

/// Owns the writer epoch and both positions for a store's sequencing turns.
pub struct Sequencer<'a> {
    store: &'a mut Store,
    state: State<'a>,
}

/// The writer epoch and positions retained between turns on the same store.
pub struct SequencerState {
    limits: BatchLimits,
    epoch: u64,
    sequenced: SpacePositions,
    durable: SpacePositions,
    coarse_time_ms: i64,
    needs_reopen: bool,
    /// The fields that the log already named for a refused row.
    unfit: RefCell<BTreeSet<(RelationKey, Option<u32>)>>,
}

enum State<'a> {
    Owned(SequencerState),
    Borrowed(&'a mut SequencerState),
}

impl Deref for State<'_> {
    type Target = SequencerState;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Owned(state) => state,
            Self::Borrowed(state) => state,
        }
    }
}

impl DerefMut for State<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            Self::Owned(state) => state,
            Self::Borrowed(state) => state,
        }
    }
}

pub(crate) fn check_positions(db: &crate::binding::Database) -> Result<SpacePositions> {
    commit::read_positions(db).map(|(head, _)| head)
}

impl SequencerState {
    /// A destination for a writer handoff. It cannot submit until it acquires
    /// a live epoch, and returns to the paused writer after publication.
    pub fn unclaimed(limits: BatchLimits) -> Self {
        Self {
            limits,
            epoch: 0,
            sequenced: SpacePositions::default(),
            durable: SpacePositions::default(),
            coarse_time_ms: 0,
            needs_reopen: true,
            unfit: RefCell::default(),
        }
    }

    /// Claims a writer epoch and loads the last durable positions.
    pub fn open(store: &mut Store, limits: BatchLimits) -> Result<Self> {
        let (epoch, durable, coarse_time_ms) = claim_epoch(store)?;
        Ok(Self {
            limits,
            epoch,
            sequenced: durable.clone(),
            durable,
            coarse_time_ms,
            needs_reopen: false,
            unfit: RefCell::default(),
        })
    }

    /// Returns the coarse time of the last durable batch, or zero at genesis.
    pub fn coarse_time_ms(&self) -> i64 {
        self.coarse_time_ms
    }

    pub(crate) fn durable(&self) -> &SpacePositions {
        &self.durable
    }

    /// The generation of the store and the number of its last batch, as this
    /// state knows them.
    pub fn last_batch(&self) -> (u64, u64) {
        (self.durable.generation, self.durable.batch)
    }

    /// Moves the newer claim between two turns of the same space writer.
    /// Keep each turn's input limits. The next commit still checks the
    /// epoch and durable head against the store (STORE-27).
    pub fn take_newer_epoch(&mut self, paused: &mut Self) -> bool {
        if paused.epoch <= self.epoch {
            return false;
        }
        std::mem::swap(self, paused);
        std::mem::swap(&mut self.limits, &mut paused.limits);
        true
    }

    /// Reports whether `store` still holds the epoch this state claimed and
    /// the head it last made durable, so the next turn can resume the state
    /// instead of claiming an epoch. Another sequencer opened on the store,
    /// or a failed write of this one, makes it `false`. Each transaction
    /// still verifies the epoch before it writes (STORE-27).
    pub fn holds(&self, store: &Store) -> Result<bool> {
        Ok(!self.needs_reopen && commit::holds_head(&store.db(), self.epoch, &self.durable)?)
    }
}

/// The generation of the store and the number of its last batch. Every commit
/// of events raises the number, whoever writes it.
pub fn last_batch(store: &Store) -> Result<(u64, u64)> {
    commit::last_batch(&store.db())
}

impl<'a> Sequencer<'a> {
    /// Claims a writer epoch and loads the last durable positions.
    pub fn open(store: &'a mut Store, limits: BatchLimits) -> Result<Self> {
        let state = SequencerState::open(store, limits)?;
        Ok(Self {
            store,
            state: State::Owned(state),
        })
    }

    /// Borrows the original store and its sequencing state for one turn.
    pub fn resume(store: &'a mut Store, state: &'a mut SequencerState) -> Self {
        Self {
            store,
            state: State::Borrowed(state),
        }
    }

    /// Provides access to durable snapshots and the binding's work counters.
    pub fn store(&self) -> &Store {
        self.store
    }

    pub(crate) fn store_mut(&mut self) -> &mut Store {
        self.store
    }

    /// Commits a separate authority turn through the active single writer.
    pub fn write_labels<T>(
        &mut self,
        labels: &mut crate::labels::LabelStore,
        write: impl FnOnce(&mut crate::labels::LabelWriteTx<'_, '_>) -> crate::labels::Result<T>,
    ) -> crate::labels::Result<T> {
        labels.write(self.store, write)
    }

    /// Returns the last position visible to readers and acknowledgments.
    pub fn durable(&self) -> &SpacePositions {
        &self.state.durable
    }

    /// Returns the coarse time of the last durable batch, or zero at genesis.
    pub fn coarse_time_ms(&self) -> i64 {
        self.state.coarse_time_ms
    }

    /// Returns the sequenced position, including rollback to durable on failure.
    pub fn sequenced(&self) -> &SpacePositions {
        &self.state.sequenced
    }

    /// Runs an entire bounded submission. The caller retains its inputs until
    /// success. A write failure requires reopening the store before retrying.
    pub fn submit(
        &mut self,
        events: Vec<QueuedEvent>,
        handler: &mut (impl BatchHandler + ?Sized),
        options: BatchOptions<'_>,
    ) -> Result<BatchReport> {
        self.submit_with_signers(events, BTreeMap::new(), handler, options)
    }

    /// Associates verified session keys by ingress. Signature evidence stays
    /// on each event and the log references the key by its space-local ID.
    pub fn submit_with_signers(
        &mut self,
        events: Vec<QueuedEvent>,
        signer_keys: BTreeMap<u64, Box<commonfabric_core_identity::PublicKey>>,
        handler: &mut (impl BatchHandler + ?Sized),
        options: BatchOptions<'_>,
    ) -> Result<BatchReport> {
        self.submit_batch(
            Submission {
                events,
                signer_keys,
            },
            handler,
            options,
            BatchMode::Live,
            None,
            None,
        )
    }

    pub fn submit_with_image(
        &mut self,
        events: Vec<QueuedEvent>,
        handler: &mut (impl BatchHandler + ?Sized),
        options: BatchOptions<'_>,
        image: &mut MemoryImage,
    ) -> Result<BatchReport> {
        self.submit_batch(
            Submission {
                events,
                ..Default::default()
            },
            handler,
            options,
            BatchMode::Live,
            Some(image),
            None,
        )
    }

    /// Replays a retained batch or resumes its trailing steps at the same head.
    /// The caller supplies the destination schema for the batch. The handler
    /// reruns accepted pattern events with the persisted executable and evidence.
    /// Space verbs restore the changes recorded by their settlement.
    /// The destination retains each executable used by replay.
    /// Recorded refusals and plane changes are authoritative, and consumed
    /// claims are retained in the log without another application.
    pub fn replay_batch(
        &mut self,
        source: &Snapshot<'_>,
        generation: u64,
        batch: u64,
        handler: &mut impl FnMut(
            &ExecutablePlan,
            &QueuedEvent,
            &mut OverlayView<'_>,
        ) -> Result<EventOverlay>,
        options: BatchOptions<'_>,
    ) -> Result<BatchReport> {
        if !self.state.holds(self.store)? {
            return Err(Error::Format("Stale replay writer"));
        }
        if self.durable().generation == generation && self.durable().batch == batch {
            let expected = read_batch(source, generation, batch)?
                .ok_or(Error::Format("Replay batch is missing from the source log"))?;
            if self
                .store
                .read(|s| read_batch(s, generation, batch))?
                .as_ref()
                != Some(&expected)
            {
                return Err(Error::Format("Conflicting replay head"));
            }
            crate::binding::steps::replay(self.store, source, generation, batch)?;
            // The durable batch already released its effects and acknowledgments.
            return Ok(BatchReport {
                durable: self.durable().clone(),
                ..Default::default()
            });
        }
        if self.durable().generation != generation
            || self.durable().batch.checked_add(1) != Some(batch)
        {
            return Err(Error::Format(
                "Replay destination is not at the preceding batch",
            ));
        }
        crate::binding::steps::replay(self.store, source, generation, batch - 1)?;
        let report = self.replay_record(source, generation, batch, handler, options)?;
        crate::binding::steps::replay(self.store, source, generation, batch)?;
        Ok(report)
    }

    fn replay_record(
        &mut self,
        source: &Snapshot<'_>,
        generation: u64,
        batch: u64,
        handler: &mut impl FnMut(
            &ExecutablePlan,
            &QueuedEvent,
            &mut OverlayView<'_>,
        ) -> Result<EventOverlay>,
        mut options: BatchOptions<'_>,
    ) -> Result<BatchReport> {
        let record = read_batch(source, generation, batch)?
            .ok_or(Error::Format("Replay batch is missing from the source log"))?;
        if record.is_source_install() {
            return self.replay_source_batch(source, generation, batch);
        }
        if record.events.is_empty() {
            return Err(Error::Format("Replay batch has no logged events"));
        }
        if self.state.durable.batch.checked_add(1) != Some(batch) {
            return Err(Error::Format(
                "Replay destination is not at the preceding batch",
            ));
        }
        options.coarse_time_ms = record.header.coarse_time_ms;
        options.remote_basis.clone_from(&record.remote_basis);
        options.check = None;
        let space = crate::space::replay::load(source, self.store, &record)?;
        let mut plans = BTreeMap::new();
        let mut signer_keys = BTreeMap::new();
        for event in &record.events {
            if let Some(id) = event.signer_id {
                let key = crate::signers::by_id(source, id)?
                    .ok_or(Error::Format("Missing replay signer"))?;
                signer_keys.insert(event.ingress, Box::new(key));
                if let Some(signature) = &event.signature {
                    options.signatures.insert(event.ingress, signature.clone());
                }
            }
            if event.outcome.applied()
                && space.is_none()
                && let Entry::Vacant(entry) = plans.entry(event.plan_hash)
            {
                entry.insert(ReplayPlan::load(source.db(), &event.plan_hash)?);
            }
        }
        let mut logged_events = record.events.iter();
        let mut events: Vec<_> = record.events.iter().map(QueuedEvent::from_logged).collect();
        let mut recorded = None;
        let mut settlement = None;
        if let Some(replay) = space {
            events[0].retry_key = Some(replay.key);
            recorded = Some(replay.overlay);
            settlement = Some(replay.settle);
            if replay.provenance.is_some() {
                crate::space::attach_provenance(&mut options, events[0].ingress, replay.provenance);
            }
            options.derive = None;
        }
        self.submit_batch(
            Submission {
                events,
                signer_keys,
            },
            &mut |event: &QueuedEvent, view: &mut OverlayView<'_>| {
                let logged = logged_events
                    .next()
                    .expect("one log entry per replay event");
                if let Some(mut overlay) = recorded.take() {
                    for op in &record.plane_records {
                        match op {
                            PlaneRecord::Text { record } => {
                                overlay.text.push(
                                    rmp_serde::from_slice(record).map_err(|_| {
                                        Error::Format("Invalid space text operation")
                                    })?,
                                );
                            }
                            PlaneRecord::ExternalInstance { space, instance } => {
                                overlay.externals.push(crate::instances::ExternalInstance {
                                    space: *space,
                                    instance: commonfabric_core_ir::identity::Id::from_bytes(
                                        *instance,
                                    ),
                                });
                            }
                            _ => {}
                        }
                    }
                    return Ok(overlay);
                }
                if !logged.outcome.applied() {
                    return Ok(EventOverlay::new(logged.outcome.clone()));
                }
                let mut overlay = handler(&plans[&event.plan_hash].executable, event, view)?;
                // Replay uses the logged attribution and verdict, even if
                // the deployment has since changed its storage limits.
                overlay.sender_limits = None;
                overlay.sender_origins.clear();
                Ok(overlay)
            },
            options,
            BatchMode::Replay(&record, &plans),
            None,
            settlement,
        )
    }

    pub(crate) fn submit_one(
        &mut self,
        event: QueuedEvent,
        overlay: EventOverlay,
        options: BatchOptions<'_>,
        settle: crate::space::Settlement<'_>,
    ) -> Result<BatchReport> {
        let mut overlay = Some(overlay);
        self.submit_batch(
            Submission {
                events: vec![event],
                ..Default::default()
            },
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                overlay.take().ok_or(Error::Format("Space event ran twice"))
            },
            options,
            BatchMode::Live,
            None,
            Some(settle),
        )
    }

    fn submit_batch(
        &mut self,
        Submission {
            mut events,
            signer_keys,
        }: Submission,
        handler: &mut (impl BatchHandler + ?Sized),
        mut options: BatchOptions<'_>,
        mode: BatchMode<'_>,
        mut image: Option<&mut MemoryImage>,
        mut settlement: Option<crate::space::Settlement<'_>>,
    ) -> Result<BatchReport> {
        if self.state.needs_reopen {
            return Err(Error::Format("Reopen the store after a failed batch write"));
        }
        let signer_keys = if options.signer_keys.is_empty() {
            signer_keys
        } else if signer_keys.is_empty() && matches!(mode, BatchMode::Live) {
            std::mem::take(&mut options.signer_keys)
        } else {
            return Err(Error::Format("Conflicting signer sources"));
        };
        if options
            .signatures
            .keys()
            .any(|id| !signer_keys.contains_key(id))
        {
            return Err(Error::Format("Invalid event signature"));
        }
        self.validate_inputs(&mut events, &mut options)?;
        if signer_keys
            .keys()
            .any(|id| events.binary_search_by_key(id, |e| e.ingress).is_err())
        {
            return Err(Error::Format("Signer has no event in this batch"));
        }
        if options
            .delegates
            .keys()
            .any(|id| events.binary_search_by_key(id, |e| e.ingress).is_err())
        {
            return Err(Error::Format("Delegate has no event in this batch"));
        }
        if events.is_empty() {
            return Ok(BatchReport {
                durable: self.state.durable.clone(),
                ..BatchReport::default()
            });
        }

        let mut prefix = Vec::new();
        let mut prepared = self.store.read(|snapshot| {
            verify_head(snapshot.db(), self.state.epoch, &self.state.durable)?;
            self.prepare(snapshot, events, handler, &mut options, &mut prefix, mode)
        })?;
        if let BatchMode::Replay(record, _) = mode {
            for ((event, _), source) in prepared.events.iter_mut().zip(&record.events) {
                event.signer_id = source.signer_id;
                event.signature.clone_from(&source.signature);
            }
            if !prepared
                .events
                .iter()
                .map(|(event, _)| event)
                .eq(&record.events)
            {
                return Err(Error::Format(
                    "Replay event outcomes differ from the batch log",
                ));
            }
            if !prepared.plane_records.is_empty() {
                return Err(Error::Format(
                    "Replay handlers cannot submit new plane records",
                ));
            }
            let mut text = Vec::new();
            let mut logged_externals = Vec::new();
            let mut plane = Vec::new();
            for op in &record.plane_records {
                match op {
                    PlaneRecord::Text { .. } => text.push(op.clone()),
                    PlaneRecord::ExternalInstance { space, instance } => {
                        logged_externals.push(crate::instances::ExternalInstance {
                            space: *space,
                            instance: commonfabric_core_ir::identity::Id::from_bytes(*instance),
                        });
                    }
                    _ => plane.push(op.clone()),
                }
            }
            if text != prepared.text_records()? {
                return Err(Error::Format(
                    "Replay text operations differ from the batch log",
                ));
            }
            if prepared.externals.is_empty() {
                prepared.externals = logged_externals;
            }
            for change in &record.prior_rows {
                if let Some(sender) = change.sender {
                    prepared
                        .rows
                        .sender_origins
                        .insert((change.relation, change.id), sender.after);
                }
            }
            prepared.plane_records = plane;
            if settlement.is_some() {
                prepared.space_record = prepared.plane_records.pop();
            }
        }
        let membership = prepared
            .plane_records
            .iter()
            .any(|p| matches!(p, PlaneRecord::Membership { .. }));
        if (settlement.is_some() || membership) && prepared.events[0].0.outcome.applied() {
            prepared.positions.space_position = next_version(&self.state.durable, 0)? as u64;
        }
        if let BatchMode::Replay(record, _) = mode
            && (settlement.is_some() || membership)
        {
            let mut positions = prepared.positions.partition_positions.clone();
            positions.insert(0, prepared.positions.space_position);
            if record.header.space_position != prepared.positions.space_position
                || record.header.partition_positions != positions
                || record.header.generation != prepared.positions.generation
            {
                return Err(Error::Format("Invalid replay space positions"));
            }
        }
        let has_plane = options.write_plane.is_some();
        let mut wal_retried = false;
        loop {
            // A retry can uncover copies that the last event overwrote.
            prepared.prepare_counts(self.store, self.state.epoch, &self.state.durable)?;
            let plane = prepared.plane_application(mode, &mut options.write_plane)?;
            if let Some(image) = image.as_deref_mut() {
                let changes = prepared
                    .rows
                    .changes
                    .iter()
                    .filter_map(|(&(relation, id), change)| {
                        image.sequenced().relation(relation)?;
                        Some(match &change.after {
                            Some(row) => image::RowChange::Upsert {
                                relation,
                                row: Box::new(row.clone().into()),
                            },
                            None => image::RowChange::Delete { relation, id },
                        })
                    })
                    .collect();
                image
                    .sequence(image::DeltaBatch {
                        positions: image::PositionDelta {
                            generation: prepared.positions.generation,
                            batch: prepared.positions.batch,
                            space_position: prepared.positions.space_position,
                            partitions: prepared
                                .rows
                                .touched
                                .keys()
                                .filter(|&&part| part != 0)
                                .map(|&part| (part, prepared.positions.partition_positions[&part]))
                                .collect(),
                        },
                        changes,
                    })
                    .map_err(image_error)?;
            }
            self.state.sequenced = prepared.positions.clone();
            let through = self
                .store
                .retry_limits
                .latest(prepared.events.iter().map(|(event, _)| event.ingress))
                .max(match options.call {
                    Some(CallCommit::Receiving { through_ms }) => Some(through_ms),
                    _ => None,
                });
            // Only a successful commit creates calls. Keep both indexes of the
            // retry key on a refusal, including a retry under the WAL limit.
            let mut deferred = None;
            if let Some(CallCommit::Sending { ingress }) = options.call
                && let Some((event, key)) = prepared
                    .events
                    .iter_mut()
                    .find(|(e, _)| e.ingress == ingress)
                && let EventOutcome::Invocation {
                    receipt,
                    applied: true,
                } = &mut event.outcome
            {
                deferred = Some((ingress, key.take(), receipt.event.take()));
            }
            let outcome = self.store.write_batch(|writer| {
                verify_head(writer.db(), self.state.epoch, &self.state.durable)?;
                writer.committing_batch.set(Some(prepared.positions.batch));
                if let BatchMode::Replay(_, plans) = mode {
                    writer.write_op(|db| {
                        for (hash, plan) in plans {
                            plan.persist(db, hash)?;
                        }
                        Ok(())
                    })?;
                }
                for (event, _) in &mut prepared.events {
                    if let Some(key) = signer_keys.get(&event.ingress) {
                        let id = crate::signers::intern(writer, key)?;
                        if event.signer_id.is_some_and(|source| source != id) {
                            return Err(Error::Format("Replay signer identifier mismatch"));
                        }
                        event.signer_id = Some(id);
                        event.signature = options.signatures.get(&event.ingress).cloned();
                    }
                }
                if let Some(through) = through {
                    crate::events::record_limit(writer, prepared.positions.batch, through)?;
                }
                if let Some(settle) = settlement.take() {
                    commit::write_without_postings(writer, || {
                        settle(writer, &mut prepared.events[0].0, &prepared.positions)
                    })?;
                    if writer.space_changes.borrow().is_some() {
                        let bound = crate::log::meta(writer.db(), "ingress_bound")?;
                        writer.record_space_change(|| {
                            crate::space::replay::Mutation::Admission(bound, through)
                        });
                    }
                }
                prepared.commit(
                    writer,
                    self.state.epoch,
                    plane,
                    &mut options.derive,
                    &options.delegates,
                )
            });
            match outcome {
                Ok(mut report) => {
                    report.wal_retried = wal_retried;
                    report.outcomes = prepared
                        .events
                        .into_iter()
                        .map(|(event, _)| (event.ingress, event.outcome))
                        .collect();
                    #[cfg(all(test, unix))]
                    crate::park::fault::crash("after batch sync");
                    if let Some(image) = image {
                        image.publish_durable();
                    }
                    if through.is_some() {
                        self.store
                            .retry_limits
                            .release(report.outcomes.iter().map(|(id, _)| *id));
                    }
                    self.state.durable = self.state.sequenced.clone();
                    self.state.coarse_time_ms = options.coarse_time_ms;
                    #[cfg(all(test, unix))]
                    crate::park::fault::crash("before subscriber deliveries");
                    return Ok(report);
                }
                Err(error) => {
                    if let Some(image) = image.as_deref_mut() {
                        image.abort_sequenced();
                    }
                    self.state.sequenced = self.state.durable.clone();
                    // Only the WAL guard confirms that there is no commit marker.
                    // Every other I/O error takes the ordinary reopen path.
                    if !matches!(error, Error::WalBudgetExceeded)
                        || !matches!(mode, BatchMode::Live)
                    {
                        self.state.needs_reopen = true;
                        return Err(error);
                    }
                    if matches!(options.call, Some(CallCommit::Settling)) {
                        return Err(error);
                    }
                    let Some(last) = prepared
                        .events
                        .iter()
                        .rposition(|(e, _)| e.outcome.applied())
                    else {
                        return Err(error);
                    };
                    // A one-shot transaction hook cannot be replayed with a
                    // different set of accepted events.
                    let keep_prefix = prepared.events[..last]
                        .iter()
                        .any(|(e, _)| e.outcome.applied());
                    if keep_prefix && has_plane && options.write_plane.is_none() {
                        return Err(error);
                    }
                    if !keep_prefix {
                        options.write_plane = None;
                        options.derive = None;
                    }
                    wal_retried = true;
                    if let Some((ingress, retry, id)) = deferred
                        && let Some((event, key)) = prepared
                            .events
                            .iter_mut()
                            .find(|(e, _)| e.ingress == ingress)
                        && let EventOutcome::Invocation { receipt, .. } = &mut event.outcome
                    {
                        *key = retry;
                        receipt.event = id;
                    }
                    prepared.events[last]
                        .0
                        .outcome
                        .refuse(RefusalReason::CommitPages);
                    options.partition_principals = prepared.partition_principals;
                    options.remote_basis = prepared.remote_basis;
                    options.check = None;
                    let mut cached = std::mem::take(&mut prefix).into_iter();
                    let mut overlays = Vec::new();
                    let mut inputs = Vec::new();
                    for (event, retry) in prepared.events {
                        let mut input = QueuedEvent::from_logged(&event);
                        input.retry_key = retry;
                        inputs.push(input);
                        let previous = cached.next();
                        overlays.push(if event.outcome.applied() {
                            previous.ok_or(Error::Format("Missing accepted prefix"))?
                        } else {
                            EventOverlay::new(event.outcome)
                        });
                    }
                    let mut overlays = overlays.into_iter();
                    prepared = self.store.read(|snapshot| {
                        verify_head(snapshot.db(), self.state.epoch, &self.state.durable)?;
                        self.prepare(
                            snapshot,
                            inputs,
                            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                                overlays
                                    .next()
                                    .ok_or(Error::Format("Missing checked overlay"))
                            },
                            &mut options,
                            &mut prefix,
                            mode,
                        )
                    })?;
                }
            }
        }
    }

    fn validate_inputs(
        &self,
        events: &mut [QueuedEvent],
        options: &mut BatchOptions<'_>,
    ) -> Result<()> {
        if events.len() > self.state.limits.max_events
            || events.iter().fold(0_usize, |bytes, event| {
                bytes.saturating_add(event.byte_len()).saturating_add(
                    options
                        .signatures
                        .get(&event.ingress)
                        .map_or(0, |_| crate::log::LoggedSignature::CARRIED_BYTES),
                )
            }) > self.state.limits.max_bytes
        {
            return Err(Error::Format(
                "Submission exceeds the configured batch bounds",
            ));
        }
        events.sort_unstable_by_key(|event| event.ingress);
        if events.windows(2).any(|w| w[0].ingress == w[1].ingress) {
            return Err(Error::Format("Duplicate ingress identifier in batch"));
        }
        options
            .remote_basis
            .sort_unstable_by_key(|basis| basis.space_id);
        if options
            .remote_basis
            .windows(2)
            .any(|w| w[0].space_id == w[1].space_id)
        {
            return Err(Error::Format("Duplicate space in the remote basis"));
        }
        Ok(())
    }

    fn prepare(
        &self,
        snapshot: &Snapshot<'_>,
        events: Vec<QueuedEvent>,
        handler: &mut (impl BatchHandler + ?Sized),
        options: &mut BatchOptions<'_>,
        prefix: &mut Vec<EventOverlay>,
        mode: BatchMode<'_>,
    ) -> Result<PreparedBatch> {
        let mut pending = PreparedBatch {
            rows: BatchRows::default(),
            positions: self.state.durable.clone(),
            coarse_time_ms: options.coarse_time_ms,
            remote_basis: std::mem::take(&mut options.remote_basis),
            partition_principals: std::mem::take(&mut options.partition_principals),
            ..PreparedBatch::default()
        };
        pending.positions.batch += 1;
        crate::log::sql_position(pending.positions.batch)?;
        let count = events.len();
        for mut event in events {
            let mut view = OverlayView {
                classes: &pending.classes,
                current: &event,
                replay_text: match mode {
                    BatchMode::Live => None,
                    BatchMode::Replay(record, _) => Some(&record.plane_records),
                },
                text: &pending.text,
                part_text: &pending.part_text,
                owned: &pending.owned,
                predecessors: &pending.events,
                base: BatchView {
                    snapshot,
                    changes: &pending.rows.changes,
                },
                positions: &self.state.durable,
                transient_deletes: &pending.rows.transient_deletes,
                derive: options
                    .derive
                    .as_mut()
                    .map(|hook| &mut **hook as &mut dyn DeriveHook),
                derived: BTreeMap::new(),
            };
            let mut overlay = handler.run(&event, &mut view)?;
            // A row that its table cannot hold costs the event. Later the
            // sender's limits or the commit would fail, and with them the
            // space. A replay repeats a commit that succeeded.
            let unfit = match overlay.commit_decision.applied() {
                true => {
                    overlay::fit(&mut pending.rows.schemas, snapshot, &mut overlay.upserts)?.err()
                }
                false => None,
            };
            if overlay.commit_decision.applied()
                && unfit.is_none()
                && let Some(limits) = overlay.sender_limits
                && !snapshot.fits_sender(
                    limits,
                    crate::schema::admin::PrincipalId(event.principal),
                    &pending.rows.changes,
                    &pending.rows.sender_origins,
                    &mut overlay,
                )?
            {
                overlay
                    .commit_decision
                    .refuse(RefusalReason::class(ReasonClass::Budget));
            }
            let verdict = decide(&event, &view, &overlay, &mut options.check)?;
            if let Some(reason) = verdict {
                overlay.commit_decision.refuse(reason);
            }
            if overlay.commit_decision.applied()
                && let Some(unfit) = unfit
            {
                if !matches!(mode, BatchMode::Live) {
                    return Err(Error::Format(unfit.reason));
                }
                let mut logged = self.state.unfit.borrow_mut();
                if logged.insert((unfit.relation, unfit.field)) {
                    eprintln!("Refused event with a row that its table cannot hold: {unfit}");
                }
                let class = ReasonClass::Unsupported(Unsupported::Tables);
                overlay.commit_decision.refuse(RefusalReason::class(class));
            }
            // The last event is always discarded on overflow. A singleton
            // bulk event therefore never copies its rows for recovery.
            if pending.events.len() + 1 < count {
                prefix.push(if overlay.commit_decision.applied() {
                    overlay.clone()
                } else {
                    EventOverlay::new(overlay.commit_decision.clone())
                });
            }
            if overlay.commit_decision.applied() {
                pending.classes.extend(overlay.classes);
                pending.externals.extend(overlay.externals);
                pending.remove_owned.extend(overlay.remove_owned);
                pending.part_text.extend(overlay.part_text);
                pending.owned.extend(
                    overlay
                        .owned
                        .into_iter()
                        .map(|write| (event.principal, write)),
                );
                for (instance, partition) in overlay.parts {
                    pending
                        .rows
                        .touched
                        .entry(partition)
                        .or_insert((partition != 0).then_some(event.principal));
                    pending.rows.parts.insert((instance, partition));
                }
                for (key, partition) in overlay.personal_columns {
                    if partition == 0 {
                        return Err(Error::Format("Missing personal column partition"));
                    }
                    pending
                        .rows
                        .touched
                        .entry(partition)
                        .or_insert(Some(event.principal));
                    pending.rows.personal_columns.insert(key);
                }
                pending.rows.sender_origins.extend(overlay.sender_origins);
                pending.handler_row_writes += overlay.upserts.len() + overlay.deletes.len();
                pending.rows.merge(
                    snapshot,
                    &self.state.durable,
                    Some(event.principal),
                    RowWrites {
                        upserts: overlay.upserts,
                        deletes: overlay.deletes,
                    },
                )?;
                if overlay
                    .rule_firings
                    .iter()
                    .any(|firing| firing.source_ingress != event.ingress)
                {
                    return Err(Error::Format(
                        "Occurrence firing must name its accepted source event",
                    ));
                }
                pending.outbox.extend(overlay.outbox);
                pending.rule_firings.extend(overlay.rule_firings);
                if overlay.plane_records.iter().any(|op| {
                    matches!(
                        op,
                        PlaneRecord::Text { .. }
                            | PlaneRecord::Space { .. }
                            | PlaneRecord::ExternalInstance { .. }
                    )
                }) {
                    return Err(Error::Format("Reserved plane record in event overlay"));
                }
                for mut op in overlay.text {
                    op.attribute(event.principal);
                    pending.text.push(op);
                }
                pending.plane_records.extend(overlay.plane_records);
            }
            let retry_key = event.retry_key.take();
            pending
                .events
                .push((event.into_logged(overlay.commit_decision), retry_key));
        }

        if let Some(derive) = options.derive.as_deref_mut() {
            let mut derived = derive.finish(&BatchView {
                snapshot,
                changes: &pending.rows.changes,
            })?;
            let handler_rows: BTreeSet<_> = pending.rows.changes.keys().copied().collect();
            overlay::fit(
                &mut pending.rows.schemas,
                snapshot,
                &mut derived.rows.upserts,
            )?
            .map_err(|unfit| Error::Format(unfit.reason))?;
            pending
                .rows
                .merge(snapshot, &self.state.durable, None, derived.rows)?;
            pending.derived_row_writes = pending
                .rows
                .changes
                .keys()
                .filter(|key| !handler_rows.contains(key))
                .count();
            for firing in &derived.rule_firings {
                let source = pending
                    .events
                    .binary_search_by_key(&firing.source_ingress, |(event, _)| event.ingress)
                    .ok()
                    .map(|index| &pending.events[index].0);
                if !source.is_some_and(|event| event.outcome.applied()) {
                    return Err(Error::Format(
                        "Latest-state firing must name an accepted source event",
                    ));
                }
            }
            pending.rule_firings.extend(derived.rule_firings);
        }
        for &partition in pending.rows.touched.keys() {
            let position = next_version(&self.state.durable, partition)? as u64;
            if partition == 0 {
                pending.positions.space_position = position;
            } else {
                pending
                    .positions
                    .partition_positions
                    .insert(partition, position);
            }
        }
        pending
            .rule_firings
            .sort_unstable_by_key(|firing| (firing.source_ingress, firing.rule, firing.ingress));
        let last_event = pending.events.last().map(|(event, _)| event.ingress);
        if pending
            .rule_firings
            .first()
            .zip(last_event)
            .is_some_and(|(firing, last)| firing.ingress <= last)
            || pending
                .rule_firings
                .windows(2)
                .any(|pair| pair[0].ingress >= pair[1].ingress)
        {
            return Err(Error::Format(
                "Rule firings require increasing ingress after the batch",
            ));
        }
        Ok(pending)
    }
}

pub(crate) fn image_error(error: image::Error) -> Error {
    match error {
        image::Error::InvalidValue => crate::schema::key::InvalidKey.into(),
        image::Error::Format(message) => Error::Format(message),
    }
}

fn decide(
    event: &QueuedEvent,
    view: &OverlayView<'_>,
    overlay: &EventOverlay,
    checker: &mut Option<&mut dyn CommitChecker>,
) -> Result<Option<RefusalReason>> {
    if !overlay.commit_decision.applied() {
        return Ok(None);
    }
    for &(relation, id, expected) in &overlay.version_guards {
        if !view.matches_guard(relation, &id, expected)? {
            return Ok(Some(RefusalReason::class(ReasonClass::Guard)));
        }
    }
    if view.base.snapshot().holds_foreign_file(
        overlay
            .upserts
            .iter()
            .map(|(relation, row)| (*relation, row)),
        overlay.owned.iter().map(|write| &write.value.value),
    )? {
        return Ok(Some(RefusalReason::class(ReasonClass::Unsupported(
            Unsupported::File,
        ))));
    }
    Ok(checker
        .as_deref_mut()
        .and_then(|checker| checker.check(event, view, overlay).err()))
}
