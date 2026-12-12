#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

//! Exercises admission and recovery against file-backed stores, including
//! abrupt process exits between reservation, recording, and acknowledgment.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    num::NonZeroU64,
    path::Path,
    process,
};

use commonfabric_core_store::{
    binding::{Error, Store, Work},
    events::{
        Admission, AdmissionConfig, AdmissionRefusal, AdmittedEvent, BatchId, EventAdmission,
        EventOutcome, EventTarget, PrincipalId, complete_internal, enqueue_internal,
        pending_internal, record_committed,
    },
};
use rusqlite::{Connection, params};

const PRINCIPAL: PrincipalId = PrincipalId([1; 32]);
const TARGET: EventTarget = EventTarget {
    instance: [2; 32],
    verb: 3,
    owning_row: None,
};

fn config(block_size: u64) -> AdmissionConfig {
    AdmissionConfig {
        block_size: NonZeroU64::new(block_size).unwrap(),
        retry_window_ms: 100,
        future_clock_skew_ms: 10,
    }
}

fn open(path: &Path, block_size: u64) -> EventAdmission<'static> {
    EventAdmission::open(Store::open(path).unwrap(), config(block_size)).unwrap()
}

fn submit(
    events: &mut EventAdmission<'_>,
    principal: PrincipalId,
    target: EventTarget,
    key: Option<&[u8]>,
) -> Admission {
    events
        .admit(principal, target, key.map(<[u8]>::to_vec), 1000, 1000)
        .unwrap()
}

fn new_action(admission: Admission) -> AdmittedEvent {
    match admission {
        Admission::New(event) => event,
        other => panic!("Expected a fresh action, got {other:?}"),
    }
}

fn expect_redelivery(admission: Admission, expected_ingress: u64, expected_outcome: &[u8]) {
    match admission {
        Admission::Redelivery { ingress, outcome } => {
            assert_eq!(ingress, expected_ingress);
            assert_eq!(outcome, expected_outcome);
        }
        other => panic!("Expected a redelivery, got {other:?}"),
    }
}

fn commit(events: &mut EventAdmission<'_>, batch: BatchId, outcomes: &[EventOutcome<'_>]) {
    events
        .write_batch(batch, outcomes, |_| Ok(()))
        .unwrap()
        .confirm_batch_committed();
}

fn assert_no_reads(work: Work) {
    assert_eq!(
        (
            work.rows_read,
            work.pages_read,
            work.bytes_read,
            work.read_steps
        ),
        (0, 0, 0, 0),
        "{work:?}"
    );
}

fn assert_no_writes(work: Work) {
    assert_eq!(
        (
            work.rows_written,
            work.bytes_written,
            work.transactions,
            work.syncs
        ),
        (0, 0, 0, 0),
        "{work:?}"
    );
}

#[test]
fn t_data_2_retries_match_only_the_same_principal_and_full_target() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut events = open(&path, 8);
    let scopes = [
        (PRINCIPAL, TARGET),
        (PrincipalId([4; 32]), TARGET),
        (
            PRINCIPAL,
            EventTarget {
                instance: [5; 32],
                ..TARGET
            },
        ),
        (PRINCIPAL, EventTarget { verb: 6, ..TARGET }),
        (
            PRINCIPAL,
            EventTarget {
                owning_row: Some([7; 32]),
                ..TARGET
            },
        ),
    ];

    for (offset, (principal, target)) in scopes.into_iter().enumerate() {
        let outcome = [u8::try_from(offset).unwrap()];
        let ingress = offset as u64 + 1;
        // A present, empty key is a valid key.
        let event = new_action(submit(&mut events, principal, target, Some(b"")));
        assert_eq!(event.ingress(), ingress);
        assert!(matches!(
            submit(&mut events, principal, target, Some(b"")),
            Admission::InFlight { ingress: actual } if actual == ingress
        ));
        commit(
            &mut events,
            1,
            &[EventOutcome {
                event: &event,
                outcome: &outcome,
            }],
        );
        expect_redelivery(
            submit(&mut events, principal, target, Some(b"")),
            ingress,
            &outcome,
        );
    }

    drop(events);
    let mut events = open(&path, 8);
    for (offset, (principal, target)) in scopes.into_iter().enumerate() {
        expect_redelivery(
            submit(&mut events, principal, target, Some(b"")),
            offset as u64 + 1,
            &[u8::try_from(offset).unwrap()],
        );
    }
    let another_row = EventTarget {
        owning_row: Some([8; 32]),
        ..TARGET
    };
    assert_eq!(
        new_action(submit(&mut events, PRINCIPAL, another_row, Some(b""))).ingress(),
        9
    );
}

