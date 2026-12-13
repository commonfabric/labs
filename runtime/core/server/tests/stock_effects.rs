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
    process::{Child, Command, Stdio},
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
    protocol::{ClientMessage, Outcome, ReasonClass, ServerMessage, SubscribeMessage, ViewWindow},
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
use futures_util::{FutureExt, SinkExt, StreamExt};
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
    provision_plan(root, &application(demand), grant)
}

fn provision_plan(root: &Path, p: &ExecutablePlan, grant: bool) -> PlanHash {
    let hash = executable_hash(p).unwrap();
    fs::create_dir(root.join("public")).unwrap();
    fs::write(
        root.join(format!("{}.plan", hex(&hash.0))),
        encode_executable(p).unwrap(),
    )
    .unwrap();
    let mut store = Store::open(root.join("space.sqlite")).unwrap();
    store
        .set_member(Subject::Principal(principal()), Some(Role::Owner))
        .unwrap();
    install_grant(&mut store, grant);
    store.park().unwrap();
    hash
}

fn install_grant(store: &mut Store, grant: bool) {
    LabelStore::open(store)
        .unwrap()
        .write(store, |tx| {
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
        self.accept_body(b"one").await
    }

    async fn accept_body(&mut self, expected: &[u8]) -> TcpStream {
        let (stream, _) = self.listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut head).await.unwrap(), 0);
        }
        assert!(head.starts_with("POST /write HTTP/1.1\r\n"));
        let mut body = vec![0; expected.len()];
        reader.read_exact(&mut body).await.unwrap();
        assert_eq!(body, expected);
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
    verify_refused(root);
}

fn verify_refused(root: &Path) {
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

fn effect_config(
    addr: SocketAddr,
    hash: PlanHash,
    derived: Option<(EffectId, SiteId)>,
) -> serde_json::Value {
    let (effect, site) = derived.unwrap_or((EffectId(1), SITE));
    let connector = if derived.is_some() {
        json!({"post":{"path":"/write"}})
    } else {
        json!({"http":{"methods":["POST"]}})
    };
    json!([{
        "url":format!("http://{addr}/"), "sink_id":hex(&SINK),
        "connector":connector, "timeout_ms":30_000, "max_response_bytes":4096,
        "idempotent":true, "repeatable":true,
        "bindings":[{
            "plan_hash":hex(&hash.0), "effect":effect.0, "name":"delivery",
            "site":hex(&site.0), "grant":hex(&GRANT), "lifetime_ms":60_000,
            "demand_installer":derived.map(|_| key(1).did().to_string())
        }]
    }])
}

fn configure(root: &Path, addr: SocketAddr, hash: PlanHash, derived: Option<(EffectId, SiteId)>) {
    let mut config = json!({
        "listen":"127.0.0.1:0", "static_dir":root.join("public"),
        "server":key(99).did().as_str(), "principals":[key(1).did().as_str()],
        "database":root.join("space.sqlite"), "space":hex(&SPACE),
        "plans":[root.join(format!("{}.plan", hex(&hash.0)))],
    });
    let effects = effect_config(addr, hash, derived);
    if derived.is_some() {
        config["principals"] = json!([key(1).did().as_str(), key(2).did().as_str()]);
        Store::open(root.join("space.sqlite"))
            .unwrap()
            .set_member(
                Subject::Principal(PrincipalId(key(2).did().to_bytes())),
                Some(Role::Reader),
            )
            .unwrap();
        fs::write(root.join("effects.json"), effects.to_string()).unwrap();
    } else {
        config["effects"] = effects;
    }
    fs::write(root.join("server.json"), config.to_string()).unwrap();
}

async fn binary(root: &Path) -> (ServerProcess, SocketAddr) {
    use std::io::{BufRead, BufReader};
    let mut command = Command::new(env!("CARGO_BIN_EXE_commonfabric-row-server"));
    if root.join("seed").exists() {
        command.env("CF_ROW_SIGNING_SEED_FILE", root.join("seed"));
    }
    if root.join("effects.json").exists() {
        command.arg("--effects").arg(root.join("effects.json"));
    }
    let mut child = ServerProcess(
        command
            .arg(root.join("server.json"))
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stderr = child.0.stderr.take().unwrap();
    let (ready, address) = oneshot::channel();
    std::thread::spawn(move || {
        let mut lines = BufReader::new(stderr).lines().map_while(Result::ok);
        if let Some(line) = lines.next() {
            let _ = ready.send(line);
        }
        for line in lines {
            eprintln!("{line}");
        }
    });
    let line = address.await.expect("server startup");
    let addr = line
        .strip_prefix("Compiled-row server listening on ")
        .unwrap_or_else(|| panic!("{line}"))
        .parse()
        .unwrap();
    (child, addr)
}

#[tokio::test]
async fn reopens_a_reserved_attempt_with_one_logical_delivery() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hash = provision(root, false, true);
        let mut sink = Sink::new().await;
        configure(root, sink.listener.local_addr().unwrap(), hash, None);
        let (child, addr) = binary(root).await;
        let (mut socket, _) = connect_root(addr, hash, 1).await;
        submit(&mut socket, hash, true).await;
        let held = sink.accept().await;
        drop(child);
        drop((socket, held));
        let (child, addr) = binary(root).await;
        let retry = sink.accept().await;
        assert_eq!(sink.attempts.len(), 2);
        assert_eq!(sink.attempts[0], sink.attempts[1]);
        assert_eq!(sink.keys.len(), 1);
        let (mut socket, _) = connect_root(addr, hash, 1).await;
        Sink::reply(retry).await;
        let delta = settled(&mut socket).await;
        drop((socket, child));
        let id = verify(root, &sink, 0);
        assert!(delta.windows(32).any(|v| v == id));
        reconnect(root, hash, id).await;
    })
    .await
    .unwrap();
}

