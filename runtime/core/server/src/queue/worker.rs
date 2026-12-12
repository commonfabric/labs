//! Owns the space store and crosses into the core once per turn.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Arc, mpsc::SyncSender},
    time::{SystemTime, UNIX_EPOCH},
};

use commonfabric_core_store::{
    binding::{self, Store},
    events::{Admission, AdmissionConfig, EventAdmission, EventTarget, IngressId},
    labels::LabelStore,
    log::{self, LoggedArgument, RefusalReason},
    sequencer::{BatchLimits, QueuedEvent, Sequencer},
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

use super::{Queue, Request, SpaceConfig, Turn, refused};

const MAX_CACHED_ADMISSIONS: usize = 4_096;

/// A fresh event with the session identity and sequencer-assigned inputs.
pub struct AdmittedRequest {
    pub session: ActingSession,
    pub message: EventMessage,
    pub target: EventTarget,
    pub ingress: IngressId,
    pub admitted_at_ms: i64,
    pub random_seed: [u8; 32],
}

impl AdmittedRequest {
    /// Forms the sequencer input after the core checks and labels the arguments.
    pub fn queued(&self, plan_hash: [u8; 32], arguments: Vec<LoggedArgument>) -> QueuedEvent {
        let mut target = self.target.instance.to_vec();
        target.extend_from_slice(&self.target.verb.to_le_bytes());
        if let Some(owner) = self.target.owning_row {
            target.extend_from_slice(&owner);
        }
        QueuedEvent {
            ingress: self.ingress,
            principal: self.session.principal.0,
            target,
            retry_key: Some(self.message.client_event_id.clone()),
            plan_hash,
            arguments,
            evidence: self.message.evidence.clone(),
            admitted_at_ms: self.admitted_at_ms,
            random_seed: self.random_seed,
        }
    }
}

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
    /// The ingress connection's work counters, separate from the writer's.
    pub admission_store: &'a Store,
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

    /// Resolves a protocol target to the store's retry identity.
    fn target(&mut self, event: &EventMessage) -> Option<EventTarget> {
        let owning_row = match &event.owning_row {
            Some(bytes) => Some(bytes.as_slice().try_into().ok()?),
            None => None,
        };
        Some(EventTarget {
            instance: event.instance.as_slice().try_into().ok()?,
            verb: event.verb,
            owning_row,
        })
    }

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
    /// The adapter preserves ingress order, principal, target, time, and retry
    /// key when submitting to the sequencer. It filters frames for each viewer.
    fn batch(
        &mut self,
        resources: SpaceResources<'_, '_>,
        events: &[AdmittedRequest],
    ) -> HostResult<BatchDelivery>;

    /// Translates a durable retry outcome for an authenticated session.
    fn redeliver(
        &mut self,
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

pub(super) fn run(
    config: SpaceConfig,
    mut core: impl SpaceCore,
    queue: &Queue,
    ready: SyncSender<HostResult<PathBuf>>,
) -> HostResult<()> {
    let startup = (|| -> HostResult<_> {
        let disk = Disk::lock(&config.database)?;
        let mut store = Store::open(&disk.database)?;
        core.open(&mut store)?;
        let labels = LabelStore::open(&store)?;
        let admission = disk.open_admission()?;
        Ok((disk, store, labels, admission))
    })();
    let (disk, mut store, mut labels, admission) = match startup {
        Ok(values) => values,
        Err(error) => {
            ready
                .send(Err(error))
                .map_err(|_| "Startup receiver closed")?;
            return Err("Space startup failed".into());
        }
    };
    let mut sequencer = match Sequencer::open(
        &mut store,
        BatchLimits {
            max_events: config.limits.max_batch_events,
            max_bytes: config.limits.max_sequencer_bytes,
        },
    ) {
        Ok(sequencer) => sequencer,
        Err(error) => {
            ready
                .send(Err(error.into()))
                .map_err(|_| "Startup receiver closed")?;
            return Err("Sequencer startup failed".into());
        }
    };
    let durable = sequencer.durable();
    let last_time = if durable.batch == 0 {
        0
    } else {
        sequencer.store().reader()?.read(|snapshot| {
            Ok(
                log::read_batch(snapshot, durable.generation, durable.batch)?
                    .map_or(0, |batch| batch.header.coarse_time_ms),
            )
        })?
    };
    ready
        .send(Ok(disk.database.clone()))
        .map_err(|_| "Startup receiver closed")?;

    let mut worker = Worker {
        core,
        disk: &disk,
        sequencer: &mut sequencer,
        labels: &mut labels,
        admission,
        since_open: 0,
        last_time,
        subscribed: HashMap::new(),
    };
    let result = worker.serve(queue);
    worker.release_all();
    drop(worker);
    let park = store.park();
    if result.is_err() {
        eprintln!("Space worker stopped with a core or storage error");
    }
    result.and(park.map_err(Into::into))
}

struct Worker<'a, 'store, C> {
    core: C,
    disk: &'a Disk,
    sequencer: &'a mut Sequencer<'store>,
    labels: &'a mut LabelStore,
    admission: EventAdmission<'static>,
    since_open: usize,
    last_time: i64,
    subscribed: HashMap<SessionId, (ActingSession, HashSet<u32>)>,
}

impl<C: SpaceCore> Worker<'_, '_, C> {
    fn serve(&mut self, queue: &Queue) -> HostResult<()> {
        loop {
            match queue.next() {
                Turn::Stop => return Ok(()),
                Turn::Closed(closed) => {
                    for session in closed {
                        self.release(session.acting.id);
                    }
                }
                Turn::Requests(mut requests) => {
                    if matches!(requests[0].message, ClientMessage::Event(_)) {
                        self.events(queue, requests)?;
                    } else {
                        self.view(queue, requests.pop().expect("one view request"))?;
                    }
                }
            }
        }
    }

    fn view(&mut self, queue: &Queue, request: Request) -> HostResult<()> {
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

    fn events(&mut self, queue: &Queue, requests: Vec<Request>) -> HostResult<()> {
        if self.since_open >= MAX_CACHED_ADMISSIONS {
            self.admission = self.disk.open_admission()?;
            self.since_open = 0;
        }
        let mut admitted = Vec::new();
        let mut fresh = HashMap::new();
        let mut replies = Vec::with_capacity(requests.len());
        for request in requests {
            let ClientMessage::Event(event) = request.message else {
                unreachable!()
            };
            let id = event.client_event_id.clone();
            let session = request.session;
            let completion = self.admit(queue, session.acting, event, &mut admitted, &mut fresh)?;
            replies.push((session, id, completion));
        }
        let delivery = if admitted.is_empty() {
            BatchDelivery::default()
        } else {
            let prior = self.sequencer.durable().batch;
            let delivery = self.core.batch(
                SpaceResources {
                    sequencer: self.sequencer,
                    labels: self.labels,
                    admission_store: self.admission.store(),
                },
                &admitted,
            )?;
            if prior.checked_add(1) != Some(self.sequencer.durable().batch) {
                return Err("The core must commit one sequencer batch per turn".into());
            }
            delivery
        };
        if admitted.len() != delivery.outcomes.len()
            || delivery
                .outcomes
                .iter()
                .any(|result| matches!(result, Outcome::Busy { .. }))
        {
            return Err("The core returned invalid durable outcomes".into());
        }
        self.deliver(queue, delivery, replies)
    }

    fn admit(
        &mut self,
        queue: &Queue,
        session: ActingSession,
        event: EventMessage,
        admitted: &mut Vec<AdmittedRequest>,
        fresh: &mut HashMap<IngressId, usize>,
    ) -> HostResult<Completion> {
        if event.space != queue.id {
            return Ok(Completion::Ready(refused()));
        }
        let Some(target) = self.core.target(&event) else {
            return Ok(Completion::Ready(refused()));
        };
        let admitted_at_ms = wall_time()?.max(self.last_time);
        self.last_time = admitted_at_ms;
        let created_at_ms = event.created_at_ms.floor() as i64;
        let admit = |admission: &mut EventAdmission<'_>| {
            admission.admit(
                session.principal,
                target,
                Some(event.client_event_id.clone()),
                created_at_ms,
                admitted_at_ms,
            )
        };
        self.since_open += 1;
        Ok(match admit(&mut self.admission)? {
            Admission::New(entry) => {
                let index = admitted.len();
                fresh.insert(entry.ingress(), index);
                let mut random_seed = [0; 32];
                getrandom::fill(&mut random_seed)?;
                admitted.push(AdmittedRequest {
                    session,
                    message: event,
                    target: entry.target(),
                    ingress: entry.ingress(),
                    admitted_at_ms,
                    random_seed,
                });
                Completion::Fresh(index)
            }
            Admission::InFlight { ingress } => {
                if let Some(&index) = fresh.get(&ingress) {
                    Completion::Fresh(index)
                } else {
                    // The sequencer commits outcomes on its own connection.
                    // A fresh admission cache sees its durable retry record.
                    let Admission::Redelivery { outcome, .. } =
                        admit(&mut self.disk.open_admission()?)?
                    else {
                        return Err("A completed ingress is missing its durable outcome".into());
                    };
                    Completion::Ready(self.core.redeliver(session, &event, &outcome)?)
                }
            }
            Admission::Redelivery { outcome, .. } => {
                Completion::Ready(self.core.redeliver(session, &event, &outcome)?)
            }
            Admission::Refused(_) => Completion::Ready(refused()),
        })
    }

    fn deliver(
        &self,
        queue: &Queue,
        delivery: BatchDelivery,
        replies: Vec<(Arc<Session>, Vec<u8>, Completion)>,
    ) -> HostResult<()> {
        let BatchDelivery {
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
        for (session, id, completion) in replies {
            let kind = match completion {
                Completion::Fresh(index) => outcomes[index].clone(),
                Completion::Ready(kind) => kind,
            };
            let first = seen
                .entry(session.acting.id)
                .or_default()
                .insert(id.clone());
            let outcome = EventOutcome {
                client_event_id: id,
                kind,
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
        Ok(())
    }
}

enum Completion {
    Fresh(usize),
    Ready(Outcome),
}

fn refusal(sub_id: u32, request_id: u32, reason: Refusal) -> ServerMessage {
    ServerMessage::Refusal(RefusalMessage {
        seq: 0,
        sub_id,
        request_id,
        reason,
    })
}

fn wall_time() -> HostResult<i64> {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH)?;
    Ok(i64::try_from(elapsed.as_secs())?.saturating_mul(1_000))
}

struct Disk {
    database: PathBuf,
    journal: PathBuf,
    _writer: File,
}

impl Disk {
    fn lock(path: &Path) -> HostResult<Self> {
        let database = if path.try_exists()? {
            path.canonicalize()?
        } else {
            let name = path.file_name().ok_or("Missing space database filename")?;
            let parent = path
                .parent()
                .filter(|path| !path.as_os_str().is_empty())
                .unwrap_or_else(|| Path::new("."));
            fs::create_dir_all(parent)?;
            parent.canonicalize()?.join(name)
        };
        let writer = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(sidecar(&database, ".writer-lock"))?;
        writer.try_lock()?;
        Ok(Self {
            journal: sidecar(&database, ".ingress"),
            database,
            _writer: writer,
        })
    }

    fn open_admission(&self) -> HostResult<EventAdmission<'static>> {
        let bound = match fs::read(&self.journal) {
            Ok(bytes) => {
                u64::from_le_bytes(bytes.try_into().map_err(|_| "Invalid ingress journal")?)
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
            Err(error) => return Err(error.into()),
        };
        let journal = self.journal.clone();
        let parent = journal.parent().expect("absolute journal path").to_owned();
        Ok(EventAdmission::open(
            Store::open(&self.database)?,
            AdmissionConfig::default(),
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
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}
