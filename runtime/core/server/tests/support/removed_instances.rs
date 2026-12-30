//! What a space still serves after one of its instances is removed.

use super::instance_bindings::{fork_now, instance, pattern, upgrade};
use super::stricter_labels::{holds, page};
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

const CARD: &str = r#"
import {pattern,UI,type PatternState} from '@commonfabric/pattern-language';
export const Page = pattern((s:PatternState<{title:string;note:string}>)=>({
  title:s.title,note:s.note,[UI]:<p>{s.title}</p>
}));
"#;

/// Shows a card of another pattern, which is its input.
const FRAME: &str = r#"
import {pattern,UI,type InstanceRef,type PatternState} from '@commonfabric/pattern-language';
interface Card {title:string;note:string}
export const Page = pattern((s:PatternState<{label:string;card:InstanceRef<Card>}>)=>({
  label:s.label,[UI]:<p>{`${s.label} ${s.card.title} ${s.card.note}`}</p>
}));
"#;

/// Gives its list to an instance that it creates.
const LENDER: &str = r#"
import {pattern,handler,UI,type Default,type InstanceRef,type PatternState} from '@commonfabric/pattern-language';
interface Bare {}
interface Line {rank:number;text:string}
export const Lent = pattern((s:PatternState<{lines:Line[]}>)=>({
  [UI]:<p>{s.lines.map(line=>`${line.rank} ${line.text}`).join()}</p>
}));
type State = {lines:Line[];lent:Default<{piece:InstanceRef<Bare>}[],[]>};
const lend = handler<void,State>((_,s)=>{
  s.lines.push({rank:1,text:`line ${s.lines.length}`});
  const piece:InstanceRef<Bare> = Lent({lines:s.lines});
  s.lent.push({piece});
});
export const Page = pattern((s:PatternState<State>)=>({lend:lend(s),[UI]:<p>{s.lent.length}</p>}));
"#;

/// Returns `source` with other text in these places.
fn next(source: &str, edits: &[(&str, &str)]) -> String {
    edits.iter().fold(source.to_owned(), |source, (from, to)| {
        assert_eq!(source.matches(from).count(), 1, "{from}");
        source.replace(from, to)
    })
}

impl Desk {
    /// Whether a save of the next version of a pattern is accepted.
    async fn accepts(&mut self, source: &str, lock: &PlanLock) -> bool {
        let n = self.next();
        match upgrade(&mut self.owner, self.space, source, lock, n, 1).await {
            SaveResult::Accepted { .. } => true,
            SaveResult::Rejected { .. } => false,
            other => panic!("{other:?}"),
        }
    }

    async fn drop_instance(&mut self, app: Space) {
        let removed = self.administer(SpaceVerbId::Remove, one(app.1)).await;
        assert_eq!(removed, Value::Unit);
    }

    /// Whether the owner's page of an instance holds `text`, if it opens.
    async fn page(
        &self,
        app: Space,
        lock: &PlanLock,
        view: &str,
        branch: Option<u64>,
        text: &str,
    ) -> Option<bool> {
        let view = lock.views.active[view];
        let bytes = page(&self.server, 1, branch, app, view).await?;
        Some(holds(&bytes, text))
    }
}

