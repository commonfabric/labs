//! Upgrades of the lineage behind a space's root, saved by an owner.

use super::instance_bindings::{bind_input, instance, intern, pattern};
use super::*;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_protocol::administration::LockEdit;
use commonfabric_core_store::instances::ExternalInstance;
use std::path::Path;

const FIRST: &str = r#"
import {pattern,handler,type PatternState,type Default,UI} from "@commonfabric/pattern-language";
type State = {SCALAR items:Default<{title:string}[],[]>; dropped:Default<{title:string}[],[]>};
const Card = pattern((s:PatternState<{title:string}>)=>({[UI]: <p>{s.title}</p>}));
const add = handler<void,State>((_,s)=>{s.items.push({title:"first"}); s.dropped.push({title:"gone"});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), [UI]: <main>{s.items.map(item=><Card title={item.title}/>)}</main>
}));
"#;

/// Drops a list and adds state of every kind and scope. A child component
/// gains an input too. The client supplies the default of the session's draft,
/// so the server only has to resolve that input.
const SECOND: &str = r#"
import {pattern,handler,type PatternState,type Default,type Members,type PerSession,type PerUser,UI} from "@commonfabric/pattern-language";
interface Named { label:string }
type State = {SCALAR MEMBERS items:Default<{title:string; done:Default<boolean,false>}[],[]>;
    tracks:Default<{name:string}[],[]>; note:Default<string,"initial note">; heading?:string;
    mine:PerUser<Default<string,"initial mine">>; draft:PerSession<Default<string,"initial draft">>};
const Card = pattern((s:PatternState<{title:string; note:string}>)=>({[UI]: <p>{s.title}<b>{s.note}</b></p>}));
const add = handler<void,Pick<State,"items">>((_,s)=>{s.items.push({title:"first"});});
const change = handler<void,Pick<State,"tracks"|"note"|"mine">>((_,s)=>{
    s.tracks.push({name:"new track"}); s.note = "changed note"; s.mine = "changed mine";
});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), change:change(s), titles:s.items.map(i=>i.title), tracks:s.tracks.map(t=>t.name),
    note:s.note, mine:s.mine, heading:s.heading ?? "no heading",
    [UI]: <main>TITLE<h1>{s.heading ?? "no heading"}</h1><h2>{s.note}</h2><h3>{s.mine}</h3><h4>{s.draft}</h4>
        {s.items.map(item=><Card title={item.title} note={s.note}/>)}CARDS</main>
}));
"#;

/// What the first revision already stores as a scalar of the space.
#[derive(Clone, Copy, PartialEq)]
enum Title {
    /// No scalar. The second revision adds a member collection beside its own.
    Missing,
    Defaulted,
    Bound,
}

impl Title {
    fn source(self, template: &str) -> String {
        let (scalar, shown) = match self {
            Self::Missing => ("", ""),
            Self::Defaulted => (r#"title:Default<string,"board">;"#, "{s.title}"),
            Self::Bound => ("title:string;", "{s.title}"),
        };
        let (members, cards) = match self {
            Self::Missing => (
                "cards:Members<Named>;",
                "{s.cards.map(card=><b>{card.label}</b>)}",
            ),
            _ => ("", ""),
        };
        template
            .replace("SCALAR", scalar)
            .replace("MEMBERS", members)
            .replace("TITLE", shown)
            .replace("CARDS", cards)
    }

    fn text(self) -> &'static [&'static str] {
        match self {
            Self::Missing => &[],
            Self::Defaulted => &["board"],
            Self::Bound => &["bound"],
        }
    }
}

fn text(value: &str) -> Value {
    Value::text(&value.into())
}

fn view(lock: &PlanLock, name: &str) -> u32 {
    lock.views.active[&format!("entry#Page.{name}")]
}

fn input(lock: &PlanLock, name: &str) -> u32 {
    lock.exports.active[&format!("input:entry#Page.{name}")]
}

/// The names that belong to the dropped list.
const DROPPED: &[(&str, &str)] = &[
    ("relations", "entry#Page.dropped"),
    ("derivedSites", "entry#add/row-create:dropped"),
    ("exports", "input:entry#Page.dropped"),
];

/// The revision that a save replaces, and the ID of the save's event.
struct Saved {
    revision: u64,
    id: u8,
}

const FIRST_SAVE: Saved = Saved {
    revision: 1,
    id: 21,
};

/// Saves the next revision.
async fn upgrade(
    owner: &mut Socket,
    space: [u8; 32],
    source: String,
    lock: &PlanLock,
    retired: &[(&str, &str)],
    saved: Saved,
) -> PlanLock {
    let (saved, _) = save_message(
        owner,
        SourceMessage::SavePattern {
            request_id: 5,
            space: space.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Update,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source)].into(),
                lock: Some(lock.to_json().unwrap().into_bytes()),
            },
        },
        Options {
            edits: retired
                .iter()
                .map(|&(section, name)| LockEdit {
                    section: section.into(),
                    name: name.into(),
                    rename_to: None,
                })
                .collect(),
            ..options(saved.id, Condition::ExpectedRevision(saved.revision))
        },
    )
    .await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap()
}

/// The stored installations, which a running server keeps locked for writing.
fn installations(dir: &Path, space: [u8; 32]) -> Vec<Vec<u8>> {
    let path = sharded_path(&dir.join("directory/data"), space).join("space.sqlite");
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let mut rows = db
        .prepare("SELECT v FROM meta WHERE k LIKE 'installation/%'")
        .unwrap();
    let rows = rows.query_map([], |row| row.get(0)).unwrap();
    rows.collect::<Result<_, _>>().unwrap()
}

