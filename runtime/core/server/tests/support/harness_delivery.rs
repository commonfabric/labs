//! A handler passes its text argument to the local sink. Workers use
//! ordinary sessions and the client library's subscription decoder.

use super::*;
use commonfabric_core_client::{Address, Client, Credentials, Entity, Journal, Read};
use commonfabric_core_exec::space_instance::{Session, SpaceInstance};
use commonfabric_core_kernel::IntegrityAtom;
use commonfabric_core_server::{
    auth::Auth,
    connectors::{Harness, Registry, SinkBinding},
    directory::{
        Directory,
        system::{REQUESTS, REQUESTS_SOURCE},
    },
    http::serve,
};
use commonfabric_core_store::binding::{SourceFiles, SourcePlan};
use serde_json::Value as Json;
use std::sync::Arc;

fn origin() -> ExecutablePlan {
    use fixture::*;
    let mut p = application(false);
    let text = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::String);
    let arg = TypeId(p.types.len() as u32);
    p.types.push(TypeDef::Row {
        fields: [(KEY, field(text))].into(),
    });
    p.types[6] = TypeDef::Signature {
        parameters: vec![arg],
        result: UNIT,
    };
    let send = &mut p.functions[1];
    send.body.parameters = vec![arg];
    send.body.instructions = vec![
        instruction(
            Some(text),
            Operation::RowGet {
                row: ValueId(0),
                field: KEY,
            },
        ),
        instruction(
            None,
            Operation::Enqueue {
                effect: EffectId(1),
                request: ValueId(1),
            },
        ),
    ];
    send.effects.creates.clear();
    let handler = p.handlers.get_mut(&HANDLER).unwrap();
    handler.argument_row_type = arg;
    handler.effects = send.effects.clone();
    handler.bound = false;
    p.templates.clear();
    p.views.get_mut(&VIEW).unwrap().template = None;
    let v = p.interface.verbs.get_mut(&VerbId(0)).unwrap();
    v.argument_row_type = arg;
    v.effects = send.effects.clone();
    let effect = p.effects.get_mut(&EffectId(1)).unwrap();
    effect.repeatable = false;
    effect.sink = "harness".into();
    let request = &mut p.functions[effect.request.0 as usize];
    p.types[request.signature.0 as usize] = TypeDef::Signature {
        parameters: vec![],
        result: text,
    };
    p.constants[1] = Constant::Value {
        ty: text,
        value: Literal::String { value: "".into() },
    };
    request.body.instructions[0].result = Some(text);
    commonfabric_core_verify::verify_plan(&p).unwrap();
    p
}

fn install(dir: &Path, plan: &ExecutablePlan) -> ([u8; 32], [u8; 32]) {
    let root = installed::root(dir, 10, &key(1), plan);
    let mut store = Store::open(installed::path(dir, 10)).unwrap();
    install_grant(&mut store, true);
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), REQUESTS_SOURCE.as_bytes().to_vec())].into(),
        lock: REQUESTS
            .compiled
            .updated_lock
            .to_json()
            .unwrap()
            .into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &REQUESTS.plan,
                entry: "main.tsx",
                export: "HarnessRequests",
                debug: Some(&REQUESTS.compiled.debug_frame),
            }],
            &files.record("test").unwrap(),
            Some(&files),
        )
        .unwrap();
    let mut core = SpaceInstance::open(store, false).unwrap();
    let session = Session {
        principal: principal(),
        session_signing_key: principal().0,
        acts_for: false,
    };
    let target = core
        .instantiate(
            session,
            REQUESTS.plan.header.lineage,
            &Default::default(),
            false,
            9,
        )
        .unwrap();
    core.into_store().unwrap().park().unwrap();
    for n in [2, 3] {
        installed::writer(dir, 10, n);
    }
    (root, *target.instance_id.as_bytes())
}

fn address(addr: SocketAddr, instance: [u8; 32], name: &str) -> Address {
    Address::new(
        commonfabric_core_address::parse_strict(&format!("cf://{addr}"))
            .unwrap()
            .authority()
            .clone(),
        Some(key(10).did().to_string()),
        Some(Entity::Row(instance)),
        vec![name.into()],
    )
    .unwrap()
}

async fn connect(dir: &Path, addr: SocketAddr, n: u8) -> Client {
    Client::connect(
        &format!("ws://{addr}"),
        Arc::new(Credentials {
            signer: key(n),
            chain: vec![],
            scope: None,
            deployment: Some(key(99).did().clone()),
        }),
        Journal(dir.join(format!("journal-{n}"))),
        None,
    )
    .await
    .unwrap()
}

