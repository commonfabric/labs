// The workload plan exports typed handler probes rather than a browser template.
// These bindings share the exact seeded rows, handler arguments and projections
// with the direct subject. Only trusted store measurements cross the test channel.
use super::*;
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, Challenge, PROTOCOL},
    exec_core::{Bindings, ExecSpaceCore},
    http::{HttpConfig, PlanAssets, serve},
    protocol::{
        self as wire, ClientMessage, FirstMessage, Positions, ServerMessage, SubscriptionDelta,
        ViewWindow,
    },
    queue::{
        AdmittedRequest, BatchDelivery, CoreRead, EventInput, EventPreparer, FrameDelivery, Limits,
        Space, SpaceConfig, SpaceResources, ViewReply,
    },
    session::{ActingSession, SessionId},
};
use commonfabric_core_store::sequencer::BatchReport;
use commonfabric_core_verify::VerifiedPlan;
use futures_util::{SinkExt, StreamExt};
use std::{
    sync::{Arc, Mutex, mpsc},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    net::{TcpListener, TcpStream},
    runtime::Runtime,
    sync::oneshot,
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

const SPACE: &[u8] = b"meaning";
const LIMIT: Duration = Duration::from_secs(30);
type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type Projection = (
    Vec<(TallyRow, Label)>,
    Label,
    Option<OptionId>,
    Vec<((OptionId, Mark), Label)>,
    Label,
    bool,
    bool,
);

fn pack(view: &View) -> Vec<u8> {
    let label = |l: &FactoredLabel| Label {
        confidentiality: l.confidentiality().to_vec(),
        integrity: l.integrity().to_vec(),
    };
    let value: Projection = (
        view.tally
            .iter()
            .map(|r| (r.value.clone(), label(&r.label)))
            .collect(),
        label(&view.tally_label),
        view.winner,
        view.own_marks
            .iter()
            .map(|r| (r.value, label(&r.label)))
            .collect(),
        label(&view.own_marks_label),
        view.voting_enabled,
        view.host_controls,
    );
    serde_json::to_vec(&value).unwrap()
}
fn unpack(bytes: &[u8]) -> View {
    let (tally,tally_label,winner,marks,own_marks_label,voting_enabled,host_controls):Projection=serde_json::from_slice(bytes).unwrap();
    View {
        tally: tally
            .into_iter()
            .map(|(value, l)| Labeled {
                value,
                label: l.try_into().unwrap(),
            })
            .collect(),
        tally_label: tally_label.try_into().unwrap(),
        winner,
        own_marks: marks
            .into_iter()
            .map(|(value, l)| Labeled {
                value,
                label: l.try_into().unwrap(),
            })
            .collect(),
        own_marks_label: own_marks_label.try_into().unwrap(),
        voting_enabled,
        host_controls,
    }
}

#[derive(Default)]
struct Evidence {
    commit: Commit,
    votes: Vec<StoredVote>,
    classes: Vec<FactoredLabel>,
    evals: u64,
}

struct FixtureBindings {
    instance: [u8; 32],
    plan: InstalledPlan,
    restricted: u32,
    sessions: BTreeMap<SessionId, Viewer>,
    subscribers: BTreeMap<Viewer, Subscriber>,
    evidence: Arc<Mutex<Evidence>>,
    // Hold a real read turn while clients fill the bounded admission queue.
    barrier: mpsc::Sender<()>,
    resume: mpsc::Receiver<()>,
}

impl FixtureBindings {
    fn publish(&mut self, seq: &Sequencer, labels: &LabelStore) {
        let verified = self.plan.verified();
        let plan = verified.executable();
        let rows = snapshot(seq.store(), plan.header.lineage).unwrap();
        let mut evidence = self.evidence.lock().unwrap();
        project(
            plan,
            labels,
            &rows,
            self.restricted,
            &mut self.subscribers,
            &mut evidence.evals,
        )
        .unwrap();
        evidence.votes = durable(&rows, labels).unwrap();
        evidence.classes = (0..)
            .map_while(|id| labels.class_shape(id).cloned())
            .collect();
    }
    fn delta(&mut self, id: SessionId, seq: &Sequencer) -> FrameDelivery {
        let sub = self.subscribers.get_mut(&self.sessions[&id]).unwrap();
        sub.deliveries.clear();
        FrameDelivery {
            deltas: vec![SubscriptionDelta {
                sub_id: 1,
                request_id: None,
                positions: positions(seq),
                delta: pack(&sub.view),
            }],
            ..Default::default()
        }
    }
}
fn positions(seq: &Sequencer) -> Positions {
    Positions {
        space: seq.durable().space_position,
        user: None,
    }
}
fn response(outcome: EventOutcome) -> wire::Outcome {
    match outcome {
        EventOutcome::Invocation { receipt, .. } => wire::Outcome::Receipt(receipt),
        EventOutcome::Accepted(allocations) => wire::Outcome::Committed { allocations },
        EventOutcome::Refused(reason) => wire::Outcome::Receipt(Box::new(wire::call::Outcome {
            event: None,
            request: None,
            generation: 0,
            disposition: reason.disposition(),
        })),
    }
}

impl Bindings for FixtureBindings {
    fn open(&mut self, store: &mut Store) -> HostResult<()> {
        let labels = LabelStore::open(store)?;
        let mut evidence = self.evidence.lock().unwrap();
        let rows = snapshot(store, self.plan.verified().executable().header.lineage).unwrap();
        evidence.votes = durable(&rows, &labels).unwrap();
        evidence.classes = (0..)
            .map_while(|id| labels.class_shape(id).cloned())
            .collect();
        Ok(())
    }
    fn event_preparer(&self) -> EventPreparer {
        let hash = self.plan.verified().hash().0;
        let instance = self.instance;
        Box::new(move |_, message| {
            let (_, action, named): (i64, Action, Option<Viewer>) =
                serde_json::from_slice(&message.arguments).map_err(|_| ReasonClass::Invalid)?;
            if message.instance != instance
                || message.plan != Some(hash)
                || message.handler != handler(&action)
            {
                return Err(ReasonClass::Invalid);
            }
            Ok(EventInput {
                plan_hash: hash,
                arguments: named
                    .map(|v| LoggedArgument {
                        value: profile_id(v).as_bytes().to_vec(),
                        label: 0,
                    })
                    .into_iter()
                    .collect(),
                fuel: NonZeroU64::new(BUDGET).unwrap(),
            })
        })
    }
    fn subscribe(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        req: wire::SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
        let plan = self.plan.verified();
        assert_eq!(req.instance, self.instance);
        let viewer = snapshot(read.store(), plan.executable().header.lineage)
            .unwrap()
            .viewer(&actor.principal.0)
            .unwrap();
        self.sessions.insert(actor.id, viewer);
        let sub = self.subscribers.entry(viewer).or_default();
        sub.tally = req.view & 1 != 0;
        sub.marks = req.view & 2 != 0;
        self.publish(read.sequencer, read.labels);
        let sub = self.subscribers.get_mut(&viewer).unwrap();
        sub.deliveries.clear();
        Ok(ViewReply::Delivery(FirstMessage {
            seq: 0,
            sub_id: req.sub_id,
            request_id: req.request_id,
            positions: positions(read.sequencer),
            dictionaries: Default::default(),
            rows: pack(&sub.view),
            support_rows: vec![],
            changes: None,
        }))
    }
    fn window(
        &mut self,
        read: CoreRead,
        actor: ActingSession,
        _: wire::WindowMessage,
    ) -> HostResult<ViewReply<FrameDelivery>> {
        let delta = self.delta(actor.id, read.sequencer);
        self.barrier.send(())?;
        self.resume.recv_timeout(LIMIT)?;
        Ok(ViewReply::Delivery(delta))
    }
    fn unsubscribe(&mut self, _: CoreRead, actor: ActingSession, _: u32) {
        if let Some(viewer) = self.sessions.remove(&actor.id) {
            self.subscribers.remove(&viewer);
        }
    }
    fn invoke(
        &mut self,
        plan: VerifiedPlan,
        event: &AdmittedRequest,
        overlay: &mut OverlayView,
        labels: &LabelStore,
        _: &mut commonfabric_core_server::exec_core::Worlds,
    ) -> Result<EventOverlay, StoreError> {
        let mut rows = BTreeMap::new();
        for relation in RELATIONS {
            let key = RelationKey {
                lineage: plan.executable().header.lineage,
                relation,
            };
            for row in overlay.read_derived(key)? {
                rows.insert((relation, row.id), row);
            }
        }
        let snapshot = Snapshot { rows };
        let queued = event.queued();
        let audit = snapshot
            .admission(&queued.principal, &queued.arguments)
            .unwrap();
        let (at, action, named): (i64, Action, Option<Viewer>) =
            serde_json::from_slice(&event.message.arguments).unwrap();
        assert_eq!(audit.named_principal, named);
        let request = Request {
            at,
            action,
            session: audit.actor,
            named_principal: named,
            retry_key: None,
        };
        let mut evidence = self.evidence.lock().unwrap();
        let (reply, edits) = if matches!(request.action, Action::Grant { .. }) {
            let outcome = if snapshot.host() == request.session {
                Outcome::Accepted
            } else {
                Outcome::Refused(Reason::new(ReasonClass::Policy))
            };
            (receipt(outcome, None), RowWrites::default())
        } else {
            execute(
                plan.executable(),
                labels,
                self.restricted,
                &snapshot,
                &request,
                event.ingress(),
                &mut evidence.commit.visible_runs,
            )
            .unwrap()
        };
        let mut result = EventOverlay::new(encode_receipt(&reply));
        result.upserts = edits.upserts;
        result.deletes = edits.deletes;
        Ok(result)
    }
    fn release(
        &mut self,
        resources: SpaceResources,
        events: &[AdmittedRequest],
        batch: BatchReport,
    ) -> HostResult<BatchDelivery> {
        let seq = resources.sequencer;
        let labels = resources.labels;
        let lineage = self.plan.verified().executable().header.lineage;
        let rows = snapshot(seq.store(), lineage).unwrap();
        measure(
            seq,
            &batch,
            &rows,
            &mut self.evidence.lock().unwrap().commit,
        )
        .unwrap();
        if let [event] = events
            && matches!(batch.outcomes[0].1, EventOutcome::Accepted(_))
        {
            let (_, action, _): (i64, Action, Option<Viewer>) =
                serde_json::from_slice(&event.message.arguments)?;
            if let Action::Grant { viewer, active } = action {
                let mut profile = rows.profile(viewer).unwrap().clone();
                let version = int(&profile, GRANT_VERSION);
                let granted = (0..2).all(|i| labels.grant(&grant_id(viewer, version, i)).is_some());
                if granted != active {
                    seq.write_labels(labels, |tx| {
                        if active {
                            record_grant(tx, viewer, version + 1)?;
                            profile
                                .fields
                                .insert(GRANT_VERSION.0, Stored::Int(version + 1));
                            tx.upsert_row(
                                RelationKey {
                                    lineage,
                                    relation: PROFILES,
                                },
                                &profile,
                            )?;
                        } else {
                            for i in 0..2 {
                                tx.record_revocation(grant_id(viewer, version, i))?;
                            }
                        }
                        Ok(())
                    })?;
                }
            }
        }
        self.publish(seq, labels);
        let mut delivery = BatchDelivery {
            outcomes: batch
                .outcomes
                .into_iter()
                .map(|(_, outcome)| response(outcome))
                .collect(),
            ..Default::default()
        };
        for id in self.sessions.keys().copied().collect::<Vec<_>>() {
            delivery.frames.insert(id, self.delta(id, seq));
        }
        Ok(delivery)
    }
    fn redeliver(outcome: EventOutcome) -> HostResult<wire::Outcome> {
        Ok(response(outcome))
    }
}

struct Service {
    instance: [u8; 32],
    address: std::net::SocketAddr,
    barrier: mpsc::Receiver<()>,
    resume: mpsc::Sender<()>,
    shutdown: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<HostResult<()>>,
    hash: PlanHash,
    sockets: BTreeMap<Viewer, Socket>,
}

async fn send(socket: &mut Socket, message: ClientMessage) {
    socket
        .send(Message::Binary(message.encode().unwrap().into()))
        .await
        .unwrap();
}
async fn receive(socket: &mut Socket) -> ServerMessage {
    let message = timeout(LIMIT, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let Message::Binary(bytes) = message else {
        panic!("expected a binary delivery, got {message:?}")
    };
    ServerMessage::decode(&bytes).unwrap()
}
async fn fence(socket: &mut Socket) {
    socket.send(Message::Ping(vec![1].into())).await.unwrap();
    let reply = timeout(LIMIT, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(reply, Message::Pong(vec![1].into()));
}
fn server_key() -> commonfabric_core_identity::SigningKey {
    commonfabric_core_identity::SigningKey::from_seed(&[255; 32])
}
impl Service {
    async fn socket(&mut self, viewer: Viewer) -> &mut Socket {
        match self.sockets.entry(viewer) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let mut request = format!("ws://{}/ws", self.address)
                    .into_client_request()
                    .unwrap();
                request
                    .headers_mut()
                    .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
                let (mut socket, _) = timeout(LIMIT, connect_async(request))
                    .await
                    .unwrap()
                    .unwrap();
                let Some(Ok(Message::Text(text))) = timeout(LIMIT, socket.next()).await.unwrap()
                else {
                    panic!("missing challenge")
                };
                let challenge: Challenge = serde_json::from_str(&text).unwrap();
                let proof = challenge
                    .proof(&signing_key(viewer), server_key().did().as_str())
                    .unwrap();
                socket.send(Message::Text(proof.into())).await.unwrap();
                entry.insert(socket)
            }
        }
    }
}

pub struct Subject {
    service: Option<Service>,
    rt: Runtime,
    seed: ReferenceSubject,
    evidence: Arc<Mutex<Evidence>>,
    views: BTreeMap<Viewer, (u32, Observations)>,
    viewers: Vec<Viewer>,
    counter: u64,
}

fn window() -> ViewWindow {
    ViewWindow {
        cursor: vec![],
        count: 1024,
    }
}
fn apply(observed: &mut Observations, bytes: &[u8]) {
    let next = unpack(bytes);
    if observed.view != next {
        observed.deliveries.push(next.clone());
        observed.view = next;
    }
}
impl Subject {
    pub fn new() -> Result<Self, SubjectError> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(backend)?;
        Ok(Self {
            service: None,
            rt,
            seed: ReferenceSubject::new()?,
            evidence: Default::default(),
            views: BTreeMap::new(),
            viewers: vec![],
            counter: 0,
        })
    }
    pub fn reopened_fixture(mut self) -> Self {
        self.seed.reopen_after_seed = true;
        self
    }
    fn start(&mut self) -> Result<(), SubjectError> {
        let instance = self.seed.instance()?;
        drop(self.seed.store.take());
        let dir = self.seed.dir.path();
        let verified = self.seed.plan.as_ref().unwrap().verified();
        let bytes = encode_executable(verified.executable()).map_err(backend)?;
        let path = dir.join("instance.plan");
        fs::write(&path, &bytes).map_err(backend)?;
        let plans = Arc::new(PlanAssets::load(&[path]).map_err(backend)?);
        let hash = verified.hash();
        let auth = Auth::new(
            server_key().did().clone(),
            self.viewers.iter().map(|&v| signing_key(v).did().clone()),
            0,
            LIMIT,
            128,
        )
        .map_err(backend)?;
        let (ready, barrier) = mpsc::channel();
        let (resume, go) = mpsc::channel();
        let bindings = FixtureBindings {
            instance,
            plan: InstalledPlan::install(&bytes, hash).map_err(backend)?,
            restricted: self.seed.restricted_class,
            sessions: Default::default(),
            subscribers: Default::default(),
            evidence: self.evidence.clone(),
            barrier: ready,
            resume: go,
        };
        let core = ExecSpaceCore::bind(plans.clone(), bindings);
        let space = Space::start(
            SpaceConfig {
                id: SPACE.to_vec(),
                database: dir.join("lunch.sqlite"),
                limits: Limits {
                    max_sessions: 160,
                    events_per_principal_instance_per_second: 1000,
                    ..Default::default()
                },
            },
            core,
        )
        .map_err(backend)?;
        let static_dir = dir.join("public");
        fs::create_dir_all(&static_dir).map_err(backend)?;
        let listener = self
            .rt
            .block_on(TcpListener::bind("127.0.0.1:0"))
            .map_err(backend)?;
        let address = listener.local_addr().map_err(backend)?;
        let (shutdown, stop) = oneshot::channel();
        let task = self.rt.spawn(serve(
            listener,
            HttpConfig {
                static_dir,
                plans,
                auth,
            },
            space,
            async {
                let _ = stop.await;
            },
        ));
        self.service = Some(Service {
            instance,
            address,
            barrier,
            resume,
            shutdown,
            task,
            hash,
            sockets: Default::default(),
        });
        for (viewer, (mask, _)) in self.views.clone() {
            self.subscribe(viewer, mask)?;
        }
        Ok(())
    }
    fn stop(&mut self) {
        if let Some(service) = self.service.take() {
            drop(service.sockets);
            let _ = service.shutdown.send(());
            let status = self
                .rt
                .block_on(async { timeout(LIMIT, service.task).await });
            if !std::thread::panicking() {
                status.unwrap().unwrap().unwrap();
            }
        }
    }
    fn subscribe(&mut self, viewer: Viewer, flags: u32) -> Result<(), SubjectError> {
        let service = self.service.as_mut().unwrap();
        let (mask, observed) = self.views.entry(viewer).or_default();
        *mask |= flags;
        let message = ClientMessage::Subscribe(wire::SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: SPACE.to_vec(),
            instance: service.instance.to_vec(),
            view: *mask,
            parameters: vec![],
            window: window(),
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
        });
        self.rt.block_on(async {
            let socket = service.socket(viewer).await;
            send(socket, message).await;
            let ServerMessage::First(first) = receive(socket).await else {
                panic!("expected a confirmed image")
            };
            apply(observed, &first.rows);
        });
        Ok(())
    }
}
impl Drop for Subject {
    fn drop(&mut self) {
        self.stop();
    }
}

