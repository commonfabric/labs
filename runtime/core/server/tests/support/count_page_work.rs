//! Counts the work of a change for the open pages. For the measuring branch only.

use super::{refused_plans::Desk, *};
use commonfabric_core_abi::collaborative::{Action, Delivery, Editor, Request, Selection, Update};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_ir::plan::decode_hashed_executable;
use commonfabric_core_store::measure;
use std::time::Duration;

/// A page with a list, a count, and parts that differ between the measured pages.
const LIST: &str = r#"
import {pattern,handler,once,fetchJson,UI,type PatternState,type Default,type PerUser,type PerSession,type Text} from "@commonfabric/pattern-language";
type Row = {title:string; marks:Default<number,0>ROW};
type State = {rows:Default<Row[],[]>; other:Default<{name:string}[],[]>; hits:Default<number,0>; mine:PerUser<Default<number,0>>; noted:Default<number,0>STATE};
const ten = handler<void,State>((_,s)=>{for(let n=0;n<10;n+=1) s.rows.push({title:`row ${n}`});});
const hundred = handler<void,State>((_,s)=>{for(let n=0;n<100;n+=1) s.rows.push({title:`row ${n}`});});
const hit = handler<void,State>((_,s)=>{s.hits+=1;});
const own = handler<void,State>((_,s)=>{s.mine+=1;});
const mark = handler<void,State>((_,s)=>{for(const row of s.rows.slice(0,1)) {row.marks+=1; MARK}});
const drop = handler<void,State>((_,s)=>{for(const row of s.rows.slice(0,1)) s.rows.remove(row);});
const note = handler<{text:string},State>((_,s)=>{s.noted+=1;});
HANDLERS
export const Page = pattern((s:PatternState<State>)=>{
    const send = note(s);
    SETUP
    return {
        ten:ten(s), hundred:hundred(s), hit:hit(s), own:own(s), mark:mark(s), drop:drop(s), send, VERBS
        [UI]:<main>
            <p>{s.hits} {s.mine} {s.noted}</p>
            <p>{s.rows.filter(row=>row.marks>1).length}</p>
            <ul>{s.rows.map(row=><li>{row.title} {row.marks} SHOWN</li>)}</ul>
            <ol>{s.rows.filter(row=>row.marks>0).map(row=><li>{row.title}</li>)}</ol>
            <ol>{s.other.map(row=><li>{row.name}</li>)}</ol>
            CONTENT
        </main>
    };
});
"#;

/// The replacements in `LIST` that make one page.
type Parts = &'static [(&'static str, &'static str)];

fn page(parts: Parts) -> String {
    let mut source = LIST.to_owned();
    for (name, text) in parts {
        source = source.replace(name, text);
    }
    for name in [
        "ROW", "STATE", "MARK", "HANDLERS", "SETUP", "VERBS", "SHOWN", "CONTENT",
    ] {
        source = source.replace(name, "");
    }
    source
}

/// The counters belong to the process.
fn alone() -> bool {
    const CHILD: &str = "CF_COUNT_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let thread = std::thread::current();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", thread.name().unwrap(), "--nocapture"])
        .env(CHILD, "1")
        .status()
        .unwrap();
    assert!(status.success());
    false
}

/// Waits until the server has done nothing more for a while.
async fn settle() {
    let (mut last, mut quiet) = (measure::total(), 0);
    while quiet < 6 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let now = measure::total();
        quiet = if now == last { quiet + 1 } else { 0 };
        last = now;
    }
}

struct Bench {
    desk: Desk,
    app: Space,
    view: u32,
    lock: commonfabric_core_compiler::PlanLock,
    sent: u32,
}

impl Bench {
    async fn new(source: &str) -> Self {
        let (mut desk, _) = Desk::rooted(super::refused_plans::PAGE).await;
        let n = desk.next();
        let everyone = SpaceVerb::Grant(Subject::Everyone, Role::Reader);
        commit(&mut desk.owner, desk.space, n, everyone).await;
        let n = desk.next();
        let lock = super::instance_bindings::pattern(&mut desk.owner, desk.space, source, n).await;
        let n = desk.next();
        let app =
            super::instance_bindings::instance(&mut desk.owner, desk.space, &lock, n, &[]).await;
        let view = lock.views.active["entry#Page.[UI]"];
        Self {
            desk,
            app,
            view,
            lock,
            sent: 0,
        }
    }

