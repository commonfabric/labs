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
    protocol::{Outcome, ServerMessage},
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
async fn publishes_an_unsubscribed_verb_to_the_browser_and_accepts_its_handler_and_refresh() {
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
    assert!(plan.interface.verbs.contains_key(&VerbId(verb)));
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
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let (mut browser, _) = socket::connect_view(
        addr,
        7,
        hash,
        1,
        false,
        lock.views.active["entry#Topics.[UI]"],
    )
    .await;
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
    let mut file = socket::browser_event(&importer, 7, hash, &[1; 32]);
    file.arguments.clear();
    file.handler = HandlerId(verb);
    send(&mut importer, &file).await;
    let outcome = socket::outcome(&mut importer, &file.id).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    expect_update(&mut browser, None, "Filed").await;

    let mut close = socket::browser_event(&browser, 7, hash, &[2; 32]);
    close.arguments.clear();
    close.handler = HandlerId(lock.handlers.active["entry#close"]);
    send(&mut browser, &close).await;
    expect_update(&mut browser, Some(2), "Closed").await;

    let mut refresh = socket::browser_event(&browser, 7, hash, &[3; 32]);
    refresh.arguments.clear();
    refresh.handler = client::views::REFRESH;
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
    expect_update(&mut browser, Some(3), "Draft").await;
    drop((importer, browser));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}
