//! Calls that wait for another space's outcome, in a real SQLite file.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use commonfabric_core_store::{
    binding::{Error, Store},
    calls::{self, Cause, PendingCall, Waiting},
    events::PrincipalId,
};

const NEAR: [u8; 32] = [1; 32];
const FAR: [u8; 32] = [2; 32];

fn cause(principal: u8, event: &[u8]) -> Cause<'_> {
    Cause {
        principal: PrincipalId([principal; 32]),
        target: &[9; 32],
        event,
    }
}

fn insert(store: &mut Store, cause: Cause<'_>, destination: [u8; 32]) -> u64 {
    store
        .write(|w| calls::insert(w, cause, 0, &destination, cause.event, None, None))
        .unwrap()
}

#[test]
fn a_space_without_calls_waits_for_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store
        .read(|s| {
            assert_eq!(calls::waiting(s, cause(1, b"a"))?, None);
            assert_eq!(calls::next(s, &NEAR, PrincipalId([1; 32]))?, None);
            assert!(calls::routes(s)?.is_empty());
            assert!(calls::causes(s)?.is_empty());
            Ok(())
        })
        .unwrap();
    store.write(|w| calls::remove(w, 1, false)).unwrap();
}

#[test]
fn a_call_waits_across_a_restart_until_it_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    let first = insert(&mut store, cause(1, b"a"), NEAR);
    let second = insert(&mut store, cause(1, b"b"), NEAR);
    let other = insert(&mut store, cause(2, b"a"), FAR);
    drop(store);

    let mut store = Store::open(&path).unwrap();
    let (one, two) = (PrincipalId([1; 32]), PrincipalId([2; 32]));
    let next = |store: &Store, destination, person| {
        let next = store.read(|s| calls::next(s, destination, person));
        next.unwrap()
    };
    assert_eq!(
        store.read(calls::routes).unwrap(),
        [(NEAR, one), (FAR, two)],
        "both destinations wait"
    );
    let waiting = |store: &Store, cause| store.read(|s| calls::waiting(s, cause)).unwrap();
    assert_eq!(waiting(&store, cause(1, b"b")), Some(second));
    assert_eq!(waiting(&store, cause(2, b"b")), None);
    assert_eq!(
        next(&store, &NEAR, one),
        Some(PendingCall {
            sequence: first,
            ordinal: 0,
            destination: NEAR,
            record: b"a".into(),
            limits: None,
        }),
        "the older call is first"
    );
    assert_eq!(next(&store, &NEAR, two), None, "the other person's calls");

    store.write(|w| calls::remove(w, first, false)).unwrap();
    assert_eq!(next(&store, &NEAR, one).unwrap().sequence, second);
    assert_eq!(next(&store, &FAR, two).unwrap().sequence, other);
    assert_eq!(waiting(&store, cause(1, b"a")), None);
}

#[test]
fn the_events_behind_waiting_calls_are_in_the_order_of_the_calls() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let first = insert(&mut store, cause(2, b"b"), NEAR);
    insert(&mut store, cause(1, b"a"), FAR);
    insert(&mut store, cause(2, b"a"), NEAR);
    let waiting = |principal, event: &[u8]| Waiting {
        principal: PrincipalId([principal; 32]),
        target: [9; 32],
        event: event.into(),
    };
    assert_eq!(
        store.read(calls::causes).unwrap(),
        [waiting(2, b"b"), waiting(1, b"a"), waiting(2, b"a")]
    );
    store.write(|w| calls::remove(w, first, false)).unwrap();
    assert_eq!(
        store.read(calls::causes).unwrap(),
        [waiting(1, b"a"), waiting(2, b"a")]
    );
}

