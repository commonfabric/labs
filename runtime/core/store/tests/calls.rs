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
        .write(|w| calls::insert(w, cause, &destination, cause.event, None, None))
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
        let inserted = store.write(|w| calls::insert(w, cause(1, b"a"), &NEAR, b"a", None, None));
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
        store.write(|w| calls::insert(w, cause(1, event), &NEAR, event, Some(&review), None))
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
