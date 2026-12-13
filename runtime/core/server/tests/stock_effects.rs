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

use std::{collections::BTreeSet, fs, net::SocketAddr, path::Path, sync::Arc};

use axum::http::Method;
use commonfabric_core_exec::outbox::{SinkSpec, State, idempotency_key};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::{
    auth::Auth,
    config::MultiConfig,
    connectors::{
        OutboxDispatcher, Registry, SinkBinding,
        http::{HttpConfig, HttpConnector, HttpRequest},
    },
    exec_core::{Bootstrap, ExecSpaceCore},
    http::{PlanAssets, serve, serve_multi},
    protocol::{Outcome, ReasonClass, ServerMessage, SubscribeMessage, ViewWindow},
    queue::{SpaceConfig, ViewReply},
    runtime::EffectWriter,
    session::{ActingSession, SessionId},
};
use commonfabric_core_store::{
    binding::Store,
    events::{PrincipalId, pending_internal},
    labels::{Grant, LabelStore},
    log::read_batch,
    members::{Role, Subject},
    schema::{RelationKey, Value as Stored},
};
use serde_json::json;
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::timeout,
};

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

    async fn reply(&mut self) {
        self.accept()
            .await
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone")
            .await
            .unwrap();
    }
}

fn actor() -> ActingSession {
    ActingSession {
        id: SessionId(1),
        principal: principal(),
    }
}

fn registry(hash: PlanHash, addr: SocketAddr, demand: bool) -> Registry {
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
            spec(),
            connector,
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

fn open(root: &Path, hash: PlanHash, addr: SocketAddr, demand: bool) -> (EffectWriter, [u8; 32]) {
    let registry = registry(hash, addr, demand);
    let store = Store::open(root.join("space.sqlite")).unwrap();
    let instance = *store
        .configured_instance(LineageId([1; 32]))
        .unwrap()
        .as_bytes();
    let plans = PlanAssets::load(&[root.join(format!("{}.plan", hex(&hash.0)))]).unwrap();
    let seed = if demand {
        serde_json::from_value(json!({"rows":[{"relation":0,"fields":{"0":7}}]})).unwrap()
    } else {
        Bootstrap::default()
    };
    let core = ExecSpaceCore::new(Arc::new(plans), vec![principal()], seed);
    let writer = EffectWriter::open(SPACE, store, core, registry, Default::default()).unwrap();
    (writer, instance)
}

fn subscribe(writer: &mut EffectWriter, instance: [u8; 32]) -> usize {
    let (first, activations) = writer
        .subscribe(
            actor(),
            SubscribeMessage {
                sub_id: 1,
                request_id: 42,
                space: SPACE.to_vec(),
                instance: instance.to_vec(),
                view: 0,
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 10,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: true,
            },
        )
        .unwrap();
    assert!(matches!(first, ViewReply::Delivery(_)));
    activations.len()
}

struct Stock {
    socket: Socket,
    first: commonfabric_core_server::protocol::FirstMessage,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
}

impl Stock {
    async fn stop(self) {
        drop(self.socket);
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

async fn start(root: &Path, hash: PlanHash, addr: SocketAddr) -> Stock {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = listener.local_addr().unwrap();
    let plans = Arc::new(PlanAssets::load(&[root.join(format!("{}.plan", hex(&hash.0)))]).unwrap());
    let core = ExecSpaceCore::new(plans.clone(), vec![principal()], Bootstrap::default());
    let space = core
        .start_effect_admission(
            SpaceConfig {
                id: SPACE.to_vec(),
                database: root.join("space.sqlite"),
                limits: Default::default(),
            },
            registry(hash, addr, false),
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
    let (socket, first) = connect_root(url, hash, 1).await;
    Stock {
        socket,
        first,
        stop,
        task,
    }
}

/// Stop the stock queue at the durable acknowledgment boundary. The next
/// writer must find the pending effect using only the space directory.
async fn submit(root: &Path, hash: PlanHash, addr: SocketAddr, accepted: bool) {
    let mut stock = start(root, hash, addr).await;
    let socket = &mut stock.socket;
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
    stock.stop().await;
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
    assert_eq!(outbox.response(key).unwrap().unwrap().ingress, received);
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

async fn exercise(restart: bool, demand: bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hash = provision(root, demand, true);
    let mut sink = Sink::new().await;
    let addr = sink.listener.local_addr().unwrap();
    if !demand {
        submit(root, hash, addr, true).await;
    }
    let (mut writer, instance) = open(root, hash, addr, demand);
    if demand {
        assert!(writer.drive(std::task::Waker::noop()).unwrap().1.is_none());
    }
    assert_eq!(subscribe(&mut writer, instance), usize::from(demand));
    if demand {
        assert_eq!(subscribe(&mut writer, instance), 0);
    }
    if restart {
        assert!(writer.drive(std::task::Waker::noop()).unwrap().1.is_some());
        let held = sink.accept().await;
        drop(writer);
        drop(held);
        (writer, _) = open(root, hash, addr, demand);
        subscribe(&mut writer, instance);
    }
    let (delivery, ()) = tokio::join!(writer.next_delivery(), sink.reply());
    assert_eq!(sink.attempts.len(), 1 + usize::from(restart));
    let delivery = delivery.unwrap().unwrap();
    let delta = &delivery.frames[&actor().id].deltas[0];
    assert!(!delta.delta.is_empty());
    assert_eq!(delta.sub_id, 1);
    assert!(writer.drive(std::task::Waker::noop()).unwrap().0.is_none());
    drop(writer);
    let id = verify(root, &sink, 0);
    assert!(delta.delta.windows(32).any(|v| v == id));
    if !demand {
        reconnect(root, hash, id).await;
    }
}

#[tokio::test]
async fn commits_row_and_http_request_then_releases_the_receiver_delta() {
    timeout(LIMIT, exercise(false, false)).await.unwrap();
}

#[tokio::test]
async fn reopens_a_reserved_attempt_with_one_logical_delivery() {
    timeout(LIMIT, exercise(true, false)).await.unwrap();
}

#[tokio::test]
async fn demand_waits_for_subscription_and_coalesces() {
    timeout(LIMIT, exercise(false, true)).await.unwrap();
}

#[tokio::test]
async fn missing_grant_refuses_both_writes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let hash = provision(root, false, false);
    let sink = Sink::new().await;
    submit(root, hash, sink.listener.local_addr().unwrap(), false).await;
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
        submit(root, hash, addr, true).await;
        let (mut writer, instance) = open(root, hash, addr, false);
        subscribe(&mut writer, instance);
        drop(sink.accept().await);
        let delivery = writer.next_delivery().await.unwrap().unwrap();
        assert_eq!(delivery.frames[&actor().id].deltas.len(), 1);
        drop(writer);
        assert_eq!(sink.attempts.len(), 1);
        verify(root, &sink, 1);
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn stock_startup_retries_the_reserved_key_before_the_first_view() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let hash = provision(root, false, true);
        let mut sink = Sink::new().await;
        let addr = sink.listener.local_addr().unwrap();
        submit(root, hash, addr, true).await;
        let (writer, _) = open(root, hash, addr, false);
        let held = sink.accept().await;
        drop(writer);
        drop(held);
        let (stock, ()) = tokio::join!(start(root, hash, addr), sink.reply());
        let first = stock.first.rows.clone();
        stock.stop().await;
        assert_eq!(sink.attempts.len(), 2);
        let response = verify(root, &sink, 0);
        assert!(first.windows(32).any(|bytes| bytes == response));
    })
    .await
    .unwrap();
}
