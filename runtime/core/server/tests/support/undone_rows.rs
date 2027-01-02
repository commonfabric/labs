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
pub(super) async fn shows(
    desk: &mut Desk,
    target: Space,
    name: &str,
    branch: Option<u64>,
    number: u32,
) {
    let view = exported(desk, target, name).await.unwrap();
    let read = rows(&mut desk.owner, target, view, branch).await;
    assert_value(&read, Value::Number(f64::from(number).to_bits()));
}

pub(super) async fn press(desk: &mut Desk, target: Space, verb: &str) -> u8 {
    let n = desk.next();
    invoke_unit(&mut desk.owner, target, verb, n).await;
    n
}

pub(super) async fn press_on_branch(desk: &mut Desk, target: Space, verb: &str, branch: u64) {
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

/// Merges a branch of which every event commits.
pub(super) async fn merge(desk: &mut Desk, branch: u64, events: usize) {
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
        granted(&mut desk, owner, Role::Owner).await;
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

/// A branch keeps the refusal for a retry and creates no instance.
#[tokio::test]
async fn a_branch_reports_instance_creation_as_unsupported() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let app = desk.install(&MAKER.replace("NAME", "maker")).await;
    let branch = desk.branch().await;
    let n = desk.next();
    let add = unit_event(&mut desk.owner, app.address, "add", n).await;
    for _ in 0..2 {
        let reply = answered(&mut desk, &add, branch).await;
        assert_eq!(
            refused(&reply),
            ReasonClass::Unsupported(Unsupported::Branch)
        );
    }
    assert!(cards(&desk, &[&root, &app]).is_empty());
    shows(&mut desk, app.address, "count", Some(branch), 0).await;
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

/// Sends an event to a branch and returns the answer.
pub(super) async fn answered(desk: &mut Desk, event: &EventMessage, branch: u64) -> FrameMessage {
    let event = ClientMessage::Event(event.clone()).encode_scoped(Some(branch));
    let reply = exchange(&mut desk.owner, event.unwrap()).await;
    FrameMessage::decode_batch(&reply).unwrap().0
}

/// The class of the reason why an event was refused.
fn refused(reply: &FrameMessage) -> ReasonClass {
    let Outcome::Refused { reason } = &reply.outcomes[0].kind else {
        panic!("{reply:?}")
    };
    reason.class()
}

pub(super) const OTHER: u8 = 2;

pub(super) async fn counted(desk: &mut Desk, app: &App, branch: Option<u64>, count: u32) {
    let read = rows(&mut desk.owner, app.address, app.count, branch).await;
    assert_value(&read, Value::Number(f64::from(count).to_bits()));
}

/// Another owner's event on the main line succeeds, and the server still shows it after a
/// restart.
async fn goes_on(mut desk: Desk, app: &App, count: u32) -> Desk {
    let mut other = desk.server.connect(OTHER).await;
    let n = desk.next();
    invoke_unit(&mut other, app.address, "add", n).await;
    drop(other);
    counted(&mut desk, app, None, count).await;
    let mut desk = desk.restart().await;
    counted(&mut desk, app, None, count).await;
    desk
}

pub(super) async fn granted(desk: &mut Desk, to: u8, role: Role) {
    let n = desk.next();
    commit(
        &mut desk.owner,
        desk.space,
        n,
        SpaceVerb::Grant(person(to), role),
    )
    .await;
}

pub(super) type Version = ([u8; 32], commonfabric_core_compiler::PlanLock);

/// Saves the second version of a pattern on a branch.
pub(super) async fn save_on(desk: &mut Desk, app: &App, source: String, branch: u64) -> Version {
    save_after(desk, (1, &app.lock), source, branch).await
}

/// Saves a version on a branch that has the revision `before`.
pub(super) async fn save_after(
    desk: &mut Desk,
    before: (u64, &commonfabric_core_compiler::PlanLock),
    source: String,
    branch: u64,
) -> Version {
    let (revision, lock) = before;
    let save = SourceMessage::SavePattern {
        request_id: 4,
        space: desk.space.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source)].into(),
            lock: Some(lock.to_json().unwrap().into_bytes()),
        },
    };
    let mut options = options(desk.next(), Condition::ExpectedRevision(revision));
    options.branch = Some(branch);
    let (saved, _) = save_message(&mut desk.owner, save, options).await;
    let SaveResult::Accepted {
        plan_hash, lock, ..
    } = saved
    else {
        panic!("{saved:?}")
    };
    let lock = std::str::from_utf8(&lock).unwrap();
    let lock = commonfabric_core_compiler::PlanLock::parse(lock).unwrap();
    (plan_hash, lock)
}

