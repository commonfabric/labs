//! An update that makes a label stricter writes nothing into stored rows. Each
//! way of reading adds the installed label, so it closes those rows as well.

use super::instance_bindings::{SPACE_WISH, instance, pattern, removes, withholds};
use super::*;

/// Each alias stands for the rule of one part of the state, and of the output
/// that shows it. A test puts what the page shows in the place of `PAGE`.
const SHELF: &str = r#"
import {
    handler, pattern, searchText, UI, type JSX, type PatternState, type Default, type Confidential,
    type PerUser, type Text, type Verb,
} from '@commonfabric/pattern-language';
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER" }];
type Title<T> = T;
type Body<T> = T;
type Words<T> = T;
type Items<T> = T;
interface Item { rank: number; text: Words<string> }
type State = {
    title: Title<Default<string, "empty">>;
    body: Body<Default<Text, "abc">>;
    items: Items<Default<Item[], []>>;
    draft: PerUser<Default<string, "">>;
};
type Output = {
    add: Verb<void>;
    title: Title<string>;
    [UI]: JSX.Element;
};
const add = handler<void, State>((_, s) => {
    s.title = "alpha";
    s.body = "stored";
    s.items.push({ rank: 1, text: "alpha" });
});
export const Shelf = pattern<State, Output>((s: PatternState<State>) => ({
    add: add(s),
    title: s.title,
    [UI]: <main>PAGE</main>,
}));
"#;

/// A page that gives its list to an instance that it creates. A save moves the
/// page to the new version, and the instance keeps the version that it has. No
/// constant of a handler holds the text of the line.
const LENDER: &str = r#"
import {
    handler, pattern, UI, type Confidential, type Default, type InstanceRef, type JSX,
    type PatternState, type Verb,
} from '@commonfabric/pattern-language';
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER" }];
type Words<T> = T;
interface Bare {}
interface Line { rank: number; text: Words<string> }
type LentState = { lines: Line[] };
export const Lent = pattern((s: PatternState<LentState>) => ({
    [UI]: <div>
        <p>{s.lines.map(line => line.text).join("; ")}</p>
        <p>{s.lines.map(line => `rank ${line.rank}`).join("; ")}</p>
    </div>,
}));
type State = { lines: Line[]; lent: Default<{ piece: InstanceRef<Bare> }[], []> };
const add = handler<void, State>((_, s) => {
    s.lines.push({ rank: 1, text: `alpha ${s.lines.length}` });
});
const lend = handler<void, State>((_, s) => {
    const piece: InstanceRef<Bare> = Lent({ lines: s.lines });
    s.lent.push({ piece });
});
type Output = { add: Verb<void>; lend: Verb<void>; [UI]: JSX.Element };
export const Shelf = pattern<State, Output>((s: PatternState<State>) => ({
    add: add(s),
    lend: lend(s),
    [UI]: <main>{s.lines.map(line => <b>{line.text}</b>)}</main>,
}));
"#;

/// A part of the state, and a place that shows it: an output of `Shelf`, what
/// the page holds, and the text that a reader receives. Each has a page of its own,
/// so that no other place can give the value away.
const PLACES: [(&str, &str, &str, &str); 10] = [
    ("Title", "title", "", "alpha"),
    // An editor gets its text in another form, so the page also shows it.
    (
        "Body",
        "[UI]",
        "<cf-code-editor $value={s.body} /><p>{s.body}</p>",
        "stored",
    ),
    ("Words", "[UI]", LIST, "list alpha"),
    ("Items", "[UI]", LIST, "list alpha"),
    (
        "Words",
        "[UI]",
        r#"{s.items.toSorted((a, b) => a.rank - b.rank).slice(0, 5)
            .map(item => <p>{"window " + item.text}</p>)}"#,
        "window alpha",
    ),
    (
        "Words",
        "[UI]",
        r#"{searchText(s.items, "alpha", { fields: item => [item.text] })
            .map(hit => <p>{"search " + hit.row.text}</p>)}"#,
        "search alpha",
    ),
    // These show no text, and each number or rank depends on one.
    (
        "Words",
        "[UI]",
        r#"<p>{`found ${searchText(s.items, "alpha", { fields: item => [item.text] }).length}`}</p>"#,
        "found 2",
    ),
    (
        "Words",
        "[UI]",
        r#"{searchText(s.items, "alpha", { fields: item => [item.text] })
            .map(hit => <p>{`hit ${hit.row.rank}`}</p>)}"#,
        "hit 1",
    ),
    (
        "Words",
        "[UI]",
        r#"<p>{`sorted ${s.items.toSorted((a, b) => a.text < b.text ? -1 : 1).slice(0, 5).length}`}</p>"#,
        "sorted 2",
    ),
    (
        "Words",
        "[UI]",
        r#"<p>{s.items.some(item => item.text === "alpha") ? "matches" : "differs"}</p>"#,
        "matches",
    ),
];
const LIST: &str = r#"{s.items.map(item => <p>{"list " + item.text}</p>)}"#;