fn configure_pool(root: &Path, hash: PlanHash) {
    let config = json!({
        "listen":"127.0.0.1:0", "static_dir":root.join("public"),
        "server":key(99).did().as_str(), "principals":[key(1).did().as_str(),key(2).did().as_str()],
        "plans_dir":root, "workers":1, "sync_workers":1, "readers":1, "idle_ms":0,
        "spaces":[
            {"space_id":hex(&SPACE),"sqlite_path":root.join("space.sqlite"),"plan_hash":hex(&hash.0)},
            {"space_id":hex(&[2;32]),"sqlite_path":root.join("other.sqlite"),"plan_hash":hex(&hash.0)}
        ]
    });
    fs::write(root.join("server.json"), config.to_string()).unwrap();
}

/// Waits for the writer to close its readers and release the store lock.
async fn wait_for_park(root: &Path) {
    let lock = fs::File::open(root.join("space.sqlite-lock")).unwrap();
    tokio::task::spawn_blocking(move || lock.lock())
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn pooled_writer_recovers_before_reconnect_and_parks_after_settlement() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hash = provision(root, false, true);
        Store::open(root.join("space.sqlite"))
            .unwrap()
            .set_member(
                Subject::Principal(PrincipalId(key(2).did().to_bytes())),
                Some(Role::Reader),
            )
            .unwrap();
        let mut sink = Sink::new().await;
        let effects = effect_config(sink.listener.local_addr().unwrap(), hash, None);
        fs::write(root.join("effects.json"), effects.to_string()).unwrap();
        configure_pool(root, hash);
        let (child, addr) = binary(root).await;
        let (mut owner, _) = connect(addr, 1, hash, 1, false).await;
        submit(&mut owner, hash, true).await;
        let held = sink.accept().await;
        drop(child);
        drop((owner, held));

        // Recovery must schedule the retry before any browser wakes the space.
        let (child, addr) = binary(root).await;
        let retry = sink.accept().await;
        assert_eq!(sink.attempts.len(), 2);
        assert_eq!(sink.attempts[0], sink.attempts[1]);
        assert_eq!(sink.keys.len(), 1);
        assert!(!root.join("other.sqlite").exists());

        // The only sync worker is free while the HTTP response is outstanding.
        // The same binding in another space still needs a local grant.
        let (mut neighbor, _) = connect(addr, 2, hash, 1, false).await;
        send_event(&mut neighbor, 2, hash, &[7]).await;
        assert!(matches!(
            outcome(&mut neighbor, &[7]).await,
            Outcome::Refused { reason } if reason.class() == ReasonClass::Policy
        ));
        let (mut reader, before) = connect(addr, 1, hash, 2, false).await;
        assert_eq!(before.positions.space, 1);
        Sink::reply(retry).await;
        let delta = settled(&mut reader).await;
        drop(reader);

        // Acquiring the writer lock proves that this read crosses a real park.
        wait_for_park(root).await;
        let (mut owner, after) = connect(addr, 1, hash, 1, false).await;
        assert_eq!(after.positions.space, 2);
        send_event(&mut owner, 1, hash, &[7]).await;
        assert!(matches!(
            outcome(&mut owner, &[7]).await,
            Outcome::Committed { .. }
        ));
        drop((owner, neighbor, child));
        let row = verify(root, &sink, 0);
        assert!(delta.windows(32).any(|v| v == row));
        assert!(after.rows.windows(32).any(|v| v == row));
        assert!(sink.listener.accept().now_or_never().is_none());
    })
    .await
    .unwrap();
}

