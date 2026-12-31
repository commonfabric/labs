#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

//! Exercises admission, retries, and recovery against file-backed stores.

use std::{num::NonZeroU64, path::Path, sync::Mutex};

use commonfabric_core_store::{
    binding::{Error, Store, Work},
    events::{
        Admission, AdmissionConfig, AdmissionRefusal, AdmittedEvent, BatchId, EventAdmission,
        EventOutcome, EventTarget, IngressReservations, PrincipalId, ReadAdmission,
        complete_internal, enqueue_internal, pending_internal, reserved_bound,
    },
    outbox::{Outbox, oldest_unanswered},
    park::{ParkedSpace, SpaceLifecycle},
};
use rusqlite::{Connection, params};

const PRINCIPAL: PrincipalId = PrincipalId([1; 32]);
const TARGET: EventTarget = EventTarget {
    instance: [2; 32],
    handler: 3,
    owning_row: None,
};

fn config(block_size: u64) -> AdmissionConfig {
    AdmissionConfig {
        block_size: NonZeroU64::new(block_size).unwrap(),
        retry_window_ms: 100,
    }
}

fn open(path: &Path, block_size: u64) -> EventAdmission<'static> {
    open_with_memory_journal(Store::open(path).unwrap(), block_size, 0).unwrap()
}

fn open_with_memory_journal(
    store: Store,
    block_size: u64,
    journal_bound: u64,
) -> Result<EventAdmission<'static>, Error> {
    let mut journal = Vec::new();
    EventAdmission::open(store, config(block_size), journal_bound, move |bound| {
        journal.push(bound);
        Ok(())
    })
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
    events.write_batch(batch, outcomes, |_| Ok(())).unwrap();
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
fn read_admission_resolves_retries_when_the_ingress_block_is_exhausted() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut events = open(&path, 1);
    let first = new_action(submit(&mut events, PRINCIPAL, TARGET, Some(b"first")));
    commit(
        &mut events,
        1,
        &[EventOutcome {
            event: &first,
            outcome: b"committed",
        }],
    );

    let mut store = events.into_store();
    let config = config(1);
    let mut reservations =
        IngressReservations::open(&mut store, config.block_size, 1, |_| Ok(())).unwrap();
    let block = reservations.take_block(&mut store).unwrap();
    let mut admission = ReadAdmission::open(&store, config, block).unwrap();
    let admit = |admission: &mut ReadAdmission, key: &[u8]| {
        admission
            .admit(PRINCIPAL, TARGET, Some(key.to_vec()), 1000, 1000)
            .unwrap()
    };

    let queued = new_action(admit(&mut admission, b"queued").unwrap());
    assert_eq!(queued.ingress(), first.ingress() + 1);
    assert!(admission.needs_ingress());
    expect_redelivery(
        admit(&mut admission, b"first").unwrap(),
        first.ingress(),
        b"committed",
    );
    assert!(matches!(
        admit(&mut admission, b"queued"),
        Some(Admission::InFlight { ingress }) if ingress == queued.ingress()
    ));
    assert!(admit(&mut admission, b"next").is_none());
    assert_no_writes(admission.take_work());

    admission.supply_ingress(reservations.take_block(&mut store).unwrap());
    let next = new_action(admit(&mut admission, b"next").unwrap());
    assert_eq!(next.ingress(), queued.ingress() + 1);
    drop(admission);
    store.park().unwrap();
}

