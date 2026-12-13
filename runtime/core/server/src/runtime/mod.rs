//! Multiplexes open and parked spaces over fixed worker and reader pools.
//! An active lane owns its writer through sync. Readers pin the last
//! published root independently of the writer's next transaction.

#![cfg(not(target_arch = "wasm32"))]

mod backend;
pub(crate) mod browser;
mod turn;
use backend::Backend;

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle, ThreadId},
    time::{Duration, SystemTime},
};

use commonfabric_core_store::park::ParkSchedule;

use crate::{
    HostResult,
    directory::{SpaceDirectory, SpaceId},
    queue::Limits,
};

pub use browser::EffectWriter;
pub use turn::{Core, Event, Receipt};

/// A queued operation's single completion, including wake and storage errors.
pub type Reply<T> = Receiver<HostResult<T>>;

type Finish = Box<dyn FnOnce() + Send>;
type Read<R> = Box<dyn FnOnce(HostResult<&R>) -> Finish + Send>;

enum ReadTask<R> {
    Pinned(SpaceId, Arc<R>, Read<R>),
    Lookup(Finish),
}

enum Request {
    Event(Box<Event>, Sender<HostResult<Receipt>>),
    Due(SystemTime),
}

/// State retained only during work or while a space is open.
struct Lane<R, L> {
    live: Option<L>,
    service: bool,
    park: bool,
    idle_at: Option<SystemTime>,
    root: Option<Arc<R>>,
    active: bool,
    cache_owner: Option<usize>,
    pending: VecDeque<Request>,
    bytes: usize,
    waiting: Vec<Read<R>>,
    readers: usize,
}

impl<R, L> Default for Lane<R, L> {
    fn default() -> Self {
        Self {
            live: None,
            service: false,
            park: false,
            idle_at: None,
            root: None,
            active: false,
            cache_owner: None,
            pending: VecDeque::new(),
            bytes: 0,
            waiting: Vec::new(),
            readers: 0,
        }
    }
}

impl<R, L> Lane<R, L> {
    fn has_work(&self) -> bool {
        self.service || self.park || !self.pending.is_empty() || !self.waiting.is_empty()
    }

    /// Takes one FIFO prefix. A scheduled activation occupies a turn of its own.
    fn take(&mut self, limits: &Limits) -> Turn {
        if self.root.is_none() {
            return Turn::Wake;
        }
        if let Some(Request::Due(at)) = self.pending.front() {
            let at = *at;
            self.pending.pop_front();
            return Turn::Due(at);
        }
        if std::mem::take(&mut self.service) {
            return Turn::Service;
        }
        let mut events = Vec::new();
        let mut replies = Vec::new();
        let mut bytes = limits.max_batch_bytes.min(limits.max_sequencer_bytes);
        let mut fuel = limits.max_batch_fuel;
        while let Some(Request::Event(event, _)) = self.pending.front() {
            if events.len() == limits.max_batch_events
                || event.bytes() > bytes
                || event.fuel.get() > fuel
            {
                break;
            }
            bytes -= event.bytes();
            self.bytes -= event.bytes();
            fuel -= event.fuel.get();
            let Some(Request::Event(event, reply)) = self.pending.pop_front() else {
                unreachable!()
            };
            events.push(*event);
            replies.push(reply);
        }
        Turn::Batch(events, replies)
    }
}

enum Turn {
    Service,
    Wake,
    Due(SystemTime),
    Batch(Vec<Event>, Vec<Sender<HostResult<Receipt>>>),
}

/// The lane stays active from dequeue through publication, bounding the
/// sync FIFO to one job per registered space even when every disk stalls.
struct Job<R, L> {
    record: crate::directory::Record,
    live: Option<L>,
    root: Option<Arc<R>>,
    turn: Turn,
}

struct State<R, L> {
    syncing: VecDeque<Job<R, L>>,
    marking: BTreeMap<PathBuf, Vec<Job<R, L>>>,
    marked: VecDeque<Job<R, L>>,
    draining: bool,
    idle_at: BTreeSet<(SystemTime, SpaceId)>,
    directory: SpaceDirectory,
    lanes: BTreeMap<SpaceId, Lane<R, L>>,
    ready: VecDeque<SpaceId>,
    reads: VecDeque<ReadTask<R>>,
    stopping: bool,
}

