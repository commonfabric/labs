//! A view that reads a time period changes at the end of the period, and a row
//! leaves its views when it expires, both with no write (T-VIEW-20). These tests
//! follow the host's clock.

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

use commonfabric_core_abi::{
    Core,
    session::{ClientKind, CoreSupport},
};
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::{
    auth::{did, hex},
    exec_core::Bootstrap,
    http::PlanAssets,
    protocol::{
        ClientMessage, FirstMessage, Outcome, Positions, ServerMessage, SubscribeMessage,
        ViewWindow,
    },
};
use commonfabric_core_store::{
    TimestampSecs,
    binding::{Row, RowLabels, Store},
    labels::LabelStore,
    schema::{RelationKey, Value},
};
use futures_util::SinkExt;
use socket::Socket;
use std::{
    fs,
    net::SocketAddr,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

const SPACE: u8 = 1;

/// The seconds from the installation of a plan to the end of the period, for
/// each attempt of a test. A test that waits for the next day would not end, so
/// the plan reads a time bucket in place of the date. The bucket starts at time
/// zero and ends within the test. A slow host can reach the end before the page
/// is open. The next attempt has more time.
const ATTEMPTS: [u64; 3] = [5, 20, 80];

/// The seconds to the end of a period that does not end while a test runs.
const LONG: u64 = 1_000_000_000;

/// The `day` export and the page read the current period. The server evaluates
/// the page, because its links need a check. The state holds only lists, because
/// a page of this kind that reads a single stored value always gets its whole
/// window again. The `keep` handler writes only to the partition of its user.
const SOURCE: &str = r#"
import {handler, pattern, UI, type Default, type PatternState, type PerUser} from "@commonfabric/pattern-language";
type Link={url:string};
type State={links:Default<Link[],[]>; kept:PerUser<Default<Link[],[]>>};
const add=handler<void,State>((_,s)=>{s.links.push({url:"https://example.com/"});});
const keep=handler<void,State>((_,s)=>{s.kept.push({url:"https://example.com/"});});
export const Clock=pattern((s:PatternState<State>,{utcDay})=>({
    day:utcDay, size:s.links.length, add:add(s), keep:keep(s),
    [UI]:<div><i>{utcDay}</i>{s.links.map((link)=><a href={link.url}>Link</a>)}</div>
}));
"#;

/// A page and an export that show the number of links, and read no period.
const LINKS: &str = r#"
import {pattern, UI, type Default, type PatternState} from "@commonfabric/pattern-language";
export const Clock=pattern((s:PatternState<{links:Default<{url:string}[],[]>}>)=>({
    size:`${s.links.length} links`,
    [UI]:<div><i>{`${s.links.length} links`}</i>{s.links.map((link)=><a href={link.url}>Link</a>)}</div>
}));
"#;

/// A page that passes its links to a child pattern, which shows them.
const LINKS_PARENT: &str = r#"
import {pattern, UI, type Default, type PatternState} from "@commonfabric/pattern-language";
import {Links, type Link} from "./links.tsx";
export const Clock=pattern((s:PatternState<{links:Default<Link[],[]>}>)=>({
    [UI]:<section><Links links={s.links}/></section>
}));
"#;
const LINKS_CHILD: &str = r#"
import {pattern, UI, type PatternState} from "@commonfabric/pattern-language";
export interface Link {url:string}
export const Links=pattern((s:PatternState<{links:Link[]}>)=>({
    [UI]:<div><i>{`${s.links.length} links`}</i>{s.links.map((link)=><a href={link.url}>Link</a>)}</div>
}));
"#;

/// A page that reads no period itself, with two child patterns that show one
/// each.
const PARENT: &str = r#"
import {pattern, UI, type Default, type PatternState} from "@commonfabric/pattern-language";
import {Day} from "./day.tsx";
import {Night} from "./night.tsx";
type State={page:Default<string,"https://example.com/">};
export const Clock=pattern((s:PatternState<State>)=>({
    [UI]:<section><Day page={s.page}/><Night page={s.page}/></section>
}));
"#;
const DAY: &str = r#"
import {pattern, UI, type PatternState} from "@commonfabric/pattern-language";
export const Day=pattern((s:PatternState<{page:string}>,{utcDay})=>({[UI]:<a href={s.page}>{utcDay}</a>}));
"#;

/// Puts a bucket of `period` seconds in place of the date.
fn replace_date(plan: &mut ExecutablePlan, period: u64) {
    for ty in plan.types.iter_mut() {
        if matches!(ty, TypeDef::Date) {
            *ty = TypeDef::Time;
        }
    }
    let bucket = |inputs: &mut PlanKeys<ViewInput>| {
        if inputs.remove(&ViewInput::CurrentDate) {
            inputs.insert(ViewInput::TimeBucket { seconds: period });
        }
    };
    let mut parameters = vec![];
    for query in plan.queries.values_mut() {
        bucket(&mut query.inputs);
        parameters.push(&mut query.parameters);
    }
    for export in plan.interface.queries.values_mut() {
        parameters.push(&mut export.parameters);
    }
    for parameter in parameters.into_iter().flatten() {
        if matches!(parameter.source, ParameterSource::CurrentDate) {
            parameter.source = ParameterSource::TimeBucket { seconds: period };
        }
    }
    for view in plan.views.values_mut() {
        bucket(&mut view.inputs);
    }
}

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    now.as_secs()
}

