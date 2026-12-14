//! A directory record is the publication point for a signed space. Each
//! space owns one database. Only the directory retains restore authority.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::{Duration, Instant},
};

use commonfabric_core_abi::space::{CreateResult, Genesis, PROOF_BYTES};
use commonfabric_core_exec::space_instance::{self, PrincipalId, SpaceInstance};
use commonfabric_core_identity::{PRINCIPAL_SIGNATURE_LEN, verify_principal_signature};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_store::binding::Store;
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex as SpaceMutex, OwnedMutexGuard};

use super::restore::{Restore, read_restore, record_bound};
use super::{SpaceId, routing::Subscriber};
use crate::{
    HostResult,
    auth::{decode_hex, did, hex},
    connectors::{OutboxDispatcher, Registry as Effects},
    resolve::space_instance,
};

const _: () = assert!(PROOF_BYTES == PRINCIPAL_SIGNATURE_LEN);

/// Per-creator limits keyed by canonical principal DID. Absence denies creation.
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreationPolicy {
    pub creators: BTreeMap<String, usize>,
    #[serde(default)]
    pub sender_role: bool,
    #[serde(default)]
    pub invitation_by_secret: bool,
    #[serde(default)]
    pub invitation_lifetime_ms: i64,
    #[serde(default)]
    pub clock_lead_ms: Option<u64>,
    #[serde(default)]
    pub sender_rate: Option<u32>,
    #[serde(default)]
    pub preview_rate: Option<u32>,
    #[serde(default)]
    pub reviewed_actions: Vec<super::Surface>,
    /// CALL-15 ceilings keyed by the hex-encoded invocation target.
    #[serde(default)]
    pub outcome_policies: BTreeMap<String, crate::exec_core::OutcomePolicy>,
}

#[derive(Serialize, Deserialize)]
enum Registration {
    Active {
        owner: SpaceId,
        genesis: [u8; 32],
        instance: SpaceId,
        generation: u64,
    },
    Deleted,
    #[serde(skip)]
    Reserved(Option<SpaceId>),
    #[serde(skip)]
    Fenced,
}

pub(super) struct Live {
    pub engine: Option<super::engine::Engine>,
    pub core: SpaceInstance,
    pub application: super::application::Worker,

    pub reader: std::cell::RefCell<commonfabric_core_store::binding::Reader>,
    pub instance: SpaceId,
    pub generation: u64,
    pub position: u64,
    pub subscribers: BTreeMap<SpaceId, Subscriber>,
}

impl CreationPolicy {
    pub(super) fn configure(&self, core: &mut SpaceInstance) {
        core.set_ingress_journal(record_bound);
        core.set_invitation_settings(space_instance::InvitationSettings {
            invitation_by_secret: self.invitation_by_secret,
            max_lifetime_ms: self.invitation_lifetime_ms,
        });
    }
}

impl Live {
    fn new(
        core: SpaceInstance,
        application: super::application::Worker,

        reader: commonfabric_core_store::binding::Reader,
        instance: SpaceId,
        generation: u64,
    ) -> Self {
        Self {
            core,
            application,

            reader: std::cell::RefCell::new(reader),
            instance,
            generation,
            engine: None,
            position: 1,
            subscribers: BTreeMap::new(),
        }
    }

    fn park(self) -> HostResult<()> {
        // Both the projection reader and the receipt reader must close before parking.
        drop(self.engine);
        drop(self.reader);
        drop(self.application);
        self.core.into_store()?.park()?;
        Ok(())
    }
}

pub(crate) struct SpaceSlot {
    record: Registration,
    pub(super) live: Option<Box<Live>>,
    queue: Option<super::routing::Ingress>,
    pub(super) last_activity: Instant,
}

impl SpaceSlot {
    fn new(record: Registration) -> Self {
        Self {
            record,
            live: None,
            queue: None,
            last_activity: Instant::now(),
        }
    }