struct Shared<C: Backend> {
    state: Mutex<State<C::Root, C::Writer>>,
    core: C,
    limits: Limits,
    sync: Condvar,
    work: Condvar,
    read: Condvar,
    timer: Condvar,
    idle: Condvar,
}

/// Owns the shared FIFO, its fixed thread pools and the deadline timer.
pub struct SpaceRuntime<C: Backend> {
    shared: Arc<Shared<C>>,
    workers: Vec<JoinHandle<()>>,
    sync_workers: Vec<JoinHandle<()>>,
    readers: Vec<JoinHandle<()>>,
    timer: Option<JoinHandle<()>>,
}

impl<C: Backend> SpaceRuntime<C> {
    /// Starts a bounded pool and arms the first deadline in the directory.
    pub fn start(
        directory: SpaceDirectory,
        core: C,
        limits: Limits,
        workers: usize,
        readers: usize,
    ) -> HostResult<Self> {
        Self::start_with_sync_workers(
            directory,
            core,
            limits,
            workers,
            readers,
            workers.clamp(2, 8),
        )
    }

    /// Configures the pool that runs synchronous store submissions.
    pub fn start_with_sync_workers(
        mut directory: SpaceDirectory,
        core: C,
        limits: Limits,
        workers: usize,
        readers: usize,
        sync_workers: usize,
    ) -> HostResult<Self> {
        if workers == 0
            || sync_workers == 0
            || readers == 0
            || limits.max_batch_events == 0
            || limits.max_batch_fuel == 0
            || limits.max_queued_requests == 0
            || limits.max_queue_bytes == 0
            || limits.max_batch_bytes.min(limits.max_sequencer_bytes) == 0
        {
            return Err("Invalid pool or queue limits".into());
        }
        for id in directory.restore()? {
            let mut record = directory.record(id);
            let mut live = Some(core.open(&record, &limits)?);
            let root = core.process(
                live.as_mut().unwrap(),
                &mut backend::Work {
                    id,
                    turn: &mut Turn::Wake,
                    root: None,
                    limits: &limits,
                    receipts: &mut Vec::new(),
                    record: &mut record,
                    worlds: &mut Default::default(),
                    more: &mut false,
                },
            )?;
            drop(root);
            let mut schedule = directory.schedule(id).unwrap().clone();
            schedule.next_due = record.next_due;
            core.park(&mut live, &schedule)?;
            record.open_mark = false;
            record.save()?;
            directory.publish(record);
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                directory,
                idle_at: BTreeSet::new(),
                lanes: BTreeMap::new(),
                ready: VecDeque::new(),
                syncing: VecDeque::new(),
                marking: BTreeMap::new(),
                marked: VecDeque::new(),
                draining: false,
                reads: VecDeque::new(),
                stopping: false,
            }),
            core,
            limits,
            work: Condvar::new(),
            sync: Condvar::new(),
            read: Condvar::new(),
            timer: Condvar::new(),
            idle: Condvar::new(),
        });
        let mut runtime = Self {
            shared: shared.clone(),
            workers: vec![],
            sync_workers: vec![],
            readers: vec![],
            timer: None,
        };
        for _ in 0..readers {
            let pool = shared.clone();
            runtime.readers.push(
                thread::Builder::new()
                    .name("row-reader".into())
                    .spawn(move || pool.reader())?,
            );
        }
        for index in 0..sync_workers {
            let pool = shared.clone();
            runtime.sync_workers.push(
                thread::Builder::new()
                    .name("row-sync".into())
                    .spawn(move || pool.sync_worker(index))?,
            );
        }
        for _ in 0..workers {
            let pool = shared.clone();
            runtime.workers.push(
                thread::Builder::new()
                    .name("row-worker".into())
                    .spawn(move || pool.worker())?,
            );
        }
        runtime.timer = Some(
            thread::Builder::new()
                .name("row-timer".into())
                .spawn(move || shared.timer())?,
        );
        Ok(runtime)
    }

    /// Returns the live space worker identities independently of store checkpoint threads.
    pub fn workers(&self) -> impl Iterator<Item = ThreadId> + '_ {
        self.workers
            .iter()
            .filter(|w| !w.is_finished())
            .map(|w| w.thread().id())
    }

    /// Reports whether the space has published a root.
    pub fn is_open(&self, id: SpaceId) -> bool {
        self.shared
            .state
            .lock()
            .unwrap()
            .lanes
            .get(&id)
            .is_some_and(|l| l.root.is_some())
    }

    /// Installs current triggers for an idle space and rearms the timer.
    pub fn set_schedule(&self, id: SpaceId, schedule: ParkSchedule) -> HostResult<()> {
        let mut state = self.shared.state.lock().unwrap();
        if state
            .lanes
            .get(&id)
            .is_some_and(|l| l.active || l.has_work())
        {
            return Err("Space has work in progress".into());
        }
        state.directory.replace_schedule(id, schedule)?;
        self.shared.timer.notify_one();
        Ok(())
    }

    /// Coalesces session arrivals while a writer is running.
    pub(crate) fn notify(&self, id: SpaceId) {
        let mut state = self.shared.state.lock().unwrap();
        if let Some(lane) = state.lanes.get_mut(&id)
            && lane.root.is_some()
        {
            let enqueue = !lane.active && !lane.has_work();
            lane.service = true;
            if enqueue {
                self.shared.enqueue(&mut state, id);
            }
        }
    }

    /// Enqueues one bounded input. A full queue fails before admission.
    pub fn submit(&self, id: SpaceId, mut event: Event) -> HostResult<Reply<Receipt>>
    where
        C: Core,
    {
        backend::check(&self.shared.limits, &event)?;
        event.stamp(self.shared.core.now())?;
        let mut state = self.shared.state.lock().unwrap();
        let lane = self.shared.lane(&mut state, id)?;
        if lane.pending.len() >= self.shared.limits.max_queued_requests
            || event.bytes() > self.shared.limits.max_queue_bytes - lane.bytes
        {
            return Err("Space queue full".into());
        }
        let (sender, reply) = mpsc::channel();
        let enqueue = !lane.active && !lane.has_work();
        lane.bytes += event.bytes();
        lane.pending
            .push_back(Request::Event(Box::new(event), sender));
        if enqueue {
            self.shared.enqueue(&mut state, id);
        }
        Ok(reply)
    }

    /// Pins the durable root now, or requests a single wake for all waiting reads.
    pub fn read<T: Send + 'static>(
        &self,
        id: SpaceId,
        query: impl FnOnce(&C::Root) -> T + Send + 'static,
    ) -> HostResult<Reply<T>> {
        let (sender, reply) = mpsc::channel();
        let read: Read<C::Root> = Box::new(move |root| {
            let result = root.and_then(|r| {
                catch_unwind(AssertUnwindSafe(|| query(r))).map_err(|_| "Read fault".into())
            });
            Box::new(move || {
                let _ = sender.send(result);
            })
        });
        self.queue_read(id, read)?;
        Ok(reply)
    }

    /// Completes a pinned read without blocking an async network worker.
    pub(crate) async fn access<T: Send + 'static>(
        &self,
        id: SpaceId,
        query: impl FnOnce(&C::Root) -> T + Send + 'static,
    ) -> HostResult<T> {
        let (sender, reply) = tokio::sync::oneshot::channel();
        self.queue_read(
            id,
            Box::new(move |root| {
                let result = root.and_then(|r| {
                    catch_unwind(AssertUnwindSafe(|| query(r))).map_err(|_| "Read fault".into())
                });
                Box::new(move || {
                    let _ = sender.send(result);
                })
            }),
        )?;
        reply.await?
    }

    /// Runs a transport lookup that owns its read handle. The caller
    /// bounds outstanding requests before dispatch.
    pub(crate) async fn lookup<T: Send + 'static>(
        &self,
        run: impl FnOnce() -> T + Send + 'static,
    ) -> HostResult<T> {
        let (sender, reply) = tokio::sync::oneshot::channel();
        let task = ReadTask::Lookup(Box::new(move || {
            let result = catch_unwind(AssertUnwindSafe(run)).map_err(|_| "Lookup fault");
            let _ = sender.send(result);
        }));
        self.shared.state.lock().unwrap().reads.push_back(task);
        self.shared.read.notify_one();
        Ok(reply.await??)
    }

    fn queue_read(&self, id: SpaceId, read: Read<C::Root>) -> HostResult<()> {
        let mut state = self.shared.state.lock().unwrap();
        let lane = self.shared.lane(&mut state, id)?;
        if lane.waiting.len() + lane.readers >= self.shared.limits.max_queued_requests {
            return Err("Read queue full".into());
        }
        if let Some(root) = lane.root.clone() {
            lane.readers += 1;
            state.reads.push_back(ReadTask::Pinned(id, root, read));
            self.shared.read.notify_one();
        } else {
            let enqueue = !lane.active && !lane.has_work();
            lane.waiting.push(read);
            if enqueue {
                self.shared.enqueue(&mut state, id);
            }
        }
        Ok(())
    }

    /// Waits for outstanding turns and pinned reads, then checkpoints and
    /// closes the space. Requests arriving during park wake it again.
    pub fn park(&self, id: SpaceId) -> HostResult<()> {
        let shared = &self.shared;
        let mut state = shared.state.lock().unwrap();
        while state
            .lanes
            .get(&id)
            .is_some_and(|l| l.active || l.has_work() || l.readers != 0)
        {
            state = shared.idle.wait(state).unwrap();
        }
        shared.park(id, state)
    }
}

