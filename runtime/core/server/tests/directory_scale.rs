//! Parking, recovery and isolation over signed creation-mode WebSockets.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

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

use commonfabric_core_abi::session::{ClientKind, Control, Open};
use commonfabric_core_exec::space_instance::{
    self as core, PrincipalId, ReviewSurface, Role, SpaceVerb, SpaceVerbId, Subject,
    space_review_signing_bytes,
};
use commonfabric_core_identity::{DelegationId, MlDsa65Did, Revocation, Target};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_server::directory::sharded_path;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL, did, hex},
    directory::{CreationPolicy, Directory},
    http::serve_directory,
    lifecycle::{
        SessionConfig,
        chain::{Policy, Revocations},
        open_proof,
    },
    protocol::*,
};

use futures_util::{SinkExt, StreamExt, future::join_all, stream};
use serde_json::json;
use socket::{LIMIT, Socket, key};
use std::{
    fs,
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

include!("support/directory.rs");

fn fast_parking(root: &Path) {
    fs::create_dir_all(root).unwrap();
    fs::write(root.join("parking.json"), r#"{"idle_ms":0,"sweep_ms":10}"#).unwrap();
}

fn space_dir(root: &Path, target: Space) -> std::path::PathBuf {
    sharded_path(&root.join("data"), target.0)
}

fn position(root: &Path, target: Space) -> u64 {
    installed::position(&space_dir(root, target).join("space.sqlite"))
}

// The store releases its exclusive lock after the readers and writer close.
// Wait for that transition so the test never guesses when a sweep ran.
async fn parked(root: &Path, targets: &[Space]) {
    use commonfabric_core_store::binding::{Error, Store};
    let paths: Vec<_> = targets
        .iter()
        .map(|&target| space_dir(root, target).join("space.sqlite"))
        .collect();
    timeout(
        LIMIT,
        tokio::task::spawn_blocking(move || {
            let deadline = Instant::now() + LIMIT;
            for path in paths {
                loop {
                    match Store::open(&path) {
                        Ok(store) => {
                            store.park().unwrap();
                            break;
                        }
                        Err(Error::SpaceLocked) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(5))
                        }
                        Err(e) => panic!("Cannot reopen {path:?}: {e:?}"),
                    }
                }
            }
        }),
    )
    .await
    .expect("stores still open")
    .unwrap();
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn handles(root: &Path) -> (usize, usize) {
    let data = root.join("data").canonicalize().unwrap();
    #[cfg(target_os = "macos")]
    let paths = {
        let output = std::process::Command::new("/usr/sbin/lsof")
            .args(["-nP", "-Fn", "-p", &std::process::id().to_string()])
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .filter_map(|line| line.strip_prefix('n').map(std::path::PathBuf::from))
            .collect::<Vec<_>>()
    };
    #[cfg(target_os = "linux")]
    let paths = fs::read_dir("/proc/self/fd")
        .unwrap()
        .filter_map(|entry| entry.ok()?.path().read_link().ok())
        .collect::<Vec<_>>();
    let open: Vec<_> = paths.iter().filter(|p| p.starts_with(&data)).collect();
    let spaces: std::collections::BTreeSet<_> = open.iter().map(|p| p.parent().unwrap()).collect();
    (spaces.len(), open.len())
}

fn query(m: &EventMessage) -> Vec<u8> {
    OutcomeQuery {
        request_id: 7,
        space_id: m.space.as_slice().try_into().unwrap(),
        target: m.outcome_target().unwrap(),
        client_event_id: m.client_event_id.as_slice().try_into().unwrap(),
    }
    .encode()
    .unwrap()
}

async fn receipt(s: &mut Socket, m: &EventMessage) -> call::ReceivedOutcome {
    let reply = exchange(s, query(m)).await;
    let SettledState::Found(receipt) = Settled::decode(&reply).unwrap().state else {
        panic!("Missing receipt")
    };
    assert!(matches!(receipt.disposition, Disposition::Committed { .. }));
    receipt
}

async fn history(s: &mut Socket, target: Space, sub_id: u32) -> FirstMessage {
    let ClientMessage::Subscribe(mut request) =
        ClientMessage::decode(&subscription(target.0, target.1, 4)).unwrap()
    else {
        panic!()
    };
    request.sub_id = sub_id;
    let reply = exchange(s, ClientMessage::Subscribe(request).encode().unwrap()).await;
    let ServerMessage::First(mut first) = ServerMessage::decode(&reply).unwrap() else {
        panic!("Missing membership history")
    };
    assert_eq!(first.sub_id, sub_id);
    first.seq = 0;
    first
}

#[tokio::test]
async fn disconnect_parks_all_stores_and_wake_preserves_history_and_receipts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("spaces");
    fast_parking(&root);
    let settings = serde_json::json!({"creators": {(did(&id(1))): 25}});
    fs::write(dir.path().join("creation.json"), settings.to_string()).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut s = server.connect(1).await;
    let mut targets = vec![];
    let mut snapshots = vec![];
    for n in 10..35 {
        let g = genesis(n, 1, n.into());
        let target = (g.genesis.space_id, create(&mut s, &g).await);
        let m = signed(
            &mut s,
            target,
            n,
            SpaceVerb::Grant(person(2), Role::Reader),
            1,
        )
        .await;
        assert!(matches!(
            invoke(&mut s, m.clone()).await.outcomes[0].kind,
            Outcome::Committed { .. }
        ));
        let first = history(&mut s, target, n.into()).await;
        snapshots.push((first, receipt(&mut s, &m).await, m));
        targets.push(target);
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    let before = handles(&root);
    drop(s);
    parked(&root, &targets).await;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let after = handles(&root);
        println!("(open spaces, data descriptors) {before:?} -> {after:?}");
        assert_eq!(before.0, 25);
        assert!(before.1 >= 25);
        assert_eq!(after, (0, 0));
    }
    let mut s = server.connect(1).await;
    for (&target, (first, outcome, m)) in targets.iter().zip(snapshots) {
        assert_eq!(receipt(&mut s, &m).await, outcome);
        assert_eq!(history(&mut s, target, first.sub_id).await, first);
        assert!(invoke(&mut s, m).await.deltas.is_empty());
    }
    let mut reader = server.connect(2).await;
    subscribe(&mut reader, targets[0], 1).await;
    assert_eq!(position(&root, targets[0]), 1);
    drop((s, reader));
    parked(&root, &targets).await;
    server.stop().await;
}

