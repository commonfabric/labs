//! Kill a child with the real store open at each side of its durability boundaries.

use std::{
    path::Path,
    process::{Command, Stdio},
    sync::Mutex,
    time::{Duration, Instant},
};

use super::batch_tests::{TempDirectory, durable_state, filing, open, prime, run_queue};
use crate::Subscribers;

pub(super) fn point(name: &str) {
    if std::env::var("CF_ROW_TEST_FAULT").as_deref() != Ok(name) {
        return;
    }
    std::fs::write(std::env::var_os("CF_ROW_TEST_READY").unwrap(), name).unwrap();
    loop {
        std::thread::park();
    }
}

#[test]
fn child_with_fault() {
    let Some(path) = std::env::var_os("CF_ROW_TEST_FILE") else {
        return;
    };
    let store = Mutex::new(open(Path::new(&path)));
    let _ = run_queue(&store, &Subscribers::default(), std::iter::once(filing(2)));
    panic!("the requested fault point was not reached");
}

#[test]
fn killed_writer_never_reuses_a_reservation_or_publishes_a_partial_batch() {
    for fault in [
        "primary-reservation",
        "journal-reservation",
        "assigned",
        "patched",
        "receipt",
        "batch-log",
        "durable",
    ] {
        let dir = TempDirectory::new();
        let path = dir.0.join("fault.sqlite");
        let ready = dir.0.join("ready");
        let subscribers = Subscribers::default();
        let store = Mutex::new(prime(&path));
        assert!(run_queue(&store, &subscribers, std::iter::once(filing(1)))[0].is_ok());
        let baseline = durable_state(&path);
        drop(store);
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "store::crash_tests::child_with_fault"])
            .env("CF_ROW_TEST_FILE", &path)
            .env("CF_ROW_TEST_FAULT", fault)
            .env("CF_ROW_TEST_READY", &ready)
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready.exists() && Instant::now() < deadline && child.try_wait().unwrap().is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = child.kill();
        child.wait().unwrap();
        assert!(ready.exists(), "fault point {fault} was not reached");
        let reader = rusqlite::Connection::open(&path).unwrap();
        let reserved: [u8; 8] = reader
            .query_row("SELECT reserved FROM writer_meta", [], |r| r.get(0))
            .unwrap();
        drop(reader);
        let reopened = Mutex::new(open(&path));
        let recovered = durable_state(&path);
        if fault == "durable" {
            assert_eq!(recovered["revision"], 2);
        } else {
            assert_eq!(recovered, baseline, "half-committed event at {fault}");
        }
        assert!(run_queue(&reopened, &subscribers, std::iter::once(filing(2)))[0].is_ok());
        assert!(run_queue(&reopened, &subscribers, std::iter::once(filing(3)))[0].is_ok());
        let store = reopened.lock().unwrap();
        let last: [u8; 8] = store
            .db
            .query_row("SELECT max(ingress) FROM receipts", [], |r| r.get(0))
            .unwrap();
        assert!(last > reserved, "ingress reused after {fault}");
        assert_eq!(durable_state(&path)["revision"], 3);
    }
}
