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

fn scheduled_store(path: &Path) -> super::Store {
    use serde_json::json;
    let plan = json!({
        "tables":{"messages":{"fields":{"text":"string"},"read":"all","write":"writer"}},
        "events":{"send":[
            {"op":"put","table":"messages","key":{"$":"eventId"},"fields":{"text":{"$":"arg","name":"text"}}},
            {"op":"schedule","sink":"loopback","site":"ab".repeat(32),"payload":{"$":"arg","name":"text"}}
        ]},
        "view":{"$":"rows","table":"messages"}
    });
    let program = super::Program::load(plan, false, false).unwrap();
    let mut store = super::Store::open(path, [("scheduled".into(), program)].into()).unwrap();
    store.configure_effects(Some(std::sync::Arc::new(scheduled_fixture())));
    store
}

fn scheduled_fixture() -> crate::effects::Fixture {
    crate::effects::Fixture::parse(
        r#"{"endpoint":"127.0.0.1:1","idempotent":true,"pause_scheduled":true}"#,
    )
    .unwrap()
}

fn scheduled_admission(token: &str) -> crate::sequencer::Admission {
    crate::sequencer::Admission {
        fence: None,
        incoming: None,
        attachments: None,
        token: Some(token.to_owned()),
        event: crate::Event {
            id: uuid::Uuid::from_u128(13),
            workload: "scheduled".into(),
            action: "send".into(),
            args: serde_json::json!({"text":"fixture"}),
            instance: None,
        },
        reply: tokio::sync::oneshot::channel().0,
    }
}

#[test]
fn child_with_scheduled_fault() {
    let Some(path) = std::env::var_os("CF_ROW_SCHEDULED_TEST_FILE") else {
        return;
    };
    let token = std::env::var("CF_ROW_SCHEDULED_TEST_TOKEN").unwrap();
    let mut store = scheduled_store(Path::new(&path));
    let fixture = scheduled_fixture();
    store
        .submit(&[scheduled_admission(&token)])
        .unwrap()
        .remove(0)
        .unwrap();
    let claim = store
        .reserve_scheduled(&fixture, crate::effects::now())
        .unwrap()
        .unwrap();
    store
        .record_effect(
            &fixture,
            &claim.id,
            commonfabric_core_store::effects::Outcome::Text("terminal".into()),
        )
        .unwrap();
    store.finish_effect(&claim.id).unwrap();
    panic!("the requested fault point was not reached");
}

#[test]
fn scheduled_effect_recovers_each_durable_boundary_without_reapplying_handler() {
    use commonfabric_core_store::effects::{Dispatch, Outcome};
    let phases = [
        ("effect_staged", 0, 0, 0, 0),
        ("durable", 1, 0, 0, 0),
        ("effect-reserved", 1, 1, 0, 0),
        ("effect-reservation-journal", 1, 1, 0, 0),
        ("effect-egress", 1, 1, 1, 0),
        ("effect-egress-journal", 1, 1, 1, 0),
        ("effect-before-finish", 1, 1, 1, 0),
        ("effect-finished", 1, 1, 1, 1),
    ];
    for (fault, outbox, reserved, egress, delivered) in phases {
        let directory = TempDirectory::new();
        let path = directory.0.join("scheduled.sqlite");
        let ready = directory.0.join("ready");
        let (_, token) = scheduled_store(&path).register().unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "store::crash_tests::child_with_scheduled_fault"])
            .env("CF_ROW_SCHEDULED_TEST_FILE", &path)
            .env("CF_ROW_SCHEDULED_TEST_TOKEN", &token)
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
        let mut store = scheduled_store(&path);
        let count = |store: &super::Store, table: &str| {
            store
                .db
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap()
        };
        assert_eq!(count(&store, "crr_outbox"), outbox, "{fault}");
        assert_eq!(count(&store, "crr_scheduled_effect"), outbox, "{fault}");
        assert_eq!(count(&store, "rows"), outbox, "{fault}");
        assert_eq!(count(&store, "receipts"), outbox, "{fault}");
        assert_eq!(count(&store, "crr_effect_attempt"), reserved, "{fault}");
        assert_eq!(count(&store, "crr_effect_egress"), egress, "{fault}");
        assert_eq!(count(&store, "crr_effect_response"), delivered, "{fault}");
        let turn = store
            .submit(&[scheduled_admission(&token)])
            .unwrap()
            .remove(0)
            .unwrap();
        assert_eq!(count(&store, "rows"), 1);
        assert_eq!(count(&store, "crr_outbox"), 1);
        let fixture = scheduled_fixture();
        let expected_id = turn.reply["effectId"].as_str().unwrap();
        if let Some(claim) = store
            .reserve_scheduled(&fixture, crate::effects::now())
            .unwrap()
        {
            assert_eq!(claim.id, expected_id);
            match claim.outcome {
                Dispatch::Send(attempt) => {
                    assert_eq!(egress, 0, "{fault}");
                    assert_eq!(attempt.key(), expected_id);
                    store
                        .record_effect(&fixture, expected_id, Outcome::Text("terminal".into()))
                        .unwrap();
                }
                Dispatch::Finish { .. } => assert_eq!(egress, 1, "{fault}"),
                Dispatch::Refused => panic!("Unexpected scheduled refusal at {fault}"),
            }
            store.finish_effect(expected_id).unwrap();
        } else {
            assert_eq!(delivered, 1, "{fault}");
        }
        assert_eq!(count(&store, "crr_effect_response"), 1);
    }
}

