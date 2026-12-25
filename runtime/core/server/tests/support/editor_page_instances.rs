//! What a page with a text editor shows for an instance that a handler sets.

use super::{
    instance_bindings::{address, instance, pattern, protect},
    part_lookups::{Tab, call, paints, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

const CARD: &str = r#"
import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title,[UI]:<b>{s.title}</b>}));
"#;

const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type Text} from "@commonfabric/pattern-language";
type State = { body:Default<Text,"">; card?:InstanceRef<{title:string}>; step:Default<string,"new"> };
const take = handler<{card:InstanceRef<{title:string}>;step:string},State>(({card,step},s)=>{
    s.card = card; s.step = step;
});
const drop = handler<{step:string},State>(({step},s)=>{ s.card = undefined; s.step = step; });
export const Page = pattern((s:PatternState<State>)=>({
    take:take(s), drop:drop(s),
    [UI]:<main>
        <cf-code-editor $value={s.body}/>
        {s.card === undefined ? <i>no card</i> : <h1>{s.card}</h1>}<p>{s.step}</p>
    </main>
}));
export default Page;
"#;

/// What stands in the place of an instance that the page cannot draw.
const UNDRAWN: &str = "This item is not available.";

/// What a page shows in the place of its card.
fn card(first: &[u8]) -> Vec<&'static str> {
    let mut shown = vec!["Ann", "Ben", "Cleo", "no card", UNDRAWN];
    shown.retain(|text| paints(first, text));
    shown
}

/// A page with a text editor and two cards that it can show.
struct Desk {
    _dir: tempfile::TempDir,
    server: Server,
    owner: Socket,
    space: Space,
    app: Space,
    page: PlanLock,
    ann: Space,
    ben: Space,
    events: u8,
}

impl Desk {
    async fn open() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
        let page = pattern(&mut owner, space, PAGE, 2).await;
        let app = instance(&mut owner, space, &page, 3, &[]).await;
        let card = pattern(&mut owner, space, CARD, 4).await;
        let title = |title: &str| [("title", Value::text(&title.into()))];
        let ann = instance(&mut owner, space, &card, 5, &title("Ann")).await;
        let ben = instance(&mut owner, space, &card, 6, &title("Ben")).await;
        Self {
            _dir: dir,
            server,
            owner,
            space,
            app,
            page,
            ann,
            ben,
            events: 20,
        }
    }

    async fn set(&mut self, card: Option<Space>, step: &str) {
        self.events += 1;
        let mut arguments = vec![("step", Argument::Text(step.into()))];
        arguments.extend(card.map(|card| ("card", Argument::Handle(card.1))));
        let verb = if card.is_some() { "take" } else { "drop" };
        call(&mut self.owner, self.app, verb, self.events, arguments).await;
    }

    async fn tab(&self, step: &str) -> (Tab, Vec<u8>) {
        Tab::open(&self.server, step, self.app, &self.page).await
    }

    /// Checks what a tab that opens now shows in the place of the card.
    async fn opens_with(&self, step: &str, expected: &str) {
        let (_, first) = self.tab(step).await;
        assert_eq!(card(&first), [expected], "{step}");
    }
}

#[tokio::test]
async fn a_page_with_a_text_editor_opens_with_the_instance_that_a_handler_set() {
    let mut desk = Desk::open().await;
    desk.opens_with("new", "no card").await;
    desk.set(Some(desk.ann), "one").await;
    desk.opens_with("one", "Ann").await;
    desk.set(None, "two").await;
    desk.opens_with("two", "no card").await;
    desk.set(Some(desk.ben), "three").await;
    desk.opens_with("three", "Ben").await;

    let remove = event(desk.space, 30, SpaceVerbId::Remove, one(desk.ben.1), None);
    let removed = invoke(&mut desk.owner, remove).await;
    assert_eq!(result(&removed), &Value::Unit);
    desk.opens_with("four", UNDRAWN).await;
    desk.server.stop().await;
}

#[tokio::test]
async fn an_open_page_with_a_text_editor_shows_the_instance_that_a_handler_sets() {
    let mut desk = Desk::open().await;
    let (mut tab, _) = desk.tab("new").await;
    for (card, step, title) in [
        (Some(desk.ann), "one", Some("Ann")),
        (Some(desk.ben), "two", Some("Ben")),
        // The text without a card came with the first view, and a tab gets the
        // fixed text of a template once.
        (None, "three", None),
        (Some(desk.ann), "four", Some("Ann")),
    ] {
        desk.set(card, step).await;
        tab.follow(step, title.into_iter().chain([step]).collect())
            .await;
    }
    desk.server.stop().await;
}

