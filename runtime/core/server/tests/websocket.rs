#![cfg(not(target_arch = "wasm32"))]

use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    num::NonZeroU64,
    sync::{Arc, mpsc as thread_channel},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::{
    ExecutablePlan, Header, LineageId, Plan, encode_plan, executable_hash,
};
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, Challenge, PROTOCOL},
    http::{HttpConfig, PlanAssets, serve},
    protocol::{
        ClientMessage, Dictionaries, EventMessage, FirstMessage, FrameMessage, Outcome, Positions,
        Reason, ReasonClass, ServerMessage, SubscribeMessage, SubscriptionDelta,
        UnsubscribeMessage, ViewWindow, WindowMessage,
    },
    queue::{
        AdmittedRequest, BatchDelivery, CoreRead, EventInput, EventPreparer, FrameDelivery, Limits,
        Space, SpaceConfig, SpaceCore, SpaceResources, ViewReply,
    },
    session::{ActingSession, SessionId},
};
use commonfabric_core_store::{
    binding::{Error as StoreError, Store, Work},
    events::PrincipalId,
    log::{EventOutcome, LoggedArgument, read_batch},
    sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent},
};
use commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;
use futures_util::{SinkExt, StreamExt};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{mpsc, oneshot},
    task::JoinHandle,
    time::timeout,
};
use tokio_tungstenite::{
    WebSocketStream, connect_async,
    tungstenite::{self, Message, client::IntoClientRequest},
};

const BACKSTOP: Duration = Duration::from_secs(10);
const SPACE: [u8; 2] = [3, 0];

type Socket = WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

#[derive(Debug)]
enum Observation {
    Subscribed(ActingSession, u32),
    Released(ActingSession, u32),
    Batch {
        events: Vec<(Vec<u8>, PrincipalId)>,
        work: Work,
        ingress_work: Work,
    },
}

#[derive(PartialEq)]
enum GateAt {
    Batch(u64),
    Subscribe,
}

struct Gate {
    at: GateAt,
    entered: oneshot::Sender<()>,
    release: thread_channel::Receiver<()>,
}

struct StoreBackedTestCore {
    plans: Arc<PlanAssets>,
    plan_hash: [u8; 32],
    subscriptions: BTreeMap<SessionId, BTreeSet<u32>>,
    observed: mpsc::UnboundedSender<Observation>,
    gate: Option<Gate>,
}

impl StoreBackedTestCore {
    fn wait_at(&mut self, at: GateAt) {
        if self.gate.as_ref().is_some_and(|gate| gate.at == at) {
            let gate = self.gate.take().unwrap();
            let _ = gate.entered.send(());
            let _ = gate.release.recv();
        }
    }
}

impl SpaceCore for StoreBackedTestCore {
    fn open(&mut self, store: &mut Store) -> HostResult<()> {
        self.plans.install(store)
    }

    fn event_preparer(&self) -> EventPreparer {
        let plan_hash = self.plan_hash;
        Box::new(move |_, event| {
            Ok(EventInput {
                plan_hash,
                arguments: vec![LoggedArgument {
                    value: event.arguments.clone(),
                    label: 0,
                }],
                fuel: NonZeroU64::new(u64::from(event.handler)).unwrap(),
            })
        })
    }

    fn subscribe(
        &mut self,
        read: CoreRead<'_, '_>,
        session: ActingSession,
        message: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
        self.wait_at(GateAt::Subscribe);
        self.subscriptions
            .entry(session.id)
            .or_default()
            .insert(message.sub_id);
        self.observed
            .send(Observation::Subscribed(session, message.sub_id))?;
        Ok(ViewReply::Delivery(FirstMessage {
            seq: 0,
            sub_id: message.sub_id,
            request_id: message.request_id,
            positions: Positions {
                space: read.sequencer.durable().space_position,
                user: None,
            },
            dictionaries: Dictionaries::default(),
            rows: Vec::new(),
            support_rows: Vec::new(),
            changes: None,
        }))
    }

    fn window(
        &mut self,
        read: CoreRead<'_, '_>,
        _: ActingSession,
        message: WindowMessage,
    ) -> HostResult<ViewReply<FrameDelivery>> {
        Ok(ViewReply::Delivery(FrameDelivery {
            dictionaries: Dictionaries::default(),
            deltas: vec![SubscriptionDelta {
                sub_id: message.sub_id,
                request_id: Some(message.request_id),
                positions: Positions {
                    space: read.sequencer.durable().space_position,
                    user: None,
                },
                delta: message.window.cursor,
            }],
        }))
    }

    fn unsubscribe(&mut self, _: CoreRead<'_, '_>, session: ActingSession, sub_id: u32) {
        if let Some(active) = self.subscriptions.get_mut(&session.id) {
            active.remove(&sub_id);
        }
        let _ = self.observed.send(Observation::Released(session, sub_id));
    }

