//! Notes that each read all the notes after them, so that the number of paths
//! between them doubles with each note.

use super::{
    instance_bindings::{database, instance, invoke_when_free, items, pattern, text},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::{Argument, encode_arguments};
use commonfabric_core_server::directory::{COMPOSITIONS, wave::MAX_DERIVATION_HOPS};
use std::sync::atomic::Ordering::Relaxed;

/// A note whose text ends in `+` for each linked note that it can read and in
/// `-` for each other one. Its page shows the texts of the linked notes.
const NOTE: &str = r#"
import {handler,isUnavailable,pattern,UI,type Default,type InstanceRef,type PatternState,type RequiresOwner} from "@commonfabric/pattern-language";
type Note = InstanceRef<{shown:string}>;
type State = {title:string;notes:Default<{note:Note}[],[]>};
const link = handler<RequiresOwner<{links:{note:Note}[]}>,State>(({links},s)=>{for(const {note} of links) s.notes.push({note});});
export const Page = pattern((s:PatternState<State>)=>({
    link:link(s),
    shown:s.title+s.notes.map(n=>isUnavailable(n.note.shown)?"-":"+").join(""),
    [UI]:<ul>{s.notes.map(n=><li>{isUnavailable(n.note.shown)?"gone":n.note.shown}</li>)}</ul>
}));
"#;

struct Notes {
    owner: Socket,
    space: Space,
    lock: PlanLock,
    apps: Vec<Space>,
}

impl Notes {
    async fn new(server: &Server, source: &str, count: u8) -> Self {
        let (mut owner, space) = setup(server).await;
        let lock = pattern(&mut owner, space, source, 1).await;
        let mut apps = vec![];
        for n in 0..count {
            let title = [("title", text(&format!("note {n} ")))];
            apps.push(instance(&mut owner, space, &lock, 10 + n, &title).await);
        }
        Self {
            owner,
            space,
            lock,
            apps,
        }
    }

    async fn link(&mut self, from: usize, to: impl IntoIterator<Item = usize>) {
        let note = |n: usize| Argument::Record([(0, Argument::Handle(self.apps[n].1))].into());
        let links = Argument::Array(to.into_iter().map(note).collect());
        let mut event = unit_event(&mut self.owner, self.apps[from], "link", 0).await;
        event.client_event_id = vec![100 + u8::try_from(from).unwrap(); 32];
        event.arguments = encode_arguments(&[(0, links)].into()).unwrap();
        assert_eq!(
            result(&invoke_when_free(&mut self.owner, event).await),
            &Value::Unit
        );
    }

    /// Opens the page of a note, and returns its rows with the number of
    /// instances that the server composed for it.
    async fn open(&self, server: &Server, note: usize) -> (Vec<u8>, usize) {
        open(server, self.apps[note], &self.lock).await
    }
}

async fn open(server: &Server, app: Space, lock: &PlanLock) -> (Vec<u8>, usize) {
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let before = COMPOSITIONS.load(Relaxed);
    let reply = exchange(&mut tab, subscription(app.0, app.1, view)).await;
    let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
        panic!("{reply:?}")
    };
    (first.rows, COMPOSITIONS.load(Relaxed) - before)
}

/// The full-load check computes the page a second time with a fresh read.
fn reads_per_open() -> usize {
    1 + usize::from(std::env::var_os("CF_CHECK_LOADS").is_some())
}

