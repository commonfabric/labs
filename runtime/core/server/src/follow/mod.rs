//! The directory owns release consumers for resident spaces. Each consumer
//! reads one source snapshot and stages outside every destination writer.

mod carry;
mod compare;
mod event;
mod exchange;
pub(super) mod recompile;
mod stage;
pub(crate) use carry::Revisions;
pub(super) use carry::permits;

use super::{
    SpaceId,
    create::{Lease, Live, Shared, checkpoint},
};
use crate::{HostResult, compile::CompilePool, interconnect::GateRefusal, lifecycle::now};
use commonfabric_core_exec::space_instance::{
    PrincipalId,
    following::{self as api, Follow, Status},
};
use commonfabric_core_identity::{
    MlDsa65Did, SigningKey,
    releases::{Action, SignedStatement, Statement},
};
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{LineageId, PlanHash},
};
use commonfabric_core_store::{
    binding::StoredSourceBundle,
    space::follow::{FollowHistory, RecordedStatement},
};
use commonfabric_core_verify::InstalledPlan;
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use futures_util::stream::FuturesUnordered;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};
use tokio::sync::{Notify, Semaphore, mpsc, watch};

type Hash = [u8; 32];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    source: SpaceId,
    lineage: Hash,
    issuer: Hash,
}

impl From<&Follow> for Key {
    fn from(f: &Follow) -> Self {
        Self {
            source: f.target.source_space,
            lineage: f.target.lineage,
            issuer: f.origin.owner.0,
        }
    }
}

#[derive(Default)]
pub(crate) struct Service {
    runtime: OnceLock<Runtime>,
    mirrors: Mutex<BTreeMap<Key, Weak<Mirror>>>,
    proofs: Mutex<Proofs>,
    plans: Mutex<Cache<Hash, Arc<InstalledPlan>, 128>>,
    compared: compare::Compared,
    answers: recompile::Answers,
    /// Wakes tests after a compiler version or a recompiled plan is installed.
    #[cfg(test)]
    compiler_changed: Notify,
}

/// A parked destination keeps its follows. Pin proofs by the active
/// follow records across destinations, independently of resident mirrors.
#[derive(Default)]
struct Proofs {
    destinations: BTreeMap<SpaceId, BTreeSet<Key>>,
    active: BTreeMap<Key, (usize, Option<Vec<u8>>)>,
    inactive: Cache<Key, Vec<u8>, 4096>,
}

impl Proofs {
    fn valid(proof: &[u8]) -> bool {
        proof
            .get(32..40)
            .is_some_and(|bytes| u64::from_le_bytes(bytes.try_into().unwrap()) > now())
    }

    fn get(&mut self, key: &Key) -> Option<&Vec<u8>> {
        if let Some((_, entry)) = self.active.get_mut(key) {
            if entry.as_ref().is_some_and(|proof| !Self::valid(proof)) {
                *entry = None;
            }
            return entry.as_ref();
        }
        if self
            .inactive
            .get(key)
            .is_some_and(|proof| !Self::valid(proof))
        {
            self.inactive.remove(key);
        }
        self.inactive.get(key)
    }

    fn insert(&mut self, key: Key, proof: Vec<u8>) {
        if !Self::valid(&proof) {
            return;
        }
        if let Some((_, entry)) = self.active.get_mut(&key) {
            *entry = Some(proof);
        } else {
            self.inactive.insert(key, proof);
        }
    }

    fn update(&mut self, id: SpaceId, keys: &BTreeSet<Key>) {
        let previous = self.destinations.remove(&id).unwrap_or_default();
        for &key in keys.difference(&previous) {
            self.active
                .entry(key)
                .or_insert_with(|| (0, self.inactive.remove(&key)))
                .0 += 1;
        }
        for key in previous.difference(keys) {
            let (count, _) = self.active.get_mut(key).unwrap();
            *count -= 1;
            if *count == 0
                && let Some((_, Some(proof))) = self.active.remove(key)
            {
                self.insert(*key, proof);
            }
        }
        if !keys.is_empty() {
            self.destinations.insert(id, keys.clone());
        }
    }
}

