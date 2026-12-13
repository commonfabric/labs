//! Parking, recovery and isolation over signed creation-mode WebSockets.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::session::{ClientKind, Control, Open};
use commonfabric_core_exec::space_instance::{
    self as core, PrincipalId, ReviewSurface, Role, SpaceVerb, SpaceVerbId, Subject,
    space_review_signing_bytes,
};
use commonfabric_core_identity::{DelegationId, MlDsa65Did, Target};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL, did, hex},
    directory::{CreationPolicy, Directory},
    http::{serve_directory, serve_multi},
    lifecycle::{
        SessionConfig,
        chain::{Policy, Revocations},
        open_bytes,
    },
    protocol::*,
};

use futures_util::{SinkExt, StreamExt};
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
    root.join("data").join(hex(&target.0))
}

// The store releases its exclusive lock after the readers and writer close.
// Wait for that transition so the test never guesses when a sweep ran.
async fn parked(root: &Path, targets: &[Space]) {
    let files: Vec<_> = targets
        .iter()
        .map(|&target| {
            fs::File::options()
                .read(true)
                .write(true)
                .open(space_dir(root, target).join("space.sqlite-lock"))
                .unwrap()
        })
        .collect();
    let (send, done) = oneshot::channel();
    std::thread::spawn(move || {
        for file in files {
            file.lock().unwrap();
        }
        let _ = send.send(());
    });
    timeout(LIMIT, done)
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

async fn receipt(s: &mut Socket, m: &EventMessage) -> call::Outcome {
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
    assert_eq!(first.positions.space, 2);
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
    assert_eq!(
        subscribe(&mut reader, targets[0], 1).await.positions.space,
        2
    );
    drop((s, reader));
    parked(&root, &targets).await;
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

#[test]
fn explicit_sweep_respects_idle_age_and_keeps_quota_across_parking() {
    let dir = tempfile::tempdir().unwrap();
    let mut directory = Directory::open(dir.path(), policy()).unwrap();
    let actor = PrincipalId(id(1));
    let g = genesis(10, 1, 7);
    let created = directory.create(actor, &g.genesis).unwrap();
    assert!(matches!(created, CreateResult::Created { .. }));
    assert_eq!(directory.open_spaces(), 1);
    assert_eq!(directory.park_idle(Duration::MAX).unwrap(), 0);
    assert_eq!(directory.park_idle(Duration::ZERO).unwrap(), 1);
    assert_eq!(directory.open_spaces(), 0);
    assert_eq!(directory.park_idle(Duration::ZERO).unwrap(), 0);
    assert_eq!(directory.create(actor, &g.genesis).unwrap(), created);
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

fn p95(samples: &[(Duration, Duration)]) -> (Duration, Duration) {
    let percentile = |mut times: Vec<Duration>| {
        times.sort_unstable();
        times[(times.len() * 95).div_ceil(100) - 1]
    };
    (
        percentile(samples.iter().map(|t| t.0).collect()),
        percentile(samples.iter().map(|t| t.1).collect()),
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
    assert_eq!(subscribe(&mut hot, a, 3).await.positions.space, 61);
    assert_eq!(subscribe(&mut neighbor, b, 3).await.positions.space, 41);
    let idle = p95(&idle);
    let loaded = p95(&loaded);
    println!("Neighbor p95 (commit, receipt read), idle {idle:?}, hot {loaded:?}");
    // Allow for filesystem and CI scheduling jitter. The stalled reader
    // test separately proves progress independent of the other writer.
    assert!(loaded.0 < idle.0 * 4 + Duration::from_millis(100));
    assert!(loaded.1 < idle.1 * 4 + Duration::from_millis(100));
    server.stop().await;
}

#[cfg(unix)]
#[tokio::test]
async fn neighbor_progress_does_not_depend_on_another_spaces_disk_io() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut hot, a) = setup(&server).await;
    let mut neighbor = server.connect(1).await;
    let m = changes(&mut hot, a, 1..2).await.pop().unwrap();
    write_and_read(&mut hot, m.clone()).await;

    // A FIFO opens its write end only when the server is inside the receipt
    // read. Keep it open until B has created, committed and read its receipt.
    let path = fs::read_dir(space_dir(&dir.path().join("directory"), a))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|p| {
            p.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("receipt-")
        })
        .unwrap();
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
    let key = hex(&g.genesis.space_id);
    let record = root.join("records").join(&key);
    fs::create_dir(&record).unwrap();
    let reply = exchange(&mut first, g.encode().unwrap()).await;
    assert!(matches!(
        Created::decode(&reply).unwrap().result,
        CreateResult::Busy { .. }
    ));
    assert!(!root.join("data").join(&key).exists());
    fs::remove_dir(&record).unwrap();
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
    assert_eq!(fs::read_dir(root.join("records")).unwrap().count(), 2);
    server.stop().await;
}