    fn batch(
        &mut self,
        resources: SpaceResources<'_, '_>,
        events: &[AdmittedRequest],
    ) -> HostResult<BatchDelivery> {
        let sequencer = resources.sequencer;
        sequencer.store().take_work();
        self.wait_at(GateAt::Batch(sequencer.durable().batch + 1));
        let mut handler = |event: &QueuedEvent, _: &mut OverlayView<'_>| {
            Ok(EventOverlay::new(EventOutcome::Accepted(
                event.principal.to_vec(),
            )))
        };
        let options = BatchOptions {
            coarse_time_ms: events.last().unwrap().admitted_at_ms(),
            ..BatchOptions::default()
        };
        let report = sequencer.submit(
            events.iter().map(AdmittedRequest::queued).collect(),
            &mut handler,
            options,
        )?;
        let work = sequencer.store().take_work();
        let ingress_work = resources.admission_work;
        assert_eq!(report.events_processed, events.len());
        let positions = Positions {
            space: report.durable.space_position,
            user: None,
        };
        let frames = self
            .subscriptions
            .iter()
            .filter(|(_, active)| !active.is_empty())
            .map(|(&session, active)| {
                (
                    session,
                    FrameDelivery {
                        dictionaries: Dictionaries::default(),
                        deltas: active
                            .iter()
                            .map(|&sub_id| SubscriptionDelta {
                                sub_id,
                                request_id: None,
                                positions,
                                delta: report.durable.batch.to_le_bytes().to_vec(),
                            })
                            .collect(),
                    },
                )
            })
            .collect();
        let outcomes = report
            .outcomes
            .into_iter()
            .map(|(_, outcome)| match outcome {
                EventOutcome::Accepted(allocations) => Outcome::Committed { allocations },
                other => panic!("unexpected outcome {other:?}"),
            })
            .collect();
        self.observed.send(Observation::Batch {
            events: events
                .iter()
                .map(|event| {
                    (
                        event.message.client_event_id.clone(),
                        event.session.principal,
                    )
                })
                .collect(),
            work,
            ingress_work,
        })?;
        Ok(BatchDelivery {
            disconnect: vec![],
            outcomes,
            frames,
            streams: vec![],
        })
    }
}

struct TestServer {
    address: SocketAddr,
    server_key: SigningKey,
    keys: [SigningKey; 2],
    plan: Vec<u8>,
    plan_hash: [u8; 32],
    observed: mpsc::UnboundedReceiver<Observation>,
    shutdown: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
    dir: tempfile::TempDir,
}

impl TestServer {
    async fn start(limits: Limits, gate: Option<Gate>, lifetime: Duration, dev: usize) -> Self {
        Self::open(tempfile::tempdir().unwrap(), limits, gate, lifetime, dev).await
    }

    async fn open(
        dir: tempfile::TempDir,
        limits: Limits,
        gate: Option<Gate>,
        lifetime: Duration,
        dev: usize,
    ) -> Self {
        let public = dir.path().join("public");
        std::fs::create_dir_all(&public).unwrap();
        std::fs::write(public.join("index.html"), "<main>Row client</main>").unwrap();
        std::fs::write(public.join("core.wasm"), b"\0asm").unwrap();

        let executable = empty_plan();
        let plan_hash = executable_hash(&executable).unwrap().0;
        let plan = encode_plan(&Plan {
            executable,
            debug: None,
        })
        .unwrap();
        let plan_path = dir.path().join("asset.plan");
        std::fs::write(&plan_path, &plan).unwrap();
        let plans = Arc::new(PlanAssets::load(&[plan_path]).unwrap());

        let server_key = SigningKey::from_seed(&[3; 32]);
        let keys = [vector_key(), SigningKey::from_seed(&[2; 32])];
        let auth = Auth::new(
            server_key.did().clone(),
            keys.iter().map(|key| key.did().clone()),
            dev,
            lifetime,
            32,
        )
        .unwrap();
        let (observed, observe) = mpsc::unbounded_channel();
        let core = StoreBackedTestCore {
            plans: plans.clone(),
            plan_hash,
            subscriptions: BTreeMap::new(),
            observed,
            gate,
        };
        let space = Space::start(
            SpaceConfig {
                id: SPACE.to_vec(),
                database: dir.path().join("space.sqlite"),
                limits,
            },
            core,
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (shutdown, stopped) = oneshot::channel();
        let task = tokio::spawn(serve(
            listener,
            HttpConfig {
                static_dir: public,
                plans,
                auth,
            },
            space,
            async {
                let _ = stopped.await;
            },
        ));
        Self {
            address,
            server_key,
            keys,
            plan,
            plan_hash,
            observed: observe,
            shutdown,
            task,
            dir,
        }
    }

    async fn http(&self, method: &str, path: &str, origin: Option<&str>) -> (String, Vec<u8>) {
        self.http_json(method, path, origin, &[]).await
    }

    async fn http_json(
        &self,
        method: &str,
        path: &str,
        origin: Option<&str>,
        body: &[u8],
    ) -> (String, Vec<u8>) {
        let mut stream = TcpStream::connect(self.address).await.unwrap();
        let origin = origin.map_or(String::new(), |origin| format!("Origin: {origin}\r\n"));
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\n{origin}Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            self.address,
            body.len()
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        stream.write_all(body).await.unwrap();
        let mut raw = Vec::new();
        timeout(BACKSTOP, stream.read_to_end(&mut raw))
            .await
            .unwrap()
            .unwrap();
        let header_end = raw
            .windows(4)
            .position(|bytes| bytes == b"\r\n\r\n")
            .unwrap();
        (
            String::from_utf8(raw[..header_end].to_vec()).unwrap(),
            raw[(header_end + 4)..].to_vec(),
        )
    }

    async fn upgrade(
        &self,
        protocol: bool,
        origin: Option<&str>,
    ) -> Result<Socket, tungstenite::Error> {
        let mut request = format!("ws://{}/ws", self.address)
            .into_client_request()
            .unwrap();
        if protocol {
            request
                .headers_mut()
                .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        }
        if let Some(origin) = origin {
            request
                .headers_mut()
                .insert("origin", origin.parse().unwrap());
        }
        let (socket, response) = timeout(BACKSTOP, connect_async(request)).await.unwrap()?;
        assert_eq!(response.headers()["sec-websocket-protocol"], PROTOCOL);
        Ok(socket)
    }

    async fn connect(&self, index: usize) -> Socket {
        let mut socket = self.upgrade(true, None).await.unwrap();
        let challenge = challenge(&mut socket).await;
        let proof = challenge
            .proof(&self.keys[index], self.server_key.did().as_str())
            .unwrap();
        send_proof(&mut socket, proof).await;
        socket
    }

    async fn observation(&mut self) -> Observation {
        timeout(BACKSTOP, self.observed.recv())
            .await
            .unwrap()
            .unwrap()
    }

    async fn stop(self) -> tempfile::TempDir {
        self.shutdown.send(()).unwrap();
        timeout(BACKSTOP, self.task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        self.dir
    }
}

fn empty_plan() -> ExecutablePlan {
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LineageId([8; 32]),
        },
        types: vec![],
        relations: BTreeMap::new(),
        inputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        views: BTreeMap::new(),
        constants: vec![],
        functions: vec![],
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface: Default::default(),
    }
}

