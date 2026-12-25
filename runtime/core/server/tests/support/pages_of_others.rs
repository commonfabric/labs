//! What a press on something personal costs the open pages of other people. Each
//! page reads another instance, so the directory computes it.

use super::{
    instance_bindings::{address, instance, open_view, pattern, text},
    part_lookups::{paint, paints},
    *,
};
use commonfabric_core_abi::Core;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_server::directory::measurement::{OBSERVER, Observation};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

const TOPIC: &str = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title}));
"#;

/// A poll, of which each page shows the topic and all votes. Each person also
/// has a number and a list of their own.
const POLL: &str = r#"
import {pattern,handler,isUnavailable,UI,type Default,type InstanceRef,type PatternState,type PerUser} from "@commonfabric/pattern-language";
type State = {
    topic?:InstanceRef<{title:string}>; votes:Default<{text:string}[],[]>;
    mine:PerUser<Default<number,0>>; own:PerUser<Default<{text:string}[],[]>>;
};
const vote = handler<void,State>((_,s)=>{s.votes.push({text:"yes"});});
const count = handler<void,State>((_,s)=>{s.mine += 1;});
const keep = handler<void,State>((_,s)=>{s.own.push({text:"kept"});});
const both = handler<void,State>((_,s)=>{s.mine += 1; s.votes.push({text:"no"});});
export const Page = pattern((s:PatternState<State>)=>({
    vote:vote(s), count:count(s), keep:keep(s), both:both(s), shown:`mine ${s.mine}`,
    [UI]:<main><p>{s.topic===undefined||isUnavailable(s.topic.title)?"no topic":s.topic.title}</p><b>{`${s.votes.length} votes`}</b><i>{`mine ${s.mine}`}</i>
        <i>{`own ${s.own.length}`}</i></main>
}));
"#;

/// Shows what another instance offers to the person who looks at the page.
const READER: &str = r#"
import {pattern,isUnavailable,UI,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{poll?:InstanceRef<{shown:string}>}>)=>({
    [UI]:<b>{s.poll===undefined||isUnavailable(s.poll.shown)?"gone":`reads ${s.poll.shown}`}</b>
}));
"#;

/// The pages that the server computed for a change.
static COMPUTED: AtomicUsize = AtomicUsize::new(0);

struct Tab {
    person: u8,
    socket: Socket,
    core: Core,
    painted: Vec<u8>,
}

impl Tab {
    async fn open(server: &Server, person: u8, app: Space, lock: &PlanLock) -> Self {
        // A connection of another kind gets rows, which the browser cannot read.
        let url = format!("ws://{}/ws", server.addr);
        let mut socket = socket::authenticate_url(url, person).await;
        let request = subscription(app.0, app.1, lock.views.active["entry#Page.[UI]"]);
        let first = open_view(&mut socket, request).await;
        assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
        let mut core = Core::default();
        let painted = paint(&mut core, &first.encode().unwrap());
        Self {
            person,
            socket,
            core,
            painted,
        }
    }

    /// Waits until the page has painted a text, and forgets what it painted.
    async fn shows(&mut self, text: &str) {
        while !paints(&self.painted, text) {
            let limit = std::time::Duration::from_secs(20);
            let message = match timeout(limit, self.socket.next()).await {
                Ok(Some(Ok(Message::Binary(message)))) => message,
                Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
                other => {
                    let painted = self.painted.iter().copied().filter(|b| *b != 0);
                    let painted = painted.collect::<Vec<_>>();
                    let painted = painted.escape_ascii();
                    panic!(
                        "{other:?} before person {} saw {text:?}: {painted}",
                        self.person
                    )
                }
            };
            self.painted.extend(paint(&mut self.core, &message));
        }
        self.painted.clear();
    }
}