/// Prepares independent sessions within the server's challenge limit.
async fn clients(server: &Server, count: usize) -> Vec<Socket> {
    stream::iter((0..count).map(|_| server.connect(1)))
        .buffered(8)
        .collect()
        .await
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_hundred_concurrent_wakes_restore_every_history_and_receipt_then_park() {
    use std::io::Write;
    let workers = commonfabric_core_server::launch::directory_workers().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("spaces");
    fast_parking(&root);
    let settings = json!({"creators": {(did(&id(1))): 100}});
    fs::write(dir.path().join("creation.json"), settings.to_string()).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut sockets = clients(&server, 100).await;
    // Bound setup like the connection handshake so a slow creation cannot
    // time out behind 99 others. All 100 wakes below still overlap.
    let snapshots: Vec<_> =
        stream::iter(sockets.iter_mut().zip(10..110u8).map(|(s, n)| async move {
            let g = genesis(n, 1, n.into());
            let target = (g.genesis.space_id, create(s, &g).await);
            let m = signed(s, target, n, SpaceVerb::Grant(person(2), Role::Reader), 1).await;
            assert!(matches!(
                invoke(s, m.clone()).await.outcomes[0].kind,
                Outcome::Committed { .. }
            ));
            (target, history(s, target, 4).await, receipt(s, &m).await, m)
        }))
        .buffered(workers)
        .collect()
        .await;
    let targets: Vec<_> = snapshots.iter().map(|s| s.0).collect();
    assert_eq!(handles(&root).0, 100);
    drop(sockets);
    parked(&root, &targets).await;
    assert_eq!(handles(&root), (0, 0));

    // Hold the first eight wakes inside restore reconciliation. Each FIFO writer
    // opens only after the corresponding store has reached recovery.
    let mut sockets = clients(&server, 100).await;
    let (send, mut opened) = tokio::sync::mpsc::channel(workers);
    for (&target, s) in targets.iter().zip(&mut sockets).take(workers) {
        let cursor = sharded_path(&root.join("restore"), target.0);
        let bytes = fs::read(&cursor).unwrap();
        fs::remove_file(&cursor).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&cursor)
                .status()
                .unwrap()
                .success()
        );
        let send = send.clone();
        std::thread::spawn(move || {
            let pipe = fs::OpenOptions::new().write(true).open(&cursor).unwrap();
            fs::remove_file(&cursor).unwrap();
            fs::write(cursor, &bytes).unwrap();
            let _ = send.blocking_send((pipe, bytes));
        });
        s.send(Message::Binary(subscription(target.0, target.1, 4).into()))
            .await
            .unwrap();
    }
    drop(send);
    let mut gates = vec![];
    while let Some(gate) = timeout(LIMIT, opened.recv())
        .await
        .expect("concurrent recovery")
    {
        gates.push(gate);
    }
    assert_eq!(gates.len(), workers);
    for (&target, s) in targets.iter().zip(&mut sockets).skip(workers) {
        s.send(Message::Binary(subscription(target.0, target.1, 4).into()))
            .await
            .unwrap();
    }
    assert_eq!(handles(&root).0, workers);
    for (mut pipe, bytes) in gates {
        pipe.write_all(&bytes).unwrap();
    }
    let reads =
        sockets
            .iter_mut()
            .zip(snapshots)
            .map(|(s, (_, expected, outcome, m))| async move {
                let ServerMessage::First(mut first) =
                    ServerMessage::decode(&receive(s).await).unwrap()
                else {
                    panic!("Missing recovered history")
                };
                first.seq = 0;
                assert_eq!(first, expected);
                assert_eq!(receipt(s, &m).await, outcome);
            });
    timeout(LIMIT, join_all(reads))
        .await
        .expect("100 wakes stalled");
    let active = handles(&root);
    assert_eq!(active.0, 100);
    drop(sockets);
    parked(&root, &targets).await;
    let idle = handles(&root);
    assert_eq!(idle, (0, 0));
    println!(
        "{}",
        json!({"wakes":100,"concurrent_recoveries":workers,"active_stores_fds":active,"parked_stores_fds":idle})
    );
    server.stop().await;
}

