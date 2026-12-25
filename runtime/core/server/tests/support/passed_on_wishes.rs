//! Lookups of an output that the root of a space passes on from another instance.

use super::{
    instance_bindings::{
        address, bind_input, designate, instance, pattern, private_space, protect, save_with, text,
    },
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

/// A note that only the person who presses the button may read. A value from
/// another space has the label of the people who may read that space, so a handler
/// cannot copy it into a public field.
fn with_private_note(page: &str) -> String {
    let note = r#"note:Confidential<Default<string,"no note">,readonly [
    {type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}
]>"#;
    page.replace(r#"note:Default<string,"no note">"#, note)
        .replace(
            "type Default,",
            "type Default,type Confidential,type CurrentPrincipal,",
        )
}

/// An instance that passes on everything of its board.
const SPREAD: &str = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern(({board}:PatternState<{board:InstanceRef<{name:string}>}>)=>({...board}));
"#;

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
    let source = ROOT.replace("NAME", name);
    let bound = [("board", Value::Ref(board.1)), ("title", text("the board"))];
    install_root_of(owner, space, &source, &bound, n).await
}

async fn install_root_of(
    owner: &mut Socket,
    space: Space,
    source: &str,
    bound: &[(&str, Value)],
    n: u8,
) -> (Space, PlanLock) {
    let lock = PlanLock::new(hex::encode([42; 32])).unwrap();
    let lock = save_with(owner, space, source, n, lock).await;
    let root = instance(owner, space, &lock, n + 1, bound).await;
    designate(owner, root).await;
    (root, lock)
}

/// What pages find where they look up the `name` of a root, if it is not the name
/// of the board.
async fn missed(name: &str) -> Vec<(&'static str, &'static str, Vec<&'static str>)> {
    missed_by(PAGE, &PLACES, name, false).await
}

