//! Saves of a source that asks another interface of the instances that it stores
//! or that are bound to it.

use super::{
    instance_bindings::{database, instance, pattern, upgrade},
    part_lookups::{Tab, call, send, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

/// An instance of this source gives a title and a note. Without the note, it gives
/// less than the page comes to ask for.
const PEER: &str = r#"
import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name:string}>)=>({title:s.name,note:"note of "+s.name,[UI]:<p>{s.name}</p>}));
"#;

/// Makes cards that give the same, and stores them and the cards of others. Shows
/// each card with its title, and the title of the instance that is bound to it.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
interface Shown {title:string;[UI]:JSX.Element}
type State = {peer?:InstanceRef<Shown>;cards:Default<{card?:InstanceRef<Shown>}[],[]>};
const Card = pattern((s:PatternState<{name:string}>)=>({title:s.name,note:"note of "+s.name,[UI]:<b>{s.name}</b>}));
const add = handler<{name:string},State>(({name},s)=>{
    const card:InstanceRef<Shown> = Card({name});
    s.cards.push({card});
});
const keep = handler<{card:InstanceRef<Shown>},State>(({card},s)=>{s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), keep:keep(s),
    peer:s.peer===undefined ? "none" : s.peer.title,
    cards:s.cards.map(c=>({text:c.card?.title ?? "none"})),
    [UI]:<ul>{s.cards.map(c=><li>{c.card ? <b>{c.card}</b> : null}<i>{c.card?.title}</i></li>)}</ul>
}));
"#;

/// Asks for these fields, and reads the note in place of the title.
fn asking(shown: &str) -> String {
    PAGE.replace("title:string;[UI]", &format!("{shown}[UI]"))
        .replace("s.peer.title", "s.peer.note")
        .replace("c.card?.title", "c.card?.note")
}

/// Asks for the note of each card too, and gives the notes in an export of their
/// own. The page does not read them: one unreadable value takes its whole page
/// away today (VIEW-82).
fn with_notes() -> String {
    let cards = "cards:s.cards.map(c=>({text:c.card?.title ?? \"none\"})),";
    let notes = "notes:s.cards.map(c=>({text:c.card?.note ?? \"none\"})),";
    PAGE.replace("title:string;[UI]", "title:string;note:string;[UI]")
        .replace(cards, &format!("{cards}{notes}"))
}

struct Room {
    dir: tempfile::TempDir,
    server: Server,
    owner: Socket,
    space: Space,
    app: Space,
    lock: PlanLock,
    events: u8,
    revision: u64,
}

impl Room {
    /// Binds the page to an instance of this source with the name "Ada".
    async fn new(peer: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let policy = serde_json::json!({
            "creators": {(did(&id(1))): 2},
            "sender_role": true,
            "invitation_lifetime_ms": 60_000,
            "invitation_by_secret": true
        });
        std::fs::write(dir.path().join("creation.json"), policy.to_string()).unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
        let lock = pattern(&mut owner, space, PAGE, 1).await;
        let mut room = Self {
            dir,
            server,
            owner,
            space,
            app: space,
            lock,
            events: 1,
            revision: 0,
        };
        let peer = room.peer(space, peer, "Ada").await;
        let n = room.next();
        let bound = [("peer", Value::Ref(peer.1))];
        room.app = instance(&mut room.owner, space, &room.lock, n, &bound).await;
        room
    }

    fn next(&mut self) -> u8 {
        self.events += 1;
        self.events
    }

    async fn peer(&mut self, space: Space, source: &str, name: &str) -> Space {
        let n = self.next();
        let lock = pattern(&mut self.owner, space, source, n).await;
        let n = self.next();
        let name = [("name", Value::text(&name.into()))];
        instance(&mut self.owner, space, &lock, n, &name).await
    }

    async fn call(&mut self, verb: &str, name: &str, value: Argument) {
        let n = self.next();
        call(&mut self.owner, self.app, verb, n, vec![(name, value)]).await;
    }

    async fn add(&mut self, name: &str) {
        self.call("add", "name", Argument::Text(name.into())).await;
    }

    /// Saves the page again, unless the bound instance does not fit it.
    async fn save(&mut self, source: &str) -> bool {
        let n = self.next();
        self.revision += 1;
        let (space, revision) = (self.space, self.revision);
        match upgrade(&mut self.owner, space, source, &self.lock, n, revision).await {
            SaveResult::Accepted { lock, .. } => {
                self.lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
                true
            }
            SaveResult::Rejected { diagnostics } => {
                assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
                let message = &diagnostics[0].message;
                assert!(message.starts_with("ConsumerContractBroken"), "{message}");
                self.revision -= 1;
                false
            }
            other => panic!("{other:?}"),
        }
    }

    /// Counts texts in what an export of the page gives.
    async fn read<const N: usize>(&mut self, name: &str, texts: [&str; N]) -> [usize; N] {
        let view = self.lock.views.active[&format!("entry#Page.{name}")];
        let rows = rows(&mut self.owner, self.app, view, None).await;
        texts.map(|text| times(&rows, text))
    }