/// Opens the page as a browser does and checks the text in its first message.
/// Returns that message's rows.
async fn shows(server: &Server, viewer: u8, app: Space, page: u32, expected: &[&str]) -> Vec<u8> {
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
    let bytes = exchange(&mut tab, subscription(app.0, app.1, page)).await;
    let reply = ServerMessage::decode(&bytes).unwrap();
    let ServerMessage::First(first) = reply else {
        panic!("{reply:?}")
    };
    for value in expected {
        assert!(
            contains_value(&first.rows, text(value)),
            "The page lacks {value:?}"
        );
    }
    first.rows
}

struct Upgraded {
    server: Server,
    app: Space,
    lock: PlanLock,
}

/// Installs the first revision, uses it, then saves the second.
async fn upgraded(dir: &Path, title: Title, rooted: bool) -> Upgraded {
    let server = Server::start(dir, 99).await;
    let source = title.source(FIRST);
    let (frame, lock, space) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", &source)],
        |lock| match title {
            Title::Bound => [(input(lock, "title"), text("bound"))].into(),
            _ => Default::default(),
        },
        rooted,
    )
    .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app: Space = (space.0, instance.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "add", 20).await;
    shows(&server, 2, app, view(&lock, "[UI]"), &["first"]).await;
    // A save does not rewrite the installation, so an upgraded root is always
    // read with the one its first revision stored.
    let before = installations(dir, app.0);
    assert_eq!(before.len(), usize::from(rooted && title != Title::Bound));
    let lock = upgrade(
        &mut owner,
        app.0,
        title.source(SECOND),
        &lock,
        DROPPED,
        FIRST_SAVE,
    )
    .await;
    assert_eq!(installations(dir, app.0), before);
    Upgraded { server, app, lock }
}

/// Checks the second revision before and after a verb writes its new state and
/// across a restart. A root can be opened, or read and called, first.
async fn check_upgrade(title: Title, rooted: bool, open_first: bool) {
    let dir = tempfile::tempdir().unwrap();
    let Upgraded {
        mut server,
        app,
        lock,
    } = upgraded(dir.path(), title, rooted).await;
    let page = view(&lock, "[UI]");
    let mut sessions = [server.connect(1).await, server.connect(2).await];
    if open_first {
        let shown = [title.text(), &["first", "initial note", "initial mine"]].concat();
        shows(&server, 2, app, page, &shown).await;
    }
    // These sessions stay connected while the page opens.
    reads(&mut sessions, app, &lock, "initial note", "initial mine").await;
    invoke_unit(&mut sessions[0], app, "change", 30).await;
    for restarted in [false, true] {
        if restarted {
            server.stop().await;
            server = Server::start(dir.path(), 99).await;
            sessions = [server.connect(1).await, server.connect(2).await];
        }
        reads(&mut sessions, app, &lock, "changed note", "changed mine").await;
        let rows = rows(&mut sessions[0], app, view(&lock, "tracks"), None).await;
        assert_value(&rows, text("new track"));
        for (viewer, mine) in [(1, "changed mine"), (2, "initial mine")] {
            let shown = [title.text(), &["first", "changed note", mine]].concat();
            shows(&server, viewer, app, page, &shown).await;
        }
    }
    server.stop().await;
}

/// Reads the views of the second revision as two people. Only the first has
/// changed their own state.
async fn reads(sessions: &mut [Socket; 2], app: Space, lock: &PlanLock, note: &str, mine: &str) {
    for (session, mine) in sessions.iter_mut().zip([mine, "initial mine"]) {
        for (name, value) in [
            ("titles", "first"),
            ("note", note),
            ("mine", mine),
            ("heading", "no heading"),
        ] {
            let rows = rows(session, app, view(lock, name), None).await;
            assert_value(&rows, text(value));
        }
    }
}

#[tokio::test]
async fn a_saved_revision_adds_the_first_scalars_and_members_of_a_root() {
    check_upgrade(Title::Missing, true, true).await;
}

#[tokio::test]
async fn an_upgraded_root_takes_calls_before_its_page_opens() {
    check_upgrade(Title::Missing, true, false).await;
}

#[tokio::test]
async fn a_saved_revision_adds_scalars_beside_those_of_a_root() {
    check_upgrade(Title::Defaulted, true, true).await;
}

// A bound root and an ordinary instance store no installation. They show that
// the same upgrade works where every input comes from the lock.
#[tokio::test]
async fn a_saved_revision_adds_state_to_a_bound_root() {
    check_upgrade(Title::Bound, true, true).await;
}

#[tokio::test]
async fn a_saved_revision_adds_state_to_an_ordinary_instance() {
    check_upgrade(Title::Missing, false, true).await;
}