// One card has an existence that only the first person may know of, and the other
// one is in another space. Neither ends the page, and the text editor does not
// change what it shows.
#[tokio::test]
async fn a_text_editor_does_not_change_which_instances_a_page_draws() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let near = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let far = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    commit(
        &mut owner,
        near,
        1,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let title = |title: &str| [("title", Value::text(&title.into()))];
    let source = pattern(&mut owner, near, CARD, 2).await;
    let ann = instance(&mut owner, near, &source, 3, &title("Ann")).await;
    let source = pattern(&mut owner, far, CARD, 4).await;
    let cleo = instance(&mut owner, far, &source, 5, &title("Cleo")).await;
    let Value::Text(found) = address(&server, cleo) else {
        panic!("an address is a text")
    };
    let found = lookup_address(&mut owner, String::from_utf8(found).unwrap()).await;
    assert!(matches!(found, Resolved::Found { .. }), "{found:?}");

    let plain = PAGE.replace("<cf-code-editor $value={s.body}/>", "");
    assert_ne!(plain, PAGE);
    let mut pages = vec![];
    for (n, source) in [(10, PAGE), (20, &plain)] {
        let lock = pattern(&mut owner, near, source, n).await;
        let mut apps = vec![];
        for (n, card) in [
            (n + 1, Argument::Handle(ann.1)),
            (
                n + 3,
                Argument::ExternalInstance {
                    space: cleo.0,
                    instance: cleo.1,
                },
            ),
        ] {
            let app = instance(&mut owner, near, &lock, n, &[]).await;
            let arguments = vec![("card", card), ("step", Argument::Text("set".into()))];
            call(&mut owner, app, "take", n + 1, arguments).await;
            apps.push(app);
        }
        pages.push((lock, apps));
    }
    drop(owner);
    let sends_ann = |tab: &Tab| tab.first.windows(32).any(|part| part == ann.1);
    let mut known = false;
    for (lock, apps) in &pages {
        let url = format!("ws://{}/ws", server.addr);
        let socket = socket::authenticate_url(url, 2).await;
        let (tab, first) = Tab::show(socket, "known", apps[0], lock).await;
        assert_eq!(card(&first), ["Ann"]);
        known |= sends_ann(&tab);
    }
    assert!(known, "a page that draws the card sends its identifier");
    server.stop().await;
    protect(dir.path(), ann);

    // What each person sees of the two cards, and whether the server sends the
    // identifier of the first one.
    let server = Server::start(dir.path(), 99).await;
    let mut seen = vec![];
    for viewer in [1, 2] {
        for (page, (lock, apps)) in ["an editor", "no editor"].into_iter().zip(&pages) {
            let mut cards = vec![];
            let mut sent = false;
            for app in apps {
                let url = format!("ws://{}/ws", server.addr);
                let socket = socket::authenticate_url(url, viewer).await;
                let (tab, first) = Tab::show(socket, page, *app, lock).await;
                assert!(paints(&first, "set"), "{viewer} {page}");
                cards.extend(card(&first));
                sent |= sends_ann(&tab);
            }
            seen.push((viewer, page, cards, sent));
        }
    }
    let expected = [
        (1, "an editor", vec!["Ann", UNDRAWN], true),
        (1, "no editor", vec!["Ann", UNDRAWN], true),
        (2, "an editor", vec![UNDRAWN, UNDRAWN], true),
        (2, "no editor", vec![UNDRAWN, UNDRAWN], true),
    ];
    assert_eq!(seen, expected);

    // The identifier tells the second person nothing more: a lookup answers as it
    // does for one that no instance has (LABEL-38).
    let mut answers = vec![];
    for (viewer, instance) in [(1, ann.1), (2, ann.1), (2, [7; 32])] {
        let url = format!("ws://{}/ws", server.addr);
        let mut socket = socket::authenticate_url(url, viewer).await;
        let Value::Text(found) = address(&server, (near.0, instance)) else {
            panic!("an address is a text")
        };
        answers.push(lookup_address(&mut socket, String::from_utf8(found).unwrap()).await);
    }
    assert!(matches!(answers[0], Resolved::Found { .. }), "{answers:?}");
    assert_eq!(answers[1], answers[2]);
    server.stop().await;
}

/// A page that the browser composes, because its part has a field of its own that
/// the page does not bind. `EDITOR` stands for a text editor or nothing, and
/// `PLACE` for the place of an instance.
const COMPOSED: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type PerSession,type Text} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string}>;
type State = { body:Default<Text,"">; must:Card; card?:Card; rows:Default<{card:Card}[],[]> };
const take = handler<{card:Card},State>(({card},s)=>{ s.card = card; s.rows.push({card}); });
const Own = pattern((s:PatternState<{own:PerSession<Default<string,"own">>}>)=>({[UI]:<i>{s.own}</i>}));
export const Page = pattern((s:PatternState<State>)=>({
    take:take(s), [UI]:<main>EDITOR<Own/><h1>PLACE</h1><p>the rest</p></main>
}));
export default Page;
"#;