    /// Counts texts in what the page paints first.
    async fn page<const N: usize>(&self, texts: [&str; N]) -> [usize; N] {
        let (_, page) = Tab::open(&self.server, "the page", self.app, &self.lock).await;
        texts.map(|text| times(&page, text))
    }
}

#[tokio::test]
async fn a_source_can_ask_another_interface_of_its_instances() {
    let mut room = Room::new(PEER).await;
    room.add("one").await;
    assert_eq!(room.read("peer", ["Ada"]).await, [1]);
    assert_eq!(room.read("cards", ["one"]).await, [1]);
    // Asks for more, and then for something else than at first.
    for shown in ["title:string;note:string;", "note:string;"] {
        assert!(room.save(&asking(shown)).await);
        assert_eq!(room.read("peer", ["note of Ada"]).await, [1]);
        assert_eq!(room.read("cards", ["note of one"]).await, [1]);
    }
    assert!(room.save(PAGE).await);
    room.add("two").await;
    assert_eq!(room.read("peer", ["Ada", "note"]).await, [1, 0]);
    assert_eq!(room.read("cards", ["one", "two", "note"]).await, [1, 1, 0]);
}

/// The save does not look at the stored cards. What a card does not give is missing
/// where the page reads it, and nothing else is.
#[tokio::test]
async fn a_stored_instance_can_give_less_than_its_page_asks() {
    let less = PEER.replace("note:\"note of \"+s.name,", "");
    let mut room = Room::new(PEER).await;
    let far = (id(11), create(&mut room.owner, &genesis(11, 1, 8)).await);
    room.add("Ann").await;
    let bob = room.peer(room.space, &less, "Bob").await;
    let cem = room.peer(far, &less, "Cem").await;
    for card in [
        Argument::Handle(bob.1),
        Argument::ExternalInstance {
            space: cem.0,
            instance: cem.1,
        },
    ] {
        room.call("keep", "card", card).await;
    }
    let titles = ["Ann", "Bob", "Cem"];
    assert_eq!(room.read("cards", titles).await, [1, 1, 1]);
    // The view of a card has its title too.
    assert_eq!(room.page(["Ann", "Bob"]).await, [2, 2]);
    assert!(room.save(&with_notes()).await);
    assert_eq!(room.read("cards", titles).await, [1, 1, 1]);
    assert_eq!(room.page(["Ann", "Bob"]).await, [2, 2]);
    // A read of the list by itself has no place for a note that is missing.
    let notes = room.lock.views.active["entry#Page.notes"];
    assert_hidden(&mut room.owner, room.app, notes).await;
    room.add("Dan").await;
    assert_eq!(room.read("cards", ["Bob", "Dan"]).await, [1, 1]);
    assert_eq!(room.page(["Bob", "Dan"]).await, [2, 2]);
    assert!(room.save(PAGE).await);
    assert_eq!(room.page(["Ann", "Bob"]).await, [2, 2]);
}

#[tokio::test]
async fn a_source_cannot_ask_more_than_a_bound_instance_gives() {
    let less = PEER.replace("note:\"note of \"+s.name,", "");
    let mut room = Room::new(&less).await;
    assert!(!room.save(&asking("title:string;note:string;")).await);
    assert_eq!(room.read("peer", ["Ada"]).await, [1]);
}

/// A field can be optional for the page. If the instance has it with another type,
/// the page does not say that there is none.
#[tokio::test]
async fn an_optional_field_of_another_type_is_not_absent() {
    let source = with_notes().replace("note:string;", "note?:string;");
    for (note, name, absent) in [("", "Eve", true), ("note:3,", "Bob", false)] {
        let mut room = Room::new(PEER).await;
        let peer = PEER.replace("note:\"note of \"+s.name,", note);
        let peer = room.peer(room.space, &peer, name).await;
        room.call("keep", "card", Argument::Handle(peer.1)).await;
        assert!(room.save(&source).await);
        assert_eq!(room.read("cards", [name]).await, [1]);
        if absent {
            assert_eq!(room.read("notes", ["none"]).await, [1]);
        } else {
            let notes = room.lock.views.active["entry#Page.notes"];
            assert_hidden(&mut room.owner, room.app, notes).await;
        }
    }
}

