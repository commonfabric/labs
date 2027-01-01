//! Exercises mixed directory clients over the same durable window (T-VIEW-28).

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

use commonfabric_core_abi::session::ClientKind;
use commonfabric_core_ir::plan::*;
use commonfabric_core_server::{exec_core::Bootstrap, http::PlanAssets, protocol::*};
use commonfabric_core_store::{binding::Store, schema::Value};
use futures_util::SinkExt;
use std::{fs, path::Path, process::Command};
use tokio_tungstenite::tungstenite::Message;

const COUNTER: &str = r#"
import {pattern,handler,UI,type Default,type PerSpace,type PatternState} from "@commonfabric/pattern-language";
type State={count:PerSpace<Default<number,0>>};
const bump=handler<void,State>((_,s)=>{s.count=s.count+1;});
export const Board=pattern((s:PatternState<State>)=>({
 count:s.count,bump:bump(s),[UI]:<div><button onClick={bump(s)}>Bump</button><span>{s.count}</span></div>
}));
"#;

const BOARD: &str = r#"
import {
  pattern, handler, UI, TITLE, myRole, type Default, type PerSpace, type PerSession,
  type PatternState, type Wish, type InstanceRef, type BlobRef, type TrustedActionWrite, type Confidential, type CurrentPrincipal
} from "@commonfabric/pattern-language";
interface Card { name:string }
type State = {
  cards: PerSpace<Default<{target:InstanceRef<Card>}[],[]>>;
  count: PerSpace<Default<number,0>>;
  draft: PerSession<Confidential<Default<string,"draft">, readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>>;
  alias?: Wish<string,"home","alias">;
  items: PerSpace<Default<{rank:number}[],[]>>;
  files: PerSpace<Default<{file:BlobRef}[],[]>>;
  saved: TrustedActionWrite<Default<string, "">, typeof save,"Save","Room">;
};
const batch = handler<{items:{rank:number}[]},Pick<State,"items">>(({items},s)=>{
  for (const item of items) s.items.push({rank:item.rank});
});
const attach = handler<{file:BlobRef},Pick<State,"files">>(({file},s)=>{s.files.push({file});});
const save = handler<{detail:{value:string}},Pick<State,"saved">>(({detail},s)=>{
  s.saved=detail.value;
});
const bump = handler<void,Pick<State,"count">>((_,s)=>{s.count=s.count+1;});
export const Board=pattern((s:PatternState<State>)=>({
  append:batch(s),attach:attach(s),page:s.items.toSorted((a,b)=>b.rank-a.rank).slice(0,50),
  count:s.count, bump:bump(s), save:save(s), saved:s.saved, [TITLE]:s.alias??"Guest",
  [UI]:<div>
    <a href="https://example.com">Link</a><button onClick={bump(s)}>Bump</button>
    <span>{s.saved}</span><cf-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Save" discloses={[s.saved]} oncf-submit={save(s)}/>
    <span>{s.alias??"Guest"} {s.draft} {myRole()==="owner"?"Owner":"Writer"} {s.count}</span>
    {s.items.toSorted((a,b)=>b.rank-a.rank).slice(0,50).map(item=><a href={item}>{item.rank}</a>)}
    {s.files.map(item=><img src={item.file} alt="file"/>)}
  </div>
}));
"#;

#[path = "support/board.rs"]
mod board;
#[path = "support/received.rs"]
mod received;
use board::seed;
async fn bump(tab: &mut socket::Socket, hash: PlanHash, handler: u32, nonce: u8) {
    let mut event = socket::browser_event(tab, 7, hash, &[nonce; 32]);
    event.handler = HandlerId(handler);
    event.arguments.clear();
    tab.send(Message::Binary(
        commonfabric_core_abi::Core::encode_event(&event)
            .unwrap()
            .into(),
    ))
    .await
    .unwrap();
}

async fn delta(tab: &mut socket::Socket, author: bool) -> Vec<u8> {
    let message = socket::receive(tab).await;
    let ServerMessage::Frame(frame) = message else {
        panic!("{message:?}")
    };
    assert_eq!(frame.outcomes.len(), usize::from(author), "{frame:?}");
    assert_eq!(frame.deltas.len(), 1, "{frame:?}");
    assert_eq!(frame.deltas[0].sub_id, 1);
    frame.deltas[0].delta.clone()
}

fn values(bytes: &[u8], delta: bool) -> Vec<Value> {
    view_values(bytes, delta, 0)
}

