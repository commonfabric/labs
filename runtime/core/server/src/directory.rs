//! A directory entry holds the path and can reopen the space on first use.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    Failure, Program, Result, Store, ViewQuery, authenticated,
    session_role::Session,
    store::{ImageCandidate, wal},
    with_open_store,
};
use serde::Deserialize;
use tokio::{
    sync::{RwLock, Semaphore},
    task::JoinSet,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub spaces: Vec<String>,
    #[serde(default)]
    pub bindings: Vec<crate::binding::Spec>,
    #[serde(default)]
    pub rules: Vec<crate::rules::Rule>,
    #[serde(default = "default_idle_seconds")]
    pub idle_seconds: u64,
}

fn default_idle_seconds() -> u64 {
    60
}

impl Manifest {
    pub(crate) fn lock(path: &Path) -> std::io::Result<std::fs::File> {
        let file = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.join(".directory.lock"))?;
        file.try_lock().map_err(std::io::Error::from)?;
        Ok(file)
    }

    pub(crate) fn load(path: &Path) -> std::result::Result<Self, Box<dyn std::error::Error>> {
        let manifest: Self = serde_json::from_slice(&std::fs::read(path.join("spaces.json"))?)?;
        let mut seen = std::collections::BTreeSet::new();
        if manifest.spaces.is_empty() || manifest.idle_seconds == 0 {
            return Err("The directory needs named spaces and a positive idle time".into());
        }
        for name in &manifest.spaces {
            if !valid_name(name) || !seen.insert(name) {
                return Err("Directory space names must be unique lowercase slugs".into());
            }
        }
        let mut rules = std::collections::BTreeSet::new();
        if manifest.rules.len() > 256
            || !manifest.rules.iter().all(|rule| {
                rule.validate(&manifest.spaces)
                    && rule.digest().is_ok_and(|digest| rules.insert(digest))
            })
        {
            return Err("Invalid or duplicate public rule".into());
        }
        Ok(manifest)
    }
}

pub(super) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

struct Slot {
    open: Option<Store>,
    touched: Instant,
}

enum ViewStart<T, F> {
    Ready(T),
    Cold(ViewQuery, Option<String>, F),
}

static WAL_WORKERS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2)));

pub(crate) struct Space {
    path: PathBuf,
    programs: Arc<BTreeMap<String, Program>>,
    effect_fixture: Option<Arc<crate::effects::Fixture>>,
    rules: Arc<[crate::rules::Rule]>,
    public_changes: tokio::sync::broadcast::Sender<()>,
    changes: Mutex<BTreeMap<String, tokio::sync::broadcast::Sender<()>>>,
    slot: Mutex<Slot>,
    writer_open: AtomicBool,
    wal_pressure: AtomicBool,
    image_demand: Arc<tokio::sync::Mutex<()>>,
    wal_readers: Arc<RwLock<()>>,
}

impl Space {
    pub(crate) fn has_startup_program(&self, id: &str) -> bool {
        self.programs.contains_key(id)
    }