impl LunchPollSubject for Subject {
    fn seed_profiles(&mut self, seed: Seed<'_>) -> Result<(), SubjectError> {
        self.viewers = seed.profiles.iter().map(|p| p.viewer).collect();
        self.seed.seed_profiles(seed)?;
        self.start()
    }
    fn submit_batch(&mut self, requests: &[Request]) -> Result<Commit, SubjectError> {
        if requests.is_empty() {
            return Ok(Commit::default());
        }
        let service = self.service.as_mut().unwrap();
        self.evidence.lock().unwrap().commit = Commit::default();
        self.rt.block_on(async {
            let mut actors = BTreeSet::new();
            let mut ids = vec![];
            for request in requests {
                service.socket(request.session).await;
                actors.insert(request.session);
            }
            let gate = (requests.len() > 1).then(|| *self.views.keys().next().unwrap());
            if let Some(viewer) = gate {
                send(
                    service.socket(viewer).await,
                    ClientMessage::Window(wire::WindowMessage {
                        sub_id: 1,
                        request_id: 2,
                        window: window(),
                    }),
                )
                .await;
                service.barrier.recv_timeout(LIMIT).unwrap();
            }
            for request in requests {
                self.counter += 1;
                let mut id = vec![u8::from(request.retry_key.is_some())];
                id.extend(request.retry_key.unwrap_or(self.counter).to_le_bytes());
                ids.push(id.clone());
                let event = wire::EventMessage {
                    plan: Some(service.hash.0),
                    client_event_id: id,
                    space: SPACE.to_vec(),
                    instance: service.instance.to_vec(),
                    handler: handler(&request.action),
                    created_at_ms: SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap()
                        .as_millis() as f64,
                    owning_row: None,
                    arguments: serde_json::to_vec(&(
                        request.at,
                        &request.action,
                        request.named_principal,
                    ))
                    .unwrap(),
                    session_values: vec![],
                    dependencies: vec![],
                    evidence: None,
                };
                let socket = service.socket(request.session).await;
                send(socket, ClientMessage::Event(event)).await;
                if gate.is_some() {
                    fence(socket).await;
                }
            }
            if let Some(viewer) = gate {
                service.resume.send(()).unwrap();
                let ServerMessage::Frame(frame) = receive(service.socket(viewer).await).await
                else {
                    panic!("missing window")
                };
                assert_eq!(frame.deltas[0].request_id, Some(2));
                apply(
                    &mut self.views.get_mut(&viewer).unwrap().1,
                    &frame.deltas[0].delta,
                );
            }
            let mut receipts = BTreeMap::new();
            let mut recipients = actors;
            let mut commit = None;
            while let Some(viewer) = recipients.pop_first() {
                let ServerMessage::Frame(frame) = receive(service.socket(viewer).await).await
                else {
                    panic!("expected a commit")
                };
                if commit.is_none() {
                    let measured = std::mem::take(&mut self.evidence.lock().unwrap().commit);
                    if measured.batch_records != 0 {
                        recipients.extend(self.views.keys().copied().filter(|v| *v != viewer));
                    }
                    commit = Some(measured);
                }
                for delta in frame.deltas {
                    apply(&mut self.views.get_mut(&viewer).unwrap().1, &delta.delta);
                }
                for outcome in frame.replies {
                    let wire::Outcome::Receipt(reply) = outcome.kind else {
                        panic!("unexpected admission response {:?}", outcome.kind)
                    };
                    assert_eq!(reply.event.as_ref(), Some(&outcome.client_event_id));
                    let receipt = match reply.disposition {
                        Disposition::Committed { result: wire::Shown::Value(Stored::Bytes(fuel)), .. } =>
                            decode_receipt(&EventOutcome::Accepted(fuel)),
                        disposition => declined(disposition),
                    };
                    receipts.insert(outcome.client_event_id, receipt);
                }
            }
            let mut result = commit.unwrap();
            result.receipts = ids
                .into_iter()
                .map(|id| receipts.remove(&id).unwrap())
                .collect();
            Ok(result)
        })
    }
    fn subscribe_tally(&mut self, v: Viewer) -> Result<(), SubjectError> {
        self.subscribe(v, 1)
    }
    fn subscribe_own_mark(&mut self, v: Viewer) -> Result<(), SubjectError> {
        self.subscribe(v, 2)
    }
    fn unsubscribe(&mut self, v: Viewer) -> Result<(), SubjectError> {
        self.views.remove(&v);
        let service = self.service.as_mut().unwrap();
        self.rt.block_on(async {
            let socket = service.socket(v).await;
            send(
                socket,
                ClientMessage::Unsubscribe(wire::UnsubscribeMessage { sub_id: 1 }),
            )
            .await;
            fence(socket).await;
        });
        Ok(())
    }
    fn reopen_from_disk(&mut self) -> Result<(), SubjectError> {
        self.stop();
        self.seed.reopen_from_disk()?;
        self.start()
    }
    fn read_observations(&mut self, v: Viewer) -> Result<Observations, SubjectError> {
        let observed = &mut self
            .views
            .get_mut(&v)
            .ok_or_else(|| backend("missing subscription"))?
            .1;
        Ok(Observations {
            view: observed.view.clone(),
            deliveries: std::mem::take(&mut observed.deliveries),
        })
    }
    fn durable_votes(&mut self) -> Result<Vec<StoredVote>, SubjectError> {
        Ok(self.evidence.lock().unwrap().votes.clone())
    }
    fn durable_label_classes(&mut self) -> Result<Vec<FactoredLabel>, SubjectError> {
        Ok(self.evidence.lock().unwrap().classes.clone())
    }
    fn tally_eval_count(&mut self) -> Result<u64, SubjectError> {
        Ok(self.evidence.lock().unwrap().evals)
    }
}
