//! Exercises committed browser events, demand and interrupted HTTP attempts
//! across writer restarts with the same space and restore journals.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "support/connectors.rs"]
mod connectors;
#[path = "support/dormant.rs"]
mod dormant;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_server::directory::sharded_path;
use std::{
    collections::BTreeSet,
    fs,
    net::SocketAddr,
    path::Path,
    process::{Child, Command, Stdio},
};

use commonfabric_core_exec::outbox::State;
use commonfabric_core_ir::plan::*;
use commonfabric_core_protocol::payload::{Edit, decode_projection};
use commonfabric_core_server::{
    connectors::{
        OutboxDispatcher,
        http::{HttpRequest, HttpResponse},
    },
    protocol::{
        ClientMessage, FrameMessage, Outcome, Positions, ReasonClass, ServerMessage,
        SubscribeMessage, ViewWindow,
    },
};
use commonfabric_core_store::schema::outcome::Unsupported;
use commonfabric_core_store::{
    binding::{SourceFiles, SourcePlan, Store},
    events::{PrincipalId, pending_internal},
    log::{read_batch, trim_batch_log},
    members::{Role, Subject},
    outbox::{Failure, OutboxResponse},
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

const RECEIVER: HandlerId = HandlerId(1);

fn principal() -> PrincipalId {
    PrincipalId(key(1).did().to_bytes())
}

fn payload() -> Vec<u8> {
    HttpRequest {
        headers: Default::default(),
        method: "POST".into(),
        path: "/write".into(),
        response_headers: Default::default(),
    }
    .encode(b"one")
}

/// The ordinary gesture creates a row and enqueues. The demand variant
/// computes the same request from a single installed input row. Only the
/// private receiver can create the row carrying the terminal status.
fn application(demand: bool) -> ExecutablePlan {
    application_with_answer(demand, None)
}

/// With an answer scope, only the receiver writes a row.
fn application_with_answer(demand: bool, answer: Option<Scope>) -> ExecutablePlan {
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
    if let Some(scope) = answer {
        p.relations.get_mut(&REL).unwrap().scope = scope;
    }
    if demand || answer.is_some() {
        send.body.instructions.clear();
        send.effects.creates.clear();
    }
    if demand {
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
        self.request("/write", "fetch-token", expected).await
    }

    async fn request(&mut self, path: &str, token: &str, expected: &[u8]) -> TcpStream {
        let (stream, _) = self.listener.accept().await.unwrap();
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        while !head.ends_with("\r\n\r\n") {
            assert_ne!(reader.read_line(&mut head).await.unwrap(), 0);
        }
        assert!(head.starts_with(&format!("POST {path} HTTP/1.1\r\n")));
        assert_eq!(
            head.lines()
                .filter(|line| line.starts_with("authorization:"))
                .collect::<Vec<_>>(),
            [format!("authorization: Bearer {token}")]
        );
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

    /// The request that the only logical write came with.
    fn request_id(&self) -> [u8; 32] {
        assert_eq!(self.keys.len(), 1);
        request_id(self.keys.first().unwrap())
    }

    /// Answers a question to a model.
    async fn answer(mut stream: TcpStream) {
        stream.write_all(&connectors::answer("done")).await.unwrap();
    }

    async fn reply(mut stream: TcpStream) {
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\ndone")
            .await
            .unwrap();
    }
}

fn request_id(key: &str) -> [u8; 32] {
    std::array::from_fn(|i| u8::from_str_radix(&key[2 * i..2 * i + 2], 16).unwrap())
}

/// Reaps the interrupted server even if the sink assertion fails.
struct ServerProcess(Child);

impl Drop for ServerProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        self.0.wait().unwrap();
    }
}

/// The service with the name that the test plans state.
fn delivery(addr: SocketAddr, model: bool) -> serde_json::Value {
    let mut service = if model {
        json!({"kind":"model", "address":format!("http://{addr}/write"), "models":["small"]})
    } else {
        json!({
            "kind":"http", "address":format!("http://{addr}/"), "methods":["GET","POST"],
            "recipient":"deployment", "idempotent":true
        })
    };
    service["credential_file"] = json!("http.json");
    service["limits"] = json!({
        "attempt_ms":30_000, "request_ms":60_000, "max_response_bytes":4096
    });
    json!({"delivery":service})
}

/// Run the stock listener in a child so the parent can interrupt sync.
#[test]
#[ignore = "child process entry point for the effect tests"]
fn connector_host() {
    let root = std::path::PathBuf::from(std::env::var_os("ROW_EFFECT_FIXTURE").unwrap());
    let options = commonfabric_core_server::launch::Options {
        base: root.clone(),
        ..Default::default()
    };
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    if std::env::var_os("ROW_EFFECT_SINGLE_BLOCKING_THREAD").is_some() {
        runtime.max_blocking_threads(1);
    }
    runtime
        .enable_all()
        .thread_stack_size(commonfabric_core_server::launch::EVALUATION_STACK_BYTES)
        .build()
        .unwrap()
        .block_on(commonfabric_core_server::launch::serve(
            root.join("server.json"),
            options,
            None,
        ))
        .unwrap();
}

async fn binary(root: &Path) -> (ServerProcess, SocketAddr) {
    start_host(root, false).await
}