#[test]
fn identical_unkeyed_events_are_separate_actions_across_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut events = open(&path, 4);

    let first = new_action(submit(&mut events, PRINCIPAL, TARGET, None));
    let second = new_action(submit(&mut events, PRINCIPAL, TARGET, None));
    assert_eq!((first.ingress(), second.ingress()), (1, 2));
    commit(
        &mut events,
        1,
        &[
            EventOutcome {
                event: &first,
                outcome: b"same",
            },
            EventOutcome {
                event: &second,
                outcome: b"same",
            },
        ],
    );

    drop(events);
    let mut events = open(&path, 4);
    let third = new_action(submit(&mut events, PRINCIPAL, TARGET, None));
    assert_eq!(third.ingress(), 5);
    commit(
        &mut events,
        2,
        &[EventOutcome {
            event: &third,
            outcome: b"same",
        }],
    );
    let connection = Connection::open(&path).unwrap();
    let count: u64 = connection
        .query_row(
            "SELECT count(*) FROM events WHERE retry_key IS NULL",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 3);
}

#[test]
fn retry_window_refuses_outliers_without_work_and_keeps_admission_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut events = open(&path, 4);
    events.store().take_work();

    for (created, now) in [
        (899, 1000),
        (1011, 1000),
        (i64::MIN, i64::MAX),
        (i64::MAX, i64::MIN),
    ] {
        let refused = events
            .admit(PRINCIPAL, TARGET, Some(vec![4]), created, now)
            .unwrap();
        assert!(matches!(
            refused,
            Admission::Refused(AdmissionRefusal::OutsideRetryWindow)
        ));
        let work = events.store().take_work();
        assert_no_reads(work);
        assert_no_writes(work);
    }

    let ahead = new_action(
        events
            .admit(PRINCIPAL, TARGET, Some(vec![4]), 1010, 1000)
            .unwrap(),
    );
    let behind = new_action(events.admit(PRINCIPAL, TARGET, None, 900, 1000).unwrap());
    assert_eq!((ahead.ingress(), behind.ingress()), (1, 2));
    commit(
        &mut events,
        1,
        &[EventOutcome {
            event: &ahead,
            outcome: b"ok",
        }],
    );
    drop(events);

    let mut events = open(&path, 4);
    events.store().take_work();
    let stale = events
        .admit(PRINCIPAL, TARGET, Some(vec![4]), 1010, 1111)
        .unwrap();
    assert!(matches!(
        stale,
        Admission::Refused(AdmissionRefusal::OutsideRetryWindow)
    ));
    let work = events.store().take_work();
    assert_no_reads(work);
    assert_no_writes(work);
    expect_redelivery(
        events
            .admit(PRINCIPAL, TARGET, Some(vec![4]), 1010, 1110)
            .unwrap(),
        1,
        b"ok",
    );
}

#[test]
fn reservation_syncs_once_per_block_and_intervening_admissions_do_no_io() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut events = open(&path, 4);
    events.store().take_work();

    for expected in 1..=6 {
        let event = new_action(submit(&mut events, PRINCIPAL, TARGET, None));
        assert_eq!(event.ingress(), expected);
        let work = events.store().take_work();
        if expected == 1 || expected == 5 {
            assert_eq!(
                (work.rows_written, work.transactions, work.syncs),
                (1, 1, 1),
                "{work:?}"
            );
            assert_eq!(work.read_steps, 0, "{work:?}");
        } else {
            assert_no_reads(work);
            assert_no_writes(work);
        }
    }

    drop(events);
    let mut events = open(&path, 1);
    events.store().take_work();
    for expected in [9, 10] {
        assert_eq!(
            new_action(submit(&mut events, PRINCIPAL, TARGET, None)).ingress(),
            expected
        );
        let work = events.store().take_work();
        assert_eq!((work.rows_written, work.transactions), (1, 1), "{work:?}");
        if expected == 9 {
            // The first write after a close can also sync SQLite's WAL header.
            assert!((1..=2).contains(&work.syncs), "{work:?}");
        } else {
            assert_eq!(work.syncs, 1, "{work:?}");
        }
        assert_eq!(work.read_steps, 0, "{work:?}");
    }
}

