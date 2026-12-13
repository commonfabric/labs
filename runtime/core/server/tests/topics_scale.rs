//! Imports a board larger than one VM array through authenticated batch events
//! and checks the first delivery and subsequent discussion changes.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::Core;
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::{
    Datum, Reference, RowKey, Value,
    client::{self, Event},
    eval::postings::Site,
};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{auth::Auth, http::serve_multi, protocol::*};
use futures_util::SinkExt;
use serde_json::json;
use socket::*;
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpListener, sync::oneshot, time::timeout};
use tokio_tungstenite::tungstenite::Message;

const COUNT: usize = 4222;

fn datum(value: Value) -> Datum {
    Datum::new(value, LabelDictionary::new().public())
}

fn record(fields: impl IntoIterator<Item = Value>) -> Datum {
    datum(Value::Record(
        fields
            .into_iter()
            .enumerate()
            .map(|(i, v)| (i as u32, datum(v)))
            .collect(),
    ))
}

async fn send(
    socket: &mut Socket,
    hash: PlanHash,
    handler: HandlerId,
    sequence: u32,
    argument: Value,
) -> (Vec<Id>, Vec<SubscriptionDelta>) {
    submit(socket, hash, handler, sequence, |event| {
        event.arguments.insert(0, datum(argument));
    })
    .await
}

