//! A directory record is the publication point for a signed space. Each
//! space owns one database. Only the directory retains restore authority.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use commonfabric_core_abi::space::{CreateResult, Genesis};
use commonfabric_core_exec::space_instance::{self, PrincipalId, SpaceInstance};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_store::{
    binding::{Error as StoreError, SenderLimits, Store, is_unused},
    outbox,
};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex as SpaceMutex, OwnedMutexGuard};

use super::remote::{Arrivals, NoRemoteView, RemoteView};
use super::restore::{Restore, read_restore, record_bound, save};
use super::{
    Follow, SpaceId,
    catalog::{Active, Catalog},
    layout,
    routing::{HeldBy, Subscriber},
};
use crate::{
    HostResult,
    auth::{did, hex},
    connectors::{OutboxDispatcher, Registry as Effects},
    interconnect::{GateRefusal, InterconnectGate, SpaceLocation, WritePermit},
    plans::verified::{SpacePlans, VerifiedPlans},
    resolve::space_instance,
};
use commonfabric_core_ir::plan::LineageId;
use std::time::SystemTime;

/// Deployment setting for reviewed transfers.
#[derive(Clone, Copy, Default, Serialize)]
pub struct CompositionPolicy {
    pub release_by_gesture: bool,
}

fn ignore_sender_role<'de, D: serde::Deserializer<'de>>(input: D) -> Result<bool, D::Error> {
    bool::deserialize(input)?;
    eprintln!("The server ignores sender_role. Space owners can grant the sender role.");
    Ok(true)
}

fn ignore_invitation_by_secret<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<bool, D::Error> {
    bool::deserialize(input)?;
    eprintln!("The server ignores invitation_by_secret. Space owners can issue invitation links.");
    Ok(true)
}

/// Per-creator limits keyed by canonical principal DID. A named limit takes precedence over the default.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreationPolicy {
    /// In a comparison of event writers, send queue events to the directory
    /// and count the diversions. A test can check that it exercised both.
    #[cfg(feature = "measure")]
    #[serde(skip)]
    pub force_directory: Option<Arc<std::sync::atomic::AtomicUsize>>,
    #[cfg(test)]
    #[serde(skip)]
    pub(crate) before_invoke: Option<crate::exec_core::BeforeInvoke>,
    /// Runs before each try to take in an answer.
    #[cfg(test)]
    #[serde(skip)]
    pub(crate) before_answer: Option<Arc<dyn Fn([u8; 32]) + Send + Sync>>,
    /// Gives a turn no time, so that it sends one request, records one response
    /// and runs the event of at most one.
    #[cfg(test)]
    #[serde(skip)]
    pub(crate) single_response: bool,
    /// Gives a view no time in the turn, so that each one that is read once is
    /// evaluated outside it.
    #[cfg(test)]
    #[serde(skip)]
    pub(crate) reads_outside: bool,
    /// Replaces how long a commit waits to be shown together with others.
    #[cfg(test)]
    #[serde(skip)]
    pub(crate) publication_limit: Option<std::time::Duration>,
    #[serde(skip)]
    pub composition: CompositionPolicy,
    #[serde(skip)]
    pub supplied: Arc<super::system::Supplied>,
    /// Replaces the network of this machine in a test of downloads (EFFECT-76).
    #[serde(skip)]
    pub network: Option<Arc<dyn commonfabric_core_fetch::Network>>,
    #[serde(default)]
    pub max_file_bytes: usize,
    #[serde(default)]
    pub max_pending_file_bytes: u64,
    #[serde(default)]
    pub upload_lifetime_ms: u64,
    #[serde(default)]
    pub file_retention_ms: u64,
    /// How long the restore journal keeps a request after it has expired, 30
    /// days if absent (SERVER-48). An older backup no longer gets its answer.
    #[serde(default)]
    pub journal_retention_ms: Option<u64>,

    #[serde(default)]
    pub default: Option<usize>,
    #[serde(default)]
    pub creators: BTreeMap<String, usize>,
    #[serde(default, deserialize_with = "ignore_sender_role")]
    pub sender_role: bool,
    #[serde(default, deserialize_with = "ignore_invitation_by_secret")]
    pub invitation_by_secret: bool,
    #[serde(default)]
    pub invitation_lifetime_ms: i64,
    #[serde(default)]
    pub clock_lead_ms: Option<u64>,
    #[serde(default)]
    pub sender_rate: Option<u32>,
    #[serde(default)]
    pub sender_rows: Option<u64>,
    #[serde(default)]
    pub sender_rows_per_principal: Option<u64>,
    #[serde(default)]
    pub sender_bytes: Option<u64>,
    #[serde(default)]
    pub sender_bytes_per_principal: Option<u64>,
    #[serde(default)]
    pub preview_rate: Option<u32>,

    #[serde(default)]
    pub max_unspent_reviews: Option<usize>,
}

#[derive(Serialize, Deserialize)]
pub(super) enum Registration {
    Active {
        owner: SpaceId,
        genesis: [u8; 32],
        instance: SpaceId,
        generation: u64,
    },
    Deleted,
    #[serde(skip)]
    Unknown,
    #[serde(skip)]
    Fenced,
}

pub(super) struct Live {
    pub stages: BTreeMap<SpaceId, space_instance::following::Stage>,
    pub consumers: Vec<super::follow::Subscription>,
    pub engine: Option<super::engine::Engine>,
    pub core: SpaceInstance,
    // The large parts are in boxes, because each step of an evaluation moves this
    // value.
    pub application: Box<super::application::Worker>,
    /// What the reads of this space found in other spaces. All but `foreign` is
    /// for the current turn.
    pub notes: Box<super::application::ReadNotes>,

    pub reader: Box<std::cell::RefCell<commonfabric_core_store::binding::Reader>>,
    pub instance: SpaceId,
    pub generation: u64,
    pub journal_gap_gen: u64,
    pub position: u64,
    pub subscribers: BTreeMap<SpaceId, Subscriber>,
}

impl CreationPolicy {
    pub(super) fn sender_limits(&self) -> SenderLimits {
        let defaults = SenderLimits::default();
        SenderLimits {
            rows: self.sender_rows.unwrap_or(defaults.rows),
            rows_per_principal: self
                .sender_rows_per_principal
                .unwrap_or(defaults.rows_per_principal),
            bytes: self.sender_bytes.unwrap_or(defaults.bytes),
            bytes_per_principal: self
                .sender_bytes_per_principal
                .unwrap_or(defaults.bytes_per_principal),
        }
    }

    /// The time that a turn has for the responses of its requests before a
    /// waiting event of the space can run (EFFECT-83).
    pub(super) fn response_share(&self) -> std::time::Duration {
        #[cfg(test)]
        if self.single_response {
            return std::time::Duration::ZERO;
        }
        crate::connectors::RESPONSE_SHARE
    }

    /// The time that a view which is read once can hold the turn of its space
    /// before it goes on outside it.
    pub(super) fn view_share(&self) -> std::time::Duration {
        #[cfg(test)]
        if self.reads_outside {
            return std::time::Duration::ZERO;
        }
        crate::connectors::RESPONSE_SHARE
    }

    /// How long a commit waits at most until its pages show it together with the
    /// commits that follow it in the same turn (EFFECT-83).
    pub(super) fn publication_limit(&self) -> std::time::Duration {
        #[cfg(test)]
        if let Some(limit) = self.publication_limit {
            return limit;
        }
        crate::connectors::PUBLICATION_LIMIT
    }

    pub(super) fn configure(&self, core: &mut SpaceInstance) {
        core.set_ingress_journal(record_bound);
        core.set_invitation_settings(space_instance::InvitationSettings {
            invitation_by_secret: self.invitation_by_secret,
            max_lifetime_ms: self.invitation_lifetime_ms,
        });
    }
}

impl Live {
    fn image_bytes(&self) -> usize {
        self.engine.as_ref().map_or_else(
            || {
                let space = self.application.space.borrow();
                space
                    .as_ref()
                    .map_or(0, crate::exec_core::ExecSpaceCore::image_bytes)
            },
            super::engine::Engine::image_bytes,
        )
    }

    fn new(
        core: SpaceInstance,
        application: super::application::Worker,

        reader: commonfabric_core_store::binding::Reader,
        instance: SpaceId,
        generation: u64,
    ) -> Self {
        Self {
            core,
            application: Box::new(application),
            notes: Default::default(),

            reader: Box::new(std::cell::RefCell::new(reader)),
            instance,
            generation,
            journal_gap_gen: 0,
            stages: Default::default(),
            consumers: vec![],
            engine: None,
            position: 1,
            subscribers: BTreeMap::new(),
        }
    }

    /// The space as it is now, for a read that goes on when the turn has ended.
    /// The caller holds the turn. `readers` is how many connections the read can
    /// use besides the store's own.
    pub(super) fn reading_copy(
        &self,
        time: u64,
        readers: usize,
    ) -> HostResult<(Self, commonfabric_core_store::binding::Copied)> {
        let (store, copied) = self.core.store().reading_copy(time, readers)?;
        let mut engine = super::application::Worker::engine();
        // Load relations from the pinned snapshot into the copy's own arena.
        // Sharing the live root would charge a rebound reference to the writer.
        engine.open_directory(&store, self.core.space_id())?;
        let application = self.application.reading_copy(engine, &store, &copied)?;
        let reader = store.reader()?;
        let core = self.core.reading_copy(store);
        let mut copy = Self::new(core, application, reader, self.instance, self.generation);
        copy.journal_gap_gen = self.journal_gap_gen;
        copy.position = self.position;
        Ok((copy, copied))
    }

    fn park(self) -> HostResult<bool> {
        // A deployment can reopen a space with its connectors disabled.
        // Keep the recovery mark until an enabled dispatcher has settled it.
        let dirty = self.application.undelivered()
            || !self.application.issue_deadlines.is_empty()
            || outbox::has_pending(self.core.store())?;
        // Both the projection reader and the receipt reader must close before parking.
        drop(self.engine);
        drop(self.reader);
        drop(self.application);
        drop(self.notes);
        self.core.into_store()?.park()?;
        Ok(dirty)
    }
}

pub(super) struct ReadLane {
    pub receipts: crate::exec_core::Receipts,
    pub reader: commonfabric_core_store::binding::Reader,
    pub generation: u64,
    pub journal_gap_gen: u64,
    pub instance: SpaceId,
}

type Readers = Arc<Mutex<Option<ReadLane>>>;
/// Presses, each with the generation and position of the change it began.
type Presses = BTreeSet<((u64, u64), String)>;

pub(crate) struct SpaceSlot {
    readers: Readers,
    record: Registration,
    pub(super) live: Option<Box<Live>>,
    pub(super) last_activity: Instant,
    pub(super) delivering: Option<Arc<tokio::sync::Notify>>,
    /// Aborts the task that owns `delivering`.
    pub(super) delivery: Option<futures_util::future::AbortHandle>,
    pub(super) faults: super::fence::Faults,
}

impl SpaceSlot {
    fn new(record: Registration) -> Self {
        Self {
            record,
            readers: Default::default(),
            live: None,
            last_activity: Instant::now(),
            delivering: None,
            delivery: None,
            faults: Default::default(),
        }
    }

    pub(super) fn home(&self, id: SpaceId) -> bool {
        matches!(self.record,Registration::Active{owner,..} if owner==id)
    }

    pub(super) fn fenced(&self) -> bool {
        matches!(self.record, Registration::Fenced)
    }

    /// How long the clients of a fenced space should wait before they repeat
    /// a request, or `None` if the space is not fenced.
    pub(super) fn fenced_for_ms(&self) -> Option<u32> {
        self.fenced()
            .then(|| retry_ms(self.faults.reopen_at, self.faults.damaged_at))
    }

    /// Closes the space's files because of `error`. The space reopens from
    /// them only through [`Shared::reopen_fenced`] or a restart.
    pub(super) fn fence(&mut self, error: &(dyn std::error::Error + 'static)) {
        self.shut();
        self.faults.record(error, Instant::now());
    }

    /// Fences the space for a change that opens or removes it on success.
    fn shut(&mut self) {
        self.readers.lock().unwrap().take();
        self.record = Registration::Fenced;
        self.live = None;
        // The next delivery starts from the reopened space.
        if let Some(delivery) = self.delivery.take() {
            delivery.abort();
        }
        self.delivering = None;
    }

    // Application execution moves the writer into the sequencer. Keep this
    // space fenced until the writer and its publication both return.
    pub(super) fn update(
        &mut self,
        apply: impl FnOnce(Live) -> HostResult<Live>,
    ) -> HostResult<()> {
        #[cfg(any(test, debug_assertions))]
        let _turn = super::remote::Active::enter();
        let record = std::mem::replace(&mut self.record, Registration::Fenced);
        let live = self.live.take().expect("live directory entry");
        let directory = live.application.directory.downgrade();
        let id = live.core.space_id();
        // Any publication can end a subscription. Send the departed
        // editors' carets after that turn has released its subscriber locks.
        let updated = apply(*live).and_then(|live| {
            if !live.core.deleted() && live.owes_carets() {
                live.send_carets()
            } else {
                Ok(live)
            }
        });
        match updated {
            Ok(mut live) => {
                if let Some(engine) = &mut live.engine {
                    engine.queue_missing_requests(&mut live.application);
                }
                self.live = Some(Box::new(live));
            }
            Err(mut error) => {
                self.readers.lock().unwrap().take();
                if let Some(panic) = error.downcast_mut::<super::engine::EnginePanic>() {
                    self.record = record;
                    if let Err(error) = panic.recover(self, directory, id) {
                        self.fence(&*error);
                        return Err(error);
                    }
                } else {
                    self.fence(&*error);
                }
                return Err(error);
            }
        }
        self.record = record;
        Ok(())
    }

    fn retry(&self, id: SpaceId, digest: [u8; 32]) -> HostResult<CreateResult> {
        Ok(match self.record {
            Registration::Active {
                genesis,
                instance,
                generation,
                ..
            } if genesis == digest => CreateResult::Created {
                space_id: id,
                generation,
                space_instance: instance,
            },
            Registration::Fenced | Registration::Unknown => {
                return Err("Space needs recovery".into());
            }
            _ => CreateResult::Refused,
        })
    }

    pub(super) fn park_idle(
        &mut self,
        idle_after: Duration,
        catalog: &Catalog,
        homes: &crate::exec_core::roots::Homes,
        id: SpaceId,
    ) -> HostResult<bool> {
        if let Some(live) = &mut self.live
            && self.last_activity.elapsed() >= idle_after
            && self.delivering.is_none()
            && !live.application.pending
            && !live.application.awaited()
            && live.active_subscriptions() == 0
            // A read outside the turn goes on, and its answer comes back here.
            && !live.core.store().is_read()
        {
            if !live.consumers.is_empty() {
                catalog.replace_follows(id, &super::follow::index(live)?)?;
            }
            if matches!(self.record,Registration::Active{owner,..} if owner==id)
                && let Some(head) =
                    live.with_space_engine(|engine| Ok(engine.head_reader().load()))?
            {
                head.park_home(homes);
            }
            self.readers.lock().unwrap().take();
            if !self.live.take().unwrap().park()? {
                catalog.parked(id)?;
            }
            return Ok(true);
        }
        Ok(false)
    }
}

type Slot = Arc<SpaceMutex<SpaceSlot>>;

/// The shortest delay that a fenced space asks of its clients, which covers
/// an attempt that is due or running.
const MIN_FENCED_RETRY_MS: u32 = 50;

/// The delay between two attempts to read a Home that the gate does not admit,
/// for example while the Home moves to another server.
const GATE_RETRY_MS: u32 = 1000;

/// The delay for the clients of a fenced space ([`Faults::client_delay`]).
///
/// [`Faults::client_delay`]: super::fence::Faults::client_delay
pub(crate) fn retry_ms(reopen_at: Option<Instant>, damaged_at: Option<Instant>) -> u32 {
    let wait = super::fence::Faults::client_delay(reopen_at, damaged_at, Instant::now());
    (wait.as_millis() as u32).max(MIN_FENCED_RETRY_MS)
}

/// A space has at most one pending turn. More work after dequeue goes
/// behind all spaces that were waiting when that turn started.
#[derive(Default)]
struct Maintenance {
    queue: VecDeque<SpaceId>,
    checkpoints: VecDeque<(Instant, SpaceId)>,
    pending: BTreeSet<SpaceId>,
    /// The spaces with old history, and when each asked for a trim. A space whose
    /// trim could not finish asks at a later time, also if nobody uses it.
    trims: BTreeMap<SpaceId, Instant>,
}

/// How long a trim waits after one that could not go on.
pub(super) const TRIM_RETRY: Duration = Duration::from_secs(60);

impl Maintenance {
    const CHECKPOINT_RETRY: Duration = Duration::from_millis(100);

    fn insert(&mut self, id: SpaceId) -> bool {
        if !self.pending.insert(id) {
            return false;
        }
        self.queue.push_back(id);
        true
    }

    // Keep the pending reservation through the delay so dropping this turn
    // or a later writer cannot wake the same merge early. A writer ahead of
    // the sweeper may already have requeued the space.
    fn defer_checkpoint(&mut self, id: SpaceId, now: Instant) {
        if !self.pending.insert(id) {
            self.queue.retain(|queued| *queued != id);
        }
        self.checkpoints
            .push_back((now + Self::CHECKPOINT_RETRY, id));
    }

