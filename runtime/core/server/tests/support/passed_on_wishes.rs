//! Lookups of an output that the root of a space passes on from another instance.

use super::{
    instance_bindings::{designate, instance, pattern, save_with},
    part_lookups::{Tab, call, paints},
    *,
};
use commonfabric_core_compiler::PlanLock;

const BOARD: &str = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name:string}>)=>({name:s.name}));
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

/// What pages find where they look up the `name` of a root, if it is not the name
/// of the board.
async fn missed(name: &str) -> Vec<(&'static str, &'static str, Vec<&'static str>)> {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let mut spaces = vec![];
    // The home of the person, and a space with the pages.
    for number in [1, 10] {
        let mut space = genesis(number, 1, 7);
        space.genesis.root = Some(commonfabric_core_ir::plan::LineageId([42; 32]));
        space.genesis.sign(&key(number)).unwrap();
        spaces.push((id(number), create(&mut owner, &space).await));
    }
    let title = || Value::text(&"the board".into());
    let mut missed = vec![];
    for (base, source, space) in [(20, "home", spaces[0]), (40, "space", spaces[1])] {
        let board = pattern(&mut owner, space, BOARD, base).await;
        let board = instance(&mut owner, space, &board, base + 1, &[("name", title())]).await;
        let lock = PlanLock::new(hex::encode([42; 32])).unwrap();
        let root = ROOT.replace("NAME", name);
        let lock = save_with(&mut owner, space, &root, base + 2, lock).await;
        let bound = [("board", Value::Ref(board.1)), ("title", title())];
        let root = instance(&mut owner, space, &lock, base + 3, &bound).await;
        designate(&mut owner, root).await;
        for (n, (place, shows)) in (base + 4..).step_by(3).zip(PLACES) {
            let page = PAGE.replace("WHERE", source).replace("PLACE", shows);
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
