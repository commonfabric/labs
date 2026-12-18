//! The SQLite VFS is process-wide. Hold the writer inside a real WAL sync
//! to check both batching and the point at which callers can proceed.
#![cfg(not(target_arch = "wasm32"))]

use std::{
    sync::{Mutex, mpsc},
    task::{Context, Waker},
};

use harness_store as store;
use store::{Store, StoreOptions};

#[path = "support/events.rs"]
mod events;
#[path = "support/sqlite.rs"]
mod sqlite;

static GATE: Mutex<Option<mpsc::Sender<mpsc::Sender<()>>>> = Mutex::new(None);

fn synced() -> std::io::Result<()> {
    let gate = GATE.lock().unwrap().clone();
    if let Some(gate) = gate {
        let (release, wait) = mpsc::channel();
        if gate.send(release).is_ok() {
            let _ = wait.recv();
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
    let first = arrived.recv().unwrap();
    let mut waits = Vec::new();
    for session in &sessions {
        store.record(session, vec![events::message(100)]).unwrap();
        waits.push(Box::pin(store.sync()));
    }
    sqlite::take();
    drop(first);
    let batch = arrived.recv().unwrap();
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