fn compiled_demand() -> ExecutablePlan {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    let source = r#"import { embed, pattern, type PerSpace } from "@commonfabric/pattern-language";
interface Input { query: PerSpace<string> }
export const Search = pattern<Input, { waiting: boolean }>(s => {
    const answer = embed({ sink: "delivery", text: s.query });
    return { waiting: answer.pending };
});"#;
    let result = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(p),
        ..
    } = result
    else {
        panic!("{result:?}")
    };
    decode_plan(&p.with_debug()).unwrap().executable
}

async fn subscribe_demand(socket: &mut Socket, view: ViewId, instance: &[u8], text: &str) -> u64 {
    subscribe_in(socket, SPACE, view, instance, text).await
}

async fn subscribe_in(
    socket: &mut Socket,
    space: [u8; 32],
    view: ViewId,
    instance: &[u8],
    text: &str,
) -> u64 {
    let digest =
        commonfabric_core_exec::outbox::derived::request_digest(SINK, &[], text.as_bytes());
    let mut parameters = 2u32.to_le_bytes().to_vec();
    parameters.push(4);
    parameters.extend((text.encode_utf16().count() as u32).to_le_bytes());
    parameters.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    parameters.push(5);
    parameters.extend(32u32.to_le_bytes());
    parameters.extend(digest);
    let request = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 1,
        request_id: 42,
        space: space.to_vec(),
        instance: instance.to_vec(),
        view: view.0,
        parameters,
        window: ViewWindow {
            cursor: vec![],
            count: 1,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
    });
    socket
        .send(Message::Binary(request.encode().unwrap().into()))
        .await
        .unwrap();
    let reply = receive(socket).await;
    let ServerMessage::First(first) = reply else {
        panic!("{reply:?}")
    };
    assert_eq!(first.request_id, 42);
    first.positions.space
}

fn configure_demand(
    root: &Path,
    sink: &Sink,
) -> (
    PlanHash,
    ViewId,
    commonfabric_core_exec::outbox::derived::Site,
) {
    let plan = compiled_demand();
    let hash = provision_plan(root, &plan, true);
    let (&rule, def) = plan.rules.iter().next().unwrap();
    let RuleTrigger::Demand { view } = def.trigger else {
        panic!()
    };
    let instance = Store::open(root.join("space.sqlite"))
        .unwrap()
        .configured_instance(plan.header.lineage)
        .unwrap();
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let site = commonfabric_core_exec::outbox::derived::Site::from_plan(
        &verified,
        *instance.as_bytes(),
        rule,
        "delivery",
    )
    .unwrap();

    configure(
        root,
        sink.listener.local_addr().unwrap(),
        hash,
        Some((EffectId(rule.0), site.call_site)),
    );

    (hash, view, site)
}

