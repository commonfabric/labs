//! What a space still serves when this build refuses one of its plans.

use super::{
    instance_bindings::{instance, pattern, text},
    part_lookups::call,
    *,
};
use commonfabric_core_abi::{administration, resolve};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::{PlanHash, UNREADABLE};
use commonfabric_core_protocol::argument::Argument;
use commonfabric_core_protocol::outcome_query::installation_target;
use commonfabric_core_verify::{REFUSED, UNDECLARED};

// The session field makes the engine evaluate the page. Without one, an index
// serves a list this short.
pub(super) const PAGE: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"added"});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, [UI]:<p>NAME {s.items.length}{s.draft}</p>
}));
"#;

/// The same page, with a search for texts that a function makes, and with rows
/// that no search reads.
const SEARCH: &str = r#"
import {pattern,handler,searchText,UI,type PatternState,type Default,type PerSession} from "@commonfabric/pattern-language";
type Titles = Default<{title:string}[],[]>;
type State = {items:Titles; notes:Titles; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"added"});});
const note = handler<void,State>((_,s)=>{s.notes.push({title:"noted"});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), note:note(s), count:s.items.length, notes:s.notes.length,
    hits:searchText(s.items.map(i=>({text:`one ${i.title}`})),"added",{fields:r=>[r.text]})
        .map(hit=>hit.row.text),
    [UI]:<p>NAME {s.items.length}{s.draft}</p>
}));
"#;

/// The same page, with a part that is a plan of its own.
pub(super) const PARENT: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"added"});});
const Total = pattern((s:PatternState<{total:number}>)=>({[UI]:<b>{s.total}</b>}));
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, [UI]:<p>NAME <Total total={s.items.length}/>{s.draft}</p>
}));
"#;

/// An instance with its plan and the identifiers of its views.
pub(super) struct App {
    pub(super) address: Space,
    pub(super) lock: PlanLock,
    pub(super) plan: PlanHash,
    pub(super) count: u32,
    pub(super) page: u32,
}

impl App {
    pub(super) async fn new(socket: &mut Socket, address: Space, lock: PlanLock) -> Self {
        let verb = unit_event(socket, address, "add", 0).await;
        Self {
            address,
            plan: PlanHash(verb.plan.unwrap()),
            count: lock.views.active["entry#Page.count"],
            page: lock.views.active["entry#Page.[UI]"],
            lock,
        }
    }
}

/// An owner at work in one space, across restarts of its server.
pub(super) struct Desk {
    pub(super) dir: tempfile::TempDir,
    pub(super) server: Server,
    pub(super) owner: Socket,
    pub(super) space: Space,
    pub(super) events: u8,
}

impl Desk {
    /// Opens a space whose root runs `source`.
    pub(super) async fn rooted(source: &str) -> (Self, App) {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let modules = [("main.tsx", source)];
        let (frame, lock, space) = install_instance(
            &server,
            10,
            "main.tsx",
            &modules,
            |_| Default::default(),
            true,
        )
        .await;
        let Value::Bytes(root) = result(&frame) else {
            panic!("{frame:?}")
        };
        let mut owner = server.connect(1).await;
        let address = (space.0, root.as_slice().try_into().unwrap());
        let root = App::new(&mut owner, address, lock).await;
        let desk = Self {
            dir,
            server,
            owner,
            space,
            events: 20,
        };
        (desk, root)
    }

    pub(super) fn next(&mut self) -> u8 {
        self.events += 1;
        self.events
    }

    pub(super) async fn install(&mut self, source: &str) -> App {
        let n = self.next();
        let lock = pattern(&mut self.owner, self.space, source, n).await;
        let n = self.next();
        let address = instance(&mut self.owner, self.space, &lock, n, &[]).await;
        App::new(&mut self.owner, address, lock).await
    }

    fn file(&self) -> std::path::PathBuf {
        sharded_path(&self.dir.path().join("directory/data"), self.space.0).join("space.sqlite")
    }

