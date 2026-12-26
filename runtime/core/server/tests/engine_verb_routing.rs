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
#[path = "support/mounted_export.rs"]
mod mounted_export;
#[path = "support/native_press.rs"]
mod native_press;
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
async fn one_engine_session_survives_switching_between_queue_and_directory_views() {
    use commonfabric_core_server::protocol::UnsubscribeMessage;
    let (dir, hash, lock, _) = seed_board();
    let source = r#"
import {
  pattern, UI, type InstanceRef, type PatternState, type Wish,
} from "@commonfabric/pattern-language";
type InboxState = {
  profile?: Wish<InstanceRef<{ name: string }>, "home", "profile">;
};
export const Inbox = pattern((s: PatternState<InboxState>) => ({
  [UI]: <span>{s.profile === undefined ? "Anonymous" : s.profile.name}</span>
}));
"#;
    let (_, inbox, other) = install_inbox_source(dir.path(), source);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let board = lock.views.active["entry#Topics.[UI]"];
    let view = inbox.views.active["entry#Inbox.[UI]"];
    let (mut browser, first) = socket::connect_view(addr, 7, hash, 1, false, board).await;
    let root = browser.instance;
    let bytes = |first| ServerMessage::First(first).encode().unwrap();
    let mut core = Core::default();
    core.native_deliver(&bytes(first)).unwrap();

    // Keep the queued draft mounted while the directory resolves the Inbox wish.
    let sibling = subscribe_view(&mut browser, other, view, 2, 10).await;
    core.native_deliver(&bytes(sibling)).unwrap();
    for sub_id in [1, 2] {
        let retire = ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id });
        browser
            .send(Message::Binary(retire.encode().unwrap().into()))
            .await
            .unwrap();
        core.native_retire(sub_id);
    }
    let next = subscribe_view(&mut browser, other, view, 3, 10).await;
    core.native_deliver(&bytes(next)).unwrap();

    // A second connection from the same signer cannot supply this sibling.
    let (mut separate, _) = socket::open_engine(format!("ws://{addr}/ws"), 1).await;
    let mut unrelated = subscribe_view(&mut separate, root, board, 4, 10).await;
    Core::default()
        .native_deliver(&bytes(unrelated.clone()))
        .unwrap();
    let valid = subscribe_view(&mut browser, root, board, 4, 10).await;
    unrelated.seq = valid.seq;
    assert!(core.native_deliver(&bytes(unrelated)).is_err());
    core.native_deliver(&bytes(valid)).unwrap();
    drop((browser, separate));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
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
    let parent_bytes = encode_executable(&parent).unwrap();
    // The parent alone cannot satisfy its static import. A canceled
    // reservation leaves space for the next live subscription.
    let entry = |hash: PlanHash, bytes: &[u8]| {
        [
            hash.0.as_slice(),
            &(bytes.len() as u32).to_le_bytes(),
            bytes,
        ]
        .concat()
    };
    let root = executable_hash(&parent).unwrap();
    let mut saved = entry(root, &parent_bytes);
    use commonfabric_core_abi::VerifiedArchive;
    assert!(VerifiedArchive::verify(root.0, &saved).is_none());
    saved.extend(entry(hash, &fs::read(&child_path).unwrap()));
    let mut receiver = commonfabric_core_abi::Core::default();
    for id in 1..=35 {
        let owner = std::sync::Arc::new(());
        let archive = VerifiedArchive::verify(root.0, &saved).unwrap();
        let hashes = receiver.native_stage(id, root.0, archive, &owner).unwrap();
        assert_eq!(hashes.len(), 2);
        assert!(hashes.contains(&hash.0));
        assert!(receiver.native_held(root.0).is_none());
    }
    fs::write(&path, parent_bytes).unwrap();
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