    /// Resolves the same numeric item alias published in the shell navigation.
    pub(crate) fn first_document_target(&self, path: &str) -> Option<(String, Option<String>)> {
        if let Some((alias, member)) = path.split_once('/') {
            if member.len() > 16 {
                return None;
            }
            let key = format!("[{member}]");
            if !crate::store::ItemKey::Number.valid(&key) {
                return None;
            }
            let (workload, _) = self
                .programs
                .iter()
                .find(|(_, program)| program.numeric_item_path.as_deref() == Some(alias))?;
            Some((workload.clone(), Some(key)))
        } else {
            crate::first_document_workload(path).map(|name| (name, None))
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn parked(path: PathBuf, programs: Arc<BTreeMap<String, Program>>) -> Self {
        Self::parked_with_effects(path, programs, None)
    }

    pub(crate) fn parked_with_effects(
        path: PathBuf,
        programs: Arc<BTreeMap<String, Program>>,
        effect_fixture: Option<Arc<crate::effects::Fixture>>,
    ) -> Self {
        Self {
            path,
            programs,
            effect_fixture,
            rules: Arc::new([]),
            public_changes: tokio::sync::broadcast::channel(64).0,
            changes: Mutex::new(BTreeMap::new()),
            writer_open: AtomicBool::new(false),
            wal_pressure: AtomicBool::new(false),
            image_demand: Arc::new(tokio::sync::Mutex::new(())),
            wal_readers: Arc::new(RwLock::new(())),
            slot: Mutex::new(Slot {
                open: None,
                touched: Instant::now(),
            }),
        }
    }

    pub(crate) fn with_rules(mut self, rules: Vec<crate::rules::Rule>) -> Self {
        self.rules = rules.into();
        self
    }

    pub(crate) fn observe_public_commits(&self) -> tokio::sync::broadcast::Receiver<()> {
        self.public_changes.subscribe()
    }

    pub(crate) fn observe_commits(&self, workload: &str) -> tokio::sync::broadcast::Receiver<()> {
        let mut sources = self.changes.lock().unwrap_or_else(|p| p.into_inner());
        sources.retain(|_, channel| channel.receiver_count() != 0);
        sources
            .entry(workload.to_owned())
            .or_insert_with(|| tokio::sync::broadcast::channel(64).0)
            .subscribe()
    }

    pub(crate) fn publish_durable_change(&self, change: &crate::store::Change) {
        if !change.scope.is_empty() {
            return;
        }
        let _ = self.public_changes.send(());
        if let Some(channel) = self
            .changes
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&change.workload)
        {
            let _ = channel.send(());
        }
    }

    pub(crate) fn with<T>(&self, run: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        let mut slot = self.slot.lock().unwrap_or_else(|p| p.into_inner());
        if slot.open.is_none() {
            let mut store = Store::open(&self.path, (*self.programs).clone())?;
            store.configure_effects(self.effect_fixture.clone());
            store.configure_rules(self.rules.clone());
            self.observe_wal_pressure(&store);
            slot.open = Some(store);
            self.writer_open.store(true, Ordering::Release);
        }
        let result = with_open_store(slot.open.as_mut().expect("opened the space"), run);
        slot.touched = Instant::now();
        result
    }

    pub(crate) fn observe_wal_pressure(&self, store: &Store) {
        match store.wal_pressure() {
            Ok(pressured) => self.wal_pressure.store(pressured, Ordering::Release),
            Err(error) => {
                self.wal_pressure.store(true, Ordering::Release);
                eprintln!("Unable to sample the compiled row WAL: {}", error.message);
            }
        }
    }

    pub(crate) async fn prepare_wal_turn(
        self: &Arc<Self>,
    ) -> Result<Option<tokio::sync::OwnedRwLockWriteGuard<()>>> {
        if !self.wal_pressure.load(Ordering::Acquire) {
            return Ok(None);
        }
        let backpressure = || {
            Failure::new(
                503,
                "The write log is busy. Retry after the current snapshot ends",
            )
        };
        // Wait before taking a shared writer worker. Keep new snapshots out until
        // the first resumed writer has had a chance to reuse the backfilled file.
        let gate = tokio::time::timeout(
            Duration::from_secs(2),
            self.wal_readers.clone().write_owned(),
        )
        .await
        .map_err(|_| backpressure())?;
        let worker = WAL_WORKERS
            .clone()
            .acquire_owned()
            .await
            .map_err(Failure::internal)?;
        let space = self.clone();
        tokio::task::spawn_blocking(move || {
            let _worker = worker;
            let _writer = space
                .slot
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            let path = space.path.canonicalize().map_err(Failure::internal)?;
            if !wal::passive(&path)?.complete() {
                return Err(backpressure());
            }
            Ok(Some(gate))
        })
        .await
        .map_err(Failure::internal)?
    }

    #[cfg(test)]
    pub(crate) fn with_wal_snapshot<T>(&self, read: impl FnOnce() -> T) -> T {
        let _snapshot = self.wal_readers.blocking_read();
        read()
    }

    /// Warm reads use one task. On a cold established partition, release the
    /// writer before loading column arrays under a read-only SQLite snapshot.
    pub(crate) async fn with_view<T, F>(
        self: &Arc<Self>,
        query: ViewQuery,
        token: Option<String>,
        read: F,
    ) -> Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&mut Store, &Session, Option<ImageCandidate>) -> Result<T> + Send + 'static,
    {
        static READERS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(4)));
        let space = self.clone();
        let initial = tokio::task::spawn_blocking(move || {
            space.with(|store| {
                let actor = authenticated(store, token.as_deref())?;
                if store
                    .demand_view_image(&query.workload, &actor, query.instance)?
                    .is_some()
                {
                    Ok(ViewStart::Cold(query, token, read))
                } else {
                    Ok(ViewStart::Ready(read(store, &actor, None)?))
                }
            })
        })
        .await
        .map_err(Failure::internal)??;
        let (query, token, read) = match initial {
            ViewStart::Ready(output) => return Ok(output),
            ViewStart::Cold(query, token, read) => (query, token, read),
        };
        let gate = self.image_demand.clone().lock_owned().await;
        let space = self.clone();
        let (gate, demand, token) = tokio::task::spawn_blocking(move || {
            let demand = space.with(|store| {
                let actor = authenticated(store, token.as_deref())?;
                store.demand_view_image(&query.workload, &actor, query.instance)
            })?;
            Ok::<_, Failure>((gate, demand, token))
        })
        .await
        .map_err(Failure::internal)??;

        let (gate, candidate) = if let Some(demand) = demand {
            let (snapshot, permit) = self.snapshot_permits(READERS.clone()).await?;
            let path = self.path.clone();
            tokio::task::spawn_blocking(move || {
                let _snapshot = snapshot;
                let _permit = permit;
                (gate, demand.load(&path).ok().flatten())
            })
            .await
            .map_err(Failure::internal)?
        } else {
            (gate, None)
        };
        let space = self.clone();
        tokio::task::spawn_blocking(move || {
            let _gate = gate;
            space.with(|store| {
                let actor = authenticated(store, token.as_deref())?;
                read(store, &actor, candidate)
            })
        })
        .await
        .map_err(Failure::internal)?
    }

    pub(crate) async fn wal_snapshot(&self) -> tokio::sync::OwnedRwLockReadGuard<()> {
        self.wal_readers.clone().read_owned().await
    }

    async fn snapshot_permits(
        &self,
        readers: Arc<Semaphore>,
    ) -> Result<(
        tokio::sync::OwnedRwLockReadGuard<()>,
        tokio::sync::OwnedSemaphorePermit,
    )> {
        // Wait for this space's WAL without occupying a shared reader slot.
        let snapshot = self.wal_snapshot().await;
        let permit = readers.acquire_owned().await.map_err(Failure::internal)?;
        Ok((snapshot, permit))
    }

    pub(crate) fn view_cache_metrics(&self) -> Result<Option<serde_json::Value>> {
        let slot = self.slot.lock().map_err(Failure::internal)?;
        Ok(slot.open.as_ref().map(Store::view_cache_metrics))
    }

    fn park_if_idle(&self, idle: Option<Duration>) -> bool {
        if let Ok(_image) = self.image_demand.try_lock()
            && let Ok(mut slot) = self.slot.try_lock()
            && let Some(store) = slot.open.as_ref()
        {
            store.expire_parked_views();
            if idle.is_some_and(|limit| slot.touched.elapsed() >= limit)
                && !store.has_shared_view_consumers()
            {
                slot.open.take();
                self.writer_open.store(false, Ordering::Release);
                return true;
            }
        }
        false
    }

    fn maintenance_path(
        &self,
        park: bool,
        idle: Option<Duration>,
        parked_checkpoint: &mut bool,
    ) -> Result<Option<PathBuf>> {
        if park && self.park_if_idle(idle) {
            *parked_checkpoint = true;
        }
        if !*parked_checkpoint && !self.writer_open.load(Ordering::Acquire) {
            return Ok(None);
        }
        let path = self.path.canonicalize().map_err(Failure::internal)?;
        Ok((*parked_checkpoint || wal::above_threshold(&path)?).then_some(path))
    }

    async fn checkpoint(
        &self,
        path: PathBuf,
        parked: bool,
        workers: Arc<Semaphore>,
    ) -> Result<bool> {
        // Wait for this space's snapshots without occupying a maintenance worker.
        let gate = self.wal_readers.clone().write_owned().await;
        let permit = workers.acquire_owned().await.map_err(Failure::internal)?;
        tokio::task::spawn_blocking(move || {
            let _gate = gate;
            let _permit = permit;
            if parked {
                Ok(!wal::passive(&path)?.complete())
            } else {
                wal::backfill_for_reuse(&path)?;
                Ok(false)
            }
        })
        .await
        .map_err(Failure::internal)?
    }
}

