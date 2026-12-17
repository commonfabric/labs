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
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_ir::plan::*;
use commonfabric_core_server::{auth::hex, exec_core::Bootstrap, http::PlanAssets, protocol::*};
use commonfabric_core_store::{
    binding::{Row, Store},
    schema::{RelationKey, Value},
};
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
  type PatternState, type Wish, type InstanceRef, type BlobRef, type TrustedActionWrite
} from "@commonfabric/pattern-language";
interface Card { name:string }
type State = {
  cards: PerSpace<Default<{target:InstanceRef<Card>}[],[]>>;
  count: PerSpace<Default<number,0>>;
  draft: PerSession<Default<string,"draft">>;
  alias?: Wish<string,"home","alias">;
  items: PerSpace<Default<{rank:number}[],[]>>;
  files: PerSpace<Default<{file:BlobRef}[],[]>>;
  saved: TrustedActionWrite<Default<string, "">, typeof save>;
};
const save = handler<{detail:{value:string}},Pick<State,"saved">>(({detail},s)=>{
  s.saved=detail.value;
});
const bump = handler<void,Pick<State,"count">>((_,s)=>{s.count=s.count+1;});
export const Board=pattern((s:PatternState<State>)=>({
  page:s.items.toSorted((a,b)=>b.rank-a.rank).slice(0,50),
  count:s.count, bump:bump(s), save:save(s), saved:s.saved, [TITLE]:s.alias??"Guest",
  [UI]:<div>
    <a href="https://example.com">Link</a><button onClick={bump(s)}>Bump</button>
    <span>{s.saved}</span><cf-input discloses={[s.saved]} oncf-submit={save(s)}/>
    <span>{s.alias??"Guest"} {s.draft} {myRole()==="owner"?"Owner":"Writer"} {s.count}</span>
    {s.items.toSorted((a,b)=>b.rank-a.rank).slice(0,50).map(item=><a href={item}>{item.rank}</a>)}
    {s.files.map(item=><img src={item.file} alt="file"/>)}
  </div>
}));
"#;

