//! Owns the space store and crosses into the core once per turn.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
    },
    task::{Wake, Waker},
    time::{Duration, UNIX_EPOCH},
};

use commonfabric_core_store::{
    binding::{self, Store, Work},
    events::{AdmissionConfig, IngressReservations, ReadAdmission},
    labels::LabelStore,
    log,
    sequencer::{BatchLimits, Sequencer, SequencerState},
};

use crate::{
    HostResult,
    connectors::Registry,
    exec_core::{ExecSpaceCore, Receipts, Retry},
    protocol::{
        ClientMessage, Dictionaries, EventMessage, EventOutcome, FirstMessage, FrameMessage,
        Outcome, ReasonClass, Refusal, RefusalMessage, ServerMessage, StreamMessage,
        SubscribeMessage, SubscriptionDelta, WindowMessage, call,
    },
    runtime::browser::{AdmissionAdapter, Effects, PoolEffects},
    session::{ActingSession, Session, SessionId},
};

use super::{
    AdmittedRequest, EventPreparer, Queue, Request, SpaceConfig, Turn, admission::AdmissionState,
    rejected,
};

/// Read and label state available to a view operation.
pub struct CoreRead<'a, 'store> {
    pub sequencer: &'a Sequencer<'store>,
    pub labels: &'a mut LabelStore,
    /// Worker-local projections shared with subsequent turns of this space.
    pub worlds: &'a mut crate::exec_core::Worlds,
}

impl CoreRead<'_, '_> {
    /// Returns the durable store behind the sequencer.
    pub fn store(&self) -> &Store {
        self.sequencer.store()
    }
}

/// The core's response to a subscribe or window request.
pub enum ViewReply<T> {
    Delivery(T),
    Refusal(Refusal),
}

/// Store state available to the core during its exclusive write turn.
pub struct SpaceResources<'a, 'store> {
    pub sequencer: &'a mut Sequencer<'store>,
    pub labels: &'a mut LabelStore,
    /// Work on the read-only retry connection since the preceding batch was taken.
    pub admission_work: Work,
    pub worlds: &'a mut crate::exec_core::Worlds,
}

/// One session's core-produced dictionaries and confirmed deltas.
#[derive(Default)]
pub struct FrameDelivery {
    pub dictionaries: Dictionaries,
    pub deltas: Vec<SubscriptionDelta>,
}

/// Durable outcomes in input order, with already filtered session deliveries.
#[derive(Default)]
pub struct BatchDelivery {
    /// Recipients whose next image could not be released safely.
    pub disconnect: Vec<SessionId>,
    pub outcomes: Vec<Outcome>,
    pub frames: BTreeMap<SessionId, FrameDelivery>,
    pub streams: Vec<(SessionId, StreamMessage)>,
}

/// A trusted compiled-row execution adapter for one space.
pub trait SpaceCore {
    /// Supplies the verified installation and trusted runtime for a bound space.
    fn effects(&mut self) -> Option<(&mut ExecSpaceCore, &Registry, &tokio::runtime::Handle)> {
        None
    }

    /// Applies an owner event in the space writer's queue.
    fn designate(
        &mut self,
        _store: &mut Store,
        _labels: &LabelStore,
        _actor: ActingSession,
        _event: &[u8],
        _instance: Option<&[u8]>,
    ) -> HostResult<bool> {
        Ok(false)
    }

    /// Keeps the live image at the same durable prefix as a source install.
    fn pattern_image(&mut self) -> Option<&mut commonfabric_core_store::image::MemoryImage> {
        None
    }

    /// Publishes the image after a successful source commit.
    fn pattern_committed(&mut self) {}

    /// Grants source access only for plans this session may receive (LABEL-96).
    fn may_receive_plan(
        &self,
        _actor: ActingSession,
        _hash: commonfabric_core_ir::plan::PlanHash,
    ) -> bool {
        false
    }

    /// Installs verified executables and initializes the core's durable state.
    fn open(&mut self, _store: &mut Store) -> HostResult<()> {
        Ok(())
    }

    /// Prepares demanded storage before borrowing the writer for a read.
    fn prepare_view(
        &mut self,
        _store: &mut Store,
        _labels: &LabelStore,
        _actor: ActingSession,
        _request: &SubscribeMessage,
    ) -> HostResult<()> {
        Ok(())
    }

    /// Supplies the argument preparation and fuel bound used at admission.
    fn event_preparer(&self) -> EventPreparer;