const TEXT: &str = r#"
import {pattern,type Default,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type State = {title:TITLE; body:Text};
export const Page = pattern((s:PatternState<State>)=>({
    body:s.body.length === 0 ? "empty" : "filled", [UI]: <main>{s.title}<p>{s.body.slice(0)}</p></main>
}));
"#;

/// A text without a default needs no value when a root is made.
async fn check_text(title: &str, bound: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let bindings = |lock: &PlanLock| {
        let title = bound.then(|| (input(lock, "title"), text("bound")));
        title.into_iter().collect()
    };
    let source = TEXT.replace("TITLE", title);
    let modules = [("main.tsx", source.as_str())];
    let (frame, lock, space) =
        install_instance(&server, 10, "main.tsx", &modules, bindings, true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app: Space = (space.0, root.as_slice().try_into().unwrap());
    for _ in 0..2 {
        let mut owner = server.connect(1).await;
        let rows = rows(&mut owner, app, view(&lock, "body"), None).await;
        assert_value(&rows, text("empty"));
        shows(&server, 1, app, view(&lock, "[UI]"), &["bound"]).await;
        server.stop().await;
        server = Server::start(dir.path(), 99).await;
    }
    server.stop().await;
}

#[tokio::test]
async fn a_bound_root_opens_with_an_empty_collaborative_text() {
    check_text("string", true).await;
}

#[tokio::test]
async fn a_root_without_bindings_opens_with_an_empty_collaborative_text() {
    check_text(r#"Default<string,"bound">"#, false).await;
}

const LIST: &str = r#"
import {pattern,type PatternState,type Default,type PerUser,UI} from "@commonfabric/pattern-language";
type State = {SCALAR items:Default<{title:string}[],[]>};
export const Page = pattern((s:PatternState<State>)=>({[UI]: <p>{s.items.length}</p>}));
"#;

const LINKED: &str = r#"
import {pattern,handler,type PatternState,type Default,type InstanceRef,type Members,type PerUser,UI} from "@commonfabric/pattern-language";
interface Named { label:string }
type State = {SCALAR items:Default<{title:string}[],[]>; note:Default<string,"initial note">; card?:InstanceRef<{title:string}>};
const change = handler<void,Pick<State,"note">>((_,s)=>{s.note = "changed note";});
export const Page = pattern((s:PatternState<State>)=>({
    change:change(s), linked:s.card === undefined ? "absent" : "present",
    [UI]: <p>{s.note}{s.card === undefined ? "no card" : "card"}SHOWN</p>
}));
"#;

const CARD: &str = r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title, [UI]: <p>{s.title}</p>}));
"#;

const MINE: &str = r#"mine:PerUser<Default<string,"initial mine">>;"#;

/// What stores the shared row after an instance is bound.
#[derive(PartialEq)]
enum First {
    Page,
    Verb,
}