/// A call that cannot be read must not look like one that was settled.
#[test]
fn a_damaged_table_is_an_error_and_not_an_empty_queue() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    drop(Store::open(&path).unwrap());
    let damage = |columns: &str| {
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(&format!(
            "DROP TABLE IF EXISTS outgoing_calls; CREATE TABLE outgoing_calls({columns})"
        ))
        .unwrap();
    };
    for columns in ["sequence", "sequence, principal, destination"] {
        damage(columns);
        let mut store = Store::open(&path).unwrap();
        let person = PrincipalId([1; 32]);
        assert!(store.read(|s| calls::waiting(s, cause(1, b"a"))).is_err());
        assert!(store.read(|s| calls::next(s, &NEAR, person)).is_err());
        assert!(store.read(calls::causes).is_err());
        let inserted =
            store.write(|w| calls::insert(w, cause(1, b"a"), 0, &NEAR, b"a", None, None));
        assert!(inserted.is_err());
    }
}

#[test]
fn a_sequence_is_not_reused() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let first = insert(&mut store, cause(1, b"a"), NEAR);
    store.write(|w| calls::remove(w, first, false)).unwrap();
    assert!(insert(&mut store, cause(1, b"b"), NEAR) > first);
}

#[test]
fn a_call_rolled_back_with_its_table_leaves_no_route() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let event = cause(1, b"pair");
    let aborted: Result<(), _> = store.write(|w| {
        calls::insert(w, event, 0, &NEAR, b"first", None, None)?;
        calls::insert(w, event, 1, &FAR, b"second", None, None)?;
        Err(Error::Format("Aborted batch"))
    });
    assert!(matches!(aborted, Err(Error::Format("Aborted batch"))));
    assert!(store.read(calls::routes).unwrap().is_empty());
    assert_eq!(store.read(|s| calls::waiting(s, event)).unwrap(), None);

    let first = store
        .write(|w| {
            let first = calls::insert(w, event, 0, &NEAR, b"first", None, None)?;
            let second = calls::insert(w, event, 1, &FAR, b"second", None, None)?;
            assert_eq!(second, first + 1);
            calls::remove(w, first, false)?;
            Ok(first)
        })
        .unwrap();
    assert_eq!(store.read(calls::routes).unwrap(), [(FAR, event.principal)]);
    assert_eq!(
        store.read(|s| calls::waiting(s, event)).unwrap(),
        Some(first)
    );
}

#[test]
fn a_call_is_removed_only_with_its_batch() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let sequence = insert(&mut store, cause(1, b"a"), NEAR);
    let aborted: Result<(), _> = store.write(|w| {
        calls::remove(w, sequence, false)?;
        Err(Error::Format("Aborted batch"))
    });
    assert!(aborted.is_err());
    assert_eq!(
        store.read(|s| calls::waiting(s, cause(1, b"a"))).unwrap(),
        Some(sequence)
    );
}

#[test]
fn a_review_causes_one_call_until_that_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let review = [7; 32];
    let reviewed = |store: &Store| store.read(|s| calls::reviewed(s, &review)).unwrap();
    let make = |store: &mut Store, event: &[u8]| {
        store.write(|w| calls::insert(w, cause(1, event), 0, &NEAR, event, Some(&review), None))
    };
    assert!(!reviewed(&store));
    let refused = make(&mut store, b"a").unwrap();
    assert!(reviewed(&store));
    assert!(make(&mut store, b"b").is_err());
    store.write(|w| calls::remove(w, refused, false)).unwrap();
    assert!(!reviewed(&store));

    let run = make(&mut store, b"b").unwrap();
    store.write(|w| calls::remove(w, run, true)).unwrap();
    let person = PrincipalId([1; 32]);
    assert_eq!(store.read(|s| calls::next(s, &NEAR, person)).unwrap(), None);
    assert!(reviewed(&store));
}

