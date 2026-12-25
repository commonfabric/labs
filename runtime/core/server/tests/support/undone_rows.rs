//! LIFE-100. An undo and a branch write the rows of an instance under the
//! declarations of the version that the instance runs.

use super::{
    cross_space_verbs::{described, holds},
    part_lookups,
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

/// `look` stores what a press sees: the rows of the space, the person's own number and the
/// members.
const LOOK: &str = r#"
import {pattern,handler,members,UI,type PatternState,type Default,type PerUser} from "@commonfabric/pattern-language";
type Seen = {items:number; mine:number; people:number};
type State = {
    items:Default<{title:string}[],[]>; mine:PerUser<Default<number,0>>; seen:Default<Seen[],[]>
};
const add = handler<void,State>((_,s)=>{s.items.push({title:"noted"});});
const mark = handler<void,State>((_,s)=>{s.mine = s.mine + 1;});
const look = handler<void,State>((_,s)=>{
    s.seen.push({items:s.items.length, mine:s.mine, people:members().length});
});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), mark:mark(s), look:look(s), count:s.items.length, mine:s.mine,
    items:s.seen.map(r=>r.items), marks:s.seen.map(r=>r.mine), people:s.seen.map(r=>r.people),
    [UI]:<p>{s.items.length}</p>
}));
"#;

/// Only the creator of the instance may write `kept`.
const KEEP: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type Cfc,type CurrentPrincipal} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; kept:Cfc<Default<string,"">,{ownerPrincipal:CurrentPrincipal}>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"noted"});});
const keep = handler<void,State>((_,s)=>{s.kept = "for the creator";});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, kept:s.kept,
    [UI]:<p>{s.items.length}<button onClick={keep(s)}>Keep</button></p>
}));
"#;

/// The root of the space offers no `absent`.
const LOOKUP: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; found?:Wish<string,"space","absent">};
const add = handler<void,State>((_,s)=>{s.items.push({title:s.found===undefined ? "nothing" : s.found});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, titles:s.items.map(i=>i.title), [UI]:<p>{s.items.length}</p>
}));
"#;

/// Returns the instances that a page created, in the order of their creation.
/// `installed` are all others.
fn cards(desk: &Desk, installed: &[&App]) -> Vec<Space> {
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
async fn gets(desk: &mut Desk, target: Space, name: &str, branch: Option<u64>, text: &str) -> bool {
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

async fn press(desk: &mut Desk, target: Space, verb: &str) -> u8 {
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
    merge(&mut desk, branch, 1).await;
    shows(&mut desk, page, "count", None, 2).await;
    desk.server.stop().await;
}

/// Merges a branch of which every event commits.
async fn merge(desk: &mut Desk, branch: u64, events: usize) {
    let n = desk.next();
    let id = one(branch.to_le_bytes());
    let merge = event(desk.space, n, SpaceVerbId::Merge, id, None);
    let merge = invoke(&mut desk.owner, merge).await;
    assert_merge(result(&merge), &vec![None; events]);
}

/// The numbers below ten that the rows of an export hold, and how many rows it has.
async fn numbers(
    desk: &mut Desk,
    target: Space,
    name: &str,
    branch: Option<u64>,
) -> (Vec<u8>, usize) {
    let view = exported(desk, target, name).await.unwrap();
    let read = rows(&mut desk.owner, target, view, branch).await;
    let held = |n: &u8| contains_value(&read, Value::Number(f64::from(*n).to_bits()));
    ((0..10).filter(held).collect(), ids(&read).len())
}

/// The rows of the root page belong to the people who made them. A person's own number and the
/// list of the members also count for the second run.
#[tokio::test]
async fn a_merge_reads_what_the_press_on_a_root_page_read() {
    let (mut desk, root) = Desk::rooted(LOOK).await;
    let page = root.address;
    joined(&mut desk).await;
    press(&mut desk, page, "add").await;
    desk.owner = desk.server.connect(1).await;
    for verb in ["add", "mark", "look"] {
        press(&mut desk, page, verb).await;
    }
    assert_eq!(numbers(&mut desk, page, "items", None).await, (vec![2], 1));
    let (people, _) = numbers(&mut desk, page, "people", None).await;
    assert!(people.len() == 1 && people[0] > 1, "{people:?}");

    let branch = desk.branch().await;
    for verb in ["add", "mark", "look"] {
        press_on_branch(&mut desk, page, verb, branch).await;
    }
    for at in [Some(branch), None] {
        if at.is_none() {
            merge(&mut desk, branch, 3).await;
        }
        shows(&mut desk, page, "count", at, 3).await;
        shows(&mut desk, page, "mine", at, 2).await;
        let mut seen = async |name| numbers(&mut desk, page, name, at).await;
        assert_eq!(seen("items").await, (vec![2, 3], 2), "{at:?}");
        assert_eq!(seen("marks").await, (vec![1, 2], 2), "{at:?}");
        assert_eq!(seen("people").await, (people.clone(), 2), "{at:?}");
    }
    desk.server.stop().await;
}

/// A field for the creator alone is written by a press in the page, not by an export.
#[tokio::test]
async fn a_merge_knows_the_creator_of_an_instance() {
    let (mut desk, root) = Desk::rooted(KEEP).await;
    let app = desk.install(KEEP).await;
    for app in [&root, &app] {
        let branch = desk.branch().await;
        let url = format!("ws://{}/ws", desk.server.addr);
        let mut tab = socket::authenticate_url(url, 1).await;
        let (space, instance) = app.address;
        let open = ClientMessage::decode(&subscription(space, instance, app.page)).unwrap();
        let first = exchange(&mut tab, open.encode_scoped(Some(branch)).unwrap()).await;
        let first = ServerMessage::decode(&first).unwrap();
        assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
        let mut keep = event(
            app.address,
            desk.next(),
            SpaceVerbId::Leave,
            vec![0; 4],
            None,
        );
        keep.handler = app.lock.handlers.active["entry#keep"];
        keep.plan = Some(app.plan.0);
        keep.session_values = vec![0; 4];
        let keep = ClientMessage::Event(keep).encode_scoped(Some(branch));
        let reply = exchange(&mut tab, keep.unwrap()).await;
        let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
        assert!(
            matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
            "{reply:?}"
        );
        merge(&mut desk, branch, 1).await;
        assert!(gets(&mut desk, app.address, "kept", None, "for the creator").await);
    }
    desk.server.stop().await;
}

/// Saves the second version of a pattern, which can declare more than the first one.
async fn save_next(desk: &mut Desk, app: &App, source: String, branch: Option<u64>) -> SaveResult {
    let save = SourceMessage::SavePattern {
        request_id: 4,
        space: desk.space.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source)].into(),
            lock: Some(app.lock.to_json().unwrap().into_bytes()),
        },
    };
    let mut options = options(desk.next(), Condition::ExpectedRevision(1));
    options.branch = branch;
    save_message(&mut desk.owner, save, options).await.0
}