async fn call(client: &mut Client, addr: Address, args: Json, n: u8) -> Json {
    client
        .call(&addr, args, [n; 32], &mut |_| Ok(false))
        .await
        .unwrap()
}

fn fields(j: &Json) -> &serde_json::Map<String, Json> {
    j["edits"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|v| v["fields"].as_object())
        .unwrap()
        .values()
        .next()
        .unwrap()
        .as_object()
        .unwrap()
}

#[tokio::test]
async fn t_effect_19() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    fs::create_dir(dir.join("public")).unwrap();
    let plan = origin();
    let (root, instance) = install(dir, &plan);
    let stamp = IntegrityAtom::PolicyCertified {
        policy_id: "harness".into(),
        enforcer: None,
    };
    let spec = SinkSpec {
        repeatable: false,
        integrity: vec![stamp.clone()],
        ..spec()
    };
    let mut registry = Registry::default();
    registry
        .register_harness(
            spec.clone(),
            Harness {
                instance,
                workers: [installed::id(2), installed::id(3)].into(),
            },
            vec![SinkBinding {
                plan: executable_hash(&plan).unwrap(),
                effect: EffectId(1),
                name: "harness".into(),
                site: SITE,
                grant: GRANT,
                lifetime: std::time::Duration::from_secs(120),
                demand_installer: None,
            }],
        )
        .unwrap();
    let directory =
        Directory::with_effects(&dir.join("spaces"), Default::default(), Arc::new(registry))
            .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel::<()>();
    let task = tokio::spawn(serve(
        listener,
        dir.join("public"),
        Auth::new(key(99), Default::default()).unwrap(),
        directory,
        Default::default(),
        async {
            let _ = done.await;
        },
    ));
    let reader = connect(dir, addr, 2).await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let watcher = tokio::spawn(async move {
        reader
            .follow(&address(addr, instance, "requests"), Read::default(), |j| {
                tx.send(j)?;
                Ok(())
            })
            .await
            .unwrap()
    });
    let baseline: Json = timeout(LIMIT, rx.recv()).await.unwrap().unwrap();
    assert_eq!(baseline["rows"], json!([]));
    let mut owner = connect(dir, addr, 1).await;
    // Even a prompt containing a listening endpoint is only data.
    let sentinel = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    sentinel.set_nonblocking(true).unwrap();
    let prompt = format!("http://{}/", sentinel.local_addr().unwrap());
    let accepted = call(
        &mut owner,
        address(addr, root, "add"),
        json!({"0":prompt}),
        20,
    )
    .await;
    assert_eq!(accepted["status"], "committed", "{accepted}");
    let pending: Json = timeout(LIMIT, rx.recv()).await.unwrap().unwrap();
    assert!(fields(&pending).values().any(|v| v == "pending"));
    assert!(fields(&pending).values().any(|v| v == &prompt));
    let id = fields(&pending)
        .values()
        .filter_map(Json::as_str)
        .find(|v| v.len() == 64)
        .unwrap();
    let mut a = connect(dir, addr, 2).await;
    let mut b = connect(dir, addr, 3).await;
    let claim = || json!({"requestId":id});
    let impostor = call(&mut owner, address(addr, instance, "claim"), claim(), 25).await;
    assert_ne!(impostor["status"], "committed");
    let (left, right) = tokio::join!(
        call(&mut a, address(addr, instance, "claim"), claim(), 21),
        call(&mut b, address(addr, instance, "claim"), claim(), 22)
    );
    assert_ne!(
        left["status"] == "committed",
        right["status"] == "committed",
        "{left} {right}"
    );
    let claimed: Json = timeout(LIMIT, rx.recv()).await.unwrap().unwrap();
    assert!(fields(&claimed).values().any(|v| v == "claimed"));
    assert!(
        fields(&claimed)
            .values()
            .any(|v| v.as_f64().is_some_and(|n| n > 0.0))
    );
    let (winner, other, successor) = if left["status"] == "committed" {
        (&mut a, &mut b, 3)
    } else {
        (&mut b, &mut a, 2)
    };
    let renew = address(addr, instance, "renew");
    let record = address(addr, instance, "recordResult");
    let args = json!({"requestId":id,"result":"done"});
    assert_ne!(
        call(other, renew.clone(), claim(), 26).await["status"],
        "committed"
    );
    assert_ne!(
        call(other, record.clone(), args.clone(), 23).await["status"],
        "committed"
    );
    let renewal = call(
        winner,
        renew.clone(),
        json!({"requestId":id,"leaseMs":1000}),
        27,
    )
    .await;
    assert_eq!(renewal["status"], "committed", "{renewal}");
    let renewed = timeout(LIMIT, rx.recv()).await.unwrap().unwrap();
    let until = fields(&renewed)
        .values()
        .filter_map(Json::as_f64)
        .reduce(f64::max)
        .unwrap();
    // Synchronize with the exact lease deadline on the server's coarse clock.
    let expiry = std::time::UNIX_EPOCH + std::time::Duration::from_secs_f64(until);
    if let Ok(remaining) = expiry.duration_since(std::time::SystemTime::now()) {
        tokio::time::sleep(remaining).await;
    }
    assert_ne!(
        call(winner, renew.clone(), claim(), 28).await["status"],
        "committed"
    );
    let reclaimed = call(other, address(addr, instance, "claim"), claim(), 29).await;
    assert_eq!(reclaimed["status"], "committed", "{reclaimed}");
    let _ = timeout(LIMIT, rx.recv()).await.unwrap().unwrap();
    assert_ne!(
        call(winner, renew.clone(), claim(), 30).await["status"],
        "committed"
    );
    assert_ne!(
        call(winner, record.clone(), args.clone(), 31).await["status"],
        "committed"
    );
    let renewal = call(other, renew, json!({"requestId":id,"leaseMs":45000}), 32).await;
    assert_eq!(renewal["status"], "committed", "{renewal}");
    let _ = timeout(LIMIT, rx.recv()).await.unwrap().unwrap();
    let recorded = call(other, record, args, 24).await;
    assert_eq!(recorded["status"], "committed", "{recorded}");
    let completed: Json = timeout(LIMIT, rx.recv()).await.unwrap().unwrap();
    assert!(fields(&completed).values().any(|v| v == "completed"));
    assert!(fields(&completed).values().any(|v| v == "done"));
    owner
        .read(&address(addr, instance, "requests"), Read::default())
        .await
        .unwrap();
    watcher.abort();
    drop((a, b, owner));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(
        sentinel.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let store = Store::open(installed::path(dir, 10)).unwrap();
    let id = commonfabric_core_client::fixed(id).unwrap();
    let successor = Text::from(key(successor).did().as_str());
    let key = RelationKey {
        lineage: REQUESTS.plan.header.lineage,
        relation: RelationId(
            REQUESTS.compiled.updated_lock.relations.active["entry#HarnessRequests.requests"],
        ),
    };
    let row = store
        .reader()
        .unwrap()
        .read(|s| s.get(key, &id))
        .unwrap()
        .unwrap();
    let labels = LabelStore::open(&store).unwrap();
    let columns = &REQUESTS.compiled.updated_lock.fields[&key.relation.0].active;
    assert_eq!(
        row.fields[&columns["claimant"]],
        Stored::Opaque(successor.index_key().to_vec())
    );
    let prompt = columns["prompt"];
    assert_eq!(
        labels
            .class_shape(row.labels.integrity)
            .unwrap()
            .integrity(),
        &[stamp]
    );
    assert_eq!(
        labels
            .class_shape(row.field_labels[&prompt])
            .unwrap()
            .integrity(),
        &[IntegrityAtom::AuthoredBy {
            sender: commonfabric_core_server::auth::did(&principal().0),
            message_id: None
        }]
    );
    let received = store
        .reader()
        .unwrap()
        .read(|s| {
            s.scan_relation(RelationKey {
                lineage: plan.header.lineage,
                relation: fixture::REL,
            })
        })
        .unwrap();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].fields[&0], Stored::Int(0));
    let dispatcher = OutboxDispatcher::open(store, [(SINK, spec)].into()).unwrap();
    let outbox = dispatcher.outbox();
    let request = outbox.request(id).unwrap().unwrap();
    assert_eq!((request.state, request.attempt), (State::Completed, 1));
    assert_eq!(
        outbox.response(id).unwrap().unwrap().response,
        OutboxResponse::Ok(b"done".to_vec())
    );
    assert!(outbox.ready().unwrap().is_empty());
    assert!(
        outbox
            .store()
            .reader()
            .unwrap()
            .read(pending_internal)
            .unwrap()
            .is_empty()
    );
}