    fn pop_first(&mut self, now: Instant) -> Option<SpaceId> {
        while let Some(&(at, id)) = self.checkpoints.front()
            && at <= now
        {
            self.checkpoints.pop_front();
            self.queue.push_back(id);
        }
        let id = self.queue.pop_front()?;
        self.pending.remove(&id);
        Some(id)
    }
}

#[derive(Default)]
struct Registry {
    projection_changed: Arc<tokio::sync::Notify>,
    maintenance: Maintenance,
    #[cfg(test)]
    text_pending_and_deferred: Option<mpsc::Sender<(bool, bool)>>,
    /// Receives after each trim how long the next one waits.
    #[cfg(test)]
    trimmed: Option<mpsc::Sender<Option<Duration>>>,
    slots: BTreeMap<SpaceId, Resident>,
    /// The fenced spaces, for readers that cannot take this lock.
    closed: crate::exec_core::roots::ClosedSpaces,
    signal: Option<mpsc::SyncSender<()>>,
}

/// The memory images that quiet spaces can hold between them. One image takes
/// at most 96 MiB, so at least ten of the largest fit.
const QUIET_BYTES: usize = 1024 * 1024 * 1024;
/// Bounds the files that quiet spaces hold open, and the spaces that a restart
/// recovers after a crash.
const QUIET_SPACES: usize = 64;

impl Registry {
    /// The spaces to park now, and the longest wait until another can be due. A
    /// quiet space is one that nobody has used for `idle_ms`. The quiet spaces
    /// that were used last stay loaded for `keep_ms` within their bounds.
    fn overdue(&self, parking: &Parking, now: Instant) -> (Vec<SpaceId>, Option<Duration>) {
        let idle = Duration::from_millis(parking.idle_ms);
        let keep = idle.max(Duration::from_millis(parking.keep_ms));
        let mut wait: Option<Duration> = None;
        let mut due = vec![];
        let mut quiet = vec![];
        for (&id, space) in &self.slots {
            if !space.open || space.subscribed && !space.unchecked {
                continue;
            }
            let unused = now.saturating_duration_since(space.activity);
            if space.callers != 0 || space.subscribed {
                // Look again after the idle time. A turn signals before its
                // caller leaves, and the caller does not signal.
                let left = idle.saturating_sub(unused);
                wait = Some(wait.map_or(left, |w| w.min(left)));
                continue;
            }
            if unused >= keep {
                due.push(id);
                continue;
            }
            let limit = if unused < idle { idle } else { keep };
            wait = Some(wait.map_or(limit - unused, |w| w.min(limit - unused)));
            if unused >= idle {
                quiet.push((unused, id, space.image_bytes));
            }
        }
        quiet.sort_unstable();
        let mut bytes = 0;
        for (n, (_, id, image)) in quiet.into_iter().enumerate() {
            bytes += image;
            if n >= QUIET_SPACES || bytes > QUIET_BYTES {
                due.push(id);
            }
        }
        (due, wait)
    }

    /// Records that a connection can have closed. The last turn of each space with
    /// a page can then be wrong about whether one is left.
    fn connection_closed(&mut self) {
        for space in self.slots.values_mut() {
            space.unchecked = space.open && space.subscribed;
        }
    }

    /// Takes the unchecked spaces that nobody has used for `idle_ms`. A check takes
    /// the space's turn, so it does not compete with the requests of a space in use.
    fn take_unchecked(&mut self, parking: &Parking, now: Instant) -> Vec<SpaceId> {
        let idle = Duration::from_millis(parking.idle_ms);
        let ready = self.slots.iter_mut().filter(|(_, space)| {
            space.unchecked
                && space.callers == 0
                && now.saturating_duration_since(space.activity) >= idle
        });
        ready
            .map(|(&id, space)| {
                space.unchecked = false;
                id
            })
            .collect()
    }

    /// The space whose history is trimmed next, and when. A trim waits until nobody
    /// has used the space for a second, because a press waits for a trim that is
    /// running. A space that is always in use gets one trim each second.
    fn next_trim(&mut self, now: Instant) -> Option<(Instant, SpaceId)> {
        const QUIET: Duration = Duration::from_secs(1);
        const PAUSE: Duration = Duration::from_millis(100);
        let Self {
            slots, maintenance, ..
        } = self;
        let trims = &mut maintenance.trims;
        trims.retain(|id, _| slots.get(id).is_some_and(|r| r.open && !r.fenced));
        let at = |(id, &asked): (&SpaceId, &Instant)| {
            let quiet = now.saturating_duration_since(slots[id].activity) >= QUIET;
            (asked + if quiet { PAUSE } else { QUIET }, *id)
        };
        trims.iter().map(at).min()
    }

    fn projection_fenced(&self, id: SpaceId, inputs: &BTreeSet<SpaceId>) -> bool {
        std::iter::once(&id)
            .chain(inputs)
            .any(|space| self.slots.get(space).is_some_and(|slot| slot.fenced))
    }

    fn set_fenced(&mut self, id: SpaceId, fenced: bool) {
        if let Some(resident) = self.slots.get_mut(&id)
            && (resident.fenced || fenced)
        {
            resident.fenced = fenced;
            let times = (resident.reopen_at, resident.damaged_at);
            self.closed.set(id, fenced.then_some(times));
        }
    }
}

struct Resident {
    readers: Readers,
    slot: Slot,
    callers: usize,
    open: bool,
    subscribed: bool,
    watches_requests: bool,
    activity: Instant,
    /// The page that the last turn found can have closed since.
    unchecked: bool,
    /// The size of the memory image after the last turn.
    image_bytes: usize,
    fenced: bool,
    /// When to try reopening the space, if it is fenced and can be reopened.
    reopen_at: Option<Instant>,
    /// When the space's files were found damaged, if they were.
    damaged_at: Option<Instant>,
}

/// Every queued caller owns a lease, including while waiting for the writer.
/// The last lease drops after its guard, even on cancellation. The sweeper
/// parks a space only if nobody else holds a lease on it, so work of several
/// turns holds one between them.
pub(super) struct Lease {
    maintenance: bool,
    id: SpaceId,
    slot: Slot,
    registry: Arc<Mutex<Registry>>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut registry = self.registry.lock().expect("directory registry");
        let resident = registry.slots.get_mut(&self.id).unwrap();
        resident.callers -= 1;
        if resident.callers == 0 && !resident.open && !resident.fenced {
            registry.slots.remove(&self.id);
        } else if self.maintenance
            && registry.maintenance.insert(self.id)
            && let Some(signal) = &registry.signal
        {
            let _ = signal.try_send(());
        }
    }
}

/// The right to write one space. Its permit drops after its slot, so a gate
/// that counts the permit out finds the writer already released.
pub(crate) struct Turn {
    pub(super) id: SpaceId,
    pub(super) slot: OwnedMutexGuard<SpaceSlot>,
    lease: Lease,
    sweeping: bool,
    /// The gate's admission of what this turn writes, or `None` in a
    /// directory that answers to no gate.
    pub(super) permit: Option<WritePermit>,
}

impl Turn {
    /// Finalizes this turn's gate permit, if one is still held.
    pub(super) fn finish_permit(&mut self) -> Result<(), GateRefusal> {
        match self.permit.take() {
            Some(permit) => permit.finish(),
            None => Ok(()),
        }
    }
}

/// Why a space's writer has no turn to give.
#[derive(Debug)]
pub(super) enum Unavailable {
    /// Another turn holds the writer.
    Busy,
    Refused(GateRefusal),
}

impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("Space busy"),
            Self::Refused(refusal) => refusal.fmt(f),
        }
    }
}

impl std::error::Error for Unavailable {}

impl Drop for Turn {
    fn drop(&mut self) {
        if self.slot.fenced() {
            // A panic can unwind a change without returning its error.
            if self.slot.faults.reopen_at.is_none() && self.slot.faults.damaged_at.is_none() {
                self.slot.fence(&*Box::<dyn std::error::Error>::from(
                    "A change to the space did not finish",
                ));
            }
            self.slot.faults.log(&self.id);
        }
        if let Some(live) = &self.slot.live {
            if let Ok(mut readers) = self.slot.readers.try_lock()
                && readers.is_none()
                && let Ok(reader) = live.core.store().reader()
            {
                *readers = Some(ReadLane {
                    receipts: live.application.receipts.for_reader(),
                    reader,
                    generation: live.generation,
                    journal_gap_gen: live.journal_gap_gen,
                    instance: live.instance,
                });
            }
        } else {
            self.slot.readers.lock().unwrap().take();
        }
        let subscribed = self.slot.live.as_ref().is_some_and(|live| {
            live.subscribers
                .values()
                .any(|s| s.peer.strong_count() != 0)
                || live.engine.as_ref().is_some_and(|e| e.active() > 0)
        });
        // The lease drops after the writer unlocks. Wake maintenance then.
        self.lease.maintenance = self.slot.live.as_ref().is_some_and(|live| {
            (!self.sweeping && live.application.needs_maintenance())
                || (!self.slot.fenced() && live.core.store().text_maintenance_pending())
        });
        let trim = !self.sweeping
            && !self.slot.fenced()
            && self
                .slot
                .live
                .as_ref()
                .is_some_and(|live| live.application.has_old_history());
        let mut registry = self.lease.registry.lock().expect("directory registry");
        let resident = registry.slots.get_mut(&self.id).unwrap();
        // A page can stay open for hours without a request. The space is quiet
        // from the time that its last page closes.
        if resident.subscribed && !subscribed {
            self.slot.last_activity = Instant::now();
        }
        let changed = resident.open != self.slot.live.is_some()
            || resident.activity != self.slot.last_activity
            || resident.subscribed != subscribed;
        resident.subscribed = subscribed;
        resident.watches_requests &= subscribed;
        resident.activity = self.slot.last_activity;
        resident.image_bytes = self.slot.live.as_ref().map_or(0, |live| live.image_bytes());
        resident.open = self.slot.live.is_some();
        let fenced = self.slot.fenced();
        let newly_fenced = !resident.fenced && fenced;
        resident.reopen_at = self.slot.faults.reopen_at.filter(|_| fenced);
        resident.damaged_at = self.slot.faults.damaged_at.filter(|_| fenced);
        registry.set_fenced(self.id, fenced);
        if newly_fenced {
            registry.projection_changed.notify_waiters();
        }
        #[cfg(test)]
        if self.sweeping
            && let Some(sender) = &registry.text_pending_and_deferred
        {
            let deferred = registry
                .maintenance
                .checkpoints
                .iter()
                .any(|&(_, id)| id == self.id);
            let _ = sender.send((self.lease.maintenance, deferred));
        }
        let asked = trim && {
            let trims = &mut registry.maintenance.trims;
            let new = !trims.contains_key(&self.id);
            trims.entry(self.id).or_insert_with(Instant::now);
            new
        };
        if (changed || newly_fenced || asked)
            && let Some(signal) = &registry.signal
        {
            let _ = signal.try_send(());
        }
    }
}

