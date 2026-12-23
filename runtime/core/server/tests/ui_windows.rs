//! Browser subscriptions and writer fan-out over a sorted template list.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::{auth::hex, http::PlanAssets, protocol::Refusal};
use commonfabric_core_store::labels::LabelStore;
use commonfabric_core_store::{
    binding::{Row, Store},
    schema::{RelationKey, Value},
};
use std::{fs, process::Command};

const SOURCE: &str = r#"
import {handler, pattern, UI, type Default, type PatternState, type PerSpace} from "@commonfabric/pattern-language";
interface Item { rank:number; score:number }
interface State { items:PerSpace<Default<Item[], []>> }
const add=handler<void,State>((_,s)=>{s.items.push({rank:20000,score:1});});
const promote=handler<void,State>((_,s)=>{const first=s.items.at(0); if(first!==undefined) first.rank=30000;});
export const Inbox=pattern((s:PatternState<State>)=>({
  page:s.items.toSorted((a,b)=>b.rank-a.rank).slice(0,20),
  [UI]:<div><a href="https://example.com">Inbox</a><button onClick={add(s)}>Add</button><button onClick={promote(s)}>Promote</button>
    {s.items.toSorted((a,b)=>b.rank-a.rank).slice(0,20).map(item=><span>{item.rank} {item.score}</span>)}
  </div>
}));
"#;

#[test]
fn a_browser_decodes_only_the_sorted_window() {
    let data = tempfile::tempdir().unwrap();
    let log = data.path().join("work.jsonl");
    if std::env::var_os("CF_WINDOW_CHILD").is_some() {
        run();
        return;
    }
    assert!(
        Command::new(std::env::current_exe().unwrap())
            .env("CF_WINDOW_CHILD", "1")
            .env("CF_WORK_LOG", &log)
            .args([
                "--exact",
                "a_browser_decodes_only_the_sorted_window",
                "--nocapture"
            ])
            .status()
            .unwrap()
            .success()
    );
    let work = fs::read_to_string(log).unwrap();
    eprintln!("{work}");
    let records: Vec<serde_json::Value> = work
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let checked = std::env::var_os("CF_CHECK_LOADS").is_some();
    assert_eq!(records.len(), 12);
    // Each event commits through the writer and reads its row there.
    for record in &records {
        assert!(record["read_steps"].is_u64(), "{record}");
        let steps = record["writer"]["read_steps"].as_u64().unwrap();
        assert!(record["request"] != "event" || steps > 0, "{record}");
    }
    for (size, requests) in [1_000, 10_000].into_iter().zip(records.chunks_exact(6)) {
        for (tab, request) in requests[..4].iter().enumerate() {
            assert_eq!(request["request"], "subscribe");
            assert_eq!(
                request["rows_decoded"],
                if checked {
                    size + 20
                } else if tab == 0 {
                    20
                } else {
                    0
                }
            );
        }
        // The first append promotes the global occurrence order once.
        // Account for that load separately from the shared window and
        // the second event's point read, both billed to the same reader.
        // Checked publications compare a full load for every tab.
        for (request, writer) in requests[4..].iter().zip([size, size + 2]) {
            assert_eq!(request["request"], "event");
            let decoded = if checked {
                2 * writer + 4 * (size + 1 + 20)
            } else {
                20 + u64::from(writer != size)
            };
            let hydration = if !checked && writer == size { size } else { 0 };
            assert_eq!(request["hydration_rows"], hydration);
            assert_eq!(request["rows_decoded"], hydration + decoded);
        }
    }
}