/// The installation of a root page describes its plan on the main line. A version that is
/// saved on the branch has a field that this plan does not have.
#[tokio::test]
async fn an_event_writes_a_field_that_a_save_on_its_branch_added() {
    let first = LOOK
        .replace("type State = {", "type State = {before:Default<number,0>;")
        .replace("add:add(s),", "add:add(s), before:s.before,");
    let (mut desk, root) = Desk::rooted(&first).await;
    let source = first
        .replace("type State = {", "type State = {level:Default<number,0>;")
        .replace(
            "export const Page",
            "const raise = handler<void,State>((_,s)=>{s.level = s.level + 7;});\nexport const Page",
        )
        .replace("add:add(s),", "add:add(s), raise:raise(s), level:s.level,");
    let branch = desk.branch().await;
    let saved = save_next(&mut desk, &root, source, Some(branch)).await;
    let SaveResult::Accepted {
        plan_hash, lock, ..
    } = saved
    else {
        panic!("{saved:?}")
    };
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let mut raise = unit_event(&mut desk.owner, root.address, "add", desk.events + 1).await;
    desk.next();
    raise.handler = lock.exports.active["verb:entry#Page.raise"];
    raise.plan = Some(plan_hash);
    let raise = ClientMessage::Event(raise).encode_scoped(Some(branch));
    let reply = exchange(&mut desk.owner, raise.unwrap()).await;
    let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
    assert_eq!(result(&reply), &Value::Unit);
    let level = lock.views.active["entry#Page.level"];
    for at in [Some(branch), None] {
        if at.is_none() {
            merge(&mut desk, branch, 2).await;
        }
        let read = rows(&mut desk.owner, root.address, level, at).await;
        assert_value(&read, Value::Number(7f64.to_bits()));
    }
    desk.server.stop().await;
}

const GREET: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; title?:Wish<string,"home","title">};
const add = handler<void,State>((_,s)=>{s.items.push({title:s.title ?? "nobody"});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, titles:s.items.map(i=>i.title), [UI]:<p>{s.items.length}</p>
}));
"#;

/// Person 3 presses on a branch, and their Home offers no title. Person 2 merges it with a
/// session that reads for person 1, whose Home offers one.
#[tokio::test]
async fn a_merge_reads_nothing_that_only_the_merging_session_was_lent() {
    let dir = tempfile::tempdir().unwrap();
    // Each of two people has a Home and a profile beside the space.
    std::fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let (mut desk, _) = Desk::rooted_in(dir, &PAGE.replace("NAME", "root")).await;
    let app = desk.install(GREET).await;
    for owner in [2, 3] {
        let grant = SpaceVerb::Grant(person(owner), Role::Owner);
        let n = desk.next();
        commit(&mut desk.owner, desk.space, n, grant).await;
    }
    part_lookups::home(&desk.server, &mut desk.owner).await;
    let own = part_lookups::HOME.replace(" title:s.title,", "");
    desk.owner = desk.server.connect(3).await;
    let sources = [(3, own.as_str()), (13, part_lookups::PROFILE)];
    part_lookups::offer(&desk.server, 3, &mut desk.owner, sources).await;
    let branch = desk.branch().await;
    press_on_branch(&mut desk, app.address, "add", branch).await;

    let grant = observations::read_grant(1, false);
    let url = format!("ws://{}/ws", desk.server.addr);
    let kind = socket::browser();
    desk.owner = socket::open_with_reader(url, 2, kind, Some(&grant)).await.0;
    merge(&mut desk, branch, 1).await;
    assert!(gets(&mut desk, app.address, "titles", None, "nobody").await);
    assert!(!gets(&mut desk, app.address, "titles", None, "Ada").await);
    // The session's own press reads for person 1.
    press(&mut desk, app.address, "add").await;
    assert!(gets(&mut desk, app.address, "titles", None, "Ada").await);
    desk.server.stop().await;
}

/// The branch and the merge both find out that the root has no such export.
#[tokio::test]
async fn a_merge_resolves_a_lookup_that_finds_nothing() {
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let app = desk.install(LOOKUP).await;
    let branch = desk.branch().await;
    press_on_branch(&mut desk, app.address, "add", branch).await;
    merge(&mut desk, branch, 1).await;
    assert!(gets(&mut desk, app.address, "titles", None, "nothing").await);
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
            merge(&mut desk, branch, 1).await;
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
    let saved = save_next(&mut desk, &app, updated, None).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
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
async fn joined(desk: &mut Desk) {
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