    async fn tab(&self, person: u8) -> Socket {
        let url = format!("ws://{}/ws", self.desk.server.addr);
        let mut tab = socket::authenticate_url(url, person).await;
        let reply = exchange(&mut tab, subscription(self.app.0, self.app.1, self.view)).await;
        let reply = ServerMessage::decode(&reply).unwrap();
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
        tab
    }

    /// Sends one event of person 1 from a tab, or from a connection without a page.
    /// Returns the time until its answer.
    async fn send(&mut self, tab: Option<&mut Socket>, verb: &str) -> Duration {
        let mut event = unit_event(&mut self.desk.owner, self.app, verb, 0).await;
        self.sent += 1;
        event.client_event_id = self.sent.to_le_bytes().repeat(8);
        let tab = tab.unwrap_or(&mut self.desk.owner);
        loop {
            event.created_at_ms = now() as f64;
            let bytes = ClientMessage::Event(event.clone()).encode().unwrap();
            let start = std::time::Instant::now();
            tab.send(Message::Binary(bytes.into())).await.unwrap();
            let kind = 'reply: loop {
                let message = ServerMessage::decode(&receive(tab).await).unwrap();
                let ServerMessage::Frame(frame) = message else {
                    continue;
                };
                for outcome in frame.outcomes {
                    if outcome.client_event_id == event.client_event_id {
                        break 'reply outcome.kind;
                    }
                }
            };
            if let Outcome::Busy { retry_after_ms } = kind {
                tokio::time::sleep(Duration::from_millis(retry_after_ms.into())).await;
                continue;
            }
            let refused = super::cross_space_verbs::refused(&kind);
            assert!(refused.is_none(), "{verb}: {kind:?}");
            return start.elapsed();
        }
    }

    /// Opens the page of `source` for `count` people who join its first editor.
    async fn editors(&mut self, source: &str, count: u8) -> (Editor, Vec<Socket>) {
        let CompileResponse::Analyzed {
            executable: Some(executable),
            ..
        } = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.to_owned())].into(),
            lock: Some(self.lock.clone()),
            edits: Default::default(),
            lock_mode: LockMode::Update,
            limits: Default::default(),
        })
        else {
            panic!("Expected an executable")
        };
        let (plan, _) = decode_hashed_executable(&executable.plan_bytes).unwrap();
        let (&view, holes) = plan.interface.text_editors.first_key_value().unwrap();
        let hole = holes.first_key_value().unwrap().0.0;
        let editor = Editor {
            sub_id: self.view,
            view: view.0,
            hole,
        };
        let mut tabs = Vec::new();
        for n in 0..count {
            let writer = SpaceVerb::Grant(person(20 + n), Role::Writer);
            let nonce = self.desk.next();
            commit(&mut self.desk.owner, self.desk.space, nonce, writer).await;
            let mut tab = self.tab(20 + n).await;
            for action in [Action::Snapshot, Action::Join] {
                let bytes = Request { editor, action }.encode().unwrap();
                tab.send(Message::Binary(bytes.into())).await.unwrap();
            }
            settle().await;
            loop {
                let bytes = receive(&mut tab).await;
                let update = Delivery::decode(&bytes).map(|delivery| delivery.update);
                if let Some(Update::Presence { admitted, .. }) = update {
                    assert!(admitted);
                    break;
                }
                assert!(!matches!(update, Some(Update::Closed)), "{update:?}");
            }
            tabs.push(tab);
        }
        (editor, tabs)
    }

    async fn fill(&mut self, rows: u32) {
        let (verb, times) = match rows {
            10 => ("ten", 1),
            _ => ("hundred", rows / 100),
        };
        for _ in 0..times {
            self.send(None, verb).await;
            settle().await;
        }
    }
}

fn report(page: &str, rows: u32, tabs: &str, press: &str) {
    let counts = measure::take().into_iter();
    let counts: Vec<_> = counts
        .filter(|(_, n)| *n > 0)
        .map(|(name, n)| format!("{name}={n}"))
        .collect();
    println!(
        "COUNT {page} | rows {rows} | {tabs} | {press} | {}",
        counts.join(" ")
    );
}