/// Installs the pattern in `modules` for two users. Each entry of `seconds` is
/// the time to the end of a period. Returns these ends. The plan of the page
/// reads the first period, and the child patterns read one each.
fn install(
    root: &Path,
    modules: &[(&str, &str)],
    seconds: &[u64],
) -> (PlanLock, PlanHash, Vec<u64>) {
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: modules
            .iter()
            .map(|&(name, code)| (name.into(), code.into()))
            .collect(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let compiled = match compile_in_process(&request) {
        CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } => compiled,
        CompileResponse::Rejected(errors) => panic!("{errors:?}"),
        _ => panic!("Missing plan"),
    };
    let write = |plan: &ExecutablePlan| {
        let hash = executable_hash(plan).unwrap();
        let path = root.join(format!("{}.plan", hex(&hash.0)));
        fs::write(path, encode_executable(plan).unwrap()).unwrap();
        hash
    };
    let start = now();
    let ends: Vec<_> = seconds.iter().map(|seconds| start + seconds).collect();
    let mut plan = decode_executable(&compiled.plan_bytes).unwrap();
    replace_date(&mut plan, ends[0]);
    let mut children = vec![];
    for (link, &end) in compiled.links.iter().zip(ends.iter().cycle()) {
        let mut child = decode_executable(&link.plan_bytes).unwrap();
        replace_date(&mut child, end);
        let hash = write(&child);
        for site in plan.sub_plans.values_mut() {
            if matches!(site.target, SubPlanTarget::Plan { hash } if hash.0 == link.plan_hash) {
                site.target = SubPlanTarget::Plan { hash };
            }
        }
        children.push(hash);
    }
    let hash = write(&plan);
    installed::seed(
        root,
        SPACE,
        &plan,
        PlanAssets::catalog(root, hash, &children).unwrap(),
        &[1, 2],
        Bootstrap {
            inputs: bundle::singleton_inputs(&compiled.updated_lock),
            ..Default::default()
        },
    );
    (compiled.updated_lock, hash, ends)
}

/// The link that expires.
const SOON: &str = "https://example.com/soon";

