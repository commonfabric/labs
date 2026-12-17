//! A directory importer and an Engine browser edit the same board over separate sockets.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "support/bundle.rs"]
mod bundle;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use std::fs;

use commonfabric_core_abi::Core;
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_exec::{Datum, Value, client};
use commonfabric_core_ir::plan::{
    FieldId, HandlerId, RelationId, VerbId, decode_hashed_executable,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{
    exec_core::Bootstrap,
    http::PlanAssets,
    protocol::{Outcome, ReasonClass, ServerMessage},
};
use commonfabric_core_store::{
    binding::Store,
    events::PrincipalId,
    members::{Role, Subject},
};
use futures_util::SinkExt;
use tokio_tungstenite::tungstenite::Message;

const BOARD: &str = r#"
import {
  handler, pattern, UI, type BlobRef, type Default, type PatternState, type PerSession,
} from "@commonfabric/pattern-language";

type Board = {
  title: Default<string, "">;
  draft: PerSession<Default<string, "">>;
  topics: Default<{ name: string }[], []>;
  files: Default<{ file: BlobRef }[], []>;
};
const file = handler<void, Pick<Board, "title">>((_, s) => {
  s.title = "Filed";
});
const close = handler<void, Pick<Board, "title">>((_, s) => {
  s.title = "Closed";
});
export const Topics = pattern((s: PatternState<Board>) => ({
  file: file(s),
  [UI]: <div>
    <span>{s.title}</span><span>{s.draft}</span>
    <button onClick={close(s)}>Close</button>
    {s.topics.map(topic => <a href={topic}>{topic.name}</a>)}
    {s.files.map(item => <img src={item.file} alt="file"/>)}
  </div>
}));
"#;

async fn send(tab: &mut socket::Socket, event: &client::Event) {
    tab.send(Message::Binary(Core::encode_event(event).unwrap().into()))
        .await
        .unwrap();
}

async fn receipt(tab: &mut socket::Socket, event: &client::Event) -> Outcome {
    let ServerMessage::Frame(frame) = socket::receive(tab).await else {
        panic!("Expected a receipt")
    };
    assert!(frame.deltas.is_empty(), "{frame:?}");
    assert_eq!(frame.outcomes.len(), 1, "{frame:?}");
    assert_eq!(frame.outcomes[0].client_event_id, event.id);
    frame.outcomes.into_iter().next().unwrap().kind
}

async fn expect_update(tab: &mut socket::Socket, author: Option<u8>, text: &str) {
    let message = socket::receive(tab).await;
    let ServerMessage::Frame(frame) = message else {
        panic!("{message:?}")
    };
    assert_eq!(
        frame.outcomes.len(),
        usize::from(author.is_some()),
        "{frame:?}"
    );
    if let Some(id) = author {
        assert_eq!(frame.outcomes[0].client_event_id, [id; 32]);
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
            "{frame:?}"
        );
    }
    assert_eq!(frame.deltas.len(), 1, "{frame:?}");
    assert_eq!(frame.deltas[0].sub_id, 1);
    let expected: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    assert!(
        frame.deltas[0]
            .delta
            .windows(expected.len())
            .any(|w| w == expected),
        "{frame:?}"
    );
}

#[tokio::test]
async fn routes_exported_verbs_and_browser_handlers_on_the_same_board() {
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), BOARD.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let lock = compiled.updated_lock;
    let verb = lock.exports.active["verb:entry#Topics.file"];
    let file_handler = plan.interface.verbs[&VerbId(verb)].handler;
    assert!(!plan.handlers.contains_key(&HandlerId(verb)));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("{}.plan", socket::hex(&hash.0)));
    fs::write(&path, compiled.plan_bytes).unwrap();
    installed::seed(
        dir.path(),
        7,
        &plan,
        PlanAssets::load(&[path]).unwrap(),
        &[1, 2],
        Bootstrap {
            inputs: bundle::singleton_inputs(&lock),
            ..Default::default()
        },
    );
    let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
    store
        .set_member(
            Subject::Principal(PrincipalId(installed::id(3))),
            Some(Role::Reader),
        )
        .unwrap();
    store.park().unwrap();
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let event = |tab: &socket::Socket, id, handler| {
        let mut event = socket::browser_event(tab, 7, hash, &[id; 32]);
        event.arguments.clear();
        event.handler = handler;
        event
    };

    let (mut reader, before) = socket::connect_view(addr, 7, hash, 3, false, view).await;
    let denied = event(&reader, 1, HandlerId(verb));
    send(&mut reader, &denied).await;
    let outcome = receipt(&mut reader, &denied).await;
    assert!(
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::NotFound),
        "{outcome:?}"
    );
    let (mut browser, after) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    assert_eq!(before.positions.space, after.positions.space);

    let (mut importer, token) = socket::open_engine(format!("ws://{addr}/ws"), 2).await;
    let (status, body) = socket::get_with_bearer(
        addr,
        &format!("{}/api/bootstrap", installed::prefix(7)),
        Some(&socket::hex(&token)),
    )
    .await;
    assert_eq!(status, 200);
    let metadata: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        metadata["instances"][0]["instanceId"],
        socket::hex(&browser.instance)
    );
    importer.instance = browser.instance;

    let file = event(&importer, 2, HandlerId(verb));
    send(&mut importer, &file).await;
    let outcome = receipt(&mut importer, &file).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    expect_update(&mut browser, None, "Filed").await;
    expect_update(&mut reader, None, "Filed").await;

    let close = HandlerId(lock.handlers.active["entry#close"]);
    let click = event(&browser, 3, close);
    send(&mut browser, &click).await;
    expect_update(&mut browser, Some(3), "Closed").await;
    expect_update(&mut reader, None, "Closed").await;

    let subscribed = event(&browser, 4, HandlerId(verb));
    send(&mut browser, &subscribed).await;
    expect_update(&mut browser, Some(4), "Filed").await;
    expect_update(&mut reader, None, "Filed").await;

    let click = event(&browser, 5, close);
    send(&mut browser, &click).await;
    expect_update(&mut browser, Some(5), "Closed").await;
    expect_update(&mut reader, None, "Closed").await;

    // A retry returns the receipt without replaying the write.
    send(&mut browser, &subscribed).await;
    let outcome = receipt(&mut browser, &subscribed).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");

    let direct = event(&importer, 6, file_handler);
    send(&mut importer, &direct).await;
    let outcome = receipt(&mut importer, &direct).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    expect_update(&mut browser, None, "Filed").await;
    expect_update(&mut reader, None, "Filed").await;

    let mut refresh = event(&browser, 7, client::views::REFRESH);
    refresh.target = Some(client::Target::Refresh);
    let relation = lock.relations.active["entry#Topics/PerSession"];
    let partition = u32::from_le_bytes(installed::id(1)[..4].try_into().unwrap()).max(1);
    refresh.session_values.insert(
        (
            client::session_key(browser.instance, RelationId(relation), partition),
            FieldId(lock.fields[&relation].active["draft"]),
        ),
        Datum::new(Value::Text("Draft".into()), LabelDictionary::new().public()),
    );
    send(&mut browser, &refresh).await;
    expect_update(&mut browser, Some(7), "Draft").await;
    drop((importer, browser, reader));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}