    pub(super) fn home(&self, id: SpaceId) -> bool {
        matches!(self.record,Registration::Active{owner,..} if owner==id)
    }

    pub(super) fn fence(&mut self) {
        self.record = Registration::Fenced;
        self.live = None;
    }

    // Application execution moves the writer into the sequencer. Keep this
    // space fenced until the writer and its publication both return.
    pub(super) fn update(
        &mut self,
        apply: impl FnOnce(Live) -> HostResult<Live>,
    ) -> HostResult<()> {
        let record = std::mem::replace(&mut self.record, Registration::Fenced);
        let live = self.live.take().expect("live directory entry");
        self.live = Some(Box::new(apply(*live)?));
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
            Registration::Fenced | Registration::Reserved(_) => {
                return Err("Space needs recovery".into());
            }
            _ => CreateResult::Refused,
        })
    }

    fn park_idle(&mut self, idle_after: Duration) -> HostResult<bool> {
        if let Some(live) = &mut self.live
            && self.last_activity.elapsed() >= idle_after
            && live.active_subscriptions() == 0
        {
            self.live.take().unwrap().park()?;
            return Ok(true);
        }
        Ok(false)
    }
}

type Slot = Arc<SpaceMutex<SpaceSlot>>;

pub(crate) struct Turn {
    pub(super) id: SpaceId,
    pub(super) slot: OwnedMutexGuard<SpaceSlot>,
    registry: Arc<Mutex<Registry>>,
    was_open: bool,
}

impl Turn {
    fn new(id: SpaceId, slot: OwnedMutexGuard<SpaceSlot>, registry: Arc<Mutex<Registry>>) -> Self {
        Self {
            id,
            was_open: slot.live.is_some(),
            slot,
            registry,
        }
    }
}

// A canceled or refused create frees its ID even if it never reached a
// blocking worker. A waiter on the discarded slot must retry its lookup.
impl Drop for Turn {
    fn drop(&mut self) {
        if let Registration::Reserved(owner) = self.slot.record {
            let mut registry = self.registry.lock().expect("directory registry");
            registry.slots.remove(&self.id);
            if let Some(owner) = owner {
                registry.release(owner);
            }
        } else if self.was_open != self.slot.live.is_some() {
            let mut registry = self.registry.lock().expect("directory registry");
            if self.was_open {
                registry.open.remove(&self.id);
            } else {
                registry
                    .open
                    .insert(self.id, OwnedMutexGuard::mutex(&self.slot).clone());
            }
        }
    }
}

enum Lookup {
    Reserved(OwnedMutexGuard<SpaceSlot>),
    Existing(Slot),
}

#[derive(Default)]
struct Registry {
    slots: BTreeMap<SpaceId, Slot>,
    // Sweeps visit only open writers, independent of the number of parked spaces.
    open: BTreeMap<SpaceId, Slot>,
    // Includes reservations until publication succeeds or rolls back.
    counts: BTreeMap<SpaceId, usize>,
}

impl Registry {
    fn lookup(&mut self, id: SpaceId, create: bool) -> Option<Lookup> {
        if let Some(slot) = self.slots.get(&id) {
            return Some(Lookup::Existing(slot.clone()));
        }
        if !create {
            return None;
        }
        let reserved = SpaceSlot::new(Registration::Reserved(None));
        let slot = Arc::new(SpaceMutex::new(reserved));
        let guard = slot.clone().try_lock_owned().unwrap();
        self.slots.insert(id, slot);
        Some(Lookup::Reserved(guard))
    }