/// Stores two links. `SOON` expires after the second `end`, and only user 3 can
/// read it if it is `private`. A pattern cannot declare an expiry, so the test
/// writes the rows itself.
fn store_links(root: &Path, lock: &PlanLock, hash: PlanHash, end: u64, private: bool) {
    let plan = fs::read(root.join(format!("{}.plan", hex(&hash.0)))).unwrap();
    let relation = lock.relations.active["entry#Clock.links"];
    let key = RelationKey {
        lineage: decode_executable(&plan).unwrap().header.lineage,
        relation: RelationId(relation),
    };
    let url = FieldId(lock.fields[&relation].active["url"]);
    let mut store = Store::open(installed::path(root, SPACE)).unwrap();
    let indexes = store.indexes(key).unwrap();
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |write| {
            let mut reader = Label::default();
            if private {
                let user = Atom::User(did(&installed::id(3)));
                reader.confidentiality.push(vec![user]);
            }
            let reader = write.intern_class(reader)?;
            for (n, link, expiry, existence) in [
                (1, "https://example.com/", None, 0),
                (2, SOON, Some(TimestampSecs(end as i64)), reader),
            ] {
                let row = Row {
                    id: [n; 32],
                    partition: 0,
                    owner: installed::id(1),
                    issuer: None,
                    labels: RowLabels {
                        existence,
                        ..Default::default()
                    },
                    expiry,
                    version: 0,
                    occurrence: Some(u64::from(n).to_be_bytes().to_vec()),
                    fields: [(url.0, Value::text(&Text::from(link)))].into(),
                    field_labels: Default::default(),
                    reference_labels: Default::default(),
                    visibility: indexes.iter().map(|&index| (index, existence)).collect(),
                };
                write.upsert_row(key, &row)?;
            }
            Ok(())
        })
        .unwrap();
    store.park().unwrap();
}

/// Whether a message shows `text`.
fn has_text(text: &str, projection: &[u8], identifiers: &[u8]) -> bool {
    let encoded: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [projection, identifiers]
        .iter()
        .any(|bytes| bytes.windows(encoded.len()).any(|part| part == encoded))
}

/// Whether a message shows the period that starts at `start`. The values of a
/// child pattern are in the `identifiers`.
fn shows(start: u64, projection: &[u8], identifiers: &[u8]) -> bool {
    let encoded = (start as f64).to_bits().to_le_bytes();
    [projection, identifiers]
        .iter()
        .any(|bytes| bytes.windows(encoded.len()).any(|part| part == encoded))
}

async fn send(socket: &mut Socket, message: Vec<u8>) {
    socket.send(Message::Binary(message.into())).await.unwrap();
}

/// Subscribes to a view. With `held`, a page continues the view that it got at
/// these positions under this plan.
async fn subscribe(
    socket: &mut Socket,
    sub_id: u32,
    view: u32,
    held: Option<(Positions, PlanHash)>,
) {
    let request = ClientMessage::Subscribe(SubscribeMessage {
        sub_id,
        request_id: 42,
        space: installed::id(SPACE).to_vec(),
        instance: socket.instance.to_vec(),
        view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 1,
        },
        held_plan_hashes: held.iter().map(|(_, plan)| plan.0).collect(),
        positions: held.map(|(positions, _)| positions),
        include_changes: false,
        session_values: vec![],
    });
    send(socket, request.encode().unwrap()).await;
}

async fn receive(socket: &mut Socket) -> ServerMessage {
    receive_after(socket, now()).await
}

/// Receives the next message. It can arrive up to 30 seconds after `time`.
async fn receive_after(socket: &mut Socket, time: u64) -> ServerMessage {
    let wait = Duration::from_secs((time + 30).saturating_sub(now()));
    timeout(wait, socket::receive(socket))
        .await
        .expect("a message with no write")
}

/// Waits until updates have shown each of the periods that start at `starts`. A
/// slow host can show several in one update.
async fn next_periods(socket: &mut Socket, mut starts: Vec<u64>) {
    while let Some(&last) = starts.last() {
        let ServerMessage::Frame(frame) = receive_after(socket, last).await else {
            panic!("Expected an update")
        };
        // A view that does not read the clock has nothing to send.
        let [delta] = &frame.deltas[..] else {
            panic!("{:?}", frame.deltas)
        };
        assert_eq!(delta.sub_id, 1);
        starts.retain(|&start| !shows(start, &delta.delta, &frame.dictionaries.identifiers));
    }
}