const OWNER: u8 = 1;
const OTHER: u8 = 2;

/// An installed `Shelf` whose title and only item hold `alpha`. Another person
/// can write in its space.
struct Shelf {
    server: Server,
    owner: Socket,
    other: Socket,
    shelf: Space,
    space: Space,
    lock: commonfabric_core_compiler::PlanLock,
    revision: u64,
    source: String,
    dir: tempfile::TempDir,
}

/// Whether a message holds `text`, in either of its two encodings.
pub(super) fn holds(bytes: &[u8], text: &str) -> bool {
    let units: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let holds = |text: &[u8]| bytes.windows(text.len()).any(|v| v == text);
    holds(&units) || holds(text.as_bytes())
}

/// What a page holds beside its plans. A plan is the same for every person, and has
/// the texts that the source of a pattern writes down.
fn data(page: &[u8]) -> Vec<u8> {
    let ServerMessage::First(mut first) = ServerMessage::decode(page).unwrap() else {
        panic!("a page")
    };
    first.dictionaries.plans.clear();
    ServerMessage::First(first).encode().unwrap()
}

/// What a browser of person `reader` gets for `view`, if it opens.
pub(super) async fn page(
    server: &Server,
    reader: u8,
    branch: Option<u64>,
    target: Space,
    view: u32,
) -> Option<Vec<u8>> {
    let request = subscription(target.0, target.1, view);
    let request = ClientMessage::decode(&request).unwrap();
    let url = format!("ws://{}/ws", server.addr);
    let mut browser = socket::authenticate_url(url, reader).await;
    let bytes = exchange(&mut browser, request.encode_scoped(branch).unwrap()).await;
    match ServerMessage::decode(&bytes).unwrap() {
        ServerMessage::First(_) => Some(bytes.to_vec()),
        ServerMessage::Refusal(RefusalMessage {
            reason: Refusal::NotFound | Refusal::Refused,
            ..
        }) => None,
        other => panic!("{other:?}"),
    }
}

/// Installs `source` in the space with this number, as its `root` or beside it.
/// Returns the instance, its lock, and the directory of the space.
async fn install(
    server: &Server,
    number: u8,
    source: &str,
    root: bool,
) -> (Space, commonfabric_core_compiler::PlanLock, Space) {
    let modules = [("main.tsx", source)];
    let bindings = |_: &_| Default::default();
    let (frame, lock, space) =
        install_instance(server, number, "main.tsx", &modules, bindings, root).await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let instance = instance.as_slice().try_into().unwrap();
    ((space.0, instance), lock, space)
}

impl Shelf {
    async fn start(page: &str) -> Self {
        Self::install(page, false).await
    }

    async fn install(page: &str, root: bool) -> Self {
        Self::open(SHELF.replace("PAGE", page), root).await
    }

    async fn open(source: String, root: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (shelf, lock, space) = install(&server, 11, &source, root).await;
        let mut owner = server.connect(OWNER).await;
        invoke_unit(&mut owner, shelf, "add", 5).await;
        Self {
            owner,
            other: server.connect(OTHER).await,
            server,
            shelf,
            space,
            lock,
            revision: 1,
            source,
            dir,
        }
    }

