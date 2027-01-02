#![cfg(not(target_arch = "wasm32"))]

use std::{
    collections::{BTreeMap, BTreeSet},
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
    http::PlanAssets,
    protocol::{
        ClientMessage, Dictionaries, EventMessage, FirstMessage, FrameMessage, Outcome, Positions,
        ReasonClass, ReceivedReason, ServerMessage, SubscribeMessage, SubscriptionDelta,
        UnsubscribeMessage, ViewWindow, WindowMessage,
    },
    queue::{
        AdmittedRequest, BatchDelivery, BatchEnd, CoreRead, EventInput, EventPreparer,
        FrameDelivery, Limits, Space, SpaceConfig, SpaceCore, SpaceResources, ViewReply,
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
use tokio::{
    sync::{mpsc, oneshot},
    time::timeout,
};
const BACKSTOP: Duration = Duration::from_secs(10);
const SPACE: [u8; 2] = [3, 0];

struct Socket {
    queue: Arc<super::Queue>,
    session: Arc<crate::session::Session>,
    output: mpsc::Receiver<crate::session::Outbound>,
}
impl Drop for Socket {
    fn drop(&mut self) {
        self.queue.disconnect(&self.session);
    }
}

#[derive(Debug)]
enum Observation {
    Subscribed(ActingSession, u32),
    Released(ActingSession, u32),
    Batch {
        events: Vec<(Vec<u8>, PrincipalId)>,
        work: Work,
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

    fn batch_end(&self) -> BatchEnd {
        Box::new(|event| event.arguments == ENDS_BATCH)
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
        let mut work = sequencer.store().take_work();
        work += resources.admission_work;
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
        })?;
        Ok(BatchDelivery {
            disconnect: vec![],
            refusals: vec![],
            reopens: vec![],
            outcomes,
            frames,
            streams: vec![],
        })
    }
}

struct TestServer {
    keys: [SigningKey; 2],
    observed: mpsc::UnboundedReceiver<Observation>,
    space: Space,
    dir: tempfile::TempDir,
}
impl TestServer {
    async fn start(limits: Limits, gate: Option<Gate>) -> Self {
        Self::open(tempfile::tempdir().unwrap(), limits, gate).await
    }
    async fn open(dir: tempfile::TempDir, limits: Limits, gate: Option<Gate>) -> Self {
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

        let keys = [vector_key(), SigningKey::from_seed(&[2; 32])];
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

        Self {
            keys,
            observed: observe,
            space,
            dir,
        }
    }
    async fn connect(&self, index: usize) -> Socket {
        let queue = self.space.queue.clone();
        let actor = PrincipalId(self.keys[index].did().digest());
        let (session, output) = queue.connect(actor, actor).unwrap();
        Socket {
            queue,
            session,
            output,
        }
    }
    async fn observation(&mut self) -> Observation {
        timeout(BACKSTOP, self.observed.recv())
            .await
            .unwrap()
            .unwrap()
    }

    async fn stop(self) -> tempfile::TempDir {
        self.space.shutdown().await.unwrap();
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
    let size = message.encode().unwrap().len();
    if !matches!(message, ClientMessage::Unsubscribe(_)) {
        socket.session.expect_reply();
    }
    socket
        .queue
        .request(socket.session.clone(), message, size)
        .unwrap();
}
async fn receive(socket: &mut Socket) -> ServerMessage {
    let wake = timeout(BACKSTOP, socket.output.recv())
        .await
        .unwrap()
        .unwrap();
    ServerMessage::decode(&socket.session.next_write(Some(wake)).unwrap().bytes).unwrap()
}
async fn frame(socket: &mut Socket) -> FrameMessage {
    let ServerMessage::Frame(frame) = receive(socket).await else {
        panic!("expected frame")
    };
    frame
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
            session_values: vec![],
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

/// The arguments of an event that ends its batch.
const ENDS_BATCH: &[u8] = &[1];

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
        statement: vec![],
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

#[tokio::test]
async fn t_call_8_queue_rejects_without_consuming_the_retry_key() {
    let limits = Limits {
        max_batch_fuel: 9,
        ..Limits::default()
    };
    let mut server = TestServer::start(limits, None).await;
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
                reason: ReceivedReason::plain(class)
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
    let mut server = TestServer::start(Limits::default(), None).await;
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
    let mut server = TestServer::start(Limits::default(), Some(gate)).await;
    let mut original = server.connect(0).await;
    let mut resumed = server.connect(0).await;
    send(&mut original, ClientMessage::Event(event(1))).await;
    timeout(BACKSTOP, entered).await.unwrap().unwrap();
    send(&mut resumed, ClientMessage::Event(event(1))).await;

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
    let mut server = TestServer::start(limits, Some(gate)).await;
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
    let Observation::Batch { events, work } = server.observation().await else {
        panic!("expected batch")
    };
    assert_eq!(events, want);
    assert_one_commit(work);
    server.stop().await;
}

fn assert_one_commit(work: Work) {
    assert_eq!(work.transactions, 1, "{work:?}");
    assert_eq!(work.syncs, 1, "{work:?}");
    #[cfg(target_os = "macos")]
    assert_eq!(work.full_syncs, 1, "{work:?}");
}

#[tokio::test]
async fn commits_the_first_hundred_events_after_parking_in_one_transaction_and_sync() {
    let server = TestServer::start(Limits::default(), None).await;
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
    let mut server = TestServer::open(dir, Limits::default(), Some(gate)).await;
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
    let Observation::Batch { events, work } = server.observation().await else {
        panic!("expected the first batch after reopening");
    };
    assert_eq!(events.len(), 100);
    assert_one_commit(work);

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
    let mut server = TestServer::start(Limits::default(), None).await;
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
    drop(bob);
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
    let mut server = TestServer::start(limits, Some(gate)).await;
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
    let mut server = TestServer::start(limits, Some(gate)).await;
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
    let server = TestServer::start(limits, Some(gate)).await;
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

    send_subscribe(&mut viewer, 7).await;

    release.send(()).unwrap();

    let outcome = frame(&mut bob).await.outcomes.remove(0);
    assert_eq!(outcome.client_event_id, [5]);
    assert!(matches!(outcome.kind, Outcome::Committed { .. }));
    expect_subscription(&mut viewer, 7).await;
    server.stop().await;
}

#[tokio::test]
async fn an_event_that_ends_its_batch_commits_before_the_events_after_it() {
    let (gate, entered, release) = gate();
    let server = TestServer::start(Limits::default(), Some(gate)).await;
    let mut socket = server.connect(0).await;
    send(&mut socket, ClientMessage::Event(event(0))).await;
    timeout(BACKSTOP, entered).await.unwrap().unwrap();
    for id in 1..=4 {
        let mut event = event(id);
        if id == 2 {
            event.arguments = ENDS_BATCH.to_vec();
        }
        send(&mut socket, ClientMessage::Event(event)).await;
    }
    let stop = tokio::spawn(server.stop());
    release.send(()).unwrap();
    for expected in [vec![0], vec![1, 2], vec![3, 4]] {
        let frame = frame(&mut socket).await;
        let ids = frame.outcomes.iter().map(|o| o.client_event_id[0]);
        assert_eq!(ids.collect::<Vec<_>>(), expected);
    }
    timeout(BACKSTOP, stop).await.unwrap().unwrap();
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
        let server = TestServer::start(limits, Some(gate)).await;
        let mut socket = server.connect(0).await;
        send(&mut socket, ClientMessage::Event(event(0))).await;
        timeout(BACKSTOP, entered).await.unwrap().unwrap();
        for id in 1..=3 {
            send(&mut socket, ClientMessage::Event(event(id))).await;
        }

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
        timeout(BACKSTOP, stop).await.unwrap().unwrap();
    }
}
fn vectors() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../../identity/tests/vectors/hybrid-identity.json"
    ))
    .unwrap()
}