/// Binds the optional input that the second revision adds, before any page of
/// that revision opens. A shared scalar of the first revision already has a
/// row, which the bind writes. Otherwise the page or a verb stores the row, as
/// `first` says, and the row has to keep the bound instance. `scalar` is in the
/// first revision, and `added` and `shown` are in the second one.
async fn check_bound(first: First, scalar: &str, added: &str, shown: &str) {
    let source = LIST.replace("SCALAR", scalar);
    let linked_source = LINKED.replace("SCALAR", added).replace("SHOWN", shown);
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", source.as_str())];
    let (frame, lock, space) =
        install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let lock = upgrade(&mut owner, app.0, linked_source, &lock, &[], FIRST_SAVE).await;
    let card = pattern(&mut owner, space, CARD, 40).await;
    let card = instance(&mut owner, space, &card, 41, &[("title", text("present"))]).await;
    let linked = view(&lock, "linked");
    assert_value(&rows(&mut owner, app, linked, None).await, text("absent"));

    let input = input(&lock, "card");
    bind_input(&mut owner, space, app.1, input, 42, Value::Ref(card.1)).await;
    assert_value(&rows(&mut owner, app, linked, None).await, text("present"));
    let note = if first == First::Verb {
        invoke_unit(&mut owner, app, "change", 44).await;
        "changed note"
    } else {
        "initial note"
    };
    for _ in 0..2 {
        let page = shows(&server, 1, app, view(&lock, "[UI]"), &[note]).await;
        assert_value(&page, Value::Ref(card.1));
        let mut owner = server.connect(1).await;
        assert_value(&rows(&mut owner, app, linked, None).await, text("present"));
        server.stop().await;
        server = Server::start(dir.path(), 99).await;
    }
    if added.contains("Members") {
        // The next revision drops the collection. The instance stays bound.
        let mut owner = server.connect(1).await;
        let source = LINKED.replace("SCALAR", "").replace("SHOWN", "");
        let retired = [("exports", "input:entry#Page.cards")];
        let next = Saved {
            revision: 2,
            id: 43,
        };
        let lock = upgrade(&mut owner, app.0, source, &lock, &retired, next).await;
        for _ in 0..2 {
            let page = shows(&server, 1, app, view(&lock, "[UI]"), &[note]).await;
            assert_value(&page, Value::Ref(card.1));
            let mut owner = server.connect(1).await;
            let rows = rows(&mut owner, app, view(&lock, "linked"), None).await;
            assert_value(&rows, text("present"));
            server.stop().await;
            server = Server::start(dir.path(), 99).await;
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn an_upgraded_root_keeps_an_instance_bound_before_its_first_scalar_row() {
    check_bound(First::Page, "", "", "").await;
}

#[tokio::test]
async fn a_verb_that_stores_the_first_scalar_row_keeps_the_bound_instance() {
    check_bound(First::Verb, "", "", "").await;
}

#[tokio::test]
async fn an_upgraded_root_keeps_an_instance_bound_before_its_first_shared_row() {
    check_bound(First::Page, MINE, MINE, "{s.mine}").await;
}

#[tokio::test]
async fn an_upgraded_root_keeps_an_instance_bound_beside_a_member_collection() {
    let shown = "{s.cards.map(card=><b>{card.label}</b>)}";
    check_bound(First::Page, "", "cards:Members<Named>;", shown).await;
}

#[tokio::test]
async fn an_upgraded_root_keeps_an_instance_bound_to_its_existing_scalar_row() {
    let note = r#"note:Default<string,"initial note">;"#;
    check_bound(First::Page, note, "", "").await;
}

const OWN: &str = r#"
import {pattern,handler,type PatternState,type Default,type InstanceRef,type PerUser,UI} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; mine:PerUser<Default<string,"initial mine">>;
    card?:PerUser<InstanceRef<{title:string}>>};
const change = handler<void,Pick<State,"mine">>((_,s)=>{s.mine = "changed mine";});
export const Page = pattern((s:PatternState<State>)=>({
    change:change(s), linked:s.card === undefined ? "absent" : "present",
    [UI]: <p>{s.mine}{s.card === undefined ? "no card" : "card"}</p>
}));
"#;

/// An instance bound to an input that each person has is in the first row of
/// everyone who had none, also of a person who comes later. With `open`, two
/// people see the page before the instance is bound.
async fn check_own(open: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let source = LIST.replace("SCALAR", "");
    let modules = [("main.tsx", source.as_str())];
    let (frame, lock, space) =
        install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let lock = upgrade(&mut owner, app.0, OWN.into(), &lock, &[], FIRST_SAVE).await;
    let card = pattern(&mut owner, space, CARD, 40).await;
    let card = instance(&mut owner, space, &card, 41, &[("title", text("present"))]).await;
    let (page, linked) = (view(&lock, "[UI]"), view(&lock, "linked"));
    if open {
        for viewer in [1, 2] {
            shows(&server, viewer, app, page, &["initial mine"]).await;
        }
    }
    let input = input(&lock, "card");
    bind_input(&mut owner, space, app.1, input, 42, Value::Ref(card.1)).await;
    // The first person stores their row after the instance is bound.
    invoke_unit(&mut owner, app, "change", 44).await;
    for _ in 0..2 {
        for (viewer, mine) in [(1, "changed mine"), (2, "initial mine")] {
            let mut session = server.connect(viewer).await;
            let read = rows(&mut session, app, linked, None).await;
            assert_value(&read, text("present"));
            let first = shows(&server, viewer, app, page, &[mine]).await;
            assert_value(&first, Value::Ref(card.1));
        }
        server.stop().await;
        server = Server::start(dir.path(), 99).await;
    }
    server.stop().await;
}

#[tokio::test]
async fn everyone_gets_an_instance_bound_to_an_input_of_their_own() {
    check_own(false).await;
}

#[tokio::test]
async fn everyone_gets_an_instance_bound_while_the_page_is_open() {
    check_own(true).await;
}

const WISHED: &str = r#"
import {pattern,type PatternState,type Default,type InstanceRef,UI} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; note:Default<string,"initial note">; card?:InstanceRef<{title:string}>};
export const Page = pattern((s:PatternState<State>)=>({card:s.card, [UI]: <p>{s.note}</p>}));
"#;

const WISHING: &str = r#"
import {pattern,type PatternState,type InstanceRef,type Wish} from "@commonfabric/pattern-language";
type State = {card?:Wish<InstanceRef<{title:string}>,"home","card">};
export const Page = pattern((s:PatternState<State>)=>({title:s.card === undefined ? "missing" : s.card.title}));
"#;

/// Another space reads the bound instance through the home, before and after
/// the home stores the row that holds it. The instance is in a third space.
#[tokio::test]
async fn a_wish_follows_an_instance_bound_before_a_homes_first_scalar_row() {
    let dir = tempfile::tempdir().unwrap();
    let policy = serde_json::json!({
        "creators": {(did(&id(1))): 3}, "sender_role": true, "invitation_lifetime_ms": 60_000,
    });
    std::fs::write(dir.path().join("creation.json"), policy.to_string()).unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let source = LIST.replace("SCALAR", "");
    let modules = [("main.tsx", source.as_str())];
    let (frame, lock, space) =
        install_instance(&server, 1, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let home: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let lock = upgrade(&mut owner, home.0, WISHED.into(), &lock, &[], FIRST_SAVE).await;

    let modules = [("main.tsx", WISHING)];
    let (frame, wishing, reader) =
        install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), false).await;
    let Value::Bytes(reading) = result(&frame) else {
        panic!("{frame:?}")
    };
    let reader: Space = (reader.0, reading.as_slice().try_into().unwrap());
    let title = view(&wishing, "title");
    assert_value(
        &rows(&mut owner, reader, title, None).await,
        text("missing"),
    );

    let cards = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let card = pattern(&mut owner, cards, CARD, 40).await;
    let card = instance(&mut owner, cards, &card, 41, &[("title", text("present"))]).await;
    let address = format!(
        "cf://{}/{}/cfrow1:{}",
        server.addr,
        did(&card.0),
        hex::encode(card.1)
    );
    bind_input(
        &mut owner,
        space,
        home.1,
        input(&lock, "card"),
        42,
        text(&address),
    )
    .await;
    assert_value(
        &rows(&mut owner, reader, title, None).await,
        text("present"),
    );
    shows(&server, 1, home, view(&lock, "[UI]"), &["initial note"]).await;
    for _ in 0..2 {
        let mut owner = server.connect(1).await;
        assert_value(
            &rows(&mut owner, reader, title, None).await,
            text("present"),
        );
        server.stop().await;
        server = Server::start(dir.path(), 99).await;
    }
    server.stop().await;
}

/// A session that reads: a person's own, or one that the first person limits
/// to what everyone may read.
#[derive(Clone, Copy, Debug)]
enum Reader {
    Person(u8),
    Limited,
}

