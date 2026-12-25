//! Applications whose source loses a pattern of which they created instances.

use super::{
    instance_bindings::{address, database, instance, pattern},
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::{administration::LockEdit, argument::Argument};

const TYPES: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
interface Shown {title:string;[UI]:JSX.Element}
interface Entry {name:string;card?:InstanceRef<Shown>}
interface Line {text:string}
interface Kept {slip:InstanceRef<Shown>}
type State = {title:Default<string,"Board">;entries:Default<Entry[],[]>};
type Inside = {lines:Default<Line[],[]>;slips:Default<Kept[],[]>};
"#;

/// A card has rows of its own, a part, and instances that it created.
const CARD: &str = r#"
const Badge = pattern((s:PatternState<{label:string}>)=>({[UI]:<i>{s.label}</i>}));
const Slip = pattern((s:PatternState<{text:string}>)=>({title:s.text,[UI]:<b>{s.text}</b>}));
const note = handler<{text:string},Inside>(({text},s)=>{
    const slip:InstanceRef<Shown> = Slip({text});
    s.lines.push({text}); s.slips.push({slip});
});
const Card = pattern((s:PatternState<{name:string}&Inside>)=>({title:s.name,note:note(s),[UI]:<section>
    <Badge label={s.name}/>{s.lines.map(l=><p>{l.text}</p>)}{s.slips.map(e=><li>{e.slip}</li>)}
</section>}));
const add = handler<{name:string},State>(({name},s)=>{
    const card:InstanceRef<Shown> = Card({name}); s.entries.push({name,card});
});
"#;

const NO_CARD: &str = r#"
const add = handler<{name:string},State>(({name},s)=>{s.entries.push({name});});
"#;

const PAGE: &str = r#"
const rename = handler<{title:string},State>(({title},s)=>{s.title=title;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),rename:rename(s),title:s.title,titles:s.entries.map(e=>({title:e.card?.title ?? "no card"})),
    [UI]:<ul>{s.entries.map(e=><li>{e.name}{e.card ? <b>{e.card}</b> : null}</li>)}</ul>
}));
"#;