/// Counts each press twice and reports the second.
async fn presses(name: &str, source: &str, presses: &[&str]) {
    for rows in [10, 100, 1000] {
        let mut bench = Bench::new(source).await;
        bench.fill(rows).await;
        if source.contains("put:put(s)") {
            bench.send(None, "put").await;
            settle().await;
        }
        for others in [0, 1] {
            let mut tab = bench.tab(1).await;
            let mut other = Vec::new();
            for n in 0..others {
                other.push(bench.tab(20 + n).await);
            }
            settle().await;
            for press in presses {
                bench.send(Some(&mut tab), press).await;
                settle().await;
                measure::take();
                bench.send(Some(&mut tab), press).await;
                settle().await;
                report(name, rows, &format!("{} tabs", 1 + others), press);
            }
            drop((tab, other));
            settle().await;
        }
        // Nobody has the page open, so this is the work of the press itself.
        for press in presses {
            bench.send(None, press).await;
            settle().await;
            measure::take();
            bench.send(None, press).await;
            settle().await;
            report(name, rows, "0 tabs", press);
        }
        bench.desk.server.stop().await;
    }
}

const ALL: &[&str] = &["hit", "own", "mark"];

#[tokio::test]
async fn count_plain() {
    if alone() {
        presses("plain list", &page(&[]), ALL).await;
    }
}

#[tokio::test]
async fn count_user_column() {
    if alone() {
        let parts: Parts = &[
            ("ROW", "; seen:PerUser<Default<boolean,false>>"),
            (
                "HANDLERS",
                "const look = handler<void,State>((_,s)=>{for(const row of s.rows.slice(0,1)) row.seen=!row.seen;});",
            ),
            ("VERBS", "look:look(s),"),
            ("SHOWN", "{row.seen ? \"seen\" : \"new\"}"),
        ];
        presses(
            "column per person",
            &page(parts),
            &["hit", "own", "mark", "look"],
        )
        .await;
    }
}

#[tokio::test]
async fn count_session_column() {
    if alone() {
        let parts: Parts = &[
            ("ROW", "; seen:PerSession<Default<boolean,false>>"),
            (
                "HANDLERS",
                "const look = handler<void,State>((_,s)=>{for(const row of s.rows.slice(0,1)) row.seen=!row.seen;});",
            ),
            ("VERBS", "look:look(s),"),
            ("SHOWN", "{row.seen ? \"seen\" : \"new\"}"),
        ];
        presses(
            "column per session",
            &page(parts),
            &["hit", "own", "mark", "look"],
        )
        .await;
    }
}

const NOTE: Parts = &[
    ("type Text}", "type Text,type TextRange}"),
    ("STATE", "; body:Default<Text,\"abc\">; place?:TextRange"),
    (
        "HANDLERS",
        "const type = handler<void,State>((_,s)=>{for(let n=0;n<10;n+=1) s.body.applyChanges([{from:0,to:0,insert:\"x\"}]);}); const typeMore = handler<void,State>((_,s)=>{for(let n=0;n<100;n+=1) s.body.applyChanges([{from:0,to:0,insert:\"x\"}]);}); const at = handler<void,State>((_,s)=>{s.place=s.body.range(0,1);}); const old = handler<void,State>((_,s)=>{s.place=s.body.range(0,1,s.body.version-5);});",
    ),
    (
        "VERBS",
        "type:type(s), typeMore:typeMore(s), at:at(s), old:old(s),",
    ),
    ("CONTENT", "<cf-code-editor $value={s.body}/>"),
];

#[tokio::test]
async fn count_one_text() {
    if alone() {
        presses("one shared text", &page(NOTE), ALL).await;
    }
}

#[tokio::test]
async fn count_text_per_row() {
    if alone() {
        let parts: Parts = &[
            ("ROW", "; body:Default<Text,\"abc\">"),
            ("SHOWN", "{row.body}"),
        ];
        presses("shared text in each row", &page(parts), ALL).await;
    }
}

#[tokio::test]
async fn count_request_with_text() {
    if alone() {
        let parts: Parts = &[
            ("STATE", "; body:Default<Text,\"abc\">"),
            (
                "SETUP",
                "const answer = fetchJson<{a:string}>({url:undefined});",
            ),
            (
                "CONTENT",
                "<cf-code-editor $value={s.body}/><p>{answer.error ?? \"idle\"}</p>",
            ),
        ];
        presses("request and shared text", &page(parts), ALL).await;
    }
}

