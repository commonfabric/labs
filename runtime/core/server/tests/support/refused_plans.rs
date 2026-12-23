//! What a space still serves when this build refuses one of its plans.

use super::{
    instance_bindings::{instance, pattern, text},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::{PlanHash, UNREADABLE};
use commonfabric_core_verify::REFUSED;

// The session field makes the engine evaluate the page. Without one, an index
// serves a list this short.
const PAGE: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"added"});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, [UI]:<p>NAME {s.items.length}{s.draft}</p>
}));
"#;

/// The same page, with a part that is a plan of its own.
const PARENT: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>; draft:PerSession<Default<string,"">>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"added"});});
const Total = pattern((s:PatternState<{total:number}>)=>({[UI]:<b>{s.total}</b>}));
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.items.length, [UI]:<p>NAME <Total total={s.items.length}/>{s.draft}</p>
}));
"#;

/// An instance with its plan and the identifiers of its views.
struct App {
    address: Space,
    lock: PlanLock,
    plan: PlanHash,
    count: u32,
    page: u32,
}

impl App {
    async fn new(socket: &mut Socket, address: Space, lock: PlanLock) -> Self {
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
struct Desk {
    dir: tempfile::TempDir,
    server: Server,
    owner: Socket,
    space: Space,
    events: u8,
}

impl Desk {
    /// Opens a space whose root runs `source`.
    async fn rooted(source: &str) -> (Self, App) {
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

    fn next(&mut self) -> u8 {
        self.events += 1;
        self.events
    }

    async fn install(&mut self, source: &str) -> App {
        let n = self.next();
        let lock = pattern(&mut self.owner, self.space, source, n).await;
        let n = self.next();
        let address = instance(&mut self.owner, self.space, &lock, n, &[]).await;
        App::new(&mut self.owner, address, lock).await
    }

    async fn restart(self) -> Self {
        drop(self.owner);
        self.server.stop().await;
        let server = Server::start(self.dir.path(), 99).await;
        let owner = server.connect(1).await;
        Self {
            server,
            owner,
            ..self
        }
    }

    /// Restarts the server with a build that refuses `plan`.
    async fn stricter(self, plan: PlanHash) -> Self {
        REFUSED.lock().unwrap().insert(plan);
        self.restart().await
    }

    /// Restarts the server with a build that accepts `plan` again.
    async fn repaired(self, plan: PlanHash) -> Self {
        REFUSED.lock().unwrap().remove(&plan);
        self.restart().await
    }

    async fn add(&mut self, app: &App) {
        let n = self.next();
        invoke_unit(&mut self.owner, app.address, "add", n).await;
    }

    async fn outcome(&mut self, event: &EventMessage) -> Outcome {
        let mut reply = invoke(&mut self.owner, event.clone()).await;
        reply.outcomes.remove(0).kind
    }

    async fn tab(&self, person: u8) -> Socket {
        socket::authenticate_url(format!("ws://{}/ws", self.server.addr), person).await
    }

    /// Opens the page of an instance in a new browser.
    async fn page(&self, app: &App) -> (Socket, ServerMessage) {
        let mut tab = self.tab(1).await;
        let (space, instance) = app.address;
        let reply = exchange(&mut tab, subscription(space, instance, app.page)).await;
        (tab, ServerMessage::decode(&reply).unwrap())
    }

    /// Checks the number that a new page shows and a call reads, and that the
    /// page follows a write.
    async fn works(&mut self, app: &App, number: u32) {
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
    /// unavailable, and that a stranger learns nothing about it.
    async fn withheld(&mut self, app: &App) {
        let (space, instance) = app.address;
        let describe = Describe {
            space,
            instance,
            request_id: 5,
        };
        let page = subscription(space, instance, app.page);
        for person in [1, 2, 3] {
            let mut tab = self.tab(person).await;
            let expected = match person {
                3 => Refusal::NotFound,
                _ => Refusal::Unavailable,
            };
            let reply = exchange(&mut tab, page.clone()).await;
            let reply = ServerMessage::decode(&reply).unwrap();
            assert!(
                matches!(&reply, ServerMessage::Refusal(refusal) if refusal.reason == expected),
                "{person}: {reply:?}"
            );
            let reply = exchange(&mut tab, describe.encode().unwrap()).await;
            let reply = ServerMessage::decode(&reply);
            let unavailable = matches!(
                &reply,
                Ok(ServerMessage::Refusal(refusal)) if refusal.reason == Refusal::Unavailable
            );
            assert_eq!(unavailable, person != 3, "{person}: {reply:?}");
        }
    }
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
fn linked(desk: &Desk, app: &App) -> PlanHash {
    use commonfabric_core_ir::plan::{SubPlanTarget, decode_executable};

    let path = sharded_path(&desk.dir.path().join("directory/data"), app.address.0);
    let bytes: Vec<u8> = rusqlite::Connection::open(path.join("space.sqlite"))
        .unwrap()
        .query_row(
            "SELECT executable FROM plans WHERE hash = ?",
            [app.plan.0],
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
async fn replace(desk: &mut Desk, app: &App, source: &str) -> (SaveResult, Option<String>) {
    let lock = app.lock.to_json().unwrap().into_bytes();
    let options = options(desk.next(), Condition::ExpectedRevision(1));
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
    let saved = replace(&mut desk, &refused, &source).await;
    assert!(matches!(saved.0, SaveResult::Accepted { .. }), "{saved:?}");
    desk.works(&refused, 1).await;
    desk.works(&root, 1).await;
    desk.server.stop().await;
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
    let reply = exchange(
        &mut desk.owner,
        ClientMessage::Event(copy).encode().unwrap(),
    )
    .await;
    let reply = ServerMessage::decode(&reply).unwrap();
    assert!(
        !matches!(&reply, ServerMessage::Frame(frame)
            if matches!(frame.outcomes[0].kind, Outcome::Committed { .. })),
        "{reply:?}"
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

#[tokio::test]
async fn plans_that_no_longer_decode_leave_the_rest_of_their_space_usable() {
    let (mut desk, root) = Desk::rooted(&PAGE.replace("NAME", "root f")).await;
    let old = desk.install(&PAGE.replace("NAME", "old f")).await;
    let neighbor = desk.install(&PAGE.replace("NAME", "neighbor f")).await;
    for app in [&root, &old, &neighbor] {
        desk.works(app, 0).await;
    }

    UNREADABLE.lock().unwrap().extend([old.plan, root.plan]);
    desk = desk.restart().await;
    desk.withheld(&old).await;
    desk.withheld(&root).await;
    // Nothing can show what a new version would change.
    let saved = replace(&mut desk, &old, &PAGE.replace("NAME", "new f")).await;
    assert!(
        matches!(&saved, (SaveResult::Refused, Some(reason)) if reason == "unavailable"),
        "{saved:?}"
    );
    desk.works(&neighbor, 1).await;

    let decodes = |plan: &PlanHash| ![old.plan, root.plan].contains(plan);
    UNREADABLE.lock().unwrap().retain(decodes);
    desk = desk.restart().await;
    desk.works(&old, 1).await;
    desk.works(&root, 1).await;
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
    let refused = desk.install(&PAGE.replace("NAME", "neighbor g")).await;
    let n = desk.next();
    let settled = unit_event(&mut desk.owner, refused.address, "add", n).await;
    let committed = desk.outcome(&settled).await;
    assert!(
        matches!(committed, Outcome::Committed { .. }),
        "{committed:?}"
    );
    let mut waiting = settled.clone();
    waiting.client_event_id = vec![desk.next(); 32];

    desk = desk.stricter(refused.plan).await;
    rejected(&mut desk.owner, &waiting, ReasonClass::Unavailable).await;
    // An event that settled before keeps its outcome.
    assert_eq!(desk.outcome(&settled).await, committed);
    let mut stranger = desk.tab(3).await;
    rejected(&mut stranger, &waiting, ReasonClass::NotFound).await;

    // No instance can be made of a plan that does not run.
    let mut create = instantiate(desk.space, &refused.lock, Default::default());
    create.client_event_id = vec![desk.next(); 32];
    let outcome = desk.outcome(&create).await;
    assert!(
        matches!(&outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::Unavailable),
        "{outcome:?}"
    );
    desk.works(&root, 0).await;

    desk = desk.repaired(refused.plan).await;
    let outcome = desk.outcome(&waiting).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    desk.works(&refused, 2).await;
    desk.server.stop().await;
}
