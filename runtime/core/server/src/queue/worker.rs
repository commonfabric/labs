//! Owns the space store and crosses into the core once per turn.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc::SyncSender},
};

use commonfabric_core_store::{
    binding::{self, Store, Work},
    events::{AdmissionConfig, IngressReservations, ReadAdmission},
    labels::LabelStore,
    log::{self, RefusalReason},
    sequencer::{BatchLimits, Sequencer, SequencerState},
};

use crate::{
    HostResult,
    protocol::{
        ClientMessage, Dictionaries, EventMessage, EventOutcome, FirstMessage, FrameMessage,
        Outcome, Refusal, RefusalMessage, ServerMessage, StreamMessage, SubscribeMessage,
        SubscriptionDelta, WindowMessage,
    },
    session::{ActingSession, Session, SessionId},
};

use super::{
    AdmittedRequest, EventPreparer, Queue, Request, SpaceConfig, Turn, admission::AdmissionState,
    refused,
};

/// Read and label state available to a view operation.
pub struct CoreRead<'a, 'store> {
    pub sequencer: &'a Sequencer<'store>,
    pub labels: &'a mut LabelStore,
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
    /// Installs verified executables and initializes the core's durable state.
    fn open(&mut self, _store: &mut Store) -> HostResult<()> {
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
        _event: &EventMessage,
        outcome: &[u8],
    ) -> HostResult<Outcome> {
        Ok(match log::EventOutcome::decode(outcome)? {
            log::EventOutcome::Accepted(allocations) => Outcome::Committed { allocations },
            log::EventOutcome::Refused(RefusalReason::Fault(_)) => Outcome::Fault,
            log::EventOutcome::Refused(_) => refused(),
        })
    }
}

