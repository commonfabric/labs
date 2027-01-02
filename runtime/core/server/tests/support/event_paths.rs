//! Compare a press with the same press on a copy of the stopped space.
//! The page always mounts over the ordinary route. Only the event writer changes.

use super::*;
use commonfabric_core_abi::collaborative::{
    self, Action, Delivery, Editor, Request, Submission, Update,
};
use commonfabric_core_ir::collaborative::Change;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::directory::CreationPolicy;
use commonfabric_core_store::{binding::Row, schema::RelationKey};
use futures_util::StreamExt;
use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

#[derive(Debug, PartialEq)]
struct ResultOfPress {
    frames: Vec<FrameMessage>,
    rows: Vec<(RelationKey, Vec<Row>)>,
    /// Who may know the outcomes that were recorded, for a press that calls a member.
    observed: Vec<Option<Label>>,
}

impl ResultOfPress {
    fn read(root: &Path, mut frames: Vec<FrameMessage>) -> Self {
        // A single browser policy begins with the count, subscription,
        // policy and grant positions, then the server clock in seconds.
        for frame in &mut frames {
            let ids = &mut frame.dictionaries.identifiers;
            if !ids.is_empty() && !ids.starts_with(&0u32.to_le_bytes()) {
                assert!(ids.starts_with(&[1u32.to_le_bytes(), 1u32.to_le_bytes()].concat()));
                assert_ne!(ids[24..32], [0; 8]);
                ids[24..32].fill(0);
            }
        }
        let rows = stopped::rows(&installed::path(root, 7));
        let observed = vec![];
        Self {
            frames,
            rows,
            observed,
        }
    }

    fn outcome(&self) -> &Outcome {
        &self
            .frames
            .iter()
            .flat_map(|frame| &frame.outcomes)
            .next()
            .unwrap()
            .kind
    }

    fn commits(&self) {
        assert!(
            matches!(self.outcome(), Outcome::Committed { .. }),
            "{:?}",
            self.outcome()
        );
    }

    fn refuses(&self, class: ReasonClass) {
        let (Outcome::Refused { reason } | Outcome::Rejected { reason }) = self.outcome() else {
            panic!("Expected {class:?}, got {:?}", self.outcome())
        };
        assert_eq!(reason.class(), class);
    }
}

fn observed(root: &Path) -> Vec<Option<Label>> {
    use commonfabric_core_store::log::EventOutcome;
    let db = rusqlite::Connection::open(installed::path(root, 7)).unwrap();
    let all = "SELECT outcome FROM events WHERE outcome IS NOT NULL ORDER BY ingress";
    let mut all = db.prepare(all).unwrap();
    let outcomes = all.query_map([], |row| row.get::<_, Vec<u8>>(0)).unwrap();
    outcomes
        .filter_map(
            |bytes| match EventOutcome::decode(&bytes.unwrap()).unwrap() {
                EventOutcome::Invocation { receipt, .. } => {
                    Some(receipt.observation.map(|o| o.label))
                }
                _ => None,
            },
        )
        .collect()
}

/// Includes every frame through the receipt, with its full reply and the
/// prediction summary that the browser uses.
async fn receive(page: &mut socket::Socket, id: &[u8]) -> Vec<FrameMessage> {
    let mut frames = vec![];
    loop {
        let ServerMessage::Frame(frame) = socket::receive(page).await else {
            panic!("Expected the frame of a press");
        };
        frames.push(frame);
        let frame = frames.last().unwrap();
        if !frame.outcomes.is_empty() {
            assert_eq!(frame.outcomes.len(), 1);
            assert_eq!(frame.outcomes[0].client_event_id, id);
            return frames;
        }
    }
}

#[derive(Clone, Copy)]
enum Press<'a> {
    Button(&'a str),
    Refresh,
    Dependent,
    Older,
    Once,
    Fork,
    Edit,
    Member,
    Shelf,
}

struct Board<'a> {
    source: &'a str,
    hash: PlanHash,
    lock: PlanLock,
    person: u8,
    press: Press<'a>,
    member: Option<[u8; 32]>,
}

