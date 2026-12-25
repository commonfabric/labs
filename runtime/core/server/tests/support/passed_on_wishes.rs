//! Lookups of an output that the root of a space passes on from another instance.

use super::{
    instance_bindings::{bind_input, designate, instance, pattern, private_space, save_with, text},
    part_lookups::{Tab, call, paints},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

const BOARD: &str = r#"
import {pattern,handler,type PatternState} from "@commonfabric/pattern-language";
type State = {name:string};
const rename = handler<{name:string},State>(({name},s)=>{s.name=name;});
export const Page = pattern((s:PatternState<State>)=>({name:s.name, rename:rename(s)}));
"#;

/// A root with a board, whose `name` is `NAME`.
const ROOT: &str = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type State = {board:InstanceRef<{name:string}>;title:string};
export const Page = pattern((s:PatternState<State>)=>({NAME, title:s.title}));
"#;

/// A page that looks up `name` and shows it in `PLACE`.
const PAGE: &str = r#"
import {pattern,handler,UI,type Default,type PatternState,type Text,type Wish} from "@commonfabric/pattern-language";
type Name = {name?:Wish<string,"WHERE","name">};
type State = Name & {body:Default<Text,"">;note:Default<string,"no note">};
const Part = pattern((s:PatternState<Name>)=>({[UI]:<b>{s.name ?? "no name"}</b>}));
const copy = handler<{},State>((_,s)=>{s.note=s.name===undefined ? "found nothing" : "found "+s.name;});
const Page = pattern((s:PatternState<State>)=>({
    copy:copy(s), [UI]:<div><i>{s.note}</i>PLACE</div>
}));
export default Page;
"#;

const PLACES: [(&str, &str); 3] = [
    ("a page", r#"<p>{s.name ?? "no name"}</p>"#),
    (
        "a page with a text editor",
        r#"<cf-code-editor $value={s.body}/><p>{s.name ?? "no name"}</p>"#,
    ),
    ("a part", "<Part/>"),
];

fn shown(render: &[u8]) -> Vec<&'static str> {
    let mut texts = vec!["the board", "no name", "found nothing"];
    texts.retain(|text| paints(render, text));
    texts
}

/// Starts a server with the home of the first person and a space with the pages.
async fn start(dir: &Path) -> (Server, Socket, [Space; 2]) {
    fs::write(dir.join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir, 99).await;
    let mut owner = server.connect(1).await;
    let mut spaces = vec![];
    for number in [1, 10] {
        let mut space = genesis(number, 1, 7);
        space.genesis.root = Some(commonfabric_core_ir::plan::LineageId([42; 32]));
        space.genesis.sign(&key(number)).unwrap();
        spaces.push((id(number), create(&mut owner, &space).await));
    }
    (server, owner, spaces.try_into().unwrap())
}

/// Installs a root that refers to `board` and has `name` as its output.
async fn install_root(
    owner: &mut Socket,
    space: Space,
    board: Space,
    name: &str,
    n: u8,
) -> (Space, PlanLock) {
    let lock = PlanLock::new(hex::encode([42; 32])).unwrap();
    let source = ROOT.replace("NAME", name);
    let lock = save_with(owner, space, &source, n, lock).await;
    let bound = [("board", Value::Ref(board.1)), ("title", text("the board"))];
    let root = instance(owner, space, &lock, n + 1, &bound).await;
    designate(owner, root).await;
    (root, lock)
}

/// What pages find where they look up the `name` of a root, if it is not the name
/// of the board.
async fn missed(name: &str) -> Vec<(&'static str, &'static str, Vec<&'static str>)> {
    missed_by(PAGE, &PLACES, name).await
}

async fn missed_by(
    page: &str,
    places: &[(&'static str, &str)],
    name: &str,
) -> Vec<(&'static str, &'static str, Vec<&'static str>)> {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, spaces) = start(dir.path()).await;
    let mut missed = vec![];
    for (base, source, space) in [(20, "home", spaces[0]), (40, "space", spaces[1])] {
        let board = pattern(&mut owner, space, BOARD, base).await;
        let bound = [("name", text("the board"))];
        let board = instance(&mut owner, space, &board, base + 1, &bound).await;
        install_root(&mut owner, space, board, name, base + 2).await;
        for (n, &(place, shows)) in (base + 4..).step_by(3).zip(places) {
            let page = page.replace("WHERE", source).replace("PLACE", shows);
            let lock = pattern(&mut owner, spaces[1], &page, n).await;
            let app = instance(&mut owner, spaces[1], &lock, n + 1, &[]).await;
            let first = Tab::open(&server, place, app, &lock).await.1;
            if shown(&first) != ["the board"] {
                missed.push((source, place, shown(&first)));
            }
            call(&mut owner, app, "copy", n + 2, vec![]).await;
            let first = Tab::open(&server, place, app, &lock).await.1;
            if !paints(&first, "found the board") {
                missed.push((source, "a handler", shown(&first)));
            }
        }
    }
    server.stop().await;
    missed
}

// LANG-92. A lookup finds each output of a root, whether the root holds the value
// or passes it on from another instance.
#[tokio::test]
async fn a_lookup_finds_a_value_of_the_root_itself() {
    assert_eq!(missed("name:s.title").await, []);
}

#[tokio::test]
async fn a_lookup_finds_a_value_that_the_root_passes_on_by_name() {
    assert_eq!(missed("name:s.board.name").await, []);
}

#[tokio::test]
async fn a_lookup_finds_a_value_that_the_root_passes_on_by_a_spread() {
    assert_eq!(missed("...s.board").await, []);
}

#[tokio::test]
async fn a_lookup_finds_a_value_that_the_root_derives_from_another_instance() {
    let name = r#"name:s.title===s.board.name ? s.board.name : "another name""#;
    assert_eq!(missed(name).await, []);
}

#[tokio::test]
async fn a_lookup_that_is_not_optional_finds_a_value_that_the_root_passes_on() {
    let page = PAGE.replace("name?:Wish", "name:Wish");
    // The last place is a part, which takes a value that is not optional from
    // its page.
    for name in ["name:s.board.name", "...s.board"] {
        assert_eq!(missed_by(&page, &PLACES[..2], name).await, [], "{name}");
    }
}

#[tokio::test]
async fn an_open_page_follows_the_value_and_the_reference_of_the_root() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, spaces) = start(dir.path()).await;
    for (base, source, space) in [(20, "home", spaces[0]), (50, "space", spaces[1])] {
        let lock = pattern(&mut owner, space, BOARD, base).await;
        let mut boards = vec![];
        for (n, name) in [(base + 1, "the board"), (base + 2, "the second board")] {
            boards.push(instance(&mut owner, space, &lock, n, &[("name", text(name))]).await);
        }
        let (root, lock) =
            install_root(&mut owner, space, boards[0], "name:s.board.name", base + 3).await;
        // An installation ends the open sessions of the space.
        let mut pages = vec![];
        for (n, (place, shows)) in (base + 5..).step_by(2).zip(PLACES) {
            let page = PAGE.replace("WHERE", source).replace("PLACE", shows);
            let page = pattern(&mut owner, spaces[1], &page, n).await;
            let app = instance(&mut owner, spaces[1], &page, n + 1, &[]).await;
            pages.push((place, app, page));
        }
        let mut tabs = vec![];
        for (place, app, page) in pages {
            let (tab, first) = Tab::open(&server, place, app, &page).await;
            assert_eq!(shown(&first), ["the board"], "{source}, {place}");
            tabs.push((place, tab));
        }
        let renamed = vec![("name", Argument::Text("the renamed board".into()))];
        call(&mut owner, boards[0], "rename", base + 11, renamed).await;
        for (place, tab) in &mut tabs {
            tab.follow(place, vec!["the renamed board"]).await;
        }
        let input = lock.exports.active["input:entry#Page.board"];
        let second = Value::Ref(boards[1].1);
        bind_input(&mut owner, space, root.1, input, base + 12, second).await;
        for (place, tab) in &mut tabs {
            tab.follow(place, vec!["the second board"]).await;
        }
    }
    server.stop().await;
}

/// A page that reads one output of the root by a lookup and by a reference.
const BOTH: &str = r#"
import {pattern,isUnavailable,UI,type InstanceRef,type PatternState,type Wish} from "@commonfabric/pattern-language";
type State = {root:InstanceRef<{name:string}>;name?:Wish<string,"space","name">};
export const Page = pattern((s:PatternState<State>)=>({[UI]:<div>
    <p>{isUnavailable(s.name) ? "lookup refused" : s.name===undefined ? "lookup empty" : "lookup found"}</p>
    <p>{isUnavailable(s.root.name) ? "reference refused" : "reference found"}</p>
</div>}));
"#;

// LABEL-98. The value has the label of the board, which only the first person
// may read. The second person may read the space, its root and the pages.
#[tokio::test]
async fn a_person_who_may_not_read_the_value_learns_what_a_reference_says() {
    for name in ["name:s.board.name", "...s.board"] {
        let dir = tempfile::tempdir().unwrap();
        let (server, mut owner, space, class) = private_space(dir.path()).await;
        let private = [(1, text("the board")), (2, Value::Int(class.into()))];
        let bound = [("name", Value::Record(private.into()))];
        let lock = pattern(&mut owner, space, BOARD, 20).await;
        let board = instance(&mut owner, space, &lock, 21, &bound).await;
        let root = install_root(&mut owner, space, board, name, 22).await.0;
        let mut other = vec![];
        for (n, (place, shows)) in (24..).step_by(2).zip(PLACES) {
            let page = PAGE.replace("WHERE", "space").replace("PLACE", shows);
            let page = pattern(&mut owner, space, &page, n).await;
            let app = instance(&mut owner, space, &page, n + 1, &[]).await;
            let first = Tab::open(&server, place, app, &page).await.1;
            assert_eq!(shown(&first), ["the board"], "{name}, {place}");
            other.push((place, app, page));
        }
        for (place, app, page) in other {
            let first = Tab::open_as(&server, 2, place, app, &page).await.1;
            assert!(!paints(&first, "the board"), "{name}, {place}");
            assert!(paints(&first, "no note"), "{name}, {place}");
        }

        let page = pattern(&mut owner, space, BOTH, 30).await;
        let app = instance(
            &mut owner,
            space,
            &page,
            31,
            &[("root", Value::Ref(root.1))],
        )
        .await;
        for (person, says) in [(1, "found"), (2, "refused")] {
            let first = Tab::open_as(&server, person, "both", app, &page).await.1;
            for read in ["lookup", "reference"] {
                let text = format!("{read} {says}");
                assert!(paints(&first, &text), "{name}, person {person}: {text}");
            }
        }
        server.stop().await;
    }
}

/// A board that looks up its own name in the root, which gets it from the board.
const MIRROR: &str = r#"
import {pattern,type PatternState,type Wish} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name?:Wish<string,"space","name">}>)=>({name:s.name ?? "nothing"}));
"#;

#[tokio::test]
async fn a_lookup_that_comes_back_to_itself_leaves_the_rest_of_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, [_, space]) = start(dir.path()).await;
    let lock = pattern(&mut owner, space, MIRROR, 20).await;
    let board = instance(&mut owner, space, &lock, 21, &[]).await;
    install_root(&mut owner, space, board, "name:s.board.name", 22).await;
    for (n, (place, shows)) in (24..).step_by(2).zip(PLACES) {
        let page = PAGE.replace("WHERE", "space").replace("PLACE", shows);
        let page = pattern(&mut owner, space, &page, n).await;
        let app = instance(&mut owner, space, &page, n + 1, &[]).await;
        let first = Tab::open(&server, place, app, &page).await.1;
        assert!(paints(&first, "no note"), "{place}");
        assert!(!paints(&first, "the board"), "{place}");
    }
    server.stop().await;
}