#[tokio::test]
async fn count_request() {
    if alone() {
        let parts: Parts = &[
            (
                "SETUP",
                "const answer = fetchJson<{a:string}>({url:undefined});",
            ),
            ("CONTENT", "<p>{answer.error ?? \"idle\"}</p>"),
        ];
        presses("request", &page(parts), ALL).await;
    }
}

/// Reading a field of an instance gives the page the route of the directory.
#[tokio::test]
async fn count_instance() {
    if alone() {
        let parts: Parts = &[
            (
                "type Row",
                "type Likes = {likes:Default<number,0>}; const like = handler<{},Likes>((_,s)=>{s.likes+=1;}); const Card = pattern((s:PatternState<Likes>)=>({like:like(s), likes:s.likes, [UI]:<b>{s.likes}</b>})); type CardRef = InstanceRef<{likes:number}>; type Row",
            ),
            ("type PatternState", "type InstanceRef,type PatternState"),
            ("STATE", "; card?:CardRef"),
            (
                "HANDLERS",
                "const put = handler<void,State>((_,s)=>{const card:CardRef = Card({}); s.card=card;});",
            ),
            ("VERBS", "put:put(s),"),
            ("CONTENT", "<p>{s.card?.likes ?? 0}</p>"),
        ];
        presses("an instance beside the list", &page(parts), ALL).await;
    }
}

const CALLS: Parts = &[(
    "VERBS",
    "sent:s.rows.map(row=>({pending:once(send,{text:row.title}).pending})),",
)];

#[tokio::test]
async fn count_calls_per_row() {
    if alone() {
        presses(
            "a call for each row",
            &page(CALLS),
            &["hit", "mark", "drop"],
        )
        .await;
    }
}

#[tokio::test]
async fn count_calls_that_read_the_mark() {
    if alone() {
        let parts: Parts = &[(
            "VERBS",
            "sent:s.rows.map(row=>({pending:once(send,row.marks>1000?{text:row.title}:undefined).pending})),",
        )];
        let presses_of = &["hit", "mark", "drop"];
        presses("a call that reads a mark", &page(parts), presses_of).await;
    }
}

/// Counts a press on a page whose shared text has had many edits.
#[tokio::test]
async fn count_edits() {
    if !alone() {
        return;
    }
    for edits in [10, 100, 1000] {
        let mut bench = Bench::new(&page(NOTE)).await;
        bench.fill(10).await;
        let (verb, times) = match edits {
            10 => ("type", 1),
            _ => ("typeMore", edits / 100),
        };
        for _ in 0..times {
            bench.send(None, verb).await;
            settle().await;
        }
        let mut tab = bench.tab(1).await;
        settle().await;
        for press in ["hit", "mark", "at", "old"] {
            for _ in 0..2 {
                measure::take();
                bench.send(Some(&mut tab), press).await;
                settle().await;
            }
            report("edits of a shared text", edits, "1 tabs", press);
        }
        drop(tab);
        settle().await;
        for press in ["hit", "at", "old"] {
            measure::take();
            bench.send(None, press).await;
            settle().await;
            report("edits of a shared text", edits, "0 tabs", press);
        }
        measure::take();
        drop(bench.tab(1).await);
        settle().await;
        report("edits of a shared text", edits, "open", "-");
        bench.desk.server.stop().await;
    }
}

/// Counts one movement of a caret, with several editors open.
#[tokio::test]
async fn count_caret() {
    if !alone() {
        return;
    }
    let source = page(NOTE);
    for rows in [10, 100, 1000] {
        for editors in [1, 10] {
            let mut bench = Bench::new(&source).await;
            bench.fill(rows).await;
            let (editor, mut tabs) = bench.editors(&source, editors).await;
            for at in 1..=2 {
                measure::take();
                let action = Action::Publish(Selection {
                    version: 0,
                    from: at,
                    to: at,
                    name: "Avery".encode_utf16().collect(),
                });
                let bytes = Request { editor, action }.encode().unwrap();
                tabs[0].send(Message::Binary(bytes.into())).await.unwrap();
                settle().await;
            }
            report("caret", rows, &format!("{editors} editors"), "move");
            bench.send(None, "hit").await;
            settle().await;
            report("caret", rows, &format!("{editors} editors"), "hit");
            drop(tabs);
            bench.desk.server.stop().await;
        }
    }
}