/// A page that stores lines, and cards that give some of these or of their own. The
/// page asks for references to stored lines, because it stores `Line` itself.
const LINES: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
interface Line {text:string;other:string;rank:number}
interface Shown {texts:Line[];[UI]:JSX.Element}
type Lines = {lines:Line[]};
type State = {lines:Line[];cards:Default<{card:InstanceRef<Shown>}[],[]>};
const note = handler<{text:string},Lines>(({text},s)=>{s.lines.push({text,other:"",rank:3});});
const Card = pattern((s:PatternState<Lines>)=>({
    note:note(s), texts:TEXTS, all:s.lines.map(l=>({text:l.text})), [UI]:<b>card of {s.lines.length}</b>
}));
const fill = handler<{text:string},State>(({text},s)=>{s.lines.push({text,other:"",rank:1});});
const make = handler<{text:string},State>(({text},s)=>{
    const card:InstanceRef<Shown> = Card({lines:GIVEN});
    s.cards.push({card});
});
const mark = handler<{text:string},State>(({text},s)=>{
    for (const c of s.cards) for (const line of c.card.texts) line.text = line.text + text;
});
export const Page = pattern((s:PatternState<State>)=>({
    fill:fill(s), make:make(s), mark:mark(s), mine:s.lines.map(l=>({text:l.text})),
    texts:s.cards.map(c=>({texts:c.card.texts.map(l=>({text:l.text}))})),
    first:s.cards.map(c=>({texts:c.card.texts.slice(0,1).map(l=>({text:l.text}))})),
    [UI]:<ul>{s.lines.map(l=><i>{l.text}</i>)}{s.cards.map(c=><li>{c.card}</li>)}</ul>
}));
"#;
const OWN: &str = "[{text,other:\"\",rank:2}]";

impl Room {
    /// Installs [`LINES`], adds a line to the page and makes a card.
    async fn lines(given: &str, texts: &str) -> Self {
        let source = LINES.replace("GIVEN", given).replace("TEXTS", texts);
        let mut room = Room::new(PEER).await;
        room.lock = pattern(&mut room.owner, room.space, &source, 90).await;
        room.app = instance(&mut room.owner, room.space, &room.lock, 91, &[]).await;
        for (verb, text) in [("fill", "first"), ("make", "own")] {
            room.call(verb, "text", Argument::Text(text.into())).await;
        }
        assert_eq!(room.read("mine", ["first"]).await, [1], "{given} {texts}");
        assert_eq!(room.page(["first", "card of "]).await, [1, 1]);
        room
    }

    /// The one card of the page.
    fn card(&self) -> Space {
        let path = database(self.dir.path(), self.app.0);
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
        let db = rusqlite::Connection::open_with_flags(path, flags).unwrap();
        let card = "SELECT id FROM linked_instances";
        let card = db.query_row(card, [], |row| row.get(0)).unwrap();
        (self.app.0, card)
    }
}

/// The page reads the fields, whether the card gives its list whole or in part. It
/// can change a line that is its own, and no other.
#[tokio::test]
async fn a_page_reads_the_lines_that_its_cards_give() {
    let by_rank = "s.lines.toSorted((a,b)=>b.rank-a.rank)";
    let top = format!("{by_rank}.slice(0,3)");
    let long = "s.lines.filter(l=>l.text.length>2)";
    let same = "s.lines.map(l=>({text:l.text,other:l.other,rank:l.rank}))";
    for given in [OWN, "s.lines"] {
        for texts in ["s.lines", by_rank, &top, long, same] {
            let case = format!("{given} {texts}");
            let mut room = Room::lines(given, texts).await;
            let shown = if given == OWN { "own" } else { "first" };
            for view in ["texts", "first"] {
                assert_eq!(room.read(view, [shown]).await, [1], "{case} {view}");
            }

            let text = vec![("text", Argument::Text(" marked".into()))];
            let n = room.next();
            let refusal = send(&mut room.owner, room.app, "mark", n, text).await;
            assert_eq!(refusal.is_none(), given != OWN, "{case} {refusal:?}");
            let marked = usize::from(given != OWN);
            for view in ["mine", "texts"] {
                let found = room.read(view, [" marked"]).await;
                assert_eq!(found, [marked], "{case} {view}");
            }

            // A line that the card adds comes to the page.
            let (n, card) = (room.next(), room.card());
            let text = vec![("text", Argument::Text("noted".into()))];
            call(&mut room.owner, card, "note", n, text).await;
            assert_eq!(room.read("texts", ["noted"]).await, [1], "{case}");
        }
    }
}

/// A plan does not say which field a column was, so only the lock can tell that a
/// card gave one field the name of another. A line with a changed field is no
/// stored line. The page has no value then, and not a wrong one.
#[tokio::test]
async fn a_page_does_not_read_a_changed_line_as_a_stored_one() {
    for texts in [
        "s.lines.map(l=>({text:l.other,other:l.text,rank:l.rank}))",
        "s.lines.map(l=>({text:l.text+\"!\",other:l.other,rank:l.rank}))",
    ] {
        for given in [OWN, "s.lines"] {
            let mut room = Room::lines(given, texts).await;
            let view = room.lock.views.active["entry#Page.texts"];
            assert_hidden(&mut room.owner, room.app, view).await;

            // The card works too, by itself.
            let card = room.card();
            let all = room.lock.views.active["entry#Card.all"];
            let all = rows(&mut room.owner, card, all, None).await;
            let shown = if given == OWN { "own" } else { "first" };
            assert_eq!(times(&all, shown), 1, "{given} {texts}");
        }
    }
}
