//! The main page of a space that shows values of other instances. The server
//! computes such a page again only after a change of an instance that it shows,
//! so each test changes something that no row of the page tells.

use super::{
    instance_bindings::{address, instance, open_view, pattern, text},
    part_lookups::call,
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

/// The root, which offers a motto that its own page does not show.
const ROOT: &str = r#"
import {pattern,handler,isUnavailable,UI,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Note = InstanceRef<{shown:string}>;
type State = {notes:Default<{note:Note}[],[]>;motto?:string};
const add = handler<{note:Note},State>(({note},s)=>{s.notes.push({note});});
const say = handler<void,State>((_,s)=>{s.motto="seize the day";});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), say:say(s), motto:s.motto,
    [UI]:<ul>{s.notes.map(n=><li>{isUnavailable(n.note.shown)?"gone":n.note.shown}</li>)}</ul>
}));
"#;

/// Shows one `+` for each line.
const LINES: &str = r#"
import {pattern,handler,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {lines:Default<{text:string}[],[]>};
const write = handler<void,State>((_,s)=>{s.lines.push({text:"line"});});
export const Page = pattern((s:PatternState<State>)=>({
    write:write(s), shown:"lines "+s.lines.map(_=>"+").join("")
}));
"#;

const MOTTO: &str = r#"
import {pattern,type PatternState,type Wish} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{motto?:Wish<string,"space","motto">}>)=>({
    shown:s.motto ?? "no motto"
}));
"#;

/// Shows the title of a card, which can be in another space.
const FORWARD: &str = r#"
import {pattern,isUnavailable,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{card:InstanceRef<{title:string}>}>)=>({
    shown:isUnavailable(s.card.title)?"no card":s.card.title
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
    socket: Option<Socket>,
}

impl World {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
        let server = Server::start(dir.path(), 99).await;
        let modules = [("main.tsx", ROOT)];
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
            socket: None,
        }
    }

    /// Waits until the page shows a text.
    async fn shows(&mut self, expected: &str) {
        let shown = async {
            loop {
                let Some(socket) = &mut self.socket else {
                    let url = format!("ws://{}/ws", self.server.addr);
                    let mut socket = socket::authenticate_url(url, self.person).await;
                    let request = subscription(self.root.0, self.root.1, self.view);
                    let reply = open_view(&mut socket, request).await;
                    let ServerMessage::First(first) = reply else {
                        panic!("{reply:?}")
                    };
                    self.socket = Some(socket);
                    if contains_value(&first.rows, text(expected)) {
                        return;
                    }
                    continue;
                };
                let Some(Ok(Message::Binary(bytes))) = socket.next().await else {
                    self.socket = None;
                    continue;
                };
                let (frame, ended) = FrameMessage::decode_batch(&bytes)
                    .unwrap_or_else(|error| panic!("{error:?}: {bytes:?}"));
                let mut deltas = frame.deltas.iter();
                if deltas.any(|d| contains_value(&d.delta, text(expected))) {
                    return;
                }
                if !ended.is_empty() {
                    self.socket = None;
                }
            }
        };
        let shown = timeout(LIMIT, shown).await;
        assert!(shown.is_ok(), "The page never showed {expected:?}");
    }
}

/// An instance disappears while the page is open. A recovery brings it back.
#[tokio::test]
async fn a_main_page_follows_the_removal_and_the_return_of_an_instance() {
    let mut world = World::new().await;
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
    let mut world = World::new().await;
    let (space, root) = (world.space, world.root);
    let note = world.install(space, MOTTO, &[]).await;
    world.show(note).await;
    let mut page = Page::open(&world.server, 1, root, &world.lock);
    page.shows("no motto").await;
    invoke_unit(&mut world.owner, root, "say", 100).await;
    page.shows("seize the day").await;
    world.server.stop().await;
}