    pub(super) fn database(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.file()).unwrap()
    }

    pub(super) async fn restart(self) -> Self {
        self.restart_after(|_| ()).await
    }

    /// Restarts the server after `change` of its files.
    pub(super) async fn restart_after(self, change: impl FnOnce(&Path)) -> Self {
        drop(self.owner);
        self.server.stop().await;
        change(self.dir.path());
        let server = Server::start(self.dir.path(), 99).await;
        let owner = server.connect(1).await;
        Self {
            server,
            owner,
            ..self
        }
    }

    /// Restarts the server with a build that refuses `plan`.
    pub(super) async fn stricter(self, plan: PlanHash) -> Self {
        REFUSED.lock().unwrap().insert(plan);
        self.restart().await
    }

    /// Restarts the server with a build that accepts `plan` again.
    pub(super) async fn repaired(self, plan: PlanHash) -> Self {
        REFUSED.lock().unwrap().remove(&plan);
        self.restart().await
    }

    pub(super) async fn add(&mut self, app: &App) {
        let n = self.next();
        invoke_unit(&mut self.owner, app.address, "add", n).await;
    }

    pub(super) async fn outcome(&mut self, event: &EventMessage) -> Outcome {
        let mut reply = invoke(&mut self.owner, event.clone()).await;
        reply.outcomes.remove(0).kind
    }

    fn address(&self, app: &App, tokens: &[&str]) -> String {
        use commonfabric_core_address::{Address, Entity, parse_strict};
        let deployment = format!("cf://{}", self.server.addr);
        Address::new(
            parse_strict(&deployment).unwrap().authority().clone(),
            Some(did(&app.address.0)),
            Some(Entity::Row(app.address.1)),
            tokens.iter().map(|&token| token.into()).collect(),
        )
        .unwrap()
        .to_string()
    }

    pub(super) async fn tab(&self, person: u8) -> Socket {
        socket::authenticate_url(format!("ws://{}/ws", self.server.addr), person).await
    }

    /// Opens the page of an instance in a new browser.
    pub(super) async fn page(&self, app: &App) -> (Socket, ServerMessage) {
        let mut tab = self.tab(1).await;
        let (space, instance) = app.address;
        let reply = exchange(&mut tab, subscription(space, instance, app.page)).await;
        (tab, ServerMessage::decode(&reply).unwrap())
    }

    /// Checks the number that a new page shows and a call reads, and that the
    /// page follows a write.
    pub(super) async fn works(&mut self, app: &App, number: u32) {
        let shown = |n: u32| Value::Number(f64::from(n).to_bits());
        let (mut tab, reply) = self.page(app).await;
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
        let read = rows(&mut self.owner, app.address, app.count, None).await;
        assert_value(&read, shown(number));
        self.add(app).await;
        let update = ServerMessage::decode(&receive(&mut tab).await).unwrap();
        assert!(
            matches!(&update, ServerMessage::Frame(frame) if !frame.deltas.is_empty()),
            "{update:?}"
        );
        let read = rows(&mut self.owner, app.address, app.count, None).await;
        assert_value(&read, shown(number + 1));
    }

    /// Checks that the members of the space learn that an instance is
    /// unavailable, and that a stranger gets the answers for an instance that
    /// does not exist.
    pub(super) async fn withheld(&mut self, app: &App) {
        let (space, instance) = app.address;
        let describe = |instance| {
            let request_id = 5;
            let describe = Describe {
                space,
                instance,
                request_id,
            };
            describe.encode().unwrap()
        };
        let page = |instance| subscription(space, instance, app.page);
        for person in [1, 2, 3] {
            let mut tab = self.tab(person).await;
            for request in [page(instance), describe(instance)] {
                let reply = exchange(&mut tab, request).await;
                let reply = ServerMessage::decode(&reply);
                let unavailable = matches!(
                    &reply,
                    Ok(ServerMessage::Refusal(refusal)) if refusal.reason == Refusal::Unavailable
                );
                assert_eq!(unavailable, person != 3, "{person}: {reply:?}");
            }
        }
        for request in [&page, &describe] as [&dyn Fn([u8; 32]) -> Vec<u8>; 2] {
            let mut replies = Vec::new();
            for asked in [instance, [9; 32]] {
                let mut stranger = self.tab(3).await;
                let reply = exchange(&mut stranger, request(asked)).await;
                replies.push(format!("{:?}", ServerMessage::decode(&reply)));
            }
            assert_eq!(replies[0], replies[1]);
        }
    }

    /// Makes a branch that starts at the last batch.
    pub(super) async fn branch(&mut self) -> u64 {
        let read = commonfabric_core_store::binding::ParkedRead::open(self.file()).unwrap();
        let at = one(read.head().batch.to_le_bytes());
        let n = self.next();
        let fork = event(self.space, n, SpaceVerbId::Branch, at, None);
        let frame = invoke(&mut self.owner, fork).await;
        let Value::Bytes(branch) = result(&frame) else {
            panic!("{frame:?}")
        };
        u64::from_le_bytes(branch.as_slice().try_into().unwrap())
    }

    /// Opens the page of an instance on a branch.
    pub(super) async fn on_branch(&mut self, app: &App, branch: u64) -> ServerMessage {
        read(&mut self.owner, app.address, app.page, vec![], Some(branch)).await
    }

    /// Undoes event `n` of the owner.
    pub(super) async fn undo(&mut self, n: u8) -> Outcome {
        let undo = event(
            self.space,
            self.next(),
            SpaceVerbId::Undo,
            one([n; 32]),
            None,
        );
        self.outcome(&undo).await
    }
}

