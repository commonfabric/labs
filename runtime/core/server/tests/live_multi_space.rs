//! Exercises the live browser binding, pools, and file lifecycle over TCP.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;

use std::{
    fs,
    net::SocketAddr,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::Core;
use commonfabric_core_exec::{Datum, Value, client::Event};
use commonfabric_core_ir::plan::{PlanHash, VerbId, encode_executable, executable_hash};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{
    auth::{Auth, Challenge, PROTOCOL, did},
    http::serve_multi,
    protocol::*,
};
use commonfabric_core_store::binding::Store;
use ed25519_dalek::SigningKey;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
const LIMIT: Duration = Duration::from_secs(30);

fn hex(id: &[u8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn key(n: u8) -> SigningKey {
    SigningKey::from_bytes(&[n; 32])
}

async fn get(addr: SocketAddr, path: &str) -> (u16, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).await.unwrap();
    let end = bytes.windows(4).position(|p| p == b"\r\n\r\n").unwrap() + 4;
    (
        std::str::from_utf8(&bytes[9..12]).unwrap().parse().unwrap(),
        bytes.split_off(end),
    )
}

async fn receive(socket: &mut Socket) -> ServerMessage {
    let Message::Binary(bytes) = socket.next().await.unwrap().unwrap() else {
        panic!("Expected binary reply")
    };
    ServerMessage::decode(&bytes).unwrap()
}

async fn connect(
    addr: SocketAddr,
    n: u8,
    hash: PlanHash,
    signer: u8,
    paint: bool,
) -> (Socket, FirstMessage) {
    let mut request = format!("ws://{addr}/spaces/{}/ws", hex(&[n; 32]))
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (mut socket, _) = connect_async(request).await.unwrap();
    let challenge: Challenge =
        serde_json::from_str(socket.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    let proof = challenge
        .proof(&key(signer), &did(&key(99).verifying_key()))
        .unwrap();
    socket.send(Message::Text(proof.into())).await.unwrap();
    let request = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 1,
        request_id: 42,
        space: vec![n; 32],
        instance: hash.0.to_vec(),
        view: fixture::VIEW.0,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: paint,
    });
    socket
        .send(Message::Binary(request.encode().unwrap().into()))
        .await
        .unwrap();
    let reply = receive(&mut socket).await;
    let ServerMessage::First(first) = reply else {
        panic!("Expected first, got {reply:?}")
    };
    assert_eq!(first.request_id, 42);
    assert!(!first.dictionaries.plans.is_empty());
    assert!(!first.rows.is_empty());
    assert_eq!(first.changes.is_some(), paint);
    (socket, first)
}

async fn submit(socket: &mut Socket, space: u8, hash: PlanHash) -> Outcome {
    let event = Event {
        subscription: 1,
        id: vec![9],
        space: vec![space; 32],
        instance: hash.0.to_vec(),
        verb: VerbId(0),
        target: None,
        causes: Default::default(),
        session_values: Default::default(),
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as f64,
        owning_row: None,
        arguments: [(
            0,
            Datum::new(Value::Int(7), LabelDictionary::new().public()),
        )]
        .into(),
        dependencies: vec![],
    };
    socket
        .send(Message::Binary(Core::encode_event(&event).unwrap().into()))
        .await
        .unwrap();
    let ServerMessage::Frame(frame) = receive(socket).await else {
        panic!("Expected frame")
    };
    assert_eq!(frame.outcomes.len(), 1);
    assert_eq!(frame.outcomes[0].client_event_id, [9]);
    frame.outcomes.into_iter().next().unwrap().kind
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn open_files(root: &Path) -> Vec<String> {
    #[cfg(target_os = "macos")]
    let paths = {
        let out = std::process::Command::new("lsof")
            .args(["-nP", "-Fn", "-p", &std::process::id().to_string()])
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .filter_map(|p| p.strip_prefix('n').map(std::path::PathBuf::from))
            .collect::<Vec<_>>()
    };
    #[cfg(target_os = "linux")]
    let paths = fs::read_dir("/proc/self/fd")
        .unwrap()
        .flatten()
        .filter_map(|e| e.path().read_link().ok())
        .collect::<Vec<_>>();
    let mut files = paths
        .iter()
        .filter(|p| p.starts_with(root) && p.extension().is_some_and(|s| s == "sqlite"))
        .map(|p| p.file_name().unwrap().to_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    files.sort();
    files.dedup();
    files
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wakes_only_requested_spaces_and_parks_after_the_last_disconnect() {
    timeout(LIMIT, exercise())
        .await
        .expect("Multi-space service stalled");
}

async fn exercise() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let public = root.join("public");
    fs::create_dir(&public).unwrap();
    let mut plan = fixture::fixture();
    // A confirmed-only gesture keeps the base relation on the server.
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
        commonfabric_core_ir::plan::Prediction::ConfirmedOnly;
    let hash = executable_hash(&plan).unwrap();
    let bytes = encode_executable(&plan).unwrap();
    let name = format!("{}.plan", hex(&hash.0));
    let spaces = (1..=10)
        .map(|n| {
            json!({
                "space_id":hex(&[n;32]),
                "sqlite_path":root.join(format!("{n}.sqlite")),
                "plan_hash":hex(&hash.0)
            })
        })
        .collect::<Vec<_>>();
    let config = serde_json::from_value(
        json!({"spaces":spaces,"plans_dir":root,"workers":1,"readers":1,"idle_ms":0}),
    )
    .unwrap();
    let auth = Auth::new(
        key(99).verifying_key(),
        [key(1).verifying_key(), key(2).verifying_key()],
        0,
        LIMIT,
        64,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel();
    let task = tokio::spawn(serve_multi(listener, public, auth, config, async {
        let _ = done.await;
    }));
    assert_eq!(
        get(addr, &format!("/spaces/{}/health", hex(&[11; 32])))
            .await
            .0,
        404
    );
    assert_eq!(
        fs::read_dir(&root)
            .unwrap()
            .filter(|item| item
                .as_ref()
                .unwrap()
                .path()
                .extension()
                .is_none_or(|ext| ext != "directory"))
            .count(),
        1
    );
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    assert!(open_files(&root).is_empty());
    let health = format!("/spaces/{}/health", hex(&[1; 32]));
    fs::write(root.join(&name), b"invalid plan").unwrap();
    assert_eq!(get(addr, &health).await.0, 503);
    assert!(!root.join("1.sqlite").exists());
    fs::write(root.join(&name), &bytes).unwrap();
    assert_eq!(get(addr, &format!("/plans/{name}")).await, (200, bytes));
    let ((mut a, first), (mut b, other)) = tokio::join!(
        connect(addr, 1, hash, 1, true),
        connect(addr, 2, hash, 2, true)
    );
    assert_eq!(first.positions.space, other.positions.space);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    assert_eq!(open_files(&root), ["1.sqlite", "2.sqlite"]);
    let (status, body) = get(addr, &format!("/spaces/{}/api/bootstrap", hex(&[1; 32]))).await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["instances"][0]["planHash"],
        hex(&hash.0)
    );
    assert!(matches!(
        submit(&mut a, 2, hash).await,
        Outcome::Refused { .. }
    ));
    let receipt = submit(&mut a, 1, hash).await;
    assert!(matches!(receipt, Outcome::Committed { .. }), "{receipt:?}");
    fs::write(root.join("3.sqlite"), b"damaged").unwrap();
    assert_eq!(
        get(addr, &format!("/spaces/{}/health", hex(&[3; 32])))
            .await
            .0,
        503
    );
    assert!(matches!(
        submit(&mut b, 2, hash).await,
        Outcome::Committed { .. }
    ));
    drop(a);
    drop(b);
    // The store releases its writer lock after closing every SQLite connection.
    for n in [1, 2] {
        let lock = fs::File::open(root.join(format!("{n}.sqlite-lock"))).unwrap();
        tokio::task::spawn_blocking(move || lock.lock().unwrap())
            .await
            .unwrap();
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    assert!(open_files(&root).is_empty());
    let (status, body) = get(addr, &health).await;
    assert_eq!(status, 200);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&body).unwrap()["status"],
        "ready"
    );
    let (mut again, reopened) = connect(addr, 1, hash, 1, true).await;
    assert!(reopened.positions.space > first.positions.space);
    assert_eq!(submit(&mut again, 1, hash).await, receipt);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    for n in [1, 2] {
        let store = Store::open(root.join(format!("{n}.sqlite"))).unwrap();
        assert_eq!(
            store
                .reader()
                .unwrap()
                .read(|s| Ok(s.image_positions()?.batch))
                .unwrap(),
            1
        );
        store.park().unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn checks_the_viewers_grant_and_runs_a_parked_deadline_once_across_restarts() {
    timeout(LIMIT, exercise_bindings())
        .await
        .expect("Source read or deadline stalled");
}

async fn exercise_bindings() {
    use commonfabric_core_ir::plan::*;
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_store::{
        binding::Row,
        labels::{Grant, LabelStore},
        schema::{Index, RelationKey, Value as Stored},
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let public = root.join("public");
    fs::create_dir(&public).unwrap();
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
    let name = |s: &str| ExportName {
        current: s.into(),
        former: Default::default(),
    };
    let relation = RelationKey {
        lineage: plan.header.lineage,
        relation: fixture::REL,
    };
    plan.relations
        .get_mut(&fixture::REL)
        .unwrap()
        .indexes
        .insert(
            SearchIndexId(1),
            IndexDef::Ordered {
                keys: vec![
                    OrderKey {
                        column: OrderColumn::Field {
                            field: fixture::KEY,
                        },
                        direction: Direction::Ascending,
                    },
                    OrderKey {
                        column: OrderColumn::RowIdentity,
                        direction: Direction::Ascending,
                    },
                ],
            },
        );
    plan.interface.outputs.insert(
        fixture::VIEW,
        ExportOutput {
            name: name("rows"),
            row_type: fixture::ROW,
            label: LabelExpr::Dynamic,
            fields: [(
                ExportFieldId(1),
                ExportField {
                    name: name("key"),
                    field: fixture::KEY,
                    ty: fixture::field(fixture::INT),
                },
            )]
            .into(),
        },
    );
    plan.rules.insert(
        RuleId(4),
        RuleDef {
            query: QueryId(1),
            handler: fixture::HANDLER,
            trigger: RuleTrigger::Schedule {
                schedule: "1".into(),
            },
            principal: RulePrincipal::InstalledBy,
            mode: RuleMode::EveryOccurrence,
            budget: RuleBudget {
                fuel: 1_000_000,
                effects: 0,
                interval_seconds: 1,
            },
        },
    );
    let hash = executable_hash(&plan).unwrap();
    fs::write(
        root.join(format!("{}.plan", hex(&hash.0))),
        encode_executable(&plan).unwrap(),
    )
    .unwrap();
    let principal = did(&key(1).verifying_key());
    for n in [2, 3] {
        let mut store = Store::open(root.join(format!("{n}.sqlite"))).unwrap();
        store.install_plan(&plan).unwrap();
        LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |w| {
                w.intern_class(Label::default())?;
                w.record_grant(Grant {
                    id: [6; 32],
                    resource: [7; 32],
                    kind: "read".into(),
                    grantee: Atom::User(principal.clone()),
                    deadline: None,
                })?;
                Ok(())
            })
            .unwrap();
        let row = Row {
            id: [19; 32],
            partition: 0,
            owner: [20; 32],
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 0,
            occurrence: None,
            fields: [(fixture::KEY.0, Stored::Int(1789))].into(),
            field_labels: Default::default(),
            reference_labels: Default::default(),
            visibility: [(Index::Owner, 0), (Index::Declared(1), 0)].into(),
        };
        store.write(|w| w.upsert(relation, &row)).unwrap();
        store.park().unwrap();
    }
    for _ in 0..2 {
        let mut spaces = (1..=3)
            .map(|n| {
                json!({
                    "space_id": hex(&[n; 32]),
                    "plan_hash": hex(&hash.0),
                    "sqlite_path": root.join(format!("{n}.sqlite"))
                })
            })
            .collect::<Vec<_>>();
        spaces[1]["read_only_export"] = json!({
            "consumer": hex(&[1; 32]),
            "view": 0,
            "index": 1,
            "resource": hex(&[7; 32]),
            "grant": hex(&[6; 32])
        });
        spaces[2]["deadline"] = json!({"rule_id":4,"installer":principal,"due_ms":1});
        let config = serde_json::from_value(
            json!({"spaces":spaces,"plans_dir":root,"workers":1,"idle_ms":0}),
        )
        .unwrap();
        let auth = Auth::new(
            key(99).verifying_key(),
            [key(1).verifying_key(), key(2).verifying_key()],
            0,
            LIMIT,
            64,
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve_multi(listener, public.clone(), auth, config, async {
            let _ = done.await;
        }));
        let source_health = format!("/spaces/{}/health", hex(&[2; 32]));
        assert_eq!(get(addr, &source_health).await.0, 404);
        for signer in [1, 2] {
            let (mut socket, local) = connect(addr, 1, hash, signer, false).await;
            let request = ClientMessage::Subscribe(SubscribeMessage {
                space: vec![2; 32],
                sub_id: 2,
                request_id: 43,
                instance: hash.0.to_vec(),
                view: fixture::VIEW.0,
                window: ViewWindow {
                    count: 10,
                    cursor: vec![],
                },
                parameters: vec![],
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
            });
            socket
                .send(Message::Binary(request.encode().unwrap().into()))
                .await
                .unwrap();
            let reply = receive(&mut socket).await;
            match (signer, reply) {
                (1, ServerMessage::First(first)) => {
                    assert!(first.rows.windows(32).any(|s| s == [19; 32]));
                    let mut client = Core::default();
                    for frame in [local, first] {
                        let bytes = ServerMessage::First(frame).encode().unwrap();
                        let result = client.deliver(&bytes);
                        assert!(result.starts_with(b"CRAB\x01\0"), "{result:?}");
                    }
                }
                (2, ServerMessage::Refusal(msg)) => assert_eq!(msg.reason, Refusal::Refused),
                (_, other) => panic!("Unexpected export result {other:?}"),
            }
        }
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        let store = Store::open(root.join("3.sqlite")).unwrap();
        let (batch, rows) = store
            .reader()
            .unwrap()
            .read(|s| Ok((s.image_positions()?.batch, s.scan_relation(relation)?)))
            .unwrap();
        assert_eq!(batch, 1);
        assert_eq!(rows.len(), 2);
        store.park().unwrap();
    }
}