#[tokio::test]
async fn delete_after_wake_leaves_a_permanent_tombstone_and_its_neighbor_intact() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("directory");
    fast_parking(&root);
    let server = Server::start(dir.path(), 99).await;
    let (mut s, a) = setup(&server).await;
    let g = genesis(11, 1, 8);
    let b = (g.genesis.space_id, create(&mut s, &g).await);
    commit(&mut s, b, 1, SpaceVerb::Grant(person(2), Role::Reader)).await;
    let first = history(&mut s, b, 4).await;
    drop(s);
    parked(&root, &[a, b]).await;
    let mut s = server.connect(1).await;
    let delete = signed(&mut s, a, 2, SpaceVerb::Delete(a.0), 1).await;
    parked(&root, &[a]).await;
    assert!(matches!(
        invoke(&mut s, delete).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    server.stop().await;
    assert!(!space_dir(&root, a).exists());
    let server = Server::start(dir.path(), 99).await;
    let mut s = server.connect(1).await;
    let retry = exchange(&mut s, genesis(10, 1, 7).encode().unwrap()).await;
    assert_eq!(
        Created::decode(&retry).unwrap().result,
        CreateResult::Refused
    );
    assert!(matches!(
        ServerMessage::decode(&exchange(&mut s, subscription(a.0, a.1, 2)).await).unwrap(),
        ServerMessage::Refusal(_)
    ));
    assert_eq!(history(&mut s, b, 4).await, first);
    create(&mut s, &genesis(12, 1, 9)).await;
    server.stop().await;
}

/// A build of the earlier genesis version registered a space by the digest
/// of the same terms under the purpose `cf-space-genesis/v1`.
#[test]
fn create_returns_a_space_registered_under_the_earlier_genesis_purpose() {
    let dir = tempfile::tempdir().unwrap();
    let actor = PrincipalId(id(1));
    let g = genesis(10, 1, 7);
    let directory = Directory::open(dir.path(), policy()).unwrap();
    let created = directory.create(actor, &g.genesis).unwrap();
    assert!(matches!(created, CreateResult::Created { .. }));
    assert_eq!(directory.park_idle(Duration::ZERO).unwrap(), 1);
    drop(directory);
    let record = sharded_path(&dir.path().join("records"), g.genesis.space_id);
    let mut registration: serde_json::Value =
        serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    assert_eq!(
        registration["Active"]["genesis"],
        json!(content_hash(&g.genesis.signing_bytes()))
    );
    registration["Active"]["genesis"] = json!(content_hash(&g.genesis.earlier_signing_bytes()));
    fs::write(&record, serde_json::to_vec(&registration).unwrap()).unwrap();

    let directory = Directory::open(dir.path(), policy()).unwrap();
    assert_eq!(directory.create(actor, &g.genesis).unwrap(), created);
    // Other terms for the identifier are refused as before.
    assert_eq!(
        directory.create(actor, &genesis(10, 1, 8).genesis).unwrap(),
        CreateResult::Refused
    );
}

#[test]
fn explicit_sweep_respects_idle_age_and_keeps_quota_across_parking() {
    let dir = tempfile::tempdir().unwrap();
    let directory = Directory::open(dir.path(), policy()).unwrap();
    let actor = PrincipalId(id(1));
    let g = genesis(10, 1, 7);
    let created = directory.create(actor, &g.genesis).unwrap();
    assert!(matches!(created, CreateResult::Created { .. }));
    assert_eq!(directory.open_spaces(), 1);
    assert_eq!(directory.park_idle(Duration::MAX).unwrap(), 0);
    assert_eq!(directory.park_idle(Duration::ZERO).unwrap(), 1);
    assert_eq!(directory.open_spaces(), 0);
    assert_eq!(directory.resident_slots(), 0);
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    assert_eq!(handles(dir.path()), (0, 0));
    drop(directory);
    let directory = Directory::open(dir.path(), policy()).unwrap();
    assert_eq!(directory.park_idle(Duration::ZERO).unwrap(), 0);
    assert_eq!(directory.create(actor, &g.genesis).unwrap(), created);
    assert_eq!(directory.resident_slots(), 0);
    directory.create(actor, &genesis(11, 1, 8).genesis).unwrap();
    assert_eq!(
        directory.create(actor, &genesis(12, 1, 9).genesis).unwrap(),
        CreateResult::Refused
    );
}

async fn write_and_read(s: &mut Socket, m: EventMessage) -> (Duration, Duration) {
    let start = Instant::now();
    let frame = invoke(s, m.clone()).await;
    let write = start.elapsed();
    assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
    let start = Instant::now();
    let outcome = receipt(s, &m).await;
    let read = start.elapsed();
    assert_eq!(outcome.event, Some(m.client_event_id));
    (write, read)
}

async fn changes(s: &mut Socket, space: Space, ids: std::ops::Range<u8>) -> Vec<EventMessage> {
    let member = person(2);
    let mut messages = vec![];
    for n in ids {
        let role = if n % 2 == 0 {
            Role::Writer
        } else {
            Role::Reader
        };
        messages.push(signed(s, space, n, SpaceVerb::Grant(member, role), 1).await);
    }
    messages
}

fn percentile(mut times: Vec<Duration>, rank: usize) -> Duration {
    times.sort_unstable();
    times[(times.len() * rank).div_ceil(100) - 1]
}

fn p95(samples: &[Sample]) -> Sample {
    (
        percentile(samples.iter().map(|t| t.0).collect(), 95),
        percentile(samples.iter().map(|t| t.1).collect(), 95),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn neighbor_commits_and_reads_during_sustained_writes() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut hot, mut neighbor) = tokio::join!(server.connect(1), server.connect(1));
    let (a, b) = (genesis(10, 1, 7), genesis(11, 1, 8));
    let (ia, ib) = tokio::join!(create(&mut hot, &a), create(&mut neighbor, &b));
    let (a, b) = ((a.genesis.space_id, ia), (b.genesis.space_id, ib));
    // Prepare proofs outside both measurement windows. Each timed invocation
    // still verifies the proof, syncs the change and publishes its receipt.
    let (hot_writes, writes) = tokio::join!(
        changes(&mut hot, a, 1..61),
        changes(&mut neighbor, b, 1..41)
    );
    let mut writes = writes.into_iter();
    let mut idle = vec![];
    for m in writes.by_ref().take(20) {
        idle.push(write_and_read(&mut neighbor, m).await);
    }
    let mut loaded = vec![];
    let mut hot_writes = hot_writes.into_iter();
    for m in writes {
        tokio::join!(
            async {
                for event in hot_writes.by_ref().take(3) {
                    let f = invoke(&mut hot, event).await;
                    assert!(matches!(f.outcomes[0].kind, Outcome::Committed { .. }));
                }
            },
            async { loaded.push(write_and_read(&mut neighbor, m).await) }
        );
    }
    let root = dir.path().join("directory");
    assert_eq!((position(&root, a), position(&root, b)), (60, 40));
    let idle = p95(&idle);
    let loaded = p95(&loaded);
    println!("Neighbor p95 (commit, receipt read), idle {idle:?}, hot {loaded:?}");
    // Allow for filesystem and CI scheduling jitter. The stalled reader
    // test separately proves progress independent of the other writer.
    assert!(loaded.0 < idle.0 * 4 + Duration::from_millis(100));
    assert!(loaded.1 < idle.1 * 4 + Duration::from_millis(100));
    server.stop().await;
}

/// Adds a verb whose only exit is exhaustion of the directory's invocation fuel.
fn contention_plan() -> commonfabric_core_ir::plan::ExecutablePlan {
    use commonfabric_core_ir::plan::*;
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
    let mut burn = plan.functions[1].clone();
    burn.effects = EffectSummary::default();
    burn.body.instructions = vec![fixture::instruction(
        None,
        Operation::Loop {
            initial: vec![],
            body: Box::new(Block {
                parameters: vec![],
                result: None,
                instructions: vec![],
                exit: Exit::Branch {
                    target: Branch {
                        depth: 0,
                        kind: BranchKind::Continue,
                        arguments: vec![],
                    },
                },
            }),
        },
    )];
    let mut handler = plan.handlers[&fixture::HANDLER].clone();
    handler.effects = burn.effects.clone();
    handler.bound = false;
    handler.function = FunctionId(plan.functions.len() as _);
    handler.exported_verb = Some(VerbId(1));
    let mut verb = plan.interface.verbs[&VerbId(0)].clone();
    verb.effects = burn.effects.clone();
    verb.name.current = "burn".into();
    verb.handler = HandlerId(1);
    plan.functions.push(burn);
    plan.handlers.insert(verb.handler, handler);
    plan.interface.verbs.insert(VerbId(1), verb);
    plan
}

struct Client {
    socket: Socket,
    root: Space,
    plan: [u8; 32],
    sequence: u64,
}

impl Client {
    async fn create(
        mut socket: Socket,
        addr: SocketAddr,
        n: u8,
        lineage: commonfabric_core_ir::plan::LineageId,
    ) -> Self {
        let mut g = genesis(n, 1, 7);
        g.genesis.root = Some(lineage);
        g.genesis.sign(&key(n)).unwrap();
        create(&mut socket, &g).await;
        let space = g.genesis.space_id;
        let request = Resolve {
            request_id: 1,
            address: format!("cf://{addr}/{}/~root", did(&space)),
        };
        let bytes = exchange(&mut socket, request.encode().unwrap()).await;
        let Resolved::Found {
            entity,
            kind: commonfabric_core_abi::resolve::Kind::Instance { plan, .. },
            ..
        } = ResolvedMessage::decode(&bytes).unwrap().result
        else {
            panic!("Missing root")
        };
        Self {
            socket,
            root: (space, entity),
            plan: plan.0,
            sequence: 0,
        }
    }

    fn next(&mut self, handler: u32) -> EventMessage {
        self.sequence += 1;
        let arguments = [
            1u32.to_le_bytes().as_slice(),
            &fixture::KEY.0.to_le_bytes(),
            &[2],
            &self.sequence.to_le_bytes(),
        ]
        .concat();
        let mut id = [0; 32];
        id[..8].copy_from_slice(&self.sequence.to_le_bytes());
        id[8..12].copy_from_slice(&handler.to_le_bytes());
        EventMessage {
            client_event_id: id.to_vec(),
            space: self.root.0.to_vec(),
            instance: self.root.1.to_vec(),
            plan: Some(self.plan),
            handler,
            created_at_ms: now() as f64,
            owning_row: None,
            arguments,
            session_values: vec![],
            dependencies: vec![],
            evidence: None,
            statement: vec![],
        }
    }

    async fn measure(&mut self) -> (Duration, Duration) {
        let m = self.next(0);
        write_and_read(&mut self.socket, m).await
    }

    async fn send_burn(&mut self) -> EventMessage {
        let m = self.next(1);
        let bytes = ClientMessage::Event(m.clone()).encode().unwrap();
        self.socket
            .send(Message::Binary(bytes.into()))
            .await
            .unwrap();
        m
    }

    async fn expect_budget(&mut self, m: &EventMessage) {
        let reply = socket::outcome(&mut self.socket, &m.client_event_id).await;
        assert!(
            matches!(&reply, Outcome::Refused { reason } if reason.class() == ReasonClass::Budget),
            "{reply:?}"
        );
    }
}

async fn pattern_server(
    path: &Path,
    spaces: usize,
) -> (Server, commonfabric_core_ir::plan::LineageId) {
    let plan = contention_plan();
    commonfabric_core_verify::verify_plan(&plan).unwrap();
    let settings = json!({"creators": {(did(&id(1))): spaces}});
    fs::write(path.join("creation.json"), settings.to_string()).unwrap();
    for n in 10..10 + spaces as u8 {
        installed::root(path, n, &key(1), &plan);
    }
    (Server::start(path, 99).await, plan.header.lineage)
}

#[tokio::test]
async fn a_read_wake_preserves_the_ingress_bound_until_the_next_event() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("spaces");
    fast_parking(&root);
    let (server, lineage) = pattern_server(dir.path(), 1).await;
    let mut client = Client::create(server.connect(1).await, server.addr, 10, lineage).await;
    client.measure().await;
    let target = client.root;
    let plan = client.plan;
    drop(client);
    parked(&root, &[target]).await;

    let path = space_dir(&root, target).join("space.sqlite");
    let bound = || {
        use commonfabric_core_store::{binding::Store, events::IngressReservations};
        let mut db = Store::open(&path).unwrap();
        let mut bound = 0;
        drop(
            IngressReservations::open(&mut db, 1.try_into().unwrap(), 0, |n| {
                bound = n;
                Ok(())
            })
            .unwrap(),
        );
        db.park().unwrap();
        bound
    };
    let before = bound();
    let mut socket = server.connect(1).await;
    subscribe(&mut socket, target, fixture::VIEW.0).await;
    assert_eq!(position(&root, target), 2);
    drop(socket);
    parked(&root, &[target]).await;
    assert_eq!(bound(), before);
    let mut socket = server.connect(1).await;
    subscribe(&mut socket, target, fixture::VIEW.0).await;
    let mut client = Client {
        socket,
        root: target,
        plan,
        sequence: 1,
    };
    client.measure().await;
    drop(client);
    parked(&root, &[target]).await;
    assert!(bound() > before);
    assert!(
        !space_dir(&root, target)
            .join("space.sqlite.ingress")
            .exists()
    );
    server.stop().await;
}