/// The index of the search can follow the rows only by running the plan.
#[tokio::test]
async fn an_undo_waits_for_a_plan_whose_functions_fill_an_index() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root z")).await;
    let app = desk.install(&SEARCH.replace("NAME", "neighbor z")).await;
    desk.works(&app, 0).await;
    let last = desk.events;
    let noted = desk.next();
    invoke_unit(&mut desk.owner, app.address, "note", noted).await;
    desk = desk.stricter(app.plan).await;
    // No index needs the rows of this event.
    let outcome = desk.undo(noted).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    let outcome = desk.undo(last).await;
    assert!(
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::Unavailable),
        "{outcome:?}"
    );
    desk.withheld(&app).await;
    desk.works(&root, 0).await;

    desk = desk.repaired(app.plan).await;
    desk.works(&app, 1).await;
    let outcome = desk.undo(last).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    desk.works(&app, 1).await;
    desk.server.stop().await;
}

#[tokio::test]
async fn a_refused_plan_leaves_the_rest_of_its_space_usable() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root a")).await;
    let refused = desk.install(&PAGE.replace("NAME", "neighbor a")).await;
    desk.works(&root, 0).await;
    desk.works(&refused, 0).await;

    desk = desk.stricter(refused.plan).await;
    desk.withheld(&refused).await;
    desk.works(&root, 1).await;
    desk.withheld(&refused).await;

    desk = desk.repaired(refused.plan).await;
    desk.works(&refused, 1).await;
    desk.works(&root, 2).await;
    desk.server.stop().await;
}

#[tokio::test]
async fn a_refused_root_leaves_the_rest_of_its_space_usable() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root b")).await;
    let neighbor = desk.install(&PAGE.replace("NAME", "neighbor b")).await;
    desk.works(&root, 0).await;
    desk.works(&neighbor, 0).await;

    desk = desk.stricter(root.plan).await;
    desk.withheld(&root).await;
    desk.works(&neighbor, 1).await;
    desk.withheld(&root).await;

    desk = desk.repaired(root.plan).await;
    desk.works(&root, 1).await;
    desk.works(&neighbor, 2).await;
    desk.server.stop().await;
}

/// Returns the hash of the one plan that the plan of `app` links.
pub(super) fn linked(desk: &Desk, app: &App) -> PlanHash {
    linked_by(&desk.database(), app.plan)
}

/// Returns the hash of the one plan that `plan` links.
pub(super) fn linked_by(database: &rusqlite::Connection, plan: PlanHash) -> PlanHash {
    use commonfabric_core_ir::plan::{SubPlanTarget, decode_executable};

    let bytes: Vec<u8> = database
        .query_row(
            "SELECT executable FROM plans WHERE hash = ?",
            [plan.0],
            |row| row.get(0),
        )
        .unwrap();
    let plan = decode_executable(&bytes).unwrap();
    let targets: Vec<_> = plan
        .sub_plans
        .values()
        .filter_map(|sub| match sub.target {
            SubPlanTarget::Plan { hash } => Some(hash),
            SubPlanTarget::Reference { .. } => None,
        })
        .collect();
    let [target] = targets[..] else {
        panic!("{targets:?}")
    };
    target
}

#[tokio::test]
async fn a_refused_import_withholds_only_the_plans_that_link_it() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root c")).await;
    let parent = desk.install(&PARENT.replace("NAME", "parent c")).await;
    let sibling = desk.install(&PARENT.replace("NAME", "sibling c")).await;
    for app in [&root, &parent, &sibling] {
        desk.works(app, 0).await;
    }
    let import = linked(&desk, &parent);
    assert_ne!(import, linked(&desk, &sibling));

    desk = desk.stricter(import).await;
    desk.withheld(&parent).await;
    desk.works(&root, 1).await;
    desk.works(&sibling, 1).await;
    desk.withheld(&parent).await;

    desk = desk.repaired(import).await;
    desk.works(&parent, 1).await;
    desk.server.stop().await;
}

/// Saves `source` as the second version of `app`. Returns the server's answer
/// and the reason of a refusal.
pub(super) async fn replace(
    desk: &mut Desk,
    app: &App,
    source: &str,
) -> (SaveResult, Option<String>) {
    replace_on(desk, app, source, None).await
}