/// Returns the values that the view's edits carry. The delta for the tab that
/// sent an event can also carry the values that the event left in the tab's
/// own fields (CLIENT-54), in `returned` more entries. Stored rows that the
/// handlers of the page need come with them (CLIENT-49).
fn view_values(bytes: &[u8], delta: bool, returned: u32) -> Vec<Value> {
    use commonfabric_core_exec::client::views::Edit;
    use commonfabric_core_protocol::payload;
    let mut input = commonfabric_core_protocol::wire::Reader::payload(bytes);
    let changes = input.u32().unwrap();
    if delta {
        assert_eq!(input.byte().unwrap(), 3);
    } else {
        for _ in 50..changes {
            received::stored_row(&mut input);
        }
        assert_eq!(board::check_window(&mut input), 10_000.0);
    }
    let edits =
        payload::read_edits::<commonfabric_core_exec::client::views::Field>(&mut input).unwrap();
    for _ in 0..returned {
        assert_eq!(input.byte().unwrap(), 4);
        payload::blob(&mut input).unwrap();
    }
    if delta {
        for _ in 1 + returned..changes {
            assert_eq!(input.byte().unwrap(), 0);
            received::stored_row(&mut input);
        }
    }
    input.finish().unwrap();
    edits
        .into_values()
        .flatten()
        .filter_map(|e| match e {
            Edit::Update { fields, .. } => Some(fields),
            _ => None,
        })
        .flat_map(|fields| fields.into_values().flatten().filter_map(|f| f.value))
        .collect()
}

async fn row_tab(addr: std::net::SocketAddr, instance: [u8; 32], view: u32) -> socket::Socket {
    let (mut row, _) = socket::open_kind(format!("ws://{addr}/ws"), 2, ClientKind::Row).await;
    row.instance = instance;
    subscribe_output(&mut row, view, 1).await;
    row
}

async fn subscribe_output(row: &mut socket::Socket, view: u32, sub_id: u32) {
    let subscribe = ClientMessage::Subscribe(SubscribeMessage {
        sub_id,
        request_id: 7,
        space: installed::id(7).to_vec(),
        instance: row.instance.to_vec(),
        view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 1,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    });
    row.send(Message::Binary(subscribe.encode().unwrap().into()))
        .await
        .unwrap();
    let first = socket::receive(row).await;
    assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
}