async fn open(addr: SocketAddr, hash: PlanHash, user: u8, kind: ClientKind) -> Socket {
    let instance = socket::bootstrap(addr, "", Some(hash)).await;
    let (mut socket, _) = socket::open_kind(format!("ws://{addr}/ws"), user, kind).await;
    socket.instance = instance;
    socket
}

fn browser() -> ClientKind {
    ClientKind::Engine(CoreSupport {
        formats: vec![1],
        profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
    })
}

/// Runs `test` until it is in time. It gets the seconds to the end of its period
/// and returns nothing if the period ended too early.
async fn in_time<T, F: Future<Output = Option<T>>>(test: impl Fn(u64) -> F) -> T {
    for seconds in ATTEMPTS {
        if let Some(result) = test(seconds).await {
            return result;
        }
    }
    panic!("The period ended before the page was open")
}

/// Checks that the first of `views` shows each of the next `periods` with no
/// write.
async fn follows_the_clock(
    kind: ClientKind,
    modules: &[(&str, &str)],
    views: &[&str],
    periods: u64,
) {
    in_time(|seconds| {
        let kind = kind.clone();
        async move {
            let dir = tempfile::tempdir().unwrap();
            let seconds: Vec<_> = (0..periods).map(|n| seconds + 2 * n).collect();
            let (lock, hash, ends) = install(dir.path(), modules, &seconds);
            let (addr, stop, task) = installed::serve(dir.path()).await;
            let mut socket = open(addr, hash, 1, kind).await;
            for (sub_id, name) in (1..).zip(views) {
                subscribe(&mut socket, sub_id, lock.views.active[*name], None).await;
                let ServerMessage::First(first) = receive(&mut socket).await else {
                    return None;
                };
                let shown = |&end| shows(end, &first.rows, &first.dictionaries.identifiers);
                if ends.iter().any(shown) {
                    return None;
                }
            }
            next_periods(&mut socket, ends).await;
            socket.close(None).await.unwrap();
            stop.send(()).unwrap();
            task.await.unwrap().unwrap();
            Some(())
        }
    })
    .await
}

#[tokio::test]
async fn an_open_page_follows_the_clock_with_no_write() {
    let modules = [("main.tsx", SOURCE)];
    follows_the_clock(browser(), &modules, &["entry#Clock.[UI]"], 1).await;
}

#[tokio::test]
async fn a_subscribed_export_follows_the_clock_with_no_write() {
    let views = ["entry#Clock.day", "entry#Clock.size"];
    follows_the_clock(ClientKind::Row, &[("main.tsx", SOURCE)], &views, 1).await;
}

/// The browser evaluates the page and selects the branch. Only the server has
/// the rows of the list, and it leaves them out while the branch is hidden.
#[tokio::test]
async fn a_list_that_only_the_next_period_shows_arrives_with_no_write() {
    let source = r#"
import {handler, pattern, UI, type Default, type PatternState} from "@commonfabric/pattern-language";
type State={items:Default<{title:string}[],[]>};
const add=handler<void,State>((_,s)=>{s.items.push({title:"Water the ferns"});});
export const Clock=pattern((s:PatternState<State>,{utcDay})=>({
    add:add(s),
    [UI]:<div>{utcDay > 0 ? <ul>{s.items.map((item)=><li>{item.title}</li>)}</ul> : <p>Rest</p>}</div>
}));
"#;
    in_time(|seconds| async move {
        let dir = tempfile::tempdir().unwrap();
        let (lock, hash, ends) = install(dir.path(), &[("main.tsx", source)], &[seconds]);
        let (addr, stop, task) = installed::serve(dir.path()).await;
        let mut socket = open(addr, hash, 1, browser()).await;
        page(&mut socket, &lock).await;
        invoke(&mut socket, &lock, hash, "entry#add", 1).await;
        if now() >= ends[0] {
            return None;
        }
        let ServerMessage::Frame(frame) = receive_after(&mut socket, ends[0]).await else {
            panic!("Expected an update")
        };
        let mut deltas = frame.deltas.iter();
        assert!(deltas.any(|delta| has_text("Water the ferns", &delta.delta, &[])));
        assert!(now() >= ends[0]);
        socket.close(None).await.unwrap();
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        Some(())
    })
    .await
}