#[tokio::test]
async fn signed_discovery_survives_without_a_row_retention_offer() {
    use commonfabric_core_client::{Client, Credentials, Journal, Read, Replica, parse_lenient};
    let source = BOARD.replace("file: file(s),", "file: file(s), title: s.title,");
    let (dir, _, _, _) = seed_source(&source, false);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let credentials = |who| {
        std::sync::Arc::new(Credentials {
            signer: socket::key(who),
            chain: vec![],
            scope: None,
            deployment: Some(socket::key(99).did().clone()),
        })
    };
    let endpoint = format!("ws://{addr}");
    let mut client = Client::connect_engine(
        &endpoint,
        credentials(1),
        Journal(dir.path().join("journal")),
        None,
    )
    .await
    .unwrap();
    let open = |who| {
        Replica::open(
            &dir.path().join("replica"),
            &credentials(who),
            None,
            [9; 32],
            65536,
        )
        .unwrap()
    };
    let replica = open(1);
    assert!(client.cache_server_description(&open(2)).is_err());
    client.cache_server_description(&replica).unwrap();
    replica.flush().unwrap();
    let address = parse_lenient(
        &format!("cf://{addr}/{}/~root/title", socket::key(7).did()),
        None,
    )
    .unwrap();
    assert!(
        !client
            .preload_export(
                &address,
                &serde_json::json!({}),
                Read {
                    count: Some(1),
                    ..Default::default()
                }
            )
            .await
            .unwrap()
    );
    let root = parse_lenient(&format!("cf://{addr}/{}/~root", socket::key(7).did()), None).unwrap();
    let mut stream = client.engine_deliveries().unwrap();
    let mut core = commonfabric_core_abi::Core::default();
    let mounted = client.mount_view(&root, Read::default()).await.unwrap();
    core.native_deliver(&stream.next().await.unwrap().bytes)
        .unwrap();
    let (hash, bytes) = core.native_archive(mounted.id()).unwrap();
    use commonfabric_core_abi::VerifiedArchive;
    assert!(VerifiedArchive::verify([0; 32], &bytes).is_none());
    assert!(VerifiedArchive::verify(hash, &bytes[..bytes.len() - 1]).is_none());
    let mut corrupt = bytes.clone();
    *corrupt.last_mut().unwrap() ^= 1;
    assert!(VerifiedArchive::verify(hash, &corrupt).is_none());
    assert!(VerifiedArchive::verify(hash, &[bytes.as_slice(), &bytes].concat()).is_none());
    client.remember_plan(&mounted, &core);
    replica.flush().unwrap();
    mounted.unmount().await.unwrap();
    drop((stream, client, core, replica));

    // A new session and an empty receiving core have no rows, mounts or
    // authority until the fresh first. Only plan bytes can be omitted.
    for warm in [true, false] {
        let fresh = Client::connect_engine(
            &endpoint,
            credentials(1),
            Journal(dir.path().join("journal")),
            None,
        )
        .await
        .unwrap();
        let store = if warm {
            open(1)
        } else {
            Replica::open(
                &dir.path().join("cold"),
                &credentials(1),
                None,
                [9; 32],
                65536,
            )
            .unwrap()
        };
        fresh.cache_server_description(&store).unwrap();
        let mut stream = fresh.engine_deliveries().unwrap();
        let core = std::cell::RefCell::new(commonfabric_core_abi::Core::default());
        let mount = fresh
            .mount_with_core(
                &root,
                Read::default(),
                &core,
                std::time::Duration::from_secs(5),
            )
            .await
            .unwrap();
        let mut core = core.into_inner();
        let id = mount.id();
        assert!(core.native_held(hash).is_none());
        assert!(core.native_archive(id).is_none());
        let first = stream.next().await.unwrap();
        mount.unmount().await.unwrap();
        let mut empty = commonfabric_core_abi::Core::default();
        assert_eq!(empty.native_deliver(&first.bytes).is_err(), warm);
        if warm {
            // A bad view is rejected after the core has looked up the plan.
            // The valid retry still needs that plan at the same ordinal.
            let ServerMessage::First(mut bad) = ServerMessage::decode(&first.bytes).unwrap() else {
                panic!("Expected a first delivery");
            };
            let metadata = &mut bad.dictionaries.identifiers;
            let view = metadata
                .windows(hash.len())
                .position(|entry| entry == hash)
                .unwrap()
                + hash.len();
            metadata[view..view + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(
                core.native_deliver(&ServerMessage::First(bad).encode().unwrap())
                    .is_err()
            );
            assert!(core.native_held(hash).is_none());
        }
        core.native_deliver(&first.bytes).unwrap();
        assert_eq!(core.native_archive(id).unwrap().1, bytes);
        assert!(
            core.native_tick(id, commonfabric_core_client::now() as f64)
                .unwrap()
                .is_some()
        );
        core.native_retire(id);
        let sibling = fresh.mount_view(&root, Read::default()).await.unwrap();
        core.native_deliver(&stream.next().await.unwrap().bytes)
            .unwrap();
        assert!(core.native_archive(sibling.id()).is_some());
        sibling.unmount().await.unwrap();
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();

    let stored = open(1).server_description(&endpoint).unwrap().unwrap();
    assert_eq!(stored.body["identity"], socket::key(99).did().as_str());
    assert!(
        !stored.body["offers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "replica")
    );
    assert!(open(2).server_description(&endpoint).unwrap().is_none());
}

#[tokio::test]
async fn native_engine_keeps_rendered_and_exported_deliveries_on_one_lease() {
    use commonfabric_core_client::{
        Client, Credentials, Journal, OutputWindow, Read, Replica, parse_lenient,
    };
    use commonfabric_core_server::{auth::Auth, http::serve_directory, lifecycle::SessionConfig};
    let source = BOARD.replace("file: file(s),", "file: file(s), title: s.title,");
    let (dir, _, _, _) = seed_source(&source, true);
    let mut config = SessionConfig {
        valid_for_ms: 600_000,
        ..SessionConfig::default()
    };
    config
        .features
        .offers
        .extend(["replica".into(), "retain-output-v1:60000".into()]);
    let auth = Auth::new(socket::key(99), config).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop, done) = tokio::sync::oneshot::channel();
    fs::create_dir_all(dir.path().join("public")).unwrap();
    let task = tokio::spawn(serve_directory(
        listener,
        dir.path().join("public"),
        auth,
        dir.path().join("spaces"),
        Default::default(),
        commonfabric_core_server::compile::CompileConfig {
            mode: commonfabric_core_server::compile::CompileMode::InProcess,
            ..Default::default()
        },
        async {
            let _ = done.await;
        },
    ));
    let base = format!("cf://{addr}/{}/~root", socket::key(7).did());
    let export = |suffix: &str| parse_lenient(&format!("{base}{suffix}"), None).unwrap();
    let credentials = Credentials {
        signer: socket::key(1),
        chain: vec![],
        scope: None,
        deployment: Some(socket::key(99).did().clone()),
    };
    let credentials = std::sync::Arc::new(credentials);
    let offline = || {
        Replica::open(
            &dir.path().join("replica"),
            &credentials,
            None,
            [7; 32],
            65536,
        )
        .unwrap()
    };
    let mut client = Client::connect_engine(
        &format!("ws://{addr}"),
        credentials.clone(),
        Journal(dir.path().join("journal")),
        None,
    )
    .await
    .unwrap();
    let replica = offline();
    let extent = || Read {
        count: Some(3),
        ..Default::default()
    };
    let args = serde_json::json!({});
    let title = export("/title");
    assert!(
        !client
            .preload_export(&title, &args, extent())
            .await
            .unwrap()
    );
    assert!(client.attach_replica(replica.clone()).unwrap());
    assert!(
        client
            .preload_export(&title, &args, Read::default())
            .await
            .is_err()
    );
    assert!(
        client
            .preload_export(&title, &args, extent())
            .await
            .unwrap()
    );
    let mut stream = client.engine_deliveries().unwrap();
    let mount = client
        .mount_view(&export(""), Read::default())
        .await
        .unwrap();
    let first = stream.next().await.unwrap();
    let mut core = Core::default();
    core.native_deliver(&first.bytes).unwrap();
    let clock = || commonfabric_core_client::now() as f64;
    let paint = core.native_tick(mount.id(), clock()).unwrap().unwrap();
    assert!(paint.starts_with(b"CRAB\x01\x00"), "{paint:?}");
    assert!(core.native_tick(mount.id(), clock()).unwrap().is_none());
    let mut rows = client
        .read_export(&title, &args, Read::default(), false)
        .await
        .unwrap();
    let mut window = OutputWindow::default();
    let baseline = window.next(&mut rows).await.unwrap();
    assert_eq!(baseline["first"], true);
    assert_eq!(baseline["hasMore"], false);
    let page = replica
        .load_window(&title, &args, &extent(), 0, 1)
        .unwrap()
        .unwrap();
    for key in ["rows", "existence", "instanceExistence", "after", "hasMore"] {
        assert_eq!(page.snapshot[key], baseline[key], "{key}");
    }
    // An unchanged release can omit the rows. Reconstruct the full image
    // and keep following its deltas beside the live rendered mount.
    replica.flush().unwrap();
    rows.unfollow().await.unwrap();
    rows = client
        .read_export(&title, &args, Read::default(), false)
        .await
        .unwrap();
    assert_eq!(window.next(&mut rows).await.unwrap(), baseline);
    // Leave a second extent entirely unpolled. Both outputs belong to the
    // same server frame, including when the host hides the second pane.
    let hidden_extent = || Read {
        count: Some(2),
        ..Read::default()
    };
    let hidden = client
        .read_export(&title, &args, hidden_extent(), false)
        .await
        .unwrap();
    // An encoded follow has its own hold key. Leave this handle unpolled too.
    let encoded = Read {
        parameters: commonfabric_core_protocol::argument::encode_parameters(&[]).unwrap(),
        count: Some(4),
        ..Read::default()
    };
    let direct = client.follow_output(&title, encoded.clone()).await.unwrap();
    let reply = client
        .call(
            &export("/file"),
            serde_json::json!({}),
            [9; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply:?}");
    let frame = stream.next().await.unwrap();
    core.native_deliver(&frame.bytes).unwrap();
    let paint = core.native_tick(mount.id(), clock()).unwrap().unwrap();
    assert!(
        paint.windows(10).any(|w| w == b"F\0i\0l\0e\0d\0"),
        "{paint:?}"
    );
    let filed = window.next(&mut rows).await.unwrap();
    assert_eq!(filed["first"], false);
    replica.flush().unwrap();
    for (params, options) in [
        (&args, Read::default()),
        (&args, hidden_extent()),
        (&serde_json::Value::Null, encoded),
    ] {
        let stored = replica.load(&title, params, &options).unwrap().unwrap();
        for key in [
            "rows",
            "position",
            "userPosition",
            "generation",
            "existence",
        ] {
            assert_eq!(stored.snapshot[key], filed[key], "{key}");
        }
    }
    direct.unfollow().await.unwrap();
    hidden.unfollow().await.unwrap();
    // The mounted Close handler and the exported file verb share a numeric ID.
    // Submit the actual event from the core to exercise both namespaces.
    let gesture = native_click(1);
    let other = client
        .mount_view(&export(""), Read::default())
        .await
        .unwrap();
    core.native_deliver(&stream.next().await.unwrap().bytes)
        .unwrap();
    assert!(core.native_tick(other.id(), clock()).unwrap().is_some());
    let time = clock();
    assert!(core.native_gesture(other.id(), time, &gesture).is_err());
    assert!(core.native_preview(mount.id(), time, &gesture).is_err());
    let (_, event) = core.native_gesture(mount.id(), time, &gesture).unwrap();
    let event = event.unwrap();
    assert!(!event.is_preview());
    assert!(event.review().is_none());
    assert!(client.check_mounted_event(&other, &event).is_err());
    core.native_retire(other.id());
    other.unmount().await.unwrap();
    let message = client.check_mounted_event(&mount, &event).unwrap();
    let id = commonfabric_core_identity::sha256(&message.client_event_id);
    let receipt = client.submit_gesture(&mount, &event).await.unwrap();
    assert_eq!(receipt.json["status"], "committed", "{:?}", receipt.json);
    let frame = stream.next().await.unwrap();
    core.native_deliver(&frame.bytes).unwrap();
    let current = window.next(&mut rows).await.unwrap();
    assert_eq!(current["first"], false);
    let paint = core.native_tick(mount.id(), clock()).unwrap().unwrap();
    assert!(
        paint.windows(12).any(|w| w == b"C\0l\0o\0s\0e\0d\0"),
        "{paint:?}"
    );
    let mut once = client
        .read_export(&title, &args, Read::default(), true)
        .await
        .unwrap();
    let latest = once.labeled().await.unwrap();
    assert_eq!(latest.json["has_more"], false);
    assert!(latest.json["edits"].to_string().contains("Closed"));
    let settled = client.outcome(id).await.unwrap();
    assert_eq!(settled["status"], "committed", "{settled:?}");
    rows.unfollow().await.unwrap();
    core.native_retire(mount.id());
    assert!(core.native_gesture(mount.id(), clock(), &gesture).is_err());
    mount.unmount().await.unwrap();
    replica.flush().unwrap();
    let verb = export("/file");
    assert!(replica.enqueue_call(&verb, &args, [10; 32]).is_err());
    client.prepare_offline_call(&verb).await.unwrap();
    drop(stream);
    drop(once);
    drop(client);
    drop(replica);
    let description = offline()
        .server_description(&format!("ws://{addr}"))
        .unwrap()
        .unwrap();
    assert_eq!(description.body["identity"], socket::key(99).did().as_str());
    assert_eq!(
        description.expires_ms - description.observed_ms,
        description.body["validFor"].as_u64().unwrap()
    );
    let stored = offline()
        .load(&title, &args, &Read::default())
        .unwrap()
        .unwrap_or_else(|| panic!("Expected a retained title: {current}"));
    assert_eq!(stored.snapshot["status"], "stored");
    assert_eq!(stored.snapshot["rows"], current["rows"]);
    assert!(stored.snapshot["rows"].to_string().contains("Closed"));

    // Only the mounted read followed changes. The explicit, wider one-shot
    // window remains a stored baseline after closing the session.
    let page = offline()
        .load_window(&title, &args, &extent(), 0, 1)
        .unwrap()
        .unwrap();
    assert_eq!(page.snapshot["status"], "stored");
    assert_eq!(page.snapshot["rows"], baseline["rows"]);
    assert_ne!(page.snapshot["rows"], current["rows"]);

    // Enqueue without a client. A second process opening the same reader
    // must send the queued action with its original ID exactly once.
    let event = [10; 32];
    let queued = offline().enqueue_call(&verb, &args, event).unwrap();
    assert_eq!(queued["status"], "waiting");
    assert!(offline().enqueue_call(&verb, &args, event).is_err());
    let child = [11; 32];
    offline()
        .enqueue_call_after(&verb, &args, child, &[event])
        .unwrap();
    let storage = offline();
    assert_eq!(
        storage.queued_calls().unwrap()[0]["event"],
        hex::encode(event)
    );
    let mut next = Client::connect_engine(
        &format!("ws://{addr}"),
        credentials.clone(),
        Journal(dir.path().join("journal")),
        None,
    )
    .await
    .unwrap();
    assert!(next.attach_replica(storage.clone()).unwrap());
    let progress = next.queued_outcome(event).await.unwrap().unwrap();
    assert_eq!(progress.json["status"], "waiting");
    let committed = next.send_queued().await.unwrap().unwrap();
    assert_eq!(committed.json["status"], "committed", "{committed:?}");
    assert_eq!(committed.json["event"], hex::encode(event));
    let recovered = next.queued_outcome(event).await.unwrap().unwrap();
    assert_eq!(recovered.json["status"], "committed");
    assert_eq!(recovered.result_label, committed.result_label);
    let dependent = next.send_queued().await.unwrap().unwrap();
    assert_eq!(dependent.json["status"], "committed");
    assert_eq!(dependent.json["event"], hex::encode(child));

    // A scalar call refused during revalidation must never release a
    // dependent onto the wire. An unrelated queued call still proceeds.
    let refused = [12; 32];
    let blocked = [13; 32];
    let independent = [14; 32];
    storage
        .enqueue_call(&verb, &serde_json::json!({"unknown":true}), refused)
        .unwrap();
    storage
        .enqueue_call_after(&verb, &args, blocked, &[refused])
        .unwrap();
    storage.enqueue_call(&verb, &args, independent).unwrap();
    assert_eq!(
        next.send_queued().await.unwrap().unwrap().json["status"],
        "refused"
    );
    let notice = next.queued_outcome(blocked).await.unwrap().unwrap();
    assert_eq!(notice.json["status"], "dependency-refused");
    assert_eq!(notice.json["dependency"], hex::encode(refused));
    let reply = next.send_queued().await.unwrap().unwrap();
    assert_eq!(reply.json["event"], hex::encode(independent));
    assert_eq!(reply.json["status"], "committed");
    storage.dismiss_call(blocked).unwrap();
    storage.dismiss_call(refused).unwrap();
    assert!(next.send_queued().await.unwrap().is_none());
    assert!(storage.queued_calls().unwrap().is_empty());
    assert!(storage.enqueue_call(&verb, &args, event).is_err());
    drop(next);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

fn native_click(instance: u32) -> Vec<u8> {
    let mut gesture = b"CRAB\x01".to_vec();
    gesture.push(0);
    gesture.extend(instance.to_le_bytes());
    gesture.extend(0u32.to_le_bytes());
    gesture.extend(5u32.to_le_bytes());
    gesture.extend("click".encode_utf16().flat_map(u16::to_le_bytes));
    gesture.extend([0; 8]);
    gesture
}

#[tokio::test]
async fn a_reviewed_button_rejects_the_ordinary_path_without_publishing_a_prediction() {
    use commonfabric_core_client::{Client, Credentials, Journal, Read, parse_lenient};
    let source = r#"
import {pattern,handler,UI,type PatternState,type Default,type TrustedActionWrite} from "@commonfabric/pattern-language";
type State = {
  title: Default<string,"Room">;
  saved: TrustedActionWrite<Default<string,"">,typeof file,"Save","SaveSurface">;
};
const file = handler<{},State>((_,s)=>{s.saved="saved";});
export const Topics = pattern((s:PatternState<State>)=>({
  file:file(s), saved:s.saved,
  [UI]: <div data-ui-pattern="SaveSurface" data-ui-event-integrity="SaveSurface">{s.title}<button data-ui-action="Save" discloses={[s.title]} onClick={file(s)}>Save</button></div>
}));
"#;
    // A reviewed description resolves each written input through its plan lock.
    let compiled = compile_board(source);
    let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let dir = tempfile::tempdir().unwrap();
    installed::synthetic(dir.path(), 7, &plan);
    let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.as_bytes().to_vec())].into(),
        lock: compiled.updated_lock.to_json().unwrap().into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &plan,
                entry: &files.entry,
                export: "Topics",
                debug: Some(&compiled.debug_frame),
            }],
            &files.record("test").unwrap(),
            Some(&files),
        )
        .unwrap();
    store.park().unwrap();
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let root = parse_lenient(&format!("cf://{addr}/{}/~root", socket::key(7).did()), None).unwrap();
    let credentials = Credentials {
        signer: socket::key(1),
        chain: vec![],
        scope: None,
        deployment: Some(socket::key(99).did().clone()),
    };
    let mut client = Client::connect_engine(
        &format!("ws://{addr}"),
        std::sync::Arc::new(credentials),
        Journal(dir.path().join("journal")),
        None,
    )
    .await
    .unwrap();
    let description = client.describe_labeled(&root).await.unwrap();
    let save = description
        .exports
        .iter()
        .find(|export| export.name == "file")
        .unwrap();
    assert!(save.needs_person);
    let mut stream = client.engine_deliveries().unwrap();
    let mount = client.mount_view(&root, Read::default()).await.unwrap();
    let id = mount.id();
    let first = stream.next().await.unwrap();
    let mut core = Core::default();
    core.native_deliver(&first.bytes).unwrap();
    // The device is ahead of the lease clock. Tick and verify visibility
    // on the device clock, but sign the deployment-relative gesture time.
    // The loopback deployment shares the test process's clock.
    let gesture = commonfabric_core_client::now();
    let time = (gesture + 3000) as f64;
    assert!(core.native_tick(id, time).unwrap().is_some());
    let click = native_click(1);
    let (_, preview) = core.native_preview(id, time, &click).unwrap();
    let preview = preview.unwrap();
    assert!(preview.is_preview());
    assert!(preview.review().is_some());
    assert!(client.submit_gesture(&mount, &preview).await.is_err());
    assert!(core.native_gesture(id, time, &click).is_err());
    assert!(
        core.native_confirmed(id, time, gesture, &native_click(2), &preview)
            .is_err()
    );
    assert!(core.native_tick(id, time).unwrap().is_none());
    assert!(
        core.native_confirmed(id, time, u64::MAX, &click, &preview)
            .is_err()
    );
    let (_, confirmed) = core
        .native_confirmed(id, time, gesture, &click, &preview)
        .unwrap();
    let confirmed = confirmed.unwrap();
    let mut invocation = client.check_mounted_event(&mount, &preview).unwrap();
    assert_eq!(invocation.created_at_ms, time);
    invocation.created_at_ms = gesture as f64;
    assert_eq!(
        client.check_mounted_event(&mount, &confirmed).unwrap(),
        invocation
    );
    assert!(client.submit_gesture(&mount, &confirmed).await.is_err());
    let mut receipts = commonfabric_core_client::RenderReceipts::default();
    receipts.delivered(&first).unwrap();
    let seq = receipts.receipt(&preview).unwrap();
    let receipt = client
        .submit_confirmed(&mount, &preview, &confirmed, seq)
        .await
        .unwrap();
    assert_eq!(receipt.json["status"], "committed", "{:?}", receipt.json);
    mount.unmount().await.unwrap();
    drop(client);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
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
    use commonfabric_core_abi::{
        administration::{Condition, Options},
        session::ClientKind,
        source::{LockMode, SourceBundle, SourceMessage},
    };
    use futures_util::StreamExt;
    let (mut owner, _) = socket::open_kind(format!("ws://{addr}/ws"), 1, ClientKind::Row).await;
    let save = SourceMessage::SavePattern {
        request_id: 1,
        space: installed::id(7).to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: Some(lock.to_json().unwrap().into_bytes()),
        },
    }
    .encode_with(&Options {
        condition: Some(Condition::ExpectedRevision(revision)),
        client_event_id: Some(vec![revision as u8; 32]),
        ..Default::default()
    })
    .unwrap();
    owner.send(Message::Binary(save.into())).await.unwrap();
    let reply = owner.next().await.unwrap().unwrap().into_data();
    let (message, options) = SourceMessage::decode_with(&reply).unwrap();
    options.revision.unwrap_or_else(|| panic!("{message:?}"))
}

