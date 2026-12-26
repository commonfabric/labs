//! LIFE-100. An undo and a branch write the rows of an instance under the
//! declarations of the version that the instance runs.

use super::{
    cross_space_verbs::{described, holds},
    refused_plans::{App, Desk, PAGE},
    *,
};

const MAKER: &str = r#"
import {pattern,handler,UI,type InstanceRef,type PatternState,type Default,type PerSession,type PerUser} from "@commonfabric/pattern-language";
type Notes = {items:Default<{title:string}[],[]>; mine:PerUser<Default<number,0>>};
const note = handler<void,Notes>((_,s)=>{s.items.push({title:"noted"});});
const mark = handler<void,Notes>((_,s)=>{s.mine = s.mine + 1;});
const Card = pattern((s:PatternState<Notes>)=>({
    note:note(s), mark:mark(s), count:s.items.length, mine:s.mine, [UI]:<b>{s.items.length}{s.mine}</b>
}));
type CardRef = InstanceRef<{count:number}>;
type State = {items:Default<{card:CardRef}[],[]>; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{const card:CardRef = Card({}); s.items.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, [UI]:<p>NAME {s.items.length}{s.draft}</p>
}));
"#;

/// A page that shows its list in a part, and also opens cards of a pattern of its own.
const PARTS: &str = r#"
import {pattern,handler,UI,type InstanceRef,type PatternState,type Default} from "@commonfabric/pattern-language";
const Part = pattern((s:PatternState<{amount:number}>)=>({[UI]:<b>{s.amount}</b>}));
const Card = pattern((_:PatternState<{}>)=>({count:1, [UI]:<i>Card</i>}));
type CardRef = InstanceRef<{count:number}>;
type State = {items:Default<{title:string}[],[]>; cards:Default<{card:CardRef}[],[]>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"noted"});});
const open = handler<void,State>((_,s)=>{const card:CardRef = Card({}); s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), open:open(s), count:s.items.length, [UI]:<p><Part amount={s.items.length}/></p>
}));
"#;

/// Each entry has a text for the first owner of the space.
const RESERVED: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession,type Confidential,type Verb,type JSX} from "@commonfabric/pattern-language";
type Reader = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"READER"}];
type Entry = {open:string; text:Confidential<string,Reader>};
type State = {items:Default<Entry[],[]>; draft:PerSession<Default<string,"">>};
type Output = {add:Verb<void>; count:number; opens:string[]; text:Confidential<string,Reader>; [UI]:JSX.Element};
const add = handler<void,State>((_,s)=>{s.items.push({open:"for everybody",text:"for one person"});});
export const Page = pattern<State,Output>((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, opens:s.items.map(i=>i.open), text:s.items[0]?.text ?? "",
    [UI]:<p>NAME {s.items.map(i=><b>{i.open}{i.text}</b>)}{s.draft}</p>
}));
"#;

const PRIVATE: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Me = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:CurrentPrincipal}];
type State = {items:Default<{text:Confidential<string,Me>}[],[]>; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{s.items.push({text:"private"});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, texts:s.items.map(i=>i.text),
    [UI]:<p>NAME {s.items.map(i=><b>{i.text}</b>)}{s.draft}</p>
}));
"#;

/// Returns the instances that a page created, in the order of their creation.
/// `installed` are all others.
pub(super) fn cards(desk: &Desk, installed: &[&App]) -> Vec<Space> {
    let database = desk.database();
    let mut query = database
        .prepare("SELECT id FROM instances ORDER BY created_batch")
        .unwrap();
    let ids = query
        .query_map([], |row| row.get::<_, [u8; 32]>(0))
        .unwrap();
    ids.map(|id| (desk.space.0, id.unwrap()))
        .filter(|card| installed.iter().all(|app| app.address != *card))
        .collect()
}

async fn exported(desk: &mut Desk, target: Space, name: &str) -> Option<u32> {
    let exports = described(&mut desk.owner, target).await.exports;
    exports.iter().find(|e| e.name == name).map(|e| e.id)
}

