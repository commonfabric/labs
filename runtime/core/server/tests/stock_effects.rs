//! Exercises committed browser events, demand and interrupted HTTP attempts
//! across writer restarts with the same space and restore journals.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use std::{
    collections::BTreeSet,
    fs,
    net::SocketAddr,
    path::Path,
    process::{Child, Command},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use axum::http::Method;
use commonfabric_core_exec::outbox::{SinkSpec, State, idempotency_key};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::{
    auth::Auth,
    config::MultiConfig,
    connectors::{
        Connector, Delivery, OutboxDispatcher, Registry, Reply, SinkBinding,
        http::{HttpConfig, HttpConnector, HttpRequest, HttpResponse},
    },
    exec_core::{Bootstrap, ExecSpaceCore},
    http::{PlanAssets, serve, serve_multi},
    protocol::{Outcome, ReasonClass, ServerMessage},
    queue::SpaceConfig,
};
use commonfabric_core_store::{
    binding::Store,
    events::{PrincipalId, pending_internal},
    labels::{Grant, LabelStore},
    log::read_batch,
    members::{Role, Subject},
    outbox::OutboxResponse,
    schema::{RelationKey, Value as Stored},
};
use futures_util::SinkExt;
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::timeout,
};
use tokio_tungstenite::tungstenite::Message;

use socket::*;

const SPACE: [u8; 32] = [1; 32];
const SINK: [u8; 32] = [8; 32];
const GRANT: [u8; 32] = [9; 32];
const SITE: SiteId = SiteId([10; 32]);
const RECEIVER: HandlerId = HandlerId(1);

fn principal() -> PrincipalId {
    PrincipalId(key(1).did().to_bytes())
}

fn payload() -> Vec<u8> {
    HttpRequest {
        headers: Default::default(),
        method: "POST".into(),
        path: "/write".into(),
    }
    .encode(b"one")
}

/// The ordinary gesture creates a row and enqueues. The demand variant
/// computes the same request from a single installed input row. Only the
/// private receiver can create the row carrying the terminal status.
fn application(demand: bool) -> ExecutablePlan {
    use fixture::*;
    let mut p = fixture();
    scan_template(&mut p, REL, ROW).prediction = Prediction::ConfirmedOnly;
    let bytes = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::Bytes);
    let response = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::Row {
        fields: [(KEY, field(INT)), (COUNT, field(bytes))].into(),
    });
    let signature = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::Signature {
        parameters: vec![response],
        result: UNIT,
    });
    let mut receive = p.functions[1].clone();
    receive.signature = signature;
    receive.body.parameters = vec![response];
    receive.body.instructions = vec![
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(0),
                field: KEY,
            },
        ),
        instruction(
            Some(ROW),
            Operation::RecordNew {
                fields: vec![RecordEntry {
                    field: 0,
                    value: ValueId(1),
                }],
            },
        ),
        instruction(
            Some(REF),
            Operation::RowCreate {
                relation: REL,
                site: SiteId([6; 32]),
                record: ValueId(2),
            },
        ),
    ];
    let mut receiver = p.handlers[&HANDLER].clone();
    receiver.argument_row_type = response;
    receiver.exported_verb = None;
    receiver.bound = false;
    receiver.function = FunctionId(p.functions.len() as u32);
    p.functions.push(receive);
    p.handlers.insert(RECEIVER, receiver);

    let signature = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::Signature {
        parameters: vec![],
        result: bytes,
    });
    p.constants.push(Constant::Value {
        ty: bytes,
        value: Literal::Bytes {
            value: Bytes(payload()),
        },
    });
    let mut request = p.functions[0].clone();
    request.signature = signature;
    request.effects = Default::default();
    request.body.parameters.clear();
    request.body.instructions = vec![instruction(
        Some(bytes),
        Operation::Constant {
            constant: ConstantId(1),
        },
    )];
    request.body.exit = Exit::Return {
        value: Some(ValueId(0)),
    };
    let effect = EffectId(1);
    p.effects.insert(
        effect,
        EffectDef {
            sink: "delivery".into(),
            request: FunctionId(p.functions.len() as u32),
            response,
            repeatable: true,
            receiver: RECEIVER,
            request_label: LabelExpr::Dynamic,
        },
    );
    p.functions.push(request);
    let mut send = p.functions[1].clone();
    let mut handler = p.handlers[&HANDLER].clone();
    if demand {
        send.body.instructions.clear();
        send.effects.creates.clear();
        handler.exported_verb = None;
        handler.bound = false;
        p.rules.insert(
            RuleId(1),
            RuleDef {
                query: QueryId(1),
                trigger: RuleTrigger::Demand { view: VIEW },
                principal: RulePrincipal::InstalledBy,
                handler: HandlerId(2),
                mode: RuleMode::LatestState,
                budget: RuleBudget {
                    fuel: 1_000_000,
                    effects: 1,
                    interval_seconds: 1,
                },
            },
        );
    }
    let argument = ValueId(1 + send.body.instructions.len() as u32);
    send.body.instructions.extend([
        instruction(
            Some(bytes),
            Operation::Constant {
                constant: ConstantId(1),
            },
        ),
        instruction(
            None,
            Operation::Enqueue {
                effect,
                request: argument,
            },
        ),
    ]);
    send.effects.effects.insert(effect);
    handler.effects = send.effects.clone();
    if demand {
        handler.function = FunctionId(p.functions.len() as u32);
        p.functions.push(send);
        p.handlers.insert(HandlerId(2), handler);
    } else {
        p.interface.verbs.get_mut(&VerbId(0)).unwrap().effects = handler.effects.clone();
        p.functions[1] = send;
        p.handlers.insert(HANDLER, handler);
    }
    commonfabric_core_verify::verify_plan(&p).unwrap();
    p
}