#[test]
fn admission_seeks_once_for_an_unseen_key_and_never_for_a_seen_or_absent_key() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut events = open(&path, 8);
    let original = new_action(submit(&mut events, PRINCIPAL, TARGET, Some(b"durable")));
    commit(
        &mut events,
        1,
        &[EventOutcome {
            event: &original,
            outcome: b"",
        }],
    );
    drop(events);

    let mut events = open(&path, 8);
    assert_eq!(
        new_action(submit(&mut events, PRINCIPAL, TARGET, None)).ingress(),
        9
    );
    events.store().take_work();

    let unkeyed = new_action(submit(&mut events, PRINCIPAL, TARGET, None));
    assert_eq!(unkeyed.ingress(), 10);
    assert_no_reads(events.store().take_work());

    let fresh = new_action(submit(&mut events, PRINCIPAL, TARGET, Some(b"new")));
    assert_eq!(fresh.ingress(), 11);
    let miss = events.store().take_work();
    assert_eq!((miss.rows_read, miss.read_sorts), (0, 0), "{miss:?}");
    assert!(miss.read_steps > 0, "{miss:?}");
    assert_no_writes(miss);

    assert!(matches!(
        submit(&mut events, PRINCIPAL, TARGET, Some(b"new")),
        Admission::InFlight { ingress: 11 }
    ));
    assert_no_reads(events.store().take_work());

    expect_redelivery(
        submit(&mut events, PRINCIPAL, TARGET, Some(b"durable")),
        1,
        b"",
    );
    let hit = events.store().take_work();
    assert_eq!((hit.rows_read, hit.read_sorts), (1, 0), "{hit:?}");
    assert!(hit.read_steps > 0, "{hit:?}");
    assert_no_writes(hit);

    expect_redelivery(
        submit(&mut events, PRINCIPAL, TARGET, Some(b"durable")),
        1,
        b"",
    );
    assert_no_reads(events.store().take_work());
    assert_eq!(
        new_action(submit(&mut events, PRINCIPAL, TARGET, None)).ingress(),
        12
    );
}

fn ingress_bound(connection: &Connection) -> u64 {
    let bytes: Vec<u8> = connection
        .query_row("SELECT v FROM meta WHERE k = 'ingress_bound'", [], |row| {
            row.get(0)
        })
        .unwrap();
    u64::from_le_bytes(bytes.try_into().unwrap())
}

#[test]
fn a_failed_journal_hook_burns_the_block_before_a_later_admission() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let store = Store::open(&path).unwrap();
    let inspect = Connection::open(&path).unwrap();
    let mut journaled = Vec::new();
    let mut events = EventAdmission::open_with_restore_journal(store, config(4), 0, |bound| {
        assert_eq!(ingress_bound(&inspect), bound);
        journaled.push(bound);
        if bound == 4 {
            return Err(Error::Format("Injected journal failure"));
        }
        Ok(())
    })
    .unwrap();
    events.store().take_work();

    let result = events.admit(PRINCIPAL, TARGET, Some(vec![1]), 1000, 1000);
    assert!(matches!(
        result,
        Err(Error::Format("Injected journal failure"))
    ));
    let failed = events.store().take_work();
    assert_eq!((failed.transactions, failed.syncs), (1, 1), "{failed:?}");
    assert_eq!(ingress_bound(&inspect), 4);

    let event = new_action(submit(&mut events, PRINCIPAL, TARGET, Some(&[1])));
    assert_eq!(event.ingress(), 5);
    assert_eq!(events.store().take_work().read_steps, 0);
    drop(events);
    assert_eq!(journaled, [4, 8]);

    let mut events = open(&path, 4);
    assert_eq!(
        new_action(submit(&mut events, PRINCIPAL, TARGET, Some(&[1]))).ingress(),
        9
    );
}

