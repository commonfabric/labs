//! The VFS is process-wide, so the budget has its own test process.
#![cfg(not(target_arch = "wasm32"))]

use harness_store as store;
use store::{Store, StoreOptions};
#[path = "support/events.rs"]
mod events;
#[path = "support/sqlite.rs"]
mod sqlite;
use events::*;

#[tokio::test]
async fn t_htest_3_one_hundred_steps_fit_the_write_budget() {
    sqlite::install(None);
    let root = work_root();
    let store = Store::open(root.path(), StoreOptions::default()).unwrap();
    let session = opened(&store, "growth").await;
    sqlite::checkpoint(root.path());
    sqlite::take();
    let mut bytes = 0;
    for _ in 0..100 {
        for event in [message(4096), outcome(10 * 1024)] {
            let recorded = store.record(&session, vec![event]).unwrap();
            store.sync().await.unwrap();
            bytes += serde_json::to_vec(&recorded[0]).unwrap().len() as u64;
        }
    }
    drop(store);
    sqlite::checkpoint(root.path());
    let counts = sqlite::take();
    assert!(counts.wal > 0 && counts.database > 0);
    assert!(counts.syncs >= 200);
    let written = counts.written();
    println!(
        "{} WAL + {} DB = {written} bytes for {bytes} event bytes",
        counts.wal, counts.database
    );
    assert!(written <= 4 * bytes);
    let store = Store::open(root.path(), StoreOptions::default()).unwrap();
    assert_eq!(store.events(&session, 1, 201).unwrap().len(), 200);
    assert_eq!(sqlite::take().rows, 200);
}