impl Lease {
    fn turn(self, slot: OwnedMutexGuard<SpaceSlot>) -> Turn {
        Turn {
            id: self.id,
            slot,
            lease: self,
            sweeping: false,
            permit: None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parking {
    idle_ms: u64,
    /// How long a quiet space can stay loaded. A value below `idle_ms`, as in
    /// a file without this setting, parks every space after `idle_ms`.
    #[serde(default)]
    keep_ms: u64,
    sweep_ms: std::num::NonZeroU64,
}

fn checkpoint_busy(error: &(dyn std::error::Error + 'static)) -> bool {
    matches!(
        error.downcast_ref::<StoreError>(),
        Some(StoreError::CheckpointBusy)
    )
}

struct Sweeper {
    signal: mpsc::SyncSender<()>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Sweeper {
    fn start(shared: Arc<Shared>) -> HostResult<Self> {
        let settings: Parking = match fs::read(shared.root.join("parking.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Parking {
                idle_ms: 30_000,
                keep_ms: 3_600_000,
                sweep_ms: 1000.try_into()?,
            },
            Err(e) => return Err(e.into()),
        };
        let interval = Duration::from_millis(settings.sweep_ms.get());
        let (signal, receiver) = mpsc::sync_channel(1);
        shared.registry.lock().unwrap().signal = Some(signal.clone());
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        shared.adopt_runtime();
        let thread = thread::Builder::new()
            .name("directory-parking".into())
            // Opening a space evaluates the calls that were due when it closed.
            .stack_size(crate::launch::EVALUATION_STACK_BYTES)
            .spawn(move || {
                let mut swept = Instant::now();
                #[cfg(all(target_os = "linux", target_env = "gnu"))]
                let mut trimmed = swept;
                let mut deferred = BTreeSet::new();
                // Opening a space can start tasks, which belong to the host's
                // runtime.
                let enter = || shared.runtime.get().map(|host| host.enter());
                {
                    let _host = enter();
                    if let Err(error) = shared.collect_files() {
                        crate::auth::log_error("File collection failed", error);
                    }
                }
                while !shared.stop.is_cancelled() {
                    let host = enter();
                    if host.is_some() {
                        shared.reopen_due(Instant::now());
                    }
                    let next = shared
                        .registry
                        .lock()
                        .unwrap()
                        .maintenance
                        .pop_first(Instant::now());
                    if let Some(id) = next
                        && let Some(mut turn) = runtime.block_on(shared.maintenance_turn(id))
                        && let Some(live) = turn.slot.live.as_mut()
                    {
                        turn.sweeping = true;
                        #[cfg(feature = "measure")]
                        super::measurement::record(
                            super::measurement::Observation::JournalMaintenance(true),
                        );
                        if live.application.plans.has_unreplaced()
                            && let Some(directory) = shared.weak.upgrade()
                        {
                            super::follow::recompile::start(&directory, live);
                        }
                        let passive = match live.application.maintain(&mut live.core) {
                            Ok(passive) => {
                                if live.application.needs_maintenance() {
                                    deferred.insert(id);
                                }
                                passive
                            }
                            Err(error) => {
                                if checkpoint_busy(&*error) {
                                    let mut registry = shared.registry.lock().unwrap();
                                    registry.maintenance.defer_checkpoint(id, Instant::now());
                                } else {
                                    turn.slot.fence(&*error);
                                }
                                None
                            }
                        };
                        // The checkpoint opens and writes the space's files
                        // outside its turn, but not outside the gate's count:
                        // the space does not drain, and so is not evicted,
                        // until the checkpoint is done.
                        let permit = turn.permit.take();
                        drop(turn);
                        if let Some(job) = passive
                            && let Err(error) = job.run()
                        {
                            crate::auth::log_error("Passive restore checkpoint failed", error);
                        }
                        drop(permit);
                        #[cfg(feature = "measure")]
                        super::measurement::record(
                            super::measurement::Observation::JournalMaintenance(false),
                        );
                    }
                    shared.trim_next(&runtime);
                    if swept.elapsed() >= interval {
                        {
                            let mut registry = shared.registry.lock().unwrap();
                            for id in std::mem::take(&mut deferred) {
                                registry.maintenance.insert(id);
                            }
                        }
                        if let Err(error) = shared.collect_files() {
                            crate::auth::log_error("File collection failed", error);
                        }
                        #[cfg(test)]
                        shared.collected.notify_one();
                        let unchecked = shared
                            .registry
                            .lock()
                            .unwrap()
                            .take_unchecked(&settings, Instant::now());
                        for id in unchecked {
                            // The end of a turn records whether a page is left.
                            if shared.available(id).is_err()
                                && let Some(space) =
                                    shared.registry.lock().unwrap().slots.get_mut(&id)
                            {
                                space.unchecked = true;
                            }
                        }
                        let (due, _) = shared
                            .registry
                            .lock()
                            .unwrap()
                            .overdue(&settings, Instant::now());
                        let idle = Duration::from_millis(settings.idle_ms);
                        if let Err(error) = shared.park(due, idle) {
                            crate::auth::log_error("Directory parking failed", error);
                        }
                        // A subscriber can pin a space long after a large import.
                        // Return unused pages outside the registry and space locks.
                        #[cfg(all(target_os = "linux", target_env = "gnu"))]
                        if trimmed.elapsed() >= Duration::from_secs(1) {
                            commonfabric_core_store::allocator::trim();
                            trimmed = Instant::now();
                        }
                        if let Err(error) = shared.cold.lock().unwrap().idle(&shared)
                            && !super::catchup::projection_busy(&*error)
                        {
                            crate::auth::log_error("Idle projection failed", error);
                        }
                        swept = Instant::now();
                    }
                    let retry = interval.saturating_sub(swept.elapsed());
                    // Check timers between turns even when writes keep the queue full.
                    let mut delay = None;
                    match shared.catalog.earliest() {
                        Ok(Some(at)) => match at.duration_since(SystemTime::now()) {
                            Ok(wait) => delay = Some(wait),
                            Err(_) => match shared.wake_due(SystemTime::now()) {
                                Ok(n) if n > 0 => continue,
                                result => {
                                    if let Err(error) = result {
                                        crate::auth::log_error("Directory timer failed", error);
                                    }
                                    delay = Some(retry);
                                }
                            },
                        },
                        Ok(None) => (),
                        Err(error) => {
                            crate::auth::log_error("Directory schedule failed", error);
                            delay = Some(retry);
                        }
                    }
                    {
                        let mut registry = shared.registry.lock().unwrap();
                        if !registry.maintenance.queue.is_empty() {
                            continue;
                        }
                        let now = Instant::now();
                        if let Some((at, _)) = registry.next_trim(now) {
                            let wait = at.saturating_duration_since(now);
                            delay = Some(delay.map_or(wait, |d| d.min(wait)));
                        }
                        if let Some(&(at, _)) = registry.maintenance.checkpoints.front() {
                            let wait = at.saturating_duration_since(Instant::now());
                            delay = Some(delay.map_or(wait, |d| d.min(wait)));
                        }
                    }
                    // A socket's last strong reference wakes the sweeper.
                    // Until then a subscribed space cannot become idle.
                    let (due, wait) = shared
                        .registry
                        .lock()
                        .unwrap()
                        .overdue(&settings, Instant::now());
                    let wait = if due.is_empty() { wait } else { Some(retry) };
                    if let Some(wait) = wait.map(|wait| wait.max(retry)) {
                        delay = Some(delay.map_or(wait, |d| d.min(wait)));
                    }
                    if !deferred.is_empty() {
                        delay = Some(delay.map_or(retry, |d| d.min(retry)));
                    }
                    if host.is_some()
                        && let Some(at) = shared.next_reopening()
                    {
                        // A space whose writer or gate was busy is overdue.
                        let wait = at
                            .saturating_duration_since(Instant::now())
                            .max(Maintenance::CHECKPOINT_RETRY);
                        delay = Some(delay.map_or(wait, |d| d.min(wait)));
                    }
                    if let Some(at) = shared.file_deadlines.lock().unwrap().values().min() {
                        let files =
                            Duration::from_millis(at.saturating_sub(crate::lifecycle::now()))
                                .max(retry);
                        delay = Some(delay.map_or(files, |d| d.min(files)));
                    }
                    let signaled = if let Some(delay) = delay {
                        receiver.recv_timeout(delay).is_ok()
                    } else if receiver.recv().is_err() {
                        break;
                    } else {
                        true
                    };
                    if signaled {
                        shared.registry.lock().unwrap().connection_closed();
                    }
                }
            })?;
        Ok(Self {
            signal,
            thread: Some(thread),
        })
    }
}

impl Drop for Sweeper {
    fn drop(&mut self) {
        let _ = self.signal.try_send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Holds the deployment lock through reconciliation and the last writer.
/// An optional `parking.json` in the private directory sets `idle_ms`, positive
/// `sweep_ms` and optional `keep_ms`. Without the file, a space is quiet after 30
/// seconds, can stay loaded for an hour, and the sweep runs each second.
pub struct Directory {
    pub(crate) shared: Arc<Shared>,
    sweeper: Sweeper,
}

impl Directory {
    #[cfg(test)]
    pub(crate) fn delivery_permits(&self) -> usize {
        self.shared.deliveries.available_permits()
    }

    /// Ends the background work. Dropping the directory then releases its lock at
    /// once, so that another server can open it.
    pub async fn shutdown(&self) {
        self.shared.stop.cancel();
        self.shared.tasks.close();
        self.shared.tasks.wait().await;
        self.shared.worlds.shutdown();
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        self.shared.stop.cancel();
    }
}

/// Exclusive ownership of the directory through the last writer or restore.
pub(super) struct WriterLock(File);

impl WriterLock {
    /// Refuses a second writer without waiting.
    pub(super) fn acquire(file: File) -> Result<Self, fs::TryLockError> {
        file.try_lock()?;
        Ok(Self(file))
    }
}

impl Drop for WriterLock {
    fn drop(&mut self) {
        // A child forked during the write can hold a duplicate until exec.
        let _ = self.0.unlock();
    }
}

pub(crate) struct Shared {
    pub(super) columns: Arc<crate::exec_core::columns::Sessions>,
    /// What the last events left in their tabs.
    pub(super) answers: Arc<crate::exec_core::answers::Answers>,
    pub(super) plans: Arc<VerifiedPlans>,
    pub(super) weak: std::sync::Weak<Self>,
    /// Decides which spaces this host may write. Every turn answers to it.
    pub(super) gate: Option<Arc<dyn InterconnectGate>>,
    /// Answers for the spaces that other servers host.
    pub(crate) remote: Arc<dyn super::remote::RemoteView>,
    /// Signals each new answer to the events that wait for one.
    pub(super) arrivals: tokio::sync::watch::Sender<()>,
    /// Names each space that is created here, whose files come to this server, or
    /// that this server recovers.
    pub(super) arrived: tokio::sync::broadcast::Sender<SpaceId>,
    /// The scans that wait for word about a session, by space and ingress.
    pub(super) undecided_scans:
        Mutex<BTreeMap<(SpaceId, u64), tokio_util::sync::CancellationToken>>,
    /// The host's runtime. The directory can open before it starts.
    pub(super) runtime: std::sync::OnceLock<tokio::runtime::Handle>,
    /// The recovery of each space that a gated directory defers until the
    /// gate admits it.
    recovering: Mutex<BTreeMap<SpaceId, Recovery>>,
    pub(super) file_deadlines: Mutex<BTreeMap<SpaceId, u64>>,
    #[cfg(test)]
    pub(super) collected: tokio::sync::Notify,
    /// What tells whether a delegation was revoked, for work that goes on without
    /// its session. Without this, nobody can say.
    pub(super) delegations: Mutex<Option<crate::lifecycle::chain::Policy>>,
    /// The timers for events that a read caused, with the sessions that wait.
    pub(super) held_reads: Mutex<BTreeMap<super::routing::HeldRead, super::routing::ReadTimer>>,
    pub(super) homes: crate::exec_core::roots::Homes,
    pub(super) heads: Arc<crate::exec_core::HeadTable>,
    pub(super) cold: Mutex<super::catchup::Mounted>,
    #[cfg(test)]
    pub(super) awaiting_projection: tokio::sync::Notify,
    #[cfg(test)]
    pub(super) awaited_sources: tokio::sync::watch::Sender<BTreeSet<SpaceId>>,
    /// The runs of rules that wait for the gate or to try again.
    #[cfg(test)]
    pub(super) resting_runs: tokio::sync::watch::Sender<BTreeSet<(SpaceId, SpaceId)>>,
    /// Keeps the sweeper from reopening fenced spaces.
    #[cfg(test)]
    pub(super) hold_fences: std::sync::atomic::AtomicBool,
    #[cfg(test)]
    pub(super) issue_busy: tokio::sync::Notify,
    #[cfg(test)]
    pub(super) rounds: Mutex<Option<Arc<super::routing::TestRounds>>>,
    /// How many refreshes of each space for a source have started. The gate
    /// can still refuse one of them.
    #[cfg(test)]
    pub(super) refreshes: Mutex<BTreeMap<SpaceId, usize>>,
    #[cfg(test)]
    pub(super) completed_rules: Mutex<BTreeMap<(super::catalog::RuleCut, SpaceId), usize>>,
    pub(super) waves: Arc<Mutex<super::routing::Waves>>,
    pub(super) failed_effects: Mutex<BTreeSet<SpaceId>>,
    /// The refreshes that wait until the gate admits their reader, by the
    /// reader and the source.
    pub(super) awaiting_gate: Mutex<BTreeSet<(SpaceId, SpaceId)>>,
    /// Per-space cancellation tokens triggered when a space is unmounted or
    /// permanently closed/evicted from this host so deferred work stops waiting.
    departed: Mutex<BTreeMap<SpaceId, tokio_util::sync::CancellationToken>>,
    /// Spaces explicitly unmounted or permanently closed/evicted after the gate
    /// reported `GateClosed { current: None }`; cleared when the space mounts,
    /// opens, or is admitted locally again.
    departed_consumers: Mutex<BTreeSet<SpaceId>>,
    /// The homes whose files this process has read for revocations and kept
    /// since. Empty at a start, for the files can have changed before it.
    pub(super) revocations_read: super::revocations::Known,
    pub(super) published: Mutex<BTreeMap<SpaceId, (u64, u64)>>,
    /// The presses that began the changes of a space that its readers have not
    /// been told of yet, by the position of the change.
    pub(super) pressed: Mutex<BTreeMap<SpaceId, Presses>>,
    /// The chain of rules that runs in each space (VIEW-70).
    pub(super) chains: Mutex<BTreeMap<SpaceId, super::routing::Chain>>,
    /// The sessions that read each space from another one. Locked after
    /// `registry`, so code that holds it must not ask whether a space is fenced.
    pub(super) watchers: Mutex<super::routing::Watchers>,
    /// What follows the gate for each space in `watchers`. Locked after it.
    pub(super) followed: Mutex<BTreeMap<SpaceId, tokio_util::sync::DropGuard>>,
    /// The peer streams that read each space.
    pub(crate) commits: Arc<crate::peer_protocol::commits::Commits>,
    /// Orders a withdrawal ahead of a returning reader while the withdrawal
    /// waits for earlier uses of a delegation.
    pub(super) withdrawal: Mutex<()>,
    /// Changes with each withdrawal so that a check made without this lock
    /// can tell whether it still holds.
    pub(super) authority: std::sync::RwLock<u64>,
    pub(super) effects: Arc<Effects>,
    pub(super) stop: tokio_util::sync::CancellationToken,
    pub(super) tasks: tokio_util::task::TaskTracker,
    pub(super) worlds: super::engine::WorldPool,
    pub(super) deliveries: Arc<tokio::sync::Semaphore>,
    /// Limits the copies of spaces that slow reads use.
    pub(super) places: Arc<super::outside::Places>,
    /// Limits the threads that help requests to open spaces.
    pub(super) openers: tokio::sync::Semaphore,
    pub(super) worker_timers: Mutex<BTreeMap<SpaceId, tokio::task::AbortHandle>>,
    /// How many deliveries of a space have failed one after the other.
    pub(super) failed_deliveries: Mutex<BTreeMap<SpaceId, u32>>,
    /// How often the server panicked while it took in the answer to a request.
    /// A restart of the server forgets it.
    pub(super) interrupted_answers: Mutex<BTreeMap<[u8; 32], u32>>,
    /// The deliveries of calls between spaces that have not finished.
    pub(super) calling: Mutex<BTreeMap<super::calls::Route, super::calls::Progress>>,
    pub(super) view_timers: Mutex<super::clock::Timers>,
    /// Limits the spaces that wait for `deliveries` at the end of a period.
    pub(super) view_refreshes: Arc<tokio::sync::Semaphore>,
    /// Limits the rules that run outside the waves at one time. They have places
    /// of their own, so that `deliveries` stays free for the pages.
    pub(super) rule_runs: Arc<tokio::sync::Semaphore>,
    /// Host-level files: the catalog, the writer lock, parking and follow
    /// settings, file jobs. A space's own files (its record, data
    /// directory and restore journal) live here too unless it has a root
    /// of its own: see [`Shared::space_root`].
    pub(super) root: PathBuf,
    /// Spaces whose files the host keeps under a root of their own (each
    /// with its own `records`, `data` and `restore` trees), such as the
    /// mountpoint of the space's own dataset.
    space_roots: std::sync::RwLock<BTreeMap<SpaceId, PathBuf>>,
    pub(crate) policy: CreationPolicy,
    pub(super) preview_bytes: Arc<tokio::sync::Semaphore>,
    pub(super) previews: Mutex<space_instance::SenderQueueQuota>,
    pub(super) pending: Mutex<BTreeMap<SpaceId, super::routing::Pending>>,
    pub(super) ingress: Mutex<BTreeMap<SpaceId, super::routing::Ingress>>,
    registry: Arc<Mutex<Registry>>,
    pub(super) catalog: Arc<Catalog>,
    pub(crate) following: super::follow::Service,
    _lock: WriterLock,
}

pub(super) fn replace(path: &Path, bytes: &[u8]) -> HostResult<()> {
    #[cfg(test)]
    super::restore::AUXILIARY_IO.set(super::restore::AUXILIARY_IO.get() + 1);
    persist(path, bytes)?.sync_all()?;
    #[cfg(feature = "measure")]
    super::measurement::record(super::measurement::Observation::Checkpoint(0));
    Ok(())
}

/// What a gated directory still owes a space the catalog marks open.
#[derive(Clone, Copy)]
enum Recovery {
    /// The catalog's entry, which the first admitted turn reconciles.
    Due(Active),
    /// Reconciled, with effects that its waiting task delivers.
    Deliver,
}

// Return the parent handle at the rename boundary. Once the record has
// moved into place, a failed directory sync leaves publication uncertain.
fn persist(path: &Path, bytes: &[u8]) -> HostResult<File> {
    let parent = path.parent().ok_or("Missing directory parent")?;
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    let directory = File::open(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    #[cfg(feature = "measure")]
    super::measurement::record(super::measurement::Observation::Checkpoint(bytes.len()));
    file.persist(path).map_err(|e| e.error)?;
    Ok(directory)
}

#[cfg(unix)]
#[test]
fn directory_lock_ends_with_the_last_writer_despite_a_duplicate_descriptor() -> HostResult<()> {
    let root = tempfile::tempdir()?;
    let open = || Directory::open(root.path(), CreationPolicy::default());
    let directory = open()?;
    let writer = directory.shared.clone();
    let inherited = writer._lock.0.try_clone()?;
    drop(directory);

    let blocked =
        Directory::restore_backup(root.path(), [0; 32], &root.path().join("backup"), false)
            .unwrap_err();
    assert!(matches!(
        blocked.downcast_ref::<fs::TryLockError>(),
        Some(fs::TryLockError::WouldBlock)
    ));
    drop(writer);

    let reopened = open()?;
    drop(inherited);
    drop(reopened);
    Ok(())
}

impl Directory {
    /// Finishes interrupted deletions before admitting any session. A missing
    /// published database is a storage error and must never be initialized.
    pub fn open(path: &Path, policy: CreationPolicy) -> HostResult<Self> {
        Self::with_effects(path, policy, Default::default())
    }

    pub fn with_effects(
        path: &Path,
        policy: CreationPolicy,
        effects: Arc<Effects>,
    ) -> HostResult<Self> {
        Self::open_with(path, policy, effects, None, Arc::new(NoRemoteView))
    }

    /// Opens a directory that writes a space only while `gate` admits it.
    /// A space that was open at the last exit is recovered under the first
    /// turn the gate admits, and its files are untouched until then.
    pub(crate) fn gated(
        path: &Path,
        policy: CreationPolicy,
        gate: Option<Arc<dyn InterconnectGate>>,
    ) -> HostResult<Self> {
        Self::open_with(path, policy, Arc::default(), gate, Arc::new(NoRemoteView))
    }

    /// As `gated`, with services for the effects of every space.
    #[cfg(test)]
    pub(super) fn gated_with_effects(
        path: &Path,
        policy: CreationPolicy,
        gate: Arc<dyn InterconnectGate>,
        effects: Effects,
    ) -> HostResult<Self> {
        let effects = Arc::new(effects);
        Self::open_with(path, policy, effects, Some(gate), Arc::new(NoRemoteView))
    }

    /// Opens a directory that reads the spaces `gate` has no view of from
    /// `remote`.
    pub fn with_remote_view(
        path: &Path,
        policy: CreationPolicy,
        gate: Arc<dyn InterconnectGate>,
        remote: Arc<dyn RemoteView>,
    ) -> HostResult<Self> {
        Self::open_with(path, policy, Arc::default(), Some(gate), remote)
    }

    fn open_with(
        path: &Path,
        policy: CreationPolicy,
        effects: Arc<Effects>,
        gate: Option<Arc<dyn InterconnectGate>>,
        remote: Arc<dyn RemoteView>,
    ) -> HostResult<Self> {
        let workers = crate::launch::directory_workers()?;
        if policy
            .creators
            .keys()
            .any(|did| crate::auth::parse_did(did).is_none())
        {
            return Err("Invalid creator DID".into());
        }
        fs::create_dir_all(path)?;
        let root = path.canonicalize()?;
        let file = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("writer.lock"))?;
        let lock = WriterLock::acquire(file)?;
        let records = root.join("records").try_exists()?;
        let data = root.join("data").try_exists()?;
        if data
            && !records
            && let Some(message) = super::catalog::unregistered(&root)?
        {
            return Err(message.into());
        }
        for name in ["records", "data", "restore"] {
            let dir = root.join(name);
            fs::create_dir_all(&dir)?;
            if !dir.symlink_metadata()?.is_dir() {
                return Err("Invalid directory layout".into());
            }
        }
        let catalog = Catalog::open(&root, records || data)?;
        // The next start tries again. The other spaces do not wait for it.
        if let Err(error) = remove_moved(&root) {
            crate::auth::log_error("Cannot remove the files of a deleted space", error);
        }
        let worlds = super::engine::WorldPool::new(workers)?;
        let homes = crate::exec_core::roots::Homes::default();
        let registry = Registry {
            closed: homes.closed.clone(),
            ..Default::default()
        };
        let cold = Mutex::new(super::catchup::Mounted::new()?);
        let shared = Arc::new_cyclic(|weak| Shared {
            failed_effects: Default::default(),
            awaiting_gate: Default::default(),
            departed: Default::default(),
            departed_consumers: Default::default(),
            revocations_read: Default::default(),
            weak: weak.clone(),
            gate,
            remote,
            arrivals: Default::default(),
            arrived: tokio::sync::broadcast::channel(16).0,
            undecided_scans: Default::default(),
            runtime: Default::default(),
            recovering: Default::default(),
            file_deadlines: Default::default(),
            #[cfg(test)]
            collected: Default::default(),
            // No delegation is revoked in a test that does not say otherwise.
            delegations: Mutex::new(cfg!(test).then(crate::lifecycle::chain::Policy::local)),
            held_reads: Default::default(),
            heads: homes.heads.clone(),
            homes,
            cold,
            #[cfg(test)]
            awaiting_projection: Default::default(),
            #[cfg(test)]
            awaited_sources: Default::default(),
            #[cfg(test)]
            resting_runs: Default::default(),
            #[cfg(test)]
            hold_fences: Default::default(),
            #[cfg(test)]
            issue_busy: Default::default(),
            #[cfg(test)]
            rounds: Default::default(),
            #[cfg(test)]
            refreshes: Default::default(),
            #[cfg(test)]
            completed_rules: Default::default(),
            waves: Default::default(),
            published: Default::default(),
            pressed: Default::default(),
            chains: Default::default(),
            watchers: Default::default(),
            followed: Default::default(),
            commits: Default::default(),
            columns: Default::default(),
            answers: Default::default(),
            plans: Default::default(),
            withdrawal: Default::default(),
            authority: Default::default(),
            effects,
            stop: Default::default(),
            tasks: tokio_util::task::TaskTracker::new(),
            worlds,
            deliveries: Arc::new(tokio::sync::Semaphore::new(workers)),
            places: super::outside::Places::new(workers),
            openers: tokio::sync::Semaphore::new(workers),
            worker_timers: Default::default(),
            failed_deliveries: Default::default(),
            interrupted_answers: Default::default(),
            calling: Default::default(),
            view_timers: Default::default(),
            view_refreshes: Arc::new(tokio::sync::Semaphore::new(workers.div_ceil(2))),
            rule_runs: Arc::new(tokio::sync::Semaphore::new(workers.div_ceil(2))),
            preview_bytes: Arc::new(tokio::sync::Semaphore::new(16 * 1024 * 1024)),
            previews: Mutex::new(super::routing::preview_quota(&policy)),
            root,
            space_roots: Default::default(),
            policy,
            registry: Arc::new(Mutex::new(registry)),
            pending: Default::default(),
            ingress: Default::default(),
            catalog: Arc::new(catalog),
            following: Default::default(),
            _lock: lock,
        });
        shared.remote.attach(Arrivals::new(shared.weak.clone()));
        let mut deadlines = Vec::new();
        let mut resume = Vec::new();
        let deferred = if shared.gate.is_some() {
            shared.catalog.recovery()?
        } else {
            for active in shared.catalog.recovery()? {
                let id = active.id;
                let mut pending = Vec::new();
                match reconcile(&shared, active, &mut pending) {
                    Ok(wake) => {
                        deadlines.extend(pending);
                        if wake {
                            resume.push(id);
                        }
                    }
                    Err(error) => {
                        // Retain the recovery mark and the original files for repair.
                        let mut turn = shared
                            .available(id)
                            .map_err(|_| "Space busy during recovery")?;
                        turn.slot.fence(&*error);
                    }
                }
            }
            Vec::new()
        };
        shared.recover_rules()?;
        for (id, ingress, deadline) in deadlines {
            shared.schedule_issue(id, HeldBy::Commit(ingress), deadline, Default::default());
        }
        for id in resume {
            shared.deliver_once_admitted(id);
        }
        for active in deferred {
            shared.defer_recovery(active);
        }
        let sweeper = Sweeper::start(shared.clone())?;
        Ok(Self { shared, sweeper })
    }

    /// Makes `policy` read this directory's revocations first. One that a
    /// space brings later ends each of the `sessions` that uses its
    /// delegation.
    pub(crate) fn install_revocations(
        &self,
        policy: &mut crate::lifecycle::chain::Policy,
        sessions: &crate::lifecycle::Sessions,
    ) -> HostResult<()> {
        policy.revocations = self.shared.catalog.provider(
            policy.revocations.clone(),
            Arc::downgrade(&self.shared),
            sessions,
        )?;
        *self.shared.delegations.lock().unwrap() = Some(policy.clone());
        Ok(())
    }

    /// Parks unsubscribed spaces that have been idle for at least `idle_after`.
    pub fn park_idle(&self, idle_after: Duration) -> HostResult<usize> {
        self.shared.sweep(idle_after)
    }

    /// Sweeps uploaded bytes under each available space's writer turn.
    pub fn collect_files(&self) -> HostResult<()> {
        self.shared.collect_files()
    }

    /// Counts live, queued and fenced slots, including temporary metadata.
    pub fn resident_slots(&self) -> usize {
        self.shared
            .registry
            .lock()
            .expect("directory registry")
            .slots
            .len()
    }

    /// Arms or cancels a durable one-shot wake for a published space.
    pub fn reschedule(&self, id: SpaceId, next: Option<SystemTime>) -> HostResult<()> {
        let turn = self.shared.published(id)?;
        self.shared.catalog.schedule(id, next)?;
        drop(turn);
        let _ = self.sweeper.signal.try_send(());
        Ok(())
    }

    /// Wakes eligible writers at the supplied clock position.
    pub fn wake_due(&self, now: SystemTime) -> HostResult<usize> {
        self.shared.wake_due(now)
    }

    /// Atomically replaces one space's FOLLOW-54 index entries.
    pub fn replace_follows(&self, id: SpaceId, follows: &[Follow]) -> HostResult<()> {
        let _turn = self.shared.published(id)?;
        self.shared.catalog.replace_follows(id, follows)
    }

    /// Reads a space's indexed follows without opening its database.
    pub fn follows(&self, id: SpaceId) -> HostResult<Vec<Follow>> {
        self.shared.catalog.follows(id)
    }

    /// Returns just the spaces following this source lineage.
    pub fn followers(&self, source: SpaceId, lineage: LineageId) -> HostResult<Vec<SpaceId>> {
        self.shared.catalog.followers(source, lineage)
    }

    /// Returns the number of published writers that have not parked.
    pub fn open_spaces(&self) -> usize {
        self.shared
            .registry
            .lock()
            .expect("directory registry")
            .slots
            .values()
            .filter(|r| r.open)
            .count()
    }

    /// Verifies and publishes a signed genesis, including idempotent retries.
    pub fn create(&self, actor: PrincipalId, g: &Genesis) -> HostResult<CreateResult> {
        let Ok(turn) = self.shared.available(g.space_id) else {
            return Ok(CreateResult::Busy {
                retry_after_ms: 1000,
            });
        };
        self.shared.create(actor, g, turn, Vec::new())
    }
}

/// Finishes one space the catalog marks open: recovers and parks a
/// published space, or removes a deleted or unpublished one. Returns
/// whether the space has effects to deliver.
fn reconcile(
    shared: &Shared,
    active: super::catalog::Active,
    deadlines: &mut Vec<(SpaceId, u64, u64)>,
) -> HostResult<bool> {
    let id = active.id;
    let root = shared.space_root(id);
    let root = root.as_path();
    let policy = &shared.policy;
    let effects = &shared.effects;
    let catalog = &shared.catalog;
    let recovered = SpaceSlot::new(read_registration(root, id)?);
    match recovered.record {
        Registration::Active { owner, .. } if owner == active.owner => {
            if let Some(mut live) = recovered.open(root, policy, id, effects)? {
                super::restore::transfer_engine_intent(live.core.store(), id, catalog)?;
                // A lease can commit just before a crash leaves its space
                // missing from the person's list, or still there after removal.
                let people = live.core.store().read(|s| s.requesters())?;
                catalog.replace_requests(id, &people)?;
                // The server can have stopped after the last commit and before
                // the catalog had the rules in other spaces that it evaluates.
                // Who made the commit is not known any more.
                let head = live.core.store().read(|s| s.image_positions())?;
                let cut = (head.generation, head.space_position);
                let writer = super::routing::RuleWriter::ended(PrincipalId(owner));
                catalog.queue_rules(id, cut, &writer, &catalog.unqueued_rules(id, cut)?)?;
                // A scan can read other spaces, which only an open directory has.
                let scans = live.restore_scans()?;
                if !live.core.store().list_follows()?.is_empty() {
                    catalog.replace_follows(id, &super::follow::index(&live)?)?;
                    checkpoint(root, id, live.core.store())?;
                }
                if !live.core.store().revocations(PrincipalId(id))?.is_empty() {
                    checkpoint(root, id, live.core.store())?;
                }
                let journal = layout::locate(&root.join("restore"), id)?;
                catalog.recover_revocations(id, &read_restore(&journal)?.revocations)?;
                shared.revocations_read.insert(id);
                deadlines.extend(
                    live.application
                        .issue_deadlines
                        .iter()
                        .map(|(&ingress, &at)| (id, ingress, at)),
                );
                let pending = scans || live.application.undelivered();
                let dirty = live.park()?;
                if !pending && !dirty {
                    catalog.parked(id)?;
                }
                return Ok(pending);
            }
            publish(root, id, &Registration::Deleted)?.sync_all()?;
        }
        Registration::Deleted => (),
        Registration::Unknown if active.creating && unfinished(root, id)? => {
            abandon_creation(root, id)?;
            catalog.release(id)?;
            return Ok(false);
        }
        Registration::Unknown => {
            return Err(super::catalog::missing_registrations(root, &[id]).into());
        }
        _ => return Err("Inconsistent active registration".into()),
    }
    remove_deleted(root, id, |revoked| catalog.recover_revocations(id, revoked))?;
    catalog.release(id)?;
    Ok(false)
}

pub(super) fn read_registration(root: &Path, id: SpaceId) -> HostResult<Registration> {
    let path = layout::locate(&root.join("records"), id)?;
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => Ok(serde_json::from_slice(&fs::read(path)?)?),
        Ok(_) => Err("Invalid directory record".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Registration::Unknown),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn checkpoint(root: &Path, id: SpaceId, store: &Store) -> HostResult<()> {
    let path = layout::locate(&root.join("restore"), id)?;
    let mut state = if path.try_exists()? {
        read_restore(&path)?
    } else {
        Restore::default()
    };
    state.authority = store.authority_records()?;
    state.follows = Some(store.follow_history()?);
    for proof in store.revocations(PrincipalId(id))? {
        let bytes = proof.encode()?;
        if !state.revocations.contains(&bytes) {
            state.revocations.push(bytes);
        }
    }
    save(&path, &state)
}

fn publish(root: &Path, id: SpaceId, record: &Registration) -> HostResult<File> {
    let path = layout::locate(&root.join("records"), id)?;
    persist(&path, &serde_json::to_vec(record)?)
}

/// The database that a creation writes, and the files that SQLite and the store
/// keep beside it.
const CREATION_FILES: [&str; 5] = [
    "space.sqlite",
    "space.sqlite-journal",
    "space.sqlite-wal",
    "space.sqlite-shm",
    "space.sqlite-synced",
];

/// Whether an unregistered space has only the files that its creation writes
/// before it registers the space. The genesis key is kept once the creation
/// has finished, the journal's entries begin with the first event, and the
/// first batch moves the store's positions. A store that cannot be read is
/// taken for a space in use.
pub(super) fn unfinished(root: &Path, id: SpaceId) -> HostResult<bool> {
    let journal = layout::locate(&root.join("restore"), id)?;
    for later in ["pub", "entries"] {
        if journal.with_extension(later).try_exists()? {
            return Ok(false);
        }
    }
    let path = layout::locate(&root.join("data"), id)?;
    if !path.try_exists()? {
        return Ok(true);
    }
    let mut files = 0;
    for file in fs::read_dir(&path)? {
        let file = file?;
        let name = file.file_name();
        if !CREATION_FILES.iter().any(|known| name == *known) || !file.file_type()?.is_file() {
            return Ok(false);
        }
        files += 1;
    }
    let file = path.join("space.sqlite");
    if !file.try_exists()? {
        return Ok(files == 0);
    }
    Ok(is_unused(&file).unwrap_or(false))
}

/// Removes every file of a space whose creation did not finish. The creation
/// itself can tell that, and so can [`unfinished`]. A missing registration
/// alone can also be a loss.
pub(super) fn abandon_creation(root: &Path, id: SpaceId) -> HostResult<()> {
    eprintln!(
        "Removing the files of a creation that did not finish: space={}",
        crate::auth::redacted_space(&id)
    );
    // The database goes last. Until then, the next start can tell that these
    // files belong to an unfinished creation, and finishes the removal.
    let journal = layout::locate(&root.join("restore"), id)?;
    super::restore::remove_entries(&journal)?;
    if journal.try_exists()? {
        fs::remove_file(&journal)?;
        File::open(journal.parent().unwrap())?.sync_all()?;
    }
    let path = layout::locate(&root.join("data"), id)?;
    if path.try_exists()? {
        for file in creation_files(&path)? {
            if file.ends_with("space.sqlite") {
                File::open(&path)?.sync_all()?;
            }
            fs::remove_file(file)?;
        }
    }
    remove_data(root, id)
}

/// The files in the directory of an unfinished creation, in the order of their
/// removal. The log goes first, because without the `-synced` file nothing shows
/// that a damaged commit at its end was never acknowledged.
fn creation_files(path: &Path) -> HostResult<Vec<PathBuf>> {
    let mut files = vec![];
    for file in fs::read_dir(path)? {
        let file = file?;
        if file.file_type()?.is_file() {
            files.push(file.path());
        }
    }
    files.sort_by_key(|file| {
        if file.ends_with("space.sqlite-wal") {
            0
        } else if file.ends_with("space.sqlite") {
            2
        } else {
            1
        }
    });
    Ok(files)
}

/// Removes the files of a space whose record says that it is deleted, after
/// `keep` has taken the statements that outlive it. If they cannot be read, the
/// data goes nevertheless. The journal stays, and the error keeps the space
/// marked, so that the next start tries again.
pub(super) fn remove_deleted(
    root: &Path,
    id: SpaceId,
    keep: impl FnOnce(&[Vec<u8>]) -> HostResult<()>,
) -> HostResult<()> {
    let mut revocations = vec![];
    let cleared = super::restore::clear(root, id, &mut revocations);
    keep(&revocations)?;
    remove_data(root, id)?;
    cleared
}

/// Removes the directory of a space, which moves away first. Another space can
/// read the database at this moment, and SQLite then makes a file beside it.
pub(super) fn remove_data(root: &Path, id: SpaceId) -> HostResult<()> {
    let path = layout::locate(&root.join("data"), id)?;
    let moved = moved_data(root, id);
    let tree = root.join("data");
    // An earlier removal can have failed.
    if moved.try_exists()? {
        remove_tree(&moved)?;
        File::open(&tree)?.sync_all()?;
    }
    if path.try_exists()? {
        fs::rename(&path, &moved)?;
        File::open(path.parent().unwrap())?.sync_all()?;
        File::open(&tree)?.sync_all()?;
        remove_tree(&moved)?;
        File::open(&tree)?.sync_all()?;
    }
    Ok(())
}

/// Begins the name of a space's directory during its removal. The walk over the
/// spaces leaves such a name out.
const MOVED: &str = ".tmp-";

fn moved_data(root: &Path, id: SpaceId) -> PathBuf {
    root.join("data").join(format!("{MOVED}{}", hex(&id)))
}

/// Finishes the removals that a stop interrupted.
fn remove_moved(root: &Path) -> HostResult<()> {
    let tree = root.join("data");
    for entry in fs::read_dir(&tree)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(MOVED) {
            remove_tree(&entry.path())?;
            File::open(&tree)?.sync_all()?;
        }
    }
    Ok(())
}

/// Removes a directory that has moved away, with its files. An open that found
/// the directory before the move can make its file after the removal has listed
/// the others, and the directory is then not empty. Another pass removes such a
/// file. No later open finds the directory, so few files can come.
fn remove_tree(path: &Path) -> io::Result<()> {
    remove_in_passes(|| fs::remove_dir_all(path))
}

/// Calls `remove` again while it finds the directory not empty at its end. The
/// last pass returns that error.
fn remove_in_passes(mut remove: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    for _ in 1..REMOVAL_PASSES {
        match remove() {
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => {}
            result => return result,
        }
    }
    remove()
}

/// How often the removal of a directory runs at most.
const REMOVAL_PASSES: usize = 8;

/// Rewinds the rows in `id`'s files under `root`, the server's root or one
/// of the space's own, to their state as of `target_ms`
/// ([`rewind_to_timestamp_ms`](commonfabric_core_store::history::rewind_to_timestamp_ms)).
/// Only for files no server holds: the store's lock refuses a space that is
/// open. As opening the space does, it brings the database's ingress bound
/// and the restore journal's into step, before the rewind reserves above
/// both and again after, which records the new bound (SERVER-48). Parking
/// the store then checkpoints its WAL and closes every handle.
pub(crate) fn rewind_files(
    root: &Path,
    id: SpaceId,
    target_ms: i64,
    now_ms: i64,
) -> HostResult<commonfabric_core_store::history::RewindReport> {
    if !matches!(read_registration(root, id)?, Registration::Active { .. }) {
        return Err("No active space under this root".into());
    }
    let path = layout::locate(&root.join("data"), id)?;
    let file = path.join("space.sqlite");
    if !path.symlink_metadata()?.is_dir() || !file.symlink_metadata()?.is_file() {
        return Err("Missing published space".into());
    }
    let mut store = Store::open(&file)?;
    let journal = layout::locate(&root.join("restore"), id)?;
    let reconcile = |store: &mut Store| -> HostResult<()> {
        commonfabric_core_store::events::IngressReservations::open(
            store,
            std::num::NonZeroU64::MIN,
            read_restore(&journal)?.ingress,
            |bound| record_bound(&file, bound),
        )?;
        Ok(())
    };
    reconcile(&mut store)?;
    let report =
        commonfabric_core_store::history::rewind_to_timestamp_ms(&mut store, target_ms, now_ms)?;
    reconcile(&mut store)?;
    store.park()?;
    Ok(report)
}

impl SpaceSlot {
    fn open(
        &self,
        root: &Path,
        policy: &CreationPolicy,
        id: SpaceId,
        effects: &Arc<Effects>,
    ) -> HostResult<Option<Live>> {
        let (instance, generation) = match self.record {
            Registration::Active {
                instance,
                generation,
                ..
            } => (instance, generation),
            Registration::Deleted => return Ok(None),
            Registration::Fenced | Registration::Unknown => {
                return Err("Space needs recovery".into());
            }
        };
        let path = layout::locate(&root.join("data"), id)?;
        let file = path.join("space.sqlite");
        if !path.symlink_metadata()?.is_dir() || !file.symlink_metadata()?.is_file() {
            return Err("Missing published space".into());
        }
        let mut store = Store::open(&file)?;
        let mut reader = store.reader()?;
        if space_instance(&store)?.as_bytes() != &instance
            || reader.read(|s| Ok(s.image_positions()?.generation))? != generation
        {
            return Err("Space identity or generation mismatch".into());
        }

        let journal = layout::locate(&root.join("restore"), id)?;
        let restore = read_restore(&journal)?;
        let requests = restore.attempted() || outbox::dispatches(&store)?;
        let Restore {
            authority: records,
            journal_gap_gen,
            ingress,
            follows,
            ..
        } = restore;
        commonfabric_core_store::events::IngressReservations::open(
            &mut store,
            1.try_into().unwrap(),
            ingress,
            |bound| record_bound(&file, bound),
        )?;
        if let Some(history) = follows
            && store.follow_history()? != history
        {
            let current = store.follow_history()?;
            if !super::follow::prefix(&history, &current)? {
                store.restore_follows(&history)?;
            }
        }
        let current = store.authority_records()?;
        if current.len() < records.len() {
            store.restore_authority(&records)?;
        } else if !current.starts_with(&records) || records.is_empty() {
            return Err("Conflicting restore journal".into());
        } else if current.len() > records.len() {
            checkpoint(root, id, &store)?;
        }
        store.install_origins()?;
        let mut application = super::application::Worker::new(&mut store, policy)?;
        application.effects = effects.clone();
        effects
            .rates()
            .restore(id, &store, crate::lifecycle::now())?;
        // A space that has never sent a request opens without this work.
        if requests {
            let dispatcher = OutboxDispatcher::open(store, effects.specs().clone())?;
            application.pending = !dispatcher.outbox().ready()?.is_empty()
                || !reader
                    .read(commonfabric_core_store::events::pending_internal)?
                    .is_empty();
            application.sweep_journal(&dispatcher, policy);
            // The next opening tries again.
            if let Err(error) = super::restore::forget_unused_causes(dispatcher.outbox()) {
                crate::auth::log_error("Cannot delete records of answered requests", error);
            }
            store = dispatcher.into_store();
        }
        application.restore_calls(&mut reader)?;
        let mut core = SpaceInstance::open(store, policy.sender_role)?;
        policy.configure(&mut core);
        if core.space_id() != id {
            return Err("Space identifier mismatch".into());
        }

        if core.deleted() {
            return Ok(None);
        }
        application.schedule_trim(&core)?;
        let mut live = Live::new(core, application, reader, instance, generation);
        live.journal_gap_gen = journal_gap_gen;
        live.position = live
            .reader
            .borrow_mut()
            .read(|s| Ok(s.image_positions()?.space_position + 1))?;
        Ok(Some(live))
    }

    /// Every path to a space's files passes here first, under its turn. Only
    /// [`Shared::reopen_fenced`] reads those of a fenced space.
    fn discover(&mut self, directory: &Shared, id: SpaceId) -> HostResult<()> {
        if self.fenced() {
            return Ok(());
        }
        let found = directory.recover_deferred(id).and_then(|()| {
            if matches!(self.record, Registration::Unknown) {
                self.record = read_registration(&directory.space_root(id), id)?;
            }
            Ok(())
        });
        self.fence_failed(found)
    }

    /// The root instance of the space, if it is parked.
    pub(super) fn parked(
        &mut self,
        directory: &Shared,
        id: SpaceId,
    ) -> HostResult<Option<SpaceId>> {
        self.discover(directory, id)?;
        Ok(match self.record {
            Registration::Active { instance, .. } if self.live.is_none() => Some(instance),
            _ => None,
        })
    }

    /// Whether the space has its database open, to write or to read.
    fn holds_files(&self) -> bool {
        self.live.is_some() || self.readers.lock().unwrap().is_some()
    }

    pub(super) fn reopen(&self, directory: &Shared, id: SpaceId) -> HostResult<Option<Live>> {
        self.open(
            &directory.space_root(id),
            &directory.policy,
            id,
            &directory.effects,
        )
    }

    pub(super) fn wake(&mut self, directory: &Shared, id: SpaceId) -> HostResult<()> {
        self.wake_for(directory, id, None)
    }

    /// Fences the space if `result` is a failure of the space itself. Files
    /// that something else holds for a moment, and a gate that does not admit
    /// the space, are no fault of it.
    pub(super) fn fence_failed<T>(&mut self, result: HostResult<T>) -> HostResult<T> {
        result.inspect_err(|error| {
            if !error.is::<GateRefusal>() && !super::routing::retryable_wake(&**error) {
                self.fence(&**error);
            }
        })
    }

    /// Opens the space if it is closed, which also runs the rules that wait
    /// there. A view of another space can need it, and that view's reader can
    /// leave.
    pub(super) fn wake_for(
        &mut self,
        directory: &Shared,
        id: SpaceId,
        inputs: Option<&BTreeSet<SpaceId>>,
    ) -> HostResult<()> {
        commonfabric_core_store::binding::work_to_end(|| self.wake_fully(directory, id, inputs))
    }

    fn wake_fully(
        &mut self,
        directory: &Shared,
        id: SpaceId,
        inputs: Option<&BTreeSet<SpaceId>>,
    ) -> HostResult<()> {
        self.discover(directory, id)?;
        if self.live.is_none() {
            match self.record {
                Registration::Active { owner, .. } => directory.catalog.mark_open(id, owner)?,
                Registration::Deleted | Registration::Unknown => return Ok(()),
                Registration::Fenced => return Err("Space needs recovery".into()),
            }
            #[cfg(feature = "measure")]
            crate::directory::measurement::record(
                crate::directory::measurement::Observation::Wake(id),
            );
            if let Some(inputs) = inputs {
                directory.refresh_open(id, self, Some(inputs))?;
            } else {
                directory.catch_up(id)?;
            }
            let opened = self.open_live(directory, id);
            self.fence_failed(opened)?;
        }
        Ok(())
    }

    /// Opens the space's files, or deletes them if the space was deleted.
    fn open_live(&mut self, directory: &Shared, id: SpaceId) -> HostResult<()> {
        let Some(mut live) = self.reopen(directory, id)? else {
            return directory.delete(id, self);
        };
        directory.failed_effects.lock().unwrap().remove(&id);
        if let Some(cut) =
            super::restore::transfer_engine_intent(live.core.store(), id, &directory.catalog)?
        {
            directory
                .weak
                .upgrade()
                .ok_or("Directory stopped")?
                .resume_cut(cut, None)?;
        }
        live.application.plans = SpacePlans::new(directory.plans.clone());
        live.application.plans.unfixed = super::follow::recompile::unfixed(&live);
        directory.prepare_live(id, &mut live, self.home(id))?;
        // The rules can read other spaces, so the space needs the directory
        // first.
        if live.restore_scans()? {
            live = live.drain_issues(None, &directory.policy)?.0;
            live = live.advance_image(&directory.policy)?;
            let shared = directory.weak.upgrade().ok_or("Directory stopped")?;
            shared.finish_sources(&mut live)?;
        }
        directory.following.watch(&mut live)?;
        // The deliveries wait for the turn that opened the space.
        if let Some(shared) = directory.weak.upgrade() {
            shared.deliver_calls(id, &live.application.calls.routes);
            shared.resume_calls(Some(id));
        }
        self.live = Some(Box::new(live));
        self.last_activity = Instant::now();
        Ok(())
    }
}

impl Shared {
    /// Whether this host answers for the revocations of `id`'s home. The first
    /// answer after a start, an eviction, an unmount or a revocation that
    /// failed puts the revocations in the home's files on record.
    ///
    /// The space can be fenced. Every revocation of the home is on record
    /// then too, because a fenced space commits none.
    pub(super) fn hosts_home(&self, id: SpaceId) -> bool {
        let Ok(_permit) = self.admit_local(id) else {
            return false;
        };
        loop {
            let state = self.revocations_read.state(id);
            let root = self.space_root(id);
            if !matches!(read_registration(&root, id), Ok(Registration::Active {owner,..}) if owner == id)
            {
                return false;
            }
            if state.known {
                return true;
            }
            let indexed = super::restore::recorded_revocations(&root, id)
                .and_then(|proofs| self.catalog.index_revocations(id, &proofs));
            if let Err(error) = indexed {
                crate::auth::log_error("Cannot read the revocations of a home", error);
                return false;
            }
            // An unmount or an uncertain commit can invalidate the read.
            // Check again before using the absence of a revocation.
            if self.space_root(id) == root && self.revocations_read.insert_since(id, state) {
                return true;
            }
        }
    }

    /// A fenced slot stays resident even without a writer or reader.
    pub(crate) fn fenced(&self, id: SpaceId) -> bool {
        self.projection_fenced(id, &BTreeSet::new())
    }

    /// [`SpaceSlot::fenced_for_ms`] as of the space's last turn.
    pub(crate) fn fenced_for_ms(&self, id: SpaceId) -> Option<u32> {
        let registry = self.registry.lock().unwrap();
        let resident = registry.slots.get(&id).filter(|r| r.fenced)?;
        Some(retry_ms(resident.reopen_at, resident.damaged_at))
    }

    /// How many fenced spaces wait for another attempt to open them, and how
    /// many stay fenced until the server restarts.
    pub(crate) fn fenced_counts(&self) -> (usize, usize) {
        let registry = self.registry.lock().unwrap();
        let fenced = || registry.slots.values().filter(|r| r.fenced);
        let waiting = fenced().filter(|r| r.reopen_at.is_some()).count();
        (waiting, fenced().count() - waiting)
    }

    /// When the server tries to open the fenced space `id` again.
    #[cfg(test)]
    pub(super) fn reopens_at(&self, id: SpaceId) -> Option<Instant> {
        self.registry.lock().unwrap().slots.get(&id)?.reopen_at
    }

    pub(super) fn projection_fenced(&self, id: SpaceId, inputs: &BTreeSet<SpaceId>) -> bool {
        self.registry
            .lock()
            .map_or(true, |registry| registry.projection_fenced(id, inputs))
    }

    /// Uses one fence snapshot for cause settlement and effect delivery.
    /// A consumer can sort before an ancestor fenced after its turn.
    pub(super) fn settlement_blocked(
        &self,
        mut blocked: BTreeSet<SpaceId>,
        ancestors: impl IntoIterator<Item = (SpaceId, Arc<BTreeSet<SpaceId>>)>,
    ) -> BTreeSet<SpaceId> {
        let registry = self.registry.lock();
        for (id, upstream) in ancestors {
            if registry
                .as_ref()
                .map_or(true, |r| r.projection_fenced(id, &upstream))
            {
                blocked.insert(id);
            }
        }
        blocked
    }

    pub(super) fn projection_changed(&self) -> Arc<tokio::sync::Notify> {
        self.registry.lock().unwrap().projection_changed.clone()
    }

    pub(super) fn parking_signal(&self) -> Option<mpsc::SyncSender<()>> {
        self.registry.lock().unwrap().signal.clone()
    }

    /// Register before reading the catalog so a concurrent insertion cannot
    /// fall between the baseline and the first change.
    pub(super) fn watch_requests(&self, id: SpaceId) {
        if let Some(slot) = self.registry.lock().unwrap().slots.get_mut(&id) {
            slot.watches_requests = true;
        }
    }

    pub(super) fn refresh_requests(&self, source: SpaceId) {
        let watching: Vec<_> = self
            .registry
            .lock()
            .unwrap()
            .slots
            .iter()
            .filter_map(|(&id, slot)| (id != source && slot.watches_requests).then_some(id))
            .collect();
        for id in watching {
            let Some(shared) = self.weak.upgrade() else {
                return;
            };
            self.tasks.spawn(async move {
                if let Some(mut turn) = shared.turn_once_admitted(id).await
                    && let Some(live) = turn.slot.live.as_mut()
                    && let Err(error) = live.publish_requests()
                {
                    turn.slot.fence(&*error);
                }
            });
        }
    }

    pub(super) fn readers(&self, id: SpaceId) -> Option<Readers> {
        let registry = self.registry.lock().unwrap();
        let slot = registry.slots.get(&id)?;
        (slot.open && !slot.fenced).then(|| slot.readers.clone())
    }

    pub(super) fn lease(&self, id: SpaceId) -> Lease {
        let mut registry = self.registry.lock().expect("directory registry");
        let slot = registry.slots.entry(id).or_insert_with(|| {
            let slot = SpaceSlot::new(Registration::Unknown);
            Resident {
                readers: slot.readers.clone(),
                slot: Arc::new(SpaceMutex::new(slot)),
                callers: 0,
                open: false,
                subscribed: false,
                watches_requests: false,
                unchecked: false,
                activity: Instant::now(),
                image_bytes: 0,
                fenced: false,
                reopen_at: None,
                damaged_at: None,
            }
        });
        slot.callers += 1;
        Lease {
            maintenance: false,
            id,
            slot: slot.slot.clone(),
            registry: self.registry.clone(),
        }
    }

    /// Whether this directory answers to `gate`.
    pub(crate) fn answers_to(&self, gate: &Arc<dyn InterconnectGate>) -> bool {
        self.gate.as_ref().is_some_and(|g| Arc::ptr_eq(g, gate))
    }

    pub(crate) fn gate(&self) -> Option<Arc<dyn InterconnectGate>> {
        self.gate.clone()
    }

    /// Admits a write to `id` that no routed stream carries. A directory
    /// without a gate admits everything and has no permit to give.
    pub(crate) fn admit_local(&self, id: SpaceId) -> Result<Option<WritePermit>, GateRefusal> {
        let permit = self
            .gate
            .as_ref()
            .map(|gate| gate.admit_local(&did(&id)))
            .transpose()?;
        if permit.is_some() {
            self.clear_departed(id);
        }
        Ok(permit)
    }

    /// Resolves at the gate's next change for `id` after this call, or never
    /// without a gate.
    pub(crate) fn gate_changed(&self, id: SpaceId) -> BoxFuture<'static, ()> {
        let changes = self.gate.as_ref().map(|gate| gate.changes(&did(&id)));
        Box::pin(async move {
            if let Some(mut changes) = changes
                && changes.changed().await.is_ok()
            {
                return;
            }
            std::future::pending().await
        })
    }

    /// Waits for the writer, then asks the gate to admit its turn.
    pub(crate) async fn turn(&self, id: SpaceId) -> Result<Turn, GateRefusal> {
        let mut turn = self.turn_holding(id, None).await;
        turn.permit = self.admit_local(id)?;
        Ok(turn)
    }

    /// Keeps the caller's runtime for the sweeper, if it has none yet. The
    /// sweeper's own runtime must not call this, because it runs no tasks.
    fn adopt_runtime(&self) {
        if self.runtime.get().is_none()
            && let Ok(host) = tokio::runtime::Handle::try_current()
            && self.runtime.set(host).is_ok()
        {
            if let Some(shared) = self.weak.upgrade() {
                shared.resume_calls(None);
            }
            if let Some(signal) = &self.registry.lock().unwrap().signal {
                // Spaces that wait to reopen now can.
                let _ = signal.try_send(());
            }
        }
    }

    /// Waits for the writer on behalf of work the gate has already admitted,
    /// whose permit the turn then holds.
    // A source cannot publish the next writer's rows until the spaces of its
    // wave have read the current cut. Projection reads still need the source
    // turn while that wave is in flight.
    pub(super) async fn turn_holding(&self, id: SpaceId, permit: Option<WritePermit>) -> Turn {
        self.adopt_runtime();
        let mut turn = loop {
            let turn = self.projection_turn(id).await;
            let wave = self.waves.lock().unwrap().reserved.get(&id).cloned();
            let Some(wave) = wave else {
                break turn;
            };
            drop(turn);
            wave.cancelled().await;
        };
        turn.permit = permit;
        turn
    }

    pub(super) async fn projection_turn(&self, id: SpaceId) -> Turn {
        let lease = self.lease(id);
        let guard = lease.slot.clone().lock_owned().await;
        lease.turn(guard)
    }

    /// The turn of `id`, if nobody has it or waits for it.
    pub(super) fn free_turn(&self, id: SpaceId) -> Option<Turn> {
        let lease = self.lease(id);
        let guard = lease.slot.clone().try_lock_owned().ok()?;
        Some(lease.turn(guard))
    }

    /// The turns of `spaces` for one read. Returns `None` if the gate refuses a
    /// space, if one is fenced, or if the spaces are never free together.
    pub(crate) async fn ordered_turns(
        &self,
        spaces: &BTreeSet<SpaceId>,
    ) -> Option<BTreeMap<SpaceId, Turn>> {
        const ATTEMPTS: usize = 8;
        // The longest wait for one more space while this read holds others.
        const LIMIT: Duration = Duration::from_millis(20);
        self.adopt_runtime();
        let mut awaited: Option<Turn> = None;
        for _ in 0..ATTEMPTS {
            let mut turns: BTreeMap<_, _> = awaited.take().map(|t| (t.id, t)).into_iter().collect();
            let mut busy = None;
            for &space in spaces {
                let last = turns.last_key_value().map(|(&id, _)| id);
                let turn = match last {
                    _ if turns.contains_key(&space) => continue,
                    None => self.projection_turn(space).await,
                    // Reads wait for each other in ascending order alone, so
                    // that no two of them wait in a circle.
                    Some(last) if last < space => {
                        let turn = self.projection_turn(space);
                        let Ok(turn) = tokio::time::timeout(LIMIT, turn).await else {
                            busy = Some(space);
                            break;
                        };
                        turn
                    }
                    Some(_) => match self.available(space) {
                        Ok(turn) => turn,
                        Err(Unavailable::Busy) => {
                            busy = Some(space);
                            break;
                        }
                        Err(Unavailable::Refused(_)) => return None,
                    },
                };
                turns.insert(space, turn);
            }
            if let Some(space) = busy {
                // Keep the turn that this waits for, because the next one in a
                // steady queue would take as long again.
                drop(turns);
                awaited = Some(self.projection_turn(space).await);
                continue;
            }
            for (&space, turn) in &mut turns {
                turn.permit = self.admit_local(space).ok()?;
                if self.fenced(space) {
                    return None;
                }
            }
            return Some(turns);
        }
        None
    }

    // Queue behind earlier writers so a continuous stream cannot starve
    // ingress replenishment. Shutdown must also release a waiting sweeper.
    // Maintenance writes the space, so a space the gate refuses keeps its
    // maintenance until a turn the gate admits asks for it again.
    pub(super) async fn maintenance_turn(&self, id: SpaceId) -> Option<Turn> {
        let mut turn = self
            .stop
            .run_until_cancelled(self.projection_turn(id))
            .await?;
        match self.admit_local(id) {
            Ok(permit) => {
                turn.permit = permit;
                Some(turn)
            }
            Err(_) => {
                turn.sweeping = true;
                None
            }
        }
    }

    /// Reports after each trim how long the next one waits, if old history is left.
    #[cfg(test)]
    pub(super) fn observe_trims(&self) -> mpsc::Receiver<Option<Duration>> {
        let (sender, trims) = mpsc::channel();
        self.registry.lock().unwrap().trimmed = Some(sender);
        trims
    }

    /// When this space asked for a trim, or will ask for the next one.
    #[cfg(test)]
    pub(super) fn trim_asked(&self, id: SpaceId) -> Option<Instant> {
        let registry = self.registry.lock().unwrap();
        registry.maintenance.trims.get(&id).copied()
    }

    /// Trims the history of the space that is next, if its time has come.
    fn trim_next(&self, runtime: &tokio::runtime::Runtime) {
        let id = {
            let mut registry = self.registry.lock().unwrap();
            let now = Instant::now();
            let next = registry.next_trim(now).filter(|(at, _)| *at <= now);
            let Some((_, id)) = next else {
                return;
            };
            registry.maintenance.trims.remove(&id);
            id
        };
        // The gate can refuse the turn for a while.
        let mut again = Some(TRIM_RETRY);
        if let Some(mut turn) = runtime.block_on(self.maintenance_turn(id)) {
            turn.sweeping = true;
            again = None;
            if let Some(live) = turn.slot.live.as_mut() {
                match live.application.trim_history(&mut live.core) {
                    Ok(wait) => again = wait,
                    Err(error) if checkpoint_busy(&*error) => again = Some(TRIM_RETRY),
                    Err(error) => turn.slot.fence(&*error),
                }
            }
        }
        let mut registry = self.registry.lock().unwrap();
        if let Some(wait) = again {
            let trims = &mut registry.maintenance.trims;
            trims.insert(id, Instant::now() + wait);
        }
        #[cfg(test)]
        if let Some(sender) = &registry.trimmed {
            let _ = sender.send(again);
        }
    }

    #[cfg(test)]
    pub(super) fn blocking_turn(&self, id: SpaceId) -> Turn {
        let lease = self.lease(id);
        let guard = lease.slot.clone().blocking_lock_owned();
        lease.turn(guard)
    }

    /// The turn for work nobody is waiting on, which keeps until the gate
    /// admits the space. `None` if the directory stops or the space departs first.
    ///
    /// Always attempts `turn` (which calls `admit_local`) before consulting
    /// `space_location` or departure markers so a laggy placement feed never
    /// abandons a locally admitted space, and never abandons while the gate
    /// still knows the space (`GateClosed { current: Some(_) }`, e.g. sealed
    /// during an aborted move).
    pub(super) async fn turn_once_admitted(&self, id: SpaceId) -> Option<Turn> {
        let departed = self.departed_token(id);
        loop {
            if self.stop.is_cancelled() {
                return None;
            }
            let changed = self.gate_changed(id);
            match self.turn(id).await {
                Ok(turn) => return Some(turn),
                Err(GateRefusal::GateClosed { current: None })
                    if departed.is_cancelled() || self.has_departed(id) =>
                {
                    return None;
                }
                Err(_) => (),
            }
            tokio::select! {
                _ = self.stop.cancelled() => return None,
                _ = departed.cancelled() => return None,
                _ = changed => (),
            }
        }
    }

    pub(super) fn available(&self, id: SpaceId) -> Result<Turn, Unavailable> {
        let mut turn = self.free_turn(id).ok_or(Unavailable::Busy)?;
        turn.permit = self.admit_local(id).map_err(Unavailable::Refused)?;
        Ok(turn)
    }

    /// Opens the spaces that are free, several at a time, and returns the turns
    /// of those that are open and still free. It leaves out every cold
    /// projection. Opening a projection takes the turns of the projections in
    /// its chain, so a caller that kept one could not open the next.
    pub(super) fn wake_together(&self, ids: &[SpaceId]) -> Vec<Turn> {
        // No space is kept while the others open, which can take seconds. An
        // event for one of them runs meanwhile.
        self.take_open(self.wake_each(ids, |_| ()))
    }

    /// Returns the turns of those of `ids` that are free, open and not bound as
    /// a cold projection. The spaces can have changed since they opened.
    pub(super) fn take_open(&self, ids: Vec<SpaceId>) -> Vec<Turn> {
        ids.into_iter()
            .filter_map(|id| {
                // Binding a projection takes its turn, so the answer holds for
                // as long as the caller has the turn.
                let turn = self.available(id).ok()?;
                (turn.slot.live.is_some() && !self.projects(id)).then_some(turn)
            })
            .collect()
    }

    /// Opens the spaces that are free, several at a time, and returns those that
    /// it opened. It gives each back before it calls `opened` for it. The calling
    /// thread opens spaces too, so it needs no helper to finish.
    pub(super) fn wake_each(
        &self,
        ids: &[SpaceId],
        opened: impl Fn(SpaceId) + Sync,
    ) -> Vec<SpaceId> {
        let next = std::sync::atomic::AtomicUsize::new(0);
        let done = Mutex::new(Vec::with_capacity(ids.len()));
        // Opening a space can start tasks, which belong to the host's runtime.
        let host = tokio::runtime::Handle::try_current().ok();
        let open = || {
            while let Some(&id) = ids.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                // Binding a projection takes its turn, so the answer holds for
                // as long as this has the turn.
                if let Ok(mut turn) = self.available(id)
                    && !self.projects(id)
                    && turn.slot.wake(self, id).is_ok()
                    && turn.slot.live.is_some()
                {
                    drop(turn);
                    opened(id);
                    done.lock().unwrap().push(id);
                }
            }
        };
        let helpers: Vec<_> = std::iter::from_fn(|| self.openers.try_acquire().ok())
            .take(ids.len().saturating_sub(1))
            .collect();
        thread::scope(|scope| {
            for _ in &helpers {
                let started = thread::Builder::new()
                    .name("space-opening".into())
                    .stack_size(crate::launch::EVALUATION_STACK_BYTES)
                    .spawn_scoped(scope, || {
                        let _host = host.as_ref().map(|host| host.enter());
                        open();
                    });
                if started.is_err() {
                    break;
                }
            }
            open();
        });
        done.into_inner().unwrap()
    }

    fn published(&self, id: SpaceId) -> HostResult<Turn> {
        let mut turn = self.available(id)?;
        turn.slot.discover(self, id)?;
        if !matches!(turn.slot.record, Registration::Active { .. }) {
            return Err("Missing active registration".into());
        }
        Ok(turn)
    }

    fn wake_due(&self, now: SystemTime) -> HostResult<usize> {
        let mut count = 0;
        let mut failure = None;
        for id in self.catalog.due(now)? {
            let Ok(mut turn) = self.available(id) else {
                continue;
            };
            // The timer stays due until the space reopens.
            if turn.slot.fenced() || !self.catalog.is_due(id, now)? {
                continue;
            }
            if let Err(error) = turn.slot.wake(self, id) {
                // A fenced space logs its own failure.
                if !turn.slot.fenced() {
                    failure.get_or_insert(error);
                }
                continue;
            }
            if turn.slot.live.is_some() {
                turn.slot.last_activity = Instant::now();
                count += 1;
            }
            self.catalog.schedule(id, None)?;
        }
        failure.map_or(Ok(count), Err)
    }

    pub(super) fn sweep(&self, idle: Duration) -> HostResult<usize> {
        let ids: Vec<_> = self
            .registry
            .lock()
            .expect("directory registry")
            .slots
            .iter()
            .filter_map(|(&id, r)| {
                (r.open && r.callers == 0 && r.activity.elapsed() >= idle).then_some(id)
            })
            .collect();
        self.park(ids, idle)
    }

    /// Parks those of `ids` that nobody has used for `idle`.
    fn park(&self, ids: Vec<SpaceId>, idle: Duration) -> HostResult<usize> {
        self.columns.sweep();
        self.answers.sweep();
        self.plans.sweep();
        let mut parked = 0;
        let mut failure = None;
        for id in ids {
            let Ok(mut turn) = self.available(id) else {
                continue;
            };
            // A caller can acquire a reader lease after the candidate scan
            // and release the writer before the sweeper takes its turn.
            if self.registry.lock().unwrap().slots[&id].callers != 1 {
                continue;
            }
            // A space can park with calls that have stalled. They continue at
            // its next request, or when a failed space on their way reopens.
            if self.delivers_calls(id) {
                continue;
            }
            match turn.slot.park_idle(idle, &self.catalog, &self.homes, id) {
                Ok(false) => continue,
                Ok(true) => parked += 1,
                Err(error) => {
                    failure = Some(error);
                    continue;
                }
            }
        }
        let registry = self.registry.lock().expect("directory registry");
        let mut watchers = self.watchers.lock().unwrap();
        watchers.retain(|_, targets| {
            targets.retain(|(target, _), peer| {
                peer.strong_count() > 0 && registry.slots.contains_key(target)
            });
            !targets.is_empty()
        });
        self.followed
            .lock()
            .unwrap()
            .retain(|id, _| watchers.contains_key(id));
        self.published
            .lock()
            .unwrap()
            .retain(|id, _| registry.slots.contains_key(id));
        self.pressed
            .lock()
            .unwrap()
            .retain(|id, _| registry.slots.contains_key(id));
        self.chains
            .lock()
            .unwrap()
            .retain(|id, _| registry.slots.contains_key(id));
        self.heads.retain(|id| registry.slots.contains_key(id));
        self.homes
            .retain(|id| registry.slots.contains_key(id) || watchers.contains_key(id));
        let second = crate::lifecycle::now() / 1000;
        self.ingress
            .lock()
            .unwrap()
            .retain(|id, q| registry.slots.contains_key(id) || q.charged == Some(second));
        failure.map_or(Ok(parked), Err)
    }

    /// A projection can need a parked home before any socket visits it.
    /// Never wait for another writer while holding the consumer's turn.
    ///
    /// Cross-host contract (P1-2 / C8):
    /// - Explicit linked spaces (`compose.rs` / `engine.rs::LinkReads`) always
    ///   treat a gate refusal (including `GateClosed { current: None }`) as
    ///   busy/unavailable so a consumer never commits wrong state against a
    ///   moved-away source.
    /// - Home reads (`WishSource::Home`) are optional because a principal may
    ///   legitimately have no Home space anywhere in the cluster. When the gate
    ///   reports `GateClosed { current: None }`, its [`InterconnectGate::space_location`]
    ///   is [`SpaceLocation::Unknown`], and the host has neither a mounted root
    ///   nor an active catalog entry for it, return `Ok(())` without caching
    ///   `Home::Unregistered` so the plan runs with its missing-home fallback
    ///   while still picking up a Home created or mounted later.
    ///   A Home that cannot open is fenced, and what a plan wishes from it
    ///   waits. Its reopening evaluates the plans that read it again.
    ///   If the Home is sealed/moving (`current: Some(_)`), stale, busy, mounted,
    ///   active locally, or known to exist in the cluster (`Here`, `Elsewhere`,
    ///   or `Parked`), return the refusal so the caller retries.
    pub(super) fn load_home(&self, id: SpaceId) -> HostResult<()> {
        if self.homes.get(id).is_none() {
            // A resident Home with no designation is a published miss.
            if self.heads.get(id).is_some() {
                return Ok(());
            }
            let mut turn = match self.available(id) {
                Ok(turn) => turn,
                Err(Unavailable::Refused(refusal @ GateRefusal::GateClosed { current: None })) => {
                    let exists_in_cluster =
                        !matches!(self.space_location(id), SpaceLocation::Unknown)
                            || self.space_roots.read().unwrap().contains_key(&id)
                            || self.catalog.active(id)?.is_some();
                    if exists_in_cluster {
                        return Err(refusal.into());
                    }
                    return Ok(());
                }
                Err(Unavailable::Refused(refusal)) => return Err(refusal.into()),
                Err(reason) => return Err(reason.into()),
            };
            let loaded = self.publish_loaded(&mut turn);
            drop(turn);
            if let Err(error) = loaded
                && !self.fenced(id)
            {
                return Err(error);
            }
        }
        Ok(())
    }

    /// How many milliseconds work that reads the Home `id` has to wait, if this
    /// server cannot read the Home now. A Home that another server has, or that
    /// was taken away from this one, counts as missing.
    pub(super) fn home_wait(&self, id: SpaceId) -> Option<u32> {
        match self.load_home(id) {
            Ok(()) => self.home_closed_for_ms(id),
            Err(error) if error.is::<GateRefusal>() => {
                (self.returns(id) || !self.has_departed(id)).then_some(GATE_RETRY_MS)
            }
            // Something else has the Home or its files for a moment.
            Err(_) => Some(MIN_FENCED_RETRY_MS),
        }
    }

    /// How many milliseconds are left before the server tries to open the Home
    /// `id`, if nobody can tell now what the Home offers.
    pub(super) fn home_closed_for_ms(&self, id: SpaceId) -> Option<u32> {
        self.homes
            .waits(id)
            .then(|| self.fenced_for_ms(id))
            .flatten()
    }

    /// Opens the space that has the turn if it is a Home, which publishes it.
    pub(super) fn publish_loaded(&self, turn: &mut Turn) -> HostResult<()> {
        let id = turn.id;
        turn.slot.discover(self, id)?;
        if turn.slot.home(id) {
            turn.slot.wake(self, id)?;
        } else if matches!(turn.slot.record, Registration::Unknown) {
            self.homes.unregistered(id);
        }
        Ok(())
    }

    pub(super) fn space_location(&self, id: SpaceId) -> SpaceLocation {
        self.gate.as_ref().map_or(SpaceLocation::Unknown, |gate| {
            gate.space_location(&did(&id))
        })
    }

    /// Whether there is positive evidence that `id` has departed this host:
    /// another host owns it (`SpaceLocation::Elsewhere`), or this host
    /// explicitly unmounted or permanently evicted/closed it after the gate
    /// forgot it. Only consult after `admit_local(id)` returned
    /// `GateRefusal::GateClosed { current: None }`.
    pub(super) fn has_departed(&self, id: SpaceId) -> bool {
        self.space_location(id) == SpaceLocation::Elsewhere
            || self.departed_consumers.lock().unwrap().contains(&id)
    }

    #[cfg(test)]
    pub(super) fn is_marked_departed(&self, id: SpaceId) -> bool {
        self.departed_consumers.lock().unwrap().contains(&id)
    }

    pub(super) fn departed_token(&self, id: SpaceId) -> tokio_util::sync::CancellationToken {
        self.departed.lock().unwrap().entry(id).or_default().clone()
    }

    pub(super) fn mark_departed(&self, id: SpaceId) {
        self.departed_consumers.lock().unwrap().insert(id);
        if let Some(token) = self.departed.lock().unwrap().remove(&id) {
            token.cancel();
        }
    }

    fn clear_departed(&self, id: SpaceId) {
        self.departed_consumers.lock().unwrap().remove(&id);
    }

    fn prepare_live(&self, id: SpaceId, live: &mut Live, home: bool) -> HostResult<()> {
        self.clear_departed(id);
        live.application.directory = super::application::Reach::new(self.weak.clone());
        live.application.space_id = id;
        live.application.homes = self.homes.clone();
        live.application.home = home;
        let people = live.core.store().read(|s| s.requesters())?;
        self.catalog.replace_requests(id, &people)?;
        live.attach_head(self)?;
        if let Some(head) = self.heads.get(id) {
            let p = head.root.positions();
            self.published
                .lock()
                .unwrap()
                .insert(id, (p.generation, p.space_position));
        }
        self.ingress
            .lock()
            .unwrap()
            .entry(id)
            .or_insert_with(|| super::routing::Ingress::new(live.instance, &self.policy))
            .refresh(live);
        Ok(())
    }

    /// A press and a received call both run a handler under the space's
    /// turn. Save its new authority before firing any insertion handlers.
    pub(super) fn finish_membership(
        &self,
        id: SpaceId,
        slot: &mut SpaceSlot,
        previous: u64,
    ) -> HostResult<()> {
        let live = slot.live.as_ref().expect("live directory entry");
        if live.core.deleted() {
            return self.delete(id, slot);
        }
        if live.core.membership_position() == previous {
            return Ok(());
        }
        if let Err(error) = checkpoint(&self.space_root(id), id, live.core.store()) {
            slot.fence(&*error);
            return Err(error);
        }
        slot.update(|live| live.inserted_members(previous, &self.policy))
    }

    pub(super) fn delete(&self, id: SpaceId, slot: &mut SpaceSlot) -> HostResult<()> {
        slot.shut();
        let result = self.remove(id, slot);
        if let Err(error) = &result
            && slot.fenced()
        {
            slot.fence(&**error);
        }
        result
    }

    fn remove(&self, id: SpaceId, slot: &mut SpaceSlot) -> HostResult<()> {
        self.ingress.lock().unwrap().remove(&id);
        let root = self.space_root(id);
        publish(&root, id, &Registration::Deleted)?.sync_all()?;
        slot.record = Registration::Deleted;
        self.pressed.lock().unwrap().remove(&id);
        self.following.deleted(id);
        self.columns.remove_space(id);
        self.file_deadlines.lock().unwrap().remove(&id);
        remove_deleted(&root, id, |revoked| {
            self.catalog.recover_revocations(id, revoked)
        })?;
        self.catalog.release(id)
    }

    /// Verifies even a retry before comparing the signed statement. ML-DSA
    /// can produce several valid proofs for the same immutable statement.
    pub(super) fn create(
        &self,
        actor: PrincipalId,
        g: &Genesis,
        mut turn: Turn,
        reviews: Vec<commonfabric_core_store::space::ReviewNonce>,
    ) -> HostResult<CreateResult> {
        let result = self.create_in_turn(actor, g, &mut turn, reviews)?;
        if matches!(result, CreateResult::Created { .. }) {
            turn.finish_permit()?;
            // Without a receiver, nobody waits for a space.
            let _ = self.arrived.send(g.space_id);
        }
        Ok(result)
    }

    pub(super) fn create_in_turn(
        &self,
        actor: PrincipalId,
        g: &Genesis,
        turn: &mut Turn,
        reviews: Vec<commonfabric_core_store::space::ReviewNonce>,
    ) -> HostResult<CreateResult> {
        use CreateResult::*;
        let id = g.space_id;
        let bytes = g.signing_bytes();
        if g.first_owner != actor.0 {
            return Ok(Refused);
        }
        let Ok(public) = g.verify() else {
            return Ok(Refused);
        };
        let digest = content_hash(&bytes);
        let slot = &mut turn.slot;
        slot.discover(self, id)?;
        let result = if !matches!(slot.record, Registration::Unknown) {
            let known = slot.retry(id, digest)?;
            if known == Refused {
                // A build of the earlier genesis version registered the
                // space by the digest of the same terms under its purpose.
                slot.retry(id, content_hash(&g.earlier_signing_bytes()))?
            } else {
                known
            }
        } else {
            self.create_new(actor, g, digest, slot, reviews)?
        };
        if matches!(result, Created { .. }) {
            super::restore::remember_genesis(&self.space_root(id), g.space_id, &public)?;
        }
        Ok(result)
    }

    fn create_new(
        &self,
        actor: PrincipalId,
        g: &Genesis,
        digest: [u8; 32],
        slot: &mut SpaceSlot,
        reviews: Vec<commonfabric_core_store::space::ReviewNonce>,
    ) -> HostResult<CreateResult> {
        use CreateResult::*;
        let id = g.space_id;
        let Some(&limit) = self
            .policy
            .creators
            .get(&did(&actor.0))
            .or(self.policy.default.as_ref())
        else {
            return Ok(Refused);
        };
        let root = self.space_root(id);
        let journal = layout::locate(&root.join("restore"), id)?;
        if layout::locate(&root.join("data"), id)?.try_exists()?
            || journal.try_exists()?
            || journal.with_extension("entries").try_exists()?
        {
            return Err(super::catalog::missing_registrations(&root, &[id]).into());
        }
        if i64::try_from(g.created_at_ms).is_err() || !self.catalog.reserve(id, actor.0, limit)? {
            return Ok(Refused);
        }
        slot.shut();
        let initialize = || {
            let (record, live) = self.initialize(actor, g, digest, reviews)?;
            let directory = publish(&root, id, &record)?;
            HostResult::Ok((record, live, directory))
        };
        let (record, live, directory) = match initialize() {
            Ok(result) => result,
            Err(error) => {
                abandon_creation(&root, id)?;
                self.catalog.release(id)?;
                slot.record = Registration::Unknown;
                return Err(error);
            }
        };
        let mut live = live;
        live.application.plans = SpacePlans::new(self.plans.clone());
        let mut publish = || {
            directory.sync_all()?;
            self.catalog.mark_open(id, actor.0)?;
            self.prepare_live(id, &mut live, actor.0 == id)
        };
        if let Err(error) = publish() {
            slot.fence(&*error);
            return Err(error);
        }
        slot.record = record;
        slot.live = Some(Box::new(live));
        slot.last_activity = Instant::now();
        slot.retry(id, digest)
    }

    fn initialize(
        &self,
        actor: PrincipalId,
        g: &Genesis,
        digest: [u8; 32],
        reviews: Vec<commonfabric_core_store::space::ReviewNonce>,
    ) -> HostResult<(Registration, Live)> {
        let id = g.space_id;
        let created_at_ms = i64::try_from(g.created_at_ms)?;
        let root = self.space_root(id);
        layout::prepare(&root.join("records"), id)?;
        layout::prepare(&root.join("restore"), id)?;
        let path = layout::prepare(&root.join("data"), id)?;
        fs::create_dir(&path)?;
        let mut store = Store::open(path.join("space.sqlite"))?;
        let instance = *space_instance(&store)?.as_bytes();

        let reader = store.reader()?;
        store.install_origins()?;
        let mut application = super::application::Worker::new(&mut store, &self.policy)?;
        application.effects = self.effects.clone();
        let mut core = SpaceInstance::create(
            store,
            space_instance::Genesis {
                space_id: id,
                first_owner: actor,
                root_lineage: g.root,
                created_at_ms,
            },
            self.policy.sender_role,
        )?;
        let now = crate::lifecycle::now() as i64;
        for review in reviews.into_iter().filter(|n| n.expires_at_ms > now) {
            core.reviews().register_creation_grant(review, now)?;
        }
        self.policy.configure(&mut core);
        application.schedule_trim(&core)?;
        checkpoint(&root, id, core.store())?;
        let generation = core
            .space(actor)
            .map_err(|_| "Genesis owner unavailable")?
            .generation;
        File::open(&path)?.sync_all()?;
        File::open(path.parent().unwrap())?.sync_all()?;
        Ok((
            Registration::Active {
                owner: actor.0,
                genesis: digest,
                instance,
                generation,
            },
            Live::new(core, application, reader, instance, generation),
        ))
    }
}

impl Shared {
    fn next_reopening(&self) -> Option<Instant> {
        let registry = self.registry.lock().unwrap();
        registry.slots.values().filter_map(|r| r.reopen_at).min()
    }

    fn reopen_due(self: &Arc<Self>, now: Instant) {
        #[cfg(test)]
        if self.hold_fences.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let due: Vec<_> = self
            .registry
            .lock()
            .unwrap()
            .slots
            .iter()
            .filter_map(|(&id, r)| r.reopen_at.is_some_and(|at| at <= now).then_some(id))
            .collect();
        for id in due {
            // A busy writer or a refusing gate leaves the space due.
            if let Ok(turn) = self.available(id) {
                self.reopen_fenced(turn);
            }
        }
    }

    /// Reopens a fenced space through the checks that opening the directory
    /// runs, or fences it again until a later attempt.
    pub(super) fn reopen_fenced(self: &Arc<Self>, mut turn: Turn) {
        let id = turn.id;
        // A wave settles its causes by whether a participant is fenced when it
        // ends, so a participant fenced during a wave stays so until then. A run
        // of rules learns from each attempt whether a fence ended it.
        if !turn.slot.fenced() || self.waves.lock().unwrap().reserved.contains_key(&id) {
            return;
        }
        turn.slot.faults.reopen_at = None;
        match self.recover_fenced(&mut turn) {
            Ok(deliver) => {
                turn.slot.faults.reopened(&id);
                if deliver {
                    self.deliver(turn);
                }
            }
            Err(error) => turn.slot.fence(&*error),
        }
    }

    /// Returns whether the reopened space has effects to deliver.
    fn recover_fenced(self: &Arc<Self>, turn: &mut Turn) -> HostResult<bool> {
        let id = turn.id;
        let published = self.published.lock().unwrap().get(&id).copied();
        if let Some(active) = self.catalog.active(id)? {
            let mut deadlines = vec![];
            reconcile(self, active, &mut deadlines)?;
            for (id, ingress, deadline) in deadlines {
                self.schedule_issue(id, HeldBy::Commit(ingress), deadline, Default::default());
            }
        }
        turn.slot.record = Registration::Unknown;
        turn.slot.wake(self, id)?;
        let Some(live) = &turn.slot.live else {
            return Ok(false);
        };
        let pending = live.application.undelivered();
        // A failure between a commit and its publication left the space's
        // consumers on the earlier cut, which opening the space has replaced.
        if let Some(cut) = published {
            self.published.lock().unwrap().insert(id, cut);
        }
        // No wave takes a space that the registry still lists as fenced.
        self.registry.lock().unwrap().set_fenced(id, false);
        self.invalidate_from(id, None)?;
        self.resume_stalled()?;
        Ok(pending)
    }

    /// Reconciles `id` under its turn if this gated directory deferred its
    /// recovery. A space with effects to deliver keeps an entry for the
    /// task that delivers them.
    fn recover_deferred(&self, id: SpaceId) -> HostResult<()> {
        let Some(Recovery::Due(active)) = self.recovering.lock().unwrap().get(&id).copied() else {
            return Ok(());
        };
        let mut deadlines = vec![];
        let deliver = reconcile(self, active, &mut deadlines)?;
        // Opening an ungated directory schedules these.
        if let Some(shared) = self.weak.upgrade() {
            for (id, ingress, deadline) in deadlines {
                shared.schedule_issue(id, HeldBy::Commit(ingress), deadline, Default::default());
            }
            shared.resume_stalled()?;
        }
        let _ = self.arrived.send(id);
        let mut recovering = self.recovering.lock().unwrap();
        if deliver {
            recovering.insert(id, Recovery::Deliver);
        } else {
            recovering.remove(&id);
        }
        Ok(())
    }

    /// Recovers `active`'s space under the first turn the gate admits, as
    /// opening an ungated directory would, then delivers its effects.
    fn defer_recovery(self: &Arc<Self>, active: Active) {
        let id = active.id;
        // An entry already has its task, which takes the newer one too.
        if self
            .recovering
            .lock()
            .unwrap()
            .insert(id, Recovery::Due(active))
            .is_some()
        {
            return;
        }
        let shared = self.clone();
        self.tasks.spawn(async move {
            let Some(turn) = shared.turn_once_admitted(id).await else {
                return;
            };
            let directory = shared.clone();
            let recovered = tokio::task::spawn_blocking(move || {
                directory.recover_deferred(id)?;
                let mut recovering = directory.recovering.lock().unwrap();
                let deliver = matches!(recovering.get(&id), Some(Recovery::Deliver));
                if deliver {
                    recovering.remove(&id);
                }
                HostResult::Ok(deliver.then_some(turn))
            })
            .await
            .unwrap_or_else(|error| Err(error.into()));
            match recovered {
                Ok(Some(turn)) => shared.deliver(turn),
                Ok(None) => (),
                // The space's next admitted turn tries again.
                Err(error) => eprintln!(
                    "Space recovery failed for {}: {}",
                    crate::auth::redacted_space(&id),
                    crate::auth::scrub_log_text(&error.to_string())
                ),
            }
        });
    }

    /// Closes every handle on the files of a space the gate refuses, once
    /// the writes it admitted have settled, and forgets the space as if this
    /// process had exited. The next turn the gate admits reopens it from its
    /// files, recovering it first if the catalog still marks it open.
    pub(crate) async fn evict(self: &Arc<Self>, id: SpaceId) -> HostResult<()> {
        let stopped = "The directory has stopped";
        if self.stop.is_cancelled() {
            return Err(stopped.into());
        }
        let gate = self
            .gate
            .clone()
            .ok_or("The directory answers to no gate")?;
        let name = did(&id);
        let refused = || match gate.admit_local(&name) {
            Ok(_) => Err("Only a space the gate refuses can be evicted"),
            Err(_) => Ok(()),
        };
        refused()?;
        // Background catch-up holds files of the spaces it reads and
        // writes between its slices, under no permit: end those jobs, and
        // again once the writes have drained, for a slice admitted before
        // the gate refused the space can have kept or started one.
        self.end_jobs(id).await?;
        tokio::select! {
            _ = self.stop.cancelled() => return Err(stopped.into()),
            () = gate.drained(&name) => (),
        }
        self.end_jobs(id).await?;
        // The gate admits nothing more, so this turn asks it nothing.
        let turn = tokio::select! {
            _ = self.stop.cancelled() => return Err(stopped.into()),
            turn = self.turn_holding(id, None) => turn,
        };
        refused()?;
        let shared = self.clone();
        tokio::task::spawn_blocking(move || shared.close(turn)).await?
    }

    /// Where `id`'s own files live (its record, data directory and restore
    /// journal, each in its tree): the root it was mounted at, or the
    /// host's.
    pub(crate) fn space_root(&self, id: SpaceId) -> PathBuf {
        self.space_roots
            .read()
            .unwrap()
            .get(&id)
            .cloned()
            .unwrap_or_else(|| self.root.clone())
    }

    /// Keeps `id`'s files under `root`, an existing directory and not a
    /// symlink, from now on, creating its `records`, `data` and `restore`
    /// trees if they are missing. Mounting a space at the root it has reads
    /// the revocations in its files again, ends the sessions whose delegation
    /// they revoke and changes nothing else; at another, it is an error, as is
    /// mounting a space that is open.
    pub(crate) async fn mount(self: &Arc<Self>, id: SpaceId, root: &Path) -> HostResult<()> {
        if !root.symlink_metadata()?.is_dir() {
            return Err("A space root must be a directory, not a symlink".into());
        }
        let root = root.canonicalize()?;
        if root == self.root.canonicalize()? {
            return Err("A space root cannot be the host's root".into());
        }
        for name in ["records", "data", "restore"] {
            let dir = root.join(name);
            match fs::create_dir(&dir) {
                Ok(()) => File::open(&root)?.sync_all()?,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e.into()),
            }
            if !dir.symlink_metadata()?.is_dir() {
                return Err("Invalid space root layout".into());
            }
        }
        let mut turn = self.stoppable_turn(id).await?;
        let mounted = match self.space_roots.read().unwrap().get(&id) {
            Some(current) if *current != root => {
                return Err("The space has another root: unmount it first".into());
            }
            current => current.is_some(),
        };
        if !turn.slot.holds_files() {
            // The home can bring revocations that another host recorded. They
            // hold before the gate admits it.
            let proofs = super::restore::recorded_revocations(&root, id)?;
            self.catalog.recover_revocations(id, &proofs)?;
            self.revocations_read.insert(id);
        } else if !mounted {
            return Err("The space is open: evict it first".into());
        }
        if !mounted {
            // Read again from the new root.
            turn.slot.record = Registration::Unknown;
            self.space_roots.write().unwrap().insert(id, root);
        }
        self.clear_departed(id);
        let _ = self.arrived.send(id);
        Ok(())
    }

    /// Keeps `id`'s files under the host's root again. Only for a space the
    /// gate refuses and that is not open (evicted, or never opened since
    /// it was mounted): the host holds none of its files, and opens none
    /// until it is mounted again.
    pub(crate) async fn unmount(self: &Arc<Self>, id: SpaceId) -> HostResult<()> {
        let refused = || match self.admit_local(id) {
            Ok(Some(_)) => Err("Only a space the gate refuses can be unmounted"),
            _ => Ok(()),
        };
        refused()?;
        let mut turn = self.stoppable_turn(id).await?;
        refused()?;
        if turn.slot.holds_files() {
            return Err("The space is open: evict it first".into());
        }
        if !self.space_roots.read().unwrap().contains_key(&id) {
            return Ok(());
        }
        self.catalog.clear_departed_consumer(id)?;
        self.catalog.credit(id)?;
        turn.slot.record = Registration::Unknown;
        self.space_roots.write().unwrap().remove(&id);
        self.revocations_read.forget(id);
        self.failed_effects.lock().unwrap().remove(&id);
        self.mark_departed(id);
        Ok(())
    }

    /// `id`'s turn, unless the directory stops first.
    async fn stoppable_turn(&self, id: SpaceId) -> HostResult<Turn> {
        tokio::select! {
            _ = self.stop.cancelled() => Err("The directory has stopped".into()),
            turn = self.turn_holding(id, None) => Ok(turn),
        }
    }

    /// Ends and joins the background catch-up jobs that write or read `id`,
    /// off the async runtime: a job finishes its slice first.
    async fn end_jobs(self: &Arc<Self>, id: SpaceId) -> HostResult<()> {
        let shared = self.clone();
        tokio::task::spawn_blocking(move || shared.cold.lock().unwrap().end_jobs(id)).await?;
        Ok(())
    }

    pub(super) fn close(self: &Arc<Self>, mut turn: Turn) -> HostResult<()> {
        let id = turn.id;
        self.revocations_read.forget(id);
        let slot = &mut turn.slot;
        // A delivery's next turn would find the space reopened under it.
        if let Some(delivery) = slot.delivery.take() {
            delivery.abort();
        }
        slot.delivering = None;
        slot.readers.lock().unwrap().take();
        if let Some(live) = slot.live.take() {
            if !live.consumers.is_empty() {
                self.catalog
                    .replace_follows(id, &super::follow::index(&live)?)?;
            }
            // Undelivered effects keep the recovery mark, as at an exit.
            if !live.park()? {
                self.catalog.parked(id)?;
            }
        } else {
            // A space not woken since an unclean exit can still have a WAL.
            let file = layout::locate(&self.space_root(id).join("data"), id)?.join("space.sqlite");
            let mut wal = file.clone().into_os_string();
            wal.push("-wal");
            let unclean = match fs::metadata(&wal) {
                Ok(wal) => wal.len() > 0,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
                Err(e) => return Err(e.into()),
            };
            if unclean {
                Store::open(&file)?.park()?;
            }
        }
        slot.record = Registration::Unknown;
        slot.faults = Default::default();
        self.homes.remove(id);
        self.ingress.lock().unwrap().remove(&id);
        self.file_deadlines.lock().unwrap().remove(&id);
        self.failed_effects.lock().unwrap().remove(&id);
        self.pressed.lock().unwrap().remove(&id);
        self.catalog.credit(id)?;
        if matches!(
            self.admit_local(id),
            Err(GateRefusal::GateClosed { current: None })
        ) && !self.space_roots.read().unwrap().contains_key(&id)
        {
            self.catalog.clear_departed_consumer(id)?;
            self.mark_departed(id);
        }
        if let Some(active) = self.catalog.active(id)? {
            self.defer_recovery(active);
        }
        Ok(())
    }
}

impl Shared {
    pub(crate) fn bootstrap(
        &self,
        mut turn: Turn,
        peer: &super::Peer,
    ) -> Option<serde_json::Value> {
        let id = turn.id;
        self.wake_as(&mut turn.slot, id, peer, None).ok()?;
        let live = turn.slot.live.as_ref()?;
        if !peer.read_access(live)?.can_read() || !peer.verified.unrestricted() {
            return None;
        }
        let root = live
            .reader
            .borrow_mut()
            .read(|s| s.root_instance())
            .ok()??;
        let installed = live.instance_plan(peer, *root.id.as_bytes(), None)?;
        let view = crate::http::web_view(&installed.plan)
            .or_else(|| installed.plan.interface.outputs.keys().next().copied())?;
        peer.ids.lock().unwrap().sent(turn.id, *root.id.as_bytes());
        let mut body = serde_json::json!({"spaceId":hex(&turn.id),"instances":[{
            "instanceId":hex(root.id.as_bytes()),"planHash":hex(&installed.hash.0),"rootViewId":view.0
        }]});
        if let Ok(Some(key)) = super::restore::public_key(&self.space_root(turn.id), turn.id) {
            body["spaceKey"] = serde_json::Value::String(hex(&key));
        }
        Some(body)
    }
}

#[test]
fn requeued_maintenance_waits_for_every_other_pending_space() {
    let mut pending = Registry::default().maintenance;
    for id in [1, 2, 3] {
        assert!(pending.insert([id; 32]));
    }
    for expected in [1, 2, 3, 1] {
        assert_eq!(pending.pop_first(Instant::now()), Some([expected; 32]));
        assert!(pending.insert([expected; 32]));
        assert!(!pending.insert([expected; 32]));
    }
}

#[test]
fn checkpoint_delay_survives_writers_before_and_after_the_busy_turn() {
    let mut pending = Maintenance::default();
    let now = Instant::now();
    let busy = [1; 32];
    assert!(pending.insert(busy));
    pending.defer_checkpoint(busy, now);
    assert!(!pending.insert(busy));
    assert!(pending.insert([2; 32]));
    assert_eq!(pending.pop_first(now), Some([2; 32]));
    assert_eq!(pending.pop_first(now), None);
    let retry = now + Maintenance::CHECKPOINT_RETRY;
    assert_eq!(pending.pop_first(retry), Some(busy));
    assert_eq!(pending.pop_first(retry), None);
}

#[test]
fn quiet_spaces_stay_loaded_within_their_bounds() {
    let start = Instant::now();
    let after = |ms| start + Duration::from_millis(ms);
    let parking = Parking {
        idle_ms: 30,
        keep_ms: 1000,
        sweep_ms: 1.try_into().unwrap(),
    };
    let resident = |used, image_bytes| {
        let slot = SpaceSlot::new(Registration::Unknown);
        Resident {
            readers: slot.readers.clone(),
            slot: Arc::new(SpaceMutex::new(slot)),
            callers: 0,
            open: true,
            subscribed: false,
            watches_requests: false,
            unchecked: false,
            activity: after(used),
            image_bytes,
            fenced: false,
            reopen_at: None,
            damaged_at: None,
        }
    };
    let ms = |n| Some(Duration::from_millis(n));
    let mut registry = Registry::default();
    registry.slots.insert([1; 32], resident(0, QUIET_BYTES / 2));
    registry
        .slots
        .insert([2; 32], resident(10, QUIET_BYTES / 2));
    registry.slots.insert([3; 32], resident(20, 1));
    // The wait ends when a space becomes quiet, or has been quiet for long.
    for (now, due, wait) in [
        (0, vec![], ms(30)),
        (45, vec![], ms(5)),
        (50, vec![[1; 32]], ms(950)),
        (1010, vec![[1; 32], [2; 32]], ms(10)),
    ] {
        assert_eq!(registry.overdue(&parking, after(now)), (due, wait), "{now}");
    }
    // A space that is in use holds none of the room.
    registry.slots.get_mut(&[3; 32]).unwrap().subscribed = true;
    assert_eq!(registry.overdue(&parking, after(50)), (vec![], ms(950)));
    assert_eq!(registry.overdue(&parking, after(5000)).0.len(), 2);
    // A page that can have closed is looked at once the space is idle.
    assert!(registry.take_unchecked(&parking, after(50)).is_empty());
    registry.connection_closed();
    assert_eq!(registry.overdue(&parking, after(45)), (vec![], ms(5)));
    assert!(registry.take_unchecked(&parking, after(49)).is_empty());
    assert_eq!(registry.overdue(&parking, after(50)), (vec![], ms(0)));
    assert_eq!(registry.take_unchecked(&parking, after(50)), [[3; 32]]);
    assert_eq!(registry.overdue(&parking, after(50)), (vec![], ms(950)));
    // Nothing signals when its last caller leaves.
    registry.slots.get_mut(&[2; 32]).unwrap().callers = 1;
    assert_eq!(registry.overdue(&parking, after(35)), (vec![], ms(5)));
    assert_eq!(registry.overdue(&parking, after(50)), (vec![], ms(0)));

    let mut registry = Registry::default();
    for n in 0..=QUIET_SPACES as u8 {
        registry.slots.insert([n; 32], resident(n.into(), 0));
    }
    assert_eq!(registry.overdue(&parking, after(200)).0, [[0; 32]]);

    // Without the setting, every space parks after the idle time.
    let parking = serde_json::from_str(r#"{"idle_ms":30,"sweep_ms":1}"#).unwrap();
    let (due, wait) = registry.overdue(&parking, after(40));
    assert_eq!((due.len(), wait), (11, ms(1)));
}

#[tokio::test]
async fn a_trim_waits_for_a_quiet_space_but_not_for_ever() -> HostResult<()> {
    let root = tempfile::tempdir()?;
    let (directory, id) = super::application::test_directory(root.path())?;
    let mut turn = directory.shared.turn(id).await.unwrap();
    turn.slot.wake(&directory.shared, id)?;
    drop(turn);
    let mut registry = directory.shared.registry.lock().unwrap();
    let asked = Instant::now();
    assert_eq!(registry.next_trim(asked), None);
    registry.maintenance.trims.insert(id, asked);
    let after = |ms| asked + Duration::from_millis(ms);
    for (used, now, at) in [(0, 500, 1000), (0, 1000, 100), (900, 1000, 1000)] {
        registry.slots.get_mut(&id).unwrap().activity = after(used);
        let next = registry.next_trim(after(now));
        assert_eq!(
            next,
            Some((after(at), id)),
            "used at {used}, asked at {now}"
        );
    }
    // A closed space asks again when it opens.
    registry.slots.get_mut(&id).unwrap().open = false;
    assert_eq!(registry.next_trim(after(1000)), None);
    assert!(registry.maintenance.trims.is_empty());
    registry.slots.get_mut(&id).unwrap().open = true;
    Ok(())
}

#[tokio::test]
async fn busy_text_checkpoint_resumes_on_the_same_writable_space() -> HostResult<()> {
    use commonfabric_core_store::{
        binding::COMMIT_PAGES,
        events::reserved_bound,
        search::{Document, Index, RowKey},
    };

    let root = tempfile::tempdir()?;
    let (directory, id) = super::application::test_directory(root.path())?;
    let shared = &directory.shared;
    let mut turn = shared.turn(id).await.unwrap();
    turn.slot.wake(shared, id)?;
    let store = turn.slot.live.as_ref().unwrap().core.store();
    let same_writer = store.same_writer();
    let mut reader = store.reader()?;
    reader.set_checkpoint_timeout_for_test(Duration::ZERO);
    let (sender, sweeps) = mpsc::channel();
    shared.registry.lock().unwrap().text_pending_and_deferred = Some(sender);

    reader.read(|_| {
        // Pin the WAL while separate commits build a mergeable FTS5 level.
        turn.slot
            .update(|mut live| {
                let (mut store, resume) = live.core.pause_rows()?;
                let index = Index { id: 1, fields: 1 };
                store.write(|w| w.create_text_index(index))?;
                for position in 0_u64..64 {
                    let key = RowKey {
                        relation: 1,
                        id: position.to_be_bytes().to_vec(),
                    };
                    let row = Document {
                        key: &key,
                        position,
                        existence: 0,
                        contribution: 0,
                        equality: &[],
                        fields: &["message".into()],
                        tested: &[],
                    };
                    store.write(|w| w.change_text_index(index, None, Some(&row)))?;
                }
                assert!(store.text_maintenance_pending());
                store.fill_wal_for_test(2 * COMMIT_PAGES as u32)?;
                // The merge itself has to find the full log, and not a copy.
                let (done, copied) = mpsc::channel();
                store.copy_log(move |_| {
                    let _ = done.send(());
                })?;
                copied.recv_timeout(Duration::from_secs(30))?;
                live.core = resume(store)?;
                Ok(live)
            })
            .unwrap();
        drop(turn);
        let (pending, deferred) = sweeps.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(!shared.fenced(id));
        assert!(pending && deferred);
        Ok(())
    })?;

    // A merge can take several turns. Leave the writer alone until it drains.
    let deadline = Instant::now() + Duration::from_secs(5);
    while sweeps
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))?
        .0
    {
        assert!(Instant::now() < deadline, "Text maintenance did not drain");
    }
    assert!(!shared.fenced(id));
    let mut turn = shared.turn(id).await.unwrap();
    let live = turn.slot.live.as_mut().unwrap();
    assert!(same_writer(live.core.store()));
    assert!(!live.core.store().text_maintenance_pending());
    let before = reserved_bound(live.core.store())?;
    live.core.reserve_application(Default::default())?;
    assert!(reserved_bound(live.core.store())? > before);
    Ok(())
}

#[tokio::test]
async fn settlement_keeps_an_earlier_sorting_subscriber_with_its_hub() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let directory = Directory::open(dir.path(), Default::default())?;
    let shared = &directory.shared;
    let subscriber = [1; 32];
    let hub = [2; 32];
    let sibling = [3; 32];
    let source = [4; 32];
    let ancestors = BTreeMap::from([
        (hub, Arc::new([source].into())),
        (subscriber, Arc::new([source, hub].into())),
        (sibling, Arc::new([source].into())),
    ]);
    let mut turn = shared.turn(hub).await.unwrap();
    turn.slot.fence(&super::fence::damage());
    let mut pending = Some(turn);
    // Dropping the turn publishes the fence. Try between the subscriber
    // and the hub, then finish publication once the scan releases the lock.
    let scan = ancestors.clone().into_iter().inspect(|(id, _)| {
        if *id == hub && shared.registry.try_lock().is_ok() {
            drop(pending.take());
        }
    });
    assert!(shared.settlement_blocked(BTreeSet::new(), scan).is_empty());
    drop(pending);
    assert_eq!(
        shared.settlement_blocked(BTreeSet::new(), ancestors),
        [subscriber, hub].into()
    );
    Ok(())
}

/// SQLite makes the index of the write-ahead log for whoever opens the database,
/// which can be while its directory is removed.
#[test]
fn the_files_of_a_space_go_while_others_open_its_database() -> HostResult<()> {
    use commonfabric_core_store::binding::ParkedRead;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let id = [7; 32];
    let dir = tempfile::tempdir()?;
    fs::create_dir(dir.path().join("data"))?;
    let kept = dir.path().join("space.sqlite");
    Store::open(&kept)?.park()?;
    ParkedRead::open(&kept)?;
    let data = layout::prepare(&dir.path().join("data"), id)?;
    let file = data.join("space.sqlite");
    let (done, opened) = (AtomicBool::new(false), AtomicUsize::new(0));
    let removals = || -> HostResult<()> {
        for _ in 0..100 {
            fs::create_dir(&data)?;
            fs::copy(&kept, &file)?;
            // Somebody reads the space when its removal begins.
            let before = opened.load(Ordering::Relaxed);
            while opened.load(Ordering::Relaxed) == before {
                std::thread::yield_now();
            }
            remove_data(dir.path(), id)?;
        }
        Ok(())
    };
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    let read = ParkedRead::open(&file);
                    opened.fetch_add(usize::from(read.is_ok()), Ordering::Relaxed);
                }
            });
        }
        let removed = removals();
        done.store(true, Ordering::Relaxed);
        removed
    })?;
    assert!(!data.exists());
    assert!(!moved_data(dir.path(), id).exists());
    Ok(())
}