async fn start_host(root: &Path, single_thread: bool) -> (ServerProcess, SocketAddr) {
    use std::io::{BufRead, BufReader};
    let mut command = Command::new(std::env::current_exe().unwrap());
    if single_thread {
        command.env("ROW_EFFECT_SINGLE_BLOCKING_THREAD", "1");
    }
    let mut child = ServerProcess(
        command
            .args(["--ignored", "--exact", "connector_host", "--nocapture"])
            .env("ROW_EFFECT_FIXTURE", root)
            .stdout(Stdio::null())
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
/// Two questions, each with a view that shows whether its answer is there.
fn compiled_demand() -> (ExecutablePlan, [ViewId; 2]) {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    let source = r#"import { generateText, pattern } from "@commonfabric/pattern-language";
export const Search = pattern<{}, { one: boolean; two: boolean }>(() => ({
    one: generateText({ sink: "delivery", prompt: "one" }).pending,
    two: generateText({ sink: "delivery", prompt: "two" }).pending,
}));"#;
    let result = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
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
    let views = &p.updated_lock.views.active;
    let views = ["one", "two"].map(|name| ViewId(views[&format!("entry#Search.{name}")]));
    (decode_plan(&p.with_debug()).unwrap().executable, views)
}

async fn subscribe_in(socket: &mut Socket, space: [u8; 32], view: ViewId, instance: &[u8]) {
    let request = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 1,
        request_id: 42,
        space: space.to_vec(),
        instance: instance.to_vec(),
        view: view.0,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 1,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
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
    assert_eq!(first.positions.space, Positions::TOLD);
}

fn verify_compiled(path: &Path, relation: RelationKey, sink: &Sink) {
    let store = Store::open(path).unwrap();
    let (received, row) = store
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
            assert_eq!(rows.len(), 1);
            Ok((second.events[0].ingress, rows.into_iter().next().unwrap()))
        })
        .unwrap();
    let id = sink.request_id();
    let dispatcher = OutboxDispatcher::open(store, Default::default()).unwrap();
    let outbox = dispatcher.outbox();
    let request = outbox.request(id).unwrap().unwrap();
    assert_eq!(request.state, State::Completed);
    assert_eq!(request.payload_bytes, br#"{"prompt":"one"}"#);
    // The person who has the page open asked, and not its creator.
    assert_eq!(request.principal, PrincipalId(key(2).did().to_bytes()));
    assert_eq!(request.binding.owning_row, Some(row.id));
    assert_eq!(row.fields[&5], Stored::Bytes(id.to_vec()));
    assert_eq!(row.fields[&8], Stored::Int(1));
    let response = outbox.response(id).unwrap().unwrap();
    assert_eq!(response.ingress, received);
    let OutboxResponse::Ok(bytes) = response.response else {
        panic!()
    };
    assert_eq!(bytes, br#"{"text":"done"}"#);
    assert_eq!(row.fields[&10], Stored::Bytes(bytes));
    assert!(outbox.ready().unwrap().is_empty());
}

async fn signed_socket(addr: SocketAddr, signer: u8) -> Socket {
    use commonfabric_core_abi::session::{ClientKind, Control, Open};
    use commonfabric_core_server::{auth::PROTOCOL, lifecycle::open_proof};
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
        keys: vec![],
        signing_key: key(signer).public_key().to_vec(),
        signature: open_proof(&key(signer), &nonce, &identity, &addr.to_string()).unwrap(),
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
    directory_plan(root, sink, &application(false), false)
}

fn directory_plan(root: &Path, sink: &Sink, plan: &ExecutablePlan, model: bool) -> PlanHash {
    fs::create_dir(root.join("public")).unwrap();
    for n in [10, 11] {
        installed::synthetic(root, n, plan);
    }
    let addr = sink.listener.local_addr().unwrap();
    connectors::credential(root, "http.json", &format!("http://{addr}"), "fetch-token");
    connectors::deployment(root, delivery(addr, model));
    executable_hash(plan).unwrap()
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
        space_key: vec![],
        signature: vec![],
    };
    genesis.sign(&key(signer)).unwrap();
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
    let kind = &frame.outcomes[0].kind;
    assert!(matches!(kind, Outcome::Committed { .. }), "{kind:?}");
    assert_eq!(frame.deltas.len(), 1);
    owner
}

#[tokio::test]
async fn serve_finds_each_service_and_its_credential_by_name_in_every_space() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("public")).unwrap();
        let mut sink = Sink::new().await;
        let addr = sink.listener.local_addr().unwrap();
        let origin = format!("http://{addr}");
        let http = application(false);
        let mut model = http.clone();
        let Constant::Value {
            value: Literal::Bytes { value: bytes },
            ..
        } = &mut model.constants[1]
        else {
            panic!()
        };
        *bytes = Bytes(br#"{"prompt":"hello"}"#.to_vec());
        model.effects.get_mut(&EffectId(1)).unwrap().sink = "model".into();
        let fetch = executable_hash(&http).unwrap();
        let generate = executable_hash(&model).unwrap();
        let mut services = delivery(addr, false);
        services["model"] = json!({
            "kind":"model", "address":format!("{origin}/generate"), "models":["small"],
            "credential_file":"model.json"
        });
        connectors::credential(root, "http.json", &origin, "fetch-token");
        connectors::credential(root, "model.json", &origin, "model-token");
        connectors::deployment(root, services);
        for (n, plan) in [(10, &http), (11, &model), (12, &http)] {
            installed::synthetic(root, n, plan);
        }
        let (server, listener) = binary(root).await;
        for n in [10, 12] {
            let (space, entity) = create_root(listener, n).await;
            let mut owner = directory_event(listener, space, entity, fetch).await;
            Sink::reply(sink.accept().await).await;
            settled(&mut owner).await;
        }
        let (space, entity) = create_root(listener, 11).await;
        let mut owner = directory_event(listener, space, entity, generate).await;
        let question = connectors::question("hello");
        let mut stream = sink.request("/generate", "model-token", &question).await;
        stream.write_all(&connectors::answer("hi")).await.unwrap();
        settled(&mut owner).await;
        assert_eq!(sink.keys.len(), 3);
        assert!(sink.listener.accept().now_or_never().is_none());
        drop((owner, server));
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn serve_refuses_missing_public_or_mismatched_credentials_before_listening() {
    use commonfabric_core_server::launch;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("public")).unwrap();
    let addr = Sink::new().await.listener.local_addr().unwrap();
    for (name, origin, bearer) in [
        ("missing", "", ""),
        (
            "public/token",
            format!("http://{addr}").as_str(),
            "private-token",
        ),
        ("unscoped", "", "private-token"),
        ("wrong", "http://127.0.0.1:0", "private-token"),
        ("empty", format!("http://{addr}").as_str(), ""),
    ] {
        if name != "missing" {
            connectors::credential(root, name, origin, bearer);
        }
        let mut services = delivery(addr, false);
        services["delivery"]["credential_file"] = json!(name);
        let options = connectors::deployment(root, services);
        let (ready, _started) = oneshot::channel();
        let error = timeout(
            LIMIT,
            launch::serve(root.join("server.json"), options, Some(ready)),
        )
        .await
        .unwrap()
        .unwrap_err();
        let message = error.to_string();
        assert!(!message.contains("private-token"));
        assert!(message.contains(r#"The service "delivery""#), "{message}");
        let reason = match name {
            "missing" => "missing",
            "public/token" => "a file that the server does not publish",
            "empty" => "bearer token",
            _ => "another origin",
        };
        assert!(message.contains(reason), "{message}");
    }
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
        create_root(addr, 11).await;
        let data = sharded_path(&root.join("spaces/data"), space);
        let owner = directory_event(addr, space, entity, hash).await;
        let held = sink.accept().await;
        drop(child);
        drop((owner, held));
        let spaces = root.join("spaces");
        let untouched = dormant::neighbors(&spaces);
        // A restart without the service must leave delivery recoverable.
        let without =
            commonfabric_core_server::directory::Directory::open(&spaces, Default::default())
                .unwrap();
        without.shutdown().await;
        drop(without);

        let (child, addr) = binary(root).await;
        let retry = sink.accept().await;
        assert_eq!(sink.attempts.len(), 2);
        assert_eq!(sink.attempts[0], sink.attempts[1]);
        assert_eq!(sink.keys.len(), 1);
        let (mut owner, first) = subscription(
            signed_socket(addr, 1).await,
            space.to_vec(),
            entity.to_vec(),
            false,
            fixture::VIEW.0,
        )
        .await;
        Sink::reply(retry).await;
        // The delta arrives after the server has stored the reply.
        let delta = settled(&mut owner).await;
        drop((owner, child));
        let row = verify(&data, &sink, 0, false);
        assert!(!first.rows.windows(32).any(|v| v == row));
        assert!(delta.windows(32).any(|v| v == row));
        untouched();
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn directory_writer_commits_before_the_http_response_arrives() {
    overlapping_requests(false, false).await;
}

#[tokio::test]
async fn retry_releases_the_writer_and_fast_reply_precedes_slow_retry() {
    overlapping_requests(true, false).await;
}

#[tokio::test]
async fn suspended_http_connector_leaves_the_only_blocking_thread_for_the_next_event() {
    overlapping_requests(false, true).await;
}

async fn overlapping_requests(retry: bool, single_thread: bool) {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut sink = Sink::new().await;
        let hash = directory_config(root, &sink);
        if retry {
            let path = root.join("server.json");
            let mut config: serde_json::Value =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            config["services"]["delivery"]["limits"]["max_retries"] = json!(1);
            fs::write(path, config.to_string()).unwrap();
        }
        let (_child, addr) = start_host(root, single_thread).await;
        let (space, entity) = create_root(addr, 10).await;
        let mut owner = directory_event(addr, space, entity, hash).await;
        let mut first = sink.accept().await;
        if retry {
            drop(first);
            first = sink.accept().await;
            assert_eq!(sink.attempts[0], sink.attempts[1]);
        }
        let mut event = browser_event(&owner, 1, hash, &[8; 32]);
        event.space = space.to_vec();
        let reply = exchange(
            &mut owner,
            commonfabric_core_abi::Core::encode_event(&event).unwrap(),
        )
        .await;
        let ServerMessage::Frame(frame) = ServerMessage::decode(&reply).unwrap() else {
            panic!()
        };
        assert_eq!(frame.outcomes[0].client_event_id, event.id);
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
            "{frame:?}"
        );
        // Leave the first request blocked until the second receiver's
        // committed change reaches the subscription.
        Sink::reply(sink.accept().await).await;
        assert_eq!(sink.keys.len(), 2);
        settled(&mut owner).await;
        Sink::reply(first).await;
        settled(&mut owner).await;
    })
    .await
    .unwrap();
}

