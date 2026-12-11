use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::sync::{broadcast, mpsc, oneshot};

use super::{Program, Store, Turn, hash};
use crate::{Event, Result, Subscribers, sequencer, sequencer::Admission, with_store_lock};
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};
use uuid::Uuid;

const TOPICS: &str = "topics";
const ACTOR: &str = "00000000-0000-4000-8000-000000000001";
const TOKEN: &str = "1000000000000000000000000000000100000000000000000000000000000001";

pub(super) struct TempDirectory(pub(super) PathBuf);

impl TempDirectory {
    pub(super) fn new() -> Self {
        let path = std::env::temp_dir().join(format!("row-batch-tests-{}", Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(super) fn open(path: &Path) -> Store {
    let retained: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../row-patterns/playable/history/topics-v6.json"
    )))
    .unwrap();
    let plan = retained["plan"].clone();
    let program = Program::load(plan, false, false).unwrap();
    Store::open(path, [(TOPICS.to_owned(), program)].into()).unwrap()
}

pub(super) fn prime(path: &Path) -> Store {
    let mut store = open(path);
    store
        .db
        .execute(
            "INSERT INTO sessions(token_hash,actor) VALUES (?1,?2)",
            params![hash(TOKEN.as_bytes()), ACTOR],
        )
        .unwrap();
    let initial = store.read(TOPICS, ACTOR, None).unwrap();
    assert_eq!(initial.reply["revision"], 0);
    assert_eq!(initial.reply["view"]["topics"], json!([]));
    store
}

pub(super) fn filing(number: u128) -> Event {
    Event {
        id: Uuid::from_u128(number),
        workload: TOPICS.to_owned(),
        action: "file".to_owned(),
        args: json!({"title":format!("Topic {number}"),"body":format!("Body {number}")}),
        instance: None,
    }
}

pub(super) fn run_queue(
    store: &Mutex<Store>,
    subscribers: &Subscribers,
    events: impl ExactSizeIterator<Item = Event>,
) -> Vec<Result<Turn>> {
    let (sender, receiver) = mpsc::channel(events.len());
    let replies = events
        .map(|event| {
            let (reply, read) = oneshot::channel();
            sender
                .try_send(Admission {
                    fence: None,
                    incoming: None,
                    attachments: None,
                    token: Some(TOKEN.to_owned()),
                    event,
                    reply,
                })
                .unwrap_or_else(|_| panic!("fixture event did not fit in the queue"));
            read
        })
        .collect::<Vec<_>>();
    drop(sender);
    sequencer::run(receiver, store, subscribers);
    replies
        .into_iter()
        .map(|reply| reply.blocking_recv().unwrap())
        .collect()
}

pub(super) fn commit_count(db: &Connection) -> Arc<AtomicUsize> {
    let count = Arc::new(AtomicUsize::new(0));
    let hook = count.clone();
    db.commit_hook(Some(move || {
        hook.fetch_add(1, Ordering::Relaxed);
        false
    }));
    count
}

pub(super) fn durable_state(path: &Path) -> Value {
    let reader = Connection::open(path).unwrap();
    let revision: i64 = reader
        .query_row(
            "SELECT revision FROM spaces WHERE workload='topics' AND scope=''",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let rows = reader
        .prepare(
            "SELECT relation,row_key,body FROM rows
             WHERE workload='topics' AND scope='' ORDER BY relation,row_key",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    let receipts = reader
        .prepare(
            "SELECT actor,event_id,request,status,response FROM receipts
             WHERE workload='topics' AND scope='' ORDER BY actor,event_id",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, u16>(3)?,
                row.get::<_, String>(4)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    json!({"revision":revision,"rows":rows,"receipts":receipts})
}

fn event_batches(path: &Path) -> Vec<(Value, Value)> {
    let reader = Connection::open(path).unwrap();
    reader
        .prepare(
            "SELECT events,prior_rows FROM event_batches
             WHERE workload='topics' AND scope='' ORDER BY sequence",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .unwrap()
        .map(|row| {
            let (events, prior_rows) = row.unwrap();
            (
                serde_json::from_str(&events).unwrap(),
                serde_json::from_str(&prior_rows).unwrap(),
            )
        })
        .collect()
}

fn assert_no_notice(observer: &mut broadcast::Receiver<String>) {
    assert_eq!(
        observer.try_recv(),
        Err(broadcast::error::TryRecvError::Empty)
    );
}

#[test]
fn queued_filings_match_individual_filings_in_one_commit() {
    let directory = TempDirectory::new();
    let sequential_path = directory.0.join("sequential.sqlite");
    let queued_path = directory.0.join("queued.sqlite");
    let sequential = prime(&sequential_path);
    let queued = prime(&queued_path);
    let sequential_commits = commit_count(&sequential.db);
    let queued_commits = commit_count(&queued.db);
    let sequential = Mutex::new(sequential);
    let queued = Mutex::new(queued);
    let subscribers = Subscribers::default();
    let mut observer = subscribers.subscribe("observer".to_owned()).unwrap();

    let mut expected = Vec::new();
    for index in 1..=100 {
        let outcomes = run_queue(&sequential, &subscribers, std::iter::once(filing(index)));
        let turn = outcomes.into_iter().next().unwrap().unwrap();
        assert_eq!(turn.status, 200);
        assert_eq!(turn.reply, json!({"ok":true,"revision":index as u64}));
        expected.push(turn.reply);
        assert_eq!(observer.try_recv().unwrap(), TOPICS);
        assert_no_notice(&mut observer);
    }

    let actual = run_queue(
        &queued,
        &subscribers,
        (1_u8..=100).map(|index| filing(index.into())),
    );
    let actual = actual
        .into_iter()
        .map(|outcome| {
            let turn = outcome.unwrap();
            assert_eq!(turn.status, 200);
            turn.reply
        })
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
    assert_eq!(observer.try_recv().unwrap(), TOPICS);
    assert_no_notice(&mut observer);
    assert_eq!(sequential_commits.load(Ordering::Relaxed), 100);
    assert_eq!(queued_commits.load(Ordering::Relaxed), 1);

    let state = durable_state(&queued_path);
    assert_eq!(state["revision"], 100);
    assert_eq!(state["receipts"].as_array().unwrap().len(), 100);
    assert_eq!(state, durable_state(&sequential_path));

    let queued_log = event_batches(&queued_path);
    assert_eq!(queued_log.len(), 1);
    let (events, prior_rows) = &queued_log[0];
    let expected_events = (1..=100).map(|index| index.to_string()).collect::<Vec<_>>();
    assert_eq!(events, &json!(expected_events));
    assert_eq!(prior_rows["numbers"], json!({"last":{"number":0}}));
    let created_topics = prior_rows["topics"].as_object().unwrap();
    assert_eq!(created_topics.len(), 100);
    assert!(created_topics.values().all(Value::is_null));

    let sequential_log = event_batches(&sequential_path);
    assert_eq!(sequential_log.len(), 100);
    for (index, ((events, prior), expected_event)) in
        sequential_log.iter().zip(expected_events).enumerate()
    {
        assert_eq!(events, &json!([expected_event]));
        assert_eq!(prior["numbers"], json!({"last":{"number":index}}));
    }
}

#[test]
fn failure_writing_second_receipt_rolls_back_queue_and_allows_exact_retry() {
    let directory = TempDirectory::new();
    let path = directory.0.join("rollback.sqlite");
    let store = prime(&path);
    // Receipt insertion follows row patches, so failing here tests rollback of both filings.
    store
        .db
        .execute_batch(&format!(
            "CREATE TRIGGER fail_second_receipt BEFORE INSERT ON receipts
             WHEN NEW.event_id='{}'
             BEGIN SELECT RAISE(ABORT, 'injected receipt write failure'); END;",
            filing(2).id
        ))
        .unwrap();
    let before = durable_state(&path);
    let commits = commit_count(&store.db);
    let store = Mutex::new(store);
    let subscribers = Subscribers::default();
    let mut observer = subscribers.subscribe("observer".to_owned()).unwrap();

    let failed = run_queue(
        &store,
        &subscribers,
        (1_u8..=2).map(|index| filing(index.into())),
    );
    assert_eq!(failed.len(), 2);
    for outcome in failed {
        assert!(matches!(outcome, Err(failure) if failure.status.as_u16() == 500));
    }
    assert_eq!(durable_state(&path), before);
    assert_eq!(commits.load(Ordering::Relaxed), 0);
    assert!(event_batches(&path).is_empty());
    assert_no_notice(&mut observer);

    store
        .lock()
        .unwrap()
        .db
        .execute_batch("DROP TRIGGER fail_second_receipt")
        .unwrap();
    let retried = run_queue(
        &store,
        &subscribers,
        (1_u8..=2).map(|index| filing(index.into())),
    );
    for (index, result) in retried.into_iter().enumerate() {
        let turn = result.unwrap();
        assert_eq!(turn.status, 200);
        assert_eq!(turn.reply, json!({"ok":true,"revision":index + 1}));
    }
    let after = durable_state(&path);
    assert_ne!(after["rows"], before["rows"]);
    assert_eq!(after["revision"], 2);
    assert_eq!(after["receipts"].as_array().unwrap().len(), 2);
    let retried_log = event_batches(&path);
    assert_eq!(retried_log.len(), 1);
    assert_eq!(retried_log[0].0, json!(["3", "4"]));
    assert_eq!(observer.try_recv().unwrap(), TOPICS);
    assert_no_notice(&mut observer);

    let repeated = run_queue(
        &store,
        &subscribers,
        (1_u8..=2).map(|index| filing(index.into())),
    );
    for (index, result) in repeated.into_iter().enumerate() {
        let turn = result.unwrap();
        assert_eq!(turn.reply, json!({"ok":true,"revision":index + 1}));
        assert!(turn.change.is_none());
    }
    assert_eq!(durable_state(&path), after);
    assert_eq!(event_batches(&path), retried_log);
    assert_no_notice(&mut observer);
}

#[test]
fn evaluator_refusal_keeps_its_receipt_between_successful_filings() {
    let directory = TempDirectory::new();
    let path = directory.0.join("refusal.sqlite");
    let store = prime(&path);
    let commits = commit_count(&store.db);
    let store = Mutex::new(store);
    let subscribers = Subscribers::default();
    let mut observer = subscribers.subscribe("observer".to_owned()).unwrap();
    let mut invalid = filing(2);
    invalid.args["title"] = json!("  ");

    let replies = run_queue(
        &store,
        &subscribers,
        [filing(1), invalid, filing(3)].into_iter(),
    )
    .into_iter()
    .map(|outcome| {
        let turn = outcome.unwrap();
        (turn.status, turn.reply["revision"].as_i64().unwrap())
    })
    .collect::<Vec<_>>();
    assert_eq!(replies, vec![(200, 1), (422, 1), (200, 2)]);
    let state = durable_state(&path);
    assert_eq!(state["revision"], 2);
    assert_eq!(state["receipts"][1][3], 422);
    assert_eq!(commits.load(Ordering::Relaxed), 1);
    let log = event_batches(&path);
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].0, json!(["1", "2", "3"]));
    assert_eq!(
        log[0].1,
        json!({"numbers":{"last":{"number":0}},"topics":{"[1]":null,"[2]":null}})
    );
    assert_eq!(observer.try_recv().unwrap(), TOPICS);
    assert_no_notice(&mut observer);
}

#[test]
fn panic_rolls_back_and_next_store_use_reopens_the_connection() {
    let directory = TempDirectory::new();
    let path = directory.0.join("panic.sqlite");
    let store = prime(&path);
    store
        .db
        .execute_batch("CREATE TEMP TABLE original_connection(marker INTEGER)")
        .unwrap();
    let before = durable_state(&path);
    let store = Mutex::new(store);

    let failed = with_store_lock(&store, |store| -> Result<()> {
        let tx = store
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE spaces SET revision=1 WHERE workload='topics' AND scope=''",
            [],
        )?;
        panic!("injected failure after SQLite update");
    });
    assert!(matches!(failed, Err(failure) if failure.status.as_u16() == 500));
    assert_eq!(durable_state(&path), before);
    assert!(event_batches(&path).is_empty());
    assert!(store.lock().unwrap().needs_reopen);

    let marker_count = with_store_lock(&store, |store| {
        Ok(store.db.query_row(
            "SELECT count(*) FROM sqlite_temp_schema WHERE name='original_connection'",
            [],
            |row| row.get::<_, i64>(0),
        )?)
    })
    .unwrap();
    assert_eq!(marker_count, 0);
    assert!(!store.lock().unwrap().needs_reopen);

    let subscribers = Subscribers::default();
    let mut observer = subscribers.subscribe("observer".to_owned()).unwrap();
    let outcomes = run_queue(&store, &subscribers, std::iter::once(filing(1)));
    assert_eq!(
        outcomes.into_iter().next().unwrap().unwrap().reply["revision"],
        1
    );
    assert_eq!(
        durable_state(&path)["receipts"].as_array().unwrap().len(),
        1
    );
    assert_eq!(observer.try_recv().unwrap(), TOPICS);
    assert_no_notice(&mut observer);
}

#[test]
fn durable_signed_zero_survives_batch_log_and_reopen() {
    let directory = TempDirectory::new();
    let path = directory.0.join("signed-zero.sqlite");
    let workload = "measurements";
    let program = Program::load(
        json!({
            "tables":{"sample":{"write":"writer","fields":{"data":"json"}}},
            "initial":{"sample":{"same":{"data":{"reading":[-0.0]}}}},
            "events":{"save":[{"op":"put","table":"sample","key":"same",
                "fields":{"data":{"$":"arg","name":"data"}}}]},
            "view":{"samples":{"$":"rows","table":"sample","project":["data"]}}
        }),
        false,
        false,
    )
    .unwrap();
    let programs = BTreeMap::from([(workload.to_owned(), program)]);
    let mut store = Store::open(&path, programs.clone()).unwrap();
    let (actor, token) = store.register().unwrap();
    let read = |store: &mut Store| {
        let reply = store.read(workload, &actor, None).unwrap().reply;
        let value = reply["view"]["samples"][0]["data"]["reading"][0]
            .as_f64()
            .unwrap()
            .to_bits();
        (value, reply["revision"].as_u64().unwrap())
    };
    assert_eq!(read(&mut store), ((-0.0f64).to_bits(), 0));
    let save = |store: &mut Store, sign| {
        let (reply, _) = oneshot::channel();
        let turn = store
            .submit(&[Admission {
                fence: None,
                incoming: None,
                attachments: None,
                token: Some(token.clone()),
                event: Event {
                    id: Uuid::new_v4(),
                    workload: workload.into(),
                    action: "save".into(),
                    args: json!({"data":{"reading":[sign]}}),
                    instance: None,
                },
                reply,
            }])
            .unwrap()
            .pop()
            .unwrap()
            .unwrap();
        assert_eq!(turn.status, 200, "{}", turn.reply);
    };
    for (value, revision) in [(0.0f64, 1), (0.0, 1), (-0.0, 2)] {
        save(&mut store, value);
        assert_eq!(read(&mut store), (value.to_bits(), revision));
    }
    let previous: String = store
        .db
        .query_row(
            "SELECT prior_rows FROM event_batches ORDER BY sequence DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let previous: Value = serde_json::from_str(&previous).unwrap();
    assert_eq!(
        previous["sample"]["same"]["data"]["reading"][0]
            .as_f64()
            .unwrap()
            .to_bits(),
        0
    );
    drop(store);

    let mut reopened = Store::open(&path, programs).unwrap();
    assert_eq!(read(&mut reopened), ((-0.0f64).to_bits(), 2));
    let stored: String = reopened
        .db
        .query_row(
            "SELECT body FROM rows WHERE workload=? AND relation='sample' AND row_key='same'",
            [workload],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, r#"{"data":{"reading":[-0.0]}}"#);
}