    async fn restart(self) -> Self {
        drop((self.owner, self.other));
        self.server.stop().await;
        let server = Server::start(self.dir.path(), 99).await;
        Self {
            owner: server.connect(OWNER).await,
            other: server.connect(OTHER).await,
            server,
            ..self
        }
    }

    fn view(&self, name: &str) -> u32 {
        self.lock.views.active[&format!("entry#Shelf.{name}")]
    }

    /// Whether a browser of person `reader` receives `text` from `view`. A view
    /// that is refused shows nothing.
    async fn shows(&self, reader: u8, branch: Option<u64>, view: &str, text: &str) -> bool {
        let view = self.view(view);
        self.receives(reader, branch, self.shelf, view, text).await
    }

    async fn receives(
        &self,
        reader: u8,
        branch: Option<u64>,
        target: Space,
        view: u32,
        text: &str,
    ) -> bool {
        let page = self.page(reader, branch, target, view).await;
        page.is_some_and(|bytes| holds(&data(&bytes), text))
    }

    /// What a browser of person `reader` gets for `view`, if it opens.
    async fn page(
        &self,
        reader: u8,
        branch: Option<u64>,
        target: Space,
        view: u32,
    ) -> Option<Vec<u8>> {
        page(&self.server, reader, branch, target, view).await
    }

    /// Lets the other person fork branches, which only an owner of the space can.
    /// A label still names the first person alone.
    async fn promote(&mut self) {
        let promote = SpaceVerb::Grant(person(OTHER), Role::Owner);
        commit(&mut self.owner, self.space, 19, promote).await;
    }

    /// Creates the instance of `LENDER` that gets the list.
    async fn lend(&mut self) -> Space {
        let before = ids(&rows(&mut self.owner, self.space, 9, None).await);
        invoke_unit(&mut self.owner, self.shelf, "lend", 6).await;
        let after = ids(&rows(&mut self.owner, self.space, 9, None).await);
        let created = after.into_iter().find(|id| !before.contains(id)).unwrap();
        (self.space.0, created)
    }

    /// Forks a branch. Only this person can open its pages.
    async fn fork(&self, person: u8, n: u8) -> u64 {
        let mut socket = self.server.connect(person).await;
        let position = subscribe(&mut socket, self.space, 9).await.positions;
        let base = one(position.space.to_le_bytes());
        let fork = event(self.space, n, SpaceVerbId::Branch, base, None);
        let frame = invoke(&mut socket, fork).await;
        let Value::Bytes(id) = result(&frame) else {
            panic!("{frame:?}")
        };
        u64::from_le_bytes(id.as_slice().try_into().unwrap())
    }

    /// Saves the source with a rule for each of `parts`, and with `edits`.
    /// Returns the notices about stored rows.
    async fn restrict(&mut self, parts: &[&str], edits: &[(&str, &str)]) -> Vec<String> {
        let mut source = self.source.clone();
        let rules = parts.iter().map(|part| {
            let alias = format!("type {part}<T> = ");
            (
                format!("{alias}T;"),
                format!("{alias}Confidential<T, Owner>;"),
            )
        });
        let edits = edits.iter().map(|&(from, to)| (from.into(), to.into()));
        for (from, to) in rules.chain(edits) {
            assert_eq!(source.matches(&*from).count(), 1, "{from}");
            source = source.replace(&*from, &to);
        }
        self.save(&source).await
    }

