//! Tests of the store: what is durable when, what a step costs as a log
//! grows, and what the store refuses.

use std::fs;

use harness_records::{
    CancelRequested, ContextReplaced, EnforcementMode, EventBody, EventKind, HandleEntry,
    HandleSource, Referent, ReplacementMethod, RunEnded, RunOutcome, RunUsage, TerminalReport,
    TurnStarted, UsageTotal,
    usage::{CostGap, CostTotal, EstimateTotal},
};

use super::*;

use crate as store;
#[path = "../tests/support/events.rs"]
mod events;
use events::*;

fn turn_started(turn: &str, run: &str) -> NewEvent {
    new_event(EventBody::TurnStarted(TurnStarted {
        turn: turn.into(),
        run: run.into(),
        parts: Vec::new(),
    }))
}

fn run_ended(session: &str, turn: &str, run: &str) -> NewEvent {
    let total = || UsageTotal {
        records: 0,
        tokens: Vec::new(),
        reported_cost: CostTotal::Absent(CostGap::NoRecords),
        estimated_cost: EstimateTotal::Absent(CostGap::NoRecords),
    };
    new_event(EventBody::RunCompleted(Box::new(RunEnded {
        report: TerminalReport {
            schema: Stamp::current(),
            session: session.into(),
            turn: turn.into(),
            run: run.into(),
            outcome: RunOutcome::Completed {
                result: None,
                message: None,
                ending: harness_records::Ending::Completed,
            },
            started: Timestamp(2),
            ended: Timestamp(3),
            mode: EnforcementMode::EnforceExplicit,
            reduced_assurance: Vec::new(),
            usage: RunUsage {
                direct: total(),
                tool_calls: total(),
                with_children: total(),
            },
            children: Vec::new(),
            resources: Vec::new(),
            sources: Default::default(),
        },
    })))
}

fn open(root: &Path) -> Store {
    Store::open(
        root,
        StoreOptions {
            sync: false,
            ..StoreOptions::default()
        },
    )
    .unwrap()
}

#[tokio::test]
async fn positions_rise_by_one_and_events_read_back_as_recorded() {
    let root = work_root();
    let store = open(root.path());
    let session = opened(&store, "one").await;

    let recorded = store
        .record(&session, vec![message(10), outcome(20), message(30)])
        .unwrap();
    store.sync().await.unwrap();

    let positions: Vec<u64> = recorded.iter().map(|event| event.position).collect();
    assert_eq!(positions, [1, 2, 3]);
    let read = store.events(&session, 0, 100).unwrap();
    assert_eq!(read.len(), 4);
    assert_eq!(read[0].body.kind(), EventKind::SessionOpened);
    assert_eq!(read[1..], recorded[..]);
    assert_eq!(store.events(&session, 2, 1).unwrap(), recorded[1..2]);
}

#[tokio::test]
async fn a_reopened_store_continues_a_log_at_its_next_position() {
    let root = work_root();
    let session = {
        let store = open(root.path());
        let session = opened(&store, "one").await;
        store.record(&session, vec![message(10)]).unwrap();
        store.sync().await.unwrap();
        session
    };

    let store = open(root.path());
    let recorded = store.record(&session, vec![message(10)]).unwrap();

    assert_eq!(recorded[0].position, 2);
    assert_eq!(recorded[0].id.as_str(), "one-e2");
}

#[tokio::test]
async fn agent_46_one_commit_serves_every_session_that_waits() {
    let root = work_root();
    let store = open(root.path());
    let mut sessions = Vec::new();
    for index in 0..130 {
        sessions.push(opened(&store, &format!("session-{index}")).await);
    }

    // While the writer is held, every session records an event and asks for
    // a sync.
    let release = store.hold();
    let before = store.commits();
    let mut waits = Vec::new();
    for session in &sessions {
        store.record(session, vec![message(100)]).unwrap();
        waits.push(store.sync());
    }
    drop(release);
    for wait in waits {
        wait.await.unwrap();
    }

    assert_eq!(store.commits() - before, 1);
    for session in &sessions {
        assert_eq!(store.events(session, 0, 10).unwrap().len(), 2);
    }
}

#[tokio::test]
async fn agent_46_arrivals_during_a_burst_share_its_commit() {
    let root = work_root();
    let store = Store::open(root.path(), StoreOptions::default()).unwrap();
    let first = opened(&store, "first").await;
    let second = opened(&store, "second").await;
    let third = opened(&store, "third").await;
    let before = store.commits();

    // Each rendezvous queues the next append while the preceding one
    // belongs to the open transaction.
    let mut waits = Vec::new();
    let mut gate = store.hold();
    for session in [&first, &second] {
        store.record(session, vec![message(10)]).unwrap();
        waits.push(store.sync());
        let applying = store.hold();
        drop(gate);
        applying.send(()).unwrap();
        gate = applying;
    }
    store.record(&third, vec![message(10)]).unwrap();
    waits.push(store.sync());
    drop(gate);

    for wait in waits {
        wait.await.unwrap();
    }
    assert_eq!(store.commits() - before, 1);
    for session in [&first, &second, &third] {
        assert_eq!(
            store.events(session, 1, 1).unwrap()[0].body,
            message(10).body
        );
    }
}

#[tokio::test]
async fn run_8_a_follower_is_told_of_an_event_only_once_it_is_durable() {
    let root = work_root();
    let store = open(root.path());
    let session = opened(&store, "one").await;
    let mut durable = store.durable(&session).unwrap();
    assert_eq!(*durable.borrow_and_update(), 1);

    let release = store.hold();
    store.record(&session, vec![message(10)]).unwrap();
    let wait = store.sync();
    // The event is recorded and the writer has not committed it.
    assert!(!durable.has_changed().unwrap());
    assert_eq!(store.events(&session, 0, 10).unwrap().len(), 1);
    drop(release);
    wait.await.unwrap();

    assert_eq!(*durable.borrow_and_update(), 2);
    assert_eq!(store.events(&session, 0, 10).unwrap().len(), 2);
}

