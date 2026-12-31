//! What a page with a text editor shows for an instance that a handler sets.

use super::{
    instance_bindings::{address, instance, pattern, protect, space_for_root, text},
    part_lookups::{Tab, call, paints},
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

/// A page that reads its cards in the place of `BODY`.
const READER: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type Text} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string}>;
type State = {card?:Card; rows:Default<{card:Card}[],[]>; step:Default<string,"new">; body:Default<Text,"">};
const take = handler<{card:Card},State>(({card},s)=>{ s.card = card; s.rows.push({card}); s.step = "taken"; });
export const Page = pattern((s:PatternState<State>)=>({
    take:take(s),
    [UI]:<main><cf-code-editor $value={s.body}/><p>{s.step}</p>BODY</main>
}));
export default Page;
"#;

/// What stands in the place of an instance that the page cannot draw.
const UNDRAWN: &str = "This page does not exist, or you cannot open it.";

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
        let (tab, first) = self.tab(step).await;
        if expected == UNDRAWN {
            assert_eq!(tab.missing, 1);
            assert!(card(&first).is_empty());
        } else {
            assert_eq!(card(&first), [expected], "{step}");
        }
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

/// Checks that a page shows the title of an instance that it did not have when it
/// was made, in a tab that was open before and in a new one.
async fn reads_later(body: &str) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let source = pattern(&mut owner, space, CARD, 2).await;
    let card = instance(&mut owner, space, &source, 3, &[("title", text("Ann"))]).await;
    let page = pattern(&mut owner, space, &READER.replace("BODY", body), 5).await;
    let app = instance(&mut owner, space, &page, 6, &[]).await;
    let (mut early, first) = Tab::open(&server, "new", app, &page).await;
    assert!(paints(&first, "new") && !paints(&first, "Ann"));
    let named = vec![("card", Argument::Handle(card.1))];
    call(&mut owner, app, "take", 7, named).await;
    early.follow("open", vec!["taken", "Ann"]).await;
    let (_tab, first) = Tab::open(&server, "taken", app, &page).await;
    assert!(paints(&first, "taken") && paints(&first, "Ann"));
    server.stop().await;
}

#[tokio::test]
async fn a_page_with_a_text_editor_reads_an_instance_that_a_field_names_later() {
    reads_later("<b>{s.card?.title}</b>").await;
}

#[tokio::test]
async fn a_page_with_a_text_editor_reads_an_instance_that_a_row_names_later() {
    reads_later("{s.rows.map((r)=><b>{r.card.title}</b>)}").await;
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
    let sends_ann = |tab: &Tab| {
        socket::part_addresses(&tab.first)
            .iter()
            .any(|part| part.2 == ann.1)
    };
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
                cards.extend(std::iter::repeat_n(UNDRAWN, tab.missing));
                sent |= sends_ann(&tab);
            }
            seen.push((viewer, page, cards, sent));
        }
    }
    let expected = [
        (1, "an editor", vec!["Ann", "Cleo"], true),
        (1, "no editor", vec!["Ann", "Cleo"], true),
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

#[tokio::test]
async fn a_rule_runs_when_a_browser_edits_text_in_another_instance() {
    use super::{cross_space_verbs::holds, instance_bindings::compiled};
    use commonfabric_core_abi::collaborative::{
        self, Action, Delivery, Editor, Request, Submission, Update,
    };
    use commonfabric_core_ir::collaborative::Change;

    let source = r#"
import {handler,pattern,type Default,type Text,type PatternState,UI} from "@commonfabric/pattern-language";
type State = {body:Default<Text,"abc">};
const clear = handler<void,State>((_,s)=>{s.body="";});
export const Page = pattern((s:PatternState<State>)=>({
    clear:clear(s), ready:s.body.length===4, [UI]:<cf-code-editor $value={s.body}/>
}));
"#;
    let reader = r#"
import {handler,pattern,once,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Entry = {piece:InstanceRef<{ready:boolean}>};
type State = {entries:Default<Entry[],[]>; saved:Default<{note:string}[],[]>};
const append = handler<Entry,State>(({piece},s)=>{s.entries.push({piece});});
const save = handler<{note:string},State>(({note},s)=>{s.saved.push({note});});
export const List = pattern((s:PatternState<State>)=>{
    const send = save(s);
    return {append:append(s),send,saved:s.saved.map(row=>row.note),
        entries:s.entries.map(row=>({
            pending:once(send,row.piece.ready ? {note:"edited"} : undefined).pending}))};
});
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let page = pattern(&mut owner, space, source, 1).await;
    let app = instance(&mut owner, space, &page, 2, &[]).await;
    let list = pattern(&mut owner, space, reader, 3).await;
    let saved = list.views.active["entry#List.saved"];
    let list = instance(&mut owner, space, &list, 4, &[]).await;
    call(
        &mut owner,
        list,
        "append",
        5,
        vec![("piece", Argument::Handle(app.1))],
    )
    .await;
    assert!(!holds(&rows(&mut owner, list, saved, None).await, "edited"));

    let (mut tab, _) = Tab::open(&server, "note", app, &page).await;
    let plan = compiled(source, &page);
    let (&view, holes) = plan.interface.text_editors.iter().next().unwrap();
    let editor = Editor {
        sub_id: page.views.active["entry#Page.[UI]"],
        view: view.0,
        hole: holes.keys().next().unwrap().0,
        at: None,
    };
    let request = Request {
        editor: editor.clone(),
        action: Action::Snapshot,
    };
    let snapshot = exchange(&mut tab.socket, request.encode().unwrap()).await;
    let snapshot = Delivery::decode(&snapshot).unwrap();
    assert!(matches!(
        &*snapshot[0].update,
        Update::Snapshot { version: 0, .. }
    ));
    let mut message = unit_event(&mut owner, app, "clear", 6).await;
    message.handler = collaborative::EDIT;
    message.arguments = Submission {
        editor,
        base: 0,
        changes: vec![Change {
            from: 1,
            to: 1,
            insert: vec![65],
        }],
    }
    .encode()
    .unwrap();
    let mut reply = exchange(
        &mut tab.socket,
        ClientMessage::Event(message).encode().unwrap(),
    )
    .await;
    loop {
        if Delivery::decode(&reply).is_none() {
            let ServerMessage::Frame(frame) = ServerMessage::decode(&reply).unwrap() else {
                panic!("Expected the edit receipt")
            };
            if let Some(outcome) = frame.outcomes.first() {
                assert!(
                    matches!(outcome.kind, Outcome::Committed { .. }),
                    "{outcome:?}"
                );
                break;
            }
        }
        reply = receive(&mut tab.socket).await;
    }
    assert!(holds(&rows(&mut owner, list, saved, None).await, "edited"));
    server.stop().await;
}