async fn replace_on(
    desk: &mut Desk,
    app: &App,
    source: &str,
    branch: Option<u64>,
) -> (SaveResult, Option<String>) {
    let lock = app.lock.to_json().unwrap().into_bytes();
    let mut options = options(desk.next(), Condition::ExpectedRevision(1));
    options.branch = branch;
    let (saved, options) = save(&mut desk.owner, desk.space, source, Some(lock), options).await;
    (saved, options.report.and_then(|report| report.refusal))
}

#[tokio::test]
async fn a_new_version_replaces_a_refused_plan() {
    let source = PAGE.replace("NAME", "neighbor d");
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root d")).await;
    let refused = desk.install(&source).await;
    desk.works(&refused, 0).await;

    desk = desk.stricter(refused.plan).await;
    desk.works(&root, 0).await;
    desk.withheld(&refused).await;
    let source = source.replace("neighbor d", "neighbor d, corrected");
    // The declarations of the old plan must pass for the comparison.
    UNDECLARED.lock().unwrap().insert(refused.plan);
    let saved = replace(&mut desk, &refused, &source).await;
    assert_unavailable(&saved);
    UNDECLARED.lock().unwrap().remove(&refused.plan);
    desk.works(&root, 1).await;
    let saved = replace(&mut desk, &refused, &source).await;
    assert!(matches!(saved.0, SaveResult::Accepted { .. }), "{saved:?}");
    desk.works(&refused, 1).await;
    desk.works(&root, 2).await;
    desk.server.stop().await;
}

/// Checks that a save was refused because the server cannot compare the plans.
fn assert_unavailable(saved: &(SaveResult, Option<String>)) {
    assert!(
        matches!(saved, (SaveResult::Refused, Some(reason)) if reason == "unavailable"),
        "{saved:?}"
    );
}

const SHOWS_ANOTHER: &str = r#"
import {pattern,handler,isUnavailable,UI,type PatternState,type Default,type InstanceRef} from "@commonfabric/pattern-language";
type State = {other:InstanceRef<{count:number}>; copied:Default<number,7>};
const copy = handler<void,State>((_,s)=>{s.copied = s.other.count ?? 9;});
export const Page = pattern((s:PatternState<State>)=>({
    copy:copy(s), copied:s.copied,
    [UI]:<p>{isUnavailable(s.other.count) ? "gone" : `${s.other.count}`}</p>
}));
"#;

#[tokio::test]
async fn a_page_that_shows_a_refused_instance_keeps_its_own_state() {
    let number = |n: u32| Value::Number(f64::from(n).to_bits());
    let (mut desk, _root) = Desk::rooted(&PAGE.replace("NAME", "root e")).await;
    let shown = desk.install(&PAGE.replace("NAME", "neighbor e")).await;
    desk.works(&shown, 0).await;
    let n = desk.next();
    let lock = pattern(&mut desk.owner, desk.space, SHOWS_ANOTHER, n).await;
    let n = desk.next();
    let other = [("other", Value::Ref(shown.address.1))];
    let page = instance(&mut desk.owner, desk.space, &lock, n, &other).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let copied = lock.views.active["entry#Page.copied"];
    assert_value(&rows(&mut desk.owner, page, view, None).await, text("1"));

    desk = desk.stricter(shown.plan).await;
    desk.withheld(&shown).await;
    let first = rows(&mut desk.owner, page, view, None).await;
    assert_value(&first, text("gone"));
    let n = desk.next();
    let copy = unit_event(&mut desk.owner, page, "copy", n).await;
    // The handler gets the answer for an instance that was removed.
    let outcome = desk.outcome(&copy).await;
    assert!(
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::NotFound),
        "{outcome:?}"
    );
    let kept = rows(&mut desk.owner, page, copied, None).await;
    assert_value(&kept, number(7));

    desk = desk.repaired(shown.plan).await;
    assert_value(&rows(&mut desk.owner, page, view, None).await, text("1"));
    let n = desk.next();
    invoke_unit(&mut desk.owner, page, "copy", n).await;
    let kept = rows(&mut desk.owner, page, copied, None).await;
    assert_value(&kept, number(1));
    desk.server.stop().await;
}

/// A page that shows the instances it is given and has no text for one that is
/// unavailable.
const SHOWS_GIVEN: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type InstanceRef} from "@commonfabric/pattern-language";
type Shown = {it:InstanceRef<{count:number}>};
type State = {shown:Default<Shown[],[]>};
const show = handler<Shown,State>(({it},s)=>{s.shown.push({it});});
export const Page = pattern((s:PatternState<State>)=>({
    show:show(s), [UI]:<ul>{s.shown.map(row=><li>{row.it.count}</li>)}</ul>
}));
"#;