/// Every early pass here removes the files that it has listed, and another file
/// arrives before it removes the directory.
#[test]
fn a_directory_goes_although_files_arrive_during_its_removal() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let remove = |late_files: usize| -> HostResult<(io::Result<()>, usize, bool)> {
        let moved = dir.path().join("moved");
        fs::create_dir_all(&moved)?;
        File::create(moved.join("space.sqlite"))?;
        let mut passes = 0;
        let removed = remove_in_passes(|| {
            passes += 1;
            if passes > late_files {
                return fs::remove_dir_all(&moved);
            }
            for file in fs::read_dir(&moved)? {
                fs::remove_file(file?.path())?;
            }
            File::create(moved.join("space.sqlite-shm"))?;
            fs::remove_dir(&moved)
        });
        Ok((removed, passes, moved.exists()))
    };
    let (removed, passes, left) = remove(2)?;
    removed?;
    assert_eq!((passes, left), (3, false));

    // Files that never stop arriving end the removal with an error.
    let (removed, passes, left) = remove(usize::MAX)?;
    assert_eq!(
        removed.unwrap_err().kind(),
        io::ErrorKind::DirectoryNotEmpty
    );
    assert_eq!((passes, left), (REMOVAL_PASSES, true));
    Ok(())
}

/// Another pass would not help against any other error.
#[test]
fn a_removal_stops_at_an_error_that_no_late_file_causes() -> HostResult<()> {
    let dir = tempfile::tempdir()?;
    let mut passes = 0;
    let removed = remove_in_passes(|| {
        passes += 1;
        fs::remove_dir_all(dir.path().join("missing"))
    });
    assert_eq!(removed.unwrap_err().kind(), io::ErrorKind::NotFound);
    assert_eq!(passes, 1);
    Ok(())
}