struct Cache<K, V, const LIMIT: usize> {
    entries: BTreeMap<K, V>,
    order: std::collections::VecDeque<K>,
}

impl<K, V, const LIMIT: usize> Default for Cache<K, V, LIMIT> {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            order: Default::default(),
        }
    }
}

impl<K: Ord + Copy, V, const LIMIT: usize> Cache<K, V, LIMIT> {
    fn get(&self, key: &K) -> Option<&V> {
        self.entries.get(key)
    }
    fn remove(&mut self, key: &K) -> Option<V> {
        let value = self.entries.remove(key)?;
        self.order.retain(|k| k != key);
        Some(value)
    }
    fn insert(&mut self, key: K, value: V) {
        if self.entries.insert(key, value).is_none() {
            self.order.push_back(key);
            if self.order.len() > LIMIT {
                self.entries.remove(&self.order.pop_front().unwrap());
            }
        }
    }
}

struct Runtime {
    key: Arc<SigningKey>,
    host: Weak<Shared>,
    handle: tokio::runtime::Handle,
    config: exchange::Config,
    workers: Arc<Semaphore>,
    compiler: compare::Compiler,
}

struct Mirror {
    key: Key,
    spaces: Mutex<BTreeSet<SpaceId>>,
    changed: Notify,
    requested: std::sync::atomic::AtomicU64,
    completed: watch::Sender<Refreshed>,
    /// Takes a lease of each space with an occasion to look for a release,
    /// so that it does not park before the refresh. The consumer owns the
    /// leases, because nothing that a loaded space holds may keep it loaded.
    opened: mpsc::UnboundedSender<(SpaceId, Lease)>,
}

type Leases = BTreeMap<SpaceId, Lease>;

/// What one refresh did.
#[derive(Default)]
struct Refreshed {
    /// The last request that the refresh saw.
    ticket: u64,
    unfinished: BTreeMap<SpaceId, Unfinished>,
}

/// Why a refresh left a space's upgrades unfinished.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unfinished {
    /// The refresh failed, or the space was not open to it.
    Stopped,
    /// Another refresh goes on without an occasion.
    Continues,
}

pub(super) struct Subscription(Arc<Mirror>, SpaceId);

impl Drop for Subscription {
    fn drop(&mut self) {
        let mut spaces = self.0.spaces.lock().unwrap();
        spaces.remove(&self.1);
        if spaces.is_empty() {
            self.0.changed.notify_one();
        }
    }
}

impl Service {
    pub(crate) fn start(
        &self,
        shared: &Arc<Shared>,
        key: Arc<SigningKey>,
        compiler: Weak<CompilePool>,
    ) -> HostResult<()> {
        let config = exchange::Config::open(shared, key.clone())?;
        let runtime = Runtime {
            key,
            host: Arc::downgrade(shared),
            handle: tokio::runtime::Handle::current(),
            workers: Arc::new(Semaphore::new(config.workers)),
            config,
            compiler: compare::Compiler::new(compiler),
        };
        self.runtime
            .set(runtime)
            .map_err(|_| "Following already started".into())
    }

    fn runtime(&self) -> &Runtime {
        self.runtime.get().expect("signed directory")
    }