    /// Saves the next version. Returns the notices about stored rows.
    async fn save(&mut self, source: &str) -> Vec<String> {
        let message = SourceMessage::SavePattern {
            request_id: 4,
            space: self.space.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Update,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source.replace("OWNER", &did(&id(1))))].into(),
                lock: Some(self.lock.to_json().unwrap().into_bytes()),
            },
        };
        let event = 29 + u8::try_from(self.revision).unwrap();
        let options = options(event, Condition::ExpectedRevision(self.revision));
        let (saved, _) = save_message(&mut self.owner, message, options).await;
        let SaveResult::Accepted {
            diagnostics, lock, ..
        } = saved
        else {
            panic!("{saved:?}")
        };
        self.lock =
            commonfabric_core_compiler::PlanLock::parse(str::from_utf8(&lock).unwrap()).unwrap();
        self.revision += 1;
        let notices = diagnostics.into_iter().filter(|d| d.rule == "stored-rows");
        notices.map(|d| d.message).collect()
    }

    /// Installs a `Book` in another space. Its list links to the shelf, and it
    /// keeps a copy of the title. Returns the instance, its view of the titles,
    /// and a call that copies the title again.
    async fn book(&mut self) -> (Space, u32, EventMessage) {
        use commonfabric_core_protocol::argument::{Argument, encode_arguments};
        use commonfabric_core_protocol::describe::Type;
        let (book, book_lock, _) = install(&self.server, 10, BOOK, false).await;
        let describe = Describe {
            request_id: 1,
            space: book.0,
            instance: book.1,
        };
        let bytes = exchange(&mut self.other, describe.encode().unwrap()).await;
        let described = Described::decode(&bytes).unwrap();
        let call = |name: &str, n| {
            let verb = described.exports.iter().find(|e| e.name == name).unwrap();
            let Some(Type::Record(fields)) = &verb.event else {
                panic!()
            };
            let piece = Argument::ExternalInstance {
                space: self.shelf.0,
                instance: self.shelf.1,
            };
            let bytes = encode_arguments(&[(fields[0].id, piece)].into()).unwrap();
            let mut message = event(book, n, SpaceVerbId::Leave, bytes, None);
            message.handler = verb.id;
            message.plan = Some(described.plan_hash.0);
            message
        };
        let calls = [call("append", 5), call("copy", 6), call("copy", 7)];
        let address = format!(
            "cf://{}/{}/cfrow1:{}",
            self.server.addr,
            did(&self.shelf.0),
            hex::encode(self.shelf.1)
        );
        assert!(matches!(
            lookup_address(&mut self.other, address).await,
            Resolved::Found { .. }
        ));
        // `Book` keeps a copy for all its readers, so the title has to be public.
        let public = SpaceVerb::Grant(Subject::Everyone, Role::Reader);
        commit(&mut self.owner, self.space, 19, public).await;
        let [append, before, after] = calls;
        for message in [append, before] {
            let frame = invoke(&mut self.other, message).await;
            assert_eq!(result(&frame), &Value::Unit);
        }
        let titles = book_lock.views.active["entry#Book.titles"];
        assert_value(
            &rows(&mut self.other, book, titles, None).await,
            Value::text(&"alpha".into()),
        );
        (book, titles, after)
    }
}

#[tokio::test]
async fn a_stricter_label_closes_stored_rows() {
    for (part, view, page, text) in PLACES {
        let mut shelf = Shelf::start(page).await;
        // A window over one item compares no texts.
        invoke_unit(&mut shelf.owner, shelf.shelf, "add", 6).await;
        shelf.promote().await;
        let mut places = [(OWNER, vec![None]), (OTHER, vec![None])];
        for (person, branches) in &mut places {
            branches.push(Some(shelf.fork(*person, 20 + *person).await));
            for &branch in &*branches {
                let open = shelf.shows(*person, branch, view, text).await;
                assert!(open, "{text} before the save, {person}, branch {branch:?}");
            }
        }
        assert_eq!(shelf.restrict(&[part], &[]).await, [] as [&str; 0]);
        for (person, branches) in &mut places {
            branches.push(Some(shelf.fork(*person, 22 + *person).await));
            for &branch in &*branches {
                let open = shelf.shows(*person, branch, view, text).await;
                let case = format!("{part}: {text} after the save, {person}, branch {branch:?}");
                assert_eq!(open, *person == OWNER, "{case}");
            }
        }
        shelf.server.stop().await;
    }
}

