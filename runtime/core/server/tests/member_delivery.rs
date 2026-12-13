//! Exercises cross-plan dispatch and the stock browser protocol over live sockets.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[path = "support/member.rs"]
mod member;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::Core;
use commonfabric_core_exec::{Datum, Reference, Value, client::Event};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{
    auth::Auth,
    exec_core::ExecSpaceCore,
    http::{HttpConfig, PlanAssets, serve},
    protocol::*,
    queue::{Space, SpaceConfig},
};
use commonfabric_core_store::{
    binding::Store,
    schema::{RelationKey, Value as Stored},
};
use fixture::*;
use futures_util::SinkExt;
use socket::*;
use std::{
    fs,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpListener, sync::oneshot, time::timeout};
use tokio_tungstenite::tungstenite::Message;

async fn call(socket: &mut Socket, hash: PlanHash, id: u8) -> Outcome {
    let public = LabelDictionary::new().public();
    let event = Event {
        subscription: 1,
        id: vec![id],
        space: vec![1; 32],
        instance: socket.instance.to_vec(),
        plan: hash,
        handler: HandlerId(0),
        target: None,
        causes: Default::default(),
        session_values: Default::default(),
        owning_row: None,
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as f64,
        arguments: [
            (0, Datum::new(Value::Int(7), public.clone())),
            (
                1,
                Datum::new(
                    Value::Reference(Reference::Handle(Id::from_bytes([id; 32]))),
                    public,
                ),
            ),
        ]
        .into(),
        dependencies: vec![],
    };
    socket
        .send(Message::Binary(Core::encode_event(&event).unwrap().into()))
        .await
        .unwrap();
    outcome(socket, &[id]).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn member_sends_commit_both_plans_and_refresh_connected_viewers() {
    timeout(LIMIT, exercise(false)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_provider_caller_integrity_rolls_back_the_parent() {
    timeout(LIMIT, exercise(true)).await.unwrap();
}

async fn exercise(requires_integrity: bool) {
    let dir = tempfile::tempdir().unwrap();
    let public = dir.path().join("public");
    fs::create_dir(&public).unwrap();
    let db = dir.path().join("space.sqlite");
    let mut plans = member::plans();
    // The parent and both sends allocate at the same site in one ingress.
    let body = &mut plans[0].functions[1].body;
    body.instructions
        .push(body.instructions.last().unwrap().clone());
    if requires_integrity {
        let policy = PolicyId(8);
        plans[1].policies.insert(
            policy,
            PolicyDef {
                confidentiality: Confidentiality {
                    clauses: Default::default(),
                },
                integrity: IntegrityExpr::Atom {
                    atom: PolicyAtom {
                        kind: atom_kind::AUTHORED_BY,
                        parameters: vec![AtomParameter::Context {
                            value: ContextValue::Principal,
                        }],
                        guards: Default::default(),
                        evidence: Default::default(),
                    },
                },
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            },
        );
        plans[1]
            .interface
            .verbs
            .get_mut(&VerbId(0))
            .unwrap()
            .caller_requirements = Some(policy);
    }
    let [parent, child] = plans.each_ref().map(|p| executable_hash(p).unwrap());
    let paths = plans.each_ref().map(|p| {
        commonfabric_core_verify::verify_plan(p).unwrap();
        let path = dir
            .path()
            .join(format!("{}.plan", hex(&executable_hash(p).unwrap().0)));
        fs::write(&path, encode_executable(p).unwrap()).unwrap();
        path
    });
    let assets = Arc::new(PlanAssets::load(&paths).unwrap());
    let auth = Auth::new(
        key(99).verifying_key(),
        [key(1).verifying_key(), key(2).verifying_key()],
        0,
        LIMIT,
        64,
    )
    .unwrap();
    let seed = serde_json::from_value(member::install(&db, child)).unwrap();
    let space = Space::start(
        SpaceConfig {
            id: vec![1; 32],
            database: db.clone(),
            limits: Default::default(),
        },
        ExecSpaceCore::new(assets.clone(), auth.principals(), seed),
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel();
    let task = tokio::spawn(serve(
        listener,
        HttpConfig {
            static_dir: public,
            plans: assets,
            auth,
        },
        space,
        async {
            let _ = done.await;
        },
    ));
    let (mut sender, first) = connect_root(addr, parent, 1).await;
    let mut expected = 1u32.to_le_bytes().to_vec();
    expected.extend(child.0);
    expected.extend([1u32, 7, 1, 0].into_iter().flat_map(u32::to_le_bytes));
    expected.extend(1u32.to_le_bytes());
    expected.extend([42; 32]);
    expected.extend(child.0);
    assert!(first.dictionaries.identifiers.ends_with(&expected));
    sender
        .send(Message::Binary(
            ClientMessage::Window(WindowMessage {
                sub_id: 1,
                request_id: 43,
                window: ViewWindow {
                    cursor: vec![],
                    count: 1,
                },
            })
            .encode()
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    let ServerMessage::Frame(refresh) = receive(&mut sender).await else {
        panic!("Expected window refresh")
    };
    assert!(refresh.dictionaries.identifiers.ends_with(&expected));
    let (mut peer, initial) = connect_root(addr, child, 2).await;
    assert!(matches!(
        call(&mut sender, parent, 10).await,
        Outcome::Refused { .. }
    ));
    let receipt = call(&mut sender, parent, 42).await;
    if requires_integrity {
        assert!(matches!(receipt, Outcome::Refused { .. }), "{receipt:?}");
    } else {
        assert!(matches!(receipt, Outcome::Committed { .. }), "{receipt:?}");
        let ServerMessage::Frame(update) = receive(&mut peer).await else {
            panic!("Expected a provider delta")
        };
        assert_eq!(update.deltas.len(), 1);
        assert!(!update.deltas[0].delta.is_empty());
        let (again, after) = connect_root(addr, child, 2).await;
        assert_ne!(initial.rows, after.rows);
        drop(again);
    }
    drop((sender, peer));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let store = Store::open(&db).unwrap();
    let mut ids = std::collections::BTreeSet::new();
    for (i, plan) in plans.into_iter().enumerate() {
        let rows = store
            .reader()
            .unwrap()
            .read(|s| {
                s.scan_relation(RelationKey {
                    lineage: plan.header.lineage,
                    relation: REL,
                })
            })
            .unwrap();
        assert_eq!(rows.len(), if requires_integrity { 0 } else { i + 1 });
        for row in rows {
            assert!(ids.insert(row.id));
            assert_eq!(row.fields[&0], Stored::Int(if i == 0 { 7 } else { 23 }));
        }
    }
}