/// STORE-13: a host that settles one event at a time keeps its block from
/// one event to the next, and learns from the reserved bound that another
/// admission of the space has reserved since.
#[test]
fn read_admission_keeps_its_block_across_settled_events() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut store = open(&path, 1).into_store();
    let config = config(4);
    let mut reservations =
        IngressReservations::open(&mut store, config.block_size, 0, |_| Ok(())).unwrap();
    let block = reservations.take_block(&mut store).unwrap();
    let mut admission = ReadAdmission::open(&store, config, block).unwrap();
    assert_eq!(admission.ingress_bound(), 4);
    assert_eq!(reserved_bound(&store).unwrap(), 4);
    let admit = |admission: &mut ReadAdmission, key: &[u8]| {
        admission
            .admit(PRINCIPAL, TARGET, Some(key.to_vec()), 1000, 1000)
            .unwrap()
    };

    let first = new_action(admit(&mut admission, b"first").unwrap());
    assert!(matches!(
        admit(&mut admission, b"first"),
        Some(Admission::InFlight { ingress }) if ingress == first.ingress()
    ));
    // The host declined the event without recording it. A newly opened
    // admission would look the key up again, and so does this one.
    admission.forget_retries();
    let again = new_action(admit(&mut admission, b"first").unwrap());
    assert_eq!(again.ingress(), first.ingress() + 1);
    assert!(!admission.needs_ingress());
    assert_no_writes(admission.take_work());

    drop(reservations);
    let mut other =
        IngressReservations::open(&mut store, 1.try_into().unwrap(), 0, |_| Ok(())).unwrap();
    other.take_block(&mut store).unwrap();
    assert_eq!(admission.ingress_bound(), 4);
    assert_eq!(reserved_bound(&store).unwrap(), 5);
    drop(admission);
    store.park().unwrap();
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
        (
            PRINCIPAL,
            EventTarget {
                handler: 6,
                ..TARGET
            },
        ),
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
fn a_declined_press_cannot_release_its_retry_or_settle_a_predecessor() {
    let dir = tempfile::tempdir().unwrap();
    let mut events = open(&dir.path().join("space.sqlite"), 2);
    events.reserve_ingress_block().unwrap();
    let reader = events.store().reader().unwrap();
    let settled = |person| {
        reader
            .predecessor_settled(person, TARGET, b"press")
            .unwrap()
    };
    let press = |events: &mut EventAdmission<'_>| submit(events, PRINCIPAL, TARGET, Some(b"press"));
    let first = new_action(press(&mut events));
    events.release(&first);
    let retry = new_action(press(&mut events));
    assert_ne!(first.ingress(), retry.ingress());
    events.release(&first);
    events.clear_completed_retries();
    assert!(
        matches!(press(&mut events), Admission::InFlight { ingress } if ingress == retry.ingress())
    );
    assert!(!settled(PRINCIPAL));

    let evidence = b"review";
    let queued = retry.queue([4; 32], vec![], Some(evidence.to_vec()), 1234, [5; 32]);
    assert_eq!(retry.queued_len(&[], Some(evidence)), queued.byte_len());
    assert_eq!(queued.admitted_at_seconds(), 1);
    commit(
        &mut events,
        1,
        &[EventOutcome {
            event: &retry,
            outcome: b"committed",
        }],
    );
    events.clear_completed_retries();
    assert!(settled(PRINCIPAL));
    assert!(!settled(PrincipalId([9; 32])));
    expect_redelivery(press(&mut events), retry.ingress(), b"committed");
}