fn provision(root: &Path, demand: bool, grant: bool) -> PlanHash {
    let p = application(demand);
    let hash = executable_hash(&p).unwrap();
    fs::create_dir(root.join("public")).unwrap();
    fs::write(
        root.join(format!("{}.plan", hex(&hash.0))),
        encode_executable(&p).unwrap(),
    )
    .unwrap();
    let mut store = Store::open(root.join("space.sqlite")).unwrap();
    store
        .set_member(Subject::Principal(principal()), Some(Role::Owner))
        .unwrap();
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            tx.intern_class(Label::default())?;
            if grant {
                tx.record_grant(Grant {
                    id: GRANT,
                    resource: SINK,
                    kind: "send".into(),
                    grantee: Atom::User(key(1).did().to_string()),
                    deadline: None,
                })?;
            }
            Ok(())
        })
        .unwrap();
    store.park().unwrap();
    hash
}

fn spec() -> SinkSpec {
    SinkSpec {
        sink_id: SINK,
        ceiling: vec![],
        integrity: vec![],
        response_confidentiality: vec![],
        repeatable: true,
        idempotent: true,
        max_retries: 0,
        max_response_bytes: 4096,
    }
}

/// The sink records a logical write before it acknowledges the HTTP request.
struct Sink {
    listener: TcpListener,
    keys: BTreeSet<String>,
    attempts: Vec<String>,
}

impl Sink {
    async fn new() -> Self {
        Self {
            listener: TcpListener::bind("127.0.0.1:0").await.unwrap(),
            keys: BTreeSet::new(),
            attempts: vec![],
        }
    }

    async fn accept(&mut self) -> TcpStream {
        let (stream, _) = self.listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut head).await.unwrap(), 0);
        }
        assert!(head.starts_with("POST /write HTTP/1.1\r\n"));
        let mut body = [0; 3];
        reader.read_exact(&mut body).await.unwrap();
        assert_eq!(&body, b"one");
        let key = head
            .lines()
            .find_map(|line| line.strip_prefix("idempotency-key: "))
            .unwrap();
        assert_eq!(key.len(), 64);
        self.attempts.push(key.into());
        self.keys.insert(key.into());
        reader.into_inner()
    }

    async fn reply(mut stream: TcpStream) {
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone")
            .await
            .unwrap();
    }
}