fn seed(
    dir: &Path,
    n: u8,
    source: &str,
    people: &[u8],
) -> (
    commonfabric_core_compiler::PlanLock,
    ExecutablePlan,
    PlanHash,
) {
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
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let path = dir.join(format!("{}.plan", hex(&hash.0)));
    fs::write(&path, &compiled.plan_bytes).unwrap();
    let assets = PlanAssets::with_libraries(&[path], &[]).unwrap();
    let mut inputs = bundle::singleton_inputs(&compiled.updated_lock);
    let wishes = inputs
        .iter()
        .filter_map(|&[i, r, f]| {
            plan.inputs
                .get(&InputId(i))
                .is_some_and(|def| def.wish.is_some())
                .then_some((r, f))
        })
        .collect::<Vec<_>>();
    inputs.retain(|[_, r, f]| !wishes.contains(&(*r, *f)));
    installed::seed(
        dir,
        n,
        &plan,
        assets,
        people,
        Bootstrap {
            inputs,
            ..Default::default()
        },
    );
    (compiled.updated_lock, plan, hash)
}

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
    use commonfabric_core_exec::client::views::Edit;
    let mut input = commonfabric_core_protocol::wire::Reader::payload(bytes);
    if delta {
        assert_eq!(input.u32().unwrap(), 1);
        assert_eq!(input.byte().unwrap(), 3);
    } else {
        let count = input.u32().unwrap();
        assert_eq!(count, 50);
        let mut ranks = vec![];
        for _ in 0..count {
            let _relation = input.u32().unwrap();
            let id = input.fixed::<32>().unwrap();
            assert_eq!(input.u64().unwrap(), 0);
            assert_eq!(input.u32().unwrap(), 0);
            assert_eq!(input.byte().unwrap(), 1);
            let rank = input.u64().unwrap();
            assert_eq!(&id[..8], rank.to_be_bytes());
            assert_eq!(input.byte().unwrap(), 0);
            assert_eq!(input.u32().unwrap(), 1);
            let _field = input.u32().unwrap();
            assert_eq!(input.u32().unwrap(), 0);
            assert_eq!(input.byte().unwrap(), 1);
            assert_eq!(input.byte().unwrap(), 3);
            assert_eq!(f64::from_bits(input.u64().unwrap()), rank as f64);
            ranks.push(rank);
        }
        ranks.sort();
        assert_eq!(ranks, (9951..=10000).collect::<Vec<_>>());
    }
    let edits = commonfabric_core_protocol::payload::read_edits::<
        commonfabric_core_exec::client::views::Field,
    >(&mut input)
    .unwrap();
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
    let subscribe = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 1,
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
    });
    row.send(Message::Binary(subscribe.encode().unwrap().into()))
        .await
        .unwrap();
    let first = socket::receive(&mut row).await;
    assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
    row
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
    let relation = *plan
        .relations
        .iter()
        .find(|(_, d)| !d.indexes.is_empty())
        .unwrap()
        .0;
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation,
    };
    let rank = lock.fields[&relation.0].active["rank"];
    let mut store = Store::open(installed::path(dir, 7)).unwrap();
    let indexes = store.indexes(key).unwrap();
    let owner = installed::id(1);
    for start in (1..=10_000u64).step_by(256) {
        store
            .write(|w| {
                for n in start..=10_000.min(start + 255) {
                    let mut id = [0; 32];
                    id[..8].copy_from_slice(&n.to_be_bytes());
                    w.upsert(
                        key,
                        &Row {
                            id,
                            partition: 0,
                            owner,
                            issuer: None,
                            labels: Default::default(),
                            expiry: None,
                            version: 0,
                            occurrence: Some(n.to_be_bytes().to_vec()),
                            fields: [(rank, Value::number(n as f64))].into(),
                            field_labels: Default::default(),
                            reference_labels: Default::default(),
                            visibility: indexes.iter().map(|&i| (i, 0)).collect(),
                        },
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }
    let (&files, fields) = lock
        .fields
        .iter()
        .find(|(_, fields)| fields.active.contains_key("file"))
        .unwrap();
    let files = RelationKey {
        lineage: plan.header.lineage,
        relation: RelationId(files),
    };
    let indexes = store.indexes(files).unwrap();
    let file = Value::Blob(Box::new(commonfabric_core_store::schema::BlobRef {
        space: installed::id(7),
        hash: [33; 32],
        media_type: "image/png".into(),
        size: 10,
        upload: None,
    }));
    store
        .write(|w| {
            w.upsert(
                files,
                &Row {
                    id: [44; 32],
                    partition: 0,
                    owner,
                    issuer: None,
                    labels: Default::default(),
                    expiry: None,
                    version: 0,
                    occurrence: Some(1u64.to_be_bytes().to_vec()),
                    fields: [(fields.active["file"], file.clone())].into(),
                    field_labels: Default::default(),
                    reference_labels: Default::default(),
                    visibility: indexes.iter().map(|&i| (i, 0)).collect(),
                },
            )?;
            Ok(())
        })
        .unwrap();
    store.park().unwrap();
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
        // The enclosing row observes private Home/session inputs. The
        // outside destination must stay withheld under LABEL-109.
        assert!(shown.contains(&Value::Opaque(vec![])));
        assert_eq!(
            shown
                .iter()
                .filter(|v| matches!(v,Value::Opaque(address) if !address.is_empty()))
                .count(),
            50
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
    edit.session_values.insert(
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
import {pattern, handler, UI, type Default, type PerSpace, type PerSession, type PatternState} from "@commonfabric/pattern-language";
type State = {
    count: PerSpace<Default<number,0>>;
    hidden: PerSpace<Default<number,0>>;
    draft: PerSession<Default<string,"draft">>;
};
const draft = handler<void,State>((_,s)=>{s.draft="private";});
const hide = handler<void,State>((_,s)=>{s.hidden=1;});
const bump = handler<void,State>((_,s)=>{s.count=s.count+1;});
export const Board=pattern((s:PatternState<State>)=>({
    [UI]:<div>
        <a href="https://example.com">Link</a>
        <button onClick={draft(s)}>Edit</button>
        <button onClick={hide(s)}>Hide</button>
        <button onClick={bump(s)}>Bump</button>
        <span>{s.draft} {s.count}</span>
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
    });
    peer.send(Message::Binary(second.encode().unwrap().into()))
        .await
        .unwrap();
    assert!(matches!(
        socket::receive(&mut peer).await,
        ServerMessage::First(_)
    ));
    bump(&mut author, hash, lock.handlers.active["entry#draft"], 1).await;
    assert!(
        values(&delta(&mut author, true).await, true).contains(&Value::text(&"private".into()))
    );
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
    async fn submit(admin: &mut socket::Socket, bytes: Vec<u8>) {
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
    }
    submit(
        &mut admin,
        save(source.into(), Condition::ExpectedRevision(1), 1),
    )
    .await;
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
    submit(&mut admin, save(edit, Condition::ExpectedRevision(1), 2)).await;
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
    let mut proof = space_review_signing_bytes(&Review {
        space_id: space,
        verb_id: grant.id(),
        args_digest: commonfabric_core_ir::bundle::content_hash(&args),
        nonce: nonce.nonce,
        gesture_time_ms: time,
        surface: ReviewSurface::Terminal,
    });
    proof.extend(socket::key(1).try_sign(&proof).unwrap());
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
    server.call(1, &["wake-followers", source, lineage]);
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