/// A branch from before the save runs the version without the label. The page of
/// the other person opens there as well, and none of its bytes hold the title.
#[tokio::test]
async fn a_stricter_label_leaves_the_rest_of_a_page_on_a_branch() {
    // Each browser gets the plan with the constants of its handlers, so the title
    // is a text that no constant holds.
    let source = SHELF.replace("PAGE", LIST);
    let source = source.replace(r#""alpha";"#, r#"`secret ${s.items.length}`;"#);
    let mut shelf = Shelf::open(source, false).await;
    shelf.promote().await;
    let mut branches = Vec::new();
    for person in [OWNER, OTHER] {
        branches.push((person, shelf.fork(person, 20 + person).await));
    }
    shelf.restrict(&["Title"], &[]).await;
    for person in [OWNER, OTHER] {
        branches.push((person, shelf.fork(person, 22 + person).await));
    }
    let view = shelf.view("[UI]");
    for (person, branch) in branches {
        let case = format!("person {person}, branch {branch}");
        let page = shelf.page(person, Some(branch), shelf.shelf, view).await;
        let page = page.unwrap_or_else(|| panic!("{case}"));
        assert!(holds(&page, "list alpha"), "{case}");
        assert!(person == OWNER || !holds(&page, "secret 0"), "{case}");
        let title = shelf.shows(person, Some(branch), "title", "secret 0").await;
        assert_eq!(title, person == OWNER, "{case}");
    }
    shelf.server.stop().await;
}

#[tokio::test]
async fn a_stricter_label_closes_stored_rows_for_another_space() {
    let mut shelf = Shelf::start("").await;
    let (book, titles, after) = shelf.book().await;

    shelf.restrict(&["Title"], &[]).await;
    assert_value(
        &rows(&mut shelf.owner, book, titles, None).await,
        Value::text(&"alpha".into()),
    );
    let title = Value::text(&"alpha".into());
    assert_value_withheld(&mut shelf.other, book, titles, &title).await;
    let frame = invoke(&mut shelf.other, after).await;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Refused { .. }),
        "{frame:?}"
    );
    shelf.server.stop().await;
}

/// A page that is open during the save loses the value too, also one in another
/// space that links to the instance.
#[tokio::test]
async fn a_stricter_label_withdraws_the_value_from_open_pages() {
    let mut shelf = Shelf::start(LIST).await;
    let (book, titles, _) = shelf.book().await;
    let mut pages = Vec::new();
    for (target, view) in [
        (shelf.shelf, shelf.view("title")),
        (shelf.shelf, shelf.view("[UI]")),
        (book, titles),
    ] {
        let url = format!("ws://{}/ws", shelf.server.addr);
        let mut page = socket::authenticate_url(url, OTHER).await;
        let bytes = exchange(&mut page, subscription(target.0, target.1, view)).await;
        assert!(holds(&bytes, "alpha"), "view {view} before the save");
        pages.push((view, page));
    }
    shelf.restrict(&["Title", "Words"], &[]).await;
    invoke_unit(&mut shelf.owner, shelf.shelf, "add", 6).await;
    for (view, page) in &mut pages {
        loop {
            let message = timeout(LIMIT, page.next()).await;
            let message = message.unwrap_or_else(|_| panic!("view {view} keeps the value"));
            // An installation ends the sessions of its space.
            let Some(Ok(Message::Binary(bytes))) = message else {
                break;
            };
            assert!(!holds(&bytes, "alpha"), "view {view} after the save");
            if let Some(Control::Closing { .. }) = Control::decode(&bytes) {
                break;
            }
            if let ServerMessage::Refusal(_) = ServerMessage::decode(&bytes).unwrap() {
                break;
            }
            let (frame, ended) = FrameMessage::decode_batch(&bytes).unwrap();
            let mut deltas = frame.deltas.iter();
            if !ended.is_empty() || deltas.any(|d| removes(&d.delta) || withholds(&d.delta, true)) {
                break;
            }
        }
    }
    shelf.server.stop().await;
}

