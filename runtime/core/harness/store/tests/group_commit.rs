//! The SQLite VFS is process-wide. Hold the writer inside a real WAL sync
//! to check both batching and the point at which callers can proceed.
#![cfg(not(target_arch = "wasm32"))]

use std::{
    sync::{Mutex, mpsc},
    task::{Context, Waker},
    time::Duration,
};

use harness_store as store;
use store::{Store, StoreOptions};

#[path = "support/events.rs"]
mod events;
#[path = "support/sqlite.rs"]
mod sqlite;

static GATE: Mutex<Option<mpsc::Sender<mpsc::Sender<()>>>> = Mutex::new(None);
const GATE_TIMEOUT: Duration = Duration::from_secs(10);

fn synced() -> std::io::Result<()> {
    let gate = GATE.lock().unwrap().clone();
    if let Some(gate) = gate {
        let (release, wait) = mpsc::channel();
        // Dropping the sender releases the writer. Report a timeout through
        // SQLite's sync callback, which cannot unwind.
        if gate.send(release).is_ok()
            && wait.recv_timeout(GATE_TIMEOUT) == Err(mpsc::RecvTimeoutError::Timeout)
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "the test did not release the WAL sync gate",
            ));
        }
    }
    Ok(())
}

#[tokio::test]
async fn agent_46_waiting_sessions_share_one_wal_sync_and_all_wait_for_it() {
    sqlite::install(Some(synced));
    let root = events::work_root();
    let store = Store::open(root.path(), StoreOptions::default()).unwrap();
    let mut sessions = Vec::new();
    for i in 0..100 {
        sessions.push(events::opened(&store, &format!("session-{i}")).await);
    }
    sqlite::checkpoint(root.path());
    // Warm the WAL so its header sync is outside the measurement.
    store
        .record(&sessions[0], vec![events::message(10)])
        .unwrap();
    store.sync().await.unwrap();

    let (gate, arrived) = mpsc::channel();
    *GATE.lock().unwrap() = Some(gate);
    store
        .record(&sessions[0], vec![events::outcome(10)])
        .unwrap();
    let first = arrived
        .recv_timeout(GATE_TIMEOUT)
        .expect("writer did not reach the first WAL sync");
    let mut waits = std::thread::scope(|scope| {
        let writers: Vec<_> = sessions
            .chunks(10)
            .map(|group| {
                scope.spawn(|| {
                    group
                        .iter()
                        .map(|session| {
                            store.record(session, vec![events::message(100)]).unwrap();
                            Box::pin(store.sync())
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        writers
            .into_iter()
            .flat_map(|writer| writer.join().unwrap())
            .collect::<Vec<_>>()
    });
    sqlite::take();
    drop(first);
    let batch = arrived
        .recv_timeout(GATE_TIMEOUT)
        .expect("writer did not reach the batched WAL sync after the first was released");
    let before = store.commits();
    for wait in &mut waits {
        assert!(
            wait.as_mut()
                .poll(&mut Context::from_waker(Waker::noop()))
                .is_pending()
        );
    }
    *GATE.lock().unwrap() = None;
    drop(batch);
    for wait in waits {
        wait.await.unwrap();
    }
    assert_eq!(store.commits() - before, 1);
    let counts = sqlite::take();
    assert_eq!(counts.syncs, 1);
    assert!(counts.written() > 0);
}
