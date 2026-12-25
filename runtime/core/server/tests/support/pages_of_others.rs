//! What a press on something personal costs the open pages of other people. Each
//! page reads an instance that can be absent, so the directory computes it. One
//! that is always there reaches the page like its own values, through the queue.

use super::{
    instance_bindings::{address, alice, field_reference, instance, open_view, pattern, text},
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

/// Shows the title of another instance, or that it is gone.
const TITLE: &str = r#"
import {pattern,isUnavailable,UI,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{card?:InstanceRef<{title:string}>}>)=>({
    [UI]:<b>{s.card===undefined||isUnavailable(s.card.title)?"gone":`title ${s.card.title}`}</b>
}));
"#;

/// The root of a Home, which offers a value of the person who looks at it.
const HOME: &str = r#"
import {pattern,handler,type Default,type PatternState,type PerUser} from "@commonfabric/pattern-language";
type State = {mine:PerUser<Default<number,0>>};
const count = handler<void,State>((_,s)=>{s.mine += 1;});
export const Page = pattern((s:PatternState<State>)=>({count:count(s), shown:`mine ${s.mine}`}));
"#;

/// Looks a value up in the Home. The instance that can be absent makes the
/// directory compute the page.
const LOOKUP: &str = r#"
import {pattern,isUnavailable,UI,type InstanceRef,type PatternState,type Wish} from "@commonfabric/pattern-language";
type State = {topic?:InstanceRef<{title:string}>; shown?:Wish<string,"home","shown">};
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<main><b>{s.shown===undefined||isUnavailable(s.shown)?"nothing":`home ${s.shown}`}</b>
        <p>{s.topic===undefined||isUnavailable(s.topic.title)?"no topic":s.topic.title}</p></main>
}));
"#;