/// An instance keeps the version that it was created with. The rows that it was
/// given belong to the page, so it reads them with the label that the page's
/// version declares now, although its own version declares none.
#[tokio::test]
async fn a_stricter_label_closes_the_rows_that_a_page_gave_to_an_instance() {
    let mut shelf = Shelf::open(LENDER.into(), false).await;
    let lent = shelf.lend().await;
    let view = shelf.lock.views.active["entry#Lent.[UI]"];
    let places = [(shelf.shelf, shelf.view("[UI]")), (lent, view)];
    for (target, view) in places {
        let open = shelf.receives(OTHER, None, target, view, "alpha 0").await;
        assert!(open, "view {view} before the save");
    }
    shelf.promote().await;
    let branch = shelf.fork(OTHER, 21).await;
    shelf.restrict(&["Words"], &[]).await;
    for (target, view) in places {
        let open = shelf.receives(OWNER, None, target, view, "alpha 0").await;
        assert!(open, "view {view} for the owner after the save");
        for branch in [None, Some(branch)] {
            let open = shelf.receives(OTHER, branch, target, view, "alpha 0").await;
            assert!(!open, "view {view} after the save, branch {branch:?}");
        }
    }
    shelf.server.stop().await;
}

/// The rows of a deleted list stay stored. A deleted field loses its values, and a branch
/// restores the value of a row that changed after the fork from the log. Both keep the
/// rule of the last version that had the field or the list. The version that deletes them
/// declares no rule at all.
///
/// A branch opens no page of an instance for anybody if a list was deleted and its earlier
/// versions declare it differently. So the test does not ask what the owner sees of a list.
#[tokio::test]
async fn a_private_field_stays_private_after_a_save_deletes_it() {
    let push = r#"s.items.push({ rank: 1, text: "alpha" });"#;
    let change = r#"
    for (const item of s.items) item.text = "beta";
    if (s.items.length === 0) s.items.push({ rank: 1, text: "alpha" });
"#;
    let source = SHELF.replace("PAGE", LIST).replace(push, change);
    let field = [
        ("rank: number; text: Words<string>", "rank: number"),
        (change, "s.items.push({ rank: 1 });"),
        (LIST, ""),
    ];
    let list = [
        ("items: Items<Default<Item[], []>>;", ""),
        (change, ""),
        (LIST, ""),
    ];
    for (deleted, edits) in [("field", field), ("list", list)] {
        let mut shelf = Shelf::open(source.clone(), false).await;
        shelf.promote().await;
        let mut branches = Vec::new();
        for person in [OWNER, OTHER] {
            branches.push((person, shelf.fork(person, 20 + person).await));
        }
        invoke_unit(&mut shelf.owner, shelf.shelf, "add", 6).await;
        shelf.restrict(&["Words"], &[]).await;
        shelf.restrict(&[], &edits).await;
        for (person, branch) in branches {
            let case = format!("{deleted} deleted, person {person}");
            let private = shelf.shows(person, Some(branch), "[UI]", "list alpha");
            let private = private.await;
            assert!(person == OWNER || !private, "{case}");
            if deleted == "field" {
                assert_eq!(private, person == OWNER, "{case}");
                let title = shelf.shows(person, Some(branch), "title", "alpha").await;
                assert!(title, "{case}");
            }
        }
        shelf.server.stop().await;
    }
}

