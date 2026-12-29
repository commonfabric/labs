//! Cards that write to a list which their page gave them.

use super::{
    cross_space_verbs::refused,
    instance_bindings::{bind_input, database, instance, open_view, pattern, upgrade},
    part_lookups::{Tab, call, outcome, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

/// A page gives its list to cards, and to folders, which give it to cards of their own.
const SOURCE: &str = r#"
import {handler,once,pattern,UI,type Cfc,type CurrentPrincipal,type Default,type InstanceRef,type JSX,type PatternState,type PerSession,type PerUser,type Verb,type WriteAuthorizedBy} from "@commonfabric/pattern-language";
interface Line {text:string}
type Lines = {lines:Line[]};
interface Shown {[UI]:JSX.Element}
const add = handler<{text:string},Lines>(({text},s)=>{s.lines.push({text});});
const change = handler<{from:string;to:string},Lines>(({from,to},s)=>{
    for (const line of s.lines) if (line.text===from) line.text=to;
});
const remove = handler<{text:string},Lines>(({text},s)=>{
    for (const line of s.lines) if (line.text===text) s.lines.remove(line);
});
interface Adds {own:Verb<{text:string}>}
const pass = handler<{text:string;page:InstanceRef<Adds>},Lines>(({text,page})=>{page.own({text});});
const Card = pattern((s:PatternState<Lines>)=>({
    add:add(s), change:change(s), remove:remove(s), pass:pass(s),
    texts:s.lines.map(l=>({text:l.text})), [UI]:<ul>{s.lines.map(l=><li>{l.text}</li>)}</ul>
}));
type Inside = Lines & {cards:Default<{card:InstanceRef<Shown>}[],[]>};
const nest = handler<void,Inside>((_,s)=>{
    const card:InstanceRef<Shown> = Card({lines:s.lines});
    s.cards.push({card});
});
const Folder = pattern((s:PatternState<Inside>)=>({
    nest:nest(s), [UI]:<section>{s.cards.map(c=><div>{c.card}</div>)}</section>
}));
type State = {lines:LINES;cards:Default<{card:InstanceRef<Shown>}[],[]>;count:Default<number,0>};
const own = handler<{text:string},State>(({text},s)=>{s.lines.push({text});});
const make = handler<void,State>((_,s)=>{
    const card:InstanceRef<Shown> = Card({lines:s.lines});
    s.cards.push({card});
});
const fold = handler<void,State>((_,s)=>{
    const card:InstanceRef<Shown> = Folder({lines:s.lines});
    s.cards.push({card});
});
const tally = handler<{count:number},{count:number}>(({count},s)=>{s.count=count;});
export const Page = pattern((s:PatternState<State>)=>{
    const next = tally(s);
    const ran = once(next,{count:s.lines.length},{lines:s.lines.length});
    return {
        own:own(s), make:make(s), fold:fold(s), next, problem:ran.error ?? "",
        texts:s.lines.map(l=>({text:l.text})), counted:`counted ${s.count}`,
        [UI]:<main>{s.lines.map(l=><p>{l.text}</p>)}{s.cards.map(c=><div>{c.card}</div>)}</main>
    };
});
"#;

/// Counts the lines when their number changes.
const RULE: &str = "const ran = once(next,{count:s.lines.length},{lines:s.lines.length});";

struct Desk {
    dir: tempfile::TempDir,
    server: Server,
    owner: Socket,
    page: Space,
    admin: Space,
    lock: PlanLock,
    events: u8,
}

impl Desk {
    /// Installs a page whose list has this type.
    async fn open(lines: &str) -> Self {
        let source = SOURCE.replace("LINES", lines);
        Self::install(&source).await
    }

    async fn install(source: &str) -> Self {
        Self::with(source, &[]).await
    }

    /// Installs a page with these inputs.
    async fn with(source: &str, inputs: &[(&str, Value)]) -> Self {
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
        for (n, person, role) in [(11, 2, Role::Writer), (12, 3, Role::Reader)] {
            commit(
                &mut owner,
                space,
                n,
                SpaceVerb::Grant(super::person(person), role),
            )
            .await;
        }
        let lock = pattern(&mut owner, space, source, 1).await;
        let page = instance(&mut owner, space, &lock, 2, inputs).await;
        Self {
            dir,
            server,
            owner,
            page,
            admin: space,
            lock,
            events: 20,
        }
    }

    async fn restart(self) -> Self {
        drop(self.owner);
        self.server.stop().await;
        let server = Server::start(self.dir.path(), 99).await;
        let owner = server.connect(1).await;
        Self {
            server,
            owner,
            ..self
        }
    }

    fn next(&mut self) -> u8 {
        self.events += 1;
        self.events
    }

    fn store(&self) -> rusqlite::Connection {
        let path = database(self.dir.path(), self.page.0);
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
        rusqlite::Connection::open_with_flags(path, flags).unwrap()
    }

    /// The instances that the page and its folders made.
    fn made(&self) -> std::collections::BTreeSet<[u8; 32]> {
        let db = self.store();
        let mut made = db.prepare("SELECT id FROM linked_instances").unwrap();
        let made = made.query_map([], |row| row.get(0)).unwrap();
        made.collect::<Result<_, _>>().unwrap()
    }

    /// Runs a verb of the page or a folder that makes an instance, and returns the
    /// instance.
    async fn make(&mut self, target: Space, verb: &str) -> Space {
        self.make_as(1, target, verb).await
    }

    /// Lets a person make an instance.
    async fn make_as(&mut self, person: u8, target: Space, verb: &str) -> Space {
        let before = self.made();
        let n = self.next();
        let mut caller = self.server.connect(person).await;
        call(&mut caller, target, verb, n, vec![]).await;
        let made = self.made();
        let mut made = made.difference(&before);
        (self.page.0, *made.next().expect("a new instance"))
    }

    async fn add(&mut self, target: Space, text: &str) {
        let n = self.next();
        let text = vec![("text", Argument::Text(text.into()))];
        call(&mut self.owner, target, "add", n, text).await;
    }

    /// Lets a person press a button of an instance that takes a text.
    async fn press(
        &mut self,
        person: u8,
        target: Space,
        verb: &str,
        text: &str,
    ) -> Option<ReasonClass> {
        let mut caller = self.server.connect(person).await;
        let n = self.next();
        let text = vec![("text", Argument::Text(text.into()))];
        refused(&outcome(&mut caller, target, verb, n, text).await)
    }

    /// Counts texts in the list as this person reads it from the page or a card.
    async fn read<const N: usize>(
        &self,
        person: u8,
        target: Space,
        texts: [&str; N],
    ) -> [usize; N] {
        let of = if target == self.page { "Page" } else { "Card" };
        let view = self.lock.views.active[&format!("entry#{of}.texts")];
        let mut reader = self.server.connect(person).await;
        let rows = rows(&mut reader, target, view, None).await;
        texts.map(|text| times(&rows, text))
    }
}

impl Desk {
    /// How often this person reads a text, or 0 where they get no answer.
    async fn shown(&self, person: u8, target: Space, text: &str) -> usize {
        let of = if target == self.page { "Page" } else { "Card" };
        let view = self.lock.views.active[&format!("entry#{of}.texts")];
        let mut reader = self.server.connect(person).await;
        match read(&mut reader, target, view, vec![], None).await {
            ServerMessage::First(first) => times(&first.rows, text),
            _ => 0,
        }
    }

    /// The number of stored rows of all relations, with the records of rules.
    fn stored(&self) -> i64 {
        let db = self.store();
        let tables = "SELECT m.name FROM sqlite_schema m WHERE m.type='table'
            AND EXISTS (SELECT 1 FROM pragma_table_info(m.name) WHERE name='owner')
            AND EXISTS (SELECT 1 FROM pragma_table_info(m.name) WHERE name='occurrence')";
        let mut tables = db.prepare(tables).unwrap();
        let tables = tables.query_map([], |row| row.get::<_, String>(0)).unwrap();
        let count = |table: rusqlite::Result<String>| {
            let count = format!("SELECT count(*) FROM {}", table.unwrap());
            db.query_row(&count, [], |row| row.get::<_, i64>(0))
                .unwrap()
        };
        tables.map(count).sum()
    }
}

/// LABEL-46, LABEL-47. The list stays the page's, so the page and every card of it show
/// each change, also a card that got the list through a folder.
#[tokio::test]
async fn a_card_changes_the_list_that_its_page_gave_it() {
    let mut desk = Desk::open("Line[]").await;
    let page = desk.page;
    let first = desk.make(page, "make").await;
    let second = desk.make(page, "make").await;
    let folder = desk.make(page, "fold").await;
    let nested = desk.make(folder, "nest").await;
    let shown = [page, first, second, nested];
    let (mut tab, _) = Tab::open(&desk.server, "the page", page, &desk.lock).await;

    for (card, text) in [(first, "Milk"), (nested, "Bread")] {
        desk.add(card, text).await;
        tab.follow("the page", vec![text]).await;
    }
    for target in shown {
        assert_eq!(desk.read(1, target, ["Milk", "Bread"]).await, [1, 1]);
    }

    // A second person may write here, and sees the change of the first.
    assert_eq!(desk.press(2, second, "add", "Salt").await, None);
    let n = desk.next();
    let renamed = vec![
        ("from", Argument::Text("Milk".into())),
        ("to", Argument::Text("Oats".into())),
    ];
    call(&mut desk.owner, second, "change", n, renamed).await;
    assert_eq!(desk.press(1, nested, "remove", "Bread").await, None);
    let mut desk = desk.restart().await;
    for target in shown {
        for person in [1, 2, 3] {
            let read = desk.read(person, target, ["Milk", "Bread", "Salt", "Oats"]);
            assert_eq!(read.await, [0, 0, 1, 1], "{target:?} for {person}");
        }
    }
    desk.add(first, "Rice").await;
    assert_eq!(desk.read(1, page, ["Rice"]).await, [1]);

    // Who may only read the space changes nothing through a card.
    let refusal = desk.press(3, first, "add", "Soap").await;
    assert_eq!(refusal, Some(ReasonClass::Role(Role::Writer)));
    assert_eq!(desk.read(1, page, ["Soap"]).await, [0]);
}

/// A card can clear an optional field. A change of another field keeps it.
#[tokio::test]
async fn a_card_clears_only_the_field_that_it_sets_to_undefined() {
    let source = SOURCE
        .replace("LINES", "Line[]")
        .replace(
            "interface Line {text:string}",
            "interface Line {text:string; note?:string}",
        )
        .replace(
            "s.lines.push({text});",
            r#"s.lines.push({text,note:"keep"});"#,
        )
        .replace("s.lines.remove(line);", "line.note=undefined;")
        .replace(
            "({text:l.text})), counted",
            r#"({text:l.text,note:l.note ?? "empty"})), counted"#,
        );
    let mut desk = Desk::install(&source).await;
    let page = desk.page;
    let card = desk.make(page, "make").await;
    desk.add(card, "Milk").await;
    let n = desk.next();
    let rename = vec![
        ("from", Argument::Text("Milk".into())),
        ("to", Argument::Text("Oats".into())),
    ];
    call(&mut desk.owner, card, "change", n, rename).await;
    let shown = ["Oats", "keep", "empty"];
    assert_eq!(desk.read(1, page, shown).await, [1, 1, 0]);
    assert_eq!(desk.press(1, card, "remove", "Oats").await, None);
    let desk = desk.restart().await;
    assert_eq!(desk.read(1, page, shown).await, [1, 0, 1]);
}

/// LIFE-15. A save of the page leaves its cards on the version that made them. They go on
/// writing to the page's list, by the rules that the page has now.
#[tokio::test]
async fn a_card_writes_after_its_page_got_another_version() {
    let mut desk = Desk::open("Line[]").await;
    let page = desk.page;
    let card = desk.make(page, "make").await;
    let folder = desk.make(page, "fold").await;
    let nested = desk.make(folder, "nest").await;
    desk.add(card, "Milk").await;

    // The new version has another handler, and two fields that the cards do not know. Only
    // that handler may write the second one.
    let line = r#"interface Line {text:string;kind:Default<string,"plain">;note?:WriteAuthorizedBy<string,typeof clear>}"#;
    let next = SOURCE
        .replace("LINES", "Line[]")
        .replace(
            "const own = handler",
            "const clear:(state:State)=>Verb<void> = handler<void,State>((_,s)=>{\
             for (const line of s.lines) line.note=\"cleared\";});\nconst own = handler",
        )
        .replace("own:own(s), make", "clear:clear(s), own:own(s), make")
        .replace("interface Line {text:string}", line)
        .replace(
            "({text:l.text})), counted",
            "({text:l.text,kind:l.kind})), counted",
        );
    let saved = upgrade(&mut desk.owner, page, &next, &desk.lock, 3, 1).await;
    let SaveResult::Accepted { .. } = &saved else {
        panic!("{saved:?}")
    };
    for (target, text) in [(card, "Bread"), (nested, "Salt")] {
        desk.add(target, text).await;
        for shown in [page, card, nested] {
            assert_eq!(desk.read(1, shown, [text]).await, [1], "{text}");
        }
    }
    // Each line has the default of the page, also those that a card added.
    assert_eq!(desk.read(1, page, ["plain"]).await, [3]);
    assert_eq!(desk.press(1, nested, "remove", "Milk").await, None);
    let mut desk = desk.restart().await;
    desk.add(nested, "Rice").await;
    for shown in [page, card, nested] {
        let read = desk.read(2, shown, ["Milk", "Bread", "Salt", "Rice"]);
        assert_eq!(read.await, [0, 1, 1, 1]);
    }
}

/// VIEW-90. A rule of the page runs for a row that a card adds.
#[tokio::test]
async fn a_row_of_a_card_runs_the_rules_of_the_page() {
    let mut desk = Desk::open("Line[]").await;
    let page = desk.page;
    let card = desk.make(page, "make").await;
    let view = desk.lock.views.active["entry#Page.counted"];
    for (text, counted) in [("Milk", "counted 1"), ("Bread", "counted 2")] {
        desk.add(card, text).await;
        let rows = rows(&mut desk.owner, page, view, None).await;
        assert_eq!(times(&rows, counted), 1, "{text}");
    }
}

/// LABEL-47, LABEL-103. The page names the handler that may write. A card has another
/// one, so it calls the page.
#[tokio::test]
async fn a_card_cannot_write_where_the_page_names_its_own_handler() {
    let mut desk = Desk::open("WriteAuthorizedBy<Line[],typeof own>").await;
    let page = desk.page;
    let card = desk.make(page, "make").await;
    let refusal = desk.press(1, card, "add", "Milk").await;
    assert_eq!(refusal, Some(ReasonClass::Policy));
    assert_eq!(desk.read(1, page, ["Milk"]).await, [0]);
    let n = desk.next();
    let passed = vec![
        ("text", Argument::Text("Bread".into())),
        ("page", Argument::Handle(page.1)),
    ];
    call(&mut desk.owner, card, "pass", n, passed).await;
    assert_eq!(desk.press(1, page, "own", "Salt").await, None);
    for target in [page, card] {
        assert_eq!(desk.read(1, target, ["Bread", "Salt"]).await, [1, 1]);
    }
}

/// LABEL-47. Only the person who made the page may write its list or this field of a
/// row. Who made the card changes nothing about that.
#[tokio::test]
async fn a_card_writes_an_owners_list_for_the_owner_of_the_page_only() {
    let owned = "Cfc<Line[],{ownerPrincipal:CurrentPrincipal}>";
    let text = "interface Line {text:Cfc<string,{ownerPrincipal:CurrentPrincipal}>}";
    let source = |line: &str, lines: &str| {
        let source = SOURCE.replace("interface Line {text:string}", line);
        source.replace("LINES", lines)
    };
    for source in [
        source("interface Line {text:string}", owned),
        source(text, "Line[]"),
    ] {
        let mut desk = Desk::install(&source).await;
        let page = desk.page;
        let own = desk.make(page, "make").await;
        let other = desk.make_as(2, page, "make").await;
        for card in [own, other] {
            let refusal = desk.press(2, card, "add", "Salt").await;
            assert_eq!(refusal, Some(ReasonClass::Policy));
            assert_eq!(desk.press(1, card, "add", "Milk").await, None);
            for (person, taken) in [(1, true), (2, false)] {
                let n = desk.next();
                let mut caller = desk.server.connect(person).await;
                // An event can name only an instance that its sender has looked up.
                let address = format!(
                    "cf://{}/{}/cfrow1:{}",
                    desk.server.addr,
                    did(&page.0),
                    hex::encode(page.1)
                );
                let found = lookup_address(&mut caller, address).await;
                assert!(matches!(found, Resolved::Found { .. }), "{found:?}");
                let passed = vec![
                    ("text", Argument::Text("Bread".into())),
                    ("page", Argument::Handle(page.1)),
                ];
                let outcome = outcome(&mut caller, card, "pass", n, passed).await;
                assert_eq!(refused(&outcome).is_none(), taken, "{outcome:?}");
            }
        }
        assert_eq!(
            desk.press(2, page, "own", "Salt").await,
            Some(ReasonClass::Policy)
        );
        for target in [page, other] {
            let read = desk.read(2, target, ["Milk", "Bread", "Salt"]).await;
            assert_eq!(read, [2, 2, 0]);
        }
    }
}

/// LANG-120. Nobody writes the default of a field that a card leaves out, so anybody may
/// add the row. The value is the one that the page declares now, also for an older card.
#[tokio::test]
async fn a_card_adds_a_row_with_the_default_that_the_page_declares() {
    let source = |default: &str| {
        let line = format!(
            r#"interface Line {{text:string;approval:Cfc<Default<string,"{default}">,{{ownerPrincipal:CurrentPrincipal}}>;note:WriteAuthorizedBy<Default<string,"nobody">,typeof sign>}}"#
        );
        SOURCE
            .replace("LINES", "Line[]")
            .replace("interface Line {text:string}", &line)
            .replace("s.lines.remove(line);", "line.approval=\"granted\";")
            .replace("line.text=to;", "line.note=to;")
            .replace(
                "const own = handler",
                "const sign:(state:State)=>Verb<void> = handler<void,State>((_,s)=>{\
                 for (const line of s.lines) line.note=\"signed\";});\nconst own = handler",
            )
            .replace("own:own(s), make", "sign:sign(s), own:own(s), make")
            .replace(
                "({text:l.text})), counted",
                "({text:l.text,approval:l.approval,note:l.note})), counted",
            )
    };
    let mut desk = Desk::install(&source("open")).await;
    let page = desk.page;
    let card = desk.make(page, "make").await;
    let shown = ["open", "waiting", "granted", "nobody", "signed"];
    assert_eq!(desk.press(2, card, "add", "Milk").await, None);
    assert_eq!(desk.read(1, page, shown).await, [1, 0, 0, 1, 0]);

    let saved = upgrade(&mut desk.owner, page, &source("waiting"), &desk.lock, 3, 1).await;
    let SaveResult::Accepted { .. } = &saved else {
        panic!("{saved:?}")
    };
    assert_eq!(desk.press(2, card, "add", "Bread").await, None);
    assert_eq!(desk.read(1, page, shown).await, [1, 1, 0, 2, 0]);

    // These handlers give the fields a value. Only the owner of the page may give an
    // approval, and only a handler of the page a note.
    let refusal = desk.press(2, card, "remove", "Milk").await;
    assert_eq!(refusal, Some(ReasonClass::Policy));
    assert_eq!(desk.press(1, card, "remove", "Milk").await, None);
    let n = desk.next();
    let texts = vec![
        ("from", Argument::Text("Milk".into())),
        ("to", Argument::Text("signed".into())),
    ];
    let outcome = outcome(&mut desk.owner, card, "change", n, texts).await;
    assert_eq!(refused(&outcome), Some(ReasonClass::Policy));
    assert_eq!(desk.read(1, page, shown).await, [0, 1, 1, 2, 0]);
}

/// A page with a list whose texts only its team may read. A card gets its team from the
/// page, a part of that team, or another one.
const TEAM: &str = r#"
import {handler,pattern,UI,type Confidential,type Default,type InstanceRef,type JSX,type PatternState,type Principal,type UserRole} from "@commonfabric/pattern-language";
interface Line {text:FIELD}
type Lines = {team:Principal[];lines:Line[]};
interface Shown {[UI]:JSX.Element}
const add = handler<{text:string},Lines>(({text},s)=>{s.lines.push({text});});
const Card = pattern((s:PatternState<Lines>)=>({add:add(s), texts:s.lines.map(l=>({text:l.text})), [UI]:<ul>{s.lines.map(l=><li>{l.text}</li>)}</ul>}));
type State = {team:Principal[];some:Principal[];others:Principal[];lines:Line[];cards:Default<{card:InstanceRef<Shown>}[],[]>};
const own = handler<{text:string},State>(({text},s)=>{s.lines.push({text});});
const alone = handler<void,State>((_,s,{issuer})=>{s.team=[issuer];});
const make = handler<void,State>((_,s)=>{
    const card:InstanceRef<Shown> = Card({team:s.team,lines:s.lines});
    s.cards.push({card});
});
const part = handler<void,State>((_,s)=>{
    const card:InstanceRef<Shown> = Card({team:s.some,lines:s.lines});
    s.cards.push({card});
});
const mix = handler<void,State>((_,s)=>{
    const card:InstanceRef<Shown> = Card({team:s.others,lines:s.lines});
    s.cards.push({card});
});
export const Page = pattern((s:PatternState<State>)=>({alone:alone(s),own:own(s),make:make(s),part:part(s),mix:mix(s),texts:s.lines.map(l=>({text:l.text})),[UI]:<main>{s.cards.map(c=><div>{c.card}</div>)}</main>}));
"#;

/// LABEL-46. The page says who may read its list. A card can show it to fewer people. It
/// shows it to nobody if its own team has somebody whom the page does not name.
#[tokio::test]
async fn a_card_shows_the_list_to_the_team_of_its_page_only() {
    let field = r#"Confidential<string,readonly [UserRole<"team">]>"#;
    let team = |people: &[u8]| {
        let people = people.iter();
        let name = |&person: &u8| Some(Value::text(&did(&id(person)).as_str().into()));
        Value::Array(people.map(name).collect())
    };
    let source = TEAM.replace("FIELD", field);
    let teams = [
        ("team", team(&[1, 2])),
        ("some", team(&[1])),
        ("others", team(&[1, 3])),
    ];
    let mut desk = Desk::with(&source, &teams).await;
    let page = desk.page;
    let card = desk.make(page, "make").await;
    assert_eq!(desk.press(1, card, "add", "Milk").await, None);
    for target in [page, card] {
        for (person, reads) in [(1, 1), (2, 1), (3, 0)] {
            let shown = desk.shown(person, target, "Milk").await;
            assert_eq!(shown, reads, "{target:?} for {person}");
        }
    }
    let some = desk.make(page, "part").await;
    assert_eq!(desk.press(1, some, "add", "Bread").await, None);
    for (person, reads) in [(1, 1), (2, 0), (3, 0)] {
        for text in ["Milk", "Bread"] {
            let shown = desk.shown(person, some, text).await;
            assert_eq!(shown, reads, "{text} for {person}");
        }
    }
    assert_eq!(desk.shown(2, page, "Bread").await, 1);
    let other = desk.make(page, "mix").await;
    for person in [1, 2, 3] {
        assert_eq!(desk.shown(person, other, "Milk").await, 0, "for {person}");
    }
    assert_eq!(desk.shown(2, page, "Milk").await, 1);

    // The first card still names both people. Only the smaller team
    // remains within the readers the page now permits.
    let n = desk.next();
    call(&mut desk.owner, page, "alone", n, vec![]).await;
    assert_eq!(desk.shown(2, page, "Milk").await, 0);
    assert_eq!(desk.shown(2, card, "Milk").await, 0);
    assert_eq!(desk.shown(1, some, "Milk").await, 1);
}

/// LABEL-46. A card keeps its version when the page gets another one. A field that the card
/// does not know is not shown there, whoever may read it.
#[tokio::test]
async fn a_card_keeps_the_list_when_its_page_adds_a_field_for_a_team() {
    let field = r#"Confidential<string,readonly [UserRole<"team">]>"#;
    let source = TEAM.replace("FIELD", "string");
    let people = [1, 2].map(|n| Some(Value::text(&did(&id(n)).as_str().into())));
    let teams = ["team", "some", "others"].map(|name| (name, Value::Array(people.to_vec())));
    let mut desk = Desk::with(&source, &teams).await;
    let page = desk.page;
    let card = desk.make(page, "make").await;
    desk.add(card, "Milk").await;

    let next = source
        .replace("{text:string}\ntype Lines", &format!("{{text:string;note?:{field}}}\ntype Lines"))
        .replace(
            "const own = handler<{text:string},State>(({text},s)=>{s.lines.push({text});});",
            "const own = handler<{text:string},State>(({text},s)=>{s.lines.push({text,note:\"For the team\"});});",
        )
        .replace(
            "texts:s.lines.map(l=>({text:l.text})),[UI]:<main>",
            "texts:s.lines.map(l=>({text:l.text})),notes:s.lines.map(l=>({note:l.note})),[UI]:<main>",
        );
    let saved = upgrade(&mut desk.owner, page, &next, &desk.lock, 3, 1).await;
    let SaveResult::Accepted { .. } = &saved else {
        panic!("{saved:?}")
    };
    desk.add(card, "Bread").await;
    // As in a browser, the person opens the page before they use it.
    assert_eq!(desk.read(1, page, ["Bread"]).await, [1]);
    assert_eq!(desk.press(1, page, "own", "Salt").await, None);
    for (person, target) in [(1, card), (2, card), (3, card), (1, page)] {
        let shown = desk.read(person, target, ["Milk", "Bread", "Salt", "For the team"]);
        assert_eq!(shown.await, [1, 1, 1, 0], "{target:?} for {person}");
    }
}

/// VIEW-90. A rule inside the list belongs to the page. What it keeps for a row goes
/// with the row, also if a card removes it.
#[tokio::test]
async fn a_row_that_a_card_removes_takes_the_record_of_its_rule_along() {
    let shown = r#"{s.lines.map(l=>{
        const ran = once(next,{count:s.lines.length},{text:l.text});
        return <p>{l.text}{ran.error ?? ""}</p>;
    })}"#;
    let source = SOURCE
        .replace("LINES", "Line[]")
        .replace(RULE, "")
        .replace("ran.error ?? ", "")
        .replace("{s.lines.map(l=><p>{l.text}</p>)}", shown);
    let mut desk = Desk::install(&source).await;
    let page = desk.page;
    let card = desk.make(page, "make").await;
    // The first count of the rule makes the row that keeps the page's other values.
    desk.add(card, "Bread").await;
    assert_eq!(desk.press(1, card, "remove", "Bread").await, None);
    let empty = desk.stored();
    desk.add(card, "Milk").await;
    let view = desk.lock.views.active["entry#Page.counted"];
    let counted = rows(&mut desk.owner, page, view, None).await;
    assert_eq!(times(&counted, "counted 1"), 1);
    assert!(
        desk.stored() > empty + 1,
        "the row and the record of its rule"
    );
    assert_eq!(desk.press(1, card, "remove", "Milk").await, None);
    assert_eq!(desk.stored(), empty);
}