#[test]
fn the_rule_and_the_next_press_use_different_ids_after_a_handoff() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = open(&dir.path().join("space.sqlite"), 1).into_store();
    let config = config(3);
    let mut reservations =
        IngressReservations::open(&mut store, config.block_size, 0, |_| Ok(())).unwrap();
    let block = reservations.take_block(&mut store).unwrap();
    let mut admission = ReadAdmission::open(&store, config, block).unwrap();
    let press = |a: &mut ReadAdmission, key: &[u8]| {
        a.admit(PRINCIPAL, TARGET, Some(key.to_vec()), 1000, 1000)
            .unwrap()
            .unwrap()
    };
    let first = new_action(press(&mut admission, b"press"));
    admission.clear_completed_retries();
    assert!(
        matches!(press(&mut admission, b"press"), Admission::InFlight { ingress } if ingress == first.ingress())
    );
    admission.release(&first);
    let retry = new_action(press(&mut admission, b"press"));
    assert_eq!(retry.ingress(), first.ingress() + 1);
    assert_eq!(admission.remaining_ingress(), 1);

    let mut next = ReadAdmission::open(&store, config, admission.take_ingress()).unwrap();
    assert!(admission.reserve_internal(PRINCIPAL, TARGET).is_none());
    let rule = next.reserve_internal(PRINCIPAL, TARGET).unwrap();
    assert_eq!(rule.ingress(), retry.ingress() + 1);
    assert!(next.needs_ingress());
    next.supply_ingress(reservations.take_block(&mut store).unwrap());
    assert_eq!(
        new_action(press(&mut next, b"other")).ingress(),
        rule.ingress() + 1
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

    for (created, now) in [(899, 1000), (i64::MIN, i64::MAX)] {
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
            .admit(PRINCIPAL, TARGET, Some(vec![4]), i64::MAX, i64::MIN)
            .unwrap(),
    );
    let behind = new_action(events.admit(PRINCIPAL, TARGET, None, 900, 1000).unwrap());
    assert_eq!((ahead.ingress(), behind.ingress()), (1, 2));
    assert!(matches!(
        events
            .admit(PRINCIPAL, TARGET, Some(vec![4]), 1010, 1000)
            .unwrap(),
        Admission::InFlight { ingress: 1 }
    ));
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

    let result = events
        .write_batch(
            2,
            &[EventOutcome {
                event: &fresh,
                outcome: b"committed",
            }],
            |_| Ok(42),
        )
        .unwrap();
    assert_eq!(result, 42);
    events.store().take_work();
    expect_redelivery(
        submit(&mut events, PRINCIPAL, TARGET, Some(b"new")),
        11,
        b"committed",
    );
    let hit = events.store().take_work();
    assert_no_reads(hit);
    assert_no_writes(hit);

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
    let inspect = Mutex::new(Connection::open(&path).unwrap());
    let mut journaled = Vec::new();
    let mut events = EventAdmission::open(store, config(4), 0, |bound| {
        assert_eq!(ingress_bound(&inspect.lock().unwrap()), bound);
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
    assert_eq!(ingress_bound(&inspect.lock().unwrap()), 4);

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
    let inspect = Mutex::new(Connection::open(&path).unwrap());
    let mut journaled = Vec::new();
    let mut events = EventAdmission::open(store, config(4), u64::MAX - 2, |bound| {
        assert_eq!(ingress_bound(&inspect.lock().unwrap()), bound);
        journaled.push(bound);
        Ok(())
    })
    .unwrap();
    assert_eq!(ingress_bound(&inspect.lock().unwrap()), u64::MAX - 2);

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
    let mut events = open_with_memory_journal(store, 4, boundary - 1).unwrap();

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
        .unwrap();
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
        .unwrap();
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
fn an_event_names_the_batch_of_its_outcome_to_its_own_principal() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("space.sqlite")).unwrap();
    let boundary = i64::MAX as u64;
    let mut events = open_with_memory_journal(store, 4, boundary).unwrap();
    let event = events.reserve_internal(PRINCIPAL, TARGET).unwrap();
    let ingress = event.ingress();
    assert!(ingress > boundary);
    let batch = |events: &EventAdmission<'_>, ingress, principal| {
        let mut reader = events.store().reader().unwrap();
        reader.read(|s| s.event_batch(ingress, principal)).unwrap()
    };
    assert_eq!(batch(&events, ingress, PRINCIPAL), None);

    events
        .write_batch(1, &[], |writer| enqueue_internal(writer, &event, Some(1)))
        .unwrap();
    assert_eq!(batch(&events, ingress, PRINCIPAL), None, "no outcome yet");

    events
        .write_batch(2, &[], |writer| {
            complete_internal(writer, ingress, 2, b"outcome")
        })
        .unwrap();
    assert_eq!(batch(&events, ingress, PRINCIPAL), Some(2));
    assert_eq!(batch(&events, ingress, PrincipalId([4; 32])), None);
    assert_eq!(batch(&events, ingress + 1, PRINCIPAL), None);
}

