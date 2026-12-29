//! A handler passes its text argument to the local sink. Workers use
//! ordinary sessions and the client library's subscription decoder.

use super::*;
use commonfabric_core_client::{Address, Client, Credentials, Entity, Journal, Read};
use commonfabric_core_exec::{
    outbox::SinkSpec,
    space_instance::{Session, SpaceInstance},
};
use commonfabric_core_identity::{Delegation, Kind, Scope};
use commonfabric_core_kernel::{Atom, IntegrityAtom};
use commonfabric_core_server::{
    auth::Auth,
    connectors::{Harness, Registry},
    directory::{
        Directory,
        system::{REQUESTS, REQUESTS_SOURCE},
    },
    http::serve,
    lifecycle::SessionConfig,
};
use commonfabric_core_store::binding::{SourceFiles, SourcePlan};
use serde_json::Value as Json;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

const SINK: [u8; 32] = [8; 32];

fn origin(readers: &[u8]) -> ExecutablePlan {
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
    if !readers.is_empty() {
        // A generated prompt has a requester even without an authorship witness.
        // The handler reads the private list first, so the prompt is private too.
        let rows = TypeId(p.types.len() as u32);
        p.types.push(TypeDef::Array { element: REF });
        send.effects.reads.relations.insert(REL);
        send.body.instructions = vec![
            instruction(Some(rows), Operation::RowScan { relation: REL }),
            instruction(
                Some(text),
                Operation::Constant {
                    constant: ConstantId(1),
                },
            ),
            instruction(
                None,
                Operation::Enqueue {
                    effect: EffectId(1),
                    request: ValueId(2),
                },
            ),
        ];
        // The receiver's status row must also accept the private response.
        let policy = PolicyId(7);
        p.policies.insert(
            policy,
            PolicyDef {
                confidentiality: Confidentiality {
                    clauses: readers
                        .iter()
                        .map(|&n| PolicyClause {
                            alternatives: [PolicyAtom {
                                kind: atom_kind::USER,
                                parameters: vec![AtomParameter::Principal {
                                    value: key(n).did().as_str().into(),
                                }],
                                guards: Default::default(),
                                evidence: Default::default(),
                            }]
                            .into(),
                        })
                        .collect(),
                },
                integrity: IntegrityExpr::None,
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            },
        );
        let collection = &mut p.relations.get_mut(&REL).unwrap().policies;
        collection.existence = Some(policy);
        collection.declared_floor = Some(policy);
    }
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
        value: Literal::String {
            value: "generated".into(),
        },
    };
    request.body.instructions[0].result = Some(text);
    commonfabric_core_verify::verify_plan(&p).unwrap();
    p
}