/// Whether the person at `desk.owner` gets a text from an export.
pub(super) async fn gets(
    desk: &mut Desk,
    target: Space,
    name: &str,
    branch: Option<u64>,
    text: &str,
) -> bool {
    let Some(view) = exported(desk, target, name).await else {
        return false;
    };
    let read = read(&mut desk.owner, target, view, vec![], branch).await;
    matches!(read, ServerMessage::First(first) if holds(&first.rows, text))
}

/// Reads an exported number of an instance.
async fn shows(desk: &mut Desk, target: Space, name: &str, branch: Option<u64>, number: u32) {
    let view = exported(desk, target, name).await.unwrap();
    let read = rows(&mut desk.owner, target, view, branch).await;
    assert_value(&read, Value::Number(f64::from(number).to_bits()));
}

pub(super) async fn press(desk: &mut Desk, target: Space, verb: &str) -> u8 {
    let n = desk.next();
    invoke_unit(&mut desk.owner, target, verb, n).await;
    n
}

async fn press_on_branch(desk: &mut Desk, target: Space, verb: &str, branch: u64) {
    let n = desk.next();
    let event = unit_event(&mut desk.owner, target, verb, n).await;
    let event = ClientMessage::Event(event).encode_scoped(Some(branch));
    let reply = exchange(&mut desk.owner, event.unwrap()).await;
    let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
    assert_eq!(result(&reply), &Value::Unit);
}

async fn undone(desk: &mut Desk, n: u8) {
    let outcome = desk.undo(n).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
}

/// The merge runs the event of the branch again, with the parts and cards that the plan
/// of the page has.
#[tokio::test]
async fn a_merge_keeps_what_was_done_on_a_page_with_parts_and_cards() {
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let page = desk.install(PARTS).await.address;
    press(&mut desk, page, "add").await;
    let branch = desk.branch().await;
    press_on_branch(&mut desk, page, "add", branch).await;
    shows(&mut desk, page, "count", Some(branch), 2).await;
    shows(&mut desk, page, "count", None, 1).await;
    // The new process has not loaded the plan yet.
    let mut desk = desk.restart().await;
    let n = desk.next();
    let id = one(branch.to_le_bytes());
    let merge = event(desk.space, n, SpaceVerbId::Merge, id, None);
    let merge = invoke(&mut desk.owner, merge).await;
    assert_merge(result(&merge), &[None]);
    shows(&mut desk, page, "count", None, 2).await;
    desk.server.stop().await;
}

/// `note` writes a shared row of the card and `mark` one of the person.
#[tokio::test]
async fn an_undo_and_a_branch_work_on_the_cards_that_a_page_creates() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let app = desk.install(&MAKER.replace("NAME", "maker")).await;
    desk.add(&app).await;
    let card = cards(&desk, &[&root, &app])[0];
    // Each round leaves one merged change.
    for merged in [0, 1] {
        if merged == 1 {
            desk = desk.restart().await;
        }
        for (verb, name) in [("note", "count"), ("mark", "mine")] {
            let n = press(&mut desk, card, verb).await;
            shows(&mut desk, card, name, None, merged + 1).await;
            undone(&mut desk, n).await;
            shows(&mut desk, card, name, None, merged).await;

            let branch = desk.branch().await;
            shows(&mut desk, card, name, Some(branch), merged).await;
            press_on_branch(&mut desk, card, verb, branch).await;
            shows(&mut desk, card, name, Some(branch), merged + 1).await;
            shows(&mut desk, card, name, None, merged).await;
            let n = desk.next();
            let id = one(branch.to_le_bytes());
            let merge = event(desk.space, n, SpaceVerbId::Merge, id, None);
            let merge = invoke(&mut desk.owner, merge).await;
            assert_merge(result(&merge), &[None]);
            shows(&mut desk, card, name, None, merged + 1).await;
        }
    }
    desk.server.stop().await;
}