/// Only an instance on the page reads the other space.
#[tokio::test]
async fn a_main_page_follows_what_an_instance_reads_in_another_space() {
    let mut world = World::new().await;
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

/// Presses a button while many pages are open that each show ten notes. Ten
/// more notes keep their lines in the same table. It is not a check: it prints
/// the time of a press in a note that no page shows, and in one that all show.
#[tokio::test]
#[ignore = "a measurement and not a check"]
async fn profile_pages_with_instances() {
    const COUNTED: &str = r#"
import {pattern,handler,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {lines:Default<{text:string}[],[]>;marks:Default<number,0>};
const fill = handler<void,State>((_,s)=>{for(let n=0;n<100;n+=1) s.lines.push({text:`line ${n}`});});
const mark = handler<void,State>((_,s)=>{s.marks += 1;});
export const Page = pattern((s:PatternState<State>)=>({
    fill:fill(s), mark:mark(s), shown:`${s.lines.length} lines, ${s.marks} marks`
}));
"#;
    let setting =
        |name: &str, default: u32| std::env::var(name).map_or(default, |v| v.parse().unwrap());
    let rows = setting("PROFILE_ROWS", 10_000);
    let count = setting("PROFILE_PAGES", 50);
    let added = setting("PROFILE_ADDED", 0) == 1;
    let mut world = World::new().await;
    let space = world.space;
    for member in 3..=50 {
        let grant = SpaceVerb::Grant(person(member), Role::Reader);
        commit(&mut world.owner, space, 100 + member, grant).await;
    }
    let mut lock = world.lock.clone();
    if added {
        let n = world.next();
        lock = pattern(&mut world.owner, space, ROOT, n).await;
        let n = world.next();
        world.root = instance(&mut world.owner, space, &lock, n, &[]).await;
    }
    let n = world.next();
    let counted = pattern(&mut world.owner, space, COUNTED, n).await;
    let mut notes = Vec::new();
    for n in 0..20 {
        let event = world.next();
        let note = instance(&mut world.owner, space, &counted, event, &[]).await;
        if n < 10 {
            world.show(note).await;
        }
        notes.push(note);
    }
    let mut events = 0_u32;
    let mut press = async |owner: &mut Socket, verb: &EventMessage| {
        events += 1;
        let mut event = verb.clone();
        event.client_event_id = vec![77; 32];
        event.client_event_id[..4].copy_from_slice(&events.to_le_bytes());
        let reply = instance_bindings::invoke_when_free(owner, event).await;
        assert_eq!(result(&reply), &Value::Unit);
    };
    for &note in &notes {
        let fill = unit_event(&mut world.owner, note, "fill", 9).await;
        for _ in 0..rows / 2000 {
            press(&mut world.owner, &fill).await;
        }
    }
    let kind = if added { "added" } else { "main" };
    let mut pages = Vec::new();
    for n in 0..count {
        let person = 1 + (n % 50) as u8;
        let mut page = Page::open(&world.server, person, world.root, &lock);
        page.shows(&format!("{} lines, 0 marks", rows / 2000 * 100))
            .await;
        pages.push(page);
    }
    for (place, note) in [("beside", notes[15]), ("shown", notes[5])] {
        let mark = unit_event(&mut world.owner, note, "mark", 9).await;
        let began = std::time::Instant::now();
        let mut presses = 0;
        while began.elapsed().as_secs() < 10 {
            press(&mut world.owner, &mark).await;
            presses += 1;
            if place == "shown" {
                for page in &mut pages {
                    let text = format!("{} lines, {presses} marks", rows / 2000 * 100);
                    page.shows(&text).await;
                }
            }
        }
        let each = began.elapsed().as_secs_f64() * 1000.0 / f64::from(presses);
        println!("RESULT {kind} page, press {place}: {rows} rows, {count} pages, {each:.1} ms");
    }
    world.server.stop().await;
}

static COMPUTED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Counts the open pages that the server computes for one press. It is not a
/// check: it prints the counts. Eleven people have the same page open, which is
/// not the main page of the space.
#[tokio::test]
#[ignore = "a measurement and not a check"]
async fn count_computed_pages() {
    use commonfabric_core_server::directory::measurement::{OBSERVER, Observation};
    use std::sync::atomic::Ordering::SeqCst;
    const SHARED: &str = r#"
import {pattern,handler,listWithSkip,UI,type AllowListingSkip,type Confidential,type Default,type PatternState,type PerSpace,type PerUser} from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER" }];
type State = {
    lines:PerSpace<Default<{text:string}[],[]>>; unseen:PerSpace<Default<number,0>>;
    mine:PerUser<Default<number,0>>; own:PerUser<Default<{text:string}[],[]>>;
    secret:AllowListingSkip<Confidential<Default<{text:string}[],[]>,Owner>>;
};
const shared = handler<void,State>((_,s)=>{s.lines.push({text:"line"});});
const unseen = handler<void,State>((_,s)=>{s.unseen += 1;});
const mine = handler<void,State>((_,s)=>{s.mine += 1;});
const own = handler<void,State>((_,s)=>{s.own.push({text:"own"});});
const secret = handler<void,State>((_,s)=>{s.secret.push({text:"secret"});});
export const Page = pattern((s:PatternState<State>)=>({
    shared:shared(s), unseen:unseen(s), mine:mine(s), own:own(s), secret:secret(s),
    [UI]:<main><b>{`${s.lines.length} lines`}</b><i>{s.mine}</i>
        <ul>{s.lines.map(l=><li>{l.text}</li>)}</ul><ul>{s.own.map(l=><li>{l.text}</li>)}</ul>
        <ul>{listWithSkip(s.secret).map(l=><li>{l.text}</li>)}</ul></main>
}));
"#;
    let set = OBSERVER.set(|event| {
        if let Observation::Refresh(_) = event {
            COMPUTED.fetch_add(1, SeqCst);
        }
    });
    assert!(set.is_ok(), "Run it alone");
    let source = SHARED.replace("OWNER", key(1).did().as_ref());
    let mut world = World::new().await;
    let space = world.space;
    for member in 3..=12 {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut world.owner, space, 100 + member, grant).await;
    }
    let n = world.next();
    let lock = pattern(&mut world.owner, space, &source, n).await;
    let n = world.next();
    let app = instance(&mut world.owner, space, &lock, n, &[]).await;
    let mut pages = Vec::new();
    for person in std::iter::once(1).chain(3..=12) {
        let mut page = Page::open(&world.server, person, app, &lock);
        page.shows("0 lines").await;
        pages.push(page);
    }
    // The presses come from a connection without a page.
    for (nonce, name) in ["shared", "unseen", "mine", "own", "secret"]
        .iter()
        .enumerate()
    {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let before = COMPUTED.load(SeqCst);
        invoke_unit(&mut world.owner, app, name, 200 + nonce as u8).await;
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let computed = COMPUTED.load(SeqCst) - before;
        println!("RESULT {name}: {computed} of {} open pages", pages.len());
    }
    world.server.stop().await;
}