/// A page with two lists that differ only in the name of their rows' type. The card
/// gets the second one.
const TWO: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
interface Line {text:string}
interface Kept {text:string}
type Lines = {lines:Kept[]};
interface Shown {[UI]:JSX.Element}
const add = handler<{text:string},Lines>(({text},s)=>{s.lines.push({text});});
const Card = pattern((s:PatternState<Lines>)=>({add:add(s), texts:s.lines.map(l=>({text:l.text})), [UI]:<ul>{s.lines.map(l=><li>{l.text}</li>)}</ul>}));
type State = {first:Line[];second:Kept[];cards:Default<{card:InstanceRef<Shown>}[],[]>};
const make = handler<void,State>((_,s)=>{
    const card:InstanceRef<Shown> = Card({lines:s.second});
    s.cards.push({card});
});
export const Page = pattern((s:PatternState<State>)=>({make:make(s), texts:s.second.map(l=>({text:l.text})), others:s.first.map(l=>({text:l.text})),
    [UI]:<main>{s.first.map(l=><p>{l.text}</p>)}{s.second.map(l=><i>{l.text}</i>)}{s.cards.map(c=><div>{c.card}</div>)}</main>}));
"#;

#[tokio::test]
async fn a_card_writes_to_the_list_that_it_got_and_to_no_other() {
    let mut desk = Desk::install(TWO).await;
    let page = desk.page;
    let card = desk.make(page, "make").await;
    desk.add(card, "Milk").await;
    for target in [page, card] {
        assert_eq!(desk.read(1, target, ["Milk"]).await, [1]);
    }
    let others = desk.lock.views.active["entry#Page.others"];
    let others = rows(&mut desk.owner, page, others, None).await;
    assert_eq!(times(&others, "Milk"), 0);
}