impl Board<'_> {
    async fn run(&self, root: &Path, force_directory: Option<Arc<AtomicUsize>>) -> ResultOfPress {
        let policy = CreationPolicy {
            force_directory,
            ..Default::default()
        };
        let branch = matches!(self.press, Press::Fork).then(|| {
            let store = Store::open(installed::path(root, 7)).unwrap();
            let reserved = commonfabric_core_server::resolve::space_instance(&store).unwrap();
            let base = store.read(|s| s.image_positions()).unwrap().batch;
            store.park().unwrap();
            (*reserved.as_bytes(), base.to_le_bytes().to_vec())
        });
        let (addr, stop, task) = installed::serve_with_policy(root, policy).await;
        let lock = &self.lock;
        let view = if self.member.is_some() {
            lock.views.active["entry#default.[UI]"]
        } else {
            lock.views.active["entry#Topics.[UI]"]
        };
        let mut hash = self.hash;
        if matches!(
            self.press,
            Press::Older | Press::Once | Press::Button("make")
        ) {
            let revision = save(addr, lock, 1, self.source).await;
            if matches!(self.press, Press::Older) {
                save(
                    addr,
                    lock,
                    revision,
                    &self.source.replace("<i>", "<b>").replace("</i>", "</b>"),
                )
                .await;
                hash = current_plan(addr).await;
                assert_ne!(hash, self.hash);
            }
        }
        let (mut page, _) = socket::connect_view(addr, 7, hash, self.person, false, view).await;
        let name = match self.press {
            Press::Button(name) => name,
            Press::Older => "add",
            Press::Once | Press::Refresh | Press::Fork | Press::Edit => "close",
            Press::Member => "send",
            Press::Shelf => "tell",
            Press::Dependent => "bump",
        };
        let mut event = click(&page, self.hash, lock, name, 2);
        match self.press {
            Press::Member => {
                let id = self.member.unwrap();
                let handle = commonfabric_core_exec::Reference::Handle(
                    commonfabric_core_ir::identity::Id::from_bytes(id),
                );
                event.arguments.insert(
                    0,
                    Datum::new(Value::Reference(handle), LabelDictionary::new().public()),
                );
            }
            Press::Dependent => {
                let first = click(&page, hash, lock, "add", 1);
                assert!(matches!(
                    settle(&mut page, &first).await,
                    Outcome::Committed { .. }
                ));
                event.dependencies.push(first.id);
            }
            Press::Refresh => {
                event.handler = client::views::REFRESH;
                event.target = Some(client::Target::Refresh);
                let relation = lock.relations.active["entry#Topics/PerSession"];
                let field = FieldId(lock.fields[&relation].active["draft"]);
                let partition =
                    u32::from_le_bytes(installed::id(self.person)[..4].try_into().unwrap()).max(1);
                let row = client::session_key(page.instance, RelationId(relation), partition);
                let draft =
                    Datum::new(Value::Text("Draft".into()), LabelDictionary::new().public());
                event.session_values.fields.insert((row, field), draft);
            }
            _ => {}
        }
        let mut frames = match self.press {
            Press::Edit => edit(&mut page, event, self.source).await,
            Press::Fork => fork(&mut page, event, branch.unwrap()).await,
            _ => {
                send(&mut page, &event).await;
                receive(&mut page, &event.id).await
            }
        };
        if matches!(self.press, Press::Once) {
            frames.push(expect_frame(&mut page, &[1], None).await);
        }
        drop(page);
        stop.send(()).unwrap();
        task.await.unwrap().unwrap();
        let mut result = ResultOfPress::read(root, frames);
        if matches!(self.press, Press::Member) {
            result.observed = observed(root);
        }
        if matches!(self.press, Press::Once) {
            // The marker records the actual firing time in milliseconds.
            let plan = compile_board(self.source);
            let (plan, _) = decode_hashed_executable(&plan.plan_bytes).unwrap();
            let rule = plan.rules.keys().next().unwrap();
            let (_, markers) = result
                .rows
                .iter_mut()
                .find(|(key, _)| key.lineage == plan.header.lineage && key.relation.0 == rule.0)
                .unwrap();
            assert_eq!(markers.len(), 1);
            assert!(
                matches!(markers[0].fields.remove(&6), Some(commonfabric_core_store::schema::Value::Int(time)) if time > 0)
            );
        }
        result
    }
}