#[test]
fn a_removal_of_an_unfinished_creation_can_stop_after_every_file() -> HostResult<()> {
    let id = [7; 32];
    for removed in 0..=4 {
        let dir = tempfile::tempdir()?;
        fs::create_dir(dir.path().join("data"))?;
        let data = layout::prepare(&dir.path().join("data"), id)?;
        fs::create_dir(&data)?;
        // A process that stops leaves the sidecars of an open store.
        let store = Store::open(data.join("space.sqlite"))?;
        let left = dir.path().join("left");
        fs::create_dir(&left)?;
        for file in creation_files(&data)? {
            fs::copy(&file, left.join(file.file_name().unwrap()))?;
        }
        drop(store);
        fs::remove_dir_all(&data)?;
        fs::rename(&left, &data)?;
        // It can also leave a commit that never reached the disk whole.
        let log = data.join("space.sqlite-wal");
        let mut frames = fs::read(&log)?;
        let page = u32::from_be_bytes(frames[8..12].try_into()?) as usize;
        let mut torn = frames[frames.len() - page - 24..].to_vec();
        *torn.last_mut().unwrap() ^= 1;
        frames.append(&mut torn);
        fs::write(&log, frames)?;

        let files = creation_files(&data)?;
        assert_eq!(files.len(), 4, "{files:?}");
        for file in &files[..removed] {
            fs::remove_file(file)?;
        }
        assert!(unfinished(dir.path(), id)?, "{removed}");
        abandon_creation(dir.path(), id)?;
        assert!(!data.exists());
    }
    Ok(())
}

/// The functions that evaluate take a space and return it, and call each other.
/// Each call keeps room on the stack for several copies. The size differs between
/// platforms. With 6,176 bytes, tests reached the end of a test thread's stack.
#[test]
fn a_space_that_each_step_moves_is_small() {
    let size = size_of::<Live>();
    assert!(size <= 2560, "{size}");
}