/// LIFE-98. The page is unavailable as long as the instance is, and its reader
/// can tell that from a page that does not exist. The instance is in the space
/// of the page, and then in another one.
#[tokio::test]
async fn a_page_without_a_text_for_a_refused_instance_is_unavailable() {
    let (mut desk, _root) = Desk::rooted(&PAGE.replace("NAME", "root k")).await;
    let near = desk.install(&PAGE.replace("NAME", "neighbor k")).await;
    let source = PAGE.replace("NAME", "elsewhere k");
    let modules = [("main.tsx", source.as_str())];
    let none = |_: &PlanLock| Default::default();
    let made = install_instance(&desk.server, 11, "main.tsx", &modules, none, true).await;
    let (frame, lock, space) = made;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let address = (space.0, root.as_slice().try_into().unwrap());
    let far = App::new(&mut desk.owner, address, lock).await;

    let n = desk.next();
    let lock = pattern(&mut desk.owner, desk.space, SHOWS_GIVEN, n).await;
    let view = lock.views.active["entry#Page.[UI]"];
    for shown in [&near, &far] {
        let n = desk.next();
        let (space, page) = instance(&mut desk.owner, desk.space, &lock, n, &[]).await;
        let (at, instance) = shown.address;
        let it = if at == space {
            Argument::Handle(instance)
        } else {
            Argument::ExternalInstance {
                space: at,
                instance,
            }
        };
        let n = desk.next();
        call(&mut desk.owner, (space, page), "show", n, vec![("it", it)]).await;
        for refused in [false, true, false] {
            if refused {
                desk = desk.stricter(shown.plan).await;
            } else {
                desk = desk.repaired(shown.plan).await;
            }
            let mut replies = vec![];
            for (person, page) in [(1, page), (3, page), (3, [9; 32])] {
                let mut tab = desk.tab(person).await;
                let reply = exchange(&mut tab, subscription(space, page, view)).await;
                replies.push(ServerMessage::decode(&reply).unwrap());
            }
            if refused {
                assert_shown_unavailable(&replies[0]);
            } else {
                assert!(matches!(replies[0], ServerMessage::First(_)), "{replies:?}");
            }
            assert_eq!(format!("{:?}", replies[1]), format!("{:?}", replies[2]));
        }
    }
    desk.server.stop().await;
}

/// CLIENT-41. The place of the refused instance stays empty.
#[tokio::test]
async fn a_page_that_draws_a_refused_instance_still_opens() {
    let source = SHOWS_ANOTHER.replace(
        "<p>{isUnavailable(s.other.count) ? \"gone\" : `${s.other.count}`}</p>",
        "<div><p>Drawn below</p>{s.other}</div>",
    );
    assert!(source.contains("{s.other}</div>"));
    let (mut desk, _root) = Desk::rooted(&PAGE.replace("NAME", "root i")).await;
    let shown = desk.install(&PAGE.replace("NAME", "neighbor i")).await;
    let n = desk.next();
    let lock = pattern(&mut desk.owner, desk.space, &source, n).await;
    let n = desk.next();
    let other = [("other", Value::Ref(shown.address.1))];
    let (space, page) = instance(&mut desk.owner, desk.space, &lock, n, &other).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let plan = shown.plan;
    for refused in [false, true, false] {
        if refused {
            desk = desk.stricter(plan).await;
            desk.withheld(&shown).await;
        } else {
            desk = desk.repaired(plan).await;
        }
        let mut tab = desk.tab(1).await;
        let reply = exchange(&mut tab, subscription(space, page, view)).await;
        let reply = ServerMessage::decode(&reply).unwrap();
        assert!(
            matches!(reply, ServerMessage::First(_)),
            "{refused} {reply:?}"
        );
    }
    desk.server.stop().await;
}