/// `chained` puts another instance between the root and the board.
async fn missed_by(
    page: &str,
    places: &[(&'static str, &str)],
    name: &str,
    chained: bool,
) -> Vec<(&'static str, &'static str, Vec<&'static str>)> {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, spaces) = start(dir.path()).await;
    let mut missed = vec![];
    for (base, source, space) in [(20, "home", spaces[0]), (40, "space", spaces[1])] {
        let board = pattern(&mut owner, space, BOARD, base).await;
        let bound = [("name", text("the board"))];
        let mut board = instance(&mut owner, space, &board, base + 1, &bound).await;
        if chained {
            let lock = pattern(&mut owner, space, SPREAD, base + 14).await;
            let bound = [("board", Value::Ref(board.1))];
            board = instance(&mut owner, space, &lock, base + 15, &bound).await;
        }
        install_root(&mut owner, space, board, name, base + 2).await;
        for (n, &(place, shows)) in (base + 4..).step_by(3).zip(places) {
            let page = page.replace("WHERE", source).replace("PLACE", shows);
            let page = match source {
                "home" => with_private_note(&page),
                _ => page,
            };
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
async fn a_lookup_finds_a_value_behind_two_instances() {
    for name in ["name:s.board.name", "...s.board"] {
        let missed = missed_by(PAGE, &PLACES, name, true).await;
        assert_eq!(missed, [], "{name}");
    }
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
        assert_eq!(
            missed_by(&page, &PLACES[..2], name, false).await,
            [],
            "{name}"
        );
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

/// A page that reads one output of the root by a lookup and by a reference, and
/// says of each why it has no value.
const BOTH: &str = r#"
import {hasError,isRefused,isSyncing,isUnavailable,pattern,UI,type Default,type InstanceRef,type PatternState,type Text,type Wish} from "@commonfabric/pattern-language";
type State = {root:InstanceRef<{name:string}>;name?:Wish<string,"space","name">;body:Default<Text,"">};
export const Page = pattern((s:PatternState<State>)=>({[UI]:<div>EDITOR
    <p>{hasError(s.name) ? "lookup error" : isSyncing(s.name) ? "lookup syncing" : isRefused(s.name) ? "lookup refused"
        : isUnavailable(s.name) ? "lookup other" : s.name===undefined ? "lookup empty" : "lookup found"}</p>
    <p>{hasError(s.root.name) ? "reference error" : isSyncing(s.root.name) ? "reference syncing" : isRefused(s.root.name) ? "reference refused"
        : isUnavailable(s.root.name) ? "reference other" : "reference found"}</p>
</div>}));
"#;
const EDITORS: [&str; 2] = ["", "<cf-code-editor $value={s.body}/>"];

/// Pages that read the `name` of `root` in both ways, without and with an editor.
async fn both_ways(owner: &mut Socket, root: Space, n: u8) -> Vec<(Space, PlanLock)> {
    let mut pages = vec![];
    for (n, editor) in (n..).step_by(2).zip(EDITORS) {
        let page = BOTH.replace("EDITOR", editor);
        let page = pattern(owner, (root.0, [0; 32]), &page, n).await;
        let bound = [("root", Value::Ref(root.1))];
        let app = instance(owner, (root.0, [0; 32]), &page, n + 1, &bound).await;
        pages.push((app, page));
    }
    pages
}

/// Asserts that a lookup and a reference both say `says` on each of `pages`.
async fn say(server: &Server, person: u8, pages: &[(Space, PlanLock)], says: &str, case: &str) {
    for ((app, page), editor) in pages.iter().zip(EDITORS) {
        let first = Tab::open_as(server, person, "both", *app, page).await.1;
        let reasons = ["error", "syncing", "refused", "other", "empty", "found"];
        for read in ["lookup", "reference"] {
            let mut said = reasons.to_vec();
            said.retain(|reason| paints(&first, &format!("{read} {reason}")));
            assert_eq!(said, [says], "{case}, person {person}, {editor:?}: {read}");
        }
    }
}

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

        let pages = both_ways(&mut owner, root, 30).await;
        for (person, says) in [(1, "found"), (2, "refused")] {
            say(&server, person, &pages, says, name).await;
        }
        server.stop().await;
    }
}

/// A board that looks up its own name in the root, which gets it from the board.
const MIRROR: &str = r#"
import {pattern,type PatternState,type Wish} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name?:Wish<string,"space","name">}>)=>({name:s.name ?? "nothing"}));
"#;

// XSPACE-59.
#[tokio::test]
async fn a_lookup_that_comes_back_to_itself_has_an_error_and_leaves_the_rest_of_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, [_, space]) = start(dir.path()).await;
    let lock = pattern(&mut owner, space, MIRROR, 20).await;
    let board = instance(&mut owner, space, &lock, 21, &[]).await;
    let root = install_root(&mut owner, space, board, "name:s.board.name", 22)
        .await
        .0;
    let pages = both_ways(&mut owner, root, 30).await;
    say(&server, 1, &pages, "error", "a cycle").await;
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

/// A card whose title is a value that it looks up.
const CARD: &str = r#"
import {pattern,UI,type PatternState,type Wish} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name?:Wish<string,"space","name">}>)=>({
    title:s.name ?? "no name", [UI]:<p>{s.name ?? "no name"}</p>
}));
"#;

/// A root that shows a card. The card looks up what the root passes on.
const AROUND: &str = r#"
import {pattern,UI,type Default,type InstanceRef,type PatternState,type Text} from "@commonfabric/pattern-language";
type State = {board:InstanceRef<{name:string}>;card:InstanceRef<{title:string}>;body:Default<Text,"">};
export const Page = pattern((s:PatternState<State>)=>({
    name:s.board.name, [UI]:<div>EDITOR<p>{s.card.title}</p></div>
}));
"#;