/// Keeps what a real installation keeps for each provider of the harness: its
/// instance, and the source with the lock that names its verbs.
fn install_members(root: &Path, source: &str, compiled: &commonfabric_core_compiler::CompiledPlan) {
    use commonfabric_core_store::{
        binding::{SourceFiles, SourcePlan},
        instances::Instance,
    };
    let mut store = Store::open(installed::path(root, 7)).unwrap();
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: compiled.updated_lock.to_json().unwrap().into_bytes(),
    };
    let record = files.record("test").unwrap();
    let mut plans = vec![decode_hashed_executable(&compiled.plan_bytes).unwrap().0];
    for i in 0..compiled.links.len() {
        if let Ok(bytes) = std::fs::read(root.join(format!("{i}.plan"))) {
            plans.push(decode_hashed_executable(&bytes).unwrap().0);
        }
    }
    let sources: Vec<_> = plans
        .iter()
        .map(|plan| SourcePlan {
            plan,
            entry: "main.tsx",
            export: "default",
            debug: None,
        })
        .collect();
    store
        .install_plans_with_source(&sources, &record, Some(&files))
        .unwrap();
    for plan in &plans[1..] {
        let lineage = plan.header.lineage;
        let member = Instance {
            id: store.configured_instance(lineage).unwrap(),
            plan: store.active_plan(lineage).unwrap().unwrap(),
            owner: None,
            lineage,
        };
        store.write(|w| w.install_root_candidate(member)).unwrap();
    }
    store.park().unwrap();
}

async fn compare(
    source: &str,
    person: u8,
    press: Press<'_>,
    redirected: bool,
) -> [ResultOfPress; 2] {
    let (dir, hash, lock, member) = if matches!(press, Press::Member) {
        let plan = compile_board(source);
        let dir = tempfile::tempdir().unwrap();
        let members = gesture::Harness::seed_members(dir.path(), &plan, &[1, 2], None, 0);
        install_members(dir.path(), source, &plan);
        let (_, hash) = decode_hashed_executable(&plan.plan_bytes).unwrap();
        (dir, hash, plan.updated_lock, Some(members["Note"].0))
    } else if matches!(press, Press::Shelf) {
        let shelves = Shelves::new(source).await;
        (shelves.dir, shelves.hash, shelves.lock, None)
    } else {
        let (dir, hash, lock) = seed_pattern(source);
        (dir, hash, lock, None)
    };
    if person == 3 {
        let mut store = Store::open(installed::path(dir.path(), 7)).unwrap();
        store
            .set_member(
                Subject::Principal(PrincipalId(installed::id(person))),
                Some(Role::Reader),
            )
            .unwrap();
        store.park().unwrap();
    }
    // A freshly minted identifier includes the public event time. Put the
    // same lower bound on it in both copies before either server opens.
    if matches!(
        press,
        Press::Button("make") | Press::Member | Press::Once | Press::Shelf | Press::Dependent
    ) {
        advance_clock(dir.path(), hash);
    }
    let board = Board {
        source,
        hash,
        lock,
        person,
        press,
        member,
    };
    let other = tempfile::tempdir().unwrap();
    stopped::copy_world(dir.path(), other.path());
    let count = Arc::new(AtomicUsize::new(0));
    let runs = async {
        let ordinary = board.run(dir.path(), None).await;
        let directory = board.run(other.path(), Some(count.clone())).await;
        // The dependency case sends the earlier press as well.
        let earlier = usize::from(matches!(press, Press::Dependent));
        assert_eq!(
            count.load(Ordering::Relaxed),
            usize::from(redirected) + earlier
        );
        [ordinary, directory]
    };
    tokio::time::timeout(std::time::Duration::from_secs(60), runs)
        .await
        .expect("Both event writers replied")
}