    fn release(&mut self, owner: SpaceId) {
        *self.counts.get_mut(&owner).expect("reserved quota") -= 1;
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Parking {
    idle_ms: u64,
    sweep_ms: std::num::NonZeroU64,
}

/// Each pass takes a bounded slice of the index and skips busy writers.
fn sweep(registry: &Mutex<Registry>, idle_after: Duration) -> HostResult<usize> {
    use std::ops::Bound::{Excluded, Unbounded};
    let mut start = Unbounded;
    let mut parked = 0;
    let mut failure = None;
    loop {
        let batch: Vec<_> = registry
            .lock()
            .expect("directory registry")
            .open
            .range((start, Unbounded))
            .take(64)
            .map(|(&id, slot)| (id, slot.clone()))
            .collect();
        let Some(&(last, _)) = batch.last() else {
            break;
        };
        start = Excluded(last);
        for (id, slot) in batch {
            if let Ok(mut space) = slot.try_lock() {
                match space.park_idle(idle_after) {
                    Ok(false) => continue,
                    Ok(true) => parked += 1,
                    Err(error) => failure = Some(error),
                }
                registry
                    .lock()
                    .expect("directory registry")
                    .open
                    .remove(&id);
            }
        }
    }
    failure.map_or(Ok(parked), Err)
}

struct Sweeper {
    stop: mpsc::Sender<()>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Sweeper {
    fn start(root: &Path, registry: Arc<Mutex<Registry>>) -> HostResult<Self> {
        let settings: Parking = match fs::read(root.join("parking.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Parking {
                idle_ms: 30_000,
                sweep_ms: 1000.try_into()?,
            },
            Err(e) => return Err(e.into()),
        };
        let idle = Duration::from_millis(settings.idle_ms);
        let interval = Duration::from_millis(settings.sweep_ms.get());
        let (stop, receiver) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("directory-parking".into())
            .spawn(move || {
                while let Err(mpsc::RecvTimeoutError::Timeout) = receiver.recv_timeout(interval) {
                    if let Err(error) = sweep(&registry, idle) {
                        eprintln!("Directory parking failed: {error}");
                    }
                }
            })?;
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Sweeper {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Holds the deployment lock through reconciliation and the last writer.
/// An optional `parking.json` in the private directory sets `idle_ms` and
/// positive `sweep_ms` (defaults of 30 seconds and one second).
pub struct Directory {
    pub(crate) shared: Arc<Shared>,
}

impl Drop for Directory {
    fn drop(&mut self) {
        self.shared.stop.cancel();
    }
}

pub(crate) struct Shared {
    pub(super) homes: crate::exec_core::roots::Homes,
    pub(super) watchers: Mutex<super::routing::Watchers>,
    pub(super) authority: std::sync::RwLock<()>,
    pub(crate) revoked: Vec<commonfabric_core_identity::Revocation>,
    pub(super) effects: Arc<Effects>,
    pub(super) stop: tokio_util::sync::CancellationToken,
    pub(super) deliveries: Arc<tokio::sync::Semaphore>,
    pub(super) root: PathBuf,
    pub(super) policy: CreationPolicy,
    pub(super) previews: Mutex<space_instance::SenderQueueQuota>,
    pub(super) ingress: Mutex<BTreeMap<SpaceId, super::routing::Ingress>>,
    registry: Arc<Mutex<Registry>>,
    // Join the timer and close all stores before releasing the file lock.
    _sweeper: Sweeper,
    _lock: File,
}

pub(super) fn replace(path: &Path, bytes: &[u8]) -> HostResult<()> {
    persist(path, bytes)?.sync_all()?;
    Ok(())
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
    file.persist(path).map_err(|e| e.error)?;
    Ok(directory)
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
        let mut actions = std::collections::BTreeSet::new();
        for surface in &policy.reviewed_actions {
            if decode_hex::<32>(&surface.plan).is_none_or(|hash| hex(&hash) != surface.plan)
                || decode_hex::<32>(&surface.template)
                    .is_none_or(|hash| hex(&hash) != surface.template)
                || surface.action.is_empty()
                || surface.purpose.is_empty()
                || !actions.insert((&surface.plan, surface.verb))
                || surface.inputs.values().any(String::is_empty)
                || surface
                    .inputs
                    .values()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    != surface.inputs.len()
            {
                return Err("Invalid reviewed action".into());
            }
        }
        if policy
            .outcome_policies
            .keys()
            .any(|k| decode_hex::<32>(k).is_none())
        {
            return Err("Invalid outcome target".into());
        }
        if policy
            .creators
            .keys()
            .any(|did| crate::auth::parse_did(did).is_none())
        {
            return Err("Invalid creator DID".into());
        }
        fs::create_dir_all(path)?;
        let root = path.canonicalize()?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("writer.lock"))?;
        lock.try_lock()?;
        if root.join("data").try_exists()? && !root.join("records").try_exists()? {
            return Err("Missing directory records".into());
        }
        for name in ["records", "data", "restore"] {
            let dir = root.join(name);
            fs::create_dir_all(&dir)?;
            if !dir.symlink_metadata()?.is_dir() {
                return Err("Invalid directory layout".into());
            }
        }
        File::open(&root)?.sync_all()?;
        let mut registry = Registry::default();
        let mut records =
            fs::read_dir(root.join("records"))?.collect::<std::io::Result<Vec<_>>>()?;
        records.sort_unstable_by_key(|entry| entry.file_name());
        let mut slots = Vec::with_capacity(records.len());
        for entry in records {
            let name = entry.file_name();
            let name = name.to_str().ok_or("Invalid directory record")?;
            if name.starts_with(".tmp") {
                continue;
            }
            let id = decode_hex(name).ok_or("Invalid directory key")?;
            if !entry.file_type()?.is_file() {
                return Err("Invalid directory entry".into());
            }
            let record = serde_json::from_slice(&fs::read(entry.path())?)?;
            slots.push((id, SpaceSlot::new(record)));
        }

        let mut ingress = BTreeMap::new();
        let homes = crate::exec_core::roots::Homes::default();
        let resume = reconcile(&root, &policy, &effects, &mut slots, &homes)?;
        let mut revoked = Vec::new();
        for (id, mut slot) in slots {
            if let Registration::Active {
                owner, instance, ..
            } = slot.record
            {
                ingress.insert(
                    id,
                    slot.queue
                        .take()
                        .unwrap_or_else(|| super::routing::Ingress::new(instance, &policy)),
                );
                *registry.counts.entry(owner).or_default() += 1;
            }
            let journal = root.join("restore").join(hex(&id));
            if journal.try_exists()? {
                for bytes in read_restore(&journal)?.revocations {
                    let proof = commonfabric_core_identity::Revocation::decode(&bytes)?;
                    if proof.issuer.digest() != id {
                        return Err("Invalid revocation issuer".into());
                    }
                    revoked.push(proof);
                }
            }
            registry.slots.insert(id, Arc::new(SpaceMutex::new(slot)));
        }
        for entry in fs::read_dir(root.join("data"))? {
            let entry = entry?;
            if let Some(id) = entry.file_name().to_str().and_then(decode_hex)
                && !registry.slots.get(&id).is_some_and(|slot| {
                    matches!(slot.try_lock().unwrap().record, Registration::Active { .. })
                })
                && entry.file_type()?.is_dir()
            {
                remove_data(&root, id)?;
            }
        }
        let registry = Arc::new(Mutex::new(registry));
        let sweeper = Sweeper::start(&root, registry.clone())?;
        let shared = Arc::new(Shared {
            homes,
            watchers: Default::default(),
            authority: Default::default(),
            revoked,
            effects,
            stop: Default::default(),
            deliveries: Arc::new(tokio::sync::Semaphore::new(8)),
            previews: Mutex::new(super::routing::preview_quota(&policy)),
            root,
            policy,
            registry,
            ingress: Mutex::new(ingress),
            _sweeper: sweeper,
            _lock: lock,
        });
        for id in resume {
            let slot = shared.registry.lock().expect("directory registry").slots[&id].clone();
            let turn = Turn::new(id, slot.try_lock_owned().unwrap(), shared.registry.clone());
            shared.deliver(turn);
        }
        Ok(Self { shared })
    }

    /// Parks unsubscribed spaces that have been idle for at least `idle_after`.
    pub fn park_idle(&self, idle_after: Duration) -> HostResult<usize> {
        sweep(&self.shared.registry, idle_after)
    }

    /// Returns the number of published writers that have not parked.
    pub fn open_spaces(&self) -> usize {
        self.shared
            .registry
            .lock()
            .expect("directory registry")
            .open
            .len()
    }

    /// Verifies and publishes a signed genesis, including idempotent retries.
    pub fn create(&mut self, actor: PrincipalId, g: &Genesis) -> HostResult<CreateResult> {
        let id = g.space_id;
        let lookup = self
            .shared
            .registry
            .lock()
            .expect("directory registry")
            .lookup(id, true)
            .unwrap();
        let slot = match lookup {
            Lookup::Reserved(slot) => slot,
            Lookup::Existing(existing) => match existing.try_lock_owned() {
                Ok(slot) => slot,
                Err(_) => {
                    return Ok(CreateResult::Busy {
                        retry_after_ms: 1000,
                    });
                }
            },
        };
        self.shared
            .create(actor, g, Turn::new(id, slot, self.shared.registry.clone()))
    }
}

// Bound simultaneous SQLite writers and their sidecars. Contiguous sorted
// ranges and ordered joins select the same first failure on every startup.
// The caller publishes counts and removes orphans only after all workers exit.
fn reconcile(
    root: &Path,
    policy: &CreationPolicy,
    effects: &Effects,
    slots: &mut [(SpaceId, SpaceSlot)],
    homes: &crate::exec_core::roots::Homes,
) -> HostResult<Vec<SpaceId>> {
    let range = |chunk: &mut [(SpaceId, SpaceSlot)]| -> HostResult<Vec<SpaceId>> {
        let mut resume = Vec::new();
        for (id, slot) in chunk {
            if !matches!(slot.record, Registration::Active { .. }) {
                continue;
            }
            if let Some(live) = slot.open(root, policy, *id, effects)? {
                if matches!(slot.record,Registration::Active{owner,..} if owner==*id) {
                    homes.load(live.core.store(), *id)?;
                }
                if !live.core.store().revocations(PrincipalId(*id))?.is_empty() {
                    checkpoint(root, *id, live.core.store())?;
                }
                if live.application.pending {
                    resume.push(*id);
                }
                let mut q = super::routing::Ingress::new(live.instance, policy);
                q.refresh(&live);
                slot.queue = Some(q);
                live.park()?;
            } else {
                slot.record = Registration::Deleted;
                publish(root, *id, &slot.record)?.sync_all()?;
            }
        }
        Ok(resume)
    };
    let workers = thread::available_parallelism().map_or(1, |n| n.get().min(8));
    if slots.len() < 2 || workers == 1 {
        return range(slots);
    }
    let width = slots.len().div_ceil(workers);
    thread::scope(|scope| {
        let jobs = slots
            .chunks_mut(width)
            .map(|chunk| {
                thread::Builder::new()
                    .name("directory-reconcile".into())
                    .spawn_scoped(scope, move || range(chunk))
            })
            .collect::<std::io::Result<Vec<_>>>()?;
        let mut resume = Vec::new();
        for job in jobs {
            resume.extend(
                job.join()
                    .map_err(|_| "Directory reconciliation failed")??,
            );
        }
        Ok(resume)
    })
}

pub(super) fn checkpoint(root: &Path, id: SpaceId, store: &Store) -> HostResult<()> {
    let path = root.join("restore").join(hex(&id));
    let mut state = if path.try_exists()? {
        read_restore(&path)?
    } else {
        Restore::default()
    };
    state.authority = store.authority_records()?;
    for proof in store.revocations(PrincipalId(id))? {
        let bytes = proof.encode()?;
        if !state.revocations.contains(&bytes) {
            state.revocations.push(bytes);
        }
    }
    replace(&path, &serde_json::to_vec(&state)?)
}

fn publish(root: &Path, id: SpaceId, record: &Registration) -> HostResult<File> {
    persist(
        &root.join("records").join(hex(&id)),
        &serde_json::to_vec(record)?,
    )
}

fn remove_data(root: &Path, id: SpaceId) -> HostResult<()> {
    fs::remove_dir_all(root.join("data").join(hex(&id)))?;
    File::open(root.join("data"))?.sync_all()?;
    Ok(())
}

impl SpaceSlot {
    fn open(
        &self,
        root: &Path,
        policy: &CreationPolicy,
        id: SpaceId,
        effects: &Effects,
    ) -> HostResult<Option<Live>> {
        let (instance, generation) = match self.record {
            Registration::Active {
                instance,
                generation,
                ..
            } => (instance, generation),
            Registration::Deleted => return Ok(None),
            Registration::Fenced | Registration::Reserved(_) => {
                return Err("Space needs recovery".into());
            }
        };
        let path = root.join("data").join(hex(&id));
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

        let journal = root.join("restore").join(hex(&id));
        let Restore {
            authority: records,
            ingress,
            ..
        } = read_restore(&journal)?;
        commonfabric_core_store::events::IngressReservations::open(
            &mut store,
            1.try_into().unwrap(),
            ingress,
            |bound| record_bound(&file, bound),
        )?;
        let current = store.authority_records()?;
        if current.len() < records.len() {
            store.restore_authority(&records)?;
        } else if !current.starts_with(&records) || records.is_empty() {
            return Err("Conflicting restore journal".into());
        } else if current.len() > records.len() {
            checkpoint(root, id, &store)?;
        }
        let mut application = super::application::Worker::new(&mut store, policy)?;
        if !effects.specs().is_empty() {
            let dispatcher = OutboxDispatcher::open(store, effects.specs().clone())?;
            application.pending = !dispatcher.outbox().ready()?.is_empty()
                || !reader
                    .read(commonfabric_core_store::events::pending_internal)?
                    .is_empty();
            store = dispatcher.into_store();
        }
        let mut core = SpaceInstance::open(store, policy.sender_role)?;
        policy.configure(&mut core);
        if core.space_id() != id {
            return Err("Space identifier mismatch".into());
        }

        if core.deleted() {
            return Ok(None);
        }
        let mut live = Live::new(core, application, reader, instance, generation);
        live.position = live
            .core
            .store()
            .reader()?
            .read(|s| Ok(s.image_positions()?.space_position + 1))?;
        Ok(Some(live))
    }

    pub(super) fn wake(&mut self, directory: &Shared, id: SpaceId) -> HostResult<()> {
        if self.live.is_none() {
            self.live = self
                .open(&directory.root, &directory.policy, id, &directory.effects)?
                .map(Box::new);
        }
        Ok(())
    }
}

impl Shared {
    pub(crate) async fn turn(&self, id: SpaceId, create: bool) -> Option<Turn> {
        loop {
            let lookup = self
                .registry
                .lock()
                .expect("directory registry")
                .lookup(id, create)?;
            let slot = match lookup {
                Lookup::Reserved(slot) => slot,
                Lookup::Existing(slot) => {
                    let guard = slot.lock_owned().await;
                    // An unpublished creator released the ID while we queued.
                    if matches!(guard.record, Registration::Reserved(_)) {
                        continue;
                    }
                    guard
                }
            };
            return Some(Turn::new(id, slot, self.registry.clone()));
        }
    }

    pub(super) fn data(&self, id: SpaceId) -> PathBuf {
        self.root.join("data").join(hex(&id))
    }

    pub(super) fn delete(&self, id: SpaceId, slot: &mut SpaceSlot) -> HostResult<()> {
        let Registration::Active { owner, .. } = slot.record else {
            return Err("Missing active registration".into());
        };
        slot.fence();
        publish(&self.root, id, &Registration::Deleted)?.sync_all()?;
        slot.record = Registration::Deleted;
        self.registry
            .lock()
            .expect("directory registry")
            .release(owner);
        remove_data(&self.root, id)
    }

    /// Verifies even a retry before comparing the signed statement. ML-DSA
    /// can produce several valid proofs for the same immutable statement.
    pub(super) fn create(
        &self,
        actor: PrincipalId,
        g: &Genesis,
        mut turn: Turn,
    ) -> HostResult<CreateResult> {
        use CreateResult::*;
        let id = g.space_id;
        let bytes = g.signing_bytes();
        if g.first_owner != actor.0
            || verify_principal_signature(&did(&id), &bytes, &g.signature).is_err()
        {
            return Ok(Refused);
        }
        let digest = content_hash(&bytes);
        let slot = &mut turn.slot;
        if !matches!(slot.record, Registration::Reserved(None)) {
            return slot.retry(id, digest);
        }
        let Some(&limit) = self.policy.creators.get(&did(&actor.0)) else {
            return Ok(Refused);
        };
        {
            let mut registry = self.registry.lock().expect("directory registry");
            let count = registry.counts.entry(actor.0).or_default();
            if *count >= limit {
                return Ok(Refused);
            }
            *count += 1;
            slot.record = Registration::Reserved(Some(actor.0));
        }
        let Some((record, live)) = self.initialize(actor, g, digest)? else {
            return Ok(Refused);
        };
        let directory = match publish(&self.root, id, &record) {
            Ok(directory) => directory,
            Err(error) => {
                drop(live);
                remove_data(&self.root, id)?;
                return Err(error);
            }
        };
        slot.fence();
        directory.sync_all()?;
        let mut q = super::routing::Ingress::new(live.instance, &self.policy);
        q.refresh(&live);
        self.ingress.lock().unwrap().insert(id, q);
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
    ) -> HostResult<Option<(Registration, Live)>> {
        let id = g.space_id;
        let Ok(created_at_ms) = i64::try_from(g.created_at_ms) else {
            return Ok(None);
        };
        let path = self.data(id);
        if path.try_exists()? {
            remove_data(&self.root, id)?;
        }
        fs::create_dir(&path)?;
        let mut store = Store::open(path.join("space.sqlite"))?;
        let instance = *space_instance(&store)?.as_bytes();

        let reader = store.reader()?;
        let application = super::application::Worker::new(&mut store, &self.policy)?;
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
        self.policy.configure(&mut core);
        checkpoint(&self.root, id, core.store())?;
        let generation = core
            .space(actor)
            .map_err(|_| "Genesis owner unavailable")?
            .generation;
        File::open(&path)?.sync_all()?;
        File::open(self.root.join("data"))?.sync_all()?;
        Ok(Some((
            Registration::Active {
                owner: actor.0,
                genesis: digest,
                instance,
                generation,
            },
            Live::new(core, application, reader, instance, generation),
        )))
    }
}

impl Shared {
    pub(crate) fn bootstrap(
        &self,
        mut turn: Turn,
        peer: &super::Peer,
    ) -> Option<serde_json::Value> {
        turn.slot.wake(self, turn.id).ok()?;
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
        let view = crate::http::root_view(&installed.plan)
            .or_else(|| installed.plan.interface.outputs.keys().next().copied())?;
        peer.ids.lock().unwrap().sent(turn.id, *root.id.as_bytes());
        Some(serde_json::json!({"spaceId":hex(&turn.id),"instances":[{
            "instanceId":hex(root.id.as_bytes()),"planHash":hex(&installed.hash.0),"rootViewId":view.0
        }]}))
    }
}