async fn submit(
    socket: &mut Socket,
    hash: PlanHash,
    handler: HandlerId,
    sequence: u32,
    prepare: impl FnOnce(&mut Event),
) -> (Vec<Id>, Vec<SubscriptionDelta>) {
    let mut event = Event {
        subscription: 1,
        id: sequence.to_le_bytes().to_vec(),
        space: vec![1; 32],
        instance: socket.instance.to_vec(),
        plan: hash,
        handler,
        target: None,
        causes: Default::default(),
        session_values: Default::default(),
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as f64,
        owning_row: None,
        arguments: Default::default(),
        dependencies: vec![],
    };
    prepare(&mut event);
    socket
        .send(Message::Binary(Core::encode_event(&event).unwrap().into()))
        .await
        .unwrap();
    let ServerMessage::Frame(frame) = receive(socket).await else {
        panic!("Expected event frame")
    };
    assert_eq!(frame.outcomes.len(), 1);
    let outcome = &frame.outcomes[0];
    assert_eq!(outcome.client_event_id, event.id);
    let Outcome::Committed { allocations } = &outcome.kind else {
        panic!("Batch {sequence} failed: {:?}", outcome.kind)
    };
    let count = u32::from_le_bytes(allocations[..4].try_into().unwrap()) as usize;
    // Each allocation carries a site, its ordinal, and the committed row ID.
    assert_eq!(allocations.len(), 4 + count * 72);
    let rows = allocations[4..]
        .chunks_exact(72)
        .enumerate()
        .map(|(i, a)| {
            assert_eq!(u64::from_le_bytes(a[32..40].try_into().unwrap()), i as u64);
            Id::from_bytes(a[40..].try_into().unwrap())
        })
        .collect();
    (rows, frame.deltas)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn imports_opens_and_switches_discussions_beyond_the_array_limit() {
    timeout(LIMIT * 20, exercise())
        .await
        .expect("Board import stalled");
}

async fn exercise() {
    let request = CompileRequest {
        entry: "ui.tsx".into(),
        modules: [(
            "ui.tsx".into(),
            include_str!("../../../../base/pattern-language/survey/topics/ui.tsx").into(),
        )]
        .into(),
        lock: None,
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = compile_in_process(&request)
    else {
        panic!("Expected a compiled board")
    };
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    assert!(
        plan.queries
            .values()
            .any(|q| Site::new(&plan, q, 0).is_some())
    );
    let lock = &compiled.updated_lock;
    let relation = RelationId(lock.relations.active["entry#Topics.topics"]);
    let handler = |name: &str| {
        plan.interface.verbs[&VerbId(lock.exports.active[&format!("verb:entry#Topics.{name}")])]
            .handler
    };
    let mut inputs = vec![];
    for (name, r) in &lock.relations.active {
        if let Some((path, _)) = name.split_once('/') {
            for (column, field) in &lock.fields[r].active {
                for kind in ["input", "state"] {
                    if let Some(id) = lock.exports.active.get(&format!("{kind}:{path}.{column}")) {
                        inputs.push([*id, *r, *field]);
                    }
                }
            }
        }
    }
    let dir = tempfile::tempdir_in("/tmp").unwrap();
    let root = dir.path().canonicalize().unwrap();
    let public = root.join("public");
    fs::create_dir(&public).unwrap();
    fs::write(
        root.join(format!("{}.plan", hex(&hash.0))),
        compiled.plan_bytes,
    )
    .unwrap();
    let config = serde_json::from_value(json!({
        "spaces": [{
            "space_id": hex(&[1;32]),
            "sqlite_path": root.join("board.sqlite"),
            "plan_hash": hex(&hash.0)
        }],
        "plans_dir": root, "workers": 1, "readers": 1, "idle_ms": 0,
        "bootstrap": {"inputs": inputs}
    }))
    .unwrap();
    let auth = Auth::new(
        key(99).verifying_key(),
        [key(1).verifying_key()],
        0,
        LIMIT,
        64,
    )
    .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = oneshot::channel();
    let task = tokio::spawn(serve_multi(listener, public, auth, config, async {
        let _ = done.await;
    }));
    let mut importer = authenticate(addr, 1, 1).await;
    importer.instance = bootstrap(addr, &format!("/spaces/{}", hex(&[1; 32])), Some(hash)).await;
    let mut ids = vec![];
    let author = Value::Text("Editor".into());
    let parts = Value::Array(vec![]);
    for start in (0..COUNT).step_by(64) {
        let rows = (start..COUNT.min(start + 64))
            .map(|i| {
                record([
                    author.clone(),
                    Value::Text("Body".into()),
                    parts.clone(),
                    Value::Text(format!("Title [{}]", i + 1).as_str().into()),
                ])
            })
            .collect();
        let (batch, _) = send(
            &mut importer,
            hash,
            handler("file"),
            start as u32,
            Value::Array(rows),
        )
        .await;
        ids.extend(batch);
    }
    assert_eq!(ids.len(), COUNT);
    for (i, chunk) in ids.chunks(32).enumerate() {
        let rows = chunk
            .iter()
            .enumerate()
            .map(|(j, id)| {
                record([
                    author.clone(),
                    parts.clone(),
                    Value::Bool(false),
                    Value::Text(format!("Reply [{}]", i * 32 + j + 1).as_str().into()),
                    Value::Reference(Reference::Row(RowKey { relation, id: *id })),
                ])
            })
            .collect();
        let (batch, _) = send(
            &mut importer,
            hash,
            handler("comment"),
            (COUNT + i) as u32,
            Value::Array(rows),
        )
        .await;
        assert_eq!(batch.len(), chunk.len());
    }
    importer.close(None).await.unwrap();
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut reader, _) = connect_view(addr, 1, hash, 1, false, view).await;
    for (i, number) in [1, COUNT, COUNT / 2, 1].into_iter().enumerate() {
        let (_, deltas) = send(
            &mut reader,
            hash,
            handler("selectTopic"),
            (2 * COUNT + i) as u32,
            Value::Number(Number::new(number as f64)),
        )
        .await;
        assert_eq!(deltas.len(), 1);
        for label in ["Title", "Reply"] {
            let expected = format!("{label} [{number}]")
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            assert!(
                deltas[0]
                    .delta
                    .windows(expected.len())
                    .any(|w| w == expected),
                "missing {label} for {number}"
            );
        }
    }
    // The text controls are local handlers. A browser refreshes the remote
    // list with the changed session fields after handling the input.
    let relation = lock.relations.active["entry#Topics/PerSession"];
    let fields = &lock.fields[&relation].active;
    let principal = key(1).verifying_key().to_bytes();
    let partition = u32::from_le_bytes(principal[..4].try_into().unwrap()).max(1);
    let row = client::session_key(reader.instance, RelationId(relation), partition);
    let (_, deltas) = submit(&mut reader, hash, client::views::REFRESH, 9000, |event| {
        event.target = Some(client::Target::Refresh);
        for (name, value) in [
            ("mode", Value::Enum(1)),
            ("needle", Value::Text("1234".into())),
        ] {
            event
                .session_values
                .insert((row.clone(), FieldId(fields[name])), datum(value));
        }
    })
    .await;
    let hit = "Title [1234]"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    assert!(
        deltas
            .iter()
            .any(|change| change.delta.windows(hit.len()).any(|w| w == hit))
    );
    reader.close(None).await.unwrap();
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}