#[tokio::test]
async fn a_shared_write_updates_the_page_and_the_store() {
    let [queue, directory] = compare(NOTES, 2, Press::Button("close"), true).await;
    queue.commits();
    assert!(contains(&queue.frames[0].deltas[0].delta, "Closed"));
    assert_eq!(queue, directory);
}

#[tokio::test]
async fn an_older_button_writes_through_the_installed_plan() {
    let [queue, directory] = compare(NOTES, 1, Press::Older, true).await;
    queue.commits();
    assert_eq!(queue, directory);
}

#[tokio::test]
async fn a_reader_can_change_a_personal_field_but_cannot_change_a_shared_one() {
    let source = NOTES
        .replace("type PerSession", "type PerUser, type PerSession")
        .replace(
            "count: Default<number, 0>",
            "count: PerUser<Default<number, 0>>",
        );
    let [ordinary, directory] = compare(&source, 3, Press::Button("bump"), false).await;
    ordinary.commits();
    assert_eq!(ordinary, directory);
    let [ordinary, directory] = compare(&source, 3, Press::Button("close"), false).await;
    ordinary.refuses(ReasonClass::Role(Role::Writer));
    assert_eq!(ordinary, directory);
}

#[tokio::test]
async fn a_new_instance_and_its_reference_commit_together() {
    let [ordinary, directory] = compare(NOTES, 1, Press::Button("make"), false).await;
    ordinary.commits();
    assert_eq!(ordinary, directory);
}

#[tokio::test]
async fn a_rule_sends_a_second_change_to_the_page() {
    let [ordinary, directory] = compare(&once_source(), 1, Press::Once, false).await;
    ordinary.commits();
    assert_eq!(ordinary.frames.len(), 2);
    assert_eq!(ordinary, directory);
}

#[tokio::test]
async fn a_refresh_sends_the_draft_back_to_the_tab() {
    let [queue, directory] = compare(BOARD, 1, Press::Refresh, true).await;
    queue.commits();
    assert!(contains(&queue.frames[0].deltas[0].delta, "Draft"));
    assert_eq!(queue, directory);
}