/// A space with the poll, where people 1, 3, 4 and 5 may write.
async fn poll(server: &Server) -> (Socket, Space, Space, PlanLock) {
    let (mut owner, space) = setup(server).await;
    for member in 3..=5 {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut owner, space, 100 + member, grant).await;
    }
    let lock = pattern(&mut owner, space, TOPIC, 1).await;
    let title = [("title", text("Lunch"))];
    let topic = instance(&mut owner, space, &lock, 2, &title).await;
    let lock = pattern(&mut owner, space, POLL, 3).await;
    let topic = [("topic", address(server, topic))];
    let app = instance(&mut owner, space, &lock, 4, &topic).await;
    (owner, space, app, lock)
}

#[tokio::test]
async fn a_personal_press_computes_only_the_pages_of_that_person() {
    // The counter belongs to the process.
    if !plan_loads::alone() {
        return;
    }
    let set = OBSERVER.set(|event| {
        if let Observation::Refresh(_) = event {
            COMPUTED.fetch_add(1, SeqCst);
        }
    });
    assert!(set.is_ok());
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, _, app, lock) = poll(&server).await;
    let mut tabs = vec![];
    // The person who presses has two tabs open.
    for person in [1, 1, 3, 4, 5] {
        let mut tab = Tab::open(&server, person, app, &lock).await;
        tab.shows("0 votes").await;
        tabs.push(tab);
    }
    let mut event = 10;
    for (votes, verb, label) in [(1, "count", "mine"), (2, "keep", "own")] {
        let before = COMPUTED.load(SeqCst);
        for n in 1..=3 {
            event += 1;
            invoke_unit(&mut owner, app, verb, event).await;
            for tab in &mut tabs[..2] {
                tab.shows(&format!("{label} {n}")).await;
            }
        }
        event += 1;
        invoke_unit(&mut owner, app, "vote", event).await;
        for tab in &mut tabs {
            tab.shows(&format!("{votes} votes")).await;
        }
        let computed = COMPUTED.load(SeqCst) - before;
        // The two tabs of one person can share a computed page. With
        // `CF_CHECK_LOADS`, the server computes each page and compares it.
        let expected = if std::env::var_os("CF_CHECK_LOADS").is_some() {
            4 * 4..=4 * 5
        } else {
            3 + 4..=3 * 2 + 5
        };
        assert!(expected.contains(&computed), "{verb}: {computed} pages");
    }
    // One press changes something personal and something that all may see.
    invoke_unit(&mut owner, app, "both", 50).await;
    for tab in &mut tabs {
        tab.shows("3 votes").await;
    }
    // A press of somebody else, who has a number of their own.
    let mut other = server.connect(3).await;
    invoke_unit(&mut other, app, "count", 51).await;
    tabs[2].shows("mine 1").await;
    Tab::open(&server, 1, app, &lock)
        .await
        .shows("mine 4")
        .await;
    server.stop().await;
}

/// A page can show what another instance offers, which is a value of the person
/// who looks at the page.
#[tokio::test]
async fn a_personal_press_reaches_a_page_that_reads_the_instance() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space, app, _) = poll(&server).await;
    let lock = pattern(&mut owner, space, READER, 5).await;
    let there = [("poll", address(&server, app))];
    let reader = instance(&mut owner, space, &lock, 6, &there).await;
    let mut tabs = vec![];
    for person in [1, 3] {
        let mut tab = Tab::open(&server, person, reader, &lock).await;
        tab.shows("reads mine 0").await;
        tabs.push(tab);
    }
    for n in 1..=2 {
        invoke_unit(&mut owner, app, "count", 10 + n).await;
        tabs[0].shows(&format!("reads mine {n}")).await;
    }
    let mut other = server.connect(3).await;
    invoke_unit(&mut other, app, "count", 20).await;
    tabs[1].shows("reads mine 1").await;
    server.stop().await;
}

