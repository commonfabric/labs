//! Structural work of a real turn, observed at the store and model boundaries.

#![deny(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]
#[allow(unsafe_code)]
#[path = "../../store/tests/support/sqlite.rs"]
mod sqlite;
mod support;

use harness_binary::{
    connection::{self, Access, Admission},
    home::Home,
    service::{Grant, Injected, Service},
};
use harness_kit::binary::Connection;
use harness_loop::Work;
use harness_records::SessionId;
use serde_json::json;
use std::{
    os::unix::net::UnixStream,
    sync::{
        OnceLock,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};
use support::*;

static CONTEXTS: AtomicUsize = AtomicUsize::new(0);
static DROPPED: OnceLock<mpsc::Sender<()>> = OnceLock::new();

#[test]
fn t_htest_3_a_read_step_and_an_idle_session() {
    let mut response = calls("list_flavors", json!({}));
    response["respond"]["message"]["text"] = json!("a".repeat(4096));
    let mut tool = bakery();
    tool.calls[0].outcome.view.as_mut().unwrap().text =
        vec![harness_records::Span::Text("b".repeat(10240))];
    let world = World::with_endpoint(
        (0..10)
            .flat_map(|_| [held(response.clone()), held(says("Done."))])
            .collect(),
        tool,
        0,
    );
    world.configure(
        &json!({"gateways":{"kit":{"credential":{"kind":"none","owner":null,"variable":null}}}}),
    );
    let (tx, rx) = mpsc::channel();
    DROPPED.set(tx).unwrap();
    harness_loop::OBSERVER
        .set(|work| match work {
            Work::Load => {
                CONTEXTS.fetch_add(1, Ordering::SeqCst);
            }
            Work::Drop => {
                CONTEXTS.fetch_sub(1, Ordering::SeqCst);
                DROPPED.get().unwrap().send(()).unwrap();
            }
        })
        .unwrap();
    sqlite::install(None);
    let (session, first) = serve(&world, |client| {
        let session = client.open(None).unwrap().session;
        let first = measure(&world, client, &session, 0, 0, &rx);
        (session, first)
    });
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(first.check(&world));
    let mut total = 1;
    let mut work = Vec::new();
    for (batch, size) in [10, 1000, 10000].into_iter().enumerate() {
        let populated = runtime.block_on(seed(&world, &session, total, size));
        total = size;
        sqlite::checkpoint(world.store().parent().unwrap());
        let mut steps = Vec::new();
        serve(&world, |client| {
            let keys: Vec<_> = populated.iter().map(|(id, _)| id.as_str()).collect();
            client.connect(None, &keys).unwrap();
            for (index, (id, last)) in populated.into_iter().enumerate() {
                steps.push(measure(
                    &world,
                    client,
                    &id,
                    1 + batch * 3 + index,
                    last,
                    &rx,
                ));
            }
        });
        for step in steps {
            work.push(step.instructions);
            runtime.block_on(step.check(&world));
        }
    }
    // An index range scan can return one row and still walk the log.
    // Allow the variation of landing at the end of the index.
    eprintln!("Turn start through first request, SQLite VM instructions: {work:?}");
    let least = *work.iter().min().unwrap();
    assert!(
        least > 0 && work.iter().all(|&steps| steps <= least + least / 10),
        "{work:?}"
    );
}

fn serve<T>(world: &World, test: impl FnOnce(&mut Client) -> T) -> T {
    let home = Home::open(Some(world.place.home().into())).unwrap();
    let config = home.configuration().unwrap();
    let (caller, server) = UnixStream::pair().unwrap();
    server.set_nonblocking(true).unwrap();
    let server_thread = std::thread::spawn(move || {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let service = Service::open(&home, &config, &Injected::default()).unwrap();
            let (rx, tx) = tokio::net::UnixStream::from_std(server)
                .unwrap()
                .into_split();
            connection::serve(
                service.clone(),
                rx,
                tx,
                Access {
                    admission: Admission::Trusted(Grant::standard_io(&config)),
                    #[cfg(feature = "faults")]
                    faults: Default::default(),
                },
            )
            .await;
            service.stop().await.unwrap();
        });
    });
    let mut client = Client {
        connection: Connection::new(caller.try_clone().unwrap(), caller.try_clone().unwrap()),
    };
    let result = test(&mut client);
    caller.shutdown(std::net::Shutdown::Write).unwrap();
    client.connection.end();
    drop(client);
    server_thread.join().unwrap();

    result
}

