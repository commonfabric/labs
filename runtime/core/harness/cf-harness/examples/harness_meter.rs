//! Private measurement process for harness_floors. It provides the SQLite
//! control, prepares a replay log and serves the regular stdio protocol with
//! store options that are unavailable from a deployed command line.

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use harness_binary::{
        connection::{self, Access, Admission},
        home::Home,
        service::{Grant, Injected, Service},
    };
    use harness_records::{EventBody, ModelMessage, Timestamp};
    use harness_store::{NewEvent, Store, StoreOptions};
    use std::{env, path::Path, time::Instant};

    fn sqlite(root: &Path, n: usize) {
        let db = rusqlite::Connection::open(root.join("floor.sqlite")).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA wal_autocheckpoint=0; CREATE TABLE log(body BLOB);").unwrap();
        let mut append = db
            .prepare("INSERT INTO log VALUES (zeroblob(1024))")
            .unwrap();
        let times: Vec<_> = (0..n)
            .map(|_| {
                let start = Instant::now();
                assert_eq!(append.execute([]).unwrap(), 1);
                start.elapsed().as_secs_f64() * 1000.
            })
            .collect();
        println!("{}", serde_json::json!(times));
    }

    async fn replay(root: &Path, n: usize) {
        let store = Store::open(root, StoreOptions::default()).unwrap();
        let session = store.sessions().unwrap().pop().unwrap().id;
        let mut events = Vec::new();
        for position in 1..=n {
            let mut event = NewEvent {
                time: Timestamp(1),
                turn: None,
                run: None,
                labels: None,
                body: EventBody::ModelMessage(ModelMessage {
                    response: "response".into(),
                    attempt: "attempt".into(),
                    text: Some(String::new()),
                    calls: vec![],
                    raw: None,
                }),
            };
            let sample = harness_records::Event {
                schema: harness_records::Stamp::current(),
                id: format!("{session}-e{position}").into(),
                session: session.clone(),
                position: position as u64,
                time: event.time,
                turn: None,
                run: None,
                labels: None,
                body: event.body.clone(),
            };
            if let EventBody::ModelMessage(message) = &mut event.body {
                message.text = Some("x".repeat(1024 - serde_json::to_vec(&sample).unwrap().len()));
            }
            events.push(event);
        }
        let recorded = store.record(&session, events).unwrap();
        store.sync().await.unwrap();
        assert!(
            recorded
                .iter()
                .all(|event| serde_json::to_vec(event).unwrap().len() == 1024)
        );
    }

    async fn growth(root: &Path) {
        use harness_records::{ContextReplaced, ReplacementMethod};
        let store = Store::open(
            root,
            StoreOptions {
                checkpoint_pages: u32::MAX,
                ..Default::default()
            },
        )
        .unwrap();
        let session = store.sessions().unwrap().pop().unwrap().id;
        let events = store.events(&session, 0, 100).unwrap();
        let sample = |kind| {
            let e = events.iter().find(|e| e.body.kind() == kind).unwrap();
            NewEvent {
                time: e.time,
                turn: e.turn.clone(),
                run: e.run.clone(),
                body: e.body.clone(),
                labels: e.labels.clone(),
            }
        };
        let response = sample(harness_records::EventKind::ModelMessage);
        let outcome = sample(harness_records::EventKind::ToolCallOutcome);
        let wal = || {
            std::fs::metadata(root.join("store.sqlite-wal"))
                .unwrap()
                .len()
        };
        // Warm the WAL header before taking its size.
        store.record(&session, vec![response.clone()]).unwrap();
        store.sync().await.unwrap();
        let before = wal();
        let mut bytes = 0;
        for _ in 0..100 {
            for e in [&response, &outcome] {
                let written = store.record(&session, vec![e.clone()]).unwrap();
                store.sync().await.unwrap();
                bytes += serde_json::to_vec(&written[0]).unwrap().len();
            }
        }
        let written = wal() - before;
        let replacement = NewEvent {
            body: EventBody::ContextReplaced(ContextReplaced {
                method: ReplacementMethod::Summary,
                summary: Some("summary".into()),
                raw: None,
            }),
            ..response.clone()
        };
        store
            .record(&session, vec![replacement, response, outcome])
            .unwrap();
        store.sync().await.unwrap();
        use std::sync::atomic::{AtomicUsize, Ordering};
        static ROWS: AtomicUsize = AtomicUsize::new(0);
        harness_store::OBSERVER
            .set(|work| {
                if let harness_store::StoreWork::Read(n) = work {
                    ROWS.fetch_add(n, Ordering::Relaxed);
                }
            })
            .unwrap();
        let context = store.context_events(&session).unwrap();
        let at = context
            .iter()
            .position(|e| matches!(e.body, EventBody::ContextReplaced(_)))
            .unwrap();
        println!(
            "{}",
            serde_json::json!({"written":written,"events":bytes,"since":ROWS.load(Ordering::Relaxed)-at,"prompts":at})
        );
    }

    pub async fn run() {
        let args: Vec<_> = env::args().collect();
        let path = Path::new(&args[if args[2] == "--home" { 3 } else { 2 }]);
        match args[1].as_str() {
            "growth" => return growth(path).await,
            "sqlite" => return sqlite(path, args[3].parse().unwrap()),
            "replay" => return replay(path, args[3].parse().unwrap()).await,
            "durable" | "no-sync" => {}
            _ => panic!("Unknown measurement"),
        }
        let home = Home::open(Some(path.into())).unwrap();
        let configuration = home.configuration().unwrap();
        let options = StoreOptions {
            sync: args[1] == "durable",
            ..StoreOptions::default()
        };
        let service =
            Service::open_with_store(&home, &configuration, &Injected::default(), options).unwrap();
        if args[4] == "trace" {
            harness_loop::OBSERVER.set(trace).unwrap();
            harness_store::OBSERVER.set(trace).unwrap();
        }
        let access = Access {
            admission: Admission::Trusted(Grant::standard_io(&configuration)),
            #[cfg(feature = "faults")]
            faults: Default::default(),
        };
        connection::serve(
            service.clone(),
            tokio::io::stdin(),
            tokio::io::stdout(),
            access,
        )
        .await;
        service.stop().await.unwrap();
        for (ns, event) in TRACE.lock().unwrap().drain(..) {
            eprintln!("{ns} {event}");
        }
    }

    // Avoid writing to the file in the interval being measured.
    static TRACE: std::sync::Mutex<Vec<(u128, String)>> = std::sync::Mutex::new(Vec::new());

    fn trace(work: impl std::fmt::Debug) {
        let ns = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        TRACE.lock().unwrap().push((ns, format!("{work:?}")));
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::main]
async fn main() {
    native::run().await;
}

#[cfg(target_arch = "wasm32")]
fn main() {}
