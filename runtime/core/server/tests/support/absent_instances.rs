//! What a page shows for an instance that comes and goes.

use super::{
    instance_bindings::{
        address, designate, instance, open_view, pattern, save_as, send_text, space_for_root,
    },
    part_lookups::{Tab, call, paints, times},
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

/// What stands in the place of an instance that the page cannot draw.
const UNDRAWN: &str = "This item is not available.";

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

// The main page of a space and another page get their views in different ways.
#[tokio::test]
async fn a_page_shows_an_instance_that_comes_and_goes() {
    comes_and_goes(false).await;
}

#[tokio::test]
async fn the_main_page_shows_an_instance_that_comes_and_goes() {
    comes_and_goes(true).await;
}

async fn comes_and_goes(rooted: bool) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let far = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    // The second person has no access to the other space.
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 1, grant).await;

    let page = save_as(&mut owner, space, PAGE, 2, true).await;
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
    let titles = |ann, ben, undrawn| [("Ann", ann), ("Ben", ben), (UNDRAWN, undrawn)];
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

    // A page draws no instance of another space. That card is still there, so
    // the texts for a missing card do not come back.
    let card = Argument::ExternalInstance {
        space: cleo.0,
        instance: cleo.1,
    };
    call(&mut owner, app, "take", n + 5, take(card, "four")).await;
    tab.follow("four", vec![UNDRAWN, "four"]).await;
    looks(&server, 1, at, titles(0, 0, 8), 0, "four").await;
    looks(&server, 2, at, titles(0, 0, 8), 0, "four").await;
    server.stop().await;
}

/// Looks up a public and a private text of the main page of its space.
const LOOKS_UP: &str = r#"
import {isUnavailable,pattern,UI,type PatternState,type Wish} from "@commonfabric/pattern-language";
type State = {open?:Wish<string,"space","open">; own?:Wish<string,"space","own">};
export const Page = pattern((s:PatternState<State>)=>({[UI]:<main>
    <p>{s.open===undefined||isUnavailable(s.open) ? "no open text" : `open ${s.open}`}</p>
    <b>{s.own===undefined||isUnavailable(s.own) ? "no own text" : `own ${s.own}`}</b>
</main>}));
"#;

/// A main page with a public text and one that only the owner may read.
const MAIN_PAGE: &str = r#"
import {handler,pattern,type Confidential,type Default,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Own = Confidential<Default<string,"nothing">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}]>;
type State = {open:Default<string,"nothing">; own:Own; items:Default<{text:string}[],[]>};
type Output = {open:string; own:Own; items:{text:string}[]; write:Verb<{value:string}>; keep:Verb<{value:string}>};
const write = handler<{value:string},State>(({value},s)=>{s.open=value;});
const keep = handler<{value:string},State>(({value},s)=>{s.own=value;});
export const Page = pattern<State,Output>((s:PatternState<State>)=>({
    open:s.open, own:s.own, items:s.items, write:write(s), keep:keep(s)
}));
"#;

const PLAIN: &str = r#"
import {pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((_s:PatternState<{hits:Default<number,0>}>)=>({[UI]:<p>{"plain page"}</p>}));
"#;

/// Saves the main page and makes an instance of it.
async fn make_a_main_page(owner: &mut Socket, space: Space) -> Space {
    let source = MAIN_PAGE.replace("OWNER", &did(&id(1)));
    let lock = save_as(owner, space, &source, 31, true).await;
    let main = instance(owner, space, &lock, 32, &[]).await;
    send_text(owner, main, "keep", "secret-1", 33).await;
    main
}

/// The pages of the owner and of another member follow the public text through a
/// later write, and only the owner's page ever has the private one.
async fn follow_the_main_page(owner: &mut Socket, main: Space, tabs: [Tab; 2]) {
    let [mut own, mut guest] = tabs;
    send_text(owner, main, "write", "text-1", 34).await;
    own.follow("the owner", vec!["open text-1"]).await;
    guest.follow("a member", vec!["open text-1"]).await;
    send_text(owner, main, "write", "text-2", 35).await;
    own.follow("the owner", vec!["open text-2"]).await;
    guest.follow("a member", vec!["open text-2"]).await;
    // A page that opened after the main page has had it from the start.
    assert!(own.received("secret-1"));
    assert!(!guest.received("secret-1"));
}

async fn pages_that_look_up(server: &Server, app: Space, lock: &PlanLock) -> [Tab; 2] {
    let mut tabs = vec![];
    for (viewer, page) in [(1, "the owner"), (2, "a member")] {
        let url = format!("ws://{}/ws", server.addr);
        let socket = socket::authenticate_url(url, viewer).await;
        tabs.push(Tab::show(socket, page, app, lock).await.0);
    }
    tabs.try_into().ok().unwrap()
}

/// The rows of the main page are not in memory while nobody reads them. Pages
/// that look something up are open when the space gets its main page. Making a
/// pattern or an instance would close them, so both exist before.
#[tokio::test]
async fn open_pages_find_the_main_page_that_their_space_gets_later() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 20, grant).await;
    let lock = pattern(&mut owner, space, LOOKS_UP, 21).await;
    let app = instance(&mut owner, space, &lock, 22, &[]).await;
    let main = make_a_main_page(&mut owner, space).await;
    let _before = pages_that_look_up(&server, app, &lock).await;
    designate(&mut owner, main).await;
    // The server ends the connections of a space that gets its main page. A
    // browser then connects and opens its page again.
    let tabs = pages_that_look_up(&server, app, &lock).await;
    follow_the_main_page(&mut owner, main, tabs).await;
    server.stop().await;
}