#[tokio::test]
async fn a_later_press_names_an_earlier_commit() {
    let source = NOTES
        .replace(r#""count" | "topics""#, r#""count" | "marks""#)
        .replace(
            "s.count = s.count + 1;",
            r#"s.marks.push({name: "First"});"#,
        );
    let [queue, directory] = compare(&source, 1, Press::Dependent, true).await;
    queue.commits();
    assert_eq!(queue, directory);
}

async fn fork(
    page: &mut socket::Socket,
    event: client::Event,
    (reserved, base): ([u8; 32], Vec<u8>),
) -> Vec<FrameMessage> {
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_exec::space_instance::SpaceVerbId;
    use commonfabric_core_server::protocol::{EventMessage, call};
    let leave =
        ClientMessage::Unsubscribe(commonfabric_core_server::protocol::UnsubscribeMessage {
            sub_id: 1,
        });
    page.send(Message::Binary(leave.encode().unwrap().into()))
        .await
        .unwrap();
    let request = ClientMessage::Event(EventMessage {
        space: event.space,
        instance: reserved.to_vec(),
        handler: SpaceVerbId::Branch as u32,
        client_event_id: event.id.clone(),
        plan: None,
        created_at_ms: event.created_at,
        arguments: arguments(&[(1, call::Value::Bytes(base))].into()).unwrap(),
        evidence: None,
        session_values: vec![],
        owning_row: None,
        dependencies: vec![],
        statement: vec![],
    });
    page.send(Message::Binary(request.encode().unwrap().into()))
        .await
        .unwrap();
    receive(page, &event.id).await
}

#[tokio::test]
async fn a_branch_is_created_by_the_space_verb() {
    let [ordinary, directory] = compare(NOTES, 1, Press::Fork, false).await;
    ordinary.commits();
    assert_eq!(ordinary, directory);
}

async fn edit(page: &mut socket::Socket, event: client::Event, source: &str) -> Vec<FrameMessage> {
    let plan = compile_board(source);
    let (plan, _) = decode_hashed_executable(&plan.plan_bytes).unwrap();
    let (&view, holes) = plan.interface.text_editors.iter().next().unwrap();
    let editor = Editor {
        sub_id: 1,
        view: view.0,
        hole: holes.keys().next().unwrap().0,
        at: None,
    };
    let request = Request {
        editor: editor.clone(),
        action: Action::Snapshot,
    };
    page.send(Message::Binary(request.encode().unwrap().into()))
        .await
        .unwrap();
    let snapshot = page.next().await.unwrap().unwrap().into_data();
    let snapshot = Delivery::decode(&snapshot).unwrap();
    assert!(matches!(
        &*snapshot[0].update,
        Update::Snapshot { version: 0, .. }
    ));
    let ClientMessage::Event(mut message) =
        ClientMessage::decode(&Core::encode_event(&event).unwrap()).unwrap()
    else {
        unreachable!()
    };
    message.handler = collaborative::EDIT;
    let change = Change {
        from: 1,
        to: 1,
        insert: vec![65],
    };
    message.arguments = Submission {
        editor,
        base: 0,
        changes: vec![change.clone()],
    }
    .encode()
    .unwrap();
    let request = ClientMessage::Event(message);
    page.send(Message::Binary(request.encode().unwrap().into()))
        .await
        .unwrap();
    let mut frames = vec![];
    loop {
        let data = page.next().await.unwrap().unwrap().into_data();
        if let Some(updates) = Delivery::decode(&data) {
            assert_eq!(
                *updates[0].update,
                Update::Edit {
                    version: 1,
                    event: Some(event.id.clone()),
                    changes: vec![change.clone()]
                }
            );
            continue;
        }
        let ServerMessage::Frame(frame) = ServerMessage::decode(&data).unwrap() else {
            panic!("Expected the edit receipt")
        };
        let answered = !frame.outcomes.is_empty();
        frames.push(frame);
        if answered {
            return frames;
        }
    }
}

#[tokio::test]
async fn an_editor_inserts_text_at_the_version_it_read() {
    let source = r#"
import { type Text, type Default, type PatternState, pattern, handler, UI } from "@commonfabric/pattern-language";
interface Note { body: Default<Text,"abc"> }
const close = handler<void,Note>((_,s)=>{s.body="end";});
export const Topics = pattern((s: PatternState<Note>)=>({
  body:s.body,[UI]:<div><cf-code-editor $value={s.body}/><button onClick={close(s)}>Close</button></div>
}));
"#;
    let [queue, directory] = compare(source, 1, Press::Edit, true).await;
    queue.commits();
    assert_eq!(queue, directory);
}

#[tokio::test]
async fn a_handler_returns_the_opening_of_the_instance_it_creates() {
    let source = NOTES
        .replace("handler, once", "handler, open, once")
        .replace(
            "s.topics.push({ name: \"New\", piece });",
            r#"s.topics.push({ name: "New", piece }); return open(piece);"#,
        )
        .replace("create: make(s),", "");
    let compiled = compile_board(&source);
    let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let make = HandlerId(compiled.updated_lock.handlers.active["entry#make"]);
    assert!(plan.interface.opened_handlers.contains(&make));
    let [ordinary, directory] = compare(&source, 1, Press::Button("make"), false).await;
    ordinary.commits();
    let Outcome::Receipt(receipt) = &ordinary.frames[0].replies[0].kind else {
        panic!("Missing receipt")
    };
    use commonfabric_core_server::protocol::{Disposition, Shown};
    // The installed directory withholds the address of this new instance.
    // Both routes must still store the reference and commit the handler.
    assert!(
        matches!(
            &receipt.disposition,
            Disposition::Committed {
                result: Shown::Withheld,
                ..
            }
        ),
        "{receipt:?}"
    );
    assert!(contains(&ordinary.frames[0].deltas[0].delta, "New"));
    assert_eq!(ordinary, directory);
}

#[tokio::test]
async fn an_open_handler_returns_the_row_it_added() {
    let source = r#"
import {pattern, handler, open, UI, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = { rooms: Default<{title: string}[], []> };
const make = handler<void, State>((_, s) => {
  s.rooms.push({title: "Room"});
  const room = s.rooms.at(-1);
  if (room === undefined) throw new Error("Missing room");
  return open(room);
});
export const Topics = pattern((s: PatternState<State>) => ({
  [UI]: <div><button onClick={make(s)}>Make</button>
    {s.rooms.map(room => <p>{room.title}</p>)}</div>
}));
"#;
    let [ordinary, directory] = compare(source, 1, Press::Button("make"), false).await;
    ordinary.commits();
    use commonfabric_core_server::protocol::{Disposition, Shown, call};
    let Outcome::Receipt(receipt) = &ordinary.frames[0].replies[0].kind else {
        panic!("Missing receipt")
    };
    let Disposition::Committed {
        result: Shown::Value(call::Value::Ref(id)),
        ..
    } = &receipt.disposition
    else {
        panic!("Missing opened room: {receipt:?}")
    };
    assert!(
        ordinary
            .rows
            .iter()
            .any(|(_, rows)| rows.iter().any(|row| row.id == *id))
    );
    assert_eq!(ordinary, directory);
}

const CARDS: &str = r#"
import { handler, pattern, UI, type PatternState, type Default, type Members, type PerSession,
  type InstanceRef, type Verb } from "@commonfabric/pattern-language";
interface Pin { pinned: Default<boolean, false> }
const toggle = handler<void, Pin>((_, s) => { s.pinned = !s.pinned; });
export const Note = pattern((s: PatternState<Pin>) => ({
  title: "Note", toggle: toggle(s), [UI]: <strong>{s.pinned ? "Pinned" : "Note"}</strong>
}));
interface Card { title: string; toggle: Verb<void> }
const Adapter = pattern((s: PatternState<{ item: InstanceRef<Card> }>) => ({
  [UI]: <div>{s.item}</div>
}));
export const Gallery = pattern((s: PatternState<Pin>) => {
  const note = Note({});
  return { [UI]: <div><Adapter item={note}/></div> };
});
interface Reader {
  items: Members<Card>;
  cards: Default<{name: string}[], []>;
}
const send = handler<{item: InstanceRef<Card>}, {}>(({item}) => { item.toggle(); });
export default pattern((s: PatternState<Reader>) => {
  const pin = send(s);
  return { [UI]: <div>
    {s.cards.map(card => <p>{card.name}</p>)}
    {s.items.map(item =>
      <div>{item}<button type="button" onClick={() => pin({item})}>{item.title}</button></div>
    )}
  </div> };
});
"#;

#[tokio::test]
async fn a_button_calls_the_instance_in_a_stored_field() {
    let [ordinary, directory] = compare(SHELVES, 1, Press::Shelf, false).await;
    ordinary.commits();
    assert_eq!(ordinary, directory);
}

#[tokio::test]
async fn a_button_calls_a_member_in_the_space() {
    let [queue, directory] = compare(CARDS, 1, Press::Member, true).await;
    queue.commits();
    assert!(queue.frames[0].deltas.is_empty());
    assert_eq!(queue, directory);
}

#[tokio::test]
async fn a_button_calls_another_instance_twice() {
    let source = CARDS.replace(
        "item.toggle();",
        "item.toggle(); item.toggle(); item.toggle();",
    );
    let [queue, directory] = compare(&source, 1, Press::Member, true).await;
    queue.commits();
    assert!(queue.frames[0].deltas.is_empty());
    assert_eq!(queue, directory);
}

#[tokio::test]
async fn a_button_calls_an_instance_and_writes_a_row() {
    let source = CARDS.replace(
        "const send = handler<{item: InstanceRef<Card>}, {}>(({item}) => { item.toggle(); });",
        r#"const send = handler<{item: InstanceRef<Card>}, Pick<Reader, "cards">>(({item}, s) => {
  item.toggle(); s.cards.push({name: "Sent"}); item.toggle(); item.toggle();
});"#,
    );
    assert_ne!(source, CARDS);
    let [queue, directory] = compare(&source, 1, Press::Member, true).await;
    queue.commits();
    assert!(contains(&queue.frames[0].deltas[0].delta, "Sent"));
    assert_eq!(queue, directory);
}

