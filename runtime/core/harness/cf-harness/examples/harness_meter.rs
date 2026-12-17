//! Private measurement process for harness-kit floors. It provides the SQLite
//! control, prepares a replay log and serves the regular stdio protocol with
//! store options that are unavailable from a deployed command line.

#[cfg(not(target_arch = "wasm32"))]
#[path = "../../store/tests/support/sqlite.rs"]
mod io_meter;

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::io_meter;
    use harness_binary::{
        connection::{self, Access, Admission},
        home::Home,
        service::{Grant, Injected, Service},
    };
    use harness_records::{EventBody, ModelMessage, Timestamp};
    use harness_store::{NewEvent, Store, StoreOptions};
    use std::{
        env,
        io::{Read, Write},
        os::unix::net::UnixStream,
        path::Path,
        sync::Mutex,
        time::Instant,
    };

    fn sqlite(root: &Path, n: usize) {
        let db = rusqlite::Connection::open(root.join("floor.sqlite")).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE log(body BLOB);",
        )
        .unwrap();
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
        io_meter::install(None);
        let store = Store::open(root, StoreOptions::default()).unwrap();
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
        io_meter::checkpoint(root);
        io_meter::take();
        let mut bytes = 0;
        for _ in 0..100 {
            for e in [&response, &outcome] {
                let written = store.record(&session, vec![e.clone()]).unwrap();
                store.sync().await.unwrap();
                bytes += serde_json::to_vec(&written[0]).unwrap().len();
            }
        }
        // Join the writer and close the reader before draining the WAL.
        drop(store);
        io_meter::checkpoint(root);
        let writes = io_meter::take();
        assert!(writes.database > 0 && writes.wal > 0);
        let store = Store::open(root, StoreOptions::default()).unwrap();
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
        io_meter::take();
        let context = store.context_events(&session).unwrap();
        let at = context
            .iter()
            .position(|e| matches!(e.body, EventBody::ContextReplaced(_)))
            .unwrap();
        let reads = io_meter::take();
        assert_eq!(reads.rows, context.len());
        assert_eq!((at, reads.rows - at), (1, 3));
        println!(
            "{}",
            serde_json::json!({
                "written":writes.written(), "database":writes.database, "wal":writes.wal,
                "events":bytes, "since":reads.rows-at, "prompts":at
            })
        );
    }

    static CONTROL: Mutex<Option<UnixStream>> = Mutex::new(None);

    // Wait for the kit to observe the sync before SQLite can wake a
    // follower or let the next model request leave.
    fn synced() -> std::io::Result<()> {
        if let Some(channel) = CONTROL.lock().unwrap().as_mut() {
            channel.write_all(b"S")?;
            channel.read_exact(&mut [0])?;
        }
        Ok(())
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
        let trace = args[1] == "durable";
        if trace {
            io_meter::install(Some(synced));
        }
        let service =
            Service::open_with_store(&home, &configuration, &Injected::default(), options).unwrap();
        if trace {
            *CONTROL.lock().unwrap() = Some(UnixStream::connect(&args[4]).unwrap());
            io_meter::take();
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
        if trace {
            let counts = io_meter::take();
            let mut channel = CONTROL.lock().unwrap().take().unwrap();
            writeln!(
                channel,
                "E{} {} {}",
                counts.syncs, counts.rows, counts.scans
            )
            .unwrap();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[tokio::main]
async fn main() {
    native::run().await;
}

#[cfg(target_arch = "wasm32")]
fn main() {}