fn measure(
    world: &World,
    client: &mut Client,
    session: &SessionId,
    index: usize,
    replacement: u64,
    rx: &mpsc::Receiver<()>,
) -> ReadStep {
    let first = index * 2;
    let prompt = "p".repeat(256 * 1024);
    sqlite::take();
    client
        .say(session, if index == 0 { &prompt } else { "continue" })
        .unwrap();
    assert!(world.gateway.wait_for_step(first, LIMIT));
    assert_eq!(CONTEXTS.load(Ordering::SeqCst), 1);
    let read = sqlite::take();
    let next = client.get(session).unwrap().next_position;
    // Cold sessions additionally read the opening kind for integrity and
    // the last event's conversation label. One prompt precedes the summary.
    let expected = if index == 0 {
        next
    } else {
        2 + 1 + next - replacement
    };
    assert_eq!(read.rows as u64, expected, "{session}");
    assert_eq!(read.scans, 0);
    assert!(read.syncs > 0);
    let request = &world.gateway.recorded()[first];
    let view = request.view(world.gateway.names()).unwrap();
    assert!(view.texts().contains(&prompt.as_str()));
    if index != 0 {
        assert!(view.texts().iter().any(|text| {
            serde_json::from_str::<serde_json::Value>(text).is_ok_and(|v| v["summary"] == "summary")
        }));
    }
    sqlite::take();
    world.gateway.release(first);
    assert!(world.gateway.wait_for_step(first + 1, LIMIT));
    let step = sqlite::take();
    assert_eq!(step.syncs, 2);
    let through = client.get(session).unwrap().next_position;
    let requests = world.gateway.recorded();
    assert_eq!(requests.len(), first + 2);
    for request in &requests[first..] {
        assert_eq!(request.wire_bodies().unwrap(), 1);
    }
    assert_eq!(world.endpoint.as_ref().unwrap().calls().len(), index + 1);
    world.gateway.release(first + 1);
    rx.recv_timeout(LIMIT).unwrap();
    assert_eq!(CONTEXTS.load(Ordering::SeqCst), 0);
    let end = client.get(session).unwrap().next_position;
    sqlite::take();
    let follow = client.follow(session, end - 1);
    let events = client.events(&follow, |events| !events.is_empty());
    assert_eq!(events[0]["kind"], "run-completed");
    let follow = sqlite::take();
    assert_eq!((follow.rows, follow.scans), (1, 0));
    ReadStep {
        session: session.clone(),
        from: next,
        through,
        written: step.written(),
        instructions: read.instructions,
    }
}

struct ReadStep {
    session: SessionId,
    from: u64,
    through: u64,
    written: u64,
    instructions: usize,
}

impl ReadStep {
    async fn check(&self, world: &World) {
        let root = world.store();
        let store = harness_store::Store::open(root.parent().unwrap(), Default::default()).unwrap();
        let events = store
            .events(&self.session, self.from, self.through - self.from)
            .unwrap();
        let bytes = events
            .iter()
            .map(|e| serde_json::to_vec(e).unwrap().len() as u64)
            .sum::<u64>();
        self.budget(self.written, bytes);

        // Replay the measured step's two durable batches over the HTEST-4
        // window, including the cost of draining the WAL to the database.
        let response = events
            .iter()
            .position(|e| matches!(e.body, harness_records::EventBody::ModelMessage(_)))
            .unwrap();
        let rows: Vec<_> = events
            .into_iter()
            .map(|e| harness_store::NewEvent {
                time: e.time,
                turn: e.turn,
                run: e.run,
                labels: e.labels,
                body: e.body,
            })
            .collect();
        let (message, outcomes) = rows.split_at(response + 1);
        assert!(
            outcomes
                .iter()
                .any(|e| matches!(e.body, harness_records::EventBody::ToolCallOutcome(_)))
        );
        sqlite::checkpoint(root.parent().unwrap());
        sqlite::take();
        let mut bytes = 0;
        for _ in 0..100 {
            for batch in [message, outcomes] {
                for event in store.record(&self.session, batch.to_vec()).unwrap() {
                    bytes += serde_json::to_vec(&event).unwrap().len() as u64;
                }
                store.sync().await.unwrap();
            }
        }
        sqlite::checkpoint(root.parent().unwrap());
        let window = sqlite::take();
        assert!(window.wal > 0 && window.database > 0 && window.syncs >= 200);
        self.budget(window.written(), bytes);
    }

    fn budget(&self, written: u64, bytes: u64) {
        assert!(
            written > 0 && written <= 4 * bytes,
            "{}: {written} written for {bytes} event bytes",
            self.session
        );
    }
}

/// Seed fresh histories at each size so the measured turns all start with
/// the same retained prompt, replacement and terminal event.
async fn seed(
    world: &World,
    session: &SessionId,
    total: usize,
    size: usize,
) -> Vec<(SessionId, u64)> {
    use futures_util::{StreamExt, stream};
    use harness_records::{ContextReplaced, EventBody, EventKind, ReplacementMethod};
    use harness_store::{NewEvent, NewSession, Store, StoreOptions};
    let store = Store::open(world.store().parent().unwrap(), StoreOptions::default()).unwrap();
    let snapshot = store.session(session).unwrap().unwrap().snapshot;
    let events = store.events(session, 0, 100).unwrap();
    let copy = |kind| {
        let event = events.iter().find(|e| e.body.kind() == kind).unwrap();
        NewEvent {
            time: event.time,
            turn: event.turn.clone(),
            run: event.run.clone(),
            labels: event.labels.clone(),
            body: event.body.clone(),
        }
    };
    let mut populated = Vec::new();
    stream::iter(total..size)
        .for_each_concurrent(128, |number| {
            let mut snapshot = snapshot.clone();
            snapshot.session = format!("growth-{number}").into();
            snapshot.idempotency_key = Some(snapshot.session.as_str().into());
            let new = NewSession {
                snapshot,
                opened: copy(EventKind::SessionOpened),
                salt: None,
            };
            let store = &store;
            async move {
                store.create(new).await.unwrap();
            }
        })
        .await;
    for (index, steps) in [10, 200, 2000].into_iter().enumerate() {
        let id: SessionId = format!("growth-{}", total + index).into();
        let mut history = vec![copy(EventKind::TurnStarted)];
        for _ in 0..steps {
            history.push(copy(EventKind::ModelMessage));
            history.push(copy(EventKind::ToolCallOutcome));
        }
        history.push(NewEvent {
            body: EventBody::ContextReplaced(ContextReplaced {
                method: ReplacementMethod::Summary,
                summary: Some("summary".into()),
                raw: None,
            }),
            ..copy(EventKind::ModelMessage)
        });
        let last = history.len() as u64;
        history.push(copy(EventKind::RunCompleted));
        store.record(&id, history).unwrap();
        store.sync().await.unwrap();
        populated.push((id, last));
    }
    assert_eq!(store.sessions().unwrap().len(), size);
    populated
}