/// Shows an application of this space or of another one.
const HOST: &str = r#"
import {pattern,UI,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
interface Shown {title:string;[UI]:JSX.Element}
export const Page = pattern((s:PatternState<{app:InstanceRef<Shown>}>)=>({
    title:s.app.title,[UI]:<main>{s.app.title}{s.app}</main>
}));
"#;

fn with_card() -> String {
    format!("{TYPES}{CARD}{PAGE}")
}

fn without_card() -> String {
    format!("{TYPES}{NO_CARD}{PAGE}")
}

/// The card's pattern stays, and the one that it uses goes.
fn without_badge() -> String {
    let card = CARD.replace("<Badge label={s.name}/>", "{s.name}");
    let start = card.find("const Badge").unwrap();
    let end = card.find("const Slip").unwrap();
    format!("{TYPES}{}{}{PAGE}", &card[..start], &card[end..])
}

fn with_note() -> String {
    let card = CARD.replace("const Card", "const Note");
    let card = card.replace("= Card(", "= Note(");
    format!("{TYPES}{card}{PAGE}")
}

/// An owner at work with one application, across saves and restarts.
struct Board {
    dir: tempfile::TempDir,
    server: Server,
    owner: Socket,
    space: Space,
    app: Space,
    lock: PlanLock,
    revision: u64,
    events: u8,
}

impl Board {
    async fn new() -> Self {
        Self::with(&with_card()).await
    }

    async fn with(source: &str) -> Self {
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
        let lock = pattern(&mut owner, space, source, 1).await;
        let app = instance(&mut owner, space, &lock, 2, &[]).await;
        Self {
            dir,
            server,
            owner,
            space,
            app,
            lock,
            revision: 1,
            events: 10,
        }
    }

    fn next(&mut self) -> u8 {
        self.events += 1;
        self.events
    }

    async fn call(&mut self, target: Space, verb: &str, (name, text): (&str, &str)) {
        let n = self.next();
        let arguments = vec![(name, Argument::Text(text.into()))];
        call(&mut self.owner, target, verb, n, arguments).await;
    }

    async fn add(&mut self, name: &str) {
        self.call(self.app, "add", ("name", name)).await;
    }

    /// The instances that a handler created. The running server keeps the file
    /// locked, so this opens it without the right to write.
    fn created(&self) -> Vec<Space> {
        let flags = rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY;
        let path = database(self.dir.path(), self.app.0);
        let db = rusqlite::Connection::open_with_flags(path, flags).unwrap();
        let mut rows = db.prepare("SELECT id FROM linked_instances").unwrap();
        let rows = rows.query_map([], |row| Ok((self.app.0, row.get(0)?)));
        rows.unwrap().collect::<Result<_, _>>().unwrap()
    }

    /// Adds a card with the name "one", and "hello" as a note on it.
    async fn card(&mut self) -> Space {
        self.add("one").await;
        let [card] = self.created()[..] else {
            panic!("{:?}", self.created())
        };
        self.call(card, "note", ("text", "hello")).await;
        card
    }

    /// Saves the next source. Each edit renames the names of a pattern.
    async fn save(&mut self, source: &str, edits: Vec<LockEdit>) {
        let n = self.next();
        let bundle = SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: Some(self.lock.to_json().unwrap().into_bytes()),
        };
        let save = SourceMessage::SavePattern {
            request_id: n.into(),
            space: self.app.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Update,
            bundle,
        };
        let options = Options {
            edits,
            ..options(n, Condition::ExpectedRevision(self.revision))
        };
        let saved = save_message(&mut self.owner, save, options).await.0;
        let SaveResult::Accepted { lock, .. } = saved else {
            panic!("{saved:?}")
        };
        self.lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
        self.revision += 1;
    }

    /// Counts texts in what a view of an instance gives.
    async fn view(&mut self, target: Space, view: u32, texts: &[&str]) -> Vec<usize> {
        let rows = rows(&mut self.owner, target, view, None).await;
        texts.iter().map(|text| times(&rows, text)).collect()
    }

    /// Counts texts in what the page of an instance paints.
    async fn page(&self, app: Space, lock: &PlanLock, texts: &[&str]) -> Vec<usize> {
        let (_, render) = Tab::open(&self.server, "a page", app, lock).await;
        texts.iter().map(|text| times(&render, text)).collect()
    }

    /// Checks that the application shows its entry and the card with its note.
    async fn shows_the_card(&mut self) {
        let lock = self.lock.clone();
        let title = lock.views.active["entry#Page.title"];
        let titles = lock.views.active["entry#Page.titles"];
        assert_eq!(self.view(self.app, title, &["Board"]).await, [1]);
        assert_eq!(self.view(self.app, titles, &["one"]).await, [1]);
        // The name is painted by the entry and by the card's part, the note by
        // the card and by the instance that the card created.
        assert_eq!(self.page(self.app, &lock, &["one", "hello"]).await, [2, 2]);
    }

    async fn restart(self) -> Self {
        self.restart_after(|_| ()).await
    }

    /// Restarts the server. `change` has the space's database between.
    async fn restart_after(self, change: impl FnOnce(&rusqlite::Connection)) -> Self {
        self.server.stop().await;
        let path = database(self.dir.path(), self.app.0);
        change(&rusqlite::Connection::open(path).unwrap());
        let server = Server::start(self.dir.path(), 99).await;
        let owner = server.connect(1).await;
        Self {
            server,
            owner,
            ..self
        }
    }
}

/// What the author decides about the names of a pattern that gets another name:
/// they are retired, or they keep their numbers.
fn edits(lock: &PlanLock, from: &str, to: &str, keep: bool) -> Vec<LockEdit> {
    let sections = [
        ("relations", &lock.relations),
        ("derivedSites", &lock.derived_sites),
        ("views", &lock.views),
        ("templates", &lock.templates),
        ("exports", &lock.exports),
    ];
    let mut edits = vec![];
    for (section, names) in sections {
        // The compiler makes the names of an event's fields itself.
        let names = names.active.keys().filter(|n| !n.starts_with("event:"));
        for name in names.filter(|n| n.contains(from)) {
            edits.push(LockEdit {
                section: section.into(),
                name: name.clone(),
                rename_to: keep.then(|| name.replace(from, to)),
            });
        }
    }
    edits
}

/// Uses an application after a save that changed the pattern of its card, and
/// after another one that brings the pattern back.
async fn keeps_its_card(source: String, decide: impl Fn(&PlanLock, &str, &str) -> Vec<LockEdit>) {
    let mut board = Board::new().await;
    let card = board.card().await;
    let first = board.lock.clone();
    board.shows_the_card().await;
    let names = decide(&first, "entry#Card", "entry#Note");
    board.save(&source, names).await;
    board.shows_the_card().await;
    // The card runs on with the version that it has.
    board.call(card, "note", ("text", "later")).await;
    let title = first.views.active["entry#Card.title"];
    assert_eq!(board.view(card, title, &["one"]).await, [1]);
    board.add("two").await;
    let mut board = board.restart().await;
    board.shows_the_card().await;
    let lock = board.lock.clone();
    let cards = 1 + usize::from(source.contains("Slip("));
    let texts = ["later", "two"];
    assert_eq!(board.page(board.app, &lock, &texts).await, [2, cards]);

    let back = decide(&lock, "entry#Note", "entry#Card");
    board.save(&with_card(), back).await;
    board.shows_the_card().await;
    board.add("three").await;
    let lock = board.lock.clone();
    assert_eq!(board.page(board.app, &lock, &["three"]).await, [2]);
}