#[tokio::test]
async fn run_16_a_second_opening_of_the_same_root_is_refused() {
    let root = work_root();
    let _store = open(root.path());

    let second = Store::open(root.path(), StoreOptions::default());

    assert_eq!(second.unwrap_err(), StoreError::Locked(root.path().into()));
}

#[tokio::test]
async fn agent_52_an_identifier_that_names_a_path_is_refused() {
    let root = work_root();
    let store = open(root.path());

    for id in ["", "..", "../outside", "a/b", "a.b", ".hidden", "a b"] {
        let refused = store.create(new_session(id, None)).await;
        assert_eq!(
            refused.unwrap_err(),
            StoreError::InvalidSessionId(id.into()),
            "{id:?}"
        );
        assert!(store.directory(&id.into()).is_err(), "{id:?}");
    }
    assert!(is_session_id("ses_7f3a-child"));
    opened(&store, "ses_7f3a").await;
    assert_eq!(
        store.directory(&"ses_7f3a".into()).unwrap(),
        root.path().join("ses_7f3a")
    );
}

#[tokio::test]
async fn a_session_the_store_does_not_hold_has_no_files() {
    let root = work_root();
    let store = open(root.path());
    let unknown: SessionId = "unknown".into();
    let digest = digest(b"content");

    let unknown_session = StoreError::UnknownSession(unknown.clone());
    assert_eq!(
        store
            .put_file(&unknown, b"content".to_vec(), None)
            .await
            .unwrap_err(),
        unknown_session
    );
    assert_eq!(
        store.read_file(&unknown, &digest).unwrap_err(),
        unknown_session
    );
    assert_eq!(
        store.file_bytes(&unknown, &digest).unwrap_err(),
        unknown_session
    );
    assert_eq!(store.files(&unknown).unwrap_err(), unknown_session);
    // No directory was made for it.
    assert!(!root.path().join("unknown").exists());
}

#[tokio::test]
async fn agent_48_a_file_whose_content_has_another_digest_is_refused() {
    let root = work_root();
    let store = open(root.path());
    let session = opened(&store, "one").await;
    let file = store
        .put_file(&session, b"the original".to_vec(), None)
        .await
        .unwrap();
    let path = store
        .directory(&session)
        .unwrap()
        .join(file.digest.as_str());
    fs::write(&path, b"a replacement").unwrap();

    assert!(matches!(
        store.read_file(&session, &file.digest).unwrap_err(),
        StoreError::Corrupt { .. }
    ));
}

#[tokio::test]
async fn agent_7_no_event_is_recorded_after_the_one_that_closes_a_session() {
    let root = work_root();
    let session: SessionId = "one".into();
    let closing = || {
        new_event(EventBody::SessionClosed(
            harness_records::event::SessionClosed {},
        ))
    };
    {
        let store = open(root.path());
        opened(&store, "one").await;
        // Nothing after the closing event of one batch.
        assert_eq!(
            store
                .record(&session, vec![closing(), message(1)])
                .unwrap_err(),
            StoreError::SessionClosed(session.clone())
        );
        store.record(&session, vec![message(1), closing()]).unwrap();
        store.sync().await.unwrap();
        // Nothing in a later batch.
        assert_eq!(
            store.record(&session, vec![message(1)]).unwrap_err(),
            StoreError::SessionClosed(session.clone())
        );
    }
    // Nor in a later process.
    let store = open(root.path());
    assert_eq!(
        store.record(&session, vec![message(1)]).unwrap_err(),
        StoreError::SessionClosed(session.clone())
    );
    assert_eq!(store.events(&session, 0, 100).unwrap().len(), 3);
    store.verify(&session).unwrap();
}

#[tokio::test]
async fn agent_47_a_log_without_its_opening_event_or_its_end_is_refused() {
    // A log whose every event was removed, one whose opening event was, and
    // one whose end was cut off below a position the session's row names.
    let cases = [
        "DELETE FROM event",
        "DELETE FROM event WHERE key & 4294967295 = 0",
        "DELETE FROM event WHERE key & 4294967295 >= 2",
    ];
    for (case, removal) in cases.iter().enumerate() {
        let root = work_root();
        let session: SessionId = "one".into();
        {
            let store = open(root.path());
            opened(&store, "one").await;
            store
                .record(
                    &session,
                    vec![message(10), turn_started("one-t1", "one-r1")],
                )
                .unwrap();
            store.sync().await.unwrap();
            store.verify(&session).unwrap();
        }
        let direct = Connection::open(root.path().join(STORE_FILE)).unwrap();
        direct.execute(removal, []).unwrap();
        drop(direct);

        let store = open(root.path());

        assert!(
            matches!(
                store.verify(&session).unwrap_err(),
                StoreError::Incomplete { .. }
            ),
            "{case}"
        );
    }
}

