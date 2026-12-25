//! Lists of an instance that comes and goes.

use super::{
    instance_bindings::{designate, instance, open_view, pattern, save_as, space_for_root, text},
    part_lookups::{Tab, call, send, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::Number;
use commonfabric_core_protocol::argument::Argument;
use std::time::{Duration, Instant};

const BOARD: &str = r#"
import {handler,pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>};
const add = handler<{title:string},State>(({title},s)=>{ s.items.push({title}); });
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), items:s.items.map((x)=>({title:x.title}))
}));
"#;

/// `EDITOR` stands for a text editor or nothing. The browser composes a page with
/// a text editor.
const PAGE: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type Text} from "@commonfabric/pattern-language";
type Board = InstanceRef<{items:{title:string}[]}>;
type State = {board?:Board; step:Default<string,"new">; body:Default<Text,"">};
const Part = pattern((s:PatternState<{board?:Board}>)=>({
    [UI]:<ol>{(s.board?.items ?? []).map((x)=><li>{`part ${x.title}`}</li>)}</ol>
}));
const Other = pattern((s:PatternState<{board?:Board}>)=>({
    [UI]:<ol>{s.board?.items.map((x)=><li>{`other ${x.title}`}</li>)}</ol>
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
        <ul>{s.board === undefined ? null : <Other board={s.board}/>}</ul>
        <Part board={s.board}/>
    </main>
}));
export default Page;
"#;

/// The places that show an item, by the word before its title.
const PLACES: [&str; 7] = [
    "default", "and", "choice", "chain", "filter", "other", "part",
];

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
    // A person who may not enter the other space never gets its items.
    let reply = read(&server, 2, app, &page).await;
    if times(&reply.encode().unwrap(), "Cleo") != 0 {
        found.push(Some(format!("the second person gets {reply:?}")));
    }
    server.stop().await;
    let found: Vec<_> = found.into_iter().flatten().collect();
    assert!(found.is_empty(), "{found:#?}");
}

/// What the server answers when this person opens the page.
async fn read(server: &Server, viewer: u8, app: Space, lock: &PlanLock) -> ServerMessage {
    let url = format!("ws://{}/ws", server.addr);
    let mut socket = socket::authenticate_url(url, viewer).await;
    let view = lock.views.active["entry#Page.[UI]"];
    open_view(&mut socket, subscription(app.0, app.1, view)).await
}

/// A page with a field for the first person only, which a number of that person can
/// empty. The compiler refuses this for a field that everybody may read.
const CHOICE: &str = r#"
import {handler,pattern,UI,type Confidential,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Board = InstanceRef<{items:{title:string}[]}>;
type State = {kept:Default<string,"kept">; board?:Confidential<Board,Owner>; secret:Confidential<Default<number,0>,Owner>};
const choose = handler<{secret:number},State>(({secret},s)=>{
    s.secret = secret;
    s.board = s.secret > 3 ? undefined : s.board;
});
const Page = pattern((s:PatternState<State>)=>({
    choose:choose(s),
    [UI]:<main><p>{s.kept}</p><ul>{s.board?.items.map((x)=><li>{x.title}</li>)}</ul></main>
}));
export default Page;
"#;

/// An empty field has the label of a field with a value. So another person cannot
/// tell the two apart by the page (LABEL-80).
#[tokio::test]
async fn a_private_field_tells_nobody_whether_it_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 1, grant).await;
    let near = pattern(&mut owner, space, BOARD, 2).await;
    let board = instance(&mut owner, space, &near, 3, &[]).await;
    let title = vec![("title", Argument::Text("Ann".into()))];
    call(&mut owner, board, "add", 4, title).await;
    let source = CHOICE.replace("OWNER", &did(&id(1)));
    let page = pattern(&mut owner, space, &source, 5).await;
    let mut seen = vec![];
    for (n, secret) in [(10, 1.), (20, 5.)] {
        let field = [("board", Value::Ref(board.1))];
        let app = instance(&mut owner, space, &page, n, &field).await;
        for (viewer, shown) in [(1, 1), (2, 0)] {
            let reply = read(&server, viewer, app, &page).await;
            assert_eq!(
                times(&reply.encode().unwrap(), "Ann"),
                shown,
                "{viewer}: {reply:?}"
            );
        }
        let secret = vec![("secret", Argument::Number(Number::new(secret)))];
        let refused = send(&mut owner, app, "choose", n + 1, secret).await;
        let of = async |viewer| match read(&server, viewer, app, &page).await {
            ServerMessage::Refusal(refusal) => format!("{:?}", refusal.reason),
            reply => {
                let reply = reply.encode().unwrap();
                format!("{} {}", times(&reply, "kept"), times(&reply, "Ann"))
            }
        };
        seen.push((refused, of(1).await, of(2).await));
    }
    eprintln!("TEMPORARY {seen:?}");
    let [small, large] = &seen[..] else {
        unreachable!()
    };
    assert_eq!([&*small.1, &*large.1], ["1 1", "1 0"], "{seen:?}");
    assert_eq!((&small.0, &small.2), (&large.0, &large.2), "{seen:?}");
}

