//! Exported verbs share a socket with Engine and directory subscriptions.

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
        SubscribeMessage, ViewWindow,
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
            inputs: bundle::singleton_inputs(&lock),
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
async fn review_of_file_does_not_block_the_close_export_with_a_colliding_handler() {
    let source = BOARD
        .replace("file: file(s),", "file: file(s), close: close(s),")
        .replace(
            "<span>{s.title}",
            "<button onClick={file(s)}>File</button><span>{s.title}",
        );
    let (dir, hash, lock, file_handler) = seed_source(&source, true);
    let file = lock.handlers.active["entry#close"];
    let close = lock.exports.active["verb:entry#Topics.close"];
    let policy = serde_json::from_value(serde_json::json!({"reviewed_actions":[{
        "plan": socket::hex(&hash.0), "verb": file, "template": socket::hex(&[1;32]),
        "action":"confirm", "purpose":"file", "inputs":{}
    }]}))
    .unwrap();
    let (addr, stop, task) = installed::serve_with_policy(dir.path(), policy).await;
    let mut caller = board_caller(addr).await;
    for (id, verb) in [(1, file), (2, close)] {
        let mut event = socket::browser_event(&caller, 7, hash, &[id; 32]);
        event.handler = HandlerId(verb);
        event.arguments.clear();
        send(&mut caller, &event).await;
        let outcome = receipt(&mut caller, &event).await;
        if verb == file {
            assert!(
                matches!(&outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::Evidence),
                "{outcome:?}"
            );
        } else {
            assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        }
    }
    let (mut browser, _) = socket::connect_view(
        addr,
        7,
        hash,
        1,
        false,
        lock.views.active["entry#Topics.[UI]"],
    )
    .await;
    let mut click = socket::browser_event(&browser, 7, hash, &[3; 32]);
    click.handler = file_handler;
    click.arguments.clear();
    let mut stale = socket::browser_event(&browser, 7, PlanHash([0; 32]), &[4; 32]);
    stale.handler = file_handler;
    stale.arguments.clear();
    send(&mut browser, &stale).await;
    assert_eq!(receipt(&mut browser, &stale).await, Outcome::PlanChanged);
    send(&mut browser, &click).await;
    let outcome = receipt(&mut browser, &click).await;
    assert!(
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::Evidence),
        "{outcome:?}"
    );
    drop((caller, browser));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_template_endorsement_does_not_review_a_colliding_export() {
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
    let template = plan
        .templates
        .values()
        .find(|t| t.reviewed(0).is_some())
        .unwrap();
    let policy = serde_json::from_value(serde_json::json!({"reviewed_actions":[{
        "plan": socket::hex(&hash.0), "kind":"template", "verb": file,
        "template": socket::hex(&commonfabric_core_ir::plan::template_hash(template).unwrap()),
        "action":"0", "purpose":"close", "inputs":{}
    }]}))
    .unwrap();
    let (addr, stop, task) = installed::serve_with_policy(dir.path(), policy).await;
    let mut caller = board_caller(addr).await;
    let mut call = socket::browser_event(&caller, 7, hash, &[1; 32]);
    call.handler = HandlerId(file);
    call.arguments.clear();
    send(&mut caller, &call).await;
    let outcome = receipt(&mut caller, &call).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    drop(caller);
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
    use commonfabric_core_identity::sha256;
    use commonfabric_core_protocol::interaction as wire;

    let (dir, hash, lock, _) = seed_export(true);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let (mut browser, session) =
        socket::signed_view(addr, 7, hash, 1, lock.views.active["entry#Topics.[UI]"]).await;
    for (id, authority, title) in [
        (1, wire::Authority::Export, "Filed"),
        (2, wire::Authority::Ordinary, "Closed"),
    ] {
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
                        handler: lock.handlers.active["entry#close"],
                        owning_row: None,
                    },
                    plan_hash: hash.0,
                    arguments: vec![0; 4],
                    authority,
                    session_scope_values: vec![],
                    dependencies: vec![],
                    after_burst_id: None,
                    sealed_burst: None,
                })),
            }),
            signature: vec![],
        };
        signed.signature = socket::key(1)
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
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let view = lock.views.active["entry#Topics.[UI]"];
    let (mut tab, first) = socket::connect_view(addr, 7, hash, 1, true, view).await;
    assert!(contains(&first.rows, "Initial"));
    assert!(!contains(&first.rows, "Unrelated"));
    let mut update = socket::browser_event(&tab, 7, hash, &[1; 32]);
    update.handler = file;
    update.arguments.clear();
    send(&mut tab, &update).await;
    let frame = expect_subscription_update(&mut tab, &[1], Some(1), "Updated").await;
    assert!(!contains(&frame.deltas[0].delta, "Unrelated"));
    deliver(first, frame);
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