/// The store keeps the bindings of a removed instance, because a branch from before the
/// removal shows the instance. On the main line nothing reads through them (XSPACE-37).
#[tokio::test]
async fn a_save_can_drop_what_only_a_removed_instance_used() {
    let bare_card = next(CARD, &[("note:s.note,", "")]);
    let title_only = next(FRAME, &[(" ${s.card.note}", "")]);
    let bare_frame = next(
        FRAME,
        &[
            (";card:InstanceRef<Card>", ""),
            (" ${s.card.title} ${s.card.note}", ""),
        ],
    );
    for (remove_frame, restart, drop_input) in [
        (false, true, false),
        (false, true, true),
        (true, false, true),
        (true, true, true),
    ] {
        let mut desk = Desk::open().await;
        let (owner, space) = (&mut desk.owner, desk.space);
        let card_lock = pattern(owner, space, CARD, 21).await;
        let frame_lock = pattern(owner, space, FRAME, 22).await;
        let bindings = [("title", "Title"), ("note", "Note")];
        let bindings = bindings.map(|(name, value)| (name, Value::text(&value.into())));
        let card = instance(owner, space, &card_lock, 23, &bindings).await;
        let bindings = [
            ("label", Value::text(&"Label".into())),
            ("card", Value::Ref(card.1)),
        ];
        let frame = instance(owner, space, &frame_lock, 24, &bindings).await;
        // The fork reads the history. Its later changes must not arrive on
        // the socket on which the test awaits a save.
        let branch = Some(fork_now(&mut desk.server.connect(1).await, space, 25).await);
        let (view, label) = ("entry#Page.label", "Label");
        let before = desk.page(frame, &frame_lock, view, None, label).await;
        assert_eq!(before, Some(true));
        assert!(!desk.accepts(&bare_card, &card_lock).await);
        assert!(!desk.accepts(&bare_frame, &frame_lock).await);

        desk.drop_instance(if remove_frame { frame } else { card })
            .await;
        if restart {
            desk = desk.restart().await;
        }
        assert!(desk.accepts(&bare_card, &card_lock).await);
        if drop_input {
            assert!(desk.accepts(&bare_frame, &frame_lock).await);
        } else {
            // The slot still declares the note, which the provider no
            // longer exports. The removed provider supplies no value.
            assert!(desk.accepts(&title_only, &frame_lock).await);
        }
        for _ in 0..2 {
            // The fork reads the old export even after the save dropped it.
            let prior = desk
                .page(card, &card_lock, "entry#Page.note", branch, "Note")
                .await;
            assert_eq!(prior, Some(true), "{remove_frame} {restart}");
            let on_branch = desk.page(frame, &frame_lock, view, branch, label).await;
            assert_eq!(on_branch, Some(true), "{remove_frame} {restart}");
            let on_main = desk.page(frame, &frame_lock, view, None, label).await;
            assert_eq!(on_main, (!remove_frame).then_some(true), "{restart}");
            desk = desk.restart().await;
        }
        desk.server.stop().await;
    }
}

#[tokio::test]
async fn a_save_can_delete_a_field_that_only_a_removed_instance_was_given() {
    let shorter = next(
        LENDER,
        &[
            ("export const Lent =", "export const NextLent ="),
            ("= Lent({", "= NextLent({"),
            ("rank:number;text:string", "rank:number"),
            ("${line.rank} ${line.text}", "rank ${line.rank}"),
            (",text:`line ${s.lines.length}`", ""),
        ],
    );
    for (remove_piece, restart) in [(true, false), (true, true), (false, false), (false, true)] {
        let mut desk = Desk::open().await;
        let (owner, space) = (&mut desk.owner, desk.space);
        let lock = pattern(owner, space, LENDER, 21).await;
        let lender = instance(owner, space, &lock, 22, &[]).await;
        let before = ids(&rows(owner, space, 9, None).await);
        invoke_unit(owner, lender, "lend", 23).await;
        let after = ids(&rows(owner, space, 9, None).await);
        let piece = after.into_iter().find(|id| !before.contains(id)).unwrap();
        let piece = (space.0, piece);
        let branch = Some(fork_now(&mut desk.server.connect(1).await, space, 24).await);
        // Keep the lent piece on its earlier version so it still needs the field.
        let saved =
            super::instance_bindings::retiring(&mut desk.owner, space, &shorter, &lock, 25).await;
        assert!(matches!(saved, SaveResult::Rejected { .. }), "{saved:?}");

        desk.drop_instance(if remove_piece { piece } else { lender })
            .await;
        if restart {
            desk = desk.restart().await;
        }
        let saved =
            super::instance_bindings::retiring(&mut desk.owner, space, &shorter, &lock, 26).await;
        assert!(
            matches!(saved, SaveResult::Accepted { .. }),
            "{remove_piece} {restart}"
        );
        desk = desk.restart().await;
        let of_piece = desk
            .page(piece, &lock, "entry#Lent.[UI]", None, "rank 1")
            .await;
        assert_ne!(of_piece, Some(true), "{remove_piece} {restart}");
        for (branch, opens) in [(None, remove_piece), (branch, true)] {
            let of_lender = desk
                .page(lender, &lock, "entry#Page.[UI]", branch, "none")
                .await;
            assert_eq!(of_lender.is_some(), opens, "{branch:?} {restart}");
        }
        desk.server.stop().await;
    }
}
