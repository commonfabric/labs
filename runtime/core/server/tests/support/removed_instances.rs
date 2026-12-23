//! What a space still serves after one of its instances is removed.

use super::*;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::LineageId;

const COUNTER: &str = include_str!("../../../../../patterns/examples/counter/main.tsx");

// The pages of both patterns take their rows from the engine. This one does so
// because it reads a session field. Without one, an index serves a list this
// short.
const TALLY: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerSession} from '@commonfabric/pattern-language';
type State = {items:Default<{title:string}[],[]>;draft:PerSession<Default<string,"">>};
const increment = handler<{},State>((_,s)=>{s.items.push({title:"added"});});
export const Tally = pattern((s:PatternState<State>)=>({
  increment:increment(s),value:s.items.length,[UI]:<div>{s.items.length}{s.draft}</div>
}));
"#;

/// The lineage that the genesis of a [`Desk`] names as its root.
const ROOT: [u8; 32] = [42; 32];

/// An instance with the identifiers of its two views.
struct App {
    address: Space,
    lineage: [u8; 32],
    value: u32,
    page: u32,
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
    async fn open() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let mut request = genesis(10, 1, 7);
        request.genesis.root = Some(LineageId(ROOT));
        request.genesis.sign(&key(10)).unwrap();
        let space = (id(10), create(&mut owner, &request).await);
        Self {
            dir,
            server,
            owner,
            space,
            events: 0,
        }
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

    fn next(&mut self) -> u8 {
        self.events += 1;
        self.events
    }

    /// Saves `source` as a new lineage.
    async fn save(&mut self, source: &str, lineage: [u8; 32]) -> PlanLock {
        let lock = PlanLock::new(hex::encode(lineage)).unwrap();
        self.save_over(source, &lock, Condition::First).await
    }

    async fn save_over(&mut self, source: &str, lock: &PlanLock, condition: Condition) -> PlanLock {
        let n = self.next();
        let request = SourceMessage::SavePattern {
            request_id: 4,
            space: self.space.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Update,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source.into())].into(),
                lock: Some(lock.to_json().unwrap().into_bytes()),
            },
        };
        let (saved, _) = save_message(&mut self.owner, request, options(n, condition)).await;
        let SaveResult::Accepted { lock, .. } = saved else {
            panic!("{saved:?}")
        };
        PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap()
    }

    async fn instantiate(&mut self, lock: &PlanLock, root: bool) -> App {
        let lineage: [u8; 32] = hex::decode(&lock.lineage).unwrap().try_into().unwrap();
        let args = arguments(
            &[
                (1, Value::Bytes(lineage.to_vec())),
                (2, Value::Record(Default::default())),
                (3, Value::Bool(root)),
            ]
            .into(),
        )
        .unwrap();
        let created = self.administer(SpaceVerbId::Instantiate, args).await;
        let Value::Bytes(instance) = created else {
            panic!("{created:?}")
        };
        let view = |name: &str| {
            *lock
                .views
                .active
                .iter()
                .find(|(key, _)| key.starts_with("entry#") && key.ends_with(name))
                .unwrap()
                .1
        };
        App {
            address: (self.space.0, instance.try_into().unwrap()),
            lineage,
            value: view(".value"),
            page: view(".[UI]"),
        }
    }

    async fn administer(&mut self, verb: SpaceVerbId, args: Vec<u8>) -> Value {
        let n = self.next();
        let request = event(self.space, n, verb, args, None);
        result(&invoke(&mut self.owner, request).await).clone()
    }

    /// Removes an instance. Returns a press of its button that was not sent.
    async fn remove(&mut self, app: &App) -> EventMessage {
        let n = self.next();
        let press = unit_event(&mut self.owner, app.address, "increment", n).await;
        let args = one(app.address.1);
        assert_eq!(
            self.administer(SpaceVerbId::Remove, args).await,
            Value::Unit
        );
        press
    }

    /// Checks that neither a call, a browser page nor a press of its button
    /// reaches a removed instance.
    async fn refuses(&mut self, app: &App, press: &EventMessage) {
        assert_hidden(&mut self.owner, app.address, app.value).await;
        let frame = invoke(&mut self.owner, press.clone()).await;
        assert!(
            matches!(&frame.outcomes[0].kind,
                Outcome::Refused { reason } | Outcome::Rejected { reason }
                    if reason.class() == ReasonClass::NotFound),
            "{frame:?}"
        );
        let url = format!("ws://{}/ws", self.server.addr);
        let mut browser = socket::authenticate_url(url, 1).await;
        assert_hidden(&mut browser, app.address, app.page).await;
    }

    async fn forget(&mut self, app: &App) {
        let args = one(app.lineage);
        assert_eq!(
            self.administer(SpaceVerbId::Forget, args).await,
            Value::Unit
        );
    }

    async fn increment(&mut self, app: &App) {
        let n = self.next();
        invoke_unit(&mut self.owner, app.address, "increment", n).await;
    }

    /// Checks the number a new browser page shows and the one a call reads.
    async fn shows(&mut self, app: &App, number: u32) {
        let number = Value::Number(f64::from(number).to_bits());
        let browser = socket::authenticate_url(format!("ws://{}/ws", self.server.addr), 1).await;
        let (space, instance) = app.address;
        let (_browser, first) =
            socket::subscription(browser, space.to_vec(), instance.to_vec(), false, app.page).await;
        assert_value(&first.rows, number.clone());
        let read = rows(&mut self.owner, app.address, app.value, None).await;
        assert_value(&read, number);
    }
}