/// Prints what a main page and an added page show of instances of the same
/// space that differ in how they were made. It is not a check.
#[tokio::test]
#[ignore = "an experiment and not a check"]
async fn what_pages_show_of_their_instances() {
    const LIST: &str = r#"
import {pattern,handler,isUnavailable,UI,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Note = InstanceRef<{shown:string}>;
type State = {notes:Default<{note:Note}[],[]>};
const add = handler<{note:Note},State>(({note},s)=>{s.notes.push({note});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), [UI]:<ul>{s.notes.map(n=><li>{isUnavailable(n.note.shown)?"GONE":n.note.shown}</li>)}</ul>
}));
"#;
    const NOTES: [(&str, &str, bool); 5] = [
        ("title", "title:string}>)=>({shown:s.title}));", true),
        (
            "computed title",
            "title:string}>)=>({shown:s.title+\"!\"}));",
            true,
        ),
        (
            "default",
            "count:Default<number,0>}>)=>({shown:`count ${s.count}`}));",
            false,
        ),
        (
            "list",
            "lines:Default<{text:string}[],[]>}>)=>({shown:`lines ${s.lines.length}`}));",
            false,
        ),
        (
            "list and title",
            "title:string;lines:Default<{text:string}[],[]>}>)=>({shown:`${s.title} ${s.lines.length}`}));",
            true,
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", LIST)];
    let made = install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), true).await;
    let (frame, lock, space) = made;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let root = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 1, grant).await;
    let added = pattern(&mut owner, space, &format!("{LIST} "), 2).await;
    let added = (instance(&mut owner, space, &added, 3, &[]).await, added);
    let mut n = 10;
    for (name, body, titled) in NOTES {
        let source = format!(
            "import {{pattern,type Default,type PatternState}} from \"@commonfabric/pattern-language\";\nexport const Page = pattern((s:PatternState<{{{body}"
        );
        n += 1;
        let note = pattern(&mut owner, space, &source, n).await;
        n += 1;
        let title = [("title", text("Title"))];
        let title = if titled { &title[..] } else { &[] };
        let note = instance(&mut owner, space, &note, n, title).await;
        for (page, app, lock) in [("main", root, &lock), ("added", added.0, &added.1)] {
            n += 1;
            let note = vec![(
                "note",
                commonfabric_core_protocol::argument::Argument::Handle(note.1),
            )];
            part_lookups::call(&mut owner, app, "add", n, note).await;
            for person in [1, 2] {
                eprintln!("TRACE page {page}, note {name}, person {person}");
                let mut tab = Tab::open(&server, person, app, lock).await;
                while let Ok(Some(Ok(message))) =
                    timeout(std::time::Duration::from_millis(400), tab.socket.next()).await
                {
                    if let Message::Binary(message) = message {
                        let more = paint(&mut tab.core, &message);
                        tab.painted.extend(more);
                    }
                }
                let texts = ["GONE", "Title", "Title!", "count 0", "lines 0", "Title 0"];
                let found = texts.map(|t| (t, part_lookups::times(&tab.painted, t)));
                println!("RESULT {page} page, person {person}, after adding {name:?}: {found:?}");
            }
        }
    }
    server.stop().await;
}

/// Prints the open pages that the server computes for one press of the owner.
/// Eleven people have the page open. It is not a check.
#[tokio::test]
#[ignore = "a measurement and not a check"]
async fn count_computed_pages() {
    let set = OBSERVER.set(|event| {
        if let Observation::Refresh(_) = event {
            COMPUTED.fetch_add(1, SeqCst);
        }
    });
    assert!(set.is_ok(), "Run it alone");
    let source = POLL
        .replace("type State = {", "type State = { unseen:Default<number,0>;")
        .replace(
            "export const",
            "const unseen = handler<void,State>((_,s)=>{s.unseen += 1;});\nexport const",
        )
        .replace("({\n    vote:", "({\n    unseen:unseen(s), vote:");
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    for member in 3..=12 {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut owner, space, 100 + member, grant).await;
    }
    let lock = pattern(&mut owner, space, TOPIC, 1).await;
    let title = [("title", text("Lunch"))];
    let topic = instance(&mut owner, space, &lock, 2, &title).await;
    let lock = pattern(&mut owner, space, &source, 3).await;
    let topic = [("topic", address(&server, topic))];
    let app = instance(&mut owner, space, &lock, 4, &topic).await;
    let twin = instance(&mut owner, space, &lock, 5, &topic).await;
    let mut tabs = vec![];
    for person in std::iter::once(1).chain(3..=12) {
        let mut tab = Tab::open(&server, person, app, &lock).await;
        tab.shows("0 votes").await;
        tabs.push(tab);
    }
    let presses = [
        ("a shared list", app, "vote"),
        ("a shared field that no page shows", app, "unseen"),
        ("a field of the person who presses", app, "count"),
        ("a list of the person who presses", app, "keep"),
        ("another instance of the pattern", twin, "vote"),
    ];
    for (n, (what, target, verb)) in (20..).zip(presses) {
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let before = COMPUTED.load(SeqCst);
        invoke_unit(&mut owner, target, verb, n).await;
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        let computed = COMPUTED.load(SeqCst) - before;
        println!("RESULT {what}: {computed} of {} open pages", tabs.len());
    }
    server.stop().await;
}