#[tokio::test]
async fn pooled_demand_coalesces_and_settles_without_a_viewer() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut sink = Sink::new().await;
        let (hash, view, site) = configure_demand(root, &sink);
        configure_pool(root, hash);
        let (child, addr) = binary(root).await;
        let mut reader = authenticate(addr, 1, 2).await;
        assert_eq!(
            subscribe_demand(&mut reader, view, &site.instance, "one").await,
            0
        );
        let held = sink.accept().await;
        let mut owner = authenticate(addr, 1, 1).await;
        assert_eq!(
            subscribe_demand(&mut owner, view, &site.instance, "one").await,
            1
        );
        drop((owner, reader));
        Sink::reply(held).await;

        wait_for_park(root).await;
        let mut reader = authenticate(addr, 1, 2).await;
        assert_eq!(
            subscribe_demand(&mut reader, view, &site.instance, "one").await,
            2
        );
        drop((reader, child));
        assert_eq!(sink.keys.len(), 1);
        assert!(sink.listener.accept().now_or_never().is_none());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn pooled_compiled_demand_recovers_an_interrupted_request_without_a_viewer() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut sink = Sink::new().await;
        let (hash, view, site) = configure_demand(root, &sink);
        configure_pool(root, hash);
        let (child, addr) = binary(root).await;
        let mut reader = authenticate(addr, 1, 2).await;
        assert_eq!(
            subscribe_demand(&mut reader, view, &site.instance, "one").await,
            0
        );
        let held = sink.accept().await;
        // Kill the writer after delivery but before the sink acknowledges it.
        drop(child);
        drop((reader, held));

        let (child, _) = binary(root).await;
        let retry = sink.accept().await;
        assert_eq!(sink.attempts.len(), 2);
        assert_eq!(sink.attempts[0], sink.attempts[1]);
        assert_eq!(sink.keys.len(), 1);
        Sink::reply(retry).await;
        wait_for_park(root).await;
        drop(child);
        verify_compiled(&root.join("space.sqlite"), &site, &sink);
        assert!(sink.listener.accept().now_or_never().is_none());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn equal_parameters_share_one_attempt_and_distinct_parameters_dispatch_separately() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let mut sink = Sink::new().await;
        let (_, view, site) = configure_demand(dir.path(), &sink);
        let (_child, addr) = binary(dir.path()).await;
        let url = format!("ws://{addr}/ws");
        let mut reader = authenticate_url(url.clone(), 2).await;
        assert_eq!(
            subscribe_demand(&mut reader, view, &site.instance, "one").await,
            0
        );
        let _first = sink.accept().await;
        let mut owner = authenticate_url(url.clone(), 1).await;
        assert_eq!(
            subscribe_demand(&mut owner, view, &site.instance, "one").await,
            1
        );
        let mut other = authenticate_url(url, 2).await;
        assert_eq!(
            subscribe_demand(&mut other, view, &site.instance, "two").await,
            1
        );
        let _second = sink.accept_body(b"two").await;
        assert_eq!(sink.keys.len(), 2);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn compiled_demand_waits_for_subscription_and_recovers_without_a_viewer() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut sink = Sink::new().await;
        let (_, view, site) = configure_demand(root, &sink);
        let (child, addr) = binary(root).await;
        let mut socket = authenticate_url(format!("ws://{addr}/ws"), 2).await;
        assert_eq!(get(addr, "/api/bootstrap").await.0, 200);
        assert!(sink.listener.accept().now_or_never().is_none());
        assert_eq!(
            subscribe_demand(&mut socket, view, &site.instance, "one").await,
            0
        );
        let held = sink.accept().await;
        drop(child);
        drop((socket, held));
        let (child, addr) = binary(root).await;
        let retry = sink.accept().await;
        assert_eq!(sink.attempts.len(), 2);
        assert_eq!(sink.keys.len(), 1);
        Sink::reply(retry).await;
        loop {
            let mut socket = authenticate_url(format!("ws://{addr}/ws"), 2).await;
            let position = subscribe_demand(&mut socket, view, &site.instance, "one").await;
            if position == 2 {
                break;
            }
            assert_eq!(position, 1);
        }
        drop(child);
        verify_compiled(&root.join("space.sqlite"), &site, &sink);
    })
    .await
    .unwrap();
}

fn verify_compiled(path: &Path, site: &commonfabric_core_exec::outbox::derived::Site, sink: &Sink) {
    let store = Store::open(path).unwrap();
    let (origin, received, row) = store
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
            let rows = s.scan_relation(site.relation)?;
            assert_eq!(rows.len(), 1);
            Ok((
                first.events[0].ingress,
                second.events[0].ingress,
                rows.into_iter().next().unwrap(),
            ))
        })
        .unwrap();
    let key = idempotency_key(&store.space_identity().unwrap(), origin, site.call_site, 0);
    assert_eq!(sink.keys, BTreeSet::from([hex(&key)]));
    let dispatcher = OutboxDispatcher::open(store, [(SINK, spec())].into()).unwrap();
    let outbox = dispatcher.outbox();
    let request = outbox.request(key).unwrap().unwrap();
    assert_eq!(request.state, State::Completed);
    assert_eq!(request.payload_bytes, b"one");
    assert_eq!(request.principal, principal());
    assert_eq!(request.binding.owning_row, Some(row.id));
    assert_eq!(row.fields[&5], Stored::Bytes(key.to_vec()));
    assert_eq!(row.fields[&8], Stored::Int(1));
    let response = outbox.response(key).unwrap().unwrap();
    assert_eq!(response.ingress, received);
    let OutboxResponse::Ok(bytes) = response.response else {
        panic!()
    };
    assert_eq!(HttpResponse::decode(&bytes).unwrap().1, b"done");
    assert_eq!(row.fields[&10], Stored::Bytes(bytes));
    assert!(outbox.ready().unwrap().is_empty());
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