impl Reader {
    async fn connect(self, server: &Server) -> Socket {
        let Self::Person(n) = self else {
            let scope = Scope {
                reads: Some(vec![]),
                ..Scope::ALL
            };
            let scope = Some(scope.encode().unwrap());
            let (session, control) = server.scoped(1, vec![], scope).await;
            assert!(matches!(control, Control::Welcome { .. }), "{control:?}");
            return session;
        };
        socket::authenticate_url(format!("ws://{}/ws", server.addr), n).await
    }

    /// Returns the bytes that a view answers with, to a subscription and to a
    /// single read. The two take different paths through the server.
    async fn opens(self, server: &Server, app: Space, view: u32) -> [Vec<u8>; 2] {
        let mut answers = [vec![], vec![]];
        for (once, answer) in answers.iter_mut().enumerate() {
            let mut tab = self.connect(server).await;
            *answer = loop {
                let bytes = match once {
                    0 => exchange(&mut tab, subscription(app.0, app.1, view)).await,
                    _ => read_bytes(&mut tab, app, view, vec![], None).await,
                };
                let ServerMessage::Refusal(RefusalMessage {
                    reason: Refusal::Busy { retry_after_ms },
                    ..
                }) = ServerMessage::decode(&bytes).unwrap()
                else {
                    break bytes;
                };
                tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
            };
        }
        answers
    }
}

/// Text as the wire carries it.
fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// Views that answer the first person with one of `values`.
struct Secret<'a> {
    views: &'a [(&'a str, Space, u32)],
    values: &'a [Vec<u8>],
}

impl Secret<'_> {
    async fn check(&self, server: &Server, reader: Reader, shown: bool, stage: &str) {
        for &(name, app, view) in self.views {
            for bytes in reader.opens(server, app, view).await {
                let contains = |value: &Vec<u8>| bytes.windows(value.len()).any(|v| v == value);
                assert_eq!(
                    self.values.iter().any(contains),
                    shown,
                    "{stage}, the {name} for {reader:?}: {:?}",
                    ServerMessage::decode(&bytes)
                );
            }
        }
    }

    /// Checks whether `reader` gets one of the values, before and after the
    /// owner stores the first rows and after a restart. The owner always does.
    async fn check_all(
        &self,
        (dir, mut server): (&Path, Server),
        app: Space,
        (reader, shown): (Reader, bool),
    ) {
        for stage in ["Before the first write", "After it", "After a restart"] {
            if stage == "After it" {
                let mut session = server.connect(1).await;
                invoke_unit(&mut session, app, "change", 60).await;
            } else if stage == "After a restart" {
                server.stop().await;
                server = Server::start(dir, 99).await;
            }
            self.check(&server, reader, shown, stage).await;
            self.check(&server, Reader::Person(1), true, stage).await;
        }
        server.stop().await;
    }
}

/// What only the first person may read.
fn private() -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(did(&id(1)))]],
        ..Default::default()
    }
}

fn cfrow(server: &Server, instance: Space) -> Value {
    let id = hex::encode(instance.1);
    text(&format!(
        "cf://{}/{}/cfrow1:{id}",
        server.addr,
        did(&instance.0)
    ))
}

/// A page elsewhere that shows the title of the instance that it links to.
const TITLED: &str = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{page:InstanceRef<{title:string}>}>)=>({title:s.page.title}));
"#;

const TITLE_WISH: &str = r#"
import {pattern,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title?:Wish<string,"home","title">}>)=>({[UI]: <p>{s.title ?? "missing"}</p>}));
"#;

const OWN_TITLE: &str = r#"
import {pattern,type PatternState,type PerUser,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:PerUser<string>}>)=>({title:s.title, [UI]: <p>{s.title}</p>}));
"#;

const SHARED_TITLE: &str = r#"
import {pattern,handler,type PatternState,type Default,UI} from "@commonfabric/pattern-language";
type State = {title:string; count:Default<string,"none">};
const change = handler<void,Pick<State,"count">>((_,s)=>{s.count = "one";});
export const Page = pattern((s:PatternState<State>)=>({
    change:change(s), title:s.title, [UI]: <main><p>{s.count}</p><p>{s.title}</p></main>
}));
"#;

/// Nobody but the owner reads a home (SPACE-13), but the owner can limit a
/// session to public data. It gets nothing of a private value, also while no
/// row holds that value.
#[tokio::test]
async fn a_limited_session_gets_no_private_value_before_a_homes_first_shared_row() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", OWN_TITLE)];
    let bindings = |lock: &PlanLock| [(input(lock, "title"), text("first title"))].into();
    let (frame, lock, space) = set_up_home(&server, &modules, bindings).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let home: Space = (space.0, root.as_slice().try_into().unwrap());
    server.stop().await;
    let class = intern(dir.path(), home.0, private());

    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let value = Value::Record([(1, text("private title")), (2, Value::Int(class.into()))].into());
    bind_input(&mut owner, space, home.1, input(&lock, "title"), 42, value).await;
    let retired = [("relations", "entry#Page/PerUser")];
    let source = SHARED_TITLE.into();
    let lock = upgrade(&mut owner, home.0, source, &lock, &retired, FIRST_SAVE).await;

    let elsewhere = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let linked = pattern(&mut owner, elsewhere, TITLED, 43).await;
    let page = [("page", cfrow(&server, home))];
    let linking = instance(&mut owner, elsewhere, &linked, 44, &page).await;
    let wished = pattern(&mut owner, elsewhere, TITLE_WISH, 45).await;
    let wishing = instance(&mut owner, elsewhere, &wished, 46, &[]).await;
    let views = [
        ("page", home, view(&lock, "[UI]")),
        ("export", home, view(&lock, "title")),
        ("link", linking, view(&linked, "title")),
        ("wish", wishing, view(&wished, "[UI]")),
    ];
    let secret = Secret {
        views: &views,
        values: &[wide("private title")],
    };
    secret
        .check_all((dir.path(), server), home, (Reader::Limited, false))
        .await;
}