#[cfg(unix)]
#[test]
fn agent_37_a_symbolic_link_as_the_root_is_refused() {
    let parent = tempfile::tempdir().unwrap();
    let target = parent.path().join("target");
    fs::create_dir(&target).unwrap();
    fs::set_permissions(&target, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let link = parent.path().join("link");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let options = StoreOptions {
        sync: false,
        ..StoreOptions::default()
    };

    assert_eq!(
        Store::open(&link, options).err(),
        Some(StoreError::Exposed(link.clone()))
    );
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
}

#[tokio::test]
async fn run_4_a_second_creation_with_the_same_key_returns_the_first_session() {
    let root = work_root();
    let store = open(root.path());

    let first = store.create(new_session("one", Some("key"))).await.unwrap();
    let second = store.create(new_session("two", Some("key"))).await.unwrap();

    assert!(matches!(first, Created::New(_)));
    assert_eq!(second, Created::Existing("one".into()));
    assert_eq!(store.session(&"two".into()).unwrap(), None);
    assert_eq!(
        store.session_by_key(&"key".into()).unwrap(),
        Some("one".into())
    );
    assert_eq!(
        store.create(new_session("one", None)).await.unwrap_err(),
        StoreError::SessionExists("one".into())
    );
}

#[tokio::test]
async fn agent_48_a_file_is_named_by_the_digest_of_its_content_and_never_changed() {
    let root = work_root();
    let store = open(root.path());
    let session = opened(&store, "one").await;

    let first = store
        .put_file(&session, b"abc".to_vec(), Some("text/plain".into()))
        .await
        .unwrap();
    let path = root.path().join("one").join(first.digest.as_str());
    let written = fs::metadata(&path).unwrap().modified().unwrap();
    let second = store
        .put_file(&session, b"abc".to_vec(), None)
        .await
        .unwrap();

    assert_eq!(
        first.digest.as_str(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(first.bytes, 3);
    assert_eq!(second.digest, first.digest);
    assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), written);
    assert_eq!(store.read_file(&session, &first.digest).unwrap(), b"abc");
    assert_eq!(store.file_bytes(&session, &first.digest).unwrap(), Some(3));
    assert_eq!(store.files(&session).unwrap(), [first.digest]);
    let absent = digest(b"absent");
    assert_eq!(
        store.read_file(&session, &absent).unwrap_err(),
        StoreError::MissingFile {
            session,
            digest: absent
        }
    );
}

#[tokio::test]
async fn agent_47_a_log_with_an_event_removed_is_refused() {
    let root = work_root();
    let session: SessionId = "one".into();
    {
        let store = open(root.path());
        opened(&store, "one").await;
        store
            .record(&session, vec![message(10), message(10), message(10)])
            .unwrap();
        store.sync().await.unwrap();
        store.verify(&session).unwrap();
    }
    let direct = Connection::open(root.path().join(STORE_FILE)).unwrap();
    direct
        .execute("DELETE FROM event WHERE key & 4294967295 = 2", [])
        .unwrap();
    drop(direct);

    let store = open(root.path());

    let incomplete = StoreError::Incomplete {
        session: session.clone(),
        position: 2,
    };
    assert_eq!(store.verify(&session).unwrap_err(), incomplete);
    assert_eq!(store.events(&session, 0, 100).unwrap_err(), incomplete);
    store.mark_failed(&session).await.unwrap();
    let stored = store.session(&session).unwrap().unwrap();
    assert_eq!(stored.status, SessionStatus::Failed);
}

#[tokio::test]
async fn agent_47_verification_finds_the_first_gap_in_existing_and_changed_logs() {
    let root = work_root();
    let store = open(root.path());
    let session = opened(&store, "one").await;
    let other = opened(&store, "two").await;
    store
        .record(&session, (0..5).map(|_| message(10)).collect())
        .unwrap();
    store.sync().await.unwrap();
    let no = store.number(&session).unwrap();
    drop(store);

    // Open a log that already has a gap when the index is built.
    let db = Connection::open(root.path().join(STORE_FILE)).unwrap();
    db.execute_batch(
        "DROP TRIGGER event_insert;
         DROP TRIGGER event_delete;
         DROP TRIGGER event_move;
         DROP VIEW after_gap;
         DROP TABLE event_gap;
         CREATE TEMP TABLE saved AS SELECT * FROM event;",
    )
    .unwrap();
    db.execute(
        "DELETE FROM event WHERE key BETWEEN ?1 AND ?2",
        params![key(no, 2), key(no, 3)],
    )
    .unwrap();
    let store = open(root.path());
    let missing = |position| StoreError::Incomplete {
        session: session.clone(),
        position,
    };
    assert_eq!(store.verify(&session).unwrap_err(), missing(2));
    store.verify(&other).unwrap();

    for position in [3, 2] {
        db.execute(
            "INSERT INTO event SELECT * FROM saved WHERE key = ?1",
            [key(no, position)],
        )
        .unwrap();
        if position == 3 {
            assert_eq!(store.verify(&session).unwrap_err(), missing(2));
        }
    }
    store.verify(&session).unwrap();
    db.execute(
        "UPDATE event SET key = ?1 WHERE key = ?2",
        params![key(no, 7), key(no, 4)],
    )
    .unwrap();
    assert_eq!(store.verify(&session).unwrap_err(), missing(4));
}

#[tokio::test]
async fn agent_47_an_event_that_does_not_parse_is_refused() {
    let root = work_root();
    let session: SessionId = "one".into();
    {
        let store = open(root.path());
        opened(&store, "one").await;
    }
    let direct = Connection::open(root.path().join(STORE_FILE)).unwrap();
    direct
        .execute("UPDATE event SET body = CAST('{' AS BLOB)", [])
        .unwrap();
    drop(direct);

    let store = open(root.path());

    assert!(matches!(
        store.events(&session, 0, 100).unwrap_err(),
        StoreError::Corrupt { .. }
    ));
}

fn replaced() -> NewEvent {
    new_event(EventBody::ContextReplaced(ContextReplaced {
        method: ReplacementMethod::Summary,
        summary: Some("summary".into()),
        raw: None,
    }))
}

#[tokio::test]
async fn an_unguarded_release_index_is_upgraded_for_context_reads() {
    let root = work_root();
    let store = open(root.path());
    let session = opened(&store, "one").await;
    store
        .record(&session, vec![turn_started("turn", "run"), replaced()])
        .unwrap();
    store.sync().await.unwrap();
    drop(store);

    let db = Connection::open(root.path().join(STORE_FILE)).unwrap();
    db.execute_batch(
        "DROP INDEX event_releases;
         CREATE INDEX event_releases ON event (key)
         WHERE kind = 'model-message'
           AND json_extract(CAST(body AS TEXT), '$.body.raw.through') IS NOT NULL;",
    )
    .unwrap();
    drop(db);

    let store = open(root.path());
    assert_eq!(store.context_events(&session).unwrap().len(), 2);
}

#[tokio::test]
async fn run_25_building_the_release_index_isolates_a_malformed_model_message() {
    let root = work_root();
    let store = open(root.path());
    let damaged = opened(&store, "damaged").await;
    let healthy = opened(&store, "healthy").await;
    for session in [&damaged, &healthy] {
        store
            .record(
                session,
                vec![turn_started("turn", "run"), message(10), replaced()],
            )
            .unwrap();
    }
    store.sync().await.unwrap();
    let damaged_key = key(store.number(&damaged).unwrap(), 2);
    drop(store);

    // The malformed message precedes the replacement, so only the release
    // index can bring it into the context read.
    let db = Connection::open(root.path().join(STORE_FILE)).unwrap();
    db.execute("DROP INDEX event_releases", []).unwrap();
    db.execute(
        "UPDATE event SET body = CAST('{' AS BLOB) WHERE key = ?1",
        [damaged_key],
    )
    .unwrap();
    drop(db);

    let store = open(root.path());
    assert!(matches!(
        store.context_events(&damaged),
        Err(StoreError::Corrupt { session, .. }) if session == damaged
    ));
    store.record(&healthy, vec![message(20)]).unwrap();
    store.sync().await.unwrap();
    let context = store.context_events(&healthy).unwrap();
    let positions: Vec<_> = context.iter().map(|event| event.position).collect();
    assert_eq!(positions, [1, 3, 4]);
}

#[tokio::test]
async fn a_halted_writer_keeps_the_events_before_the_halt_and_nothing_after() {
    let root = work_root();
    let session: SessionId = "one".into();
    {
        let store = Store::open(
            root.path(),
            StoreOptions {
                sync: false,
                faults: crate::Faults {
                    halt_after_events: Some(4),
                    ..crate::Faults::default()
                },
                ..StoreOptions::default()
            },
        )
        .unwrap();
        opened(&store, "one").await;
        let release = store.hold();
        store.record(&session, vec![message(10)]).unwrap();
        store.record(&session, vec![message(10)]).unwrap();
        // This append would take the store to five events, so none of it is
        // written.
        store
            .record(&session, vec![message(10), message(10)])
            .unwrap();
        let wait = store.sync();
        drop(release);

        assert_eq!(wait.await.unwrap_err(), StoreError::Halted);
        assert_eq!(
            store.record(&session, vec![message(10)]).unwrap_err(),
            StoreError::Halted
        );
    }

    let store = open(root.path());

    // The session's opening and the two appends of one event were written.
    assert_eq!(store.events(&session, 0, 100).unwrap().len(), 3);
    assert_eq!(store.session(&session).unwrap().unwrap().next_position, 3);
}

#[tokio::test]
async fn the_session_row_states_the_run_in_flight() {
    let root = work_root();
    let store = open(root.path());
    let session = opened(&store, "one").await;
    opened(&store, "two").await;
    assert_eq!(store.sessions_in_flight().unwrap(), []);

    let started = store
        .record_turn(
            &session,
            turn_started("turn-1", "run-1"),
            Some(&"key".into()),
            &[],
        )
        .unwrap();
    store.sync().await.unwrap();

    let in_flight = store.sessions_in_flight().unwrap();
    assert_eq!(in_flight.len(), 1);
    assert_eq!(in_flight[0].id, session);
    assert_eq!(in_flight[0].run, Some("run-1".into()));
    let stored = store.session(&session).unwrap().unwrap();
    assert!(stored.in_flight);
    assert_eq!(stored.turns, 1);
    assert_eq!(stored.run_from, started.position);
    assert_eq!(
        store.turn_by_key(&session, &"key".into()).unwrap(),
        Some(("turn-1".into(), "run-1".into()))
    );

    store
        .record(&session, vec![run_ended("one", "turn-1", "run-1")])
        .unwrap();
    store.sync().await.unwrap();

    assert_eq!(store.sessions_in_flight().unwrap(), []);
    let stored = store.session(&session).unwrap().unwrap();
    assert!(!stored.in_flight);
    assert_eq!(stored.run, Some("run-1".into()));
    assert_eq!(store.sessions().unwrap().len(), 2);
}

#[tokio::test]
async fn agent_19_the_context_is_read_from_the_last_replacement_with_the_turns_prompts() {
    let root = work_root();
    let store = open(root.path());
    let session = opened(&store, "one").await;
    store
        .record(
            &session,
            vec![
                turn_started("turn-1", "run-1"),
                message(10),
                run_ended("one", "turn-1", "run-1"),
                turn_started("turn-2", "run-2"),
                message(10),
                outcome(10),
                replaced(),
                message(10),
            ],
        )
        .unwrap();
    store.sync().await.unwrap();

    let events = store.context_events(&session).unwrap();

    // The second turn's start, then the replacement and what follows it.
    let positions: Vec<u64> = events.iter().map(|event| event.position).collect();
    assert_eq!(positions, [4, 7, 8]);
    assert_eq!(
        store
            .events_of(&session, &[EventKind::ContextReplaced])
            .unwrap()
            .len(),
        1
    );
}

fn entry(handle: &str) -> HandleEntry {
    HandleEntry {
        handle: handle.into(),
        referent: Referent {
            identity: format!("identity of {handle}"),
            kind: "row".into(),
            space: None,
            label: None,
            shape: "a row".into(),
        },
        source: HandleSource::Outcome("call".into()),
        initial: None,
        held: None,
    }
}

#[tokio::test]
async fn agent_37_handles_are_read_back_in_the_order_they_were_minted() {
    let root = work_root();
    let session: SessionId = "one".into();
    {
        let store = open(root.path());
        opened(&store, "one").await;
        store
            .record_handles(&session, &[entry("h_b"), entry("h_a")])
            .unwrap();
        store.sync().await.unwrap();
    }

    let store = open(root.path());
    store.record_handles(&session, &[entry("h_c")]).unwrap();
    store.sync().await.unwrap();

    let handles: Vec<String> = store
        .handles(&session)
        .unwrap()
        .into_iter()
        .map(|entry| entry.handle.0)
        .collect();
    assert_eq!(handles, ["h_b", "h_a", "h_c"]);
    assert_eq!(
        store.handle(&session, &"h_a".into()).unwrap(),
        Some(entry("h_a"))
    );
    assert_eq!(store.handle(&session, &"h_z".into()).unwrap(), None);
}

/// The bytes the write-ahead log grew by over each of `steps` steps. A step
/// is a response of 4 KiB with its sync and an outcome of 10 KiB with its
/// sync, as HTEST-2 defines one.
async fn log_growth(store: &Store, session: &SessionId, steps: usize) -> Vec<u64> {
    let log = store.root().join("store.sqlite-wal");
    let mut growth = Vec::with_capacity(steps);
    let mut before = fs::metadata(&log).unwrap().len();
    for _ in 0..steps {
        store.record(session, vec![message(4096)]).unwrap();
        store.sync().await.unwrap();
        store.record(session, vec![outcome(10 * 1024)]).unwrap();
        store.sync().await.unwrap();
        let after = fs::metadata(&log).unwrap().len();
        growth.push(after - before);
        before = after;
    }
    growth
}

#[tokio::test]
async fn t_agent_13_a_step_writes_the_same_bytes_at_the_100th_and_the_2000th_step() {
    let root = work_root();
    // The log is never moved into the SQLite file, so the bytes it grows by
    // are the bytes the store wrote.
    let store = Store::open(
        root.path(),
        StoreOptions {
            sync: false,
            checkpoint_pages: u32::MAX,
            faults: crate::Faults::default(),
        },
    )
    .unwrap();
    let session = opened(&store, "one").await;

    let growth = log_growth(&store, &session, 2050).await;

    let average = |steps: &[u64]| steps.iter().sum::<u64>() as f64 / steps.len() as f64;
    let early = average(&growth[50..150]);
    let late = average(&growth[1950..2050]);
    assert!(
        (late - early).abs() <= early / 10.0,
        "a step wrote {early} bytes around the 100th step and {late} around the 2,000th"
    );
    // HTEST-4 allows four times the size of a step's events.
    let events = (4096 + 10 * 1024) as f64;
    assert!(late <= 4.0 * events, "a step wrote {late} bytes");
    println!("a step of {events} bytes of events wrote {late} bytes");
}

#[tokio::test]
async fn agent_45_a_step_writes_the_same_bytes_among_30_sessions_and_among_600() {
    let root = work_root();
    let store = Store::open(
        root.path(),
        StoreOptions {
            sync: false,
            checkpoint_pages: u32::MAX,
            faults: crate::Faults::default(),
        },
    )
    .unwrap();
    let first = opened(&store, "first").await;
    let mut others = 0..600;
    let mut open_others = async |count: usize| {
        for index in others.by_ref().take(count) {
            let session = opened(&store, &format!("session-{index}")).await;
            store.record(&session, vec![message(4096)]).unwrap();
        }
        store.sync().await.unwrap();
    };
    open_others(30).await;
    // Average across multiple index leaf splits even for compressed rows.
    let among_few = log_growth(&store, &first, 360).await;
    open_others(570).await;

    let among_many = log_growth(&store, &first, 360).await;

    let average = |steps: &[u64]| steps.iter().sum::<u64>() as f64 / steps.len() as f64;
    let (few, many) = (average(&among_few[10..]), average(&among_many[10..]));
    assert!(
        (many - few).abs() <= few / 10.0,
        "a step wrote {few} bytes among 30 sessions and {many} among 600"
    );
    let events = (4096 + 10 * 1024) as f64;
    assert!(many <= 4.0 * events, "a step wrote {many} bytes");
    println!("a step of {events} bytes of events wrote {many} bytes");
}

#[tokio::test]
async fn the_writer_moves_the_log_into_the_file_past_the_configured_size() {
    let root = work_root();
    let store = Store::open(
        root.path(),
        StoreOptions {
            sync: false,
            checkpoint_pages: 8,
            faults: crate::Faults::default(),
        },
    )
    .unwrap();
    let session = opened(&store, "one").await;

    for _ in 0..20 {
        store.record(&session, vec![outcome(10 * 1024)]).unwrap();
        store.sync().await.unwrap();
    }
    // One more commit lets the writer finish the checkpoint that followed
    // the last one.
    store.sync().await.unwrap();

    let log = fs::metadata(root.path().join("store.sqlite-wal"))
        .unwrap()
        .len();
    assert!(log < 16 * 4120, "the log holds {log} bytes");
    assert_eq!(store.events(&session, 0, 100).unwrap().len(), 21);
}

fn captures(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[tokio::test]
async fn agent_50_a_capture_authorizes_one_turn_for_the_whole_store() {
    let root = work_root();
    {
        let store = open(root.path());
        let one = opened(&store, "one").await;
        let two = opened(&store, "two").await;
        store
            .record_turn(
                &one,
                turn_started("turn-1", "run-1"),
                None,
                &captures(&["a", "b"]),
            )
            .unwrap();

        // A turn of another session that presents one of them is not
        // started, and nothing of it is recorded.
        let refused = store.record_turn(
            &two,
            turn_started("turn-1", "run-1"),
            None,
            &captures(&["c", "a"]),
        );
        assert_eq!(refused, Err(StoreError::CaptureUsed(captures(&["a"]))));
        store.sync().await.unwrap();
        let stored = store.session(&two).unwrap().unwrap();
        assert_eq!(
            (stored.turns, stored.in_flight, stored.next_position),
            (0, false, 1)
        );
        assert_eq!(store.capture_turn("c").unwrap(), None);

        // A later turn of the same session is refused it as well.
        store
            .record(&one, vec![run_ended("one", "turn-1", "run-1")])
            .unwrap();
        let again = store.record_turn(
            &one,
            turn_started("turn-2", "run-2"),
            None,
            &captures(&["b"]),
        );
        assert_eq!(again, Err(StoreError::CaptureUsed(captures(&["b"]))));

        // The turn that was started with a capture may present it again.
        let message = message(10);
        store
            .record_turn(
                &two,
                turn_started("turn-1", "run-1"),
                None,
                &captures(&["c"]),
            )
            .unwrap();
        store
            .record_message(
                &two,
                &"turn-1".into(),
                vec![message],
                &captures(&["c", "d"]),
            )
            .unwrap();
        store.sync().await.unwrap();
        assert_eq!(store.capture_turn("a").unwrap(), Some("turn-1".into()));
        assert_eq!(store.capture_turn("d").unwrap(), Some("turn-1".into()));
    }

    // A process that opens the store later refuses them too.
    let store = open(root.path());
    let three = opened(&store, "three").await;
    for used in ["a", "b", "c", "d"] {
        let refused = store.record_turn(
            &three,
            turn_started("turn-1", "run-1"),
            None,
            &captures(&[used]),
        );
        assert_eq!(
            refused,
            Err(StoreError::CaptureUsed(captures(&[used]))),
            "{used}"
        );
    }
    store
        .record_turn(
            &three,
            turn_started("turn-1", "run-1"),
            None,
            &captures(&["e"]),
        )
        .unwrap();
}

#[tokio::test]
async fn agent_11_parts_and_a_cancel_for_a_turn_whose_run_is_not_in_flight_are_refused() {
    let root = work_root();
    {
        let store = open(root.path());
        let one = opened(&store, "one").await;
        let send = |turn: &str, capture: &str| {
            store.record_message(&one, &turn.into(), vec![message(10)], &captures(&[capture]))
        };

        // No turn was started.
        assert_eq!(send("turn-1", "a"), Err(StoreError::RunEnded));
        store
            .record_turn(&one, turn_started("turn-1", "run-1"), None, &[])
            .unwrap();
        // The turn in flight takes parts, and another turn does not.
        assert_eq!(send("turn-1", "b").unwrap()[0].position, 2);
        assert_eq!(send("turn-0", "c"), Err(StoreError::RunEnded));
        // So does a request to cancel it.
        let cancel = || new_event(EventBody::CancelRequested(CancelRequested {}));
        let requested = store.record_in_flight(&one, &"turn-1".into(), vec![cancel()]);
        assert_eq!(requested.unwrap()[0].position, 3);
        // The run's terminal event has its position, durable or not, and
        // what arrives after it is refused.
        store
            .record(&one, vec![run_ended("one", "turn-1", "run-1")])
            .unwrap();
        assert_eq!(send("turn-1", "d"), Err(StoreError::RunEnded));
        let late = store.record_in_flight(&one, &"turn-1".into(), vec![cancel()]);
        assert_eq!(late, Err(StoreError::RunEnded));
        store.sync().await.unwrap();
        assert_eq!(store.events(&one, 0, 100).unwrap().len(), 5);
        // A capture that was presented with refused parts is not used.
        assert_eq!(store.capture_turn("b").unwrap(), Some("turn-1".into()));
        for unused in ["a", "c", "d"] {
            assert_eq!(store.capture_turn(unused).unwrap(), None, "{unused}");
        }
        store
            .record_turn(
                &one,
                turn_started("turn-2", "run-2"),
                None,
                &captures(&["a", "c", "d"]),
            )
            .unwrap();
        store.sync().await.unwrap();
    }

    // A process that opens the store later reads which run is in flight
    // from the session's row.
    let store = open(root.path());
    let one: SessionId = "one".into();
    let refused = store.record_message(&one, &"turn-1".into(), vec![message(10)], &[]);
    assert_eq!(refused, Err(StoreError::RunEnded));
    store
        .record_message(&one, &"turn-2".into(), vec![message(10)], &[])
        .unwrap();
}

#[tokio::test]
async fn agent_50_a_capture_is_durable_with_the_start_of_its_turn_and_not_before() {
    let root = work_root();
    {
        // The store halts after the event that opens the session, so the
        // start of the turn is never written.
        let store = Store::open(
            root.path(),
            StoreOptions {
                sync: false,
                faults: crate::Faults {
                    halt_after_events: Some(1),
                    ..crate::Faults::default()
                },
                ..StoreOptions::default()
            },
        )
        .unwrap();
        let one = opened(&store, "one").await;
        // The writer may have stopped already, and then the turn is refused
        // here and not at the sync.
        let started = store.record_turn(
            &one,
            turn_started("turn-1", "run-1"),
            None,
            &captures(&["a"]),
        );
        assert!(matches!(started, Ok(_) | Err(StoreError::Halted)));
        assert_eq!(store.sync().await, Err(StoreError::Halted));
    }
    let store = open(root.path());
    let one: SessionId = "one".into();
    assert_eq!(store.session(&one).unwrap().unwrap().turns, 0);
    assert_eq!(store.capture_turn("a").unwrap(), None);
    // The turn was not started, so the capture still authorizes one.
    store
        .record_turn(
            &one,
            turn_started("turn-1", "run-1"),
            None,
            &captures(&["a"]),
        )
        .unwrap();
    store.sync().await.unwrap();
    assert_eq!(store.capture_turn("a").unwrap(), Some("turn-1".into()));
}

#[cfg(unix)]
#[tokio::test]
async fn agent_37_the_store_creates_its_directories_and_files_for_its_user_alone() {
    use std::os::unix::fs::PermissionsExt;

    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("work").join("store");
    let store = open(&root);
    let session = opened(&store, "one").await;
    store.record(&session, vec![message(10)]).unwrap();
    store.sync().await.unwrap();
    store
        .put_file(&session, b"an output".to_vec(), None)
        .await
        .unwrap();

    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o7777;
    let mut seen = 0;
    let mut pending = vec![root.parent().unwrap().to_path_buf()];
    while let Some(path) = pending.pop() {
        seen += 1;
        if path.is_dir() {
            assert_eq!(mode(&path), 0o700, "{}", path.display());
            pending.extend(
                fs::read_dir(&path)
                    .unwrap()
                    .map(|entry| entry.unwrap().path()),
            );
        } else {
            assert_eq!(mode(&path), 0o600, "{}", path.display());
        }
    }
    // The two directories above, the lock, the database with its log, the
    // session's directory, and the file in it.
    assert!(seen >= 6, "{seen}");
    assert!(root.join(STORE_FILE).exists());
}

#[cfg(unix)]
#[test]
fn agent_37_a_root_that_another_user_can_reach_is_refused() {
    use std::os::unix::fs::PermissionsExt;

    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("store");
    fs::create_dir(&root).unwrap();
    let options = || StoreOptions {
        sync: false,
        ..StoreOptions::default()
    };
    for mode in [0o750, 0o705, 0o770, 0o707, 0o710, 0o701, 0o755, 0o777] {
        fs::set_permissions(&root, fs::Permissions::from_mode(mode)).unwrap();
        let refused = Store::open(&root, options()).err();
        assert_eq!(refused, Some(StoreError::Exposed(root.clone())), "{mode:o}");
        // Nothing was written into the directory that was refused.
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0, "{mode:o}");
    }
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    drop(Store::open(&root, options()).unwrap());
    // A store that was private and is no longer is refused when it is
    // opened again.
    fs::set_permissions(&root, fs::Permissions::from_mode(0o750)).unwrap();
    assert_eq!(
        Store::open(&root, options()).err(),
        Some(StoreError::Exposed(root.clone()))
    );

    // A directory of another user is refused whatever its mode.
    assert!(files::is_private(501, 0o40700, 501));
    assert!(!files::is_private(0, 0o40700, 501));
    assert!(!files::is_private(501, 0o40700, 0));
    assert!(!files::is_private(501, 0o40740, 501));
}

#[tokio::test]
async fn t_htest_4_waiting_sessions_share_a_durable_commit() {
    let root = work_root();
    let store = Store::open(root.path(), StoreOptions::default()).unwrap();
    let mut sessions = Vec::new();
    // More than 256 late commands, including a barrier per session.
    for n in 0..200 {
        sessions.push(opened(&store, &format!("job-{n}")).await);
    }
    // Stop inside the transaction, after SQLite has inserted one row.
    // The rendezvous confirms that SQLite has applied the first append.
    let before = store.commits();
    let first = &sessions[0];
    let durable = store.durable(first).unwrap();
    let start = store.hold();
    store.record(first, vec![message(4096)]).unwrap();
    let applying = store.hold();
    drop(start);
    applying.send(()).unwrap();

    let first_wait = store.sync();
    let waits = std::thread::scope(|scope| {
        let writers: Vec<_> = sessions[1..]
            .chunks(25)
            .map(|group| {
                scope.spawn(|| {
                    group
                        .iter()
                        .map(|id| {
                            store.record(id, vec![message(4096)]).unwrap();
                            store.sync()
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
    assert_eq!(*durable.borrow(), 1);
    assert!(store.events(first, 1, 1).unwrap().is_empty());
    drop(applying);
    first_wait.await.unwrap();
    assert_eq!(*durable.borrow(), 2);
    for wait in waits {
        wait.await.unwrap();
    }
    assert_eq!(store.commits() - before, 1);

    drop(store);
    let reopened = Store::open(root.path(), StoreOptions::default()).unwrap();
    for id in &sessions {
        let events = reopened.events(id, 1, 1).unwrap();
        assert_eq!(events[0].position, 1);
        assert_eq!(events[0].body, message(4096).body);
    }
}

#[tokio::test]
async fn agent_46_a_late_insert_failure_rolls_back_every_session_in_the_batch() {
    let root = work_root();
    let store = Store::open(root.path(), StoreOptions::default()).unwrap();
    let one = opened(&store, "one").await;
    let two = opened(&store, "two").await;
    let durable = store.durable(&one).unwrap();
    Connection::open(root.path().join(STORE_FILE))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_outcome BEFORE INSERT ON event
             WHEN NEW.kind = 'tool-call-outcome' BEGIN
                 SELECT RAISE(ABORT, 'refused outcome');
             END;",
        )
        .unwrap();

    let start = store.hold();
    store.record(&one, vec![message(4096)]).unwrap();
    let first = store.sync();
    let applying = store.hold();
    drop(start);
    applying.send(()).unwrap();
    let accepted = enqueue(store.create(new_session("three", None)));
    let duplicate = enqueue(store.create(new_session("three", None)));
    let rejected = enqueue(store.create(new_session("one", None)));
    store.record(&two, vec![outcome(10240)]).unwrap();
    let second = store.sync();
    drop(applying);

    assert!(matches!(first.await, Err(StoreError::Failed(_))));
    assert!(matches!(second.await, Err(StoreError::Failed(_))));
    let failure = accepted.await.unwrap_err();
    assert!(matches!(failure, StoreError::Failed(_)));
    assert_eq!(duplicate.await, Err(failure));
    assert_eq!(rejected.await, Err(StoreError::SessionExists(one.clone())));
    assert!(store.session(&"three".into()).unwrap().is_none());
    assert_eq!(*durable.borrow(), 1);
    drop(store);
    let reopened = Store::open(root.path(), StoreOptions::default()).unwrap();
    for id in [&one, &two] {
        assert!(reopened.events(id, 1, 1).unwrap().is_empty());
    }
}

/// Polls through enqueue while the writer is held at a known command.
fn enqueue<F: Future>(future: F) -> std::pin::Pin<Box<F>> {
    let mut future = Box::pin(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(future.as_mut().poll(&mut context).is_pending());
    future
}

async fn closed_tree(store: &Store) -> harness_records::SessionRemoval {
    let session = opened(store, "root").await;
    for (parent, child) in [("root", "child"), ("child", "leaf")] {
        let mut new = new_session(child, None);
        new.snapshot.parent = Some(harness_records::ParentRef {
            session: parent.into(),
            run: "run".into(),
            call: "call".into(),
        });
        store.create(new).await.unwrap();
    }
    let close = new_event(EventBody::SessionClosed(harness_records::SessionClosed {}));
    store.record(&session, vec![close]).unwrap();
    store.sync().await.unwrap();
    harness_records::SessionRemoval {
        schema: Stamp::current(),
        session,
        removed: Timestamp(3),
        exported_to: None,
    }
}

#[tokio::test]
async fn a_late_removal_cannot_roll_back_a_preceding_append_and_sync() {
    let root = work_root();
    let store = open(root.path());
    let removal = closed_tree(&store).await;
    let leaf = "leaf".into();
    let durable = store.durable(&leaf).unwrap();
    Connection::open(root.path().join(STORE_FILE))
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse_removal BEFORE INSERT ON removal BEGIN
                 SELECT RAISE(ABORT, 'refused removal');
             END;",
        )
        .unwrap();

    let start = store.hold();
    store.record(&leaf, vec![message(10)]).unwrap();
    let sync = store.sync();
    let applying = store.hold();
    drop(start);
    applying.send(()).unwrap();
    let remove = enqueue(store.remove_closed(removal));
    drop(applying);

    sync.await.unwrap();
    assert!(matches!(remove.await, Err(StoreError::Failed(_))));
    assert_eq!(*durable.borrow(), 2);
    assert_eq!(store.events(&leaf, 1, 1).unwrap()[0].body, message(10).body);
}

#[tokio::test]
async fn a_queued_removal_fences_the_tree_and_commits_before_later_writes() {
    let root = work_root();
    let store = open(root.path());
    let removal = closed_tree(&store).await;
    let other = opened(&store, "other").await;
    let before = store.commits();
    let release = store.hold();
    let remove = enqueue(store.remove_closed(removal));
    let writes = ["leaf", "child", "root"].map(|name| {
        let id = SessionId::from(name);
        let append = store.record(&id, vec![message(10)]);
        let insert = store.record_handles(&id, &[entry("h")]);
        let update = store.update_handle(&id, &entry("h"));
        (id, append, insert, update)
    });
    store.record(&other, vec![message(20)]).unwrap();
    let sync = store.sync();
    drop(release);
    sync.await.unwrap();
    for (id, append, insert, update) in writes {
        let missing = StoreError::UnknownSession(id);
        assert_eq!(append.unwrap_err(), missing);
        assert_eq!(insert.unwrap_err(), missing);
        assert_eq!(update.unwrap_err(), missing);
    }
    assert_eq!(store.commits() - before, 2);
    remove.await.unwrap();
    assert_eq!(store.events(&other, 1, 1).unwrap().len(), 1);
}

#[tokio::test]
async fn removal_discards_earlier_files_and_refuses_later_writes() {
    let root = work_root();
    let store = open(root.path());
    let removal = closed_tree(&store).await;
    let leaf = "leaf".into();
    let directory = store.directory(&leaf).unwrap();

    let release = store.hold();
    let earlier = enqueue(store.put_file(&leaf, b"before".to_vec(), None));
    let remove = enqueue(store.remove_closed(removal));
    let later = std::pin::pin!(store.put_file(&leaf, b"after".to_vec(), None));
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    assert_eq!(
        later.poll(&mut context),
        std::task::Poll::Ready(Err(StoreError::UnknownSession(leaf.clone())))
    );
    drop(release);

    let file = earlier.await.unwrap();
    assert!(directory.join(file.digest.as_str()).is_file());
    remove.await.unwrap();
    assert!(!directory.try_exists().unwrap());
}

#[tokio::test]
async fn removal_evicts_the_tree_even_if_the_caller_drops_its_future() {
    let root = work_root();
    let store = open(root.path());
    let removal = closed_tree(&store).await;
    let leaf = "leaf".into();
    let durable = store.durable(&leaf).unwrap();
    let before = store.commits();
    let release = store.hold();
    store.record(&leaf, vec![message(10)]).unwrap();
    let preceding = store.sync();
    drop(enqueue(store.remove_closed(removal)));
    let following = store.sync();
    drop(release);
    preceding.await.unwrap();
    following.await.unwrap();

    assert_eq!(store.commits() - before, 3);
    assert_eq!(*durable.borrow(), 2);
    assert!(durable.has_changed().is_err());
    for name in ["root", "child", "leaf"] {
        let id = SessionId::from(name);
        assert!(store.session(&id).unwrap().is_none());
        assert_eq!(store.number(&id), Err(StoreError::UnknownSession(id)));
    }
}

#[tokio::test]
async fn a_waiting_sync_commits_after_one_refill_even_if_writers_keep_arriving() {
    let root = work_root();
    let store = open(root.path());
    let session = opened(&store, "one").await;
    let before = store.commits();
    let start = store.hold();
    store.record(&session, vec![message(10)]).unwrap();
    let waiting = store.sync();
    let applying = store.hold();
    drop(start);
    applying.send(()).unwrap();

    // The first refill ends at the halfway hold.
    for _ in 0..127 {
        store.record(&session, vec![message(10)]).unwrap();
    }
    let halfway = store.hold();
    drop(applying);
    halfway.send(()).unwrap();
    for _ in 0..129 {
        store.record(&session, vec![message(10)]).unwrap();
    }
    let next = store.hold();
    let last = store.sync();
    drop(halfway);
    next.send(()).unwrap();

    // The reader sees the initial append and 127 late appends while
    // the writer is still applying the next transaction.
    assert_eq!(store.commits() - before, 1);
    assert_eq!(store.events(&session, 1, 257).unwrap().len(), 128);
    waiting.await.unwrap();
    drop(next);
    last.await.unwrap();
    assert_eq!(store.commits() - before, 2);
    assert_eq!(store.events(&session, 1, 257).unwrap().len(), 257);
}
