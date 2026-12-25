//! Lists of an instance that comes and goes.

use super::{
    instance_bindings::{designate, instance, pattern, save_as, space_for_root},
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;
use std::time::{Duration, Instant};

const BOARD: &str = r#"
import {handler,pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>};
const add = handler<{title:string},State>(({title},s)=>{ s.items.push({title}); });
export const Page = pattern((s:PatternState<State>)=>({add:add(s), items:s.items}));
"#;

/// `EDITOR` stands for a text editor or nothing. `Own` has a field of its own,
/// so the browser composes it.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type PerSession,type Text} from "@commonfabric/pattern-language";
type Board = InstanceRef<{items:{title:string}[]}>;
type State = {board?:Board; step:Default<string,"new">; body:Default<Text,"">};
const Part = pattern((s:PatternState<{board?:Board}>)=>({
    [UI]:<ol>{(s.board?.items ?? []).map((x)=><li>{`part ${x.title}`}</li>)}</ol>
}));
const Own = pattern((s:PatternState<{board?:Board;own:PerSession<Default<string,"kept">>}>)=>({
    [UI]:<ol>{s.own}{s.board?.items.map((x)=><li>{`own ${x.title}`}</li>)}</ol>
}));
const take = handler<{board:Board;step:string},State>(({board,step},s)=>{ s.board = board; s.step = step; });
const drop = handler<{step:string},State>(({step},s)=>{ s.board = undefined; s.step = step; });
const Page = pattern((s:PatternState<State>)=>({
    take:take(s), drop:drop(s),
    [UI]:<main>EDITOR<p>{s.step}</p>
        <ul>{(s.board?.items ?? []).map((x)=><li>{`default ${x.title}`}</li>)}</ul>
        <ul>{s.board && s.board.items.map((x)=><li>{`and ${x.title}`}</li>)}</ul>
        <ul>{(s.board ? s.board.items : []).map((x)=><li>{`choice ${x.title}`}</li>)}</ul>
        <ul>{s.board?.items.map((x)=><li>{`chain ${x.title}`}</li>)}</ul>
        <ul>{(s.board?.items ?? []).filter((x)=>x.title!=="").map((x)=><li>{`filter ${x.title}`}</li>)}</ul>
        <Part board={s.board}/><Own board={s.board}/>
    </main>
}));
export default Page;
"#;

/// The places that show an item, by the word before its title.
const PLACES: [&str; 7] = ["default", "and", "choice", "chain", "filter", "part", "own"];

const TITLES: [&str; 3] = ["Ann", "Ben", "Cleo"];

/// Opens the page until it shows the text of the last step, and `title` once in
/// each place or nowhere. Returns what is wrong if that takes too long.
async fn wrong(
    server: &Server,
    viewer: u8,
    (app, lock): (Space, &PlanLock),
    title: Option<&str>,
    step: &str,
) -> Option<String> {
    let start = Instant::now();
    loop {
        let url = format!("ws://{}/ws", server.addr);
        let socket = socket::authenticate_url(url, viewer).await;
        let (_tab, render) = Tab::show(socket, step, app, lock).await;
        let mut found = vec![];
        for place in PLACES {
            for other in TITLES {
                let seen = times(&render, &format!("{place} {other}"));
                if seen != usize::from(Some(other) == title) {
                    found.push(format!("{place} {other}: {seen}"));
                }
            }
        }
        if times(&render, step) != 1 {
            found.push(format!("no {step}"));
        }
        if found.is_empty() {
            return None;
        }
        if start.elapsed() > Duration::from_secs(10) {
            return Some(format!("viewer {viewer} at {step}: {found:?}"));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn a_page_shows_the_list_of_an_instance_that_comes_and_goes() {
    comes_and_goes("", false).await;
}

#[tokio::test]
async fn the_main_page_shows_the_list_of_an_instance_that_comes_and_goes() {
    comes_and_goes("", true).await;
}

#[tokio::test]
async fn a_page_with_a_text_editor_shows_the_list_of_an_instance_that_comes_and_goes() {
    comes_and_goes("<cf-code-editor $value={s.body}/>", false).await;
}

async fn comes_and_goes(editor: &str, rooted: bool) {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let far = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    // The second person has no access to the other space.
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 1, grant).await;

    let page = save_as(&mut owner, space, &PAGE.replace("EDITOR", editor), 2, true).await;
    let app = instance(&mut owner, space, &page, 3, &[]).await;
    if rooted {
        designate(&mut owner, app).await;
    }
    let mut boards = vec![];
    let near = pattern(&mut owner, space, BOARD, 7).await;
    let away = pattern(&mut owner, far, BOARD, 10).await;
    let homes = [(space, &near, 8), (space, &near, 9), (far, &away, 11)];
    for ((space, lock, n), title) in homes.into_iter().zip(TITLES) {
        let board = instance(&mut owner, space, lock, n, &[]).await;
        let title = vec![("title", Argument::Text(title.into()))];
        call(&mut owner, board, "add", 20 + n, title).await;
        boards.push(board);
    }
    let at = (app, &page);
    let step = |step: &str| ("step", Argument::Text(step.into()));
    let take = |board, text| vec![("board", board), step(text)];
    let mut found = vec![wrong(&server, 1, at, None, "new").await];
    let (mut tab, _) = Tab::open(&server, "open", app, &page).await;

    // The open page follows each step, and a new page starts from it.
    for (n, title) in [(0, "Ann"), (1, "Ben")] {
        let board = take(Argument::Handle(boards[n].1), ["one", "two"][n]);
        call(&mut owner, app, "take", 40 + n as u8, board).await;
        let texts = PLACES.map(|place| format!("{place} {title}"));
        tab.follow(title, texts.iter().map(String::as_str).collect())
            .await;
        found.push(wrong(&server, 1, at, Some(title), ["one", "two"][n]).await);
    }
    call(&mut owner, app, "drop", 42, vec![step("three")]).await;
    tab.follow("three", vec!["three"]).await;
    found.push(wrong(&server, 1, at, None, "three").await);

    let board = Argument::ExternalInstance {
        space: boards[2].0,
        instance: boards[2].1,
    };
    call(&mut owner, app, "take", 43, take(board, "four")).await;
    found.push(wrong(&server, 1, at, Some("Cleo"), "four").await);
    // The page of a person who may not read the list stays.
    found.push(wrong(&server, 2, at, None, "four").await);
    server.stop().await;
    let found: Vec<_> = found.into_iter().flatten().collect();
    assert!(found.is_empty(), "{found:#?}");
}
