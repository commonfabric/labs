//! Exercises the live browser binding, pools, and file lifecycle over TCP.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;

#[path = "support/socket.rs"]
mod socket;

use std::{fs, path::Path, time::Duration};

use commonfabric_core_ir::plan::{PlanHash, executable_hash};
use commonfabric_core_server::protocol::*;
use commonfabric_core_store::binding::Store;
use futures_util::SinkExt;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

use socket::*;

async fn submit(socket: &mut Socket, space: u8, hash: PlanHash) -> Outcome {
    send_event(socket, space, hash, &[9]).await;
    outcome(socket, &[9]).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wakes_only_requested_spaces_and_parks_after_the_last_disconnect() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    // The limit is for the service. Creating the spaces syncs many files to
    // disk and takes as long as the disk needs.
    let hash = create_spaces(&root);
    timeout(LIMIT, exercise(&root, hash))
        .await
        .expect("Multi-space service stalled");
}

fn create_spaces(root: &Path) -> PlanHash {
    fs::create_dir(root.join("public")).unwrap();
    let mut plan = fixture::fixture();
    // A confirmed-only gesture keeps the base relation on the server.
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
        commonfabric_core_ir::plan::Prediction::ConfirmedOnly;
    for n in 1..=10 {
        installed::root(root, n, &key(1), &plan);
        installed::writer(root, n, 2);
    }
    executable_hash(&plan).unwrap()
}

async fn exercise(root: &Path, hash: PlanHash) {
    let (addr, stop, task) = installed::serve(root).await;
    assert_eq!(
        get(addr, &format!("{}/health", installed::prefix(1)))
            .await
            .0,
        404
    );
    assert_eq!(
        get(addr, &format!("/plans/{}.plan", hex(&hash.0))).await.0,
        404
    );
    let ((mut a, first), (mut b, other)) = tokio::join!(
        connect(addr, 1, hash, 1, true),
        connect(addr, 2, hash, 2, true)
    );
    assert_eq!(first.positions.space, other.positions.space);
    assert_ne!(a.instance, b.instance);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    assert_eq!(open_files(root).len(), 2);
    assert_eq!(
        get(addr, &format!("{}/api/bootstrap", installed::prefix(1)))
            .await
            .0,
        401
    );
    assert!(matches!(
        submit(&mut a, 2, hash).await,
        Outcome::Refused { .. }
    ));
    let receipt = submit(&mut a, 1, hash).await;
    assert!(matches!(receipt, Outcome::Committed { .. }), "{receipt:?}");
    fs::write(installed::path(root, 3), b"damaged").unwrap();
    assert_eq!(get(addr, "/health").await.0, 200);
    assert!(matches!(
        submit(&mut b, 2, hash).await,
        Outcome::Committed { .. }
    ));
    drop(a);
    drop(b);
    // The store releases its writer lock after closing every SQLite connection.
    for n in [1, 2] {
        let path = installed::path(root, n);
        tokio::task::spawn_blocking(move || installed::wait_for_park(path))
            .await
            .unwrap();
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    assert!(open_files(root).is_empty());
    let (status, body) = get(addr, "/health").await;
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
        let store = Store::open(installed::path(root, n)).unwrap();
        assert_eq!(
            store
                .reader()
                .unwrap()
                .read(|s| Ok(s.image_positions()?.batch))
                .unwrap(),
            2
        );
        store.park().unwrap();
    }
}

/// Subscribes to `instance` of space `n` and returns the server's answer.
async fn subscribe(socket: &mut Socket, n: u8, instance: [u8; 32], id: u32) -> ServerMessage {
    let request = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: id,
        request_id: id,
        space: key(n).did().digest().to_vec(),
        instance: instance.to_vec(),
        view: fixture::VIEW.0,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    });
    let bytes = request.encode().unwrap();
    socket.send(Message::Binary(bytes.into())).await.unwrap();
    receive(socket).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_space_that_cannot_open_asks_for_its_requests_again() {
    timeout(LIMIT, async {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir(root.join("public")).unwrap();
        let plan = fixture::fixture();
        let hash = executable_hash(&plan).unwrap();
        let instances = [1, 2, 3].map(|n| installed::root(&root, n, &key(1), &plan));
        let (addr, stop, task) = installed::serve(&root).await;
        let (mut socket, _) = connect(addr, 1, hash, 1, false).await;

        // SQLite reports damage for one file and cannot open the other.
        fs::write(installed::path(&root, 2), b"damaged").unwrap();
        let file = installed::path(&root, 3);
        let aside = file.with_extension("aside");
        fs::rename(&file, &aside).unwrap();
        fs::create_dir(&file).unwrap();

        for n in [2, 3] {
            let instance = instances[usize::from(n) - 1];
            let reply = subscribe(&mut socket, n, instance, n.into()).await;
            let ServerMessage::Refusal(refusal) = &reply else {
                panic!("Expected a refusal for space {n}, got {reply:?}")
            };
            assert!(matches!(refusal.reason, Refusal::Busy { .. }), "{reply:?}");
        }
        let receipt = submit(&mut socket, 1, hash).await;
        assert!(matches!(receipt, Outcome::Committed { .. }), "{receipt:?}");

        fs::remove_dir(&file).unwrap();
        fs::rename(&aside, &file).unwrap();
        loop {
            match subscribe(&mut socket, 3, instances[2], 4).await {
                ServerMessage::First(first) => break assert_eq!(first.request_id, 4),
                ServerMessage::Refusal(RefusalMessage {
                    reason: Refusal::Busy { retry_after_ms },
                    ..
                }) => tokio::time::sleep(Duration::from_millis(retry_after_ms.into())).await,
                reply => panic!("Expected rows or `busy`, got {reply:?}"),
            }
        }
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
    })
    .await
    .expect("A space that cannot open stalled the session");
}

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
                            value: key(1).did().as_str().into(),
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
    let db = installed::path(&root, 1);
    let assets = commonfabric_core_server::http::PlanAssets::with_libraries(
        &[root.join(format!("{}.plan", hex(&parent_hash.0)))],
        &[root.join(format!("{}.plan", hex(&child_hash.0)))],
    )
    .unwrap();
    installed::seed(
        &root,
        1,
        &parent,
        assets,
        &[1, 2],
        commonfabric_core_server::exec_core::Bootstrap {
            inputs: vec![[7, 1, 0]],
            ..Default::default()
        },
    );
    let child_id = {
        let store = Store::open(&db).unwrap();
        let id = store.configured_instance(child.header.lineage).unwrap();
        store.park().unwrap();
        *id.as_bytes()
    };
    let mut receipt = None;
    for _ in 0..2 {
        let (addr, stop, task) = installed::serve(&root).await;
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
                &[vec![commonfabric_core_kernel::Atom::User(
                    key(1).did().to_string()
                )]]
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
    store
        .set_member(Subject::Principal(owner), Some(Role::Owner))
        .unwrap();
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