#[tokio::test]
async fn an_application_keeps_a_card_whose_pattern_was_removed() {
    keeps_its_card(without_card(), |_, _, _| vec![]).await;
}

#[tokio::test]
async fn an_application_keeps_a_card_whose_part_was_removed() {
    keeps_its_card(without_badge(), |_, _, _| vec![]).await;
}

#[tokio::test]
async fn an_application_keeps_a_card_whose_pattern_was_replaced() {
    keeps_its_card(with_note(), |lock, from, to| edits(lock, from, to, false)).await;
}

#[tokio::test]
async fn an_application_keeps_a_card_whose_pattern_was_renamed() {
    keeps_its_card(with_note(), |lock, from, to| edits(lock, from, to, true)).await;
}

/// Opens the page that an instance has of its own.
#[tokio::test]
async fn a_card_whose_pattern_was_removed_keeps_its_own_page() {
    let mut board = Board::new().await;
    let card = board.card().await;
    let mut lock = board.lock.clone();
    let view = lock.views.active["entry#Card.[UI]"];
    lock.views.active.insert("entry#Page.[UI]".into(), view);
    let texts = ["one", "hello"];
    assert_eq!(board.page(card, &lock, &texts).await, [1, 2]);
    board.save(&without_card(), vec![]).await;
    assert_eq!(board.page(card, &lock, &texts).await, [1, 2]);
}

/// The version of a card can be damaged in the store. Then the card says so,
/// and everything beside it works.
#[tokio::test]
async fn a_card_that_cannot_be_loaded_leaves_the_rest_of_the_page() {
    let mut board = Board::new().await;
    let card = board.card().await;
    let names = edits(&board.lock, "entry#Card", "entry#Note", false);
    board.save(&with_note(), names).await;
    board.add("two").await;
    let lock = board.lock.clone();
    let texts = ["one", "hello", "two", "This item is not available."];
    assert_eq!(board.page(board.app, &lock, &texts).await, [2, 2, 2, 0]);

    let keeps_source = |kept: bool| {
        move |db: &rusqlite::Connection| {
            let changed = db.execute(
                "UPDATE plans SET has_files = ?
                 WHERE hash = (SELECT plan FROM instances WHERE id = ?)",
                rusqlite::params![kept, card.1],
            );
            assert_eq!(changed.unwrap(), 1);
        }
    };
    let mut board = board.restart_after(keeps_source(false)).await;
    assert_eq!(board.page(board.app, &lock, &texts).await, [1, 0, 2, 1]);
    board.call(board.app, "rename", ("title", "Later")).await;
    let title = lock.views.active["entry#Page.title"];
    assert_eq!(board.view(board.app, title, &["Later"]).await, [1]);

    let board = board.restart_after(keeps_source(true)).await;
    assert_eq!(board.page(board.app, &lock, &texts).await, [2, 2, 2, 0]);
}

/// Another application shows the one whose source lost the pattern, or a card
/// of that pattern.
#[tokio::test]
async fn a_host_shows_an_application_that_keeps_a_card_of_a_removed_pattern() {
    let mut board = Board::new().await;
    let card = board.card().await;
    let here = (board.app.0, Value::Ref(board.app.1));
    let far = (id(11), create(&mut board.owner, &genesis(11, 1, 8)).await);
    let there = (far.0, address(&board.server, board.app));
    let alone = (board.app.0, Value::Ref(card.1));
    let mut hosts = vec![];
    for (space, app) in [here, there, alone] {
        let space = if space == far.0 { far } else { board.space };
        let n = board.next();
        let lock = pattern(&mut board.owner, space, HOST, n).await;
        let n = board.next();
        let host = instance(&mut board.owner, space, &lock, n, &[("app", app)]).await;
        hosts.push((host, lock));
    }
    let (alone, its_lock) = hosts.pop().unwrap();
    let mut open = vec![];
    for (host, lock) in &hosts {
        let (tab, render) = Tab::open(&board.server, "a host", *host, lock).await;
        assert_eq!(times(&render, "Board"), 1);
        open.push(tab);
    }
    board.save(&without_card(), vec![]).await;
    board.call(board.app, "rename", ("title", "Later")).await;
    for (tab, place) in open.iter_mut().zip(["the same space", "another space"]) {
        tab.follow(place, vec!["Later"]).await;
    }
    for restart in [false, true] {
        if restart {
            board = board.restart().await;
        }
        for (host, lock) in &hosts {
            let title = lock.views.active["entry#Page.title"];
            assert_eq!(board.view(*host, title, &["Later"]).await, [1]);
            let texts = ["Later", "one", "hello"];
            assert_eq!(board.page(*host, lock, &texts).await, [1, 2, 2]);
        }
        // The host paints the title, and the card's part paints it again.
        let texts = ["one", "hello"];
        assert_eq!(board.page(alone, &its_lock, &texts).await, [2, 2]);
    }
}

