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
    let _ = run_queue(
        &store,
        &Subscribers::default(),
        [filing(2), filing(3)].into_iter(),
    );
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
            assert_eq!(recovered["revision"], 3);
            assert_eq!(recovered["receipts"].as_array().unwrap().len(), 3);
            assert_eq!(
                recovered["rows"].as_array().unwrap().len(),
                baseline["rows"].as_array().unwrap().len() + 2
            );
        } else {
            assert_eq!(recovered, baseline, "half-committed event at {fault}");
        }
        let turns = run_queue(
            &reopened,
            &subscribers,
            [filing(2), filing(3), filing(4)].into_iter(),
        );
        assert!(
            turns
                .iter()
                .all(|result| result.as_ref().unwrap().status == 200)
        );
        let store = reopened.lock().unwrap();
        let first_new = if fault == "durable" { 4 } else { 2 };
        for number in first_new..=4 {
            let assigned: [u8; 8] = store
                .db
                .query_row(
                    "SELECT ingress FROM receipts WHERE event_id = ?",
                    [filing(number).id.to_string()],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(
                assigned > reserved,
                "filing {number} reused ingress after {fault}"
            );
        }
        assert_eq!(durable_state(&path)["revision"], 4);
    }
}