#[tokio::main]
async fn run() {
    for size in [1000u64, 10000] {
        let data = tempfile::tempdir().unwrap();
        let dir = data.path();
        let (lock, hash) = seed_page(dir, size);
        let view = lock.views.active["entry#Inbox.[UI]"];
        let (addr, stop, task) = installed::serve(dir).await;
        use commonfabric_core_server::protocol::{Outcome, ServerMessage};
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message;
        let mut tabs = vec![];
        let mut commitments = vec![];
        for viewer in [1, 1, 1, 2] {
            let (socket, first) = socket::connect_view(addr, 7, hash, viewer, false, view).await;
            let (ranks, hidden) = projection(&first.rows, None);
            assert_eq!(ranks, (size - 19..=size).rev().collect::<Vec<_>>());
            assert_eq!(hidden.len(), 2);
            commitments.push(hidden);
            tabs.push(socket);
        }
        assert_eq!(commitments[0], commitments[1]);
        assert_eq!(commitments[0], commitments[2]);
        assert!(commitments[0].is_disjoint(&commitments[3]));
        for (nonce, handler, rank) in [(9, "entry#add", 20000), (10, "entry#promote", 30000)] {
            let mut event = socket::browser_event(&tabs[0], 7, hash, &[nonce; 32]);
            event.handler = HandlerId(lock.handlers.active[handler]);
            event.arguments.clear();
            tabs[0]
                .send(Message::Binary(
                    commonfabric_core_abi::Core::encode_event(&event)
                        .unwrap()
                        .into(),
                ))
                .await
                .unwrap();
            for (i, tab) in tabs.iter_mut().enumerate() {
                let ServerMessage::Frame(frame) = socket::receive(tab).await else {
                    panic!("missing frame")
                };
                if i == 0 {
                    assert!(
                        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
                        "{:?}",
                        frame.outcomes
                    );
                }
                assert_eq!(frame.deltas.len(), 1);
                let (ranks, hidden) = projection(&frame.deltas[0].delta, Some(rank));
                assert_eq!(ranks, [rank]);
                if handler == "entry#promote" {
                    assert_eq!(hidden, commitments[i]);
                }
            }
        }
        drop(tabs);
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
    }
}

fn seed_page(dir: &std::path::Path, size: u64) -> (commonfabric_core_compiler::PlanLock, PlanHash) {
    seed_items(dir, size, SOURCE, None)
}