/// Counts dispatch synchronously so the zero-subscriber check does not
/// depend on when Tokio schedules the HTTP exchange.
struct Counted(HttpConnector, Arc<AtomicUsize>);

impl Connector for Counted {
    fn sink_id(&self) -> [u8; 32] {
        self.0.sink_id()
    }

    fn accepts(&self, bytes: &[u8]) -> bool {
        self.0.accepts(bytes)
    }

    fn send(&mut self, delivery: Delivery<'_>) -> Reply {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.send(delivery)
    }

    fn decodes(&self, bytes: &[u8]) -> bool {
        self.0.decodes(bytes)
    }

    fn complete_end_frame(&self) -> bool {
        self.0.complete_end_frame()
    }
}

fn registry(
    hash: PlanHash,
    addr: SocketAddr,
    demand: bool,
    spec: SinkSpec,
    calls: Arc<AtomicUsize>,
) -> Registry {
    let connector = HttpConnector::new(
        HttpConfig {
            sink_id: SINK,
            url: format!("http://{addr}/").parse().unwrap(),
            headers: Default::default(),
            idempotency_header: "idempotency-key".parse().unwrap(),
            timeout: LIMIT,
            max_response_bytes: 4096,
        },
        vec![Method::POST],
    )
    .unwrap();
    let mut registry = Registry::default();
    registry
        .register(
            spec,
            Counted(connector, calls),
            vec![SinkBinding {
                plan: hash,
                effect: EffectId(1),
                name: "delivery".into(),
                site: SITE,
                grant: GRANT,
                lifetime: LIMIT,
                demand_installer: demand.then(principal),
            }],
        )
        .unwrap();
    registry
}

struct Stock {
    calls: Arc<AtomicUsize>,
    url: SocketAddr,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
}

