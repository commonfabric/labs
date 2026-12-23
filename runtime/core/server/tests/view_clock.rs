//! A view that reads a time period changes at the end of the period with no
//! write (T-VIEW-20). These tests follow the host's clock.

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
use commonfabric_core_server::{
    auth::hex,
    exec_core::Bootstrap,
    http::PlanAssets,
    protocol::{
        ClientMessage, FirstMessage, Outcome, Positions, ServerMessage, SubscribeMessage,
        ViewWindow,
    },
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

async fn subscribe(socket: &mut Socket, sub_id: u32, view: u32, positions: Option<Positions>) {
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
        held_plan_hashes: vec![],
        positions,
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
        let title = "Water the ferns".encode_utf16();
        let title: Vec<_> = title.flat_map(u16::to_le_bytes).collect();
        let mut bytes = frame.deltas.iter().map(|delta| &delta.delta);
        assert!(bytes.any(|bytes| bytes.windows(title.len()).any(|part| part == title)));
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

/// Opens the page and returns its first release.
async fn first(
    socket: &mut Socket,
    lock: &PlanLock,
    positions: Option<Positions>,
) -> ServerMessage {
    let page = lock.views.active["entry#Clock.[UI]"];
    subscribe(socket, 1, page, positions).await;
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
/// the period is long. Returns the reply and the end of the period, or nothing
/// if the period ended while the page was open.
async fn reconnect(seconds: u64) -> Option<(ServerMessage, u64)> {
    let dir = tempfile::tempdir().unwrap();
    let (lock, hash, ends) = install(dir.path(), &[("main.tsx", SOURCE)], &[seconds]);
    let (addr, stop, task) = installed::serve(dir.path()).await;
    let mut writer = open(addr, hash, 2, browser()).await;
    page(&mut writer, &lock).await;
    invoke(&mut writer, &lock, hash, "entry#add", 1).await;
    let mut reader = open(addr, hash, 1, browser()).await;
    let held = page(&mut reader, &lock).await;
    drop(reader);
    if shows(ends[0], &held.rows, &[]) {
        return None;
    }
    if seconds != LONG {
        next_periods(&mut writer, vec![ends[0]]).await;
    }
    // The first write leaves the positions of the closed page as they are. The
    // second moves the space past them.
    invoke(&mut writer, &lock, hash, "entry#keep", 2).await;
    invoke(&mut writer, &lock, hash, "entry#add", 3).await;

    let mut reader = open(addr, hash, 1, browser()).await;
    let reply = first(&mut reader, &lock, Some(held.positions)).await;
    drop((reader, writer));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    Some((reply, ends[0]))
}

#[tokio::test]
async fn a_page_that_reconnects_after_the_end_of_a_period_shows_the_new_one() {
    let (reply, end) = in_time(reconnect).await;
    let ServerMessage::First(page) = reply else {
        panic!("Expected the whole page: {reply:?}")
    };
    assert!(shows(end, &page.rows, &[]));
}

#[tokio::test]
async fn a_page_that_reconnects_within_a_period_receives_the_changes() {
    let (reply, _) = reconnect(LONG).await.unwrap();
    assert!(matches!(reply, ServerMessage::Frame(_)), "{reply:?}");
}
