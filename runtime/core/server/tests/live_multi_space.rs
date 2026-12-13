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
    assert_ne!(a.instance, b.instance);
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
    let mut source_id = None;
    for n in [2, 3] {
        let mut store = Store::open(root.join(format!("{n}.sqlite"))).unwrap();
        store.install_plan(&plan).unwrap();
        if n == 2 {
            let id = store.configured_instance(plan.header.lineage).unwrap();
            store.prepare_instances().unwrap();
            store
                .write(|w| {
                    w.install_root_candidate(commonfabric_core_store::instances::Instance {
                        id,
                        plan: hash,
                        lineage: plan.header.lineage,
                        owner: None,
                    })
                })
                .unwrap();
            source_id = Some(id);
        }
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
                instance: source_id.unwrap().as_bytes().to_vec(),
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
        let scheduled = store.configured_instance(plan.header.lineage).unwrap();
        let rows = store
            .reader()
            .unwrap()
            .read(|s| {
                let head = s.image_positions()?;
                assert_eq!(head.batch, 1);
                let batch =
                    commonfabric_core_store::log::read_batch(s, head.generation, head.batch)?
                        .unwrap();
                let [event] = batch.events.as_slice() else {
                    panic!("Expected one scheduled event")
                };
                assert_eq!(event.plan_hash, hash.0);
                assert_eq!(&event.target[..32], scheduled.as_bytes());
                s.scan_relation(relation)
            })
            .unwrap();
        assert_eq!(rows.len(), 2);
        store.park().unwrap();
    }
}