#[test]
fn an_internal_event_cannot_complete_in_its_enqueue_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let mut events = open(&path, 4);
    let event = events.reserve_internal(PRINCIPAL, TARGET).unwrap();

    for causing_batch in [Some(1), None] {
        let result = events.write_batch(1, &[], |writer| {
            enqueue_internal(writer, &event, causing_batch)?;
            complete_internal(writer, event.ingress(), 2, b"too soon")
        });
        assert!(matches!(
            result,
            Err(Error::Format(
                "An internal event can only run after its enqueue commits"
            ))
        ));
        let mut reader = events.store().reader().unwrap();
        assert!(reader.read(pending_internal).unwrap().is_empty());
    }

    events
        .write_batch(1, &[], |writer| enqueue_internal(writer, &event, Some(1)))
        .unwrap();
    events
        .write_batch(2, &[], |writer| {
            complete_internal(writer, event.ingress(), 2, b"durable")
        })
        .unwrap();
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
    drop(Store::open(&path).unwrap());
    let inspect = Connection::open(&path).unwrap();

    for (bound, offset, check) in [
        (
            rusqlite::types::Value::Blob(vec![0; 7]),
            7,
            "The ingress bound must contain eight bytes",
        ),
        (
            rusqlite::types::Value::Integer(1),
            0,
            "The ingress bound must be a BLOB",
        ),
    ] {
        inspect
            .execute(
                "INSERT OR REPLACE INTO meta VALUES ('ingress_bound', ?1)",
                [bound],
            )
            .unwrap();
        let error = open_with_memory_journal(Store::open(&path).unwrap(), 4, 0)
            .err()
            .unwrap();
        assert_eq!(error.to_string(), format!("{check} at byte {offset}"));
    }

    let cases = [
        (
            "INSERT INTO events VALUES (0, zeroblob(32), zeroblob(36), NULL, NULL, NULL)",
            "The event ingress identifier must be nonzero",
        ),
        (
            "INSERT INTO events VALUES (1, zeroblob(31), zeroblob(36), NULL, NULL, NULL)",
            "The event principal must contain 32 bytes at byte 31",
        ),
        (
            "INSERT INTO events VALUES (1, zeroblob(32), zeroblob(31), NULL, NULL, NULL)",
            "The target instance must contain 32 bytes at byte 31",
        ),
        (
            "INSERT INTO events VALUES (1, zeroblob(32), zeroblob(33), NULL, NULL, NULL)",
            "The target handler must contain four bytes at byte 33",
        ),
        (
            "INSERT INTO events VALUES (1, zeroblob(32), zeroblob(37), NULL, NULL, NULL)",
            "The target owning row must contain 32 bytes at byte 37",
        ),
        (
            "INSERT INTO events VALUES (1, zeroblob(32), zeroblob(69), NULL, NULL, NULL)",
            "The target owning row must contain 32 bytes at byte 68",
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
    let store = Store::open(&path).unwrap();
    let mut reader = store.reader().unwrap();
    for (sql, expected) in cases {
        inspect.execute(sql, []).unwrap();
        let error = reader.read(pending_internal).unwrap_err();
        assert_eq!(error.to_string(), expected);
        inspect.execute("DELETE FROM events", []).unwrap();
    }

    inspect
        .execute("DELETE FROM meta WHERE k = 'ingress_bound'", [])
        .unwrap();
    let mut events = open_with_memory_journal(store, 4, 0).unwrap();
    let target = [&TARGET.instance[..], &TARGET.handler.to_le_bytes()].concat();
    inspect
        .execute(
            "INSERT INTO events VALUES (1, ?1, ?2, x'01', 1, 'outcome')",
            params![PRINCIPAL.0, target],
        )
        .unwrap();
    let error = events
        .admit(PRINCIPAL, TARGET, Some(vec![1]), 1000, 1000)
        .unwrap_err();
    assert_eq!(
        error.to_string(),
        "The event outcome must be a BLOB at byte 0"
    );
}

#[test]
fn the_oldest_unanswered_request_is_found_without_reading_answered_ones() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    drop(Outbox::open(open(&path, 4)).unwrap());
    // Three answers wait, for batches 40, 700 and 900. The event of batch 3
    // waits too, but it is no answer. Batch 40 is below the floor, and the
    // requests of batches 700 and 950 expire at 50. A store without the index
    // receives it when it opens.
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<2000)
         INSERT INTO events SELECT 1000+i, zeroblob(32), zeroblob(40), NULL, i, x'00' FROM n;
         INSERT INTO outbox_responses
            SELECT CAST(ingress AS BLOB), ingress, x'00', 0 FROM events;
         UPDATE events SET outcome=NULL WHERE batch IN (40, 700, 900);
         INSERT INTO outbox(idempotency_key, batch, sink, payload, digest, label, principal,
                            expires_at_ms, state, binding)
            SELECT CAST(ingress AS BLOB), batch, x'', x'', x'', 0, x'',
                   CASE batch WHEN 700 THEN 50 ELSE 100 END, 3, x'00' FROM events;
         INSERT INTO outbox(idempotency_key, batch, sink, payload, digest, label, principal,
                            expires_at_ms, state, binding)
            VALUES (x'01', 30, x'', x'', x'', 0, x'', 100, 0, x'00'),
                   (x'02', 950, x'', x'', x'', 0, x'', 50, 1, x'00'),
                   (x'03', 960, x'', x'', x'', 0, x'', 200, 2, x'00');
         INSERT OR REPLACE INTO meta VALUES ('history_floor', x'2900000000000000');
         INSERT INTO events VALUES (5000, zeroblob(32), zeroblob(40), NULL, 3, NULL);
         DROP INDEX waiting_batch;",
    )
    .unwrap();
    drop(db);
    let mut space = SpaceLifecycle::new(ParkedSpace::new(&path));
    let open = space.open_space(0, |_| Ok(())).unwrap();
    for (now, expected) in [
        (49, Some(700)),
        (50, Some(900)),
        (100, Some(960)),
        (200, None),
    ] {
        let (oldest, work) = open.read(|s| oldest_unanswered(s, now)).unwrap();
        assert_eq!(oldest, expected, "{now}");
        // Fewer steps than one for each of the 2,000 answered requests.
        assert!(work.read_steps < 1000, "{work:?}");
    }
}