/// Prints who can open a page with a list that leaves out rows, for each way to
/// name its reader. It is not a check.
#[tokio::test]
#[ignore = "an experiment and not a check"]
async fn who_opens_a_page_with_a_hidden_list() {
    const PAGE: &str = r#"
import {pattern,handler,listWithSkip,UI,type AllowListingSkip,type Confidential,type CurrentPrincipal,type Default,type PatternState} from "@commonfabric/pattern-language";
type Only = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:SUBJECT}];
type State = {rows:LIST};
const add = handler<void,State>((_,s)=>{s.rows.push({text:"hidden"});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), [UI]:<main><p>open</p><ul>{listWithSkip(s.rows).map(r=><li>{r.text}</li>)}</ul></main>
}));
"#;
    let on_list = "AllowListingSkip<Confidential<Default<{text:string}[],[]>,Only>>";
    let on_text = "AllowListingSkip<Default<{text:Confidential<string,Only>}[],[]>>";
    let owner_did = format!("{:?}", key(1).did().to_string());
    let cases = [
        ("the list, current person", on_list, "CurrentPrincipal"),
        ("the list, the owner", on_list, owner_did.as_str()),
        ("the text, the owner", on_text, owner_did.as_str()),
    ];
    for (name, list, subject) in cases {
        let source = PAGE.replace("LIST", list).replace("SUBJECT", subject);
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
        let server = Server::start(dir.path(), 99).await;
        let modules = [("main.tsx", source.as_str())];
        let made = install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), true).await;
        let (frame, lock, space) = made;
        let Value::Bytes(root) = result(&frame) else {
            panic!("{frame:?}")
        };
        let root = (space.0, root.as_slice().try_into().unwrap());
        let mut owner = server.connect(1).await;
        let grant = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut owner, space, 1, grant).await;
        let added = pattern(&mut owner, space, &format!("{source} "), 2).await;
        let added = (instance(&mut owner, space, &added, 3, &[]).await, added);
        let pages = [("main", root, &lock), ("added", added.0, &added.1)];
        for rows in 0..2 {
            for (page, app, lock) in pages {
                for person in 1..=2 {
                    let url = format!("ws://{}/ws", server.addr);
                    let mut socket = socket::authenticate_url(url, person).await;
                    let view = lock.views.active["entry#Page.[UI]"];
                    let request = subscription(app.0, app.1, view);
                    let first = open_view(&mut socket, request).await;
                    let shown = if let ServerMessage::First(_) = &first {
                        let painted = paint(&mut Core::default(), &first.encode().unwrap());
                        format!(
                            "opens, open {}, hidden {}",
                            paints(&painted, "open"),
                            paints(&painted, "hidden")
                        )
                    } else {
                        format!("{first:?}")
                    };
                    println!("RESULT {name}; {rows} rows; {page} page; person {person}: {shown}");
                }
            }
            if rows == 0 {
                invoke_unit(&mut owner, root, "add", 20).await;
                invoke_unit(&mut owner, added.0, "add", 21).await;
            }
        }
        server.stop().await;
    }
}