/// An event for a verb of a version that only a branch has.
pub(super) async fn verb_of(
    desk: &mut Desk,
    app: &App,
    (plan, lock): &Version,
    verb: &str,
) -> EventMessage {
    let n = desk.next();
    let mut event = unit_event(&mut desk.owner, app.address, "add", n).await;
    event.handler = lock.exports.active[&format!("verb:entry#Page.{verb}")];
    event.plan = Some(*plan);
    event
}

/// A version that is saved on a branch declares a field that no version on the main line
/// has.
#[tokio::test]
async fn a_refused_field_of_a_branch_leaves_the_space_running() {
    let first = PAGE
        .replace("NAME", "root")
        .replace("type State = {", "type State = {before:Default<number,0>;")
        .replace("add:add(s),", "add:add(s), before:s.before,");
    let (mut desk, root) = Desk::rooted(&first).await;
    granted(&mut desk, OTHER, Role::Owner).await;
    let source = first
        .replace("type State = {", "type State = {level:Default<number,0>;")
        .replace(
            "export const Page",
            "const raise = handler<void,State>((_,s)=>{s.level = s.level + 7;});\nexport const Page",
        )
        .replace("add:add(s),", "add:add(s), raise:raise(s), level:s.level,");
    let branch = desk.branch().await;
    let version = save_on(&mut desk, &root, source, branch).await;
    let raise = verb_of(&mut desk, &root, &version, "raise").await;
    // A client sends an event again after each connection until it has an outcome.
    for _ in 0..2 {
        let reply = answered(&mut desk, &raise, branch).await;
        assert_eq!(refused(&reply), ReasonClass::Unavailable);
    }
    // The branch takes the next event, which writes what both versions have.
    let add = verb_of(&mut desk, &root, &version, "add").await;
    let reply = answered(&mut desk, &add, branch).await;
    assert_eq!(result(&reply), &Value::Unit);
    counted(&mut desk, &root, Some(branch), 1).await;
    let mut desk = goes_on(desk, &root, 1).await;
    counted(&mut desk, &root, Some(branch), 1).await;
    desk.server.stop().await;
}

const GUARDED: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession,type Confidential} from "@commonfabric/pattern-language";
type Reader = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"READER"}];
type State = {/*field*/before:Default<number,0>; items:Default<{text:Confidential<string,Reader>}[],[]>; draft:PerSession<Default<string,"kept">>};
const add = handler<void,State>((_,s)=>{s.items.push({text:"yes"});});
/*verbs*/
export const Page = pattern((s:PatternState<State>)=>({
    /*exports*/add:add(s), count:s.items.length, before:s.before, [UI]:<p>{s.items.length}{s.draft}</p>
}));
"#;

/// CALL-16. Whether the branch refuses the event depends on a text that the sender may
/// not read.
#[tokio::test]
async fn a_refusal_on_a_branch_does_not_tell_what_the_handler_read() {
    let first = GUARDED.replace("READER", &did(&id(1)));
    let (mut desk, _) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    let app = desk.install(&first).await;
    desk.add(&app).await;
    granted(&mut desk, OTHER, Role::Owner).await;
    desk.owner = desk.server.connect(OTHER).await;
    let branch = desk.branch().await;
    let verb = |name: &str, text: &str| {
        let handler = r#"const NAME = handler<void,State>((_,s)=>{if (s.items[0]?.text === "TEXT") s.level = 7;});"#;
        handler.replace("NAME", name).replace("TEXT", text)
    };
    let press = verb("press", "yes").replace("if (", r#"s.draft="pending"; if ("#);
    let verbs = [verb("writes", "yes"), verb("skips", "no"), press].concat();
    let source = first
        .replace(
            "/*field*/",
            "level:Confidential<Default<number,0>,Reader>; ",
        )
        .replace("/*verbs*/", &verbs)
        .replace("</p>", "<button onClick={press(s)}>Press</button></p>")
        .replace("/*exports*/", "writes:writes(s), skips:skips(s), ");
    let version = save_on(&mut desk, &app, source.clone(), branch).await;
    let mut answers = Vec::new();
    for name in ["writes", "skips"] {
        let event = verb_of(&mut desk, &app, &version, name).await;
        for _ in 0..2 {
            let reply = answered(&mut desk, &event, branch).await;
            // The reply states each answer twice, with the event that it belongs to.
            for answer in [&reply.replies, &reply.outcomes] {
                let Outcome::Receipt(answer) = &answer[0].kind else {
                    panic!("{name}: {reply:?}")
                };
                let mut answer = answer.clone();
                assert_eq!(answer.event.take(), Some(event.client_event_id.clone()));
                assert_eq!(answer.disposition, Disposition::Undisclosed, "{name}");
                answers.push(answer);
            }
        }
    }
    for answer in &answers[1..] {
        assert_eq!(*answer, answers[0]);
    }
    // A refusal with an undisclosed outcome leaves the tab's draft alone.
    let mut tab = desk.tab(OTHER).await;
    let view = version.1.views.active["entry#Page.[UI]"];
    let request = subscription(app.address.0, app.address.1, view);
    let ClientMessage::Subscribe(mut sub) = ClientMessage::decode(&request).unwrap() else {
        unreachable!()
    };
    for id in [1, 2] {
        sub.sub_id = id;
        let open = ClientMessage::Subscribe(sub.clone()).encode_scoped(Some(branch));
        let reply = exchange(&mut tab, open.unwrap()).await;
        let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
            panic!("Expected the page on the branch")
        };
        assert!(holds(&first.rows, "kept"));
        assert!(!holds(&first.rows, "pending"));
        if id == 1 {
            let mut click = event(
                app.address,
                desk.next(),
                SpaceVerbId::Leave,
                vec![0; 4],
                None,
            );
            click.plan = Some(version.0);
            click.handler = version.1.handlers.active["entry#press"];
            let send = ClientMessage::Event(click).encode_scoped(Some(branch));
            let reply = exchange(&mut tab, send.unwrap()).await;
            let frame = FrameMessage::decode_batch(&reply).unwrap().0;
            let Outcome::Receipt(answer) = &frame.outcomes[0].kind else {
                panic!("{frame:?}")
            };
            assert_eq!(answer.disposition, Disposition::Undisclosed);
        }
    }
    drop(tab);
    // The person who may read the text sees that only one of them was refused.
    desk.owner = desk.server.connect(1).await;
    let branch = desk.branch().await;
    let version = save_on(&mut desk, &app, source, branch).await;
    let writes = verb_of(&mut desk, &app, &version, "writes").await;
    let reply = answered(&mut desk, &writes, branch).await;
    assert_eq!(refused(&reply), ReasonClass::Unavailable);
    let skips = verb_of(&mut desk, &app, &version, "skips").await;
    let reply = answered(&mut desk, &skips, branch).await;
    assert_eq!(result(&reply), &Value::Unit);
    desk.server.stop().await;
}