impl Stock {
    async fn stop(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

async fn start(root: &Path, hash: PlanHash, addr: SocketAddr, demand: bool) -> Stock {
    start_bound(root, hash, addr, demand, spec()).await
}

async fn start_bound(
    root: &Path,
    hash: PlanHash,
    addr: SocketAddr,
    demand: bool,
    spec: SinkSpec,
) -> Stock {
    let calls = Arc::new(AtomicUsize::new(0));
    let registry = registry(hash, addr, demand, spec, calls.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = listener.local_addr().unwrap();
    let plans = Arc::new(PlanAssets::load(&[root.join(format!("{}.plan", hex(&hash.0)))]).unwrap());
    let seed = if demand {
        serde_json::from_value(json!({"rows":[{"relation":0,"fields":{"0":7}}]})).unwrap()
    } else {
        Bootstrap::default()
    };
    let core = ExecSpaceCore::new(plans.clone(), vec![principal()], seed);
    let space = core
        .start_effect_admission(
            SpaceConfig {
                id: SPACE.to_vec(),
                database: root.join("space.sqlite"),
                limits: Default::default(),
            },
            registry,
        )
        .await
        .unwrap();
    let config = commonfabric_core_server::http::HttpConfig {
        static_dir: root.join("public"),
        plans,
        auth: Auth::new(key(99).did().clone(), [key(1).did().clone()], 0, LIMIT, 64).unwrap(),
    };
    let (stop, done) = oneshot::channel();
    let task = tokio::spawn(serve(listener, config, space, async {
        let _ = done.await;
    }));
    Stock {
        url,
        stop,
        task,
        calls,
    }
}

async fn submit(socket: &mut Socket, hash: PlanHash, accepted: bool) {
    send_event(socket, 1, hash, &[7]).await;
    let ServerMessage::Frame(frame) = receive(socket).await else {
        panic!("Missing receipt")
    };
    assert_eq!(frame.outcomes.len(), 1);
    assert_eq!(frame.outcomes[0].client_event_id, vec![7]);
    match &frame.outcomes[0].kind {
        Outcome::Committed { allocations } if accepted => assert!(!allocations.is_empty()),
        Outcome::Refused { reason } if !accepted => assert_eq!(reason.class(), ReasonClass::Policy),
        other => panic!("Unexpected event outcome {other:?}"),
    }
    if accepted {
        assert_eq!(frame.deltas.len(), 1);
        assert_eq!(frame.deltas[0].sub_id, 1);
    }
}

async fn settled(socket: &mut Socket) -> Vec<u8> {
    let ServerMessage::Frame(frame) = receive(socket).await else {
        panic!("Missing receiver frame")
    };
    assert!(frame.outcomes.is_empty() && frame.replies.is_empty());
    assert_eq!(frame.deltas.len(), 1);
    let delta = frame.deltas.into_iter().next().unwrap();
    assert_eq!(delta.sub_id, 1);
    assert_eq!(delta.request_id, None);
    assert!(!delta.delta.is_empty());
    delta.delta
}

fn verify(root: &Path, sink: &Sink, status: i64) -> [u8; 32] {
    let store = Store::open(root.join("space.sqlite")).unwrap();
    let relation = RelationKey {
        lineage: LineageId([1; 32]),
        relation: fixture::REL,
    };
    let (origin, received, id) = store
        .reader()
        .unwrap()
        .read(|s| {
            let head = s.image_positions()?;
            assert_eq!(head.batch, 2);
            let first = read_batch(s, head.generation, 1)?.unwrap();
            let second = read_batch(s, head.generation, 2)?.unwrap();
            assert_eq!((first.events.len(), second.events.len()), (1, 1));
            assert!(first.events[0].outcome.applied() && second.events[0].outcome.applied());
            assert!(pending_internal(s)?.is_empty());
            let rows = s.scan_relation(relation)?;
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().any(|r| r.fields[&0] == Stored::Int(7)));
            let response = rows
                .iter()
                .find(|r| r.fields[&0] == Stored::Int(status))
                .unwrap();
            Ok((
                first.events[0].ingress,
                second.events[0].ingress,
                response.id,
            ))
        })
        .unwrap();
    let key = idempotency_key(&store.space_identity().unwrap(), origin, SITE, 0);
    assert_eq!(sink.keys, BTreeSet::from([hex(&key)]));
    let dispatcher = OutboxDispatcher::open(store, [(SINK, spec())].into()).unwrap();
    let outbox = dispatcher.outbox();
    let request = outbox.request(key).unwrap().unwrap();
    assert_eq!(request.batch, 1);
    assert_eq!(request.state, State::Completed);
    assert_eq!(request.attempt, 1);
    assert_eq!(request.principal, principal());
    assert_eq!(request.payload_bytes, payload());
    let response = outbox.response(key).unwrap().unwrap();
    assert_eq!(response.ingress, received);
    if status == 0 {
        let OutboxResponse::Ok(bytes) = response.response else {
            panic!("Expected a successful HTTP response")
        };
        let (head, body) = HttpResponse::decode(&bytes).unwrap();
        assert_eq!(head.status, 200);
        assert_eq!(body, b"done");
    }
    assert!(outbox.ready().unwrap().is_empty());
    id
}

async fn reconnect(root: &Path, hash: PlanHash, id: [u8; 32]) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let config: MultiConfig = serde_json::from_value(json!({
        "spaces":[{"space_id":hex(&SPACE),"sqlite_path":root.join("space.sqlite"),"plan_hash":hex(&hash.0)}],
        "plans_dir":root,"workers":1,"readers":1
    })).unwrap();
    let auth = Auth::new(key(99).did().clone(), [key(1).did().clone()], 0, LIMIT, 64).unwrap();
    let (stop, done) = oneshot::channel();
    let task = tokio::spawn(serve_multi(
        listener,
        root.join("public"),
        auth,
        config,
        async {
            let _ = done.await;
        },
    ));
    let (socket, first) = connect(addr, 1, hash, 1, true).await;
    assert!(first.rows.windows(32).any(|v| v == id));
    drop(socket);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

/// Both sessions must receive the settled row even when one subscribes
/// while the HTTP exchange is still in flight.
async fn live(demand: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hash = provision(root, demand, true);
    let mut sink = Sink::new().await;
    let addr = sink.listener.local_addr().unwrap();
    let stock = start(root, hash, addr, demand).await;
    let socket = authenticate_url(format!("ws://{}/ws", stock.url), 1).await;
    let instance = bootstrap(stock.url, "", Some(hash)).await;
    assert_eq!(stock.calls.load(Ordering::SeqCst), 0);
    let (mut socket, _) = subscription(
        socket,
        SPACE.to_vec(),
        instance.to_vec(),
        true,
        fixture::VIEW.0,
    )
    .await;
    if !demand {
        submit(&mut socket, hash, true).await;
    }
    let held = sink.accept().await;
    let (mut other, _) = connect_root(stock.url, hash, 1).await;
    Sink::reply(held).await;
    let first = settled(&mut socket).await;
    let second = settled(&mut other).await;
    drop((socket, other));
    assert_eq!(stock.calls.load(Ordering::SeqCst), 1);
    stock.stop().await;
    assert_eq!(sink.attempts.len(), 1);
    let id = verify(root, &sink, 0);
    for delta in [first, second] {
        assert!(delta.windows(32).any(|v| v == id));
    }
    if !demand {
        reconnect(root, hash, id).await;
    }
}

#[tokio::test]
async fn commits_row_and_http_request_then_releases_the_receiver_delta() {
    timeout(LIMIT, live(false)).await.unwrap();
}

#[tokio::test]
async fn demand_waits_for_subscription_and_coalesces() {
    timeout(LIMIT, live(true)).await.unwrap();
}

#[tokio::test]
async fn missing_grant_refuses_both_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hash = provision(root, false, false);
    let sink = Sink::new().await;
    let stock = start(root, hash, sink.listener.local_addr().unwrap(), false).await;
    let (mut socket, _) = connect_root(stock.url, hash, 1).await;
    submit(&mut socket, hash, false).await;
    drop(socket);
    assert_eq!(stock.calls.load(Ordering::SeqCst), 0);
    stock.stop().await;
    let store = Store::open(root.join("space.sqlite")).unwrap();
    store
        .reader()
        .unwrap()
        .read(|s| {
            let head = s.image_positions()?;
            let batch = read_batch(s, head.generation, head.batch)?.unwrap();
            assert!(!batch.events[0].outcome.applied());
            assert!(
                s.scan_relation(RelationKey {
                    lineage: LineageId([1; 32]),
                    relation: fixture::REL
                })?
                .is_empty()
            );
            Ok(())
        })
        .unwrap();
    let dispatcher = OutboxDispatcher::open(store, [(SINK, spec())].into()).unwrap();
    assert!(dispatcher.outbox().ready().unwrap().is_empty());
}

#[tokio::test]
async fn a_closed_connection_settles_one_failure() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hash = provision(root, false, true);
        let mut sink = Sink::new().await;
        let addr = sink.listener.local_addr().unwrap();
        let stock = start(root, hash, addr, false).await;
        let (mut socket, _) = connect_root(stock.url, hash, 1).await;
        submit(&mut socket, hash, true).await;
        drop(sink.accept().await);
        let delta = settled(&mut socket).await;
        drop(socket);
        stock.stop().await;
        assert_eq!(sink.attempts.len(), 1);
        let id = verify(root, &sink, 1);
        assert!(delta.windows(32).any(|v| v == id));
    })
    .await
    .unwrap();
}

