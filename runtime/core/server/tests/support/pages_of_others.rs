//! What a press on something personal costs the open pages of other people. A
//! page that reads an instance that can be absent runs in the directory.
//! A page with only its own values runs in the queue.

use super::{
    instance_bindings::{
        address, alice, field_reference, instance, invoke_when_free, open_view, pattern, text,
    },
    part_lookups::paints,
    socket::paint,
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
    mine:PerUser<Default<number,0>>; own:PerUser<Default<{text:string; rank:number}[],[]>>;
};
const vote = handler<void,State>((_,s)=>{s.votes.push({text:"yes"});});
const count = handler<void,State>((_,s)=>{s.mine += 1;});
const keep = handler<void,State>((_,s)=>{s.own.push({text:"kept",rank:s.own.length});});
const both = handler<void,State>((_,s)=>{s.mine += 1; s.votes.push({text:"no"});});
export const Page = pattern((s:PatternState<State>)=>({
    latest:s.own.toSorted((a,b)=>b.rank-a.rank).slice(0,2),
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
        let socket = Self::connect(server, person).await;
        Self::load(socket, person, app, lock, false).await
    }

    async fn connect(server: &Server, person: u8) -> Socket {
        // A connection of another kind gets rows, which the browser cannot read.
        let url = format!("ws://{}/ws", server.addr);
        let kind = socket::browser();
        socket::open_with_reader(url, person, kind, None).await.0
    }

    /// Opens a page on a connection. The server can add its drawing of the page.
    async fn load(
        mut socket: Socket,
        person: u8,
        app: Space,
        lock: &PlanLock,
        drawn: bool,
    ) -> Self {
        let request = subscription(app.0, app.1, lock.views.active["entry#Page.[UI]"]);
        let Ok(ClientMessage::Subscribe(mut request)) = ClientMessage::decode(&request) else {
            panic!("a subscription")
        };
        request.include_changes = drawn;
        let request = ClientMessage::Subscribe(request).encode().unwrap();
        let reply = open_view(&mut socket, request).await;
        let ServerMessage::First(first) = &reply else {
            panic!("{reply:?}")
        };
        assert_eq!(first.changes.is_some(), drawn);
        let mut core = Core::default();
        // The browser paints the drawing itself, and its core only the rest.
        let mut painted = first.changes.clone().unwrap_or_default();
        painted.extend(paint(&mut core, &reply.encode().unwrap()));
        Self {
            person,
            socket,
            core,
            painted,
        }
    }

    /// Waits until the page has painted a text, and forgets what it painted.
    async fn shows(&mut self, text: &str) {
        self.painted(text).await;
        self.painted.clear();
    }

    /// Waits until the page has painted a text.
    async fn painted(&mut self, text: &str) {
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
    // The list has an order index as well as its owner index. Changes must
    // reach both tabs of its owner even with only one entry per added row.
    for (event, count) in [(52, 1), (53, 2)] {
        invoke_unit(&mut other, app, "keep", event).await;
        tabs[2].shows(&format!("own {count}")).await;
    }
    invoke_unit(&mut owner, app, "keep", 54).await;
    for tab in &mut tabs[..2] {
        tab.shows("own 4").await;
    }
    Tab::open(&server, 1, app, &lock)
        .await
        .shows("mine 4")
        .await;
    server.stop().await;
    let path = sharded_path(&dir.path().join("directory/data"), app.0).join("space.sqlite");
    let store = commonfabric_core_store::binding::Store::open(&path).unwrap();
    let head = store
        .read(|s| s.instance(commonfabric_core_ir::identity::Id::from_bytes(app.1)))
        .unwrap()
        .unwrap();
    let relation = lock.relations.active["entry#Page.own"];
    let key = commonfabric_core_store::schema::RelationKey {
        lineage: head.lineage,
        relation: commonfabric_core_ir::plan::RelationId(relation),
    };
    assert!(store.indexes(key).unwrap().len() > 1);
    drop(store);
    let db = rusqlite::Connection::open(path).unwrap();
    let changes: (u32, u32) = db.query_row(
        "SELECT count(*), count(DISTINCT id) FROM change_index WHERE relation = ? AND part <> 0",
        [relation],
        |r| Ok((r.get(0)?, r.get(1)?)),
    ).unwrap();
    assert_eq!(changes, (6, 6));
}

/// The space queue computes this page directly. A shared edit reaches both
/// people, including when the same event also changes a personal value.
#[tokio::test]
async fn a_queued_page_keeps_each_persons_counter_beside_the_shared_votes() {
    if !plan_loads::alone() {
        return;
    }
    static VISITOR: AtomicUsize = AtomicUsize::new(0);
    let set = OBSERVER.set(|event| {
        if let Observation::QueuedProjection(person) = event
            && person == id(3)
        {
            VISITOR.fetch_add(1, SeqCst);
        }
    });
    assert!(set.is_ok());
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(3), Role::Writer);
    commit(&mut owner, space, 10, grant).await;
    let source = POLL
        .replace("topic?:InstanceRef<{title:string}>;", "")
        .replace(r#"<p>{s.topic===undefined||isUnavailable(s.topic.title)?"no topic":s.topic.title}</p>"#, "");
    let lock = pattern(&mut owner, space, &source, 11).await;
    let app = instance(&mut owner, space, &lock, 12, &[]).await;
    let mut first = Tab::open(&server, 1, app, &lock).await;
    let mut other = Tab::open(&server, 3, app, &lock).await;
    first.shows("mine 0").await;
    other.shows("mine 0").await;
    let before = VISITOR.load(SeqCst);
    invoke_unit(&mut owner, app, "count", 13).await;
    first.shows("mine 1").await;
    invoke_unit(&mut owner, app, "both", 14).await;
    first.painted("mine 2").await;
    first.shows("1 votes").await;
    other.painted("1 votes").await;
    // Only the second press concerns the visitor.
    assert_eq!(VISITOR.load(SeqCst) - before, 1);
    assert!(!paints(&other.painted, "mine 1"));
    assert!(!paints(&other.painted, "mine 2"));
    let mut writer = server.connect(3).await;
    invoke_unit(&mut writer, app, "count", 15).await;
    other.shows("mine 1").await;
    Tab::open(&server, 1, app, &lock)
        .await
        .shows("mine 2")
        .await;
    server.stop().await;
}

/// The first answer can hold the server's drawing of the page. Changes that come
/// before, during and after that answer all reach the page.
#[tokio::test]
async fn a_page_that_opens_during_presses_shows_all_of_them() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let Poll {
        mut owner,
        app,
        lock,
        ..
    } = poll(&server).await;
    let mut other = server.connect(3).await;
    let mut same = server.connect(4).await;
    // The numbers have one digit, so that no text is a part of a later one.
    for n in 1..=9 {
        let page = Tab::connect(&server, 4).await;
        let votes = unit_event(&mut owner, app, "vote", 10 + n).await;
        let theirs = unit_event(&mut other, app, "count", 30 + n).await;
        let own = unit_event(&mut same, app, "count", 50 + n).await;
        let presses = async {
            let vote = invoke_when_free(&mut owner, votes).await;
            let count = invoke_when_free(&mut other, theirs).await;
            [vote, count, invoke_when_free(&mut same, own).await]
        };
        let opening = Tab::load(page, 4, app, &lock, true);
        let (mut page, replies) = match n % 3 {
            0 => (opening.await, presses.await),
            1 => {
                let replies = presses.await;
                (opening.await, replies)
            }
            _ => tokio::join!(opening, presses),
        };
        for reply in &replies {
            assert_eq!(result(reply), &Value::Unit);
        }
        page.painted(&format!("{n} votes")).await;
        page.painted(&format!("mine {n}")).await;
    }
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

/// The page finds the value through the root of the Home, which is another
/// instance. A page that reads for the owner also needs a refresh. The
/// projection decides what that reader sees.
#[tokio::test]
async fn a_page_in_a_home_follows_what_it_looks_up_there() {
    if !plan_loads::alone() {
        return;
    }
    observe();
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
    let lock = pattern(&mut owner, space, LOOKUP, 21).await;
    let app = instance(&mut owner, space, &lock, 22, &[]).await;
    let mut tab = Tab::open(&server, 1, app, &lock).await;
    let grant = observations::read_grant(1, false);
    let url = format!("ws://{}/ws", server.addr);
    let (socket, _) = socket::open_with_reader(url, 2, socket::browser(), Some(&grant)).await;
    let mut reader = Tab::load(socket, 2, app, &lock, false).await;
    tab.shows("home mine 0").await;
    reader.shows("no topic").await;
    let before = COMPUTED.load(SeqCst);
    for n in 1..=2 {
        invoke_unit(&mut owner, home, "count", 30 + n).await;
        tab.shows(&format!("home mine {n}")).await;
    }
    server.stop().await;
    let computed = COMPUTED.load(SeqCst) - before;
    // Two different principals, each refreshed for both presses. The load
    // check can evaluate a page again to compare it with a full scan.
    if checked() {
        assert!(computed >= 4, "{computed} pages");
    } else {
        assert_eq!(computed, 4);
    }
}