#[tokio::test]
async fn an_open_page_follows_the_clock_of_each_child_pattern() {
    let night = DAY.replace("Day=", "Night=");
    let modules = [
        ("main.tsx", PARENT),
        ("day.tsx", DAY),
        ("night.tsx", &night),
    ];
    // The end of the first period sets the timer for the end of the second.
    follows_the_clock(browser(), &modules, &["entry#Clock.[UI]"], 2).await;
}

/// Checks that the row that expires leaves `view` with no write.
async fn loses_the_expired_row(kind: ClientKind, modules: &[(&str, &str)], view: &str) {
    in_time(|seconds| {
        let kind = kind.clone();
        async move {
            let dir = tempfile::tempdir().unwrap();
            let (lock, hash, ends) = install(dir.path(), modules, &[seconds]);
            store_links(dir.path(), &lock, hash, ends[0], false);
            let (addr, stop, task) = installed::serve(dir.path()).await;
            let mut socket = open(addr, hash, 1, kind).await;
            subscribe(&mut socket, 1, lock.views.active[view], None).await;
            let ServerMessage::First(first) = receive(&mut socket).await else {
                panic!("Expected the first release")
            };
            // The last valid second of the row is `ends[0]`.
            if now() > ends[0] {
                return None;
            }
            assert!(has_text(
                "2 links",
                &first.rows,
                &first.dictionaries.identifiers
            ));
            let ServerMessage::Frame(frame) = receive_after(&mut socket, ends[0]).await else {
                panic!("Expected an update")
            };
            assert!(now() > ends[0]);
            let identifiers = &frame.dictionaries.identifiers;
            let mut deltas = frame.deltas.iter();
            assert!(deltas.any(|delta| has_text("1 links", &delta.delta, identifiers)));
            socket.close(None).await.unwrap();
            stop.send(()).unwrap();
            task.await.unwrap().unwrap();
            Some(())
        }
    })
    .await
}

#[tokio::test]
async fn an_expired_row_leaves_an_open_page_with_no_write() {
    loses_the_expired_row(browser(), &[("main.tsx", LINKS)], "entry#Clock.[UI]").await;
}

#[tokio::test]
async fn an_expired_row_leaves_a_subscribed_export_with_no_write() {
    loses_the_expired_row(ClientKind::Row, &[("main.tsx", LINKS)], "entry#Clock.size").await;
}

#[tokio::test]
async fn an_expired_row_leaves_a_child_pattern_with_no_write() {
    let modules = [("main.tsx", LINKS_PARENT), ("links.tsx", LINKS_CHILD)];
    loses_the_expired_row(browser(), &modules, "entry#Clock.[UI]").await;
}

/// Opens the page and returns its first release.
async fn first(
    socket: &mut Socket,
    lock: &PlanLock,
    held: Option<(Positions, PlanHash)>,
) -> ServerMessage {
    let page = lock.views.active["entry#Clock.[UI]"];
    subscribe(socket, 1, page, held).await;
    receive(socket).await
}

/// Opens the page anew and returns its whole window.
async fn page(socket: &mut Socket, lock: &PlanLock) -> FirstMessage {
    match first(socket, lock, None).await {
        ServerMessage::First(page) => page,
        other => panic!("{other:?}"),
    }
}

/// Invokes `handler` from the open page and waits until it is committed.
async fn invoke(socket: &mut Socket, lock: &PlanLock, hash: PlanHash, handler: &str, id: u8) {
    let mut event = socket::browser_event(socket, SPACE, hash, &[id; 32]);
    event.handler = HandlerId(lock.handlers.active[handler]);
    event.arguments.clear();
    send(socket, Core::encode_event(&event).unwrap()).await;
    loop {
        let ServerMessage::Frame(frame) = receive(socket).await else {
            panic!("Expected the outcome")
        };
        if let Some(outcome) = frame.outcomes.first() {
            assert!(
                matches!(outcome.kind, Outcome::Committed { .. }),
                "{outcome:?}"
            );
            break;
        }
    }
}