    /// Registers demand after a successful view read at a durable position.
    fn subscribe(
        &mut self,
        read: CoreRead<'_, '_>,
        session: ActingSession,
        request: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>>;

    /// Advances an existing subscription's window at a durable position.
    fn window(
        &mut self,
        read: CoreRead<'_, '_>,
        session: ActingSession,
        request: WindowMessage,
    ) -> HostResult<ViewReply<FrameDelivery>>;

    /// Releases the core's demand for a subscription.
    fn unsubscribe(&mut self, read: CoreRead<'_, '_>, session: ActingSession, sub_id: u32);

    fn source_changed(&mut self, _read: CoreRead, _id: SessionId) -> HostResult<BatchDelivery> {
        Ok(Default::default())
    }

    /// Runs the complete turn and returns after its single commit is durable.
    /// The adapter submits the prepared inputs and limits each handler to its
    /// assigned fuel. It filters frames for each viewer.
    fn batch(
        &mut self,
        resources: SpaceResources<'_, '_>,
        events: &[AdmittedRequest],
    ) -> HostResult<BatchDelivery>;

    /// Translates a durable retry outcome for an authenticated session.
    fn redeliver(
        _session: ActingSession,
        event: &EventMessage,
        outcome: &[u8],
    ) -> HostResult<Outcome> {
        Ok(match log::EventOutcome::decode(outcome)? {
            log::EventOutcome::Invocation { receipt, .. } => Outcome::Receipt(receipt),
            log::EventOutcome::Accepted(allocations) => Outcome::Committed { allocations },
            log::EventOutcome::Refused(reason) => Outcome::Receipt(Box::new(call::Outcome {
                event: Some(event.client_event_id.clone()),
                request: None,
                generation: 0,
                disposition: reason.disposition(),
            })),
        })
    }
}

// The stock effect constructor starts a queue worker. A pool requests the
// adapter once, before opening any stores. Only that startup holds a slot.
type AdapterSender = SyncSender<Box<dyn AdmissionAdapter>>;
static POOL_STARTS: Mutex<BTreeMap<Vec<u8>, AdapterSender>> = Mutex::new(BTreeMap::new());

pub(super) fn run<C: SpaceCore + Send + 'static>(
    config: SpaceConfig,
    mut core: C,
    queue: &Arc<Queue>,
    ready: SyncSender<HostResult<PathBuf>>,
) -> HostResult<()> {
    if config.database.as_os_str().is_empty()
        && core.effects().is_some()
        && let Some(sender) = POOL_STARTS.lock().expect("pool starts").remove(&config.id)
    {
        sender
            .send(Box::new(core))
            .map_err(|_| "Pool startup cancelled")?;
        return ready
            .send(Ok(config.database))
            .map_err(|_| "Startup receiver closed".into());
    }
    let mut running = match Running::open(&config, &mut core, queue, None, None) {
        Ok(running) => running,
        Err(error) => {
            ready
                .send(Err(error))
                .map_err(|_| "Startup receiver closed")?;
            return Err("Space startup failed".into());
        }
    };
    ready
        .send(Ok(running.store().path().to_owned()))
        .map_err(|_| "Startup receiver closed")?;
    let mut worlds = crate::exec_core::Worlds::default();
    let result = (|| {
        if matches!(running.writer, Writer::Bound(_)) {
            return running.run_effects(queue, &mut core, &mut worlds);
        }
        while running.process(queue, &mut core, &mut worlds, queue.next(), None)? {}
        Ok(())
    })();
    let release = running.release(&mut core, &mut worlds);
    queue.stop();
    drop(core);
    result.and(release).and(running.park(queue))
}

impl Queue {
    /// Wakes the single-space worker as well as recording pooled work.
    pub(crate) fn resync(&self, id: SessionId) {
        self.source_changed(id);
        self.wake.notify_one();
    }
}

/// Connector channels share the browser queue's condition variable. Taking
/// its lock pairs the notification with the last check before the worker sleeps.
struct ConnectorWake {
    queue: Weak<Queue>,
    ready: AtomicBool,
}

impl Wake for ConnectorWake {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if let Some(queue) = self.queue.upgrade() {
            let _state = queue.state.lock().expect("queue lock");
            self.ready.store(true, Ordering::Release);
            queue.wake.notify_one();
        }
    }
}

impl ConnectorWake {
    /// Waits for a browser turn, connector frame or the earliest request expiry.
    fn next(
        &self,
        queue: &Queue,
        deadline: Option<i64>,
        defer_refill: bool,
    ) -> HostResult<Option<(Turn, bool)>> {
        let mut state = queue.state.lock().expect("queue lock");
        loop {
            if let Some((turn, reserve)) = queue.take(&mut state)
                && !(defer_refill && matches!(turn, Turn::ReserveIngress))
            {
                return Ok(Some((turn, reserve && !defer_refill)));
            }
            if self.ready.load(Ordering::Acquire) {
                return Ok(None);
            }
            state = if let Some(due) = deadline {
                let delay = due.saturating_sub(i64::try_from(UNIX_EPOCH.elapsed()?.as_millis())?);
                if delay <= 0 {
                    return Ok(None);
                }
                queue
                    .wake
                    .wait_timeout(state, Duration::from_millis(delay as u64))
                    .expect("queue lock")
                    .0
            } else {
                queue.wake.wait(state).expect("queue lock")
            };
        }
    }
}