const CARDED: &str = r#"
import {pattern,handler,type PatternState,type Default,type InstanceRef,type PerUser,UI} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; card?:CARD;
    count:Default<string,"none">; mine:PerUser<Default<string,"initial mine">>};
const change = handler<void,Pick<State,"count"|"mine">>((_,s)=>{s.count = "one"; s.mine = "changed mine";});
export const Page = pattern((s:PatternState<State>)=>({
    change:change(s), title:s.card === undefined ? "no card" : "one card",
    [UI]: <main><p>{s.count}</p><p>{s.card === undefined ? "no card" : "one card"}</p></main>
}));
"#;

/// A second member gets neither a bound instance nor its address when only the
/// owner may read the link. They may read the instance itself. The server
/// makes no private link on a public root, so the test labels a stored one.
/// A public link shows that the views would otherwise carry it.
async fn check_link(card: &str, public: bool) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = LIST.replace("SCALAR", "");
    let modules = [("main.tsx", source.as_str())];
    let (frame, lock, space) =
        install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let source = CARDED.replace("CARD", card);
    let lock = upgrade(&mut owner, app.0, source, &lock, &[], FIRST_SAVE).await;

    let elsewhere = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, elsewhere, 39, grant).await;
    let card = pattern(&mut owner, elsewhere, CARD, 40).await;
    let title = [("title", text("linked title"))];
    let card = instance(&mut owner, elsewhere, &card, 41, &title).await;
    let slot = input(&lock, "card");
    bind_input(&mut owner, space, app.1, slot, 42, cfrow(&server, card)).await;
    let linked = pattern(&mut owner, elsewhere, TITLED, 43).await;
    let page = [("page", cfrow(&server, app))];
    let linking = instance(&mut owner, elsewhere, &linked, 44, &page).await;
    let wish = TITLE_WISH.replace("home", "space");
    let wished = pattern(&mut owner, space, &wish, 45).await;
    let wishing = instance(&mut owner, space, &wished, 46, &[]).await;
    let views = [
        ("page", app, view(&lock, "[UI]")),
        ("export", app, view(&lock, "title")),
        ("link", linking, view(&linked, "title")),
        ("wish", wishing, view(&wished, "[UI]")),
    ];
    let handle = ExternalInstance {
        space: card.0,
        instance: Id::from_bytes(card.1),
    }
    .handle();
    let secret = Secret {
        views: &views,
        values: &[wide("one card"), handle.as_bytes().into(), card.1.into()],
    };
    server.stop().await;
    if !public {
        let class = intern(dir.path(), app.0, private());
        label_link(dir.path(), app, &lock, class);
    }
    let server = Server::start(dir.path(), 99).await;
    secret
        .check_all((dir.path(), server), app, (Reader::Person(2), public))
        .await;
}

/// Changes the label of the bound card in a store that no server has open and
/// that has no shared row yet.
fn label_link(dir: &Path, app: Space, lock: &PlanLock, class: u32) {
    use commonfabric_core_ir::plan::{InputId, RelationId};
    use commonfabric_core_store::{binding::Store, instances::Source, schema::RelationKey};
    let database = sharded_path(&dir.join("directory/data"), app.0).join("space.sqlite");
    let mut store = Store::open(database).unwrap();
    let (root, slot) = (Id::from_bytes(app.1), InputId(input(lock, "card")));
    let relation = RelationId(lock.relations.active["entry#Page/PerSpace"]);
    let (mut bindings, rows) = store
        .read(|s| {
            let lineage = s.instance(root)?.unwrap().lineage;
            let rows = s.scan_relation(RelationKey { lineage, relation })?;
            Ok((s.bindings(root)?, rows))
        })
        .unwrap();
    assert_eq!(rows, [], "The server has stored the first shared row");
    let mut binding = bindings.remove(&slot).unwrap();
    let Source::Instance(edge) = &mut binding.source else {
        panic!("{binding:?}")
    };
    edge.label = class;
    store
        .write(|writer| writer.rebind(root, slot, &binding))
        .unwrap();
}

#[tokio::test]
async fn a_private_link_bound_before_the_first_shared_row_stays_with_its_reader() {
    for public in [true, false] {
        check_link("InstanceRef<{title:string}>", public).await;
    }
}

#[tokio::test]
async fn a_private_link_bound_for_each_person_stays_with_its_reader() {
    for public in [true, false] {
        check_link("PerUser<InstanceRef<{title:string}>>", public).await;
    }
}

const VERB_LINKED_ROOT: &str = r#"
import {pattern,handler,isUnavailable,type PatternState,type InstanceRef,UI} from "@commonfabric/pattern-language";
type CardView = { title: string };
type State = { card?: InstanceRef<CardView> };
const link = handler<{ card?: InstanceRef<CardView>; clear?: boolean }, State>(({ card, clear }, s) => {
    if (clear) s.card = undefined;
    else if (card !== undefined) s.card = card;
});
function readTitle(card: InstanceRef<CardView> | undefined): string {
    if (card === undefined) return "none";
    return isUnavailable(card.title) ? "unavailable" : card.title;
}
export const Page = pattern((s: PatternState<State>) => {
    const cardTitle = readTitle(s.card);
    return {
        link: link(s),
        cardTitle,
        [UI]: <main><p>{cardTitle}</p></main>,
    };
});
"#;