/// Closes a page, lets another user write, and opens the page again at the
/// positions that it held. The write comes after the end of the period, unless
/// the period is long. If the `source` reads no period, a link expires at that
/// time, which is `private` to a third user or public. Returns the reply and the
/// end of the period, or nothing if the period ended while the page was open.
async fn reconnect(source: &str, seconds: u64, private: bool) -> Option<(ServerMessage, u64)> {
    let dir = tempfile::tempdir().unwrap();
    let (lock, hash, ends) = install(dir.path(), &[("main.tsx", source)], &[seconds]);
    let period = source.contains("utcDay");
    if !period {
        store_links(dir.path(), &lock, hash, ends[0], private);
    }
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let mut writer = open(addr, hash, 2, browser()).await;
    page(&mut writer, &lock).await;
    invoke(&mut writer, &lock, hash, "entry#add", 1).await;
    let mut reader = open(addr, hash, 1, browser()).await;
    let held = page(&mut reader, &lock).await;
    drop(reader);
    if now() >= ends[0] {
        return None;
    }
    if seconds != LONG {
        if period {
            next_periods(&mut writer, vec![ends[0]]).await;
        } else {
            // A reader of a private link gets no update to wait for.
            tokio::time::sleep(Duration::from_secs(1 + ends[0] - now())).await;
        }
    }
    // The first write leaves the positions of the closed page as they are. The
    // second moves the space past them.
    invoke(&mut writer, &lock, hash, "entry#keep", 2).await;
    invoke(&mut writer, &lock, hash, "entry#add", 3).await;

    let mut reader = open(addr, hash, 1, browser()).await;
    let reply = first(&mut reader, &lock, Some((held.positions, hash))).await;
    drop((reader, writer));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    Some((reply, ends[0]))
}

/// The page of `SOURCE` with the number of links in place of the period.
fn counted_links() -> String {
    SOURCE
        .replace(",{utcDay}", "")
        .replace("day:utcDay, ", "")
        .replace("{utcDay}", "{`${s.links.length} links`}")
}

#[tokio::test]
async fn a_page_that_reconnects_after_the_end_of_a_period_shows_the_new_one() {
    let (reply, end) = in_time(|seconds| reconnect(SOURCE, seconds, false)).await;
    let ServerMessage::First(page) = reply else {
        panic!("Expected the whole page: {reply:?}")
    };
    assert!(shows(end, &page.rows, &[]));
}

#[tokio::test]
async fn a_page_that_reconnects_after_a_row_expired_shows_the_rest() {
    let source = counted_links();
    let (reply, _) = in_time(|seconds| reconnect(&source, seconds, false)).await;
    let ServerMessage::First(page) = reply else {
        panic!("Expected the whole page: {reply:?}")
    };
    // One link was there before, and the other user added two.
    assert!(has_text("3 links", &page.rows, &[]));
}

// The reply must not tell the reader that a row that they cannot read expired.
#[tokio::test]
async fn a_page_that_reconnects_after_a_withheld_row_expired_receives_the_changes() {
    let source = counted_links()
        .replace("{handler,", "{handler, listWithSkip,")
        .replace("type Default,", "type AllowListingSkip, type Default,")
        .replace(
            "{links:Default<Link[],[]>;",
            "{links:AllowListingSkip<Default<Link[],[]>>;",
        )
        .replace("size:s.links.length, ", "")
        .replace("<i>{`${s.links.length} links`}</i>", "")
        .replace("s.links.map(", "listWithSkip(s.links).map(");
    let (reply, _) = in_time(|seconds| reconnect(&source, seconds, true)).await;
    assert!(matches!(reply, ServerMessage::Frame(_)), "{reply:?}");
}

#[tokio::test]
async fn a_page_that_reconnects_within_a_period_receives_the_changes() {
    for source in [SOURCE, &counted_links()] {
        let (reply, _) = reconnect(source, LONG, false).await.unwrap();
        assert!(matches!(reply, ServerMessage::Frame(_)), "{reply:?}");
    }
}