impl<C: Backend> Shared<C> {
    fn park(
        &self,
        id: SpaceId,
        mut state: std::sync::MutexGuard<'_, State<C::Root, C::Writer>>,
    ) -> HostResult<()> {
        let schedule = state.directory.schedule(id).ok_or("Unknown space")?.clone();
        let mut record = state.directory.record(id);
        let Some(lane) = state.lanes.get_mut(&id) else {
            return Ok(());
        };
        let mut live = lane.live.take();
        if live.is_none() {
            return Ok(());
        };
        lane.active = true;
        let mut root = lane.root.take();
        if lane.cache_owner.take().is_some() {
            self.sync.notify_all();
        }
        drop(state);
        let result = self.core.park(&mut live, &schedule).and_then(|()| {
            record.open_mark = false;
            record.save()
        });
        if live.is_none() {
            drop(root.take());
        }
        let mut state = self.state.lock().unwrap();
        let lane = state.lanes.get_mut(&id).unwrap();
        if live.is_some() {
            lane.live = live;
            lane.root = root;
        } else if result.is_ok() {
            state.directory.opened_flag(id, false);
        }
        self.finish(&mut state, id);
        result
    }

    fn arm_idle(&self, state: &mut State<C::Root, C::Writer>, id: SpaceId) {
        let lane = state.lanes.get_mut(&id).unwrap();
        if let Some(at) = lane.idle_at.take() {
            state.idle_at.remove(&(at, id));
        }
        if !lane.active
            && lane.readers == 0
            && !lane.has_work()
            && let Some(delay) = lane.root.as_deref().and_then(|root| self.core.idle(root))
            && let Some(at) = SystemTime::now().checked_add(delay)
        {
            lane.idle_at = Some(at);
            state.idle_at.insert((at, id));
            self.timer.notify_one();
        }
    }

