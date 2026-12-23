//! Owns the space store and crosses into the core once per turn.

#[path = "editors.rs"]
pub(crate) mod editors;
use crate::session::DeliveryOrigin;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::SyncSender,
    },
    task::{Wake, Waker},
    time::{Duration, UNIX_EPOCH},
};

use commonfabric_core_store::{
    binding::{self, Store, Work},
    events::{AdmissionConfig, IngressReservations, ReadAdmission, reserved_bound},
    labels::LabelStore,
    log,
    sequencer::{BatchLimits, Sequencer, SequencerState},
};

use crate::{
    HostResult,
    connectors::Registry,
    exec_core::ExecSpaceCore,
    protocol::{
        ClientMessage, Dictionaries, EventMessage, EventOutcome, FirstMessage, FrameMessage,
        Outcome, ReasonClass, Refusal, RefusalMessage, ServerMessage, StreamMessage,
        SubscribeMessage, SubscriptionDelta, WindowMessage, call,
    },
    runtime::browser::Effects,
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
    /// Checked empty replacements for refused subscriptions, keyed by the last request.
    pub refusals: Vec<(SessionId, FirstMessage)>,
    pub outcomes: Vec<Outcome>,
    pub frames: BTreeMap<SessionId, FrameDelivery>,
    pub streams: Vec<(SessionId, StreamMessage)>,
}

impl BatchDelivery {
    /// Groups active subscription ends into one sequenced frame per session.
    pub fn subscription_ends(&self, generation: u64) -> HostResult<BTreeMap<SessionId, Vec<u8>>> {
        let mut sessions = BTreeMap::<_, Vec<_>>::new();
        for (id, first) in &self.refusals {
            sessions
                .entry(*id)
                .or_default()
                .push((first.sub_id, first.request_id));
        }
        sessions
            .into_iter()
            .map(|(id, ended)| {
                // The socket assigns the delivery ordinal when it takes the packet.
                let frame = FrameMessage {
                    seq: 1,
                    ..Default::default()
                };
                Ok((id, frame.encode_batch(generation, &ended)?))
            })
            .collect()
    }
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

    /// Completes derived index maintenance before admitting the next turn.
    fn refresh_indexes(
        &mut self,
        _store: &mut Store,
        _worlds: &mut crate::exec_core::Worlds,
    ) -> HostResult<()> {
        Ok(())
    }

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

    /// The checked empty window for a live subscription awaiting restoration.
    fn resync_withdrawn(
        &mut self,
        _actor: ActingSession,
        _request: &SubscribeMessage,
    ) -> Option<FirstMessage> {
        None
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
                observation: None,
                event: Some(event.client_event_id.clone()),
                request: None,
                generation: 0,
                disposition: reason.disposition(),
            })),
        })
    }
}

