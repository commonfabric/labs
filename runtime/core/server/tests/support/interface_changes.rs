//! Saves of a source that asks another interface of the instances that it stores
//! or that are bound to it.

use super::{
    instance_bindings::{database, instance, pattern, upgrade, withholds},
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

/// Asks for the note of each card too, shows it on the page, and gives the notes in
/// an export of their own.
fn with_notes() -> String {
    let cards = "cards:s.cards.map(c=>({text:c.card?.title ?? \"none\"})),";
    let notes = "notes:s.cards.map(c=>({text:c.card?.note ?? \"none\"})),";
    let shown = "<i>{c.card?.title}</i>";
    let note = "<span>{c.card===undefined ? null : isUnavailable(c.card.note) ? \"no note\" : c.card.note}</span>";
    PAGE.replace("title:string;[UI]", "title:string;note:string;[UI]")
        .replace("{handler,", "{handler,isUnavailable,")
        .replace(cards, &format!("{cards}{notes}"))
        .replace(shown, &format!("{shown}{note}<em>{{c.card?.note}}</em>"))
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
    // The note of the first card has its name too, and is on the page twice.
    assert_eq!(room.page(["Ann", "Bob"]).await, [4, 2]);
    assert_eq!(room.page(["note of Ann", "no note"]).await, [2, 2]);
    // So does the list of the notes. Two of its rows have no text.
    let notes = room.read("notes", ["note of Ann", "none"]).await;
    assert_eq!(notes, [1, 0]);
    room.add("Dan").await;
    assert_eq!(room.read("cards", ["Bob", "Dan"]).await, [1, 1]);
    assert_eq!(room.page(["Bob", "Dan"]).await, [2, 4]);
    assert!(room.save(PAGE).await);
    assert_eq!(room.page(["Ann", "Bob"]).await, [2, 2]);
}

/// Another source can declare less of a card than the page asks for, when it calls
/// a verb of the page with one. The call does not compare the two declarations.
#[tokio::test]
async fn a_call_can_bring_an_instance_that_gives_less() {
    const SENDER: &str = r#"
import {handler,pattern,UI,type InstanceRef,type JSX,type PatternState,type Verb} from "@commonfabric/pattern-language";
interface Shown {title:string;[UI]:JSX.Element}
type State = {to:InstanceRef<{keep:Verb<{card:InstanceRef<Shown>}>}>;card:InstanceRef<Shown>};
const send = handler<void,State>((_,{to,card})=>{to.keep({card});});
export const Page = pattern((s:PatternState<State>)=>({send:send(s),[UI]:<p>{s.card}</p>}));
"#;
    let less = PEER.replace("note:\"note of \"+s.name,", "");
    let mut room = Room::new(PEER).await;
    assert!(room.save(&with_notes()).await);
    let n = room.next();
    let lock = pattern(&mut room.owner, room.space, SENDER, n).await;
    // The second card has the note, although the sender does not declare it.
    for (source, name) in [(less.as_str(), "Bob"), (PEER, "Ann")] {
        let card = room.peer(room.space, source, name).await;
        let n = room.next();
        let bound = [("to", Value::Ref(room.app.1)), ("card", Value::Ref(card.1))];
        let sender = instance(&mut room.owner, room.space, &lock, n, &bound).await;
        let n = room.next();
        call(&mut room.owner, sender, "send", n, vec![]).await;
        assert_eq!(room.read("cards", [name]).await, [1]);
    }
    // The note of the second card has its name too.
    assert_eq!(room.page(["Ann", "Bob"]).await, [4, 2]);
    assert_eq!(room.page(["note of Ann", "no note"]).await, [2, 1]);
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
    for (note, name, absent) in [("", "Eve", 1), ("note:3,", "Bob", 0)] {
        let mut room = Room::new(PEER).await;
        let peer = PEER.replace("note:\"note of \"+s.name,", note);
        let peer = room.peer(room.space, &peer, name).await;
        room.call("keep", "card", Argument::Handle(peer.1)).await;
        assert!(room.save(&source).await);
        assert_eq!(room.read("cards", [name]).await, [1]);
        assert_eq!(room.read("notes", ["none"]).await, [absent], "{note}");
    }
}

/// A page that stores lines, and cards that give some of these or of their own. The
/// page asks for references to stored lines, because it stores `Line` itself. It
/// gives lines too, so that another instance of it can be one of the cards.
const LINES: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
interface Line {text:string;other:string;rank:number;extra?:string}
interface Shown {texts:Line[];[UI]:JSX.Element}
type Lines = {lines:Line[]};
type State = {lines:Line[];cards:Default<{card:InstanceRef<Shown>}[],[]>};
const note = handler<{text:string},Lines>(({text},s)=>{s.lines.push({text,other:"",rank:3});});
const Card = pattern((s:PatternState<Lines>)=>({
    note:note(s), texts:TEXTS, [UI]:<b>card of {s.lines.length}</b>
}));
const fill = handler<{text:string},State>(({text},s)=>{s.lines.push({text,other:"",rank:1});});
const make = handler<{text:string},State>(({text},s)=>{
    const card:InstanceRef<Shown> = Card({lines:GIVEN});
    s.cards.push({card});
});
const keep = handler<{card:InstanceRef<Shown>},State>(({card},s)=>{s.cards.push({card});});
const mark = handler<{text:string},State>(({text},s)=>{
    for (const c of s.cards) for (const line of c.card.texts) line.text = line.text + text;
});
export const Page = pattern((s:PatternState<State>)=>({
    fill:fill(s), make:make(s), keep:keep(s), mark:mark(s), texts:OUTER,
    mine:s.lines.map(l=>({text:l.text})),
    shown:s.cards.map(c=>({texts:c.card.texts.map(l=>({text:l.text}))})),
    first:s.cards.map(c=>({texts:c.card.texts.slice(0,1).map(l=>({text:l.text}))})),
    [UI]:<ul>{s.lines.map(l=><i>{l.text}</i>)}{s.cards.map(c=><li>{c.card}</li>)}</ul>
}));
"#;
const OWN: &str = "[{text,other:\"\",rank:2}]";

/// Each line has a field that only its author can read.
const FIELDS: &str = r#"
import {handler,pattern,UI,type Confidential,type CurrentPrincipal,type Default,type InstanceRef,type JSX,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface Line {text:string;other:Confidential<string,Owner>;rank:number}
interface Shown {texts:Line[];[UI]:JSX.Element}
type State = {lines:Line[];cards:Default<{card:InstanceRef<Shown>}[],[]>};
interface Out {
  fill:Verb<{text:string}>;hide:Verb<{other:Confidential<string,Owner>}>; keep:Verb<{card:InstanceRef<Shown>}>;make:Verb<{}>; texts:Line[];
  open:{texts:{text:string}[]}[]; closed:Confidential<string,Owner>; counts:{n:number}[];
  [UI]:JSX.Element;
}
const fill = handler<{text:string},State>(({text},s)=>{s.lines.push({text,other:"",rank:1});});
const hide = handler<{other:Confidential<string,Owner>},State>(({other},s)=>{for (const l of s.lines) l.other=other;});
const keep = handler<{card:InstanceRef<Shown>},State>(({card},s)=>{s.cards.push({card});});
const Card = pattern((s:PatternState<{lines:Line[]}>):Shown=>({texts:s.lines,[UI]:<b>card</b>}));
const make = handler<{},State>((_,s)=>{const card:InstanceRef<Shown>=Card({lines:s.lines});s.cards.push({card});});
export const Page = pattern((s:PatternState<State>):Out=>({
    fill:fill(s), hide:hide(s), keep:keep(s), make:make(s), texts:s.lines,
    open:s.cards.map(c=>({texts:c.card.texts.map(l=>({text:l.text}))})),
    closed:s.cards.map(c=>c.card.texts.map(l=>l.other).join(",")).join(";"),
    counts:s.cards.map(c=>({n:c.card.texts.length})),
    [UI]:<ul>{s.lines.map(l=><i>{l.text}</i>)}</ul>
}));
"#;

/// Only its author can read a line. The kernel lets a page export nothing that
/// depends on such a line without the same readers.
const PRIVATE: &str = r#"
import {handler,pattern,UI,type Confidential,type CurrentPrincipal,type Default,type InstanceRef,type JSX,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface Line {text:string;other:string}
type Private = Confidential<Line[],Owner>;
interface Shown {texts:Private;[UI]:JSX.Element}
type State = {lines:Private;cards:Default<{card:InstanceRef<Shown>}[],[]>};
type Text = {text:Confidential<string,Owner>};
interface Out {
    fill:Verb<Text>; keep:Verb<{card:InstanceRef<Shown>}>; texts:Private;
    open:Confidential<string,Owner>; counts:Confidential<string,Owner>; cards:{n:number}[]; [UI]:JSX.Element;
}
const fill = handler<Text,State>(({text},s)=>{s.lines.push({text,other:""});});
const keep = handler<{card:InstanceRef<Shown>},State>(({card},s)=>{s.cards.push({card});});
export const Page = pattern((s:PatternState<State>):Out=>({
    fill:fill(s), keep:keep(s), texts:s.lines, cards:s.cards.map(_=>({n:1})),
    open:s.cards.map(c=>c.card.texts.map(l=>l.text).join(",")).join(";"),
    counts:s.cards.map(c=>`${c.card.texts.length} lines`).join(","),
    [UI]:<p>page</p>
}));
"#;

impl Room {
    /// Installs this source and makes an instance of it. It is no card yet.
    async fn install(source: &str) -> Self {
        let mut room = Room::new(PEER).await;
        room.lock = pattern(&mut room.owner, room.space, source, 90).await;
        room.app = room.another(room.space).await;
        room
    }

    /// Makes one more instance of the source in a space that has it.
    async fn another(&mut self, space: Space) -> Space {
        let n = self.next();
        instance(&mut self.owner, space, &self.lock, n, &[]).await
    }

    /// Installs [`LINES`], adds a line to the page and makes a card.
    async fn lines(given: &str, texts: &str) -> Self {
        let source = LINES.replace("GIVEN", given).replace("TEXTS", texts);
        let mut room = Room::install(&source.replace("OUTER", "s.lines")).await;
        for (verb, text) in [("fill", "first"), ("make", "own")] {
            room.call(verb, "text", Argument::Text(text.into())).await;
        }
        assert_eq!(room.read("mine", ["first"]).await, [1], "{given} {texts}");
        assert_eq!(room.page(["first", "card of "]).await, [1, 1]);
        room
    }

    /// The one card that the page made.
    fn card(&self) -> Space {
        let path = database(self.dir.path(), self.app.0);
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
        let db = rusqlite::Connection::open_with_flags(path, flags).unwrap();
        let card = "SELECT id FROM linked_instances";
        let card = db.query_row(card, [], |row| row.get(0)).unwrap();
        (self.app.0, card)
    }

    /// Calls a verb of another instance with a text.
    async fn tell(&mut self, target: Space, verb: &str, name: &str, text: &str) {
        let n = self.next();
        let text = vec![(name, Argument::Text(text.into()))];
        call(&mut self.owner, target, verb, n, text).await;
    }

    /// Adds " marked" to each line of each card, through the page.
    async fn mark(&mut self) -> Option<ReasonClass> {
        let n = self.next();
        let text = vec![("text", Argument::Text(" marked".into()))];
        send(&mut self.owner, self.app, "mark", n, text).await
    }

    /// What an export of the page or of a card gives a person, unless it refuses.
    async fn seen(&self, person: u8, app: Space, name: &str) -> Option<Vec<u8>> {
        let mut socket = self.server.connect(person).await;
        let view = self.lock.views.active[&format!("entry#Page.{name}")];
        match read(&mut socket, app, view, vec![], None).await {
            ServerMessage::First(first) => Some(first.rows),
            ServerMessage::Refusal(refusal) => {
                assert_eq!(refusal.reason, Refusal::NotFound, "{name}");
                None
            }
            other => panic!("{other:?}"),
        }
    }
}

/// The page reads the fields, whether the card gives its list whole or in part. It
/// can change a line that is its own, and no other.
#[tokio::test]
async fn a_page_reads_the_lines_that_its_cards_give() {
    let by_rank = "s.lines.toSorted((a,b)=>b.rank-a.rank)";
    let top = format!("{by_rank}.slice(0,3)");
    let long = "s.lines.filter(l=>l.text.length>2)";
    for given in [OWN, "s.lines"] {
        for texts in ["s.lines", by_rank, &top, long] {
            let case = format!("{given} {texts}");
            let mut room = Room::lines(given, texts).await;
            let shown = if given == OWN { "own" } else { "first" };
            for view in ["shown", "first"] {
                assert_eq!(room.read(view, [shown]).await, [1], "{case} {view}");
            }

            let refusal = room.mark().await;
            assert_eq!(refusal.is_none(), given != OWN, "{case} {refusal:?}");
            let marked = usize::from(given != OWN);
            for view in ["mine", "shown"] {
                let found = room.read(view, [" marked"]).await;
                assert_eq!(found, [marked], "{case} {view}");
            }

            // The card adds to the list it received. The page owns that list
            // only when it lent the card its lines.
            let card = room.card();
            room.tell(card, "note", "text", "noted").await;
            let lent = usize::from(given != OWN);
            assert_eq!(room.read("mine", ["noted"]).await, [lent], "{case}");
            assert_eq!(room.read("shown", ["noted"]).await, [1], "{case}");
        }
    }
}

/// A list can hold a line twice. Each place shows the same line.
#[tokio::test]
async fn a_page_reads_a_line_that_a_card_gives_twice() {
    for given in [OWN, "s.lines"] {
        let mut room = Room::lines(given, "[...s.lines,...s.lines]").await;
        let shown = if given == OWN { "own" } else { "first" };
        assert_eq!(room.read("shown", [shown]).await, [2], "{given}");
        assert_eq!(room.mark().await.is_none(), given != OWN, "{given}");
        // The handler changed the same line at both places.
        let twice = usize::from(given != OWN);
        let found = room.read("mine", ["first marked marked"]).await;
        assert_eq!(found, [twice], "{given}");
        let found = room.read("shown", ["first marked marked"]).await;
        assert_eq!(found, [2 * twice], "{given}");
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
        let source = LINES.replace("GIVEN", OWN).replace("TEXTS", "s.lines");
        // Both fields have a text, so a page that takes the wrong one shows it.
        let source = source.replace("other:\"\",rank:1", "other:\"second\",rank:1");
        let mut room = Room::install(&source.replace("OUTER", texts)).await;
        let card = room.another(room.space).await;
        room.tell(card, "fill", "text", "first").await;
        room.call("keep", "card", Argument::Handle(card.1)).await;
        let shown = room.read("shown", ["first", "second"]).await;
        assert_eq!(shown, [0, 0], "{texts}");
        // The card works by itself.
        let given = room.seen(1, card, "texts").await.unwrap();
        assert_eq!(times(&given, "first"), 1, "{texts}");
    }
}

/// A copy of a space has the identities of the first one. A line of it that is on
/// a page in the first space is not the line that the page has itself.
#[tokio::test]
async fn a_page_does_not_change_its_own_line_through_that_of_another_space() {
    let source = LINES.replace("GIVEN", OWN).replace("TEXTS", "s.lines");
    let source = source.replace("OUTER", "s.lines");
    let mut room = Room::install(&source).await;
    room.call("fill", "text", Argument::Text("first".into()))
        .await;

    // The same source with the same numbers in another space.
    let far = (id(11), create(&mut room.owner, &genesis(11, 1, 8)).await);
    let lock = room.lock.to_json().unwrap().into_bytes();
    let first = options(room.next(), Condition::First);
    let (saved, _) = save(&mut room.owner, far, &source, Some(lock), first).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    let card = room.another(far).await;
    room.tell(card, "fill", "text", "theirs").await;
    let address = Argument::ExternalInstance {
        space: card.0,
        instance: card.1,
    };
    room.call("keep", "card", address).await;
    assert_eq!(room.read("shown", ["theirs"]).await, [1]);

    let own = ids(&room.seen(1, room.app, "mine").await.unwrap());
    let theirs = ids(&room.seen(1, card, "mine").await.unwrap());
    let ([own], [theirs]) = (own.as_slice(), theirs.as_slice()) else {
        panic!("{own:?} {theirs:?}")
    };
    room.server.stop().await;
    replace(&database(room.dir.path(), far.0), theirs, own);
    room.server = Server::start(room.dir.path(), 99).await;
    room.owner = room.server.connect(1).await;

    let copy = room.seen(1, card, "mine").await.unwrap();
    assert_eq!(ids(&copy), [*own]);
    assert_eq!(room.read("shown", ["theirs", "first"]).await, [1, 0]);
    assert!(room.mark().await.is_some());
    assert_eq!(room.read("mine", ["first", " marked"]).await, [1, 0]);
    assert_eq!(room.read("shown", [" marked"]).await, [0]);
}

/// Gives a row of a closed store the identity of another.
fn replace(path: &Path, from: &[u8; 32], to: &[u8; 32]) {
    let db = rusqlite::Connection::open(path).unwrap();
    let columns = "SELECT m.name,c.name FROM sqlite_schema m JOIN pragma_table_info(m.name) c
        WHERE m.type='table' AND m.name NOT LIKE 'sqlite_%'";
    let mut columns = db.prepare(columns).unwrap();
    let columns = columns
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<Vec<(String, String)>, _>>()
        .unwrap();
    for (table, column) in columns {
        let change = format!("UPDATE \"{table}\" SET \"{column}\"=? WHERE \"{column}\"=?");
        db.execute(&change, [to.as_slice(), from.as_slice()])
            .unwrap();
    }
}

/// A line that the page got from a card tells a reader no more than the card does.
#[tokio::test]
async fn a_page_hides_a_private_field_of_a_returned_line() {
    for shared in [true, false] {
        let mut room = Room::install(FIELDS).await;
        let grant = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut room.owner, room.space, 91, grant).await;
        let card = match shared {
            true => room.app,
            false => room.another(room.space).await,
        };
        room.tell(card, "fill", "text", "open text").await;
        room.tell(card, "hide", "other", "closed text").await;
        if shared {
            let n = room.next();
            call(&mut room.owner, room.app, "make", n, vec![]).await;
        } else {
            room.call("keep", "card", Argument::Handle(card.1)).await;
        }

        for (person, private) in [(1, 1), (2, 0)] {
            let case = format!("{shared} {person}");
            let open = room.seen(person, room.app, "open").await;
            let open = open.expect(&case);
            assert_eq!(times(&open, "open text"), 1, "{case}");
            assert_eq!(times(&open, "closed text"), 0, "{case}");
            let closed = room.seen(person, room.app, "closed").await;
            let closed = closed.expect(&case);
            assert_eq!(times(&closed, "closed text"), private, "{case}");
            assert_eq!(withholds(&closed, false), person == 2, "{case}");
        }
    }
}

/// Somebody who cannot read a line learns neither its text nor that it is there.
#[tokio::test]
async fn a_page_hides_a_private_line_that_a_card_returns() {
    let mut room = Room::install(PRIVATE).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut room.owner, room.space, 91, grant).await;
    let card = room.another(room.space).await;
    room.tell(card, "fill", "text", "closed text").await;
    room.call("keep", "card", Argument::Handle(card.1)).await;

    assert!(room.seen(2, room.app, "cards").await.is_some());
    for (name, text) in [("open", "closed text"), ("counts", "1 lines")] {
        let read = room.seen(1, room.app, name).await.expect(name);
        assert_eq!(times(&read, text), 1, "{name}");
        // They learn that something is withheld, as they would without a line.
        let other = room.seen(2, room.app, name).await.expect(name);
        assert!(withholds(&other, false), "{name}");
        assert_eq!(times(&other, text), 0, "{name}");
    }
    // The card itself gives its lines as references, and the same people get them.
    assert!(room.seen(1, card, "texts").await.is_some());
    assert_eq!(room.seen(2, card, "texts").await, None);
}
