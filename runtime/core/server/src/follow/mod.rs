//! The directory owns release consumers for resident spaces. Each consumer
//! reads one source snapshot and stages outside every destination writer.

mod carry;
mod compare;
mod event;
mod exchange;
mod stage;
pub(super) use carry::{permits, sink};

use super::{
    SpaceId,
    create::{Live, Shared, checkpoint},
};
use crate::{HostResult, lifecycle::now};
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
use commonfabric_core_store::space::follow::{FollowHistory, RecordedStatement};
use commonfabric_core_verify::InstalledPlan;
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use futures_util::stream::FuturesUnordered;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, OnceLock, Weak},
    time::Duration,
};
use tokio::sync::{Notify, Semaphore, watch};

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
    compiler: compare::Pool,
}

struct Mirror {
    key: Key,
    spaces: Mutex<BTreeSet<SpaceId>>,
    changed: Notify,
    requested: std::sync::atomic::AtomicU64,
    completed: watch::Sender<u64>,
    /// The revision last given to a comparison of its source, by space.
    compared: Mutex<BTreeMap<SpaceId, u64>>,
}

pub(super) struct Subscription(Arc<Mirror>, SpaceId);

impl Drop for Subscription {
    fn drop(&mut self) {
        self.0.compared.lock().unwrap().remove(&self.1);
        let mut spaces = self.0.spaces.lock().unwrap();
        spaces.remove(&self.1);
        if spaces.is_empty() {
            self.0.changed.notify_one();
        }
    }
}

impl Service {
    /// Without a compiler, releases are installed and never compared with
    /// their source.
    pub(crate) fn start(
        &self,
        shared: &Arc<Shared>,
        key: Arc<SigningKey>,
        compiler: compare::Pool,
    ) -> HostResult<()> {
        let config = exchange::Config::open(shared, key.clone())?;
        let runtime = Runtime {
            key,
            host: Arc::downgrade(shared),
            handle: tokio::runtime::Handle::current(),
            workers: Arc::new(Semaphore::new(config.workers)),
            config,
            compiler,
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
                let m = Arc::new(Mirror {
                    key,
                    spaces: Default::default(),
                    changed: Notify::new(),
                    requested: Default::default(),
                    completed: watch::channel(0).0,
                    compared: Default::default(),
                });
                *entry = Arc::downgrade(&m);
                if !directory.stop.is_cancelled() {
                    directory
                        .tasks
                        .spawn_on(consume(rt.host.clone(), m.clone()), &rt.handle);
                }
                m
            });
            mirror.spaces.lock().unwrap().insert(id);
            live.consumers.push(Subscription(mirror, id));
        }
        for s in &live.consumers {
            s.0.changed.notify_one();
        }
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

async fn consume(host: Weak<Shared>, mirror: Arc<Mirror>) {
    let mut delay = Duration::MAX;
    let mut gated: FuturesUnordered<BoxFuture<'static, ()>> = FuturesUnordered::new();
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
        let dir = directory.clone();
        (delay, gated) = match tokio::task::spawn_blocking(move || {
            let _permit = permit;
            stage::refresh(&dir, &m)
        })
        .await
        {
            Ok(Ok(again)) => {
                for release in again.uncompared {
                    directory
                        .tasks
                        .spawn(compare::run(directory.clone(), mirror.clone(), release));
                }
                (again.delay, again.gated.into_iter().collect())
            }
            error => {
                let error = error.map(|result| result.err());
                crate::auth::log_error("Release refresh failed", format!("{error:?}"));
                (Duration::from_secs(2), FuturesUnordered::new())
            }
        };
        drop(directory);
        mirror.completed.send_replace(ticket);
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

    pub(crate) async fn wake_publication(self: &Arc<Self>, body: &[u8]) -> HostResult<usize> {
        let (source, lineage) = self.following.runtime().operator(body)?;
        let directory = self.clone();
        let ids = self
            .tasks
            .spawn_blocking(move || directory.catalog.followers(source, LineageId(lineage)))
            .await??;
        let mut count = 0;
        for id in ids {
            let turn = tokio::select! {
                _ = self.stop.cancelled() => return Err("Directory stopped".into()),
                turn = self.turn(id) => turn,
            };
            // A follower the gate refuses looks for releases when it reopens.
            let Ok(mut turn) = turn else {
                continue;
            };
            let directory = self.clone();
            let waits = self
                .tasks
                .spawn_blocking(move || {
                    turn.slot.wake(&directory, id)?;
                    let mut waits = vec![];
                    if let Some(live) = turn.slot.live.as_ref() {
                        for Subscription(m, _) in &live.consumers {
                            if m.key.source == source && m.key.lineage == lineage {
                                let ticket = m
                                    .requested
                                    .fetch_add(1, std::sync::atomic::Ordering::Release)
                                    + 1;
                                waits.push((m.completed.subscribe(), ticket));
                                m.changed.notify_one();
                            }
                        }
                    }
                    HostResult::Ok(waits)
                })
                .await??;
            if !waits.is_empty() {
                count += 1;
            }
            for (mut wait, ticket) in waits {
                tokio::select! {
                    _=self.stop.cancelled()=>return Err("Directory stopped".into()),
                    result=wait.wait_for(|n| *n >= ticket)=>{ result?; }
                }
            }
        }
        Ok(count)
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
