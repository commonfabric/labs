#![cfg(not(target_arch = "wasm32"))]

use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    sync::{Arc, mpsc as thread_channel},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_ir::plan::{
    ExecutablePlan, Header, LineageId, Plan, encode_plan, executable_hash,
};
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, Challenge, PROTOCOL, did},
    http::{HttpConfig, PlanAssets, serve},
    protocol::{
        ClientMessage, Dictionaries, EventMessage, FirstMessage, FrameMessage, Outcome, Positions,
        ServerMessage, SubscribeMessage, SubscriptionDelta, UnsubscribeMessage, ViewWindow,
        WindowMessage,
    },
    queue::{
        AdmittedRequest, BatchDelivery, CoreRead, FrameDelivery, Limits, Space, SpaceConfig,
        SpaceCore, SpaceResources, ViewReply,
    },
    session::{ActingSession, SessionId},
};
use commonfabric_core_store::{
    binding::{Store, Work},
    events::PrincipalId,
    log::{EventOutcome, LoggedArgument, read_batch},
    sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent},
};
use commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;
use ed25519_dalek::SigningKey;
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

struct Gate {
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

impl SpaceCore for StoreBackedTestCore {
    fn open(&mut self, store: &mut Store) -> HostResult<()> {
        self.plans.install(store)
    }

    fn subscribe(
        &mut self,
        read: CoreRead<'_, '_>,
        session: ActingSession,
        message: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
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
        let gate = &mut self.gate;
        let mut handler = |event: &QueuedEvent, _: &mut OverlayView<'_>| {
            if let Some(gate) = gate.take() {
                let _ = gate.entered.send(());
                let _ = gate.release.recv();
            }
            Ok(EventOverlay::new(EventOutcome::Accepted(
                event.principal.to_vec(),
            )))
        };
        let options = BatchOptions {
            coarse_time_ms: events.last().unwrap().admitted_at_ms,
            ..BatchOptions::default()
        };
        let report = sequencer.submit(
            events
                .iter()
                .map(|event| {
                    event.queued(
                        self.plan_hash,
                        vec![LoggedArgument {
                            value: event.message.arguments.clone(),
                            label: 0,
                        }],
                    )
                })
                .collect(),
            &mut handler,
            options,
        )?;
        let work = sequencer.store().take_work();
        let ingress_work = resources.admission_store.take_work();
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
        let dir = tempfile::tempdir().unwrap();
        let public = dir.path().join("public");
        std::fs::create_dir(&public).unwrap();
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

        let server_key = SigningKey::from_bytes(&[3; 32]);
        let keys = [
            SigningKey::from_bytes(&[1; 32]),
            SigningKey::from_bytes(&[2; 32]),
        ];
        let auth = Auth::new(
            server_key.verifying_key(),
            keys.iter().map(SigningKey::verifying_key),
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
        let mut stream = TcpStream::connect(self.address).await.unwrap();
        let origin = origin.map_or(String::new(), |origin| format!("Origin: {origin}\r\n"));
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: {}\r\n{origin}Connection: close\r\nContent-Length: 0\r\n\r\n",
            self.address
        );
        stream.write_all(request.as_bytes()).await.unwrap();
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

    async fn challenge(&self) -> Challenge {
        let (header, body) = self.http("GET", "/auth/challenge", None).await;
        assert!(header.starts_with("HTTP/1.1 200"), "{header}");
        serde_json::from_slice(&body).unwrap()
    }

