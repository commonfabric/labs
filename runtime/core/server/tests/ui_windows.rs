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

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
};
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
    for (size, requests) in [1_000, 10_000].into_iter().zip(records.as_chunks::<6>().0) {
        for (tab, request) in requests[..4].iter().enumerate() {
            assert_eq!(request["request"], "subscribe");
            // The first checked read loads the shared image. Each checked
            // read also compares its 20 rows with a full scan.
            let hydration = if checked && tab == 0 { size } else { 0 };
            let decoded = if checked {
                size + 20
            } else if tab == 0 {
                20
            } else {
                0
            };
            assert_eq!(request["hydration_rows"], hydration);
            assert_eq!(request["rows_decoded"], hydration + decoded);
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
async fn a_page_checks_the_issuers_membership_and_the_delegated_space_and_read_limit() {
    use commonfabric_core_identity::{Covered, Scope};
    let data = tempfile::tempdir().unwrap();
    let (lock, hash) = seed_page(data.path(), 20);
    installed::home(data.path(), 1);
    installed::home(data.path(), 6);
    let (addr, stop, task) = installed::serve(data.path()).await;
    let view = lock.views.active["entry#Inbox.[UI]"];
    let (person, page) = socket::connect_view(addr, 7, hash, 1, false, view).await;
    let limited = Scope {
        reads: Some(vec![socket::key(2).did().clone()]),
        ..Scope::ALL
    };
    for scope in [Scope::ALL, limited] {
        let agent = socket::agent(addr, 1, scope).await;
        let (tab, first) = socket::view_in(agent, addr, 7, hash, false, view).await;
        assert_eq!(tab.instance, person.instance);
        assert_eq!(
            projection(&first.rows, None).0,
            projection(&page.rows, None).0
        );
    }
    let elsewhere = Scope {
        spaces: Covered::Only(vec![socket::key(8).did().clone()]),
        ..Scope::ALL
    };
    let public = Scope {
        reads: Some(vec![]),
        ..Scope::ALL
    };
    for (issuer, scope) in [(6, Scope::ALL), (1, elsewhere), (1, public)] {
        let (mut tab, token) = socket::agent(addr, issuer, scope).await;
        let (status, _) = socket::get_with_bearer(
            addr,
            &format!("{}/api/bootstrap", installed::prefix(7)),
            Some(&socket::hex(&token)),
        )
        .await;
        assert_ne!(status, 200);
        tab.instance = person.instance;
        assert_eq!(
            page_refusal(&mut tab, view, vec![]).await,
            Refusal::NotFound
        );
    }
    drop(person);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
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
    use commonfabric_core_server::protocol::ServerMessage;
    let ServerMessage::Refusal(reply) = subscribe(tab, view, cursor).await else {
        panic!("expected a refusal");
    };
    assert_eq!(reply.request_id, 43);
    reply.reason
}

async fn subscribe(
    tab: &mut socket::Socket,
    view: u32,
    cursor: Vec<u8>,
) -> commonfabric_core_server::protocol::ServerMessage {
    use commonfabric_core_server::protocol::{ClientMessage, SubscribeMessage, ViewWindow};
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
        session_values: vec![],
    });
    tab.send(Message::Binary(request.encode().unwrap().into()))
        .await
        .unwrap();
    socket::receive(tab).await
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
    compile_later(source, None)
}

