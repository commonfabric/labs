//! Structural work of a real turn, observed at the store and model boundaries.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]
mod support;

use harness_binary::{
    connection::{self, Access, Admission},
    home::Home,
    service::{Grant, Injected, Service},
};
use harness_kit::binary::Connection;
use harness_loop::Work;
use harness_store::StoreWork;
use serde_json::json;
use std::{
    os::unix::net::UnixStream,
    sync::{Mutex, OnceLock, mpsc},
};
use support::*;

#[derive(Default)]
struct Counts {
    rows: usize,
    syncs: usize,
    encodings: usize,
    contexts: usize,
}

static COUNTS: OnceLock<Mutex<Counts>> = OnceLock::new();
static DROPPED: OnceLock<mpsc::Sender<()>> = OnceLock::new();

fn counts() -> std::sync::MutexGuard<'static, Counts> {
    COUNTS.get_or_init(Default::default).lock().unwrap()
}

#[test]
fn t_htest_3_a_read_step_and_an_idle_session() {
    let mut response = calls("list_flavors", json!({}));
    response["respond"]["message"]["text"] = json!("a".repeat(4096));
    let mut tool = bakery();
    tool.calls[0].outcome.view.as_mut().unwrap().text =
        vec![harness_records::Span::Text("b".repeat(10240))];
    let world = World::with_endpoint(vec![held(response), held(says("Done."))], tool, 0);
    world.configure(
        &json!({"gateways":{"kit":{"credential":{"kind":"none","owner":null,"variable":null}}}}),
    );
    let home = Home::open(Some(world.place.home().into())).unwrap();
    let config = home.configuration().unwrap();
    let (tx, rx) = mpsc::channel();
    DROPPED.set(tx).unwrap();
    harness_loop::OBSERVER
        .set(|work| match work {
            Work::Load => counts().contexts += 1,
            Work::Drop => {
                counts().contexts -= 1;
                DROPPED.get().unwrap().send(()).unwrap();
            }
            Work::Encode => counts().encodings += 1,
        })
        .unwrap();
    harness_store::OBSERVER
        .set(|work| match work {
            StoreWork::Read(n) => counts().rows += n,
            StoreWork::Sync => counts().syncs += 1,
            StoreWork::Durable(_) => {}
        })
        .unwrap();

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
    let session = client.open(None).unwrap().session;
    counts().rows = 0;
    client.say(&session, &"p".repeat(256 * 1024)).unwrap();
    assert!(world.gateway.wait_for_step(0, LIMIT));
    assert_eq!(counts().contexts, 1);
    let read = counts().rows;
    assert_eq!(read, client.get(&session).unwrap().next_position as usize);
    counts().syncs = 0;
    world.gateway.release(0);
    assert!(world.gateway.wait_for_step(1, LIMIT));
    assert_eq!(counts().syncs, 2);
    assert_eq!(counts().encodings, world.gateway.recorded().len());
    assert_eq!(world.endpoint.as_ref().unwrap().calls().len(), 1);
    world.gateway.release(1);
    rx.recv_timeout(LIMIT).unwrap();
    assert_eq!(counts().contexts, 0);
    let end = client.get(&session).unwrap().next_position;
    counts().rows = 0;
    let follow = client.follow(&session, end - 1);
    let events = client.events(&follow, |events| !events.is_empty());
    assert_eq!(events[0]["kind"], "run-completed");
    assert_eq!(counts().rows, 1);
    caller.shutdown(std::net::Shutdown::Write).unwrap();
    client.connection.end();
    drop(client);
    server_thread.join().unwrap();

    tokio::runtime::Runtime::new()
        .unwrap()
        .block_on(check_growth(&world, &session));
}

/// Keep the same 256 KiB turn prompt across replacements. Copy the step
/// from the running harness and vary history and session count independently.
async fn check_growth(world: &World, session: &harness_records::SessionId) {
    use harness_records::{ContextReplaced, EventBody, EventKind, ReplacementMethod};
    use harness_store::{NewEvent, NewSession, Store, StoreOptions};
    let store = Store::open(
        world.store().parent().unwrap(),
        StoreOptions {
            sync: false,
            ..Default::default()
        },
    )
    .unwrap();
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
    let mut total = 1;
    for size in [10, 1000, 10000] {
        while total < size {
            let mut snapshot = snapshot.clone();
            snapshot.session = format!("growth-{total}").into();
            let id = snapshot.session.clone();
            store
                .create(NewSession {
                    snapshot,
                    opened: copy(EventKind::SessionOpened),
                    salt: None,
                })
                .await
                .unwrap();
            total += 1;
            if let Some(steps) = [10, 200, 2000].get(populated.len()) {
                let mut history = vec![copy(EventKind::TurnStarted)];
                for _ in 0..*steps {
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
                store.record(&id, history).unwrap();
                store.sync().await.unwrap();
                populated.push((id, last));
            }
        }
        for (id, last) in &populated {
            counts().rows = 0;
            let restored = store.context_events(id).unwrap();
            assert_eq!(
                restored.iter().map(|e| e.position).collect::<Vec<_>>(),
                [1, *last]
            );
            assert_eq!(counts().rows, 2, "{id} with {size} sessions");
            counts().rows = 0;
            assert_eq!(store.events(id, *last, 100).unwrap().len(), 1);
            assert_eq!(counts().rows, 1, "{id} with {size} sessions");
        }
    }
}
