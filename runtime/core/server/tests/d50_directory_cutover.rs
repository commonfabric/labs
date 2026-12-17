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
            0 => 50,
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