pub(super) fn run<C: SpaceCore + Send + 'static>(
    config: SpaceConfig,
    mut core: C,
    queue: &Arc<Queue>,
    ready: SyncSender<HostResult<PathBuf>>,
) -> HostResult<()> {
    let mut running = match Running::open(&config, &mut core, queue, None) {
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
        while running.process(queue, &mut core, &mut worlds, queue.next())? {}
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

/// State retained between engine turns while the directory owns the writer.
pub(crate) struct Paused {
    ingress: IngressReservations<'static>,
    labels: LabelStore,
    sequencing: SequencerState,
    subscribed: Subscriptions,
}

fn open_queue_writer(
    store: &mut Store,
    limits: &super::Limits,
) -> HostResult<(SequencerState, IngressReservations<'static>, ReadAdmission)> {
    let sequencing = SequencerState::open(
        store,
        BatchLimits {
            max_events: limits.max_batch_events,
            max_bytes: limits.batch_bytes(),
        },
    )?;
    let admission_config = crate::directory::application::admission_config();
    let mut ingress = open_ingress(store, admission_config)?;
    let block = ingress.take_block(store)?;
    let admission = ReadAdmission::open(store, admission_config, block)?;
    admission.take_work();
    Ok((sequencing, ingress, admission))
}

impl Paused {
    pub(crate) fn is_subscribed(&self, session: SessionId, sub: u32) -> bool {
        self.subscribed.is_subscribed(session, sub)
    }

    /// The directory joins these sessions' next event batch with row exports
    /// before encoding the frame, including any browser-only instructions.
    pub(crate) fn directory_frames(&mut self) -> &mut BTreeMap<SessionId, Option<FrameMessage>> {
        &mut self.subscribed.directory_frames
    }

    pub(crate) fn begin_directory_event(&mut self) {
        self.subscribed.directory_origin = None;
    }

    pub(crate) fn take_directory_origin(&mut self) -> DeliveryOrigin {
        self.subscribed.directory_origin.take().unwrap_or_default()
    }

    pub(crate) fn sequencing(&mut self) -> &mut SequencerState {
        &mut self.sequencing
    }

    /// A connector can advance both ingress and the writer epoch without
    /// changing rows. Refresh the drained queue before it admits another
    /// event from an older block (STORE-13).
    pub(crate) fn refresh_admission(
        &mut self,
        store: &mut Store,
        queue: &Queue,
        take: impl FnOnce(u64) -> Option<commonfabric_core_store::events::IngressBlock>,
    ) -> HostResult<()> {
        let mut state = queue.state.lock().expect("queue lock");
        let admission = state.admission.as_mut().expect("active admission");
        let bound = reserved_bound(store)?;
        if admission.events.ingress_bound() != bound {
            if admission.events.ingress_bound() == 0
                && self.sequencing.holds(store)?
                && let Some(block) = take(bound)
            {
                // The directory may have replenished the suffix. Start the
                // queue's next reservation at the current durable bound.
                self.ingress =
                    open_ingress(store, crate::directory::application::admission_config())?;
                admission.events.forget_retries();
                admission.events.supply_ingress(block);
            } else {
                (self.sequencing, self.ingress, admission.events) =
                    open_queue_writer(store, &queue.limits)?;
            }
            admission.last_time = Sequencer::resume(store, &mut self.sequencing).coarse_time_ms();
            admission.lookups = 0;
            drop(state);
            self.labels = LabelStore::open(store)?;
        }
        Ok(())
    }

    /// Hands the remaining reservation to the directory while the queue is
    /// paused. A subsequent queue write must refresh its admission first.
    pub(crate) fn take_ingress(
        &self,
        queue: &Queue,
        bound: u64,
        count: u64,
    ) -> Option<commonfabric_core_store::events::IngressBlock> {
        let mut state = queue.state.lock().expect("queue lock");
        let events = &mut state.admission.as_mut()?.events;
        (events.ingress_bound() == bound && events.remaining_ingress() >= count)
            .then(|| events.take_ingress())
    }

    /// The dictionary the writer resumes with after the directory turn.
    pub(crate) fn labels_mut(&mut self) -> &mut LabelStore {
        &mut self.labels
    }

    /// Adopts the committed dictionary while the directory owns the writer.
    pub(crate) fn replace_labels(&mut self, labels: LabelStore) {
        self.labels = labels;
    }

    pub(crate) fn resume(self, store: Store) -> Running {
        Running {
            writer: Writer::Direct {
                store: Box::new(store),
                ingress: self.ingress,
            },
            labels: self.labels,
            sequencing: self.sequencing,
            subscribed: self.subscribed,
        }
    }
}

impl Running {
    pub(crate) fn durable_batch(&mut self) -> HostResult<u64> {
        Ok(
            Sequencer::resume(self.writer.store_mut()?, &mut self.sequencing)
                .durable()
                .batch,
        )
    }

    pub(crate) fn retry(
        &mut self,
        core: &mut ExecSpaceCore,
        worlds: &mut crate::exec_core::Worlds,
        request: &AdmittedRequest,
    ) -> HostResult<()> {
        let store = self.writer.store_mut()?;
        core.prepare_writer(store, &mut self.labels, request.session.principal)?;
        let mut sequencer = Sequencer::resume(store, &mut self.sequencing);
        core.batch(
            SpaceResources {
                sequencer: &mut sequencer,
                labels: &mut self.labels,
                admission_work: Default::default(),
                worlds,
            },
            std::slice::from_ref(request),
        )?;
        Ok(())
    }

    /// Reads the durable cut that a subscription opened now would read.
    pub(crate) fn check_file(
        &mut self,
        core: &mut ExecSpaceCore,
        worlds: &mut crate::exec_core::Worlds,
        actor: ActingSession,
        at: &crate::directory::files::Location,
    ) -> HostResult<Option<commonfabric_core_store::schema::BlobRef>> {
        let sequencer = Sequencer::resume(self.writer.store_mut()?, &mut self.sequencing);
        let read = CoreRead {
            sequencer: &sequencer,
            labels: &mut self.labels,
            worlds,
        };
        Ok(core.check_file(read, actor, at))
    }

    pub(crate) fn policy_position(&self) -> commonfabric_core_kernel::MemoPosition {
        self.labels.position()
    }

    pub(crate) fn pause(self) -> HostResult<(Store, Paused)> {
        let Writer::Direct { store, ingress } = self.writer else {
            return Err("Expected a directory writer".into());
        };
        Ok((
            *store,
            Paused {
                ingress,
                labels: self.labels,
                sequencing: self.sequencing,
                subscribed: self.subscribed,
            },
        ))
    }

    pub(crate) fn open<C: SpaceCore>(
        config: &SpaceConfig,
        core: &mut C,
        queue: &Queue,
        expected: Option<u64>,
    ) -> HostResult<Self> {
        if let Some(parent) = config
            .database
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)?;
        }
        Self::from_store(
            Store::open(&config.database)?,
            config,
            core,
            queue,
            expected,
        )
    }

    pub(crate) fn from_store<C: SpaceCore>(
        mut store: Store,
        config: &SpaceConfig,
        core: &mut C,
        queue: &Queue,
        expected: Option<u64>,
    ) -> HostResult<Self> {
        if let Some(generation) = expected
            && store.read(|s| Ok(s.image_positions()?.generation))? != generation
        {
            return Err("Space restore generation mismatch".into());
        }
        core.open(&mut store)?;
        let labels = LabelStore::open(&store)?;
        let (mut sequencing, ingress, admission) = open_queue_writer(&mut store, &config.limits)?;
        store.take_work();
        let last_time = Sequencer::resume(&mut store, &mut sequencing).coarse_time_ms();
        queue.state.lock().expect("queue lock").admission = Some(AdmissionState {
            events: admission,
            prepare: core.event_preparer(),
            redeliver: C::redeliver,
            last_time,
            lookups: 0,
        });

        let specs = core.effects().map(|(_, registry, _)| registry.specs());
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
                if !self.process(queue, core, worlds, (turn, reserve && !defer_refill))? {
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
            worlds.reset(exec);
            for delivery in deliveries {
                self.subscribed.deliver(queue, delivery, &[], &[])?;
            }
        }
        Ok(deadline)
    }

    /// Checks both sides of the durable handoff. A completed request can
    /// still have a receiver event waiting for its commit.
    pub(crate) fn step(
        &mut self,
        queue: &Queue,
        core: &mut ExecSpaceCore,
        worlds: &mut crate::exec_core::Worlds,
        super::Step(turn, reserve): super::Step,
    ) -> HostResult<()> {
        if !self.process(queue, core, worlds, (turn, reserve))? {
            return Err("Space stopped".into());
        }
        Ok(())
    }

    fn process(
        &mut self,
        queue: &Queue,
        core: &mut (impl SpaceCore + 'static),
        worlds: &mut crate::exec_core::Worlds,
        (turn, reserve): (Turn, bool),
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
            #[cfg(feature = "measure")]
            crate::directory::measurement::record(
                crate::directory::measurement::Observation::IngressReplenished,
            );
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
            session.and_then(|session| resync_request(core, session))
        } else {
            None
        };
        let view = match &turn {
            Turn::View(request, _) => Some(request),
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
        if let Turn::View(
            Request {
                session,
                message:
                    ClientMessage::DesignateRoot {
                        client_event_id,
                        space,
                        instance,
                    },
                ..
            },
            _,
        ) = &turn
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
            core,
            sequencer: &mut sequencer,
            labels,
            subscribed,
            worlds,
        };
        let pattern = matches!(turn, Turn::Pattern(_));
        match turn {
            Turn::Pattern(command) => {
                command.run(worker.sequencer, worker.core, queue.limits.batch_bytes())?
            }
            Turn::Stop => return Ok(false),
            Turn::ReserveIngress => {}
            Turn::SourceChanged(id) => {
                if let Some(request) = replacement {
                    worker.view(queue, request, super::ViewMode::Replace)?;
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
                    worker.subscribed.deliver(queue, delivery, &[], &[])?;
                }
            }
            Turn::Closed(closed) => {
                for session in closed {
                    worker.release(session.acting.id);
                }
            }
            Turn::Events(batch, work) => {
                worker.events(queue, &batch.sessions, &batch.events, work)?;
                return Ok(true);
            }

            Turn::View(request, mode) => worker.view(queue, request, mode)?,
        }
        worker.refresh_editors(&[], &[]);
        if pattern {
            core.refresh_indexes(store, worlds)?;
        }

        Ok(true)
    }

    fn release(
        &mut self,
        core: &mut (impl SpaceCore + 'static),
        worlds: &mut crate::exec_core::Worlds,
    ) -> HostResult<()> {
        Worker {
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

// A withdrawn projection already has a checked empty image. Reopening it
// as a new subscription would discard its demand on refusal.
fn resync_request(
    core: &mut impl SpaceCore,
    session: Arc<Session>,
) -> Option<Request<ClientMessage>> {
    let request = session.resync_request()?;
    if let Some(first) = core.resync_withdrawn(session.acting, &request) {
        session.send(ServerMessage::First(first));
        return None;
    }
    Some(Request {
        session,
        message: ClientMessage::Subscribe(request),
        size: 0,
    })
}

struct Worker<'a, 'store, C> {
    core: &'a mut C,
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
        mode: super::ViewMode,
    ) -> HostResult<()> {
        let replacement = mode == super::ViewMode::Replace;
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
                if message.space != queue.id
                    || mode == super::ViewMode::Once && active.contains(&sub_id)
                {
                    refusal(sub_id, request_id, Refusal::Refused)
                } else if !active.contains(&sub_id)
                    && active.len() + session.clearing()
                        >= queue.limits.max_subscriptions_per_session
                {
                    refusal(
                        sub_id,
                        request_id,
                        Refusal::Busy {
                            retry_after_ms: queue.limits.retry_after_ms,
                        },
                    )
                } else {
                    let reply = self.core.subscribe(read, acting, message.clone())?;
                    match reply {
                        ViewReply::Delivery(mut first) if mode == super::ViewMode::Once => {
                            self.core.unsubscribe(
                                CoreRead {
                                    worlds: self.worlds,
                                    sequencer: self.sequencer,
                                    labels: self.labels,
                                },
                                acting,
                                sub_id,
                            );
                            first.sub_id = sub_id;
                            first.request_id = request_id;
                            ServerMessage::First(first)
                        }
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
                                if let Some(frame) = frame {
                                    session.enqueue(
                                        ServerMessage::Frame(frame),
                                        &[],
                                        Some(Box::new(crate::resolve::MountIdentity::new(&first))),
                                    );
                                    return Ok(());
                                }
                                ServerMessage::First(first)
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
                    self.subscribed
                        .editors
                        .forget(acting.id, Some(message.sub_id));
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
            // Durable counters cannot identify the browser's checked policy,
            // session columns or mounted child windows across connections.
            if replacement
                || (self.core as &dyn std::any::Any).is::<crate::exec_core::ExecSpaceCore>()
            {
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
            core.resume_window(
                CoreRead {
                    worlds: self.worlds,
                    sequencer: self.sequencer,
                    labels: self.labels,
                },
                actor,
                request.sub_id,
                last,
                replacement,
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
        self.subscribed.editors.forget(id, None);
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
        sessions: &[Arc<Session>],
        admitted: &[AdmittedRequest],
        admission_work: Work,
    ) -> HostResult<()> {
        let prior = self.sequencer.durable().batch;
        let resources = SpaceResources {
            sequencer: self.sequencer,
            labels: self.labels,
            admission_work,
            worlds: self.worlds,
        };
        let mut delivery = self.core.batch(resources, admitted)?;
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
        self.refresh_editors(admitted, &delivery.outcomes);
        for (event, outcome) in admitted.iter().zip(&mut delivery.outcomes) {
            if event.message.handler == commonfabric_core_abi::collaborative::EDIT
                && let Outcome::Receipt(receipt) = outcome
            {
                crate::exec_core::hide_version(receipt);
            }
        }
        self.subscribed.deliver(queue, delivery, sessions, admitted)
    }
}

#[derive(Default)]
struct Subscriptions {
    directory_frames: BTreeMap<SessionId, Option<FrameMessage>>,
    directory_origin: Option<DeliveryOrigin>,
    editors: editors::Relay,
    sessions: HashMap<SessionId, (ActingSession, HashSet<u32>)>,
    demand_changed: bool,
}

impl Subscriptions {
    // Different batches can update disjoint sets of directory viewers. Only
    // a single event batch can give the combined release a gesture origin.
    fn note_directory_batch(&mut self, origin: DeliveryOrigin) {
        self.directory_origin = Some(match self.directory_origin {
            None => origin,
            Some(_) => DeliveryOrigin::Other,
        });
    }

    fn is_subscribed(&self, id: SessionId, sub_id: u32) -> bool {
        self.sessions
            .get(&id)
            .is_some_and(|(_, active)| active.contains(&sub_id))
    }

    /// Publishes checked deltas and completes only the submitted client events.
    fn deliver(
        &mut self,
        queue: &Queue,
        delivery: BatchDelivery,
        sessions: &[Arc<Session>],
        events: &[AdmittedRequest],
    ) -> HostResult<()> {
        let BatchDelivery {
            disconnect,
            refusals,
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

        // Classify the original outcome once. Filtering the author's
        // receipt can withhold a result without changing what committed.
        let origin = match (sessions, events, outcomes.as_slice()) {
            ([session], [event], [kind]) if event.rule.is_none() => {
                let committed = match kind {
                    Outcome::Committed { .. } => true,
                    Outcome::Receipt(r) | Outcome::Opened(r, _) => matches!(
                        r.disposition,
                        crate::protocol::Disposition::Committed { .. }
                    ),
                    _ => false,
                };
                session
                    .delivery
                    .get()
                    .map_or(DeliveryOrigin::Other, |(verified, _)| {
                        verified.delivery_origin(&event.message, committed)
                    })
            }
            _ => DeliveryOrigin::Other,
        };
        let mut overflow = Vec::new();
        let mut seen = HashMap::<_, HashSet<_>>::new();
        for ((session, event), kind) in sessions.iter().zip(events).zip(&outcomes) {
            let id = &event.message.client_event_id;
            let first = seen.entry(session.acting.id).or_default().insert(id);
            let outcome = EventOutcome {
                client_event_id: id.clone(),
                kind: session.checked_outcome(event.target, kind.clone()),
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
        // The author's receipt may take a different path from directory
        // subscribers. Preserve the origin of this batch on both paths.
        if !events.is_empty() {
            self.note_directory_batch(origin);
        }
        let active = queue.state.lock().expect("queue lock").sessions.clone();
        for id in disconnect {
            if let Some(session) = active.get(&id) {
                session.closed.cancel();
            }
        }
        let mut ended = HashMap::<_, Vec<_>>::new();
        for (id, first) in &refusals {
            ended.entry(*id).or_default().push(first);
        }
        for (id, frame) in frames {
            if !events.is_empty()
                && let Some(pending) = self.directory_frames.get_mut(&id)
            {
                if pending.replace(frame).is_some() {
                    return Err("Multiple batches in one directory event".into());
                }
            } else if let Some(session) = active.get(&id) {
                session.enqueue_with_origin(
                    ServerMessage::Frame(frame),
                    ended.get(&id).map_or(&[], Vec::as_slice),
                    None,
                    origin,
                );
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
        for (id, first) in refusals {
            let sub = first.sub_id;
            if let Some((_, subscriptions)) = self.sessions.get_mut(&id)
                && subscriptions.remove(&sub)
            {
                self.editors.forget(id, Some(sub));
                self.demand_changed = true;
                if let Some(session) = active.get(&id) {
                    session.unsubscribed(sub);
                }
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
    // Directory spaces reserve their ingress bound in SQLite. A restored
    // directory reconciles that bound with its SERVER-48 restore record.
    let directory = crate::directory::restore::location(store.path())?.is_some();
    let database = store.path().to_owned();
    let journal = sidecar(store.path(), ".ingress");
    let bound = match fs::read(&journal) {
        Ok(bytes) => u64::from_le_bytes(bytes.try_into().map_err(|_| "Invalid ingress journal")?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };
    let parent = journal.parent().expect("absolute journal path").to_owned();
    Ok((bound, move |bound: u64| -> binding::Result<()> {
        if directory {
            return crate::directory::restore::record_bound(&database, bound);
        }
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

impl SpaceConfig {
    /// Runs checked engine deliveries through a paused writer, then drains
    /// its queue and all requested replacements in socket order.
    #[doc(hidden)]
    pub fn drain_for_testing_only(
        &self,
        principal: commonfabric_core_store::events::PrincipalId,
        baselines: Vec<(SubscribeMessage, FirstMessage)>,
        batches: Vec<BatchDelivery>,
        core: &mut ExecSpaceCore,
        resources: SpaceResources,
    ) -> HostResult<Vec<ServerMessage>> {
        let queue = self.queue(true)?;
        let (session, mut output) = queue.connect(principal, principal).ok_or("Session limit")?;
        let actor = session.acting;
        let mut subscribed = Subscriptions::default();
        let mut messages = Vec::new();
        let mut active = HashSet::new();
        for (request, first) in baselines {
            active.insert(request.sub_id);
            session.subscribed(request);
            session.send(ServerMessage::First(first));
            let packet = session
                .next_write(Some(output.try_recv()?))
                .ok_or("Missing first")?;
            messages.push(ServerMessage::decode(&packet.bytes)?);
        }
        subscribed.sessions.insert(actor.id, (actor, active));
        for batch in batches {
            subscribed.deliver(&queue, batch, &[], &[])?;
        }
        let mut worker = Worker {
            core,
            worlds: resources.worlds,
            sequencer: resources.sequencer,
            labels: resources.labels,
            subscribed: &mut subscribed,
        };
        loop {
            while let Ok(wake) = output.try_recv() {
                if let Some(packet) = session.next_write(Some(wake)) {
                    messages.push(ServerMessage::decode(&packet.bytes)?);
                }
            }
            if session.closed.is_cancelled() {
                return Err("Writer closed under backpressure".into());
            }
            if !session.begin_resync() {
                assert_eq!(
                    session.clearing(),
                    0,
                    "drained terminal frames must release their slots"
                );
                return Ok(messages);
            }
            if let Some(request) = resync_request(worker.core, session.clone()) {
                worker.view(&queue, request, super::ViewMode::Replace)?;
            }
        }
    }
}

#[test]
fn a_directory_release_with_multiple_batches_waits_in_either_order() {
    use DeliveryOrigin::{Gesture, Other};
    for (first, second) in [(Other, Gesture), (Gesture, Other), (Gesture, Gesture)] {
        let mut subscriptions = Subscriptions::default();
        subscriptions.note_directory_batch(first);
        assert!(subscriptions.directory_origin == Some(first));
        subscriptions.note_directory_batch(second);
        assert!(subscriptions.directory_origin == Some(Other));
        subscriptions.note_directory_batch(Gesture);
        assert!(subscriptions.directory_origin == Some(Other));
    }
}

#[test]
fn supplier_refusal_ends_only_its_subscription_on_the_connection() -> HostResult<()> {
    use commonfabric_core_store::events::PrincipalId;
    let dir = tempfile::tempdir()?;
    let queue = SpaceConfig {
        id: vec![1; 32],
        database: dir.path().join("space.sqlite"),
        limits: Default::default(),
    }
    .queue(true)?;
    let actor = PrincipalId([2; 32]);
    let (session, mut output) = queue.connect(actor, actor).unwrap();
    let id = session.acting.id;
    let mut subscriptions = Subscriptions::default();
    subscriptions
        .sessions
        .insert(id, (session.acting, [1, 2].into()));
    let mut send = |sub_id, refusals| -> HostResult<()> {
        let delta = SubscriptionDelta {
            sub_id,
            request_id: None,
            positions: crate::protocol::Positions {
                space: u64::from(sub_id),
                user: None,
            },
            delta: vec![42],
        };
        subscriptions.deliver(
            &queue,
            BatchDelivery {
                refusals,
                frames: [(
                    id,
                    FrameDelivery {
                        deltas: vec![delta.clone()],
                        ..Default::default()
                    },
                )]
                .into(),
                ..Default::default()
            },
            &[],
            &[],
        )?;
        let packet = session.next_write(Some(output.try_recv()?)).unwrap();
        let (frame, _) = FrameMessage::decode_batch(&packet.bytes)?;
        assert_eq!(frame.seq, u64::from(sub_id));
        assert_eq!(frame.deltas, [delta]);
        assert!(session.next_write(None).is_none());
        Ok(())
    };
    let empty = FirstMessage {
        seq: 1,
        sub_id: 1,
        request_id: 7,
        positions: crate::protocol::Positions {
            space: 1,
            user: None,
        },
        dictionaries: Default::default(),
        rows: vec![],
        support_rows: vec![],
        changes: None,
    };
    send(1, vec![(id, empty)])?;
    send(2, vec![])?;
    assert!(!subscriptions.is_subscribed(id, 1));
    assert!(subscriptions.is_subscribed(id, 2));
    assert!(!session.closed.is_cancelled());
    Ok(())
}

#[test]
fn resumed_writer_interns_after_directory_labels() -> HostResult<()> {
    use commonfabric_core_kernel::{Atom, Label};

    let dir = tempfile::tempdir()?;
    let config = SpaceConfig {
        id: vec![1; 32],
        database: dir.path().join("space.sqlite"),
        limits: Default::default(),
    };
    let queue = config.queue(true)?;
    let mut core = ExecSpaceCore::new(Default::default(), vec![], Default::default());
    let running = Running::open(&config, &mut core, &queue, None)?;
    let (mut store, mut paused) = running.pause()?;
    let private = |name: &str| Label {
        confidentiality: vec![vec![Atom::User(name.into())]],
        ..Default::default()
    };
    let mut labels = LabelStore::open(&store)?;
    let reader = labels.write(&mut store, |tx| tx.intern_class(private("reader")))?;
    paused.replace_labels(labels);

    let mut running = paused.resume(store);
    let mut sequencer = Sequencer::resume(running.writer.store_mut()?, &mut running.sequencing);
    let owner =
        sequencer.write_labels(&mut running.labels, |tx| tx.intern_class(private("owner")))?;
    assert_eq!(owner, reader + 1);
    let durable = LabelStore::open(sequencer.store())?;
    for labels in [&running.labels, &durable] {
        assert_eq!(
            labels.find_class(&private("reader").try_into()?),
            Some(reader)
        );
        assert_eq!(
            labels.find_class(&private("owner").try_into()?),
            Some(owner)
        );
    }
    Ok(())
}

#[test]
fn exhausted_directory_reservation_resumes_after_the_durable_bound() -> HostResult<()> {
    use commonfabric_core_store::events::{Admission, EventTarget, PrincipalId};
    let dir = tempfile::tempdir()?;
    let config = SpaceConfig {
        id: vec![1; 32],
        database: dir.path().join("space.sqlite"),
        limits: Default::default(),
    };
    let queue = config.queue(true)?;
    let mut core = ExecSpaceCore::new(Default::default(), vec![], Default::default());
    let (mut store, mut paused) = Running::open(&config, &mut core, &queue, None)?.pause()?;
    let bound = reserved_bound(&store)?;
    assert!(paused.take_ingress(&queue, bound, bound + 1).is_none());
    let suffix = paused.take_ingress(&queue, bound, bound).unwrap();
    assert!(paused.take_ingress(&queue, bound, 1).is_none());
    let mut directory = ReadAdmission::open(&store, AdmissionConfig::default(), suffix)?;
    let admit = |events: &mut ReadAdmission| {
        events.admit(
            PrincipalId([2; 32]),
            EventTarget {
                instance: [3; 32],
                handler: 1,
                owning_row: None,
            },
            None,
            1,
            1,
        )
    };
    for expected in 1..=bound {
        let Some(Admission::New(event)) = admit(&mut directory)? else {
            panic!()
        };
        assert_eq!(event.ingress(), expected);
        directory.release(&event);
    }
    assert!(admit(&mut directory)?.is_none());
    let mut reservations = open_ingress(&mut store, AdmissionConfig::default())?;
    directory.supply_ingress(reservations.take_block(&mut store)?);
    let Some(Admission::New(event)) = admit(&mut directory)? else {
        panic!()
    };
    assert_eq!(event.ingress(), bound + 1);
    let next = reserved_bound(&store)?;
    paused.refresh_admission(&mut store, &queue, |head| {
        assert_eq!(head, next);
        Some(directory.take_ingress())
    })?;
    let mut state = queue.state.lock().unwrap();
    let Some(Admission::New(event)) = admit(&mut state.admission.as_mut().unwrap().events)? else {
        panic!()
    };
    assert_eq!(event.ingress(), bound + 2);
    assert_eq!(reserved_bound(&store)?, next);
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn failed_directory_write_rolls_back_and_restart_skips_the_transferred_suffix() -> HostResult<()> {
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_store::labels::Error;
    let dir = tempfile::tempdir()?;
    let config = SpaceConfig {
        id: vec![1; 32],
        database: dir.path().join("space.sqlite"),
        limits: Default::default(),
    };
    let open = || -> HostResult<_> {
        let queue = config.queue(true)?;
        let mut core = ExecSpaceCore::new(Default::default(), vec![], Default::default());
        let (store, paused) = Running::open(&config, &mut core, &queue, None)?.pause()?;
        Ok((queue, store, paused))
    };
    let private = Label {
        confidentiality: vec![vec![Atom::User("reader".into())]],
        ..Default::default()
    };
    use commonfabric_core_store::binding::{FullSyncFailure, with_failed_fullfsync};
    use commonfabric_core_store::events::{Admission, EventTarget, PrincipalId};
    let admit = |events: &mut ReadAdmission| {
        events.admit(
            PrincipalId([2; 32]),
            EventTarget {
                instance: [3; 32],
                handler: 1,
                owning_row: None,
            },
            None,
            1,
            1,
        )
    };
    let bound = {
        let (queue, mut store, mut paused) = open()?;
        let bound = reserved_bound(&store)?;
        let suffix = paused.take_ingress(&queue, bound, 1).unwrap();
        let mut events = ReadAdmission::open(&store, AdmissionConfig::default(), suffix)?;
        let Some(Admission::New(first)) = admit(&mut events)? else {
            panic!()
        };
        let mut directory = LabelStore::open(&store)?;
        let mut attempted = false;
        let failed = with_failed_fullfsync(FullSyncFailure::Commit, || {
            directory.write(&mut store, |tx| {
                tx.intern_class(private.clone())?;
                attempted = true;
                Ok(())
            })
        });
        assert!(attempted);
        assert!(matches!(failed, Err(Error::Binding(_))));
        assert!(directory.find_class(&private.clone().try_into()?).is_none());
        assert!(paused.sequencing.holds(&store)?);
        events.release(&first);
        paused.refresh_admission(&mut store, &queue, |head| {
            assert_eq!(head, bound);
            Some(events.take_ingress())
        })?;
        let mut state = queue.state.lock().unwrap();
        let Some(Admission::New(next)) = admit(&mut state.admission.as_mut().unwrap().events)?
        else {
            panic!()
        };
        assert_eq!(next.ingress(), first.ingress() + 1);
        bound
    };
    let (queue, store, paused) = open()?;
    assert!(
        LabelStore::open(&store)?
            .find_class(&private.try_into()?)
            .is_none()
    );
    let next = reserved_bound(&store)?;
    assert!(next > bound);
    assert!(paused.take_ingress(&queue, bound, 1).is_none());
    assert!(paused.take_ingress(&queue, next, next - bound).is_some());
    Ok(())
}