#[tokio::test]
async fn a_called_member_uses_a_value_of_its_tab() {
    let source = CARDS
        .replace(
            "interface Pin {",
            "interface Pin { on: PerSession<Default<boolean, true>>;",
        )
        .replace("!s.pinned", "s.on");
    let [queue, directory] = compare(&source, 1, Press::Member, true).await;
    queue.commits();
    assert_eq!(queue, directory);
}

/// The browser gets the same rows and fields from both, for each instance that
/// the handler called and for its own.
#[tokio::test]
async fn called_members_leave_rows_and_fields_in_the_tab() {
    let source = CARDS
        .replace(
            "interface Pin {",
            "interface Pin { mark: PerSession<Default<string, \"none\">>; lines: PerSession<Default<{text: string}[], []>>;",
        )
        .replace(
            "s.pinned = !s.pinned;",
            r#"s.pinned = !s.pinned; s.mark = s.mark + "+";
  for (const line of s.lines) s.lines.remove(line);
  s.lines.push({text: "called"});"#,
        )
        .replace(
            "const send = handler<{item: InstanceRef<Card>}, {}>(({item}) => { item.toggle(); });",
            r#"const send = handler<{item: InstanceRef<Card>}, Pick<Reader, "mine">>(({item}, s) => {
  item.toggle(); s.mine.push({text: "sent"}); item.toggle();
});"#,
        )
        .replace(
            "interface Reader {",
            "interface Reader { mine: PerSession<Default<{text: string}[], []>>;",
        );
    let [queue, directory] = compare(&source, 1, Press::Member, true).await;
    queue.commits();
    for text in ["none++", "called", "sent"] {
        assert!(contains(&queue.frames[0].deltas[0].delta, text), "{text}");
    }
    assert_eq!(queue, directory);
}