    /// No source or material I/O is needed to register an occasion.
    pub(super) fn watch(&self, live: &mut Live) -> HostResult<()> {
        let Some(rt) = self.runtime.get() else {
            return Ok(());
        };
        let Some(directory) = rt.host.upgrade() else {
            return Ok(());
        };
        let id = live.core.space_id();
        let host = rt.host.clone();
        live.core
            .set_reference_publisher(Arc::new(move |source, lineage, issuer| {
                let dir = host.upgrade()?;
                Some((
                    stage::publisher(&dir, source, lineage, issuer, Some(id))?,
                    now() as i64,
                ))
            }));
        let mut active = BTreeSet::new();
        let mut keys = BTreeSet::new();
        for f in live
            .core
            .store()
            .list_follows()?
            .iter()
            .filter(|f| f.status == Status::Active)
        {
            keys.insert(Key::from(f));
            active.insert(f.follow_id);
        }
        self.proofs.lock().unwrap().update(id, &keys);
        live.stages.retain(|id, _| active.contains(id));
        live.consumers.retain(|s| keys.remove(&s.0.key));
        let mut mirrors = self.mirrors.lock().unwrap();
        for key in keys {
            let entry = mirrors.entry(key).or_default();
            let mirror = entry.upgrade().unwrap_or_else(|| {
                let (opened, waiting) = mpsc::unbounded_channel();
                let m = Arc::new(Mirror {
                    key,
                    spaces: Default::default(),
                    changed: Notify::new(),
                    requested: Default::default(),
                    completed: Default::default(),
                    opened,
                });
                *entry = Arc::downgrade(&m);
                if !directory.stop.is_cancelled() {
                    directory
                        .tasks
                        .spawn_on(consume(rt.host.clone(), m.clone(), waiting), &rt.handle);
                }
                m
            });
            mirror.spaces.lock().unwrap().insert(id);
            live.consumers.push(Subscription(mirror, id));
        }
        for s in &live.consumers {
            // A stopped consumer drops the lease.
            let _ = s.0.opened.send((id, directory.lease(id)));
            s.0.changed.notify_one();
        }
        compare::start(&directory, live);
        Ok(())
    }

    pub(super) fn deleted(&self, id: SpaceId) {
        self.proofs.lock().unwrap().update(id, &BTreeSet::new());
    }

    pub(super) fn changed(&self, source: Hash) {
        let key = |b| Key {
            source,
            lineage: [b; 32],
            issuer: [b; 32],
        };
        for (_, weak) in self.mirrors.lock().unwrap().range(key(0)..=key(255)) {
            if let Some(m) = weak.upgrade() {
                m.changed.notify_one();
            }
        }
    }
}

async fn consume(
    host: Weak<Shared>,
    mirror: Arc<Mirror>,
    mut waiting: mpsc::UnboundedReceiver<(SpaceId, Lease)>,
) {
    let mut delay = Duration::MAX;
    let mut gated: FuturesUnordered<BoxFuture<'static, ()>> = FuturesUnordered::new();
    let mut open = Leases::new();
    loop {
        let Some(directory) = host.upgrade() else {
            return;
        };
        let stop = directory.stop.clone();
        drop(directory);
        tokio::select! {
            _=stop.cancelled()=>return,
            _=mirror.changed.notified()=>{},
            _=tokio::time::sleep(delay),if delay!=Duration::MAX=>{},
            _=gated.next(),if !gated.is_empty()=>{},
        }
        let Some(directory) = host.upgrade() else {
            return;
        };
        {
            let mut mirrors = directory.following.mirrors.lock().unwrap();
            if mirror.spaces.lock().unwrap().is_empty() {
                mirrors.remove(&mirror.key);
                // Nothing answers a later ticket.
                mirror.completed.send_replace(Refreshed {
                    ticket: u64::MAX,
                    ..Default::default()
                });
                return;
            }
        }
        let Ok(permit) = (tokio::select! {
            _=stop.cancelled()=>return,
            permit=directory.following.runtime().workers.clone().acquire_owned()=>permit
        }) else {
            return;
        };
        let ticket = mirror.requested.load(std::sync::atomic::Ordering::Acquire);
        let m = mirror.clone();
        while let Ok((id, lease)) = waiting.try_recv() {
            open.insert(id, lease);
        }
        let result = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            stage::refresh(&directory, &m, open)
        })
        .await;
        let again = match result {
            Ok(Ok(again)) => again,
            error => {
                let error = error.map(|result| result.err());
                crate::auth::log_error("Release refresh failed", format!("{error:?}"));
                let spaces = mirror.spaces.lock().unwrap();
                stage::Again {
                    delay: Duration::from_secs(2),
                    gated: vec![],
                    open: Leases::new(),
                    unfinished: spaces.iter().map(|&id| (id, Unfinished::Stopped)).collect(),
                }
            }
        };
        delay = again.delay;
        gated = again.gated.into_iter().collect();
        open = again.open;
        mirror.completed.send_replace(Refreshed {
            ticket,
            unfinished: again.unfinished,
        });
    }
}