// A single wake from idle must not compete with the 92 neighbor writers.
#[cfg(not(debug_assertions))]
static QUALIFICATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(all(not(debug_assertions), any(target_os = "macos", target_os = "linux")))]
fn rss_kib() -> i64 {
    let output = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    assert!(output.status.success());
    std::str::from_utf8(&output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[cfg(all(not(debug_assertions), any(target_os = "macos", target_os = "linux")))]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn single_wake_among_a_hundred_parked_spaces() {
    // Isolate the RSS delta from concurrent tests and their retained allocations.
    const CHILD: &str = "ROW_WAKE_RSS_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let _guard = QUALIFICATION.lock().await;
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                std::thread::current().name().unwrap(),
                "--nocapture",
            ])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("spaces");
    fast_parking(&root);
    let (server, lineage) = pattern_server(dir.path(), 100).await;
    drop(server.connect(1).await);
    let before = rss_kib();
    let mut targets = Vec::new();
    for n in 10..110 {
        let mut client = Client::create(server.connect(1).await, server.addr, n, lineage).await;
        client.measure().await;
        targets.push((client.root, client.plan));
    }
    parked(&root, &targets.iter().map(|t| t.0).collect::<Vec<_>>()).await;
    assert_eq!(handles(&root), (0, 0));
    let after = rss_kib();
    let mut samples = Vec::new();
    for round in 1..=3 {
        for &(target, plan) in &targets {
            let mut socket = server.connect(1).await;
            let start = Instant::now();
            subscribe(&mut socket, target, fixture::VIEW.0).await;
            samples.push(start.elapsed());
            assert_eq!(position(&root, target), round + 1);
            // Change the next baseline outside the timed read, then wait for
            // the production sweep to release the store before another wake.
            if round < 3 {
                let mut client = Client {
                    socket,
                    root: target,
                    plan,
                    sequence: round,
                };
                client.measure().await;
            } else {
                drop(socket);
            }
            parked(&root, &[target]).await;
        }
    }
    assert_eq!(handles(&root), (0, 0));
    assert_eq!(samples.len(), 300);
    let median = percentile(samples.clone(), 50);
    let tail = percentile(samples, 95);
    println!(
        "{}",
        json!({
            "parked_spaces":100, "single_wake_samples":300, "median_us":median.as_micros(),
            "p95_us":tail.as_micros(), "rss_before_kib":before, "rss_parked_kib":after,
            "rss_delta_kib":after-before, "rss_delta_kib_per_space":(after-before) as f64 / 100.0,
            "plan":"hand-built", "os_page_cache":"uncontrolled"
        })
    );
    assert!(median <= Duration::from_millis(40));
    assert!(tail <= Duration::from_millis(100));
    server.stop().await;
}

type Sample = (Duration, Duration);