/// A server that cannot read the version of the page does not know the rules for
/// the list that the page gave away. It withholds the list, and an output of the
/// instance that does not show the list still opens.
#[tokio::test]
async fn a_list_is_withheld_if_the_version_of_its_owner_cannot_be_read() {
    use commonfabric_core_ir::plan::{PlanHash, UNREADABLE};
    let source = LENDER
        .replace("LentState = {", "LentState = { name: string;")
        .replace("    [UI]: <div>", "    name: s.name,\n    [UI]: <div>")
        .replace("Lent({", "Lent({ name: `name ${s.lines.length}`,");
    let mut shelf = Shelf::open(source, false).await;
    let lent = shelf.lend().await;
    let [name, list] =
        ["name", "[UI]"].map(|v| shelf.lock.views.active[&format!("entry#Lent.{v}")]);
    shelf.restrict(&["Words"], &[]).await;
    let describe = Describe {
        request_id: 1,
        space: shelf.shelf.0,
        instance: shelf.shelf.1,
    };
    let bytes = exchange(&mut shelf.owner, describe.encode().unwrap()).await;
    let version = PlanHash(Described::decode(&bytes).unwrap().plan_hash.0);
    for readable in [true, false] {
        if !readable {
            UNREADABLE.lock().unwrap().insert(version);
            shelf = shelf.restart().await;
        }
        let shown = shelf.receives(OWNER, None, lent, list, "alpha 0").await;
        assert_eq!(shown, readable);
        let named = shelf.receives(OWNER, None, lent, name, "name 1").await;
        assert!(named, "readable: {readable}");
    }
    UNREADABLE.lock().unwrap().remove(&version);
    shelf.server.stop().await;
}

/// A wish reads what the root of its space declares now.
#[tokio::test]
async fn a_stricter_label_withholds_the_value_from_a_wish() {
    let mut shelf = Shelf::install("", true).await;
    let wish = pattern(&mut shelf.owner, shelf.space, SPACE_WISH, 21).await;
    let page = instance(&mut shelf.owner, shelf.space, &wish, 22, &[]).await;
    let view = wish.views.active["entry#Page.[UI]"];
    for reader in [OWNER, OTHER] {
        let open = shelf.receives(reader, None, page, view, "alpha").await;
        assert!(open, "person {reader} before the save");
    }
    shelf.restrict(&["Title"], &[]).await;
    let open = shelf.receives(OWNER, None, page, view, "alpha").await;
    assert!(open, "the owner after the save");
    // The page opens without the title.
    let other = shelf.page(OTHER, None, page, view).await.unwrap();
    assert!(!holds(&other, "alpha"), "another person after the save");
    shelf.server.stop().await;
}

/// A new field with a label starts with the default of its declaration in rows
/// that are already stored.
#[tokio::test]
async fn a_save_adds_a_private_field_to_stored_rows() {
    let mut shelf = Shelf::start(LIST).await;
    let notes = r#"text: Words<string>; note: Confidential<Default<string, "unread">, Owner> }"#;
    let edits = [
        ("text: Words<string> }", notes),
        (r#"{"list " + item.text}"#, "{item.note}"),
    ];
    shelf.restrict(&[], &edits).await;
    assert!(shelf.shows(OWNER, None, "[UI]", "unread").await);
    assert!(!shelf.shows(OTHER, None, "[UI]", "unread").await);
    shelf.server.stop().await;
}

/// `CurrentPrincipal` in a declaration is whoever reads, so such a rule closes
/// no row by itself. The save says so for the rows that people share. A draft of
/// one person has no other reader.
#[tokio::test]
async fn a_save_tells_that_a_rule_for_the_current_person_leaves_stored_rows_open() {
    let current = [
        (
            "type Confidential,",
            "type Confidential, type CurrentPrincipal,",
        ),
        (r#"subject: "OWNER""#, "subject: CurrentPrincipal"),
        (
            r#"PerUser<Default<string, "">>"#,
            r#"PerUser<Confidential<Default<string, "">, Owner>>"#,
        ),
    ];
    // One page can hold only one search without a name.
    let places = &PLACES[..6];
    let page: String = places.iter().map(|(_, _, page, _)| *page).collect();
    let mut shelf = Shelf::start(&page).await;
    let notices = shelf.restrict(&["Title", "Words"], &current).await;
    let named = ["title`", "text`"].map(|name| {
        let about = |notice: &&String| {
            notice.contains(name) && notice.contains("already stored nor a new row")
        };
        notices.iter().filter(about).count()
    });
    assert_eq!((notices.len(), named), (2, [1, 1]), "{notices:?}");
    for (_, view, _, text) in places {
        let open = shelf.shows(OTHER, None, view, text).await;
        assert!(open, "{text}");
    }
    shelf.server.stop().await;
}
