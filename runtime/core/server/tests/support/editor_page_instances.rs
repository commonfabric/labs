//! What a page with a text editor shows for an instance that a handler sets.

use super::{
    instance_bindings::{instance, pattern},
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

/// What stands in the place of an instance that the page cannot draw.
const UNDRAWN: &str = "This item is not available.";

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
        let mut shown = vec!["Ann", "Ben", "no card", UNDRAWN];
        shown.retain(|text| paints(&first, text));
        assert_eq!(shown, [expected], "{step}");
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
        (None, "three", None),
        (Some(desk.ann), "four", Some("Ann")),
    ] {
        desk.set(card, step).await;
        tab.follow(step, title.into_iter().chain([step]).collect())
            .await;
    }
    desk.server.stop().await;
}