/// A card reads the list on its own page, also where another page shows the card.
#[tokio::test]
async fn a_card_shows_the_list_of_an_absent_instance() {
    const CARD: &str = r#"
import {pattern,UI,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Board = InstanceRef<{items:{title:string}[]}>;
export const Page = pattern((s:PatternState<{title:string;board?:Board}>)=>({
    title:s.title,
    [UI]:<section><h2>{s.title}</h2><ul>{s.board?.items.map((x)=><li>{x.title}</li>)}</ul></section>
}));
"#;
    const HOST: &str = r#"
import {pattern,UI,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{card:InstanceRef<{title:string}>}>)=>({
    [UI]:<main>{s.card}</main>
}));
"#;
    let mut wrong = vec![];
    for (rooted, count) in [(false, 1), (false, 2), (true, 1), (true, 2)] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let space = space_for_root(&mut owner).await;
        let near = pattern(&mut owner, space, BOARD, 2).await;
        let board = instance(&mut owner, space, &near, 3, &[]).await;
        let title = vec![("title", Argument::Text("Ann".into()))];
        call(&mut owner, board, "add", 4, title).await;
        let card = pattern(&mut owner, space, CARD, 5).await;
        let host = save_as(&mut owner, space, HOST, 6, rooted).await;
        let title = text("My card");
        let named = ("board", Value::Ref(board.1));
        let fields = [("title", title), named];
        let card = instance(&mut owner, space, &card, 10, &fields[..count]).await;
        let field = [("card", Value::Ref(card.1))];
        let app = instance(&mut owner, space, &host, 11, &field).await;
        if rooted {
            designate(&mut owner, app).await;
        }
        let reply = read(&server, 1, app, &host).await;
        let reply = reply.encode().unwrap();
        let seen = ["My card", "Ann"].map(|text| times(&reply, text).min(1));
        if seen != [1, count - 1] {
            wrong.push((rooted, count, seen));
        }
        server.stop().await;
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// TEMPORARY: what `main` does with a list of a required instance in a part that
/// the browser composes.
async fn required(own: &str, editor: &str) {
    let source = r#"
import {pattern,UI,type Default,type InstanceRef,type PatternState,type PerSession,type Text} from "@commonfabric/pattern-language";
type Board = InstanceRef<{items:{title:string}[]}>;
const Part = pattern((s:PatternState<{board:Board;OWN}>)=>({
    [UI]:<ol>{s.board.items.map((x)=><li>{x.title}</li>)}</ol>
}));
const Page = pattern((s:PatternState<{board:Board; body:Default<Text,"">}>)=>({
    [UI]:<main>EDITOR<Part board={s.board}/></main>
}));
export default Page;
"#;
    let source = source.replace("OWN", own).replace("EDITOR", editor);
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let near = pattern(&mut owner, space, BOARD, 2).await;
    let board = instance(&mut owner, space, &near, 3, &[]).await;
    let title = vec![("title", Argument::Text("Ann".into()))];
    call(&mut owner, board, "add", 4, title).await;
    let page = pattern(&mut owner, space, &source, 5).await;
    let field = [("board", Value::Ref(board.1))];
    let app = instance(&mut owner, space, &page, 6, &field).await;
    let (_tab, render) = Tab::open(&server, "required", app, &page).await;
    assert_eq!(times(&render, "Ann"), 1);
}

#[tokio::test]
async fn temporary_required_in_a_plain_part() {
    required("", "").await;
}

#[tokio::test]
async fn temporary_required_in_a_part_with_a_tab_field() {
    required("own:PerSession<Default<string,\"kept\">>", "").await;
}

#[tokio::test]
async fn temporary_required_beside_an_editor() {
    required("", "<cf-code-editor $value={s.body}/>").await;
}

/// TEMPORARY: a text of an instance in a part beside a text editor.
#[tokio::test]
async fn temporary_text_beside_an_editor() {
    let source = r#"
import {pattern,UI,type Default,type InstanceRef,type PatternState,type Text} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string}>;
const Part = pattern((s:PatternState<{card:Card}>)=>({[UI]:<b>{s.card.title}</b>}));
const Page = pattern((s:PatternState<{card:Card; body:Default<Text,"">}>)=>({
    [UI]:<main><cf-code-editor $value={s.body}/><Part card={s.card}/></main>
}));
export default Page;
"#;
    const CARD: &str = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let near = pattern(&mut owner, space, CARD, 2).await;
    let card = instance(&mut owner, space, &near, 3, &[("title", text("Ann"))]).await;
    let page = pattern(&mut owner, space, source, 5).await;
    let field = [("card", Value::Ref(card.1))];
    let app = instance(&mut owner, space, &page, 6, &field).await;
    let (_tab, render) = Tab::open(&server, "text", app, &page).await;
    assert_eq!(times(&render, "Ann"), 1);
}