/// Here a page without a lookup is open in a space that has its main page. The
/// first page that looks something up opens beside it.
#[tokio::test]
async fn the_first_page_with_a_lookup_finds_a_main_page_that_nobody_reads() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 20, grant).await;
    let plain = pattern(&mut owner, space, PLAIN, 21).await;
    let other = instance(&mut owner, space, &plain, 22, &[]).await;
    let lock = pattern(&mut owner, space, LOOKS_UP, 23).await;
    let app = instance(&mut owner, space, &lock, 24, &[]).await;
    let main = make_a_main_page(&mut owner, space).await;
    designate(&mut owner, main).await;
    let (_plain, shown) = Tab::open(&server, "a plain page", other, &plain).await;
    assert!(paints(&shown, "plain page"));
    let tabs = pages_that_look_up(&server, app, &lock).await;
    follow_the_main_page(&mut owner, main, tabs).await;
    server.stop().await;
}

/// The same with an agent instead of a browser. The directory computes its
/// pages, and no press reads the list that the main page exports as well.
#[tokio::test]
async fn an_agents_first_lookup_finds_a_main_page_that_nobody_reads() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let plain = pattern(&mut owner, space, PLAIN, 21).await;
    let other = instance(&mut owner, space, &plain, 22, &[]).await;
    let lock = pattern(&mut owner, space, LOOKS_UP, 23).await;
    let app = instance(&mut owner, space, &lock, 24, &[]).await;
    let main = make_a_main_page(&mut owner, space).await;
    designate(&mut owner, main).await;
    let mut agent = server.connect(1).await;
    for (app, lock) in [(other, &plain), (app, &lock)] {
        let view = lock.views.active["entry#Page.[UI]"];
        let reply = open_view(&mut agent, subscription(app.0, app.1, view)).await;
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
    }
    for (text, nonce) in [("text-1", 34), ("text-2", 35)] {
        send_text(&mut owner, main, "write", text, nonce).await;
        let shown = format!("open {text}");
        let follows =
            async { while !super::cross_space_verbs::holds(&receive(&mut agent).await, &shown) {} };
        let followed = tokio::time::timeout(Duration::from_secs(20), follows).await;
        assert!(followed.is_ok(), "the agent waits for {shown}");
    }
    server.stop().await;
}

/// Only for a trial: when a space that closed at this moment opens again.
#[tokio::test]
async fn trial_a_space_that_closed_opens_again() {
    use futures_util::FutureExt;
    use std::panic::AssertUnwindSafe;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 20, grant).await;
    let lock = pattern(&mut owner, space, LOOKS_UP, 21).await;
    let app = instance(&mut owner, space, &lock, 22, &[]).await;
    let main = make_a_main_page(&mut owner, space).await;
    let tabs = pages_that_look_up(&server, app, &lock).await;
    let from = Instant::now();
    let named = AssertUnwindSafe(designate(&mut owner, main))
        .catch_unwind()
        .await;
    eprintln!(
        "TRIAL main page named without an error: {}, {:?}",
        named.is_ok(),
        from.elapsed()
    );
    for attempt in 0..6 {
        let page = async {
            let url = format!("ws://{}/ws", server.addr);
            let socket = socket::authenticate_url(url, 1).await;
            paints(
                &Tab::show(socket, "again", app, &lock).await.1,
                "own secret-1",
            )
        };
        let page = AssertUnwindSafe(page).catch_unwind();
        let shown = tokio::time::timeout(Duration::from_secs(40), page).await;
        let shown = shown.map(|shown| shown.map_err(|_| "ended with an error"));
        eprintln!("TRIAL page {attempt} after {:?}: {shown:?}", from.elapsed());
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let write = async {
        let mut writer = server.connect(1).await;
        send_text(&mut writer, main, "write", "text-1", 40).await;
    };
    let write = AssertUnwindSafe(write).catch_unwind();
    let written = tokio::time::timeout(Duration::from_secs(40), write).await;
    let written = written.map(|written| written.map_err(|_| "ended with an error"));
    eprintln!("TRIAL write after {:?}: {written:?}", from.elapsed());
    drop(tabs);
    server.stop().await;
    panic!("TRIAL finished");
}