pub(crate) async fn sweep(spaces: Vec<Arc<Space>>, idle: Option<Duration>) {
    let spaces = Arc::new(spaces);
    let workers = WAL_WORKERS.clone();
    let mut active = JoinSet::<Result<bool>>::new();
    let mut indexes = HashMap::<tokio::task::Id, usize>::new();
    let mut in_flight = vec![false; spaces.len()];
    let mut parked_checkpoints = vec![false; spaces.len()];
    let idle_period = idle
        .unwrap_or(Duration::from_secs(5))
        .min(Duration::from_secs(5));
    let mut last_park = Instant::now();
    loop {
        tokio::time::sleep(wal::CHECK_INTERVAL).await;
        while let Some(outcome) = active.try_join_next_with_id() {
            match outcome {
                Ok((id, result)) => {
                    let index = indexes.remove(&id).expect("queued checkpoint");
                    in_flight[index] = false;
                    match result {
                        Ok(pending) => parked_checkpoints[index] = pending,
                        Err(error) => {
                            eprintln!("Unable to checkpoint compiled row space: {}", error.message)
                        }
                    }
                }
                Err(error) => {
                    let index = indexes.remove(&error.id()).expect("queued checkpoint");
                    in_flight[index] = false;
                    Failure::internal(error);
                }
            }
        }
        let park = last_park.elapsed() >= idle_period;
        if park {
            last_park = Instant::now();
        }
        let entries = spaces.clone();
        let busy = in_flight.clone();
        let mut pending = parked_checkpoints.clone();
        let scan = tokio::task::spawn_blocking(move || {
            let mut ready = Vec::new();
            for (index, entry) in entries.iter().enumerate() {
                if busy[index] {
                    continue;
                }
                let parked = &mut pending[index];
                match entry.maintenance_path(park, idle, parked) {
                    Ok(Some(path)) => ready.push((index, path, *parked)),
                    Ok(None) => {}
                    Err(error) => {
                        eprintln!("Unable to maintain compiled row space: {}", error.message)
                    }
                }
            }
            (ready, pending)
        })
        .await;
        match scan {
            Ok((ready, pending)) => {
                parked_checkpoints = pending;
                for (index, path, parked) in ready {
                    in_flight[index] = true;
                    let space = spaces[index].clone();
                    let workers = workers.clone();
                    let task =
                        active.spawn(async move { space.checkpoint(path, parked, workers).await });
                    indexes.insert(task.id(), index);
                }
            }
            Err(error) => {
                Failure::internal(error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Change;
    use tokio::sync::broadcast::error::TryRecvError;

    #[tokio::test(flavor = "multi_thread")]
    async fn park_retries_a_partial_checkpoint_before_the_next_open() {
        use rusqlite::{Connection, OpenFlags};
        let directory = std::env::temp_dir().join(format!("row-wal-park-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("rows.sqlite");
        {
            let space = Space::parked(path.clone(), Arc::new(BTreeMap::new()));
            let (_, first) = space.with(|store| store.register()).unwrap();
            let mut reader =
                Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
            reader.busy_timeout(Duration::from_secs(5)).unwrap();
            let pin = reader.transaction().unwrap();
            let count: u64 = pin
                .query_row("SELECT count(*) FROM sessions", [], |row| row.get(0))
                .unwrap();
            assert_eq!(count, 1);
            let (_, second) = space.with(|store| store.register()).unwrap();
            assert!(!wal::above_threshold(&path).unwrap());

            let mut pending = false;
            let workers = Arc::new(Semaphore::new(1));
            let file = space
                .maintenance_path(true, Some(Duration::ZERO), &mut pending)
                .unwrap()
                .unwrap();
            pending = space
                .checkpoint(file, pending, workers.clone())
                .await
                .unwrap();
            assert!(pending, "the reader still pins older frames");
            assert!(!space.writer_open.load(Ordering::Acquire));
            assert!(space.slot.lock().unwrap().open.is_none());
            assert_eq!(
                pin.query_row("SELECT count(*) FROM sessions", [], |row| row
                    .get::<_, u64>(0))
                    .unwrap(),
                1
            );

            pin.commit().unwrap();
            drop(reader);
            let file = space
                .maintenance_path(false, None, &mut pending)
                .unwrap()
                .unwrap();
            assert!(!space.checkpoint(file, pending, workers).await.unwrap());
            assert!(!space.writer_open.load(Ordering::Acquire));
            assert!(wal::passive(&path).unwrap().complete());
            space
                .with(|store| {
                    assert!(store.principal(Some(&first))?.is_some());
                    assert!(store.principal(Some(&second))?.is_some());
                    Ok(())
                })
                .unwrap();
        }
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn checkpoint_gate_delays_cold_snapshots_but_not_writer_admission() {
        let directory = std::env::temp_dir().join(format!("row-wal-gate-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let space = Arc::new(Space::parked(
            directory.join("rows.sqlite"),
            Arc::new(BTreeMap::new()),
        ));
        let gate = space.wal_readers.blocking_write();
        let (entered, reader) = std::sync::mpsc::channel();
        let cold = space.clone();
        let read = std::thread::spawn(move || {
            cold.with_wal_snapshot(|| entered.send(()).unwrap());
        });
        let (written, writer) = std::sync::mpsc::channel();
        let durable = space.clone();
        let write = std::thread::spawn(move || {
            written
                .send(durable.with(|store| store.register()))
                .unwrap();
        });
        let result = writer.recv_timeout(Duration::from_secs(5));
        let reader_was_waiting = reader.try_recv().is_err();
        drop(gate);
        read.join().unwrap();
        write.join().unwrap();
        assert!(result.unwrap().is_ok());
        assert!(reader_was_waiting);
        assert!(reader.try_recv().is_ok());
        drop(space);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn a_blocked_space_does_not_take_a_shared_reader_permit() {
        use std::{
            future::{Future, poll_fn},
            task::Poll,
        };

        let noisy = Space::parked(PathBuf::from("unused-noisy"), Arc::new(BTreeMap::new()));
        let quiet = Space::parked(PathBuf::from("unused-quiet"), Arc::new(BTreeMap::new()));
        let readers = Arc::new(Semaphore::new(1));
        let checkpoint = noisy.wal_readers.write().await;
        let mut blocked = std::pin::pin!(noisy.snapshot_permits(readers.clone()));
        poll_fn(|context| {
            assert!(blocked.as_mut().poll(context).is_pending());
            Poll::Ready(())
        })
        .await;
        let quiet_turn = tokio::time::timeout(
            Duration::from_secs(2),
            quiet.snapshot_permits(readers.clone()),
        )
        .await
        .expect("quiet reader acquired the shared worker")
        .unwrap();
        drop(quiet_turn);
        drop(checkpoint);
        assert!(blocked.await.is_ok());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_pinned_space_does_not_delay_parking_its_neighbor() {
        let directory =
            std::env::temp_dir().join(format!("row-wal-neighbors-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let programs = Arc::new(BTreeMap::new());
        let noisy = Arc::new(Space::parked(
            directory.join("noisy.sqlite"),
            programs.clone(),
        ));
        let quiet = Arc::new(Space::parked(directory.join("quiet.sqlite"), programs));
        let (token, other) = {
            let noisy = noisy.clone();
            let quiet = quiet.clone();
            tokio::task::spawn_blocking(move || {
                let (_, token) = noisy.with(|store| store.register()).unwrap();
                let (_, other) = quiet.with(|store| store.register()).unwrap();
                (token, other)
            })
            .await
            .unwrap()
        };

        let pin = noisy.wal_readers.read().await;
        let started = Instant::now();
        let sweep = tokio::spawn(sweep(
            vec![noisy.clone(), quiet.clone()],
            Some(Duration::ZERO),
        ));
        tokio::time::timeout(Duration::from_secs(3), async {
            while quiet.writer_open.load(Ordering::Acquire)
                || noisy.writer_open.load(Ordering::Acquire)
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("both writers parked while an older noisy snapshot remained pinned");
        eprintln!("Both neighboring writers parked in {:?}", started.elapsed());
        sweep.abort();
        assert!(sweep.await.unwrap_err().is_cancelled());
        // A blocking checkpoint may outlive the cancelled scheduling task.
        drop(quiet.wal_readers.write().await);
        drop(pin);

        tokio::task::spawn_blocking(move || {
            assert!(
                noisy
                    .with(|store| store.principal(Some(&token)))
                    .unwrap()
                    .is_some()
            );
            assert!(
                quiet
                    .with(|store| store.principal(Some(&other)))
                    .unwrap()
                    .is_some()
            );
        })
        .await
        .unwrap();
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn lag_is_specific_to_the_public_workload() {
        let space = Space::parked(PathBuf::from("unused"), Arc::new(BTreeMap::new()));
        let mut first = space.observe_commits("first");
        let mut second = space.observe_commits("second");
        for _ in 0..65 {
            space.publish_durable_change(&Change {
                workload: "first".into(),
                scope: "".into(),
            });
            space.publish_durable_change(&Change {
                workload: "second".into(),
                scope: "private".into(),
            });
        }
        assert_eq!(first.try_recv(), Err(TryRecvError::Lagged(1)));
        assert_eq!(second.try_recv(), Err(TryRecvError::Empty));
        space.publish_durable_change(&Change {
            workload: "second".into(),
            scope: "".into(),
        });
        assert_eq!(second.try_recv(), Ok(()));
    }
}