#[tokio::test]
async fn a_page_and_the_refused_instance_it_shows_can_both_be_replaced() {
    let source = PAGE.replace("NAME", "neighbor h");
    let (mut desk, _root) = Desk::rooted(&PAGE.replace("NAME", "root h")).await;
    let shown = desk.install(&source).await;
    desk.works(&shown, 0).await;
    let n = desk.next();
    let page_source = SHOWS_ANOTHER.replace("gone", "gone h");
    let lock = pattern(&mut desk.owner, desk.space, &page_source, n).await;
    let n = desk.next();
    let other = [("other", Value::Ref(shown.address.1))];
    let address = instance(&mut desk.owner, desk.space, &lock, n, &other).await;
    let page = App {
        address,
        plan: PlanHash(
            unit_event(&mut desk.owner, address, "copy", 0)
                .await
                .plan
                .unwrap(),
        ),
        count: lock.views.active["entry#Page.copied"],
        page: lock.views.active["entry#Page.[UI]"],
        lock,
    };

    // Each end is saved while this build refuses the plan of the other one.
    REFUSED.lock().unwrap().insert(page.plan);
    desk = desk.stricter(shown.plan).await;
    desk.withheld(&shown).await;
    desk.withheld(&page).await;
    let page_source = page_source.replace("gone h", "gone h, corrected");
    let source = source.replace("neighbor h", "neighbor h, corrected");
    for (app, source, text_shown) in [
        (&page, &page_source, "gone h, corrected"),
        (&shown, &source, "1"),
    ] {
        let saved = replace(&mut desk, app, source).await;
        assert!(matches!(saved.0, SaveResult::Accepted { .. }), "{saved:?}");
        let first = rows(&mut desk.owner, page.address, page.page, None).await;
        assert_value(&first, text(text_shown));
    }
    desk.server.stop().await;
}

#[tokio::test]
async fn plans_that_no_longer_decode_leave_the_rest_of_their_space_usable() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root f")).await;
    let old = desk.install(&PAGE.replace("NAME", "old f")).await;
    // The neighbor also asks the root for a value that it does not export.
    let with_wish = PAGE
        .replace("type PerSession}", "type PerSession,type Wish}")
        .replace("draft:", "alias?:Wish<string,\"space\",\"alias\">; draft:")
        .replace("title:\"added\"", "title:s.alias ?? \"added\"")
        .replace("NAME", "neighbor f {s.alias}");
    let neighbor = desk.install(&with_wish).await;
    let parent = desk.install(&PARENT.replace("NAME", "parent f")).await;
    let import = linked(&desk, &parent);
    for app in [&root, &neighbor, &parent, &old] {
        desk.works(app, 0).await;
    }
    let before = desk.events;

    let unreadable = [old.plan, root.plan, import];
    UNREADABLE.lock().unwrap().extend(unreadable);
    desk = desk.restart().await;
    desk.withheld(&old).await;
    desk.withheld(&root).await;
    desk.withheld(&parent).await;
    // The address of an export names the instance that is unavailable.
    for app in [&old, &root] {
        for person in [1, 3] {
            let mut tab = desk.tab(person).await;
            let found = lookup_address(&mut tab, desk.address(app, &["count"])).await;
            let named = matches!(found, Resolved::Found { entity, .. } if entity == app.address.1);
            assert_eq!(named, person == 1, "{found:?}");
            assert!(named || matches!(found, Resolved::NotFound), "{found:?}");
        }
    }
    // Nothing can show what a new version would change.
    // The answer is the same where an older compiler made the plan (LIFE-96).
    let current = commonfabric_core_compiler::VERSION.to_string();
    for version in ["0.0.0", current.as_str()] {
        let changed = desk
            .database()
            .execute(
                "UPDATE plans SET compiler_version = ?1 WHERE hash = ?2",
                (version, old.plan.0.as_slice()),
            )
            .unwrap();
        assert_eq!(changed, 1);
        let saved = replace(&mut desk, &old, &PAGE.replace("NAME", "new f")).await;
        assert_unavailable(&saved);
    }
    // The compiler needs a part that it can read, so the part changes as well.
    let source = PARENT
        .replace("NAME", "new parent f")
        .replace("<b>{s.total}</b>", "<i>{s.total}</i>");
    let saved = replace(&mut desk, &parent, &source).await;
    assert_unavailable(&saved);
    let fresh = desk.install(&PAGE.replace("NAME", "fresh f")).await;
    desk.works(&fresh, 0).await;
    desk.works(&neighbor, 1).await;

    // The history of the space stays usable.
    let last = desk.events;
    let outcome = desk.undo(last).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    let outcome = desk.undo(before).await;
    assert!(
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::Unavailable),
        "{outcome:?}"
    );
    let branch = desk.branch().await;
    for app in [&fresh, &neighbor] {
        let page = desk.on_branch(app, branch).await;
        assert!(matches!(page, ServerMessage::First(_)), "{page:?}");
    }
    let branch = desk.branch().await;
    let page = desk.on_branch(&old, branch).await;
    assert_shown_unavailable(&page);
    let corrected = with_wish.replace("neighbor f", "neighbor f, corrected");
    let saved = replace(&mut desk, &neighbor, &corrected).await;
    assert!(matches!(saved.0, SaveResult::Accepted { .. }), "{saved:?}");
    desk.works(&neighbor, 1).await;

    let decodes = |plan: &PlanHash| ![old.plan, root.plan, import].contains(plan);
    UNREADABLE.lock().unwrap().retain(decodes);
    desk = desk.restart().await;
    desk.works(&old, 1).await;
    desk.works(&root, 1).await;
    desk.server.stop().await;
}