fn vector_key() -> SigningKey {
    let seed = hex::decode(vectors()["seeds"][0]["seed"].as_str().unwrap()).unwrap();
    SigningKey::from_seed(&seed.try_into().unwrap())
}

#[tokio::test]
async fn detached_signatures_split_queued_events_at_the_sequencer_bound() {
    use crate::lifecycle::{
        chain::verify_open,
        interaction::{Evidence, InvocationProof},
    };
    use commonfabric_core_abi::session::{ClientKind, Open};
    use commonfabric_core_identity::SIGNATURE_LEN;

    let (gate, entered, release) = gate();
    let server = TestServer::start(
        Limits {
            max_sequencer_bytes: SIGNATURE_LEN + 256,
            ..Default::default()
        },
        Some(gate),
    )
    .await;
    let mut socket = server.connect(0).await;
    let signer = &server.keys[0];
    let open = Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce: [1; 16],
        keys: vec![],
        signing_key: signer.public_key().to_vec(),
        signature: signer.try_sign1(b"challenge").unwrap(),
        chain: vec![],
        scope: None,
        client: None,
    };
    let verified = verify_open(signer, &open, b"challenge", None, 0).unwrap();
    let invocation = verified.invocation.clone();
    assert!(
        socket
            .session
            .delivery
            .set((verified, Default::default()))
            .is_ok()
    );

    send(&mut socket, ClientMessage::Event(event(0))).await;
    timeout(BACKSTOP, entered).await.unwrap().unwrap();
    for id in 1..=2 {
        let message = event(id);
        *invocation.lock().unwrap() = Some(Evidence::Event(
            Box::new(message.clone()),
            InvocationProof {
                ui_dispatch: false,
                export: false,
                signature: vec![id; SIGNATURE_LEN],
                seal: false,
                paired: None,
                render_deadline: None,
            },
        ));
        send(&mut socket, ClientMessage::Event(message)).await;
    }
    release.send(()).unwrap();
    for id in 0..=2 {
        let frame = frame(&mut socket).await;
        assert_eq!(frame.outcomes.len(), 1);
        assert_eq!(frame.outcomes[0].client_event_id, [id]);
        assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
    }
    server.stop().await;
}
