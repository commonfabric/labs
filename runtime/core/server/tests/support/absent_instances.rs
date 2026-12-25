//! What a page shows for an instance that comes and goes.

use super::{
    instance_bindings::{address, designate, instance, pattern, save_as, space_for_root},
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;
use std::time::{Duration, Instant};

const CARD: &str = r#"
import {pattern,UI,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title,[UI]:<b>{s.title}</b>}));
"#;

/// Eight places for one card. The second row never has it.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Shown = InstanceRef<{title:string}>;
type State = {
    card?:Shown; empty:Default<Shown|null,null>; step:Default<string,"new">;
    rows:Default<{name:string;card?:Shown}[],[]>;
};
const Part = pattern((s:PatternState<{card?:Shown}>)=>({[UI]:<h6>{s.card}{s.card ?? <i>no part</i>}</h6>}));
const add = handler<{name:string},State>(({name},s)=>{ s.rows.push({name}); });
const take = handler<{card:Shown;step:string},State>(({card,step},s)=>{
    s.card = card; s.empty = card; s.step = step;
    for (const row of s.rows) if (row.name === "first") row.card = card;
});
const drop = handler<{step:string},State>(({step},s)=>{
    s.card = undefined; s.empty = null; s.step = step;
    for (const row of s.rows) row.card = undefined;
});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), take:take(s), drop:drop(s),
    [UI]:<main>
        <h1>{s.card}</h1><h2>{s.empty}</h2>
        <h3>{s.card || <i>no card</i>}</h3><h4>{s.empty || <i>no empty</i>}</h4>
        <h5>{s.rows.map((row)=>row.card)}</h5>
        <ul>{s.rows.map((row)=><li>{row.card || <i>{row.name}</i>}</li>)}</ul>
        <Part card={s.card}/><p>{s.step}</p>
    </main>
}));
export default Page;
"#;

/// What stands where there is no card.
const NONE: [&str; 4] = ["no card", "no empty", "no part", "first"];

/// Opens the page until it shows each title in its number of places, `none` in
/// each place without a card, and the text of the last step.
async fn looks(
    server: &Server,
    viewer: u8,
    (app, lock): (Space, &PlanLock),
    titles: [(&str, usize); 3],
    none: usize,
    step: &str,
) {
    let mut expected = titles.to_vec();
    expected.extend(NONE.map(|text| (text, none)));
    expected.extend([("second", 1), (step, 1)]);
    let start = Instant::now();
    loop {
        let url = format!("ws://{}/ws", server.addr);
        let socket = socket::authenticate_url(url, viewer).await;
        let (_tab, render) = Tab::show(socket, step, app, lock).await;
        let seen = expected
            .iter()
            .map(|&(text, _)| (text, times(&render, text)));
        let seen: Vec<_> = seen.collect();
        if seen == expected {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "viewer {viewer} at {step}: {seen:?}, expected {expected:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

// The root of a space and another page get their views in different ways, and so
// does a page with a text editor.
#[tokio::test]
async fn a_page_shows_an_instance_that_comes_and_goes() {
    comes_and_goes(false, PAGE).await;
}

#[tokio::test]
async fn the_main_page_shows_an_instance_that_comes_and_goes() {
    comes_and_goes(true, PAGE).await;
}

#[tokio::test]
async fn a_page_with_a_text_editor_shows_an_instance_that_comes_and_goes() {
    comes_and_goes(false, &with_editor()).await;
}

#[tokio::test]
async fn the_main_page_with_a_text_editor_shows_an_instance_that_comes_and_goes() {
    comes_and_goes(true, &with_editor()).await;
}

fn with_editor() -> String {
    let source = PAGE
        .replace("type PatternState}", "type PatternState,type Text}")
        .replace("type State = {", "type State = { body:Default<Text,\"\">;")
        .replace("<main>", "<main><cf-code-editor $value={s.body}/>");
    assert_eq!(source.matches("body").count(), 2);
    source
}

async fn comes_and_goes(rooted: bool, source: &str) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let far = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    // The second person has no access to the other space.
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 1, grant).await;

    let page = save_as(&mut owner, space, source, 2, true).await;
    let app = instance(&mut owner, space, &page, 3, &[]).await;
    if rooted {
        designate(&mut owner, app).await;
    }
    let card = pattern(&mut owner, space, CARD, 7).await;
    let title = |title: &str| [("title", Value::text(&title.into()))];
    let ann = instance(&mut owner, space, &card, 8, &title("Ann")).await;
    let ben = instance(&mut owner, space, &card, 9, &title("Ben")).await;
    let card = pattern(&mut owner, far, CARD, 10).await;
    let cleo = instance(&mut owner, far, &card, 11, &title("Cleo")).await;
    let Value::Text(found) = address(&server, cleo) else {
        panic!("an address is a text")
    };
    let found = lookup_address(&mut owner, String::from_utf8(found).unwrap()).await;
    assert!(matches!(found, Resolved::Found { .. }), "{found:?}");

    let n = 20;
    let name = |name: &str| vec![("name", Argument::Text(name.into()))];
    call(&mut owner, app, "add", n, name("first")).await;
    call(&mut owner, app, "add", n + 1, name("second")).await;
    let at = (app, &page);
    let titles = |ann, ben, cleo| [("Ann", ann), ("Ben", ben), ("Cleo", cleo)];
    let step = |step: &str| ("step", Argument::Text(step.into()));
    looks(&server, 1, at, titles(0, 0, 0), 1, "new").await;
    let (mut tab, _) = Tab::open(&server, "open", app, &page).await;

    let take = |card, text| vec![("card", card), step(text)];
    let card = take(Argument::Handle(ann.1), "one");
    call(&mut owner, app, "take", n + 2, card).await;
    tab.follow("one", vec!["Ann", "one"]).await;
    looks(&server, 1, at, titles(8, 0, 0), 0, "one").await;

    let card = take(Argument::Handle(ben.1), "two");
    call(&mut owner, app, "take", n + 3, card).await;
    tab.follow("two", vec!["Ben", "two"]).await;
    looks(&server, 1, at, titles(0, 8, 0), 0, "two").await;

    call(&mut owner, app, "drop", n + 4, vec![step("three")]).await;
    // The browser has the fixed texts of the page since it opened, and the row's
    // name comes again.
    tab.follow("three", vec!["first", "three"]).await;
    looks(&server, 1, at, titles(0, 0, 0), 1, "three").await;

    // A card that the viewer may not see is still there, so nothing stands
    // in for it.
    let card = Argument::ExternalInstance {
        space: cleo.0,
        instance: cleo.1,
    };
    call(&mut owner, app, "take", n + 5, take(card, "four")).await;
    tab.follow("four", vec!["Cleo", "four"]).await;
    looks(&server, 1, at, titles(0, 0, 8), 0, "four").await;
    looks(&server, 2, at, titles(0, 0, 0), 0, "four").await;
    server.stop().await;
}