/// A page whose lines name notes. A card gets the lines, and the notes if `Lines` has
/// them.
const NOTES: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
interface Note {title:string}
interface Line {text:string;note?:Note}
type Lines = {GOT};
interface Shown {[UI]:JSX.Element}
const Card = pattern((s:PatternState<Lines>)=>{
    const texts = s.lines.map(l=>({text:SAID}));
    return {texts,[UI]:<ul>{s.lines.map(l=><li>{SAID}</li>)}</ul>};
});
type State = {lines:Line[];notes:Note[];cards:Default<{card:InstanceRef<Shown>}[],[]>};
const own = handler<{text:string},State>(({text},s)=>{
    s.notes.push({title:text});
    s.lines.push({text,note:s.notes.at(-1)});
});
const drop = handler<{text:string},State>(({text},s)=>{
    for (const note of s.notes) if (note.title===text) s.notes.remove(note);
});
const make = handler<void,State>((_,s)=>{
    const card:InstanceRef<Shown> = Card({GIVEN});
    s.cards.push({card});
});
export const Page = pattern((s:PatternState<State>)=>({own:own(s),drop:drop(s),make:make(s),
    texts:s.lines.map(l=>({text:SAID})),
    [UI]:<main>{s.lines.map(l=><p>{SAID}</p>)}{s.cards.map(c=><div>{c.card}</div>)}</main>}));