#[tokio::test]
async fn a_browser_retains_its_template_and_checked_row_export_on_one_connection() {
    let data = tempfile::tempdir().unwrap();
    let (lock, plan, hash) = seed(data.path(), 7, COUNTER, &[1, 2]);
    let (addr, stop, task) = installed::serve(data.path()).await;
    let connect = |signer| {
        socket::connect_view(
            addr,
            7,
            hash,
            signer,
            false,
            lock.views.active["entry#Board.[UI]"],
        )
    };
    let (mut browser, _) = connect(1).await;
    let (mut observer, _) = connect(2).await;
    let count = lock.views.active["entry#Board.count"];
    assert!(plan.interface.outputs.contains_key(&ViewId(count)));
    subscribe_output(&mut browser, count, 2).await;
    subscribe_output(&mut observer, count, 2).await;
    let mut row = row_tab(addr, browser.instance, count).await;
    for i in 1..=3 {
        let from_browser = i == 2;
        if from_browser {
            bump(&mut browser, hash, lock.handlers.active["entry#bump"], i).await;
        } else {
            bump(
                &mut row,
                hash,
                plan.interface.verbs.keys().next().unwrap().0,
                i,
            )
            .await;
        }
        assert!(!delta(&mut row, !from_browser).await.is_empty());
        for (socket, author) in [(&mut browser, from_browser), (&mut observer, false)] {
            let ServerMessage::Frame(frame) = socket::receive(socket).await else {
                panic!("Expected a joint publication")
            };
            assert_eq!(frame.replies.len(), usize::from(author), "{frame:?}");
            if author {
                assert_eq!(frame.replies[0].client_event_id, [i; 32]);
                assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
            }
            assert_eq!(frame.deltas.len(), 2, "{frame:?}");
            for id in [1, 2] {
                let change = frame.deltas.iter().find(|d| d.sub_id == id).unwrap();
                assert!(
                    change
                        .delta
                        .windows(8)
                        .any(|v| v == f64::from(i).to_le_bytes())
                );
            }
        }
    }
    drop((browser, observer, row));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_bound_unexported_open_handler_uses_its_directory_mount() {
    let data = tempfile::tempdir().unwrap();
    let (lock, plan, hash) = seed(
        data.path(),
        7,
        r#"
import {pattern,handler,open,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
type State={rooms:Default<{title:string}[],[]>};
const add=handler<void,State>((_,s)=>{
 if(s.rooms.length===1)return;
 s.rooms.push({title:"Room"});
 const room=s.rooms.at(-1);
 if(room===undefined)throw new Error("Room absent");
 return open(room);
});
export const Board=pattern((s:PatternState<State>)=>({
 [UI]:<div><button onClick={add(s)}>Add</button>{s.rooms.map(room=><a href={room}>{room.title}</a>)}</div>
}));
"#,
        &[1],
    );
    let handler = lock.handlers.active["entry#add"];
    assert!(plan.interface.opened_handlers.contains(&HandlerId(handler)));
    assert!(plan.handlers[&HandlerId(handler)].exported_verb.is_none());
    let (addr, stop, task) = installed::serve(data.path()).await;
    let (mut browser, _) = socket::connect_view(
        addr,
        7,
        hash,
        1,
        false,
        lock.views.active["entry#Board.[UI]"],
    )
    .await;
    bump(&mut browser, hash, handler, 8).await;
    let ServerMessage::Frame(frame) = socket::receive(&mut browser).await else {
        panic!()
    };
    assert!(
        matches!(&frame.replies[0].kind, Outcome::Receipt(r) if matches!(r.disposition,call::Disposition::Committed{result:call::Shown::Value(call::Value::Ref(_)),..})),
        "{frame:?}"
    );
    // The second event returns before the `open`.
    bump(&mut browser, hash, handler, 9).await;
    let ServerMessage::Frame(frame) = socket::receive(&mut browser).await else {
        panic!()
    };
    assert!(
        matches!(&frame.replies[0].kind, Outcome::Receipt(r) if matches!(r.disposition,call::Disposition::Committed{result:call::Shown::Value(call::Value::Unit),..})),
        "{frame:?}"
    );
    drop(browser);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn row_writes_and_browser_writes_keep_the_same_subscriptions() {
    let data = tempfile::tempdir().unwrap();
    let (lock, plan, hash) = seed(data.path(), 7, COUNTER, &[1, 2]);
    let (addr, stop, task) = installed::serve(data.path()).await;
    let (mut browser, _) = socket::connect_view(
        addr,
        7,
        hash,
        1,
        false,
        lock.views.active["entry#Board.[UI]"],
    )
    .await;
    let mut row = row_tab(
        addr,
        browser.instance,
        lock.views.active["entry#Board.count"],
    )
    .await;
    for i in 1..=3 {
        let from_row = i != 2;
        if from_row {
            bump(
                &mut row,
                hash,
                plan.interface.verbs.keys().next().unwrap().0,
                i,
            )
            .await;
        } else {
            bump(&mut browser, hash, lock.handlers.active["entry#bump"], i).await;
        }
        let (a, b) = tokio::join!(delta(&mut browser, !from_row), delta(&mut row, from_row));
        assert!(
            a.windows(8).any(|v| v == f64::from(i).to_le_bytes()),
            "{a:?}"
        );
        assert!(!b.is_empty());
    }
    drop((browser, row));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[test]
fn wish_and_session_windows_are_bounded_for_author_and_peer() {
    let data = tempfile::tempdir().unwrap();
    let log = data.path().join("work.jsonl");
    if std::env::var_os("CF_D50_CHILD").is_some() {
        windows(data.path());
        return;
    }
    assert!(
        Command::new(std::env::current_exe().unwrap())
            .env("CF_D50_CHILD", "1")
            .env("CF_WORK_LOG", &log)
            .args([
                "--exact",
                "wish_and_session_windows_are_bounded_for_author_and_peer",
                "--nocapture"
            ])
            .status()
            .unwrap()
            .success()
    );
    let work = fs::read_to_string(log).unwrap();
    eprintln!("{work}");
    let records = work
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(records.len(), 19);
    for (index, record) in records.iter().enumerate() {
        let limit = match index {
            0 => 54,
            1..=16 => 4,
            _ => 24,
        };
        assert_eq!(
            record["request"],
            if index < 17 { "subscribe" } else { "event" }
        );
        if std::env::var_os("CF_CHECK_LOADS").is_none() {
            assert!(
                record["rows_decoded"].as_u64().unwrap() <= limit,
                "{record}"
            );
        }
    }
}

#[tokio::main]
async fn windows(dir: &Path) {
    seed(
        dir,
        1,
        r#"import {pattern,type PatternState} from "@commonfabric/pattern-language";
 export const Home=pattern((s:PatternState<{}>)=>({alias:"Ada"}));"#,
        &[1],
    );
    let (lock, plan, hash) = seed(dir, 7, BOARD, &(1..=16).collect::<Vec<_>>());
    assert!(!plan.interface.reviewed_writers.is_empty());
    assert!(!plan.interface.requires.is_empty());
    assert!(plan.inputs.values().any(|i| i.wish.is_some()));
    let file = board::populate(dir, &plan, &lock, 10_000).await;
    fs::write(std::env::var_os("CF_WORK_LOG").unwrap(), []).unwrap();
    let (addr, stop, task) = installed::serve(dir).await;
    let mut tabs = vec![];
    for person in 1..=16 {
        let (name, role) = if person == 1 {
            ("Ada", "Owner")
        } else {
            ("Guest", "Writer")
        };
        let (tab, first) = socket::connect_view(
            addr,
            7,
            hash,
            person,
            false,
            lock.views.active["entry#Board.[UI]"],
        )
        .await;
        let shown = values(&first.rows, false);
        for text in [name, role, "draft"] {
            assert!(shown.contains(&Value::text(&text.into())), "Missing {text}");
        }
        assert!(shown.contains(&file), "{shown:?}");
        // The page also shows the viewer's role in a members-only space. The
        // address of a link in the source is sent there too, beside those of
        // the fifty inside links.
        assert!(shown.contains(&Value::Opaque(b"https://example.com".to_vec())));
        assert!(!shown.contains(&Value::Opaque(vec![])), "viewer {person}");
        assert_eq!(
            shown
                .iter()
                .filter(|v| matches!(v,Value::Opaque(address) if !address.is_empty()))
                .count(),
            51
        );
        assert!(shown.contains(&Value::number(10000.)));
        assert!(!shown.contains(&Value::number(9950.)));
        tabs.push(tab);
    }
    let mut row = row_tab(
        addr,
        tabs[0].instance,
        lock.views.active["entry#Board.count"],
    )
    .await;
    let handler = lock.handlers.active["entry#bump"];
    bump(&mut tabs[0], hash, handler, 9).await;
    for (i, tab) in tabs.iter_mut().enumerate() {
        assert!(values(&delta(tab, i == 0).await, true).contains(&Value::number(1.)));
    }
    assert!(!delta(&mut row, false).await.is_empty());
    let verb = plan.handlers[&HandlerId(handler)].exported_verb.unwrap();
    bump(&mut row, hash, verb.0, 10).await;
    assert!(!delta(&mut row, true).await.is_empty());
    for tab in &mut tabs {
        assert!(values(&delta(tab, false).await, true).contains(&Value::number(2.)));
    }
    drop((row, tabs));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn private_draft_sends_zero_peer_frames_before_the_next_public_edit() {
    use commonfabric_core_exec::{Datum, Value as Input, client};
    let data = tempfile::tempdir().unwrap();
    let (lock, _, hash) = seed(data.path(), 7, BOARD, &[1, 2]);
    let (addr, stop, task) = installed::serve(data.path()).await;
    let view = lock.views.active["entry#Board.[UI]"];
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let (mut peer, _) = socket::connect_view(addr, 7, hash, 2, false, view).await;
    let mut edit = socket::browser_event(&author, 7, hash, &[1; 32]);
    edit.handler = client::views::REFRESH;
    edit.target = Some(client::Target::Refresh);
    edit.arguments.clear();
    let relation = lock.relations.active["entry#Board/PerSession"];
    let partition = u32::from_le_bytes(installed::id(1)[..4].try_into().unwrap()).max(1);
    edit.session_values.fields.insert(
        (
            client::session_key(author.instance, RelationId(relation), partition),
            FieldId(lock.fields[&relation].active["draft"]),
        ),
        Datum::new(
            Input::Text("private".into()),
            commonfabric_core_kernel::LabelDictionary::new().public(),
        ),
    );
    author
        .send(Message::Binary(
            commonfabric_core_abi::Core::encode_event(&edit)
                .unwrap()
                .into(),
        ))
        .await
        .unwrap();
    assert!(
        values(&delta(&mut author, true).await, true).contains(&Value::text(&"private".into()))
    );
    bump(&mut author, hash, lock.handlers.active["entry#bump"], 2).await;
    delta(&mut author, true).await;
    // FIFO delivery makes the public edit a barrier for any private traffic.
    assert!(values(&delta(&mut peer, false).await, true).contains(&Value::number(1.)));
    drop((author, peer));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn ordinary_session_handler_sends_zero_peer_frames() {
    let data = tempfile::tempdir().unwrap();
    let source = r#"
import {pattern, handler, UI, type BlobRef, type Default, type PerSpace, type PerSession, type PatternState} from "@commonfabric/pattern-language";
type State = {
    count: PerSpace<Default<number,0>>;
    files: PerSpace<Default<{file:BlobRef}[],[]>>;
    hidden: PerSpace<Default<{rank:number}[],[]>>;
    draft: PerSession<Default<string,"draft">>;
};
const draft = handler<void,State>((_,s)=>{s.draft="private";});
const hide = handler<void,State>((_,s)=>{s.hidden.push({rank:1});});
const bump = handler<void,State>((_,s)=>{s.count=s.count+1;});
export const Board=pattern((s:PatternState<State>)=>({
    [UI]:<div>
        <cf-cfc-render-boundary maxConfidentiality={[]}>{s.count===0?"None":"Some"}</cf-cfc-render-boundary>
        <button onClick={draft(s)}>Edit</button>
        <button onClick={hide(s)}>Hide</button>
        <button onClick={bump(s)}>Bump</button>
        <span>{s.draft} {s.count}</span>
        {s.files.map(item=><img src={item.file} alt="file"/>)}
    </div>
}));
"#;
    let (lock, _, hash) = seed(data.path(), 7, source, &[1, 2]);
    let (addr, stop, task) = installed::serve(data.path()).await;
    let view = lock.views.active["entry#Board.[UI]"];
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let (mut peer, _) = socket::connect_view(addr, 7, hash, 2, false, view).await;
    // Two demands use the synchronous release path.
    let second = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 2,
        request_id: 43,
        space: installed::id(7).to_vec(),
        instance: peer.instance.to_vec(),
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
    });
    peer.send(Message::Binary(second.encode().unwrap().into()))
        .await
        .unwrap();
    assert!(matches!(
        socket::receive(&mut peer).await,
        ServerMessage::First(_)
    ));
    bump(&mut author, hash, lock.handlers.active["entry#draft"], 1).await;
    let drafted = delta(&mut author, true).await;
    assert!(view_values(&drafted, true, 1).contains(&Value::text(&"private".into())));
    // A shared write outside the projection must also leave the peer silent.
    bump(&mut author, hash, lock.handlers.active["entry#hide"], 2).await;
    delta(&mut author, true).await;
    bump(&mut author, hash, lock.handlers.active["entry#bump"], 3).await;
    delta(&mut author, true).await;
    let ServerMessage::Frame(frame) = socket::receive(&mut peer).await else {
        panic!()
    };
    assert_eq!(frame.deltas.len(), 2);
    for d in frame.deltas {
        assert!(values(&d.delta, true).contains(&Value::number(1.)));
    }
    drop((author, peer));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn delegation_then_row_write_advances_the_attached_browser() {
    use commonfabric_core_exec::space_instance::SpaceVerbId;
    use commonfabric_core_identity::{Delegation, Kind, Scope};

    let data = tempfile::tempdir().unwrap();
    let (lock, plan, hash) = seed(data.path(), 7, COUNTER, &[7, 2]);
    let store = Store::open(installed::path(data.path(), 7)).unwrap();
    let instance = commonfabric_core_server::resolve::space_instance(&store).unwrap();
    store.park().unwrap();
    let (addr, stop, task) = installed::serve(data.path()).await;
    let (mut owner, _) = socket::connect_view(
        addr,
        7,
        hash,
        7,
        false,
        lock.views.active["entry#Board.[UI]"],
    )
    .await;
    let mut row = row_tab(addr, owner.instance, lock.views.active["entry#Board.count"]).await;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let link = Delegation::issue(
        &socket::key(7),
        socket::key(4).did().clone(),
        Some(socket::key(99).did().clone()),
        Kind::Represents,
        Scope::ALL,
        now - 1000,
        Some(now + 60000),
    )
    .unwrap();
    let record = ClientMessage::Event(EventMessage {
        space: installed::id(7).to_vec(),
        instance: instance.as_bytes().to_vec(),
        handler: SpaceVerbId::RecordDelegation as u32,
        client_event_id: vec![9; 32],
        plan: None,
        created_at_ms: now as f64,
        arguments: commonfabric_core_abi::space::arguments(
            &[(1, call::Value::Bytes(link.encode().unwrap()))].into(),
        )
        .unwrap(),
        evidence: None,
        session_values: vec![],
        owning_row: None,
        dependencies: vec![],
        statement: vec![],
    });
    owner
        .send(Message::Binary(record.encode().unwrap().into()))
        .await
        .unwrap();
    assert!(matches!(
        socket::outcome(&mut owner, &[9; 32]).await,
        Outcome::Committed { .. }
    ));
    bump(
        &mut row,
        hash,
        plan.interface.verbs.keys().next().unwrap().0,
        1,
    )
    .await;
    delta(&mut row, true).await;
    let update = tokio::time::timeout(socket::LIMIT, delta(&mut owner, false))
        .await
        .unwrap();
    assert!(update.windows(8).any(|v| v == 1f64.to_le_bytes()));
    drop((owner, row));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[test]
fn parking_releases_the_last_published_head_even_with_a_reader() {
    use commonfabric_core_exec::space_instance::PrincipalId;
    use commonfabric_core_server::{exec_core::SpaceEngine, queue::SpaceCore};
    use commonfabric_core_store::members::{Role, Subject};
    use std::sync::Arc;
    let dir = tempfile::tempdir().unwrap();
    let (lock, _, hash) = seed(dir.path(), 7, COUNTER, &[1]);
    let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let owner = PrincipalId(installed::id(1));
    assert!(
        store
            .members()
            .get(Subject::Principal(owner))
            .is_some_and(|m| m.role == Role::Owner)
    );
    let assets = PlanAssets::catalog(dir.path(), hash, &[]).unwrap();
    let mut engine = SpaceEngine::new(
        Arc::new(assets),
        vec![owner],
        Bootstrap {
            inputs: bundle::singleton_inputs(&lock),
            ..Default::default()
        },
    );
    engine.open(&mut store).unwrap();
    let reader = engine.head_reader();
    let weak = Arc::downgrade(&reader.load().unwrap());
    drop(engine);
    store.park().unwrap();
    assert!(reader.load().is_none());
    assert!(weak.upgrade().is_none());
}

#[tokio::test]
async fn home_revision_replaces_the_alias_on_an_open_window() {
    let data = tempfile::tempdir().unwrap();
    let (home, _, hash) = seed(
        data.path(),
        1,
        r#"
import {pattern, handler, UI, type PatternState, type Default, type PerSpace} from "@commonfabric/pattern-language";
type State = {alias:PerSpace<Default<string,"Ada">>};
const rename = handler<void,State>((_,s)=>{s.alias="Grace";});
export const Home = pattern((s:PatternState<State>)=>({
    alias:s.alias, rename:rename(s),[UI]:<button onClick={rename(s)}>{s.alias}</button>
}));"#,
        &[1],
    );
    let (board, _, consumer) = seed(data.path(), 7, BOARD, &[1]);
    let (addr, stop, task) = installed::serve(data.path()).await;
    let (mut tab, _) = socket::connect_view(
        addr,
        7,
        consumer,
        1,
        false,
        board.views.active["entry#Board.[UI]"],
    )
    .await;
    let (mut writer, _) = socket::connect_view(
        addr,
        1,
        hash,
        1,
        false,
        home.views.active["entry#Home.[UI]"],
    )
    .await;
    let mut edit = socket::browser_event(&writer, 1, hash, &[2; 32]);
    edit.handler = HandlerId(home.handlers.active["entry#rename"]);
    edit.arguments.clear();
    writer
        .send(Message::Binary(
            commonfabric_core_abi::Core::encode_event(&edit)
                .unwrap()
                .into(),
        ))
        .await
        .unwrap();
    delta(&mut writer, true).await;
    let changed = tokio::time::timeout(socket::LIMIT, delta(&mut tab, false))
        .await
        .unwrap();
    assert!(values(&changed, true).contains(&Value::text(&"Grace".into())));
    drop((tab, writer));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn saving_an_attached_home_replaces_the_watched_export_immediately() {
    use commonfabric_core_abi::{
        administration::{Condition, Options},
        source::{LockMode, SourceBundle, SourceMessage},
    };
    use futures_util::StreamExt;
    let data = tempfile::tempdir().unwrap();
    let source = r#"
import {pattern, UI, type PatternState, type Default, type PerSpace} from "@commonfabric/pattern-language";
type State = {name:PerSpace<Default<string,"Ada">>};
export const Home = pattern((s:PatternState<State>)=>({
    alias:s.name, [UI]:<span>{s.name}</span>
}));"#;
    let (home, _, hash) = seed(data.path(), 1, source, &[1]);
    let (board, _, consumer) = seed(data.path(), 7, BOARD, &[1]);
    let (addr, stop, task) = installed::serve(data.path()).await;
    let (mut admin, _) = socket::open_kind(format!("ws://{addr}/ws"), 1, ClientKind::Row).await;
    let save = |text: String, condition, n| {
        SourceMessage::SavePattern {
            request_id: n as u32,
            space: installed::id(1).to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Check,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), text)].into(),
                lock: Some(home.to_json().unwrap().into_bytes()),
            },
        }
        .encode_with(&Options {
            condition: Some(condition),
            client_event_id: Some(vec![n; 32]),
            ..Default::default()
        })
        .unwrap()
    };
    async fn submit(admin: &mut socket::Socket, bytes: Vec<u8>) -> u64 {
        admin.send(Message::Binary(bytes.into())).await.unwrap();
        let (message, o) =
            SourceMessage::decode_with(&admin.next().await.unwrap().unwrap().into_data()).unwrap();
        assert!(
            matches!(
                message,
                SourceMessage::SavePatternResult {
                    outcome: Some(_),
                    ..
                }
            ),
            "{message:?} {o:?}"
        );
        o.revision.unwrap()
    }
    // Attaching source to the configured executable is itself an
    // installation (LIFE-63), even though the plan hash stays the same.
    let revision = submit(
        &mut admin,
        save(source.into(), Condition::ExpectedRevision(1), 1),
    )
    .await;
    assert_eq!(revision, 2);
    let (writer, _) = socket::connect_view(
        addr,
        1,
        hash,
        1,
        false,
        home.views.active["entry#Home.[UI]"],
    )
    .await;
    let (mut tab, _) = socket::connect_view(
        addr,
        7,
        consumer,
        1,
        false,
        board.views.active["entry#Board.[UI]"],
    )
    .await;
    let edit = source.replace("alias:s.name", r#"alias:s.name+" Lovelace""#);
    let updated = submit(
        &mut admin,
        save(edit, Condition::ExpectedRevision(revision), 2),
    )
    .await;
    assert_eq!(updated, 3);
    let changed = tokio::time::timeout(socket::LIMIT, delta(&mut tab, false))
        .await
        .unwrap();
    assert!(values(&changed, true).contains(&Value::text(&"Ada Lovelace".into())));
    drop((admin, writer, tab));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_reviewed_role_grant_changes_the_open_peers_view() {
    use commonfabric_core_exec::space_instance::{
        PrincipalId, Review, ReviewSurface, Role, SpaceVerb, Subject, space_review_signing_bytes,
    };
    use futures_util::StreamExt;
    let data = tempfile::tempdir().unwrap();
    let (board, _, hash) = seed(data.path(), 7, BOARD, &[1, 2]);
    let store = Store::open(installed::path(data.path(), 7)).unwrap();
    let instance = commonfabric_core_server::resolve::space_instance(&store).unwrap();
    store.park().unwrap();
    let (addr, stop, task) = installed::serve(data.path()).await;
    let (mut peer, _) = socket::connect_view(
        addr,
        7,
        hash,
        2,
        false,
        board.views.active["entry#Board.[UI]"],
    )
    .await;
    let (mut admin, _) = socket::open_kind(format!("ws://{addr}/ws"), 1, ClientKind::Row).await;
    let space = installed::id(7);
    let grant = SpaceVerb::Grant(
        Subject::Principal(PrincipalId(installed::id(2))),
        Role::Owner,
    );
    let request = commonfabric_core_server::protocol::Review {
        space_id: space,
        request_id: 5,
        verb_id: grant.id() as u32,
    };
    admin
        .send(Message::Binary(request.encode().unwrap().into()))
        .await
        .unwrap();
    let nonce = Nonce::decode(&admin.next().await.unwrap().unwrap().into_data()).unwrap();
    let args = grant.arguments();
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let payload = space_review_signing_bytes(&Review {
        space_id: space,
        verb_id: grant.id(),
        args_digest: commonfabric_core_ir::bundle::content_hash(&args),
        nonce: nonce.nonce,
        gesture_time_ms: time,
        surface: ReviewSurface::Terminal,
    });
    let signature = socket::key(1).try_sign_cose(&payload).unwrap();
    let proof = commonfabric_core_identity::cose::SignedRecord {
        statement: &payload,
        signature: &signature,
        key: socket::key(1).public_key(),
    }
    .encode();
    let message = ClientMessage::Event(EventMessage {
        space: space.to_vec(),
        instance: instance.as_bytes().to_vec(),
        handler: grant.id() as u32,
        client_event_id: vec![9; 32],
        plan: None,
        created_at_ms: time as f64,
        arguments: args,
        evidence: Some(proof),
        session_values: vec![],
        owning_row: None,
        dependencies: vec![],
        statement: vec![],
    });
    admin
        .send(Message::Binary(message.encode().unwrap().into()))
        .await
        .unwrap();
    let ServerMessage::Frame(frame) = socket::receive(&mut admin).await else {
        panic!("missing grant receipt")
    };
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    let bytes = tokio::time::timeout(socket::LIMIT, delta(&mut peer, false))
        .await
        .unwrap();
    assert!(values(&bytes, true).contains(&Value::text(&"Owner".into())));
    drop((peer, admin));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[allow(dead_code)]
#[path = "support/release_cli.rs"]
mod release_cli;

#[test]
fn automatic_home_upgrade_serves_the_next_projection_and_write() {
    use release_cli::{Server, did, setup};
    let data = tempfile::tempdir().unwrap();
    let root = data.path();
    let cli = setup(root);
    fs::write(root.join("main.tsx"), COUNTER).unwrap();
    let server = Server::start(root, &cli);
    let home = server.call(1, &["home", "setup", "main.tsx", "--lock", "board.lock"]);
    let base = home["address"].as_str().unwrap();
    let lineage = home["lineage"].as_str().unwrap();
    let publisher = server.call(1, &["create"]);
    let source = publisher["address"].as_str().unwrap();
    fs::write(
        root.join("main.tsx"),
        COUNTER.replace("s.count+1", "s.count+7"),
    )
    .unwrap();
    let saved = server.call(
        1,
        &[
            "save",
            source,
            "main.tsx",
            "--first",
            "--lock",
            "board.lock",
        ],
    );
    server.call(
        1,
        &[
            "publish",
            source,
            lineage,
            "--audience",
            "everyone",
            "--offer-source",
        ],
    );
    server.call(
        1,
        &[
            "follow",
            base,
            lineage,
            "--source",
            source,
            "--publisher",
            &did(1),
            "--mode",
            "auto",
            "--hold-ms",
            "0",
            "--keep-source",
        ],
    );
    server.wake(source, lineage, &serde_json::json!({"current":1}));
    let instance = format!("{base}/~root");
    assert_eq!(
        server.call(1, &["resolve", &instance])["target"]["plan_hash"],
        saved["plan_hash"]
    );
    let read = || server.call(1, &["read", &format!("{instance}/count")]);
    let before = read();
    let write = server.call(1, &["call", &format!("{instance}/bump"), "{}"]);
    assert_eq!(write["status"], "committed", "{write}");
    let after = read();
    assert_ne!(before["edits"], after["edits"], "{before} {after}");
}

#[tokio::test]
async fn a_new_window_row_releases_its_own_link_destination() {
    let data = tempfile::tempdir().unwrap();
    let source = BOARD.replace(
        "const bump = handler<void,Pick<State,\"count\">>((_,s)=>{s.count=s.count+1;});",
        "const bump = handler<void,Pick<State,\"items\">>((_,s)=>{s.items.push({rank:7});});",
    );
    let (lock, _, hash) = seed(data.path(), 7, &source, &[1]);
    let (addr, stop, task) = installed::serve(data.path()).await;
    let (mut tab, _) = socket::connect_view(
        addr,
        7,
        hash,
        1,
        false,
        lock.views.active["entry#Board.[UI]"],
    )
    .await;
    let mut links = std::collections::BTreeSet::new();
    for nonce in [1, 2] {
        bump(&mut tab, hash, lock.handlers.active["entry#bump"], nonce).await;
        let bytes = delta(&mut tab, true).await;
        let mut input = commonfabric_core_protocol::wire::Reader::payload(&bytes);
        assert_eq!(input.u32().unwrap(), 2);
        assert_eq!(input.byte().unwrap(), 3);
        let edits = commonfabric_core_protocol::payload::read_edits::<
            commonfabric_core_exec::client::views::Field,
        >(&mut input)
        .unwrap();
        for edit in edits.values().flatten() {
            if let commonfabric_core_exec::client::views::Edit::Update { fields, .. } = edit {
                for value in fields.values().flatten() {
                    if let Some(Value::Opaque(address)) = &value.value
                        && !address.is_empty()
                    {
                        links.insert(address.clone());
                    }
                }
            }
        }
        assert_eq!(links.len(), nonce as usize);
        assert_eq!(input.byte().unwrap(), 0);
    }
    drop(tab);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}