    fn lane<'a>(
        &self,
        state: &'a mut State<C::Root, C::Writer>,
        id: SpaceId,
    ) -> HostResult<&'a mut Lane<C::Root, C::Writer>> {
        state.directory.path(id).ok_or("Unknown space")?;
        Ok(state.lanes.entry(id).or_default())
    }

    fn enqueue(&self, state: &mut State<C::Root, C::Writer>, id: SpaceId) {
        state.ready.push_back(id);
        self.work.notify_one();
    }

    /// Releases exclusivity and requeues at the tail under the same lock
    /// as admission, so a concurrent arrival cannot lose or double a turn.
    fn finish(&self, state: &mut State<C::Root, C::Writer>, id: SpaceId) {
        let lane = state.lanes.get_mut(&id).unwrap();
        lane.active = false;
        if let Some(root) = &lane.root {
            for read in lane.waiting.drain(..) {
                lane.readers += 1;
                state
                    .reads
                    .push_back(ReadTask::Pinned(id, root.clone(), read));
                self.read.notify_one();
            }
        }
        self.arm_idle(state, id);
        let lane = state.lanes.get(&id).unwrap();
        if lane.has_work() {
            self.enqueue(state, id);
        } else if lane.live.is_none() && lane.readers == 0 {
            state.lanes.remove(&id);
        }
        self.idle.notify_all();
    }

    fn reader(&self) {
        loop {
            let mut state = self.state.lock().unwrap();
            while state.reads.is_empty() {
                if state.stopping && state.lanes.values().all(|l| l.waiting.is_empty()) {
                    return;
                }
                state = self.read.wait(state).unwrap();
            }
            let task = state.reads.pop_front().unwrap();
            drop(state);
            let (id, root, read) = match task {
                ReadTask::Pinned(id, root, read) => (id, root, read),
                ReadTask::Lookup(run) => {
                    run();
                    continue;
                }
            };
            let finish = read(Ok(&root));
            drop(root);
            let mut state = self.state.lock().unwrap();
            let lane = state.lanes.get_mut(&id).unwrap();
            lane.readers -= 1;
            self.arm_idle(&mut state, id);
            let lane = state.lanes.get(&id).unwrap();
            if lane.readers == 0 && !lane.active && !lane.has_work() && lane.live.is_none() {
                state.lanes.remove(&id);
            }
            drop(state);
            self.idle.notify_all();
            finish();
        }
    }

    /// Sleeps until the next indexed deadline or a change to the index.
    fn timer(&self) {
        let mut state = self.state.lock().unwrap();
        while !state.draining {
            let idle = state.idle_at.first().copied();
            let due = state.directory.first_deadline();
            let Some((at, id)) = idle.into_iter().chain(due).min() else {
                state = self.timer.wait(state).unwrap();
                continue;
            };
            if let Ok(delay) = at.duration_since(SystemTime::now()) {
                state = self.timer.wait_timeout(state, delay).unwrap().0;
                continue;
            }
            if idle == Some((at, id)) {
                state.idle_at.remove(&(at, id));
                let lane = state.lanes.get_mut(&id).unwrap();
                lane.idle_at = None;
                if !lane.active && !lane.has_work() && lane.readers == 0 {
                    lane.park = true;
                    self.enqueue(&mut state, id);
                }
                continue;
            }
            state.directory.dispatch();
            let lane = state.lanes.entry(id).or_default();
            let enqueue = !lane.active && !lane.has_work();
            lane.pending.push_back(Request::Due(at));
            if enqueue {
                self.enqueue(&mut state, id);
            }
        }
    }

    /// Shares a directory barrier across marks installed before it starts.
    /// Arrivals during the sync join the next group. Each lane stays active
    /// until a worker opens the store or reports the failed barrier.
    fn sync_marks(&self, parent: PathBuf, job: Job<C::Root, C::Writer>) {
        {
            let mut state = self.state.lock().unwrap();
            if let Some(waiting) = state.marking.get_mut(&parent) {
                waiting.push(job);
                return;
            }
            state.marking.insert(parent.clone(), Vec::new());
        }
        let mut group = vec![job];
        loop {
            group.retain_mut(|job| {
                if let Err(error) = job.record.mark_open() {
                    self.fail(job.record.space_id, Turn::Wake, error.to_string());
                    return false;
                }
                true
            });
            let result = std::fs::File::open(&parent).and_then(|dir| dir.sync_all());
            if let Err(error) = result {
                for job in group.drain(..) {
                    self.fail(job.record.space_id, job.turn, error.to_string());
                }
            }
            let mut state = self.state.lock().unwrap();
            if !group.is_empty() {
                state.marked.extend(group.drain(..));
                self.work.notify_all();
            }
            let waiting = state.marking.get_mut(&parent).unwrap();
            if waiting.is_empty() {
                state.marking.remove(&parent);
                return;
            }
            std::mem::swap(&mut group, waiting);
        }
    }

    fn worker(&self) {
        'worker: loop {
            let mut state = self.state.lock().unwrap();
            let id = loop {
                if let Some(job) = state.marked.pop_front() {
                    drop(state);
                    self.execute(job, &mut Default::default());
                    continue 'worker;
                }
                if let Some(id) = state.ready.pop_front() {
                    break id;
                }
                if state.stopping {
                    return;
                }
                state = self.work.wait(state).unwrap();
            };
            let lane = state.lanes.get_mut(&id).unwrap();
            assert!(!lane.active);
            if std::mem::take(&mut lane.park) && !lane.has_work() {
                if lane.readers == 0
                    && lane
                        .root
                        .as_deref()
                        .is_some_and(|r| self.core.idle(r).is_some())
                    && let Err(error) = self.park(id, state)
                {
                    eprintln!("Idle park failed for space {id:?}: {error}");
                }
                continue;
            }
            lane.active = true;
            let mut job = Job {
                turn: lane.take(&self.limits),
                root: lane.root.clone(),
                live: lane.live.take(),
                record: state.directory.record(id),
            };
            drop(state);

            // Freeze browser inputs outside the scheduler lock. New arrivals
            // set the service bit for the next turn while this lane is active.
            let durable = match job.turn {
                Turn::Wake => {
                    if let Some(parent) = job.record.wake_directory() {
                        self.sync_marks(parent.to_owned(), job);
                        continue;
                    }
                    job.record.open_mark = true;
                    if let Err(error) = job.record.save() {
                        self.fail(id, job.turn, error.to_string());
                        continue;
                    }
                    false
                }
                Turn::Batch(..) | Turn::Due(_) => true,
                Turn::Service => match catch_unwind(AssertUnwindSafe(|| {
                    self.core.take_service(job.live.as_mut().unwrap())
                })) {
                    Ok(durable) => durable,
                    Err(_) => {
                        drop(job);
                        self.fail(id, Turn::Service, "Service queue fault".into());
                        continue;
                    }
                },
            };
            if durable {
                self.state.lock().unwrap().syncing.push_back(job);
                self.sync.notify_one();
            } else {
                self.execute(job, &mut Default::default());
            }
        }
    }

    fn sync_worker(&self, index: usize) {
        // Projections contain Rc. Reuse them only on consecutive writes by
        // the same worker. A different worker can take any waiting space.
        let mut caches = BTreeMap::<SpaceId, crate::exec_core::Worlds>::new();
        loop {
            let mut state = self.state.lock().unwrap();
            let job = loop {
                if let Some(job) = state.syncing.pop_front() {
                    break job;
                }
                if state.stopping {
                    return;
                }
                caches.retain(|id, _| {
                    state
                        .lanes
                        .get(id)
                        .is_some_and(|lane| lane.cache_owner == Some(index))
                });
                state = self.sync.wait(state).unwrap();
            };
            let id = job.record.space_id;
            let lane = state.lanes.get_mut(&id).unwrap();
            let reuse = lane.cache_owner.replace(index) == Some(index);
            drop(state);
            if !reuse {
                caches.remove(&id);
            }
            if caches.len() >= 8 && !caches.contains_key(&id) {
                caches.pop_first();
            }
            self.execute(job, caches.entry(id).or_default());
        }
    }

    fn execute(&self, job: Job<C::Root, C::Writer>, worlds: &mut crate::exec_core::Worlds) {
        let Job {
            mut record,
            mut live,
            root,
            mut turn,
        } = job;
        let id = record.space_id;
        let mut receipts = Vec::new();
        let mut more = false;
        let result = catch_unwind(AssertUnwindSafe(|| -> HostResult<_> {
            if live.is_none() {
                debug_assert!(record.open_mark);
                live = Some(self.core.open(&record, &self.limits)?);
            }

            let mut work = backend::Work {
                id,
                turn: &mut turn,
                root: root.as_deref(),
                limits: &self.limits,
                receipts: &mut receipts,
                record: &mut record,
                worlds,
                more: &mut more,
            };
            let generation = work.record.generation;
            let root = self.core.process(live.as_mut().unwrap(), &mut work)?;
            if generation != record.generation {
                record.save()?;
            }
            Ok(Arc::new(root))
        }))
        .unwrap_or_else(|_| Err("Core fault".into()));
        drop(root);

        // After sync, a failed root refresh invalidates only the live
        // state. Retrying the activation would commit the event twice.
        let published = match result {
            Ok(root) => Some((live, root)),
            Err(error) => {
                *worlds = Default::default();
                drop(live);
                if receipts.is_empty() {
                    self.fail(id, turn, error.to_string());
                    return;
                }
                eprintln!("Durable root refresh failed for space {id:?}");
                None
            }
        };
        let mut state = self.state.lock().unwrap();
        if matches!(turn, Turn::Wake) {
            state.directory.opened(&record);
        }
        let lane = state.lanes.get_mut(&id).unwrap();
        let old = lane.root.take();
        if let Some((live, root)) = published {
            lane.live = live;
            lane.service |= more;
            lane.root = Some(root);
        }
        if matches!(turn, Turn::Due(_)) {
            state.directory.publish(record);
            self.timer.notify_one();
        }
        self.finish(&mut state, id);
        drop(state);
        drop(old);
        if let Turn::Batch(_, replies) = turn {
            for (reply, receipt) in replies.into_iter().zip(receipts) {
                let _ = reply.send(Ok(receipt));
            }
        }
    }

    /// Fails the outstanding wake or batch after its writer has been discarded.
    /// A following batch must reopen from the durable position.
    fn fail(&self, id: SpaceId, turn: Turn, message: String) {
        let mut state = self.state.lock().unwrap();
        let lane = state.lanes.get_mut(&id).unwrap();
        eprintln!("Space {id:?} failed: {message}");
        lane.service = false;
        lane.cache_owner = None;
        self.sync.notify_all();
        let old = lane.root.take();
        let waiting = std::mem::take(&mut lane.waiting);
        let mut retry = matches!(turn, Turn::Due(_));
        let mut replies = vec![];
        match turn {
            Turn::Batch(_, senders) => replies = senders,
            Turn::Wake => {
                lane.bytes = 0;
                for request in lane.pending.drain(..) {
                    match request {
                        Request::Event(_, sender) => replies.push(sender),
                        Request::Due(_) => retry = true,
                    }
                }
            }
            Turn::Due(_) | Turn::Service => {}
        }

        if retry {
            eprintln!("Scheduled activation failed for space {id:?}");
            state
                .directory
                .reschedule(id, Some(SystemTime::now() + Duration::from_secs(1)))
                .unwrap();
            self.timer.notify_one();
        }
        self.finish(&mut state, id);
        drop(state);
        drop(old);
        for reply in replies {
            let _ = reply.send(Err(message.clone().into()));
        }
        for read in waiting {
            read(Err(message.clone().into()))();
        }
    }
}

impl<C: Backend> Drop for SpaceRuntime<C> {
    fn drop(&mut self) {
        // A sync completion can enqueue another turn. Keep both pools
        // available until the last admitted turn has published.
        let mut state = self.shared.state.lock().unwrap();
        state.draining = true;
        self.shared.timer.notify_all();
        while state
            .lanes
            .values()
            .any(|l| l.active || l.has_work() || l.readers != 0)
        {
            state = self.shared.idle.wait(state).unwrap();
        }
        state.stopping = true;
        drop(state);
        self.shared.sync.notify_all();
        self.shared.work.notify_all();
        self.shared.read.notify_all();
        for handle in self
            .timer
            .take()
            .into_iter()
            .chain(self.workers.drain(..))
            .chain(self.sync_workers.drain(..))
        {
            let _ = handle.join();
        }
        self.shared.read.notify_all();
        for handle in self.readers.drain(..) {
            let _ = handle.join();
        }
        let ids: Vec<_> = self
            .shared
            .state
            .lock()
            .unwrap()
            .lanes
            .keys()
            .copied()
            .collect();
        for id in ids {
            if self.park(id).is_err() {
                eprintln!("Failed to park space {id:?} on shutdown");
            }
        }
    }
}