/// Reaps the interrupted server even if the sink assertion fails.
struct ServerProcess(Child);

impl Drop for ServerProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        self.0.wait().unwrap();
    }
}

#[tokio::test]
async fn reopens_a_reserved_attempt_with_one_logical_delivery() {
    const ROOT: &str = "CF_STOCK_EFFECTS_CHILD_ROOT";
    const ADDR: &str = "CF_STOCK_EFFECTS_CHILD_SINK";
    if let Some(root) = std::env::var_os(ROOT) {
        let hash = executable_hash(&application(false)).unwrap();
        let addr = std::env::var(ADDR).unwrap().parse().unwrap();
        let stock = start(Path::new(&root), hash, addr, false).await;
        let (mut socket, _) = connect_root(stock.url, hash, 1).await;
        submit(&mut socket, hash, true).await;
        settled(&mut socket).await;
        panic!("The sink held the response");
    }

    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hash = provision(root, false, true);
        let mut sink = Sink::new().await;
        let addr = sink.listener.local_addr().unwrap();
        let child = ServerProcess(
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "reopens_a_reserved_attempt_with_one_logical_delivery",
                ])
                .env(ROOT, root)
                .env(ADDR, addr.to_string())
                .spawn()
                .unwrap(),
        );
        let held = sink.accept().await;
        drop(child);
        drop(held);
        let stock = start(root, hash, addr, false).await;
        let retry = sink.accept().await;
        assert_eq!(sink.attempts.len(), 2);
        assert_eq!(sink.attempts[0], sink.attempts[1]);
        assert_eq!(sink.keys.len(), 1);
        let (mut socket, _) = connect_root(stock.url, hash, 1).await;
        Sink::reply(retry).await;
        let delta = settled(&mut socket).await;
        drop(socket);
        stock.stop().await;
        let id = verify(root, &sink, 0);
        assert!(delta.windows(32).any(|v| v == id));
        reconnect(root, hash, id).await;
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stock_startup_recovers_without_a_subscriber() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hash = provision(root, false, true);
        let mut sink = Sink::new().await;
        let addr = sink.listener.local_addr().unwrap();
        let stock = start(root, hash, addr, false).await;
        let (mut socket, _) = connect_root(stock.url, hash, 1).await;
        submit(&mut socket, hash, true).await;
        let held = sink.accept().await;
        drop(socket);
        stock.stop().await;
        drop(held);
        let stock = start(root, hash, addr, false).await;
        Sink::reply(sink.accept().await).await;
        let (mut socket, first) = connect_root(stock.url, hash, 1).await;
        let rows = if first.positions.space == 1 {
            settled(&mut socket).await
        } else {
            first.rows
        };
        drop(socket);
        stock.stop().await;
        assert_eq!(sink.attempts.len(), 2);
        let response = verify(root, &sink, 0);
        assert!(rows.windows(32).any(|bytes| bytes == response));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn browser_ingress_rollover_preserves_a_live_non_idempotent_attempt() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hash = provision(root, false, true);
        let mut sink = Sink::new().await;
        let addr = sink.listener.local_addr().unwrap();
        let binding = SinkSpec {
            idempotent: false,
            ..spec()
        };
        let stock = start_bound(root, hash, addr, false, binding).await;
        let (mut socket, _) = connect_root(stock.url, hash, 1).await;
        submit(&mut socket, hash, true).await;
        let held = sink.accept().await;

        // Preparation rejects a private receiver after allocating its ingress.
        // Exhaust the browser block without adding another durable batch.
        let mut event = browser_event(&socket, 1, hash, &[8]);
        event.handler = RECEIVER;
        let message = Message::Binary(
            commonfabric_core_abi::Core::encode_event(&event)
                .unwrap()
                .into(),
        );
        let block = commonfabric_core_store::events::AdmissionConfig::default()
            .block_size
            .get();
        for _ in 1..block {
            socket.send(message.clone()).await.unwrap();
            assert!(matches!(
                outcome(&mut socket, &[8]).await,
                Outcome::Refused { reason } if reason.class() == ReasonClass::NotFound
            ));
        }
        let (other, _) = connect_root(stock.url, hash, 1).await;
        Sink::reply(held).await;
        let delta = settled(&mut socket).await;
        drop((socket, other));
        stock.stop().await;
        let id = verify(root, &sink, 0);
        assert!(delta.windows(32).any(|v| v == id));
    })
    .await
    .unwrap();
}