/// Creates a private row from a library's own singleton input.
fn private_library() -> commonfabric_core_ir::plan::ExecutablePlan {
    use commonfabric_core_ir::plan::*;
    use fixture::*;

    let mut child = fixture();
    child.header.lineage = LineageId([17; 32]);
    let policy = PolicyId(7);
    child.policies.insert(
        policy,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: [PolicyClause {
                    alternatives: [PolicyAtom {
                        kind: atom_kind::USER,
                        parameters: vec![AtomParameter::Principal {
                            value: did(&key(1).verifying_key()).as_str().into(),
                        }],
                        guards: Default::default(),
                        evidence: Default::default(),
                    }]
                    .into(),
                }]
                .into(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    let mut singleton = child.relations[&REL].clone();
    singleton.row_type = TypeId(child.types.len() as u32);
    child.types.push(child.types[ROW.0 as usize].clone());
    let column = singleton.fields.get_mut(&KEY).unwrap();
    column.default = Some(ConstantId(1));
    column.floor = Some(policy);
    child.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 42 },
    });
    child.relations.insert(RelationId(1), singleton);
    let collection = &mut child.relations.get_mut(&REL).unwrap().policies;
    collection.existence = Some(policy);
    collection.declared_floor = Some(policy);

    let input = InputId(7);
    child.inputs.insert(
        input,
        InputDef {
            wish: None,
            scope: None,
            ty: INT,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
        },
    );
    child.types[6] = TypeDef::Signature {
        parameters: vec![ROW, INT],
        result: UNIT,
    };
    let function = &mut child.functions[1];
    function.body.parameters.push(INT);
    function.effects.reads.inputs.insert(input);
    function.body.instructions.insert(
        0,
        instruction(
            Some(ROW),
            Operation::RecordNew {
                fields: vec![RecordEntry {
                    field: KEY.0,
                    value: ValueId(1),
                }],
            },
        ),
    );
    let Operation::RowCreate { record, .. } = &mut function.body.instructions[1].operation else {
        unreachable!()
    };
    *record = ValueId(2);
    let handler = child.handlers.get_mut(&HANDLER).unwrap();
    handler.state.insert(ParameterId(1), input);
    handler.effects.reads.inputs.insert(input);
    let verb = child.interface.verbs.get_mut(&VerbId(0)).unwrap();
    verb.effects = handler.effects.clone();

    child.handlers.get_mut(&HANDLER).unwrap().bound = false;
    child.templates.clear();
    child.views.get_mut(&VIEW).unwrap().template = None;
    child
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn commits_registered_library_events_once_and_refuses_other_viewers_across_reopen() {
    timeout(LIMIT, exercise_library(private_library(), true))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn library_refuses_private_writes_to_an_explicit_public_ceiling() {
    use commonfabric_core_ir::plan::*;

    let mut child = private_library();
    let public = PolicyId(8);
    let mut policy = child.policies[&PolicyId(7)].clone();
    policy.confidentiality.clauses.clear();
    child.policies.insert(public, policy);
    child
        .relations
        .get_mut(&fixture::REL)
        .unwrap()
        .policies
        .write_ceiling = Some(public);
    timeout(LIMIT, exercise_library(child, false))
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn library_refuses_a_handler_that_needs_an_unbound_parent_argument() {
    use commonfabric_core_ir::plan::*;

    let mut child = private_library();
    child
        .relations
        .get_mut(&RelationId(1))
        .unwrap()
        .fields
        .get_mut(&fixture::KEY)
        .unwrap()
        .default = None;
    timeout(LIMIT, exercise_library(child, false))
        .await
        .unwrap();
}

async fn exercise_library(child: commonfabric_core_ir::plan::ExecutablePlan, commits: bool) {
    use commonfabric_core_ir::plan::*;
    use commonfabric_core_store::{
        labels::LabelStore,
        schema::{RelationKey, Value},
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let public = root.join("public");
    fs::create_dir(&public).unwrap();
    let child_hash = executable_hash(&child).unwrap();
    let mut parent = fixture::fixture();
    fixture::scan_template(&mut parent, fixture::REL, fixture::ROW);
    parent.sub_plans.insert(
        SubPlanUseId(1),
        SubPlanUse {
            site: SiteId([27; 32]),
            target: SubPlanTarget::Plan { hash: child_hash },
            mode: SubPlanMode::Once,
            bindings: Default::default(),
        },
    );
    let template = parent.templates.get_mut(&TemplateId(0)).unwrap();
    template.root = TemplateNode::Fragment {
        children: vec![
            template.root.clone(),
            TemplateNode::Application {
                sub_plan: SubPlanUseId(1),
                bindings: Default::default(),
            },
        ],
    };
    let parent_hash = executable_hash(&parent).unwrap();
    for (hash, plan) in [(parent_hash, &parent), (child_hash, &child)] {
        fs::write(
            root.join(format!("{}.plan", hex(&hash.0))),
            encode_executable(plan).unwrap(),
        )
        .unwrap();
    }
    let db = root.join("data.sqlite");
    let child_id = {
        let store = Store::open(&db).unwrap();
        let id = store.configured_instance(child.header.lineage).unwrap();
        store.park().unwrap();
        *id.as_bytes()
    };
    let mut receipt = None;
    for _ in 0..2 {
        let config = serde_json::from_value(json!({
            "spaces":[{"space_id":hex(&[1;32]),"sqlite_path":db,"plan_hash":hex(&parent_hash.0),
                "libraries":[hex(&child_hash.0)]}],
            "plans_dir":root, "workers":1,"readers":1,
            "bootstrap":{"inputs":[[7,1,0]]},
        }))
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
        let (mut owner, _) = connect(addr, 1, parent_hash, 1, false).await;
        let (mut other, _) = connect(addr, 1, parent_hash, 2, false).await;
        owner.instance = child_id;
        other.instance = child_id;
        assert!(matches!(
            submit(&mut other, 1, child_hash).await,
            Outcome::Refused { .. }
        ));
        let result = submit(&mut owner, 1, child_hash).await;
        if commits {
            assert!(
                matches!(&result, Outcome::Committed { allocations } if allocations.len() == 76),
                "{result:?}"
            );
        } else {
            assert!(matches!(result, Outcome::Refused { .. }), "{result:?}");
        }
        assert_eq!(receipt.get_or_insert_with(|| result.clone()), &result);
        drop((owner, other));
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();

        let store = Store::open(&db).unwrap();
        let rows = |lineage| {
            store
                .reader()
                .unwrap()
                .read(|s| {
                    s.scan_relation(RelationKey {
                        lineage,
                        relation: fixture::REL,
                    })
                })
                .unwrap()
        };
        assert!(rows(parent.header.lineage).is_empty());
        let committed = rows(child.header.lineage);
        if !commits {
            assert!(committed.is_empty());
            continue;
        }
        assert_eq!(committed.len(), 1);
        let row = &committed[0];
        assert_eq!(row.fields[&0], Value::Int(42));
        let labels = LabelStore::open(&store).unwrap();
        for class in [row.labels.existence, row.field_labels[&0]] {
            assert_eq!(
                labels.class_shape(class).unwrap().confidentiality(),
                &[vec![commonfabric_core_kernel::Atom::User(did(
                    &key(1).verifying_key()
                ))]]
            );
        }
    }
}

#[test]
fn t_data_24_only_the_owner_can_change_the_durable_root() {
    use commonfabric_core_exec::roles::{Role, Subject, designate_root};
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::{events::PrincipalId, instances::Instance};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    store.prepare_instances().unwrap();
    let owner = PrincipalId([1; 32]);
    let other = PrincipalId([2; 32]);
    let instance = Instance {
        id: Id::from_bytes([9; 32]),
        plan: PlanHash([7; 32]),
        owner: None,
        lineage: fixture::fixture().header.lineage,
    };
    store
        .write(|w| {
            w.initialize_root(Some(owner))?;
            w.create_instance(instance, &Default::default())
        })
        .unwrap();
    assert!(!designate_root(&mut store, other, b"other", Some(instance.id)).unwrap());
    assert!(designate_root(&mut store, owner, b"missing", Some(Id::from_bytes([5; 32]))).is_err());
    assert!(designate_root(&mut store, owner, b"first", Some(instance.id)).unwrap());
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(
        store.reader().unwrap().read(|s| s.root_instance()).unwrap(),
        Some(instance)
    );
    assert!(designate_root(&mut store, owner, b"clear", None).unwrap());
    store
        .set_member(Subject::Principal(owner), Some(Role::Owner))
        .unwrap();
    store
        .set_member(Subject::Principal(other), Some(Role::Owner))
        .unwrap();
    assert!(designate_root(&mut store, other, b"clear", Some(instance.id)).unwrap());
    assert_eq!(
        store.reader().unwrap().read(|s| s.root_instance()).unwrap(),
        Some(instance)
    );
    store.set_member(Subject::Principal(owner), None).unwrap();
    assert!(!designate_root(&mut store, owner, b"first", Some(instance.id)).unwrap());
    assert!(!designate_root(&mut store, owner, b"removed", None).unwrap());
    assert!(designate_root(&mut store, other, b"final", None).unwrap());
    assert!(
        store
            .reader()
            .unwrap()
            .read(|s| s.root_instance())
            .unwrap()
            .is_none()
    );
}
