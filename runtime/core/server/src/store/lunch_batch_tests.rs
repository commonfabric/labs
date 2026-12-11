//! Checks serial and batched Lunch Poll events against the same durable fixture.

use std::{
    path::Path,
    sync::{Mutex, atomic::Ordering},
};

use rusqlite::params;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use super::{
    Program, Store,
    batch_tests::{TempDirectory, commit_count},
    hash,
};
use crate::{
    Event, Subscribers,
    sequencer::{self, Admission},
};

const POLL: &str = "lunch_poll";
const OPTIONS: [&str; 10] = [
    "noodles",
    "salad",
    "tacos",
    "pizza",
    "sushi",
    "dumplings",
    "soup",
    "curry",
    "sandwiches",
    "falafel",
];
const COLORS: [&str; 3] = ["red", "green", "yellow"];

fn actor(voter: usize) -> String {
    Uuid::from_u128(voter as u128 + 1).to_string()
}

fn token(voter: usize) -> String {
    format!("{voter:064x}")
}

fn open(path: &Path) -> Store {
    let plan = serde_json::from_str(crate::LUNCH_POLL_PLAN).unwrap();
    let program = Program::load(plan, false, true).unwrap();
    Store::open(path, [(POLL.to_owned(), program)].into()).unwrap()
}

fn prime(path: &Path, subscribers: &Subscribers) -> Mutex<Store> {
    let mut store = open(path);
    for voter in 0..=10 {
        store
            .db
            .execute(
                "INSERT INTO sessions(token_hash,actor) VALUES (?1,?2)",
                params![hash(token(voter).as_bytes()), actor(voter)],
            )
            .unwrap();
    }
    assert_eq!(
        store.read(POLL, &actor(10), None).unwrap().reply["revision"],
        0
    );
    let store = Mutex::new(store);
    let joins = (0..10).map(|voter| {
        (
            voter,
            event(
                1000 + voter,
                "join",
                json!({"name":format!("Voter {voter}")}),
            ),
        )
    });
    assert!(
        run(&store, subscribers, joins)
            .iter()
            .all(|(status, _)| *status == 200)
    );
    store
}

fn event(id: usize, action: &str, args: Value) -> Event {
    Event {
        id: Uuid::from_u128(id as u128),
        workload: POLL.to_owned(),
        action: action.to_owned(),
        args,
        instance: None,
    }
}

fn cast(id: usize, option: &str, color: &str) -> Event {
    event(id, "cast", json!({"optionId":option,"color":color}))
}

fn votes() -> impl ExactSizeIterator<Item = (usize, Event)> {
    (0..100).map(|index| match index {
        96 => (10, cast(index, "noodles", "red")), // Never joined.
        97 => (1, cast(index, "noodles", "green")), // Withdraw.
        98 => (0, cast(index, "noodles", "green")), // Recast.
        99 => (0, cast(0, "noodles", "red")),      // Redeliver the original event.
        index => (
            index % 10,
            cast(index, OPTIONS[index / 10], COLORS[index % 3]),
        ),
    })
}