#[tokio::test]
async fn a_page_composes_each_linked_instance_once_and_shows_them_all() {
    // The counter belongs to the process.
    if !plan_loads::alone() {
        return;
    }
    let mut wrong = vec![];
    // Without reuse, 18 and 24 notes have more paths than one read may follow.
    for count in [8, 14, 18, 24] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut notes = Notes::new(&server, NOTE, count).await;
        let count = usize::from(count);
        for from in (0..count).rev() {
            notes.link(from, from + 1..count).await;
        }
        let (rows, composed) = notes.open(&server, 0).await;
        let other = |n: &usize| {
            let whole = format!("note {n} {}", "+".repeat(count - 1 - n));
            !contains_value(&rows, text(&whole))
        };
        let others = (1..count).filter(other).collect::<Vec<_>>();
        eprintln!("{count} notes: {composed} compositions, other texts for {others:?}");
        // Every path fits for a short chain. On a deeper one the levels left
        // decide what an instance can reach, so some need another composition.
        let hops = count - 1;
        let expected = if hops <= MAX_DERIVATION_HOPS {
            composed == hops * reads_per_open()
        } else {
            composed <= count * MAX_DERIVATION_HOPS * reads_per_open()
        };
        if !expected || !others.is_empty() {
            wrong.push((count, composed, others));
        }
        server.stop().await;
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// XSPACE-59: a reference that closes a cycle is unavailable to its reader. The
/// same note is whole for a reader that is not part of the cycle.
#[tokio::test]
async fn a_cycle_is_cut_for_the_path_that_it_is_on_and_for_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut notes = Notes::new(&server, NOTE, 4).await;
    // Notes 1 and 2 link to each other, and note 3 is linked by both.
    for (from, to) in [(1, vec![2, 3]), (2, vec![1, 3]), (0, vec![1, 2, 3])] {
        notes.link(from, to).await;
    }
    let (rows, _) = notes.open(&server, 0).await;
    for whole in ["note 1 ++", "note 2 ++", "note 3 "] {
        assert_value(&rows, text(whole));
    }
    // On its own page, note 1 reads a note 2 that cannot read note 1 again.
    let (rows, _) = notes.open(&server, 1).await;
    for shown in ["note 2 -+", "note 3 "] {
        assert_value(&rows, text(shown));
    }
    server.stop().await;
}

/// A note that cannot be loaded is unavailable to each note that links to it.
/// These notes, and a third one that both of them link to, keep their texts.
#[tokio::test]
async fn a_note_that_cannot_be_loaded_leaves_the_notes_that_link_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut notes = Notes::new(&server, NOTE, 4).await;
    let damaged = NOTE.replace("gone", "lost");
    let damaged = pattern(&mut notes.owner, notes.space, &damaged, 2).await;
    let title = [("title", text("note 4 "))];
    let damaged = instance(&mut notes.owner, notes.space, &damaged, 14, &title).await;
    notes.apps.push(damaged);
    for (from, to) in [(1, vec![3, 4]), (2, vec![3, 4]), (0, vec![1, 2, 3, 4])] {
        notes.link(from, to).await;
    }
    let (rows, _) = notes.open(&server, 0).await;
    for whole in ["note 1 ++", "note 2 ++", "note 3 ", "note 4 "] {
        assert_value(&rows, text(whole));
    }

    server.stop().await;
    let db = rusqlite::Connection::open(database(dir.path(), damaged.0)).unwrap();
    let changed = db.execute(
        "UPDATE plans SET has_files = 0 WHERE hash = (SELECT plan FROM instances WHERE id = ?)",
        [damaged.1],
    );
    assert_eq!(changed.unwrap(), 1);
    drop(db);
    let server = Server::start(dir.path(), 99).await;
    let (rows, _) = notes.open(&server, 0).await;
    for shown in ["note 1 +-", "note 2 +-", "note 3 "] {
        assert_value(&rows, text(shown));
    }
    assert!(!contains_value(&rows, text("note 4 ")));
    server.stop().await;
}

/// Each note shows the titles of the others, as a page with the notes that link
/// to it does. No title depends on another note.
#[tokio::test]
async fn notes_that_link_back_show_each_other() {
    if !plan_loads::alone() {
        return;
    }
    const COUNT: usize = 14;
    let titled = NOTE.replace(
        r#"shown:s.title+s.notes.map(n=>isUnavailable(n.note.shown)?"-":"+").join("")"#,
        "shown:s.title",
    );
    assert_ne!(titled, NOTE);
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut notes = Notes::new(&server, &titled, COUNT.try_into().unwrap()).await;
    for from in 0..COUNT {
        notes.link(from, (0..COUNT).filter(|&to| to != from)).await;
    }
    let started = std::time::Instant::now();
    let (rows, composed) = notes.open(&server, 0).await;
    eprintln!("{composed} compositions in {:?}", started.elapsed());
    for n in 1..COUNT {
        assert_value(&rows, text(&format!("note {n} ")));
    }
    assert_eq!(composed, (COUNT - 1) * reads_per_open());
    server.stop().await;
}