/// The person who made the branch is no longer an owner.
#[tokio::test]
async fn an_event_of_a_former_owner_on_a_branch_leaves_the_space_running() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    granted(&mut desk, OTHER, Role::Owner).await;
    for (n, role) in [Role::Writer, Role::Reader].into_iter().enumerate() {
        granted(&mut desk, 3, Role::Owner).await;
        desk.owner = desk.server.connect(3).await;
        let branch = desk.branch().await;
        desk.owner = desk.server.connect(1).await;
        granted(&mut desk, 3, role).await;
        desk.owner = desk.server.connect(3).await;
        let nonce = desk.next();
        let add = unit_event(&mut desk.owner, root.address, "add", nonce).await;
        let reply = answered(&mut desk, &add, branch).await;
        assert_eq!(refused(&reply), ReasonClass::NotFound);
        desk = goes_on(desk, &root, n as u32 + 1).await;
        desk.owner = desk.server.connect(1).await;
    }
    desk.server.stop().await;
}

/// STORE-83. The refusal is an entry of the branch, so a resend gets it again. The merge
/// runs the event once more (LIFE-23), and here it fits.
#[tokio::test]
async fn a_branch_refuses_an_event_that_needs_too_many_pages() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root")).await;
    granted(&mut desk, OTHER, Role::Owner).await;
    let branch = desk.branch().await;
    // Only the first event is too large.
    let entry = "INSERT ON meta WHEN NEW.k LIKE 'branch/%'
        AND instr(NEW.v, CAST('Committed' AS BLOB))
        AND NOT EXISTS (SELECT 1 FROM meta WHERE k LIKE 'branch/%'
            AND instr(v, CAST('Refused' AS BLOB)))";
    desk.server.stop().await;
    instance_bindings::limit_commits(desk.dir.path(), desk.space, &[entry]);
    desk.server = Server::start(desk.dir.path(), 99).await;
    desk.owner = desk.server.connect(1).await;
    let n = desk.next();
    let add = unit_event(&mut desk.owner, root.address, "add", n).await;
    for _ in 0..2 {
        let reply = answered(&mut desk, &add, branch).await;
        assert_eq!(refused(&reply), ReasonClass::Budget);
    }
    counted(&mut desk, &root, Some(branch), 0).await;
    press_on_branch(&mut desk, root.address, "add", branch).await;
    counted(&mut desk, &root, Some(branch), 1).await;
    let mut desk = goes_on(desk, &root, 1).await;
    counted(&mut desk, &root, Some(branch), 1).await;
    let merge = one(branch.to_le_bytes());
    let merge = event(desk.space, desk.next(), SpaceVerbId::Merge, merge, None);
    let merged = invoke(&mut desk.owner, merge).await;
    crate::assert_merge(result(&merged), &[None, None]);
    counted(&mut desk, &root, None, 3).await;
    desk.server.stop().await;
}
