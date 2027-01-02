//! Counts the compiled plans that the server decodes and checks for events in
//! spaces whose instances use several patterns.

use super::{
    instance_bindings::{FieldSource, LINKED_TITLE, instance, link, only_row, pattern},
    observations::created,
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::DECODES;
use commonfabric_core_verify::CHECKS;
use std::sync::atomic::Ordering::Relaxed;

const PART: &str = r#"
import {pattern,handler,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
type State = {turns:Default<number,0>};
const turn = handler<void,State>((_,s)=>{s.turns=s.turns+1;});
export const Page = pattern((s:PatternState<State>)=>({
    turns:s.turns, turn:turn(s), [UI]:<p>NAME {s.turns}</p>
}));
"#;

const REMOTE: &str = r#"
import {pattern,handler,UI,type PatternState,type InstanceRef,type Verb} from "@commonfabric/pattern-language";
type State = {part:InstanceRef<{turns:number; turn:Verb<void>}>};
const press = handler<void,State>((_,s)=>{s.part.turn();});
export const Page = pattern((s:PatternState<State>)=>({
    press:press(s), [UI]:<p>remote {s.part.turns}</p>
}));
"#;

const LEDGER: &str = r#"
import {pattern,handler,once,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
type State = {marks:Default<{text:string}[],[]>; noted:Default<number,0>};
const mark = handler<void,State>((_,s)=>{s.marks.push({text:"mark"});});
const note = handler<{text:string},State>((_,s)=>{s.noted=s.noted+1;});
const Total = pattern((s:PatternState<{noted:number}>)=>({[UI]:<b>{s.noted}</b>}));
export const Page = pattern((s:PatternState<State>)=>{
    const send = note(s);
    return {
        mark:mark(s), send, [UI]:<p>noted <Total noted={s.noted}/></p>,
        marks:s.marks.map(mark=>({pending:once(send,{text:mark.text}).pending}))
    };
});
"#;

const SOURCE: &str = r#"
import {pattern,handler,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"item"});});
const extend = handler<void,State>((_,s)=>{for(const item of s.items) item.title=`${item.title}+`;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), extend:extend(s), items:s.items, [UI]:<p>{s.items.length}</p>
}));
"#;

/// The counters belong to the process, so each test counts in a process that
/// runs nothing else.
pub(super) fn alone() -> bool {
    const CHILD: &str = "CF_PLAN_LOADS_CHILD";
    if std::env::var_os(CHILD).is_some() {
        return true;
    }
    let thread = std::thread::current();
    assert!(
        std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", thread.name().unwrap(), "--nocapture"])
            .env(CHILD, "1")
            .status()
            .unwrap()
            .success()
    );
    false
}

/// A plan the server decodes, and a plan it checks.
#[derive(Debug, Default, PartialEq)]
struct Loads {
    decoded: usize,
    checked: usize,
}

struct Caller {
    socket: Socket,
    nonce: u8,
}

impl Caller {
    async fn verb(&mut self, app: Space, name: &str) -> EventMessage {
        unit_event(&mut self.socket, app, name, 0).await
    }

    async fn send(&mut self, verb: &EventMessage) {
        self.nonce += 1;
        let event = EventMessage {
            client_event_id: vec![self.nonce; 32],
            created_at_ms: now() as f64,
            ..verb.clone()
        };
        loop {
            let reply = invoke(&mut self.socket, event.clone()).await;
            if let Outcome::Busy { retry_after_ms } = reply.outcomes[0].kind {
                tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
                continue;
            }
            assert_eq!(result(&reply), &Value::Unit);
            return;
        }
    }
}

struct Viewer(Socket);

impl Viewer {
    async fn open(server: &Server, app: Space, lock: &PlanLock) -> Self {
        let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        let view = lock.views.active["entry#Page.[UI]"];
        let reply = exchange(&mut tab, subscription(app.0, app.1, view)).await;
        let reply = ServerMessage::decode(&reply).unwrap();
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
        Self(tab)
    }

    async fn updated(&mut self) {
        let reply = ServerMessage::decode(&receive(&mut self.0).await).unwrap();
        let ServerMessage::Frame(frame) = reply else {
            panic!("{reply:?}")
        };
        assert!(!frame.deltas.is_empty(), "{frame:?}");
    }
}