/// Rotates burst positions equally in both arms. Early commits queue their
/// receipt reads behind more writes than the last commits in a burst.
async fn rounds(neighbors: &mut [Client], samples: &mut [Vec<Sample>], count: usize) {
    for _ in 0..count {
        let offset = (samples[0].len() * 9) % neighbors.len();
        let (head, tail) = neighbors.split_at_mut(offset);
        let round = join_all(tail.iter_mut().chain(head).map(Client::measure)).await;
        for (i, pair) in round.into_iter().enumerate() {
            samples[(offset + i) % neighbors.len()].push(pair);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ninety_three_creation_spaces_bound_neighbor_p95_under_full_fuel_load() {
    #[cfg(not(debug_assertions))]
    let _guard = QUALIFICATION.lock().await;
    let dir = tempfile::tempdir().unwrap();
    // Keep all 93 stores open even during a long idle arm on slow disks.
    let root = dir.path().join("spaces");
    fs::create_dir(&root).unwrap();
    fs::write(
        root.join("parking.json"),
        json!({"idle_ms":u64::MAX, "sweep_ms":1000}).to_string(),
    )
    .unwrap();
    let (server, lineage) = pattern_server(dir.path(), 93).await;
    let mut neighbors = join_all(
        clients(&server, 93)
            .await
            .into_iter()
            .zip(10..103u8)
            .map(|(socket, n)| Client::create(socket, server.addr, n, lineage)),
    )
    .await;
    let mut hot = neighbors.pop().unwrap();
    // Each session resolves its own target before the first invocation.
    let mut writer = Client::create(server.connect(1).await, server.addr, 102, lineage).await;
    assert_eq!(writer.root, hot.root);
    assert_eq!(neighbors.len(), 92);
    join_all(neighbors.iter_mut().map(Client::measure)).await;
    writer.measure().await;
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    assert_eq!(handles(&root).0, 93);
    let mut idle = vec![vec![]; 92];
    let mut loaded = idle.clone();
    let mut burns = 0;
    let mut writes = 0;
    let (blocks, size) = if cfg!(debug_assertions) {
        (2, 10)
    } else {
        (10, 30)
    };
    for _ in 0..blocks {
        rounds(&mut neighbors, &mut idle, size).await;
        // Keep a successor queued throughout the measurement. A second
        // socket writes and queries committed receipts on the same hot space.
        let first = hot.send_burn().await;
        let mut next = hot.send_burn().await;
        hot.expect_budget(&first).await;
        let stop = tokio_util::sync::CancellationToken::new();
        tokio::join!(
            async {
                rounds(&mut neighbors, &mut loaded, size).await;
                stop.cancel();
            },
            async {
                while !stop.is_cancelled() {
                    let current = next;
                    next = hot.send_burn().await;
                    hot.expect_budget(&current).await;
                    burns += 1;
                }
                hot.expect_budget(&next).await;
            },
            async {
                while !stop.is_cancelled() {
                    writer.measure().await;
                    writes += 1;
                }
            }
        );
    }
    let count = blocks * size;
    assert!(burns >= blocks && writes >= blocks);
    let pooled = |arm: &[Vec<Sample>], rank| {
        let commit = percentile(arm.iter().flatten().map(|t| t.0).collect(), rank);
        let receipt = percentile(arm.iter().flatten().map(|t| t.1).collect(), rank);
        json!({"commit_us":commit.as_micros(), "receipt_us":receipt.as_micros()})
    };
    let mut worst = [0.0_f64; 2];
    for (baseline, busy) in idle.iter().zip(&loaded) {
        assert_eq!((baseline.len(), busy.len()), (count, count));
        let a = p95(baseline);
        let b = p95(busy);
        worst[0] = worst[0].max(b.0.as_secs_f64() / a.0.as_secs_f64());
        worst[1] = worst[1].max(b.1.as_secs_f64() / a.1.as_secs_f64());
    }
    println!(
        "{}",
        json!({
            "spaces": 93, "samples_per_neighbor_per_arm": count,
            "full_fuel_events": burns, "hot_commits_with_receipts": writes,
            "idle_median": pooled(&idle, 50), "loaded_median": pooled(&loaded, 50),
            "idle_p95": pooled(&idle, 95), "loaded_p95": pooled(&loaded, 95),
            "plan":"hand-built",
            "worst_commit_ratio": worst[0], "worst_receipt_ratio": worst[1]
        })
    );
    assert!(worst[0] <= 4.0 && worst[1] <= 4.0, "{worst:?}");
    server.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn neighbor_progress_does_not_depend_on_another_spaces_disk_io() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("spaces");
    fast_parking(&root);
    fs::write(
        dir.path().join("creation.json"),
        json!({"creators":{(did(&id(1))):2}}).to_string(),
    )
    .unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut hot, a) = setup(&server).await;
    let mut neighbor = server.connect(1).await;
    let m = changes(&mut hot, a, 1..2).await.pop().unwrap();
    write_and_read(&mut hot, m.clone()).await;
    drop(hot);
    parked(&root, &[a]).await;
    let mut hot = server.connect(1).await;
    // Keep the first space blocked in restore while its neighbor commits.
    let path = sharded_path(&root.join("restore"), a.0);
    let bytes = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&path)
            .status()
            .unwrap()
            .success()
    );
    hot.send(Message::Binary(query(&m).into())).await.unwrap();
    let (send, opened) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = send.send(fs::OpenOptions::new().write(true).open(path).unwrap());
    });
    let mut pipe = timeout(LIMIT, opened).await.unwrap().unwrap();
    let g = genesis(11, 1, 8);
    let b = (g.genesis.space_id, create(&mut neighbor, &g).await);
    let change = changes(&mut neighbor, b, 1..2).await.pop().unwrap();
    let latency = write_and_read(&mut neighbor, change).await;
    println!("Neighbor (commit, receipt read) with A stalled {latency:?}");
    fs::remove_file(sharded_path(&root.join("restore"), a.0)).unwrap();
    fs::write(sharded_path(&root.join("restore"), a.0), &bytes).unwrap();
    pipe.write_all(&bytes).unwrap();
    drop(pipe);
    let reply = receive(&mut hot).await;
    assert!(matches!(
        Settled::decode(&reply).unwrap().state,
        SettledState::Found(_)
    ));
    server.stop().await;
}

