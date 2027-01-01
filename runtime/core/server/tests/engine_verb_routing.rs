//! Exported verbs share a socket with Engine and directory subscriptions.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "support/bundle.rs"]
mod bundle;
#[path = "support/event_paths.rs"]
mod event_paths;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/gesture.rs"]
mod gesture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;
#[path = "support/stopped.rs"]
mod stopped;

use std::fs;

use commonfabric_core_abi::Core;
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
};
use commonfabric_core_exec::{
    Datum, Value, client,
    space_instance::{Session, SpaceInstance},
};
use commonfabric_core_ir::plan::{
    FieldId, HandlerId, Number, PlanHash, RelationId, VerbId, ViewId, decode_hashed_executable,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_protocol::{
    describe::row_binding,
    payload::{Changes, Edit, Field, MIXED_FRAME, RowBinding, decode_projection},
    wire::Reader,
};
use commonfabric_core_server::{
    exec_core::Bootstrap,
    http::PlanAssets,
    protocol::{
        ClientMessage, FirstMessage, FrameMessage, Outcome, ReasonClass, Refusal, ServerMessage,
        SubscribeMessage, Unsupported, ViewWindow,
    },
};
use commonfabric_core_store::{
    binding::{SourceFiles, SourcePlan, Store},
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
    expect_subscription_update(tab, &[1], author, text).await;
}

async fn expect_subscription_update(
    tab: &mut socket::Socket,
    subscriptions: &[u32],
    author: Option<u8>,
    text: &str,
) -> FrameMessage {
    let frame = expect_frame(tab, subscriptions, author).await;
    let written = frame
        .deltas
        .iter()
        .find(|d| d.sub_id == subscriptions[0])
        .unwrap();
    assert!(contains(&written.delta, text), "{frame:?}");
    frame
}

async fn expect_frame(
    tab: &mut socket::Socket,
    subscriptions: &[u32],
    author: Option<u8>,
) -> FrameMessage {
    let message = socket::receive(tab).await;
    let ServerMessage::Frame(frame) = message else {
        panic!("{message:?}")
    };
    check_frame(frame, subscriptions, author)
}

fn check_frame(frame: FrameMessage, subscriptions: &[u32], author: Option<u8>) -> FrameMessage {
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
    let mut ids = frame.deltas.iter().map(|d| d.sub_id).collect::<Vec<_>>();
    ids.sort_unstable();
    assert_eq!(ids, subscriptions, "{frame:?}");
    frame
}

fn contains(bytes: &[u8], text: &str) -> bool {
    let encoded: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.windows(encoded.len()).any(|w| w == encoded)
}

fn compile_board(source: &str) -> Box<commonfabric_core_compiler::CompiledPlan> {
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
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
    compiled
}

fn seed_board() -> (tempfile::TempDir, PlanHash, PlanLock, HandlerId) {
    seed_export(false)
}

fn board_export(source: &str, collide: bool) -> Box<commonfabric_core_compiler::CompiledPlan> {
    let mut compiled = compile_board(source);
    // Source locks reserve IDs across namespaces. A wire plan can use the
    // same number for two distinct operations.
    if collide {
        let (mut plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
        let lock = &compiled.updated_lock;
        let old = VerbId(lock.exports.active["verb:entry#Topics.file"]);
        let new = VerbId(lock.handlers.active["entry#close"]);
        let export = plan.interface.verbs.remove(&old).unwrap();
        plan.handlers
            .get_mut(&export.handler)
            .unwrap()
            .exported_verb = Some(new);
        plan.interface.verbs.insert(new, export);
        compiled.plan_bytes = commonfabric_core_ir::plan::encode_executable(&plan).unwrap();
    }
    compiled
}

fn seed_export(collide: bool) -> (tempfile::TempDir, PlanHash, PlanLock, HandlerId) {
    seed_source(BOARD, collide)
}

/// Installs a pattern and the patterns it creates for members 1 and 2.
fn seed_pattern(source: &str) -> (tempfile::TempDir, PlanHash, PlanLock) {
    let compiled = compile_board(source);
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let write = |hash: &[u8; 32], bytes: &[u8]| {
        let path = dir.path().join(format!("{}.plan", socket::hex(hash)));
        fs::write(&path, bytes).unwrap();
        path
    };
    let mut paths = compiled
        .links
        .iter()
        .map(|link| write(&link.plan_hash, &link.plan_bytes))
        .collect::<Vec<_>>();
    paths.push(write(&hash.0, &compiled.plan_bytes));
    installed::seed(
        dir.path(),
        7,
        &plan,
        PlanAssets::load(&paths).unwrap(),
        &[1, 2],
        Bootstrap {
            inputs: bundle::singleton_inputs(&compiled.updated_lock),
            ..Default::default()
        },
    );
    (dir, hash, compiled.updated_lock)
}

fn seed_source(source: &str, collide: bool) -> (tempfile::TempDir, PlanHash, PlanLock, HandlerId) {
    let compiled = board_export(source, collide);
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let lock = compiled.updated_lock;
    let verb = if collide {
        lock.handlers.active["entry#close"]
    } else {
        lock.exports.active["verb:entry#Topics.file"]
    };
    let file_handler = plan.interface.verbs[&VerbId(verb)].handler;
    assert_eq!(plan.handlers.contains_key(&HandlerId(verb)), collide);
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
            inputs: bundle::singleton_inputs(&lock)
                .into_iter()
                .filter(|[input, _, _]| {
                    plan.inputs[&commonfabric_core_ir::plan::InputId(*input)]
                        .wish
                        .is_none()
                })
                .collect(),
            ..Default::default()
        },
    );
    (dir, hash, lock, file_handler)
}