pub(super) fn run<C: SpaceCore>(
    config: SpaceConfig,
    mut core: C,
    queue: &Queue,
    ready: SyncSender<HostResult<PathBuf>>,
) -> HostResult<()> {
    let startup = (|| -> HostResult<_> {
        if let Some(parent) = config
            .database
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
        {
            fs::create_dir_all(parent)?;
        }
        let mut store = Store::open(&config.database)?;
        core.open(&mut store)?;
        let labels = LabelStore::open(&store)?;
        let sequencing = SequencerState::open(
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
        Ok((store, labels, sequencing, ingress, admission))
    })();
    let (mut store, mut labels, mut sequencing, mut ingress, admission) = match startup {
        Ok(values) => values,
        Err(error) => {
            ready
                .send(Err(error))
                .map_err(|_| "Startup receiver closed")?;
            return Err("Space startup failed".into());
        }
    };
    let last_time = Sequencer::resume(&mut store, &mut sequencing).coarse_time_ms();
    queue.state.lock().expect("queue lock").admission = Some(AdmissionState {
        events: admission,
        prepare: core.event_preparer(),
        redeliver: C::redeliver,
        last_time,
        lookups: 0,
    });

    let result = ready
        .send(Ok(store.path().to_owned()))
        .map_err(|_| "Startup receiver closed".into())
        .and_then(|()| {
            serve(
                queue,
                &mut core,
                &mut store,
                &mut labels,
                &mut sequencing,
                &mut ingress,
            )
        });
    queue.stop();
    drop(core);
    drop(labels);
    drop(ingress);
    let admission = queue.state.lock().expect("queue lock").admission.take();
    drop(admission);
    let park = store.park();
    if result.is_err() {
        eprintln!("Space worker stopped with a core or storage error");
    }
    result.and(park.map_err(Into::into))
}

fn serve<C: SpaceCore>(
    queue: &Queue,
    core: &mut C,
    store: &mut Store,
    labels: &mut LabelStore,
    sequencing: &mut SequencerState,
    ingress: &mut IngressReservations<'_>,
) -> HostResult<()> {
    let mut subscribed = HashMap::new();
    let mut worlds = crate::exec_core::Worlds::default();
    let result = (|| -> HostResult<()> {
        loop {
            let (turn, reserve) = queue.next();
            if reserve {
                let block = ingress.take_block(store)?;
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

            let mut sequencer = Sequencer::resume(store, sequencing);
            let mut worker = Worker {
                core,
                sequencer: &mut sequencer,
                labels,
                subscribed: &mut subscribed,
                worlds: &mut worlds,
            };
            match turn {
                Turn::Stop => return Ok(()),
                Turn::ReserveIngress => {}
                Turn::Closed(closed) => {
                    for session in closed {
                        worker.release(session.acting.id);
                    }
                }
                Turn::Events(requests, work) => worker.events(queue, requests, work)?,
                Turn::View(request) => worker.view(queue, request)?,
            }
        }
    })();
    Worker {
        core,
        sequencer: &mut Sequencer::resume(store, sequencing),
        labels,
        subscribed: &mut subscribed,
        worlds: &mut worlds,
    }
    .release_all();
    result
}

struct Worker<'a, 'store, C> {
    core: &'a mut C,
    worlds: &'a mut crate::exec_core::Worlds,
    sequencer: &'a mut Sequencer<'store>,
    labels: &'a mut LabelStore,
    subscribed: &'a mut HashMap<SessionId, (ActingSession, HashSet<u32>)>,
}

impl<C: SpaceCore> Worker<'_, '_, C> {
    fn view(&mut self, queue: &Queue, request: Request<ClientMessage>) -> HostResult<()> {
        let session = request.session;
        if session.closed.is_cancelled() {
            return Ok(());
        }
        let acting = session.acting;
        let read = CoreRead {
            sequencer: self.sequencer,
            labels: self.labels,
        };
        let reply = match request.message {
            ClientMessage::Subscribe(message) => {
                let (sub_id, request_id) = (message.sub_id, message.request_id);
                let (_, active) = self
                    .subscribed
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
                    match self.core.subscribe(read, acting, message)? {
                        ViewReply::Delivery(mut first) => {
                            active.insert(sub_id);
                            first.sub_id = sub_id;
                            first.request_id = request_id;
                            ServerMessage::First(first)
                        }
                        ViewReply::Refusal(reason) => refusal(sub_id, request_id, reason),
                    }
                }
            }
            ClientMessage::Window(message) => {
                let (sub_id, request_id) = (message.sub_id, message.request_id);
                if !self.is_subscribed(acting.id, sub_id) {
                    refusal(sub_id, request_id, Refusal::Refused)
                } else {
                    let read = CoreRead {
                        sequencer: self.sequencer,
                        labels: self.labels,
                    };
                    match self.core.window(read, acting, message)? {
                        ViewReply::Delivery(mut delivery) => {
                            let [delta] = delivery.deltas.as_mut_slice() else {
                                return Err(
                                    "A window reply must carry one subscription delta".into()
                                );
                            };
                            delta.sub_id = sub_id;
                            delta.request_id = Some(request_id);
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
                if let Some((_, active)) = self.subscribed.get_mut(&acting.id)
                    && active.remove(&message.sub_id)
                {
                    self.core.unsubscribe(read, acting, message.sub_id);
                }
                return Ok(());
            }
            ClientMessage::Event(_) => unreachable!(),
        };
        session.send(reply);
        Ok(())
    }

    fn is_subscribed(&self, id: SessionId, sub_id: u32) -> bool {
        self.subscribed
            .get(&id)
            .is_some_and(|(_, active)| active.contains(&sub_id))
    }

    fn release(&mut self, id: SessionId) {
        if let Some((acting, active)) = self.subscribed.remove(&id) {
            for sub_id in active {
                self.core.unsubscribe(
                    CoreRead {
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
        while let Some(id) = self.subscribed.keys().next().copied() {
            self.release(id);
        }
    }

    fn events(
        &mut self,
        queue: &Queue,
        requests: Vec<(Arc<Session>, AdmittedRequest)>,
        admission_work: Work,
    ) -> HostResult<()> {
        let (sessions, admitted): (Vec<_>, Vec<_>) = requests.into_iter().unzip();
        let prior = self.sequencer.durable().batch;
        let delivery = self.core.batch(
            SpaceResources {
                sequencer: self.sequencer,
                labels: self.labels,
                admission_work,
                worlds: self.worlds,
            },
            &admitted,
        )?;
        if prior.checked_add(1) != Some(self.sequencer.durable().batch) {
            return Err("The core must commit one sequencer batch per turn".into());
        }
        if admitted.len() != delivery.outcomes.len()
            || delivery
                .outcomes
                .iter()
                .any(|result| matches!(result, Outcome::Busy { .. }))
        {
            return Err("The core returned invalid durable outcomes".into());
        }
        self.deliver(queue, delivery, sessions, &admitted)
    }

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
    let journal = sidecar(store.path(), ".ingress");
    let bound = match fs::read(&journal) {
        Ok(bytes) => u64::from_le_bytes(bytes.try_into().map_err(|_| "Invalid ingress journal")?),
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
        Err(error) => return Err(error.into()),
    };
    let parent = journal.parent().expect("absolute journal path").to_owned();
    Ok(IngressReservations::open(
        store,
        config.block_size,
        bound,
        move |bound| -> binding::Result<()> {
            let mut next = tempfile::NamedTempFile::new_in(&parent)?;
            next.write_all(&bound.to_le_bytes())?;
            next.as_file().sync_all()?;
            next.persist(&journal).map_err(|error| error.error)?;
            File::open(&parent)?.sync_all()?;
            Ok(())
        },
    )?)
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