#[test]
fn restoring_an_older_file_resumes_above_the_journal_through_u64_exhaustion() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let store = Store::open(&path).unwrap();
    let inspect = Connection::open(&path).unwrap();
    let mut journaled = Vec::new();
    let mut events =
        EventAdmission::open_with_restore_journal(store, config(4), u64::MAX - 2, |bound| {
            assert_eq!(ingress_bound(&inspect), bound);
            journaled.push(bound);
            Ok(())
        })
        .unwrap();
    assert_eq!(ingress_bound(&inspect), u64::MAX - 2);

    let first = new_action(submit(&mut events, PRINCIPAL, TARGET, Some(b"first")));
    let last = new_action(submit(&mut events, PRINCIPAL, TARGET, Some(b"last")));
    assert_eq!((first.ingress(), last.ingress()), (u64::MAX - 1, u64::MAX));
    commit(
        &mut events,
        u64::MAX,
        &[
            EventOutcome {
                event: &first,
                outcome: b"first outcome",
            },
            EventOutcome {
                event: &last,
                outcome: b"last outcome",
            },
        ],
    );
    drop(events);
    assert_eq!(journaled, [u64::MAX]);

    let mut events = open(&path, 4);
    expect_redelivery(
        submit(&mut events, PRINCIPAL, TARGET, Some(b"last")),
        u64::MAX,
        b"last outcome",
    );
    events.store().take_work();
    assert!(matches!(
        events.admit(PRINCIPAL, TARGET, None, 1000, 1000),
        Err(Error::Format("Ingress identifiers are exhausted"))
    ));
    let work = events.store().take_work();
    assert_no_reads(work);
    assert_no_writes(work);
}

#[test]
fn internal_events_survive_reopen_in_unsigned_ingress_order_and_complete_once() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let store = Store::open(&path).unwrap();
    let boundary = i64::MAX as u64;
    let mut events =
        EventAdmission::open_with_restore_journal(store, config(4), boundary - 1, |_| Ok(()))
            .unwrap();

    let target = EventTarget {
        owning_row: Some([9; 32]),
        ..TARGET
    };
    let rule = events.reserve_internal(PRINCIPAL, target).unwrap();
    let cross_space = events.reserve_internal(PRINCIPAL, TARGET).unwrap();
    assert_eq!(
        (rule.ingress(), cross_space.ingress()),
        (boundary, boundary + 1)
    );
    events.store().take_work();
    events
        .write_batch(1, &[], |writer| {
            enqueue_internal(writer, &cross_space, None)?;
            enqueue_internal(writer, &rule, Some(1))
        })
        .unwrap()
        .confirm_batch_committed();
    let enqueued = events.store().take_work();
    assert_eq!(
        (enqueued.rows_written, enqueued.transactions, enqueued.syncs),
        (2, 1, 1),
        "{enqueued:?}"
    );
    drop(events);

    let mut events = open(&path, 4);
    let mut reader = events.store().reader().unwrap();
    let pending = reader.read(pending_internal).unwrap();
    assert_eq!(pending.len(), 2);
    assert_eq!(
        (&pending[0].event, pending[0].causing_batch),
        (&rule, Some(1))
    );
    assert_eq!(
        (&pending[1].event, pending[1].causing_batch),
        (&cross_space, None)
    );
    assert_eq!(pending[0].event.principal(), PRINCIPAL);
    assert_eq!(pending[0].event.target(), target);

    let repeated = events.write_batch(2, &[], |writer| {
        complete_internal(writer, pending[0].event.ingress(), 2, b"outcome")?;
        let _ = complete_internal(writer, pending[0].event.ingress(), 2, b"duplicate");
        Ok(())
    });
    assert!(matches!(repeated, Err(Error::WritePoisoned)));
    assert_eq!(reader.read(pending_internal).unwrap(), pending);
    drop(reader);
    drop(events);

    let mut events = open(&path, 4);
    events
        .write_batch(2, &[], |writer| {
            for event in &pending {
                complete_internal(writer, event.event.ingress(), 2, b"outcome")?;
            }
            Ok(())
        })
        .unwrap()
        .confirm_batch_committed();
    assert!(
        events
            .store()
            .reader()
            .unwrap()
            .read(pending_internal)
            .unwrap()
            .is_empty()
    );
    drop(events);

    let inspect = Connection::open(&path).unwrap();
    let mut rows = inspect
        .prepare("SELECT batch, outcome FROM events")
        .unwrap();
    let outcomes = rows
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(
        outcomes,
        [(2, b"outcome".to_vec()), (2, b"outcome".to_vec())]
    );
}