#[test]
fn many_expired_requests_cost_each_lookup_a_bounded_amount() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    drop(Outbox::open(open(&path, 4)).unwrap());
    // Two requests of each of 1,000 batches have expired without an answer,
    // and the one of batch 1,001 still waits.
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 2 UNION ALL SELECT i+1 FROM n WHERE i<2002)
         INSERT INTO outbox(idempotency_key, batch, sink, payload, digest, label, principal,
                            expires_at_ms, state, binding)
            SELECT CAST(i AS BLOB), i/2, x'', x'', x'', 0, x'',
                   CASE i WHEN 2002 THEN 100 ELSE 50 END, 0, x'00' FROM n;",
    )
    .unwrap();
    let (mut floor, mut lookups) = (1_u64, 0);
    while floor < 1001 {
        db.execute(
            "INSERT OR REPLACE INTO meta VALUES ('history_floor', ?)",
            [floor.to_le_bytes()],
        )
        .unwrap();
        let mut space = SpaceLifecycle::new(ParkedSpace::new(&path));
        let open = space.open_space(0, |_| Ok(())).unwrap();
        let (oldest, work) = open.read(|s| oldest_unanswered(s, 60)).unwrap();
        let oldest = oldest.unwrap();
        assert!(oldest > floor, "{oldest} after {floor}");
        assert!(work.read_steps < 3000, "{work:?}");
        (floor, lookups) = (oldest, lookups + 1);
    }
    assert_eq!((floor, lookups), (1001, 16));
}
