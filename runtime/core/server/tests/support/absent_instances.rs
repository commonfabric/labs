//! What a page shows for an instance that comes and goes.

use super::{
    instance_bindings::{
        address, designate, instance, pattern, save_as, send_text, space_for_root,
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
type State = {open:Default<string,"nothing">; own:Own};
type Output = {open:string; own:Own; write:Verb<{value:string}>; keep:Verb<{value:string}>};
const write = handler<{value:string},State>(({value},s)=>{s.open=value;});
const keep = handler<{value:string},State>(({value},s)=>{s.own=value;});
export const Page = pattern<State,Output>((s:PatternState<State>)=>({
    open:s.open, own:s.own, write:write(s), keep:keep(s)
}));
"#;

const PLAIN: &str = r#"
import {pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((_s:PatternState<{hits:Default<number,0>}>)=>({[UI]:<p>{"plain page"}</p>}));
"#;

/// Saves the main page and names one of its instances as the root.
async fn name_a_main_page(owner: &mut Socket, space: Space) -> Space {
    let source = MAIN_PAGE.replace("OWNER", &did(&id(1)));
    let lock = save_as(owner, space, &source, 31, true).await;
    let main = instance(owner, space, &lock, 32, &[]).await;
    send_text(owner, main, "keep", "secret-1", 33).await;
    designate(owner, main).await;
    main
}

/// The pages of the owner and of another member follow the public text through a
/// later write, and only the owner's page ever has the private one.
async fn follow_the_main_page(owner: &mut Socket, main: Space, tabs: [Tab; 2]) {
    let [mut own, mut guest] = tabs;
    send_text(owner, main, "write", "text-1", 34).await;
    own.follow("the owner", vec!["open text-1", "own secret-1"])
        .await;
    guest.follow("a member", vec!["open text-1"]).await;
    send_text(owner, main, "write", "text-2", 35).await;
    own.follow("the owner", vec!["open text-2"]).await;
    guest.follow("a member", vec!["open text-2"]).await;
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

/// The rows of the main page are not in memory while nobody reads them. An open
/// page that looks something up needs them as soon as the space has the page.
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
    let tabs = pages_that_look_up(&server, app, &lock).await;
    let main = name_a_main_page(&mut owner, space).await;
    follow_the_main_page(&mut owner, main, tabs).await;
    server.stop().await;
}

/// Here the space is open and has its main page before the first page looks
/// something up in it.
#[tokio::test]
async fn the_first_page_with_a_lookup_finds_a_main_page_that_nobody_reads() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 20, grant).await;
    let plain = pattern(&mut owner, space, PLAIN, 21).await;
    let app = instance(&mut owner, space, &plain, 22, &[]).await;
    let (_plain, shown) = Tab::open(&server, "a plain page", app, &plain).await;
    assert!(paints(&shown, "plain page"));
    let main = name_a_main_page(&mut owner, space).await;
    let lock = pattern(&mut owner, space, LOOKS_UP, 23).await;
    let app = instance(&mut owner, space, &lock, 24, &[]).await;
    let tabs = pages_that_look_up(&server, app, &lock).await;
    follow_the_main_page(&mut owner, main, tabs).await;
    server.stop().await;
}

/// Only for a trial: when a space that closed at this moment opens again.
#[tokio::test]
async fn trial_a_space_that_closed_opens_again() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 20, grant).await;
    let lock = pattern(&mut owner, space, LOOKS_UP, 21).await;
    let app = instance(&mut owner, space, &lock, 22, &[]).await;
    let tabs = pages_that_look_up(&server, app, &lock).await;
    let main = name_a_main_page(&mut owner, space).await;
    let from = Instant::now();
    for attempt in 0..5 {
        let url = format!("ws://{}/ws", server.addr);
        let shown = tokio::time::timeout(Duration::from_secs(15), async {
            let socket = socket::authenticate_url(url, 1).await;
            Tab::show(socket, "again", app, &lock).await.1
        })
        .await;
        let own = shown.as_ref().map(|shown| paints(shown, "own secret-1"));
        eprintln!("TRIAL page {attempt} after {:?}: {own:?}", from.elapsed());
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let mut writer = server.connect(1).await;
    let written = tokio::time::timeout(
        Duration::from_secs(15),
        send_text(&mut writer, main, "write", "text-1", 40),
    )
    .await;
    eprintln!("TRIAL write after {:?}: {written:?}", from.elapsed());
    drop(tabs);
    server.stop().await;
    panic!("TRIAL finished");
}

/// Only for a trial: the processor time of a save in a space whose main page
/// exports a list.
#[tokio::test]
async fn trial_cost_of_a_save() {
    const LONG: &str = r#"
import {handler,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
interface Item {text:string; at:number}
type State = {open:Default<string,"nothing">; own:Default<string,"none">; count:Default<number,0>; items:Default<Item[],[]>};
const add = handler<void,State>((_,s)=>{
    const from = s.count;
    for (let i = 1; i <= 100; i += 1) s.items.push({text:`Item ${from + i}`, at:from + i});
    s.count = from + 100;
});
const bump = handler<void,State>((_,s)=>{s.open=`${s.open}`==="a" ? "b" : "a";});
export const Page = pattern((s:PatternState<State>)=>({
    open:s.open, own:s.own, items:s.items, add:add(s), bump:bump(s), [UI]:<p>{`${s.items.length} items`}</p>
}));
"#;
    fn processor() -> u64 {
        let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
        let rest = stat.rsplit(')').next().unwrap();
        let ticks = rest.split_whitespace().skip(11).take(2);
        ticks.map(|n| n.parse::<u64>().unwrap()).sum()
    }
    for size in [100, 10_000] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let space = space_for_root(&mut owner).await;
        commit(
            &mut owner,
            space,
            20,
            SpaceVerb::Grant(person(2), Role::Writer),
        )
        .await;
        let lock = save_as(&mut owner, space, LONG, 31, true).await;
        let main = instance(&mut owner, space, &lock, 32, &[]).await;
        designate(&mut owner, main).await;
        let mut number = 0u32;
        let mut again = |event: &EventMessage| {
            number += 1;
            let mut event = event.clone();
            event.client_event_id[..4].copy_from_slice(&number.to_le_bytes());
            event
        };
        let add = unit_event(&mut owner, main, "add", 40).await;
        for _ in 0..size / 100 {
            result(&invoke(&mut owner, again(&add)).await);
        }
        let (_page, shown) = Tab::open(&server, "the main page", main, &lock).await;
        assert!(paints(&shown, &format!("{size} items")));
        let looks = pattern(&mut owner, space, LOOKS_UP, 41).await;
        let app = instance(&mut owner, space, &looks, 42, &[]).await;
        let _tabs = pages_that_look_up(&server, app, &looks).await;
        let bump = unit_event(&mut owner, main, "bump", 43).await;
        for round in 0..5 {
            let (before, from) = (processor(), std::time::Instant::now());
            for _ in 0..200 {
                result(&invoke(&mut owner, again(&bump)).await);
            }
            eprintln!(
                "TRIAL {size} items, round {round}: 200 saves, {} ms processor, {:?}",
                (processor() - before) * 10,
                from.elapsed()
            );
        }
        server.stop().await;
    }
    panic!("TRIAL finished");
}