async fn send(socket: &mut Socket, message: ClientMessage) {
    socket
        .send(Message::Binary(message.encode().unwrap().into()))
        .await
        .unwrap();
}

async fn receive(socket: &mut Socket) -> ServerMessage {
    let message = timeout(BACKSTOP, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let Message::Binary(bytes) = message else {
        panic!("expected CRAB delivery, got {message:?}")
    };
    ServerMessage::decode(&bytes).unwrap()
}

async fn frame(socket: &mut Socket) -> FrameMessage {
    let ServerMessage::Frame(frame) = receive(socket).await else {
        panic!("expected frame")
    };
    frame
}

async fn received_through(socket: &mut Socket) {
    socket.send(Message::Ping(vec![7].into())).await.unwrap();
    let message = timeout(BACKSTOP, socket.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(message, Message::Pong(vec![7].into()));
}

async fn subscribe(socket: &mut Socket, sub_id: u32) {
    send_subscribe(socket, sub_id).await;
    expect_subscription(socket, sub_id).await;
}

async fn send_subscribe(socket: &mut Socket, sub_id: u32) {
    send(
        socket,
        ClientMessage::Subscribe(SubscribeMessage {
            sub_id,
            request_id: 1,
            space: SPACE.to_vec(),
            instance: vec![8; 32],
            view: 4,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 3,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
        }),
    )
    .await;
}

async fn expect_subscription(socket: &mut Socket, sub_id: u32) {
    let ServerMessage::First(first) = receive(socket).await else {
        panic!("expected first delivery")
    };
    assert_eq!((first.seq, first.sub_id, first.request_id), (1, sub_id, 1));
}

fn event(id: u8) -> EventMessage {
    EventMessage {
        plan: None,
        client_event_id: vec![id],
        space: SPACE.to_vec(),
        instance: vec![8; 32],
        handler: 9,
        created_at_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as f64,
        owning_row: None,
        arguments: vec![],
        session_values: vec![],
        dependencies: vec![],
        evidence: None,
    }
}

fn gate() -> (Gate, oneshot::Receiver<()>, thread_channel::Sender<()>) {
    gate_at(GateAt::Batch(1))
}

fn gate_at(at: GateAt) -> (Gate, oneshot::Receiver<()>, thread_channel::Sender<()>) {
    let (entered, entry) = oneshot::channel();
    let (release, blocked) = thread_channel::channel();
    (
        Gate {
            at,
            entered,
            release: blocked,
        },
        entry,
        release,
    )
}

fn check_unauthorized(result: Result<Socket, tungstenite::Error>) {
    let Err(tungstenite::Error::Http(response)) = result else {
        panic!("expected HTTP rejection")
    };
    assert_eq!(response.status(), 401);
}

async fn challenge(socket: &mut Socket) -> Challenge {
    let Some(Ok(Message::Text(message))) = timeout(BACKSTOP, socket.next()).await.unwrap() else {
        panic!("expected authentication challenge");
    };
    serde_json::from_str(message.as_str()).unwrap()
}

async fn send_proof(socket: &mut Socket, proof: String) {
    socket.send(Message::Text(proof.into())).await.unwrap();
}

async fn expect_close(socket: &mut Socket) {
    assert!(matches!(
        timeout(BACKSTOP, socket.next()).await.unwrap(),
        Some(Ok(Message::Close(_)))
    ));
}

#[tokio::test]
async fn authenticates_each_connection_before_accepting_application_messages() {
    let mut server = TestServer::start(Limits::default(), None, Duration::from_secs(30), 0).await;
    check_unauthorized(server.upgrade(false, None).await);
    let mut unauthenticated = server.upgrade(true, None).await.unwrap();
    let first = challenge(&mut unauthenticated).await;
    send(&mut unauthenticated, ClientMessage::Event(event(1))).await;
    expect_close(&mut unauthenticated).await;

    let mut invalid_signature = server.upgrade(true, None).await.unwrap();
    let second = challenge(&mut invalid_signature).await;
    assert_ne!(first.nonce, second.nonce);
    let expected = server.server_key.did().to_string();
    let mut proof = second.proof(&server.keys[0], &expected).unwrap();
    let last = proof.pop().unwrap();
    proof.push(if last == '0' { '1' } else { '0' });
    send_proof(&mut invalid_signature, proof).await;
    expect_close(&mut invalid_signature).await;

    let mut outsider = server.upgrade(true, None).await.unwrap();
    let untrusted = SigningKey::from_seed(&[4; 32]);
    let proof = challenge(&mut outsider)
        .await
        .proof(&untrusted, &expected)
        .unwrap();
    send_proof(&mut outsider, proof).await;
    expect_close(&mut outsider).await;
    assert!(server.observed.try_recv().is_err());

    let mut socket = server.connect(0).await;
    subscribe(&mut socket, 7).await;
    let Observation::Subscribed(actor, 7) = server.observation().await else {
        panic!("expected subscription")
    };
    assert_eq!(actor.principal.0, server.keys[0].did().digest());
    server.stop().await;
}

#[tokio::test]
async fn closes_an_expired_authentication_exchange() {
    let mut server = TestServer::start(Limits::default(), None, Duration::ZERO, 0).await;
    let mut socket = server.upgrade(true, None).await.unwrap();
    match timeout(BACKSTOP, socket.next()).await.unwrap() {
        Some(Ok(Message::Text(_))) => expect_close(&mut socket).await,
        Some(Ok(Message::Close(_))) => {}
        other => panic!("expected the authentication exchange to close, got {other:?}"),
    }
    assert!(server.observed.try_recv().is_err());
    server.stop().await;
}

#[tokio::test]
async fn t_call_8_queue_rejects_without_consuming_the_retry_key() {
    let limits = Limits {
        max_batch_fuel: 9,
        ..Limits::default()
    };
    let mut server = TestServer::start(limits, None, Duration::from_secs(30), 0).await;
    let mut socket = server.connect(0).await;
    for class in [
        ReasonClass::Expired,
        ReasonClass::Budget,
        ReasonClass::Invalid,
        ReasonClass::NotFound,
    ] {
        let mut request = event(1);
        match class {
            ReasonClass::Expired => request.created_at_ms = 0.0,
            ReasonClass::Budget => request.handler = 10,
            ReasonClass::Invalid => request.instance.truncate(31),
            ReasonClass::NotFound => request.space = vec![99],
            _ => unreachable!(),
        }
        send(&mut socket, ClientMessage::Event(request)).await;
        let reply = frame(&mut socket).await;
        assert_eq!(
            reply.replies[0].kind,
            Outcome::Rejected {
                reason: Reason::new(class)
            }
        );
        assert!(server.observed.try_recv().is_err());
    }
    send(&mut socket, ClientMessage::Event(event(1))).await;
    assert!(matches!(
        frame(&mut socket).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    server.stop().await;
}

#[tokio::test]
async fn binds_events_to_the_authenticated_principal_and_redelivers_durable_retries() {
    let mut server = TestServer::start(Limits::default(), None, Duration::from_secs(30), 0).await;
    let mut socket = server.connect(0).await;
    let actual = server.keys[0].did().digest();
    let other = server.keys[1].did().digest();
    let mut spoof = event(1);
    spoof.arguments = other.to_vec();
    spoof.session_values = other.to_vec();
    spoof.evidence = Some(other.to_vec());
    send(&mut socket, ClientMessage::Event(spoof.clone())).await;
    let expected = Outcome::Committed {
        allocations: actual.to_vec(),
    };
    assert_eq!(frame(&mut socket).await.outcomes[0].kind, expected);
    let Observation::Batch { events, .. } = server.observation().await else {
        panic!("expected batch")
    };
    assert_eq!(events, vec![(vec![1], PrincipalId(actual))]);

    let mut resumed = server.connect(0).await;
    send(&mut resumed, ClientMessage::Event(spoof)).await;
    assert_eq!(frame(&mut resumed).await.outcomes[0].kind, expected);
    assert!(server.observed.try_recv().is_err());

    let dir = server.stop().await;
    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let committed = store
        .reader()
        .unwrap()
        .read(|snapshot| read_batch(snapshot, 0, 1))
        .unwrap()
        .unwrap();
    assert_eq!(committed.events[0].principal, actual);
    assert_eq!(committed.events[0].arguments[0].value, other);
    assert_eq!(
        committed.events[0].evidence.as_deref(),
        Some(other.as_slice())
    );
    assert_eq!(committed.events[0].admitted_at_ms % 1_000, 0);
}

#[tokio::test]
async fn an_in_flight_retry_shares_the_original_commit() {
    let (gate, entered, release) = gate();
    let mut server =
        TestServer::start(Limits::default(), Some(gate), Duration::from_secs(30), 0).await;
    let mut original = server.connect(0).await;
    let mut resumed = server.connect(0).await;
    send(&mut original, ClientMessage::Event(event(1))).await;
    timeout(BACKSTOP, entered).await.unwrap().unwrap();
    send(&mut resumed, ClientMessage::Event(event(1))).await;
    received_through(&mut resumed).await;
    release.send(()).unwrap();

    let first = frame(&mut original).await.outcomes.remove(0);
    assert!(matches!(first.kind, Outcome::Committed { .. }));
    assert_eq!(frame(&mut resumed).await.outcomes, [first]);
    let Observation::Batch { events, .. } = server.observation().await else {
        panic!("expected the original batch");
    };
    assert_eq!(events.len(), 1);
    assert!(server.observed.try_recv().is_err());
    server.stop().await;
}

#[tokio::test]
async fn commits_one_hundred_queued_events_in_one_transaction_and_sync() {
    let (gate, entered, release) = gate();
    let limits = Limits {
        events_per_principal_instance_per_second: 1_000,
        ..Limits::default()
    };
    let mut server = TestServer::start(limits, Some(gate), Duration::from_secs(30), 0).await;
    let mut alice = server.connect(0).await;
    let mut bob = server.connect(1).await;
    send(&mut alice, ClientMessage::Event(event(0))).await;
    timeout(BACKSTOP, entered).await.unwrap().unwrap();

    let mut want = Vec::new();
    for id in 1..=100 {
        let (index, socket) = if id <= 40 {
            (0, &mut alice)
        } else {
            (1, &mut bob)
        };
        send(socket, ClientMessage::Event(event(id))).await;
        if matches!(id, 40 | 100) {
            received_through(socket).await;
        }
        want.push((vec![id], PrincipalId(server.keys[index].did().digest())));
    }
    release.send(()).unwrap();

    assert_eq!(frame(&mut alice).await.outcomes[0].client_event_id, vec![0]);
    let alice = frame(&mut alice).await;
    let bob = frame(&mut bob).await;
    let outcomes: Vec<_> = alice.outcomes.into_iter().chain(bob.outcomes).collect();
    assert_eq!(outcomes.len(), 100);
    for (outcome, (id, principal)) in outcomes.iter().zip(&want) {
        assert_eq!(&outcome.client_event_id, id);
        assert_eq!(
            outcome.kind,
            Outcome::Committed {
                allocations: principal.0.to_vec()
            }
        );
    }
    assert!(
        matches!(server.observation().await, Observation::Batch { events, .. } if events.len() == 1)
    );
    let Observation::Batch {
        events,
        work,
        ingress_work,
    } = server.observation().await
    else {
        panic!("expected batch")
    };
    assert_eq!(events, want);
    assert_one_commit(work, ingress_work);
    server.stop().await;
}

fn assert_one_commit(work: Work, ingress_work: Work) {
    assert_eq!(
        work.transactions + ingress_work.transactions,
        1,
        "{work:?} {ingress_work:?}"
    );
    assert_eq!(
        work.syncs + ingress_work.syncs,
        1,
        "{work:?} {ingress_work:?}"
    );
    #[cfg(target_os = "macos")]
    assert_eq!(
        work.full_syncs + ingress_work.full_syncs,
        1,
        "{work:?} {ingress_work:?}"
    );
}

#[tokio::test]
async fn commits_the_first_hundred_events_after_parking_in_one_transaction_and_sync() {
    let server = TestServer::start(Limits::default(), None, Duration::from_secs(30), 0).await;
    assert!(matches!(
        Store::open(server.dir.path().join("space.sqlite")),
        Err(StoreError::SpaceLocked)
    ));
    let mut socket = server.connect(0).await;
    send(&mut socket, ClientMessage::Event(event(0))).await;
    assert!(matches!(
        frame(&mut socket).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    let dir = server.stop().await;

    let (gate, entered, release) = gate_at(GateAt::Subscribe);
    let mut server = TestServer::open(
        dir,
        Limits::default(),
        Some(gate),
        Duration::from_secs(30),
        0,
    )
    .await;
    let mut socket = server.connect(0).await;
    let subscribe_task = tokio::spawn(async move {
        subscribe(&mut socket, 7).await;
        socket
    });
    timeout(BACKSTOP, entered).await.unwrap().unwrap();
    let mut writer = server.connect(1).await;
    for id in 1..=100 {
        send(&mut writer, ClientMessage::Event(event(id))).await;
    }
    received_through(&mut writer).await;
    release.send(()).unwrap();
    let _subscriber = subscribe_task.await.unwrap();
    let outcomes = frame(&mut writer).await.outcomes;
    assert_eq!(outcomes.len(), 100);
    assert!(
        outcomes
            .iter()
            .all(|outcome| matches!(outcome.kind, Outcome::Committed { .. }))
    );
    assert!(matches!(
        server.observation().await,
        Observation::Subscribed(_, 7)
    ));
    let Observation::Batch {
        events,
        work,
        ingress_work,
    } = server.observation().await
    else {
        panic!("expected the first batch after reopening");
    };
    assert_eq!(events.len(), 100);
    assert_one_commit(work, ingress_work);

    let dir = server.stop().await;
    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let (before, after) = store
        .reader()
        .unwrap()
        .read(|snapshot| {
            Ok((
                read_batch(snapshot, 0, 1)?.unwrap(),
                read_batch(snapshot, 0, 2)?.unwrap(),
            ))
        })
        .unwrap();
    assert_eq!(after.events.len(), 100);
    assert!(after.events[0].ingress > before.events[0].ingress);
    assert!(after.header.coarse_time_ms >= before.header.coarse_time_ms);
}

#[tokio::test]
async fn broadcasts_confirmed_deltas_and_releases_each_subscription() {
    let mut server = TestServer::start(Limits::default(), None, Duration::from_secs(30), 0).await;
    let mut alice = server.connect(0).await;
    let mut bob = server.connect(1).await;
    subscribe(&mut alice, 7).await;
    subscribe(&mut bob, 9).await;
    let Observation::Subscribed(a, 7) = server.observation().await else {
        panic!("expected Alice")
    };
    let Observation::Subscribed(b, 9) = server.observation().await else {
        panic!("expected Bob")
    };
    assert_ne!(a, b);

    for seq in 2..=3 {
        send(&mut alice, ClientMessage::Event(event(seq as u8))).await;
        let sent = frame(&mut alice).await;
        let watched = frame(&mut bob).await;
        assert_eq!((sent.seq, watched.seq), (seq, seq));
        assert_eq!((sent.deltas[0].sub_id, watched.deltas[0].sub_id), (7, 9));
        assert_eq!(sent.deltas[0].delta, watched.deltas[0].delta);
        assert_eq!(sent.outcomes.len(), 1);
        assert!(watched.outcomes.is_empty());
        assert!(matches!(
            server.observation().await,
            Observation::Batch { .. }
        ));
    }

    send(
        &mut alice,
        ClientMessage::Window(WindowMessage {
            sub_id: 7,
            request_id: 44,
            window: ViewWindow {
                cursor: vec![5],
                count: 2,
            },
        }),
    )
    .await;
    let moved = frame(&mut alice).await;
    assert_eq!(moved.seq, 4);
    assert_eq!(moved.deltas[0].request_id, Some(44));
    assert_eq!(moved.deltas[0].delta, vec![5]);
    send(
        &mut alice,
        ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 7 }),
    )
    .await;
    assert!(matches!(server.observation().await, Observation::Released(actor, 7) if actor == a));
    bob.close(None).await.unwrap();
    assert!(matches!(server.observation().await, Observation::Released(actor, 9) if actor == b));
    server.stop().await;
}

#[tokio::test]
async fn reports_busy_for_a_full_queue_and_later_dependents_after_it_drains() {
    let (gate, entered, release) = gate();
    let limits = Limits {
        max_queued_requests: 1,
        ..Limits::default()
    };
    let retry_after_ms = limits.retry_after_ms;
    let mut server = TestServer::start(limits, Some(gate), Duration::from_secs(30), 0).await;
    let mut socket = server.connect(0).await;
    send(&mut socket, ClientMessage::Event(event(0))).await;
    timeout(BACKSTOP, entered).await.unwrap().unwrap();
    send(&mut socket, ClientMessage::Event(event(1))).await;
    send(&mut socket, ClientMessage::Event(event(2))).await;
    let full = frame(&mut socket).await;
    assert_eq!(full.outcomes[0].client_event_id, vec![2]);
    assert_eq!(full.outcomes[0].kind, Outcome::Busy { retry_after_ms });
    release.send(()).unwrap();
    for id in 0..=1 {
        let committed = frame(&mut socket).await;
        assert_eq!(committed.outcomes[0].client_event_id, vec![id]);
        assert!(matches!(
            committed.outcomes[0].kind,
            Outcome::Committed { .. }
        ));
        assert!(matches!(
            server.observation().await,
            Observation::Batch { .. }
        ));
    }

    let mut dependent = event(3);
    dependent.dependencies.push(vec![2]);
    send(&mut socket, ClientMessage::Event(dependent.clone())).await;
    let blocked = frame(&mut socket).await;
    assert_eq!(blocked.outcomes[0].client_event_id, vec![3]);
    assert_eq!(blocked.outcomes[0].kind, Outcome::Busy { retry_after_ms });

    for request in [event(2), dependent] {
        let id = request.client_event_id.clone();
        send(&mut socket, ClientMessage::Event(request)).await;
        let committed = frame(&mut socket).await;
        assert_eq!(committed.outcomes[0].client_event_id, id);
        assert!(matches!(
            committed.outcomes[0].kind,
            Outcome::Committed { .. }
        ));
    }
    server.stop().await;
}

#[tokio::test]
async fn redelivers_a_committed_retry_while_the_queue_is_full() {
    let (gate, entered, release) = gate_at(GateAt::Batch(2));
    let limits = Limits {
        max_queued_requests: 1,
        ..Limits::default()
    };
    let mut server = TestServer::start(limits, Some(gate), Duration::from_secs(30), 0).await;
    let mut socket = server.connect(0).await;
    let original = event(1);
    send(&mut socket, ClientMessage::Event(original.clone())).await;
    let committed = frame(&mut socket).await.outcomes.remove(0);
    assert!(matches!(committed.kind, Outcome::Committed { .. }));
    let _ = server.observation().await;

    send(&mut socket, ClientMessage::Event(event(2))).await;
    timeout(BACKSTOP, entered).await.unwrap().unwrap();
    send(&mut socket, ClientMessage::Event(event(3))).await;
    send(&mut socket, ClientMessage::Event(event(4))).await;
    assert!(matches!(
        frame(&mut socket).await.outcomes[0].kind,
        Outcome::Busy { .. }
    ));

    let mut resumed = server.connect(0).await;
    send(&mut resumed, ClientMessage::Event(original)).await;
    assert_eq!(frame(&mut resumed).await.outcomes, [committed]);
    assert!(server.observed.try_recv().is_err());
    release.send(()).unwrap();
    server.stop().await;
}

#[tokio::test]
async fn rate_limited_events_leave_another_principals_event_and_view_runnable() {
    let (gate, entered, release) = gate();
    let limits = Limits {
        events_per_principal_instance_per_second: 1,
        ..Limits::default()
    };
    let server = TestServer::start(limits, Some(gate), Duration::from_secs(30), 0).await;
    let mut alice = server.connect(0).await;
    let mut bob = server.connect(1).await;
    let mut viewer = server.connect(1).await;
    send(&mut alice, ClientMessage::Event(event(1))).await;
    timeout(BACKSTOP, entered).await.unwrap().unwrap();
    // Sending several events covers a burst that straddles a rate-window boundary.
    for id in 2..=4 {
        send(&mut alice, ClientMessage::Event(event(id))).await;
    }
    let busy = frame(&mut alice).await.outcomes.remove(0);
    assert!(matches!(busy.kind, Outcome::Busy { .. }));
    send(&mut bob, ClientMessage::Event(event(5))).await;
    received_through(&mut bob).await;
    send_subscribe(&mut viewer, 7).await;
    received_through(&mut viewer).await;
    release.send(()).unwrap();

    let outcome = frame(&mut bob).await.outcomes.remove(0);
    assert_eq!(outcome.client_event_id, [5]);
    assert!(matches!(outcome.kind, Outcome::Committed { .. }));
    expect_subscription(&mut viewer, 7).await;
    server.stop().await;
}

#[tokio::test]
async fn serves_configured_assets_plan_bytes_and_installed_hashes() {
    let server = TestServer::start(Limits::default(), None, Duration::from_secs(30), 0).await;
    let (headers, index) = server.http("GET", "/", None).await;
    assert!(headers.starts_with("HTTP/1.1 200"));
    assert_eq!(index, b"<main>Row client</main>");
    let (headers, wasm) = server.http("GET", "/core.wasm", None).await;
    assert!(headers.contains("content-type: application/wasm"));
    assert_eq!(wasm, b"\0asm");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            server.dir.path().join("space.sqlite"),
            server.dir.path().join("public/outside"),
        )
        .unwrap();
        let (headers, _) = server.http("GET", "/outside", None).await;
        assert!(headers.starts_with("HTTP/1.1 404"));
    }
    let hash: String = server
        .plan_hash
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let (headers, bytes) = server
        .http("GET", &format!("/plans/{hash}.plan"), None)
        .await;
    assert!(headers.starts_with("HTTP/1.1 200"));
    assert_eq!(bytes, server.plan);
    let (_, health) = server.http("GET", "/health", None).await;
    let health: serde_json::Value = serde_json::from_slice(&health).unwrap();
    assert_eq!(health["status"], "ready");
    assert_eq!(health["space"], "0300");
    assert_eq!(health["installed_plan_hashes"], serde_json::json!([hash]));
    server.stop().await;
}

#[tokio::test]
async fn development_tabs_use_distinct_signers_and_the_same_one_use_proof_path() {
    let mut server = TestServer::start(Limits::default(), None, Duration::from_secs(30), 2).await;
    let origin = format!("http://{}", server.address);
    check_unauthorized(server.upgrade(true, None).await);
    let mut principals = Vec::new();
    let mut sockets = Vec::new();
    for index in 0..2 {
        let mut socket = server.upgrade(true, Some(&origin)).await.unwrap();
        let challenge = challenge(&mut socket).await;
        let body = serde_json::to_vec(&challenge).unwrap();
        let path = format!("/auth/dev/{index}");
        let (headers, _) = server
            .http_json("POST", &path, Some("http://untrusted.invalid"), &body)
            .await;
        assert!(headers.starts_with("HTTP/1.1 403"));
        let (headers, body) = server.http_json("POST", &path, Some(&origin), &body).await;
        assert!(headers.starts_with("HTTP/1.1 200"));
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        send_proof(&mut socket, body["proof"].as_str().unwrap().to_owned()).await;
        subscribe(&mut socket, index as u32).await;
        let Observation::Subscribed(acting, _) = server.observation().await else {
            panic!("expected subscription")
        };
        principals.push(acting.principal);
        // Leave cleanup to server shutdown so it cannot race the next observation.
        sockets.push(socket);
    }
    assert_ne!(principals[0], principals[1]);
    server.stop().await;
}

#[tokio::test]
async fn drains_the_accepted_queue_with_event_byte_and_fuel_caps() {
    let wire_size = ClientMessage::Event(event(1)).encode().unwrap().len();
    let byte_cap = 256;
    assert!(2 * wire_size <= byte_cap);
    let cases = [
        (
            Limits {
                max_batch_events: 2,
                ..Limits::default()
            },
            vec![2, 1],
        ),
        (
            Limits {
                max_batch_bytes: byte_cap,
                ..Limits::default()
            },
            vec![1, 1, 1],
        ),
        (
            Limits {
                max_sequencer_bytes: byte_cap,
                ..Limits::default()
            },
            vec![1, 1, 1],
        ),
        (
            Limits {
                max_batch_fuel: 18,
                ..Limits::default()
            },
            vec![2, 1],
        ),
    ];
    for (limits, expected_sizes) in cases {
        let (gate, entered, release) = gate();
        let server = TestServer::start(limits, Some(gate), Duration::from_secs(30), 0).await;
        let mut socket = server.connect(0).await;
        send(&mut socket, ClientMessage::Event(event(0))).await;
        timeout(BACKSTOP, entered).await.unwrap().unwrap();
        for id in 1..=3 {
            send(&mut socket, ClientMessage::Event(event(id))).await;
        }
        received_through(&mut socket).await;

        let stop = tokio::spawn(server.stop());
        release.send(()).unwrap();
        let mut committed = Vec::new();
        for count in std::iter::once(1_usize).chain(expected_sizes) {
            let frame = frame(&mut socket).await;
            assert_eq!(frame.outcomes.len(), count);
            committed.extend(
                frame
                    .outcomes
                    .into_iter()
                    .map(|outcome| outcome.client_event_id[0]),
            );
        }
        assert_eq!(committed, [0, 1, 2, 3]);
        assert!(matches!(
            timeout(BACKSTOP, socket.next()).await.unwrap(),
            Some(Ok(Message::Close(_)))
        ));
        timeout(BACKSTOP, stop).await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn parks_and_closes_an_unfinished_static_response_on_shutdown() {
    let (gate, entered, release) = gate();
    let server = TestServer::start(Limits::default(), Some(gate), Duration::from_secs(30), 0).await;
    let body_size = 32 * 1024 * 1024;
    let asset = std::fs::File::create(server.dir.path().join("public/large.bin")).unwrap();
    asset.set_len(body_size).unwrap();
    drop(asset);

    let mut slow = TcpStream::connect(server.address).await.unwrap();
    slow.write_all(
        format!(
            "GET /large.bin HTTP/1.1\r\nHost: {}\r\n\r\n",
            server.address
        )
        .as_bytes(),
    )
    .await
    .unwrap();
    let mut prefix = [0; 12];
    timeout(BACKSTOP, slow.read_exact(&mut prefix))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(&prefix, b"HTTP/1.1 200");

    let mut socket = server.connect(0).await;
    send(&mut socket, ClientMessage::Event(event(1))).await;
    timeout(BACKSTOP, entered).await.unwrap().unwrap();
    let stopped = tokio::spawn(server.stop());
    release.send(()).unwrap();
    assert!(matches!(
        frame(&mut socket).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    expect_close(&mut socket).await;
    let dir = stopped.await.unwrap();

    let mut remaining = Vec::new();
    let received = timeout(BACKSTOP, slow.read_to_end(&mut remaining))
        .await
        .unwrap();
    if let Err(error) = received {
        assert_eq!(error.kind(), std::io::ErrorKind::ConnectionReset);
    }
    assert!((remaining.len() as u64) < body_size);
    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    assert!(
        store
            .reader()
            .unwrap()
            .read(|snapshot| read_batch(snapshot, 0, 1))
            .unwrap()
            .is_some()
    );
}

fn vectors() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../identity/tests/vectors/hybrid-identity.json"
    ))
    .unwrap()
}

fn vector_key() -> SigningKey {
    let seed = hex::decode(vectors()["seeds"][0]["seed"].as_str().unwrap()).unwrap();
    SigningKey::from_seed(&seed.try_into().unwrap())
}

#[tokio::test]
async fn t_ident_13_only_principal_proofs_open_a_session() {
    let mut server = TestServer::start(Limits::default(), None, Duration::from_secs(30), 0).await;
    let corpus = vectors();
    let legacy = corpus["seeds"][0]["ed25519Did"].as_str().unwrap();
    let key = &server.keys[0];
    let expected = server.server_key.did().as_str();
    let cases = &corpus["signatures"];
    for (index, len) in [(7, 64), (11, 5325), (6, 5261)] {
        let mut socket = server.upgrade(true, None).await.unwrap();
        let issued = challenge(&mut socket).await;
        let signature = cases[index]["signature"].as_str().unwrap();
        assert_eq!(signature.len(), 2 * len);
        send_proof(
            &mut socket,
            format!("cf-auth.{}.{}.{signature}", issued.nonce, key.did()),
        )
        .await;
        expect_close(&mut socket).await;
    }
    let mut bound = server.upgrade(true, None).await.unwrap();
    let issued = challenge(&mut bound).await;
    let binding = corpus["bindingStatements"][0]["signature"]
        .as_str()
        .unwrap();
    let proof = issued.proof(key, expected).unwrap();
    send_proof(&mut bound, format!("{proof}{binding}")).await;
    expect_close(&mut bound).await;
    let mut socket = server.upgrade(true, None).await.unwrap();
    let issued = challenge(&mut socket).await;
    let proof = issued.proof(key, expected).unwrap();
    assert_eq!(proof.rsplit('.').next().unwrap().len(), 10522);
    send_proof(&mut socket, proof.replace(key.did().as_str(), legacy)).await;
    expect_close(&mut socket).await;
    let mut socket = server.connect(0).await;
    subscribe(&mut socket, 7).await;
    let Observation::Subscribed(actor, 7) = server.observation().await else {
        panic!("expected authenticated subscription")
    };
    assert_eq!(actor.principal.0, vector_key().did().digest());
    server.stop().await;
}

#[test]
fn t_ident_13_review_binds_the_principal_context_and_refuses_transition_statements() {
    use commonfabric_core_exec::label_test::Authenticate;
    use commonfabric_core_kernel::trusted::VerifiedSigner;
    use commonfabric_core_server::plans::ReviewCrypto;
    use commonfabric_core_server::{
        auth::{parse_did, space_digest},
        plans::ReviewedSurface,
    };

    let corpus = vectors();
    let key = vector_key();
    let surface = ReviewedSurface(key.did().clone());
    let legacy = corpus["seeds"][0]["ed25519Did"].as_str().unwrap();
    assert!(parse_did(legacy).is_none());
    assert!(space_digest(legacy).is_none());
    assert_eq!(space_digest(key.did().as_str()), Some(key.did().digest()));
    let cases = &corpus["signatures"];
    let payload = hex::decode(cases[0]["payload"].as_str().unwrap()).unwrap();
    for index in [0, 6, 7, 11] {
        assert_eq!(cases[index]["payload"], cases[0]["payload"]);
        let proof = hex::decode(cases[index]["signature"].as_str().unwrap()).unwrap();
        assert_eq!(surface.verify(&payload, &proof), index == 0);
        assert_eq!(
            VerifiedSigner::verify(&ReviewCrypto, key.did().digest(), &payload, &proof).is_some(),
            index == 0
        );
    }
    for kind in ["bindingStatements", "replacementStatements"] {
        let statement = &corpus[kind][0];
        let bytes = hex::decode(statement["bytes"].as_str().unwrap()).unwrap();
        let proof = hex::decode(statement["signature"].as_str().unwrap()).unwrap();
        assert!(!surface.verify(&bytes, &proof));
        assert!(key.try_sign(&bytes).is_err());
    }
}

#[test]
fn t_ident_13_refuses_a_legacy_server_principal_or_space_at_startup() {
    use serde_json::json;
    use std::process::Command;
    let dir = tempfile::tempdir().unwrap();
    let signer = vector_key();
    let did = signer.did().as_str();
    let legacy = &vectors()["seeds"][0]["ed25519Did"];
    for field in ["server", "principals", "space"] {
        let mut config = json!({"listen":"127.0.0.1:0","database":"test.sqlite","static_dir":".","server":did,"space":did,"principals":[did]});
        config[field] = if field == "principals" {
            json!([legacy])
        } else {
            legacy.clone()
        };
        std::fs::write(dir.path().join("config.json"), config.to_string()).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_commonfabric-row-server"))
            .current_dir(dir.path())
            .arg("config.json")
            .output()
            .unwrap();
        assert!(!result.status.success());
        let reason = String::from_utf8(result.stderr).unwrap();
        assert!(reason.contains(field.trim_end_matches('s')), "{reason}");
    }
}

#[test]
fn t_ident_13_succession_signer_requires_the_entire_principal_proof() {
    use commonfabric_core_ir::plan::{PlanHash, Succession};
    use commonfabric_core_kernel::trusted::VerifiedSigner;
    use commonfabric_core_server::plans::ReviewCrypto;
    let key = vector_key();
    let signer = key.did().digest();
    let claim = Succession {
        lineage: LineageId([1; 32]),
        predecessor_plan_hash: PlanHash([2; 32]),
        successor_plan_hash: PlanHash([3; 32]),
        bundle_hash: None,
        signer,
    };
    let bytes = claim.signing_bytes().unwrap();
    let proof = key.try_sign(&bytes).unwrap();
    let verify = |proof: &[u8]| VerifiedSigner::verify(&ReviewCrypto, signer, &bytes, proof);
    assert_eq!(verify(&proof).unwrap().key(), signer);
    assert!(verify(&proof[..64]).is_none());
    let binding = hex::decode(
        vectors()["bindingStatements"][0]["signature"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(verify(&[proof.as_slice(), &binding].concat()).is_none());
    let other = SigningKey::from_seed(&[23; 32]);
    assert!(verify(&other.try_sign(&bytes).unwrap()).is_none());
}