"#;

fn notes(got: &str, given: &str) -> String {
    let said = "`${l.text} ${l.note===undefined?\"alone\":\"noted\"}`";
    let source = NOTES.replace("{GOT}", got).replace("{GIVEN}", given);
    source.replace("SAID", said)
}

/// DATA-15. A card that shares the notes finds a removed one absent, as its page does. If
/// it got the lines alone, it does not take a note that it was not given for a removed one.
#[tokio::test]
async fn a_card_takes_only_a_row_that_it_would_have_for_a_removed_one() {
    let words = ["Milk alone", "Milk noted"];
    let lines = notes("{lines:Line[]}", "{lines:s.lines}");
    let both = notes(
        "{lines:Line[];notes:Note[]}",
        "{lines:s.lines,notes:s.notes}",
    );
    for (source, there, removed) in [(both, [0, 1], [1, 0]), (lines, [0, 0], [0, 0])] {
        let mut desk = Desk::install(&source).await;
        let page = desk.page;
        let card = desk.make(page, "make").await;
        assert_eq!(desk.press(1, page, "own", "Milk").await, None);
        for (on_page, on_card) in [([0, 1], there), ([1, 0], removed)] {
            assert_eq!(desk.read(1, page, words).await, on_page);
            for (word, times) in words.into_iter().zip(on_card) {
                assert_eq!(desk.shown(1, card, word).await, times, "{word}");
            }
            assert_eq!(desk.press(1, page, "drop", "Milk").await, None);
        }
    }
}