/// TEMPORARY: a text of an instance that a field or a row names after the page
/// was created.
async fn late(editor: &str, body: &str) {
    let source = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type Text} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string}>;
type State = {card?:Card; rows:Default<{card:Card}[],[]>; step:Default<string,"new">; body:Default<Text,"">};
const take = handler<{card:Card},State>(({card},s)=>{ s.card = card; s.rows.push({card}); s.step = "taken"; });
const Page = pattern((s:PatternState<State>)=>({
    take:take(s),
    [UI]:<main>EDITOR<p>{s.step}</p>BODY</main>
}));
export default Page;
"#;
    const CARD: &str = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title}));
"#;
    let source = source.replace("EDITOR", editor).replace("BODY", body);
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let near = pattern(&mut owner, space, CARD, 2).await;
    let card = instance(&mut owner, space, &near, 3, &[("title", text("Ann"))]).await;
    let page = pattern(&mut owner, space, &source, 5).await;
    let app = instance(&mut owner, space, &page, 6, &[]).await;
    let named = vec![("card", Argument::Handle(card.1))];
    call(&mut owner, app, "take", 7, named).await;
    let reply = read(&server, 1, app, &page).await;
    let bytes = reply.encode().unwrap();
    let seen = ["taken", "Ann"].map(|text| times(&bytes, text));
    assert_eq!(seen, [1, 1], "{reply:?}");
}

const EDITOR: &str = "<cf-code-editor $value={s.body}/>";

#[tokio::test]
async fn temporary_late_field_without_an_editor() {
    late("", "<b>{s.card?.title}</b>").await;
}

#[tokio::test]
async fn temporary_late_field_beside_an_editor() {
    late(EDITOR, "<b>{s.card?.title}</b>").await;
}

#[tokio::test]
async fn temporary_row_beside_an_editor() {
    late(EDITOR, "{s.rows.map((r)=><b>{r.card.title}</b>)}").await;
}