/// Sends the events until every plan has been used, and counts the loads of
/// the rounds that follow.
async fn loads(caller: &mut Caller, viewers: &mut [&mut Viewer], events: &[EventMessage]) -> Loads {
    for round in 0..6 {
        if round == 3 {
            DECODES.store(0, Relaxed);
            CHECKS.store(0, Relaxed);
        }
        for event in events {
            caller.send(event).await;
            for viewer in viewers.iter_mut() {
                viewer.updated().await;
            }
        }
    }
    Loads {
        decoded: DECODES.load(Relaxed),
        checked: CHECKS.load(Relaxed),
    }
}

/// Counts what a server decodes to show one page after it starts on a space
/// that holds this number of patterns.
async fn decoded_after_restart(patterns: u8) -> usize {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut socket, space) = setup(&server).await;
    let source = |n: u8| PART.replace("NAME", &format!("page {n}"));
    let shown = pattern(&mut socket, space, &source(0), 1).await;
    let app = instance(&mut socket, space, &shown, 2, &[]).await;
    for n in 1..patterns {
        pattern(&mut socket, space, &source(n), 2 + n).await;
    }
    drop(socket);
    server.stop().await;

    DECODES.store(0, Relaxed);
    let server = Server::start(dir.path(), 99).await;
    let viewer = Viewer::open(&server, app, &shown).await;
    let decoded = DECODES.load(Relaxed);
    drop(viewer);
    server.stop().await;
    decoded
}

#[tokio::test]
async fn opening_a_space_decodes_only_the_plans_that_it_uses() {
    if !alone() {
        return;
    }
    let one = decoded_after_restart(1).await;
    assert!(one > 0);
    assert_eq!(decoded_after_restart(17).await, one);
}

#[tokio::test]
async fn an_event_between_two_patterns_loads_no_plan_once_both_have_run() {
    if !alone() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut socket, space) = setup(&server).await;
    let board = pattern(&mut socket, space, &PART.replace("NAME", "board"), 1).await;
    let remote = pattern(&mut socket, space, REMOTE, 2).await;
    let board_app = instance(&mut socket, space, &board, 3, &[]).await;
    let part = [("part", Value::Ref(board_app.1))];
    let remote_app = instance(&mut socket, space, &remote, 4, &part).await;
    let mut caller = Caller { socket, nonce: 10 };
    let turn = caller.verb(board_app, "turn").await;
    let press = caller.verb(remote_app, "press").await;

    let unwatched = loads(&mut caller, &mut [], &[press.clone(), turn.clone()]).await;
    let mut on_board = Viewer::open(&server, board_app, &board).await;
    let mut on_remote = Viewer::open(&server, remote_app, &remote).await;
    let watched = loads(
        &mut caller,
        &mut [&mut on_board, &mut on_remote],
        &[press, turn],
    )
    .await;
    assert_eq!(
        [unwatched, watched],
        [Loads::default(), Loads::default()],
        "without viewers, and with a viewer of each"
    );
    drop((caller, on_board, on_remote));
    server.stop().await;
}

#[tokio::test]
async fn an_event_that_sends_another_loads_no_plan_once_both_have_run() {
    if !alone() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut socket, space) = setup(&server).await;
    let ledger = pattern(&mut socket, space, LEDGER, 1).await;
    let board = pattern(&mut socket, space, &PART.replace("NAME", "board"), 2).await;
    let ledger_app = instance(&mut socket, space, &ledger, 3, &[]).await;
    let board_app = instance(&mut socket, space, &board, 4, &[]).await;
    let mut caller = Caller { socket, nonce: 10 };
    let mark = caller.verb(ledger_app, "mark").await;
    let turn = caller.verb(board_app, "turn").await;
    let unwatched = loads(&mut caller, &mut [], &[mark, turn]).await;
    assert_eq!(unwatched, Loads::default());
    drop(caller);
    server.stop().await;
}