/// A card whose verb fails if the person's own number is large, and a button that
/// calls it and stores a count.
fn guarded(number: u32, count: &str, send: &str) -> String {
    let source = CARDS
        .replace(
            "type PerSession,",
            "type PerSession, type PerUser, type Confidential, type CurrentPrincipal,",
        )
        .replace(
            "interface Pin {",
            &format!(
                r#"type Own = readonly [{{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}}];
interface Pin {{ limit: PerUser<Confidential<Default<number, {number}>, Own>>;"#
            ),
        )
        .replace(
            "s.pinned = !s.pinned;",
            r#"if (s.limit > 10) throw new Error("The limit is too large.");"#,
        )
        .replace(
            "interface Reader {",
            &format!("interface Reader {{ count: {count};"),
        )
        .replace(
            "const send = handler<{item: InstanceRef<Card>}, {}>(({item}) => { item.toggle(); });",
            &format!(
                r#"const send = handler<{{item: InstanceRef<Card>}}, Pick<Reader, "count">>(({{item}}, s) => {{ {send} }});"#
            ),
        );
    assert_ne!(source, CARDS);
    source
}

/// Everybody would learn from the count whether the limit is large.
#[tokio::test]
async fn a_shared_write_does_not_show_whether_a_private_value_fails_a_call() {
    for send in [
        "item.toggle(); s.count = s.count + 1;",
        "s.count = s.count + 1; item.toggle();",
    ] {
        for number in [1, 100] {
            let source = guarded(number, "Default<number, 0>", send);
            for result in compare(&source, 1, Press::Member, true).await {
                assert!(
                    matches!(result.outcome(), Outcome::Refused { .. }),
                    "{number}: {send}: {:?}",
                    result.outcome()
                );
                if number == 1 {
                    result.refuses(ReasonClass::Policy);
                }
            }
        }
    }
}

#[tokio::test]
async fn a_personal_write_commits_with_a_call_that_reads_a_private_value() {
    let count = "PerUser<Confidential<Default<number, 0>, Own>>";
    let send = "s.count = s.count + 1; item.toggle();";
    let [queue, directory] = compare(&guarded(1, count, send), 1, Press::Member, true).await;
    queue.commits();
    directory.commits();
    assert_eq!(queue.rows, directory.rows);
    for result in compare(&guarded(100, count, send), 1, Press::Member, true).await {
        assert!(matches!(result.outcome(), Outcome::Refused { .. }));
    }
}

/// What the caller read decides that there is a call, also if the called verb
/// ignores its argument.
#[tokio::test]
async fn a_called_verb_does_not_show_what_its_caller_read() {
    for number in [1, 100] {
        let source = guarded(
            number,
            &format!("PerUser<Confidential<Default<number, {number}>, Own>>"),
            "if (s.count > 10) item.toggle();",
        )
        .replace(
            r#"if (s.limit > 10) throw new Error("The limit is too large.");"#,
            "s.pinned = true;",
        );
        for result in compare(&source, 1, Press::Member, true).await {
            if number == 1 {
                result.commits();
            } else {
                result.refuses(ReasonClass::Policy);
            }
        }
    }
}

/// The person's own limit decides the outcome, so the receipt is theirs alone.
#[tokio::test]
async fn a_receipt_names_what_a_called_verb_read() {
    let count = "PerUser<Confidential<Default<number, 0>, Own>>";
    let public = guarded(1, count, "item.toggle();").replace("s.limit > 10", "s.pinned");
    for result in compare(&public, 1, Press::Member, true).await {
        result.commits();
        assert_eq!(result.observed, [Some(Label::default())]);
    }
    let person = Atom::User(socket::key(1).did().to_string());
    for (number, send) in [
        (1, "item.toggle();"),
        (100, "item.toggle();"),
        (100, "s.count = s.count + 1; item.toggle();"),
    ] {
        let source = guarded(number, count, send);
        for result in compare(&source, 1, Press::Member, true).await {
            let [Some(label)] = &result.observed[..] else {
                panic!("{number}: {send}: {:?}", result.observed)
            };
            assert_eq!(label.confidentiality, [vec![person.clone()]], "{send}");
            if number == 100 {
                result.refuses(ReasonClass::Handler);
            }
        }
    }
}

/// A verb that the handler calls next decides the event too.
#[tokio::test]
async fn a_later_call_decides_what_an_event_stores() {
    for (number, class) in [(1, ReasonClass::Policy), (100, ReasonClass::Handler)] {
        let source = guarded(number, "Default<number, 0>", "item.mark(); item.toggle();")
            .replace("toggle: Verb<void> }", "toggle: Verb<void>; mark: Verb<void> }")
            .replace(
                "export const Note =",
                "const mark = handler<void, Pin>((_, s) => { s.pinned = true; });\nexport const Note =",
            )
            .replace("toggle: toggle(s),", "toggle: toggle(s), mark: mark(s),");
        let [queue, directory] = compare(&source, 1, Press::Member, true).await;
        queue.refuses(class);
        directory.refuses(class);
        assert_eq!(queue.rows, directory.rows);
        let refused = queue;
        // Without the private limit, all of it is stored.
        let public = source.replace("s.limit > 10", "1 > 10");
        let [queue, directory] = compare(&public, 1, Press::Member, true).await;
        queue.commits();
        assert_ne!(queue.rows, refused.rows);
        assert_eq!(queue, directory);
    }
}

/// A tab's field has the readers that its type names, as any other field.
#[tokio::test]
async fn a_write_to_the_tab_beside_a_private_call_needs_the_persons_own_field() {
    for send in ["s.count = 1; item.toggle();", "item.toggle(); s.count = 1;"] {
        let own = "PerSession<Confidential<Default<number, 0>, Own>>";
        for result in compare(&guarded(1, own, send), 1, Press::Member, true).await {
            result.commits();
        }
        let open = "PerSession<Default<number, 0>>";
        for result in compare(&guarded(1, open, send), 1, Press::Member, true).await {
            result.refuses(ReasonClass::Policy);
        }
    }
}