fn run(
    store: &Mutex<Store>,
    subscribers: &Subscribers,
    events: impl ExactSizeIterator<Item = (usize, Event)>,
) -> Vec<(u16, Value)> {
    let (sender, receiver) = mpsc::channel(events.len());
    let replies = events
        .map(|(voter, event)| {
            let (reply, read) = oneshot::channel();
            sender
                .try_send(Admission {
                    fence: None,
                    incoming: None,
                    attachments: None,
                    token: Some(token(voter)),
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
        .map(|reply| {
            let outcome = reply.blocking_recv().unwrap().unwrap();
            (outcome.status, outcome.reply)
        })
        .collect()
}

fn durable_rows(store: &Store, query: &str) -> Vec<String> {
    store
        .db
        .prepare(query)
        .unwrap()
        .query_map([POLL], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn durable_state(store: &Store) -> (Vec<String>, Vec<String>) {
    let rows = durable_rows(
        store,
        "SELECT json_array(relation,row_key,body)
         FROM row_values WHERE workload=?1 AND scope='' ORDER BY relation,row_key",
    );
    let receipts = durable_rows(
        store,
        "SELECT json_array(actor,event_id,request,status,response)
         FROM receipts WHERE workload=?1 AND scope='' ORDER BY actor,event_id",
    );
    (rows, receipts)
}

fn views(store: &mut Store) -> Vec<Value> {
    (0..=10)
        .map(|voter| store.read(POLL, &actor(voter), None).unwrap().reply)
        .collect()
}

#[test]
fn hundred_votes_in_one_commit_match_serial_votes_and_survive_reopen() {
    let directory = TempDirectory::new();
    let serial_path = directory.0.join("serial.sqlite");
    let batched_path = directory.0.join("batched.sqlite");
    let subscribers = Subscribers::default();
    let serial = prime(&serial_path, &subscribers);
    let batched = prime(&batched_path, &subscribers);
    let serial_commits = commit_count(&serial.lock().unwrap().db);
    let batched_commits = commit_count(&batched.lock().unwrap().db);

    let expected = votes()
        .flat_map(|vote| run(&serial, &subscribers, std::iter::once(vote)))
        .collect::<Vec<_>>();
    let actual = run(&batched, &subscribers, votes());
    assert_eq!(actual.len(), 100);
    assert_eq!(actual, expected);
    assert!(actual[..96].iter().all(|(status, _)| *status == 200));
    assert!(actual[97..99].iter().all(|(status, _)| *status == 200));
    assert_eq!(actual[99], actual[0]);
    assert_eq!(actual[96].0, 422);
    assert_eq!(
        actual[96].1["error"],
        json!({
            "code":"refused", "message":"Event precondition failed"
        })
    );
    // Only new receipts require a commit. Retrying an existing receipt writes nothing.
    assert_eq!(serial_commits.load(Ordering::Relaxed), 99);
    assert_eq!(batched_commits.load(Ordering::Relaxed), 1);

    let state = durable_state(&batched.lock().unwrap());
    assert_eq!(state.0.len(), 10 + 10 + 95 + 1); // Options, roster, surviving votes, and the first host claim.
    assert_eq!(state.1.len(), 109); // Joins and distinct vote attempts.
    assert_eq!(state, durable_state(&serial.lock().unwrap()));
    let projected = views(&mut batched.lock().unwrap());
    assert_eq!(projected, views(&mut serial.lock().unwrap()));
    let own = projected[0]["view"]["ownVotes"].as_array().unwrap();
    assert!(own.contains(&json!({"optionId":"noodles","color":"green"})));
    assert!(own.contains(&json!({"optionId":"salad","color":"green"})));
    assert!(
        !projected[1]["view"]["ownVotes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|vote| vote["optionId"] == "noodles")
    );
    assert_eq!(projected[10]["view"]["ownVotes"], json!([]));
    assert_eq!(projected[10]["view"]["joined"], false);
    let ranked_noodles = projected[10]["view"]["ranking"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["$key"] == "noodles")
        .unwrap();
    assert_eq!(
        ranked_noodles,
        &json!({
            "$key":"noodles", "title":"Noodles", "ordinal":0, "red":3, "green":3, "yellow":3
        })
    );

    drop(batched);
    let reopened = Mutex::new(open(&batched_path));
    assert_eq!(views(&mut reopened.lock().unwrap()), projected);
    let replay_commits = commit_count(&reopened.lock().unwrap().db);
    let replayed = run(
        &reopened,
        &subscribers,
        [
            (0, cast(0, "noodles", "red")),
            (10, cast(96, "noodles", "red")),
        ]
        .into_iter(),
    );
    assert_eq!(replayed, [actual[0].clone(), actual[96].clone()]);
    assert_eq!(replay_commits.load(Ordering::Relaxed), 0);
    assert_eq!(durable_state(&reopened.lock().unwrap()), state);
    assert_eq!(views(&mut reopened.lock().unwrap()), projected);
}