#[tokio::test]
async fn an_event_under_a_page_of_nine_patterns_loads_no_plan_once_all_have_run() {
    if !alone() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut socket, space) = setup(&server).await;
    let names = (0..9).map(|n| format!("part{n}")).collect::<Vec<_>>();
    let mut parts = Vec::new();
    for (n, name) in names.iter().enumerate() {
        let n = u8::try_from(n).unwrap();
        let lock = pattern(&mut socket, space, &PART.replace("NAME", name), 10 + n).await;
        parts.push(instance(&mut socket, space, &lock, 20 + n, &[]).await);
    }
    let each = |f: &dyn Fn(&String) -> String| names.iter().map(f).collect::<String>();
    let source = REMOTE
        .replace(
            "type State = {part:InstanceRef<{turns:number; turn:Verb<void>}>};",
            &format!(
                "type Part = {{turns:number; turn:Verb<void>}}; type State = {{{}}};",
                each(&|name| format!("{name}:InstanceRef<Part>;"))
            ),
        )
        .replace("s.part.turn()", "s.part4.turn()")
        .replace(
            "<p>remote {s.part.turns}</p>",
            &format!("<div>{}</div>", each(&|name| format!("{{s.{name}}}"))),
        );
    let machine = pattern(&mut socket, space, &source, 30).await;
    let inputs = names
        .iter()
        .zip(&parts)
        .map(|(name, part)| (name.as_str(), Value::Ref(part.1)))
        .collect::<Vec<_>>();
    let page = instance(&mut socket, space, &machine, 31, &inputs).await;
    let mut caller = Caller { socket, nonce: 40 };
    let press = caller.verb(page, "press").await;
    let mut turns = Vec::new();
    for part in &parts {
        turns.push(caller.verb(*part, "turn").await);
    }

    let unwatched = loads(&mut caller, &mut [], std::slice::from_ref(&press)).await;
    // Each part receives its own changes on the page's connection.
    let (tab, render) = part_lookups::Tab::open(&server, "nine parts", page, &machine).await;
    for name in &names {
        assert_eq!(part_lookups::times(&render, name), 1, "{name}");
    }
    let mut viewer = Viewer(tab.socket);
    let pressed = loads(&mut caller, &mut [&mut viewer], &[press]).await;
    let turned = loads(&mut caller, &mut [&mut viewer], &turns).await;
    assert_eq!(
        [unwatched, pressed, turned],
        [Loads::default(), Loads::default(), Loads::default()],
        "without a viewer, on the page, and on each part"
    );
    drop((caller, viewer));
    server.stop().await;
}

/// Each instance with a linked input reads the field again after a change, and
/// has to know whether the field is personal.
#[tokio::test]
async fn a_change_of_a_linked_field_loads_no_plan() {
    if !alone() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut socket, space) = setup(&server).await;
    let source = pattern(&mut socket, space, SOURCE, 1).await;
    let linked = pattern(&mut socket, space, LINKED_TITLE, 2).await;
    let app = instance(&mut socket, space, &source, 3, &[]).await;
    invoke_unit(&mut socket, app, "add", 4).await;
    let items = (app, source.views.active["entry#Page.items"]);
    let row = only_row(&server, &mut socket, space, items).await;
    let relation = source.relations.active["entry#Page.items"];
    let mut pages = Vec::new();
    for n in 5..9 {
        let field = FieldSource {
            instance: app.1,
            relation,
            row,
            field: source.fields[&relation].active["title"],
        };
        let frame = link(&mut socket, space, &linked, field, n).await;
        pages.push((space.0, created(&frame)));
    }
    let mut caller = Caller { socket, nonce: 10 };
    let extend = caller.verb(app, "extend").await;
    let unwatched = loads(&mut caller, &mut [], std::slice::from_ref(&extend)).await;
    let mut viewers = Vec::new();
    for page in pages {
        viewers.push(Viewer::open(&server, page, &linked).await);
    }
    let mut viewers_mut = viewers.iter_mut().collect::<Vec<_>>();
    let watched = loads(&mut caller, &mut viewers_mut, &[extend]).await;
    assert_eq!(
        [unwatched, watched],
        [Loads::default(), Loads::default()],
        "without viewers, and with a viewer of each"
    );
    drop((caller, viewers));
    server.stop().await;
}