/// A root instance (`--root`) whose verb stores a cross-space `InstanceRef`
/// projects that referenced instance's exports in both exported views and `[UI]`,
/// matching non-root directory instances while respecting the target space's ACL.
#[tokio::test]
async fn a_root_projects_a_cross_space_instance_stored_by_a_verb() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", VERB_LINKED_ROOT)];
    let (frame, lock, space) =
        install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let mut reader = server.connect(2).await;

    // Before linking, both owner and reader see "none".
    let before = rows(&mut owner, app, view(&lock, "cardTitle"), None).await;
    assert_value(&before, text("none"));
    let reader_before = rows(&mut reader, app, view(&lock, "cardTitle"), None).await;
    assert_value(&reader_before, text("none"));

    // Create a provider instance in a second space (initially owner-only).
    let elsewhere = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let card_lock = pattern(&mut owner, elsewhere, CARD, 40).await;
    let card = instance(
        &mut owner,
        elsewhere,
        &card_lock,
        41,
        &[("title", text("linked title"))],
    )
    .await;

    // Store the cross-space InstanceRef via the root's verb.
    let card_address = format!(
        "cf://{}/{}/cfrow1:{}",
        server.addr,
        did(&card.0),
        hex::encode(card.1)
    );
    assert!(matches!(
        lookup_address(&mut owner, card_address).await,
        Resolved::Found { .. }
    ));
    let mut link_ev = unit_event(&mut owner, app, "link", 42).await;
    let desc = Described::decode(
        &exchange(
            &mut owner,
            Describe {
                space: app.0,
                instance: app.1,
                request_id: 2,
            }
            .encode()
            .unwrap(),
        )
        .await,
    )
    .unwrap();
    let verb = desc.exports.iter().find(|e| e.name == "link").unwrap();
    let fields = match &verb.event {
        Some(commonfabric_core_protocol::describe::Type::Record(fields)) => fields,
        other => panic!("unexpected link event type: {other:?}"),
    };
    let mut args = std::collections::BTreeMap::new();
    for field in fields {
        let val = match field.name.as_str() {
            "card" => commonfabric_core_protocol::argument::Argument::ExternalInstance {
                space: card.0,
                instance: card.1,
            },
            "clear" => commonfabric_core_protocol::argument::Argument::Undefined,
            other => panic!("unexpected field {other}"),
        };
        args.insert(field.id, val);
    }
    link_ev.arguments = commonfabric_core_protocol::argument::encode_arguments(&args).unwrap();
    let frame = invoke(&mut owner, link_ev).await;
    assert_eq!(result(&frame), &Value::Unit);

    // Owner sees the cross-space provider's export in both the view and [UI].
    let owner_rows = rows(&mut owner, app, view(&lock, "cardTitle"), None).await;
    assert_value(&owner_rows, text("linked title"));
    shows(&server, 1, app, view(&lock, "[UI]"), &["linked title"]).await;

    // Reader without access to `elsewhere` sees "unavailable" (never leaks title).
    let reader_rows = rows(&mut reader, app, view(&lock, "cardTitle"), None).await;
    assert_value(&reader_rows, text("unavailable"));
    shows(&server, 2, app, view(&lock, "[UI]"), &["unavailable"]).await;

    // After granting reader access to `elsewhere`, reader sees "linked title" too.
    commit(
        &mut owner,
        elsewhere,
        43,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let reader_after = rows(&mut reader, app, view(&lock, "cardTitle"), None).await;
    assert_value(&reader_after, text("linked title"));
    shows(&server, 2, app, view(&lock, "[UI]"), &["linked title"]).await;

    // Clearing the stored InstanceRef via the verb restores "none" in both view and [UI].
    let mut clear_ev = unit_event(&mut owner, app, "link", 44).await;
    let mut clear_args = std::collections::BTreeMap::new();
    for field in fields {
        let val = match field.name.as_str() {
            "card" => commonfabric_core_protocol::argument::Argument::Undefined,
            "clear" => commonfabric_core_protocol::argument::Argument::Bool(true),
            other => panic!("unexpected field {other}"),
        };
        clear_args.insert(field.id, val);
    }
    clear_ev.arguments =
        commonfabric_core_protocol::argument::encode_arguments(&clear_args).unwrap();
    let frame = invoke(&mut owner, clear_ev).await;
    assert_eq!(result(&frame), &Value::Unit);
    assert_value(
        &rows(&mut owner, app, view(&lock, "cardTitle"), None).await,
        text("none"),
    );
    shows(&server, 1, app, view(&lock, "[UI]"), &["none"]).await;

    server.stop().await;
}