fn random_fixture(path: &Path) -> super::Store {
    let plan = serde_json::json!({
        "tables":{"draws":{"fields":{"value":"integer"},"read":"all","write":"writer"}},
        "events":{"draw":[
            {"op":"capture","value":{"$":"random"}},
            {"op":"put","table":"draws","key":{"$":"arg","name":"key"},"fields":{"value":
                {"$":"numberMath","method":"floor","args":[{"$":"numberMath","method":"mul","args":[{"$":"local","slot":0},65536]}]}
            }}
        ]},
        "view":{"$":"rows","table":"draws"}
    });
    let program = super::Program::load(plan, false, false).unwrap();
    super::Store::open(path, [("sampling".into(), program)].into()).unwrap()
}

fn random_admission(token: &str, key: &str) -> crate::sequencer::Admission {
    let mut admission = scheduled_admission(token);
    admission.event.workload = "sampling".into();
    admission.event.action = "draw".into();
    admission.event.args = serde_json::json!({"key":key});
    admission
}

#[test]
fn child_with_random_seed_fault() {
    let Some(path) = std::env::var_os("CF_ROW_RANDOM_TEST_FILE") else {
        return;
    };
    let token = std::env::var("CF_ROW_RANDOM_TEST_TOKEN").unwrap();
    random_fixture(Path::new(&path))
        .submit(&[random_admission(&token, "first")])
        .unwrap()
        .remove(0)
        .unwrap();
    panic!("the requested seed fault point was not reached");
}

#[test]
fn admits_one_seed_even_after_a_crash_before_commit() {
    use rusqlite::Connection;
    use serde_json::json;

    let dir = TempDirectory::new();
    let path = dir.0.join("random.sqlite");
    let ready = dir.0.join("ready");
    let (actor, token) = random_fixture(&path).register().unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "store::crash_tests::child_with_random_seed_fault",
        ])
        .env("CF_ROW_RANDOM_TEST_FILE", &path)
        .env("CF_ROW_RANDOM_TEST_TOKEN", &token)
        .env("CF_ROW_TEST_FAULT", "admitted-random-seed")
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
    assert!(
        ready.exists(),
        "the seed durability fault point was not reached"
    );

    let journal = Connection::open(dir.0.join("random.sqlite.restore.sqlite")).unwrap();
    let read_seed = || -> [u8; 8] {
        journal
            .query_row("SELECT seed FROM admitted_random_seeds", [], |r| r.get(0))
            .unwrap()
    };
    let seed = read_seed();
    let mut store = random_fixture(&path);
    let (receipts, rows): (i64, i64) = store
        .db
        .query_row(
            "SELECT (SELECT count(*) FROM receipts),(SELECT count(*) FROM row_values)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((receipts, rows), (0, 0));

    let attempt = |store: &mut super::Store, key| {
        store
            .submit(&[random_admission(&token, key)])
            .unwrap()
            .remove(0)
    };
    assert_eq!(
        attempt(&mut store, "changed")
            .err()
            .unwrap()
            .status
            .as_u16(),
        409
    );
    let accepted = attempt(&mut store, "first").unwrap();
    assert_eq!(accepted.status, 200);
    assert_eq!(read_seed(), seed);
    assert_eq!(attempt(&mut store, "first").unwrap().reply, accepted.reply);

    let expected = commonfabric_core_engine::evaluate(json!({
        "op":"event","plan":store.programs["sampling"].plan,
        "actor":{"role":"writer","id":actor},"event":"draw","args":{"key":"first"},
        "randomSeed":format!("{:016x}",u64::from_be_bytes(seed))
    }));
    assert_eq!(expected["ok"], true, "{expected}");
    let actual = store.read("sampling", actor.as_str(), None).unwrap();
    assert_eq!(actual.reply["view"], expected["view"]);
    assert_eq!(
        journal
            .query_row("SELECT count(*) FROM admitted_random_seeds", [], |r| r
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}