    async fn upgrade(
        &self,
        proof: Option<&str>,
        origin: Option<&str>,
    ) -> Result<Socket, tungstenite::Error> {
        let mut request = format!("ws://{}/ws", self.address)
            .into_client_request()
            .unwrap();
        if let Some(proof) = proof {
            request.headers_mut().insert(
                "sec-websocket-protocol",
                format!("{PROTOCOL}, {proof}").parse().unwrap(),
            );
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
        let challenge = self.challenge().await;
        let proof = challenge
            .proof(&self.keys[index], &did(&self.server_key.verifying_key()))
            .unwrap();
        self.upgrade(Some(&proof), None).await.unwrap()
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
    let ServerMessage::First(first) = receive(socket).await else {
        panic!("expected first delivery")
    };
    assert_eq!((first.seq, first.sub_id, first.request_id), (1, sub_id, 1));
}

fn event(id: u8) -> EventMessage {
    EventMessage {
        client_event_id: vec![id],
        space: SPACE.to_vec(),
        instance: vec![8; 32],
        verb: 9,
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
    let (entered, entry) = oneshot::channel();
    let (release, blocked) = thread_channel::channel();
    (
        Gate {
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

#[tokio::test]
async fn rejects_missing_bad_tampered_and_replayed_proofs_before_core_requests() {
    let mut server = TestServer::start(Limits::default(), None, Duration::from_secs(30), 0).await;
    check_unauthorized(server.upgrade(None, None).await);
    let challenge = server.challenge().await;
    let expected = did(&server.server_key.verifying_key());
    let proof = challenge.proof(&server.keys[0], &expected).unwrap();
    let mut bad = proof.clone();
    let last = bad.pop().unwrap();
    bad.push(if last == '0' { '1' } else { '0' });
    check_unauthorized(server.upgrade(Some(&bad), None).await);
    let other = server.challenge().await;
    let tampered = proof.replacen(&challenge.nonce, &other.nonce, 1);
    check_unauthorized(server.upgrade(Some(&tampered), None).await);
    let outsider = SigningKey::from_bytes(&[4; 32]);
    let wrong_server = Challenge {
        server: did(&outsider.verifying_key()),
        nonce: challenge.nonce.clone(),
    };
    let wrong_binding = wrong_server
        .proof(&server.keys[0], &wrong_server.server)
        .unwrap();
    check_unauthorized(server.upgrade(Some(&wrong_binding), None).await);
    let untrusted = challenge.proof(&outsider, &expected).unwrap();
    check_unauthorized(server.upgrade(Some(&untrusted), None).await);
    assert!(server.observed.try_recv().is_err());

    let mut socket = server.upgrade(Some(&proof), None).await.unwrap();
    check_unauthorized(server.upgrade(Some(&proof), None).await);
    subscribe(&mut socket, 7).await;
    let Observation::Subscribed(actor, 7) = server.observation().await else {
        panic!("expected subscription")
    };
    assert_eq!(actor.principal.0, server.keys[0].verifying_key().to_bytes());
    server.stop().await;
}

#[tokio::test]
async fn rejects_expired_proofs_at_upgrade() {
    let mut server = TestServer::start(Limits::default(), None, Duration::ZERO, 0).await;
    let challenge = server.challenge().await;
    let proof = challenge
        .proof(&server.keys[0], &did(&server.server_key.verifying_key()))
        .unwrap();
    check_unauthorized(server.upgrade(Some(&proof), None).await);
    assert!(server.observed.try_recv().is_err());
    server.stop().await;
}

#[tokio::test]
async fn binds_events_to_the_authenticated_principal_and_redelivers_durable_retries() {
    let mut server = TestServer::start(Limits::default(), None, Duration::from_secs(30), 0).await;
    let mut socket = server.connect(0).await;
    let actual = server.keys[0].verifying_key().to_bytes();
    let other = server.keys[1].verifying_key().to_bytes();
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
        want.push((
            vec![id],
            PrincipalId(server.keys[index].verifying_key().to_bytes()),
        ));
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
    server.stop().await;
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
    let (headers, _) = server
        .http("POST", "/auth/dev/0", Some("http://untrusted.invalid"))
        .await;
    assert!(headers.starts_with("HTTP/1.1 403"));
    let mut principals = Vec::new();
    let mut sockets = Vec::new();
    for index in 0..2 {
        let (headers, body) = server
            .http("POST", &format!("/auth/dev/{index}"), Some(&origin))
            .await;
        assert!(headers.starts_with("HTTP/1.1 200"));
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        let proof = body["proof"].as_str().unwrap();
        assert!(
            proof
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))
        );
        check_unauthorized(server.upgrade(Some(proof), None).await);
        let mut socket = server.upgrade(Some(proof), Some(&origin)).await.unwrap();
        check_unauthorized(server.upgrade(Some(proof), Some(&origin)).await);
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
async fn drains_the_accepted_queue_on_shutdown_with_both_batch_caps() {
    let wire_size = ClientMessage::Event(event(1)).encode().unwrap().len();
    for (max_batch_events, max_batch_bytes, expected_sizes) in [
        (2, 1_024, vec![2, 1]),
        (100, 2 * wire_size - 1, vec![1, 1, 1]),
    ] {
        let (gate, entered, release) = gate();
        let limits = Limits {
            max_batch_events,
            max_batch_bytes,
            ..Limits::default()
        };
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