fn seed_items(
    dir: &std::path::Path,
    size: u64,
    source: &str,
    private_score: Option<u64>,
) -> (commonfabric_core_compiler::PlanLock, PlanHash) {
    let compiled = compile(source);
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let (&relation, _) = plan
        .relations
        .iter()
        .find(|(_, r)| !r.indexes.is_empty())
        .unwrap();
    let fields = &compiled.updated_lock.fields[&relation.0].active;
    let rank = fields["rank"];
    let score = fields["score"];
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation,
    };
    let path = dir.join(format!("{}.plan", hex(&hash.0)));
    fs::write(&path, &compiled.plan_bytes).unwrap();
    let assets = PlanAssets::with_libraries(&[path], &[]).unwrap();
    installed::seed(dir, 7, &plan, assets, &[1, 2], Default::default());
    {
        let mut store = Store::open(installed::path(dir, 7)).unwrap();
        let indexes = store.indexes(key).unwrap();
        let owners = [installed::id(1), installed::id(2)];
        let (class, private) = LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| {
                let shared = tx.intern_class(Label {
                    confidentiality: vec![
                        (1..=3)
                            .map(|n| {
                                Atom::User(commonfabric_core_server::auth::did(&installed::id(n)))
                            })
                            .collect(),
                    ],
                    ..Default::default()
                })?;
                let private = tx.intern_class(Label {
                    confidentiality: vec![vec![Atom::User(commonfabric_core_server::auth::did(
                        &owners[0],
                    ))]],
                    ..Default::default()
                })?;
                Ok((shared, private))
            })
            .unwrap();
        for start in (1..=size).step_by(256) {
            store
                .write(|w| {
                    for n in start..=size.min(start + 255) {
                        let mut id = [0; 32];
                        id[..8].copy_from_slice(&n.to_be_bytes());
                        let class = if private_score == Some(n) {
                            private
                        } else {
                            class
                        };
                        w.upsert(
                            key,
                            &Row {
                                id,
                                partition: 0,
                                owner: owners[(n % 2) as usize],
                                issuer: None,
                                labels: Default::default(),
                                expiry: None,
                                version: 0,
                                occurrence: Some(n.to_be_bytes().to_vec()),
                                fields: [
                                    (rank, Value::number(n as f64)),
                                    (score, Value::number(1.)),
                                ]
                                .into(),
                                field_labels: [(score, class)].into(),
                                reference_labels: Default::default(),
                                visibility: indexes.iter().map(|&i| (i, 0)).collect(),
                            },
                        )?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        store.park().unwrap();
    }

    (compiled.updated_lock, hash)
}

#[tokio::test]
async fn an_unreadable_field_outside_the_page_hides_the_scan_limit() {
    use commonfabric_core_server::protocol::call;

    // Each scan row costs at least 256 bytes. Both scans exceed 32 MiB,
    // but only the full scan includes the private score at rank one.
    let source = SOURCE.replacen("slice(0,20)", "slice(0,131073)", 1);
    let data = tempfile::tempdir().unwrap();
    let (lock, hash) = seed_items(data.path(), 131_074, &source, Some(1));
    let (addr, stop, task) = installed::serve(data.path()).await;
    let limit = Refusal::Limit {
        limit: call::Limit::ValueBytes,
        value: 32 * 1024 * 1024,
    };
    for (viewer, expected) in [(1, limit), (2, Refusal::NotFound)] {
        let (mut tab, _) = socket::connect_view(
            addr,
            7,
            hash,
            viewer,
            false,
            lock.views.active["entry#Inbox.[UI]"],
        )
        .await;
        let reason = page_refusal(&mut tab, lock.views.active["entry#Inbox.page"], vec![]).await;
        assert_eq!(reason, expected, "viewer {viewer}");
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_declared_page_is_admitted_beyond_the_scan_budget() {
    let data = tempfile::tempdir().unwrap();
    let size = 131_073;
    let (lock, hash) = seed_page(data.path(), size);
    let (addr, stop, task) = installed::serve(data.path()).await;
    let (mut tab, first) = socket::connect_view(
        addr,
        7,
        hash,
        1,
        false,
        lock.views.active["entry#Inbox.[UI]"],
    )
    .await;
    let (ranks, _) = projection(&first.rows, None);
    assert_eq!(ranks, (size - 19..=size).rev().collect::<Vec<_>>());
    // A stale cursor on the declared page reaches Refusal::Missing,
    // which the subscription protocol reports as NotFound.
    let reason = page_refusal(
        &mut tab,
        lock.views.active["entry#Inbox.page"],
        vec![255; 32],
    )
    .await;
    assert_eq!(reason, Refusal::NotFound);
    drop(tab);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

async fn page_refusal(tab: &mut socket::Socket, view: u32, cursor: Vec<u8>) -> Refusal {
    use commonfabric_core_server::protocol::{
        ClientMessage, ServerMessage, SubscribeMessage, ViewWindow,
    };
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    let request = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 2,
        request_id: 43,
        space: installed::id(7).to_vec(),
        instance: tab.instance.to_vec(),
        view,
        parameters: vec![],
        window: ViewWindow { cursor, count: 20 },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
    });
    tab.send(Message::Binary(request.encode().unwrap().into()))
        .await
        .unwrap();
    let ServerMessage::Refusal(reply) = socket::receive(tab).await else {
        panic!("expected a refusal");
    };
    assert_eq!(reply.request_id, 43);
    reply.reason
}

fn projection(bytes: &[u8], rank: Option<u64>) -> (Vec<u64>, std::collections::BTreeSet<[u8; 32]>) {
    use commonfabric_core_protocol::{payload, wire::Reader};
    let mut input = Reader::payload(bytes);
    let count = input.u32().unwrap();
    // Each promotion replaces one confirmed row in the labeled window.
    let delta = rank.is_some();
    assert_eq!(count, if delta { 3 } else { 20 });
    let projection = |input: &mut Reader<'_>| {
        payload::read_edits::<commonfabric_core_exec::client::views::Field>(input).unwrap()
    };
    let edits = delta.then(|| {
        assert_eq!(input.byte().unwrap(), 3);
        projection(&mut input)
    });
    for _ in 0..if delta { 1 } else { count } {
        if delta {
            assert_eq!(input.byte().unwrap(), 0);
        }
        input.u32().unwrap();
        input.fixed::<32>().unwrap();
        input.u64().unwrap();
        input.u32().unwrap();
        if payload::boolean(&mut input).unwrap() {
            input.u64().unwrap();
        }
        assert!(!payload::boolean(&mut input).unwrap());
        assert_eq!(input.u32().unwrap(), 2);
        let mut labeled = false;
        for _ in 0..2 {
            input.u32().unwrap();
            labeled |= input.u32().unwrap() != 0;
            assert!(payload::boolean(&mut input).unwrap());
            assert!(matches!(
                payload::stored(&mut input, 0).unwrap(),
                Value::Number(_)
            ));
        }
        if !delta {
            assert!(labeled);
        }
    }
    if delta {
        assert_eq!(input.byte().unwrap(), 1);
        input.u32().unwrap();
        input.fixed::<32>().unwrap();
    }
    let edits = edits.unwrap_or_else(|| projection(&mut input));
    input.finish().unwrap();
    let mut hidden = std::collections::BTreeSet::new();
    let mut ranks = vec![];
    for edit in edits.values().flatten() {
        if let commonfabric_core_exec::client::views::Edit::Update { fields, .. } = edit {
            if let Some(rank) = rank
                && !fields
                    .values()
                    .flatten()
                    .any(|f| f.value == Some(Value::number(rank as f64)))
            {
                continue;
            }
            for field in fields.values().flatten() {
                if let Some(Value::Number(bits)) = field.value
                    && f64::from_bits(bits) > 1.
                {
                    ranks.push(f64::from_bits(bits) as u64);
                }
                for atom in field
                    .labels
                    .iter()
                    .flat_map(|l| l.confidentiality.iter().flatten())
                {
                    if let Atom::Redacted { digest } = atom {
                        hidden.insert(*digest);
                    }
                }
            }
        }
    }
    (ranks, hidden)
}

fn compile(source: &str) -> Box<commonfabric_core_compiler::CompiledPlan> {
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

#[tokio::test]
async fn internal_links_use_each_subscribers_authority() {
    use commonfabric_core_server::protocol::ServerMessage;
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    let compiled = compile(&SOURCE.replace(
        "<button onClick={add(s)}>",
        "<a href={s.items.at(0)}>First</a><button onClick={add(s)}>",
    ));
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let view = compiled.updated_lock.views.active["entry#Inbox.[UI]"];
    let data = tempfile::tempdir().unwrap();
    let dir = data.path();
    let path = dir.join(format!("{}.plan", hex(&hash.0)));
    fs::write(&path, &compiled.plan_bytes).unwrap();
    let assets = PlanAssets::with_libraries(&[path], &[]).unwrap();
    installed::seed(dir, 7, &plan, assets, &[1], Default::default());
    let (addr, stop, task) = installed::serve(dir).await;
    let (mut author, _) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let alias = format!("localhost:{}", addr.port());
    let peer = socket::authenticate_url(format!("ws://{alias}/ws"), 1).await;
    let (mut other, _) = socket::subscription(
        peer,
        installed::id(7).to_vec(),
        author.instance.to_vec(),
        false,
        view,
    )
    .await;
    let mut event = socket::browser_event(&author, 7, hash, &[9; 32]);
    event.handler = HandlerId(compiled.updated_lock.handlers.active["entry#add"]);
    event.arguments.clear();
    author
        .send(Message::Binary(
            commonfabric_core_abi::Core::encode_event(&event)
                .unwrap()
                .into(),
        ))
        .await
        .unwrap();
    for (tab, authority) in [(&mut author, addr.to_string()), (&mut other, alias)] {
        let ServerMessage::Frame(frame) = socket::receive(tab).await else {
            panic!("missing publication")
        };
        let delta = &frame.deltas[0].delta;
        let prefix = format!("cf://{authority}/");
        assert!(
            delta.windows(prefix.len()).any(|s| s == prefix.as_bytes()),
            "expected {prefix} in {}",
            String::from_utf8_lossy(delta)
        );
    }
    drop((author, other));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}