/// Prints the middle and the 99 % value of `times`, without the first tenth.
fn times(what: &str, mut times: Vec<Duration>) {
    times.drain(..times.len() / 10);
    times.sort();
    println!(
        "TIME {what} | n {} | middle {} us | 99 % {} us",
        times.len(),
        times[times.len() / 2].as_micros(),
        times[times.len() * 99 / 100].as_micros(),
    );
}

/// The memory of this process, server and clients together.
fn resident() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find_map(|l| l.strip_prefix("VmRSS:"));
    line.and_then(|l| l.trim().strip_suffix(" kB")?.trim().parse().ok())
        .unwrap_or_default()
}

/// Times presses beside a shared text, and the memory of its open pages.
#[tokio::test]
async fn time_edits() {
    if !alone() {
        return;
    }
    for edits in [10, 100, 1000] {
        let mut bench = Bench::new(&page(NOTE)).await;
        bench.fill(10).await;
        let (verb, rounds) = match edits {
            10 => ("type", 1),
            _ => ("typeMore", edits / 100),
        };
        for _ in 0..rounds {
            bench.send(None, verb).await;
            settle().await;
        }
        let mut tab = Some(bench.tab(1).await);
        for pages in ["a page open", "no page open"] {
            settle().await;
            for press in ["hit", "at", "old"] {
                let mut taken = vec![];
                for _ in 0..330 {
                    taken.push(bench.send(tab.as_mut(), press).await);
                }
                times(&format!("{press} | {edits} edits | {pages}"), taken);
            }
            tab = None;
        }
        let mut taken = vec![];
        for _ in 0..110 {
            let url = format!("ws://{}/ws", bench.desk.server.addr);
            let mut tab = socket::authenticate_url(url, 1).await;
            let request = subscription(bench.app.0, bench.app.1, bench.view);
            let start = std::time::Instant::now();
            exchange(&mut tab, request).await;
            taken.push(start.elapsed());
        }
        times(&format!("open | {edits} edits | -"), taken);
        settle().await;
        let mut pages = vec![];
        for count in [0, 1, 10, 100] {
            while pages.len() < count {
                pages.push(bench.tab(20 + pages.len() as u8).await);
            }
            bench.send(None, "hit").await;
            settle().await;
            println!("MEMORY {edits} edits | {count} pages | {} kB", resident());
        }
        drop(pages);
        bench.desk.server.stop().await;
    }
}

/// Times the movement of a caret until the tab that moved it has its answer.
#[tokio::test]
async fn time_caret() {
    if !alone() {
        return;
    }
    let source = page(NOTE);
    for rows in [10, 100, 1000] {
        for editors in [1, 10] {
            let mut bench = Bench::new(&source).await;
            bench.fill(rows).await;
            let (editor, mut tabs) = bench.editors(&source, editors).await;
            settle().await;
            // The tabs have not read yet that the others joined.
            for tab in &mut tabs {
                let quiet = Duration::from_millis(200);
                while tokio::time::timeout(quiet, receive(tab)).await.is_ok() {}
            }
            let mut taken = vec![];
            for n in 0..330 {
                let at = 1 + n % 2;
                let action = Action::Publish(Selection {
                    version: 0,
                    from: at,
                    to: at,
                    name: "Avery".encode_utf16().collect(),
                });
                let bytes = Request { editor, action }.encode().unwrap();
                let start = std::time::Instant::now();
                tabs[0].send(Message::Binary(bytes.into())).await.unwrap();
                room(&mut tabs[0], None).await;
                taken.push(start.elapsed());
                for tab in &mut tabs[1..] {
                    room(tab, Some(at)).await;
                }
            }
            times(&format!("caret | {rows} rows | {editors} editors"), taken);
            drop(tabs);
            bench.desk.server.stop().await;
        }
    }
}

/// Waits for the list of carets, or for the one that has a caret at `at`.
async fn room(tab: &mut Socket, at: Option<u32>) {
    loop {
        let update = Delivery::decode(&receive(tab).await).map(|delivery| delivery.update);
        if let Some(Update::Presence { admitted, records }) = update {
            assert!(admitted);
            if at.is_none_or(|at| records.iter().any(|r| r.selection.from == at)) {
                return;
            }
        }
    }
}
