//! Exercises the live browser binding, pools, and file lifecycle over TCP.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;

#[path = "support/socket.rs"]
mod socket;

use std::fs;

use commonfabric_core_abi::Core;
use commonfabric_core_ir::plan::{PlanHash, encode_executable, executable_hash};
use commonfabric_core_server::{
    auth::{Auth, did},
    http::serve_multi,
    protocol::*,
};
use commonfabric_core_store::binding::Store;
use futures_util::SinkExt;
use serde_json::json;
use tokio::{net::TcpListener, sync::oneshot, time::timeout};
use tokio_tungstenite::tungstenite::Message;

use socket::*;

async fn submit(socket: &mut Socket, space: u8, hash: PlanHash) -> Outcome {
    send_event(socket, space, hash, &[9]).await;
    outcome(socket, &[9]).await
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