/// What the older page's clicks get once the pattern was saved again.
struct Upgraded {
    /// The answer to the click that committed before the upgrade.
    first: Outcome,
    resent: Outcome,
    resent_before_mount: Outcome,
    /// The answers to a new click of the same button, sent twice.
    stale: [Outcome; 2],
    dir: tempfile::TempDir,
    lock: PlanLock,
}

async fn click_across_an_upgrade(handler: &str, edited: &str) -> Upgraded {
    assert_ne!(edited, NOTES);
    let (dir, hash, lock) = seed_pattern(NOTES);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let revision = save(addr, &lock, 1, NOTES).await;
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
        stale,
        dir,
        lock,
    }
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
    let [stale, again] = &upgraded.stale;
    assert!(matches!(stale, Outcome::Committed { .. }), "{stale:?}");
    assert_eq!(again, stale);
    assert_eq!(
        stored(upgraded.dir.path(), &upgraded.lock, "count"),
        [number(2)]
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
    let [stale, again] = &upgraded.stale;
    assert!(matches!(stale, Outcome::Committed { .. }), "{stale:?}");
    assert_eq!(again, stale);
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
    let [stale, again] = &upgraded.stale;
    assert!(matches!(stale, Outcome::Committed { .. }), "{stale:?}");
    assert_eq!(again, stale);
    assert_eq!(
        stored(upgraded.dir.path(), &upgraded.lock, "piece").len(),
        2
    );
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

#[tokio::test]
async fn a_button_starts_an_event_that_a_pattern_sends_once() {
    let source = NOTES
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
        .replace("  </div>\n}));", "  </div>\n};});");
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
        matches!(&posted, Outcome::Refused { reason } if reason.class() == ReasonClass::Policy),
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