#[test]
fn the_answer_uses_the_scope_of_each_field_and_the_declared_role() {
    use commonfabric_core_exec::space_instance::response_role;
    use fixture::*;

    let mut plan = application_with_answer(false, Some(Scope::PerSpace));
    let effects = &mut plan.handlers.get_mut(&RECEIVER).unwrap().effects;
    effects.creates.clear();
    let column = FieldUse {
        relation: REL,
        field: COUNT,
    };
    effects.writes.insert(column.clone());
    plan.interface.field_scopes.insert(column, Scope::PerUser);
    assert_eq!(response_role(&plan, RECEIVER), Role::Reader);
    plan.handlers
        .get_mut(&RECEIVER)
        .unwrap()
        .effects
        .writes
        .insert(FieldUse {
            relation: REL,
            field: KEY,
        });
    assert_eq!(response_role(&plan, RECEIVER), Role::Writer);
    plan.interface.owner_handlers.insert(RECEIVER);
    assert_eq!(response_role(&plan, RECEIVER), Role::Owner);
}

#[test]
fn the_answer_checks_every_possible_destination_of_a_reference() {
    use commonfabric_core_exec::space_instance::response_role;
    use fixture::*;

    let mut plan = application_with_answer(false, Some(Scope::PerSpace));
    let input = InputId(1);
    plan.inputs.insert(
        input,
        InputDef {
            ty: REF,
            kind: InputKind::Reference {
                reads: Default::default(),
                writes: [KEY].into(),
            },
            default: None,
            requires_integrity: None,
            wish: None,
            scope: None,
        },
    );
    let handler = plan.handlers.get_mut(&RECEIVER).unwrap();
    handler.effects.creates.clear();
    handler.state.insert(ParameterId(1), input);
    handler
        .effects
        .writes_through_parameters
        .insert(ParameterId(1), [KEY].into());
    plan.interface.field_scopes.insert(
        FieldUse {
            relation: REL,
            field: KEY,
        },
        Scope::PerUser,
    );
    assert_eq!(response_role(&plan, RECEIVER), Role::Reader);
    plan.relations
        .insert(RelationId(99), plan.relations[&REL].clone());
    assert_eq!(response_role(&plan, RECEIVER), Role::Writer);
}