fn install(dir: &Path, plan: &ExecutablePlan) -> ([u8; 32], [u8; 32]) {
    let root = installed::root(dir, 10, &key(1), plan);
    let mut store = Store::open(installed::path(dir, 10)).unwrap();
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
    // Both issuers can write. The workers have access only by delegation.
    installed::writer(dir, 10, 4);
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

/// Connects a client whose writes carry the floor `readers`. Not everyone can
/// read the queue's space, so a delegate with a public floor reads it as the
/// issuer, on a session of its own.
async fn connect(dir: &Path, addr: SocketAddr, signer: u8, issuer: u8, readers: &[u8]) -> Client {
    if signer == issuer || !readers.is_empty() {
        return session(dir, addr, signer, issuer, readers).await;
    }
    let mut client = session(dir, addr, signer, issuer, &[issuer]).await;
    let writer = session(dir, addr, signer, issuer, readers).await;
    client.submit_through(Some(writer)).unwrap();
    client
}

async fn session(dir: &Path, addr: SocketAddr, signer: u8, issuer: u8, readers: &[u8]) -> Client {
    let start = commonfabric_core_client::now() - 1000;
    let (chain, scope) = if issuer == signer {
        (vec![], None)
    } else {
        let link = Delegation::issue(
            &key(issuer),
            key(signer).did().clone(),
            Some(key(99).did().clone()),
            Kind::ActsFor,
            Scope::ALL,
            start,
            Some(start + 120_000),
        )
        .unwrap();
        let mut reads = readers
            .iter()
            .map(|&n| key(n).did().clone())
            .collect::<Vec<_>>();
        reads.sort();
        let scope = Scope {
            reads: Some(reads),
            ..Scope::ALL
        };
        (vec![link], Some(scope))
    };
    Client::connect(
        &format!("ws://{addr}"),
        Arc::new(Credentials {
            signer: key(signer),
            chain,
            scope,
            deployment: Some(key(99).did().clone()),
        }),
        Journal(dir.join(format!("journal-{issuer}-{signer}-{readers:?}"))),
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

fn assert_class(reply: Json, class: &str) {
    assert!(
        matches!(reply["status"].as_str(), Some("refused" | "rejected")),
        "{reply}"
    );
    assert_eq!(reply["class"], class, "{reply}");
}

fn principal_value(n: u8) -> Stored {
    Stored::Opaque(Text::from(key(n).did().as_str()).index_key().to_vec())
}

fn claim_time(delta: &Json) -> f64 {
    let mut times = fields(delta)
        .values()
        .filter_map(Json::as_f64)
        .collect::<Vec<_>>();
    times.sort_by(f64::total_cmp);
    assert_eq!(times.len(), 2, "{delta}");
    assert!(times[0] > 0.0 && times[1] > times[0]);
    times[0]
}

#[tokio::test]
async fn t_effect_19() {
    delivery(&[], &[1]).await;
}

#[tokio::test]
async fn t_effect_19_private_response_accepts_the_matching_write_floor() {
    delivery(&[1], &[1, 4]).await;
}

/// Forwards the connections `listener` accepts to `addr`. Each has a flag, in
/// the order in which they were accepted. Once it is set, the connection ends
/// at the next answer, which is lost.
fn forward(listener: TcpListener, addr: SocketAddr) -> Arc<Mutex<Vec<Arc<AtomicBool>>>> {
    let flags = Arc::new(Mutex::new(Vec::new()));
    let links = flags.clone();
    tokio::spawn(async move {
        loop {
            let (mut near, _) = listener.accept().await.unwrap();
            let lose = Arc::new(AtomicBool::new(false));
            links.lock().unwrap().push(lose.clone());
            tokio::spawn(async move {
                let mut far = TcpStream::connect(addr).await.unwrap();
                let (mut asks, mut hears) = near.split();
                let (mut answers, mut asked) = far.split();
                let back = async {
                    let mut bytes = [0; 8192];
                    while let Ok(n @ 1..) = answers.read(&mut bytes).await {
                        if lose.load(Ordering::SeqCst)
                            || hears.write_all(&bytes[..n]).await.is_err()
                        {
                            break;
                        }
                    }
                };
                tokio::select! {
                    _ = tokio::io::copy(&mut asks, &mut asked) => {}
                    () = back => {}
                }
            });
        }
    });
    flags
}

/// A client whose writing session ends opens both sessions again and finds the
/// receipt of the event that was not answered.
#[tokio::test]
async fn a_call_through_a_writing_session_survives_a_lost_connection() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let front = listener.local_addr().unwrap();
    let Listening {
        root,
        instance,
        addr,
        stop,
        task,
        ..
    } = listen_as(dir, &[], Some(front.to_string())).await;
    let links = forward(listener, addr);
    let mut owner = connect(dir, front, 1, 1, &[]).await;
    let added = call(
        &mut owner,
        address(front, root, "add"),
        json!({"0":"rye"}),
        50,
    )
    .await;
    assert_eq!(added["status"], "committed", "{added}");
    let requests = address(front, instance, "requests");
    let pending = owner.read(&requests, Read::default()).await.unwrap();
    let id = fields(&pending)
        .values()
        .filter_map(Json::as_str)
        .find(|v| v.len() == 64)
        .unwrap();

    let mut worker = connect(dir, front, 2, 1, &[]).await;
    let claim = address(front, instance, "claim");
    let claimed = call(&mut worker, claim, json!({"requestId":id}), 51).await;
    assert_eq!(claimed["status"], "committed", "{claimed}");
    // The writing session was opened last.
    links
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .store(true, Ordering::SeqCst);
    let record = address(front, instance, "recordResult");
    let args = json!({"requestId":id,"result":"done"});
    let recorded = call(&mut worker, record, args, 52).await;
    assert_eq!(recorded["status"], "committed", "{recorded}");

    drop((owner, worker));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

/// A deployment that serves the origin pattern and its request queue.
struct Listening {
    plan: ExecutablePlan,
    stamp: IntegrityAtom,
    spec: SinkSpec,
    root: [u8; 32],
    instance: [u8; 32],
    addr: SocketAddr,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
}

async fn listen(dir: &Path, readers: &[u8]) -> Listening {
    listen_as(dir, readers, None).await
}

/// Starts the deployment under `authority`, or under its own address.
async fn listen_as(dir: &Path, readers: &[u8], authority: Option<String>) -> Listening {
    fs::create_dir(dir.join("public")).unwrap();
    let plan = origin(readers);
    // Both issuers need a local home so the directory can check revocations.
    // Issuer 4 has no grant on the harness space and must still be refused there.
    for issuer in [1, 4] {
        installed::create(dir, issuer, &key(issuer), &plan);
    }
    let (root, instance) = install(dir, &plan);
    let stamp = IntegrityAtom::PolicyCertified {
        policy_id: "harness".into(),
        enforcer: None,
    };
    let spec = SinkSpec {
        sink_id: SINK,
        integrity: vec![stamp.clone()],
        repeatable: false,
        idempotent: true,
        max_retries: 0,
        max_requests: 64,
        max_response_bytes: 4096,
        recipient: commonfabric_core_kernel::Recipient::Service,
    };
    let mut registry = Registry::default();
    let queue = Harness {
        instance,
        workers: [installed::id(2), installed::id(3)].into(),
        max_lease_ms: 45_000,
    };
    let lifetime = std::time::Duration::from_secs(120);
    registry
        .register_harness("harness", lifetime, spec.clone(), queue)
        .unwrap();
    let directory =
        Directory::with_effects(&dir.join("spaces"), Default::default(), Arc::new(registry))
            .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let config = SessionConfig {
        authority,
        ..Default::default()
    };
    let (stop, done) = oneshot::channel::<()>();
    let task = tokio::spawn(serve(
        listener,
        dir.join("public"),
        Auth::new(key(99), config).unwrap(),
        directory,
        Default::default(),
        async {
            let _ = done.await;
        },
    ));
    Listening {
        plan,
        stamp,
        spec,
        root,
        instance,
        addr,
        stop,
        task,
    }
}

async fn delivery(readers: &[u8], stricter: &[u8]) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let Listening {
        plan,
        stamp,
        spec,
        root,
        instance,
        addr,
        stop,
        task,
    } = listen(dir, readers).await;
    let reader = connect(dir, addr, 2, 1, readers).await;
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
    let mut owner = connect(dir, addr, 1, 1, readers).await;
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
    let expected = if readers.is_empty() {
        prompt.as_str()
    } else {
        "generated"
    };
    assert!(fields(&pending).values().any(|v| v == expected));
    let requester = hex(Text::from(key(1).did().as_str()).index_key());
    assert!(
        fields(&pending).values().any(|v| v == &requester),
        "{pending}"
    );
    let id = fields(&pending)
        .values()
        .filter_map(Json::as_str)
        .find(|v| v.len() == 64)
        .unwrap();
    let mut a = connect(dir, addr, 2, 1, readers).await;
    let mut b = connect(dir, addr, 3, 1, readers).await;
    let claim = || json!({"requestId":id});
    let impostor = call(&mut owner, address(addr, instance, "claim"), claim(), 25).await;
    // Only a worker of the queue claims, and only for its requester.
    assert_class(impostor, "unsupported");
    let mut wrong = connect(dir, addr, 2, 4, readers).await;
    let claimed = call(&mut wrong, address(addr, instance, "claim"), claim(), 33).await;
    assert_class(claimed, "not-found");
    for (n, lease) in [(34, 45_001_u64), (35, 9_007_199_254_740_991)] {
        let args = json!({"requestId":id,"leaseMs":lease});
        let claimed = call(&mut a, address(addr, instance, "claim"), args, n).await;
        assert_class(claimed, "invalid");
    }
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
    let first_at = claim_time(&claimed);
    let (winner, other, first, successor) = if left["status"] == "committed" {
        (&mut a, &mut b, 2, 3)
    } else {
        (&mut b, &mut a, 3, 2)
    };
    let renew = address(addr, instance, "renew");
    let record = address(addr, instance, "recordResult");
    let args = json!({"requestId":id,"result":"done"});
    // Keep the signing key fixed so only the issuer can disqualify the claimant.
    if first != 2 {
        wrong = connect(dir, addr, first, 4, readers).await;
    }
    let renewed = call(&mut wrong, renew.clone(), claim(), 36).await;
    assert_class(renewed, "not-found");
    let recorded = call(&mut wrong, record.clone(), args.clone(), 37).await;
    assert_class(recorded, "not-found");
    let long = json!({"requestId":id,"leaseMs":1_000_000_000_000_u64});
    assert_class(call(winner, renew.clone(), long, 38).await, "invalid");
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
    let second = timeout(LIMIT, rx.recv()).await.unwrap().unwrap();
    let second_at = claim_time(&second);
    assert!(second_at >= until);
    assert!(
        fields(&second)
            .values()
            .any(|v| v.as_array().is_some_and(|a| a.len() == 2)),
        "{second}"
    );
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
    // A stricter bound changes only the current claimant's write floor.
    let mut elevated = connect(dir, addr, successor, 1, stricter).await;
    let private = json!({"requestId":id,"result":"private"});
    let recorded = call(&mut elevated, record.clone(), private, 39).await;
    assert_class(recorded, "policy");
    let unfinished = owner
        .read(&address(addr, instance, "requests"), Read::default())
        .await
        .unwrap();
    assert!(
        fields(&unfinished).values().any(|v| v == "claimed"),
        "{unfinished}"
    );
    assert!(!fields(&unfinished).values().any(|v| v == "private"));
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
    drop((a, b, owner, wrong, elevated));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(
        sentinel.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    let store = Store::open(installed::path(dir, 10)).unwrap();
    let id = commonfabric_core_client::fixed(id).unwrap();
    let relation_key = RelationKey {
        lineage: REQUESTS.plan.header.lineage,
        relation: RelationId(
            REQUESTS.compiled.updated_lock.relations.active["entry#HarnessRequests.requests"],
        ),
    };
    let row = store
        .reader()
        .unwrap()
        .read(|s| s.get(relation_key, &id))
        .unwrap()
        .unwrap();
    let labels = commonfabric_core_store::labels::LabelStore::open(&store).unwrap();
    let columns = &REQUESTS.compiled.updated_lock.fields[&relation_key.relation.0].active;
    assert_eq!(row.fields[&columns["requester"]], principal_value(1));
    assert_eq!(row.fields[&columns["claimant"]], principal_value(successor));
    let Stored::Array(history) = &row.fields[&columns["claimants"]] else {
        panic!()
    };
    assert_eq!(history.len(), 2);
    for (entry, (worker, at)) in history
        .iter()
        .zip([(first, first_at), (successor, second_at)])
    {
        let Some(Stored::Record(claim)) = entry else {
            panic!("{entry:?}")
        };
        assert!(
            claim.values().any(|v| *v == principal_value(worker)),
            "{claim:?}"
        );
        assert!(
            claim.values().any(|v| *v == Stored::Number(at.to_bits())),
            "{claim:?}"
        );
    }
    for name in ["status", "result"] {
        assert_eq!(
            labels
                .class_shape(row.field_labels[&columns[name]])
                .unwrap()
                .confidentiality(),
            readers
                .iter()
                .map(|&n| vec![Atom::User(key(n).did().to_string())])
                .collect::<Vec<_>>(),
            "{name}"
        );
    }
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
        readers
            .is_empty()
            .then(|| IntegrityAtom::AuthoredBy {
                sender: commonfabric_core_server::auth::did(&principal().0),
                message_id: None
            })
            .as_slice()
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

#[tokio::test]
async fn t_effect_22_the_requester_cancels_and_removes_requests() {
    cancellation(&[]).await;
}

#[tokio::test]
async fn t_effect_22_a_private_request_can_be_canceled_and_removed() {
    cancellation(&[1]).await;
}

/// Follows the queue as one client and sends its verbs as others.
struct Queue {
    addr: SocketAddr,
    instance: [u8; 32],
    changes: tokio::sync::mpsc::UnboundedReceiver<Json>,
    next: u8,
}

impl Queue {
    /// Waits for a row that is not in `seen` and returns its request's ID.
    async fn inserted(&mut self, seen: &[String]) -> String {
        timeout(LIMIT, async {
            loop {
                let change = self.changes.recv().await.unwrap();
                for edit in change["edits"].as_array().into_iter().flatten() {
                    let Some(row) = edit["fields"].as_object() else {
                        continue;
                    };
                    let id = row.values().next().unwrap()["11"].as_str().unwrap();
                    if !seen.iter().any(|s| s == id) {
                        return id.to_owned();
                    }
                }
            }
        })
        .await
        .unwrap()
    }

    fn event(&mut self) -> u8 {
        self.next += 1;
        self.next
    }

    async fn send(&mut self, client: &mut Client, verb: &str, args: Json) -> Json {
        let event = self.event();
        call(client, address(self.addr, self.instance, verb), args, event).await
    }

    async fn commits(&mut self, client: &mut Client, verb: &str, args: Json) {
        let reply = self.send(client, verb, args).await;
        assert_eq!(reply["status"], "committed", "{verb} {reply}");
    }

    async fn refuses(&mut self, client: &mut Client, verb: &str, args: Json) {
        let reply = self.send(client, verb, args).await;
        assert!(
            matches!(reply["status"].as_str(), Some("refused" | "rejected")),
            "{verb} {reply}"
        );
    }
}

async fn cancellation(readers: &[u8]) {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let Listening {
        spec,
        root,
        instance,
        addr,
        stop,
        task,
        ..
    } = listen(dir, readers).await;
    let reader = connect(dir, addr, 2, 1, readers).await;
    let (tx, changes) = tokio::sync::mpsc::unbounded_channel();
    let watcher = tokio::spawn(async move {
        reader
            .follow(&address(addr, instance, "requests"), Read::default(), |j| {
                tx.send(j)?;
                Ok(())
            })
            .await
    });
    let mut queue = Queue {
        addr,
        instance,
        changes,
        next: 40,
    };
    let mut owner = connect(dir, addr, 1, 1, readers).await;
    let mut worker = connect(dir, addr, 2, 1, readers).await;
    let mut second = connect(dir, addr, 3, 1, readers).await;
    // Another writer of the queue's space, and that writer's worker.
    let mut other = connect(dir, addr, 4, 4, &[]).await;
    let mut others = connect(dir, addr, 2, 4, readers).await;
    let mut ids = Vec::new();
    for n in 0..5 {
        let sent = call(
            &mut owner,
            address(addr, root, "add"),
            json!({"0":format!("prompt {n}")}),
            20 + n,
        )
        .await;
        assert_eq!(sent["status"], "committed", "{sent}");
        let id = queue.inserted(&ids).await;
        ids.push(id);
    }
    let of = |n: usize| json!({"requestId":ids[n]});
    let result = |n: usize| json!({"requestId":ids[n],"result":"done"});

    // Neither another writer nor any agent can end the request.
    for verb in ["cancel", "remove"] {
        for (client, class) in [
            (&mut other, "not-found"),
            (&mut others, "unsupported"),
            (&mut worker, "unsupported"),
        ] {
            let reply = queue.send(client, verb, of(0)).await;
            assert_class(reply, class);
        }
    }

    // A queued request is never claimed once it is canceled.
    queue.refuses(&mut owner, "remove", of(0)).await;
    queue.commits(&mut owner, "cancel", of(0)).await;
    queue.refuses(&mut worker, "claim", of(0)).await;
    queue.refuses(&mut owner, "cancel", of(0)).await;
    queue.commits(&mut owner, "remove", of(0)).await;
    queue.refuses(&mut owner, "remove", of(0)).await;

    // The claimant of a canceled request loses every later verb.
    queue.commits(&mut worker, "claim", of(1)).await;
    queue.commits(&mut owner, "cancel", of(1)).await;
    queue.refuses(&mut worker, "renew", of(1)).await;
    queue.refuses(&mut worker, "recordResult", result(1)).await;
    queue.commits(&mut owner, "remove", of(1)).await;

    // Canceling after a lease expires prevents its takeover.
    let short = json!({"requestId":ids[2],"leaseMs":1000});
    queue.commits(&mut worker, "claim", short).await;
    tokio::time::sleep(std::time::Duration::from_millis(2100)).await;
    queue.commits(&mut owner, "cancel", of(2)).await;
    queue.refuses(&mut second, "claim", of(2)).await;

    // A cancellation wins or loses a race with a claim, and holds either way.
    let (claimed, canceled) = {
        let claim = queue.event();
        let cancel = queue.event();
        tokio::join!(
            call(&mut worker, address(addr, instance, "claim"), of(3), claim),
            call(&mut owner, address(addr, instance, "cancel"), of(3), cancel)
        )
    };
    assert_eq!(canceled["status"], "committed", "{claimed} {canceled}");
    queue.refuses(&mut second, "claim", of(3)).await;

    // Exactly one of a result and a cancellation is recorded.
    queue.commits(&mut worker, "claim", of(4)).await;
    let (recorded, canceled) = {
        let record = queue.event();
        let cancel = queue.event();
        tokio::join!(
            call(
                &mut worker,
                address(addr, instance, "recordResult"),
                result(4),
                record
            ),
            call(&mut owner, address(addr, instance, "cancel"), of(4), cancel)
        )
    };
    let recorded_first = recorded["status"] == "committed";
    assert_ne!(
        recorded_first,
        canceled["status"] == "committed",
        "{recorded} {canceled}"
    );
    for n in 2..5 {
        queue.commits(&mut owner, "remove", of(n)).await;
    }
    let left = owner
        .read(&address(addr, instance, "requests"), Read::default())
        .await
        .unwrap();
    assert_eq!(left["rows"], json!([]));
    watcher.abort();
    let _ = watcher.await;
    drop((owner, worker, second, other, others));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();

    let store = Store::open(installed::path(dir, 10)).unwrap();
    let dispatcher = OutboxDispatcher::open(store, [(SINK, spec)].into()).unwrap();
    let outbox = dispatcher.outbox();
    for (n, id) in ids.iter().enumerate() {
        let id = commonfabric_core_client::fixed(id).unwrap();
        let response = outbox.response(id).unwrap().unwrap().response;
        let expected = if n == 4 && recorded_first {
            OutboxResponse::Ok(b"done".to_vec())
        } else {
            OutboxResponse::Error(Failure::Canceled)
        };
        assert_eq!(response, expected, "{n}");
        assert_eq!(outbox.request(id).unwrap().unwrap().attempt, 1, "{n}");
    }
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