#[test]
fn rolled_back_outcomes_never_become_retry_cache_hits() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut events = open(&path, 4);
    let action = new_action(submit(&mut events, PRINCIPAL, TARGET, Some(b"key")));

    let outcomes = [
        EventOutcome {
            event: &action,
            outcome: b"aborted",
        },
        EventOutcome {
            event: &action,
            outcome: b"duplicate",
        },
    ];
    events.store().take_work();
    let result = events.write_batch(1, &outcomes, |_| Ok(()));
    assert!(matches!(result, Err(Error::Sqlite(_))));
    // The first event row reached SQLite before the second violated uniqueness.
    let work = events.store().take_work();
    assert_eq!((work.rows_written, work.transactions), (1, 0), "{work:?}");
    assert!(matches!(
        submit(&mut events, PRINCIPAL, TARGET, Some(b"key")),
        Admission::InFlight { ingress: 1 }
    ));

    drop(events);
    let mut events = open(&path, 4);
    let retry = new_action(submit(&mut events, PRINCIPAL, TARGET, Some(b"key")));
    assert_eq!(retry.ingress(), 5);
    commit(
        &mut events,
        1,
        &[EventOutcome {
            event: &retry,
            outcome: b"durable",
        }],
    );
    expect_redelivery(
        submit(&mut events, PRINCIPAL, TARGET, Some(b"key")),
        5,
        b"durable",
    );
}

#[test]
fn malformed_bound_and_event_fields_report_the_failed_decode() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let store = Store::open(&path).unwrap();
    let inspect = Connection::open(&path).unwrap();

    for (bound, expected) in [
        (
            rusqlite::types::Value::Blob(vec![0; 7]),
            "The ingress bound must contain eight bytes",
        ),
        (
            rusqlite::types::Value::Integer(1),
            "The ingress bound must be a BLOB",
        ),
    ] {
        inspect
            .execute(
                "INSERT OR REPLACE INTO meta VALUES ('ingress_bound', ?1)",
                [bound],
            )
            .unwrap();
        let result = EventAdmission::open(Store::open(&path).unwrap(), config(4));
        assert!(matches!(result, Err(Error::Format(message)) if message == expected));
    }

    let cases = [
        (
            "INSERT INTO events VALUES (0, zeroblob(32), zeroblob(36), NULL, NULL, NULL)",
            "The event ingress identifier must be nonzero",
        ),
        (
            "INSERT INTO events VALUES (1, zeroblob(31), zeroblob(36), NULL, NULL, NULL)",
            "The event principal must contain 32 bytes",
        ),
        (
            "INSERT INTO events VALUES (1, zeroblob(32), zeroblob(37), NULL, NULL, NULL)",
            "The event target must contain 36 or 68 bytes",
        ),
        (
            "INSERT INTO events VALUES (1, zeroblob(32), zeroblob(36), NULL, 'batch', NULL)",
            "The event batch must be an INTEGER or NULL",
        ),
        (
            "INSERT INTO events VALUES (1, zeroblob(32), zeroblob(36), x'00', NULL, NULL)",
            "A pending internal event must have a NULL retry key",
        ),
    ];
    let mut reader = store.reader().unwrap();
    for (sql, expected) in cases {
        inspect.execute(sql, []).unwrap();
        let result = reader.read(pending_internal);
        assert!(matches!(result, Err(Error::Format(message)) if message == expected));
        inspect.execute("DELETE FROM events", []).unwrap();
    }

    inspect
        .execute("DELETE FROM meta WHERE k = 'ingress_bound'", [])
        .unwrap();
    let mut events = EventAdmission::open(store, config(4)).unwrap();
    let target = [&TARGET.instance[..], &TARGET.verb.to_le_bytes()].concat();
    inspect
        .execute(
            "INSERT INTO events VALUES (1, ?1, ?2, x'01', 1, 'outcome')",
            params![PRINCIPAL.0, target],
        )
        .unwrap();
    let result = events.admit(PRINCIPAL, TARGET, Some(vec![1]), 1000, 1000);
    assert!(matches!(
        result,
        Err(Error::Format("The event outcome must be a BLOB"))
    ));
}