async fn signed_socket(addr: SocketAddr, signer: u8) -> Socket {
    use commonfabric_core_abi::session::{ClientKind, Control, Open};
    use commonfabric_core_server::{auth::PROTOCOL, lifecycle::open_bytes};
    use tokio_tungstenite::{connect_async, tungstenite::client::IntoClientRequest};

    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (inner, _) = connect_async(request).await.unwrap();
    let mut socket = Socket {
        inner,
        instance: [0; 32],
    };
    let challenge = socket.next().await.unwrap().unwrap().into_data();
    let Control::Challenge {
        identity, nonce, ..
    } = Control::decode(&challenge).unwrap()
    else {
        panic!("Expected challenge");
    };
    assert_eq!(identity, key(99).did().as_str());
    let open = Control::Open(Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce: [8; 16],
        signing_key: key(signer).did().to_string(),
        signature: key(signer)
            .try_sign(&open_bytes(&nonce, &identity, &addr.to_string()))
            .unwrap()
            .to_vec(),
        chain: vec![],
        scope: None,
        client: None,
    });
    let reply = exchange(&mut socket, open.encode().unwrap()).await;
    assert!(matches!(
        Control::decode(&reply).unwrap(),
        Control::Welcome { .. }
    ));
    socket
}

async fn exchange(socket: &mut Socket, bytes: Vec<u8>) -> Vec<u8> {
    socket.send(Message::Binary(bytes.into())).await.unwrap();
    socket.next().await.unwrap().unwrap().into_data().to_vec()
}

fn directory_config(root: &Path, sink: &Sink) -> PlanHash {
    directory_plan(root, sink, &application(false), None)
}

fn directory_plan(
    root: &Path,
    sink: &Sink,
    plan: &ExecutablePlan,
    derived: Option<(EffectId, SiteId)>,
) -> PlanHash {
    let hash = executable_hash(plan).unwrap();
    fs::create_dir(root.join("public")).unwrap();
    fs::write(root.join("root.plan"), encode_executable(plan).unwrap()).unwrap();
    fs::write(root.join("seed"), [99; 32]).unwrap();
    let effects = effect_config(sink.listener.local_addr().unwrap(), hash, derived);
    fs::write(root.join("effects.json"), effects.to_string()).unwrap();
    let config = json!({
        "listen":"127.0.0.1:0", "static_dir":root.join("public"),
        "server":key(99).did().as_str(), "principals":[key(1).did().as_str(),key(2).did().as_str()],
        "spaces":[], "plans_dir":root,
    });
    fs::write(root.join("server.json"), config.to_string()).unwrap();
    let policy = json!({
        "creators":{(key(1).did().as_str()):2}, "plans":["root.plan"]
    });
    fs::write(root.join("creation.json"), policy.to_string()).unwrap();
    hash
}

async fn create_root(addr: SocketAddr, signer: u8) -> ([u8; 32], [u8; 32]) {
    create_plan_root(addr, signer, application(false).header.lineage).await
}

async fn create_plan_root(
    addr: SocketAddr,
    signer: u8,
    lineage: LineageId,
) -> ([u8; 32], [u8; 32]) {
    use commonfabric_core_abi::{
        resolve::{Resolve, Resolved, ResolvedMessage},
        space::{Create, CreateResult, Created, Genesis},
    };
    let mut owner = signed_socket(addr, 1).await;
    let space = key(signer).did().digest();
    let mut genesis = Genesis {
        space_id: space,
        first_owner: principal().0,
        created_at_ms: 7,
        root: Some(lineage),
        signature: vec![],
    };
    genesis.signature = key(signer)
        .try_sign(&genesis.signing_bytes())
        .unwrap()
        .to_vec();
    let create = Create {
        request_id: 1,
        genesis,
    };
    let created = exchange(&mut owner, create.encode().unwrap()).await;
    assert!(
        matches!(Created::decode(&created).unwrap().result, CreateResult::Created {space_id,..} if space_id == space)
    );
    let resolve = Resolve {
        request_id: 2,
        address: format!("cf://{addr}/{}/~root", key(signer).did().as_str()),
    };
    let bytes = exchange(&mut owner, resolve.encode().unwrap()).await;
    let Resolved::Found { entity, .. } = ResolvedMessage::decode(&bytes).unwrap().result else {
        panic!("Missing installed root");
    };
    (space, entity)
}