#[tokio::test]
async fn failed_publication_releases_the_id_and_concurrent_creates_share_the_last_quota() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut first, mut second) = tokio::join!(server.connect(1), server.connect(1));
    let g = genesis(10, 1, 7);
    let root = dir.path().join("directory");
    let key = g.genesis.space_id;
    // Discovery sees a missing record. Preparing its shard then fails
    // after the catalog has reserved a unit of creator quota.
    let records = root.join("records");
    fs::remove_dir(&records).unwrap();
    let reply = exchange(&mut first, g.encode().unwrap()).await;
    assert!(matches!(
        Created::decode(&reply).unwrap().result,
        CreateResult::Busy { .. }
    ));
    assert!(!sharded_path(&root.join("data"), key).exists());
    fs::create_dir(&records).unwrap();
    create(&mut first, &g).await;
    let (one, two) = tokio::join!(
        exchange(&mut first, genesis(11, 1, 8).encode().unwrap()),
        exchange(&mut second, genesis(12, 1, 9).encode().unwrap())
    );
    let results = [one, two].map(|bytes| Created::decode(&bytes).unwrap().result);
    assert!(matches!(
        results,
        [CreateResult::Created { .. }, CreateResult::Refused]
            | [CreateResult::Refused, CreateResult::Created { .. }]
    ));
    assert_eq!(
        (10..=12)
            .filter(|n| sharded_path(&root.join("records"), id(*n)).is_file())
            .count(),
        2
    );
    server.stop().await;
}

/// Measures catalog startup separately from signing, creating and parking
/// 10,000 distinct SQLite stores. Run explicitly with an optimized build.
#[test]
#[ignore = "creates 10,000 durable signed spaces"]
fn dormant_directory_startup() {
    use commonfabric_core_identity::SigningKey;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let owner = PrincipalId(id(1));
    let settings = || CreationPolicy {
        creators: [(did(&owner.0), 10000)].into(),
        ..Default::default()
    };
    let mut directory = Directory::open(root, settings()).unwrap();
    for n in (20..=10000u32).step_by(20) {
        std::thread::scope(|scope| {
            let directory = &directory;
            for lane in 0..5 {
                scope.spawn(move || {
                    for n in (n - 19 + lane..=n).step_by(5) {
                        let key = SigningKey::from_seed(&content_hash(&n.to_le_bytes()));
                        let mut g = Genesis {
                            space_id: key.did().digest(),
                            first_owner: owner.0,
                            created_at_ms: 7,
                            root: None,
                            space_key: vec![],
                            signature: vec![],
                        };
                        g.sign(&key).unwrap();
                        assert!(matches!(
                            directory.create(owner, &g).unwrap(),
                            CreateResult::Created { .. }
                        ));
                    }
                });
            }
        });
        {
            directory.park_idle(Duration::ZERO).unwrap();
            assert_eq!(directory.resident_slots(), 0);
        }
        if [100, 1000, 10000].contains(&n) {
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            assert_eq!(handles(root), (0, 0));
            drop(directory);
            let mut samples = vec![];
            for _ in 0..5 {
                let policy = settings();
                let start = Instant::now();
                let reopened = Directory::open(root, policy).unwrap();
                samples.push(start.elapsed());
                assert_eq!(reopened.resident_slots(), 0);
                assert_eq!(reopened.open_spaces(), 0);
            }
            samples.sort_unstable();
            println!("dormant={n} startup={samples:?} median={:?}", samples[2]);
            assert!(samples[2] < Duration::from_millis(50));
            directory = Directory::open(root, settings()).unwrap();
        }
    }
}

#[test]
fn catalog_recovers_only_active_writers_and_wakes_only_due_spaces() {
    use commonfabric_core_ir::plan::LineageId;
    use commonfabric_core_server::directory::Follow;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let actor = PrincipalId(id(1));
    let (a, b) = (genesis(10, 1, 7).genesis, genesis(11, 1, 8).genesis);
    let directory = Directory::open(root, policy()).unwrap();
    directory.create(actor, &a).unwrap();
    let due = SystemTime::now() + Duration::from_secs(3600);
    directory.reschedule(a.space_id, Some(due)).unwrap();
    let follow = Follow {
        source_space: id(30),
        lineage: LineageId([1; 32]),
        publisher: id(31),
    };
    directory.replace_follows(a.space_id, &[follow]).unwrap();
    assert_eq!(directory.park_idle(Duration::ZERO).unwrap(), 1);
    directory.create(actor, &b).unwrap();
    drop(directory);
    let untouched = dormant::neighbors(root);
    let catalog = rusqlite::Connection::open(root.join("catalog.sqlite")).unwrap();
    let active = || {
        catalog.query_row("SELECT space_id FROM active", [], |r| {
            r.get::<_, [u8; 32]>(0)
        })
    };
    assert_eq!(active().unwrap(), b.space_id);
    let directory = Directory::open(root, policy()).unwrap();
    assert!(matches!(
        active(),
        Err(rusqlite::Error::QueryReturnedNoRows)
    ));
    assert_eq!(directory.resident_slots(), 0);
    assert_eq!(directory.follows(a.space_id).unwrap(), [follow]);
    assert_eq!(
        directory
            .followers(follow.source_space, follow.lineage)
            .unwrap(),
        [a.space_id]
    );
    assert!(
        directory
            .followers(b.space_id, follow.lineage)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        directory.wake_due(due - Duration::from_nanos(1)).unwrap(),
        0
    );
    assert_eq!(directory.wake_due(due).unwrap(), 1);
    assert_eq!(active().unwrap(), a.space_id);
    assert_eq!(directory.wake_due(due).unwrap(), 0);
    assert_eq!(directory.open_spaces(), 1);
    directory.replace_follows(a.space_id, &[]).unwrap();
    assert!(
        directory
            .followers(follow.source_space, follow.lineage)
            .unwrap()
            .is_empty()
    );
    directory.reschedule(b.space_id, Some(due)).unwrap();
    directory.reschedule(b.space_id, None).unwrap();
    assert_eq!(directory.wake_due(due).unwrap(), 0);
    assert_eq!(directory.park_idle(Duration::ZERO).unwrap(), 1);
    assert_eq!(directory.resident_slots(), 0);
    untouched();
}

#[test]
fn flat_directory_import_preserves_quota_wakes_and_deleted_ids() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let actor = PrincipalId(id(1));
    let a = genesis(10, 1, 7).genesis;
    let directory = Directory::open(root, policy()).unwrap();
    let created = directory.create(actor, &a).unwrap();
    directory.park_idle(Duration::ZERO).unwrap();
    drop(directory);
    fs::remove_file(root.join("catalog.sqlite")).unwrap();
    for name in ["records", "data", "restore"] {
        let tree = root.join(name);
        fs::rename(sharded_path(&tree, a.space_id), tree.join(hex(&a.space_id))).unwrap();
    }
    let deleted = genesis(11, 1, 8).genesis;
    fs::write(
        root.join("records").join(hex(&deleted.space_id)),
        br#""Deleted""#,
    )
    .unwrap();
    let directory = Directory::open(root, policy()).unwrap();
    assert_eq!(directory.resident_slots(), 0);
    assert_eq!(directory.create(actor, &a).unwrap(), created);
    assert_eq!(
        directory.create(actor, &deleted).unwrap(),
        CreateResult::Refused
    );
    assert_eq!(directory.resident_slots(), 0);
    let due = SystemTime::now() + Duration::from_secs(3600);
    directory.reschedule(a.space_id, Some(due)).unwrap();
    assert_eq!(directory.wake_due(due).unwrap(), 1);
    assert_eq!(directory.park_idle(Duration::ZERO).unwrap(), 1);
    drop(directory);
    let directory = Directory::open(root, policy()).unwrap();
    assert_eq!(
        directory.create(actor, &deleted).unwrap(),
        CreateResult::Refused
    );
    assert!(matches!(
        directory.create(actor, &genesis(12, 1, 9).genesis).unwrap(),
        CreateResult::Created { .. }
    ));
    assert_eq!(
        directory
            .create(actor, &genesis(13, 1, 10).genesis)
            .unwrap(),
        CreateResult::Refused
    );
}