/// A page that is open during the save goes on, and shows what the card writes.
#[tokio::test]
async fn an_open_page_keeps_a_card_whose_pattern_was_removed() {
    let mut board = Board::new().await;
    let card = board.card().await;
    let (mut tab, render) = Tab::open(&board.server, "the page", board.app, &board.lock).await;
    assert_eq!(times(&render, "hello"), 2);
    board.save(&without_card(), vec![]).await;
    board.call(card, "note", ("text", "later")).await;
    tab.follow("the page", vec!["later"]).await;
    board.shows_the_card().await;
}

/// Probe, not to be merged: which page of a card opens in a browser.
#[tokio::test]
async fn probe_pages_of_a_card() {
    let ui = {
        let start = CARD.find("<section>").unwrap();
        let end = CARD.find("</section>").unwrap() + "</section>".len();
        &CARD[start..end]
    };
    let forms = [
        "<b>{s.name}</b>",
        "<b><Badge label={s.name}/></b>",
        "<b>{s.name}{s.lines.map(l=><p>{l.text}</p>)}</b>",
        "<b>{s.name}{s.slips.map(e=><li>{e.slip}</li>)}</b>",
        "<b><Badge label={s.name}/>{s.lines.map(l=><p>{l.text}</p>)}</b>",
        "<b><Badge label={s.name}/>{s.slips.map(e=><li>{e.slip}</li>)}</b>",
        ui,
    ];
    let mut found = String::new();
    for form in forms {
        let source = with_card().replace(ui, form) + "export default Page;";
        let mut board = Board::with(&source).await;
        board.add("one").await;
        let [card] = board.created()[..] else {
            panic!()
        };
        let view = board.lock.views.active["entry#Card.[UI]"];
        for filled in [false, true] {
            if filled {
                board.call(card, "note", ("text", "hello")).await;
            }
            let opened = Tab::attempt(&board.server, card, view).await;
            let shown = opened.map(|(_, r)| [times(&r, "one"), times(&r, "hello")]);
            found += &format!("\n{form} filled={filled}: {shown:?}");
        }
    }
    panic!("{found}");
}

/// Probe, not to be merged: what an open page shows after a save.
#[tokio::test]
async fn probe_open_pages_after_a_save() {
    let mut found = String::new();
    let other = with_card().replace("\"Board\"", "\"Another\"");
    let more = with_card().replace("<b>{s.text}</b>", "<b>{s.text}!</b>");
    for (name, next) in [
        ("another default", other),
        ("another slip", more),
        ("no card", without_card()),
    ] {
        let mut board = Board::new().await;
        let card = board.card().await;
        let n = board.next();
        let lock = pattern(&mut board.owner, board.space, HOST, n).await;
        let n = board.next();
        let app = Value::Ref(board.app.1);
        let host = instance(&mut board.owner, board.space, &lock, n, &[("app", app)]).await;
        let view = board.lock.views.active["entry#Page.[UI]"];
        let hosts = lock.views.active["entry#Page.[UI]"];
        let texts = |r: &[u8]| ["one", "hello", "first", "later"].map(|t| times(r, t));
        let (mut page, r) = Tab::attempt(&board.server, board.app, view).await.unwrap();
        found += &format!("\n{name}: page {:?}", texts(&r));
        let (mut outer, r) = Tab::attempt(&board.server, host, hosts).await.unwrap();
        found += &format!("\n{name}: host {:?}", texts(&r));
        board.call(card, "note", ("text", "first")).await;
        found += &format!(
            "\n{name}: page before the save {}",
            page.sees("first").await
        );
        found += &format!(
            "\n{name}: host before the save {}",
            outer.sees("first").await
        );
        board.save(&next, vec![]).await;
        board.call(card, "note", ("text", "later")).await;
        found += &format!("\n{name}: page after the save {}", page.sees("later").await);
        found += &format!(
            "\n{name}: host after the save {}",
            outer.sees("later").await
        );
        for (what, instance, view) in [("page", board.app, view), ("host", host, hosts)] {
            let r = Tab::attempt(&board.server, instance, view).await;
            let r = r.map(|(_, r)| texts(&r));
            found += &format!("\n{name}: new {what} {r:?}");
        }
    }
    panic!("{found}");
}