/// The dispatcher owns the only writable connection in a bound space.
enum Writer {
    Direct {
        store: Box<Store>,
        ingress: IngressReservations<'static>,
    },
    Bound(Box<Effects>),
}

impl Writer {
    fn store_mut(&mut self) -> HostResult<&mut Store> {
        match self {
            Self::Direct { store, .. } => Ok(store),
            Self::Bound(effects) => Ok(effects.dispatcher()?.store_mut()),
        }
    }
}

/// Durable writer and subscription state that can move between pool workers.
pub(crate) struct Running {
    writer: Writer,
    labels: LabelStore,
    sequencing: SequencerState,
    subscribed: Subscriptions,
}

impl Running {
    /// Takes ownership of the stock admission adapter before its worker opens
    /// a database. The pool owns all subsequent writer turns.
    pub(crate) fn pool_adapter(registry: Registry) -> HostResult<Box<dyn AdmissionAdapter>> {
        let mut id = vec![0; 32];
        getrandom::fill(&mut id)?;
        let config = SpaceConfig {
            id: id.clone(),
            database: PathBuf::new(),
            limits: Default::default(),
        };
        let core = ExecSpaceCore::new(Default::default(), vec![], Default::default());
        let handle = tokio::runtime::Handle::try_current()?;
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let mut starts = POOL_STARTS.lock().expect("pool starts");
        let std::collections::btree_map::Entry::Vacant(slot) = starts.entry(id.clone()) else {
            return Err("Duplicate pool startup".into());
        };
        slot.insert(send);
        drop(starts);
        let result = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("row-bind".into())
                .spawn_scoped(scope, move || {
                    handle.block_on(core.start_effect_admission(config, registry))
                })?
                .join()
                .map_err(|_| "Pool startup failed")?
        });
        POOL_STARTS.lock().expect("pool starts").remove(&id);
        drop(result?);
        Ok(receive.recv()?)
    }

    pub(crate) fn open<C: SpaceCore>(
        config: &SpaceConfig,
        core: &mut C,
        queue: &Queue,
        expected: Option<u64>,
        pool: Option<&PoolEffects>,
    ) -> HostResult<Self> {
        if let Some(parent) = config
            .database
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)?;
        }
        let mut store = Store::open(&config.database)?;
        if let Some(generation) = expected
            && store
                .reader()?
                .read(|s| Ok(s.image_positions()?.generation))?
                != generation
        {
            return Err("Space restore generation mismatch".into());
        }
        core.open(&mut store)?;
        let labels = LabelStore::open(&store)?;
        let mut sequencing = SequencerState::open(
            &mut store,
            BatchLimits {
                max_events: config.limits.max_batch_events,
                max_bytes: config.limits.batch_bytes(),
            },
        )?;
        let admission_config = AdmissionConfig::default();
        let mut ingress = open_ingress(&mut store, admission_config)?;
        let block = ingress.take_block(&mut store)?;
        let admission = ReadAdmission::open(&store, admission_config, block)?;
        admission.take_work();
        store.take_work();
        let last_time = Sequencer::resume(&mut store, &mut sequencing).coarse_time_ms();
        queue.state.lock().expect("queue lock").admission = Some(AdmissionState {
            events: admission,
            prepare: core.event_preparer(),
            redeliver: C::redeliver,
            last_time,
            lookups: 0,
        });

        let specs = pool
            .map(|pool| &pool.specs)
            .or_else(|| core.effects().map(|(_, registry, _)| registry.specs()));
        let writer = match specs {
            Some(specs) => Writer::Bound(Box::new(Effects::open(store, specs)?)),
            None => Writer::Direct {
                store: Box::new(store),
                ingress,
            },
        };
        Ok(Self {
            writer,
            labels,
            sequencing,
            subscribed: Subscriptions::default(),
        })
    }

    pub(crate) fn store(&self) -> &Store {
        match &self.writer {
            Writer::Direct { store, .. } => store,
            Writer::Bound(effects) => effects.store(),
        }
    }

    /// Drives recovery on wake and interleaves connector progress with browser
    /// turns. The network tasks only hold channels and the queue waker.
    fn run_effects(
        &mut self,
        queue: &Arc<Queue>,
        core: &mut (impl SpaceCore + 'static),
        worlds: &mut crate::exec_core::Worlds,
    ) -> HostResult<()> {
        let signal = Arc::new(ConnectorWake {
            queue: Arc::downgrade(queue),
            ready: AtomicBool::new(false),
        });
        let wake = Waker::from(signal.clone());
        let mut defer_refill = false;
        loop {
            signal.ready.store(false, Ordering::Release);
            let (exec, registry, runtime) = core.effects().ok_or("Missing effect bindings")?;
            let _runtime = runtime.enter();
            let deadline = self.drive_effects(queue, exec, registry, worlds, &wake)?;
            let Writer::Bound(effects) = &mut self.writer else {
                unreachable!()
            };
            if defer_refill {
                defer_refill = !effects.can_reserve(registry.specs())?;
            }
            if let Some((turn, reserve)) = signal.next(queue, deadline, defer_refill)? {
                if reserve {
                    defer_refill = !effects.can_reserve(registry.specs())?;
                }
                if !self.process(queue, core, worlds, (turn, reserve && !defer_refill), None)? {
                    return Ok(());
                }
            }
        }
    }

    /// Advances demand and at most one receiver commit on the owning lane.
    fn drive_effects(
        &mut self,
        queue: &Queue,
        exec: &mut ExecSpaceCore,
        registry: &Registry,
        worlds: &mut crate::exec_core::Worlds,
        wake: &Waker,
    ) -> HostResult<Option<i64>> {
        let Writer::Bound(effects) = &mut self.writer else {
            unreachable!()
        };
        let mut deliveries =
            if std::mem::take(&mut self.subscribed.demand_changed) || effects.deferred_demand {
                effects.activate(exec, registry, &mut self.sequencing)?
            } else {
                vec![]
            };
        let (response, deadline) = effects.drive(exec, registry, &mut self.sequencing, wake)?;
        deliveries.extend(response);
        if !deliveries.is_empty() {
            // A settlement can intern a new response label. Subsequent
            // browser projections must see the same dictionary and rows.
            self.labels = LabelStore::open(effects.store())?;
            *worlds = Default::default();
            for delivery in deliveries {
                self.subscribed.deliver(queue, delivery, vec![], &[])?;
            }
        }
        Ok(deadline)
    }

    /// Checks both sides of the durable handoff. A completed request can
    /// still have a receiver event waiting for its commit.
    pub(crate) fn pending_effects(&mut self) -> HostResult<bool> {
        let Writer::Bound(effects) = &mut self.writer else {
            return Ok(false);
        };
        Ok(!effects.dispatcher()?.outbox().ready()?.is_empty()
            || !effects
                .store()
                .reader()?
                .read(commonfabric_core_store::events::pending_internal)?
                .is_empty())
    }

    pub(crate) fn pending_marker(path: &Path) -> PathBuf {
        sidecar(path, ".effects-pending")
    }

    /// Startup reconciliation and shutdown can park a writer with unfinished
    /// requests. Publish its wake hint before the directory clears the open mark.
    pub(crate) fn index_pending_effects(&mut self) -> HostResult<()> {
        let marker = Self::pending_marker(self.store().path());
        if self.pending_effects()? {
            if !marker.try_exists()? {
                fs::create_dir(&marker)?;
            }
            File::open(marker.parent().expect("absolute database path"))?.sync_all()?;
        } else if marker.try_exists()? {
            fs::remove_dir(marker)?;
        }
        Ok(())
    }

    /// Runs the frozen browser prefix and returns the next connector deadline.
    /// A connector can wake the writer with no browser input at all.
    pub(crate) fn step(
        &mut self,
        queue: &Queue,
        core: &mut ExecSpaceCore,
        worlds: &mut crate::exec_core::Worlds,
        step: Option<super::Step>,
        bindings: Option<(&PoolEffects, &Waker)>,
    ) -> HostResult<(bool, Option<i64>)> {
        if let Some(super::Step(turn, reserve)) = step {
            let reserve = reserve && self.can_refill(bindings.map(|b| b.0))?;
            if !self.process(queue, core, worlds, (turn, reserve), bindings.map(|b| b.0))? {
                return Err("Space stopped".into());
            }
        }
        let deadline = if let Some((pool, wake)) = bindings {
            self.drive_effects(queue, core, pool.adapter()?.registry(), worlds, wake)?
        } else {
            None
        };
        let state = queue.state.lock().unwrap();
        let more = !state.pending.is_empty()
            || !state.refresh.is_empty()
            || !state.closed.is_empty()
            || state.stopping;
        let refill = state.admission.as_ref().unwrap().events.needs_ingress();
        drop(state);
        Ok((
            more || (refill && self.can_refill(bindings.map(|b| b.0))?),
            deadline,
        ))
    }

    fn can_refill(&mut self, pool: Option<&PoolEffects>) -> HostResult<bool> {
        match (&mut self.writer, pool) {
            (Writer::Bound(effects), Some(pool)) => effects.can_reserve(&pool.specs),
            _ => Ok(true),
        }
    }

    fn process(
        &mut self,
        queue: &Queue,
        core: &mut (impl SpaceCore + 'static),
        worlds: &mut crate::exec_core::Worlds,
        (turn, reserve): (Turn, bool),
        pool_effects: Option<&PoolEffects>,
    ) -> HostResult<bool> {
        let Self {
            writer,
            labels,
            sequencing,
            subscribed,
        } = self;
        if reserve {
            let block = match writer {
                Writer::Direct { store, ingress } => ingress.take_block(store)?,
                Writer::Bound(effects) => effects.reserve()?,
            };
            queue
                .state
                .lock()
                .expect("queue lock")
                .admission
                .as_mut()
                .expect("active admission")
                .events
                .supply_ingress(block);
        }

        let store = writer.store_mut()?;
        // Reuse the normal durable subscribe path. A source-change turn
        // can also carry a real refresh, which must still run below.
        let replacement = if let Turn::SourceChanged(id) = &turn {
            let session = queue
                .state
                .lock()
                .expect("queue lock")
                .sessions
                .get(id)
                .cloned();
            session.and_then(|session| {
                let message = ClientMessage::Subscribe(session.resync_request()?);
                Some(Request {
                    session,
                    message,
                    size: 0,
                })
            })
        } else {
            None
        };
        let view = match &turn {
            Turn::View(request) => Some(request),
            _ => replacement.as_ref(),
        };
        if let Some(request) = view
            && let ClientMessage::Subscribe(message) = &request.message
            && message.space == queue.id
            && !request.session.closed.is_cancelled()
            && let Err(error) = core.prepare_view(store, labels, request.session.acting, message)
        {
            crate::exec_core::diagnostics::subscription(message, "prepare", &*error);
            if replacement.is_some() {
                request.session.unsubscribed(message.sub_id);
                let actor = request.session.acting;
                if let Some((_, active)) = subscribed.sessions.get_mut(&actor.id) {
                    active.remove(&message.sub_id);
                }
                core.unsubscribe(
                    CoreRead {
                        worlds,
                        sequencer: &Sequencer::resume(store, sequencing),
                        labels,
                    },
                    actor,
                    message.sub_id,
                );
            }
            request.session.send(refusal(
                message.sub_id,
                message.request_id,
                Refusal::Refused,
            ));
            return Ok(true);
        }
        if let Turn::View(Request {
            session,
            message:
                ClientMessage::DesignateRoot {
                    client_event_id,
                    space,
                    instance,
                },
            ..
        }) = &turn
        {
            if !session.closed.is_cancelled() {
                let committed = *space == queue.id
                    && core.designate(
                        store,
                        labels,
                        session.acting,
                        client_event_id,
                        instance.as_deref(),
                    )?;
                super::send_outcome(
                    session,
                    client_event_id.clone(),
                    if committed {
                        Outcome::Committed {
                            allocations: vec![],
                        }
                    } else {
                        rejected(ReasonClass::NotFound)
                    },
                );
                if committed {
                    for id in subscribed.sessions.keys() {
                        queue.source_changed(*id);
                    }
                }
            }
            return Ok(true);
        }
        let mut sequencer = Sequencer::resume(store, sequencing);
        let mut worker = Worker {
            pool_effects,
            core,
            sequencer: &mut sequencer,
            labels,
            subscribed,
            worlds,
        };
        match turn {
            Turn::Pattern(command) => {
                command.run(worker.sequencer, worker.core, queue.limits.batch_bytes())?
            }
            Turn::Stop => return Ok(false),
            Turn::ReserveIngress => {}
            Turn::SourceChanged(id) => {
                if let Some(request) = replacement {
                    worker.view(queue, request, true)?;
                }
                if worker.subscribed.sessions.contains_key(&id) {
                    let delivery = worker.core.source_changed(
                        CoreRead {
                            worlds: worker.worlds,
                            sequencer: worker.sequencer,
                            labels: worker.labels,
                        },
                        id,
                    )?;
                    worker.subscribed.deliver(queue, delivery, vec![], &[])?;
                }
            }
            Turn::Closed(closed) => {
                for session in closed {
                    worker.release(session.acting.id);
                }
            }
            Turn::Events(requests, work) => {
                let (sessions, admitted) = requests.into_iter().unzip();
                worker.events(queue, sessions, admitted, work)?;
            }
            Turn::Rule(event) => worker.events(queue, vec![], vec![*event], Work::default())?,
            Turn::View(request) => worker.view(queue, request, false)?,
        }

        Ok(true)
    }

    fn release(
        &mut self,
        core: &mut (impl SpaceCore + 'static),
        worlds: &mut crate::exec_core::Worlds,
    ) -> HostResult<()> {
        Worker {
            pool_effects: None,
            core,
            worlds,
            sequencer: &mut Sequencer::resume(self.writer.store_mut()?, &mut self.sequencing),
            labels: &mut self.labels,
            subscribed: &mut self.subscribed,
        }
        .release_all();
        Ok(())
    }

    pub(crate) fn park(self, queue: &Queue) -> HostResult<()> {
        queue.state.lock().unwrap().admission.take();
        let store = match self.writer {
            Writer::Direct { store, .. } => *store,
            Writer::Bound(effects) => effects.into_store()?,
        };
        Ok(store.park()?)
    }
}

struct Worker<'a, 'store, C> {
    core: &'a mut C,
    pool_effects: Option<&'a PoolEffects>,
    worlds: &'a mut crate::exec_core::Worlds,
    sequencer: &'a mut Sequencer<'store>,
    labels: &'a mut LabelStore,
    subscribed: &'a mut Subscriptions,
}

impl<C: SpaceCore + 'static> Worker<'_, '_, C> {
    fn view(
        &mut self,
        queue: &Queue,
        request: Request<ClientMessage>,
        replacement: bool,
    ) -> HostResult<()> {
        let session = request.session;
        if session.closed.is_cancelled() {
            return Ok(());
        }
        let acting = session.acting;
        let read = CoreRead {
            worlds: self.worlds,
            sequencer: self.sequencer,
            labels: self.labels,
        };
        let reply = match request.message {
            ClientMessage::Subscribe(message) => {
                let (sub_id, request_id) = (message.sub_id, message.request_id);
                let (_, active) = self
                    .subscribed
                    .sessions
                    .entry(acting.id)
                    .or_insert_with(|| (acting, HashSet::new()));
                if message.space != queue.id {
                    refusal(sub_id, request_id, Refusal::Refused)
                } else if active.len() >= queue.limits.max_subscriptions_per_session
                    && !active.contains(&sub_id)
                {
                    refusal(
                        sub_id,
                        request_id,
                        Refusal::Busy {
                            retry_after_ms: queue.limits.retry_after_ms,
                        },
                    )
                } else {
                    let reply = if self.pool_effects.is_some() {
                        (self.core as &mut dyn std::any::Any)
                            .downcast_mut::<ExecSpaceCore>()
                            .ok_or("Missing pooled browser core")?
                            .subscribe_effects(read, acting, message.clone())?
                    } else {
                        self.core.subscribe(read, acting, message.clone())?
                    };
                    match reply {
                        ViewReply::Delivery(mut first) => {
                            active.insert(sub_id);
                            self.subscribed.demand_changed = true;
                            first.sub_id = sub_id;
                            first.request_id = request_id;
                            let frame = self.resume(acting, &message, &first, replacement);
                            if replacement {
                                if frame.is_some_and(|frame| session.catch_up(frame)) {
                                    return Ok(());
                                }
                                ServerMessage::First(first)
                            } else {
                                session.subscribed(message);
                                frame.map_or_else(
                                    || ServerMessage::First(first),
                                    ServerMessage::Frame,
                                )
                            }
                        }
                        ViewReply::Refusal(reason) => {
                            if replacement {
                                active.remove(&sub_id);
                                session.unsubscribed(sub_id);
                                self.core.unsubscribe(
                                    CoreRead {
                                        worlds: self.worlds,
                                        sequencer: self.sequencer,
                                        labels: self.labels,
                                    },
                                    acting,
                                    sub_id,
                                );
                            }
                            refusal(sub_id, request_id, reason)
                        }
                    }
                }
            }
            ClientMessage::Window(message) => {
                let (sub_id, request_id) = (message.sub_id, message.request_id);
                if !self.subscribed.is_subscribed(acting.id, sub_id) {
                    refusal(sub_id, request_id, Refusal::Refused)
                } else {
                    let read = CoreRead {
                        worlds: self.worlds,
                        sequencer: self.sequencer,
                        labels: self.labels,
                    };
                    match self.core.window(read, acting, message.clone())? {
                        ViewReply::Delivery(mut delivery) => {
                            let [delta] = delivery.deltas.as_mut_slice() else {
                                return Err(
                                    "A window reply must carry one subscription delta".into()
                                );
                            };
                            delta.sub_id = sub_id;
                            delta.request_id = Some(request_id);
                            session.window(message);
                            self.subscribed.demand_changed = true;
                            ServerMessage::Frame(FrameMessage {
                                dictionaries: delivery.dictionaries,
                                deltas: delivery.deltas,
                                ..FrameMessage::default()
                            })
                        }
                        ViewReply::Refusal(reason) => refusal(sub_id, request_id, reason),
                    }
                }
            }
            ClientMessage::Unsubscribe(message) => {
                if let Some((_, active)) = self.subscribed.sessions.get_mut(&acting.id)
                    && active.remove(&message.sub_id)
                {
                    session.unsubscribed(message.sub_id);
                    self.core.unsubscribe(read, acting, message.sub_id);
                }
                return Ok(());
            }
            ClientMessage::Event(_) | ClientMessage::DesignateRoot { .. } => unreachable!(),
        };
        session.send(reply);
        Ok(())
    }

    /// A successful subscribe has already checked and registered the current
    /// image. Keep that baseline whenever the old one cannot be established.
    fn resume(
        &mut self,
        actor: ActingSession,
        request: &SubscribeMessage,
        first: &FirstMessage,
        replacement: bool,
    ) -> Option<FrameMessage> {
        let last = request.positions?;
        let head = first.positions;
        // A live cursor belongs to this writer. A reconnect supplies only
        // counters, so after a restore its generation is ambiguous (STORE-70).
        if (!replacement && self.sequencer.durable().generation != 0)
            || last.space > head.space
            || last.user.is_some() != head.user.is_some()
            || last.user > head.user
        {
            return None;
        }
        let mut frame = if last == head {
            if replacement {
                return None;
            }
            FrameMessage {
                deltas: vec![SubscriptionDelta {
                    sub_id: request.sub_id,
                    positions: head,
                    request_id: None,
                    delta: vec![],
                }],
                ..FrameMessage::default()
            }
        } else {
            // Only the browser adapter owns the checked projection history.
            let core = (self.core as &dyn std::any::Any)
                .downcast_ref::<crate::exec_core::ExecSpaceCore>()?;
            core.resume(
                CoreRead {
                    worlds: self.worlds,
                    sequencer: self.sequencer,
                    labels: self.labels,
                },
                actor,
                request.sub_id,
                last,
            )
            .ok()?
        };
        frame
            .dictionaries
            .plans
            .clone_from(&first.dictionaries.plans);
        frame.deltas[0].request_id = (!replacement).then_some(request.request_id);
        Some(frame)
    }

    fn release(&mut self, id: SessionId) {
        if let Some((acting, active)) = self.subscribed.sessions.remove(&id) {
            for sub_id in active {
                self.core.unsubscribe(
                    CoreRead {
                        worlds: self.worlds,
                        sequencer: self.sequencer,
                        labels: self.labels,
                    },
                    acting,
                    sub_id,
                );
            }
        }
    }

    fn release_all(&mut self) {
        while let Some(id) = self.subscribed.sessions.keys().next().copied() {
            self.release(id);
        }
    }

    fn events(
        &mut self,
        queue: &Queue,
        sessions: Vec<Arc<Session>>,
        admitted: Vec<AdmittedRequest>,
        admission_work: Work,
    ) -> HostResult<()> {
        let prior = self.sequencer.durable().batch;
        let resources = SpaceResources {
            sequencer: self.sequencer,
            labels: self.labels,
            admission_work,
            worlds: self.worlds,
        };
        let delivery = if let Some(pool) = self.pool_effects {
            let core = (self.core as &mut dyn std::any::Any)
                .downcast_mut::<ExecSpaceCore>()
                .ok_or("Missing pooled browser core")?;
            let (_, receipts) = Receipts::attach(resources.sequencer.store(), core)?;
            let delivery = pool.adapter()?.admit_batch(core, resources, &admitted)?;
            // The effect commit bypasses the ordinary batch's cleanup of
            // live admission keys. The durable retry index now owns them.
            if let Some(reader) = receipts.lock().expect("receipt reader").as_ref() {
                for event in &admitted {
                    if let Some(key) = Retry::from_message(event.session.principal, &event.message)
                    {
                        reader.reject(key, event.session.id);
                    }
                }
            }
            delivery
        } else {
            self.core.batch(resources, &admitted)?
        };
        // Rejected requests never enter the sequencer or consume a retry key.
        let settled = delivery
            .outcomes
            .iter()
            .any(|outcome| !matches!(outcome, Outcome::Rejected { .. }));
        if prior.checked_add(u64::from(settled)) != Some(self.sequencer.durable().batch) {
            return Err("Expected one batch for settled events and none for rejections".into());
        }
        if admitted.len() != delivery.outcomes.len()
            || delivery
                .outcomes
                .iter()
                .any(|result| matches!(result, Outcome::Busy { .. }))
        {
            return Err("The core returned invalid durable outcomes".into());
        }
        self.subscribed
            .deliver(queue, delivery, sessions, &admitted)
    }
}

#[derive(Default)]
struct Subscriptions {
    sessions: HashMap<SessionId, (ActingSession, HashSet<u32>)>,
    demand_changed: bool,
}

impl Subscriptions {
    fn is_subscribed(&self, id: SessionId, sub_id: u32) -> bool {
        self.sessions
            .get(&id)
            .is_some_and(|(_, active)| active.contains(&sub_id))
    }

    /// Publishes checked deltas and completes only the submitted client events.
    fn deliver(
        &self,
        queue: &Queue,
        delivery: BatchDelivery,
        sessions: Vec<Arc<Session>>,
        events: &[AdmittedRequest],
    ) -> HostResult<()> {
        let BatchDelivery {
            disconnect,
            outcomes,
            frames,
            streams,
        } = delivery;
        let mut frames: BTreeMap<_, _> = frames
            .into_iter()
            .map(|(id, delivery)| {
                if delivery.deltas.iter().any(|delta| {
                    delta.request_id.is_some() || !self.is_subscribed(id, delta.sub_id)
                }) {
                    return Err("The core returned an uncorrelated subscription delta");
                }
                Ok((
                    id,
                    FrameMessage {
                        dictionaries: delivery.dictionaries,
                        deltas: delivery.deltas,
                        ..FrameMessage::default()
                    },
                ))
            })
            .collect::<Result<_, _>>()?;
        if streams
            .iter()
            .any(|(id, stream)| !self.is_subscribed(*id, stream.sub_id))
        {
            return Err("The core returned an uncorrelated stream update".into());
        }

        let mut overflow = Vec::new();
        let mut seen = HashMap::<_, HashSet<_>>::new();
        for ((session, event), kind) in sessions.into_iter().zip(events).zip(&outcomes) {
            let id = &event.message.client_event_id;
            let first = seen.entry(session.acting.id).or_default().insert(id);
            let outcome = EventOutcome {
                client_event_id: id.clone(),
                kind: kind.clone(),
            };
            if first {
                frames
                    .entry(session.acting.id)
                    .or_default()
                    .outcomes
                    .push(outcome);
            } else {
                overflow.push((session, outcome));
            }
        }
        let active = queue.state.lock().expect("queue lock").sessions.clone();
        for id in disconnect {
            if let Some(session) = active.get(&id) {
                session.closed.cancel();
            }
        }
        for (id, frame) in frames {
            if let Some(session) = active.get(&id) {
                session.send(ServerMessage::Frame(frame));
            }
        }
        for (session, outcome) in overflow {
            session.send(ServerMessage::Frame(FrameMessage {
                outcomes: vec![outcome],
                ..FrameMessage::default()
            }));
        }
        for (id, stream) in streams {
            if let Some(session) = active.get(&id) {
                session.send(ServerMessage::Stream(stream));
            }
        }
        for (event, outcome) in events.iter().zip(&outcomes) {
            queue.complete(event, outcome);
        }
        Ok(())
    }
}

fn refusal(sub_id: u32, request_id: u32, reason: Refusal) -> ServerMessage {
    ServerMessage::Refusal(RefusalMessage {
        seq: 0,
        sub_id,
        request_id,
        reason,
    })
}

/// Opens the restore journal while the store holds its space's writer lock.
fn open_ingress(
    store: &mut Store,
    config: AdmissionConfig,
) -> HostResult<IngressReservations<'static>> {
    let (bound, append) = journal(store)?;
    Ok(IngressReservations::open(
        store,
        config.block_size,
        bound,
        append,
    )?)
}

pub(crate) fn journal(
    store: &Store,
) -> HostResult<(u64, impl FnMut(u64) -> binding::Result<()> + Send + use<>)> {
    let journal = sidecar(store.path(), ".ingress");
    let bound = match fs::read(&journal) {
        Ok(bytes) => u64::from_le_bytes(bytes.try_into().map_err(|_| "Invalid ingress journal")?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };
    let parent = journal.parent().expect("absolute journal path").to_owned();
    Ok((bound, move |bound: u64| -> binding::Result<()> {
        let mut next = tempfile::NamedTempFile::new_in(&parent)?;
        next.write_all(&bound.to_le_bytes())?;
        next.as_file().sync_all()?;
        next.persist(&journal).map_err(|error| error.error)?;
        File::open(&parent)?.sync_all()?;
        Ok(())
    }))
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