async fn neighbor_survives_removal(forget: bool, restart: bool) {
    let mut desk = Desk::open().await;
    let lock = desk.save(COUNTER, [1; 32]).await;
    let removed = desk.instantiate(&lock, false).await;
    let neighbor = desk.save(COUNTER, [2; 32]).await;
    let neighbor = desk.instantiate(&neighbor, false).await;
    desk.increment(&removed).await;
    desk.increment(&neighbor).await;
    let press = desk.remove(&removed).await;
    if forget {
        desk.forget(&removed).await;
    }
    if restart {
        desk = desk.restart().await;
    }

    desk.shows(&neighbor, 1).await;
    desk.increment(&neighbor).await;
    desk.shows(&neighbor, 2).await;
    desk.refuses(&removed, &press).await;

    // The lineage is as usable as one that has never had an instance.
    if !forget {
        let fresh = desk.instantiate(&lock, false).await;
        desk.shows(&fresh, 0).await;
    }
    desk = desk.restart().await;
    desk.shows(&neighbor, 2).await;
    desk.server.stop().await;
}

#[tokio::test]
async fn a_space_stays_open_after_removing_a_used_instance() {
    neighbor_survives_removal(false, false).await;
}

#[tokio::test]
async fn a_space_reopens_after_removing_a_used_instance() {
    neighbor_survives_removal(false, true).await;
}

#[tokio::test]
async fn a_space_stays_open_after_forgetting_a_used_lineage() {
    neighbor_survives_removal(true, false).await;
}

#[tokio::test]
async fn a_space_reopens_after_forgetting_a_used_lineage() {
    neighbor_survives_removal(true, true).await;
}

#[tokio::test]
async fn a_space_stays_open_after_removing_its_root() {
    let mut desk = Desk::open().await;
    let lock = desk.save(COUNTER, ROOT).await;
    let root = desk.instantiate(&lock, true).await;
    let neighbor = desk.save(COUNTER, [2; 32]).await;
    let neighbor = desk.instantiate(&neighbor, false).await;
    for app in [&root, &neighbor] {
        desk.increment(app).await;
        desk.shows(app, 1).await;
    }
    let press = desk.remove(&root).await;
    desk.shows(&neighbor, 1).await;
    desk = desk.restart().await;
    desk.shows(&neighbor, 1).await;
    desk.refuses(&root, &press).await;

    let fresh = desk.instantiate(&lock, false).await;
    desk.shows(&fresh, 0).await;
    desk.increment(&fresh).await;
    desk = desk.restart().await;
    desk.shows(&fresh, 1).await;
    desk.server.stop().await;
}

#[tokio::test]
async fn a_space_serves_a_new_version_of_a_removed_root() {
    let mut desk = Desk::open().await;
    let lock = desk.save(TALLY, ROOT).await;
    let root = desk.instantiate(&lock, true).await;
    desk.increment(&root).await;
    desk.remove(&root).await;

    // The added field changes the state bindings of the pattern.
    let source = TALLY
        .replace("type State = {", "type State = {note:Default<string,\"\">;")
        .replace("{s.draft}", "{s.draft}{s.note}");
    let first = Condition::ExpectedRevision(1);
    let lock = desk.save_over(&source, &lock, first).await;
    let fresh = desk.instantiate(&lock, false).await;
    desk.increment(&fresh).await;
    desk.increment(&fresh).await;
    desk.shows(&fresh, 2).await;
    desk = desk.restart().await;
    desk.shows(&fresh, 2).await;
    desk.server.stop().await;
}

#[tokio::test]
async fn a_root_does_not_show_the_rows_of_a_removed_instance_of_its_pattern() {
    let mut desk = Desk::open().await;
    let lock = desk.save(TALLY, ROOT).await;
    let root = desk.instantiate(&lock, true).await;
    let removed = desk.instantiate(&lock, false).await;
    desk.increment(&root).await;
    desk.increment(&removed).await;
    desk.increment(&removed).await;
    desk.shows(&root, 1).await;
    let press = desk.remove(&removed).await;
    desk.shows(&root, 1).await;
    desk = desk.restart().await;
    desk.shows(&root, 1).await;
    desk.refuses(&removed, &press).await;
    desk.shows(&root, 1).await;
    desk.server.stop().await;
}

#[tokio::test]
async fn a_space_accepts_its_root_after_another_pattern_stored_rows() {
    for remove in [false, true] {
        let mut desk = Desk::open().await;
        let other = desk.save(COUNTER, [1; 32]).await;
        let other = desk.instantiate(&other, false).await;
        desk.increment(&other).await;
        if remove {
            desk.remove(&other).await;
        }
        let lock = desk.save(COUNTER, ROOT).await;
        let root = desk.instantiate(&lock, true).await;
        desk.shows(&root, 0).await;
        desk.server.stop().await;
    }
}