async fn directory_event(
    addr: SocketAddr,
    space: [u8; 32],
    entity: [u8; 32],
    hash: PlanHash,
    granted: bool,
) -> Socket {
    let (mut owner, _) = subscription(
        signed_socket(addr, 1).await,
        space.to_vec(),
        entity.to_vec(),
        false,
        fixture::VIEW.0,
    )
    .await;
    let mut event = browser_event(&owner, 1, hash, &[7; 32]);
    event.space = space.to_vec();
    let bytes = exchange(
        &mut owner,
        commonfabric_core_abi::Core::encode_event(&event).unwrap(),
    )
    .await;
    let ServerMessage::Frame(frame) = ServerMessage::decode(&bytes).unwrap() else {
        panic!("Missing event receipt")
    };
    assert_eq!(frame.outcomes.len(), 1);
    match &frame.outcomes[0].kind {
        Outcome::Committed { .. } if granted => assert_eq!(frame.deltas.len(), 1),
        Outcome::Refused { reason } if !granted => {
            assert_eq!(reason.class(), ReasonClass::Policy);
            assert!(frame.deltas.is_empty());
        }
        other => panic!("Unexpected directory event outcome {other:?}"),
    }
    owner
}

#[tokio::test]
async fn signed_directory_recovers_one_logical_delivery_and_releases_the_receiver_row() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut sink = Sink::new().await;
        let hash = directory_config(root, &sink);
        let (child, addr) = binary(root).await;
        let (space, entity) = create_root(addr, 10).await;
        let (neighbor, other) = create_root(addr, 11).await;
        drop(child);

        // A connector names an existing grant. Provision it under the
        // exclusive writer lock, independently of the signed genesis.
        let data = root.join("spaces/data").join(hex(&space));
        let mut store = Store::open(data.join("space.sqlite")).unwrap();
        install_grant(&mut store, true);
        store.park().unwrap();

        let (child, addr) = binary(root).await;
        let refused = directory_event(addr, neighbor, other, hash, false).await;
        let owner = directory_event(addr, space, entity, hash, true).await;
        let held = sink.accept().await;
        drop(child);
        drop((owner, refused, held));

        let (child, addr) = binary(root).await;
        let retry = sink.accept().await;
        assert_eq!(sink.attempts.len(), 2);
        assert_eq!(sink.attempts[0], sink.attempts[1]);
        assert_eq!(sink.keys.len(), 1);
        Sink::reply(retry).await;
        let (owner, first) = subscription(
            signed_socket(addr, 1).await,
            space.to_vec(),
            entity.to_vec(),
            false,
            fixture::VIEW.0,
        )
        .await;
        drop((owner, child));
        let row = verify(&data, &sink, 0);
        assert!(first.rows.windows(32).any(|v| v == row));
        let denied = root.join("spaces/data").join(hex(&neighbor));
        verify_refused(&denied);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn directory_publishes_a_live_reply_and_parks_before_the_next_read() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut sink = Sink::new().await;
        let hash = directory_config(root, &sink);
        let (child, addr) = binary(root).await;
        let (space, entity) = create_root(addr, 10).await;
        drop(child);
        let data = root.join("spaces/data").join(hex(&space));
        let mut store = Store::open(data.join("space.sqlite")).unwrap();
        install_grant(&mut store, true);
        store.park().unwrap();
        fs::write(
            root.join("spaces/parking.json"),
            r#"{"idle_ms":0,"sweep_ms":10}"#,
        )
        .unwrap();

        let (child, addr) = binary(root).await;
        let mut owner = directory_event(addr, space, entity, hash, true).await;
        Sink::reply(sink.accept().await).await;
        let delta = settled(&mut owner).await;
        drop(owner);

        wait_for_park(&data).await;
        let (owner, first) = subscription(
            signed_socket(addr, 1).await,
            space.to_vec(),
            entity.to_vec(),
            false,
            fixture::VIEW.0,
        )
        .await;
        drop((owner, child));
        let row = verify(&data, &sink, 0);
        assert!(delta.windows(32).any(|v| v == row));
        assert!(first.rows.windows(32).any(|v| v == row));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn signed_directory_compiled_demand_recovers_and_coalesces() {
    directory_demand(true).await
}