/// A page that draws an instance.
const DRAWS: &str = r#"
import {pattern,UI,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{card:InstanceRef<{title:string}>}>)=>({[UI]:<div>{s.card}</div>}));
"#;

#[tokio::test]
async fn a_card_finds_the_value_of_the_page_that_shows_it() {
    for editor in EDITORS {
        let dir = tempfile::tempdir().unwrap();
        let (server, mut owner, [_, space]) = start(dir.path()).await;
        let lock = pattern(&mut owner, space, BOARD, 20).await;
        let bound = [("name", text("the board"))];
        let board = instance(&mut owner, space, &lock, 21, &bound).await;
        let card_lock = pattern(&mut owner, space, CARD, 22).await;
        let card = instance(&mut owner, space, &card_lock, 23, &[]).await;
        let bound = [("board", Value::Ref(board.1)), ("card", Value::Ref(card.1))];
        let source = AROUND.replace("EDITOR", editor);
        let (root, lock) = install_root_of(&mut owner, space, &source, &bound, 24).await;
        let draws = pattern(&mut owner, space, DRAWS, 26).await;
        let bound = [("card", Value::Ref(card.1))];
        let around = instance(&mut owner, space, &draws, 27, &bound).await;
        for (place, app, lock) in [
            ("the root", root, &lock),
            ("the page of the card", card, &card_lock),
            ("a page that draws the card", around, &draws),
        ] {
            let first = Tab::open(&server, place, app, lock).await.1;
            assert_eq!(shown(&first), ["the board"], "{place}, {editor:?}");
        }
        server.stop().await;
    }
}

// LABEL-98. Only the first person may read which board the root names, or may know
// that the board is there. Whether they find a value tells of it, so a handler
// cannot store the answer where others can read it.
#[tokio::test]
async fn an_answer_without_a_value_has_the_label_of_the_path_to_it() {
    let private = ROOT
        .replace(
            "board:InstanceRef<{name:string}>",
            "board:Confidential<InstanceRef<{name:string}>,Owner>",
        )
        .replace("type InstanceRef,", "type Confidential,type InstanceRef,")
        .replace(
            "type State",
            r#"type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State"#,
        )
        .replace("OWNER", &did(&id(1)));
    let cases = [
        // The name, whether the input and the board have a label, whether the
        // person finds the value, and whether the handler may store the answer.
        ("name:s.board.name", false, true, true, false),
        ("...s.board", true, false, true, false),
        ("...s.board", false, true, false, true),
        ("...s.board", true, true, false, false),
    ];
    for (name, labeled, protected, finds, stores) in cases {
        let dir = tempfile::tempdir().unwrap();
        let (server, mut owner, [_, space]) = start(dir.path()).await;
        let lock = pattern(&mut owner, space, BOARD, 20).await;
        let bound = [("name", text("the board"))];
        let board = instance(&mut owner, space, &lock, 21, &bound).await;
        let source = if labeled { &private } else { ROOT };
        let source = source.replace("NAME", name);
        let bound = [("board", Value::Ref(board.1)), ("title", text("a title"))];
        install_root_of(&mut owner, space, &source, &bound, 22).await;
        let mut pages = vec![];
        for (n, (place, shows)) in (24..).step_by(2).zip(&PLACES[..2]) {
            let page = PAGE.replace("WHERE", "space").replace("PLACE", shows);
            let page = pattern(&mut owner, space, &page, n).await;
            let app = instance(&mut owner, space, &page, n + 1, &[]).await;
            pages.push((place, app, page));
        }
        let (server, mut owner) = if protected {
            drop(owner);
            server.stop().await;
            protect(dir.path(), board);
            let server = Server::start(dir.path(), 99).await;
            let owner = server.connect(1).await;
            (server, owner)
        } else {
            (server, owner)
        };
        for (n, (place, app, page)) in (30..).zip(pages) {
            let case = format!("{name}, {place}, labeled: {labeled}, protected: {protected}");
            let first = Tab::open(&server, place, app, &page).await.1;
            assert!(paints(&first, "no note"), "{case}");
            assert_eq!(paints(&first, "the board"), finds, "{case}");
            let copy = unit_event(&mut owner, app, "copy", n).await;
            let reply = invoke(&mut owner, copy).await;
            match &reply.outcomes[0].kind {
                Outcome::Committed { .. } => assert!(stores, "{case}"),
                Outcome::Refused { reason } => {
                    assert_eq!(reason.class(), ReasonClass::Policy, "{case}");
                    assert!(!stores, "{case}: {reply:?}");
                }
                _ => panic!("{case}: {reply:?}"),
            }
        }
        server.stop().await;
    }
}