const CRASH_PATH: &str = "CF_STORE_EVENTS_CRASH_PATH";
const CRASH_POINT: &str = "CF_STORE_EVENTS_CRASH_POINT";
const CRASH_READY: &str = "At event admission crash point";

#[test]
fn crash_recovery_skips_reserved_ids_and_recovers_only_committed_outcomes() {
    for (point, bound, committed) in [
        ("before-reservation", 0, false),
        ("before-journal", 4, false),
        ("after-admission", 4, false),
        ("inside-batch", 4, false),
        ("before-confirmation", 4, true),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space.sqlite");
        let mut child = process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "events_crash_child", "--ignored"])
            .env(CRASH_PATH, &path)
            .env(CRASH_POINT, point)
            .stdin(process::Stdio::piped())
            .stdout(process::Stdio::piped())
            .spawn()
            .unwrap();
        let reached = BufReader::new(child.stdout.take().unwrap())
            .lines()
            .any(|line| line.unwrap().ends_with(CRASH_READY));
        if !reached {
            panic!("{point}: child exited early with {}", child.wait().unwrap());
        }
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success(), "{point}");

        let store = Store::open(&path).unwrap();
        let mut journaled = Vec::new();
        let journal_bound = if point == "before-journal" { 0 } else { bound };
        let mut events =
            EventAdmission::open_with_restore_journal(store, config(4), journal_bound, |bound| {
                journaled.push(bound);
                Ok(())
            })
            .unwrap();
        let redelivered = submit(&mut events, PRINCIPAL, TARGET, Some(b"key"));
        if committed {
            expect_redelivery(redelivered, 1, b"committed");
            assert_eq!(
                new_action(submit(&mut events, PRINCIPAL, TARGET, None)).ingress(),
                5
            );
        } else {
            assert_eq!(new_action(redelivered).ingress(), bound + 1, "{point}");
        }

        drop(events);
        if point == "before-journal" {
            assert_eq!(journaled, [4, 8]);
        } else {
            assert_eq!(journaled, [bound + 4]);
        }
    }
}

#[test]
#[ignore = "child entry point for the file-backed crash recovery test"]
fn events_crash_child() {
    let Ok(path) = std::env::var(CRASH_PATH) else {
        return;
    };
    let point = std::env::var(CRASH_POINT).unwrap();
    let store = Store::open(path).unwrap();
    let mut events = EventAdmission::open_with_restore_journal(store, config(4), 0, |_| {
        if point == "before-journal" {
            await_crash();
        }
        Ok(())
    })
    .unwrap();
    if point == "before-reservation" {
        await_crash();
    }
    let action = new_action(submit(&mut events, PRINCIPAL, TARGET, Some(b"key")));
    assert_eq!(action.ingress(), 1);
    if point == "after-admission" {
        await_crash();
    }
    if point == "inside-batch" {
        let _ = events.write_batch::<()>(1, &[], |writer| {
            record_committed(writer, &action, 1, b"uncommitted").unwrap();
            await_crash();
        });
    }
    let outcomes = [EventOutcome {
        event: &action,
        outcome: b"committed",
    }];
    let _receipt = events.write_batch(1, &outcomes, |_| Ok(())).unwrap();
    assert_eq!(point, "before-confirmation");
    await_crash();
}

/// Signals the parent and keeps the SQLite state intact until it kills us.
fn await_crash() -> ! {
    {
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "{CRASH_READY}").unwrap();
        stdout.flush().unwrap();
    }
    let mut byte = [0];
    io::stdin().read_exact(&mut byte).unwrap();
    panic!("The crash parent closed or wrote to the control pipe");
}