const CHOICE: &str = r#"
import {
  type AllowListingSkip, type Confidential, type Default, handler, listWithSkip, pattern,
  type PatternState, type PerSpace, type Principal, UI, type UserRole,
} from "@commonfabric/pattern-language";
type Team = readonly [UserRole<"team">];
interface Note { text: string }
type State = {
  team: Principal[];
  notes: AllowListingSkip<Confidential<Default<Note[], []>, Team>>;
  chosen?: PerSpace<CHOSEN>;
};
const write = handler<{ text: Confidential<string, Team> }, State>(({ text }, s) => {
  s.notes.push({ text });
});
const choose = handler<{ text: string }, State>((_, s) => {
  const note = s.notes.at(0);
  if (note !== undefined) s.chosen = GIVEN;
});
const drop = handler<{ text: string }, State>((_, s) => {
  const note = s.notes.at(0);
  if (note !== undefined) s.notes.remove(note);
});
export const Page = pattern((s: PatternState<State>) => ({
  write: write(s), choose: choose(s), drop: drop(s),
  texts: [{ text: `The choice: ${s.chosen === undefined ? "none" : "some"}` }],
  [UI]: <ul>{listWithSkip(s.notes).map((note) => <li>{note.text}</li>)}</ul>,
}));
"#;

/// DATA-12. A field that names a row is for those who may know of the row. So a
/// person whom the server does not show the row gets no field that names it, and does not
/// learn whether the row is there.
#[tokio::test]
async fn a_field_that_names_a_withheld_row_is_withheld() {
    let team = |people: &[u8]| {
        let people = people.iter().map(|&n| did(&id(n)).into());
        Value::Array(people.map(|name| Some(Value::Text(name))).collect())
    };
    for (chosen, given) in [
        ("Note", "note"),
        ("{ word: string; note: Note }", "{ word: \"one\", note }"),
    ] {
        for open in [true, false] {
            let chosen = if open {
                chosen.into()
            } else {
                format!("Confidential<{chosen}, Team>")
            };
            let source = CHOICE.replace("CHOSEN", &chosen).replace("GIVEN", given);
            let mut desk = Desk::with(&source, &[("team", team(&[1, 2]))]).await;
            let page = desk.page;
            assert_eq!(desk.press(1, page, "write", "Milk").await, None);
            // The label does not fit into a field that everyone may read.
            let refused = open.then_some(ReasonClass::Policy);
            assert_eq!(desk.press(2, page, "choose", "").await, refused);
            let shown = if open { [1, 0] } else { [0, 1] };
            let words = ["The choice: none", "The choice: some"];
            assert_eq!(desk.read(2, page, words).await, shown);

            let roster = desk.lock.exports.active["input:entry#Page.team"];
            bind_input(&mut desk.owner, desk.admin, page.1, roster, 200, team(&[1])).await;
            for removed in [false, true] {
                let view = desk.lock.views.active["entry#Page.texts"];
                let mut left = desk.server.connect(2).await;
                let reply = open_view(&mut left, subscription(page.0, page.1, view)).await;
                assert_eq!(
                    matches!(reply, ServerMessage::First(_)),
                    open,
                    "{chosen}, {removed}: {reply:?}"
                );
                if !removed {
                    assert_eq!(desk.read(1, page, words).await, shown);
                    assert_eq!(desk.press(1, page, "drop", "").await, None);
                }
            }
        }
    }
}

