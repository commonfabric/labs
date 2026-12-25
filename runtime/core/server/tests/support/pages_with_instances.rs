//! The main page of a space that shows values of other instances. The server
//! computes such a page again only after a change of an instance that it shows,
//! so each test changes something that no row of the page tells.

use super::{
    instance_bindings::{address, instance, open_view, pattern, text},
    part_lookups::{call, paint, paints},
    *,
};
use commonfabric_core_abi::Core;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;
use commonfabric_core_server::exec_core::LEFT_OUT;
use std::sync::atomic::Ordering::Relaxed;

/// The root, which offers a motto that its own page does not show.
const ROOT: &str = r#"
import {pattern,handler,isUnavailable,UI,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
type Note = InstanceRef<{shown:string;[UI]:JSX.Element}>;
type State = {notes:Default<{note:Note}[],[]>;motto?:string};
const add = handler<{note:Note},State>(({note},s)=>{s.notes.push({note});});
const say = handler<void,State>((_,s)=>{s.motto="seize the day";});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), say:say(s), motto:s.motto,
    [UI]:<ul>{s.notes.map(n=><li>{NOTE}</li>)}</ul>
}));
"#;

/// How the page shows an instance: a value of it, or its view.
const VALUE: &str = r#"isUnavailable(n.note.shown)?"gone":n.note.shown"#;
const VIEW: &str = "n.note";

/// Shows one `+` for each line.
const LINES: &str = r#"
import {pattern,handler,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {lines:Default<{text:string}[],[]>};
const write = handler<void,State>((_,s)=>{s.lines.push({text:"line"});});
export const Page = pattern((s:PatternState<State>)=>({
    write:write(s), shown:"lines "+s.lines.map(_=>"+").join(""),
    [UI]:<b>{"lines "+s.lines.map(_=>"+").join("")}</b>
}));
"#;

const MOTTO: &str = r#"
import {pattern,UI,type PatternState,type Wish} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{motto?:Wish<string,"space","motto">}>)=>({
    shown:s.motto ?? "no motto", [UI]:<b>{s.motto ?? "no motto"}</b>
}));
"#;

/// Shows the title of a card, which can be in another space.
const FORWARD: &str = r#"
import {pattern,isUnavailable,UI,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{card:InstanceRef<{title:string}>}>)=>({
    shown:isUnavailable(s.card.title)?"no card":s.card.title,
    [UI]:<b>{isUnavailable(s.card.title)?"no card":s.card.title}</b>
}));
"#;

const CARD: &str = r#"
import {pattern,handler,type PatternState} from "@commonfabric/pattern-language";
type State = {title:string};
const rename = handler<void,State>((_,s)=>{s.title="renamed";});
export const Page = pattern((s:PatternState<State>)=>({rename:rename(s), title:s.title}));
"#;

struct World {
    dir: tempfile::TempDir,
    server: Server,
    owner: Socket,
    /// The administration of the space.
    space: Space,
    root: Space,
    lock: PlanLock,
    events: u8,
}

/// An open main page. It opens again when the server ends it, as a browser does.
struct Page<'a> {
    server: &'a Server,
    person: u8,
    root: Space,
    view: u32,
    tab: Option<(Socket, Core)>,
    /// What it painted since the last question.
    painted: Vec<u8>,
}

impl World {
    async fn new(note: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
        let server = Server::start(dir.path(), 99).await;
        let source = ROOT.replace("NOTE", note);
        let modules = [("main.tsx", source.as_str())];
        let made = install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), true).await;
        let (frame, lock, space) = made;
        let Value::Bytes(root) = result(&frame) else {
            panic!("{frame:?}")
        };
        let owner = server.connect(1).await;
        Self {
            dir,
            server,
            owner,
            space,
            root: (space.0, root.as_slice().try_into().unwrap()),
            lock,
            events: 20,
        }
    }

    fn next(&mut self) -> u8 {
        self.events += 1;
        self.events
    }

    async fn install(&mut self, space: Space, source: &str, inputs: &[(&str, Value)]) -> Space {
        let n = self.next();
        let lock = pattern(&mut self.owner, space, source, n).await;
        let n = self.next();
        instance(&mut self.owner, space, &lock, n, inputs).await
    }

    /// Puts an instance on the main page.
    async fn show(&mut self, note: Space) {
        let n = self.next();
        let note = vec![("note", Argument::Handle(note.1))];
        call(&mut self.owner, self.root, "add", n, note).await;
    }
}

impl<'a> Page<'a> {
    fn open(server: &'a Server, person: u8, root: Space, lock: &PlanLock) -> Self {
        Self {
            server,
            person,
            root,
            view: lock.views.active["entry#Page.[UI]"],
            tab: None,
            painted: vec![],
        }
    }