async fn board_caller(addr: std::net::SocketAddr) -> socket::Socket {
    let (mut caller, token) = socket::open_engine(format!("ws://{addr}/ws"), 2).await;
    let (status, body) = socket::get_with_bearer(
        addr,
        &format!("{}/api/bootstrap", installed::prefix(7)),
        Some(&socket::hex(&token)),
    )
    .await;
    assert_eq!(status, 200);
    let metadata: serde_json::Value = serde_json::from_slice(&body).unwrap();
    caller.instance = hex::decode(metadata["instances"][0]["instanceId"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    caller
}

#[tokio::test]
async fn an_endless_loop_is_refused_and_the_next_event_runs() {
    let source = BOARD
        .replace("file: file(s),", "file: file(s), close: close(s),")
        .replace(
            r#"s.title = "Filed";"#,
            r#"s.title = "Filed"; for (;;) { if (s.title === "Closed") break; }"#,
        );
    let (dir, hash, lock, _) = seed_source(&source, false);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let mut caller = board_caller(addr).await;
    for (id, name) in [(1, "file"), (2, "close"), (3, "file")] {
        let mut event = socket::browser_event(&caller, 7, hash, &[id; 32]);
        event.handler = HandlerId(lock.exports.active[&format!("verb:entry#Topics.{name}")]);
        event.arguments.clear();
        send(&mut caller, &event).await;
        let outcome = receipt(&mut caller, &event).await;
        if name == "file" {
            assert!(
                matches!(&outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::Budget),
                "{outcome:?}"
            );
        } else {
            assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        }
    }
    drop(caller);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_template_writer_does_not_require_a_press_for_a_colliding_export() {
    let source = BOARD
        .replace("type BlobRef", "type TrustedActionWrite, type BlobRef")
        .replace(
            "type Board = {",
            r#"type Board = { closed: TrustedActionWrite<Default<string, "">, typeof close,"Close","Room">;"#,
        )
        .replace(
            r#"Pick<Board, "title">>((_, s) => {
  s.title = "Closed";"#,
            r#"Pick<Board, "closed">>((_, s) => {
  s.closed = "Closed";"#,
        )
        .replace("<button onClick", r#"<button data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Close" discloses={[s.title]} onClick"#);
    let (dir, hash, lock, _) = seed_source(&source, true);
    let bytes = fs::read(dir.path().join(format!("{}.plan", socket::hex(&hash.0)))).unwrap();
    let (plan, _) = decode_hashed_executable(&bytes).unwrap();
    let file = lock.handlers.active["entry#close"];
    assert!(plan.interface.reviewed_writers.contains(&HandlerId(file)));
    installed::home(dir.path(), 1);
    let (addr, stop, task) = installed::serve_with_policy(dir.path(), Default::default()).await;
    let mut caller = board_caller(addr).await;
    let mut call = socket::browser_event(&caller, 7, hash, &[1; 32]);
    call.handler = HandlerId(file);
    call.arguments.clear();
    send(&mut caller, &call).await;
    let outcome = receipt(&mut caller, &call).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    drop(caller);
    let open = socket::agent(addr, 1, commonfabric_core_identity::Scope::ALL).await;
    let (mut tab, _) = socket::view_in(
        open,
        addr,
        7,
        hash,
        false,
        lock.views.active["entry#Topics.[UI]"],
    )
    .await;
    let mut press = socket::browser_event(&tab, 7, hash, &[2; 32]);
    press.handler = HandlerId(file);
    press.arguments.clear();
    send(&mut tab, &press).await;
    let refused = receipt(&mut tab, &press).await;
    assert!(
        matches!(&refused, Outcome::Rejected {reason} | Outcome::Refused {reason} if reason.class() == ReasonClass::Evidence),
        "{refused:?}"
    );
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_directory_export_and_mounted_handler_can_share_a_number() {
    let (dir, hash, lock, _) = seed_export(true);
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
    let (mut caller, token) = socket::open_engine(format!("ws://{addr}/ws"), 2).await;
    let (status, _) = socket::get_with_bearer(
        addr,
        &format!("{}/api/bootstrap", installed::prefix(7)),
        Some(&socket::hex(&token)),
    )
    .await;
    assert_eq!(status, 200);
    caller.instance = browser.instance;
    let event = |tab: &socket::Socket, n| {
        let mut e = socket::browser_event(tab, 7, hash, &[n; 32]);
        e.arguments.clear();
        e.handler = HandlerId(lock.handlers.active["entry#close"]);
        e
    };
    let call = event(&caller, 1);
    send(&mut caller, &call).await;
    assert!(matches!(
        receipt(&mut caller, &call).await,
        Outcome::Committed { .. }
    ));
    expect_update(&mut browser, None, "Filed").await;
    let click = event(&browser, 2);
    send(&mut browser, &click).await;
    expect_update(&mut browser, Some(2), "Closed").await;
    drop((caller, browser));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_history_fork_after_the_last_unsubscribe_keeps_the_directory_session() {
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_exec::space_instance::SpaceVerbId;
    use commonfabric_core_server::{
        protocol::{EventMessage, UnsubscribeMessage, call},
        resolve::space_instance,
    };

    let (dir, hash, lock, _) = seed_board();
    let store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let reserved = space_instance(&store).unwrap();
    let base = store.read(|s| s.image_positions()).unwrap().batch;
    store.park().unwrap();
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut browser, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    for request in [
        ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 1 }),
        ClientMessage::Event(EventMessage {
            space: installed::id(7).to_vec(),
            instance: reserved.as_bytes().to_vec(),
            handler: SpaceVerbId::Branch as u32,
            client_event_id: vec![1; 32],
            plan: None,
            created_at_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis() as f64,
            arguments: arguments(&[(1, call::Value::Bytes(base.to_le_bytes().to_vec()))].into())
                .unwrap(),
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        }),
    ] {
        browser
            .send(Message::Binary(request.encode().unwrap().into()))
            .await
            .unwrap();
    }
    let reply = socket::receive(&mut browser).await;
    assert!(
        matches!(&reply, ServerMessage::Frame(frame)
        if matches!(frame.outcomes[0].kind, Outcome::Committed { .. })),
        "{reply:?}"
    );
    let instance = browser.instance;
    subscribe_view(&mut browser, instance, view, 2, 10).await;
    drop(browser);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn signed_export_and_handler_with_the_same_number_on_one_mount() {
    signed_calls(true).await;
}

#[tokio::test]
async fn both_ordinary_and_explicit_calls_reach_an_unambiguous_verb() {
    signed_calls(false).await;
}

#[tokio::test]
async fn a_delegated_browser_distinguishes_a_control_from_the_verb_with_its_number() {
    let link = socket::delegation(1, commonfabric_core_identity::Scope::ALL);
    signed_session_calls(true, socket::AGENT, &[link]).await;
}

async fn signed_calls(collide: bool) {
    signed_session_calls(collide, 1, &[]).await;
}

async fn signed_session_calls(collide: bool, signer: u8, chain: &[Vec<u8>]) {
    use commonfabric_core_identity::sha256;
    use commonfabric_core_protocol::interaction as wire;

    let (dir, hash, lock, _) = seed_export(collide);
    installed::home(dir.path(), 1);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let (tab, token, session) = socket::signed_session(addr, signer, chain).await;
    let (mut browser, _) = socket::view_in(
        (tab, token),
        addr,
        7,
        hash,
        false,
        lock.views.active["entry#Topics.[UI]"],
    )
    .await;
    let close = lock.handlers.active["entry#close"];
    let file = if collide {
        close
    } else {
        lock.exports.active["verb:entry#Topics.file"]
    };
    let mut actions = vec![
        (1, wire::Authority::Export, file, "Filed"),
        (2, wire::Authority::Ordinary, close, "Closed"),
    ];
    if !collide {
        actions.push((3, wire::Authority::Ordinary, file, "Filed"));
    }
    for (id, authority, handler, title) in actions {
        let mut signed = wire::Signed {
            request_id: id.into(),
            session_slot: session.session_slot,
            space: socket::key(7).public_key().to_vec(),
            body: wire::Body::Invoke(wire::Invocation {
                branch: None,
                client_event_id: vec![id; 32],
                event_seq: id.into(),
                created_at_ms: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_millis() as u64,
                action: wire::Action::Event(Box::new(wire::Event {
                    target: wire::Target {
                        instance: browser.instance,
                        handler,
                        owning_row: None,
                    },
                    plan_hash: hash.0,
                    arguments: vec![0; 4],
                    authority,
                    session_scope_values: vec![],
                    dependencies: vec![],
                    after_burst_id: None,
                    sealed_burst: None,
                    statement: vec![],
                })),
            }),
            signature: vec![],
        };
        signed.signature = socket::key(signer)
            .try_sign_cose(
                &signed
                    .payload(session.session_anchor, None, sha256)
                    .unwrap(),
            )
            .unwrap()
            .to_vec();
        browser
            .send(Message::Binary(signed.encode().unwrap().into()))
            .await
            .unwrap();
        expect_update(&mut browser, Some(id), title).await;
    }
    drop(browser);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_control_uses_the_role_and_verb_of_its_own_handler() {
    use commonfabric_core_identity::{Covered, Role as Ceiling, Scope};
    let source = BOARD.replace(
        "<button onClick={close(s)}>",
        "<button onClick={file(s)}>File</button><button onClick={close(s)}>",
    );
    let (dir, hash, lock, file) = seed_source(&source, true);
    let bytes = fs::read(dir.path().join(format!("{}.plan", socket::hex(&hash.0)))).unwrap();
    let (plan, _) = decode_hashed_executable(&bytes).unwrap();
    installed::home(dir.path(), 1);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let close = HandlerId(lock.handlers.active["entry#close"]);
    let reader = Scope {
        role: Ceiling::Reader,
        ..Scope::ALL
    };
    let only_file = Scope {
        verbs: Covered::Only(vec![(plan.header.lineage.0, "file".into())]),
        ..Scope::ALL
    };
    for (id, scope, handler, allowed) in [
        (1, reader, close, false),
        (2, only_file.clone(), close, false),
        (3, only_file, file, true),
        (4, Scope::ALL, close, true),
    ] {
        let agent = socket::agent(addr, 1, scope).await;
        let (mut tab, _) = socket::view_in(agent, addr, 7, hash, false, view).await;
        let mut action = socket::browser_event(&tab, 7, hash, &[id; 32]);
        action.arguments.clear();
        action.handler = handler;
        send(&mut tab, &action).await;
        if allowed {
            expect_update(
                &mut tab,
                Some(id),
                if handler == close { "Closed" } else { "Filed" },
            )
            .await;
        } else {
            let refused = receipt(&mut tab, &action).await;
            assert!(
                matches!(&refused, Outcome::Rejected {reason} | Outcome::Refused {reason} if reason.class() == ReasonClass::SCOPE),
                "{refused:?}"
            );
        }
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

fn board_that_wishes_for_a_topic() -> String {
    BOARD
        .replace("type BlobRef", "type Wish, type BlobRef")
        .replace(
            "type Board = {",
            r#"type Board = { topic?: Wish<string,"home","topic">;"#,
        )
        .replace(
            r#"Pick<Board, "title">>((_, s) => {
  s.title = "Closed";"#,
            r#"Pick<Board, "title" | "topic">>((_, s) => {
  s.title = s.topic ?? "No topic";"#,
        )
}

#[tokio::test]
async fn an_optional_wish_distinguishes_a_missing_home_from_one_outside_the_session() {
    use commonfabric_core_identity::{Covered, Scope};
    let source = board_that_wishes_for_a_topic();
    let (dir, hash, lock, _) = seed_source(&source, false);
    installed::home(dir.path(), 1);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let here = Scope {
        spaces: Covered::Only(vec![socket::key(7).did().clone()]),
        ..Scope::ALL
    };
    for (id, scope) in [(1, here), (2, Scope::ALL)] {
        let open = socket::agent(addr, 1, scope).await;
        let (mut tab, _) = socket::view_in(
            open,
            addr,
            7,
            hash,
            false,
            lock.views.active["entry#Topics.[UI]"],
        )
        .await;
        let mut action = socket::browser_event(&tab, 7, hash, &[id; 32]);
        action.handler = HandlerId(lock.handlers.active["entry#close"]);
        action.arguments.clear();
        if id == 1 {
            let denied = settle(&mut tab, &action).await;
            assert!(
                matches!(&denied, Outcome::Refused {reason} if reason.class() == ReasonClass::SCOPE),
                "{denied:?}"
            );
        } else {
            // The first turn can still hold the Home. Send the same press
            // again when the server says the Home can answer.
            let start = std::time::Instant::now();
            let frame = loop {
                send(&mut tab, &action).await;
                let ServerMessage::Frame(frame) = socket::receive(&mut tab).await else {
                    panic!("Expected the outcome of the press")
                };
                let Outcome::Busy { retry_after_ms } = frame.outcomes[0].kind else {
                    break check_frame(frame, &[1], Some(id));
                };
                assert_eq!(frame.outcomes.len(), 1);
                assert_eq!(frame.outcomes[0].client_event_id, action.id);
                assert!(frame.deltas.is_empty());
                assert!(start.elapsed().as_secs() < 90, "Home stayed busy");
                tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
            };
            assert!(contains(&frame.deltas[0].delta, "No topic"), "{frame:?}");
        }
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_read_limit_hides_even_the_absence_of_a_home_export() {
    let source = board_that_wishes_for_a_topic()
        .replace(
            r#"title: Default<string, "">"#,
            r#"title: Default<string, "Board">"#,
        )
        .replace("{s.draft}", r#"{s.topic ?? "No topic"}"#);
    let (dir, hash, lock, _) = seed_source(&source, false);
    installed::home(dir.path(), 1);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (owner, first) = socket::connect_view(addr, 7, hash, 1, true, view).await;
    assert!(contains(&first.rows, "No topic"));

    // Person 2 reads the board, but the Home of person 1 is private.
    let limited = commonfabric_core_identity::Scope {
        reads: Some(vec![socket::key(2).did().clone()]),
        ..commonfabric_core_identity::Scope::ALL
    };
    let (mut agent, _) = socket::agent(addr, 1, limited).await;
    let request = socket::subscribe(
        installed::id(7).to_vec(),
        owner.instance.to_vec(),
        true,
        view,
    );
    agent
        .send(Message::Binary(request.encode().unwrap().into()))
        .await
        .unwrap();
    // Only the part of the page that reads the wish is withheld.
    let ServerMessage::First(page) = socket::receive(&mut agent).await else {
        panic!("Expected the readable part of the board");
    };
    assert!(contains(&page.rows, "Board"));
    assert!(!contains(&page.rows, "No topic"));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_wish_outside_scope_does_not_wait_for_a_closed_home() {
    use commonfabric_core_identity::{Covered, Scope};
    let source = board_that_wishes_for_a_topic();
    let (dir, hash, lock, _) = seed_source(&source, false);
    installed::home(dir.path(), 1);
    let file = installed::path(dir.path(), 1);
    fs::rename(&file, file.with_extension("aside")).unwrap();
    fs::create_dir(&file).unwrap();
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let scope = Scope {
        spaces: Covered::Only(vec![socket::key(7).did().clone()]),
        ..Scope::ALL
    };
    let url = format!("ws://{addr}/ws");
    let (caller, token, _) = socket::open_session(
        url,
        1,
        socket::browser(),
        &[],
        None,
        vec!["base".into()],
        Some(scope.encode().unwrap()),
    )
    .await;
    let (mut caller, _) = socket::view_in(
        (caller, token),
        addr,
        7,
        hash,
        false,
        lock.views.active["entry#Topics.[UI]"],
    )
    .await;
    let mut event = socket::browser_event(&caller, 7, hash, &[1; 32]);
    event.handler = HandlerId(lock.handlers.active["entry#close"]);
    event.arguments.clear();
    let denied = settle(&mut caller, &event).await;
    assert!(
        matches!(&denied, Outcome::Refused {reason} if reason.class() == ReasonClass::SCOPE),
        "{denied:?}"
    );
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn private_editor_releases_only_its_bound_field_on_mount_and_update() {
    let source = r#"
import { handler, pattern, UI, type Confidential, type CurrentPrincipal,
  type Default, type PatternState, type PerUser } from "@commonfabric/pattern-language";
type Preference<T> = PerUser<Confidential<T,readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal
}]>>;
type Settings = {
  name: Preference<Default<string,"Initial">>;
  other: Preference<Default<string,"Unrelated">>;
};
const edit = handler<{detail:{value:string}}, Pick<Settings,"name">>(({detail},s)=>{
  s.name = detail.value;
});
const file = handler<void, Pick<Settings,"name">>((_,s)=>{ s.name = "Updated"; });
export const Topics = pattern((s:PatternState<Settings>)=>({
  file:file(s),
  [UI]:<div><cf-input value={s.name} oncf-input={edit(s)}/>
    <button onClick={file(s)}>Update</button></div>
}));
"#;
    let (dir, hash, lock, file) = seed_source(source, false);
    installed::home(dir.path(), 1);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut tab, first) = socket::connect_view(addr, 7, hash, 1, true, view).await;
    assert!(contains(&first.rows, "Initial"));
    assert!(!contains(&first.rows, "Unrelated"));
    let limited = commonfabric_core_identity::Scope {
        reads: Some(vec![socket::key(2).did().clone()]),
        ..commonfabric_core_identity::Scope::ALL
    };
    // The only input on this page needs the private name. A limit to the
    // other member covers the space but cannot supply that input.
    let (mut agent, _) = socket::agent(addr, 1, limited).await;
    let request = socket::subscribe(
        socket::key(7).did().digest().to_vec(),
        tab.instance.to_vec(),
        true,
        view,
    );
    agent
        .send(Message::Binary(request.encode().unwrap().into()))
        .await
        .unwrap();
    assert!(
        matches!(socket::receive(&mut agent).await, ServerMessage::Refusal(reply) if reply.reason == Refusal::Refused)
    );
    drop(agent);
    // An agent with access to just this space sees the person's own rows
    // here, including later changes, without access to the person's Home.
    let here = commonfabric_core_identity::Scope {
        spaces: commonfabric_core_identity::Covered::Only(vec![socket::key(7).did().clone()]),
        ..commonfabric_core_identity::Scope::ALL
    };
    let open = socket::agent(addr, 1, here).await;
    let (mut scoped, page) = socket::view_in(open, addr, 7, hash, true, view).await;
    assert!(contains(&page.rows, "Initial"));
    assert!(!contains(&page.rows, "Unrelated"));
    let mut update = socket::browser_event(&tab, 7, hash, &[1; 32]);
    update.handler = file;
    update.arguments.clear();
    send(&mut tab, &update).await;
    let frame = expect_subscription_update(&mut tab, &[1], Some(1), "Updated").await;
    assert!(!contains(&frame.deltas[0].delta, "Unrelated"));
    deliver(first, frame);
    let frame = expect_subscription_update(&mut scoped, &[1], None, "Updated").await;
    assert!(!contains(&frame.deltas[0].delta, "Unrelated"));
    deliver(page, frame);
    drop(scoped);
    drop(tab);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn routes_exported_verbs_and_browser_handlers_on_the_same_board() {
    let (dir, hash, lock, file_handler) = seed_board();
    let verb = lock.exports.active["verb:entry#Topics.file"];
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
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::Role(Role::Writer)),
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

    // Reusing a one-shot ID must leave only the live subscription in
    // each of the subsequent write deliveries.
    for request_id in [80, 81] {
        let once = SubscribeMessage {
            sub_id: 2,
            request_id,
            space: installed::id(7).to_vec(),
            instance: browser.instance.to_vec(),
            view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        }
        .encode_read(&commonfabric_core_server::protocol::ReadOptions {
            once: true,
            ..Default::default()
        })
        .unwrap();
        browser.send(Message::Binary(once.into())).await.unwrap();
        assert!(
            matches!(socket::receive(&mut browser).await, ServerMessage::First(m) if m.sub_id == 2 && m.request_id == request_id)
        );
    }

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
    refresh.session_values.fields.insert(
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

/// The optional space wish makes Inbox depend on the Topics root.
fn install_inbox(dir: &std::path::Path) -> (PlanHash, PlanLock, [u8; 32]) {
    let source = r#"
import {
  handler, pattern, UI, type Default, type PatternState, type Wish,
} from "@commonfabric/pattern-language";
type Board = {
  title: Default<string, "">;
  entries: Default<{ name: string }[], []>;
  topic?: Wish<string, "space", "topic">;
};
const file = handler<void, Pick<Board, "title" | "entries">>((_, s) => {
  s.title = "Filed";
  s.entries.push({ name: "Letter" });
});
export const Inbox = pattern((s: PatternState<Board>) => ({
  file: file(s),
  listing: s.entries.slice(0, 10),
  [UI]: <span>{s.topic ?? s.title}</span>
}));
"#;
    install_inbox_source(dir, source)
}

fn install_inbox_source(dir: &std::path::Path, source: &str) -> (PlanHash, PlanLock, [u8; 32]) {
    let compiled = compile_board(source);
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let lock = compiled.updated_lock;
    let mut store = Store::open(installed::path(dir, 7)).unwrap();
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.as_bytes().to_vec())].into(),
        lock: lock.to_json().unwrap().into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &plan,
                entry: "main.tsx",
                export: "Inbox",
                debug: Some(&compiled.debug_frame),
            }],
            &files.record("test").unwrap(),
            Some(&files),
        )
        .unwrap();
    let mut core = SpaceInstance::open(store, false).unwrap();
    let session = Session {
        principal: PrincipalId(installed::id(1)),
        session_signing_key: installed::id(1),
        acts_for: false,
    };
    let other = core
        .instantiate_event(
            session,
            plan.header.lineage,
            &Default::default(),
            false,
            9,
            Some((&[4; 32], 1)),
        )
        .unwrap()
        .instance_id;
    core.into_store().unwrap().park().unwrap();

    (hash, lock, *other.as_bytes())
}

#[test]
fn a_browser_seeks_both_private_windows() {
    if std::env::var_os("CF_INBOX_CHILD").is_some() {
        open_private_windows();
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let log = data.path().join("work.jsonl");
    assert!(
        std::process::Command::new(std::env::current_exe().unwrap())
            .env("CF_INBOX_CHILD", "1")
            .env("CF_WORK_LOG", &log)
            .args([
                "--exact",
                "a_browser_seeks_both_private_windows",
                "--nocapture"
            ])
            .status()
            .unwrap()
            .success()
    );
    let work = fs::read_to_string(log).unwrap();
    let mut requests = work
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap());
    let first = requests.find(|r| r["request"] == "subscribe").unwrap();
    let select = requests.next().unwrap();
    assert_eq!(select["request"], "event");
    // The independent load oracle also reads the full snapshot.
    if std::env::var_os("CF_CHECK_LOADS").is_none() {
        for record in [first, select] {
            let rows = record["rows_decoded"].as_u64().unwrap()
                + record["writer"]["rows_decoded"].as_u64().unwrap();
            assert!(rows <= 5, "{work}");
        }
    }
}

/// The rows of the list and the open pages of each measurement.
const LISTS: [(u32, u8); 6] = [(10, 1), (100, 1), (1000, 1), (10, 3), (100, 3), (1000, 3)];

/// The page of an instance loads a list when it first shows it. A change to one
/// row then reads that row, however long the list is.
#[test]
fn a_page_reads_only_the_changed_row_of_a_long_list() {
    check_list_reads("a_page_reads_only_the_changed_row_of_a_long_list", false);
}

/// A press through the directory also keeps the list between events, even
/// when another thread updates a second page.
#[test]
fn a_directory_press_keeps_the_rows_of_an_open_list() {
    check_list_reads("a_directory_press_keeps_the_rows_of_an_open_list", true);
}

fn check_list_reads(name: &str, directory: bool) {
    if std::env::var_os("CF_LIST_CHILD").is_some() {
        change_long_lists(directory);
        return;
    }
    let data = tempfile::tempdir().unwrap();
    let log = data.path().join("work.jsonl");
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .env("CF_LIST_CHILD", "1")
        .env("CF_WORK_LOG", &log)
        .args(["--exact", name, "--nocapture"])
        .status();
    assert!(status.unwrap().success());
    let work = fs::read_to_string(log).unwrap();
    let reads: Vec<_> = work
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .filter(|record| record["request"] == "event")
        .map(|event| {
            let total = |field: &str| {
                event[field].as_u64().unwrap() + event["writer"][field].as_u64().unwrap()
            };
            (total("rows_read"), total("rows_decoded"))
        })
        .collect();
    // One event fills each list, and four change it. The last two repeat the
    // first two, which can also do work that is done only once.
    assert_eq!(reads.len(), 5 * LISTS.len(), "{work}");
    let mut alone = vec![];
    let mut decoded = std::collections::BTreeMap::new();
    for ((rows, pages), reads) in LISTS.into_iter().zip(reads.chunks(5)) {
        let [(added, add_rows), (changed, change_rows)] = [reads[3], reads[4]];
        decoded
            .entry(pages)
            .or_insert_with(Vec::new)
            .push([add_rows, change_rows]);
        eprintln!("{rows} rows, {pages} pages: {added} reads to add, {changed} to change");
        if pages == 1 {
            alone.push([added, changed]);
        }
    }
    // The independent load oracle also reads the full snapshot.
    if std::env::var_os("CF_CHECK_LOADS").is_none() {
        if directory {
            for series in decoded.values() {
                assert!(
                    series.iter().all(|reads| *reads == series[0]),
                    "{decoded:?}"
                );
            }
        } else {
            assert!(alone.iter().all(|reads| *reads == alone[0]), "{alone:?}");
        }
    }
}

#[tokio::main]
async fn change_long_lists(directory: bool) {
    for (rows, pages) in LISTS {
        change_a_list(rows, pages, directory).await;
    }
}

async fn change_a_list(rows: u32, pages: u8, directory: bool) {
    let source = r#"
import {handler, pattern, UI, type Default, type PatternState} from "@commonfabric/pattern-language";
interface State { rows: Default<{key:number; text:string}[], []> }
const fill = handler<{count:number}, State>(({count}, s) => {
  for (let i = 0; i < count; i += 1) s.rows.push({key:i, text:"Row"});
});
const add = handler<void, State>((_, s) => { s.rows.push({key:-1, text:"Added"}); });
const change = handler<void, State>((_, s) => {
  const row = s.rows.find(r => r.key === 7);
  if (row !== undefined) row.text = row.text + " changed";
});
export const Inbox = pattern((s: PatternState<State>) => ({
  fill: fill(s),
  [UI]: <div>
    <button onClick={add(s)}>Add</button><button onClick={change(s)}>Change</button>
    <p>{`${s.rows.length} rows`}</p>
    {s.rows.map(r => <p>{r.text}</p>)}
  </div>
}));
"#;
    let (dir, ..) = seed_board();
    let (hash, lock, instance) = install_inbox_source(dir.path(), source);
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let forced = Arc::new(AtomicUsize::new(0));
    let policy = commonfabric_core_server::directory::CreationPolicy {
        force_directory: directory.then(|| forced.clone()),
        ..Default::default()
    };
    let (addr, stop, task) = installed::serve_with_policy(dir.path(), policy).await;
    let mut writer = socket::authenticate(addr, 7, 1).await;
    writer.instance = instance;
    let mut fill = socket::browser_event(&writer, 7, hash, &[8; 32]);
    let count = Value::Number(Number::new(f64::from(rows)));
    let count = Datum::new(count, LabelDictionary::new().public());
    fill.arguments.clear();
    fill.arguments.insert(0, count);
    fill.handler = HandlerId(lock.exports.active["verb:entry#Inbox.fill"]);
    send(&mut writer, &fill).await;
    let outcome = receipt(&mut writer, &fill).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    drop(writer);

    let view = lock.views.active["entry#Inbox.[UI]"];
    let mut tabs = vec![];
    for page in 0..pages {
        let reader = socket::authenticate(addr, 7, 1 + page % 2).await;
        let space = installed::id(7).to_vec();
        let (tab, first) =
            socket::subscription(reader, space, instance.to_vec(), false, view).await;
        let mut core = Core::default();
        let first = ServerMessage::First(first).encode().unwrap();
        let painted = socket::paint(&mut core, &first);
        assert!(contains(&painted, &format!("{rows} rows")));
        tabs.push((tab, core));
    }
    forced.store(0, Ordering::Relaxed);
    let [added, more] = [1, 2].map(|n| format!("{} rows", rows + n));
    for (id, name, shown) in [
        (9, "add", added.as_str()),
        (10, "change", "Row changed"),
        (11, "add", more.as_str()),
        (12, "change", "Row changed changed"),
    ] {
        let mut press = socket::browser_event(&tabs[0].0, 7, hash, &[id; 32]);
        press.handler = HandlerId(lock.handlers.active[&format!("entry#{name}")]);
        press.arguments.clear();
        send(&mut tabs[0].0, &press).await;
        for (page, (tab, core)) in tabs.iter_mut().enumerate() {
            let frame = expect_frame(tab, &[1], (page == 0).then_some(id)).await;
            let message = ServerMessage::Frame(frame).encode().unwrap();
            let painted = socket::paint(core, &message);
            assert!(contains(&painted, shown), "{name} on page {page}: {shown}");
        }
    }
    assert_eq!(
        forced.load(Ordering::Relaxed),
        if directory { 4 } else { 0 }
    );
    drop(tabs);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::main]
async fn open_private_windows() {
    let source = r#"
import {handler, pattern, UI, type Default, type PatternState, type Confidential,
  type CurrentPrincipal, type PerSpace, type PerUser, type RequiresOwner} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{
  type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal
}]>;
interface Row { group:string; rank:number; title:string }
interface State {
  heads: PerSpace<Private<Default<Row[], []>>>;
  messages: PerSpace<Private<Default<Row[], []>>>;
  filter: PerUser<Private<Default<string, "all">>>;
  selected: PerUser<Private<Default<string, "">>>;
}
const publish = handler<RequiresOwner<{ranks:number[]}>, Pick<State,"heads" | "messages">>(({ranks},s)=>{
  for (const i of ranks) {
    if (s.heads.find(h => h.rank === i) === undefined) {
      s.heads.push({group:i === 64 ? "other" : "all",rank:i,title:"Head " + String(i)});
      s.messages.push({group:"t",rank:i,title:"Message " + String(i)});
    }
  }
});
const select = handler<void, Pick<State,"selected">>((_,s)=>{s.selected="t";});
export const Inbox = pattern((s:PatternState<State>)=>{
  const {heads,messages,filter,selected} = s;
  return {
    publish:publish(s),
    [UI]:<div>
      <button onClick={select(s)}>Open</button>
      {heads.filter(r=>r.group===filter).toSorted((a,b)=>b.rank-a.rank).slice(0,3).map(r=><p>{r.title}</p>)}
      {messages.filter(r=>r.group===selected).toSorted((a,b)=>a.rank-b.rank).slice(0,2).map(r=><article>{r.title}</article>)}
    </div>
  };
});
"#;
    let (dir, ..) = seed_board();
    let (hash, lock, instance) = install_inbox_source(dir.path(), source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let mut writer = socket::authenticate(addr, 7, 1).await;
    writer.instance = instance;
    let mut publish = socket::browser_event(&writer, 7, hash, &[8; 32]);
    let datum = |v| Datum::new(v, LabelDictionary::new().public());
    let ranks = (0..65)
        .map(|n| datum(Value::Number(Number::new(f64::from(n)))))
        .collect();
    publish.arguments.insert(0, datum(Value::Array(ranks)));
    publish.handler = HandlerId(lock.exports.active["verb:entry#Inbox.publish"]);
    send(&mut writer, &publish).await;
    let outcome = receipt(&mut writer, &publish).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    drop(writer);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();

    let (addr, stop, task) = installed::serve(dir.path()).await;
    let view = lock.views.active["entry#Inbox.[UI]"];
    let reader = socket::authenticate(addr, 7, 1).await;
    let (mut tab, first) = socket::subscription(
        reader,
        installed::id(7).to_vec(),
        instance.to_vec(),
        false,
        view,
    )
    .await;
    let heads = ViewId(lock.views.active["entry#Inbox.[UI]/list/0"]);
    let messages = ViewId(lock.views.active["entry#Inbox.[UI]/list/1"]);
    let initial = decode_projection(&first.rows, false).unwrap();
    assert_titles(&initial, heads, &["Head 63", "Head 62", "Head 61"]);
    assert_titles(&initial, messages, &[]);
    let mut select = socket::browser_event(&tab, 7, hash, &[9; 32]);
    select.handler = HandlerId(lock.handlers.active["entry#select"]);
    select.arguments.clear();
    send(&mut tab, &select).await;
    let frame = expect_frame(&mut tab, &[1], Some(9)).await;
    let updates = decode_projection(&frame.deltas[0].delta, true).unwrap();
    assert_titles(&updates, messages, &["Message 0", "Message 1"]);
    deliver(first, frame);
    // The other writer's space membership does not release these rows.
    let mut other = socket::authenticate(addr, 7, 2).await;
    other
        .send(subscription(instance, view, 1, 10))
        .await
        .unwrap();
    let reply = socket::receive(&mut other).await;
    let ServerMessage::Refusal(refusal) = reply else {
        panic!("{reply:?}");
    };
    assert_eq!(refusal.request_id, 42);
    assert_eq!(refusal.reason, Refusal::NotFound);
    drop((tab, other));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

/// Checks the row positions and exact text of a list populated from empty.
fn assert_titles(changes: &Changes<Field>, list: ViewId, expected: &[&str]) {
    use commonfabric_core_store::schema::Value as Stored;
    let mut order = Vec::new();
    let mut titles = std::collections::BTreeMap::new();
    for ((view, _), edits) in changes {
        if *view != list {
            continue;
        }
        for edit in edits {
            match edit {
                Edit::Place { id, at } => order.insert(*at as usize, *id),
                Edit::Update {
                    id,
                    fields,
                    support: None,
                    ..
                } => {
                    for field in fields.values().flatten() {
                        if let Some(value @ Stored::Text(_)) = &field.value {
                            assert!(titles.insert(*id, value).is_none());
                        }
                    }
                }
                Edit::Remove(_) => panic!("Unexpected removal from an empty list"),
                _ => {}
            }
        }
    }
    assert_eq!(order.len(), expected.len());
    assert_eq!(titles.len(), expected.len());
    for (id, &title) in order.iter().zip(expected) {
        assert_eq!(titles[id], &Stored::text(&title.into()));
    }
}

fn subscription(other: [u8; 32], view: u32, sub_id: u32, count: u32) -> Message {
    let request = ClientMessage::Subscribe(SubscribeMessage {
        sub_id,
        request_id: 41 + sub_id,
        space: installed::id(7).to_vec(),
        instance: other.to_vec(),
        view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    });
    Message::Binary(request.encode().unwrap().into())
}

async fn subscribe_view(
    browser: &mut socket::Socket,
    other: [u8; 32],
    view: u32,
    sub_id: u32,
    count: u32,
) -> FirstMessage {
    browser
        .send(subscription(other, view, sub_id, count))
        .await
        .unwrap();
    let first = socket::receive(browser).await;
    let ServerMessage::First(first) = first else {
        panic!("{first:?}")
    };
    assert_eq!(first.sub_id, sub_id);
    first
}

#[tokio::test]
async fn mixed_subscriptions_receive_the_directory_write_and_receipt_together() {
    let (dir, root_hash, root_lock, _) = seed_board();
    let (hash, lock, other) = install_inbox(dir.path());
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let view = lock.views.active["entry#Inbox.[UI]"];
    let (mut browser, _) = socket::connect_view(
        addr,
        7,
        root_hash,
        1,
        false,
        root_lock.views.active["entry#Topics.[UI]"],
    )
    .await;
    subscribe_view(&mut browser, other, view, 2, 10).await;

    let mut event = socket::browser_event(&browser, 7, hash, &[8; 32]);
    event.subscription = 2;
    event.instance = other.to_vec();
    event.arguments.clear();
    event.handler = HandlerId(lock.exports.active["verb:entry#Inbox.file"]);
    send(&mut browser, &event).await;
    expect_subscription_update(&mut browser, &[2], Some(8), "Filed").await;

    // The Inbox wish depends on the space root. A root write advances
    // both subscriptions and settles the event once (CLIENT-16).
    let mut root = socket::browser_event(&browser, 7, root_hash, &[9; 32]);
    root.arguments.clear();
    root.handler = HandlerId(root_lock.exports.active["verb:entry#Topics.file"]);
    send(&mut browser, &root).await;
    expect_subscription_update(&mut browser, &[1, 2], Some(9), "Filed").await;

    // Any extra delivery for either write would arrive before the retry.
    send(&mut browser, &event).await;
    assert!(matches!(
        receipt(&mut browser, &event).await,
        Outcome::Committed { .. }
    ));
    drop(browser);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

/// Replays a browser subscription with consecutive local ordinals.
fn deliver(mut baseline: FirstMessage, mut mixed: FrameMessage) {
    let mut core = Core::default();
    baseline.seq = 1;
    mixed.seq = 2;
    for message in [ServerMessage::First(baseline), ServerMessage::Frame(mixed)] {
        let result = core.deliver(&message.encode().unwrap());
        assert!(
            result.starts_with(b"CRAB\x01\x00"),
            "{result:?} {message:?}"
        );
    }
}

/// Checks that the exported Inbox projection contains the newly filed entry.
fn assert_letter(changes: &Changes<Field>, export: u32) {
    let edits = &changes[&(ViewId(export), 0)];
    let letter = commonfabric_core_store::schema::Value::text(&"Letter".into());
    assert!(edits.iter().any(|edit| {
        let Edit::Update { fields, .. } = edit else {
            return false;
        };
        fields
            .values()
            .flatten()
            .any(|field| field.value.as_ref() == Some(&letter))
    }));
}

#[tokio::test]
async fn engine_ui_and_exported_view_advance_with_one_retryable_receipt() {
    let (dir, root_hash, root_lock, _) = seed_board();
    let (hash, lock, other) = install_inbox(dir.path());
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let (mut browser, ui) = socket::connect_view(
        addr,
        7,
        root_hash,
        1,
        false,
        root_lock.views.active["entry#Topics.[UI]"],
    )
    .await;
    let export = lock.views.active["entry#Inbox.listing"];
    let first = subscribe_view(&mut browser, other, export, 2, 10).await;
    let binding = row_binding(&first.dictionaries.identifiers, [2].into_iter(), 2)
        .unwrap()
        .unwrap();
    assert_eq!(binding.instance, other);
    assert_eq!(binding.plan_hash, hash);
    assert_eq!(binding.view, export);
    assert!(!binding.has_more);
    let listing = |frame: &FrameMessage| {
        let subs = frame.deltas.iter().map(|d| d.sub_id);
        assert_eq!(
            row_binding(&frame.dictionaries.identifiers, subs, 2).unwrap(),
            Some(binding)
        );
        let row = frame.deltas.iter().find(|d| d.sub_id == 2).unwrap();
        decode_projection(&row.delta, true).unwrap()
    };

    let mut root = socket::browser_event(&browser, 7, root_hash, &[9; 32]);
    root.arguments.clear();
    root.handler = HandlerId(root_lock.exports.active["verb:entry#Topics.file"]);
    send(&mut browser, &root).await;
    let frame = expect_subscription_update(&mut browser, &[1, 2], Some(9), "Filed").await;
    let engine = frame.deltas.iter().find(|d| d.sub_id == 1).unwrap();
    assert!(engine.positions.space > ui.positions.space);
    let row = frame.deltas.iter().find(|d| d.sub_id == 2).unwrap();
    assert!(row.positions.space > first.positions.space, "{row:?}");
    assert!(listing(&frame).is_empty());

    deliver(ui, frame.clone());

    send(&mut browser, &root).await;
    assert_eq!(receipt(&mut browser, &root).await, frame.outcomes[0].kind);

    // A write to Inbox changes both the rendered title and the exported list.
    let inbox = subscribe_view(
        &mut browser,
        other,
        lock.views.active["entry#Inbox.[UI]"],
        3,
        10,
    )
    .await;
    let mut file = socket::browser_event(&browser, 7, hash, &[10; 32]);
    file.subscription = 3;
    file.instance = other.to_vec();
    file.arguments.clear();
    file.handler = HandlerId(lock.exports.active["verb:entry#Inbox.file"]);
    send(&mut browser, &file).await;
    let update = expect_subscription_update(&mut browser, &[2, 3], Some(10), "Letter").await;
    assert_letter(&listing(&update), export);
    deliver(inbox, update);
    drop(browser);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn observer_receives_a_mixed_frame_when_a_later_browser_window_is_unchanged() {
    let (dir, _, _, _) = seed_board();
    let (hash, lock, other) = install_inbox(dir.path());
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let url = format!("ws://{addr}/ws");
    let (mut observer, _) = socket::open_engine(url.clone(), 2).await;
    let ui = lock.views.active["entry#Inbox.[UI]"];
    let export = lock.views.active["entry#Inbox.listing"];
    let first = subscribe_view(&mut observer, other, ui, 1, 10).await;
    // Both windows observe Inbox, but the empty window never shows its title.
    subscribe_view(&mut observer, other, ui, 2, 0).await;
    let rows = subscribe_view(&mut observer, other, export, 3, 10).await;
    let binding = row_binding(&rows.dictionaries.identifiers, [3].into_iter(), 3)
        .unwrap()
        .unwrap();

    let (author, _) = socket::open_engine(url, 1).await;
    let (mut author, _) =
        socket::subscription(author, installed::id(7).to_vec(), other.to_vec(), false, ui).await;
    let mut file = socket::browser_event(&author, 7, hash, &[11; 32]);
    file.arguments.clear();
    file.handler = HandlerId(lock.exports.active["verb:entry#Inbox.file"]);
    send(&mut author, &file).await;
    expect_update(&mut author, Some(11), "Filed").await;

    let frame = expect_subscription_update(&mut observer, &[1, 3], None, "Filed").await;
    let mut identifiers = Reader::payload(&frame.dictionaries.identifiers);
    assert_eq!(identifiers.fixed::<4>().unwrap(), MIXED_FRAME);
    assert_eq!(identifiers.u32().unwrap(), 1, "one export binding");
    assert_eq!(RowBinding::read(&mut identifiers).unwrap(), (3, binding));
    assert_eq!(identifiers.u32().unwrap(), 1, "one browser policy");
    assert_eq!(
        identifiers.u32().unwrap(),
        1,
        "policy for the visible window"
    );
    assert_eq!(frame.deltas[1].sub_id, 3);
    let changes = decode_projection(&frame.deltas[1].delta, true).unwrap();
    assert_letter(&changes, export);
    deliver(first, frame);

    // A fresh baseline on the same socket also rules out a queued duplicate.
    subscribe_view(&mut observer, other, export, 4, 10).await;
    drop((author, observer));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn mounted_child_prefers_its_ui_handler_over_a_colliding_verb() {
    use commonfabric_core_abi::describe::{Describe, Described};
    use commonfabric_core_store::schema::{RelationKey, Value as Stored};
    use futures_util::StreamExt;
    let compiled = board_export(
        r#"
import {handler,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
type Board = {title:Default<string,"">};
const file = handler<void,Board>((_,s)=>{s.title="Filed";});
const close = handler<void,Board>((_,s)=>{s.title="Closed";});
export const Topics = pattern((s:PatternState<Board>)=>({
  file:file(s), [UI]: <button onClick={close(s)}>{s.title}</button>
}));
"#,
        true,
    );
    let (child_plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let lineage = child_plan.header.lineage;
    let lock = compiled.updated_lock;
    let dir = tempfile::tempdir().unwrap();
    let child_path = dir.path().join("child.plan");
    fs::write(&child_path, compiled.plan_bytes).unwrap();
    use commonfabric_core_ir::plan::*;
    let mut parent = fixture::fixture();
    fixture::scan_template(&mut parent, fixture::REL, fixture::ROW);
    parent.sub_plans.insert(
        SubPlanUseId(1),
        SubPlanUse {
            site: SiteId([27; 32]),
            target: SubPlanTarget::Plan { hash },
            mode: SubPlanMode::Once,
            bindings: Default::default(),
        },
    );
    let template = parent.templates.get_mut(&TemplateId(0)).unwrap();
    template.root = TemplateNode::Fragment {
        children: vec![
            template.root.clone(),
            TemplateNode::Application {
                sub_plan: SubPlanUseId(1),
                bindings: Default::default(),
            },
        ],
    };
    let path = dir.path().join("parent.plan");
    fs::write(&path, encode_executable(&parent).unwrap()).unwrap();
    installed::seed(
        dir.path(),
        7,
        &parent,
        PlanAssets::with_libraries(&[path], &[child_path]).unwrap(),
        &[1],
        Bootstrap {
            inputs: bundle::singleton_inputs(&lock),
            ..Default::default()
        },
    );
    let db = installed::path(dir.path(), 7);
    let child = *Store::open(&db)
        .unwrap()
        .configured_instance(lineage)
        .unwrap()
        .as_bytes();
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let (mut browser, _) =
        socket::connect(addr, 7, executable_hash(&parent).unwrap(), 1, false).await;
    browser.instance = child;
    // Directory resolution makes the child ID known on this socket.
    let describe = Describe {
        space: installed::id(7),
        instance: child,
        request_id: 9,
    }
    .encode()
    .unwrap();
    browser
        .send(Message::Binary(describe.into()))
        .await
        .unwrap();
    let reply = browser.next().await.unwrap().unwrap().into_data();
    assert_eq!(Described::decode(&reply).unwrap().plan_hash.0, hash.0);
    let mut click = socket::browser_event(&browser, 7, hash, &[3; 32]);
    click.arguments.clear();
    click.handler = HandlerId(lock.handlers.active["entry#close"]);
    send(&mut browser, &click).await;
    assert!(matches!(
        receipt(&mut browser, &click).await,
        Outcome::Committed { .. }
    ));
    drop(browser);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let store = Store::open(db).unwrap();
    let relation = lock.relations.active["entry#Topics/PerSpace"];
    let rows = store
        .read(|s| {
            s.scan_relation(RelationKey {
                lineage,
                relation: RelationId(relation),
            })
        })
        .unwrap();
    assert_eq!(
        rows[0].fields[&lock.fields[&relation].active["title"]],
        Stored::text(&"Closed".into())
    );
}

/// The page reads three lists, so its session subscribes through the queue.
const NOTES: &str = r#"
import {
  handler, once, pattern, UI, type Default, type InstanceRef, type PatternState, type PerSession,
} from "@commonfabric/pattern-language";

interface Shown {}
type NoteInput = { title: Default<string, "Note"> };
export const Note = pattern<NoteInput, Shown>((s: PatternState<NoteInput>) => ({
  [UI]: <p>{s.title}</p>
}));
type Board = {
  title: Default<string, "">;
  count: Default<number, 0>;
  draft: PerSession<Default<string, "">>;
  topics: Default<{ name: string; piece: InstanceRef<Shown> }[], []>;
  marks: Default<{ name: string }[], []>;
};
const add = handler<void, Pick<Board, "count" | "topics">>((_, s) => {
  s.count = s.count + 1;
});
const bump = handler<void, Pick<Board, "count">>((_, s) => { s.count = s.count + 10; });
const close = handler<void, Pick<Board, "title">>((_, s) => { s.title = "Closed"; });
const make = handler<void, Pick<Board, "topics">>((_, s) => {
  const piece: InstanceRef<Shown> = Note({ title: "New" });
  s.topics.push({ name: "New", piece });
});
export const Topics = pattern((s: PatternState<Board>) => ({
  append: add(s),
  create: make(s),
  count: s.count,
  [UI]: <div>
    <span>{s.title}</span><span>{s.draft}</span><i>{s.count}</i>
    <button onClick={add(s)}>Add</button>
    <button onClick={bump(s)}>Bump</button>
    <button onClick={close(s)}>Close</button>
    <button onClick={make(s)}>Make</button>
    {s.topics.map(topic => <p>{topic.name}</p>)}
    {s.marks.map(mark => <p>{mark.name}</p>)}
  </div>
}));
"#;

fn click(
    tab: &socket::Socket,
    hash: PlanHash,
    lock: &PlanLock,
    handler: &str,
    id: u8,
) -> client::Event {
    let mut event = socket::browser_event(tab, 7, hash, &[id; 32]);
    event.handler = HandlerId(lock.handlers.active[&format!("entry#{handler}")]);
    event.arguments.clear();
    event
}

/// Sends an event and returns its outcome, past any other member's updates.
async fn settle(tab: &mut socket::Socket, event: &client::Event) -> Outcome {
    send(tab, event).await;
    loop {
        let ServerMessage::Frame(frame) = socket::receive(tab).await else {
            panic!("Expected an outcome")
        };
        if let Some(outcome) = frame
            .outcomes
            .into_iter()
            .find(|o| o.client_event_id == event.id)
        {
            return outcome.kind;
        }
    }
}

/// Reads a field of every stored row of the relation that declares it.
fn stored(
    dir: &std::path::Path,
    lock: &PlanLock,
    name: &str,
) -> Vec<commonfabric_core_store::schema::Value> {
    use commonfabric_core_store::schema::RelationKey;
    let store = Store::open(installed::path(dir, 7)).unwrap();
    let (relation, field) = lock
        .fields
        .iter()
        .find_map(|(r, fields)| Some((*r, *fields.active.get(name)?)))
        .unwrap();
    store
        .read(|s| {
            let lineage = s.root_instance()?.unwrap().lineage;
            let relation = RelationId(relation);
            Ok(s.scan_relation(RelationKey { lineage, relation })?
                .into_iter()
                .filter_map(|row| row.fields.get(&field).cloned())
                .collect())
        })
        .unwrap()
}

/// Saves the source of the installed pattern and returns its new revision.
/// Creating an instance needs the saved source of the pattern it links.
async fn save(addr: std::net::SocketAddr, lock: &PlanLock, revision: u64, source: &str) -> u64 {
    let saved = socket::save_pattern(addr, installed::id(7), lock, revision, source);
    saved.await.0
}

/// The plan that the root of the space runs now.
async fn current_plan(addr: std::net::SocketAddr) -> PlanHash {
    let (_page, token) = socket::open_engine(format!("ws://{addr}/ws"), 1).await;
    let url = format!("{}/api/bootstrap", installed::prefix(7));
    let (status, body) = socket::get_with_bearer(addr, &url, Some(&socket::hex(&token))).await;
    assert_eq!(status, 200);
    let page: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let hash = page["instances"][0]["planHash"].as_str().unwrap();
    PlanHash(hex::decode(hash).unwrap().try_into().unwrap())
}

/// What the older page's clicks get once the pattern was saved again.
struct Upgraded {
    /// The answer to the click that committed before the upgrade.
    first: Outcome,
    resent: Outcome,
    resent_before_mount: Outcome,
    /// The answer to a new click that is sent before the page subscribes to a
    /// view.
    unmounted: Outcome,
    /// The answers to a new click of the same button, sent twice.
    stale: [Outcome; 2],
    dir: tempfile::TempDir,
    lock: PlanLock,
}

async fn click_across_an_upgrade(handler: &str, edited: &str) -> Upgraded {
    call_across_an_upgrade(NOTES, edited, handler, &[]).await
}

/// The older page sends `texts` as the arguments, numbered from zero.
async fn call_across_an_upgrade(
    source: &str,
    edited: &str,
    handler: &str,
    texts: &[&str],
) -> Upgraded {
    assert_ne!(edited, source);
    let public = LabelDictionary::new().public();
    let texts = texts
        .iter()
        .map(|&text| Datum::new(Value::Text(text.into()), public.clone()));
    let arguments: std::collections::BTreeMap<_, _> = (0..).zip(texts).collect();
    let click = |tab: &socket::Socket, hash, lock: &PlanLock, handler: &str, id| {
        let mut event = click(tab, hash, lock, handler, id);
        for (&number, text) in &arguments {
            event.arguments.insert(number, text.clone());
        }
        event
    };
    let (dir, hash, lock) = seed_pattern(source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let revision = save(addr, &lock, 1, source).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut page, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let event = click(&page, hash, &lock, handler, 1);
    let first = settle(&mut page, &event).await;
    assert!(matches!(first, Outcome::Committed { .. }), "{first:?}");
    assert_eq!(settle(&mut page, &event).await, first);
    drop(page);
    save(addr, &lock, revision, edited).await;

    let (mut page, token) = socket::open_engine(format!("ws://{addr}/ws"), 1).await;
    let url = format!("{}/api/bootstrap", installed::prefix(7));
    let (status, _) = socket::get_with_bearer(addr, &url, Some(&socket::hex(&token))).await;
    assert_eq!(status, 200);
    page.instance = event.instance.as_slice().try_into().unwrap();
    let resent_before_mount = settle(&mut page, &event).await;
    let unseen = click(&page, hash, &lock, handler, 3);
    let unmounted = settle(&mut page, &unseen).await;
    let space = installed::id(7).to_vec();
    let (mut page, _) =
        socket::subscription(page, space, event.instance.clone(), false, view).await;
    let resent = settle(&mut page, &event).await;
    let next = click(&page, hash, &lock, handler, 2);
    let stale = [
        settle(&mut page, &next).await,
        settle(&mut page, &next).await,
    ];
    drop(page);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    Upgraded {
        first,
        resent,
        resent_before_mount,
        unmounted,
        stale,
        dir,
        lock,
    }
}

fn shown(text: &str) -> commonfabric_core_store::schema::Value {
    commonfabric_core_store::schema::Value::text(&text.into())
}

fn number(n: u32) -> commonfabric_core_store::schema::Value {
    commonfabric_core_store::schema::Value::Number(f64::from(n).to_bits())
}

#[tokio::test]
async fn a_click_of_an_older_page_runs_its_own_handler_once_after_a_markup_change() {
    let edited = NOTES.replace("<span>{s.title}</span>", "<b>{s.title}</b>");
    let upgraded = click_across_an_upgrade("add", &edited).await;
    assert_eq!(upgraded.resent_before_mount, upgraded.first);
    assert_eq!(upgraded.resent, upgraded.first);
    expect_later_clicks(&upgraded);
    let unmounted = &upgraded.unmounted;
    assert!(
        matches!(unmounted, Outcome::Committed { .. }),
        "{unmounted:?}"
    );
    assert_eq!(
        stored(upgraded.dir.path(), &upgraded.lock, "count"),
        [number(3)]
    );
}

/// Checks that a new click of the older page, sent twice, committed once.
fn expect_later_clicks(upgraded: &Upgraded) {
    let [stale, again] = &upgraded.stale;
    assert!(matches!(stale, Outcome::Committed { .. }), "{stale:?}");
    assert_eq!(again, stale);
}

/// `transfer` numbers its arguments in the order of their names.
const TRANSFER: &str = r#"
import {
  handler, pattern, UI, type Default, type PatternState,
} from "@commonfabric/pattern-language";
type Board = { shown: Default<string, "none"> };
const transfer = handler<{ from: string; to: string }, Board>(({ from, to }, s) => {
  s.shown = `${s.shown}, ${from} to ${to}`;
});
export const Topics = pattern((s: PatternState<Board>) => {
  const send = transfer(s);
  return {
    transfer: send,
    [UI]: <div>
      <p>{s.shown}</p>
      <button onClick={() => send({ from: "Ann", to: "Bob" })}>Send</button>
    </div>
  };
});
"#;

/// CALL-8. The new argument sorts before the others, so each number of the
/// older page belongs to another argument now.
#[tokio::test]
async fn an_older_page_calls_a_verb_that_got_an_optional_argument() {
    let edited = TRANSFER
        .replace("{ from: string;", "{ amount?: number; from: string;")
        .replace("({ from, to }, s)", "({ amount, from, to }, s)")
        .replace("${from} to ${to}", "${from} to ${to} ${amount ?? 0}");
    let texts = ["Ann", "Bob"];
    let upgraded = call_across_an_upgrade(TRANSFER, &edited, "transfer", &texts).await;
    assert_eq!(upgraded.resent_before_mount, upgraded.first);
    assert_eq!(upgraded.resent, upgraded.first);
    expect_later_clicks(&upgraded);
    let unmounted = &upgraded.unmounted;
    assert!(
        matches!(unmounted, Outcome::Committed { .. }),
        "{unmounted:?}"
    );
    assert_eq!(
        stored(upgraded.dir.path(), &upgraded.lock, "shown"),
        [shown("none, Ann to Bob, Ann to Bob 0, Ann to Bob 0")]
    );
}

/// CALL-8. The numbers and types of the arguments stay the same here, and the
/// values would change places.
#[tokio::test]
async fn an_older_page_never_fills_an_argument_of_another_name() {
    let edited = TRANSFER
        .replace(
            "{ from: string; to: string }",
            "{ receiver: string; sender: string }",
        )
        .replace("({ from, to }, s)", "({ receiver, sender }, s)")
        .replace("${from} to ${to}", "${sender} to ${receiver}")
        .replace(
            "{ from: \"Ann\", to: \"Bob\" }",
            "{ sender: \"Ann\", receiver: \"Bob\" }",
        );
    let texts = ["Ann", "Bob"];
    let upgraded = call_across_an_upgrade(TRANSFER, &edited, "transfer", &texts).await;
    assert_eq!(upgraded.resent_before_mount, upgraded.first);
    assert_eq!(upgraded.resent, upgraded.first);
    assert_eq!(upgraded.unmounted, Outcome::PlanChanged);
    assert_eq!(upgraded.stale, [Outcome::PlanChanged, Outcome::PlanChanged]);
    assert_eq!(
        stored(upgraded.dir.path(), &upgraded.lock, "shown"),
        [shown("none, Ann to Bob")]
    );
}

#[tokio::test]
async fn a_click_of_an_older_page_never_runs_another_handler_of_the_same_export() {
    let edited = NOTES.replace("append: add(s)", "append: bump(s)");
    let upgraded = click_across_an_upgrade("add", &edited).await;
    // Both handlers answer with an equal outcome, so the count tells them apart.
    assert_eq!(
        stored(upgraded.dir.path(), &upgraded.lock, "count"),
        [number(1)]
    );
    assert_eq!(upgraded.resent_before_mount, upgraded.first);
    assert_eq!(upgraded.resent, upgraded.first);
    assert_eq!(upgraded.unmounted, Outcome::PlanChanged);
    assert_eq!(upgraded.stale, [Outcome::PlanChanged, Outcome::PlanChanged]);
}

#[tokio::test]
async fn a_resent_click_gets_its_receipt_when_its_handler_now_creates_an_instance() {
    let edited = NOTES.replace(
        "s.count = s.count + 1;",
        r#"s.count = s.count + 1;
  const piece: InstanceRef<Shown> = Note({ title: "Added" });
  s.topics.push({ name: "Added", piece });"#,
    );
    let upgraded = click_across_an_upgrade("add", &edited).await;
    assert_eq!(upgraded.resent_before_mount, upgraded.first);
    assert_eq!(upgraded.resent, upgraded.first);
    expect_later_clicks(&upgraded);
    let (dir, lock) = (upgraded.dir.path(), &upgraded.lock);
    assert_eq!(stored(dir, lock, "count"), [number(2)]);
    assert_eq!(stored(dir, lock, "piece").len(), 1);
}

#[tokio::test]
async fn a_click_that_creates_an_instance_runs_once_across_an_upgrade() {
    let edited = NOTES.replace("<span>{s.title}</span>", "<b>{s.title}</b>");
    let upgraded = click_across_an_upgrade("make", &edited).await;
    assert_eq!(upgraded.resent_before_mount, upgraded.first);
    assert_eq!(upgraded.resent, upgraded.first);
    expect_later_clicks(&upgraded);
    assert_eq!(
        stored(upgraded.dir.path(), &upgraded.lock, "piece").len(),
        2
    );
}

/// Creates an instance, saves the edited source, and creates another one.
async fn create_after_an_edit(source: &str, edited: &str) {
    assert_ne!(edited, source);
    let (dir, hash, lock) = seed_pattern(source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let revision = save(addr, &lock, 1, source).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut page, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let make = click(&page, hash, &lock, "make", 1);
    let made = settle(&mut page, &make).await;
    assert!(matches!(made, Outcome::Committed { .. }), "{made:?}");
    drop(page);
    let saved = socket::save_pattern(addr, installed::id(7), &lock, revision, edited);
    saved.await;
    let hash = current_plan(addr).await;
    let (mut page, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let (mut other, _) = socket::connect_view(addr, 7, hash, 2, false, view).await;
    let make = click(&page, hash, &lock, "make", 2);
    let second = settle(&mut page, &make).await;
    assert!(matches!(second, Outcome::Committed { .. }), "{second:?}");
    assert_eq!(settle(&mut page, &make).await, second);
    // Neither page loses its connection, and other buttons work.
    for (tab, id) in [(&mut other, 3), (&mut page, 4)] {
        let add = click(tab, hash, &lock, "add", id);
        let added = settle(tab, &add).await;
        assert!(matches!(added, Outcome::Committed { .. }), "{added:?}");
    }
    drop((page, other));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(stored(dir.path(), &lock, "count"), [number(2)]);
    assert_eq!(stored(dir.path(), &lock, "piece").len(), 2);
}

/// `Note` with a list, and a button that gives the list its first row.
fn noted_line() -> String {
    notes_with_lines(
        r#"  const piece: InstanceRef<Shown> = Note({ title: "New", lines: [{ text: "one" }] });
  s.topics.push({ name: "New", piece });
"#,
    )
}

#[tokio::test]
async fn an_instance_is_created_after_its_pattern_got_a_field() {
    let field = NOTES.replace(
        r#"type NoteInput = { title: Default<string, "Note"> };"#,
        r#"type NoteInput = { title: Default<string, "Note">; color: Default<string, "red"> };"#,
    );
    create_after_an_edit(NOTES, &field).await;
}

#[tokio::test]
async fn an_instance_is_created_after_its_list_got_a_field() {
    let lines = noted_line();
    let column = lines.replace("by?: string };", "by?: string; tone?: string };");
    create_after_an_edit(&lines, &column).await;
}

#[tokio::test]
async fn an_instance_is_created_after_its_list_got_another_index() {
    let ranked = noted_line().replace("text: string;", "text: string; rank: Default<number, 0>;");
    let sorted = ranked.replace(
        "s.lines.map(",
        "s.lines.toSorted((a, b) => b.rank - a.rank).slice(0, 5).map(",
    );
    create_after_an_edit(&ranked, &sorted).await;
}

/// The creator's plan declares the index too, so the save builds it.
#[tokio::test]
async fn an_instance_can_order_the_list_of_its_creator_in_another_way() {
    let shares = NOTES
        .replace(
            r#"type NoteInput = { title: Default<string, "Note"> };"#,
            r#"interface Mark { name: string; rank: number }
type NoteInput = { title: Default<string, "Note">; marks: Mark[] };"#,
        )
        .replace(
            "<p>{s.title}</p>\n",
            "<p>{s.title}{s.marks.map(mark => <i>{mark.name}</i>)}</p>\n",
        )
        .replace("marks: Default<{ name: string }[], []>", "marks: Mark[]")
        .replace(
            r#"const make = handler<void, Pick<Board, "topics">>"#,
            r#"const make = handler<void, Pick<Board, "topics" | "marks">>"#,
        )
        .replace(
            r#"Note({ title: "New" })"#,
            r#"Note({ title: "New", marks: s.marks })"#,
        );
    let sorted = shares.replace(
        "{s.title}{s.marks.map(",
        "{s.title}{s.marks.toSorted((a, b) => b.rank - a.rank).slice(0, 5).map(",
    );
    create_after_an_edit(&shares, &sorted).await;
}

#[tokio::test]
async fn an_instance_can_bring_another_table() {
    let edited = NOTES
        .replace(
            r#"type NoteInput = { title: Default<string, "Note"> };"#,
            r#"type NoteInput = { title: Default<string, "Note">; tags: Default<{ tag: string }[], []> };"#,
        )
        .replace(
            "<p>{s.title}</p>\n",
            "<p>{s.title}{s.tags.map(tag => <i>{tag.tag}</i>)}</p>\n",
        );
    create_after_an_edit(NOTES, &edited).await;
}

/// One member's button creates an instance, and both members keep working.
async fn create_from_a_button(source: &str) {
    let (dir, hash, lock) = seed_pattern(source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    save(addr, &lock, 1, source).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let (mut other, _) = socket::connect_view(addr, 7, hash, 2, false, view).await;
    let make = click(&author, hash, &lock, "make", 1);
    send(&mut author, &make).await;
    let frame = expect_subscription_update(&mut author, &[1], Some(1), "New").await;
    let made = frame.outcomes.into_iter().next().unwrap().kind;
    expect_update(&mut other, None, "New").await;
    assert_eq!(settle(&mut author, &make).await, made);
    let close = click(&other, hash, &lock, "close", 2);
    send(&mut other, &close).await;
    expect_update(&mut other, Some(2), "Closed").await;
    expect_update(&mut author, None, "Closed").await;
    let add = click(&author, hash, &lock, "add", 3);
    let added = settle(&mut author, &add).await;
    assert!(matches!(added, Outcome::Committed { .. }), "{added:?}");
    drop((author, other));
    // The next page opens a new queue over the stored instance.
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    assert_eq!(settle(&mut author, &make).await, made);
    drop(author);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(stored(dir.path(), &lock, "piece").len(), 1);
    assert_eq!(stored(dir.path(), &lock, "count"), [number(1)]);
}

#[tokio::test]
async fn a_button_creates_an_instance_on_a_page_with_several_lists() {
    create_from_a_button(NOTES).await;
}

#[tokio::test]
async fn a_button_creates_an_instance_beside_a_per_session_column() {
    let source = NOTES
        .replace(
            "marks: Default<{ name: string }[], []>",
            "marks: Default<{ name: string; open: PerSession<Default<boolean, false>> }[], []>",
        )
        .replace(
            "<p>{mark.name}</p>",
            r#"<p>{mark.name}{mark.open ? "open" : "shut"}</p>"#,
        );
    assert_ne!(source, NOTES);
    create_from_a_button(&source).await;
}

/// The list that `Note` keeps, and a `make` that fills it.
fn notes_with_lines(make: &str) -> String {
    let source = NOTES
        .replace(
            r#"type NoteInput = { title: Default<string, "Note"> };"#,
            r#"type Line = { text: string; done: Default<boolean, false>; by?: string };
type NoteInput = { title: Default<string, "Note">; lines: Default<Line[], []> };"#,
        )
        .replace(
            "<p>{s.title}</p>\n",
            "<p>{s.title}{s.lines.map(line => <i>{line.text}</i>)}</p>\n",
        )
        .replace(
            "marks: Default<{ name: string }[], []>",
            "marks: Default<{ mark: string }[], []>",
        )
        .replace("{mark.name}", "{mark.mark}")
        .replace(
            r#"const make = handler<void, Pick<Board, "topics">>"#,
            r#"const make = handler<void, Pick<Board, "topics" | "marks">>"#,
        )
        .replace(
            r#"  const piece: InstanceRef<Shown> = Note({ title: "New" });
  s.topics.push({ name: "New", piece });
"#,
            make,
        );
    assert!(source.contains(make));
    source
}

/// Every stored row of the relation that declares the column `name`.
fn stored_rows(
    dir: &std::path::Path,
    lock: &PlanLock,
    name: &str,
) -> (
    std::collections::BTreeMap<String, u32>,
    Vec<commonfabric_core_store::binding::Row>,
) {
    use commonfabric_core_store::schema::RelationKey;
    let store = Store::open(installed::path(dir, 7)).unwrap();
    let (&relation, fields) = lock
        .fields
        .iter()
        .find(|(_, fields)| fields.active.contains_key(name))
        .unwrap();
    let rows = store
        .read(|s| {
            let lineage = s.root_instance()?.unwrap().lineage;
            let relation = RelationId(relation);
            if !s.relations().contains(&RelationKey { lineage, relation }) {
                return Ok(vec![]);
            }
            s.scan_relation(RelationKey { lineage, relation })
        })
        .unwrap();
    (fields.active.clone().into_iter().collect(), rows)
}

// DATA-32. The rows that a creation writes out are ordinary rows of the new
// instance, in the commit of the creating event.
#[tokio::test]
async fn a_created_instance_owns_the_rows_its_creation_writes_out() {
    use commonfabric_core_store::schema::Value;
    let source = notes_with_lines(
        r#"  const piece: InstanceRef<Shown> = Note({
    title: "New", lines: [{ text: "one" }, { text: "two", done: true, by: "me" }],
    tags: [{ tag: "first" }],
  });
  s.topics.push({ name: "New", piece });
  s.marks.push({ mark: "one" });
"#,
    )
    .replace(
        "lines: Default<Line[], []> }",
        "lines: Default<Line[], []>; tags: { tag: string }[] }",
    );
    let (dir, hash, lock) = seed_pattern(&source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    save(addr, &lock, 1, &source).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let make = click(&author, hash, &lock, "make", 1);
    let made = settle(&mut author, &make).await;
    assert!(matches!(made, Outcome::Committed { .. }), "{made:?}");
    // The receipt answers a resent click, so no row appears twice.
    assert_eq!(settle(&mut author, &make).await, made);
    let again = click(&author, hash, &lock, "make", 2);
    let second = settle(&mut author, &again).await;
    assert!(matches!(second, Outcome::Committed { .. }), "{second:?}");
    drop(author);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();

    let (_, topics) = stored_rows(dir.path(), &lock, "piece");
    let (columns, lines) = stored_rows(dir.path(), &lock, "text");
    let (_, marks) = stored_rows(dir.path(), &lock, "mark");
    assert_eq!((topics.len(), lines.len(), marks.len()), (2, 4, 2));
    // A list without a default takes its first rows in the same way.
    let first = Value::Text("first".into());
    assert_eq!(
        stored(dir.path(), &lock, "tag"),
        [first.clone(), first.clone()]
    );
    for topic in &topics {
        let mark = marks
            .iter()
            .find(|mark| mark.version == topic.version)
            .unwrap();
        let piece = topic
            .fields
            .values()
            .find_map(|value| match value {
                Value::Ref(id) => Some(*id),
                _ => None,
            })
            .unwrap();
        let mut own: Vec<_> = lines.iter().filter(|line| line.owner == piece).collect();
        own.sort_by(|a, b| a.occurrence.cmp(&b.occurrence));
        let [first, second] = own.as_slice() else {
            panic!("{own:?}")
        };
        let text = |row: &commonfabric_core_store::binding::Row, name: &str| {
            row.fields.get(&columns[name]).cloned()
        };
        let string = |value: &str| Some(Value::Text(value.into()));
        assert_eq!(text(first, "text"), string("one"));
        assert_eq!(text(first, "done"), Some(Value::Bool(false)));
        assert_eq!(text(first, "by"), None);
        assert_eq!(text(second, "text"), string("two"));
        assert_eq!(text(second, "done"), Some(Value::Bool(true)));
        assert_eq!(text(second, "by"), string("me"));
        // A row that the same handler pushes has the same labels, version and issuer.
        for line in own {
            assert_eq!(line.labels, mark.labels);
            assert_eq!(line.version, mark.version);
            assert_eq!(line.issuer, mark.issuer);
            for row in [line, mark] {
                let mut labels = row
                    .fields
                    .keys()
                    .map(|id| row.field_labels.get(id).unwrap_or(&row.labels.derived));
                assert!(labels.all(|&label| label == 0), "{row:?}");
            }
        }
    }
}

// An input that may be absent takes a value at a creation, and stays absent
// when the creation leaves it out or writes `undefined`.
#[tokio::test]
async fn a_creation_gives_optional_inputs_a_value() {
    use commonfabric_core_store::schema::Value;
    let source = notes_with(
        r#"type About = { text: string };
type Inputs = {
  title: Default<string, "Note">; by?: string; about?: About; tags?: string[];
  rest?: string; open: About | undefined; none: string | null; maybe?: string | null;
};
export const Note = pattern<Inputs, Shown>((s: PatternState<Inputs>) => ({
  [UI]: <div>
    <p>{s.by ?? "no author"}</p>
    <p>{s.about ? s.about.text : "no subject"}</p>
    <p>{s.tags ? `${s.tags.length} tags` : "no tags"}</p>
    <p>{s.rest ?? "no rest"}</p>
    <p>{s.open ? s.open.text : "not open"}</p>
    <p>{s.none === null ? "null" : "a text"}</p>
    <p>{s.maybe === undefined ? "missing" : s.maybe === null ? "also null" : s.maybe}</p>
  </div>
}));"#,
        r#"  const piece: InstanceRef<Shown> = Note({
    title: "New", by: "me", about: { text: "a subject" }, tags: ["a", "b"], open: undefined,
    none: null, maybe: null,
  });
  s.topics.push({ name: "New", piece });
"#,
    );
    let (dir, hash, lock) = seed_pattern(&source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    save(addr, &lock, 1, &source).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let make = click(&author, hash, &lock, "make", 1);
    let made = settle(&mut author, &make).await;
    assert!(matches!(made, Outcome::Committed { .. }), "{made:?}");
    drop(author);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let [Value::Ref(instance)] = stored(dir.path(), &lock, "piece")[..] else {
        panic!("The creation stored no reference");
    };

    // The page reads the stored inputs, not the state of the creating event.
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let (page, _) = socket::open_engine(format!("ws://{addr}/ws"), 1).await;
    let view = lock.views.active["entry#Note.[UI]"];
    let space = installed::id(7).to_vec();
    let (page, first) = socket::subscription(page, space, instance.to_vec(), false, view).await;
    for text in [
        "me",
        "a subject",
        "2 tags",
        "no rest",
        "not open",
        "null",
        "also null",
    ] {
        assert!(contains(&first.rows, text), "{text}: {first:?}");
    }
    drop(page);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_refused_creation_leaves_no_rows_behind() {
    // The handler fails after it has created two instances with rows.
    let source = notes_with_lines(
        r#"  s.marks.push({ mark: "early" });
  for (const text of ["one", "two"]) {
    const piece: InstanceRef<Shown> = Note({ title: "New", lines: [{ text }] });
    s.topics.push({ name: "New", piece });
  }
  throw new Error("No more notes.");
"#,
    );
    let (dir, hash, lock) = seed_pattern(&source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    save(addr, &lock, 1, &source).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let make = click(&author, hash, &lock, "make", 1);
    let made = settle(&mut author, &make).await;
    assert!(!matches!(made, Outcome::Committed { .. }), "{made:?}");
    let add = click(&author, hash, &lock, "add", 2);
    let added = settle(&mut author, &add).await;
    assert!(matches!(added, Outcome::Committed { .. }), "{added:?}");
    drop(author);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    for column in ["piece", "text", "mark"] {
        assert_eq!(stored_rows(dir.path(), &lock, column).1, [], "{column}");
    }
}

// LANG-35. A handler often looks for a match and creates an instance for it.
#[tokio::test]
async fn a_loop_creates_an_instance_with_rows_for_the_first_match() {
    use commonfabric_core_store::schema::Value;
    for head in [
        r#"for (const text of ["one", "two", "two"]) {"#,
        "for (const { mark: text } of s.marks) {",
        r#"for (let i = 1; ; i++) { const text = i === 2 ? "two" : "one";"#,
    ] {
        let source = notes_with_lines(&format!(
            r#"  for (const mark of ["one", "two"]) s.marks.push({{ mark }});
  {head}
    if (text === "two") {{
      const piece: InstanceRef<Shown> = Note({{ title: "New", lines: [{{ text }}] }});
      s.topics.push({{ name: "New", piece }});
      break;
    }}
  }}
"#
        ));
        let (dir, hash, lock) = seed_pattern(&source);
        let (addr, stop, task) = installed::serve(dir.path()).await;
        save(addr, &lock, 1, &source).await;
        let view = lock.views.active["entry#Topics.[UI]"];
        let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
        let make = click(&author, hash, &lock, "make", 1);
        let made = settle(&mut author, &make).await;
        assert!(
            matches!(made, Outcome::Committed { .. }),
            "{head}: {made:?}"
        );
        drop(author);
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        let [Value::Ref(piece)] = stored(dir.path(), &lock, "piece")[..] else {
            panic!("{head}: expected one instance");
        };
        let (columns, lines) = stored_rows(dir.path(), &lock, "text");
        let [line] = lines.as_slice() else {
            panic!("{head}: {lines:?}");
        };
        assert_eq!(line.owner, piece, "{head}");
        let column = |name: &str| line.fields.get(&columns[name]).cloned();
        assert_eq!(column("text"), Some(Value::Text("two".into())), "{head}");
        assert_eq!(column("done"), Some(Value::Bool(false)), "{head}");
    }
}

// A new instance has no label of its own, so a private value has no place in
// it. The refusal leaves neither the instance nor a row behind.
#[tokio::test]
async fn a_private_value_refuses_a_creation_and_its_rows() {
    for arguments in [
        "lines: [{ text: s.secret }]",
        r#"lines: [{ text: "one", by: s.secret === "" ? "me" : "you" }]"#,
        r#"lines: s.secret === "" ? [] : [{ text: "one" }]"#,
        "title: s.secret",
        "about: { text: s.secret }",
        "by: s.secret",
        r#"by: s.secret === "" ? "me" : undefined"#,
        "maybe: { text: s.secret }",
    ] {
        let source = notes_with_lines(&format!(
            r#"  s.marks.push({{ mark: "early" }});
  const piece: InstanceRef<Shown> = Note({{ {arguments} }});
  s.topics.push({{ name: "New", piece }});
"#
        ))
        .replace(
            "lines: Default<Line[], []> };",
            if arguments.starts_with("about") {
                "lines: Default<Line[], []>; about: { text: string } };"
            } else {
                "lines: Default<Line[], []>; by?: string; maybe?: { text: string } };"
            },
        )
        .replace(
            "  handler, once,",
            "  handler, once, type Confidential, type CurrentPrincipal, type PerUser,",
        )
        .replace(
            "type Board = {",
            r#"type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type Board = {
  secret: PerUser<Confidential<Default<string, "hush">, Own>>;"#,
        )
        .replace(r#""topics" | "marks""#, r#""topics" | "marks" | "secret""#);
        let (dir, hash, lock) = seed_pattern(&source);
        let (addr, stop, task) = installed::serve(dir.path()).await;
        save(addr, &lock, 1, &source).await;
        let view = lock.views.active["entry#Topics.[UI]"];
        let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
        let make = click(&author, hash, &lock, "make", 1);
        let refused = settle(&mut author, &make).await;
        assert!(
            matches!(&refused, Outcome::Refused { reason } if reason.class() == ReasonClass::Policy),
            "{arguments}: {refused:?}"
        );
        drop(author);
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        for column in ["piece", "text", "mark"] {
            assert!(
                stored_rows(dir.path(), &lock, column).1.is_empty(),
                "{arguments}: {column}"
            );
        }
    }
}

// LABEL-130. The person whose event creates an instance stores the values that
// the creation gives it.
#[tokio::test]
async fn a_created_instance_keeps_the_readers_of_a_value_that_it_gets() {
    use commonfabric_core_kernel::Atom;
    use commonfabric_core_store::{instances::Source, labels::LabelStore};
    let source = notes_with(
        r#"type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type Inputs = { title: Default<string, "Note">; wish: Confidential<string, Own> };
export const Note = pattern<Inputs, Shown>((s: PatternState<Inputs>) => ({
  [UI]: <p>{s.title}{s.wish}</p>
}));"#,
        r#"  const piece: InstanceRef<Shown> = Note({ title: "New", wish: "Rye bread" });
  s.topics.push({ name: "New", piece });
"#,
    )
    .replace(
        "  handler, once,",
        "  handler, once, type Confidential, type CurrentPrincipal,",
    );
    let (dir, hash, lock) = seed_pattern(&source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    save(addr, &lock, 1, &source).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let make = click(&author, hash, &lock, "make", 1);
    let made = settle(&mut author, &make).await;
    assert!(matches!(made, Outcome::Committed { .. }), "{made:?}");
    drop(author);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();

    let [commonfabric_core_store::schema::Value::Ref(piece)] =
        stored(dir.path(), &lock, "piece")[..]
    else {
        panic!("The creation stored no reference");
    };
    let store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    let readers = |class| labels.class_shape(class).unwrap().confidentiality();
    let piece = commonfabric_core_ir::identity::Id::from_bytes(piece);
    let bindings = store.read(|s| s.bindings(piece)).unwrap();
    let given = |name: &str| {
        let input = lock.exports.active[&format!("input:entry#Note.{name}")];
        let binding = &bindings[&commonfabric_core_ir::plan::InputId(input)];
        let Source::Value(value) = &binding.source else {
            panic!("{binding:?}");
        };
        readers(value.label)
    };
    let author = vec![vec![Atom::User(socket::key(1).did().as_str().into())]];
    assert_eq!(given("wish"), author);
    assert_eq!(given("title"), Vec::<Vec<Atom>>::new());
}

/// Replaces the pattern whose instances `make` creates.
fn notes_with(note: &str, make: &str) -> String {
    let source = notes_with_lines(make);
    let (before, rest) = source.split_once("export const Note = ").unwrap();
    let (_, after) = rest.split_once("}));\n").unwrap();
    format!("{before}{note}\n{after}")
}

// LANG-136. The commit that creates an instance can be the first one that
// gives its `once` an event, from an argument or for each first row.
#[tokio::test]
async fn a_created_instance_sends_the_events_that_its_creation_gives_a_value() {
    for body in [
        r#"  const sent = once(send, s.title === "New" ? { by: 7 } : undefined);
  return { send, pending: sent.pending, [UI]: <p>{s.lines.map(line => <i>{line.text}</i>)}</p> };"#,
        r#"  return { send, [UI]: <p>{s.lines.map(line => {
    const sent = once(send, { by: 7 });
    return <i>{line.text}{sent.pending ? "..." : ""}</i>;
  })}</p> };"#,
    ] {
        let note = format!(
            r#"type Seen = NoteInput & {{ seen: Default<number, 0> }};
const look = handler<{{ by: number }}, Pick<Seen, "seen">>(({{ by }}, s) => {{ s.seen += by; }});
export const Note = pattern((s: PatternState<Seen>) => {{
  const send = look(s);
{body}
}});"#
        );
        let source = notes_with(
            &note,
            r#"  const piece: InstanceRef<Shown> = Note({ title: "New", lines: [{ text: "one" }] });
  s.topics.push({ name: "New", piece });
"#,
        );
        let (dir, hash, lock) = seed_pattern(&source);
        let (addr, stop, task) = installed::serve(dir.path()).await;
        save(addr, &lock, 1, &source).await;
        let view = lock.views.active["entry#Topics.[UI]"];
        let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
        let make = click(&author, hash, &lock, "make", 1);
        let made = settle(&mut author, &make).await;
        assert!(matches!(made, Outcome::Committed { .. }), "{made:?}");
        // Neither a resent click nor a later one sends the event again.
        assert_eq!(settle(&mut author, &make).await, made);
        let add = click(&author, hash, &lock, "add", 2);
        settle(&mut author, &add).await;
        drop(author);
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        assert_eq!(stored(dir.path(), &lock, "seen"), [number(7)], "{body}");
    }
}

/// A handler that `once` runs cannot create an instance. The refusal also
/// drops the other changes of that event.
#[tokio::test]
async fn an_event_of_once_creates_no_instance() {
    let create = r#"const piece: InstanceRef<Shown> = Note({ title: "New" });
  s.topics.push({ name, piece });"#;
    for (create, count) in [("", 101), (create, 1)] {
        let grow = format!(
            r#"const close = handler<void, Pick<Board, "marks">>((_, s) => {{ s.marks.push({{ name: "Rule" }}); }});
const grow = handler<{{ name: string }}, Pick<Board, "count" | "topics">>(({{ name }}, s) => {{
  {create}
  s.count = s.count + 100;
}});"#
        );
        let source = NOTES
            .replace(
                r#"const close = handler<void, Pick<Board, "title">>((_, s) => { s.title = "Closed"; });"#,
                &grow,
            )
            .replace(
                "pattern((s: PatternState<Board>) => ({",
                "pattern((s: PatternState<Board>) => {\n  const rule = grow(s);\n  return {\n  rule,\n  sent: s.marks.map(mark => ({ error: once(rule, { name: mark.name }).error })),",
            )
            .replace("  </div>\n}));", "  </div>\n};\n});");
        let (dir, hash, lock) = seed_pattern(&source);
        let (addr, stop, task) = installed::serve(dir.path()).await;
        save(addr, &lock, 1, &source).await;
        let view = lock.views.active["entry#Topics.[UI]"];
        let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
        for (n, name) in [(1, "close"), (2, "add")] {
            let sent = click(&author, hash, &lock, name, n);
            let settled = settle(&mut author, &sent).await;
            assert!(matches!(settled, Outcome::Committed { .. }), "{settled:?}");
        }
        drop(author);
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        assert_eq!(stored(dir.path(), &lock, "piece"), []);
        assert_eq!(
            stored(dir.path(), &lock, "count"),
            [number(count)],
            "{create}"
        );
    }
}

// LANG-59. A collection passed by name stays the creator's: its rows are not
// copied, and the new instance reads the ones added later as well.
// The new instance can write them too, and the creator keeps the new row.
// Another instance of the same pattern keeps the rows that its creation writes
// out. Both kinds are rows of one relation and stay apart.
#[tokio::test]
async fn a_created_instance_reads_the_collection_that_its_creator_shares() {
    use commonfabric_core_store::schema::Value;
    let source = notes_with(
        r#"interface Shown { total: number }
interface Entry { text: string }
type Shared = { title: Default<string, "Note">; entries: Entry[] };
const append = handler<void, Pick<Shared, "entries">>((_, s) => { s.entries.push({ text: "child" }); });
export const Note = pattern((s: PatternState<Shared>) => ({
  append: append(s),
  total: s.entries.length,
  texts: s.entries.map(entry => entry.text),
  [UI]: <p>{s.title}</p>
}));"#,
        r#"  const piece: InstanceRef<Shown> = Note({ title: "New", entries: s.shared });
  s.topics.push({ name: "shares", piece });
"#,
    )
    .replace("interface Shown {}\n", "")
    .replace("  draft: PerSession", "  shared: Entry[];\n  draft: PerSession")
    .replace(r#""topics" | "marks""#, r#""topics" | "shared""#)
    .replace(
        r#""title">>((_, s) => { s.title = "Closed"; });"#,
        r#""topics">>((_, s) => {
  const piece: InstanceRef<Shown> = Note({ title: "New", entries: [{ text: "own" }] });
  s.topics.push({ name: "keeps", piece });
});"#,
    )
    .replace(
        r#""count" | "topics">>((_, s) => {"#,
        r#""count" | "shared">>((_, s) => {
  s.shared.push({ text: `entry ${s.count}` });"#,
    );
    let (dir, hash, lock) = seed_pattern(&source);
    let child = PlanHash(compile_board(&source).links[0].plan_hash);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    save(addr, &lock, 1, &source).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    for (id, handler) in [(1, "add"), (2, "make"), (3, "add"), (4, "close")] {
        let event = click(&author, hash, &lock, handler, id);
        let outcome = settle(&mut author, &event).await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    }
    drop(author);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let (columns, topics) = stored_rows(dir.path(), &lock, "piece");
    let (name, piece) = (columns["name"], columns["piece"]);

    let (addr, stop, task) = installed::serve(dir.path()).await;
    let list = lock.views.active["entry#Note.texts"];
    let space = installed::id(7).to_vec();
    for (call, (kind, shown, hidden)) in (5..).zip([
        ("shares", ["entry 0", "entry 1"], ["own", "child"]),
        ("keeps", ["own", "own"], ["entry 0", "entry 1"]),
    ]) {
        let topic = topics
            .iter()
            .find(|topic| topic.fields[&name] == Value::Text(kind.into()))
            .unwrap();
        let Value::Ref(instance) = topic.fields[&piece] else {
            panic!("{topic:?}")
        };
        let (page, _) = socket::open_engine(format!("ws://{addr}/ws"), 1).await;
        let (mut page, first) =
            socket::subscription(page, space.clone(), instance.to_vec(), false, list).await;
        for text in shown {
            assert!(contains(&first.rows, text), "{kind} {text}: {first:?}");
        }
        for text in hidden {
            assert!(!contains(&first.rows, text), "{kind} {text}: {first:?}");
        }
        let mut append = click(&page, child, &lock, "append", call);
        append.handler = HandlerId(lock.exports.active["verb:entry#Note.append"]);
        let outcome = settle(&mut page, &append).await;
        assert!(
            matches!(outcome, Outcome::Committed { .. }),
            "{kind}: {outcome:?}"
        );
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let stored = stored(dir.path(), &lock, "text");
    let texts =
        ["entry 0", "entry 1", "own", "child", "child"].map(|text| Value::Text(text.into()));
    assert_eq!(stored.len(), texts.len(), "{stored:?}");
    for text in &texts {
        assert_eq!(
            stored.iter().filter(|v| *v == text).count(),
            texts.iter().filter(|v| *v == text).count(),
            "{stored:?}"
        );
    }
}

// PLAN-101 and STORE-73. The page and its cards keep their rows in one table.
// Each finds rows by a field of its own and shows the list in its own order.
// The list is long, so a view whose index lacked a row would not show it.
#[tokio::test]
async fn patterns_that_read_a_shared_list_in_different_ways_both_write_it() {
    use commonfabric_core_store::schema::Value;
    let source = notes_with(
        r#"interface Shown { total: number }
interface Entry { text: string; kind: string; rank: number }
type Shared = { title: Default<string, "Note">; entries: Entry[] };
const append = handler<void, Pick<Shared, "entries">>((_, s) => {
  if (s.entries.some(entry => entry.rank === 2)) return;
  s.entries.push({ text: "child", kind: "all", rank: 2 });
});
export const Note = pattern((s: PatternState<Shared>) => ({
  append: append(s),
  total: s.entries.length,
  texts: s.entries.filter(entry => entry.kind === "all").toSorted((a, b) => a.rank - b.rank).slice(0, 3).map(entry => ({ text: entry.text })),
  [UI]: <p>{s.title}</p>
}));"#,
        r#"  const piece: InstanceRef<Shown> = Note({ title: "New", entries: s.shared });
  s.topics.push({ name: "shares", piece });
"#,
    )
    .replace("interface Shown {}\n", "")
    .replace("  draft: PerSession", "  shared: Entry[];\n  draft: PerSession")
    .replace(r#""topics" | "marks""#, r#""topics" | "shared""#)
    .replace(
        r#""title">>((_, s) => { s.title = "Closed"; });"#,
        r#""topics">>((_, s) => {
  const piece: InstanceRef<Shown> = Note({ title: "New", entries: [{ text: "own", kind: "all", rank: 9 }] });
  s.topics.push({ name: "keeps", piece });
});"#,
    )
    .replace(
        r#""count" | "topics">>((_, s) => {"#,
        r#""count" | "shared">>((_, s) => {
  for (let i = 0; i < 500; i++) {
    const rank = s.count * 500 + i;
    s.shared.push({ text: `entry ${rank}.`, kind: "all", rank });
  }"#,
    )
    .replace(
        r#""count">>((_, s) => { s.count = s.count + 10; });"#,
        r#""shared">>((_, s) => {
  for (const entry of s.shared.filter(entry => entry.text === "entry 700.")) entry.rank = 5000;
});"#,
    )
    .replace(
        "  count: s.count,\n",
        r#"  last: s.shared.filter(entry => entry.kind === "all").toSorted((a, b) => b.rank - a.rank).slice(0, 3).map(entry => ({ text: entry.text })),
"#,
    );
    let (dir, hash, lock) = seed_pattern(&source);
    let child = PlanHash(compile_board(&source).links[0].plan_hash);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    save(addr, &lock, 1, &source).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let presses = ["add", "make", "close", "add", "add", "add", "bump"];
    for (id, handler) in (1..).zip(presses) {
        let event = click(&author, hash, &lock, handler, id);
        let outcome = settle(&mut author, &event).await;
        assert!(
            matches!(outcome, Outcome::Committed { .. }),
            "{handler}: {outcome:?}"
        );
    }
    drop(author);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let (columns, topics) = stored_rows(dir.path(), &lock, "piece");
    let (name, piece) = (columns["name"], columns["piece"]);
    let card = |kind: &str| {
        let topic = topics
            .iter()
            .find(|topic| topic.fields[&name] == Value::Text(kind.into()))
            .unwrap();
        let Value::Ref(instance) = topic.fields[&piece] else {
            panic!("{topic:?}")
        };
        instance
    };

    // Each view is read again after a restart, from the stored indexes.
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let texts = lock.views.active["entry#Note.texts"];
    let last = lock.views.active["entry#Topics.last"];
    let space = installed::id(7);
    let shown = async |instance: [u8; 32], view: u32| {
        let (page, _) = socket::open_engine(format!("ws://{addr}/ws"), 1).await;
        socket::subscription(page, space.to_vec(), instance.to_vec(), false, view).await
    };
    let expect = |first: &FirstMessage, expected: &[&str]| {
        for text in expected {
            assert!(contains(&first.rows, text), "{text}: {first:?}");
        }
        let entry: Vec<_> = "entry ".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let entries = first
            .rows
            .windows(entry.len())
            .filter(|part| *part == entry);
        let all = expected.iter().filter(|text| text.starts_with("entry "));
        assert_eq!(entries.count(), all.count(), "{first:?}");
    };
    let (_, first) = shown(card("shares"), texts).await;
    expect(&first, &["entry 0.", "entry 1.", "entry 2."]);
    let (_, first) = socket::connect_view(addr, 7, hash, 1, false, last).await;
    expect(&first, &["entry 700.", "entry 1999.", "entry 1998."]);
    let (mut page, first) = shown(card("keeps"), texts).await;
    expect(&first, &["own"]);
    let mut append = click(&page, child, &lock, "append", 20);
    append.handler = HandlerId(lock.exports.active["verb:entry#Note.append"]);
    // The second press finds the row that the first one wrote.
    for id in [20, 21] {
        append.id = vec![id; 32];
        let outcome = settle(&mut page, &append).await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    }
    let (_, first) = shown(card("keeps"), texts).await;
    expect(&first, &["child", "own"]);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(stored(dir.path(), &lock, "rank").len(), 2002);
}

fn once_source() -> String {
    NOTES
        .replace(
            "export const Topics = pattern((s: PatternState<Board>) => ({",
            r#"const note = handler<{ by: number }, Pick<Board, "count">>(({ by }, s) => {
  s.count = s.count + by;
});
export const Topics = pattern((s: PatternState<Board>) => {
  const send = note(s);
  const sent = once(send, s.title === "" ? undefined : { by: 100 }, s.title);
  return {
  send,
  pending: sent.pending,"#,
        )
        .replace("  </div>\n}));", "  </div>\n};});")
}

#[tokio::test]
async fn a_button_starts_an_event_that_a_pattern_sends_once() {
    let source = once_source();
    let (dir, hash, lock) = seed_pattern(&source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    save(addr, &lock, 1, &source).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let close = click(&author, hash, &lock, "close", 1);
    let closed = settle(&mut author, &close).await;
    assert!(matches!(closed, Outcome::Committed { .. }), "{closed:?}");
    expect_frame(&mut author, &[1], None).await;
    drop(author);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(stored(dir.path(), &lock, "count"), [number(100)]);
}

/// A committed batch puts a lower bound on the event time of the next
/// batch. This also fixes the time that DATA-17 puts in each new identifier.
fn advance_clock(root: &std::path::Path, hash: PlanHash) -> i64 {
    use commonfabric_core_store::{
        log::EventOutcome,
        sequencer::{BatchLimits, BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
    };

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let ahead = now as i64 + 3600;
    let mut store = Store::open(installed::path(root, 7)).unwrap();
    let event = QueuedEvent {
        ingress: 1 << 40,
        principal: [1; 32],
        target: vec![],
        retry_key: None,
        plan_hash: hash.0,
        arguments: vec![],
        evidence: None,
        admitted_at_ms: ahead * 1000,
        random_seed: [0; 32],
        provenance: None,
    };
    Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit(
            vec![event],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
            },
            BatchOptions {
                coarse_time_ms: ahead * 1000,
                ..Default::default()
            },
        )
        .unwrap();
    drop(store);
    ahead
}

// T-SERVER-9. The last commit is an hour ahead, as if the clock had since been
// set back.
#[tokio::test]
async fn an_event_is_never_earlier_than_the_last_commit() {
    // An event that creates an instance runs in the directory.
    let source = NOTES.replace(
        r#"make = handler<void, Pick<Board, "topics">>((_, s) => {"#,
        r#"make = handler<void, Pick<Board, "count" | "topics">>((_, s, { time }) => {
  s.count = time;"#,
    );
    assert_ne!(source, NOTES);
    let (dir, hash, lock) = seed_pattern(&source);
    let ahead = advance_clock(dir.path(), hash);

    let (addr, stop, task) = installed::serve(dir.path()).await;
    save(addr, &lock, 1, &source).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut page, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    for id in 2..4 {
        let event = click(&page, hash, &lock, "make", id);
        let outcome = settle(&mut page, &event).await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    }
    drop(page);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let time = commonfabric_core_store::schema::Value::Number((ahead as f64).to_bits());
    assert_eq!(stored(dir.path(), &lock, "count"), [time]);
}

#[tokio::test]
async fn a_button_whose_request_has_no_destination_is_refused_alone() {
    let source = NOTES
        .replace("import {\n", "import {\n  fetch,\n")
        .replace(
            "const close = ",
            r#"const post = handler<void, Pick<Board, "title">>((_, s) => {
  fetch({ method: "POST", url: "https://example.com/", body: s.title });
});
const close = "#,
        )
        .replace(
            "<button onClick={close(s)}>Close</button>",
            "<button onClick={close(s)}>Close</button><button onClick={post(s)}>Post</button>",
        );
    let (dir, hash, lock) = seed_pattern(&source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let (mut other, _) = socket::connect_view(addr, 7, hash, 2, false, view).await;
    let post = click(&author, hash, &lock, "post", 1);
    let posted = settle(&mut author, &post).await;
    assert!(
        matches!(&posted, Outcome::Refused { reason } if reason.class() == ReasonClass::Unsupported(Unsupported::Service)),
        "{posted:?}"
    );
    let close = click(&other, hash, &lock, "close", 2);
    send(&mut other, &close).await;
    expect_update(&mut other, Some(2), "Closed").await;
    expect_update(&mut author, None, "Closed").await;
    drop((author, other));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

const VISITS: &str = r#"
import {
  handler, once, pattern, UI, type Default, type PatternState, type PerUser,
} from "@commonfabric/pattern-language";

type State = { visits: Default<number, 0>; rooms: Default<{ name: string }[], []> };
const visit = handler<{ by: number }, State>(({ by }, s) => { s.visits += by; });
const add = handler<void, State>((_, s) => { s.rooms.push({ name: "hall" }); });
export const Topics = pattern((s: PatternState<State>) => {
  const send = visit(s);
  CALL
  return {
    send,
    [UI]: <div>
      {`visits: ${s.visits}`}
      <button onClick={add(s)}>Add</button>
      PAGE
    </div>,
  };
});
"#;
const DOT: &str = r#"
const Dot = pattern(({ size }: PatternState<{ size: number }>) => ({ [UI]: <i>{size}</i> }));
"#;
const SEND: &str = r#"once<PerUser<boolean>>(send, { by: 1 }).pending ? "waits" : "sent""#;

/// Runs the steps of a test, which wait for an update of a page.
async fn before_timeout(steps: impl Future<Output = ()>) {
    let sent = tokio::time::timeout(std::time::Duration::from_secs(60), steps).await;
    assert!(sent.is_ok(), "no event was sent");
}

/// Waits for the row of the page that counts the visits.
async fn expect_visits(tab: &mut socket::Socket, visits: f64) {
    let frame = expect_frame(tab, &[1], None).await;
    let delta = &frame.deltas[0].delta;
    let mut numbers = delta.windows(8);
    assert!(numbers.any(|n| n == visits.to_le_bytes()), "{frame:?}");
}

/// A person's first read of a call in the user scope sends its event
/// (LANG-136), also where the queue delivers the page.
#[tokio::test]
async fn opening_a_page_sends_the_calls_that_it_reads_once_for_each_person() {
    let alone = VISITS
        .replace("CALL", &format!("const state = {SEND};"))
        .replace("PAGE", "{state}PAGE");
    let with_child = alone.replace("PAGE", "<Dot size={8} />") + DOT;
    for source in [alone.replace("PAGE", ""), with_child] {
        let (dir, hash, lock) = seed_pattern(&source);
        let (addr, stop, task) = installed::serve(dir.path()).await;
        let view = lock.views.active["entry#Topics.[UI]"];
        let open = |person| socket::connect_view(addr, 7, hash, person, false, view);
        before_timeout(async {
            let (mut page, _) = open(1).await;
            expect_visits(&mut page, 1.).await;
            // The same person's next page has nothing to send.
            let (_again, _) = open(1).await;
            let (mut other, _) = open(2).await;
            expect_visits(&mut other, 2.).await;
            expect_visits(&mut page, 2.).await;
        })
        .await;
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        assert_eq!(stored(dir.path(), &lock, "visits"), [number(2)]);
    }
}

/// No event is due for a person who may only read. It is sent when they open
/// the page after they may write (VIEW-90).
#[tokio::test]
async fn opening_a_page_sends_no_call_for_a_reader() {
    let source = VISITS
        .replace("CALL", &format!("const state = {SEND};"))
        .replace("PAGE", "{state}");
    let (dir, hash, lock) = seed_pattern(&source);
    let view = lock.views.active["entry#Topics.[UI]"];
    let set_role = |role| {
        let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
        let person = Subject::Principal(PrincipalId(installed::id(3)));
        store.set_member(person, Some(role)).unwrap();
        store.park().unwrap();
    };
    set_role(Role::Reader);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    before_timeout(async {
        let (mut reader, _) = socket::connect_view(addr, 7, hash, 3, false, view).await;
        let (_other, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
        expect_visits(&mut reader, 1.).await;
    })
    .await;
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(stored(dir.path(), &lock, "visits"), [number(1)]);

    set_role(Role::Writer);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    before_timeout(async {
        let (mut writer, _) = socket::connect_view(addr, 7, hash, 3, false, view).await;
        expect_visits(&mut writer, 2.).await;
    })
    .await;
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(stored(dir.path(), &lock, "visits"), [number(2)]);
}

/// A list of a page has a query of its own.
#[tokio::test]
async fn opening_a_page_sends_the_calls_of_its_lists() {
    let list = format!("{{s.rooms.map((room) => <p>{{room.name}}{{{SEND}}}</p>)}}");
    let source = VISITS.replace("CALL", "").replace("PAGE", &list);
    let (dir, hash, lock) = seed_pattern(&source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let open = |person| socket::connect_view(addr, 7, hash, person, false, view);
    before_timeout(async {
        // The change of the first person sends the event for that person.
        let (mut page, _) = open(1).await;
        let event = click(&page, hash, &lock, "add", 1);
        let outcome = settle(&mut page, &event).await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        let (mut other, _) = open(2).await;
        expect_visits(&mut other, 2.).await;
    })
    .await;
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(stored(dir.path(), &lock, "visits"), [number(2)]);
}

/// A board that calls shelves. Only references that rows and page values hold
/// name them, since the board has no `Members` input.
const SHELVES: &str = r#"
import {
  handler, pattern, UI, type Default, type InstanceRef, type PatternState, type PerSession,
  type PerUser, type Principal, type RequiresOwner, type Verb,
} from "@commonfabric/pattern-language";

interface Shelf { note: Verb<void> }
type ShelfState = { notes: Default<{ text: string; caller: Principal }[], []> };
const note = handler<void, ShelfState>((_, s, { issuer }) => {
  s.notes.push({ text: "Noted", caller: issuer });
});
export const Cupboard = pattern<ShelfState, Shelf>((s: PatternState<ShelfState>) => ({
  note: note(s),
  [UI]: <p>{s.notes.map(item => <i>{item.text}</i>)}</p>
}));
type Board = {
  shelf?: InstanceRef<Shelf>;
  mine?: PerUser<InstanceRef<Shelf>>;
  open?: PerSession<InstanceRef<Shelf>>;
  presses: PerSession<Default<number, 0>>;
  shelves: Default<{ name: string; kept: InstanceRef<Shelf> }[], []>;
  marks: Default<{ mark: string }[], []>;
};
const fill = handler<void, Pick<Board, "shelf" | "shelves">>((_, s) => {
  const shelf: InstanceRef<Shelf> = Cupboard({});
  s.shelf = shelf;
  s.shelves.push({ name: "First", kept: shelf });
});
const keep = handler<void, Pick<Board, "shelf" | "mine">>((_, s) => {
  const shelf = s.shelf;
  if (shelf !== undefined) s.mine = shelf;
});
const mark = handler<void, Pick<Board, "marks">>((_, s) => { s.marks.push({ mark: "Marked" }); });
const tell = handler<void, Pick<Board, "shelf">>((_, s) => {
  const shelf = s.shelf;
  if (shelf !== undefined) shelf.note();
});
const tellMine = handler<void, Pick<Board, "mine">>((_, s) => {
  const shelf = s.mine;
  if (shelf === undefined) throw new Error("Keep a shelf first.");
  shelf.note();
});
const tellOpen = handler<void, Pick<Board, "open">>((_, s) => {
  const shelf = s.open;
  if (shelf !== undefined) shelf.note();
});
const tellFirst = handler<void, Pick<Board, "shelves">>((_, s) => {
  const found = s.shelves.find(row => row.name === "First");
  if (found !== undefined) found.kept.note();
});
const tellRow = handler<{ kept: InstanceRef<Shelf> }, {}>(({ kept }) => { kept.note(); });
const press = handler<void, Pick<Board, "shelf" | "presses">>((_, s) => {
  s.presses = s.presses + 1;
  const shelf = s.shelf;
  if (shelf !== undefined) shelf.note();
});
export const Topics = pattern((s: PatternState<Board>) => {
  const { shelf } = s;
  const tellThis = tellRow(s);
  return {
    told: tell(s),
    [UI]: <div>
      <i>{s.presses}</i>
      <button onClick={fill(s)}>Fill</button>
      <button onClick={keep(s)}>Keep</button>
      <button onClick={mark(s)}>Mark</button>
      <button onClick={tell(s)}>Tell</button>
      <button onClick={tellMine(s)}>Tell mine</button>
      <button onClick={tellOpen(s)}>Tell open</button>
      <button onClick={tellFirst(s)}>Tell first</button>
      <button onClick={press(s)}>Press</button>
      {shelf !== undefined && <button onClick={() => shelf.note()}>Direct</button>}
      {s.shelves.map(row => <button onClick={() => tellThis({ kept: row.kept })}>{row.name}</button>)}
      {s.marks.map(item => <p>{item.mark}</p>)}
    </div>
  };
});
"#;

/// A stored board that holds a reference to one shelf.
struct Shelves {
    dir: tempfile::TempDir,
    hash: PlanHash,
    plan: commonfabric_core_ir::plan::ExecutablePlan,
    lock: PlanLock,
    shelf: [u8; 32],
    /// The row of the list that keeps the shelf.
    row: [u8; 32],
}

impl Shelves {
    async fn new(source: &str) -> Self {
        let (dir, hash, lock) = seed_pattern(source);
        let plan = compile_board(source).plan_bytes;
        let (plan, _) = decode_hashed_executable(&plan).unwrap();
        let mut shelves = Self {
            dir,
            hash,
            plan,
            lock,
            shelf: [0; 32],
            row: [0; 32],
        };
        let (addr, stop, task) = installed::serve(shelves.dir.path()).await;
        save(addr, &shelves.lock, 1, source).await;
        let mut page = shelves.page(addr, 1).await;
        let fill = shelves.press(&page, "entry#fill", 90);
        let filled = settle(&mut page, &fill).await;
        assert!(matches!(filled, Outcome::Committed { .. }), "{filled:?}");
        drop(page);
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        let (columns, rows) = stored_rows(shelves.dir.path(), &shelves.lock, "kept");
        let [row] = &rows[..] else { panic!("{rows:?}") };
        let commonfabric_core_store::schema::Value::Ref(shelf) = row.fields[&columns["kept"]]
        else {
            panic!("{row:?}")
        };
        (shelves.shelf, shelves.row) = (shelf, row.id);
        shelves
    }

    async fn page(&self, addr: std::net::SocketAddr, member: u8) -> socket::Socket {
        let view = self.lock.views.active["entry#Topics.[UI]"];
        socket::connect_view(addr, 7, self.hash, member, false, view)
            .await
            .0
    }

    /// The event of a button. Each reference that it carries names the shelf.
    fn press(&self, page: &socket::Socket, handler: &str, id: u8) -> client::Event {
        use commonfabric_core_exec::Reference;
        use commonfabric_core_ir::{identity::Id, plan::TypeDef};
        let mut event = socket::browser_event(page, 7, self.hash, &[id; 32]);
        let Some(&number) = self.lock.handlers.active.get(handler) else {
            panic!("{handler}: {:?}", self.lock.handlers.active)
        };
        event.handler = HandlerId(number);
        let argument = self.plan.handlers[&event.handler].argument_row_type;
        let TypeDef::Row { fields } = &self.plan.types[argument.0 as usize] else {
            panic!("{handler} takes no record")
        };
        let shelf = Value::Reference(Reference::Handle(Id::from_bytes(self.shelf)));
        let shelf = Datum::new(shelf, LabelDictionary::new().public());
        event.arguments = fields.keys().map(|id| (id.0, shelf.clone())).collect();
        event
    }

    /// Adds the value that the page holds for a `PerSession` field.
    fn with_session(&self, event: &mut client::Event, member: u8, name: &str, value: Value) {
        let relation = self.lock.relations.active["entry#Topics/PerSession"];
        let field = FieldId(self.lock.fields[&relation].active[name]);
        let partition = u32::from_le_bytes(installed::id(member)[..4].try_into().unwrap()).max(1);
        let instance = event.instance.as_slice().try_into().unwrap();
        let row = client::session_key(instance, RelationId(relation), partition);
        let value = Datum::new(value, LabelDictionary::new().public());
        event.session_values.fields.insert((row, field), value);
    }

    /// Who made each call that the shelf ran, from the rows that the shelf owns.
    fn callers(&self) -> Vec<commonfabric_core_store::schema::Value> {
        let (columns, notes) = stored_rows(self.dir.path(), &self.lock, "caller");
        assert!(
            notes.iter().all(|note| note.owner == self.shelf),
            "{notes:?}"
        );
        notes
            .iter()
            .map(|note| note.fields[&columns["caller"]].clone())
            .collect()
    }
}

/// How a row stores a member of the space.
fn person(member: u8) -> commonfabric_core_store::schema::Value {
    let key = socket::key(member);
    let name = commonfabric_core_ir::plan::Text::from(key.did().as_str());
    commonfabric_core_store::schema::Value::Opaque(name.index_key().to_vec())
}

/// The key of the handler that a button's own `shelf.note()` runs.
fn direct(lock: &PlanLock) -> &str {
    let mut handlers = lock.handlers.active.keys();
    handlers
        .find(|name| name.starts_with("interface:") && name.ends_with(".note"))
        .unwrap_or_else(|| panic!("{lock:?}"))
}

// T-CALL-1. A press commits what the exported verb of the same handler commits.
#[tokio::test]
async fn a_button_calls_the_instance_that_a_stored_reference_names() {
    let shelves = Shelves::new(SHELVES).await;
    let (addr, stop, task) = installed::serve(shelves.dir.path()).await;
    let mut page = shelves.page(addr, 1).await;
    let mut results = vec![];
    // A field, a row of a list, a reference that the event carries, and a
    // button that calls the shelf itself.
    let handlers = [
        "entry#tell",
        "entry#tellFirst",
        "entry#tellRow",
        direct(&shelves.lock),
    ];
    for (id, handler) in (1..).zip(handlers) {
        let mut event = shelves.press(&page, handler, id);
        if handler == "entry#tellRow" {
            event.owning_row = Some(shelves.row);
        }
        let first = settle(&mut page, &event).await;
        let again = settle(&mut page, &event).await;
        results.push((handler, first == again, first));
    }
    drop(page);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    for (handler, same, outcome) in &results {
        assert!(
            *same && matches!(outcome, Outcome::Committed { .. }),
            "{handler}: {results:#?}"
        );
    }
    assert_eq!(shelves.callers(), vec![person(1); 4]);
}

#[tokio::test]
async fn a_button_calls_the_instance_that_each_person_keeps() {
    let shelves = Shelves::new(SHELVES).await;
    let (addr, stop, task) = installed::serve(shelves.dir.path()).await;
    let mut owner = shelves.page(addr, 1).await;
    let mut other = shelves.page(addr, 2).await;
    // Only the second member keeps the shelf, so only that member can call it.
    let keep = shelves.press(&other, "entry#keep", 1);
    let kept = settle(&mut other, &keep).await;
    let tell = shelves.press(&other, "entry#tellMine", 2);
    let told = settle(&mut other, &tell).await;
    let missing = shelves.press(&owner, "entry#tellMine", 3);
    let missed = settle(&mut owner, &missing).await;
    drop((owner, other));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert!(matches!(kept, Outcome::Committed { .. }), "{kept:?}");
    assert!(matches!(told, Outcome::Committed { .. }), "{told:?}");
    assert!(
        matches!(&missed, Outcome::Refused { reason } if reason.class() == ReasonClass::Handler),
        "{missed:?}"
    );
    assert_eq!(shelves.callers(), [person(2)]);
}

#[tokio::test]
async fn a_button_calls_an_instance_and_changes_what_its_page_holds() {
    use commonfabric_core_exec::Reference;
    use commonfabric_core_ir::identity::Id;
    let shelves = Shelves::new(SHELVES).await;
    let (addr, stop, task) = installed::serve(shelves.dir.path()).await;
    let mut page = shelves.page(addr, 1).await;
    let mut press = shelves.press(&page, "entry#press", 1);
    shelves.with_session(&mut press, 1, "presses", Value::Number(Number::new(0.0)));
    send(&mut page, &press).await;
    let answer = socket::receive(&mut page).await;
    let mut open = shelves.press(&page, "entry#tellOpen", 2);
    let shelf = Value::Reference(Reference::Handle(Id::from_bytes(shelves.shelf)));
    shelves.with_session(&mut open, 1, "open", shelf);
    let opened = settle(&mut page, &open).await;
    // The page stays usable, and its next event runs from the same session.
    let mark = shelves.press(&page, "entry#mark", 3);
    let marked = settle(&mut page, &mark).await;
    drop(page);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert!(matches!(marked, Outcome::Committed { .. }), "{marked:?}");
    assert!(
        matches!(&answer, ServerMessage::Frame(frame)
            if matches!(frame.outcomes[..], [ref o] if matches!(o.kind, Outcome::Committed { .. }))),
        "{answer:?}"
    );
    assert!(matches!(opened, Outcome::Committed { .. }), "{opened:?}");
    assert_eq!(shelves.callers(), [person(1), person(1)]);
}

/// A board whose buttons read the shelf that the tab keeps, or only look whether
/// it keeps one. The directory serves the page because it shows an answer.
fn labeled_shelves() -> String {
    let mut source = SHELVES.to_owned();
    for (from, to) in [
        ("note: Verb<void> }", "note: Verb<void>; label: string }"),
        (
            "  note: note(s),\n",
            "  note: note(s),\n  label: s.notes.length === 0 ? \"Empty\" : \"Used\",\n",
        ),
        ("  handler, pattern,", "  generateText, handler, pattern,"),
        (
            "<i>{s.presses}</i>",
            "<i>{s.presses}</i><b>{generateText({ prompt: \"\" }).result ?? \"idle\"}</b>",
        ),
        (r#"Pick<Board, "open">"#, r#"Pick<Board, "open" | "marks">"#),
        (
            "const shelf = s.open;\n  if (shelf !== undefined) shelf.note();",
            "const shelf = s.open;\n  if (shelf !== undefined) s.marks.push({ mark: shelf.label });",
        ),
        (
            "const tellFirst =",
            r#"const look = handler<void, Pick<Board, "open" | "marks">>((_, s) => {
  // It can read the instance, and does so only after many presses.
  if (s.marks.length > 99 && s.open !== undefined) s.marks.push({ mark: s.open.label });
  s.marks.push({ mark: s.open === undefined ? "None" : "Open" });
});
const forget = handler<void, Pick<Board, "shelf" | "shelves">>((_, s) => {
  s.shelf = undefined;
  for (const row of s.shelves) s.shelves.remove(row);
});
const tellFirst ="#,
        ),
        (
            "<button onClick={press(s)}>",
            "<button onClick={look(s)}>Look</button>
      <button onClick={forget(s)}>Forget</button>
      <button onClick={press(s)}>",
        ),
    ] {
        assert_eq!(source.matches(from).count(), 1, "{from}");
        source = source.replace(from, to);
    }
    source
}

/// Presses `handler` on a page that keeps the instance `open`.
async fn press_with_open(
    shelves: &Shelves,
    page: &mut socket::Socket,
    (handler, id): (&str, u8),
    member: u8,
    open: [u8; 32],
) -> Outcome {
    use commonfabric_core_exec::Reference;
    use commonfabric_core_ir::identity::Id;
    let mut press = shelves.press(page, handler, id);
    let open = Value::Reference(Reference::Handle(Id::from_bytes(open)));
    shelves.with_session(&mut press, member, "open", open);
    settle(page, &press).await
}

/// The handler reads a field of the instance that its tab keeps, whether a row
/// of the page names that instance or not.
#[tokio::test]
async fn a_button_reads_the_instance_that_its_page_holds() {
    let shelves = Shelves::new(&labeled_shelves()).await;
    let (addr, stop, task) = installed::serve(shelves.dir.path()).await;
    let mut page = shelves.page(addr, 1).await;
    let named = press_with_open(&shelves, &mut page, ("entry#tellOpen", 1), 1, shelves.shelf).await;
    let forget = shelves.press(&page, "entry#forget", 2);
    let forgotten = settle(&mut page, &forget).await;
    let unnamed =
        press_with_open(&shelves, &mut page, ("entry#tellOpen", 3), 1, shelves.shelf).await;
    drop(page);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    for outcome in [&named, &forgotten, &unnamed] {
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    }
    let marks = stored(shelves.dir.path(), &shelves.lock, "mark");
    let text = commonfabric_core_store::schema::Value::text(&"Empty".into());
    assert_eq!(marks, [text.clone(), text]);
}

/// A tab can also keep a verb that it was given.
#[tokio::test]
async fn a_button_acts_beside_a_verb_that_its_page_keeps() {
    use commonfabric_core_exec::Reference;
    use commonfabric_core_ir::identity::Id;
    let mut source = labeled_shelves();
    for (from, to) in [
        (
            "  presses: PerSession<Default<number, 0>>;",
            "  act?: PerSession<Verb<{ by: number }>>;\n  presses: PerSession<Default<number, 0>>;",
        ),
        (
            "const forget =",
            r#"const acts = handler<void, Pick<Board, "act" | "marks">>((_, s) => {
  s.marks.push({ mark: s.act === undefined ? "None" : "Act" });
});
const forget ="#,
        ),
        (
            "<button onClick={look(s)}>Look</button>",
            "<button onClick={look(s)}>Look</button><button onClick={acts(s)}>Act</button>",
        ),
    ] {
        assert_eq!(source.matches(from).count(), 1, "{from}");
        source = source.replace(from, to);
    }
    let shelves = Shelves::new(&source).await;
    let (addr, stop, task) = installed::serve(shelves.dir.path()).await;
    let mut page = shelves.page(addr, 1).await;
    let mut press = shelves.press(&page, "entry#acts", 1);
    // The server accepts only an identifier that it sent to the page.
    let act = Value::Reference(Reference::Handle(Id::from_bytes(shelves.shelf)));
    shelves.with_session(&mut press, 1, "act", act);
    let outcome = settle(&mut page, &press).await;
    drop(page);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    let marks = stored(shelves.dir.path(), &shelves.lock, "mark");
    assert_eq!(
        marks,
        [commonfabric_core_store::schema::Value::text(&"Act".into())]
    );
}

/// Only a read of the instance is refused, with the same answer whether the
/// person may not read the instance, it was removed, or it never existed.
#[tokio::test]
async fn a_button_does_not_read_an_instance_that_is_closed_to_the_person() {
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_exec::space_instance::SpaceVerbId;
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_server::{
        protocol::{EventMessage, call},
        resolve::space_instance,
    };
    use commonfabric_core_store::labels::LabelStore;

    let source = labeled_shelves()
        .replace("type PerUser,", "type PerUser, type Confidential, type CurrentPrincipal,")
        .replace("type Board = {", r#"type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type Board = {
  secret: PerUser<Confidential<Default<string, "">, Own>>;"#)
        .replace("const forget =", r#"const read = handler<void, Pick<Board, "open" | "secret">>((_, s) => {
  const shelf = s.open;
  if (shelf !== undefined) s.secret = shelf.label;
});
const remember = handler<void, Pick<Board, "open" | "shelves">>((_, s) => {
  const shelf = s.open;
  if (shelf !== undefined) s.shelves.push({ name: "Again", kept: shelf });
});
const forget ="#)
        .replace("<button onClick={look(s)}>", r#"<button onClick={read(s)}>Read</button>
      <button onClick={remember(s)}>Remember</button>
      <button onClick={look(s)}>"#);
    for removed in [false, true] {
        let shelves = Shelves::new(&source).await;
        let mut store = Store::open(installed::path(shelves.dir.path(), 7)).unwrap();
        let reserved = space_instance(&store).unwrap();
        if !removed {
            let owner = Atom::User(socket::key(1).did().to_string());
            let mut labels = LabelStore::open(&store).unwrap();
            let class = labels
                .write(&mut store, |tx| {
                    tx.intern_class(Label {
                        confidentiality: vec![vec![owner]],
                        ..Default::default()
                    })
                })
                .unwrap();
            store
                .write(|w| w.label_instance(Id::from_bytes(shelves.shelf), class))
                .unwrap();
        }
        store.park().unwrap();
        let (addr, stop, task) = installed::serve(shelves.dir.path()).await;
        // The page can only name an instance that the server showed to it.
        let mut page = shelves.page(addr, 2).await;
        let mut owner = shelves.page(addr, 1).await;
        if removed {
            let forget = shelves.press(&owner, "entry#forget", 80);
            settle(&mut owner, &forget).await;
            let shelf = call::Value::Bytes(shelves.shelf.to_vec());
            let remove = ClientMessage::Event(EventMessage {
                space: installed::id(7).to_vec(),
                instance: reserved.as_bytes().to_vec(),
                handler: SpaceVerbId::Remove as u32,
                client_event_id: vec![81; 32],
                plan: None,
                created_at_ms: forget.created_at,
                arguments: arguments(&[(1, shelf)].into()).unwrap(),
                evidence: None,
                session_values: vec![],
                owning_row: None,
                dependencies: vec![],
                statement: vec![],
            });
            owner
                .send(Message::Binary(remove.encode().unwrap().into()))
                .await
                .unwrap();
            let reply = socket::receive(&mut owner).await;
            assert!(
                matches!(&reply, ServerMessage::Frame(frame)
                if matches!(frame.outcomes[0].kind, Outcome::Committed { .. })),
                "{reply:?}"
            );
        } else {
            // The owner can read the title into a private field. Even without
            // reading the title, the reference cannot go into a public list.
            let read =
                press_with_open(&shelves, &mut owner, ("entry#read", 82), 1, shelves.shelf).await;
            assert!(matches!(read, Outcome::Committed { .. }), "{read:?}");
            let public = press_with_open(
                &shelves,
                &mut owner,
                ("entry#remember", 83),
                1,
                shelves.shelf,
            )
            .await;
            assert!(
                matches!(&public, Outcome::Refused { reason } if reason.class() == ReasonClass::Policy),
                "{public:?}"
            );
        }
        drop(owner);
        let looked =
            press_with_open(&shelves, &mut page, ("entry#look", 1), 2, shelves.shelf).await;
        let closed =
            press_with_open(&shelves, &mut page, ("entry#tellOpen", 2), 2, shelves.shelf).await;
        // The page never had this identifier.
        let unknown = press_with_open(&shelves, &mut page, ("entry#tellOpen", 3), 2, [9; 32]).await;
        drop(page);
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        assert!(matches!(looked, Outcome::Committed { .. }), "{looked:?}");
        assert!(
            matches!(&closed, Outcome::Refused { reason } | Outcome::Rejected { reason }
                if reason.class() == ReasonClass::NotFound),
            "{closed:?}"
        );
        assert_eq!(closed, unknown);
        if !removed {
            let private = stored(shelves.dir.path(), &shelves.lock, "secret");
            assert_eq!(
                private,
                [commonfabric_core_store::schema::Value::text(
                    &"Empty".into()
                )]
            );
        }
        let marks = stored(shelves.dir.path(), &shelves.lock, "mark");
        let text = commonfabric_core_store::schema::Value::text(&"Open".into());
        assert_eq!(marks, [text]);
    }
}

#[tokio::test]
async fn a_button_calls_an_instance_only_as_the_person_who_presses() {
    let source = SHELVES.replace(
        "const note = handler<void, ShelfState>",
        "const note = handler<RequiresOwner<void>, ShelfState>",
    );
    assert_ne!(source, SHELVES);
    let shelves = Shelves::new(&source).await;
    let (addr, stop, task) = installed::serve(shelves.dir.path()).await;
    let mut owner = shelves.page(addr, 1).await;
    let mut other = shelves.page(addr, 2).await;
    let tell = shelves.press(&other, "entry#tell", 1);
    let refused = settle(&mut other, &tell).await;
    let direct = shelves.press(&other, direct(&shelves.lock), 2);
    let direct = settle(&mut other, &direct).await;
    let mark = shelves.press(&other, "entry#mark", 3);
    let marked = settle(&mut other, &mark).await;
    let tell = shelves.press(&owner, "entry#tell", 4);
    let told = settle(&mut owner, &tell).await;
    drop((owner, other));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    for outcome in [&refused, &direct] {
        let reason = match outcome {
            Outcome::Refused { reason } | Outcome::Rejected { reason } => reason,
            _ => panic!("{outcome:?}"),
        };
        assert_eq!(
            reason.class(),
            ReasonClass::Role(Role::Owner),
            "{outcome:?}"
        );
    }
    assert!(matches!(marked, Outcome::Committed { .. }), "{marked:?}");
    assert!(matches!(told, Outcome::Committed { .. }), "{told:?}");
    assert_eq!(shelves.callers(), [person(1)]);
}

/// A list that anyone who may read it can add to.
const VOTES: &str = r#"
import {
  type AdmitsSender, type Default, handler, pattern, type PatternState, type PerSession,
  type Principal, type RequiresOwner, UI,
} from "@commonfabric/pattern-language";

type State = {
  votes: Default<{ by: Principal; why: string }[], []>;
  draft: PerSession<Default<string, "none">>;
};
const vote = handler<AdmitsSender<void>, State>((_, s, { issuer }) => {
  s.votes.push({ by: issuer, why: s.draft });
  s.draft = "none";
});
const hidden = handler<AdmitsSender<void>, Pick<State, "votes">>((_, s, { issuer }) => {
  s.votes.push({ by: issuer, why: "hidden" });
});
const add = handler<void, Pick<State, "votes">>((_, s, { issuer }) => {
  s.votes.push({ by: issuer, why: "added" });
});
const close = handler<RequiresOwner<void>, Pick<State, "votes">>((_, s, { issuer }) => {
  s.votes.push({ by: issuer, why: "closed" });
});
export const Topics = pattern((s: PatternState<State>) => ({
  vote: vote(s), add: add(s), close: close(s),
  [UI]: <div>
    <button onClick={vote(s)}>Vote</button>
    <button onClick={hidden(s)}>Hidden</button>
    <button onClick={add(s)}>Add</button>
    <button onClick={close(s)}>Close</button>
    {s.votes.map(item => <p>{item.why}</p>)}
  </div>
}));
"#;

// SHARE-22. A button admits the people that its exported verb admits.
#[tokio::test]
async fn a_readers_button_sends_a_verb_that_admits_readers() {
    let (dir, hash, lock) = seed_pattern(VOTES);
    let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let reader = Subject::Principal(PrincipalId(installed::id(3)));
    store.set_member(reader, Some(Role::Reader)).unwrap();
    store.park().unwrap();
    let view = lock.views.active["entry#Topics.[UI]"];
    let relation = lock.relations.active["entry#Topics/PerSession"];
    let field = FieldId(lock.fields[&relation].active["draft"]);
    let mut outcomes = vec![];
    // The writer goes first, so that the reader's page has rows. A button in a
    // row of the list names that row in its event.
    let mut listed = None;
    for (member, id) in [(2, 1), (3, 11)] {
        let (addr, stop, task) = installed::serve(dir.path()).await;
        let (mut page, _) = socket::connect_view(addr, 7, hash, member, false, view).await;
        let buttons = ["vote", "hidden", "add", "close"].map(|name| (name, None));
        let mut buttons = buttons.to_vec();
        if let Some(row) = listed {
            buttons.extend([("vote", Some(row)), ("hidden", Some(row))]);
            buttons.push(("vote", Some([9; 32])));
        }
        for (id, (name, row)) in (id..).zip(buttons) {
            let mut event = socket::browser_event(&page, 7, hash, &[id; 32]);
            event.owning_row = row;
            event.handler = HandlerId(lock.handlers.active[&format!("entry#{name}")]);
            event.arguments.clear();
            if name == "vote" {
                let member = installed::id(member)[..4].try_into().unwrap();
                let instance = event.instance.as_slice().try_into().unwrap();
                let partition = u32::from_le_bytes(member).max(1);
                let row = client::session_key(instance, RelationId(relation), partition);
                let draft = Value::Text("my reason".into());
                let draft = Datum::new(draft, LabelDictionary::new().public());
                event.session_values.fields.insert((row, field), draft);
            }
            let outcome = settle(&mut page, &event).await;
            let class = match outcome {
                Outcome::Committed { .. } => None,
                Outcome::Refused { reason } | Outcome::Rejected { reason } => Some(reason.class()),
                _ => panic!("{name}: {outcome:?}"),
            };
            outcomes.push((member, name, class));
        }
        drop(page);
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        listed = Some(stored_rows(dir.path(), &lock, "why").1[0].id);
    }
    assert_eq!(
        outcomes,
        [
            (2, "vote", None),
            (2, "hidden", None),
            (2, "add", None),
            (2, "close", Some(ReasonClass::Role(Role::Owner))),
            (3, "vote", None),
            (3, "hidden", None),
            (3, "add", Some(ReasonClass::Role(Role::Writer))),
            (3, "close", Some(ReasonClass::Role(Role::Owner))),
            (3, "vote", None),
            (3, "hidden", None),
            (3, "vote", Some(ReasonClass::NotFound)),
        ]
    );
    let (columns, votes) = stored_rows(dir.path(), &lock, "why");
    let text = |value: &str| {
        let text = commonfabric_core_ir::plan::Text::from(value);
        commonfabric_core_store::schema::Value::Text(text.index_key().to_vec())
    };
    let mut votes = votes
        .iter()
        .map(|row| {
            (
                row.fields[&columns["by"]].clone(),
                row.fields[&columns["why"]].clone(),
            )
        })
        .collect::<Vec<_>>();
    votes.sort_by_key(|vote| format!("{vote:?}"));
    let mut expected = vec![
        (person(3), text("my reason")),
        (person(3), text("my reason")),
        (person(2), text("my reason")),
        (person(2), text("hidden")),
        (person(3), text("hidden")),
        (person(3), text("hidden")),
        (person(2), text("added")),
    ];
    expected.sort_by_key(|vote| format!("{vote:?}"));
    assert_eq!(votes, expected);
}

/// A call from outside a page has no tab, so nobody states its lists (CLIENT-53).
/// The handler runs on the declared default.
#[tokio::test]
async fn a_call_without_a_page_finds_no_list_of_a_tab() {
    let board = [
        (
            "title: Default",
            "lines: PerSession<Default<{ text: string }[], []>>;\n  title: Default",
        ),
        (
            r#"const file = handler<void, Pick<Board, "title">>((_, s) => {
  s.title = "Filed";"#,
            r#"const file = handler<void, Pick<Board, "title" | "lines">>((_, s) => {
  s.title = `Filed ${s.lines.length}`;"#,
        ),
    ];
    let engine = board.iter().fold(BOARD.to_string(), |source, (old, new)| {
        assert!(source.contains(old));
        source.replacen(old, new, 1)
    });
    let directory = engine
        .replacen("handler, pattern,", "generateText, handler, pattern,", 1)
        .replacen(
            "<span>{s.title}",
            r#"<b>{generateText({ prompt: "" }).result ?? "idle"}</b><span>{s.title}"#,
            1,
        );
    for source in [engine, directory] {
        let (dir, hash, lock, _) = seed_source(&source, false);
        let (addr, stop, task) = installed::serve(dir.path()).await;
        let mut caller = board_caller(addr).await;
        let mut event = socket::browser_event(&caller, 7, hash, &[1; 32]);
        event.handler = HandlerId(lock.exports.active["verb:entry#Topics.file"]);
        event.arguments.clear();
        let outcome = settle(&mut caller, &event).await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        drop(caller);
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        let stored = stored(dir.path(), &lock, "title");
        let title = commonfabric_core_ir::plan::Text::from("Filed 0");
        let title = commonfabric_core_store::schema::Value::Text(title.index_key().to_vec());
        assert_eq!(stored, [title]);
    }
}

/// The same button reads a stored list, opens the selection in the tab and
/// remembers it for the person. Saving the selection would change the list.
#[tokio::test]
async fn a_reader_unfolds_a_stored_list_and_changes_only_their_own_selection() {
    let source = r#"
import {type Default, handler, pattern, type PatternState, type PerSession,
 type PerUser, UI} from "@commonfabric/pattern-language";
type State = {
  items: Default<{title:string}[], []>;
  open: PerSession<Default<string, "">>;
  filter: PerUser<Default<string, "">>;
};
const add = handler<void,State>((_,s)=>{s.items.push({title:"Lemon"});});
const unfold = handler<void,State>((_,s)=>{
  for (const item of s.items) s.open = item.title;
});
const select = handler<void,State>((_,s)=>{
  for (const item of s.items) s.filter = item.title;
});
const save = handler<void,State>((_,s)=>{
  s.filter = "Lost";
  for (const item of s.items) item.title = "Lemon";
});
export const Topics = pattern((s: PatternState<State>) => ({
  [UI]: <div>
    <button onClick={add(s)}>Add</button>
    <button onClick={unfold(s)}>Open</button>
    <button onClick={select(s)}>Select</button>
    <button onClick={save(s)}>Save</button>
    <p>{s.open}</p><p>{s.filter}</p>
    {s.items.map(item => <p>{item.title}</p>)}
  </div>
}));
"#;
    let (dir, hash, lock) = seed_pattern(source);
    let view = lock.views.active["entry#Topics.[UI]"];
    let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
    for member in [3, 4] {
        store
            .set_member(
                Subject::Principal(PrincipalId(installed::id(member))),
                Some(Role::Reader),
            )
            .unwrap();
    }
    store.park().unwrap();
    let (addr, stop, task) = installed::serve(dir.path()).await;
    for (member, name, id) in [
        (1, "add", 1),
        (3, "unfold", 2),
        (3, "select", 3),
        (3, "save", 4),
        (4, "select", 5),
    ] {
        let (mut tab, _) = socket::connect_view(addr, 7, hash, member, false, view).await;
        let event = click(&tab, hash, &lock, name, id);
        let answer = settle(&mut tab, &event).await;
        if name == "save" {
            assert!(
                matches!(&answer, Outcome::Refused{reason} | Outcome::Rejected{reason} if reason.class()==ReasonClass::Role(Role::Writer)),
                "{answer:?}"
            );
        } else {
            assert!(
                matches!(answer, Outcome::Committed { .. }),
                "{name}: {answer:?}"
            );
        }
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let (fields, rows) = stored_rows(dir.path(), &lock, "filter");
    assert_eq!(rows.len(), 2);
    assert_ne!(rows[0].owner, rows[1].owner);
    assert!(
        rows.iter()
            .all(|row| row.fields[&fields["filter"]] == shown("Lemon"))
    );
    assert_eq!(stored(dir.path(), &lock, "title"), [shown("Lemon")]);
}

#[tokio::test]
async fn the_personal_row_limit_is_per_reader_and_charges_only_live_rows() {
    let source = r#"
import {type Default, handler, pattern, type PatternState, type PerUser, UI}
 from "@commonfabric/pattern-language";
type State = { notes: PerUser<Default<{note:string}[], []>> };
const add = handler<void,State>((_,s)=>{s.notes.push({note:"a".repeat(80000)});});
const clear = handler<void,State>((_,s)=>{for (const note of s.notes) s.notes.remove(note);});
export const Topics = pattern((s: PatternState<State>) => ({
  [UI]:<div><button onClick={add(s)}>Add</button><button onClick={clear(s)}>Clear</button><span>{s.notes.length}</span></div>
}));
"#;
    let (dir, hash, lock) = seed_pattern(source);
    let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
    for member in [3, 4] {
        store
            .set_member(
                Subject::Principal(PrincipalId(installed::id(member))),
                Some(Role::Reader),
            )
            .unwrap();
    }
    store.park().unwrap();
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut tab, _) = socket::connect_view(addr, 7, hash, 3, false, view).await;
    let mut written = 0;
    for id in 1..=16 {
        let event = click(&tab, hash, &lock, "add", id);
        let answer = settle(&mut tab, &event).await;
        if let Outcome::Refused { reason } = &answer {
            use commonfabric_core_store::schema::outcome::{Detail, Limit};
            assert_eq!(
                reason.detail(),
                Some(&Detail::Limit {
                    limit: Limit::ValueBytes,
                    value: 1_048_576
                })
            );
            break;
        }
        assert!(matches!(answer, Outcome::Committed { .. }), "{answer:?}");
        written += 1;
    }
    assert!((1..16).contains(&written), "{written}");
    let (mut other, _) = socket::connect_view(addr, 7, hash, 4, false, view).await;
    let event = click(&other, hash, &lock, "add", 20);
    let answer = settle(&mut other, &event).await;
    assert!(matches!(answer, Outcome::Committed { .. }), "{answer:?}");
    drop((tab, other));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let (_, rows) = stored_rows(dir.path(), &lock, "note");
    assert_eq!(rows.len(), written + 1);
    let foreign = rows
        .iter()
        .find(|row| row.owner == installed::id(3))
        .unwrap();
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let (mut other, _) = socket::connect_view(addr, 7, hash, 4, false, view).await;
    let mut event = click(&other, hash, &lock, "clear", 21);
    event.owning_row = Some(foreign.id);
    let answer = settle(&mut other, &event).await;
    assert!(
        matches!(&answer, Outcome::Refused {reason} | Outcome::Rejected {reason}
        if reason.class() == ReasonClass::NotFound),
        "{answer:?}"
    );
    let (mut tab, _) = socket::connect_view(addr, 7, hash, 3, false, view).await;
    for (name, id) in [("clear", 22), ("add", 23)] {
        let event = click(&tab, hash, &lock, name, id);
        let answer = settle(&mut tab, &event).await;
        assert!(matches!(answer, Outcome::Committed { .. }), "{answer:?}");
    }
    drop((tab, other));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    assert_eq!(stored_rows(dir.path(), &lock, "note").1.len(), 2);
}