#[tokio::test]
async fn a_readers_press_sends_only_when_the_answer_is_theirs_to_write() {
    timeout(LIMIT, async {
        for scope in [Scope::PerSpace, Scope::PerUser] {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            let mut sink = Sink::new().await;
            let hash = directory_plan(
                root,
                &sink,
                &application_with_answer(false, Some(scope)),
                false,
            );
            let path = installed::path(root, 10);
            let mut store = Store::open(&path).unwrap();
            let reader = PrincipalId(installed::id(2));
            store
                .set_member(Subject::Principal(reader), Some(Role::Reader))
                .unwrap();
            store.park().unwrap();

            let (child, addr) = binary(root).await;
            let (space, entity) = create_root(addr, 10).await;
            let open = |signer| async move {
                subscription(
                    signed_socket(addr, signer).await,
                    space.to_vec(),
                    entity.to_vec(),
                    false,
                    fixture::VIEW.0,
                )
                .await
            };
            let (mut socket, empty) = open(2).await;
            let event = browser_event(&socket, 10, hash, &[7; 32]);
            let bytes = exchange(
                &mut socket,
                commonfabric_core_abi::Core::encode_event(&event).unwrap(),
            )
            .await;
            let ServerMessage::Frame(frame) = ServerMessage::decode(&bytes).unwrap() else {
                panic!("Missing event receipt")
            };
            assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
            if scope == Scope::PerUser {
                Sink::reply(sink.accept().await).await;
                settled(&mut socket).await;
                let (_, own) = open(2).await;
                let (_, other) = open(1).await;
                assert_ne!(own.rows, empty.rows);
                assert_eq!(other.rows, empty.rows);
            }
            drop((socket, child));
            let store = Store::open(path).unwrap();
            let attempts = commonfabric_core_store::outbox::attempts(&store, 0).unwrap();
            assert_eq!(attempts.len(), usize::from(scope == Scope::PerUser));
            let dispatcher = OutboxDispatcher::open(store, Default::default()).unwrap();
            assert!(dispatcher.outbox().ready().unwrap().is_empty());
        }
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
        let data = sharded_path(&root.join("spaces/data"), space);
        fs::write(
            root.join("spaces/parking.json"),
            r#"{"idle_ms":0,"sweep_ms":10}"#,
        )
        .unwrap();

        let (child, addr) = binary(root).await;
        let mut owner = directory_event(addr, space, entity, hash).await;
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
        let row = verify(&data, &sink, 0, false);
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

/// Checks the durable position after the server has answered the window. The page
/// changes when the answer arrives, and not when the request is recorded.
async fn assert_position(database: &Path, socket: &mut Socket, space: u64) {
    for request_id in 43.. {
        let window = ClientMessage::Window(commonfabric_core_server::protocol::WindowMessage {
            sub_id: 1,
            request_id,
            window: ViewWindow {
                cursor: vec![],
                count: 1,
            },
        });
        socket
            .send(Message::Binary(window.encode().unwrap().into()))
            .await
            .unwrap();
        // An update can arrive before the answer to this window.
        let position = loop {
            let reply = receive(socket).await;
            let ServerMessage::Frame(frame) = reply else {
                panic!("{reply:?}")
            };
            let [delta] = frame.deltas.as_slice() else {
                panic!("{frame:?}")
            };
            assert_eq!(delta.sub_id, 1);
            if delta.request_id == Some(request_id) {
                assert_eq!(delta.positions.space, Positions::TOLD);
                break installed::position(database);
            }
        };
        if position == space {
            return;
        }
        // The reply can race the connector's durable commit.
        assert_eq!(position, space - 1);
    }
}

async fn directory_demand(restart: bool) {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut sink = Sink::new().await;
        let (plan, [one, two]) = compiled_demand();
        let lineage = plan.header.lineage;
        directory_plan(root, &sink, &plan, true);
        let (child, addr) = binary(root).await;
        let (space, instance) = create_plan_root(addr, 10, lineage).await;
        drop(child);
        let path = sharded_path(&root.join("spaces/data"),space)
            .join("space.sqlite");
        let mut store = Store::open(&path).unwrap();
        store
            .set_member(
                Subject::Principal(PrincipalId(key(2).did().digest())),
                Some(Role::Reader),
            )
            .unwrap();
        store.park().unwrap();
        let (child, addr) = binary(root).await;
        let mut viewer = signed_socket(addr, 2).await;
        assert!(sink.listener.accept().now_or_never().is_none());
        assert_eq!(installed::position(&path), 0);
        subscribe_in(&mut viewer, space, one, &instance).await;
        let question = connectors::question("one");
        let held = sink.accept_body(&question).await;
        assert_position(&path, &mut viewer, 1).await;
        let (child, addr, viewer) = if restart {
            drop((child, viewer, held));
            let (child, addr) = binary(root).await;
            let retry = sink.accept_body(&question).await;
            assert_eq!(sink.attempts.len(), 2);
            assert_eq!(sink.keys.len(), 1);
            let mut viewer = signed_socket(addr, 2).await;
            assert_eq!(installed::position(&path), 1);
            subscribe_in(&mut viewer, space, one, &instance).await;
            Sink::answer(retry).await;
            assert_position(&path, &mut viewer, 2).await;
            (child, addr, viewer)
        } else {
            Sink::answer(held).await;
            assert_position(&path, &mut viewer, 2).await;
            (child, addr, viewer)
        };
        let mut equal = signed_socket(addr, 1).await;
        assert_eq!(installed::position(&path), 2);
        subscribe_in(&mut equal, space, one, &instance).await;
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
        // The first rule in the order of the numbers can be that of either view.
        let relation = |rule: &RuleId| RelationKey {
            lineage,
            relation: RelationId(rule.0),
        };
        let store = Store::open(&path).unwrap();
        let mut reader = store.reader().unwrap();
        let mut asked = plan.rules.keys().map(relation).collect::<Vec<_>>();
        asked.retain(|&key| !reader.read(|s| s.scan_relation(key)).unwrap().is_empty());
        assert_eq!(asked.len(), 1);
        drop(reader);
        store.park().unwrap();
        verify_compiled(&path, asked[0], &sink);
        if !restart {
            let (child, addr) = binary(root).await;
            let mut different = signed_socket(addr, 2).await;
            assert_eq!(installed::position(&path), 2);
            subscribe_in(&mut different, space, two, &instance).await;
            let held = sink.accept_body(&connectors::question("two")).await;
            assert_position(&path, &mut different, 3).await;
            Sink::answer(held).await;
            assert_position(&path, &mut different, 4).await;
            assert_eq!(sink.keys.len(), 2);
            drop(child);
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn signed_branch_records_an_unsent_effect_and_dispatches_only_on_merge() {
    timeout(LIMIT, branch_effect(None)).await.unwrap();
}

#[tokio::test]
async fn signed_branch_merge_rechecks_the_recipient_before_committing_rows() {
    timeout(
        LIMIT,
        branch_effect(Some(ReasonClass::Unsupported(Unsupported::Service))),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn signed_branch_merge_counts_paid_requests_at_the_time_of_the_merge() {
    timeout(LIMIT, branch_effect(Some(ReasonClass::Budget)))
        .await
        .unwrap();
}

async fn branch_effect(refusal: Option<ReasonClass>) {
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
    let data = sharded_path(&root.join("spaces/data"), space);
    let path = data.join("space.sqlite");
    let store = Store::open(&path).unwrap();
    let admin = commonfabric_core_server::resolve::space_instance(&store).unwrap();
    store.park().unwrap();
    let command = |verb: SpaceVerbId, n: u64| {
        ClientMessage::Event(EventMessage {
            client_event_id: vec![verb as u8; 32],
            space: space.to_vec(),
            instance: admin.as_bytes().to_vec(),
            plan: None,
            handler: verb as u32,
            created_at_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as f64,
            owning_row: None,
            arguments: arguments(&[(1, Stored::Bytes(n.to_le_bytes().to_vec()))].into()).unwrap(),
            session_values: vec![],
            dependencies: vec![],
            evidence: None,
            statement: vec![],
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
    let dispatcher = OutboxDispatcher::open(store, Default::default()).unwrap();
    assert!(dispatcher.outbox().ready().unwrap().is_empty());
    assert!(
        dispatcher
            .outbox()
            .request(image.effects()[0].key)
            .unwrap()
            .is_none()
    );
    dispatcher.into_store().park().unwrap();
    if refusal == Some(ReasonClass::Budget) {
        let path = root.join("server.json");
        let mut config: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        config["services"]["delivery"]["paid"] = json!(true);
        config["daily_limits"] = json!({"people": 0});
        fs::write(path, config.to_string()).unwrap();
    } else if refusal == Some(ReasonClass::Unsupported(Unsupported::Service)) {
        // Not everybody may read this space.
        let mut services = delivery(sink.listener.local_addr().unwrap(), false);
        services["delivery"]["recipient"] = json!("everyone");
        connectors::deployment(root, services);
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
    if let Some(reason) = refusal {
        assert_eq!(fields[&2], Stored::text(&"refused".into()));
        assert_eq!(fields[&3], Stored::Enum(reason.code().into()));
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
    let row = verify(&data, &sink, 0, true);
    assert!(delta.windows(32).any(|v| v == row));
}

/// One request receives a response at the sink's limit, and one a byte more.
/// The third waits behind both, and a fourth follows a restart. Another person
/// has the space open all the while.
#[tokio::test]
async fn a_response_larger_than_a_write_holds_back_no_other() {
    // A write by the server alone has room for 2 MiB.
    const LIMIT_BYTES: usize = 3 << 20;
    timeout(LIMIT * 4, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut sink = Sink::new().await;
        let hash = directory_config(root, &sink);
        let path = root.join("server.json");
        let mut config: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        // All requests are sent before the first response arrives.
        config["services"]["delivery"]["limits"] = json!({
            "attempt_ms":600_000, "request_ms":600_000, "max_response_bytes":LIMIT_BYTES
        });
        fs::write(path, config.to_string()).unwrap();
        let (child, addr) = binary(root).await;
        let (space, entity) = create_root(addr, 10).await;
        drop(child);
        let data = sharded_path(&root.join("spaces/data"), space);
        let mut store = Store::open(data.join("space.sqlite")).unwrap();
        let reader = PrincipalId(key(2).did().digest());
        store
            .set_member(Subject::Principal(reader), Some(Role::Reader))
            .unwrap();
        store.park().unwrap();

        let (child, addr) = binary(root).await;
        let mut owner = directory_event(addr, space, entity, hash).await;
        let event = |socket: &Socket, n: u8| {
            let mut event = browser_event(socket, 1, hash, &[n; 32]);
            event.space = space.to_vec();
            commonfabric_core_abi::Core::encode_event(&event).unwrap()
        };
        let mut streams = vec![sink.accept().await];
        for n in [8, 9] {
            let bytes = event(&owner, n);
            exchange(&mut owner, bytes).await;
            streams.push(sink.accept().await);
        }
        let open = |addr, signer| async move {
            let socket = signed_socket(addr, signer).await;
            let instance = entity.to_vec();
            subscription(socket, space.to_vec(), instance, false, fixture::VIEW.0)
                .await
                .0
        };
        let mut other = open(addr, 2).await;
        let head = HttpResponse {
            status: 200,
            headers: Default::default(),
        };
        let framing = serde_json::to_vec(&head).unwrap().len() + 1;
        let largest = LIMIT_BYTES - framing;
        for (mut stream, size) in streams.into_iter().zip([largest, largest + 1, 4]) {
            let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {size}\r\n\r\n");
            stream.write_all(head.as_bytes()).await.unwrap();
            stream.write_all(&vec![b'a'; size]).await.unwrap();
            settled(&mut owner).await;
            settled(&mut other).await;
        }
        // The space still answers. Only the owner may write.
        let bytes = event(&other, 11);
        let bytes = exchange(&mut other, bytes).await;
        let ServerMessage::Frame(frame) = ServerMessage::decode(&bytes).unwrap() else {
            panic!("Missing event receipt")
        };
        assert!(matches!(
            &frame.outcomes[0].kind,
            Outcome::Refused { reason } if reason.class() == ReasonClass::Role(Role::Writer)
        ));
        drop((owner, other, child));

        let (child, addr) = binary(root).await;
        let mut owner = open(addr, 1).await;
        let bytes = event(&owner, 10);
        exchange(&mut owner, bytes).await;
        Sink::reply(sink.accept().await).await;
        settled(&mut owner).await;
        drop((owner, child));
        assert_eq!(sink.attempts.len(), 4);

        let store = Store::open(data.join("space.sqlite")).unwrap();
        let mut reader = store.reader().unwrap();
        assert!(reader.read(pending_internal).unwrap().is_empty());
        let dispatcher = OutboxDispatcher::open(store, Default::default()).unwrap();
        let outbox = dispatcher.outbox();
        assert!(outbox.ready().unwrap().is_empty());
        let sizes = sink.attempts.iter().map(|key| {
            let byte = |i| u8::from_str_radix(&key[2 * i..2 * i + 2], 16).unwrap();
            let key = std::array::from_fn(byte);
            match outbox.response(key).unwrap().unwrap().response {
                OutboxResponse::Ok(bytes) => Ok(bytes.len()),
                OutboxResponse::Error(failure) => Err(failure),
                other => panic!("{other:?}"),
            }
        });
        assert_eq!(
            sizes.collect::<Vec<_>>(),
            [
                Ok(LIMIT_BYTES),
                Err(Failure::Decode),
                Ok(framing + 4),
                Ok(framing + 4)
            ]
        );
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn serve_refuses_a_response_limit_that_no_event_can_carry() {
    use commonfabric_core_store::outbox::largest_response;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let sink = Sink::new().await;
    directory_config(root, &sink);
    let addr = sink.listener.local_addr().unwrap();
    let mut services = delivery(addr, false);
    services["delivery"]["limits"]["max_response_bytes"] = json!(largest_response() + 1);
    let options = connectors::deployment(root, services);
    let (ready, _started) = oneshot::channel();
    let error = timeout(
        LIMIT,
        commonfabric_core_server::launch::serve(root.join("server.json"), options, Some(ready)),
    )
    .await
    .unwrap()
    .unwrap_err()
    .to_string();
    assert!(error.contains(&largest_response().to_string()), "{error}");
}

/// A page whose title a live text field sets, and an action that can send a
/// request.
const LETTER: &str = r#"
import {pattern,handler,fetch,type PatternState,type Default} from "@commonfabric/pattern-language";
type State={title:Default<string,"Room">;sent:Default<number,0>};
const edit=handler<{value:string},Pick<State,"title">>(({value},s)=>{s.title=value;});
const send=handler<void,Pick<State,"sent">>((_,s)=>{
  s.sent=s.sent+1;
  fetch({sink:"delivery",method:"POST",url:"/write",body:"one"});
});
export const Letter=pattern((s:PatternState<State>)=>({
  edit:edit(s),send:send(s),title:s.title,sent:s.sent
}));"#;

/// Joins a text edit to the action, as a client may for a person who types
/// and then acts at once. Returns the outcomes and the space's batch count.
async fn act_after_typing(source: &str) -> (Vec<Outcome>, u64) {
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    use commonfabric_core_identity::sha256;
    use commonfabric_core_protocol::interaction as wire;

    let result = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = result
    else {
        panic!("{result:?}")
    };
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let lock = &compiled.updated_lock;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let sink = Sink::new().await;
    let hash = directory_plan(root, &sink, &plan, false);
    let (child, addr) = binary(root).await;
    let (space, instance) = create_plan_root(addr, 10, plan.header.lineage).await;
    drop(child);
    let file = sharded_path(&root.join("spaces/data"), space).join("space.sqlite");
    let mut store = Store::open(&file).unwrap();
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: lock.to_json().unwrap().into_bytes(),
    };
    let saved = SourcePlan {
        plan: &plan,
        entry: &files.entry,
        export: "Letter",
        debug: None,
    };
    store
        .install_plans_with_source(&[saved], &files.record("compiler").unwrap(), Some(&files))
        .unwrap();
    store.park().unwrap();

    let (child, addr) = binary(root).await;
    let view = lock.views.active["entry#Letter.title"];
    let (mut author, session) = signed_view(addr, 10, hash, 1, view).await;
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let target = |name| wire::Target {
        instance,
        handler: lock.exports.active[&format!("verb:entry#Letter.{name}")],
        owning_row: None,
    };
    let edit = wire::ReplayBurst {
        burst_id: [2; 16],
        after_burst_id: None,
        target: target("edit"),
        plan_hash: hash.0,
        created_at_ms: time,
        coalesced_argument: arguments(&[(0, Stored::text(&"Typed".into()))].into()).unwrap(),
    };
    let mut send = wire::Signed {
        request_id: 90,
        session_slot: session.session_slot,
        space: key(10).public_key().to_vec(),
        signature: vec![],
        body: wire::Body::Invoke(wire::Invocation {
            client_event_id: vec![3; 32],
            event_seq: 1,
            created_at_ms: time,
            branch: None,
            action: wire::Action::Event(Box::new(wire::Event {
                target: target("send"),
                plan_hash: hash.0,
                arguments: arguments(&Default::default()).unwrap(),
                authority: wire::Authority::Ordinary,
                dependencies: vec![],
                session_scope_values: vec![],
                sealed_burst: Some(wire::SealedBurst::Replay(edit)),
                after_burst_id: None,
                statement: vec![],
            })),
        }),
    };
    send.signature = key(1)
        .try_sign_cose(&send.payload(session.session_anchor, None, sha256).unwrap())
        .unwrap()
        .to_vec();
    let reply = exchange(&mut author, send.encode().unwrap()).await;
    let frame = FrameMessage::decode_batch(&reply).unwrap().0;
    drop((author, child));
    let store = Store::open(&file).unwrap();
    let head = store.reader().unwrap().read(|s| s.image_positions());
    let outcomes = frame.outcomes.into_iter().map(|o| o.kind).collect();
    (outcomes, head.unwrap().batch)
}

/// A page that keeps a mailer. It calls the mailer twice in one event.
const MAILER: &str = r#"
import {pattern,handler,fetch,type PatternState,type Default,type InstanceRef,type Verb} from "@commonfabric/pattern-language";
interface Mailing {send:Verb<void>}
type Mailed={sent:Default<number,0>};
const send=handler<void,Mailed>((_,s)=>{
  s.sent=s.sent+1;
  fetch({sink:"delivery",method:"POST",url:"/write",body:"one"});
});
const Mailer=pattern((s:PatternState<Mailed>)=>({send:send(s)}));
type State={title:Default<string,"Room">;mailer?:InstanceRef<Mailing>};
const fill=handler<void,State>((_,s)=>{
  const mailer:InstanceRef<Mailing>=Mailer({});
  s.mailer=mailer;
});
const tell=handler<void,State>((_,s)=>{
  const mailer=s.mailer;
  if(mailer!==undefined){mailer.send();s.title="Told";mailer.send();}
});
export const Page=pattern((s:PatternState<State>)=>({
  fill:fill(s),tell:tell(s),title:s.title
}));"#;

/// A server with a page of the given pattern, and person 1 at that page.
struct Mailer {
    dir: tempfile::TempDir,
    sink: Sink,
    child: ServerProcess,
    lock: commonfabric_core_compiler::PlanLock,
    hash: PlanHash,
    space: [u8; 32],
    page: [u8; 32],
    caller: Socket,
}

impl Mailer {
    /// `recipient` says who learns what the service receives.
    async fn new(source: &str, recipient: &str) -> Self {
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let result = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = result
        else {
            panic!("{result:?}")
        };
        let lock = compiled.updated_lock;
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let sink = Sink::new().await;
        let hash = directory_plan(dir.path(), &sink, &plan, false);
        let mut services = delivery(sink.listener.local_addr().unwrap(), false);
        services["delivery"]["recipient"] = recipient.into();
        connectors::deployment(dir.path(), services);
        let mut store = Store::open(installed::path(dir.path(), 10)).unwrap();
        for link in &compiled.links {
            let part = decode_executable(&link.plan_bytes).unwrap();
            store.write(|w| w.retain_executable(&part)).unwrap();
        }
        // A service that others can read takes requests only from a public space.
        store
            .set_member(Subject::Everyone, Some(Role::Reader))
            .unwrap();
        store.park().unwrap();
        // The host with the connectors has no compiler.
        let (addr, stop, task) = installed::serve(dir.path()).await;
        socket::save_pattern(addr, installed::id(10), &lock, 1, source).await;
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();

        fs::write(
            dir.path().join("spaces/parking.json"),
            r#"{"idle_ms":0,"sweep_ms":10}"#,
        )
        .unwrap();
        let (child, addr) = binary(dir.path()).await;
        let view = lock.views.active["entry#Page.title"];
        let (space, page) = create_plan_root(addr, 10, plan.header.lineage).await;
        let socket = signed_socket(addr, 1).await;
        let (caller, _) = subscription(socket, space.to_vec(), page.to_vec(), false, view).await;
        Self {
            dir,
            sink,
            child,
            lock,
            hash,
            space,
            page,
            caller,
        }
    }

    async fn press(&mut self, id: u8, verb: &str) -> Outcome {
        let mut event = browser_event(&self.caller, 10, self.hash, &[id; 32]);
        event.handler = HandlerId(self.lock.exports.active[&format!("verb:entry#Page.{verb}")]);
        event.arguments.clear();
        let bytes = commonfabric_core_abi::Core::encode_event(&event).unwrap();
        self.caller
            .send(Message::Binary(bytes.into()))
            .await
            .unwrap();
        outcome(&mut self.caller, &[id; 32]).await
    }
}

/// If others can see what the service receives, they would learn from a request that the
/// other verb did not fail. The answer then is the same for every value of the limit.
#[tokio::test]
async fn a_request_does_not_show_whether_a_private_value_fails_a_call() {
    let source = MAILER
        .replace("type PatternState,", "type PatternState,type PerUser,type Confidential,type CurrentPrincipal,")
        .replace(
            "interface Mailing {",
            r#"type Own=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface Mailing {raise:Verb<void>;check:Verb<void>;"#,
        )
        .replace(
            "type Mailed={",
            "type Mailed={limit:PerUser<Confidential<Default<number,1>,Own>>;",
        )
        .replace("  s.sent=s.sent+1;\n", "")
        .replace(
            "const Mailer=",
            r#"const raise=handler<void,Mailed>((_,s)=>{s.limit=100;});
const check=handler<void,Mailed>((_,s)=>{
  if(s.limit>10)throw new Error("The limit is too large.");
});
const Mailer="#,
        )
        .replace("({send:send(s)})", "({send:send(s),raise:raise(s),check:check(s)})")
        .replace(
            r#"mailer.send();s.title="Told";mailer.send();"#,
            "mailer.send();mailer.check();",
        )
        .replace(
            "export const Page",
            r#"const lift=handler<void,State>((_,{mailer})=>{
  if(mailer!==undefined)mailer.raise();
});
export const Page"#,
        )
        .replace("tell:tell(s)", "tell:tell(s),lift:lift(s)");
    timeout(LIMIT * 2, async {
        for (recipient, small) in [("deployment", None), ("everyone", Some(ReasonClass::Label))] {
            let mut mailer = Mailer::new(&source, recipient).await;
            let refused = |outcome: &Outcome| match outcome {
                Outcome::Refused { reason } => Some(reason.class()),
                _ => None,
            };
            assert_eq!(refused(&mailer.press(2, "fill").await), None);
            let told = mailer.press(3, "tell").await;
            assert_eq!(refused(&told), small, "{recipient}: {told:?}");
            if small.is_none() {
                Sink::reply(mailer.sink.accept().await).await;
            }
            assert_eq!(refused(&mailer.press(4, "lift").await), None);
            let told = mailer.press(5, "tell").await;
            assert!(refused(&told).is_some(), "{recipient}: {told:?}");
            let sent = usize::from(small.is_none());
            assert_eq!(mailer.sink.attempts.len(), sent, "{recipient}");
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn each_call_of_an_event_sends_a_request_and_gets_its_answer() {
    timeout(LIMIT * 2, async {
        let mut mailer = Mailer::new(MAILER, "deployment").await;
        for (id, verb) in [(2, "fill"), (3, "tell")] {
            let sent = mailer.press(id, verb).await;
            assert!(
                matches!(sent, Outcome::Committed { .. }),
                "{verb}: {sent:?}"
            );
        }
        let Mailer {
            dir,
            mut sink,
            child,
            space,
            page,
            caller,
            ..
        } = mailer;
        for _ in 0..2 {
            Sink::reply(sink.accept().await).await;
        }
        // The service can tell the two requests apart.
        assert_eq!((sink.attempts.len(), sink.keys.len()), (2, 2));
        drop(caller);
        let data = sharded_path(&dir.path().join("spaces/data"), space);
        wait_for_park(&data).await;
        drop(child);

        // Each answer ran in the instance that asked.
        let store = Store::open(data.join("space.sqlite")).unwrap();
        let answers = store
            .reader()
            .unwrap()
            .read(|s| {
                assert!(pending_internal(s)?.is_empty());
                let head = s.image_positions()?;
                let mut answers = std::collections::BTreeMap::new();
                for batch in 1..=head.batch {
                    let batch = read_batch(s, head.generation, batch)?.unwrap();
                    answers.extend(batch.events.into_iter().map(|e| (e.ingress, e)));
                }
                Ok(answers)
            })
            .unwrap();
        let dispatcher = OutboxDispatcher::open(store, Default::default()).unwrap();
        for key in &sink.keys {
            let answer = dispatcher
                .outbox()
                .response(request_id(key))
                .unwrap()
                .unwrap();
            let event = &answers[&answer.ingress];
            assert!(event.outcome.applied(), "{event:?}");
            assert!(!event.target.starts_with(&page));
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn an_edit_never_shares_a_batch_with_an_action_that_can_send_a_request() {
    timeout(LIMIT * 4, async {
        let request = LETTER.lines().find(|l| l.contains("fetch({")).unwrap();
        let (outcomes, batches) = act_after_typing(&LETTER.replace(request, "")).await;
        assert!(
            matches!(
                outcomes.as_slice(),
                [Outcome::Committed { .. }, Outcome::Committed { .. }]
            ),
            "{outcomes:?}"
        );
        assert_eq!(batches, 1);

        let (outcomes, batches) = act_after_typing(LETTER).await;
        assert!(
            matches!(outcomes.as_slice(), [Outcome::Refused { reason }]
                if reason.class() == ReasonClass::Invalid),
            "{outcomes:?}"
        );
        assert_eq!(batches, 0);
    })
    .await
    .unwrap();
}

/// Holds two requests while `trim` shortens the stopped space's history, then
/// answers both after a restart and expects `applied` of the answers to run.
async fn answer_after(trim: impl FnOnce(Store) -> Store, applied: usize) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mut sink = Sink::new().await;
    let hash = directory_config(root, &sink);
    let (child, addr) = binary(root).await;
    let (space, entity) = create_root(addr, 10).await;
    drop(child);
    let data = sharded_path(&root.join("spaces/data"), space);
    let mut store = Store::open(data.join("space.sqlite")).unwrap();
    let neighbor = PrincipalId(key(2).did().to_bytes());
    store
        .set_member(Subject::Principal(neighbor), Some(Role::Writer))
        .unwrap();
    store.park().unwrap();

    let (child, addr) = binary(root).await;
    let mut owner = directory_event(addr, space, entity, hash).await;
    let first = sink.accept().await;
    send_event(&mut owner, 10, hash, &[8; 32]).await;
    let sent = outcome(&mut owner, &[8; 32]).await;
    assert!(matches!(sent, Outcome::Committed { .. }), "{sent:?}");
    let second = sink.accept().await;
    drop(child);
    drop((owner, first, second));
    let store = trim(Store::open(data.join("space.sqlite")).unwrap());
    store.park().unwrap();

    fs::write(
        root.join("spaces/parking.json"),
        r#"{"idle_ms":0,"sweep_ms":10}"#,
    )
    .unwrap();
    let (child, addr) = binary(root).await;
    let (mut neighbor, _) = subscription(
        signed_socket(addr, 2).await,
        space.to_vec(),
        entity.to_vec(),
        false,
        fixture::VIEW.0,
    )
    .await;
    for _ in 0..2 {
        Sink::reply(sink.accept().await).await;
    }
    assert_eq!((sink.attempts.len(), sink.keys.len()), (4, 2));
    // Several answers can reach the neighbor in one publication (EFFECT-83).
    let mut seen = BTreeSet::new();
    while seen.len() < applied {
        let delta = settled(&mut neighbor).await;
        let changes = decode_projection(&delta, true).unwrap();
        for edit in changes.values().flatten() {
            if let Edit::Update { id, fields, .. } = edit {
                assert_eq!(
                    fields[&fixture::KEY.0].as_ref().unwrap().value,
                    Some(Stored::Int(0))
                );
                assert!(seen.insert(*id));
            }
        }
    }
    assert_eq!(seen.len(), applied);
    send_event(&mut neighbor, 10, hash, &[9; 32]).await;
    let sent = outcome(&mut neighbor, &[9; 32]).await;
    assert!(matches!(sent, Outcome::Committed { .. }), "{sent:?}");
    Sink::reply(sink.accept().await).await;
    settled(&mut neighbor).await;
    drop(neighbor);
    wait_for_park(&data).await;
    drop(child);

    let store = Store::open(data.join("space.sqlite")).unwrap();
    let relation = RelationKey {
        lineage: LineageId([1; 32]),
        relation: fixture::REL,
    };
    let (pending, rows) = store
        .reader()
        .unwrap()
        .read(|s| Ok((pending_internal(s)?, s.scan_relation(relation)?)))
        .unwrap();
    assert!(pending.is_empty());
    let answers = rows.iter().filter(|r| r.fields[&0] == Stored::Int(0));
    let applied = applied + 1;
    assert_eq!((rows.len(), answers.count()), (3 + applied, applied));
}

/// Runs retention at `at` with requests that expire at `expiry`.
fn retain_until(store: Store, expiry: i64, at: i64) -> Store {
    use commonfabric_core_exec::space_instance::SpaceInstance;
    let path = store.path().to_owned();
    store.park().unwrap();
    let db = rusqlite::Connection::open(&path).unwrap();
    let changed = db
        .execute("UPDATE outbox SET expires_at_ms=?", [expiry])
        .unwrap();
    assert_eq!(changed, 2);
    drop(db);
    let mut space = SpaceInstance::open(Store::open(path).unwrap(), false).unwrap();
    for _ in 0..4 {
        space.retain_outcomes(at, 0).unwrap();
    }
    space.into_store().unwrap()
}

const YEAR_MS: i64 = 365 * 86_400_000;

fn time() -> i64 {
    std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap()
        .as_millis() as i64
}

#[tokio::test]
async fn an_answer_runs_after_the_history_window_has_passed_its_request() {
    let hold = |store| retain_until(store, time() + 2 * YEAR_MS, time() + YEAR_MS);
    timeout(LIMIT * 4, answer_after(hold, 2)).await.unwrap();
}

#[tokio::test]
async fn history_keeps_the_batch_of_a_request_only_until_it_expires() {
    // The newest batch always stays, so the second answer still runs.
    let expire = |store| retain_until(store, time() + YEAR_MS, time() + YEAR_MS);
    timeout(LIMIT * 4, answer_after(expire, 1)).await.unwrap();
}

#[tokio::test]
async fn an_answer_whose_request_left_the_history_is_refused_alone() {
    let trim = |mut store| {
        while trim_batch_log(&mut store, 2).unwrap() < 2 {}
        store
    };
    timeout(LIMIT * 4, answer_after(trim, 1)).await.unwrap();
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

fn verify(root: &Path, sink: &Sink, status: i64, merged: bool) -> [u8; 32] {
    let store = Store::open(root.join("space.sqlite")).unwrap();
    let relation = RelationKey {
        lineage: LineageId([1; 32]),
        relation: fixture::REL,
    };
    let (received, id) = store
        .reader()
        .unwrap()
        .read(|s| {
            let head = s.image_positions()?;
            // The fork precedes replay and the merge receipt precedes egress.
            assert_eq!(head.batch, if merged { 4 } else { 2 });
            let first = read_batch(s, head.generation, if merged { 2 } else { 1 })?.unwrap();
            let second = read_batch(s, head.generation, head.batch)?.unwrap();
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
            Ok((second.events[0].ingress, response.id))
        })
        .unwrap();
    let key = sink.request_id();
    let dispatcher = OutboxDispatcher::open(store, Default::default()).unwrap();
    let outbox = dispatcher.outbox();
    let request = outbox.request(key).unwrap().unwrap();
    assert_eq!(request.batch, if merged { 2 } else { 1 });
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

fn verify_refused(root: &Path) {
    let store = Store::open(root.join("space.sqlite")).unwrap();
    store
        .reader()
        .unwrap()
        .read(|s| {
            let head = s.image_positions()?;
            let batch = read_batch(s, head.generation, head.batch - 1)?.unwrap();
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
    let dispatcher = OutboxDispatcher::open(store, Default::default()).unwrap();
    assert!(dispatcher.outbox().ready().unwrap().is_empty());
}

async fn wait_for_park(root: &Path) {
    let path = root.join("space.sqlite");
    tokio::task::spawn_blocking(move || installed::wait_for_park(path))
        .await
        .unwrap();
}

#[path = "support/harness_delivery.rs"]
mod harness_delivery;