/// The space has the revocations too, so a journal that cannot be read goes
/// with it. After a stop that left only the journal, the catalog marks the
/// space, and each start tries again.
#[test]
fn a_damaged_journal_does_not_keep_the_data_of_a_deleted_space() {
    for (import, whole) in [(false, true), (true, true), (false, false), (true, false)] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let space = genesis(10, 1, 7).genesis;
        let directory = Directory::open(root, policy()).unwrap();
        directory.create(PrincipalId(id(1)), &space).unwrap();
        drop(directory);
        let [records, data, restore] = ["records", "data", "restore"]
            .map(|tree| sharded_path(&root.join(tree), space.space_id));
        let entries = restore.with_extension("entries");
        fs::write(&records, br#""Deleted""#).unwrap();
        fs::write(&entries, [b'x'; 4096]).unwrap();
        if !whole {
            fs::remove_file(data.join("space.sqlite")).unwrap();
        }
        let catalog = root.join("catalog.sqlite");
        let marked = || {
            rusqlite::Connection::open(&catalog)
                .unwrap()
                .query_row("SELECT count(*) FROM active", [], |r| r.get::<_, u64>(0))
                .unwrap()
        };
        if import {
            fs::remove_file(&catalog).unwrap();
        } else {
            // The stop came after the publication and before the cleanup.
            rusqlite::Connection::open(&catalog)
                .unwrap()
                .execute(
                    "INSERT OR IGNORE INTO active(space_id,owner) VALUES(?,?)",
                    [space.space_id, id(1)],
                )
                .unwrap();
        }
        for _ in 0..2 {
            drop(Directory::open(root, policy()).unwrap());
            assert!(!data.exists());
            assert_eq!(entries.exists(), !whole, "import {import}");
            assert_eq!(marked(), u64::from(!whole), "import {import}");
        }
        if !whole {
            fs::remove_file(&entries).unwrap();
            drop(Directory::open(root, policy()).unwrap());
            assert_eq!(marked(), 0, "import {import}");
        }
    }
}

/// The stop came after the data of a deleted space moved away and before its
/// files were gone. An earlier version of the server can have started since, so
/// that the catalog does not mark the space.
#[test]
fn a_start_removes_the_moved_files_of_a_deleted_space() {
    for marked in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let space = genesis(10, 1, 7).genesis;
        let directory = Directory::open(root, policy()).unwrap();
        directory.create(PrincipalId(id(1)), &space).unwrap();
        drop(directory);
        let [records, data] =
            ["records", "data"].map(|tree| sharded_path(&root.join(tree), space.space_id));
        let moved = root
            .join("data")
            .join(format!(".tmp-{}", hex(&space.space_id)));
        fs::write(&records, br#""Deleted""#).unwrap();
        fs::rename(&data, &moved).unwrap();
        let catalog = rusqlite::Connection::open(root.join("catalog.sqlite")).unwrap();
        catalog.execute("DELETE FROM active", []).unwrap();
        if marked {
            catalog
                .execute(
                    "INSERT INTO active(space_id,owner) VALUES(?,?)",
                    [space.space_id, id(1)],
                )
                .unwrap();
        }
        drop(catalog);
        drop(Directory::open(root, policy()).unwrap());
        assert!(!moved.exists(), "marked {marked}");
    }
}

/// Creates the journal's entries. A new space has none before it needs them.
fn write_entries(path: &Path) -> rusqlite::Connection {
    let log = rusqlite::Connection::open(path).unwrap();
    log.execute_batch(include_str!("../src/directory/entries.sql"))
        .unwrap();
    log
}

/// Neither a missing data folder nor a missing registration says that a space
/// was deleted.
#[test]
fn entries_stay_without_a_record_of_the_deletion() {
    for missing in ["data", "records"] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let space = genesis(10, 1, 7).genesis;
        let directory = Directory::open(root, policy()).unwrap();
        directory.create(PrincipalId(id(1)), &space).unwrap();
        drop(directory);
        let lost = sharded_path(&root.join(missing), space.space_id);
        let entries = sharded_path(&root.join("restore"), space.space_id).with_extension("entries");
        drop(write_entries(&entries));
        let kept = fs::read(&entries).unwrap();
        if missing == "data" {
            fs::remove_dir_all(lost).unwrap();
        } else {
            fs::remove_file(lost).unwrap();
        }
        fs::remove_file(root.join("catalog.sqlite")).unwrap();
        let data = sharded_path(&root.join("data"), space.space_id);
        for _ in 0..2 {
            let opened = Directory::open(root, policy());
            assert_eq!(fs::read(&entries).unwrap(), kept, "without {missing}");
            assert_eq!(data.exists(), missing != "data");
            // A space without a registration keeps the directory closed.
            assert_eq!(opened.is_err(), missing == "records");
        }
    }
}