/// Compiles a source that follows the one of `lock`.
fn compile_later(
    source: &str,
    lock: Option<PlanLock>,
) -> Box<commonfabric_core_compiler::CompiledPlan> {
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock_mode: match lock {
            Some(_) => LockMode::Update,
            None => LockMode::Init,
        },
        lock,
        edits: Default::default(),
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

/// Each viewer's page holds their own reviews. A count on that page reads every
/// review, so the page is refused to a viewer who may not see all of them.
#[tokio::test]
async fn a_listing_leaves_out_the_rows_its_viewer_may_not_see() {
    use commonfabric_core_exec::{
        Datum, Value,
        space_instance::{PrincipalId, Session, SpaceInstance},
    };
    use commonfabric_core_kernel::LabelDictionary;
    use commonfabric_core_server::protocol::{Outcome, ServerMessage};
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    const REVIEWS: &str = r#"
import {handler, listWithSkip, pattern, UI, type AllowListingSkip, type Confidential, type CurrentPrincipal, type Default, type PatternState} from "@commonfabric/pattern-language";
type Own=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface Review { text:string }
interface State { reviews:AllowListingSkip<Confidential<Default<Review[], []>,Own>> }
const add=handler<{text:Confidential<string,Own>},State>(({text},s)=>{s.reviews.push({text});});
export const Inbox=pattern((s:PatternState<State>)=>({
  add:add(s),
  [UI]:<ul>{listWithSkip(s.reviews).map(r=><li>{r.text}</li>)}</ul>
}));
"#;
    let reviews = [(1, "Too sweet"), (2, "Perfect glaze")];
    // The server reads the root of a space and its other instances separately.
    for (is_root, counted) in [(true, false), (true, true), (false, false), (false, true)] {
        let case = format!("root {is_root}, counted {counted}");
        let source = if counted {
            REVIEWS.replace("</ul>", "<li>{s.reviews.length}</li></ul>")
        } else {
            REVIEWS.into()
        };
        let compiled = compile(&source);
        let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
        let data = tempfile::tempdir().unwrap();
        let dir = data.path();
        let instance = if is_root {
            let path = dir.join(format!("{}.plan", hex(&hash.0)));
            fs::write(&path, &compiled.plan_bytes).unwrap();
            let assets = PlanAssets::with_libraries(&[path], &[]).unwrap();
            installed::seed(dir, 7, &plan, assets, &[1, 2], Default::default());
            Store::open(installed::path(dir, 7))
                .unwrap()
                .configured_instance(plan.header.lineage)
                .unwrap()
        } else {
            installed::synthetic(dir, 7, &fixture::fixture());
            installed::writer(dir, 7, 2);
            let mut store = Store::open(installed::path(dir, 7)).unwrap();
            store.install_plan(&plan).unwrap();
            let owner = PrincipalId(installed::id(1));
            let session = Session {
                principal: owner,
                session_signing_key: owner.0,
                acts_for: false,
            };
            SpaceInstance::open(store, false)
                .unwrap()
                .instantiate(session, plan.header.lineage, &Default::default(), false, 8)
                .unwrap()
                .instance_id
        };
        let (addr, stop, task) = installed::serve(dir).await;
        let page = compiled.updated_lock.views.active["entry#Inbox.[UI]"];
        let handler = HandlerId(compiled.updated_lock.handlers.active["entry#add"]);
        let TypeDef::Row { fields } =
            &plan.types[plan.handlers[&handler].argument_row_type.0 as usize]
        else {
            panic!("expected an event row")
        };
        let text = fields.keys().next().unwrap().0;
        // A page with a count closes to the second author at the first review.
        let written = &reviews[..if counted { 1 } else { 2 }];
        let mut tabs = vec![];
        for &(viewer, _) in written {
            let mut tab = socket::authenticate(addr, 7, viewer).await;
            tab.instance = *instance.as_bytes();
            let first = subscribe(&mut tab, page, vec![]).await;
            assert!(
                matches!(first, ServerMessage::First(_)),
                "{case}: {first:?}"
            );
            tabs.push(tab);
        }
        for (&(author, review), tab) in written.iter().zip(&mut tabs) {
            let mut event = socket::browser_event(tab, 7, hash, &[author; 32]);
            event.handler = handler;
            event.arguments = [(
                text,
                Datum::new(Value::Text(review.into()), LabelDictionary::new().public()),
            )]
            .into();
            tab.send(Message::Binary(
                commonfabric_core_abi::Core::encode_event(&event)
                    .unwrap()
                    .into(),
            ))
            .await
            .unwrap();
            let outcome = loop {
                if let ServerMessage::Frame(frame) = socket::receive(tab).await
                    && let Some(outcome) = frame.outcomes.into_iter().next()
                {
                    break outcome.kind;
                }
            };
            assert!(
                matches!(outcome, Outcome::Committed { .. }),
                "{outcome:?}\n{case}"
            );
        }
        for (viewer, _) in reviews {
            let sees_all = written.iter().all(|&(author, _)| author == viewer);
            let mut tab = socket::authenticate(addr, 7, viewer).await;
            tab.instance = *instance.as_bytes();
            let first = match subscribe(&mut tab, page, vec![]).await {
                ServerMessage::First(first) if sees_all || !counted => first,
                ServerMessage::Refusal(reply) if counted && !sees_all => {
                    assert_eq!(reply.reason, Refusal::Refused, "{case}");
                    continue;
                }
                reply => panic!("viewer {viewer} received {reply:?}\n{case}"),
            };
            for &(author, review) in written {
                let text: Vec<u8> = review.encode_utf16().flat_map(u16::to_le_bytes).collect();
                assert_eq!(
                    first.rows.windows(text.len()).any(|bytes| bytes == text),
                    author == viewer,
                    "viewer {viewer}, {review}\n{case}"
                );
            }
        }
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
    }
}

/// What a viewer gets from a view, or a refusal.
type Reply = Result<Shown, Refusal>;

#[derive(Debug, PartialEq)]
struct Shown {
    rows: Vec<u8>,
    support_rows: Vec<u8>,
    plans: Vec<u8>,
    labels: Vec<u8>,
    /// The space and the instance. The rest of these identifiers has the
    /// session of the connection and the time.
    target: Option<([u8; 32], [u8; 32])>,
}

/// The replies to two viewers for each view of an instance.
async fn replies(
    addr: std::net::SocketAddr,
    instance: [u8; 32],
    lock: &PlanLock,
) -> Vec<(String, Reply)> {
    use commonfabric_core_abi::resolve::first_target;
    use commonfabric_core_server::protocol::ServerMessage;

    let mut replies = vec![];
    for viewer in [1, 2] {
        for name in ["top", "all", "best", "empty", "[UI]"] {
            let mut tab = socket::authenticate(addr, 7, viewer).await;
            tab.instance = instance;
            let view = lock.views.active[&format!("entry#Page.{name}")];
            let reply = match subscribe(&mut tab, view, vec![]).await {
                ServerMessage::First(first) => Ok(Shown {
                    rows: first.rows,
                    // The two paths that serve an instance write "no rows" in
                    // different ways, as nothing or as a count of zero.
                    support_rows: match first.support_rows {
                        rows if rows == [0; 4] => vec![],
                        rows => rows,
                    },
                    target: first_target(&first.dictionaries.identifiers),
                    plans: first.dictionaries.plans,
                    labels: first.dictionaries.labels,
                }),
                ServerMessage::Refusal(refused) => Err(refused.reason),
                other => panic!("{other:?}"),
            };
            replies.push((format!("{name} for {viewer}"), reply));
        }
    }
    replies
}

/// An instance that stays on its plan reads the whole list if a later plan has
/// changed the index that it used. Each viewer then gets the same rows in the
/// same order, with the same labels, or the same refusal. The rows of other
/// instances, which share the table, change nothing.
#[tokio::test]
async fn a_list_that_lost_its_index_keeps_its_rows_and_labels() {
    use commonfabric_core_exec::{
        Datum, Value,
        space_instance::{PrincipalId, Session, SpaceInstance},
    };
    use commonfabric_core_kernel::LabelDictionary;
    use commonfabric_core_server::protocol::{Outcome, ServerMessage};
    use futures_util::SinkExt;
    use tokio_tungstenite::tungstenite::Message;

    const LINES: &str = r#"
import {handler, listWithSkip, pattern, UI, type AllowListingSkip, type Confidential, type CurrentPrincipal, type Default, type PatternState} from "@commonfabric/pattern-language";
type Own=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface Line { text:string; group:string; rank:number }
interface State { lines:AllowListingSkip<Confidential<Default<Line[], []>,Own>> }
const add=handler<{by:Confidential<string,Own>},State>(({by},s)=>{
  for (const text of ["one","two","three","four"])
    s.lines.push({text:`${text} ${by}`, group:text==="four"?"b":"a", rank:text==="three"?3:2});
});
export const Page=pattern((s:PatternState<State>)=>({
  add:add(s),
  top:s.linesSELECT.slice(0,2).map(line=>({text:line.text})),
  all:s.linesSELECT.map(line=>({text:line.text})),
  best:s.linesSELECT.at(0)?.text??"nothing",
  empty:s.linesSELECT.length===0,
  [UI]:<ul>{listWithSkip(s.lines)SELECT.slice(0,2).map(line=><li>{line.text}</li>)}</ul>
}));
"#;
    let indexed = r#".filter(line=>line.group==="a").toSorted((a,b)=>b.rank-a.rank)"#;
    let other = r#".filter(line=>line.text==="a").toSorted((a,b)=>a.rank-b.rank)"#;
    let compiled = compile(&LINES.replace("SELECT", indexed));
    let lock = &compiled.updated_lock;
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let add = &plan.handlers[&HandlerId(lock.handlers.active["entry#add"])];
    let TypeDef::Row { fields } = &plan.types[add.argument_row_type.0 as usize] else {
        panic!("expected an event row")
    };
    let by_field = fields.keys().next().unwrap().0;
    for later in ["", other] {
        let data = tempfile::tempdir().unwrap();
        let dir = data.path();
        installed::synthetic(dir, 7, &fixture::fixture());
        installed::writer(dir, 7, 2);
        let mut store = Store::open(installed::path(dir, 7)).unwrap();
        store.install_plan(&plan).unwrap();
        let mut space = SpaceInstance::open(store, false).unwrap();
        let owner = PrincipalId(installed::id(1));
        let session = Session {
            principal: owner,
            session_signing_key: owner.0,
            acts_for: false,
        };
        let [empty, first, second, both] = [8, 9, 10, 11].map(|now| {
            let lineage = plan.header.lineage;
            let made = space.instantiate(session, lineage, &Default::default(), false, now);
            *made.unwrap().instance_id.as_bytes()
        });
        drop(space);

        let (addr, stop, task) = installed::serve(dir).await;
        let mut alone = vec![];
        for (nonce, (author, instance)) in [(1, first), (2, second), (1, both), (2, both)]
            .into_iter()
            .enumerate()
        {
            let mut tab = socket::authenticate(addr, 7, author).await;
            tab.instance = instance;
            let mut event = socket::browser_event(&tab, 7, hash, &[50 + nonce as u8; 32]);
            event.handler = HandlerId(lock.handlers.active["entry#add"]);
            let by = Datum::new(Value::Text("me".into()), LabelDictionary::new().public());
            event.arguments = [(by_field, by)].into();
            let event = commonfabric_core_abi::Core::encode_event(&event).unwrap();
            tab.send(Message::Binary(event.into())).await.unwrap();
            let outcome = loop {
                if let ServerMessage::Frame(frame) = socket::receive(&mut tab).await
                    && let Some(outcome) = frame.outcomes.into_iter().next()
                {
                    break outcome.kind;
                }
            };
            assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
            if nonce == 0 {
                alone = replies(addr, first, lock).await;
            }
        }
        let mut before = vec![];
        for instance in [empty, first, second, both] {
            before.push(replies(addr, instance, lock).await);
        }
        for (alone, reply) in alone.iter().zip(&before[1]) {
            assert!(alone == reply, "Other instances changed {}", reply.0);
        }
        // The second author may not read the lines of the first.
        let shown = before[1].iter().filter(|(_, reply)| {
            let rows = reply.as_ref().map_or(&[][..], |shown| &shown.rows);
            ["one", "two", "three"].iter().any(|line| {
                let line: Vec<u8> = line.encode_utf16().flat_map(u16::to_le_bytes).collect();
                rows.windows(line.len()).any(|bytes| bytes == line)
            })
        });
        let shown: Vec<_> = shown.map(|(name, _)| name.as_str()).collect();
        assert_eq!(
            shown,
            ["top for 1", "all for 1", "best for 1", "[UI] for 1"]
        );
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();

        let next = compile_later(&LINES.replace("SELECT", later), Some(lock.clone()));
        let (next, installed) = decode_hashed_executable(&next.plan_bytes).unwrap();
        let mut store = Store::open(installed::path(dir, 7)).unwrap();
        store
            .install_plan_with_visibility(&next, |_, _, row| Ok(row.labels.existence))
            .unwrap();
        assert_eq!(
            store.active_plan(plan.header.lineage).unwrap(),
            Some(installed)
        );
        drop(store);
        let (addr, stop, task) = installed::serve(dir).await;
        for (instance, before) in [empty, first, second, both].into_iter().zip(before) {
            let after = replies(addr, instance, lock).await;
            for ((name, before), (_, after)) in before.into_iter().zip(after) {
                assert_eq!(before, after, "{name}, later {later:?}");
            }
        }
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
    }
}