pub(super) fn index(live: &Live) -> HostResult<Vec<super::Follow>> {
    Ok(live
        .core
        .store()
        .list_follows()?
        .iter()
        .filter(|f| f.status == Status::Active)
        .map(|f| super::Follow {
            source_space: f.target.source_space,
            lineage: LineageId(f.target.lineage),
            publisher: f.target.publisher.0,
        })
        .collect())
}

/// A crash can leave the database ahead of the last directory checkpoint.
pub(super) fn prefix(a: &FollowHistory, b: &FollowHistory) -> HostResult<bool> {
    let a = serde_json::to_value(a)?;
    let b = serde_json::to_value(b)?;
    Ok(a["origin"] == b["origin"]
        && b["changes"]
            .as_array()
            .ok_or("Missing history")?
            .starts_with(a["changes"].as_array().ok_or("Missing history")?))
}

impl Shared {
    pub(super) fn refresh_following(&self, live: &mut Live) -> HostResult<()> {
        let id = live.core.space_id();
        checkpoint(&self.space_root(id), id, live.core.store())?;
        self.catalog.replace_follows(id, &index(live)?)?;
        self.following.watch(live)
    }

    /// Wakes the followers of a publication and waits until each has the
    /// release it can install. `None` if the operator did not sign `body`.
    pub(crate) async fn wake_publication(
        self: &Arc<Self>,
        body: &[u8],
    ) -> HostResult<Option<Woken>> {
        let Ok((source, lineage)) = self.following.runtime().operator(body) else {
            return Ok(None);
        };
        let directory = self.clone();
        let ids = self
            .tasks
            .spawn_blocking(move || directory.catalog.followers(source, LineageId(lineage)))
            .await??;
        let deadline = tokio::time::Instant::now() + WAKE_LIMIT;
        let mut woken = Woken::default();
        for id in ids {
            if tokio::time::Instant::now() >= deadline {
                *woken.states.entry(UNFINISHED.into()).or_default() += 1;
                continue;
            }
            let follower = self.wake_follower(id, source, lineage, &mut woken.spaces);
            let state = tokio::select! {
                _ = self.stop.cancelled() => return Err("Directory stopped".into()),
                state = tokio::time::timeout_at(deadline, follower) => state,
            };
            let state = match state {
                Ok(Ok(Some(state))) => state,
                Ok(Ok(None)) => continue,
                Ok(Err(error)) => {
                    crate::auth::log_error("Follower did not open", error);
                    CLOSED.into()
                }
                Err(_) => UNFINISHED.into(),
            };
            *woken.states.entry(state).or_default() += 1;
        }
        Ok(Some(woken))
    }

    /// The state in which one follower's upgrades end, or `None` if the
    /// space follows the publication no more or is not on this host.
    async fn wake_follower(
        self: &Arc<Self>,
        id: SpaceId,
        source: Hash,
        lineage: Hash,
        woken: &mut usize,
    ) -> HostResult<Option<String>> {
        // The space stays loaded until its state is read.
        let _lease = self.lease(id);
        let directory = self.clone();
        let mut turn = match self.follower_turn(id).await {
            Ok(turn) => turn,
            Err(state) => return Ok(state),
        };
        let turn = self
            .tasks
            .spawn_blocking(move || turn.slot.wake(&directory, id).map(|()| turn))
            .await??;
        let Some(mirror) = turn.slot.live.as_ref().and_then(|live| {
            live.consumers
                .iter()
                .map(|Subscription(mirror, _)| mirror)
                .find(|m| m.key.source == source && m.key.lineage == lineage)
                .cloned()
        }) else {
            return Ok(None);
        };
        *woken += 1;
        let mut refreshed = mirror.completed.subscribe();
        let ticket = mirror
            .requested
            .fetch_add(1, std::sync::atomic::Ordering::Release)
            + 1;
        mirror.changed.notify_one();
        drop(turn);
        refreshed.wait_for(|r| r.ticket >= ticket).await?;
        let left = loop {
            let left = refreshed.borrow_and_update().unfinished.get(&id).copied();
            if left != Some(Unfinished::Continues) {
                break left;
            }
            refreshed.changed().await?;
        };
        let turn = match self.follower_turn(id).await {
            Ok(turn) => turn,
            Err(state) => return Ok(state),
        };
        // An error can fence the space after its refresh.
        let Some(live) = turn.slot.live.as_ref() else {
            return Ok(Some(CLOSED.into()));
        };
        let follow = live.core.store().list_follows()?.into_iter().find(|f| {
            f.status == Status::Active
                && f.target.source_space == source
                && f.target.lineage == lineage
        });
        Ok(follow.map(|f| match left {
            Some(_) => UNFINISHED.into(),
            None => api::State::of(&f, live.stages.get(&f.follow_id)).name(),
        }))
    }