#[tokio::test]
async fn signed_directory_compiled_demand_publishes_pending_and_settled_positions() {
    directory_demand(false).await
}

async fn assert_position(socket: &mut Socket, space: u64) {
    let reply = receive(socket).await;
    let ServerMessage::Frame(frame) = reply else {
        panic!("{reply:?}")
    };
    assert_eq!(frame.deltas.len(), 1);
    assert_eq!(frame.deltas[0].sub_id, 1);
    assert_eq!(frame.deltas[0].positions.space, space);
}

async fn directory_demand(restart: bool) {
    use commonfabric_core_exec::outbox::derived::Site;
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut sink = Sink::new().await;
        let plan = compiled_demand();
        let (&rule, def) = plan.rules.iter().next().unwrap();
        let RuleTrigger::Demand { view } = def.trigger else {
            panic!()
        };
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let site = Site::from_plan(&verified, [0; 32], rule, "delivery").unwrap();
        directory_plan(root, &sink, &plan, Some((EffectId(rule.0), site.call_site)));
        let (child, addr) = binary(root).await;
        let (space, instance) = create_plan_root(addr, 10, plan.header.lineage).await;
        drop(child);
        let path = root
            .join("spaces/data")
            .join(hex(&space))
            .join("space.sqlite");
        let mut store = Store::open(&path).unwrap();
        store
            .set_member(
                Subject::Principal(PrincipalId(key(2).did().digest())),
                Some(Role::Reader),
            )
            .unwrap();
        install_grant(&mut store, true);
        store.park().unwrap();
        let (child, addr) = binary(root).await;
        let mut viewer = signed_socket(addr, 2).await;
        assert!(sink.listener.accept().now_or_never().is_none());
        assert_eq!(
            subscribe_in(&mut viewer, space, view, &instance, "one").await,
            0
        );
        let held = sink.accept().await;
        assert_position(&mut viewer, 1).await;
        let (child, addr, viewer) = if restart {
            drop((child, viewer, held));
            let (child, addr) = binary(root).await;
            let retry = sink.accept().await;
            assert_eq!(sink.attempts.len(), 2);
            assert_eq!(sink.keys.len(), 1);
            Sink::reply(retry).await;
            let mut viewer = signed_socket(addr, 2).await;
            assert_eq!(
                subscribe_in(&mut viewer, space, view, &instance, "one").await,
                2
            );
            (child, addr, viewer)
        } else {
            Sink::reply(held).await;
            assert_position(&mut viewer, 2).await;
            (child, addr, viewer)
        };
        let mut equal = signed_socket(addr, 1).await;
        assert_eq!(
            subscribe_in(&mut equal, space, view, &instance, "one").await,
            2
        );
        assert!(sink.listener.accept().now_or_never().is_none());
        // A second request on the same socket waits for activation to finish.
        use commonfabric_core_abi::resolve::{Resolve, Resolved, ResolvedMessage};
        let resolve = Resolve {
            request_id: 3,
            address: format!("cf://{addr}/{}/~root", key(10).did().as_str()),
        };
        let bytes = exchange(&mut equal, resolve.encode().unwrap()).await;
        assert!(matches!(ResolvedMessage::decode(&bytes).unwrap().result, Resolved::Found { entity, .. } if entity == instance));
        drop((viewer, equal, child));
        verify_compiled(&path, &site, &sink);
        if !restart {
            let (child, addr) = binary(root).await;
            let mut different = signed_socket(addr, 2).await;
            assert_eq!(
                subscribe_in(&mut different, space, view, &instance, "two").await,
                2
            );
            Sink::reply(sink.accept_body(b"two").await).await;
            assert_position(&mut different, 3).await;
            assert_position(&mut different, 4).await;
            assert_eq!(sink.keys.len(), 2);
            drop(child);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn signed_branch_records_an_unsent_effect_and_dispatches_only_on_merge() {
    timeout(LIMIT, branch_effect(true)).await.unwrap();
}

#[tokio::test]
async fn signed_branch_merge_rechecks_the_grant_before_committing_rows() {
    timeout(LIMIT, branch_effect(false)).await.unwrap();
}

async fn branch_effect(granted: bool) {
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_exec::space_instance::SpaceVerbId;
    use commonfabric_core_server::protocol::{Disposition, EventMessage, FrameMessage, Shown};
    use commonfabric_core_store::history::Branch;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut sink = Sink::new().await;
    let hash = directory_config(root, &sink);
    let (child, addr) = binary(root).await;
    let (space, instance) = create_root(addr, 10).await;
    drop(child);
    let data = root.join("spaces/data").join(hex(&space));
    let path = data.join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    let admin = commonfabric_core_server::resolve::space_instance(&store).unwrap();
    install_grant(&mut store, true);
    store.park().unwrap();
    let command = |verb: SpaceVerbId, n: u64| {
        ClientMessage::Event(EventMessage {
            client_event_id: vec![verb as u8; 32],
            space: space.to_vec(),
            instance: admin.as_bytes().to_vec(),
            plan: None,
            handler: verb as u32,
            created_at_ms: 0.,
            owning_row: None,
            arguments: arguments(&[(1, Stored::Bytes(n.to_le_bytes().to_vec()))].into()).unwrap(),
            session_values: vec![],
            dependencies: vec![],
            evidence: None,
        })
        .encode()
        .unwrap()
    };
    let result = |bytes: &[u8]| {
        let (frame, _) = FrameMessage::decode_batch(bytes).unwrap();
        let Outcome::Receipt(receipt) = &frame.replies[0].kind else {
            panic!("{frame:?}")
        };
        let Disposition::Committed {
            result: Shown::Value(v),
            ..
        } = &receipt.disposition
        else {
            panic!("{receipt:?}")
        };
        v.clone()
    };
    let (child, addr) = binary(root).await;
    let mut owner = signed_socket(addr, 1).await;
    let Stored::Bytes(bytes) = result(&exchange(&mut owner, command(SpaceVerbId::Branch, 0)).await)
    else {
        panic!()
    };
    let branch = u64::from_le_bytes(bytes.try_into().unwrap());
    owner.instance = instance;
    let mut gesture = browser_event(&owner, 1, hash, &[7; 32]);
    gesture.space = space.to_vec();
    let raw = commonfabric_core_abi::Core::encode_event(&gesture).unwrap();
    let scoped = ClientMessage::decode(&raw)
        .unwrap()
        .encode_scoped(Some(branch))
        .unwrap();
    let reply = exchange(&mut owner, scoped).await;
    result(&reply);
    drop((owner, child));

    let store = Store::open(&path).unwrap();
    let image = Branch::open(&store, principal(), branch).unwrap();
    assert_eq!(image.effects().len(), 1);
    assert_eq!(image.effects()[0].payload, payload());
    let dispatcher = OutboxDispatcher::open(store, [(SINK, spec())].into()).unwrap();
    assert!(dispatcher.outbox().ready().unwrap().is_empty());
    assert!(
        dispatcher
            .outbox()
            .request(image.effects()[0].key)
            .unwrap()
            .is_none()
    );
    dispatcher.into_store().park().unwrap();
    if !granted {
        let mut effects = effect_config(sink.listener.local_addr().unwrap(), hash, None);
        effects[0]["bindings"][0]["grant"] = json!(hex(&[42; 32]));
        fs::write(root.join("effects.json"), effects.to_string()).unwrap();
    }
    let (child, addr) = binary(root).await;
    let (mut owner, _) = subscription(
        signed_socket(addr, 1).await,
        space.to_vec(),
        instance.to_vec(),
        false,
        fixture::VIEW.0,
    )
    .await;
    assert!(sink.listener.accept().now_or_never().is_none());
    let merged = exchange(&mut owner, command(SpaceVerbId::Merge, branch)).await;
    let Stored::Array(outcomes) = result(&merged) else {
        panic!()
    };
    let [Some(Stored::Record(fields))] = outcomes.as_slice() else {
        panic!("{outcomes:?}")
    };
    if !granted {
        assert_eq!(fields[&2], Stored::text(&"refused".into()));
        assert_eq!(fields[&3], Stored::Enum(ReasonClass::Policy as u32));
        drop((owner, child));
        verify_refused(&data);
        assert!(sink.listener.accept().now_or_never().is_none());
        return;
    }
    assert_eq!(fields[&2], Stored::text(&"committed".into()));
    assert_eq!(
        FrameMessage::decode_batch(&merged).unwrap().0.deltas.len(),
        1
    );
    Sink::reply(sink.accept().await).await;
    let delta = settled(&mut owner).await;
    drop((owner, child));
    let row = verify(&data, &sink, 0);
    assert!(delta.windows(32).any(|v| v == row));
}