/// A text that takes the text of a note that cannot be read has no value either.
/// It does not say that the note is gone.
#[tokio::test]
async fn a_text_that_needs_an_unavailable_note_is_unavailable() {
    let whole = NOTE.replace(
        r#"isUnavailable(n.note.shown)?"-":"+").join("")"#,
        r#"n.note.shown).join("")"#,
    );
    assert_ne!(whole, NOTE);
    let whole = whole.replace("link:link(s),", "link:link(s), name:s.title,");
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut notes = Notes::new(&server, &whole, 3).await;
    // Notes 0 and 1 link to each other, so the text of each needs itself.
    for (from, to) in [(0, vec![1, 2]), (1, vec![0])] {
        notes.link(from, to).await;
    }
    let (rows, _) = notes.open(&server, 0).await;
    assert_value(&rows, text("gone"));
    assert_value(&rows, text("note 2 "));
    assert!(!contains_value(&rows, text("note 1 ")));
    // Only the text is missing, and not the title that it begins with.
    let view = notes.lock.views.active["entry#Page.name"];
    let reply = read(&mut notes.owner, notes.apps[0], view, vec![], None).await;
    let ServerMessage::First(first) = reply else {
        panic!("{reply:?}")
    };
    assert_value(&first.rows, text("note 0 "));
    server.stop().await;
}