/// A restored space can have no live calls and still have spent a sequence.
#[test]
fn an_upgrade_keeps_old_calls_and_never_reuses_a_sequence() {
    for keep in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space");
        drop(Store::open(&path).unwrap());
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE outgoing_calls(
            sequence INTEGER PRIMARY KEY AUTOINCREMENT, principal BLOB NOT NULL,
            target BLOB NOT NULL, event BLOB NOT NULL, destination BLOB NOT NULL,
            record BLOB NOT NULL, UNIQUE(principal, target, event))",
        )
        .unwrap();
        let old = "INSERT INTO outgoing_calls(principal,target,event,destination,record) VALUES(?,?,?,?,?)";
        let legacy = cause(1, b"old");
        for event in [b"old", b"end"] {
            db.execute(
                old,
                rusqlite::params![legacy.principal.0, legacy.target, event, NEAR, event],
            )
            .unwrap();
        }
        db.execute(
            "DELETE FROM outgoing_calls WHERE sequence>?",
            [i64::from(keep)],
        )
        .unwrap();
        drop(db);
        let mut store = Store::open(&path).unwrap();
        assert_eq!(
            store.read(|s| calls::waiting(s, legacy)).unwrap(),
            keep.then_some(1)
        );
        let batch = cause(1, b"both");
        let aborted: Result<(), _> = store.write(|w| {
            calls::insert(w, batch, 0, &NEAR, b"one", None, None)?;
            Err(Error::Format("Interrupted upgrade"))
        });
        assert!(aborted.is_err());
        let first = store
            .write(|w| {
                let first = calls::insert(w, batch, 0, &NEAR, b"one", None, None)?;
                let second = calls::insert(w, batch, 1, &FAR, b"two", None, None)?;
                assert_eq!(second, first + 1);
                Ok(first)
            })
            .unwrap();
        assert_eq!(first, 3);
        assert!(
            store
                .write(|w| calls::insert(w, batch, 1, &FAR, b"again", None, None))
                .is_err()
        );
        drop(store);
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute(
            old,
            rusqlite::params![legacy.principal.0, legacy.target, b"back", FAR, b"back"],
        )
        .unwrap();
        drop(db);
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.read(|s| calls::waiting(s, legacy)).unwrap(),
            keep.then_some(1)
        );
        assert_eq!(
            store
                .read(|s| calls::waiting(s, cause(1, b"back")))
                .unwrap(),
            Some(5)
        );
        let second = store
            .read(|s| calls::next(s, &FAR, batch.principal))
            .unwrap()
            .unwrap();
        assert_eq!((second.sequence, second.ordinal), (4, 1));
    }
}

/// Stop at different transaction boundaries and deliver in different orders.
#[test]
fn each_call_gets_one_receipt_after_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    let mut seed = 51u32;
    let mut draw = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed
    };
    for n in 1u8..=12 {
        let event = [n];
        let batch = cause(1, &event);
        let mut calls_left = store
            .write(|w| {
                (0..n)
                    .map(|i| calls::insert(w, batch, i.into(), &[i; 32], &[i], None, None))
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap();
        let first = calls_left[0];
        let mut answers = Vec::new();
        while !calls_left.is_empty() {
            let at = draw() as usize % calls_left.len();
            let sequence = calls_left.swap_remove(at);
            let answer = sequence.to_le_bytes();
            assert_eq!(
                store.read(|s| calls::waiting(s, batch)).unwrap(),
                Some(first)
            );
            answers.sort();
            assert_eq!(
                store.read(|s| calls::previous(s, batch, first)).unwrap(),
                calls_left.is_empty().then(|| answers.clone())
            );
            let settle = |w: &commonfabric_core_store::binding::Writer<'_>| {
                calls::answer(w, first, sequence, &answer, 1)?;
                calls::remove(w, sequence, false)
            };
            if draw() & 4 != 0 {
                let interrupted: Result<(), _> = store.write(|w| {
                    settle(w)?;
                    Err(Error::Format("Stopped"))
                });
                assert!(interrupted.is_err());
                drop(store);
                store = Store::open(&path).unwrap();
            }
            store.write(settle).unwrap();
            answers.push((sequence, answer.to_vec()));
            if draw() & 8 != 0 {
                drop(store);
                store = Store::open(&path).unwrap();
            }
        }
        assert_eq!(store.read(|s| calls::waiting(s, batch)).unwrap(), None);
    }
    drop(store);
    let db = rusqlite::Connection::open(&path).unwrap();
    let count: i64 = db
        .query_row(
            "SELECT count(*) FROM outgoing_receipts WHERE through_ms=?",
            [calls::RECEIPT_MS + 1],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(count, 78);
}
