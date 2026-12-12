//! Measures durable socket latency and process resources in an isolated test binary.

#![cfg(all(
    not(target_arch = "wasm32"),
    any(target_os = "linux", target_os = "macos")
))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[path = "support/socket.rs"]
mod socket;

use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

use commonfabric_core_ir::plan::*;
use commonfabric_core_server::{auth::Auth, http::serve_multi, protocol::Outcome};
use commonfabric_core_store::binding::Store;
use futures_util::future::join_all;
use serde_json::json;
use tokio::{net::TcpListener, sync::oneshot, time::timeout};

use socket::*;

#[cfg(target_os = "macos")]
fn threads() -> usize {
    let output = std::process::Command::new("/bin/ps")
        .args(["-M", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .skip(1)
        .count()
}

#[cfg(target_os = "linux")]
fn threads() -> usize {
    fs::read_dir("/proc/self/task")
        .unwrap()
        .map(Result::unwrap)
        .count()
}

fn resources(root: &Path, spaces: usize) -> (usize, usize) {
    let tasks = threads();
    let path = if cfg!(target_os = "macos") {
        "/dev/fd"
    } else {
        "/proc/self/fd"
    };
    // Exclude the directory descriptor opened for this measurement.
    let fds = fs::read_dir(path).unwrap().map(Result::unwrap).count() - 1;
    let databases = open_files(root).len();
    println!("{spaces} spaces: {tasks} OS threads, {fds} FDs, {databases} open databases");
    assert_eq!(databases, spaces);
    assert!(tasks > 0 && fds >= 3 + spaces * 2);
    (tasks, fds)
}

fn install(root: &Path, hot: bool) -> PlanHash {
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
        Prediction::ConfirmedOnly;
    if hot {
        // Only fuel exhaustion can leave this loop. The handler cannot
        // reach its create instruction or produce an accepted outcome.
        plan.functions[1].body.instructions.insert(
            0,
            fixture::instruction(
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
            ),
        );
    }
    let hash = executable_hash(&plan).unwrap();
    fs::write(
        root.join(format!("{}.plan", hex(&hash.0))),
        encode_executable(&plan).unwrap(),
    )
    .unwrap();
    hash
}

struct Neighbor {
    space: u8,
    socket: Socket,
    samples: [Vec<Duration>; 2],
}

async fn rounds(peers: &mut [Neighbor], hash: PlanHash, arm: usize, count: usize) {
    for _ in 0..count {
        // Match each neighbor's position across arms. A stride coprime
        // to 92 visits every position and spreads even short debug runs
        // across the burst.
        let offset = (9 * peers[0].samples[arm].len()) % peers.len();
        let (head, tail) = peers.split_at_mut(offset);
        join_all(tail.iter_mut().chain(head).map(|peer| async move {
            let id = (peer.samples[arm].len() * 2 + arm).to_le_bytes();
            let start = Instant::now();
            send_event(&mut peer.socket, peer.space, hash, &id).await;
            let reply = outcome(&mut peer.socket, &id).await;
            peer.samples[arm].push(start.elapsed());
            assert!(matches!(reply, Outcome::Committed { .. }), "{reply:?}");
        }))
        .await;
    }
}

struct Flood {
    socket: Socket,
    hash: PlanHash,
    sent: u64,
    received: u64,
}

impl Flood {
    async fn send(&mut self) {
        self.sent += 1;
        send_event(&mut self.socket, 0, self.hash, &self.sent.to_le_bytes()).await;
    }

    async fn receive(&mut self) {
        let id = (self.received + 1).to_le_bytes();
        let reply = outcome(&mut self.socket, &id).await;
        assert!(matches!(reply, Outcome::Refused { .. }), "{reply:?}");
        self.received += 1;
    }

    async fn loaded(&mut self, peers: &mut [Neighbor], hash: PlanHash, count: usize) {
        // Keep a successor queued even while the previous reply is in flight.
        self.send().await;
        self.send().await;
        self.receive().await;
        self.send().await;
        let run = rounds(peers, hash, 1, count);
        tokio::pin!(run);
        loop {
            tokio::select! {
                () = &mut run => break,
                () = self.receive() => self.send().await,
            }
        }
        while self.received < self.sent {
            self.receive().await;
        }
    }
}

fn p95(mut times: Vec<Duration>) -> f64 {
    times.sort_unstable();
    times[(times.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1000.0
}

async fn measure(peers: &mut [Neighbor], hash: PlanHash, flood: &mut Flood) -> f64 {
    assert_eq!(peers.len(), 92);
    let (blocks, size) = if cfg!(debug_assertions) {
        (2, 10)
    } else {
        (10, 30)
    };
    rounds(peers, hash, 0, 1).await;
    flood.loaded(peers, hash, 1).await;
    for _ in 0..blocks {
        rounds(peers, hash, 0, size).await;
        flood.loaded(peers, hash, size).await;
    }
    let mut worst = (0.0, 0, 0.0, 0.0);
    let mut pooled = [vec![], vec![]];
    for peer in peers {
        let [idle, busy] = [0, 1].map(|arm| {
            let samples = &peer.samples[arm][1..];
            assert_eq!(samples.len(), blocks * size);
            pooled[arm].extend_from_slice(samples);
            p95(samples.to_vec())
        });
        assert!(busy > 0.0 && idle > 0.0);
        if busy / idle > worst.0 {
            worst = (busy / idle, peer.space, idle, busy);
        }
    }
    let [idle, busy] = pooled.map(p95);
    println!(
        "T-SERVER-2 live: {} samples per neighbor per arm, {} full-fuel events, pooled p95 {idle:.3} -> {busy:.3} ms, worst {:.3}x at space {} ({:.3} -> {:.3} ms)",
        blocks * size,
        flood.received,
        worst.0,
        worst.1,
        worst.2,
        worst.3
    );
    worst.0
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn live_socket_fairness_and_process_bounds() {
    timeout(Duration::from_secs(1200), exercise())
        .await
        .expect("Live socket test stalled");
}

async fn exercise() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let public = root.join("public");
    fs::create_dir(&public).unwrap();
    let hash = install(&root, false);
    let hot = install(&root, true);
    let spaces = (0..100)
        .map(|n| {
            json!({
                "space_id":hex(&[n;32]),
                "sqlite_path":root.join(format!("{n}.sqlite")),
                "plan_hash":hex(if n == 0 { &hot.0 } else { &hash.0 })
            })
        })
        .collect::<Vec<_>>();
    let config = serde_json::from_value(json!({
        "spaces": spaces, "plans_dir": root, "workers": 4, "readers": 2, "sync_workers": 8,
        "idle_ms": 0, "limits": {"max_batch_events": 1, "events_per_principal_instance_per_second": 10000}
    })).unwrap();
    let auth = Auth::new(
        key(99).verifying_key(),
        [key(1).verifying_key()],
        0,
        LIMIT,
        128,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel();
    let server = tokio::spawn(serve_multi(listener, public, auth, config, async {
        let _ = done.await;
    }));
    assert_eq!(
        get(addr, &format!("/spaces/{}/health", hex(&[100; 32])))
            .await
            .0,
        404
    );
    let baseline = resources(&root, 0);
    let mut flood = Flood {
        socket: connect(addr, 0, hot, 1, true).await.0,
        hash: hot,
        sent: 0,
        received: 0,
    };
    let one = resources(&root, 1);
    assert!(one.0 <= baseline.0 + 8 && one.1 <= baseline.1 + 16);
    let mut peers = Vec::new();
    let mut worst = 0.0;
    for count in [93, 100] {
        peers.extend(
            join_all(((peers.len() + 1) as u8..count).map(|space| async move {
                Neighbor {
                    space,
                    socket: connect(addr, space, hash, 1, true).await.0,
                    samples: Default::default(),
                }
            }))
            .await,
        );
        if count == 93 {
            worst = measure(&mut peers, hash, &mut flood).await;
        } else {
            rounds(&mut peers, hash, 0, 1).await;
        }
        let (tasks, fds) = resources(&root, count.into());
        assert!(tasks <= one.0 + 8);
        assert!(fds <= baseline.1 + 16 * usize::from(count) + 4);
    }
    let batches = flood.received;
    drop(flood);
    drop(peers);
    // Parking releases the writer lock after the last SQLite handle.
    for n in 0..100 {
        fs::File::open(root.join(format!("{n}.sqlite-lock")))
            .unwrap()
            .lock()
            .unwrap();
    }
    let parked = resources(&root, 0);
    assert!(parked.1 <= baseline.1 + 4);
    assert!(parked.0 <= one.0 + 8);
    stop.send(()).unwrap();
    server.await.unwrap().unwrap();
    let store = Store::open(root.join("0.sqlite")).unwrap();
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|s| Ok(s.image_positions()?.batch))
            .unwrap(),
        batches
    );
    store.park().unwrap();
    if !cfg!(debug_assertions) {
        assert!(worst <= 2.0, "per-neighbor p95 ratio {worst}");
    }
}