// XSPACE-51. The root refers to a board of another space, and then to one of a
// third space. The page follows the space that holds the value now.
#[tokio::test]
async fn an_open_page_follows_a_board_that_moved_to_another_space() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, [home, space]) = start(dir.path()).await;
    let mut boards = vec![];
    for (number, name) in [(11, "the board"), (12, "the second board")] {
        let far = genesis(number, 1, 8);
        let far = (id(number), create(&mut owner, &far).await);
        let lock = pattern(&mut owner, far, BOARD, 20).await;
        boards.push(instance(&mut owner, far, &lock, 21, &[("name", text(name))]).await);
    }
    let source = ROOT.replace("NAME", "name:s.board.name");
    let bound = [
        ("board", address(&server, boards[0])),
        ("title", text("a title")),
    ];
    let (root, lock) = install_root_of(&mut owner, home, &source, &bound, 22).await;
    let mut pages = vec![];
    for (n, (place, shows)) in (24..).step_by(2).zip(PLACES) {
        let page = PAGE.replace("WHERE", "home").replace("PLACE", shows);
        let page = pattern(&mut owner, space, &page, n).await;
        let app = instance(&mut owner, space, &page, n + 1, &[]).await;
        pages.push((place, app, page));
    }
    let mut tabs = vec![];
    for (place, app, page) in pages {
        let (tab, first) = Tab::open(&server, place, app, &page).await;
        assert_eq!(shown(&first), ["the board"], "{place}");
        tabs.push((place, tab));
    }
    let input = lock.exports.active["input:entry#Page.board"];
    let second = address(&server, boards[1]);
    bind_input(&mut owner, home, root.1, input, 40, second).await;
    for (place, tab) in &mut tabs {
        tab.follow(place, vec!["the second board"]).await;
    }
    let renamed = vec![("name", Argument::Text("the renamed board".into()))];
    call(&mut owner, boards[1], "rename", 41, renamed).await;
    for (place, tab) in &mut tabs {
        tab.follow(place, vec!["the renamed board"]).await;
    }
    server.stop().await;
}

// LANG-114. A profile that reads for a person has a home of its own. Where its root
// passes on a name, the profile answers, and otherwise the home of the person.
#[tokio::test]
async fn a_profile_answers_for_what_its_root_passes_on() {
    for name in ["name:s.board.name", "...s.board", "other:s.title"] {
        let dir = tempfile::tempdir().unwrap();
        let (server, mut owner, [home, space]) = start(dir.path()).await;
        let reader = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut owner, space, 20, reader).await;
        let mut viewer = server.connect(2).await;
        let mut own = genesis(2, 2, 7);
        own.genesis.root = Some(commonfabric_core_ir::plan::LineageId([42; 32]));
        own.genesis.sign(&key(2)).unwrap();
        let own = (id(2), create(&mut viewer, &own).await);
        for (person, space, output, called) in [
            (&mut owner, home, "name:s.board.name", "the person"),
            (&mut viewer, own, name, "the board"),
        ] {
            let lock = pattern(person, space, BOARD, 21).await;
            let board = instance(person, space, &lock, 22, &[("name", text(called))]).await;
            install_root(person, space, board, output, 23).await;
        }
        let expected = match name {
            "other:s.title" => "the person",
            _ => "the board",
        };
        let mut pages = vec![];
        for (n, (place, shows)) in (30..).step_by(2).zip(PLACES) {
            let page = PAGE.replace("WHERE", "home").replace("PLACE", shows);
            let page = pattern(&mut owner, space, &page, n).await;
            let app = instance(&mut owner, space, &page, n + 1, &[]).await;
            pages.push((place, app, page));
        }
        let grant = observations::read_grant(1, false);
        for (place, app, page) in pages {
            let url = format!("ws://{}/ws", server.addr);
            let socket = socket::open_with_reader(url, 2, socket::browser(), Some(&grant)).await;
            let (_, first) = Tab::show(socket.0, place, app, &page).await;
            for called in ["the person", "the board"] {
                let shows = paints(&first, called);
                assert_eq!(shows, called == expected, "{name}, {place}: {called}");
            }
        }
        server.stop().await;
    }
}