/// A page and its card both show which line a field names. A later version of the page
/// keeps the lines for one person.
const PICKS: &str = r#"
import {handler,pattern,UI,type Confidential,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
interface Line {text:string}
interface Pick {line?:Line}
interface Shown {[UI]:JSX.Element}
type Lists = {lines:Line[];picks:Pick[]};
const Card = pattern((s:PatternState<Lists>)=>({texts:s.picks.map(p=>({text:SAID})), [UI]:<ul>{s.picks.map(p=><li>{SAID}</li>)}</ul>}));
type State = {lines:LINES;picks:Pick[];cards:Default<{card:InstanceRef<Shown>}[],[]>};
const pick = handler<{text:string},State>(({text},s)=>{
    s.lines.push({text});
    NAME
});
const drop = handler<{text:string},State>((_,s)=>{
    const line = s.lines.at(0);
    if (line!==undefined) s.lines.remove(line);
});
const make = handler<void,State>((_,s)=>{
    const card:InstanceRef<Shown> = Card({lines:s.lines,picks:s.picks});
    s.cards.push({card});
});
export const Page = pattern((s:PatternState<State>)=>({pick:pick(s),drop:drop(s),make:make(s),texts:s.picks.map(p=>({text:SAID})),[UI]:<main>{s.cards.map(c=><div>{c.card}</div>)}</main>}));
"#;

/// DATA-15, LABEL-46. A card keeps its version when its page makes the lines private. A
/// field that names a line then reads in the card as it does in the page: absent for a
/// person who may not know of the line, as if the line was removed.
#[tokio::test]
async fn a_card_reads_a_field_as_absent_where_its_page_hides_the_row() {
    let source = PICKS.replace(
        "SAID",
        r#"`${p.line===undefined?"names none":"names one"}`"#,
    );
    let named = "s.picks.push({line:s.lines.at(-1)});";
    let first = source.replace("LINES", "Line[]").replace("NAME", named);
    let empty = || Value::Array(vec![]);
    let given = [("lines", empty()), ("picks", empty())];
    let mut desk = Desk::with(&first, &given).await;
    let page = desk.page;
    let card = desk.make(page, "make").await;
    assert_eq!(desk.press(1, page, "pick", "Milk").await, None);
    let words = ["names none", "names one"];
    for person in [1, 2] {
        assert_eq!(desk.read(person, card, words).await, [0, 1], "{person}");
    }

    let user = "https://commonfabric.org/cfc/atom/User";
    let private = format!(
        "Confidential<Line[],readonly [{{type:{user:?};subject:{:?}}}]>",
        did(&id(1))
    );
    let next = source.replace("LINES", &private).replace("NAME", "");
    let saved = upgrade(&mut desk.owner, page, &next, &desk.lock, 3, 1).await;
    let SaveResult::Accepted { .. } = saved else {
        panic!("{saved:?}")
    };
    for (removed, person, shown) in [
        (false, 1, [0, 1]),
        (false, 2, [1, 0]),
        (true, 1, [1, 0]),
        (true, 2, [1, 0]),
    ] {
        if removed && person == 1 {
            assert_eq!(desk.press(1, page, "drop", "").await, None);
        }
        for target in [page, card] {
            let read = desk.read(person, target, words).await;
            assert_eq!(
                read,
                shown,
                "{} for {person}, removed: {removed}",
                if target == page { "page" } else { "card" }
            );
        }
    }
}