    /// Waits until the page paints a text.
    async fn shows(&mut self, expected: &str) {
        self.painted.clear();
        let shown = async {
            while !paints(&self.painted, expected) {
                let Some((socket, core)) = &mut self.tab else {
                    let url = format!("ws://{}/ws", self.server.addr);
                    let mut socket = socket::authenticate_url(url, self.person).await;
                    let request = subscription(self.root.0, self.root.1, self.view);
                    let first = open_view(&mut socket, request).await;
                    assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
                    let mut core = Core::default();
                    let render = paint(&mut core, &first.encode().unwrap());
                    self.painted.extend(render);
                    self.tab = Some((socket, core));
                    continue;
                };
                let Some(Ok(Message::Binary(bytes))) = socket.next().await else {
                    self.tab = None;
                    continue;
                };
                let (_, ended) = FrameMessage::decode_batch(&bytes)
                    .unwrap_or_else(|error| panic!("{error:?}: {bytes:?}"));
                self.painted.extend(paint(core, &bytes));
                if !ended.is_empty() {
                    self.tab = None;
                }
            }
        };
        let shown = timeout(LIMIT, shown).await;
        let painted: Vec<_> = self.painted.iter().copied().filter(|b| *b != 0).collect();
        assert!(
            shown.is_ok(),
            "{:?} did not paint {expected:?}: {}",
            self.root,
            painted.escape_ascii()
        );
    }
}

#[tokio::test]
async fn a_main_page_is_left_out_for_a_change_of_an_instance_beside_it() {
    // The counter belongs to the process.
    if !plan_loads::alone() {
        return;
    }
    let mut failed = vec![];
    for shown in [VALUE, VIEW] {
        let mut world = World::new(shown).await;
        let (space, root) = (world.space, world.root);
        let note = world.install(space, LINES, &[]).await;
        let other = world.install(space, LINES, &[]).await;
        world.show(note).await;
        let mut page = Page::open(&world.server, 1, root, &world.lock);
        page.shows("lines ").await;
        let before = LEFT_OUT.load(Relaxed);
        for event in 100..103 {
            invoke_unit(&mut world.owner, other, "write", event).await;
        }
        invoke_unit(&mut world.owner, note, "write", 103).await;
        page.shows("lines +").await;
        // The page is computed again at least for the change of its own instance.
        let left_out = LEFT_OUT.load(Relaxed) - before;
        if !(2..=3).contains(&left_out) {
            failed.push((shown, left_out));
        }
        world.server.stop().await;
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// An instance disappears while the page is open. A recovery brings it back.
#[tokio::test]
async fn a_main_page_follows_the_removal_and_the_return_of_an_instance() {
    let mut world = World::new(VALUE).await;
    let (space, root) = (world.space, world.root);
    let note = world.install(space, LINES, &[]).await;
    let other = world.install(space, LINES, &[]).await;
    world.show(note).await;
    let mut page = Page::open(&world.server, 1, root, &world.lock);
    page.shows("lines ").await;
    // The page can be left out for a change of the instance beside it.
    invoke_unit(&mut world.owner, other, "write", 100).await;
    invoke_unit(&mut world.owner, note, "write", 101).await;
    page.shows("lines +").await;

    let data = world.dir.path().join("directory/data");
    let file = sharded_path(&data, space.0).join("space.sqlite");
    let before: Vec<u8> = rusqlite::Connection::open(file)
        .unwrap()
        .query_row("SELECT v FROM meta WHERE k='batch'", [], |r| r.get(0))
        .unwrap();
    let remove = event(space, 102, SpaceVerbId::Remove, one(note.1), None);
    let removed = invoke(&mut world.owner, remove).await;
    assert_eq!(result(&removed), &Value::Unit);
    page.shows("gone").await;

    let args = one(before);
    let challenge = nonce(&mut world.owner, space.0, SpaceVerbId::Recover).await;
    let proof = evidence_on(
        ReviewSurface::Native,
        1,
        space.0,
        SpaceVerbId::Recover,
        &args,
        challenge,
    );
    let recover = event(space, 103, SpaceVerbId::Recover, args, Some(proof));
    let recovered = invoke(&mut world.owner, recover).await;
    assert!(
        matches!(result(&recovered), Value::Record(_)),
        "{recovered:?}"
    );
    page.shows("lines +").await;
    world.server.stop().await;
}

/// The wish belongs to an instance on the page. The root answers it from a field
/// that the page does not show.
#[tokio::test]
async fn a_main_page_follows_a_wish_of_an_instance_that_found_nothing() {
    for shown in [VALUE, VIEW] {
        let mut world = World::new(shown).await;
        let (space, root) = (world.space, world.root);
        let note = world.install(space, MOTTO, &[]).await;
        world.show(note).await;
        let mut page = Page::open(&world.server, 1, root, &world.lock);
        page.shows("no motto").await;
        invoke_unit(&mut world.owner, root, "say", 100).await;
        page.shows("seize the day").await;
        world.server.stop().await;
    }
}

/// Only an instance on the page reads the other space.
#[tokio::test]
async fn a_main_page_follows_what_an_instance_reads_in_another_space() {
    for shown in [VALUE, VIEW] {
        let mut world = World::new(shown).await;
        let (space, root) = (world.space, world.root);
        let far = (id(11), create(&mut world.owner, &genesis(11, 1, 8)).await);
        let grant = || SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut world.owner, far, 1, grant()).await;
        let title = [("title", text("far title"))];
        let card = world.install(far, CARD, &title).await;
        let there = [("card", address(&world.server, card))];
        let note = world.install(space, FORWARD, &there).await;
        world.show(note).await;
        let mut page = Page::open(&world.server, 2, root, &world.lock);
        page.shows("far title").await;
        commit(&mut world.owner, far, 2, SpaceVerb::Revoke(person(2))).await;
        page.shows("no card").await;
        commit(&mut world.owner, far, 3, grant()).await;
        page.shows("far title").await;
        invoke_unit(&mut world.owner, card, "rename", 100).await;
        page.shows("renamed").await;
        world.server.stop().await;
    }
}