/// A board with a list and with a reference to another instance.
const SHELF: &str = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type State = {name:string;card:InstanceRef<{name:string}>};
export const Page = pattern((s:PatternState<State>)=>({names:[{name:s.name}], card:s.card}));
"#;

#[tokio::test]
async fn a_lookup_finds_a_list_and_a_reference_that_the_root_passes_on() {
    let types = r#"
import {pattern,UI,type Default,type InstanceRef,type PatternState,type Text,type Wish} from "@commonfabric/pattern-language";
type State = {names:Wish<{name:string}[],"WHERE","names">;card?:Wish<InstanceRef<{name:string}>,"space","card">;body:Default<Text,"">};
export const Page = pattern((s:PatternState<State>)=>({[UI]:<div>EDITOR SHOWS</div>}));
"#;
    let list = "{s.names.map(n=><b>{n.name}</b>)}";
    let card = r#"<b>{s.card===undefined ? "no name" : s.card.name}</b>"#;
    for output in ["names:s.board.names,card:s.board.card", "...s.board"] {
        let dir = tempfile::tempdir().unwrap();
        let (server, mut owner, [home, space]) = start(dir.path()).await;
        for (base, source, place) in [(20, "home", home), (50, "space", space)] {
            let lock = pattern(&mut owner, place, BOARD, base).await;
            let bound = [("name", text("the board"))];
            let named = instance(&mut owner, place, &lock, base + 1, &bound).await;
            let lock = pattern(&mut owner, place, SHELF, base + 2).await;
            let bound = [("name", text("the list")), ("card", Value::Ref(named.1))];
            let shelf = instance(&mut owner, place, &lock, base + 3, &bound).await;
            let root = ROOT.replace("NAME", output).replace(
                "{name:string}",
                "{names:{name:string}[];card:InstanceRef<{name:string}>}",
            );
            let bound = [("board", Value::Ref(shelf.1)), ("title", text("a title"))];
            install_root_of(&mut owner, place, &root, &bound, base + 4).await;
            // A reference that another instance of the home holds has no name in
            // the space of the page.
            let shows = [("the list", list), ("the board", card)];
            let shows = &shows[..if source == "home" { 1 } else { 2 }];
            let pages = EDITORS
                .iter()
                .flat_map(|editor| shows.iter().map(move |show| (editor, show)));
            for (n, (editor, (expected, content))) in (base + 6..).step_by(2).zip(pages) {
                let page = types.replace("WHERE", source).replace("EDITOR", editor);
                let page = page.replace("SHOWS", content);
                let page = pattern(&mut owner, space, &page, n).await;
                let app = instance(&mut owner, space, &page, n + 1, &[]).await;
                let first = Tab::open(&server, output, app, &page).await.1;
                assert!(
                    paints(&first, expected),
                    "{output}, {source}, {editor:?}: {expected}"
                );
            }
        }
        server.stop().await;
    }
}