// An instance that the page cannot draw leaves the rest of the page (LANG-84).
#[tokio::test]
async fn an_instance_leaves_the_rest_of_a_page_that_the_browser_composes() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let source = pattern(&mut owner, space, CARD, 1).await;
    let title = [("title", Value::text(&"Ann".into()))];
    let ann = instance(&mut owner, space, &source, 2, &title).await;
    let mut n = 3;
    let mut seen = vec![];
    for (place, shows) in [
        ("a required field", "{s.must}"),
        ("an optional field", "{s.card}"),
        ("a field of a row", "{s.rows.map((row)=><b>{row.card}</b>)}"),
    ] {
        for editor in ["<cf-code-editor $value={s.body}/>", ""] {
            let page = COMPOSED.replace("EDITOR", editor).replace("PLACE", shows);
            let lock = pattern(&mut owner, space, &page, n).await;
            let must = [("must", Value::Ref(ann.1))];
            let app = instance(&mut owner, space, &lock, n + 1, &must).await;
            let card = vec![("card", Argument::Handle(ann.1))];
            call(&mut owner, app, "take", n + 2, card).await;
            n += 3;
            let page = format!("{place}, editor: {}", !editor.is_empty());
            let opened = std::panic::AssertUnwindSafe(Tab::open(&server, &page, app, &lock));
            let Ok((_, first)) = futures_util::FutureExt::catch_unwind(opened).await else {
                seen.push((page, vec!["no page"]));
                continue;
            };
            let texts = ["Ann", UNDRAWN, "own", "the rest"];
            let texts: Vec<_> = texts.into_iter().filter(|t| paints(&first, t)).collect();
            seen.push((page, texts));
        }
    }
    server.stop().await;
    let wrong: Vec<_> = seen
        .iter()
        .filter(|(.., texts)| *texts != ["Ann", "own", "the rest"])
        .collect();
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// The text says neither whether the instance still exists nor why the person does
// not see it (CLIENT-41).
#[tokio::test]
async fn an_undrawn_instance_looks_alike_for_every_cause() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 1, grant).await;
    let source = pattern(&mut owner, space, CARD, 2).await;
    let mut cards = vec![];
    for n in [3, 4] {
        let title = [("title", Value::text(&"Ann".into()))];
        cards.push(instance(&mut owner, space, &source, n, &title).await);
    }
    let mut pages = vec![];
    for (n, editor) in [(10, "<cf-code-editor $value={s.body}/>"), (20, "")] {
        let page = COMPOSED.replace("EDITOR", editor);
        let page = page.replace("PLACE", "{s.must}{s.card}{s.rows.map((row)=>row.card)}");
        let lock = pattern(&mut owner, space, &page, n).await;
        let mut apps = vec![];
        for (n, card) in [n + 1, n + 3].into_iter().zip(&cards) {
            let must = [("must", Value::Ref(card.1))];
            let app = instance(&mut owner, space, &lock, n, &must).await;
            let card = vec![("card", Argument::Handle(card.1))];
            call(&mut owner, app, "take", n + 1, card).await;
            apps.push(app);
        }
        pages.push((lock, apps));
    }
    let [refused, removed] = cards[..] else {
        panic!("two cards")
    };
    let remove = event(space, 30, SpaceVerbId::Remove, one(removed.1), None);
    assert_eq!(result(&invoke(&mut owner, remove).await), &Value::Unit);
    drop(owner);
    server.stop().await;
    protect(dir.path(), refused);

    let server = Server::start(dir.path(), 99).await;
    for (page, (lock, apps)) in ["an editor", "no editor"].into_iter().zip(&pages) {
        let mut painted = vec![];
        for app in apps {
            let url = format!("ws://{}/ws", server.addr);
            let socket = socket::authenticate_url(url, 2).await;
            let (tab, first) = Tab::show(socket, page, *app, lock).await;
            eprintln!("{page}: {} of 3 places", times(&first, UNDRAWN));
            assert!(paints(&first, "the rest"), "{page}");
            painted.push((first, tab.first.len()));
        }
        assert_eq!(painted[0], painted[1], "{page}");
    }
    server.stop().await;
}

// A browser of an earlier build ends the page at an instance that it cannot draw,
// so the server sends it an optional one as absent (CONN-5).
#[tokio::test]
async fn an_earlier_browser_leaves_the_place_of_an_undrawn_instance_empty() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let source = pattern(&mut owner, space, CARD, 1).await;
    let title = [("title", Value::text(&"Ann".into()))];
    let ann = instance(&mut owner, space, &source, 2, &title).await;
    let page = COMPOSED.replace("EDITOR", "<cf-code-editor $value={s.body}/>");
    let page = page.replace("PLACE", "{s.card}");
    let lock = pattern(&mut owner, space, &page, 3).await;
    let must = [("must", Value::Ref(ann.1))];
    let app = instance(&mut owner, space, &lock, 4, &must).await;
    let card = vec![("card", Argument::Handle(ann.1))];
    call(&mut owner, app, "take", 5, card).await;

    for (feature, marked) in [(None, false), (Some("undrawn-instances"), true)] {
        let understands = [Some("base"), feature].into_iter().flatten();
        let understands = understands.map(String::from).collect();
        let url = format!("ws://{}/ws", server.addr);
        let browser = socket::browser();
        let (socket, _) = socket::open_with_features(url, 1, browser, None, understands).await;
        let (_, first) = Tab::show(socket, "a card", app, &lock).await;
        assert!(paints(&first, "the rest"), "{feature:?}");
        assert_eq!(paints(&first, UNDRAWN), marked, "{feature:?}");
    }
    server.stop().await;
}
