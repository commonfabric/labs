//! Multiplexes open and parked spaces over fixed worker and reader pools.
//! Only the active worker owns the live writer. Readers pin the last
//! published root independently of the writer's next transaction.

#![cfg(not(target_arch = "wasm32"))]

mod turn;

use std::{
    collections::{BTreeMap, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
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

use turn::Live;
pub use turn::{Core, Event, Receipt};

/// A queued operation's single completion, including wake and storage errors.
pub type Reply<T> = Receiver<HostResult<T>>;

type Finish = Box<dyn FnOnce() + Send>;
type Read<R> = Box<dyn FnOnce(HostResult<&R>) -> Finish + Send>;

enum Request {
    Event(Box<Event>, Sender<HostResult<Receipt>>),
    Due(SystemTime),
}

/// State retained only during work or while a space is open.
struct Lane<R> {
    live: Option<Live>,
    root: Option<Arc<R>>,
    active: bool,
    pending: VecDeque<Request>,
    bytes: usize,
    waiting: Vec<Read<R>>,
    readers: usize,
}

impl<R> Default for Lane<R> {
    fn default() -> Self {
        Self {
            live: None,
            root: None,
            active: false,
            pending: VecDeque::new(),
            bytes: 0,
            waiting: Vec::new(),
            readers: 0,
        }
    }
}

impl<R> Lane<R> {
    fn has_work(&self) -> bool {
        !self.pending.is_empty() || !self.waiting.is_empty()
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
    Wake,
    Due(SystemTime),
    Batch(Vec<Event>, Vec<Sender<HostResult<Receipt>>>),
}

struct State<R> {
    directory: SpaceDirectory,
    lanes: BTreeMap<SpaceId, Lane<R>>,
    ready: VecDeque<SpaceId>,
    reads: VecDeque<(SpaceId, Arc<R>, Read<R>)>,
    stopping: bool,
}

struct Shared<C: Core> {
    state: Mutex<State<C::Root>>,
    core: C,
    limits: Limits,
    work: Condvar,
    read: Condvar,
    timer: Condvar,
    idle: Condvar,
}

/// Owns the shared FIFO, its fixed thread pools and the deadline timer.
pub struct SpaceRuntime<C: Core> {
    shared: Arc<Shared<C>>,
    workers: Vec<JoinHandle<()>>,
    readers: Vec<JoinHandle<()>>,
    timer: Option<JoinHandle<()>>,
}

impl<C: Core> SpaceRuntime<C> {
    /// Starts a bounded pool and arms the first deadline in the directory.
    pub fn start(
        directory: SpaceDirectory,
        core: C,
        limits: Limits,
        workers: usize,
        readers: usize,
    ) -> HostResult<Self> {
        if workers == 0
            || readers == 0
            || limits.max_batch_events == 0
            || limits.max_batch_fuel == 0
            || limits.max_queued_requests == 0
            || limits.max_queue_bytes == 0
            || limits.max_batch_bytes.min(limits.max_sequencer_bytes) == 0
        {
            return Err("Invalid pool or queue limits".into());
        }
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                directory,
                lanes: BTreeMap::new(),
                ready: VecDeque::new(),
                reads: VecDeque::new(),
                stopping: false,
            }),
            core,
            limits,
            work: Condvar::new(),
            read: Condvar::new(),
            timer: Condvar::new(),
            idle: Condvar::new(),
        });
        let mut runtime = Self {
            shared: shared.clone(),
            workers: vec![],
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
        self.shared.state.lock().unwrap().directory.is_open(id)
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

    /// Enqueues one bounded input. A full queue fails before admission.
    pub fn submit(&self, id: SpaceId, event: Event) -> HostResult<Reply<Receipt>> {
        self.shared.check(&event)?;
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
        let mut state = self.shared.state.lock().unwrap();
        let lane = self.shared.lane(&mut state, id)?;
        if lane.waiting.len() + lane.readers >= self.shared.limits.max_queued_requests {
            return Err("Read queue full".into());
        }
        if let Some(root) = lane.root.clone() {
            lane.readers += 1;
            state.reads.push_back((id, root, read));
            self.shared.read.notify_one();
        } else {
            let enqueue = !lane.active && !lane.has_work();
            lane.waiting.push(read);
            if enqueue {
                self.shared.enqueue(&mut state, id);
            }
        }
        Ok(reply)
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
        let schedule = state.directory.schedule(id).ok_or("Unknown space")?.clone();
        let Some(lane) = state.lanes.get_mut(&id) else {
            return Ok(());
        };
        let Some(mut live) = lane.live.take() else {
            return Ok(());
        };
        lane.active = true;
        let mut root = lane.root.take();
        drop(state);
        let result = live.lifecycle.park(&schedule, |_| Ok(()));
        if result.is_ok() {
            drop(root.take());
        }
        let mut state = shared.state.lock().unwrap();
        let lane = state.lanes.get_mut(&id).unwrap();
        if result.is_err() {
            lane.live = Some(live);
            lane.root = root;
        } else {
            state.directory.mark_open(id, false);
        }
        shared.finish(&mut state, id);
        Ok(result?)
    }
}

impl<C: Core> Shared<C> {
    fn check(&self, event: &Event) -> HostResult<()> {
        if event.bytes() > self.limits.max_queue_bytes
            || event.fuel.get() > self.limits.max_batch_fuel
            || event.bytes()
                > self
                    .limits
                    .max_batch_bytes
                    .min(self.limits.max_sequencer_bytes)
        {
            return Err("Event exceeds batch limits".into());
        }
        Ok(())
    }

    fn lane<'a>(
        &self,
        state: &'a mut State<C::Root>,
        id: SpaceId,
    ) -> HostResult<&'a mut Lane<C::Root>> {
        state.directory.path(id).ok_or("Unknown space")?;
        Ok(state.lanes.entry(id).or_default())
    }

    fn enqueue(&self, state: &mut State<C::Root>, id: SpaceId) {
        state.ready.push_back(id);
        self.work.notify_one();
    }

    /// Releases exclusivity and requeues at the tail under the same lock
    /// as admission, so a concurrent arrival cannot lose or double a turn.
    fn finish(&self, state: &mut State<C::Root>, id: SpaceId) {
        let lane = state.lanes.get_mut(&id).unwrap();
        lane.active = false;
        if let Some(root) = &lane.root {
            for read in lane.waiting.drain(..) {
                lane.readers += 1;
                state.reads.push_back((id, root.clone(), read));
                self.read.notify_one();
            }
        }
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
            let (id, root, read) = state.reads.pop_front().unwrap();
            drop(state);
            let finish = read(Ok(&root));
            drop(root);
            let mut state = self.state.lock().unwrap();
            let lane = state.lanes.get_mut(&id).unwrap();
            lane.readers -= 1;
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
        while !state.stopping {
            let Some((at, id)) = state.directory.first_deadline() else {
                state = self.timer.wait(state).unwrap();
                continue;
            };
            if let Ok(delay) = at.duration_since(SystemTime::now()) {
                state = self.timer.wait_timeout(state, delay).unwrap().0;
                continue;
            }
            state.directory.reschedule(id, None).unwrap();
            let lane = state.lanes.entry(id).or_default();
            let enqueue = !lane.active && !lane.has_work();
            lane.pending.push_back(Request::Due(at));
            if enqueue {
                self.enqueue(&mut state, id);
            }
        }
    }

    fn worker(&self) {
        loop {
            let mut state = self.state.lock().unwrap();
            while state.ready.is_empty() {
                if state.stopping {
                    return;
                }
                state = self.work.wait(state).unwrap();
            }
            let id = state.ready.pop_front().unwrap();
            let lane = state.lanes.get_mut(&id).unwrap();
            assert!(!lane.active);
            lane.active = true;
            let mut turn = lane.take(&self.limits);
            let root = lane.root.clone();
            let mut live = lane.live.take().unwrap_or_else(|| {
                Live::new(state.directory.path(id).unwrap().to_owned(), &self.limits)
            });
            drop(state);

            let mut receipts = Vec::new();
            let mut next = None;
            let result = catch_unwind(AssertUnwindSafe(|| -> HostResult<_> {
                let space = live.open()?;
                let events = match &mut turn {
                    Turn::Wake => Vec::new(),
                    Turn::Due(at) => {
                        let (event, deadline) =
                            self.core.scheduled(id, *at, root.as_deref().unwrap())?;
                        self.check(&event)?;
                        if deadline.is_some_and(|t| t <= *at) {
                            return Err("Rule deadline must advance".into());
                        }
                        next = deadline;
                        vec![event]
                    }
                    Turn::Batch(events, _) => std::mem::take(events),
                };
                if !events.is_empty() {
                    receipts = turn::commit(&self.core, id, space, events)?;
                }
                self.core.root(id, space).map(Arc::new)
            }))
            .unwrap_or_else(|_| Err("Core fault".into()));
            drop(root);

            // After sync, a failed root refresh invalidates only the live
            // state. Retrying the activation would commit the event twice.
            let published = match result {
                Ok(root) => Some((live, root)),
                Err(error) => {
                    drop(live);
                    if receipts.is_empty() {
                        self.fail(id, turn, error.to_string());
                        continue;
                    }
                    eprintln!("Durable root refresh failed for space {id:?}");
                    None
                }
            };
            let mut state = self.state.lock().unwrap();
            state.directory.mark_open(id, published.is_some());
            let lane = state.lanes.get_mut(&id).unwrap();
            let old = lane.root.take();
            if let Some((live, root)) = published {
                lane.live = Some(live);
                lane.root = Some(root);
            }
            if next.is_some() {
                state.directory.reschedule(id, next).unwrap();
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
    }

    /// Fails the outstanding wake or batch after its writer has been discarded.
    /// A following batch must reopen from the durable position.
    fn fail(&self, id: SpaceId, turn: Turn, message: String) {
        let mut state = self.state.lock().unwrap();
        let lane = state.lanes.get_mut(&id).unwrap();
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
            Turn::Due(_) => {}
        }
        state.directory.mark_open(id, false);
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

impl<C: Core> Drop for SpaceRuntime<C> {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap().stopping = true;
        self.shared.timer.notify_all();
        self.shared.work.notify_all();
        self.shared.read.notify_all();
        for handle in self.timer.take().into_iter().chain(self.workers.drain(..)) {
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