/// Sends its votes to a poll.
const VOTER: &str = r#"
import {pattern,handler,type InstanceRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type State = {poll:InstanceRef<{vote:Verb<void>}>};
const vote = handler<void,State>((_,s)=>{s.poll.vote();});
export const Page = pattern((s:PatternState<State>)=>({vote:vote(s)}));
"#;

/// The pages that the server computed for a change.
static COMPUTED: AtomicUsize = AtomicUsize::new(0);

/// Counts in this process, which must run nothing else.
fn observe() {
    let set = OBSERVER.set(|event| {
        if let Observation::Refresh(_) = event {
            COMPUTED.fetch_add(1, SeqCst);
        }
    });
    assert!(set.is_ok());
}

/// With `CF_CHECK_LOADS`, the server also computes the pages that it otherwise
/// leaves out, and some pages twice, and compares the results.
fn checked() -> bool {
    std::env::var_os("CF_CHECK_LOADS").is_some()
}

struct Tab {
    person: u8,
    socket: Socket,
    core: Core,
    painted: Vec<u8>,
}

impl Tab {
    async fn open(server: &Server, person: u8, app: Space, lock: &PlanLock) -> Self {
        Self::reading_for(server, person, None, app, lock).await
    }

    /// Opens a page in a session that can have a grant to read for somebody.
    async fn reading_for(
        server: &Server,
        person: u8,
        grant: Option<&[u8]>,
        app: Space,
        lock: &PlanLock,
    ) -> Self {
        // A connection of another kind gets rows, which the browser cannot read.
        let url = format!("ws://{}/ws", server.addr);
        let (mut socket, _) = socket::open_with_reader(url, person, socket::browser(), grant).await;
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

/// A space where people 1, 3, 4 and 5 may write, with an instance of `POLL`.
struct Poll {
    owner: Socket,
    space: Space,
    topic: [(&'static str, Value); 1],
    app: Space,
    lock: PlanLock,
}

async fn poll(server: &Server) -> Poll {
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
    Poll {
        owner,
        space,
        topic,
        app,
        lock,
    }
}

#[tokio::test]
async fn a_personal_press_computes_only_the_pages_of_that_person() {
    if !plan_loads::alone() {
        return;
    }
    observe();
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let Poll {
        mut owner,
        app,
        lock,
        ..
    } = poll(&server).await;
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
        // The two tabs of one person can share a computed page.
        let expected = if checked() {
            4 * 4..=usize::MAX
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
    if !plan_loads::alone() {
        return;
    }
    observe();
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let Poll {
        mut owner,
        space,
        app,
        ..
    } = poll(&server).await;
    let lock = pattern(&mut owner, space, READER, 5).await;
    let there = [("poll", address(&server, app))];
    let reader = instance(&mut owner, space, &lock, 6, &there).await;
    let mut tabs = vec![];
    for person in [1, 3] {
        let mut tab = Tab::open(&server, person, reader, &lock).await;
        tab.shows("reads mine 0").await;
        tabs.push(tab);
    }
    let before = COMPUTED.load(SeqCst);
    for n in 1..=2 {
        invoke_unit(&mut owner, app, "count", 10 + n).await;
        tabs[0].shows(&format!("reads mine {n}")).await;
    }
    let mut other = server.connect(3).await;
    invoke_unit(&mut other, app, "count", 20).await;
    tabs[1].shows("reads mine 1").await;
    let computed = COMPUTED.load(SeqCst) - before;
    if checked() {
        assert!(computed >= 3 * 2, "{computed} pages");
    } else {
        assert_eq!(computed, 3);
    }
    server.stop().await;
}

/// Instances of one pattern keep their rows in the same tables.
#[tokio::test]
async fn a_press_in_one_instance_computes_no_page_of_another() {
    if !plan_loads::alone() {
        return;
    }
    observe();
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let Poll {
        mut owner,
        space,
        topic,
        app,
        lock,
    } = poll(&server).await;
    let other = instance(&mut owner, space, &lock, 5, &topic).await;
    let voter = pattern(&mut owner, space, VOTER, 6).await;
    let there = [("poll", address(&server, app))];
    let voter = instance(&mut owner, space, &voter, 7, &there).await;
    let mut tabs = vec![];
    for (person, app) in [(1, app), (3, app), (1, other), (3, other)] {
        let mut tab = Tab::open(&server, person, app, &lock).await;
        tab.shows("0 votes").await;
        tabs.push(tab);
    }
    let before = COMPUTED.load(SeqCst);
    for n in 1..=3 {
        // The last vote comes from an instance of another pattern.
        let sender = if n == 3 { voter } else { app };
        invoke_unit(&mut owner, sender, "vote", 10 + n).await;
        for tab in &mut tabs[..2] {
            tab.shows(&format!("{n} votes")).await;
        }
    }
    invoke_unit(&mut owner, other, "vote", 20).await;
    for tab in &mut tabs[2..] {
        tab.shows("1 votes").await;
    }
    let computed = COMPUTED.load(SeqCst) - before;
    if checked() {
        assert!(computed >= 4 * 2, "{computed} pages");
    } else {
        assert_eq!(computed, 4 * 2);
    }
    server.stop().await;
}

/// The title of the card is a field of a third instance. While that field is
/// empty, the card fails, and the page shows this in its place.
#[tokio::test]
async fn a_page_follows_what_a_failed_instance_on_it_reads() {
    let dir = tempfile::tempdir().unwrap();
    let link = field_reference(dir.path(), alice(), None).await;
    let mut owner = link.server.connect(1).await;
    let lock = pattern(&mut owner, link.target, TITLE, 15).await;
    let card = [("card", address(&link.server, link.consumer))];
    let app = instance(&mut owner, link.target, &lock, 16, &card).await;
    let mut tab = Tab::open(&link.server, 1, app, &lock).await;
    tab.shows("title bound").await;
    let mut writer = link.writer().await;
    link.write(&mut writer, 17, "entry#clear").await;
    tab.shows("gone").await;
    link.write(&mut writer, 18, "entry#rename").await;
    tab.shows("title updated").await;
    link.server.stop().await;
}

/// A session that reads for a person can show their own values on a page in
/// their Home. Such a page follows that person, and so does their own page.
#[tokio::test]
async fn a_page_in_a_home_follows_the_person_it_is_read_for() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", HOME)];
    let made = install_instance(&server, 1, "main.tsx", &modules, |_| [].into(), true);
    let (frame, _, space) = made.await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let home: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 20, grant).await;
    let lock = pattern(&mut owner, space, LOOKUP, 21).await;
    let app = instance(&mut owner, space, &lock, 22, &[]).await;
    let grant = super::observations::read_grant(1, false);
    let mut own = Tab::open(&server, 1, app, &lock).await;
    let mut reader = Tab::reading_for(&server, 2, Some(&grant), app, &lock).await;
    for tab in [&mut own, &mut reader] {
        tab.shows("home mine 0").await;
    }
    for n in 1..=2 {
        invoke_unit(&mut owner, home, "count", 30 + n).await;
        for tab in [&mut own, &mut reader] {
            tab.shows(&format!("home mine {n}")).await;
        }
    }
    server.stop().await;
}