fn assert_shown_unavailable(page: &ServerMessage) {
    assert!(
        matches!(page, ServerMessage::Refusal(refusal) if refusal.reason == Refusal::Unavailable),
        "{page:?}"
    );
}

#[tokio::test]
async fn a_version_on_a_branch_that_no_longer_decodes_withholds_only_the_branch() {
    let source = PAGE.replace("NAME", "neighbor k");
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root k")).await;
    let app = desk.install(&source).await;
    let branch = desk.branch().await;
    let source = source.replace("neighbor k", "neighbor k, corrected");
    let saved = replace_on(&mut desk, &app, &source, Some(branch)).await;
    let SaveResult::Accepted { plan_hash, .. } = saved.0 else {
        panic!("{saved:?}")
    };
    let query = OutcomeQuery {
        request_id: 9,
        space_id: desk.space.0,
        target: installation_target(Some(branch)),
        client_event_id: [desk.events; 32],
    };
    let query = query.encode().unwrap();
    let reply = exchange(&mut desk.owner, query.clone()).await;
    let SettledState::Found(outcome) = Settled::decode(&reply).unwrap().state else {
        panic!("{reply:?}")
    };
    assert!(
        matches!(outcome.disposition, Disposition::Committed { .. }),
        "{outcome:?}"
    );
    let page = desk.on_branch(&app, branch).await;
    assert!(matches!(page, ServerMessage::First(_)), "{page:?}");

    desk = desk.stricter(PlanHash(plan_hash)).await;
    let page = desk.on_branch(&root, branch).await;
    assert!(matches!(page, ServerMessage::First(_)), "{page:?}");
    assert_shown_unavailable(&desk.on_branch(&app, branch).await);
    let request = Resolve {
        request_id: 5,
        address: desk.address(&app, &[]),
    };
    let request = administration::on_branch(request.encode().unwrap(), branch).unwrap();
    let reply = exchange(&mut desk.owner, request).await;
    let found = ResolvedMessage::decode(&reply).unwrap().result;
    assert!(
        matches!(&found, Resolved::Found { kind: resolve::Kind::Instance { plan, .. }, .. } if plan.0 == plan_hash),
        "{found:?}"
    );

    REFUSED.lock().unwrap().remove(&PlanHash(plan_hash));
    UNREADABLE.lock().unwrap().insert(PlanHash(plan_hash));
    desk = desk.restart().await;
    for app in [&app, &root] {
        desk.works(app, 0).await;
        assert_shown_unavailable(&desk.on_branch(app, branch).await);
    }
    let reply = exchange(&mut desk.owner, query).await;
    let SettledState::Found(outcome) = Settled::decode(&reply).unwrap().state else {
        panic!("{reply:?}")
    };
    assert_eq!(outcome.disposition, Disposition::Undisclosed);
    let another = source.replace("corrected", "corrected again");
    let saved = replace_on(&mut desk, &app, &another, Some(branch)).await;
    assert_unavailable(&saved);
    let remove = event(
        desk.space,
        desk.next(),
        SpaceVerbId::Remove,
        one(app.address.1),
        None,
    );
    let merge = event(
        desk.space,
        desk.next(),
        SpaceVerbId::Merge,
        one(branch.to_le_bytes()),
        None,
    );
    for request in [
        ClientMessage::Event(remove).encode_scoped(Some(branch)),
        ClientMessage::Event(merge).encode_scoped(None),
    ] {
        let reply = exchange(&mut desk.owner, request.unwrap()).await;
        let (frame, _) = FrameMessage::decode_batch(&reply).unwrap();
        assert!(
            matches!(
                &frame.outcomes[0].kind,
                Outcome::Refused { reason } if reason.class() == ReasonClass::Unavailable
            ),
            "{frame:?}"
        );
    }

    UNREADABLE.lock().unwrap().remove(&PlanHash(plan_hash));
    desk = desk.restart().await;
    let page = desk.on_branch(&app, branch).await;
    assert!(matches!(page, ServerMessage::First(_)), "{page:?}");
    desk.server.stop().await;
}