/// A root instance (`--root`) whose cross-space `InstanceRef` input is bound
/// before its first shared row projects that provider's exports in both views
/// and `[UI]`, while keeping unauthorized readers at "unavailable".
#[tokio::test]
async fn a_root_projects_a_cross_space_instance_bound_before_its_first_shared_row() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", VERB_LINKED_ROOT)];
    let (frame, lock, space) =
        install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let mut reader = server.connect(2).await;

    let elsewhere = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let card_lock = pattern(&mut owner, elsewhere, CARD, 40).await;
    let card = instance(
        &mut owner,
        elsewhere,
        &card_lock,
        41,
        &[("title", text("bound title"))],
    )
    .await;

    let slot = input(&lock, "card");
    bind_input(&mut owner, space, app.1, slot, 42, cfrow(&server, card)).await;

    assert_value(
        &rows(&mut owner, app, view(&lock, "cardTitle"), None).await,
        text("bound title"),
    );
    shows(&server, 1, app, view(&lock, "[UI]"), &["bound title"]).await;
    assert_value(
        &rows(&mut reader, app, view(&lock, "cardTitle"), None).await,
        text("unavailable"),
    );
    shows(&server, 2, app, view(&lock, "[UI]"), &["unavailable"]).await;

    commit(
        &mut owner,
        elsewhere,
        43,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    assert_value(
        &rows(&mut reader, app, view(&lock, "cardTitle"), None).await,
        text("bound title"),
    );
    shows(&server, 2, app, view(&lock, "[UI]"), &["bound title"]).await;

    server.stop().await;
}

const VERB_LINKED_ROOT_WITH_PRIVATE_PREF: &str = r#"
import {
    handler,
    isUnavailable,
    pattern,
    UI,
    type Confidential,
    type CurrentPrincipal,
    type Default,
    type InstanceRef,
    type PatternState,
    type PerUser,
} from "@commonfabric/pattern-language";

type Private<T> = Confidential<
    T,
    readonly [{
        type: "https://commonfabric.org/cfc/atom/User";
        subject: CurrentPrincipal;
    }]
>;

interface CardView { title: string }
interface State {
    card?: InstanceRef<CardView>;
    preference: PerUser<Private<Default<string, "">>>;
}
const setPref = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
    s.preference = detail.value;
});
function readTitle(card: InstanceRef<CardView> | undefined): string {
    if (card === undefined) return "none";
    return isUnavailable(card.title) ? "unavailable" : card.title;
}
export const Page = pattern((s: PatternState<State>) => {
    const cardTitle = readTitle(s.card);
    const updatePref = setPref(s);
    return {
        setPref: updatePref,
        cardTitle,
        [UI]: (
            <main>
                <p>{cardTitle}</p>
                <cf-input value={s.preference} oncf-input={updatePref} />
            </main>
        ),
    };
});
"#;

/// A configured `--root` that combines a stored cross-space `InstanceRef` with
/// a private `PerUser` `<cf-input>` editor (like Home's `profiles` +
/// `defaultAppUrl`) must retain the `PerUser` editor binding and row on
/// directory projection so `[UI]` renders on initial paint and after updates.
#[tokio::test]
async fn a_root_with_cross_space_ref_and_private_per_user_editor_renders() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", VERB_LINKED_ROOT_WITH_PRIVATE_PREF)];
    let (frame, lock, space) =
        install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;

    // Initial render before any cross-space ref or preference write must succeed.
    shows(&server, 1, app, view(&lock, "[UI]"), &["none"]).await;
    shows(&server, 2, app, view(&lock, "[UI]"), &["none"]).await;

    // Bind a cross-space provider and verify both projection and PerUser editor stay valid.
    let elsewhere = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let card_lock = pattern(&mut owner, elsewhere, CARD, 40).await;
    let card = instance(
        &mut owner,
        elsewhere,
        &card_lock,
        41,
        &[("title", text("home card"))],
    )
    .await;
    let slot = input(&lock, "card");
    bind_input(&mut owner, space, app.1, slot, 42, cfrow(&server, card)).await;
    shows(&server, 1, app, view(&lock, "[UI]"), &["home card"]).await;
    shows(&server, 2, app, view(&lock, "[UI]"), &["unavailable"]).await;

    // Write a private PerUser preference via the verb and confirm owner renders it
    // while reader stays isolated on their own empty preference.
    let mut pref_ev = unit_event(&mut owner, app, "setPref", 43).await;
    let desc = Described::decode(
        &exchange(
            &mut owner,
            Describe {
                space: app.0,
                instance: app.1,
                request_id: 3,
            }
            .encode()
            .unwrap(),
        )
        .await,
    )
    .unwrap();
    let verb = desc.exports.iter().find(|e| e.name == "setPref").unwrap();
    let fields = match &verb.event {
        Some(commonfabric_core_protocol::describe::Type::Record(fields)) => fields,
        other => panic!("unexpected setPref event type: {other:?}"),
    };
    let detail_field = fields.iter().find(|f| f.name == "detail").unwrap();
    let value_field = match &detail_field.ty {
        commonfabric_core_protocol::describe::Type::Record(inner) => {
            inner.iter().find(|f| f.name == "value").unwrap()
        }
        other => panic!("unexpected detail field type: {other:?}"),
    };
    let mut inner_args = std::collections::BTreeMap::new();
    inner_args.insert(
        value_field.id,
        commonfabric_core_protocol::argument::Argument::Text("https://example.invalid/app".into()),
    );
    let mut outer_args = std::collections::BTreeMap::new();
    outer_args.insert(
        detail_field.id,
        commonfabric_core_protocol::argument::Argument::Record(inner_args),
    );
    pref_ev.arguments =
        commonfabric_core_protocol::argument::encode_arguments(&outer_args).unwrap();
    let frame = invoke(&mut owner, pref_ev).await;
    assert_eq!(result(&frame), &Value::Unit);

    shows(
        &server,
        1,
        app,
        view(&lock, "[UI]"),
        &["home card", "https://example.invalid/app"],
    )
    .await;
    shows(&server, 2, app, view(&lock, "[UI]"), &["unavailable"]).await;

    server.stop().await;
}