/// A value can depend on whether a linked note has a page, and not read any of
/// its values.
#[tokio::test]
async fn a_value_can_ask_whether_a_linked_note_can_be_drawn() {
    let mut asks = NOTE.to_owned();
    for (from, to) in [
        (r#"(n.note.shown)?"-""#, r#"(n.note[UI])?"-""#),
        ("{shown:string}", "{shown:string;[UI]:JSX.Element}"),
        ("type PatternState,", "type JSX,type PatternState,"),
    ] {
        assert_eq!(asks.matches(from).count(), 1, "{from}");
        asks = asks.replace(from, to);
    }
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut notes = Notes::new(&server, &asks, 3).await;
    notes.link(1, [2]).await;
    notes.link(0, [1]).await;
    let (rows, _) = notes.open(&server, 0).await;
    assert_value(&rows, text("note 1 +"));
    server.stop().await;
}

/// The page of a note lists others and takes only texts with evidence into the
/// list. The title of the note does not depend on that list.
#[tokio::test]
async fn a_list_that_requires_evidence_does_not_hide_the_other_values() {
    const SIGNED: &str = r#"
import {handler,pattern,type AuthoredByCurrentUser,type Default,type PatternState,type WriteAuthorizedBy} from "@commonfabric/pattern-language";
type State = {text:AuthoredByCurrentUser<WriteAuthorizedBy<Default<string,"">,typeof sign>>};
const sign = handler<void,State>((_,s)=>{s.text="by hand";});
export const Page = pattern((s:PatternState<State>)=>({sign:sign(s), shown:s.text}));
"#;
    const LISTS: &str = r#"
import {handler,listWithSkip,pattern,requireIntegrity,UI,type AllowListingSkip,type CurrentPrincipal,type Default,type InstanceRef,type PatternState,type RequiresOwner} from "@commonfabric/pattern-language";
type Evidence = readonly [{kind:"authored-by";subject:CurrentPrincipal}];
type Note = InstanceRef<{shown:string}>;
type State = {title:string;notes:AllowListingSkip<Default<{note:Note}[],[]>>};
const link = handler<RequiresOwner<{links:{note:Note}[]}>,State>(({links},s)=>{for(const {note} of links) s.notes.push({note});});
export const Page = pattern((s:PatternState<State>)=>({
    link:link(s),
    shown:s.title,
    [UI]:<ul>{listWithSkip(s.notes.slice(-20)).map(n=>requireIntegrity<Evidence>(n.note.shown)).slice(-1).map(shown=><li>{shown}</li>)}</ul>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut notes = Notes::new(&server, NOTE, 1).await;
    let space = notes.space;
    let signed = pattern(&mut notes.owner, space, SIGNED, 2).await;
    let signed = instance(&mut notes.owner, space, &signed, 20, &[]).await;
    let mut sign = unit_event(&mut notes.owner, signed, "sign", 21).await;
    sign.client_event_id = vec![21; 32];
    let signs = invoke_when_free(&mut notes.owner, sign).await;
    assert_eq!(result(&signs), &Value::Unit);
    let lists = pattern(&mut notes.owner, space, LISTS, 3).await;
    let title = [("title", text("listing note"))];
    let lists = instance(&mut notes.owner, space, &lists, 22, &title).await;
    notes.apps.extend([signed, lists]);
    notes.link(2, [1]).await;
    notes.link(0, [2]).await;
    let (rows, _) = notes.open(&server, 0).await;
    assert_value(&rows, text("listing note"));
    server.stop().await;
}

/// Two instances read one shelf through different interfaces, and each takes
/// another list from it. The shelf itself takes the lists from two other
/// instances. It is composed once, and each reader gets the list that it names.
#[tokio::test]
async fn readers_of_one_instance_get_the_lists_that_their_interfaces_name() {
    const BOX: &str = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
type Item = {title:string};
export const Page = pattern((s:PatternState<{items:Item[]}>)=>({items:s.items.map(({title})=>({title}))}));
"#;
    const SHELF: &str = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Item = {title:string};
type Box = InstanceRef<{items:Item[]}>;
export const Page = pattern(({one,two}:PatternState<{one:Box;two:Box}>)=>({
    first:one.items.map(({title})=>({title:`first ${title}`})),
    second:two.items.map(({title})=>({title:`second ${title}`}))
}));
"#;
    const READER: &str = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Item = {title:string};
export const Page = pattern(({shelf}:PatternState<{shelf:InstanceRef<{LIST:Item[]}>}>)=>({
    shown:`LIST list: ${shelf.LIST.map(i=>i.title).join(",")}`
}));
"#;
    const PAGE: &str = r#"
import {pattern,UI,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Entry = {reader:InstanceRef<{shown:string}>};
export const Page = pattern(({entries}:PatternState<{entries:Entry[]}>)=>({
    [UI]:<div>{entries.map(e=><p>{e.reader.shown}</p>)}</div>
}));
"#;
    // The counter belongs to the process.
    if !plan_loads::alone() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, BOX, 1).await;
    let mut boxes = vec![];
    for (n, title) in [(2, "apple"), (3, "pear")] {
        let rows = [("items", items(&lock, title))];
        boxes.push(instance(&mut owner, space, &lock, n, &rows).await);
    }
    let shelf = pattern(&mut owner, space, SHELF, 4).await;
    let boxes = [
        ("one", Value::Ref(boxes[0].1)),
        ("two", Value::Ref(boxes[1].1)),
    ];
    let shelf = instance(&mut owner, space, &shelf, 5, &boxes).await;
    let shelf = [("shelf", Value::Ref(shelf.1))];
    let mut readers = vec![];
    for (n, list) in [(6, "first"), (8, "second")] {
        let source = READER.replace("LIST", list);
        let lock = pattern(&mut owner, space, &source, n).await;
        readers.push(instance(&mut owner, space, &lock, n + 1, &shelf).await);
    }
    let page = pattern(&mut owner, space, PAGE, 10).await;
    // The engine follows a reference in an input by itself. Those in a list are
    // composed for each read.
    let field = page.fields[&page.relations.active["entry#Page.entries"]].active["reader"];
    let entry = |reader: &Space| Some(Value::Record([(field, Value::Ref(reader.1))].into()));
    let entries = Value::Array(readers.iter().map(entry).collect());
    let app = instance(&mut owner, space, &page, 11, &[("entries", entries)]).await;
    let (rows, composed) = open(&server, app, &page).await;
    for shown in ["first list: first apple", "second list: second pear"] {
        assert_value(&rows, text(shown));
    }
    // Two readers, the shelf and two boxes. The page itself is not counted.
    assert_eq!(composed, 5 * reads_per_open());
    server.stop().await;
}

/// A page reads one note through an open reference and through one that only its
/// owner may know of. What each path gives keeps the label of that path.
#[tokio::test]
async fn a_note_has_the_label_of_the_path_that_it_was_read_through() {
    const TITLED: &str = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title}));
"#;
    const LINK: &str = r#"
import {pattern,type Confidential,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
export const Page = pattern(({note}:PatternState<{note:NOTE}>)=>({title:note.title}));
"#;
    const PAGE: &str = r#"
import {handler,pattern,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Titled = InstanceRef<{title:string}>;
type State = {open:Titled;hidden:Titled;log:Default<string,"empty">};
const copyOpen = handler<void,State>((_,s)=>{s.log=s.open.title;});
const copyHidden = handler<void,State>((_,s)=>{s.log=s.hidden.title;});
export const Page = pattern((s:PatternState<State>)=>({
    copyOpen:copyOpen(s), copyHidden:copyHidden(s),
    openTitle:s.open.title, hiddenTitle:s.hidden.title, log:s.log
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let mut reader = server.connect(2).await;
    commit(
        &mut owner,
        space,
        1,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let titled = pattern(&mut owner, space, TITLED, 2).await;
    let title = [("title", text("shared title"))];
    let note = instance(&mut owner, space, &titled, 3, &title).await;
    let link = LINK.replace("OWNER", &did(&id(1)));
    let titled = "InstanceRef<{title:string}>";
    let hidden = link.replace("NOTE", &format!("Confidential<{titled},Owner>"));
    let open = pattern(&mut owner, space, &link.replace("NOTE", titled), 4).await;
    let hidden = pattern(&mut owner, space, &hidden, 5).await;
    let page = pattern(&mut owner, space, PAGE, 6).await;
    let note = [("note", Value::Ref(note.1))];

    // The server follows references in the order of their identifiers. Both
    // orders have to come up, so that each path is the first one once.
    let mut orders = std::collections::BTreeSet::new();
    for n in (10..100).step_by(5) {
        let first = instance(&mut owner, space, &open, n, &note).await;
        let second = instance(&mut owner, space, &hidden, n + 1, &note).await;
        if !orders.insert(first.1 < second.1) {
            continue;
        }
        let links = [
            ("open", Value::Ref(first.1)),
            ("hidden", Value::Ref(second.1)),
        ];
        let app = instance(&mut owner, space, &page, n + 2, &links).await;
        let view = |name: &str| page.views.active[&format!("entry#Page.{name}")];
        for name in ["openTitle", "hiddenTitle"] {
            let reply = read(&mut owner, app, view(name), vec![], None).await;
            let ServerMessage::First(first) = reply else {
                panic!("{name}: {reply:?}")
            };
            assert_value(&first.rows, text("shared title"));
        }
        let reply = read(&mut reader, app, view("openTitle"), vec![], None).await;
        let ServerMessage::First(first) = reply else {
            panic!("{reply:?}")
        };
        assert_value(&first.rows, text("shared title"));
        match read(&mut reader, app, view("hiddenTitle"), vec![], None).await {
            ServerMessage::First(first) => {
                assert!(!contains_value(&first.rows, text("shared title")));
            }
            reply => assert!(matches!(reply, ServerMessage::Refusal(_)), "{reply:?}"),
        }

        // Everybody can read the log.
        let copy = unit_event(&mut owner, app, "copyHidden", n + 3).await;
        let reply = invoke_when_free(&mut owner, copy).await;
        let kind = &reply.outcomes[0].kind;
        assert!(matches!(kind, Outcome::Refused { .. }), "{kind:?}");
        let copy = unit_event(&mut owner, app, "copyOpen", n + 4).await;
        let reply = invoke_when_free(&mut owner, copy).await;
        assert_eq!(result(&reply), &Value::Unit);
        if orders.len() == 2 {
            server.stop().await;
            return;
        }
    }
    panic!("only one order in 18 attempts");
}