    /// The turn of a follower, or its state if the gate refuses it. A closed
    /// follower looks for releases when it reopens. One that moved has no
    /// state here, because the host it moved to wakes it.
    async fn follower_turn(&self, id: SpaceId) -> Result<super::create::Turn, Option<String>> {
        self.turn(id).await.map_err(|refusal| {
            let moved = matches!(refusal, GateRefusal::GateClosed { current: None })
                && self.has_departed(id);
            (!moved).then(|| CLOSED.into())
        })
    }
}

/// The time in which an operator's wake answers. A client waits longer, so
/// it learns the state of an upgrade that takes more.
const WAKE_LIMIT: Duration = Duration::from_secs(240);
/// The state of a follower whose upgrades had not ended when the wake did.
const UNFINISHED: &str = "unfinished";
/// The state of a follower that this host could not open.
const CLOSED: &str = "closed";

/// What an operator's wake did. It names no space and no release.
#[derive(Default)]
pub(crate) struct Woken {
    /// How many spaces looked for a release.
    pub(crate) spaces: usize,
    /// How many followers ended in each state, by its name.
    pub(crate) states: BTreeMap<String, usize>,
}

impl Woken {
    /// Whether every follower runs the newest release it may install.
    pub(crate) fn complete(&self) -> bool {
        let current = api::State::Current.name();
        self.states.keys().all(|state| *state == current)
    }
}

#[cfg(test)]
mod proof_tests {
    use super::*;

    #[test]
    fn active_follows_share_a_proof_until_expiry_or_last_unfollow() {
        let key = |n: u32| Key {
            source: [1; 32],
            lineage: [2; 32],
            issuer: {
                let mut id = [0; 32];
                id[..4].copy_from_slice(&n.to_le_bytes());
                id
            },
        };
        let proof = |expires: u64| [[0; 32].as_slice(), &expires.to_le_bytes()].concat();
        let valid = proof(u64::MAX);
        let mut proofs = Proofs::default();
        proofs.insert(key(0), valid.clone());
        proofs.update([1; 32], &[key(0)].into());
        proofs.update([2; 32], &[key(0)].into());
        proofs.update([1; 32], &BTreeSet::new());
        proofs.insert(key(1), proof(0));
        for n in 2..4100 {
            proofs.insert(key(n), valid.clone());
        }
        assert_eq!(proofs.get(&key(0)), Some(&valid));
        assert!(proofs.get(&key(1)).is_none());
        assert!(proofs.get(&key(2)).is_none());
        proofs.update([2; 32], &BTreeSet::new());
        for n in 4100..8196 {
            proofs.insert(key(n), valid.clone());
        }
        assert!(proofs.get(&key(0)).is_none());
    }
}

#[cfg(test)]
#[tokio::test]
async fn an_operators_wake_reports_a_follower_the_gate_refuses() {
    use crate::interconnect::GateTable;

    let root = tempfile::tempdir().unwrap();
    let gate = Arc::new(GateTable::default());
    let directory =
        crate::directory::Directory::gated(root.path(), Default::default(), Some(gate.clone()))
            .unwrap();
    let id = [1; 32];
    let name = crate::auth::did(&id);
    gate.open(&name, 1);
    gate.seal(&name);
    let mut spaces = 0;
    let state = directory
        .shared
        .wake_follower(id, [2; 32], [3; 32], &mut spaces)
        .await
        .unwrap();
    assert_eq!((state.as_deref(), spaces), (Some(CLOSED), 0));
    let woken = Woken {
        spaces,
        states: [(CLOSED.into(), 1)].into(),
    };
    assert!(!woken.complete());
    assert!(Woken::default().complete());
    directory.shutdown().await;
}