/// The cards of the old and of the new version declare their state differently.
#[tokio::test]
async fn an_update_of_a_card_keeps_undo_for_every_pattern_of_the_space() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let source = MAKER.replace("NAME", "maker");
    let app = desk.install(&source).await;
    desk.add(&app).await;
    let updated = source.replace(
        "type Notes = {",
        "type Notes = {pinned:Default<boolean,false>; ",
    );
    let save = SourceMessage::SavePattern {
        request_id: 4,
        space: desk.space.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), updated)].into(),
            lock: Some(app.lock.to_json().unwrap().into_bytes()),
        },
    };
    let condition = options(desk.next(), Condition::ExpectedRevision(1));
    let saved = save_message(&mut desk.owner, save, condition).await;
    assert!(matches!(saved.0, SaveResult::Accepted { .. }), "{saved:?}");
    desk.add(&app).await;
    let cards = cards(&desk, &[&root, &app]);
    assert_eq!(cards.len(), 2);

    let elsewhere = press(&mut desk, root.address, "add").await;
    undone(&mut desk, elsewhere).await;
    for card in cards {
        for (verb, name) in [("note", "count"), ("mark", "mine")] {
            // The first own row of the person is on a branch.
            let branch = desk.branch().await;
            press_on_branch(&mut desk, card, verb, branch).await;
            shows(&mut desk, card, name, Some(branch), 1).await;
            let n = press(&mut desk, card, verb).await;
            undone(&mut desk, n).await;
            shows(&mut desk, card, name, None, 0).await;
        }
    }
    desk.server.stop().await;
}

/// The declared label of each text names the current person.
#[tokio::test]
async fn a_page_with_values_for_the_current_person_opens_on_a_branch() {
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let app = desk.install(&PRIVATE.replace("NAME", "private")).await;
    desk.add(&app).await;
    let branch = desk.branch().await;
    let page = desk.on_branch(&app, branch).await;
    assert!(matches!(page, ServerMessage::First(_)), "{page:?}");
    press_on_branch(&mut desk, app.address, "add", branch).await;
    shows(&mut desk, app.address, "count", Some(branch), 2).await;
    shows(&mut desk, app.address, "count", None, 1).await;
    assert!(gets(&mut desk, app.address, "texts", Some(branch), "private").await);
    // A branch gives another owner what the main line gives.
    joined(&mut desk).await;
    let branch = desk.branch().await;
    let main = gets(&mut desk, app.address, "texts", None, "private").await;
    let shown = gets(&mut desk, app.address, "texts", Some(branch), "private").await;
    assert_eq!(shown, main);
    desk.server.stop().await;
}

/// Continues as a second owner.
pub(super) async fn joined(desk: &mut Desk) {
    let n = desk.next();
    let grant = SpaceVerb::Grant(person(2), Role::Owner);
    commit(&mut desk.owner, desk.space, n, grant).await;
    desk.owner = desk.server.connect(2).await;
}

/// A text that another owner may not read withholds only itself, as on main.
#[tokio::test]
async fn a_text_for_somebody_else_leaves_the_rest_of_a_branch() {
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let source = RESERVED.replace("READER", &did(&id(1)));
    let app = desk.install(&source.replace("NAME", "reserved")).await;
    desk.add(&app).await;
    for reads in [true, false] {
        if !reads {
            joined(&mut desk).await;
        }
        let branch = desk.branch().await;
        let mut opened = Vec::new();
        for branch in [None, Some(branch)] {
            let at = app.address;
            shows(&mut desk, at, "count", branch, 1).await;
            assert!(gets(&mut desk, at, "opens", branch, "for everybody").await);
            let private = gets(&mut desk, at, "text", branch, "for one person").await;
            assert_eq!(private, reads, "{branch:?}");
            let page = read(&mut desk.owner, at, app.page, vec![], branch).await;
            opened.push(matches!(page, ServerMessage::First(_)));
        }
        assert_eq!(opened[0], opened[1]);
    }
    desk.server.stop().await;
}