#[test]
fn tombstone_rename_before_cleanup_releases_one_charge_and_the_wake_indexes() {
    use commonfabric_core_ir::plan::LineageId;
    use commonfabric_core_server::directory::Follow;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let actor = PrincipalId(id(1));
    let a = genesis(10, 1, 7).genesis;
    let directory = Directory::open(root, policy()).unwrap();
    directory.create(actor, &a).unwrap();
    let due = SystemTime::now() + Duration::from_secs(3600);
    directory.reschedule(a.space_id, Some(due)).unwrap();
    let follow = Follow {
        source_space: id(30),
        lineage: LineageId([1; 32]),
        publisher: id(31),
    };
    directory.replace_follows(a.space_id, &[follow]).unwrap();
    drop(directory);

    let key = hex(&a.space_id);
    let leaf = Path::new(&key[..2]).join(&key[2..4]).join(&key);
    let journal = root.join("restore").join(&leaf);
    let entries = journal.with_extension("entries");
    let checkpoint =
        || -> serde_json::Value { serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap() };
    // A proof can be in the entries before the checkpoint has it.
    let proof = Revocation::sign(
        &self::key(10),
        self::key(10).did().clone(),
        Target::Id([4; 16]),
    )
    .unwrap();
    let proof = proof.encode().unwrap();
    write_entries(&entries)
        .execute(
            "INSERT INTO statements VALUES('revocations',?,?,?)",
            rusqlite::params![a.space_id, [4u8; 16], proof],
        )
        .unwrap();
    assert_eq!(checkpoint()["revocations"], json!([]));
    assert_ne!(checkpoint()["authority"], json!([]));

    // Stop immediately after publication, with both the data and quota intact.
    let data = root.join("data").join(&leaf);
    assert!(data.join("space.sqlite").is_file());
    fs::write(root.join("records").join(&leaf), br#""Deleted""#).unwrap();
    for start in 0..3 {
        if start == 1 {
            // The first start stopped with a part of the files removed.
            fs::create_dir_all(&data).unwrap();
            fs::write(&entries, "").unwrap();
            fs::remove_file(root.join("catalog.sqlite")).unwrap();
        }
        let directory = Directory::open(root, policy()).unwrap();
        assert!(!data.exists());
        assert!(!entries.exists());
        assert_eq!(checkpoint()["revocations"], json!([proof]));
        assert_eq!(checkpoint()["authority"], json!([]));
        assert_eq!(directory.create(actor, &a).unwrap(), CreateResult::Refused);
        assert_eq!(directory.resident_slots(), 0);
        assert!(directory.follows(a.space_id).unwrap().is_empty());
        let db = rusqlite::Connection::open(root.join("catalog.sqlite")).unwrap();
        let known: u64 = db
            .query_row("SELECT count(*) FROM revocations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(known, 1);
        for table in ["next_due", "active", "creators"] {
            assert!(
                !db.prepare(&format!("SELECT 1 FROM {table}"))
                    .unwrap()
                    .exists([])
                    .unwrap()
            );
        }
    }
}

/// Its connector is never called.
struct Silent;

impl commonfabric_core_server::connectors::Connector for Silent {
    fn sink_id(&self) -> [u8; 32] {
        [3; 32]
    }
    fn accepts(&self, _: &[u8]) -> bool {
        false
    }
    fn send(
        &mut self,
        _: commonfabric_core_server::connectors::Delivery<'_>,
    ) -> commonfabric_core_server::connectors::Reply {
        unreachable!()
    }
    fn decodes(&self, _: &[u8]) -> bool {
        false
    }
}

/// Without a setting an answer stays for thirty days after its request has
/// expired (SERVER-48).
#[test]
fn a_space_that_opens_removes_old_answers_from_its_journal() {
    use commonfabric_core_exec::outbox::SinkSpec;
    use commonfabric_core_server::connectors::{OutboxDispatcher, Registry};
    use commonfabric_core_store::{
        binding::Store,
        events::EventAdmission,
        outbox::{Binding, Egress, Outbox, OutboxResponse},
    };
    use rusqlite::{Connection, params};
    let actor = PrincipalId(id(1));
    let a = genesis(10, 1, 7).genesis;
    let day = 24 * 60 * 60 * 1000;
    let today = SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    let today = today.unwrap().as_millis() as i64;
    for (journal_retention_ms, expires, left) in [
        (None, today - 31 * day, 0),
        (None, today - 29 * day, 1),
        (Some(u64::MAX), today - 31 * day, 1),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let directory = || {
            let mut registry = Registry::default();
            let spec = SinkSpec {
                sink_id: [3; 32],
                integrity: vec![],
                repeatable: false,
                idempotent: false,
                max_retries: 0,
                max_requests: 64,
                max_response_bytes: 100,
                recipient: commonfabric_core_kernel::Recipient::Service,
            };
            registry
                .register("silent", Duration::from_secs(60), spec, Silent)
                .unwrap();
            let policy = CreationPolicy {
                journal_retention_ms,
                ..policy()
            };
            Directory::with_effects(root, policy, Arc::new(registry)).unwrap()
        };
        let first = directory();
        first.create(actor, &a).unwrap();
        first.park_idle(Duration::ZERO).unwrap();
        drop(first);
        let database = sharded_path(&root.join("data"), a.space_id).join("space.sqlite");
        let open = || Store::open(&database).unwrap();
        let journal = || drop(OutboxDispatcher::open(open(), Default::default()).unwrap());
        journal();
        let binding = Binding {
            idempotent: false,
            response_role: None,
            plan: None,
            response_label: Default::default(),
            instance: [22; 32],
            handler: 9,
            owning_row: None,
        };
        let request = [8; 32];
        let conn = Connection::open(&database).unwrap();
        conn.execute(
            "INSERT INTO outbox(idempotency_key,batch,sink,payload,digest,label,principal,
                expires_at_ms,enqueued_at_ms,repeatable,binding) VALUES(?,42,?,?,?,0,?,?,1,0,?)",
            params![
                request,
                [3u8; 32],
                [1u8],
                commonfabric_core_identity::sha256(&[1]),
                actor.0,
                expires,
                rmp_serde::to_vec_named(&binding).unwrap()
            ],
        )
        .unwrap();
        drop(conn);
        let admission = EventAdmission::open(open(), Default::default(), 0, |_| Ok(())).unwrap();
        let mut outbox = Outbox::open(admission).unwrap();
        let sent = |outbox: &Outbox| outbox.request(request).unwrap().unwrap();
        outbox.reserve(&sent(&outbox), 1).unwrap();
        let answer = Egress {
            response: OutboxResponse::Ok(vec![]),
            recorded_at_ms: 2,
            retry: false,
        };
        outbox.record(&sent(&outbox), answer).unwrap();
        drop(outbox);
        let conn = Connection::open(&database).unwrap();
        conn.execute("UPDATE outbox SET state=3", []).unwrap();
        drop(conn);
        journal();
        let entries = sharded_path(&root.join("restore"), a.space_id).with_extension("entries");
        let answers = || {
            let log = Connection::open(&entries).unwrap();
            log.query_row("SELECT count(*) FROM dispatch", [], |r| r.get::<_, u64>(0))
                .unwrap()
        };
        assert_eq!(answers(), 1);
        let backup = root.join("backup.sqlite");
        let conn = Connection::open(&database).unwrap();
        conn.execute("VACUUM INTO ?", [backup.to_str().unwrap()])
            .unwrap();
        drop(conn);

        let directory = directory();
        let due = SystemTime::now() + Duration::from_secs(3600);
        directory.reschedule(a.space_id, Some(due)).unwrap();
        assert_eq!(directory.wake_due(due).unwrap(), 1);
        drop(directory);
        assert_eq!(answers(), left, "{journal_retention_ms:?} {expires}");
        // The active space still holds the attempt that the sweep removed.
        Directory::restore_backup(root, a.space_id, &backup, true).unwrap();
        assert_eq!(answers(), left, "restored");
    }
}