/// The hashes of the plans that a new browser gets with a page on a branch.
async fn delivered(desk: &Desk, app: &App, branch: u64) -> Vec<PlanHash> {
    let mut tab = desk.tab(1).await;
    let page = read(&mut tab, app.address, app.page, vec![], Some(branch)).await;
    let ServerMessage::First(first) = page else {
        panic!("{page:?}")
    };
    let mut table = &first.dictionaries.plans[4..];
    let mut plans = Vec::new();
    while let Some((hash, rest)) = table.split_first_chunk::<32>() {
        let (length, rest) = rest.split_first_chunk::<4>().unwrap();
        table = &rest[u32::from_le_bytes(*length) as usize..];
        plans.push(PlanHash(*hash));
    }
    plans
}

/// Only the branch has the plans of a version that was saved on it.
#[tokio::test]
async fn a_refused_part_of_a_version_on_a_branch_withholds_only_that_page() {
    let source = PARENT.replace("NAME", "parent r");
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root r")).await;
    let app = desk.install(&source).await;
    let branch = desk.branch().await;
    let source = source.replace("<b>{s.total}</b>", "<i>{s.total}</i>");
    let saved = replace_on(&mut desk, &app, &source, Some(branch)).await;
    let SaveResult::Accepted { plan_hash, .. } = saved.0 else {
        panic!("{saved:?}")
    };
    let mut plans = delivered(&desk, &app, branch).await;
    plans.retain(|plan| plan.0 != plan_hash);
    let [part] = plans[..] else {
        panic!("{plans:?}")
    };
    let stored = "SELECT count(*) FROM plans WHERE hash IN (?, ?)";
    let count = |row: &rusqlite::Row<'_>| row.get::<_, u32>(0);
    let database = desk.database();
    assert_eq!(
        database.query_row(stored, [plan_hash, part.0], count),
        Ok(0)
    );
    drop(database);

    desk = desk.stricter(part).await;
    assert_shown_unavailable(&desk.on_branch(&app, branch).await);
    let page = desk.on_branch(&root, branch).await;
    assert!(matches!(page, ServerMessage::First(_)), "{page:?}");
    desk.works(&app, 0).await;

    desk = desk.repaired(part).await;
    assert_eq!(delivered(&desk, &app, branch).await.len(), 2);
    desk.server.stop().await;
}

/// Sends an event that the server must reject without a record of it.
async fn rejected(socket: &mut Socket, event: &EventMessage, class: ReasonClass) {
    let reply = invoke(socket, event.clone()).await;
    assert!(
        matches!(&reply.replies[0].kind, Outcome::Rejected { reason } if reason.class() == class),
        "{reply:?}"
    );
}

#[tokio::test]
async fn an_event_to_a_refused_plan_is_rejected_and_can_be_sent_again() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root g")).await;
    let refused = desk.install(&PAGE.replace("NAME", "refused g")).await;
    let neighbor = desk.install(&PAGE.replace("NAME", "neighbor g")).await;
    let mut events = Vec::new();
    for app in [&root, &refused] {
        let n = desk.next();
        let settled = unit_event(&mut desk.owner, app.address, "add", n).await;
        let committed = desk.outcome(&settled).await;
        assert!(
            matches!(committed, Outcome::Committed { .. }),
            "{committed:?}"
        );
        let mut waiting = settled.clone();
        waiting.client_event_id = vec![desk.next(); 32];
        events.push((settled, committed, waiting));
    }

    REFUSED.lock().unwrap().insert(root.plan);
    desk = desk.stricter(refused.plan).await;
    for (settled, committed, waiting) in &events {
        // This is the first request that reaches the instance.
        rejected(&mut desk.owner, waiting, ReasonClass::Unavailable).await;
        // An event that settled before keeps its outcome.
        assert_eq!(desk.outcome(settled).await, *committed);
        let mut stranger = desk.tab(3).await;
        rejected(&mut stranger, waiting, ReasonClass::NotFound).await;
    }

    // No instance can be made of a plan that does not run.
    let mut create = instantiate(desk.space, &refused.lock, Default::default());
    create.client_event_id = vec![desk.next(); 32];
    let outcome = desk.outcome(&create).await;
    assert!(
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::Unavailable),
        "{outcome:?}"
    );
    desk.works(&neighbor, 0).await;

    REFUSED.lock().unwrap().remove(&root.plan);
    desk = desk.repaired(refused.plan).await;
    for (app, (_, _, waiting)) in [&root, &refused].into_iter().zip(&events) {
        // A session names the verbs of an instance only after it has seen it.
        rows(&mut desk.owner, app.address, app.count, None).await;
        let outcome = desk.outcome(waiting).await;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        desk.works(app, 2).await;
    }
    desk.server.stop().await;
}
