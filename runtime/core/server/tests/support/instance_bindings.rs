//! Directory instances opened by browser clients in a space with multiple bindings.

use super::*;
use super::{
    cross_space_verbs::{described, holds, plan_changed, refused, reply},
    observations::created,
    part_lookups::{Tab, times},
};
use commonfabric_core_abi::{administration::LockEdit, source::Diagnostic};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::{
    identity::Id,
    plan::{HandlerId, LineageId, RelationId},
};
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_store::{binding::Store, labels::LabelStore, schema};

const LIST: &str = r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{items:{title:string}[]}>)=>({
    items:s.items, [UI]: <div>{s.items.map(item=><p>{item.title}</p>)}</div>
}));
"#;

const CARD: &str = r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({
    title:s.title, [UI]: <p>{s.title}</p>
}));
"#;

pub(super) fn text(s: &str) -> Value {
    Value::text(&s.into())
}

pub(super) async fn pattern(owner: &mut Socket, target: Space, source: &str, n: u8) -> PlanLock {
    save_as(owner, target, source, n, source == CARD).await
}

/// Saves a pattern, with the lineage that `space_for_root` names if it is for
/// the root.
pub(super) async fn save_as(
    owner: &mut Socket,
    target: Space,
    source: &str,
    n: u8,
    root: bool,
) -> PlanLock {
    if root {
        let lock = PlanLock::new(hex::encode([42; 32])).unwrap();
        return save_with(owner, target, source, n, lock).await;
    }
    let (saved, _) = save(owner, target, source, None, options(n, Condition::First)).await;
    accepted(saved)
}

/// Saves a pattern with a lock of the author's choice.
pub(super) async fn save_with(
    owner: &mut Socket,
    target: Space,
    source: &str,
    n: u8,
    lock: PlanLock,
) -> PlanLock {
    let bundle = SourceBundle {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: Some(lock.to_json().unwrap().into_bytes()),
    };
    let message = SourceMessage::SavePattern {
        request_id: 4,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle,
    };
    let (saved, _) = save_message(owner, message, options(n, Condition::First)).await;
    accepted(saved)
}

#[track_caller]
fn accepted(saved: SaveResult) -> PlanLock {
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap()
}

pub(super) async fn instance(
    owner: &mut Socket,
    target: Space,
    lock: &PlanLock,
    n: u8,
    bindings: &[(&str, Value)],
) -> Space {
    let mut request = instantiate(
        target,
        lock,
        bindings
            .iter()
            .map(|(name, v)| {
                (
                    lock.exports.active[&format!("input:entry#Page.{name}")],
                    v.clone(),
                )
            })
            .collect(),
    );
    request.client_event_id = vec![n; 32];
    let reply = invoke_when_free(owner, request).await;
    let Value::Bytes(id) = result(&reply) else {
        panic!("{reply:?}")
    };
    (target.0, id.as_slice().try_into().unwrap())
}

/// Makes the root of a space that `save_first` created with one. The queue of
/// the space draws the pages of its root, also if they show instances.
pub(super) async fn root_instance(
    owner: &mut Socket,
    target: Space,
    lock: &PlanLock,
    n: u8,
) -> Space {
    let lineage = hex::decode(&lock.lineage).unwrap();
    let args = [
        (1, Value::Bytes(lineage)),
        (2, Value::Record(Default::default())),
        (3, Value::Bool(true)),
    ];
    let args = arguments(&args.into()).unwrap();
    let mut request = event(target, 2, SpaceVerbId::Instantiate, args, None);
    request.client_event_id = vec![n; 32];
    let reply = invoke_when_free(owner, request).await;
    let Value::Bytes(id) = result(&reply) else {
        panic!("{reply:?}")
    };
    (target.0, id.as_slice().try_into().unwrap())
}

/// Sends an event again for as long as another turn holds a provider's space.
/// The server says when.
pub(super) async fn invoke_when_free(owner: &mut Socket, request: EventMessage) -> FrameMessage {
    loop {
        let reply = invoke(owner, request.clone()).await;
        let Outcome::Busy { retry_after_ms } = reply.outcomes[0].kind else {
            return reply;
        };
        tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
    }
}

pub(super) fn items(lock: &PlanLock, title: &str) -> Value {
    let relation = lock.relations.active["entry#Page.items"];
    let field = lock.fields[&relation].active["title"];
    Value::Array(vec![Some(Value::Record([(field, text(title))].into()))])
}

/// Makes an instance the root of its space, whose genesis names its lineage.
pub(super) async fn designate(owner: &mut Socket, root: Space) {
    let designate = ClientMessage::DesignateRoot {
        space: root.0.to_vec(),
        instance: Some(root.1.to_vec()),
        client_event_id: vec![5; 32],
    };
    let reply = exchange(owner, designate.encode().unwrap()).await;
    let outcome = FrameMessage::decode_batch(&reply).unwrap().0;
    assert!(
        matches!(outcome.outcomes[0].kind, Outcome::Committed { .. }),
        "{outcome:?}"
    );
}

/// Subscribes to a view. Another turn can hold a space that the view reads, and
/// the server then says when to ask again.
pub(super) async fn open_view(tab: &mut Socket, request: Vec<u8>) -> ServerMessage {
    loop {
        let reply = ServerMessage::decode(&exchange(tab, request.clone()).await).unwrap();
        let ServerMessage::Refusal(RefusalMessage {
            reason: Refusal::Busy { retry_after_ms },
            ..
        }) = reply
        else {
            return reply;
        };
        tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
    }
}

pub(super) async fn open(
    server: &Server,
    viewer: u8,
    app: Space,
    lock: &PlanLock,
) -> ServerMessage {
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
    let view = lock.views.active["entry#Page.[UI]"];
    open_view(&mut tab, subscription(app.0, app.1, view)).await
}

#[track_caller]
fn shows(reply: ServerMessage, title: &str) -> FirstMessage {
    let ServerMessage::First(first) = reply else {
        panic!("{reply:?}")
    };
    assert_value(&first.rows, text(title));
    first
}

#[tokio::test]
async fn opening_a_web_presentation_preserves_the_explicit_default() {
    use commonfabric_core_abi::session::FIRST_VIEW;
    use commonfabric_core_ir::identity::Id;

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let source = r#"
import {pattern, type PatternState, UI as Display} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({
    [Display]: <p>{"default " + s.title}</p>,
    [Display.web]: <p>{"web " + s.title}</p>
}));
"#;
    let lock = pattern(&mut owner, space, source, 1).await;
    let app = instance(&mut owner, space, &lock, 2, &[("title", text("page"))]).await;
    let base = format!(
        "cf://{}/{}/{}",
        server.addr,
        did(&app.0),
        Id::from_bytes(app.1)
    );
    for (path, expected) in [
        ("", "web page"),
        ("/%5BUI%5D", "default page"),
        ("/%5BUI.web%5D", "web page"),
    ] {
        let address = format!("{base}{path}");
        let (mut tab, reply) = first_view::open(
            server.addr,
            app.1,
            first_view::engine_kind(),
            1,
            &[address.as_bytes()],
        )
        .await;
        assert!(
            matches!(reply, Control::Welcome { offers, .. } if offers.iter().any(|name| name == FIRST_VIEW))
        );
        let resolved = ResolvedMessage::decode(&receive(&mut tab).await).unwrap();
        assert!(
            matches!(resolved.result, Resolved::Found { entity, .. } if entity == app.1),
            "{resolved:?}"
        );
        let description = Described::decode(&receive(&mut tab).await).unwrap();
        for name in ["[UI]", "[UI.web]"] {
            assert!(description.exports.iter().any(
                |e| e.name == name && e.id == lock.views.active[&format!("entry#Page.{name}")]
            ));
        }
        shows(
            ServerMessage::decode(&receive(&mut tab).await).unwrap(),
            expected,
        );
    }
    server.stop().await;
}

#[tokio::test]
async fn removing_a_collection_owner_only_blocks_the_borrower() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let list = pattern(&mut owner, target, LIST, 1).await;
    let a = instance(
        &mut owner,
        target,
        &list,
        2,
        &[("items", items(&list, "source"))],
    )
    .await;
    let b = instance(&mut owner, target, &list, 3, &[("items", Value::Ref(a.1))]).await;
    let c = instance(
        &mut owner,
        target,
        &list,
        4,
        &[("items", items(&list, "independent"))],
    )
    .await;
    shows(open(&server, 1, b, &list).await, "source");
    let remove = event(target, 5, SpaceVerbId::Remove, one(a.1), None);
    assert_eq!(result(&invoke(&mut owner, remove).await), &Value::Unit);
    shows(open(&server, 1, c, &list).await, "independent");
    assert!(matches!(
        open(&server, 1, b, &list).await,
        ServerMessage::Refusal(_)
    ));
    server.stop().await;
}

pub(super) fn alice() -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(did(&id(1)))]],
        ..Default::default()
    }
}

/// Creates a space whose root is an instance of `CARD`.
pub(super) async fn space_for_root(owner: &mut Socket) -> Space {
    let mut space = genesis(10, 1, 7);
    space.genesis.root = Some(commonfabric_core_ir::plan::LineageId([42; 32]));
    space.genesis.sign(&key(10)).unwrap();
    (id(10), create(owner, &space).await)
}

/// The store of a space. A server with a `creation.json` has its own folder.
pub(super) fn database(dir: &Path, space: [u8; 32]) -> std::path::PathBuf {
    let folder = if dir.join("creation.json").exists() {
        "spaces/data"
    } else {
        "directory/data"
    };
    sharded_path(&dir.join(folder), space).join("space.sqlite")
}

/// Adds a label class to the store of a space that no server has open.
pub(super) fn intern(dir: &Path, space: [u8; 32], label: Label) -> u32 {
    let database = database(dir, space);
    let mut store = Store::open(database).unwrap();
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| tx.intern_class(label))
        .unwrap()
}

pub(super) async fn private_space(dir: &Path) -> (Server, Socket, Space, u32) {
    let server = Server::start(dir, 99).await;
    let mut owner = server.connect(1).await;
    let target = space_for_root(&mut owner).await;
    commit(
        &mut owner,
        target,
        10,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    server.stop().await;
    let class = intern(dir, target.0, alice());
    let server = Server::start(dir, 99).await;
    let owner = server.connect(1).await;
    (server, owner, target, class)
}

const PROVIDER: &str = r#"
import {pattern,handler,type PatternState,UI} from "@commonfabric/pattern-language";
type State = {items:{title?:string}[]};
const clear = handler<{},State>((_,s)=>{for (const item of s.items) item.title=undefined;});
const rename = handler<{},State>((_,s)=>{for (const item of s.items) item.title="updated";});
export const Page = pattern((s:PatternState<State>)=>({
    [UI]: <div><button onClick={clear(s)}>Clear</button><button onClick={rename(s)}>Rename</button></div>
}));
"#;

pub(super) struct FieldReference {
    pub target: Space,
    pub server: Server,
    provider: Space,
    list: PlanLock,
    plan: [u8; 32],
    pub consumer: Space,
    page: PlanLock,
}

impl FieldReference {
    async fn read(&self, viewer: u8) -> ServerMessage {
        open(&self.server, viewer, self.consumer, &self.page).await
    }

    pub(super) async fn writer(&self) -> Socket {
        let writer = socket::authenticate_url(format!("ws://{}/ws", self.server.addr), 1).await;
        socket::subscription(
            writer,
            self.provider.0.to_vec(),
            self.provider.1.to_vec(),
            false,
            self.list.views.active["entry#Page.[UI]"],
        )
        .await
        .0
    }

    pub(super) async fn write(&self, writer: &mut Socket, n: u8, handler: &str) {
        let mut write = event(self.provider, n, SpaceVerbId::Leave, vec![0; 4], None);
        write.handler = self.list.handlers.active[handler];
        write.plan = Some(self.plan);
        assert_eq!(result(&invoke(writer, write).await), &Value::Unit);
    }
}

/// The field that a linked input reads.
pub(super) struct FieldSource {
    pub instance: [u8; 32],
    pub relation: u32,
    pub row: [u8; 32],
    pub field: u32,
}

/// Creates an instance of `page` whose input `title` is linked to a field, in
/// the store of a space that no server has open.
fn linked_instance(
    store: Store,
    page: &PlanLock,
    label: Label,
    source: FieldSource,
) -> (core::SpaceInstance, [u8; 32]) {
    use commonfabric_core_ir::plan::InputId;
    use commonfabric_core_store::instances::{Binding, Link, Source};
    let local = *page
        .fields
        .values()
        .find_map(|fields| fields.active.get("title"))
        .unwrap();
    let mut space = core::SpaceInstance::open(store, true).unwrap();
    let link = Binding {
        source: Source::Reference(Link {
            instance: source.instance,
            relation: source.relation,
            row: source.row,
            field: source.field,
            label: space.admin_class(label).unwrap(),
            supplier: 0,
            writable: false,
        }),
        fields: [(local, source.field)].into(),
        allow_skip: false,
    };
    let input = InputId(page.exports.active["input:entry#Page.title"]);
    let session = core::Session {
        principal: PrincipalId(id(1)),
        session_signing_key: id(1),
        acts_for: false,
    };
    let view = space
        .instantiate_event(
            session,
            lineage(page),
            &[(input, link)].into(),
            false,
            now() as i64,
            Some((&[4; 32], 6)),
        )
        .unwrap();
    (space, *view.instance_id.as_bytes())
}

fn lineage(lock: &PlanLock) -> LineageId {
    LineageId(hex::decode(&lock.lineage).unwrap().try_into().unwrap())
}

pub(super) const LINKED_TITLE: &str = r#"
import {pattern,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:Text}>)=>({
    title:s.title, marked:(q:{mark:string})=>q.mark, [UI]: <p>{s.title}</p>
}));
"#;

pub(super) async fn field_reference(
    dir: &Path,
    edge_label: Label,
    field_label: Option<Label>,
) -> FieldReference {
    field_reference_for(dir, edge_label, field_label, LINKED_TITLE).await
}

async fn field_reference_for(
    dir: &Path,
    edge_label: Label,
    field_label: Option<Label>,
    source: &str,
) -> FieldReference {
    let server = Server::start(dir, 99).await;
    let (mut owner, target) = setup(&server).await;
    for reader in [2, 3] {
        commit(
            &mut owner,
            target,
            8 + reader,
            SpaceVerb::Grant(person(reader), Role::Reader),
        )
        .await;
    }
    let list = pattern(&mut owner, target, PROVIDER, 1).await;
    let a = instance(
        &mut owner,
        target,
        &list,
        2,
        &[("items", items(&list, "bound"))],
    )
    .await;
    let relation = list.relations.active["entry#Page.items"];
    let field = list.fields[&relation].active["title"];
    let page = pattern(&mut owner, target, source, 3).await;
    server.stop().await;
    let (b, provider_plan) = {
        let database = sharded_path(&dir.join("directory/data"), target.0).join("space.sqlite");
        let mut store = Store::open(database).unwrap();
        let key = schema::RelationKey {
            lineage: lineage(&list),
            relation: RelationId(relation),
        };
        let mut provider = store.read(|s| s.scan_relation(key)).unwrap().pop().unwrap();
        let joined = field_label
            .as_ref()
            .map(|label| commonfabric_core_kernel::join_labels(&edge_label, label));
        if let Some(label) = field_label {
            let class = LabelStore::open(&store)
                .unwrap()
                .write(&mut store, |tx| tx.intern_class(label))
                .unwrap();
            provider.field_labels.insert(field, class);
            store.write(|w| w.upsert(key, &provider)).unwrap();
        }
        let source = FieldSource {
            instance: a.1,
            relation,
            row: provider.id,
            field,
        };
        let (space, linked) = linked_instance(store, &page, edge_label, source);
        if let Some(joined) = joined {
            let labels = LabelStore::open(space.store()).unwrap();
            assert!(labels.find_class(&joined.try_into().unwrap()).is_none());
        }
        (
            (target.0, linked),
            space
                .creation_plan(PrincipalId(id(1)), lineage(&list))
                .unwrap()
                .0,
        )
    };
    let server = Server::start(dir, 99).await;
    FieldReference {
        target,
        server,
        provider: a,
        list,
        plan: provider_plan.0,
        consumer: b,
        page,
    }
}

#[tokio::test]
async fn a_range_of_linked_text_keeps_its_value_without_a_local_text_row() {
    let dir = tempfile::tempdir().unwrap();
    let page = r#"
import {handler,pattern,type PatternState,type Text,type TextRange,UI} from "@commonfabric/pattern-language";
type State = {title:Text; mark?:TextRange};
const stamp = handler<{},State>((_,s)=>{s.mark=s.title.range(1,3);});
export const Page = pattern((s:PatternState<State>)=>({
    stamp:stamp(s),
    [UI]:<p>{s.mark===undefined ? s.title : `marked ${s.mark.from} to ${s.mark.to}`}</p>
}));
"#;
    let link = field_reference_for(dir.path(), Label::default(), None, page).await;
    shows(link.read(1).await, "bound");
    let mut writer = socket::authenticate_url(format!("ws://{}/ws", link.server.addr), 1).await;
    super::part_lookups::call(&mut writer, link.consumer, "stamp", 8, vec![]).await;
    shows(link.read(1).await, "marked 1 to 3");
    link.server.stop().await;
}

#[tokio::test]
async fn a_read_only_field_recovers_after_the_provider_restores_it() {
    let dir = tempfile::tempdir().unwrap();
    let link = field_reference(dir.path(), alice(), None).await;
    shows(link.read(1).await, "bound");
    let mut writer = link.writer().await;
    link.write(&mut writer, 8, "entry#clear").await;
    assert!(matches!(link.read(1).await, ServerMessage::Refusal(_)));
    link.write(&mut writer, 9, "entry#rename").await;
    shows(link.read(1).await, "updated");
    link.server.stop().await;
}

/// What the server sends to a new session that continues a page from `positions`.
async fn resumed(
    server: &Server,
    viewer: u8,
    app: Space,
    lock: &PlanLock,
    (positions, plan): (Positions, [u8; 32]),
) -> ServerMessage {
    let request = subscription(app.0, app.1, lock.views.active["entry#Page.[UI]"]);
    let ClientMessage::Subscribe(mut request) = ClientMessage::decode(&request).unwrap() else {
        panic!("Expected a subscribe")
    };
    request.positions = Some(positions);
    request.held_plan_hashes = vec![plan];
    let request = ClientMessage::Subscribe(request).encode().unwrap();
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
    open_view(&mut tab, request).await
}

/// The plan that the first message of a page brought.
fn drawn_by(page: &FirstMessage) -> [u8; 32] {
    page.dictionaries.plans[4..36].try_into().unwrap()
}

/// The rows of a whole page, or the changes to them.
fn delivered(reply: ServerMessage) -> Vec<u8> {
    match reply {
        ServerMessage::First(first) => first.rows,
        ServerMessage::Frame(mut frame) => frame.deltas.remove(0).delta,
        reply => panic!("{reply:?}"),
    }
}

/// SERVER-18: a page that a person creates stores no value for a field of its own
/// before the first change to that field.
#[tokio::test]
async fn a_page_that_reconnects_shows_each_kind_of_field_of_its_own() {
    const SOURCE: &str = r#"
import {pattern,handler,type PatternState,type Default,type SCOPE,UI} from "@commonfabric/pattern-language";
type State = {
    text:SCOPE<Default<string,"empty">>; count:SCOPE<Default<number,0>>;
    open:SCOPE<Default<boolean,true>>; note?:SCOPE<string>;
};
const set = handler<void,State>((_,s)=>{s.text="full"; s.count=5; s.open=false; s.note="written";});
const clear = handler<void,State>((_,s)=>{s.text="empty"; s.count=0; s.open=true; s.note=undefined;});
export const Page = pattern((s:PatternState<State>)=>({set:set(s), clear:clear(s), [UI]: <div>
    <p>{`text ${s.text}`}</p>
    <p>{`count ${s.count}`}</p>
    <p>{`shop ${s.open ? "open" : "closed"}`}</p>
    <p>{`note ${s.note ?? "missing"}`}</p>
</div>}));
"#;
    let cleared = ["text empty", "count 0", "shop open", "note missing"];
    let set = ["text full", "count 5", "shop closed", "note written"];
    let mut wrong = Vec::new();
    for scope in ["PerSpace", "PerUser"] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut owner, target) = setup(&server).await;
        let page = pattern(&mut owner, target, &SOURCE.replace("SCOPE", scope), 1).await;
        let app = instance(&mut owner, target, &page, 2, &[]).await;
        let first = shows(open(&server, 1, app, &page).await, cleared[0]);
        let plan = drawn_by(&first);
        let mut positions = first.positions;
        let mut nonce = 3;
        for (missed, expected) in [
            (&["set"][..], &set[..]),
            (&["clear"][..], &cleared[..]),
            (&["set"][..], &set[..]),
            // The page shows these values already.
            (&["clear", "set"][..], &[] as &[&str]),
        ] {
            for name in missed {
                invoke_unit(&mut owner, app, name, nonce).await;
                nonce += 1;
            }
            let change = match resumed(&server, 1, app, &page, (positions, plan)).await {
                ServerMessage::Frame(mut frame) => frame.deltas.remove(0),
                whole => panic!("{scope} {missed:?}: {whole:?}"),
            };
            positions = change.positions;
            let rows = change.delta;
            let absent: Vec<_> = expected
                .iter()
                .filter(|shown| !contains_value(&rows, text(shown)))
                .collect();
            if !absent.is_empty() || expected.is_empty() && !rows.is_empty() {
                wrong.push(format!("{scope} {missed:?}: no {absent:?} in {rows:?}"));
            }
        }
        server.stop().await;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// SERVER-18: the history of the page's own rows does not hold the old value of
/// a field that belongs to another instance.
#[tokio::test]
async fn a_page_that_reconnects_shows_the_new_value_of_a_linked_field() {
    for label in [alice(), Label::default()] {
        let dir = tempfile::tempdir().unwrap();
        let link = field_reference(dir.path(), label.clone(), None).await;
        let page = shows(link.read(1).await, "bound");
        let mut writer = link.writer().await;
        link.write(&mut writer, 8, "entry#rename").await;
        let held = (page.positions, drawn_by(&page));
        let reply = resumed(&link.server, 1, link.consumer, &link.page, held).await;
        let debug = format!("{label:?}: {reply:?}");
        assert!(
            contains_value(&delivered(reply), text("updated")),
            "{debug}"
        );
        link.server.stop().await;
    }
}

#[tokio::test]
async fn a_page_that_reconnects_shows_the_value_that_an_input_was_bound_to() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let card = pattern(&mut owner, target, CARD, 11).await;
    let app = instance(&mut owner, target, &card, 12, &[("title", text("bound"))]).await;
    let page = shows(open(&server, 1, app, &card).await, "bound");
    let plan = drawn_by(&page);
    bind_title(&mut owner, target, app.1, &card, 13, text("updated")).await;
    let page = shows(
        resumed(&server, 1, app, &card, (page.positions, plan)).await,
        "updated",
    );
    // Only a page from before that change gets everything again.
    instance(&mut owner, target, &card, 14, &[("title", text("other"))]).await;
    match resumed(&server, 1, app, &card, (page.positions, plan)).await {
        ServerMessage::Frame(frame) => assert!(frame.deltas[0].delta.is_empty(), "{frame:?}"),
        whole => panic!("{whole:?}"),
    }
    server.stop().await;
}

/// An update that makes a field personal leaves the owner of a home without a
/// value of their own. Until their first change, they see the bound one.
#[tokio::test]
async fn a_home_that_reconnects_shows_the_value_that_an_input_was_bound_to() {
    use super::root_upgrades::{FIRST_SAVE, upgrade};

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let bindings = |lock: &PlanLock| {
        let title = lock.exports.active["input:entry#Page.title"];
        [(title, text("bound"))].into()
    };
    let (frame, card, space) = set_up_home(&server, &[("main.tsx", CARD)], bindings).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let home: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let personal = CARD
        .replace("type PatternState", "type PatternState,type PerUser")
        .replace("title:string", "title:PerUser<string>");
    let retired = [("relations", "entry#Page/PerSpace")];
    let card = upgrade(&mut owner, home.0, personal, &card, &retired, FIRST_SAVE).await;
    let page = shows(open(&server, 1, home, &card).await, "bound");
    bind_title(&mut owner, space, home.1, &card, 42, text("updated")).await;
    shows(open(&server, 1, home, &card).await, "updated");
    let held = (page.positions, drawn_by(&page));
    let reply = resumed(&server, 1, home, &card, held).await;
    assert_value(&delivered(reply), text("updated"));
    server.stop().await;
}

/// Changes to rows belong to the version of the pattern that drew the page. An
/// update leaves the space at its position, so another change has to follow it.
#[tokio::test]
async fn a_page_that_reconnects_after_an_update_gets_the_new_version() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let card = pattern(&mut owner, target, CARD, 11).await;
    let app = instance(&mut owner, target, &card, 12, &[("title", text("bound"))]).await;
    let page = shows(open(&server, 1, app, &card).await, "bound");
    let source = CARD.replace("<p>{s.title}</p>", "<p>{`new ${s.title}`}</p>");
    let updated = upgrade(&mut owner, target, &source, &card, 13, 1).await;
    assert!(
        matches!(updated, SaveResult::Accepted { .. }),
        "{updated:?}"
    );
    instance(&mut owner, target, &card, 14, &[("title", text("other"))]).await;
    let held = (page.positions, drawn_by(&page));
    let reply = resumed(&server, 1, app, &card, held).await;
    shows(reply, "new bound");
    server.stop().await;
}

/// A page holds a text from before its person left the team. It gets nothing
/// that was written while they were away from it.
#[tokio::test]
async fn a_page_that_reconnects_follows_who_is_in_the_team() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let reader = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 10, reader).await;
    let card = pattern(&mut owner, target, TEAM_CARD, 11).await;
    let bindings = [("team", team(2)), ("title", text("protected"))];
    let app = instance(&mut owner, target, &card, 12, &bindings).await;
    let page = shows(open(&server, 2, app, &card).await, "protected");
    let held = (page.positions, drawn_by(&page));

    let roster = card.exports.active["input:entry#Page.team"];
    bind_input(&mut owner, target, app.1, roster, 13, team(1)).await;
    bind_title(&mut owner, target, app.1, &card, 14, text("secret")).await;
    assert!(matches!(
        resumed(&server, 2, app, &card, held).await,
        ServerMessage::Refusal(_)
    ));

    bind_title(&mut owner, target, app.1, &card, 15, text("new title")).await;
    bind_input(&mut owner, target, app.1, roster, 16, team(2)).await;
    let rows = delivered(resumed(&server, 2, app, &card, held).await);
    assert_value(&rows, text("new title"));
    assert!(!contains_value(&rows, text("secret")));
    server.stop().await;
}

fn bound_labels(first: &FirstMessage) -> Vec<Label> {
    labels_of(first, "bound").unwrap()
}

/// The labels of the first text on a page that is `shown`.
fn labels_of(first: &FirstMessage, shown: &str) -> Option<Vec<Label>> {
    use commonfabric_core_protocol::payload::{Edit, decode_projection};
    let projection = decode_projection(&first.rows, false).unwrap();
    projection.values().flatten().find_map(|edit| match edit {
        Edit::Update { fields, .. } => fields
            .values()
            .flatten()
            .find(|f| f.value == Some(text(shown)))
            .map(|f| f.labels.clone()),
        _ => None,
    })
}

#[tokio::test]
async fn a_read_only_field_requires_both_the_edge_and_provider_clauses() {
    let dir = tempfile::tempdir().unwrap();
    let readers = |other| Label {
        confidentiality: vec![vec![Atom::User(did(&id(1))), Atom::User(did(&id(other)))]],
        ..Default::default()
    };
    let link = field_reference(dir.path(), readers(2), Some(readers(3))).await;
    let first = shows(link.read(1).await, "bound");
    let labels = bound_labels(&first);
    assert_eq!(labels.len(), 1);
    assert_eq!(labels[0].confidentiality.len(), 2);
    for viewer in [2, 3] {
        assert!(matches!(link.read(viewer).await, ServerMessage::Refusal(_)));
    }
    link.server.stop().await;
}

#[tokio::test]
async fn a_read_only_field_preserves_the_reference_label() {
    let dir = tempfile::tempdir().unwrap();
    let link = field_reference(dir.path(), alice(), None).await;
    let reader = socket::authenticate_url(format!("ws://{}/ws", link.server.addr), 1).await;
    let (mut reader, first) = socket::subscription(
        reader,
        link.consumer.0.to_vec(),
        link.consumer.1.to_vec(),
        false,
        link.page.views.active["entry#Page.[UI]"],
    )
    .await;
    assert_value(&first.rows, text("bound"));
    assert_eq!(bound_labels(&first), &[alice()]);
    let mut writer = link.writer().await;
    link.write(&mut writer, 8, "entry#rename").await;
    shows(link.read(1).await, "updated");
    let ServerMessage::Frame(update) = socket::receive(&mut reader).await else {
        panic!("Expected a field update")
    };
    assert_value(&update.deltas[0].delta, text("updated"));
    assert!(matches!(link.read(2).await, ServerMessage::Refusal(_)));
    link.server.stop().await;
}

const DIRECT: &str = r#"
import {pattern,type PatternState,type InstanceRef,UI} from "@commonfabric/pattern-language";
type Card = {title:string};
export const Page = pattern((s:PatternState<{card:InstanceRef<Card>}>)=>({[UI]: <p>{s.card.title}</p>}));
"#;

async fn direct_delta(reader: &mut Socket) -> Vec<u8> {
    only_delta(reader, 1).await
}

async fn only_delta(reader: &mut Socket, sub: u32) -> Vec<u8> {
    let ServerMessage::Frame(frame) =
        tokio::time::timeout(std::time::Duration::from_secs(8), socket::receive(reader))
            .await
            .unwrap()
    else {
        panic!("Expected provider update")
    };
    assert_eq!(frame.deltas.len(), 1);
    assert_eq!(frame.deltas[0].sub_id, sub);
    frame.deltas.into_iter().next().unwrap().delta
}

#[tokio::test]
async fn a_direct_instance_export_recovers_with_its_providers_field() {
    let dir = tempfile::tempdir().unwrap();
    let link = field_reference(dir.path(), alice(), None).await;
    let mut owner = link.server.connect(1).await;
    let target = link.target;
    let page = pattern(&mut owner, target, DIRECT, 15).await;
    let app = instance(
        &mut owner,
        target,
        &page,
        16,
        &[("card", Value::Ref(link.consumer.1))],
    )
    .await;
    let reader = socket::authenticate_url(format!("ws://{}/ws", link.server.addr), 1).await;
    let (mut reader, first) = socket::subscription(
        reader,
        app.0.to_vec(),
        app.1.to_vec(),
        false,
        page.views.active["entry#Page.[UI]"],
    )
    .await;
    assert_value(&first.rows, text("bound"));
    assert_eq!(bound_labels(&first), &[alice()]);
    assert!(matches!(
        open(&link.server, 2, app, &page).await,
        ServerMessage::Refusal(_)
    ));
    let mut writer = link.writer().await;
    link.write(&mut writer, 17, "entry#rename").await;
    assert_value(&direct_delta(&mut reader).await, text("updated"));
    link.write(&mut writer, 18, "entry#clear").await;
    assert_removed(&direct_delta(&mut reader).await);
    assert!(matches!(
        open(&link.server, 1, app, &page).await,
        ServerMessage::Refusal(_)
    ));
    link.write(&mut writer, 19, "entry#rename").await;
    assert_value(&direct_delta(&mut reader).await, text("updated"));
    shows(open(&link.server, 1, app, &page).await, "updated");
    link.server.stop().await;
}

#[tokio::test]
async fn a_direct_instance_reference_renders_the_provider_export() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let card = pattern(&mut owner, target, CARD, 1).await;
    let a = instance(&mut owner, target, &card, 2, &[("title", text("provider"))]).await;
    let page = pattern(&mut owner, target, DIRECT, 3).await;
    let b = instance(&mut owner, target, &page, 4, &[("card", Value::Ref(a.1))]).await;
    shows(open(&server, 1, b, &page).await, "provider");
    server.stop().await;
}

// A row holds the bare value of an optional field, or no value. The evaluator
// gives both in another form.
#[tokio::test]
async fn a_reader_takes_the_optional_fields_that_its_provider_exports_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let provider = r#"
import {pattern,handler,type PatternState} from "@commonfabric/pattern-language";
type State = {title?:string;room?:{name:string;size?:string}};
const clear = handler<void,State>((_,s)=>{s.title=undefined;s.room=undefined;});
export const Page = pattern((s:PatternState<State>)=>({clear:clear(s), title:s.title, room:s.room}));
"#;
    let reader = r#"
import {pattern,type PatternState,type InstanceRef,UI} from "@commonfabric/pattern-language";
type Card = {title?:string;room?:{name:string;size?:string}};
export const Page = pattern((s:PatternState<{card:InstanceRef<Card>}>)=>({
    [UI]: <p>{`${s.card.title ?? "untitled"}, ${s.card.room?.name ?? "nowhere"}, ${s.card.room?.size ?? "any"}`}</p>
}));
"#;
    let card = pattern(&mut owner, target, provider, 1).await;
    let page = pattern(&mut owner, target, reader, 2).await;
    let room = |fields: &[&str]| Value::Record((0..).zip(fields.iter().map(|f| text(f))).collect());
    let empty = "untitled, nowhere, any";
    let cases = [
        (vec![], empty),
        (vec![("room", room(&["Attic"]))], "untitled, Attic, any"),
        (
            vec![("title", text("Bosch")), ("room", room(&["Cellar", "9"]))],
            "Bosch, Cellar, 9",
        ),
    ];
    for (n, (bindings, expected)) in (3..).step_by(3).zip(cases) {
        let source = instance(&mut owner, target, &card, n, &bindings).await;
        let bindings = [("card", Value::Ref(source.1))];
        let app = instance(&mut owner, target, &page, n + 1, &bindings).await;
        shows(open(&server, 1, app, &page).await, expected);
        invoke_unit(&mut owner, source, "clear", n + 2).await;
        shows(open(&server, 1, app, &page).await, empty);
    }
    server.stop().await;
}

// A record holds the bare value of an optional field, at every depth. The
// provider's value arrives in another form.
#[tokio::test]
async fn a_reader_passes_an_optional_export_on_in_the_records_of_a_list() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let provider = r#"
import {pattern,handler,type PatternState} from "@commonfabric/pattern-language";
type State = {picture?:string};
const clear = handler<void,State>((_,s)=>{s.picture=undefined;});
export const Page = pattern((s:PatternState<State>)=>({clear:clear(s), picture:s.picture}));
"#;
    let reader = r#"
import {pattern,type PatternState,type InstanceRef,UI} from "@commonfabric/pattern-language";
type File = {file?:string};
type Item = {kind:"file";file?:string} | {kind:"none"};
type Shown = {file?:string;inner:File;all:File[];item:Item};
type Book = {cover:InstanceRef<{picture?:string}>};
export const Page = pattern((s:PatternState<{books:Book[]}>)=>{
    const shown = s.books.map(({cover}): Shown=>({
        file:cover.picture, inner:{file:cover.picture}, all:[{file:cover.picture}],
        item:{kind:"file",file:cover.picture},
    }));
    return {shown, [UI]: <div>{shown.map(b=><p>{
        `${b.file ?? "none"}, ${b.inner.file ?? "none"}, ${b.all.at(0)?.file ?? "none"}, ${b.item.kind==="file" ? b.item.file ?? "none" : ""}`
    }</p>)}</div>};
});
"#;
    let cover = pattern(&mut owner, target, provider, 1).await;
    let page = pattern(&mut owner, target, reader, 2).await;
    let relation = page.relations.active["entry#Page.books"];
    let field = page.fields[&relation].active["cover"];
    let source = instance(&mut owner, target, &cover, 3, &[("picture", text("a.png"))]).await;
    let books = Value::Array(vec![Some(Value::Record(
        [(field, Value::Ref(source.1))].into(),
    ))]);
    let app = instance(&mut owner, target, &page, 4, &[("books", books)]).await;
    let shown = page.views.active["entry#Page.shown"];
    let read = rows(&mut owner, app, shown, None).await;
    let file: Vec<u8> = "a.png".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let count = |rows: &[u8]| rows.windows(10).filter(|part| *part == file).count();
    assert_eq!(count(&read), 4, "{read:?}");
    shows(
        open(&server, 1, app, &page).await,
        "a.png, a.png, a.png, a.png",
    );
    invoke_unit(&mut owner, source, "clear", 5).await;
    assert_eq!(count(&rows(&mut owner, app, shown, None).await), 0);
    shows(open(&server, 1, app, &page).await, "none, none, none, none");
    server.stop().await;
}

// A handler computes each optional argument of a call. The receiver gets it in
// the form that an event from a page has.
#[tokio::test]
async fn a_handler_sends_optional_arguments_to_a_verb_of_another_instance() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let provider = r#"
import {pattern,handler,type Default,type PatternState} from "@commonfabric/pattern-language";
type Card = {text:string;tag?:string};
type State = {shown:Default<string,"empty">};
const set = handler<{id:string;note?:string;card?:Card},State>(({id,note,card},s)=>{
    s.shown = `${id} ${note ?? "none"} ${card?.text ?? "none"} ${card?.tag ?? "none"}`;
});
export const Page = pattern((s:PatternState<State>)=>({set:set(s), shown:s.shown}));
"#;
    let sender = r#"
import {pattern,handler,UI,type InstanceRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Card = {text:string;tag?:string};
type Board = {shown:string;set:Verb<{id:string;note?:string;card?:Card}>};
type State = {board:InstanceRef<Board>;draft?:string};
const send = handler<void,State>((_,s)=>{
    s.board.set({id:"a", note:s.draft, card:s.draft===undefined ? undefined : {text:"b",tag:s.draft}});
});
const clear = handler<void,State>((_,s)=>{s.draft=undefined;});
export const Page = pattern((s:PatternState<State>)=>({send:send(s), clear:clear(s), [UI]:<p>{s.board.shown}</p>}));
"#;
    let board = pattern(&mut owner, target, provider, 1).await;
    let page = pattern(&mut owner, target, sender, 2).await;
    let source = instance(&mut owner, target, &board, 3, &[]).await;
    let bindings = [("board", Value::Ref(source.1)), ("draft", text("x"))];
    let app = instance(&mut owner, target, &page, 4, &bindings).await;
    shows(open(&server, 1, app, &page).await, "empty");
    invoke_unit(&mut owner, app, "send", 5).await;
    shows(open(&server, 1, app, &page).await, "a x b x");
    invoke_unit(&mut owner, app, "clear", 6).await;
    invoke_unit(&mut owner, app, "send", 7).await;
    shows(open(&server, 1, app, &page).await, "a none none none");
    server.stop().await;
}

/// The verb numbers its arguments in the order of their names.
const TRANSFERS: &str = r#"
import {pattern,handler,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {shown:Default<string,"none">};
const transfer = handler<{from:string;to:string},State>(({from,to},s)=>{
    s.shown = `${from} to ${to}`;
});
export const Board = pattern((s:PatternState<State>)=>({transfer:transfer(s), shown:s.shown}));
"#;

/// Calls `transfer` of another instance. `names` are those of the sender and
/// of the receiver.
fn transferring(names: [&str; 2]) -> String {
    r#"
import {pattern,handler,UI,type InstanceRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Board = {shown:string;transfer:Verb<{FROM:string;TO:string}>};
type State = {board:InstanceRef<Board>};
const send = handler<void,State>((_,s)=>{s.board.transfer({FROM:"Ann", TO:"Bob"});});
export const Page = pattern((s:PatternState<State>)=>({
    send:send(s),
    [UI]:<div><p>{s.board.shown}</p><button onClick={send(s)}>Send</button></div>
}));
"#
    .replace("FROM", names[0])
    .replace("TO", names[1])
}

/// Two connected instances: the one with `transfer`, and the one that calls it.
struct Connected {
    _dir: tempfile::TempDir,
    server: Server,
    owner: Socket,
    target: Space,
    board: PlanLock,
    page: PlanLock,
    app: Space,
}

impl Connected {
    async fn new(names: [&str; 2]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut owner, target) = setup(&server).await;
        let board = pattern(&mut owner, target, TRANSFERS, 1).await;
        let page = pattern(&mut owner, target, &transferring(names), 2).await;
        let source = instance(&mut owner, target, &board, 3, &[]).await;
        let bindings = [("board", Value::Ref(source.1))];
        let app = instance(&mut owner, target, &page, 4, &bindings).await;
        Self {
            _dir: dir,
            server,
            owner,
            target,
            board,
            page,
            app,
        }
    }

    async fn send(&mut self, n: u8) -> Outcome {
        let send = unit_event(&mut self.owner, self.app, "send", n).await;
        reply(&mut self.owner, send).await
    }

    /// Person 2 opens the page and presses its button.
    async fn press(&mut self, n: u8) -> Outcome {
        let mut press = unit_event(&mut self.owner, self.app, "send", n).await;
        press.handler = self.page.handlers.active["entry#send"];
        let url = format!("ws://{}/ws", self.server.addr);
        let mut tab = socket::authenticate_url(url, 2).await;
        let view = self.page.views.active["entry#Page.[UI]"];
        open_view(&mut tab, subscription(self.app.0, self.app.1, view)).await;
        reply(&mut tab, press).await
    }

    async fn shows(&self, text: &str) {
        shows(open(&self.server, 1, self.app, &self.page).await, text);
    }

    /// Saves a new version of one of the two patterns. Returns the notices.
    async fn save(&mut self, lock: &PlanLock, source: &str, n: u8) -> Vec<Diagnostic> {
        let options = options(n, Condition::ExpectedRevision(1));
        let (saved, _) = save_next(&mut self.owner, self.target, source, lock, options).await;
        let SaveResult::Accepted { diagnostics, .. } = saved else {
            panic!("{saved:?}")
        };
        diagnostics
    }
}

/// XSPACE-37, XSPACE-38. The renamed arguments have the numbers and types of
/// the earlier ones, but in the other order.
#[tokio::test]
async fn a_call_fails_until_both_patterns_use_the_same_argument_names() {
    let mut connected = Connected::new(["from", "to"]).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut connected.owner, connected.target, 11, grant).await;
    assert_eq!(refused(&connected.send(5).await), None);
    connected.shows("Ann to Bob").await;
    let hidden = connected.press(12).await;
    let writer = Some(ReasonClass::Role(Role::Writer));
    assert_eq!(refused(&hidden), writer, "{hidden:?}");

    let renamed = TRANSFERS
        .replace("{from:string;to:string}", "{receiver:string;sender:string}")
        .replace("({from,to},s)", "({receiver,sender},s)")
        .replace("${from} to ${to}", "${sender} sent to ${receiver}");
    let board = connected.board.clone();
    let mut check = options(6, Condition::ExpectedRevision(1));
    check.check = true;
    let (owner, target) = (&mut connected.owner, connected.target);
    let (_, checked) = save_next(owner, target, &renamed, &board, check).await;
    let saved = connected.save(&board, &renamed, 7).await;
    for notices in [&checked.check_notices, &saved] {
        let [notice] = notices.as_slice() else {
            panic!("{notices:?}")
        };
        assert_eq!(notice.rule, "XSPACE-38");
        assert!(
            notice
                .message
                .starts_with("The arguments of 'transfer' in 'Board' have other names in 'Page'."),
            "{notice:?}"
        );
    }
    let called = connected.send(8).await;
    assert!(plan_changed(&called), "{called:?}");
    connected.shows("Ann to Bob").await;
    // Readers may call the verb, so they also learn when its arguments change.
    let changed = connected.press(13).await;
    assert!(plan_changed(&changed), "{changed:?}");

    // The caller's contract of the board has another name in the lock now. It keeps
    // its number, which the connection has, without a decision of the author.
    let page = connected.page.clone();
    let caller = transferring(["sender", "receiver"]);
    let notices = connected.save(&page, &caller, 9).await;
    let mut rules = notices.iter().map(|notice| notice.rule.as_str());
    assert!(rules.all(|rule| rule != "XSPACE-38"), "{notices:?}");
    assert_eq!(refused(&connected.send(10).await), None);
    connected.shows("Ann sent to Bob").await;
    connected.server.stop().await;
}

/// XSPACE-38. The new argument sorts before the others, so each number of the
/// caller belongs to another argument.
#[tokio::test]
async fn a_call_goes_on_when_its_verb_gets_an_optional_argument() {
    let mut connected = Connected::new(["from", "to"]).await;
    let wider = TRANSFERS
        .replace("{from:string;", "{amount?:number;from:string;")
        .replace("({from,to},s)", "({amount,from,to},s)")
        .replace("${from} to ${to}", "${from} to ${to} ${amount ?? 0}");
    let board = connected.board.clone();
    assert_eq!(connected.save(&board, &wider, 5).await, []);
    assert_eq!(refused(&connected.send(6).await), None);
    connected.shows("Ann to Bob 0").await;
    connected.server.stop().await;
}

/// XSPACE-37. The new argument has the number and the type of the one that the
/// caller names, and the verb still has that one under another number.
#[tokio::test]
async fn a_call_without_a_new_required_argument_fails() {
    let mut connected = Connected::new(["from", "to"]).await;
    let signed = TRANSFERS
        .replace(
            "{from:string;to:string}",
            "{author:string;from:string;to?:string}",
        )
        .replace("({from,to},s)", "({author,from,to},s)")
        .replace(
            "${from} to ${to}",
            "${author}: ${from} to ${to ?? \"nobody\"}",
        );
    let board = connected.board.clone();
    let notices = connected.save(&board, &signed, 5).await;
    assert!(
        matches!(&notices[..], [notice] if notice.rule == "XSPACE-38"),
        "{notices:?}"
    );
    let called = connected.send(6).await;
    assert!(plan_changed(&called), "{called:?}");
    connected.shows("none").await;
    connected.server.stop().await;
}

/// XSPACE-38. Two patterns whose arguments agree only in number and type can be
/// connected, and the page opens. The call does not guess what goes where.
#[tokio::test]
async fn a_call_with_other_argument_names_than_its_verb_fails() {
    let mut connected = Connected::new(["a", "b"]).await;
    connected.shows("none").await;
    let called = connected.send(5).await;
    assert!(plan_changed(&called), "{called:?}");
    connected.shows("none").await;
    connected.server.stop().await;
}

#[tokio::test]
async fn saving_changed_source_keeps_the_value_and_author_and_installs_the_new_writer() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = r#"
import {pattern, handler, principalOf, type PatternState, type AuthoredByCurrentUser,
    type WriteAuthorizedBy} from '@commonfabric/pattern-language';
type State = {name?: AuthoredByCurrentUser<WriteAuthorizedBy<string, typeof add>>};
const add = handler<void,State>((_,s)=>{ s.name = "Ada"; });
export const Page = pattern((s: PatternState<State>, {viewer}) => ({
    add: add(s), name: `${s.name ?? "none"} ${principalOf(s.name, "authored-by") === viewer}`
}));
"#;
    let lock = pattern(&mut owner, target, source, 1).await;
    let app = instance(&mut owner, target, &lock, 2, &[]).await;
    commit(
        &mut owner,
        target,
        10,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    let mut writer = server.connect(2).await;
    invoke_unit(&mut writer, app, "add", 3).await;
    let changed = source.replace("Ada", "Grace");
    let next = accepted(upgrade(&mut owner, target, &changed, &lock, 4, 1).await);
    let view = next.views.active["entry#Page.name"];
    assert_value(&rows(&mut writer, app, view, None).await, text("Ada true"));
    assert_value(&rows(&mut owner, app, view, None).await, text("Ada false"));
    invoke_unit(&mut owner, app, "add", 5).await;
    assert_value(&rows(&mut owner, app, view, None).await, text("Grace true"));
    server.stop().await;
}

// A computed value has no author, even if it equals the stored one.
#[tokio::test]
async fn an_optional_export_keeps_its_author_only_if_it_is_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let provider = r#"
import {pattern, handler, type PatternState, type AuthoredByCurrentUser,
    type WriteAuthorizedBy} from '@commonfabric/pattern-language';
type State = {name?: AuthoredByCurrentUser<WriteAuthorizedBy<string, typeof add>>};
const add = handler<void,State>((_,s)=>{ s.name = "Ada"; });
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s), name: s.name, copy: s.name === undefined ? undefined : `${s.name}`
}));
"#;
    let reader = r#"
import {pattern, principalOf, type PatternState, type InstanceRef} from '@commonfabric/pattern-language';
type Card = {name?: string; copy?: string};
export const Page = pattern((s: PatternState<{card: InstanceRef<Card>}>, {viewer}) => ({
    name: `${s.card.name ?? "none"} ${principalOf(s.card.name, "authored-by") === viewer}`,
    copy: `${s.card.copy ?? "none"} ${principalOf(s.card.copy, "authored-by") === viewer}`
}));
"#;
    let card = pattern(&mut owner, target, provider, 1).await;
    let source = instance(&mut owner, target, &card, 2, &[]).await;
    invoke_unit(&mut owner, source, "add", 3).await;
    let page = pattern(&mut owner, target, reader, 4).await;
    let bindings = [("card", Value::Ref(source.1))];
    let app = instance(&mut owner, target, &page, 5, &bindings).await;
    for (field, expected) in [("name", "Ada true"), ("copy", "Ada false")] {
        let view = page.views.active[&format!("entry#Page.{field}")];
        assert_value(&rows(&mut owner, app, view, None).await, text(expected));
    }
    server.stop().await;
}

// The policy of a field also covers the fact that it has no value.
#[tokio::test]
async fn an_optional_export_without_a_value_keeps_the_policy_of_its_field() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 10, grant).await;
    let provider = r#"
import {pattern,type PatternState,type Confidential} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State = {title?:Confidential<string,Owner>};
export const Page = pattern((s:PatternState<State>):{heading?:Confidential<string,Owner>}=>({heading:s.title}));
"#
    .replace("OWNER", &did(&id(1)));
    let reader = r#"
import {pattern,type PatternState,type InstanceRef,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{card:InstanceRef<{heading?:string}>}>)=>({
    [UI]: <p>{s.card.heading ?? "untitled"}</p>
}));
"#;
    let card = pattern(&mut owner, target, &provider, 1).await;
    let page = pattern(&mut owner, target, reader, 2).await;
    let source = instance(&mut owner, target, &card, 3, &[]).await;
    let bindings = [("card", Value::Ref(source.1))];
    let app = instance(&mut owner, target, &page, 4, &bindings).await;
    shows(open(&server, 1, app, &page).await, "untitled");
    match open(&server, 2, app, &page).await {
        ServerMessage::First(first) => assert!(!contains_value(&first.rows, text("untitled"))),
        ServerMessage::Refusal(_) => {}
        reply => panic!("{reply:?}"),
    }
    server.stop().await;
}

#[tokio::test]
async fn a_shared_row_keeps_each_users_selection() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        10,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,type PerUser,UI} from "@commonfabric/pattern-language";
type State = {items:{title:string;selected:PerUser<Default<boolean,false>>}[]};
const select = handler<void,State>((_,s)=>{for (const item of s.items) item.selected=true;});
export const Page = pattern((s:PatternState<State>)=>({
    select:select(s), [UI]: <div>{s.items.map(item=><p>{item.selected?"selected":"clear"}</p>)}</div>
}));
"#;
    let page = pattern(&mut owner, target, source, 1).await;
    let app = instance(
        &mut owner,
        target,
        &page,
        2,
        &[("items", items(&page, "shared"))],
    )
    .await;
    shows(open(&server, 1, app, &page).await, "clear");
    let mut reader = server.connect(2).await;
    invoke_unit(&mut reader, app, "select", 3).await;
    shows(open(&server, 1, app, &page).await, "clear");
    shows(open(&server, 2, app, &page).await, "selected");
    server.stop().await;

    // A directory instance shares the table of a configured collection.
    // Its personal fields spend none of that collection's allowance.
    use commonfabric_core_ir::identity::SiteId;
    use commonfabric_core_store::events::PrincipalId;
    let path = database(dir.path(), target.0);
    let db = rusqlite::Connection::open(&path).unwrap();
    let (site, actor) = db
        .query_row("SELECT site,partition FROM owner_state", [], |row| {
            Ok((SiteId(row.get(0)?), PrincipalId(row.get(1)?)))
        })
        .unwrap();
    drop(db);
    let store = Store::open(path).unwrap();
    let relation = schema::RelationKey {
        lineage: lineage(&page),
        relation: RelationId(page.relations.active["entry#Page.items"]),
    };
    let charge = |instance, configured, deletes: &[_]| {
        store
            .read(|s| {
                s.personal_column_bytes(relation, site, (instance, configured), actor, &[], deletes)
            })
            .unwrap()
    };
    assert!(charge(app.1, false, &[]) > 0);
    assert_eq!(charge([0; 32], true, &[]), 0);
    let row = store.read(|s| s.scan_relation(relation)).unwrap().remove(0);
    assert_eq!(charge(app.1, false, &[(relation, row.id)]), 0);
}

/// Each row has two texts: `note` belongs to a person, and `draft` to a session.
/// `TEXT` stands for their type.
const PERSONAL_TEXT: &str = r#"
import {pattern,handler,type PatternState,type Default,type PerSession,type PerUser,type Text,UI} from "@commonfabric/pattern-language";
type Item = {title:string;note:PerUser<Default<TEXT,"nothing">>;draft:PerSession<Default<TEXT,"empty">>};
type State = {items:Default<Item[],[]>;copy:Default<string,"none">};
const add = handler<void,State>((_,s)=>{s.items.push({title:"item"});});
const write = handler<void,State>((_,s)=>{for(const item of s.items) {item.note="private"; item.draft="typed";}});
const extend = handler<void,State>((_,s)=>{for(const item of s.items) {item.note=`${item.note} text`; item.draft=`${item.draft} text`;}});
const publish = handler<void,State>((_,s)=>{for(const item of s.items) s.copy=`${item.note} and ${item.draft}`;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), write:write(s), extend:extend(s), publish:publish(s), items:s.items,
    texts:s.items.map(item=>({note:item.note,draft:item.draft})),
    [UI]: <div>{s.copy}{s.items.map(item=><p>{item.note}<b>{item.draft}</b></p>)}</div>
}));
"#;

/// What a handler assigns to a field of one person or one session stays out of
/// the row that everyone reads, also if the field is a collaborative `Text`.
#[tokio::test]
async fn an_assigned_personal_text_reaches_no_one_else() {
    for text in ["Text", "string"] {
        assign_personal_text(&PERSONAL_TEXT.replace("TEXT", text)).await;
    }
}

async fn assign_personal_text(source: &str) {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 10, grant).await;
    let page = pattern(&mut owner, target, source, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    let view = page.views.active["entry#Page.[UI]"];
    let texts = page.views.active["entry#Page.texts"];
    let own = exchange(&mut owner, subscription(app.0, app.1, view)).await;
    shows(ServerMessage::decode(&own).unwrap(), "none");
    invoke_unit(&mut owner, app, "add", 3).await;
    for (nonce, name, note, draft) in [
        (4, "write", "private", "typed"),
        (5, "extend", "private text", "typed text"),
    ] {
        invoke_unit(&mut owner, app, name, nonce).await;
        let own = rows(&mut owner, app, texts, None).await;
        assert_value(&own, text(note));
        assert_value(&own, text(draft));
        let other_tab = shows(open(&server, 1, app, &page).await, note);
        assert_value(&other_tab.rows, text("empty"));
        let other_person = shows(open(&server, 2, app, &page).await, "nothing");
        assert_value(&other_person.rows, text("empty"));
        let read = rows(&mut server.connect(2).await, app, texts, None).await;
        assert_value(&read, text("nothing"));
        assert_value(&read, text("empty"));
        assert!(!contains_value(&read, text(note)) && !contains_value(&read, text(draft)));
    }
    server.stop().await;
    server = Server::start(dir.path(), 99).await;
    shows(open(&server, 1, app, &page).await, "private text");
    let other_person = shows(open(&server, 2, app, &page).await, "nothing");
    assert_value(&other_person.rows, text("empty"));
    server.stop().await;
}

/// An earlier server stored such a text in the row that everyone reads.
#[tokio::test]
async fn a_personal_text_in_a_shared_row_reaches_no_one() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(3), Role::Reader);
    commit(&mut owner, target, 10, grant).await;
    let source = PERSONAL_TEXT.replace("TEXT", "Text");
    let page = pattern(&mut owner, target, &source, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    invoke_unit(&mut owner, app, "add", 3).await;
    let reader = pattern(&mut owner, target, LINKED_TITLE, 9).await;
    server.stop().await;

    let database = sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite");
    let mut store = Store::open(&database).unwrap();
    let number = page.relations.active["entry#Page.items"];
    let relation = schema::RelationKey {
        lineage: lineage(&page),
        relation: RelationId(number),
    };
    let mut stored = store.read(|s| s.scan_relation(relation)).unwrap();
    let mut row = stored.pop().unwrap();
    for name in ["note", "draft"] {
        let field = page.fields[&number].active[name];
        row.fields
            .insert(field, schema::Value::Text(b"leaked".to_vec()));
    }
    store.write(|tx| tx.upsert(relation, &row)).unwrap();
    let source = |name: &str| FieldSource {
        instance: app.1,
        relation: number,
        row: row.id,
        field: page.fields[&number].active[name],
    };
    let (_, linked) = linked_instance(store, &reader, Label::default(), source("note"));

    let server = Server::start(dir.path(), 99).await;
    let items = (app, page.views.active["entry#Page.items"]);
    for person in [1, 3] {
        let link = shows(
            open(&server, person, (target.0, linked), &reader).await,
            "nothing",
        );
        assert!(!contains_value(&link.rows, text("leaked")));
        let first = shows(open(&server, person, app, &page).await, "nothing");
        let texts = page.views.active["entry#Page.texts"];
        let mut tab = server.connect(person).await;
        for read in [
            first.rows,
            rows(&mut tab, app, texts, None).await,
            by_address(&server, &mut tab, target, items, row.id).await,
        ] {
            assert_value(&read, text("nothing"));
            assert_value(&read, text("empty"));
            assert!(!contains_value(&read, text("leaked")));
        }
    }
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "publish", 4).await;
    shows(open(&server, 3, app, &page).await, "nothing and empty");

    // A row that is read by its address has the reader's own text.
    invoke_unit(&mut owner, app, "write", 5).await;
    for (person, note) in [(1, "private"), (3, "nothing")] {
        let mut tab = server.connect(person).await;
        let read = by_address(&server, &mut tab, target, items, row.id).await;
        assert_value(&read, text(note));
    }
    // The second person may read the space for the first, but has no text there.
    let url = format!("ws://{}/ws", server.addr);
    let grant = super::observations::read_grant(10, false);
    let (mut tab, _) = socket::open_with_reader(url, 2, socket::browser(), Some(&grant)).await;
    let read = by_address(&server, &mut tab, target, items, row.id).await;
    assert_value(&read, text("nothing"));

    by_address(&server, &mut owner, target, items, row.id).await;
    for (nonce, name, linked) in [(6, "title", true), (7, "note", false), (8, "draft", false)] {
        let reply = link(&mut owner, target, &reader, source(name), nonce).await;
        let refusal = refused(&reply.replies[0].kind);
        if !linked {
            let unsupported = ReasonClass::Unsupported(Unsupported::Linked);
            assert_eq!(refusal, Some(unsupported), "{name}");
            continue;
        }
        // The old instance does not keep a new one from its row.
        let app = (target.0, created(&reply));
        for person in [1, 3] {
            shows(open(&server, person, app, &reader).await, "item");
        }
    }
    server.stop().await;
}

/// An existing link to a personal field gives every reader the declared default.
#[tokio::test]
async fn an_instance_with_a_link_to_a_personal_field_shows_the_default() {
    for (name, shown, next) in [("note", "nothing", "not yet"), ("draft", "empty", "blank")] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut owner, target) = setup(&server).await;
        let grant = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut owner, target, 10, grant).await;
        let source = PERSONAL_TEXT.replace("TEXT", "Text");
        let page = pattern(&mut owner, target, &source, 1).await;
        let app = instance(&mut owner, target, &page, 2, &[]).await;
        invoke_unit(&mut owner, app, "add", 3).await;
        let reader = pattern(&mut owner, target, LINKED_TITLE, 9).await;
        server.stop().await;

        let relation = page.relations.active["entry#Page.items"];
        let key = schema::RelationKey {
            lineage: lineage(&page),
            relation: RelationId(relation),
        };
        let database =
            sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite");
        let store = Store::open(&database).unwrap();
        let edge = FieldSource {
            instance: app.1,
            relation,
            row: store.read(|s| s.scan_relation(key)).unwrap()[0].id,
            field: page.fields[&relation].active[name],
        };
        let (space, linked) = linked_instance(store, &reader, Label::default(), edge);
        drop(space);
        let linked = (target.0, linked);

        let server = Server::start(dir.path(), 99).await;
        for person in [1, 2] {
            let opened = open(&server, person, linked, &reader).await;
            shows(opened, shown);
        }
        let mut owner = server.connect(1).await;
        invoke_unit(&mut owner, app, "write", 4).await;
        let texts = page.views.active["entry#Page.texts"];
        // Even the session that owns the draft reads the default through the link.
        assert_value(&rows(&mut owner, app, texts, None).await, text("typed"));
        let title = reader.views.active["entry#Page.title"];
        assert_value(&rows(&mut owner, linked, title, None).await, text(shown));
        for (person, own) in [(1, "private"), (2, "nothing")] {
            let opened = open(&server, person, linked, &reader).await;
            shows(opened, shown);
            let mut tab = server.connect(person).await;
            assert_value(&rows(&mut tab, app, texts, None).await, text(own));
        }
        let source = source.replace(shown, next);
        let saved = upgrade(&mut owner, target, &source, &page, 5, 1).await;
        assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
        for person in [1, 2] {
            shows(open(&server, person, linked, &reader).await, next);
        }
        server.stop().await;
    }
}

/// The positions of a shared range move with the text. When an update gives each
/// person a range of their own, nobody reads the old one.
#[tokio::test]
async fn a_personal_range_is_apart_from_the_one_the_row_had() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 10, grant).await;
    let shared = r#"
import {pattern,handler,type PatternState,type Default,type PerUser,type Text,type TextRange,UI} from "@commonfabric/pattern-language";
type Item = {title:string;mark:Default<TextRange|null,null>};
type State = {items:Default<Item[],[]>;body:Default<Text,"abcdef">};
const add = handler<void,State>((_,s)=>{s.items.push({title:"item"});});
const first = handler<void,State>((_,s)=>{for(const item of s.items) item.mark=s.body.range(0,1);});
const second = handler<void,State>((_,s)=>{for(const item of s.items) item.mark=s.body.range(2,4);});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), first:first(s), second:second(s),
    [UI]: <div>{s.items.map(item=><p>{item.mark===null?"unmarked":`${item.mark.from} to ${item.mark.to}`}</p>)}</div>
}));
"#;
    let page = pattern(&mut owner, target, shared, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    invoke_unit(&mut owner, app, "add", 3).await;
    invoke_unit(&mut owner, app, "first", 4).await;
    shows(open(&server, 2, app, &page).await, "0 to 1");
    let old = "Default<TextRange|null,null>";
    let personal = shared.replace(old, &format!("PerUser<{old}>"));
    let updated = upgrade(&mut owner, target, &personal, &page, 5, 1).await;
    assert!(
        matches!(updated, SaveResult::Accepted { .. }),
        "{updated:?}"
    );
    for person in [1, 2] {
        shows(open(&server, person, app, &page).await, "unmarked");
    }
    invoke_unit(&mut owner, app, "second", 6).await;
    shows(open(&server, 1, app, &page).await, "2 to 4");
    shows(open(&server, 2, app, &page).await, "unmarked");
    server.stop().await;
}

/// Until an update gives each person a value of their own, everyone reads the same
/// one. After it, nobody reads that one, also if the field declares no default.
#[tokio::test]
async fn a_field_that_becomes_personal_loses_its_shared_value() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 10, grant).await;
    let shared = r#"
import {pattern,handler,type PatternState,type Default,type PerUser,UI} from "@commonfabric/pattern-language";
type Item = {name:Default<string,"unnamed">;seen:Default<boolean,false>;tag?:string};
type State = {items:Default<Item[],[]>};
const add = handler<void,State>((_,s)=>{s.items.push({});});
const change = handler<void,State>((_,s)=>{for(const item of s.items) {item.name="named"; item.seen=true;}});
const mark = handler<void,State>((_,s)=>{for(const item of s.items) item.tag="tagged";});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), change:change(s), mark:mark(s),
    states:s.items.map(i=>({state:`${i.name}, ${i.seen ? "seen" : "new"}, ${i.tag ?? "no tag"}`})),
    [UI]: <div>{s.items.map(i=><p>{`${i.name}, ${i.seen ? "seen" : "new"}, ${i.tag ?? "no tag"}`}</p>)}</div>
}));
"#;
    let page = pattern(&mut owner, target, shared, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    let states = page.views.active["entry#Page.states"];
    for (nonce, name) in [(3, "add"), (4, "change"), (5, "mark")] {
        invoke_unit(&mut owner, app, name, nonce).await;
    }
    let read = async |viewer: u8, state: &str| {
        shows(open(&server, viewer, app, &page).await, state);
        let mut tab = server.connect(viewer).await;
        assert_value(&rows(&mut tab, app, states, None).await, text(state));
    };
    read(2, "named, seen, tagged").await;

    let with_defaults = shared
        .replace(
            "name:Default<string,\"unnamed\">",
            "name:PerUser<Default<string,\"unnamed\">>",
        )
        .replace(
            "seen:Default<boolean,false>",
            "seen:PerUser<Default<boolean,false>>",
        );
    let updated = upgrade(&mut owner, target, &with_defaults, &page, 6, 1).await;
    let SaveResult::Accepted { diagnostics, .. } = updated else {
        panic!("{updated:?}");
    };
    // The author gets no notice about the values.
    let other = diagnostics.iter().find(|d| d.rule != "VIEW-11");
    assert!(other.is_none(), "{other:?}");
    for viewer in [1, 2] {
        read(viewer, "unnamed, new, tagged").await;
    }
    invoke_unit(&mut owner, app, "change", 7).await;
    read(1, "named, seen, tagged").await;
    read(2, "unnamed, new, tagged").await;

    let without_default = with_defaults.replace("tag?:string", "tag?:PerUser<string>");
    let updated = upgrade(&mut owner, target, &without_default, &page, 8, 2).await;
    assert!(
        matches!(updated, SaveResult::Accepted { .. }),
        "{updated:?}"
    );
    read(1, "named, seen, no tag").await;
    read(2, "unnamed, new, no tag").await;
    server.stop().await;
}

/// Reads `row` by its address, after `items` of `app` has delivered it.
async fn by_address(
    server: &Server,
    tab: &mut Socket,
    target: Space,
    (app, items): (Space, u32),
    row: [u8; 32],
) -> Vec<u8> {
    let space = format!("cf://{}/{}", server.addr, did(&target.0));
    let found = lookup_address(tab, space).await;
    assert!(matches!(found, Resolved::Found { .. }), "{found:?}");
    let delivered = rows(tab, app, items, None).await;
    assert!(ids(&delivered).contains(&row));
    let view = commonfabric_core_server::describe::ROW;
    let parameters = preview_parameters(row, None);
    match read(tab, target, view, parameters, None).await {
        ServerMessage::First(first) => first.rows,
        other => panic!("{other:?}"),
    }
}

/// Finds the rows of a list. After that, `tab` can link to them.
async fn list_rows(
    server: &Server,
    tab: &mut Socket,
    target: Space,
    (app, items): (Space, u32),
) -> Vec<[u8; 32]> {
    let space = format!("cf://{}/{}", server.addr, did(&target.0));
    lookup_address(tab, space).await;
    let view = commonfabric_core_server::describe::ROW;
    let mut listed = vec![];
    // The list has an identifier too.
    for id in ids(&rows(tab, app, items, None).await) {
        let found = read(tab, target, view, preview_parameters(id, None), None).await;
        if matches!(found, ServerMessage::First(_)) {
            listed.push(id);
        }
    }
    listed
}

/// Finds the row of a list that has one. After that, `tab` can link to it.
pub(super) async fn only_row(
    server: &Server,
    tab: &mut Socket,
    target: Space,
    items: (Space, u32),
) -> [u8; 32] {
    list_rows(server, tab, target, items).await[0]
}

/// A link gives every reader one value, so an update cannot give each person a
/// value of the linked field, or a list of their own.
#[tokio::test]
async fn an_update_cannot_make_a_linked_field_personal() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,type PerUser,UI} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"item"});});
export const Page = pattern((s:PatternState<State>)=>({add:add(s), items:s.items, [UI]:<p>{s.items.length}</p>}));
"#;
    let page = pattern(&mut owner, target, source, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    invoke_unit(&mut owner, app, "add", 3).await;
    let reader = pattern(&mut owner, target, LINKED_TITLE, 4).await;
    let items = (app, page.views.active["entry#Page.items"]);
    let relation = page.relations.active["entry#Page.items"];
    let field = FieldSource {
        instance: app.1,
        relation,
        row: only_row(&server, &mut owner, target, items).await,
        field: page.fields[&relation].active["title"],
    };
    let reply = link(&mut owner, target, &reader, field, 5).await;
    let linked = (target.0, created(&reply));
    shows(open(&server, 1, linked, &reader).await, "item");

    let shared = "Default<{title:string}[],[]>";
    for (nonce, personal) in [
        (6, "Default<{title:PerUser<Default<string,\"none\">>}[],[]>"),
        (7, "PerUser<Default<{title:string}[],[]>>"),
    ] {
        let personal = source.replace(shared, personal);
        let updated = upgrade(&mut owner, target, &personal, &page, nonce, 1).await;
        let SaveResult::Rejected { diagnostics } = updated else {
            panic!("{updated:?}");
        };
        assert!(diagnostics[0].message.starts_with("ConsumerContractBroken"));
        shows(open(&server, 1, linked, &reader).await, "item");
    }
    server.stop().await;
}

/// A child that a handler creates with the list of its parent takes the new version of
/// its pattern together with the parent. A child whose pattern has left the source keeps
/// its plan. An update cannot give each person a value of a field that this plan reads as
/// shared.
#[tokio::test]
async fn an_update_cannot_make_a_field_of_a_lent_list_personal() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,type InstanceRef,type PerUser,UI} from "@commonfabric/pattern-language";
interface Shown {total:number}
interface Entry {text:string}
type State = {entries:Entry[];notes:Default<{note:InstanceRef<Shown>}[],[]>};
export const Note = pattern((s:PatternState<{entries:Entry[]}>)=>({
    total:s.entries.length, [UI]:<p>{s.entries.map(e=><b>{e.text}</b>)}</p>
}));
const add = handler<void,State>((_,s)=>{s.entries.push({text:"item"});});
const lend = handler<void,State>((_,s)=>{
    const note:InstanceRef<Shown> = Note({entries:s.entries});
    s.notes.push({note});
});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), lend:lend(s), [UI]:<p>{s.notes.length}{s.entries.map(e=><b>{e.text}</b>)}</p>
}));
"#;
    let personal = source.replace("{text:string}", "{text:PerUser<Default<string,\"none\">>}");
    let renamed = personal
        .replace("export const Note =", "export const Memo =")
        .replace("= Note({", "= Memo({");
    for (nonce, next, lent) in [
        (1, &renamed, true),
        (11, &renamed, false),
        (21, &personal, true),
    ] {
        let page = pattern(&mut owner, target, source, nonce).await;
        let app = instance(&mut owner, target, &page, nonce + 1, &[]).await;
        invoke_unit(&mut owner, app, "add", nonce + 2).await;
        if lent {
            invoke_unit(&mut owner, app, "lend", nonce + 3).await;
        }
        let updated = retiring(&mut owner, target, next, &page, nonce + 4).await;
        match updated {
            SaveResult::Rejected { diagnostics } if lent && next == &renamed => {
                let told = &diagnostics[0].message;
                for part in ["`Note`", "the list `entries`"] {
                    assert!(told.contains(part), "{told}");
                }
            }
            SaveResult::Accepted { .. } if !lent || next == &personal => {}
            _ => panic!("{lent}: {updated:?}"),
        }
    }
    server.stop().await;
}

/// Whether the labels that are stored with a row restrict no reader.
fn stored_open(store: &Store, row: &commonfabric_core_store::binding::Row) -> bool {
    let classes = LabelStore::open(store).unwrap();
    let labels = row.labels;
    [
        labels.declared,
        labels.derived,
        labels.existence,
        labels.link,
    ]
    .into_iter()
    .chain(row.field_labels.values().copied())
    .all(|id| classes.is_public(id))
}

/// Whether an answer gives the reader a value. A page that the server refuses
/// gives none.
fn gives(answer: &ServerMessage, title: &str) -> bool {
    match answer {
        ServerMessage::First(first) => contains_value(&first.rows, text(title)),
        ServerMessage::Refusal(_) => false,
        _ => panic!("{answer:?}"),
    }
}

/// Calls a verb whose only argument is a text.
pub(super) async fn send_text(
    socket: &mut Socket,
    target: Space,
    verb: &str,
    value: &str,
    nonce: u8,
) {
    use commonfabric_core_protocol::{
        argument::{Argument, encode_arguments},
        describe::Type,
    };
    let describe = Describe {
        space: target.0,
        instance: target.1,
        request_id: 1,
    };
    let bytes = exchange(socket, describe.encode().unwrap()).await;
    let exports = Described::decode(&bytes).unwrap().exports;
    let export = exports.iter().find(|e| e.name == verb).unwrap();
    let Some(Type::Record(fields)) = &export.event else {
        panic!("{export:?}")
    };
    let mut call = unit_event(socket, target, verb, nonce).await;
    let value = Argument::Text(value.into());
    call.arguments = encode_arguments(&[(fields[0].id, value)].into()).unwrap();
    assert_eq!(result(&invoke(socket, call).await), &Value::Unit);
}

const ITEMS: &str = r#"
import {
    pattern, handler, type PatternState, type Default, type Confidential, type CurrentPrincipal, type Principal,
    type AuthoredByCurrentUser, type MaxConfidentiality, type RequiresIntegrity, type UserRole,
    type WriteAuthorizedBy, UI,
} from "@commonfabric/pattern-language";
type Person<P> = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: P}];
type State = {guest: Principal; items: ITEMS};
const write = handler<{title: string}, State>(({title}, s) => { s.items.push({title}); });
const visit = handler<void, State>((_, s, {issuer}) => { s.guest = issuer; });
export const Page = pattern((s: PatternState<State>) => ({
    write: write(s), visit: visit(s), [UI]: <p>{s.items.map(i => <b>{i.title}</b>)}</p>
}));
"#;

const COPY: &str = r#"
import {pattern, handler, type PatternState, type Default, type Text, UI} from "@commonfabric/pattern-language";
type State = {title: Text; copies: Default<{text: string}[], []>};
const copy = handler<void, State>((_, s) => { s.copies.push({text: s.title}); });
export const Page = pattern((s: PatternState<State>) => ({copy: copy(s), [UI]: <p>{s.title}</p>}));
"#;

/// The reader distinguishes the person's own words from a delegate's.
const BYLINE: &str = r#"
import {pattern, principalOf, type PatternState, type Text} from "@commonfabric/pattern-language";
export const Page = pattern((s: PatternState<{title:Text}>, {viewer}) => ({
    credit: principalOf(s.title, "authored-by") === viewer ? "mine"
        : principalOf(s.title, "authored-for") === viewer ? "delegate" : "other"
}));
"#;

#[tokio::test]
async fn a_bound_title_keeps_the_author_of_the_field_when_a_person_or_agent_links_it() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ada, target) = setup(&server).await;
    commit(
        &mut ada,
        target,
        20,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    let source = r#"
import {pattern, handler, type PatternState, type Default, type AuthoredByCurrentUser} from "@commonfabric/pattern-language";
type State = {items:Default<{title:AuthoredByCurrentUser<string>}[], []>};
const write = handler<{title:string}, State>(({title},s)=>{ s.items.push({title}); });
const edit = handler<void, State>((_,s)=>{ for (const item of s.items) item.title = "new"; });
export const Page = pattern((s:PatternState<State>)=>({items:s.items, write:write(s), edit:edit(s)}));
"#;
    let list = pattern(&mut ada, target, source, 1).await;
    let app = instance(&mut ada, target, &list, 2, &[]).await;
    send_text(&mut ada, app, "write", "first", 3).await;
    let relation = list.relations.active["entry#Page.items"];
    let view = (app, list.views.active["entry#Page.items"]);
    let row = only_row(&server, &mut ada, target, view).await;
    let field = || FieldSource {
        instance: app.1,
        relation,
        row,
        field: list.fields[&relation].active["title"],
    };
    let reader = pattern(&mut ada, target, BYLINE, 4).await;
    let credit = reader.views.active["entry#Page.credit"];
    let mut ben = server.connect(2).await;
    let start = now() - 1000;
    let grant = Delegation::issue(
        &key(2),
        key(4).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let (mut agent, _) = server.open(4, vec![grant.encode().unwrap()]).await;
    for who in [&mut ben, &mut agent] {
        assert_eq!(only_row(&server, who, target, view).await, row);
    }
    let linked = [
        created(&link(&mut ben, target, &reader, field(), 5).await),
        created(&link(&mut agent, target, &reader, field(), 6).await),
    ];
    for (n, who) in [(1, "mine"), (2, "other")] {
        let mut tab = server.connect(n).await;
        for id in linked {
            assert_value(
                &rows(&mut tab, (target.0, id), credit, None).await,
                text(who),
            );
        }
    }
    invoke_unit(&mut ben, app, "edit", 7).await;
    for id in linked {
        assert_value(
            &rows(&mut ben, (target.0, id), credit, None).await,
            text("mine"),
        );
    }
    server.stop().await;
}

#[tokio::test]
async fn a_literal_input_names_its_sender_even_when_its_class_names_someone_else() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ada, target) = setup(&server).await;
    commit(
        &mut ada,
        target,
        20,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    let source = BYLINE.replace("title:Text", "title:string");
    let reader = pattern(&mut ada, target, &source, 1).await;
    let credit = reader.views.active["entry#Page.credit"];
    let input = reader.exports.active["input:entry#Page.title"];
    server.stop().await;
    let claimed = commonfabric_core_exec::client::supplied_label(did(&id(1)));
    let class = intern(dir.path(), target.0, claimed);
    let forged = || Value::Record([(1, text("words")), (2, Value::Int(class.into()))].into());
    let server = Server::start(dir.path(), 99).await;
    let mut ada = server.connect(1).await;
    let mut ben = server.connect(2).await;
    let app = instance(&mut ben, target, &reader, 2, &[("title", forged())]).await;
    assert_value(&rows(&mut ada, app, credit, None).await, text("other"));
    assert_value(&rows(&mut ben, app, credit, None).await, text("mine"));
    bind_input(&mut ben, target, app.1, input, 3, forged()).await;
    assert_value(&rows(&mut ben, app, credit, None).await, text("mine"));
    let start = now() - 1000;
    let scope = Scope {
        reads: Some(vec![key(2).did().clone()]),
        ..Scope::ALL
    };
    let grant = Delegation::issue(
        &key(2),
        key(4).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let (mut agent, _) = server
        .scoped(
            4,
            vec![grant.encode().unwrap()],
            Some(scope.encode().unwrap()),
        )
        .await;
    let private = instance(&mut agent, target, &reader, 4, &[("title", forged())]).await;
    assert_value(
        &rows(&mut ben, private, credit, None).await,
        text("delegate"),
    );
    let answer = open_view(&mut ada, subscription(private.0, private.1, credit)).await;
    assert!(!gives(&answer, "other"));
    server.stop().await;
}

/// A page of somebody else whose title is linked to a field of the first person's
/// list. The second person is its guest.
struct LinkedPage {
    server: Server,
    owner: Socket,
    target: Space,
    /// The page that has the list, and its lock.
    app: Space,
    page: PlanLock,
    /// The page that has the link, and its lock.
    linked: Space,
    reader: PlanLock,
    _dir: tempfile::TempDir,
}

/// Declares the list with the type `items`. `private` labels the instance that has it.
async fn linked_page(items: &str, private: bool) -> LinkedPage {
    linked_page_with_lender(items, private, false).await.0
}

const WRITERS_ITEMS: &str =
    "Default<{title: Confidential<string, Person<CurrentPrincipal>>}[], []>";

/// A second instance can supply a collection whose role also limits the linked field.
async fn linked_page_with_lender(
    items: &str,
    private: bool,
    borrow: bool,
) -> (LinkedPage, Option<Space>) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    for writer in [2, 3] {
        let grant = SpaceVerb::Grant(person(writer), Role::Writer);
        commit(&mut owner, target, 8 + writer, grant).await;
    }
    let source = ITEMS.replace("ITEMS", items).replace("OWNER", &did(&id(1)));
    let source = if borrow {
        source.replace(
            "guest: Principal;",
            "guest: Principal; notes: {text: string}[];",
        )
    } else {
        source
    };
    let page = pattern(&mut owner, target, &source, 1).await;
    let mut guest = vec![("guest", text(&did(&id(2))))];
    let lender = if borrow {
        guest.push(("notes", Value::Array(vec![])));
        let lender = instance(&mut owner, target, &page, 12, &guest).await;
        guest[1].1 = Value::Ref(lender.1);
        Some(lender)
    } else {
        None
    };
    let app = instance(&mut owner, target, &page, 2, &guest).await;
    send_text(&mut owner, app, "write", "item", 3).await;
    let reader = pattern(&mut owner, target, COPY, 4).await;
    server.stop().await;

    let mut store = Store::open(database(dir.path(), target.0)).unwrap();
    let relation = page.relations.active["entry#Page.items"];
    let key = schema::RelationKey {
        lineage: lineage(&page),
        relation: RelationId(relation),
    };
    let [row] = &store.read(|s| s.scan_relation(key)).unwrap()[..] else {
        panic!("one row")
    };
    let field = FieldSource {
        instance: app.1,
        relation,
        row: row.id,
        field: page.fields[&relation].active["title"],
    };
    if items == WRITERS_ITEMS {
        let classes = LabelStore::open(&store).unwrap();
        let title = classes.class_shape(row.field_labels[&field.field]).unwrap();
        assert_eq!(title.confidentiality(), &[vec![Atom::User(did(&id(1)))]]);
    } else {
        assert!(stored_open(&store, row), "{items}: {row:?}");
    }
    if private {
        let label = Label {
            confidentiality: vec![vec![Atom::User(did(&id(1)))]],
            integrity: vec![],
        };
        let class = LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| tx.intern_class(label))
            .unwrap();
        store
            .write(|w| w.label_instance(Id::from_bytes(app.1), class))
            .unwrap();
    }
    let (_, linked) = linked_instance(store, &reader, Label::default(), field);
    let server = Server::start(dir.path(), 99).await;
    let owner = server.connect(1).await;
    let linked = LinkedPage {
        server,
        owner,
        target,
        app,
        page,
        linked: (target.0, linked),
        reader,
        _dir: dir,
    };
    (linked, lender)
}

/// A link keeps the stored readers and joins the declaration, as a direct read
/// does. The current principal in the stored label is the writer.
///
/// For each declaration, the test tells which of three people read the value
/// through the link, and which of them can copy it into a list without readers.
/// The copy is refused because it would not keep the value's label. Change 2.5 of
/// `docs/plans/runtime-layers` lets a copy keep it.
#[tokio::test]
async fn a_linked_field_has_the_readers_that_its_pattern_declares() {
    let list = "Default<{title: string}[], []>";
    let title = |ty: &str| list.replace("string", ty);
    let first = r#"Person<"OWNER">"#;
    let (all, none) = ([true; 3], [false; 3]);
    let only = |person| std::array::from_fn(|i| i + 1 == person);
    for (items, private, reads, copies) in [
        (list.to_owned(), false, all, all),
        (
            title(&format!("Confidential<string, {first}>")),
            false,
            only(1),
            none,
        ),
        (
            title(r#"Confidential<string, readonly [UserRole<"guest">]>"#),
            false,
            only(2),
            none,
        ),
        (WRITERS_ITEMS.to_owned(), false, only(1), none),
        (
            format!("Confidential<{list}, {first}>"),
            false,
            only(1),
            none,
        ),
        (
            format!("MaxConfidentiality<{list}, {first}>"),
            false,
            only(1),
            none,
        ),
        (
            title(
                r#"RequiresIntegrity<AuthoredByCurrentUser<WriteAuthorizedBy<string, typeof write>>, readonly [{
                    kind: "authored-by"; subject: CurrentPrincipal
                }]>"#,
            ),
            false,
            only(1),
            only(1),
        ),
        // Here the instance itself is private, and not its pattern.
        (list.to_owned(), true, only(1), none),
    ] {
        let test = linked_page(&items, private).await;
        for ((person, reads), copies) in (1..).zip(reads).zip(copies) {
            let case = format!("{items}, private instance {private}, person {person}");
            let answer = open(&test.server, person, test.linked, &test.reader).await;
            assert_eq!(gives(&answer, "item"), reads, "{case}: {answer:?}");
            let mut socket = test.server.connect(person).await;
            let call = unit_event(&mut socket, test.linked, "copy", 20 + person).await;
            let reply = invoke(&mut socket, call).await;
            let copied = matches!(reply.outcomes[0].kind, Outcome::Committed { .. });
            assert_eq!(copied, copies, "{case}: {reply:?}");
        }
        test.server.stop().await;
    }
}

/// A session that reads for another person reads a linked field with the access of
/// that person, within the limit of the grant.
#[tokio::test]
async fn a_session_reads_a_linked_field_for_the_person_who_may_read_it() {
    let items = r#"Default<{title: Confidential<string, Person<"OWNER">>}[], []>"#;
    let mut test = linked_page(items, false).await;
    let ui = "entry#Page.[UI]";
    let view = test.reader.views.active[ui];
    let list = test.page.views.active[ui];
    let grants = [
        (None, false),
        (Some(super::observations::read_grant(10, true)), false),
        (Some(super::observations::read_grant(10, false)), true),
    ];
    for member in [true, false] {
        if !member {
            let revoke = SpaceVerb::Revoke(person(2));
            commit(&mut test.owner, test.target, 30, revoke).await;
        }
        for (grant, reads) in &grants {
            let case = format!("member {member}, grant {}, reads {reads}", grant.is_some());
            for (app, view) in [(test.linked, view), (test.app, list)] {
                let url = format!("ws://{}/ws", test.server.addr);
                let (mut tab, _) =
                    socket::open_with_reader(url, 2, socket::browser(), grant.as_deref()).await;
                let answer = open_view(&mut tab, subscription(app.0, app.1, view)).await;
                assert_eq!(gives(&answer, "item"), *reads, "{case}: {answer:?}");
            }
        }
    }
    test.server.stop().await;
}

/// Waits until an open page no longer has the value. No message may bring it again.
/// Tells whether the connection is still open, because an installation ends the
/// sessions of its space.
async fn loses(page: &mut Socket, value: &str) -> bool {
    loop {
        let message = timeout(LIMIT, page.next()).await;
        let message = message.expect("The open page keeps the value");
        let Some(Ok(Message::Binary(bytes))) = message else {
            return false;
        };
        if let Some(Control::Closing { .. }) = Control::decode(&bytes) {
            return false;
        }
        if let ServerMessage::Refusal(_) = ServerMessage::decode(&bytes).unwrap() {
            return true;
        }
        let (frame, ended) = FrameMessage::decode_batch(&bytes).unwrap();
        let mut deltas = frame.deltas.iter().map(|d| &d.delta);
        assert!(!deltas.clone().any(|d| contains_value(d, text(value))));
        if !ended.is_empty() || deltas.any(|d| removes(d)) {
            return true;
        }
    }
}

/// A save that gives a field a stricter label writes no row. A page that links to
/// the field follows it (LABEL-72).
#[tokio::test]
async fn a_stricter_label_withdraws_the_value_from_a_page_that_links_to_it() {
    let mut test = linked_page("Default<{title: string}[], []>", false).await;
    let url = format!("ws://{}/ws", test.server.addr);
    let mut open_page = socket::authenticate_url(url, 2).await;
    let view = test.reader.views.active["entry#Page.[UI]"];
    let request = subscription(test.linked.0, test.linked.1, view);
    let first = open_view(&mut open_page, request).await;
    assert!(gives(&first, "item"), "{first:?}");

    let source = ITEMS
        .replace(
            "ITEMS",
            r#"Default<{title: Confidential<string, Person<"OWNER">>}[], []>"#,
        )
        .replace("OWNER", &did(&id(1)));
    let saved = upgrade(&mut test.owner, test.target, &source, &test.page, 30, 1).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    loses(&mut open_page, "item").await;
    for person in [1, 2, 3] {
        let answer = open(&test.server, person, test.linked, &test.reader).await;
        assert_eq!(gives(&answer, "item"), person == 1, "{person}: {answer:?}");
    }
    let mut socket = test.server.connect(2).await;
    let call = unit_event(&mut socket, test.linked, "copy", 31).await;
    let reply = invoke(&mut socket, call).await;
    let copied = matches!(reply.outcomes[0].kind, Outcome::Committed { .. });
    assert!(!copied, "{reply:?}");
    test.server.stop().await;
}

/// The role is an input of the page that has the list. A page that only links to
/// a field of the list follows a change of it, by whoever may administer the
/// instance or by a handler.
#[tokio::test]
async fn an_open_page_loses_a_linked_field_with_the_role_that_reads_it() {
    linked_field_follows_the_guest(ChangeGuest::Binding).await;
}

#[tokio::test]
async fn an_open_page_loses_a_linked_field_when_a_handler_changes_the_role() {
    linked_field_follows_the_guest(ChangeGuest::Handler).await;
}

#[tokio::test]
async fn a_linked_field_follows_the_role_of_the_instance_that_lends_a_list() {
    linked_field_follows_the_guest(ChangeGuest::Lender).await;
}

enum ChangeGuest {
    Binding,
    Handler,
    Lender,
}

async fn linked_field_follows_the_guest(change: ChangeGuest) {
    let items = r#"Default<{title: Confidential<string, readonly [UserRole<"guest">]>}[], []>"#;
    let borrow = matches!(change, ChangeGuest::Lender);
    let (mut test, lender) = linked_page_with_lender(items, false, borrow).await;
    let url = format!("ws://{}/ws", test.server.addr);
    let mut open_page = socket::authenticate_url(url, 2).await;
    let view = test.reader.views.active["entry#Page.[UI]"];
    let request = subscription(test.linked.0, test.linked.1, view);
    let first = open_view(&mut open_page, request).await;
    assert!(gives(&first, "item"), "{first:?}");

    if !matches!(change, ChangeGuest::Binding) {
        let mut other = test.server.connect(3).await;
        invoke_unit(&mut other, lender.unwrap_or(test.app), "visit", 30).await;
    } else {
        let guest = test.page.exports.active["input:entry#Page.guest"];
        let other = text(&did(&id(3)));
        bind_input(&mut test.owner, test.target, test.app.1, guest, 30, other).await;
    }
    assert!(loses(&mut open_page, "item").await, "the connection ended");
    for (person, reads) in [(2, false), (3, !borrow)] {
        let answer = open(&test.server, person, test.linked, &test.reader).await;
        assert_eq!(gives(&answer, "item"), reads, "person {person}: {answer:?}");
    }
    test.server.stop().await;
}

/// Creates an instance of `page` whose input `title` is linked to a field of a
/// row that the owner has read.
pub(super) async fn link(
    owner: &mut Socket,
    target: Space,
    page: &PlanLock,
    source: FieldSource,
    n: u8,
) -> FrameMessage {
    let local = *page
        .fields
        .values()
        .find_map(|fields| fields.active.get("title"))
        .unwrap();
    let field = Value::Int(source.field.into());
    let link = Value::Record(
        [
            (1, Value::Ref(source.row)),
            (2, Value::Int(0)),
            (3, Value::Bytes(source.instance.to_vec())),
            (4, Value::Int(source.relation.into())),
            (5, field.clone()),
            (6, Value::Record([(local, field)].into())),
        ]
        .into(),
    );
    let input = page.exports.active["input:entry#Page.title"];
    let args = [
        (1, Value::Bytes(lineage(page).0.to_vec())),
        (2, Value::Record([(input, link)].into())),
        (3, Value::Bool(false)),
    ];
    let args = arguments(&args.into()).unwrap();
    invoke(
        owner,
        event(target, n, SpaceVerbId::Instantiate, args, None),
    )
    .await
}

/// A handler gives the scoped fields of a new row their values with the row.
#[tokio::test]
async fn a_new_row_keeps_the_scoped_fields_that_its_caller_gave() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 10, grant).await;
    let source = r#"
import {pattern,handler,type PatternState,type Confidential,type CurrentPrincipal,type Default,type PerUser,type PerSession,UI} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type Item = {title:string;note:PerUser<Default<string,"nothing">>;draft:PerSession<Default<string,"empty">>;
    secret:PerUser<Private<Default<string,"unset">>>};
type State = {items:Default<Item[],[]>;own:PerUser<Private<Default<string,"secret">>>;copy:Default<string,"none">};
const add = handler<void,State>((_,s)=>{s.items.push({title:"item",note:"given",draft:"typed"});});
const reveal = handler<void,State>((_,s)=>{s.items.push({title:"item",secret:s.own});});
const keep = handler<void,State>((_,s)=>{for(const item of s.items) item.secret=s.own;});
const publish = handler<void,State>((_,s)=>{for(const item of s.items) s.copy=item.secret;});
const again = handler<void,State>((_,s)=>{
    s.items.push({title:"item",note:"first"});
    for(const item of s.items) item.note="second try";
});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), reveal:reveal(s), keep:keep(s), publish:publish(s), again:again(s), secrets:s.items.map(item=>({secret:item.secret})),
    notes:s.items.map(item=>({note:item.note,draft:item.draft})),
    [UI]: <div>{s.items.map(item=><p>{item.note}{item.draft}</p>)}</div>
}));
"#;
    let page = pattern(&mut owner, target, source, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    invoke_unit(&mut owner, app, "add", 3).await;
    let notes = page.views.active["entry#Page.notes"];
    let own = rows(&mut owner, app, notes, None).await;
    assert!(holds(&own, "given") && holds(&own, "typed"));
    let other_tab = shows(open(&server, 1, app, &page).await, "given");
    assert_value(&other_tab.rows, text("empty"));
    let other_person = shows(open(&server, 2, app, &page).await, "nothing");
    assert_value(&other_person.rows, text("empty"));

    // Everyone would see that the new row exists, so it can hold no private
    // value from the start. A later assignment keeps the value's label.
    let refuse = async |owner: &mut Socket, name, nonce| {
        let event = unit_event(owner, app, name, nonce).await;
        let frame = invoke(owner, event).await;
        let class = refused(&frame.replies[0].kind);
        assert_eq!(class, Some(ReasonClass::Label), "{name}");
    };
    refuse(&mut owner, "reveal", 4).await;
    invoke_unit(&mut owner, app, "keep", 5).await;
    let secrets = page.views.active["entry#Page.secrets"];
    let mut other = server.connect(2).await;
    let mine = rows(&mut owner, app, secrets, None).await;
    assert!(holds(&mine, "secret"));
    let others = rows(&mut other, app, secrets, None).await;
    assert!(!holds(&others, "secret"));
    refuse(&mut owner, "publish", 6).await;

    // An assignment in the same event replaces the value given at the start.
    invoke_unit(&mut owner, app, "again", 7).await;
    let mine = rows(&mut owner, app, notes, None).await;
    assert!(holds(&mine, "second try") && !holds(&mine, "first"));
    let others = rows(&mut other, app, notes, None).await;
    assert!(holds(&others, "nothing") && !holds(&others, "second try"));
    server.stop().await;
}

/// One "Save" changes a field that everyone reads and one that only its owner
/// reads. The value that was private before decides neither.
#[tokio::test]
async fn a_handler_changes_a_public_and_a_private_field_of_an_existing_row() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 10, grant).await;
    let source = r#"
import {pattern,handler,type PatternState,type Confidential,type Default,type Principal,type UserRole,UI} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [UserRole<"owner">]>;
type State = {owner:Principal;draft:Private<Default<string,"draft price">>;tags:Private<Default<string[],[]>>;items:Default<{title:string;price:Private<string>}[],[]>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"first title",price:"first price"});});
const keep = handler<void,State>((_,s)=>{
    s.tags=[s.draft];
    for(const item of s.items) item.price=s.draft;
});
const save = handler<void,State>((_,s)=>{
    for(const item of s.items) { item.title="second title"; item.price="second price"; }
});
const reversed = handler<void,State>((_,s)=>{
    for(const item of s.items) { item.price="third price"; item.title="third title"; }
});
const compared = handler<void,State>((_,s)=>{
    for(const item of s.items) if(item.price!=="nothing") item.title="compared title";
});
const extended = handler<void,State>((_,s)=>{
    for(const item of s.items) { item.title="extended title"; item.price+=" and more"; }
});
const tagged = handler<void,State>((_,s)=>{
    s.tags=[...s.tags,"more"];
    for(const item of s.items) item.title="tagged title";
});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), keep:keep(s), save:save(s), reversed:reversed(s), compared:compared(s), extended:extended(s), tagged:tagged(s), prices:s.items.map(item=>({price:item.price})),
    titles:s.items.map(item=>({title:item.title})), [UI]: <p>{s.items.length}</p>
}));
"#;
    let page = pattern(&mut owner, target, source, 1).await;
    let role = [("owner", text(&did(&id(1))))];
    let app = instance(&mut owner, target, &page, 2, &role).await;
    invoke_unit(&mut owner, app, "add", 3).await;
    // This value brings its own label.
    invoke_unit(&mut owner, app, "keep", 6).await;
    let titles = page.views.active["entry#Page.titles"];
    let prices = page.views.active["entry#Page.prices"];
    let mut reader = server.connect(2).await;
    for (verb, nonce, order) in [("save", 7, "second"), ("reversed", 9, "third")] {
        invoke_unit(&mut owner, app, verb, nonce).await;
        let shown = rows(&mut reader, app, titles, None).await;
        assert!(holds(&shown, &format!("{order} title")), "{verb}");
        let price = format!("{order} price");
        assert!(
            holds(&rows(&mut owner, app, prices, None).await, &price),
            "{verb}"
        );
        let reply = exchange(&mut reader, subscription(app.0, app.1, prices)).await;
        assert!(!holds(&reply, &price), "{verb}");
        invoke_unit(&mut owner, app, "keep", nonce + 1).await;
    }
    // The old price is private here, and these handlers read it.
    for (verb, nonce) in [("compared", 11), ("extended", 12), ("tagged", 13)] {
        let event = unit_event(&mut owner, app, verb, nonce).await;
        let reply = invoke(&mut owner, event).await;
        let class = refused(&reply.replies[0].kind);
        assert_eq!(class, Some(ReasonClass::Label), "{verb}");
        let shown = rows(&mut reader, app, titles, None).await;
        assert!(holds(&shown, "third title"), "{verb}");
    }
    server.stop().await;
}

/// A public decision can replace a private value with declared readers.
/// A private decision, a list limit and a text edit retain their checks.
#[tokio::test]
async fn a_replaced_text_or_value_of_another_person_limits_a_write() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut ana, space, 10, grant).await;
    let source = r#"
import {handler, pattern, UI, type Confidential, type CurrentPrincipal, type Default,
    type MaxConfidentiality, type PatternState, type PerUser, type Text}
    from "@commonfabric/pattern-language";
type Person<P> = {type: "https://commonfabric.org/cfc/atom/User"; subject: P};
type Mine = readonly [Person<CurrentPrincipal>];
type Notes = Default<{note: string}[], []>;
type State = {
    mine: PerUser<Confidential<Default<string, "my own">, Mine>>;
    declared: Default<{note: Confidential<string, Mine>}[], []>;
    limited: MaxConfidentiality<Notes, Mine>;
    body: Confidential<Default<Text, "">, readonly [Person<"ANA">]>;
    title: Default<string, "first title">;
};
const fill = handler<void, State>((_, s) => {
    s.declared.push({note: "new"});
    s.limited.push({note: "new"});
});
const keepDeclared = handler<void, State>((_, s) => { for (const i of s.declared) i.note = s.mine; });
const keepLimited = handler<void, State>((_, s) => { for (const i of s.limited) i.note = s.mine; });
const keepText = handler<void, State>((_, s) => { s.body = s.mine; });
const replaceDeclared = handler<void, State>((_, s) => { for (const i of s.declared) i.note = "new owner"; });
const wipeLimited = handler<void, State>((_, s) => { for (const i of s.limited) i.note = ""; });
const rewrite = handler<void, State>((_, s) => { s.body = "new"; s.title = "with the text"; });
const rename = handler<void, State>((_, s) => { s.title = "second title"; });
export const Page = pattern((s: PatternState<State>) => ({
    fill: fill(s), keepDeclared: keepDeclared(s), keepLimited: keepLimited(s), keepText: keepText(s),
    replaceDeclared: replaceDeclared(s), wipeLimited: wipeLimited(s),
    rewrite: rewrite(s), rename: rename(s), title: s.title,
    inDeclared: s.declared.map(i => ({note: i.note})),
    inLimited: s.limited.map(i => ({note: i.note})), [UI]: <p>{s.title}</p>
}));
"#
    .replace("ANA", &did(&id(1)));
    let page = pattern(&mut ana, space, &source, 1).await;
    let app = instance(&mut ana, space, &page, 2, &[]).await;
    for (verb, nonce) in [
        ("fill", 3),
        ("keepDeclared", 4),
        ("keepLimited", 5),
        ("keepText", 6),
        ("rename", 7),
    ] {
        invoke_unit(&mut ana, app, verb, nonce).await;
    }
    let mut ben = server.connect(2).await;
    for (verb, nonce, list) in [
        ("keepDeclared", 11, "inDeclared"),
        // The list limit resolves to Ben here. Ana still sees her note,
        // whether Ben tries to replace it with his own or with a constant.
        ("keepLimited", 15, "inLimited"),
        ("wipeLimited", 12, "inLimited"),
    ] {
        let event = unit_event(&mut ben, app, verb, nonce).await;
        let reply = invoke(&mut ben, event).await;
        let written = match &reply.replies[0].kind {
            Outcome::Committed { .. } => true,
            Outcome::Receipt(r) => matches!(r.disposition, Disposition::Committed { .. }),
            _ => false,
        };
        assert!(!written, "{verb}: {reply:?}");
        let list = page.views.active[&format!("entry#Page.{list}")];
        let kept = rows(&mut ana, app, list, None).await;
        assert!(holds(&kept, "my own"), "{verb}");
    }
    invoke_unit(&mut ben, app, "replaceDeclared", 14).await;
    let list = page.views.active["entry#Page.inDeclared"];
    // The declaration now names Ben as the reader of the new value.
    assert!(holds(&rows(&mut ben, app, list, None).await, "new owner"));
    assert!(matches!(
        read(&mut ana, app, list, vec![], None).await,
        ServerMessage::Refusal(RefusalMessage {
            reason: Refusal::NotFound,
            ..
        })
    ));
    let event = unit_event(&mut ana, app, "rewrite", 13).await;
    let reply = invoke(&mut ana, event).await;
    let class = refused(&reply.replies[0].kind);
    assert_eq!(class, Some(ReasonClass::Label), "{reply:?}");
    let title = page.views.active["entry#Page.title"];
    assert!(holds(
        &rows(&mut ben, app, title, None).await,
        "second title"
    ));
    server.stop().await;
}

/// An optional field needs no default. Whoever has no value of their own reads
/// `undefined`, also after they removed it.
#[tokio::test]
async fn an_optional_scoped_field_of_a_row_is_absent_until_its_reader_sets_it() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 10, grant).await;
    let source = r#"
import {pattern,handler,type PatternState,type Confidential,type CurrentPrincipal,type Default,type PerUser,type PerSession,UI} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type Item = {title:string;note?:PerUser<string>;draft?:PerSession<string>;tag:PerUser<string|undefined>;
    hint?:PerUser<Private<string>>};
type State = {items:Default<Item[],[]>;own:PerUser<Private<Default<string,"secret">>>;copy:Default<string,"none">};
const add = handler<void,State>((_,s)=>{s.items.push({title:"item",note:"given",draft:"typed"});});
const plain = handler<void,State>((_,s)=>{s.items.push({title:"plain",note:undefined});});
const clear = handler<void,State>((_,s)=>{for(const item of s.items){item.note=undefined;item.draft=undefined;}});
const label = handler<void,State>((_,s)=>{for(const item of s.items) item.tag="mine";});
const keep = handler<void,State>((_,s)=>{for(const item of s.items) item.hint=s.own;});
const hide = handler<void,State>((_,s)=>{for(const item of s.items) if(s.own==="secret") item.hint=undefined;});
const publish = handler<void,State>((_,s)=>{for(const item of s.items) s.copy=item.hint??"none";});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), plain:plain(s), clear:clear(s), label:label(s), keep:keep(s), hide:hide(s), publish:publish(s),
    items:s.items, hints:s.items.map(item=>({hint:item.hint??"no hint"})),
    notes:s.items.map(({title,note,draft,tag})=>({title,note:note??"nothing",draft:draft??"empty",tag:tag??"unset"})),
    [UI]: <div>{s.items.map(item=><p>{item.note??"nothing"}{item.draft??"empty"}</p>)}</div>
}));
"#;
    let page = pattern(&mut owner, target, source, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    let notes = page.views.active["entry#Page.notes"];
    let mut other = server.connect(2).await;
    let reads = async |socket: &mut Socket, present: &[&str], missing: &[&str]| {
        let seen = rows(socket, app, notes, None).await;
        for text in present {
            assert!(holds(&seen, text), "{text}");
        }
        for text in missing {
            assert!(!holds(&seen, text), "{text}");
        }
    };
    invoke_unit(&mut owner, app, "plain", 3).await;
    reads(&mut owner, &["plain", "nothing", "empty", "unset"], &[]).await;
    invoke_unit(&mut owner, app, "add", 4).await;
    invoke_unit(&mut owner, app, "label", 5).await;
    reads(&mut owner, &["given", "typed", "mine"], &["unset"]).await;
    let values = ["given", "typed", "mine"];
    reads(&mut other, &["item", "nothing", "empty", "unset"], &values).await;
    let other_tab = shows(open(&server, 1, app, &page).await, "given");
    assert!(!holds(&other_tab.rows, "typed"));

    // An open page and a read by address follow a removal too.
    let items = (app, page.views.active["entry#Page.items"]);
    let mut tab = watch(&server, 1, app, &page, "given").await;
    invoke_unit(&mut owner, app, "clear", 6).await;
    let delta = direct_delta(&mut tab).await;
    assert!(holds(&delta, "nothing") && !holds(&delta, "given"));
    let cleared = ["item", "nothing", "empty", "mine"];
    reads(&mut owner, &cleared, &["given", "typed"]).await;
    let listed = list_rows(&server, &mut owner, target, items).await;
    assert_eq!(listed.len(), 2);
    for row in listed {
        for tab in [&mut owner, &mut other] {
            let read = by_address(&server, tab, target, items, row).await;
            assert!(!holds(&read, "given"));
        }
    }

    // A removal says as much as a value about what it depends on.
    let hints = page.views.active["entry#Page.hints"];
    for (name, nonce, hint) in [("keep", 7, "secret"), ("hide", 8, "no hint")] {
        invoke_unit(&mut owner, app, name, nonce).await;
        assert!(holds(&rows(&mut owner, app, hints, None).await, hint));
        let publish = unit_event(&mut owner, app, "publish", nonce + 10).await;
        let reply = invoke(&mut owner, publish).await;
        let label = Some(ReasonClass::Label);
        assert_eq!(refused(&reply.replies[0].kind), label, "{name}");
    }
    server.stop().await;
}

/// Nobody has a value of their own on a branch, so a new row there can only leave
/// an optional field out.
#[tokio::test]
async fn a_new_row_on_a_branch_can_leave_out_an_optional_scoped_field() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,type PerUser,type PerSession,UI} from "@commonfabric/pattern-language";
type Item = {title:string;note?:PerUser<string>;draft?:PerSession<string>};
type State = {items:Default<Item[],[]>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"item",note:"given",draft:"typed"});});
const plain = handler<void,State>((_,s)=>{s.items.push({title:"plain",note:undefined});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), plain:plain(s), items:s.items,
    [UI]: <div>{s.items.map(item=><p>{item.title}{item.note??"nothing"}</p>)}</div>
}));
"#;
    let page = pattern(&mut owner, target, source, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    invoke_unit(&mut owner, app, "add", 3).await;
    let branch = fork_now(&mut owner, target, 4).await;
    let unsupported = Some(ReasonClass::Unsupported(Unsupported::Branch));
    for (name, nonce, reason) in [("plain", 5, None), ("add", 6, unsupported)] {
        let call = unit_event(&mut owner, app, name, nonce).await;
        let call = ClientMessage::Event(call).encode_scoped(Some(branch));
        let reply = exchange(&mut owner, call.unwrap()).await;
        let frame = FrameMessage::decode_batch(&reply).unwrap().0;
        assert_eq!(refused(&frame.replies[0].kind), reason, "{name}");
    }
    server.stop().await;
}

/// A person's own reference to a row brings the row to their page only.
#[tokio::test]
async fn a_personal_reference_in_a_row_is_read_by_its_person() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 10, grant).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,type PerUser,UI} from "@commonfabric/pattern-language";
interface Choice {title:string}
type Vote = {title:string;pick?:PerUser<Choice>};
type State = {choices:Default<Choice[],[]>;votes:Default<Vote[],[]>};
const add = handler<void,State>((_,s)=>{s.choices.push({title:"soup"});s.votes.push({title:"lunch"});});
const pick = handler<void,State>((_,s)=>{
    const choice = s.choices.at(-1);
    if (choice === undefined) throw new Error("No choice.");
    for (const vote of s.votes) vote.pick = choice;
});
const clear = handler<void,State>((_,s)=>{for(const vote of s.votes) vote.pick = undefined;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), pick:pick(s), clear:clear(s),
    [UI]: <div>{s.votes.map(vote=><p>{vote.title}{vote.pick?.title ?? "nothing"}</p>)}</div>
}));
"#;
    let page = pattern(&mut owner, target, source, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    let paint = async |server: &Server, viewer| {
        let tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
        let (_, render) = Tab::show(tab, "votes", app, &page).await;
        ["lunch", "soup", "nothing"].map(|text| times(&render, text))
    };
    invoke_unit(&mut owner, app, "add", 3).await;
    let (mut open, _) = Tab::open(&server, "votes", app, &page).await;
    invoke_unit(&mut owner, app, "pick", 4).await;
    open.follow("votes", vec!["soup"]).await;
    assert_eq!(paint(&server, 1).await, [1, 1, 0]);
    assert_eq!(paint(&server, 2).await, [1, 0, 1]);
    server.stop().await;

    let server = Server::start(dir.path(), 99).await;
    assert_eq!(paint(&server, 1).await, [1, 1, 0]);
    assert_eq!(paint(&server, 2).await, [1, 0, 1]);
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "clear", 5).await;
    assert_eq!(paint(&server, 1).await, [1, 0, 1]);
    server.stop().await;
}

/// Each person has their own value of a required field. A person without one sees
/// the rest of the row, whether the field never had a default or lost it in an
/// update.
#[tokio::test]
async fn a_required_scoped_field_of_a_row_needs_no_default() {
    // Today a child shows nothing while one of its required inputs is unavailable.
    let parts = [
        ("{s.items.map(item=><p>{item.title}{item.tag}</p>)}", 1),
        (
            "{s.items.map(item=><Line title={item.title} tag={item.tag}/>)}",
            0,
        ),
    ];
    for (part, titles) in parts {
        for had_default in [false, true] {
            required_without_a_default(part, titles, had_default).await;
        }
    }
}

/// `titles` counts the titles of a row that a person without a value sees.
async fn required_without_a_default(part: &str, titles: usize, had_default: bool) {
    const LINE: &str = "const Line = pattern((s:PatternState<{title:string;tag:string}>)=>({[UI]:<p>{s.title}{s.tag}</p>}));";
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, target, 10, grant).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,type PerUser,UI} from "@commonfabric/pattern-language";
type Item = {title:string;tag:PerUser<string>};
type State = {items:Default<Item[],[]>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"first",tag:"given"});});
const mark = handler<void,State>((_,s)=>{for(const item of s.items) item.tag="changed";});
const rename = handler<void,State>((_,s)=>{for(const item of s.items) item.title="second";});
const copy = handler<void,State>((_,s)=>{for(const item of s.items) item.title=item.tag;});
LINE
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), mark:mark(s), rename:rename(s), copy:copy(s), items:s.items,
    [UI]: <div>PART</div>
}));
"#
    .replace("LINE", if part.contains("<Line") { LINE } else { "" })
    .replace("PART", part);
    let first = if had_default {
        source.replace("PerUser<string>", r#"PerUser<Default<string,"none">>"#)
    } else {
        source.clone()
    };
    let mut page = pattern(&mut owner, target, &first, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    invoke_unit(&mut owner, app, "add", 3).await;
    if had_default {
        let saved = upgrade(&mut owner, target, &source, &page, 4, 1).await;
        let SaveResult::Accepted { lock, .. } = saved else {
            panic!("{saved:?}")
        };
        page = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    }

    let paint = async |server: &Server, viewer| {
        let tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
        let (_, render) = Tab::show(tab, part, app, &page).await;
        ["first", "second", "given", "changed", "none"].map(|text| times(&render, text))
    };
    assert_eq!(paint(&server, 1).await, [1, 0, 1, 0, 0]);
    assert_eq!(paint(&server, 2).await, [titles, 0, 0, 0, 0], "{part}");
    for (name, nonce) in [("add", 5), ("mark", 6), ("rename", 7)] {
        invoke_unit(&mut owner, app, name, nonce).await;
    }
    assert_eq!(paint(&server, 1).await, [0, 2, 0, 2, 0]);
    assert_eq!(paint(&server, 2).await, [0, 2 * titles, 0, 0, 0], "{part}");

    server.stop().await;
    server = Server::start(dir.path(), 99).await;
    assert_eq!(paint(&server, 1).await, [0, 2, 0, 2, 0]);
    assert_eq!(paint(&server, 2).await, [0, 2 * titles, 0, 0, 0], "{part}");
    // An event that reads the value of a person who has none has nothing to store.
    let mut other = server.connect(2).await;
    let event = unit_event(&mut other, app, "copy", 8).await;
    let reply = invoke(&mut other, event).await;
    let Outcome::Receipt(receipt) = &reply.replies[0].kind else {
        panic!("{reply:?}")
    };
    assert_eq!(receipt.disposition, Disposition::Fault);
    invoke_unit(&mut other, app, "mark", 9).await;
    assert_eq!(paint(&server, 2).await, [0, 2, 0, 2, 0]);
    invoke_unit(&mut other, app, "copy", 10).await;
    assert_eq!(paint(&server, 1).await, [0, 0, 0, 4, 0]);
    server.stop().await;
}

/// A rule runs for a person who has no session, and an event on a branch stores
/// no value for a person or a session. A new row can have only the default
/// there.
#[tokio::test]
async fn a_new_row_has_the_default_where_its_creator_can_have_no_value() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = r#"
import {handler,members,onInsert,pattern,type Default,type PatternState,type PerSession,type PerUser,type Principal}
    from "@commonfabric/pattern-language";
type Item = {title:string;note:PerUser<Default<string,"nothing">>;draft:PerSession<Default<string,"empty">>};
type State = {items:Default<Item[],[]>};
type Entry = {role:"sender"|"reader"|"writer"|"owner";subject?:Principal};
const add = handler<{draft:string;note:string},State>(({draft,note},s)=>{s.items.push({title:"added",draft,note});});
const welcome = handler<Entry,State>((_,s)=>{s.items.push({title:"joined",note:"given"});});
export const Page = pattern((s:PatternState<State>)=>{
    onInsert(members(),welcome(s));
    return {add:add(s),items:s.items.map(({title,note,draft})=>({title,note,draft}))};
});
"#;
    let page = pattern(&mut owner, target, source, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    let items = page.views.active["entry#Page.items"];
    let typed = source.replace(r#"note:"given""#, r#"draft:"typed""#);
    let typed = pattern(&mut owner, target, &typed, 3).await;
    let typed_app = instance(&mut owner, target, &typed, 4, &[]).await;

    // The rule runs for the owner, who adds the member.
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 10, grant).await;
    let mut other = server.connect(2).await;
    let mine = rows(&mut owner, app, items, None).await;
    assert_eq!(ids(&mine).len(), 1);
    assert!(holds(&mine, "given") && holds(&mine, "empty"));
    let others = rows(&mut other, app, items, None).await;
    assert!(holds(&others, "nothing") && holds(&others, "empty"));
    let typed_items = typed.views.active["entry#Page.items"];
    let refused_rows = rows(&mut owner, typed_app, typed_items, None).await;
    assert!(ids(&refused_rows).is_empty());

    let branch = fork_now(&mut owner, target, 11).await;
    let unsupported = |case| Some(ReasonClass::Unsupported(case));
    for (nonce, draft, note, reason) in [
        (12, "empty", "nothing", None),
        (13, "typed", "nothing", unsupported(Unsupported::Branch)),
        (14, "empty", "merged", unsupported(Unsupported::Branch)),
    ] {
        let mut call = unit_event(&mut owner, app, "add", nonce).await;
        call.arguments = arguments(&[(0, text(draft)), (1, text(note))].into()).unwrap();
        let call = ClientMessage::Event(call).encode_scoped(Some(branch));
        let reply = exchange(&mut owner, call.unwrap()).await;
        let frame = FrameMessage::decode_batch(&reply).unwrap().0;
        assert_eq!(refused(&frame.replies[0].kind), reason, "{draft} {note}");
    }
    // The merge runs each event again in the space. The owner can have a value
    // of their own there, but still has no session.
    let merge = one(branch.to_le_bytes());
    let merge = event(target, 15, SpaceVerbId::Merge, merge, None);
    let merged = invoke(&mut owner, merge).await;
    let typed = unsupported(Unsupported::TabValue);
    assert_merge(result(&merged), &[None, typed, None]);
    let mine = rows(&mut owner, app, items, None).await;
    assert_eq!(ids(&mine).len(), 3);
    assert!(holds(&mine, "added") && !holds(&mine, "typed"));
    let others = rows(&mut other, app, items, None).await;
    assert!(holds(&mine, "merged") && !holds(&others, "merged"));
    server.stop().await;
}

/// DATA-61. A merge checks each event against what the merging session may send.
/// It reports a verb that the session may not send, so a session that may not
/// read the space merges nothing.
#[tokio::test]
async fn a_merge_sends_only_what_the_merging_session_may_send() {
    use commonfabric_core_exec::space_instance::SPACE_LINEAGE;
    use commonfabric_core_identity::Covered;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = r#"
import {handler,pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"added"});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),items:s.items.map(({title})=>({title}))
}));
"#;
    let page = pattern(&mut owner, target, source, 1).await;
    let app = instance(&mut owner, target, &page, 2, &[]).await;
    let branch = fork_now(&mut owner, target, 3).await;
    let call = unit_event(&mut owner, app, "add", 4).await;
    let call = ClientMessage::Event(call).encode_scoped(Some(branch));
    let reply = exchange(&mut owner, call.unwrap()).await;
    let frame = FrameMessage::decode_batch(&reply).unwrap().0;
    assert_eq!(result(&frame), &Value::Unit);

    let merge = |n, branch: u64| {
        let branch = one(branch.to_le_bytes());
        event(target, n, SpaceVerbId::Merge, branch, None)
    };
    let scoped = async |scope: Scope| {
        let scope = Some(scope.encode().unwrap());
        let (session, control) = server.scoped(1, vec![], scope).await;
        assert!(matches!(control, Control::Welcome { .. }), "{control:?}");
        session
    };
    let mut blind = scoped(Scope {
        reads: Some(vec![]),
        ..Scope::ALL
    })
    .await;
    // The answer does not tell whether the space has the branch.
    for (n, branch) in [(5, branch), (6, branch + 1)] {
        let frame = invoke(&mut blind, merge(n, branch)).await;
        let class = refused(&frame.replies[0].kind);
        assert_eq!(class, Some(ReasonClass::NotFound));
    }

    let mut narrow = scoped(Scope {
        verbs: Covered::Only(vec![(SPACE_LINEAGE.0, "merge".into())]),
        ..Scope::ALL
    })
    .await;
    let merged = invoke(&mut narrow, merge(7, branch)).await;
    assert_merge(result(&merged), &[Some(ReasonClass::SCOPE)]);
    let items = page.views.active["entry#Page.items"];
    assert!(ids(&rows(&mut owner, app, items, None).await).is_empty());
    server.stop().await;
}

pub(super) const SPACE_WISH: &str = r#"
import {pattern,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name?:Wish<string,"space","title">}>)=>({
    [UI]: <p>{s.name ?? "missing"}</p>
}));
"#;

#[tokio::test]
async fn a_private_root_publishes_only_to_its_reader() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, target, class) = private_space(dir.path()).await;
    let card = pattern(&mut owner, target, CARD, 1).await;
    let private = Value::Record([(1, text("Alice only")), (2, Value::Int(class.into()))].into());
    let root = instance(&mut owner, target, &card, 2, &[("title", private)]).await;
    designate(&mut owner, root).await;
    let page = pattern(&mut owner, target, SPACE_WISH, 3).await;
    let app = instance(&mut owner, target, &page, 4, &[]).await;
    shows(open(&server, 1, app, &page).await, "Alice only");
    shows(open(&server, 2, app, &page).await, "missing");
    server.stop().await;
}

#[tokio::test]
async fn a_rule_finds_what_the_root_of_its_space_offers() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    for (n, role) in [(2, Role::Writer), (3, Role::Reader)] {
        commit(&mut owner, space, 10 + n, SpaceVerb::Grant(person(n), role)).await;
    }
    let source = r#"
import {pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {text:Default<string,"offered">};
export const Page = pattern((s:PatternState<State>)=>({text:s.text}));
"#;
    let lock = save_as(&mut owner, space, source, 20, true).await;
    let root = instance(&mut owner, space, &lock, 21, &[]).await;
    designate(&mut owner, root).await;
    let source = r#"
import {
    handler,isUnavailable,once,pattern,type Default,type PatternState,UI,type Wish,
} from "@commonfabric/pattern-language";
type State = {
    text:Wish<string,"space","text">;
    told:Default<string,"nothing">;
    copy:Default<string,"nothing">;
    stamp:Default<number,0>;
};
const tell = handler<{note:string},State>(({note},s)=>{s.told=note;});
const save = handler<{note:string},State>(({note},s)=>{s.copy=note;});
const touch = handler<void,State>((_,s)=>{s.stamp+=1;});
export const Page = pattern((s:PatternState<State>)=>{
    const telling=tell(s);
    const saving=save(s);
    const told=once(telling,{note:isUnavailable(s.text) ? "no text" : "a text"});
    const saved=once(saving,{note:s.text});
    return {
        telling,saving,touch:touch(s),waiting:told.pending||saved.pending,
        [UI]:<p>{s.told}{s.copy}</p>
    };
});
"#;
    // The events of a rule run as the person who made the instance.
    let page = pattern(&mut owner, space, source, 22).await;
    let mut second = server.connect(2).await;
    let app = instance(&mut second, space, &page, 23, &[]).await;
    // The rule runs after an event. The second one finds that its events have run.
    let view = page.views.active["entry#Page.[UI]"];
    for n in [24, 25] {
        invoke_unit(&mut second, app, "touch", n).await;
        sees(&server, 3, app, view, "offered").await;
        sees(&server, 3, app, view, "a text").await;
        let third = open(&server, 3, app, &page).await;
        assert!(!gives(&third, "no text"), "{third:?}");
    }
    server.stop().await;
}

/// DATA-93: the root offers a text of the first person if a flag is set, which only the
/// first two persons may read. A rule of the second person sends that it finds no offer.
/// A place that everybody reads must not get this event, because it tells the flag. A
/// place of the second person may. If nothing private decides that there is no offer,
/// everybody may read that.
#[tokio::test]
async fn a_rule_without_an_offer_tells_only_those_who_may_know_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    for (n, role) in [(2, Role::Writer), (3, Role::Reader)] {
        commit(&mut owner, space, 10 + n, SpaceVerb::Grant(person(n), role)).await;
    }
    let source = r#"
import {
    pattern,type AnyOf,type Confidential,type Default,type PatternState,type Principal,
    type UserRole,
} from "@commonfabric/pattern-language";
type User<S> = {type:"https://commonfabric.org/cfc/atom/User";subject:S};
type State = {
    first:Principal;
    text:Confidential<Default<string,"secret">,readonly [UserRole<"first">]>;
    flag:Confidential<Default<boolean,true>,readonly [AnyOf<readonly [User<"FIRST">,User<"SECOND">]>]>;
};
export const Page = pattern((s:PatternState<State>)=>({text:s.text, chosen:s.flag ? s.text : "x"}));
"#
    .replace("FIRST", &did(&id(1)))
    .replace("SECOND", &did(&id(2)));
    let lock = save_as(&mut owner, space, &source, 20, true).await;
    let first = [("first", text(&did(&id(1))))];
    let root = instance(&mut owner, space, &lock, 21, &first).await;
    designate(&mut owner, root).await;
    let source = r#"
import {
    handler,isUnavailable,once,pattern,type Confidential,type CurrentPrincipal,type Default,
    type PatternState,type PerUser,UI,type Wish,
} from "@commonfabric/pattern-language";
type Own = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
type State = {
    text:Wish<string,"space","text">;
    chosen:Wish<string,"space","chosen">;
    told:Default<string,"nothing">;
    choice:Default<string,"nothing">;
    stamp:Default<number,0>;
    own:PerUser<Confidential<Default<string,"nothing">,Own>>;
};
const tell = handler<{note:string},State>(({note},s)=>{s.told=note;});
const choose = handler<{note:string},State>(({note},s)=>{s.choice=note;});
const touch = handler<void,State>((_,s)=>{s.stamp+=1;});
const keep = handler<{note:string},State>(({note},s)=>{s.own=note;});
export const Page = pattern((s:PatternState<State>)=>{
    const telling=tell(s);
    const choosing=choose(s);
    const keeping=keep(s);
    const told=once(telling,{note:isUnavailable(s.text) ? "no text" : "a text"});
    const chosen=once(choosing,{note:isUnavailable(s.chosen) ? "no choice" : "a choice"});
    const kept=once(keeping,{note:isUnavailable(s.chosen) ? "kept" : "not kept"});
    return {
        telling,choosing,keeping,touch:touch(s),own:s.own,
        waiting:told.pending||chosen.pending||kept.pending,
        [UI]:<p>{s.told}{s.choice}</p>
    };
});
"#;
    // The events of a rule run as the person who made the instance.
    let page = pattern(&mut owner, space, source, 22).await;
    let mut second = server.connect(2).await;
    let app = instance(&mut second, space, &page, 23, &[]).await;
    let own = page.views.active["entry#Page.own"];
    // The rule runs after an event. The second one finds that its events have run.
    for n in [24, 25] {
        let press = unit_event(&mut second, app, "touch", n).await;
        let reply = invoke_when_free(&mut second, press).await;
        assert!(
            matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
            "{reply:?}"
        );
        sees(&server, 2, app, own, "kept").await;
        let view = page.views.active["entry#Page.[UI]"];
        sees(&server, 3, app, view, "no text").await;
        let third = open(&server, 3, app, &page).await;
        assert!(!gives(&third, "no choice"), "{third:?}");
    }
    server.stop().await;
}

/// One event can create several instances of a pattern, also in a loop.
#[tokio::test]
async fn an_event_creates_several_instances() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let source = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Shown = {name:string};
export const Shop = pattern((s:PatternState<Shown>)=>({name:s.name,[UI]:<p>{s.name}</p>}));
type State = {shops:Default<{shop:InstanceRef<Shown>}[],[]>};
const one = handler<void,State>((_,s)=>{
    const shop:InstanceRef<Shown> = Shop({name:"first"});
    s.shops.push({shop});
});
const two = handler<void,State>((_,s)=>{
    const shop:InstanceRef<Shown> = Shop({name:"second"});
    s.shops.push({shop});
    const other:InstanceRef<Shown> = Shop({name:"third"});
    s.shops.push({shop:other});
    for (const name of ["fourth","fifth"]) {
        const next:InstanceRef<Shown> = Shop({name});
        s.shops.push({shop:next});
    }
});
export const Page = pattern((s:PatternState<State>)=>({
    one:one(s), two:two(s), names:s.shops.map(row=>({name:row.shop.name}))
}));
"#;
    let page = pattern(&mut owner, space, source, 1).await;
    let app = instance(&mut owner, space, &page, 2, &[]).await;
    invoke_unit(&mut owner, app, "one", 3).await;
    let names = page.views.active["entry#Page.names"];
    let before = rows(&mut owner, app, names, None).await;
    assert_value(&before, text("first"));
    invoke_unit(&mut owner, app, "two", 4).await;
    let after = rows(&mut owner, app, names, None).await;
    for name in ["first", "second", "third", "fourth", "fifth"] {
        assert_value(&after, text(name));
    }
    assert_eq!(ids(&after).len(), 5);
    server.stop().await;
    let data = sharded_path(&dir.path().join("directory/data"), space.0);
    let database = rusqlite::Connection::open(data.join("space.sqlite")).unwrap();
    let query = "SELECT count(*) FROM instances WHERE id<>?";
    let made: i64 = database
        .query_row(query, [app.1.as_slice()], |row| row.get(0))
        .unwrap();
    // The instance of the page is not counted.
    assert_eq!(made, 5);
}

/// A main page with a text for everybody and two that only the first person may read, as
/// their type says. One handler copies the last private text before it writes the next, and
/// adds it to a list whose rows get their readers from this handler alone.
const PRIVATE_TEXTS: &str = r#"
import {handler,pattern,type Confidential,type Default,type JSX,type MaxConfidentiality,type PatternState,UI,type Verb} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State = {
    open:Default<string,"">;
    written:Confidential<Default<string,"">,Owner>;
    copied:Confidential<Default<string,"">,Owner>;
    kept:MaxConfidentiality<Default<{text:string}[],[]>,Owner>;
};
type Shown = {
    open:string;
    written:Confidential<string,Owner>;
    copied:Confidential<string,Owner>;
    derived:Confidential<string,Owner>;
    known:Confidential<string,Owner>;
    say:Verb<{text:string}>;
    keep:Verb<{text:string}>;
    [UI]:JSX.Element;
};
const say = handler<{text:string},State>(({text},s)=>{s.open=text;});
const keep = handler<{text:string},State>(({text},s)=>{
    s.copied=s.written; s.kept.push({text:s.written}); s.written=text;
});
export const Page = pattern((s:PatternState<State>):Shown=>({
    open:s.open, written:s.written, copied:s.copied, derived:s.written+"!",
    known:s.kept.at(0)?.text ?? "", say:say(s), keep:keep(s), [UI]:<p>{s.open}</p>
}));
"#;

/// A page that shows each of these texts by itself, or why it does not.
const SHOWS_PRIVATE_TEXTS: &str = r#"
import {isUnavailable,pattern,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
type State = {
    open?:Wish<string,"space","open">;
    written?:Wish<string,"space","written">;
    copied?:Wish<string,"space","copied">;
    derived?:Wish<string,"space","derived">;
};
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<ul>
        <li>{"open "+(isUnavailable(s.open) ? "withheld" : s.open ?? "absent")}</li>
        <li>{"written "+(isUnavailable(s.written) ? "withheld" : s.written ?? "absent")}</li>
        <li>{"copied "+(isUnavailable(s.copied) ? "withheld" : s.copied ?? "absent")}</li>
        <li>{"derived "+(isUnavailable(s.derived) ? "withheld" : s.derived ?? "absent")}</li>
    </ul>
}));
"#;

const PRIVATE_NAMES: [&str; 4] = ["open", "written", "copied", "derived"];

/// Whether the server sent `part` in a message. A message holds text in two bytes for
/// each unit.
fn carries(message: &ServerMessage, part: &str) -> bool {
    let part: Vec<u8> = part.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let sent = message.encode().unwrap();
    sent.windows(part.len()).any(|bytes| bytes == part)
}

/// What the page shows for each name, or why the server does not open it.
fn private_texts(reply: &ServerMessage) -> String {
    if let ServerMessage::Refusal(refusal) = reply {
        return format!("{:?}", refusal.reason);
    }
    let shown = PRIVATE_NAMES.map(|name| {
        let states = ["shared", "secret", "withheld", "absent"];
        let shows = |state: &&str| carries(reply, &format!("{name} {state}"));
        states.into_iter().find(shows).unwrap_or("nothing")
    });
    let shown = shown.join(" ");
    // Nothing beside the texts of the page has one that the page withholds.
    assert_eq!(carries(reply, "secret-"), shown.contains("secret"));
    shown
}

/// A space of the first person with this main page and this other page.
struct PrivateTexts {
    space: Space,
    root: Space,
    app: Space,
    page: PlanLock,
}

impl PrivateTexts {
    async fn new(server: &Server) -> Self {
        let texts = Self::empty(server, SHOWS_PRIVATE_TEXTS).await;
        let mut owner = server.connect(1).await;
        texts.write(&mut owner, 1).await;
        texts.write(&mut owner, 2).await;
        texts
    }

    async fn empty(server: &Server, page: &str) -> Self {
        let mut owner = server.connect(1).await;
        let space = space_for_root(&mut owner).await;
        let grant = SpaceVerb::Grant(person(2), Role::Writer);
        commit(&mut owner, space, 10, grant).await;
        let page = page.replace("OWNER", &did(&id(1)));
        let page = pattern(&mut owner, space, &page, 11).await;
        let app = instance(&mut owner, space, &page, 12, &[]).await;
        let source = PRIVATE_TEXTS.replace("OWNER", &did(&id(1)));
        let lock = save_as(&mut owner, space, &source, 13, true).await;
        let root = instance(&mut owner, space, &lock, 14, &[]).await;
        designate(&mut owner, root).await;
        Self {
            space,
            root,
            app,
            page,
        }
    }

    async fn write(&self, owner: &mut Socket, n: u8) {
        use commonfabric_core_protocol::argument::Argument;
        for (verb, text, event) in [("keep", "secret", 20), ("say", "shared", 21)] {
            let text = format!("{text}-{n}");
            let text = vec![("text", Argument::Text(text.as_str().into()))];
            super::part_lookups::call(owner, self.root, verb, event + 2 * n, text).await;
        }
    }

    fn view(&self) -> Vec<u8> {
        let view = self.page.views.active["entry#Page.[UI]"];
        subscription(self.app.0, self.app.1, view)
    }
}

/// Another page of a space shows what the main page exports. Each person gets the texts
/// that they may read, whoever opens the page first, and the rest of the page.
#[tokio::test]
async fn a_page_shows_the_texts_of_the_main_page_only_to_their_readers() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let texts = PrivateTexts::new(&server).await;
    server.stop().await;

    // The second person is a member of the space and the third is not. With a grant they
    // read for the first person. A bound naming the second person admits the
    // space but excludes the first person's private texts.
    let sessions = [
        (2, None),
        (2, Some(true)),
        (2, Some(false)),
        (3, Some(true)),
        (3, Some(false)),
        (1, None),
    ];
    let server = Server::start(dir.path(), 99).await;
    let mut tabs = vec![];
    // The first person opens the page last, and in the second round before the others.
    for _ in 0..2 {
        tabs.clear();
        let mut seen = vec![];
        for (signer, bounded) in sessions {
            let grant = bounded.map(|bounded| {
                let reads = bounded.then(|| vec![key(2).did().clone()]);
                super::observations::read_grant_to(signer, &[10], reads)
            });
            let url = format!("ws://{}/ws", server.addr);
            let opened =
                socket::open_with_reader(url, signer, socket::browser(), grant.as_deref()).await;
            let mut tab = opened.0;
            let shown = private_texts(&open_view(&mut tab, texts.view()).await);
            seen.push(format!("{signer} {bounded:?}: {shown}"));
            tabs.push((tab, shown));
        }
        let expected = [
            "2 None: shared withheld withheld withheld",
            "2 Some(true): shared withheld withheld withheld",
            "2 Some(false): shared secret secret secret",
            "3 Some(true): shared withheld withheld withheld",
            "3 Some(false): shared secret secret secret",
            "1 None: shared secret secret secret",
        ];
        assert_eq!(seen, expected);
    }

    // A later text reaches the same open pages.
    let mut owner = server.connect(1).await;
    texts.write(&mut owner, 3).await;
    for (tab, shown) in &mut tabs {
        if !shown.starts_with("shared") {
            continue;
        }
        let mut private = false;
        loop {
            let limit = std::time::Duration::from_secs(8);
            let frame = tokio::time::timeout(limit, socket::receive(tab))
                .await
                .unwrap();
            private |= carries(&frame, "secret-");
            if carries(&frame, "open shared-3") {
                break;
            }
        }
        assert_eq!(private, shown.contains("secret"), "{shown}");
    }
    server.stop().await;
}

/// A program reads the same page as a browser, for each person.
#[tokio::test]
async fn a_program_reads_the_texts_of_the_main_page_on_another_page() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let texts = PrivateTexts::new(&server).await;
    for (signer, expected) in [
        (1, "shared secret secret secret"),
        (2, "shared withheld withheld withheld"),
    ] {
        let first = open(&server, signer, texts.app, &texts.page).await;
        assert_eq!(private_texts(&first), expected, "a browser of {signer}");
        let mut program = server.connect(signer).await;
        let read = open_view(&mut program, texts.view()).await;
        assert_eq!(private_texts(&read), expected, "a program of {signer}");
    }
    server.stop().await;
}

/// Exports that each read one export of the main page. An agent can read these, and not a
/// page with a template.
const EXPORTS_PRIVATE_TEXTS: &str = r#"
import {isUnavailable,pattern,type Confidential,type PatternState,type Wish} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State = {
    open?:Wish<string,"space","open">;
    written?:Wish<string,"space","written">;
    needed:Wish<string,"space","open">;
};
export const Page = pattern((s:PatternState<State>):{
    open:string;
    written:Confidential<string,Owner>;
    needed:string;
}=>({
    open:"open "+(isUnavailable(s.open) ? "withheld" : s.open ?? "absent"),
    written:"written "+(isUnavailable(s.written) ? "withheld" : s.written ?? "absent"),
    needed:"needed "+(isUnavailable(s.needed) ? "withheld" : s.needed)
}));
"#;

/// The sessions of a program: the first person, another member, the first person with a
/// limit to what that member may read, and an agent of the first person without and with
/// that limit. Each says whether it may read a private text.
async fn programs(server: &Server) -> Vec<(&'static str, bool, Socket)> {
    let (link, _) = super::observations::agent_credentials();
    let chain = vec![link.encode().unwrap()];
    let limit = Scope {
        reads: Some(vec![key(2).did().clone()]),
        ..Scope::ALL
    };
    let limit = Some(limit.encode().unwrap());
    let mut programs = vec![
        ("the owner", true, server.connect(1).await),
        ("a member", false, server.connect(2).await),
    ];
    for (name, private, signer, chain, scope) in [
        ("the owner, limited", false, 1, vec![], limit.clone()),
        ("an agent", true, 2, chain.clone(), None),
        ("an agent, limited", false, 2, chain, limit),
    ] {
        let (socket, welcome) = server.scoped(signer, chain, scope).await;
        assert!(
            matches!(welcome, Control::Welcome { .. }),
            "{name}: {welcome:?}"
        );
        programs.push((name, private, socket));
    }
    programs
}

/// Each session gets from the main page what its person may read, within its own limit. An
/// open read follows the main page.
#[tokio::test]
async fn an_agent_reads_the_texts_of_the_main_page_within_its_limit() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let texts = PrivateTexts::empty(&server, EXPORTS_PRIVATE_TEXTS).await;
    let mut owner = server.connect(1).await;
    texts.write(&mut owner, 1).await;
    let view = |name: &str| {
        let view = texts.page.views.active[&format!("entry#Page.{name}")];
        subscription(texts.app.0, texts.app.1, view)
    };
    let mut programs = programs(&server).await;
    for (name, private, program) in &mut programs {
        for text in ["open", "needed"] {
            let read = open_view(program, view(text)).await;
            let expected = format!("{text} shared-1");
            assert!(carries(&read, &expected), "{name}: {read:?}");
        }
        let read = open_view(program, view("written")).await;
        let shown = carries(&read, "written secret-1");
        assert_eq!(shown, *private, "{name}: {read:?}");
        assert_eq!(carries(&read, "secret"), *private, "{name}: {read:?}");
    }

    texts.write(&mut owner, 2).await;
    for (name, private, program) in &mut programs {
        let mut awaited = vec!["open shared-2", "needed shared-2"];
        if *private {
            awaited.push("written secret-2");
        }
        while !awaited.is_empty() {
            let limit = std::time::Duration::from_secs(8);
            let frame = tokio::time::timeout(limit, socket::receive(program)).await;
            let frame = frame.unwrap_or_else(|_| panic!("{name} waits for {awaited:?}"));
            awaited.retain(|text| !carries(&frame, text));
            assert!(*private || !carries(&frame, "secret"), "{name}: {frame:?}");
        }
    }
    server.stop().await;
}

/// Open reads find the text of a main page that the space gets later. A new instance ends
/// the session of some readers, which then open the page again.
#[tokio::test]
async fn an_open_read_finds_a_main_page_that_the_space_gets_later() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let source = EXPORTS_PRIVATE_TEXTS.replace("OWNER", &did(&id(1)));
    let read = pattern(&mut owner, space, &source, 11).await;
    let from = instance(&mut owner, space, &read, 12, &[]).await;
    let source = r#"
import {pattern,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{open?:Wish<string,"space","open">}>)=>({
    [UI]: <p>{s.open ?? "absent"}</p>
}));
"#;
    let page = pattern(&mut owner, space, source, 13).await;
    let app = instance(&mut owner, space, &page, 14, &[]).await;
    let source = r#"
import {pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{open:Default<string,"shared-1">}>)=>({open:s.open}));
"#;
    let main = save_as(&mut owner, space, source, 15, true).await;

    let mut program = server.connect(1).await;
    let view = read.views.active["entry#Page.open"];
    let first = open_view(&mut program, subscription(from.0, from.1, view)).await;
    assert!(carries(&first, "open absent"), "{first:?}");
    let browser = watch(&server, 1, app, &page, "absent").await;

    let args = [
        (1, Value::Bytes(lineage(&main).0.to_vec())),
        (2, Value::Record(Default::default())),
        (3, Value::Bool(true)),
    ];
    let args = arguments(&args.into()).unwrap();
    let make = event(space, 16, SpaceVerbId::Instantiate, args, None);
    created(&invoke_when_free(&mut owner, make).await);
    let mut kept = vec![];
    for (name, mut reader) in [("a program", program), ("a browser", browser)] {
        let limit = std::time::Duration::from_secs(8);
        let received = tokio::time::timeout(limit, receive(&mut reader)).await;
        let bytes = received.unwrap_or_else(|_| panic!("{name} still shows no main page"));
        if let Ok(frame) = ServerMessage::decode(&bytes) {
            assert!(carries(&frame, "shared-1"), "{name}: {frame:?}");
            kept.push(name);
        } else {
            let ended = Control::decode(&bytes);
            assert!(
                matches!(ended, Some(Control::Closing { .. })),
                "{name}: {ended:?}"
            );
        }
    }
    assert!(!kept.is_empty());
    shows(open(&server, 1, app, &page).await, "shared-1");
    server.stop().await;
}

/// A page that waits for a text, and opens again if the server ends its session.
struct Follower {
    name: String,
    browser: bool,
    request: Vec<u8>,
    tab: Socket,
}

impl Follower {
    async fn new(server: &Server, name: &str, browser: bool, (app, view): (Space, u32)) -> Self {
        Self {
            name: format!("{name}, browser {browser}"),
            browser,
            request: subscription(app.0, app.1, view),
            tab: server.connect(1).await,
        }
    }

    async fn connect(&mut self, server: &Server) {
        self.tab = if self.browser {
            socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await
        } else {
            server.connect(1).await
        };
    }

    async fn opens(&mut self, server: &Server, text: &str) {
        self.connect(server).await;
        let first = open_view(&mut self.tab, self.request.clone()).await;
        assert!(carries(&first, text), "{}: {first:?}", self.name);
    }

    async fn follows(&mut self, server: &Server, text: &str) {
        let limit = std::time::Duration::from_secs(8);
        let received = tokio::time::timeout(limit, receive(&mut self.tab)).await;
        let bytes = received.unwrap_or_else(|_| panic!("{} waits for {text}", self.name));
        let Ok(frame) = ServerMessage::decode(&bytes) else {
            let ended = Control::decode(&bytes);
            let closing = matches!(ended, Some(Control::Closing { .. }));
            assert!(closing, "{}: {ended:?}", self.name);
            return self.opens(server, text).await;
        };
        assert!(carries(&frame, text), "{}: {frame:?}", self.name);
    }
}

/// An open page finds the main page that its space gets later, and notices when this is
/// removed. So does a page of another space that shows an instance of this one. A space
/// has one main page in its life, so no other instance takes its place.
#[tokio::test]
async fn an_open_read_follows_the_only_main_page_of_a_space() {
    let dir = tempfile::tempdir().unwrap();
    let policy = serde_json::json!({"creators": {(did(&id(1))): 3}});
    std::fs::write(dir.path().join("creation.json"), policy.to_string()).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let near = space_for_root(&mut owner).await;
    let far = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let source = r#"
import {pattern,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{open?:Wish<string,"space","open">}>)=>({
    open:"open "+(s.open ?? "absent"), [UI]:<p>{"open "+(s.open ?? "absent")}</p>
}));
"#;
    let card = pattern(&mut owner, near, source, 11).await;
    let from = instance(&mut owner, near, &card, 12, &[]).await;
    let source = r#"
import {isUnavailable,pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{card:InstanceRef<{open:string}>}>)=>({
    [UI]:<p>{isUnavailable(s.card.open) ? "withheld" : s.card.open}</p>
}));
"#;
    let page = pattern(&mut owner, far, source, 13).await;
    let place = [("card", address(&server, from))];
    let app = instance(&mut owner, far, &page, 14, &place).await;
    let source = r#"
import {pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{open:Default<string,"nothing">}>)=>({open:s.open}));
"#;
    let main = save_as(&mut owner, near, source, 15, true).await;
    let first = [("open", text("shared-1"))];
    let first = instance(&mut owner, near, &main, 16, &first).await;
    let second = [("open", text("shared-2"))];
    let second = instance(&mut owner, near, &main, 17, &second).await;

    let mut followers = vec![];
    for (name, app, page) in [("near", from, &card), ("another space", app, &page)] {
        for browser in [false, true] {
            let view = (app, page.views.active["entry#Page.[UI]"]);
            followers.push(Follower::new(&server, name, browser, view).await);
        }
    }
    for follower in &mut followers {
        follower.opens(&server, "open absent").await;
    }
    // The browser designating the main page is watching a wish itself.
    // Its first reply has the outcome, even if its page changes in this turn.
    let mut caller = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    let view = card.views.active["entry#Page.[UI]"];
    let shown = open_view(&mut caller, subscription(from.0, from.1, view)).await;
    assert!(carries(&shown, "open absent"));
    designate(&mut caller, first).await;
    for follower in &mut followers {
        follower.follows(&server, "open shared-1").await;
    }

    let again = ClientMessage::DesignateRoot {
        space: second.0.to_vec(),
        instance: Some(second.1.to_vec()),
        client_event_id: vec![6; 32],
    };
    let reply = exchange(&mut owner, again.encode().unwrap()).await;
    let named = FrameMessage::decode_batch(&reply).is_ok_and(|(frame, _)| {
        matches!(
            frame.outcomes[..],
            [EventOutcome {
                kind: Outcome::Committed { .. },
                ..
            }]
        )
    });
    assert!(!named, "The space got a second main page");
    for follower in &mut followers {
        follower.opens(&server, "open shared-1").await;
    }

    let remove = event(near, 18, SpaceVerbId::Remove, one(first.1), None);
    result(&invoke_when_free(&mut owner, remove).await);
    for follower in &mut followers {
        follower.follows(&server, "open absent").await;
    }
    server.stop().await;
}

/// A main page whose private text is a field of another instance.
const LINKS_A_TEXT: &str = r#"
import {pattern,type Default,type PatternState,type Text} from "@commonfabric/pattern-language";
type State = {title:Text;open:Default<string,"shared-1">};
export const Page = pattern((s:PatternState<State>)=>({open:s.open, written:`${s.title}`}));
"#;

async fn main_page_with_linked_text(server: &Server, owner: &mut Socket, items: &str) -> Space {
    let space = space_for_root(owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(owner, space, 10, grant).await;
    let first = did(&id(1));
    let source = ITEMS
        .replace("ITEMS", items)
        .replace("OWNER", &first)
        .replace("write: write(s),", "write: write(s), items: s.items,");
    let list = pattern(owner, space, &source, 11).await;
    let guest = [("guest", text(&did(&id(2))))];
    let from = instance(owner, space, &list, 12, &guest).await;
    send_text(owner, from, "write", "secret-1", 13).await;
    let root = save_as(owner, space, LINKS_A_TEXT, 16, true).await;
    let relation = list.relations.active["entry#Page.items"];
    let items = (from, list.views.active["entry#Page.items"]);
    let field = FieldSource {
        instance: from.1,
        relation,
        row: only_row(server, owner, space, items).await,
        field: list.fields[&relation].active["title"],
    };
    let reply = link(owner, space, &root, field, 17).await;
    designate(owner, (space.0, created(&reply))).await;

    space
}

/// A grant bounded to the member cannot disclose the writer's private text.
#[tokio::test]
async fn a_linked_text_of_the_main_page_names_the_member_even_with_a_grant() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = main_page_with_linked_text(&server, &mut owner, WRITERS_ITEMS).await;
    let page = pattern(&mut owner, space, SHOWS_PRIVATE_TEXTS, 18).await;
    let app = instance(&mut owner, space, &page, 19, &[]).await;
    let view = page.views.active["entry#Page.[UI]"];
    let url = format!("ws://{}/ws", server.addr);
    let grant = super::observations::read_grant_to(2, &[10], Some(vec![key(2).did().clone()]));
    let (mut tab, _) =
        socket::open_with_reader(url.clone(), 2, socket::browser(), Some(&grant)).await;
    let reply = open_view(&mut tab, subscription(space.0, app.1, view)).await;
    assert_eq!(private_texts(&reply), "shared withheld absent absent");
    let mut writer = socket::authenticate_url(url.clone(), 1).await;
    let own = open_view(&mut writer, subscription(space.0, app.1, view)).await;
    assert_eq!(private_texts(&own), "shared secret absent absent");

    let source = EXPORTS_PRIVATE_TEXTS.replace("OWNER", &did(&id(2)));
    let page = pattern(&mut owner, space, &source, 20).await;
    let app = instance(&mut owner, space, &page, 21, &[]).await;
    let view = page.views.active["entry#Page.written"];
    let (mut row, _) = socket::open_with_reader(url, 2, ClientKind::Row, Some(&grant)).await;
    let reply = open_view(&mut row, subscription(space.0, app.1, view)).await;
    assert!(carries(&reply, "written withheld"), "{reply:?}");
    assert!(!carries(&reply, "secret-1"), "{reply:?}");
    server.stop().await;
}

/// The readers of a text that the main page takes from another instance are those that
/// this instance declares. For anybody else the main page lacks this text alone.
#[tokio::test]
async fn a_linked_text_of_the_main_page_is_withheld_by_itself() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let items = r#"Default<{title: Confidential<string, Person<"OWNER">>}[], []>"#;
    let space = main_page_with_linked_text(&server, &mut owner, items).await;
    let source = EXPORTS_PRIVATE_TEXTS.replace("OWNER", &did(&id(1)));
    let page = pattern(&mut owner, space, &source, 14).await;
    let app = instance(&mut owner, space, &page, 15, &[]).await;
    let browser_page = pattern(&mut owner, space, SHOWS_PRIVATE_TEXTS, 18).await;
    let browser_app = instance(&mut owner, space, &browser_page, 19, &[]).await;
    let view = browser_page.views.active["entry#Page.[UI]"];
    let mut programs = programs(&server).await;
    let url = format!("ws://{}/ws", server.addr);
    for (name, private, bounded) in [
        ("a member with a grant", true, false),
        ("a member with a bounded grant", false, true),
    ] {
        let reads = bounded.then(|| vec![key(2).did().clone()]);
        let grant = super::observations::read_grant_to(2, &[10], reads);
        let (mut tab, _) =
            socket::open_with_reader(url.clone(), 2, socket::browser(), Some(&grant)).await;
        let reply = open_view(&mut tab, subscription(space.0, browser_app.1, view)).await;
        let expected = if private {
            "shared secret absent absent"
        } else {
            "shared withheld absent absent"
        };
        assert_eq!(private_texts(&reply), expected, "{name}");
        let kind = ClientKind::Row;
        let opened = socket::open_with_reader(url.clone(), 2, kind, Some(&grant)).await;
        programs.push((name, private, opened.0));
    }
    for (name, private, mut program) in programs {
        for (text, expected) in [("open", "open shared-1"), ("written", "written secret-1")] {
            let view = page.views.active[&format!("entry#Page.{text}")];
            let read = open_view(&mut program, subscription(app.0, app.1, view)).await;
            let shown = text == "open" || private;
            assert_eq!(carries(&read, expected), shown, "{name}, {text}: {read:?}");
            assert!(shown || !carries(&read, "secret"), "{name}: {read:?}");
        }
    }
    server.stop().await;
}

/// A main page that offers the first instance added to it.
const OFFERS_A_CARD: &str = r#"
import {handler,pattern,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Card = {title:string};
type State = {cards:Default<{card:InstanceRef<Card>}[],[]>};
const add = handler<{card:InstanceRef<Card>},State>(({card},s)=>{s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({add:add(s), card:s.cards.at(0)?.card}));
"#;

/// A page that reads a title of the instance that the main page offers.
const READS_A_CARD: &str = r#"
import {isUnavailable,pattern,type InstanceRef,type PatternState,type Wish} from "@commonfabric/pattern-language";
type State = {card?:Wish<InstanceRef<{title:string}>,"space","card">};
export const Page = pattern((s:PatternState<State>)=>({
    title:s.card===undefined ? "no card" : isUnavailable(s.card.title) ? "withheld" : s.card.title
}));
"#;

/// A social space has no binding for either person's resources.
#[tokio::test]
async fn each_viewer_finds_their_resources_through_home() {
    use commonfabric_core_protocol::argument::Argument;
    use commonfabric_core_server::directory::system::HOME_ROOT;

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":8}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    commit(
        &mut owner,
        space,
        10,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    let consumer = r#"
import {pattern,handler,type InstanceRef,type PatternState,type Wish} from "@commonfabric/pattern-language";
type Resources = {suggestionsStatus:"missing"|"unavailable"|"stale"|"fresh"};
type State = {resources?:Wish<InstanceRef<Resources>,"home","resources">};
const status = handler<void,State>((_,s)=>{
    if (s.resources===undefined) return "unregistered";
    return s.resources.suggestionsStatus==="fresh" ? "first provider"
        : s.resources.suggestionsStatus==="stale" ? "second provider"
        : "missing suggestions";
});
export const Page = pattern((s:PatternState<State>)=>({status:status(s)}));
"#;
    let lock = pattern(&mut owner, space, consumer, 11).await;
    let app = instance(&mut owner, space, &lock, 12, &[]).await;
    // Home names only the suggestion fields of the provider. Each reader asks
    // the instance itself for the fields it uses (DATA-95).
    let panes = r#"
import {pattern,isUnavailable,type InstanceRef,type PatternState,type Wish} from "@commonfabric/pattern-language";
type Resources = {calendarStatus:string;inboxStatus:string;count:number};
type ResourceInput = {resources?:Wish<InstanceRef<Resources>,"home","resources">};
export const Page = pattern((s:PatternState<ResourceInput>)=>({
    summary:s.resources===undefined ? "unregistered"
        : `${s.resources.calendarStatus} ${s.resources.inboxStatus} ${isUnavailable(s.resources.count) ? "wrong type" : "readable"}`
}));
"#;
    let panes = pattern(&mut owner, space, panes, 20).await;
    let reader = instance(&mut owner, space, &panes, 21, &[]).await;
    let summary = panes.views.active["entry#Page.summary"];
    let check = async |viewer, nonce, expected: &str| {
        let mut socket = server.connect(viewer).await;
        let event = unit_event(&mut socket, app, "status", nonce).await;
        let reply = invoke(&mut socket, event).await;
        assert_eq!(result(&reply), &text(expected), "{reply:?}");
    };
    let modules: Vec<_> = HOME_ROOT
        .request
        .modules
        .iter()
        .map(|(name, source)| (name.as_str(), source.as_str()))
        .collect();
    for (viewer, status, expected) in [
        (1, "fresh", "first provider"),
        (2, "stale", "second provider"),
    ] {
        let bindings =
            |lock: &PlanLock| [(lock.principal_input("owner").unwrap(), principal(viewer))].into();
        let (frame, _, home) = install_instance_of(
            &server, viewer, viewer, "main.tsx", &modules, bindings, true,
        )
        .await;
        let Value::Bytes(root) = result(&frame) else {
            panic!("{frame:?}")
        };
        let target = (home.0, root.as_slice().try_into().unwrap());
        check(viewer, 16, "unregistered").await;
        let mut caller = server.connect(viewer).await;
        let provider = r#"
import {pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type State={status:Default<"missing"|"unavailable"|"stale"|"fresh","STATUS">;
    cards?:{id:string;card_revision:string;title:string;body:string}[]};
export const Page=pattern((s:PatternState<State>)=>({
    suggestionsStatus:s.status,suggestions:s.cards,
    calendarStatus:"calendar STATUS",inboxStatus:"inbox STATUS",count:"private text"
}));
"#
        .replace("STATUS", status);
        let resources = pattern(&mut caller, home, &provider, 13).await;
        let source = instance(&mut caller, home, &resources, 14, &[]).await;
        super::part_lookups::call(
            &mut caller,
            target,
            "setResources",
            15,
            vec![("provider", Argument::Handle(source.1))],
        )
        .await;
        check(viewer, 17, expected).await;
        let request = subscription(reader.0, reader.1, summary);
        let read = open_view(&mut caller, request).await;
        let expected = format!("calendar {status} inbox {status} wrong type");
        assert!(carries(&read, &expected), "{read:?}");
        assert!(!carries(&read, "private text"));
        if viewer == 2 {
            super::part_lookups::call(&mut caller, target, "setResources", 18, vec![]).await;
            check(viewer, 19, "unregistered").await;
        }
    }
    check(1, 18, "first provider").await;
    server.stop().await;
}

/// An event can carry an instance whose fields are unavailable (XSPACE-37).
#[tokio::test]
async fn a_question_stays_in_home_until_its_target_reports_done() {
    use commonfabric_core_protocol::argument::Argument;
    use commonfabric_core_server::directory::system::HOME_ROOT;

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules: Vec<_> = HOME_ROOT
        .request
        .modules
        .iter()
        .map(|(name, source)| (name.as_str(), source.as_str()))
        .collect();
    let bindings =
        |lock: &PlanLock| [(lock.principal_input("owner").unwrap(), principal(1))].into();
    let (frame, home, space) = set_up_home(&server, &modules, bindings).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let target = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    for (n, field, why) in [
        (11, "", "No answer"),
        (14, "done:false,", "Still open"),
        (17, "done:true,", "Already decided"),
    ] {
        let source = CARD.replace("title:s.title,", &format!("title:s.title, {field}"));
        let card = save_as(&mut owner, space, &source, n, false).await;
        let card = instance(
            &mut owner,
            space,
            &card,
            n + 1,
            &[("title", text("A card"))],
        )
        .await;
        let args = vec![
            ("shows", Argument::Handle(card.1)),
            ("why", Argument::Text(why.into())),
        ];
        super::part_lookups::call(&mut owner, target, "ask", n + 2, args).await;
    }
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    let view = home.views.active["entry#Home.[UI]"];
    let page = open_view(&mut tab, subscription(target.0, target.1, view)).await;
    assert!(carries(&page, "Home (2)"));
    assert!(carries(&page, "No answer"));
    assert!(carries(&page, "Still open"));
    assert!(!carries(&page, "Already decided"));
    server.stop().await;
}

/// A session finds an instance through the main page as it finds a text there.
#[tokio::test]
async fn a_program_reads_an_instance_that_the_main_page_offers() {
    use commonfabric_core_protocol::argument::Argument;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 10, grant).await;
    let lock = save_as(&mut owner, space, OFFERS_A_CARD, 11, true).await;
    let root = instance(&mut owner, space, &lock, 12, &[]).await;
    designate(&mut owner, root).await;
    let page = pattern(&mut owner, space, READS_A_CARD, 13).await;
    let app = instance(&mut owner, space, &page, 14, &[]).await;
    let view = subscription(app.0, app.1, page.views.active["entry#Page.title"]);
    let mut programs = programs(&server).await;
    for (name, _, program) in &mut programs {
        let read = open_view(program, view.clone()).await;
        assert!(carries(&read, "no card"), "{name}: {read:?}");
    }

    let card = save_as(&mut owner, space, CARD, 15, false).await;
    let card = instance(&mut owner, space, &card, 16, &[("title", text("A card"))]).await;
    let card = vec![("card", Argument::Handle(card.1))];
    super::part_lookups::call(&mut owner, root, "add", 17, card).await;
    for (name, _, program) in &mut programs {
        let limit = std::time::Duration::from_secs(8);
        let frame = tokio::time::timeout(limit, socket::receive(program)).await;
        let frame = frame.unwrap_or_else(|_| panic!("{name} waits for the card"));
        assert!(carries(&frame, "A card"), "{name}: {frame:?}");
    }
    server.stop().await;
}

/// A page with a handler and a rule that tell what they read of the main page's texts.
const TELLS_PRIVATE_TEXTS: &str = r#"
import {handler,isUnavailable,once,pattern,type Default,type PatternState,type PerUser,type Wish,UI} from "@commonfabric/pattern-language";
type State = {
    open?:Wish<string,"space","open">;
    written?:Wish<string,"space","written">;
    derived?:Wish<string,"space","derived">;
    known?:Wish<string,"space","known">;
    told:PerUser<Default<string,"nothing">>;
    sent:PerUser<Default<string,"nothing">>;
};
const tell = (text:string|undefined)=>text===undefined ? "absent" : text==="" ? "empty" : text;
const note = handler<{},State>((_,s)=>{
    s.told="told "+tell(s.open)+" "+tell(s.written)+" "+tell(s.derived)+" "+tell(s.known);
});
const keep = handler<{text:string},State>(({text},s)=>{
    s.sent="sent "+text+" "+tell(s.written)+" "+tell(s.derived)+" "+tell(s.known);
});
export const Page = pattern((s:PatternState<State>)=>{
    const send = keep(s);
    const text = tell(s.open)+" "+(isUnavailable(s.written) ? "withheld" : tell(s.written));
    const {pending} = once<PerUser<boolean>>(send, {text});
    return {
        note:note(s), send,
        [UI]:<ul>
            <li>{"open "+(isUnavailable(s.open) ? "withheld" : tell(s.open))}</li>
            <li>{s.told}</li>
            <li>{s.sent}</li>
            <li>{pending ? "waits" : "done"}</li>
            <button onClick={note(s)}>Note</button>
        </ul>
    };
});
"#;

/// A handler and a rule go on without a text that their person may not read (DATA-93). The
/// page can tell that it is withheld. Whether the main page stores a private text makes no
/// difference to them.
#[tokio::test]
async fn a_withheld_text_of_the_main_page_is_absent_for_a_handler_and_a_rule() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let texts = PrivateTexts::empty(&server, TELLS_PRIVATE_TEXTS).await;
    let mut owner = server.connect(1).await;
    let mut member = server.connect(2).await;
    let view = texts.page.views.active["entry#Page.[UI]"];
    let second = instance(&mut owner, texts.space, &texts.page, 15, &[]).await;
    // At first the main page has no private text, and for the second instance it has two.
    for (n, app, open_text) in [(30, texts.app, "empty"), (40, second, "shared-2")] {
        let page = format!("open {open_text}");
        let sent = format!("sent {open_text} absent absent absent absent");
        let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
        let mut frame = open_view(&mut tab, subscription(app.0, app.1, view)).await;
        assert!(carries(&frame, &page), "{page}: {frame:?}");
        let limit = std::time::Duration::from_secs(8);
        while !carries(&frame, &sent) {
            assert!(!carries(&frame, "sent "), "{page}: {frame:?}");
            let next = tokio::time::timeout(limit, socket::receive(&mut tab)).await;
            frame = next.unwrap_or_else(|_| panic!("{page}: the page does not show {sent}"));
        }

        let call = unit_event(&mut member, app, "note", n).await;
        let mut press = call.clone();
        press.client_event_id = vec![n + 1; 32];
        press.handler = texts.page.handlers.active["entry#note"];
        let told = format!("told {open_text} absent absent absent");
        for (socket, event) in [(&mut member, call), (&mut tab, press)] {
            let event = vec![ClientMessage::Event(event)];
            let outcomes = super::cross_space_verbs::outcomes(socket, event).await;
            // Nothing is there if the space was busy at first.
            let committed = matches!(
                outcomes.as_deref(),
                None | Some([Outcome::Committed { .. }])
            );
            assert!(committed, "{page}: {outcomes:?}");
            shows(open(&server, 2, app, &texts.page).await, &told);
        }
        for text in 1..=2 {
            texts.write(&mut owner, text).await;
        }
    }
    server.stop().await;
}

/// The main page offers a text of the first person if a flag of the second one says so.
/// A handler of the second person learns from the absence of the text what the flag says,
/// so it cannot store for everybody whether the text is there. It can store that it
/// lacks a text that no flag decides about.
#[tokio::test]
async fn a_handler_does_not_store_for_everybody_what_only_its_caller_may_read() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 10, grant).await;
    let source = r#"
import {handler,pattern,type Confidential,type Default,type PatternState,type Principal,type UserRole} from "@commonfabric/pattern-language";
type Person<T extends string> = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:T}];
type State = {
    owner:Principal;
    text:Confidential<Default<string,"secret">,readonly [UserRole<"owner">]>;
    flag:Confidential<Default<boolean,false>,Person<"MEMBER">>;
};
const choose = handler<{},State>((_,s)=>{s.flag=true;});
export const Page = pattern((s:PatternState<State>)=>({
    choose:choose(s), text:s.text, passed:s.flag ? s.text : "x"
}));
"#
    .replace("MEMBER", &did(&id(2)));
    let lock = save_as(&mut owner, space, &source, 11, true).await;
    let first = [("owner", text(&did(&id(1))))];
    let root = instance(&mut owner, space, &lock, 12, &first).await;
    designate(&mut owner, root).await;
    let source = r#"
import {handler,pattern,type Default,type PatternState,UI,type Wish} from "@commonfabric/pattern-language";
type State = {
    text?:Wish<string,"space","text">;
    passed?:Wish<string,"space","passed">;
    told:Default<string,"nothing">;
};
const tell = (text:string|undefined)=>text===undefined ? "absent" : "there";
const alone = handler<{},State>((_,s)=>{s.told="alone "+tell(s.text);});
const passed = handler<{},State>((_,s)=>{s.told="passed "+tell(s.passed);});
export const Page = pattern((s:PatternState<State>)=>({
    alone:alone(s), passed:passed(s), [UI]:<p>{s.told}</p>
}));
"#;
    let page = pattern(&mut owner, space, source, 13).await;
    let app = instance(&mut owner, space, &page, 14, &[]).await;
    let mut member = server.connect(2).await;
    let mut told = vec![];
    for (chosen, n) in [(false, 20), (true, 30)] {
        if chosen {
            invoke_unit(&mut member, root, "choose", n).await;
        }
        for (n, verb) in (n + 1..).zip(["passed", "alone"]) {
            let call = unit_event(&mut member, app, verb, n).await;
            let reply = invoke_when_free(&mut member, call).await;
            let stored = matches!(reply.outcomes[0].kind, Outcome::Committed { .. });
            told.push((chosen, verb, stored));
        }
    }
    let expected = [false, true].map(|chosen| [(chosen, "passed", false), (chosen, "alone", true)]);
    assert_eq!(told, expected.concat());
    shows(open(&server, 1, app, &page).await, "alone absent");
    server.stop().await;
}

/// The stored labels restrict nobody, so only the root's plan can withhold the
/// title.
#[tokio::test]
async fn a_wish_has_the_readers_that_the_root_declares() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let target = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 7, grant).await;
    let source = r#"
import {handler,pattern,type Confidential,type Default,type JSX,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"OWNER"}];
type State = {title:Confidential<Default<string,"">,Owner>};
const write = handler<{},State>((_,s)=>{ s.title = "written"; });
export const Page = pattern((s:PatternState<State>):{title:Confidential<string,Owner>; write:Verb<{}>; [UI]:JSX.Element}=>({
    title:s.title, write:write(s), [UI]: <p>{s.title}</p>
}));
"#
    .replace("OWNER", &did(&id(1)));
    let card = save_as(&mut owner, target, &source, 1, true).await;
    let root = instance(&mut owner, target, &card, 2, &[]).await;
    designate(&mut owner, root).await;
    invoke_unit(&mut owner, root, "write", 3).await;
    let page = pattern(&mut owner, target, SPACE_WISH, 4).await;
    let app = instance(&mut owner, target, &page, 5, &[]).await;
    for (person, reads) in [(1, true), (2, false)] {
        let answer = open(&server, person, app, &page).await;
        assert_eq!(gives(&answer, "written"), reads, "person {person}");
    }
    for (bounded, reads) in [(true, false), (false, true)] {
        let limit = bounded.then(|| vec![key(2).did().clone()]);
        let grant = super::observations::read_grant_to(2, &[10], limit);
        for kind in [ClientKind::Row, socket::browser()] {
            let url = format!("ws://{}/ws", server.addr);
            let (mut tab, _) = socket::open_with_reader(url, 2, kind, Some(&grant)).await;
            let view = page.views.active["entry#Page.[UI]"];
            let reply = open_view(&mut tab, subscription(app.0, app.1, view)).await;
            assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
            assert_eq!(carries(&reply, "written"), reads, "bounded {bounded}");
        }
    }
    server.stop().await;

    let store = Store::open(database(dir.path(), target.0)).unwrap();
    let key = schema::RelationKey {
        lineage: lineage(&card),
        relation: RelationId(card.relations.active["entry#Page/PerSpace"]),
    };
    let rows = store.read(|s| s.scan_relation(key)).unwrap();
    let [row] = &rows[..] else { panic!("{rows:?}") };
    assert!(stored_open(&store, row), "{row:?}");
}

/// The handler gets the whole state, so its call carries the wish.
#[tokio::test]
async fn a_handler_reads_a_wish_that_the_root_lacks_as_absent() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let target = space_for_root(&mut owner).await;
    let card = pattern(&mut owner, target, CARD, 1).await;
    let root = instance(&mut owner, target, &card, 2, &[("title", text("Root"))]).await;
    designate(&mut owner, root).await;
    let source = r#"
import {handler,pattern,type AdmitsSender,type Default,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
type State = {name?:Wish<string,"space","subtitle">, seen:Default<string,"nothing">};
const note = handler<AdmitsSender<{}>,State>((_,s)=>{ s.seen = s.name ?? "missing"; });
export const Page = pattern((s:PatternState<State>)=>({ note:note(s), [UI]: <p>{s.seen}</p> }));
"#;
    let page = pattern(&mut owner, target, source, 3).await;
    let app = instance(&mut owner, target, &page, 4, &[]).await;
    invoke_unit(&mut owner, app, "note", 6).await;
    shows(open(&server, 1, app, &page).await, "missing");

    // Someone who may not read the space may not learn what its root offers.
    let grant = SpaceVerb::Grant(person(2), Role::Sender);
    commit(&mut owner, target, 7, grant).await;
    let mut sender = server.connect(2).await;
    let call = unit_event(&mut sender, app, "note", 8).await;
    let reply = invoke(&mut sender, call).await;
    assert_wish_refused(&reply, "subtitle");
    server.stop().await;
}

/// DATA-93: a flag, which only the first two persons may read, decides whether the root
/// offers a text of the first person. The handler of the second person finds no offer and
/// so learns the flag. What it stores for everybody must not tell the third person.
/// It may store that it finds no offer where nothing private decides this. The private
/// field of each person, which the root offers in the other case, does not change that.
#[tokio::test]
async fn a_withheld_wish_does_not_tell_others_what_its_reader_read_before() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    for (n, role) in [(2, Role::Writer), (3, Role::Reader)] {
        commit(&mut owner, space, 10 + n, SpaceVerb::Grant(person(n), role)).await;
    }
    let source = r#"
import {
    handler,pattern,type AnyOf,type Confidential,type CurrentPrincipal,type Default,type PatternState,
    type PerUser,type Principal,type UserRole,
} from "@commonfabric/pattern-language";
type User<S> = {type:"https://commonfabric.org/cfc/atom/User";subject:S};
type State = {
    first:Principal;
    text:Confidential<Default<string,"secret">,readonly [UserRole<"first">]>;
    open:Default<boolean,true>;
    flag:Confidential<Default<boolean,false>,readonly [AnyOf<readonly [User<"FIRST">,User<"SECOND">]>]>;
    own:PerUser<Confidential<Default<string,"">,readonly [User<CurrentPrincipal>]>>;
};
const choose = handler<{},State>((_,s)=>{s.flag=true;});
const keep = handler<{},State>((_,s)=>{s.own="mine";});
export const Page = pattern((s:PatternState<State>)=>({
    choose:choose(s), keep:keep(s), text:s.text, chosen:s.flag ? s.text : "x",
    either:s.open ? s.text : s.own
}));
"#
    .replace("FIRST", &did(&id(1)))
    .replace("SECOND", &did(&id(2)));
    let lock = save_as(&mut owner, space, &source, 20, true).await;
    let first = [("first", text(&did(&id(1))))];
    let root = instance(&mut owner, space, &lock, 21, &first).await;
    designate(&mut owner, root).await;
    let source = r#"
import {handler,pattern,type Default,type PatternState,UI,type Wish} from "@commonfabric/pattern-language";
type State = {
    text?:Wish<string,"space","text">;
    chosen?:Wish<string,"space","chosen">;
    either?:Wish<string,"space","either">;
    told:Default<string,"nothing">;
};
const alone = handler<{},State>((_,s)=>{s.told=s.text===undefined ? "no text" : "a text";});
const passed = handler<{},State>((_,s)=>{s.told=s.chosen===undefined ? "no choice" : "a choice";});
const other = handler<{},State>((_,s)=>{s.told=s.either===undefined ? "no other" : "another";});
export const Page = pattern((s:PatternState<State>)=>({
    alone:alone(s), passed:passed(s), other:other(s), [UI]:<p>{s.told}</p>
}));
"#;
    let page = pattern(&mut owner, space, source, 22).await;
    let app = instance(&mut owner, space, &page, 23, &[]).await;

    let mut second = server.connect(2).await;
    let view = page.views.active["entry#Page.[UI]"];
    for (chosen, n) in [(false, 30), (true, 40)] {
        if chosen {
            invoke_unit(&mut second, root, "choose", n).await;
        }
        for (n, name, told) in [
            (n + 1, "passed", None),
            (n + 2, "alone", Some("no text")),
            (n + 3, "other", Some("no other")),
        ] {
            let mut press = unit_event(&mut second, app, name, n).await;
            press.handler = page.handlers.active[&format!("entry#{name}")];
            let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
            open_view(&mut tab, subscription(app.0, app.1, view)).await;
            let reply = invoke_when_free(&mut tab, press).await;
            let stored = matches!(reply.outcomes[0].kind, Outcome::Committed { .. });
            let third = open(&server, 3, app, &page).await;
            assert!(!gives(&third, "no choice"), "chosen: {chosen}: {reply:?}");
            assert_eq!(stored, told.is_some(), "{name}, {chosen}: {reply:?}");
            assert!(told.is_none_or(|told| gives(&third, told)), "{name}");
        }
    }
    server.stop().await;
}

/// A list asks for each row whether the wish has a value. A branch does not read the
/// root, so the wish has none there.
#[tokio::test]
async fn a_list_shows_whether_a_wish_has_a_value() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, wishing) = wishing(&server, CARD).await;
    let source = r#"
import {handler,isReady,isUnavailable,pattern,type Default,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
type State = {name?:Wish<string,"space","title">, rows:Default<{text:string}[],[]>};
const add = handler<{},Pick<State,"rows">>((_,s)=>{ s.rows.push({text:"row"}); });
export const Page = pattern((s:PatternState<State>)=>({
    add: add(s),
    [UI]: <main>
        <ul>{s.rows.map(row=><li>{isUnavailable(s.name) ? "no name" : s.name}</li>)}</ul>
        <ol>{s.rows.filter(row=>isReady(s.name)).map(row=><li>{row.text}</li>)}</ol>
        <ol>{s.rows.filter(row=>!isReady(s.name)).map(row=><li>{`${row.text} without`}</li>)}</ol>
    </main>
}));
"#;
    let page = pattern(&mut owner, wishing.space, source, 20).await;
    let app = instance(&mut owner, wishing.space, &page, 21, &[]).await;
    invoke_unit(&mut owner, app, "add", 22).await;
    let branch = fork_now(&mut owner, wishing.space, 23).await;
    let view = page.views.active["entry#Page.[UI]"];
    for (branch, seen, unseen) in [
        (
            None,
            ["shared", "row"].as_slice(),
            ["no name", "row without"].as_slice(),
        ),
        (
            Some(branch),
            &["no name", "row without"],
            &["shared", "row"],
        ),
    ] {
        let request = ClientMessage::decode(&subscription(app.0, app.1, view)).unwrap();
        let request = request.encode_scoped(branch).unwrap();
        let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        let ServerMessage::First(first) = open_view(&mut tab, request).await else {
            panic!("the page on {branch:?}")
        };
        for word in seen {
            assert!(
                contains_value(&first.rows, text(word)),
                "{word} on {branch:?}"
            );
        }
        for word in unseen {
            assert!(
                !contains_value(&first.rows, text(word)),
                "{word} on {branch:?}"
            );
        }
    }
    server.stop().await;
}

/// Presses the button of an open page. The browser queue writes the row, and
/// the directory writes the one of a call from outside.
async fn press_note(server: &Server, app: Space, lock: &PlanLock, nonce: u8) {
    let mut owner = server.connect(1).await;
    let mut press = unit_event(&mut owner, app, "note", nonce).await;
    press.handler = lock.handlers.active["entry#note"];
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    let view = lock.views.active["entry#Page.[UI]"];
    open_view(&mut tab, subscription(app.0, app.1, view)).await;
    let reply = invoke_when_free(&mut tab, press).await;
    assert!(
        matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
        "{reply:?}"
    );
}

/// Writes the state beside an input whose value comes from somewhere else, in
/// each way that stores a row, and expects the page to show `given` each time.
async fn write_beside(
    dir: &Path,
    mut server: Server,
    (target, app): (Space, Space),
    page: (&str, &PlanLock),
    given: &str,
) -> Server {
    let (source, lock) = page;
    let mut owner = server.connect(1).await;
    let seen = |seen: &str| format!("{given} {seen}");
    shows(open(&server, 1, app, lock).await, &seen("nothing"));
    let undo = |n: u8, undone: u8| event(target, n, SpaceVerbId::Undo, one([undone; 32]), None);

    // The undo of the first event removes the row, and the undo of a later one
    // writes the row that was there before.
    press_note(&server, app, lock, 100).await;
    shows(open(&server, 1, app, lock).await, &seen("nothing!"));
    result(&invoke_when_free(&mut owner, undo(101, 100)).await);
    shows(open(&server, 1, app, lock).await, &seen("nothing"));
    invoke_unit(&mut owner, app, "note", 102).await;
    press_note(&server, app, lock, 103).await;
    shows(open(&server, 1, app, lock).await, &seen("nothing!!"));
    result(&invoke_when_free(&mut owner, undo(104, 103)).await);
    shows(open(&server, 1, app, lock).await, &seen("nothing!"));

    invoke_unit(&mut owner, app, "note", 106).await;
    shows(open(&server, 1, app, lock).await, &seen("nothing!!"));

    // The save gives the row a new field.
    let next = source.replace(
        "seen:Default",
        r#"later:Default<string,"later">; seen:Default"#,
    );
    let saved = upgrade(&mut owner, target, &next, lock, 108, 1).await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    let lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    shows(open(&server, 1, app, &lock).await, &seen("nothing!!"));
    drop(owner);
    server.stop().await;
    server = Server::start(dir, 99).await;
    let mut owner = server.connect(1).await;
    shows(open(&server, 1, app, &lock).await, &seen("nothing!!"));
    invoke_unit(&mut owner, app, "note", 109).await;
    shows(open(&server, 1, app, &lock).await, &seen("nothing!!!"));
    server
}

/// A page that writes its own state beside `TITLE`.
const BESIDE: &str = r#"
import {handler,pattern,type Default,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
type State = {TITLE; seen:Default<string,"nothing">};
const note = handler<{},Pick<State,"seen">>((_,s)=>{ s.seen = s.seen + "!"; });
export const Page = pattern((s:PatternState<State>)=>({ note:note(s), [UI]: <main><p>{`${s.title} ${s.seen}`}</p><button onClick={note(s)}>Note</button></main> }));
"#;

/// A wish stores nothing, so a handler can write the state beside it. The space
/// stays open when a save takes the wish away.
#[tokio::test]
async fn a_handler_writes_state_beside_a_required_wish() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let target = space_for_root(&mut owner).await;
    let card = pattern(&mut owner, target, CARD, 1).await;
    let root = instance(&mut owner, target, &card, 2, &[("title", text("Root"))]).await;
    designate(&mut owner, root).await;
    let wish = r#"title:Wish<string,"space","title">"#;
    let source = BESIDE.replace("TITLE", wish);
    let page = pattern(&mut owner, target, &source, 3).await;
    let app = instance(&mut owner, target, &page, 4, &[]).await;
    let server = write_beside(dir.path(), server, (target, app), (&source, &page), "Root").await;

    let mut owner = server.connect(1).await;
    let plain = BESIDE.replace("TITLE", "title:string");
    upgrade(&mut owner, target, &plain, &page, 110, 2).await;
    let call = unit_event(&mut owner, app, "note", 111).await;
    invoke_when_free(&mut owner, call).await;
    // Whatever these two answered, the space still takes events.
    let after = instance(&mut owner, target, &card, 112, &[("title", text("After"))]).await;
    shows(open(&server, 1, after, &card).await, "After");
    server.stop().await;
}

/// The row that a handler wrote beside the wish has a label for it. That does
/// not stand in the way of the default that a later save gives the field.
#[tokio::test]
async fn a_default_that_replaces_a_required_wish_is_used() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let target = space_for_root(&mut owner).await;
    let card = pattern(&mut owner, target, CARD, 1).await;
    let root = instance(&mut owner, target, &card, 2, &[("title", text("Root"))]).await;
    designate(&mut owner, root).await;
    let source = |title: &str| BESIDE.replace("TITLE", title);
    let wish = source(r#"title:Wish<string,"space","title">"#);
    let page = pattern(&mut owner, target, &wish, 3).await;
    let app = instance(&mut owner, target, &page, 4, &[]).await;
    let unwritten = instance(&mut owner, target, &page, 5, &[]).await;
    invoke_unit(&mut owner, app, "note", 100).await;
    shows(open(&server, 1, app, &page).await, "Root nothing!");

    let plain = source(r#"title:Default<string,"untitled">"#);
    let saved = upgrade(&mut owner, target, &plain, &page, 110, 1).await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    let lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    for (n, app, written) in [(0, app, "!"), (10, unwritten, "")] {
        let seen = |more: &str| format!("untitled nothing{written}{more}");
        // The browser can receive the two fields and join them itself.
        let check = async |more: &str| {
            let expected = seen(more);
            let (_, render) = part_lookups::Tab::open(&server, &expected, app, &lock).await;
            let mut word = commonfabric_core_protocol::wire::Writer::payload();
            word.text(&expected.encode_utf16().collect::<Vec<_>>())
                .unwrap();
            let word = word.finish();
            assert!(
                render.windows(word.len()).any(|part| part == word),
                "{expected}"
            );
        };
        check("").await;
        press_note(&server, app, &lock, 120 + n).await;
        check("!").await;
        invoke_unit(&mut owner, app, "note", 121 + n).await;
        check("!!").await;
    }
    server.stop().await;
}

/// A link stores its value in the row of the other instance. The space stays
/// open when that instance is removed.
#[tokio::test]
async fn a_handler_writes_state_beside_a_linked_input() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = r#"
import {pattern,handler,type PatternState,type Default,UI} from "@commonfabric/pattern-language";
type State = {items:Default<{title:string}[],[]>};
const add = handler<void,State>((_,s)=>{s.items.push({title:"item"});});
export const Page = pattern((s:PatternState<State>)=>({add:add(s), items:s.items, [UI]:<p>{s.items.length}</p>}));
"#;
    let list = pattern(&mut owner, target, source, 1).await;
    let items = instance(&mut owner, target, &list, 2, &[]).await;
    invoke_unit(&mut owner, items, "add", 3).await;
    let relation = list.relations.active["entry#Page.items"];
    let view = (items, list.views.active["entry#Page.items"]);
    let field = FieldSource {
        instance: items.1,
        relation,
        row: only_row(&server, &mut owner, target, view).await,
        field: list.fields[&relation].active["title"],
    };
    let source = BESIDE
        .replace("TITLE", "title:Text")
        .replace("type Wish", "type Text");
    let page = pattern(&mut owner, target, &source, 4).await;
    let app = created(&link(&mut owner, target, &page, field, 5).await);
    let app = (target.0, app);
    let server = write_beside(dir.path(), server, (target, app), (&source, &page), "item").await;

    let mut owner = server.connect(1).await;
    let remove = event(target, 110, SpaceVerbId::Remove, one(items.1), None);
    result(&invoke_when_free(&mut owner, remove).await);
    let call = unit_event(&mut owner, app, "note", 111).await;
    invoke_when_free(&mut owner, call).await;
    // Whatever the page answered, the space still takes events.
    let after = instance(&mut owner, target, &list, 112, &[]).await;
    let page = open(&server, 1, after, &list).await;
    assert!(matches!(page, ServerMessage::First(_)), "{page:?}");
    server.stop().await;
}

/// What the page shows for an optional wish for the root's `title`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wished {
    Absent,
    Shared,
    /// The page shows neither the title nor that there is none, because a
    /// branch does not read the root.
    Unavailable,
}

/// Opens the page of `SPACE_WISH` on the main line or on a branch.
async fn wished(server: &Server, app: Space, page: &PlanLock, branch: Option<u64>) -> Wished {
    let view = page.views.active["entry#Page.[UI]"];
    let request = ClientMessage::decode(&subscription(app.0, app.1, view)).unwrap();
    let request = request.encode_scoped(branch).unwrap();
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    match open_view(&mut tab, request).await {
        ServerMessage::First(first) if contains_value(&first.rows, text("shared")) => {
            Wished::Shared
        }
        ServerMessage::First(first) if contains_value(&first.rows, text("missing")) => {
            Wished::Absent
        }
        ServerMessage::First(_) => Wished::Unavailable,
        reply => panic!("{reply:?}"),
    }
}

/// A space with a root, an instance that wishes for the root's `title`, and a
/// branch that was made after both.
struct Wishing {
    space: Space,
    root: [u8; 32],
    root_lock: PlanLock,
    app: Space,
    page: PlanLock,
    branch: u64,
}

async fn wishing(server: &Server, source: &str) -> (Socket, Wishing) {
    let bind = |lock: &PlanLock| {
        let title = lock.exports.active["input:entry#Page.title"];
        [(title, text("shared"))].into()
    };
    let (frame, root_lock, space) =
        instantiate_bound_root(server, "main.tsx", &[("main.tsx", source)], bind).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let root = root.as_slice().try_into().unwrap();
    let mut owner = server.connect(1).await;
    let page = pattern(&mut owner, space, SPACE_WISH, 12).await;
    let app = instance(&mut owner, space, &page, 13, &[]).await;
    let branch = fork_now(&mut owner, space, 14).await;
    // The branch has the instance, so its page opens.
    let instances = ids(&rows(&mut owner, space, 9, Some(branch)).await);
    assert!(instances.contains(&app.1));
    let wishing = Wishing {
        space,
        root,
        root_lock,
        app,
        page,
        branch,
    };
    (owner, wishing)
}

impl Wishing {
    async fn on_main(&self, server: &Server) -> Wished {
        wished(server, self.app, &self.page, None).await
    }

    async fn on_branch(&self, server: &Server) -> Wished {
        wished(server, self.app, &self.page, Some(self.branch)).await
    }
}

/// Makes a branch at the last batch, which the history of the space lists. A
/// reported position can be lower, because not every batch advances it.
pub(super) async fn fork_now(owner: &mut Socket, space: Space, n: u8) -> u64 {
    let history = ids(&rows(owner, space, 10, None).await);
    let listed = |batch: &u64| history.contains(&content_hash(&batch.to_le_bytes()));
    let batch = (1..).take_while(listed).last().unwrap();
    fork(owner, space, batch, n).await
}

#[tokio::test]
async fn an_optional_wish_in_a_space_without_a_root_is_absent_on_a_branch() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let page = pattern(&mut owner, target, SPACE_WISH, 3).await;
    let app = instance(&mut owner, target, &page, 4, &[]).await;
    let branch = fork_now(&mut owner, target, 5).await;
    for scope in [None, Some(branch)] {
        assert_eq!(wished(&server, app, &page, scope).await, Wished::Absent);
    }
    server.stop().await;
}

/// A branch decides by its own version of the root's pattern.
#[tokio::test]
async fn an_optional_wish_that_the_root_lacks_is_absent_on_a_branch() {
    use Wished::*;
    for upgrade_branch in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        // The root has no export under the wished name.
        let plain = CARD.replace("    title:s.title, ", "    ");
        let (mut owner, w) = wishing(&server, &plain).await;
        assert_eq!(w.on_main(&server).await, Absent);
        assert_eq!(w.on_branch(&server).await, Absent);

        // The new version exports the title, either on the branch or outside it.
        let update = SourceMessage::SavePattern {
            request_id: 4,
            space: w.space.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Update,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), CARD.into())].into(),
                lock: Some(w.root_lock.to_json().unwrap().into_bytes()),
            },
        };
        let mut edit = options(15, Condition::ExpectedRevision(1));
        edit.branch = upgrade_branch.then_some(w.branch);
        let (_, saved) = save_message(&mut owner, update, edit).await;
        assert_eq!(saved.revision, Some(2));
        let (main, forked) = if upgrade_branch {
            (Absent, Unavailable)
        } else {
            (Shared, Absent)
        };
        assert_eq!(w.on_main(&server).await, main);
        assert_eq!(w.on_branch(&server).await, forked);
        server.stop().await;
    }
}

/// A removal on one side leaves the root on the other, which still exports.
#[tokio::test]
async fn a_removed_root_leaves_an_optional_wish_absent_only_where_it_is_gone() {
    use Wished::*;
    for remove_on_branch in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut owner, mut w) = wishing(&server, CARD).await;
        assert_eq!(w.on_main(&server).await, Shared);
        assert_eq!(w.on_branch(&server).await, Unavailable);

        let remove = event(w.space, 15, SpaceVerbId::Remove, one(w.root), None);
        let scope = remove_on_branch.then_some(w.branch);
        let remove = ClientMessage::Event(remove).encode_scoped(scope).unwrap();
        let reply = exchange(&mut owner, remove).await;
        let removed = FrameMessage::decode_batch(&reply).unwrap().0;
        assert_eq!(result(&removed), &Value::Unit);
        let (main, forked) = if remove_on_branch {
            (Shared, Absent)
        } else {
            (Absent, Unavailable)
        };
        assert_eq!(w.on_main(&server).await, main);
        assert_eq!(w.on_branch(&server).await, forked);
        // A new branch has what the main line has, also after a restart.
        w.branch = fork_now(&mut owner, w.space, 16).await;
        let latest = if remove_on_branch {
            Unavailable
        } else {
            Absent
        };
        assert_eq!(w.on_branch(&server).await, latest);
        server.stop().await;
        let server = Server::start(dir.path(), 99).await;
        assert_eq!(w.on_main(&server).await, main);
        assert_eq!(w.on_branch(&server).await, latest);
        server.stop().await;
    }
}

async fn direct(owner: &mut Socket, target: Space, provider: Space) -> (Space, PlanLock) {
    let page = pattern(owner, target, DIRECT, 30).await;
    let app = instance(
        owner,
        target,
        &page,
        31,
        &[("card", Value::Ref(provider.1))],
    )
    .await;
    (app, page)
}

async fn watch(server: &Server, viewer: u8, app: Space, page: &PlanLock, expected: &str) -> Socket {
    let reader = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
    let (reader, first) = socket::subscription(
        reader,
        app.0.to_vec(),
        app.1.to_vec(),
        false,
        page.views.active["entry#Page.[UI]"],
    )
    .await;
    assert_value(&first.rows, text(expected));
    reader
}

#[tokio::test]
async fn newly_granted_reader_sees_the_space_wish() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (_, _, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", CARD)], |lock| {
            [(
                lock.exports.active["input:entry#Page.title"],
                text("shared"),
            )]
            .into()
        })
        .await;
    let mut owner = server.connect(1).await;
    let page = pattern(&mut owner, target, SPACE_WISH, 12).await;
    let app = instance(&mut owner, target, &page, 13, &[]).await;
    let _reader = watch(&server, 1, app, &page, "shared").await;
    commit(
        &mut owner,
        target,
        14,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    shows(open(&server, 3, app, &page).await, "shared");
    server.stop().await;
}

#[tokio::test]
async fn direct_provider_tracks_home_on_the_same_socket() {
    track_home(false, false).await;
}

#[tokio::test]
async fn required_home_wish_recovers_on_the_same_socket() {
    track_home(true, false).await;
}

#[tokio::test]
async fn direct_provider_tracks_a_set_up_home_on_the_same_socket() {
    track_home(false, true).await;
}

#[tokio::test]
async fn required_home_wish_recovers_in_a_set_up_home_on_the_same_socket() {
    track_home(true, true).await;
}

/// Saves a revision of a home that hides its title from the reader, and then
/// one that shows it again. `set_up` makes the home as `cf home setup` does.
async fn track_home(required: bool, set_up: bool) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", CARD)];
    let title = |lock: &PlanLock| {
        let input = lock.exports.active["input:entry#Page.title"];
        [(input, text("initial"))].into()
    };
    let (home, lock, home_space) = if set_up {
        set_up_home(&server, &modules, title).await
    } else {
        install_instance(&server, 1, "main.tsx", &modules, title, true).await
    };
    let Value::Bytes(instance_id) = result(&home) else {
        panic!("{home:?}")
    };
    let home_id = instance_id.as_slice().try_into().unwrap();
    let (mut owner, target) = setup(&server).await;
    let source = if required {
        r#"
import {pattern,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name:Wish<string,"home","title">}>)=>({
    [UI]: <p>{s.name}</p>
}));
"#
    } else {
        r#"
import {pattern,type PatternState,type Wish} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name?:Wish<string,"home","title">}>)=>({
    title:s.name ?? "missing"
}));
"#
    };
    let card = pattern(&mut owner, target, source, 11).await;
    let provider = instance(&mut owner, target, &card, 12, &[]).await;
    let (app, page) = if required {
        (provider, card)
    } else {
        direct(&mut owner, target, provider).await
    };
    let mut reader = watch(&server, 1, app, &page, "initial").await;
    bind_title(&mut owner, home_space, home_id, &lock, 13, text("renamed")).await;
    assert_value(&direct_delta(&mut reader).await, text("renamed"));
    let restricted = r#"
import {pattern,type PatternState,type Confidential,type JSX,UI} from "@commonfabric/pattern-language";
type Team = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"READER"}];
export const Page = pattern((s:PatternState<{title:string}>):{title:Confidential<string,Team>;[UI]:JSX.Element}=>({
    title:s.title, [UI]: <p>{s.title}</p>
}));
"#.replace("READER",&did(&id(2)));
    let mut bytes = lock.to_json().unwrap().into_bytes();
    let restored = CARD.replace("<p>", "<span>").replace("</p>", "</span>");
    for (rev, source) in [(1, restricted.as_str()), (2, restored.as_str())] {
        let (saved, _) = save_message(
            &mut owner,
            SourceMessage::SavePattern {
                request_id: 4,
                space: home_space.0.to_vec(),
                expected_plan_hash: None,
                lock_mode: LockMode::Update,
                bundle: SourceBundle {
                    entry: "main.tsx".into(),
                    modules: [("main.tsx".into(), source.into())].into(),
                    lock: Some(bytes),
                },
            },
            options(13 + rev as u8, Condition::ExpectedRevision(rev)),
        )
        .await;
        let SaveResult::Accepted { lock, .. } = saved else {
            panic!("{saved:?}")
        };
        bytes = lock;
        let delta = direct_delta(&mut reader).await;
        if rev == 1 {
            // The page stays and its text is gone. An offer that the reader
            // may not read is not the same as none (LANG-114).
            assert!(!contains_value(&delta, text("missing")));
            let ServerMessage::First(first) = open(&server, 1, app, &page).await else {
                panic!("Expected the page without its wish")
            };
            for old in ["initial", "renamed", "missing"] {
                assert!(!contains_value(&first.rows, text(old)), "{old}");
            }
        } else {
            assert_value(&delta, text("renamed"));
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn direct_provider_rebinds_and_withdraws_on_the_same_socket() {
    check_provider_withdrawal(CARD, &[("title", text("original"))]).await;
}

const TEAM_CARD: &str = r#"
import {pattern,type PatternState,type UserRole,type Confidential,type Principal,UI} from "@commonfabric/pattern-language";
type State = {team:Principal[]; title:Confidential<string,readonly [UserRole<"team">]>};
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, [UI]: <p>{s.title}</p>
}));
"#;

fn team(member: u8) -> Value {
    Value::Array(vec![Some(text(&did(&id(member))))])
}

/// The command line and an agent call a verb without opening the page. A policy that
/// names people does not stop them: in a new instance, after a save that adds the policy,
/// on a branch and at its merge. Each instance has a team of its own, so that no other one
/// registers it. A branch keeps the team that it started with.
#[tokio::test]
async fn a_verb_can_be_the_first_use_of_a_page_with_a_team() {
    let open = r#"
import {handler,pattern,type Default,type PatternState,type UserRole,type Confidential,type Principal,UI} from "@commonfabric/pattern-language";
type Lines = {team:Principal[]; lines:Default<{text:string}[],[]>};
const add = handler<void,Lines>((_,s)=>{s.lines.push({text:"one"});});
export const Page = pattern((s:PatternState<Lines>)=>({add:add(s), count:s.lines.length, [UI]:<p>{s.lines.length}</p>}));
"#;
    let closed = open
        .replace(
            "[],[]>}",
            r#"[],[]>; note?:Confidential<string,readonly [UserRole<"team">]>}"#,
        )
        .replace("add:add(s),", "add:add(s), note:s.note,");
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    for (n, person) in [(60, 2), (61, 3)] {
        let grant = SpaceVerb::Grant(crate::person(person), Role::Writer);
        commit(&mut owner, space, n, grant).await;
    }
    let team = |people: &[u8]| {
        let people = people.iter().map(|&n| Some(text(&did(&id(n)))));
        ("team", Value::Array(people.collect()))
    };
    let note = ("note", text("For the team"));
    let lock = pattern(&mut owner, space, &closed, 1).await;
    let new = instance(&mut owner, space, &lock, 2, &[team(&[1, 2]), note]).await;
    let first = pattern(&mut owner, space, open, 4).await;
    let saved = instance(&mut owner, space, &first, 5, &[team(&[1, 2, 3])]).await;
    let branched = instance(&mut owner, space, &first, 3, &[team(&[1, 4])]).await;
    let save = upgrade(&mut owner, space, &closed, &first, 6, 1).await;
    assert!(matches!(save, SaveResult::Accepted { .. }), "{save:?}");
    for app in [new, saved] {
        for person in [2, 1] {
            let mut caller = server.connect(person).await;
            invoke_unit(&mut caller, app, "add", 70 + person).await;
        }
        let exports = described(&mut owner, app).await.exports;
        let count = exports.iter().find(|e| e.name == "count").unwrap().id;
        let shown = rows(&mut owner, app, count, None).await;
        assert_value(&shown, Value::Number(2f64.to_bits()));
    }
    // Somebody else still does not read what is for the team.
    let mut other = server.connect(3).await;
    let view = lock.views.active["entry#Page.note"];
    let reply = open_view(&mut other, subscription(new.0, new.1, view)).await;
    assert!(!matches!(reply, ServerMessage::First(_)), "{reply:?}");

    let read = commonfabric_core_store::binding::ParkedRead::open(database(dir.path(), space.0));
    let at = one(read.unwrap().head().batch.to_le_bytes());
    let fork = invoke(&mut owner, event(space, 7, SpaceVerbId::Branch, at, None)).await;
    let Value::Bytes(fork) = result(&fork).clone() else {
        panic!("{fork:?}")
    };
    let branch = u64::from_le_bytes(fork.as_slice().try_into().unwrap());
    let roster = first.exports.active["input:entry#Page.team"];
    let other_team = team(&[1, 5]).1;
    bind_input(&mut owner, space, branched.1, roster, 9, other_team).await;
    let press = unit_event(&mut owner, branched, "add", 8).await;
    let press = ClientMessage::Event(press).encode_scoped(Some(branch));
    let reply = exchange(&mut owner, press.unwrap()).await;
    let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
    assert_eq!(result(&reply), &Value::Unit);
    let merge = one(branch.to_le_bytes());
    let merge = event(space, 10, SpaceVerbId::Merge, merge, None);
    crate::assert_merge(result(&invoke(&mut owner, merge).await), &[None]);
    server.stop().await;
}

#[tokio::test]
async fn revoking_team_membership_keeps_the_sibling_live_on_the_same_socket() {
    check_team_withdrawal(team(1)).await;
}

#[tokio::test]
async fn emptying_the_team_keeps_the_sibling_live_and_restores_the_view_on_the_same_socket() {
    check_team_withdrawal(Value::Array(vec![])).await;
}

async fn check_team_withdrawal(replacement: Value) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        10,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let card = pattern(&mut owner, target, TEAM_CARD, 11).await;
    let app = instance(
        &mut owner,
        target,
        &card,
        12,
        &[("team", team(2)), ("title", text("protected"))],
    )
    .await;
    let sibling = instance(
        &mut owner,
        target,
        &card,
        13,
        &[("team", team(2)), ("title", text("sibling"))],
    )
    .await;
    let mut reader = watch(&server, 2, app, &card, "protected").await;
    let view = card.views.active["entry#Page.[UI]"];
    assert_ne!(view, 1);
    let bytes = exchange(&mut reader, subscription(sibling.0, sibling.1, view)).await;
    shows(ServerMessage::decode(&bytes).unwrap(), "sibling");

    let roster = card.exports.active["input:entry#Page.team"];
    bind_input(&mut owner, target, app.1, roster, 14, replacement).await;
    assert_removed(&only_delta(&mut reader, 1).await);
    assert!(matches!(
        open(&server, 2, app, &card).await,
        ServerMessage::Refusal(_)
    ));
    bind_title(&mut owner, target, app.1, &card, 15, text("new title")).await;
    bind_title(&mut owner, target, sibling.1, &card, 16, text("updated")).await;
    assert_value(&only_delta(&mut reader, view).await, text("updated"));
    bind_input(&mut owner, target, app.1, roster, 17, team(2)).await;
    assert_value(&only_delta(&mut reader, 1).await, text("new title"));
    server.stop().await;
}

#[tokio::test]
async fn role_bound_provider_rebinds_and_withdraws_on_the_same_socket() {
    check_provider_withdrawal(TEAM_CARD, &[("team", team(2)), ("title", text("original"))]).await;
}

async fn check_provider_withdrawal(source: &str, bindings: &[(&str, Value)]) {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, target, class) = private_space(dir.path()).await;
    let card = pattern(&mut owner, target, source, 11).await;
    let provider = instance(&mut owner, target, &card, 12, bindings).await;
    let (app, page) = direct(&mut owner, target, provider).await;
    let mut reader = watch(&server, 2, app, &page, "original").await;
    // The same peer can also have the provider's own page open.
    let view = card.views.active["entry#Page.[UI]"];
    let bytes = exchange(&mut reader, subscription(provider.0, provider.1, view)).await;
    shows(ServerMessage::decode(&bytes).unwrap(), "original");
    let private = Value::Record([(1, text("hidden")), (2, Value::Int(class.into()))].into());
    bind_title(&mut owner, target, provider.1, &card, 13, private).await;
    assert_both_pages(&mut reader, view, None).await;
    bind_title(&mut owner, target, provider.1, &card, 14, text("restored")).await;
    assert_both_pages(&mut reader, view, Some("restored")).await;
    result(
        &invoke(
            &mut owner,
            event(target, 15, SpaceVerbId::Remove, one(provider.1), None),
        )
        .await,
    );
    assert_both_pages(&mut reader, view, None).await;
    server.stop().await;
}

async fn assert_both_pages(reader: &mut Socket, provider: u32, expected: Option<&str>) {
    let ServerMessage::Frame(frame) = ServerMessage::decode(&receive(reader).await).unwrap() else {
        panic!("Expected both subscriptions to update")
    };
    let mut subscriptions = frame.deltas.iter().map(|d| d.sub_id).collect::<Vec<_>>();
    subscriptions.sort_unstable();
    assert_eq!(subscriptions, [1, provider]);
    for delta in frame.deltas {
        match expected {
            Some(title) => assert_value(&delta.delta, text(title)),
            None => assert_removed(&delta.delta),
        }
    }
}

async fn bind_title(
    owner: &mut Socket,
    target: Space,
    id: [u8; 32],
    card: &PlanLock,
    n: u8,
    value: Value,
) {
    bind_input(
        owner,
        target,
        id,
        card.exports.active["input:entry#Page.title"],
        n,
        value,
    )
    .await;
}

pub(super) async fn bind_input(
    owner: &mut Socket,
    target: Space,
    id: [u8; 32],
    input: u32,
    n: u8,
    value: Value,
) {
    let args = arguments(
        &[
            (1, Value::Bytes(id.to_vec())),
            (2, Value::Int(input.into())),
            (3, value),
        ]
        .into(),
    )
    .unwrap();
    let request = event(target, n, SpaceVerbId::Bind, args, None);
    result(&invoke_when_free(owner, request).await);
}

fn assert_removed(delta: &[u8]) {
    assert!(removes(delta));
}

#[tokio::test]
async fn direct_provider_uses_the_viewers_field_override() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        10,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let card = pattern(&mut owner,target,r#"
import {pattern,handler,type PatternState,type Default,type PerUser,UI} from "@commonfabric/pattern-language";
type State = {items:{title:string;selected:PerUser<Default<boolean,false>>}[]};
const select = handler<void,State>((_,s)=>{for (const item of s.items) item.selected=true;});
export const Page = pattern((s:PatternState<State>)=>{
    const item=s.items.at(0);
    return {select:select(s),title:item !== undefined && item.selected ? "selected" : "clear",
    [UI]: <div>{s.items.map(item=><p>{item.selected?"selected":"clear"}</p>)}</div>};
});
"#,11).await;
    let provider = instance(
        &mut owner,
        target,
        &card,
        12,
        &[("items", items(&card, "item"))],
    )
    .await;
    let (app, page) = direct(&mut owner, target, provider).await;
    invoke_unit(&mut owner, provider, "select", 13).await;
    shows(open(&server, 1, provider, &card).await, "selected");
    shows(open(&server, 1, app, &page).await, "selected");
    shows(open(&server, 2, app, &page).await, "clear");
    server.stop().await;
}

#[tokio::test]
async fn nested_occurrence_fields_follow_the_viewer_and_connection() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        10,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let card = pattern(&mut owner, target, r#"
import {pattern,handler,type PatternState,type Default,type PerUser,type PerSession,UI} from "@commonfabric/pattern-language";
type State = {items:{title:string; selected:PerUser<Default<boolean,false>>; open:PerSession<Default<boolean,false>>}[]};
const select = handler<void,State>((_,s)=>{for (const item of s.items) item.selected=true;});
const expand = handler<void,State>((_,s)=>{for (const item of s.items) item.open=true;});
export const Page = pattern((s:PatternState<State>)=>{
    const item=s.items.at(0);
    const title=item !== undefined && item.open ? "expanded" : item !== undefined && item.selected ? "selected" : "clear";
    return {select:select(s), expand:expand(s), title,
    [UI]: <div><button onClick={select(s)}>Select</button><button onClick={expand(s)}>Expand</button>{title}</div>};
});
"#, 11).await;
    let provider = instance(
        &mut owner,
        target,
        &card,
        12,
        &[("items", items(&card, "item"))],
    )
    .await;
    let forward = DIRECT.replace("({[UI]", "({title:s.card.title,[UI]");
    let middle = pattern(&mut owner, target, &forward, 13).await;
    let intermediate = instance(
        &mut owner,
        target,
        &middle,
        14,
        &[("card", Value::Ref(provider.1))],
    )
    .await;
    let (app, page) = direct(&mut owner, target, intermediate).await;
    let mut writer = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    let view = card.views.active["entry#Page.[UI]"];
    let first = exchange(&mut writer, subscription(provider.0, provider.1, view)).await;
    shows(ServerMessage::decode(&first).unwrap(), "clear");
    for (nonce, name) in [(15, "select"), (16, "expand")] {
        let mut write = unit_event(&mut owner, provider, name, nonce).await;
        write.handler = card.handlers.active[&format!("entry#{name}")];
        let frame = invoke(&mut writer, write).await;
        assert_eq!(result(&frame), &Value::Unit);
        assert!(!frame.deltas.is_empty());
    }
    shows(open(&server, 1, provider, &card).await, "selected");
    shows(open(&server, 2, provider, &card).await, "clear");
    shows(open(&server, 1, app, &page).await, "selected");
    shows(open(&server, 2, app, &page).await, "clear");
    for (sub_id, target, lock) in [(901, app, &page), (902, provider, &card)] {
        let mut message = ClientMessage::decode(&subscription(
            target.0,
            target.1,
            lock.views.active["entry#Page.[UI]"],
        ))
        .unwrap();
        let ClientMessage::Subscribe(request) = &mut message else {
            unreachable!()
        };
        request.sub_id = sub_id;
        let first = exchange(&mut writer, message.encode().unwrap()).await;
        shows(ServerMessage::decode(&first).unwrap(), "expanded");
    }
    server.stop().await;
}

#[tokio::test]
async fn direct_provider_observes_the_declared_export_floor() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        10,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let source = r#"
import {pattern,type PatternState,type Confidential} from "@commonfabric/pattern-language";
type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
export const Page = pattern((s:PatternState<{name:string}>):{title:Confidential<string, Owner>}=>({
    title:s.name+" only"
}));
"#
    .replace("OWNER", &did(&id(1)));
    let card = pattern(&mut owner, target, &source, 11).await;
    let provider = instance(&mut owner, target, &card, 12, &[("name", text("Alice"))]).await;
    let (app, page) = direct(&mut owner, target, provider).await;
    shows(open(&server, 1, app, &page).await, "Alice only");
    assert!(matches!(
        open(&server, 2, app, &page).await,
        ServerMessage::Refusal(_)
    ));
    server.stop().await;
}

pub(super) async fn describe_app(owner: &mut Socket, app: Space) -> Described {
    let request = Describe {
        space: app.0,
        instance: app.1,
        request_id: 1,
    }
    .encode()
    .unwrap();
    Described::decode(&exchange(owner, request).await).unwrap()
}

#[tokio::test]
async fn named_presentations_have_independent_views_and_leave_web_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let src = r#"
import {pattern, type PatternState, UI as View} from "@commonfabric/pattern-language";
export const Page = pattern((s: PatternState<{name:string}>) => ({
    terminal: s.name,
    [View]: <div>{"web " + s.name}</div>,
    [View.terminal]: <p>{"terminal " + s.name}</p>,
    [View.swiftUI]: <section>{"swift " + s.name}</section>,
    [View.kiosk]: <span>{"kiosk " + s.name}</span>
}));
"#;
    let lock = pattern(&mut owner, space, src, 1).await;
    let app = instance(&mut owner, space, &lock, 2, &[("name", text("page"))]).await;
    let description = describe_app(&mut owner, app).await;
    for (key, expected) in [
        ("[UI]", "web page"),
        ("[UI.terminal]", "terminal page"),
        ("[UI.swiftUI]", "swift page"),
        ("[UI.kiosk]", "kiosk page"),
        ("terminal", "page"),
    ] {
        let export = description.exports.iter().find(|e| e.name == key).unwrap();
        assert_eq!(export.id, lock.views.active[&format!("entry#Page.{key}")]);
        if key.starts_with("[UI.") {
            assert_eq!(
                export.kind,
                commonfabric_core_abi::describe::ExportKind::View
            );
        }
        assert_value(
            &rows(&mut owner, app, export.id, None).await,
            text(expected),
        );
    }
    server.stop().await;
}

#[tokio::test]
async fn presentation_can_mount_without_becoming_the_web_view() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let src = CARD.replace("[UI]", "[UI.terminal]");
    let lock = pattern(&mut owner, space, &src, 1).await;
    assert_eq!(lock.root_view_id(), None);
    let app = instance(&mut owner, space, &lock, 2, &[("title", text("only"))]).await;
    let description = describe_app(&mut owner, app).await;
    assert!(!description.exports.iter().any(|e| e.name == "[UI]"));
    let view = lock.views.active["entry#Page.[UI.terminal]"];
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    let bytes = exchange(&mut tab, subscription(app.0, app.1, view)).await;
    shows(ServerMessage::decode(&bytes).unwrap(), "only");
    server.stop().await;
}

/// Whether an added or updated row has a field with the text `expected`.
fn contains(rows: &commonfabric_core_client::TypedDelivery, expected: &str) -> bool {
    use commonfabric_core_client::{TypedEdit, TypedValue};
    rows.changes.values().flatten().any(|edit| {
        matches!(edit, TypedEdit::Update(row)
        if row.fields.iter().any(|f| f.value == Some(TypedValue::Text(expected.into()))))
    })
}

#[tokio::test]
async fn delegated_and_local_exports_keep_repeated_record_names() {
    use commonfabric_core_abi::describe::Type;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let provider = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({
    title:s.title, original:[{message:s.title}]
}));
"#;
    let wrapper = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type State={source:InstanceRef<{title:string}>};
export const Page = pattern(({source}:PatternState<State>)=>({
    ...source, local:[{message:source.title}]
}));
"#;
    let board = pattern(&mut owner, space, provider, 1).await;
    let original = instance(&mut owner, space, &board, 2, &[("title", text("A"))]).await;
    let page = pattern(&mut owner, space, wrapper, 3).await;
    let app = instance(
        &mut owner,
        space,
        &page,
        4,
        &[("source", Value::Ref(original.1))],
    )
    .await;
    let description = describe_app(&mut owner, app).await;
    assert_eq!(description.origin("original").unwrap().instance, original.1);
    for key in ["original", "local"] {
        let export = description.exports.iter().find(|e| e.name == key).unwrap();
        let Some(Type::Record(fields)) = &export.rows else {
            panic!("{export:?}")
        };
        let Type::Array(item) = &fields[0].ty else {
            panic!("{fields:?}")
        };
        let Type::Record(row) = item.as_ref() else {
            panic!("{item:?}")
        };
        assert_eq!(row[0].name, "message");
    }
    server.stop().await;
}

#[tokio::test]
async fn instance_spread_preserves_live_provider_exports_across_upgrades() {
    use commonfabric_core_client::{Client, Credentials, Journal, Read, TypedEdit, parse_lenient};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let provider = r#"
import {pattern, type PatternState, type Default, handler, UI} from "@commonfabric/pattern-language";
type Item = {name:string, rank:number};
type State = {title:string, items:Default<Item[],[]>};
const append = handler<Item,State>(({name,rank},s)=>{s.items.push({name,rank});});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, add:append(s),
    ranked:s.items.toSorted((a,b)=>a.rank-b.rank),
    byName:(p:{name:string})=>s.items.filter(i=>i.name===p.name).toSorted((a,b)=>a.rank-b.rank).slice(0,5),
    [UI]:<div>{"web " + s.title}</div>,
    [UI.terminal]:<p>{"original " + s.title}</p>
}));
"#;
    let wrapper = r#"
import {pattern, type PatternState, type InstanceRef, UI as View} from "@commonfabric/pattern-language";
type State = {page:InstanceRef<{title:string}>};
export const Page = pattern(({page}:PatternState<State>)=>{
    const terminalView = <p>{"terminal " + page.title}</p>;
    const swiftView = <section>{"swift " + page.title}</section>;
    return {...page, [View.terminal]:terminalView, [View.swiftUI]:swiftView};
});
"#;
    let original = pattern(&mut owner, space, provider, 1).await;
    let page = instance(&mut owner, space, &original, 2, &[("title", text("page"))]).await;
    let installed = pattern(&mut owner, space, wrapper, 3).await;
    let app = instance(
        &mut owner,
        space,
        &installed,
        4,
        &[("page", Value::Ref(page.1))],
    )
    .await;
    let endpoint = format!("ws://{}", server.addr);
    let connect = |n| {
        Client::connect(
            &endpoint,
            Arc::new(Credentials {
                signer: key(n),
                chain: vec![],
                scope: None,
                deployment: Some(key(99).did().clone()),
            }),
            Journal(dir.path().join(format!("journal-{n}"))),
            None,
        )
    };
    let mut client = connect(1).await.unwrap();
    let base = parse_lenient(&format!("cf://{}/{}", server.addr, did(&space.0)), None).unwrap();
    let address = |app: Space, path: &str| {
        commonfabric_core_client::at(
            &base,
            commonfabric_core_client::Entity::Row(app.1),
            path.strip_prefix('/')
                .map(String::from)
                .into_iter()
                .collect(),
        )
        .unwrap()
    };
    let at = |path: &str| address(app, path);
    let opening = async |name: &str, expected: &str| {
        use commonfabric_core_abi::{resolve::first_target, session::FIRST_VIEW};
        let address = at("").to_string();
        let (mut tab, reply) = first_view::open(
            server.addr,
            app.1,
            first_view::engine_kind(),
            1,
            &[address.as_bytes()],
        )
        .await;
        assert!(
            matches!(reply, Control::Welcome { offers, .. } if offers.iter().any(|name| name == FIRST_VIEW))
        );
        let resolved = ResolvedMessage::decode(&receive(&mut tab).await).unwrap();
        assert!(matches!(resolved.result, Resolved::Found { entity, .. } if entity == app.1));
        let described = Described::decode(&receive(&mut tab).await).unwrap();
        assert_eq!(described.origin(name).unwrap().instance, page.1);
        let first = shows(
            ServerMessage::decode(&receive(&mut tab).await).unwrap(),
            expected,
        );
        assert_eq!((first.seq, first.request_id, first.sub_id), (3, 3, 65536));
        assert_eq!(first_target(&first.dictionaries.identifiers), Some(page));
    };
    opening("[UI]", "web page").await;
    let before = client.describe_labeled(&at("")).await.unwrap();
    let origins = before.origins.as_ref().unwrap();
    for name in ["[UI]", "ranked", "byName", "title", "add"] {
        assert_eq!(origins[name].instance, page.1);
    }
    for (name, value) in [
        ("[UI]", "web page"),
        ("[UI.terminal]", "terminal page"),
        ("[UI.swiftUI]", "swift page"),
    ] {
        assert_eq!(origins.contains_key(name), name == "[UI]");
        let rows = client
            .read_typed(&at(&format!("/{name}")), Read::default())
            .await
            .unwrap();
        assert!(contains(&rows, value), "{rows:?}");
    }
    assert_eq!(
        client.resolve(&at("/ranked")).await.unwrap()["entity"],
        hex::encode(page.1)
    );
    let mut live = client
        .follow_handle(&at("/ranked"), Read::default())
        .await
        .unwrap();
    assert!(!live.next().await.unwrap().delta);
    for (name, rank) in [("second", 2), ("first", 1)] {
        let reply = client
            .call(
                &at("/add"),
                json!({"name":name,"rank":rank}),
                [rank + 10; 32],
                &mut |_| Ok(false),
            )
            .await
            .unwrap();
        assert_eq!(reply["status"], "committed", "{reply}");
        let delta = timeout(LIMIT, live.next()).await.unwrap().unwrap();
        assert!(delta.delta && contains(&delta, name), "{delta:?}");
        assert!(
            delta
                .changes
                .values()
                .flatten()
                .any(|e| matches!(e, TypedEdit::Place { at: 0, .. })),
            "{delta:?}"
        );
    }
    live.unfollow().await.unwrap();
    let direct = client
        .read_typed(&address(page, "/ranked"), Read::default())
        .await
        .unwrap();
    let shared = client
        .read_typed(&at("/ranked"), Read::default())
        .await
        .unwrap();
    assert_eq!(direct.changes, shared.changes);
    let query = before.exports.iter().find(|e| e.name == "byName").unwrap();
    let parameter = &query.parameters[0];
    let commonfabric_core_protocol::describe::Type::Record(fields) = &parameter.ty else {
        panic!("Expected a record parameter")
    };
    let parameters = client
        .parameters(
            &at("/byName"),
            query,
            &json!({(parameter.name.clone()):{(fields[0].name.clone()):"second"}}),
        )
        .await
        .unwrap();
    let selected = client
        .read_typed(
            &at("/byName"),
            Read {
                parameters,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(
        contains(&selected, "second") && !contains(&selected, "first"),
        "{selected:?}"
    );

    commit(
        &mut owner,
        space,
        20,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let mut reader = connect(2).await.unwrap();
    assert!(contains(
        &reader
            .read_typed(&at("/ranked"), Read::default())
            .await
            .unwrap(),
        "first"
    ));
    let denied_interface = reader.describe_labeled(&at("")).await.unwrap();
    let add = denied_interface
        .exports
        .iter()
        .find(|e| e.name == "add")
        .unwrap();
    assert_eq!(
        add.callable,
        Some(commonfabric_core_protocol::describe::Callable::Meets)
    );
    let denied = reader
        .call(
            &at("/add"),
            json!({"name":"blocked","rank":0}),
            [21; 32],
            &mut |_| Ok(false),
        )
        .await;
    let denied = denied.unwrap_or_else(|error| {
        error
            .downcast::<commonfabric_core_client::Failure>()
            .unwrap()
            .0
    });
    assert!(
        matches!(denied["status"].as_str(), Some("refused" | "rejected")),
        "{denied}"
    );
    assert!(!contains(
        &client
            .read_typed(&address(page, "/ranked"), Read::default())
            .await
            .unwrap(),
        "blocked"
    ));

    let upgrade = SourceMessage::SavePattern {
        request_id: 22, space: space.0.to_vec(), expected_plan_hash: None, lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(),provider.replace("title:s.title,", "title:s.title, added:s.title + \" later\", [UI.swiftUI]: <span>Provider</span>, [UI.web]: <p>{\"upgraded \" + s.title}</p>,"))].into(),
            lock: Some(original.to_json().unwrap().into_bytes()),
        },
    };
    let (updated, _) = save_message(
        &mut owner,
        upgrade,
        options(22, Condition::ExpectedRevision(1)),
    )
    .await;
    assert!(
        matches!(updated, SaveResult::Accepted { .. }),
        "{updated:?}"
    );
    let after = client.describe_labeled(&at("")).await.unwrap();
    assert_eq!(before.plan_hash, after.plan_hash);
    let next = after.origins.as_ref().unwrap();
    opening("[UI.web]", "upgraded page").await;
    assert_eq!(next["[UI.web]"].instance, page.1);
    assert!(contains(
        &client
            .read_typed(&at("/[UI]"), Read::default())
            .await
            .unwrap(),
        "web page"
    ));
    assert_eq!(next["added"].instance, page.1);
    assert_ne!(next["added"].plan_hash, origins["title"].plan_hash);
    assert!(!next.contains_key("[UI.swiftUI]"));
    assert!(contains(
        &client
            .read_typed(&at("/added"), Read::default())
            .await
            .unwrap(),
        "page later"
    ));
    server.stop().await;
}

#[tokio::test]
async fn instance_spread_preserves_the_caller_for_a_second_consumer() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let provider = r#"
import {pattern, type PatternState, handler, UI} from "@commonfabric/pattern-language";
type State = {title:string};
const set = handler<{},State>((_,s)=>{s.title="updated";});
export const Page = pattern((s:PatternState<State>)=>({
    set:set(s), title:s.title, [UI]:<div>{s.title}</div>
}));
"#;
    let wrapper = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
export const Page = pattern(({page}:PatternState<{page:InstanceRef<{title:string}>}>)=>({
    ...page, local:page.title+" here"
}));
"#;
    let consumer = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb,UI} from '@commonfabric/pattern-language';
interface Wrapped { title:string; local:string; set:Verb<{}> }
type State = {page:InstanceRef<Wrapped>};
const send = handler<{},State>((_,s)=>{s.page.set({});});
export const Page = pattern((s:PatternState<State>)=>({
    send:send(s),[UI]:<div>{s.page.local+" "+s.page.title}</div>
}));
"#;
    let source = pattern(&mut owner, space, provider, 1).await;
    let page = instance(&mut owner, space, &source, 2, &[("title", text("old"))]).await;
    let middle = pattern(&mut owner, space, wrapper, 3).await;
    let wrapped = instance(
        &mut owner,
        space,
        &middle,
        4,
        &[("page", Value::Ref(page.1))],
    )
    .await;
    let installed = pattern(&mut owner, space, consumer, 5).await;
    let app = instance(
        &mut owner,
        space,
        &installed,
        6,
        &[("page", Value::Ref(wrapped.1))],
    )
    .await;
    shows(open(&server, 1, app, &installed).await, "old here old");
    invoke_unit(&mut owner, app, "send", 7).await;
    shows(open(&server, 1, page, &source).await, "updated");
    shows(
        open(&server, 1, app, &installed).await,
        "updated here updated",
    );
    for (nonce, lock, next) in [
        (
            8,
            &middle,
            wrapper.replace("...page,", "...page, extra:page.title,"),
        ),
        (
            9,
            &installed,
            consumer.replace("send:send(s)", "extra:s.page.title, send:send(s)"),
        ),
    ] {
        let upgrade = SourceMessage::SavePattern {
            request_id: nonce.into(),
            space: space.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Update,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), next)].into(),
                lock: Some(lock.to_json().unwrap().into_bytes()),
            },
        };
        let (result, _) = save_message(
            &mut owner,
            upgrade,
            options(nonce, Condition::ExpectedRevision(1)),
        )
        .await;
        assert!(matches!(result, SaveResult::Accepted { .. }), "{result:?}");
        shows(
            open(&server, 1, app, &installed).await,
            "updated here updated",
        );
    }
    server.stop().await;
}

#[tokio::test]
async fn instance_spread_projects_a_collection_member() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let source = pattern(
        &mut owner,
        space,
        r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title, [UI]:<p>{s.title}</p>}));
"#,
        1,
    )
    .await;
    let page = instance(
        &mut owner,
        space,
        &source,
        2,
        &[("title", text("from row"))],
    )
    .await;
    let middle = pattern(
        &mut owner,
        space,
        r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
export const Page = pattern(({page}:PatternState<{page:InstanceRef<{title:string}>}>)=>({...page}));
"#,
        3,
    )
    .await;
    let wrapped = instance(
        &mut owner,
        space,
        &middle,
        4,
        &[("page", Value::Ref(page.1))],
    )
    .await;
    let list = pattern(
        &mut owner,
        space,
        r#"
import {pattern,type PatternState,type InstanceRef,UI} from "@commonfabric/pattern-language";
type Entry = {page:InstanceRef<{title:string}>};
export const Page = pattern((s:PatternState<{items:Entry[]}>)=>({
    [UI]:<div>{s.items.map(item=><p>{item.page.title}{item.page}</p>)}</div>
}));
"#,
        5,
    )
    .await;
    let relation = list.relations.active["entry#Page.items"];
    let field = list.fields[&relation].active["page"];
    let entries = |id| Value::Array(vec![Some(Value::Record([(field, Value::Ref(id))].into()))]);
    let app = instance(
        &mut owner,
        space,
        &list,
        6,
        &[("items", entries(wrapped.1))],
    )
    .await;
    let first = shows(open(&server, 1, app, &list).await, "from row");
    let mounts =
        commonfabric_core_abi::resolve::released_mounts(&first.dictionaries.identifiers, false)
            .unwrap();
    assert!(mounts.contains(&wrapped.1), "{mounts:?}");
    assert!(mounts.contains(&page.1), "{mounts:?}");

    let local = pattern(
        &mut owner,
        space,
        r#"
import {pattern,type PatternState,type InstanceRef,UI} from "@commonfabric/pattern-language";
export const Page = pattern(({page}:PatternState<{page:InstanceRef<{title:string}>}>)=>({
    ...page, [UI.web]: <section>{"local " + page.title}</section>
}));
"#,
        7,
    )
    .await;
    let selected = instance(
        &mut owner,
        space,
        &local,
        8,
        &[("page", Value::Ref(page.1))],
    )
    .await;
    let app = instance(
        &mut owner,
        space,
        &list,
        9,
        &[("items", entries(selected.1))],
    )
    .await;
    let first = shows(open(&server, 1, app, &list).await, "from row");
    let table = &first.dictionaries.identifiers;
    let mounts = commonfabric_core_abi::resolve::mount_delivery(table, false).unwrap();
    assert!(mounts.ids.contains(&selected.1));
    assert!(!mounts.ids.contains(&page.1));
    assert!(
        mounts
            .windows
            .into_iter()
            .any(|window| contains_value(&table[window], text("local from row")))
    );
    server.stop().await;
}

#[tokio::test]
async fn instance_spread_never_reveals_a_public_fallback_for_a_denied_local() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    commit(
        &mut owner,
        space,
        10,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let source = pattern(&mut owner, space, CARD, 11).await;
    let page = instance(&mut owner, space, &source, 12, &[("title", text("public"))]).await;
    let wrapper = r#"
import {pattern,type PatternState,type InstanceRef,type Confidential} from "@commonfabric/pattern-language";
type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
type State = {page:InstanceRef<{title:string}>};
export const Page = pattern(({page}:PatternState<State>):{title:Confidential<string, Owner>}=>({
    ...page, title:page.title+" restricted"
}));
"#.replace("OWNER",&did(&id(1)));
    let middle = pattern(&mut owner, space, &wrapper, 13).await;
    let wrapped = instance(
        &mut owner,
        space,
        &middle,
        14,
        &[("page", Value::Ref(page.1))],
    )
    .await;
    let (app, installed) = direct(&mut owner, space, wrapped).await;
    shows(open(&server, 2, page, &source).await, "public");
    shows(open(&server, 1, app, &installed).await, "public restricted");
    assert!(matches!(
        open(&server, 2, app, &installed).await,
        ServerMessage::Refusal(_)
    ));
    server.stop().await;
}

#[tokio::test]
async fn instance_addresses_bind_locally_and_across_spaces() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let other = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let address = |instance: Space| {
        text(&format!(
            "cf://{}/{}/cfrow1:{}",
            server.addr,
            did(&instance.0),
            hex::encode(instance.1)
        ))
    };
    let card = pattern(&mut owner, target, CARD, 1).await;
    let local = instance(&mut owner, target, &card, 2, &[("title", text("local"))]).await;
    let remote_card = pattern(&mut owner, other, CARD, 3).await;
    let remote = instance(
        &mut owner,
        other,
        &remote_card,
        4,
        &[("title", text("remote"))],
    )
    .await;
    let source = DIRECT.replace("=>({[UI]", "=>({title:s.card.title,[UI]");
    let page = pattern(&mut owner, target, &source, 5).await;
    let input = page.exports.active["input:entry#Page.card"];
    let app = instance(&mut owner, target, &page, 6, &[("card", address(local))]).await;
    let outer = instance(&mut owner, target, &page, 10, &[("card", address(app))]).await;
    shows(open(&server, 1, outer, &page).await, "local");
    let second = instance(&mut owner, target, &page, 8, &[("card", address(remote))]).await;
    shows(open(&server, 1, second, &page).await, "remote");
    bind_input(&mut owner, target, second.1, input, 9, address(local)).await;
    shows(open(&server, 1, second, &page).await, "local");

    let mut reader = watch(&server, 1, app, &page, "local").await;
    bind_input(&mut owner, target, app.1, input, 7, address(remote)).await;
    assert_value(&direct_delta(&mut reader).await, text("remote"));
    let wrong = text(&format!(
        "cf://elsewhere.invalid/{}/cfrow1:{}",
        did(&other.0),
        hex::encode(remote.1)
    ));
    let args = arguments(
        &[
            (1, Value::Bytes(app.1.to_vec())),
            (2, Value::Int(input.into())),
            (3, wrong),
        ]
        .into(),
    )
    .unwrap();
    let frame = invoke(&mut owner, event(target, 11, SpaceVerbId::Bind, args, None)).await;
    assert!(matches!(
        frame.replies[0].kind,
        Outcome::Rejected { .. } | Outcome::Refused { .. }
    ));
    bind_title(
        &mut owner,
        other,
        remote.1,
        &remote_card,
        12,
        text("changed"),
    )
    .await;
    assert_value(&direct_delta(&mut reader).await, text("changed"));
    shows(open(&server, 1, app, &page).await, "changed");
    shows(open(&server, 1, outer, &page).await, "changed");

    drop(reader);
    let updated = source.replace("<p>", "<span>").replace("</p>", "</span>");
    let (saved, _) = save(
        &mut owner,
        target,
        &updated,
        Some(page.to_json().unwrap().into_bytes()),
        options(13, Condition::ExpectedRevision(1)),
    )
    .await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    shows(open(&server, 1, app, &page).await, "changed");
    server.stop().await;
}

#[tokio::test]
async fn a_missing_optional_instance_can_be_bound_later() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let card = pattern(&mut owner, target, CARD, 1).await;
    let a = instance(&mut owner, target, &card, 2, &[("title", text("present"))]).await;
    let source = DIRECT
        .replace("card:InstanceRef", "card?:InstanceRef")
        .replace(
            "s.card.title",
            r#"s.card === undefined ? "absent" : s.card.title"#,
        );
    let page = pattern(&mut owner, target, &source, 3).await;
    let app = instance(&mut owner, target, &page, 4, &[]).await;
    shows(open(&server, 1, app, &page).await, "absent");
    let input = page.exports.active["input:entry#Page.card"];
    bind_input(&mut owner, target, app.1, input, 5, Value::Ref(a.1)).await;
    shows(open(&server, 1, app, &page).await, "present");
    server.stop().await;
}

#[tokio::test]
async fn a_remote_spread_reads_local_and_inherited_fields_on_the_same_socket() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let other = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let wrapper = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
export const Page = pattern(({page}:PatternState<{page:InstanceRef<{title:string}>}>)=>({
    ...page, local:page.title+" here"
}));
"#;
    let card = pattern(&mut owner, other, CARD, 1).await;
    let leaf = instance(&mut owner, other, &card, 2, &[("title", text("old"))]).await;
    let middle = pattern(&mut owner, other, wrapper, 3).await;
    let page = instance(
        &mut owner,
        other,
        &middle,
        4,
        &[("page", Value::Ref(leaf.1))],
    )
    .await;
    let source = DIRECT
        .replace("title:string", "title:string;local:string;note?:string")
        .replace(
            "s.card.title",
            r#"s.card.local+" "+s.card.title+(s.card.note??"")"#,
        );
    let viewer = pattern(&mut owner, space, &source, 5).await;
    let address = text(&format!(
        "cf://{}/{}/cfrow1:{}",
        server.addr,
        did(&other.0),
        hex::encode(page.1)
    ));
    let app = instance(&mut owner, space, &viewer, 6, &[("card", address)]).await;
    let mut reader = watch(&server, 1, app, &viewer, "old here old").await;
    bind_title(&mut owner, other, leaf.1, &card, 7, text("new")).await;
    assert_value(&direct_delta(&mut reader).await, text("new here new"));
    shows(open(&server, 1, app, &viewer).await, "new here new");
    server.stop().await;
}

#[tokio::test]
async fn a_remote_spread_tracks_another_space_without_a_middle_subscriber() {
    let dir = tempfile::tempdir().unwrap();
    let policy = serde_json::json!({
        "creators": {(did(&id(1))): 3},
        "sender_role": true,
        "invitation_lifetime_ms": 60_000,
        "invitation_by_secret": true
    });
    std::fs::write(dir.path().join("creation.json"), policy.to_string()).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let middle = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let other = (id(12), create(&mut owner, &genesis(12, 1, 8)).await);
    let address = |instance: Space| {
        text(&format!(
            "cf://{}/{}/cfrow1:{}",
            server.addr,
            did(&instance.0),
            hex::encode(instance.1)
        ))
    };
    let card = pattern(&mut owner, other, CARD, 1).await;
    let leaf = instance(&mut owner, other, &card, 2, &[("title", text("old"))]).await;
    let owner_source = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{card:InstanceRef<{title:string}>}>)=>({
    title:s.card.title+" here"
}));
"#;
    let wrapper = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
export const Page = pattern(({page}:PatternState<{page:InstanceRef<{title:string}>}>)=>({
    ...page, extra:"wrapper"
}));
"#;
    let first = pattern(&mut owner, middle, owner_source, 3).await;
    let source = instance(&mut owner, middle, &first, 4, &[("card", address(leaf))]).await;
    let second = pattern(&mut owner, middle, wrapper, 5).await;
    let page = instance(
        &mut owner,
        middle,
        &second,
        6,
        &[("page", Value::Ref(source.1))],
    )
    .await;
    let viewer = pattern(&mut owner, target, DIRECT, 7).await;
    let app = instance(&mut owner, target, &viewer, 8, &[("card", address(page))]).await;
    let mut reader = watch(&server, 1, app, &viewer, "old here").await;
    bind_title(&mut owner, other, leaf.1, &card, 9, text("new")).await;
    assert_value(&direct_delta(&mut reader).await, text("new here"));
    shows(open(&server, 1, app, &viewer).await, "new here");
    server.stop().await;
}

#[tokio::test]
async fn an_array_window_tracks_the_other_space_and_loses_access_with_the_reader() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let other = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let consumer = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Board={items:{title:string}[]};
export const Page = pattern((s:PatternState<{board:InstanceRef<Board>}>)=>({
    [UI]: <p>{s.board.items.slice(0,1).at(0)?.title ?? "empty"}</p>
}));
"#;
    let provider = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page=pattern((s:PatternState<{items:{title:string}[];title:string}>)=>({
    items:s.items.filter(row=>row.title===s.title).map(row=>({title:row.title})),
}));
"#;
    let board = pattern(&mut owner, other, provider, 1).await;
    let Value::Array(mut rows) = items(&board, "one") else {
        unreachable!()
    };
    let Value::Array(second) = items(&board, "two") else {
        unreachable!()
    };
    rows.extend(second);
    let remote = instance(
        &mut owner,
        other,
        &board,
        2,
        &[("items", Value::Array(rows)), ("title", text("one"))],
    )
    .await;
    let page = pattern(&mut owner, target, consumer, 3).await;
    let address = text(&format!(
        "cf://{}/{}/cfrow1:{}",
        server.addr,
        did(&remote.0),
        hex::encode(remote.1)
    ));
    let app = instance(&mut owner, target, &page, 4, &[("board", address.clone())]).await;
    commit(
        &mut owner,
        target,
        5,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    commit(
        &mut owner,
        other,
        6,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let mut reader = watch(&server, 2, app, &page, "one").await;
    bind_title(&mut owner, other, remote.1, &board, 7, text("none")).await;
    assert_value(&direct_delta(&mut reader).await, text("empty"));
    bind_title(&mut owner, other, remote.1, &board, 8, text("two")).await;
    assert_value(&direct_delta(&mut reader).await, text("two"));
    commit(&mut owner, other, 9, SpaceVerb::Revoke(person(2))).await;
    let (frame, ended) = FrameMessage::decode_batch(&receive(&mut reader).await).unwrap();
    assert!(frame.deltas.is_empty());
    assert_eq!(ended.len(), 1);
    assert!(matches!(
        open(&server, 2, app, &page).await,
        ServerMessage::Refusal(_)
    ));
    commit(
        &mut owner,
        other,
        10,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    shows(open(&server, 2, app, &page).await, "two");
    let listing = consumer.replace(
        r#"{s.board.items.slice(0,1).at(0)?.title ?? "empty"}"#,
        r#"{s.board.items.map(row=><span>{row.title}</span>)}"#,
    );
    let list = pattern(&mut owner, target, &listing, 11).await;
    let child = instance(&mut owner, target, &list, 12, &[("board", address.clone())]).await;
    let mut listed = watch(&server, 2, child, &list, "two").await;
    bind_title(&mut owner, other, remote.1, &board, 13, text("one")).await;
    assert_value(&direct_delta(&mut listed).await, text("one"));
    let reviewed = listing.replace(
        "type Board={items:{title:string}[]};",
        r#"import type { RequiresIntegrity } from "@commonfabric/pattern-language";
type Review = readonly [{type:"https://commonfabric.org/cfc/atom/PolicyCertified";policy:"review"}];
type Board={items:RequiresIntegrity<{title:string}[],Review>};"#,
    );
    let guarded = pattern(&mut owner, target, &reviewed, 14).await;
    let guarded_list = instance(
        &mut owner,
        target,
        &guarded,
        15,
        &[("board", address.clone())],
    )
    .await;
    assert!(matches!(
        open(&server, 2, guarded_list, &guarded).await,
        ServerMessage::Refusal(_)
    ));
    let mounted = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Board={items:{title:string}[]};
const List = pattern((s:PatternState<{source:InstanceRef<Board>}>)=>({
    [UI]: <div>{s.source.items.map(row=><span>{row.title}</span>)}</div>
}));
export const Page = pattern((s:PatternState<{board:InstanceRef<Board>}>)=>({
    [UI]: <List source={s.board}/>
}));
export default Page;
"#;
    let parent = pattern(&mut owner, target, mounted, 16).await;
    let mounted_list = instance(
        &mut owner,
        target,
        &parent,
        17,
        &[("board", address.clone())],
    )
    .await;
    let mounted_reader = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
    let (mut mounted_reader, first) = socket::subscription(
        mounted_reader,
        mounted_list.0.to_vec(),
        mounted_list.1.to_vec(),
        false,
        parent.views.active["entry#Page.[UI]"],
    )
    .await;
    let assert_list = |table: &[u8], delta, expected: &str| {
        let mounts = commonfabric_core_abi::resolve::mount_delivery(table, delta).unwrap();
        assert!(
            mounts
                .windows
                .iter()
                .any(|window| contains_value(&table[window.clone()], text(expected))),
            "expected {expected} in {:?}",
            mounts.windows
        );
    };
    assert_list(&first.dictionaries.identifiers, false, "one");
    bind_title(&mut owner, other, remote.1, &board, 18, text("two")).await;
    let ServerMessage::Frame(frame) = tokio::time::timeout(
        std::time::Duration::from_secs(8),
        socket::receive(&mut mounted_reader),
    )
    .await
    .unwrap() else {
        panic!("expected the mounted list to update")
    };
    assert_list(&frame.dictionaries.identifiers, true, "two");
    let optional = listing.replace("items:", "items?:").replace(
        "{s.board.items.map",
        "{s.board.items !== undefined && s.board.items.map",
    );
    let optional_page = pattern(&mut owner, target, &optional, 19).await;
    let optional_list = instance(
        &mut owner,
        target,
        &optional_page,
        20,
        &[("board", address)],
    )
    .await;
    shows(open(&server, 2, optional_list, &optional_page).await, "two");
    server.stop().await;
}

#[tokio::test]
async fn query_results_follow_arguments_and_sources_across_spaces() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let other = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let source = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({
    detail:(q:{prefix:string})=>({ignored:"unused",title:q.prefix+s.title})
}));
"#;
    let consumer = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Card = {detail:(q:{prefix:string})=>{title:string}};
export const Page = pattern((s:PatternState<{card:InstanceRef<Card>,title:string}>)=>({
    [UI]: <p>{s.card.detail({prefix:s.title}).title}</p>
}));
"#;
    let board = pattern(&mut owner, other, source, 1).await;
    let remote = instance(&mut owner, other, &board, 2, &[("title", text("A"))]).await;
    let wrong = pattern(
        &mut owner,
        target,
        &source
            .replace("prefix:string", "prefix:number")
            .replace("q.prefix+", "String(q.prefix)+"),
        3,
    )
    .await;
    let local = instance(&mut owner, target, &wrong, 4, &[("title", text("wrong"))]).await;
    let page = pattern(&mut owner, target, consumer, 5).await;
    let address = text(&format!(
        "cf://{}/{}/cfrow1:{}",
        server.addr,
        did(&remote.0),
        hex::encode(remote.1)
    ));
    let app = instance(
        &mut owner,
        target,
        &page,
        6,
        &[("card", address.clone()), ("title", text("one "))],
    )
    .await;
    let (renamed, _) = save(
        &mut owner,
        target,
        &consumer.replace("prefix", "suffix"),
        Some(page.to_json().unwrap().into_bytes()),
        options(15, Condition::ExpectedRevision(1)),
    )
    .await;
    assert!(
        !matches!(renamed, SaveResult::Accepted { .. }),
        "{renamed:?}"
    );
    let guarded = consumer
        .replace("import {pattern", "import {myRole,pattern")
        .replace(
            "{s.card.detail",
            r#"{myRole(s.card)==="sender"?"private":s.card.detail"#,
        );
    let gate = pattern(&mut owner, target, &guarded, 16).await;
    let optional = instance(
        &mut owner,
        target,
        &gate,
        17,
        &[("card", address), ("title", text("one "))],
    )
    .await;
    commit(
        &mut owner,
        target,
        21,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    commit(
        &mut owner,
        other,
        22,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let mut second = watch(&server, 2, app, &page, "one A").await;
    let mut watcher = watch(&server, 2, optional, &gate, "one A").await;
    commit(
        &mut owner,
        other,
        23,
        SpaceVerb::Grant(person(2), Role::Sender),
    )
    .await;
    let (frame, ended) = FrameMessage::decode_batch(&receive(&mut second).await).unwrap();
    assert_value(&direct_delta(&mut watcher).await, text("private"));
    shows(open(&server, 2, optional, &gate).await, "private");
    assert!(frame.deltas.is_empty());
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0].sub_id, 1);
    assert!(matches!(
        open(&server, 2, app, &page).await,
        ServerMessage::Refusal(_)
    ));
    commit(
        &mut owner,
        other,
        24,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    assert_value(&direct_delta(&mut watcher).await, text("one A"));
    shows(open(&server, 2, app, &page).await, "one A");
    commit(&mut owner, other, 25, SpaceVerb::Revoke(person(2))).await;
    // The comparison with a refused role has no answer, so the page stays open,
    // reads nothing from the card and shows nothing in its place (VIEW-79).
    let emptied = direct_delta(&mut watcher).await;
    let ServerMessage::First(first) = open(&server, 2, optional, &gate).await else {
        panic!("The page does not need the card")
    };
    let opened = [first.rows, first.dictionaries.identifiers].concat();
    for shown in ["private", "one A"] {
        assert!(!contains_value(&emptied, text(shown)), "{shown}");
        assert!(!contains_value(&opened, text(shown)), "{shown}");
    }
    let mut reader = watch(&server, 1, app, &page, "one A").await;
    bind_title(&mut owner, target, app.1, &page, 7, text("two ")).await;
    assert_value(&direct_delta(&mut reader).await, text("two A"));
    let input = page.exports.active["input:entry#Page.card"];
    let args = arguments(
        &[
            (1, Value::Bytes(app.1.to_vec())),
            (2, Value::Int(input.into())),
            (3, Value::Ref(local.1)),
        ]
        .into(),
    )
    .unwrap();
    let frame = invoke(&mut owner, event(target, 8, SpaceVerbId::Bind, args, None)).await;
    assert!(matches!(
        frame.replies[0].kind,
        Outcome::Rejected { .. } | Outcome::Refused { .. }
    ));
    bind_title(&mut owner, other, remote.1, &board, 9, text("B")).await;
    assert_value(&direct_delta(&mut reader).await, text("two B"));
    let replacement = pattern(&mut owner, target, source, 10).await;
    let next = instance(
        &mut owner,
        target,
        &replacement,
        11,
        &[("title", text("C"))],
    )
    .await;
    bind_input(&mut owner, target, app.1, input, 12, Value::Ref(next.1)).await;
    assert_value(&direct_delta(&mut reader).await, text("two C"));
    bind_title(&mut owner, other, remote.1, &board, 13, text("stale")).await;
    let (saved, _) = save(
        &mut owner,
        target,
        &source.replace("q.prefix+s.title", r#"q.prefix+s.title+"!""#),
        Some(replacement.to_json().unwrap().into_bytes()),
        options(14, Condition::ExpectedRevision(1)),
    )
    .await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    assert_value(&direct_delta(&mut reader).await, text("two C!"));
    shows(open(&server, 1, app, &page).await, "two C!");
    server.stop().await;
}

/// A server with an owner and three spaces, all readable by viewer 2.
async fn three_spaces() -> (tempfile::TempDir, Server, Socket, [Space; 3]) {
    let dir = tempfile::tempdir().unwrap();
    let policy = serde_json::json!({
        "creators": {(did(&id(1))): 3},
        "sender_role": true,
        "invitation_lifetime_ms": 60_000,
        "invitation_by_secret": true
    });
    std::fs::write(dir.path().join("creation.json"), policy.to_string()).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, near) = setup(&server).await;
    let middle = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let far = (id(12), create(&mut owner, &genesis(12, 1, 8)).await);
    let spaces = [near, middle, far];
    for (n, space) in (240..).zip(spaces) {
        commit(
            &mut owner,
            space,
            n,
            SpaceVerb::Grant(person(2), Role::Reader),
        )
        .await;
    }
    (dir, server, owner, spaces)
}

pub(super) fn address(server: &Server, instance: Space) -> Value {
    text(&format!(
        "cf://{}/{}/cfrow1:{}",
        server.addr,
        did(&instance.0),
        hex::encode(instance.1)
    ))
}

const DETAIL: &str = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({
    detail:(q:{prefix:string})=>q.prefix+s.title
}));
"#;

const DETAIL_SPREAD: &str = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Card={detail:(q:{prefix:string})=>string};
export const Page=pattern(({page}:PatternState<{page:InstanceRef<Card>}>)=>({
    ...page,
    local:(q:{prefix:string})=>q.prefix+" here"
}));
"#;

// A page with a text editor keeps its session projection. Its queries need the
// same answers as on other pages, for the spread's own members and inherited ones.
#[tokio::test]
async fn a_page_with_a_text_editor_queries_through_a_spread() {
    let (_dir, server, mut owner, [near, ..]) = three_spaces().await;
    let consumer = r#"
import {pattern,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type Card={detail:(q:{prefix:string})=>string;local:(q:{prefix:string})=>string};
type State={card:InstanceRef<Card>,title:string,body:Default<Text,"">};
export const Page=pattern((s:PatternState<State>)=>({[UI]:<div>
    <cf-code-editor $value={s.body}/>
    <p>{s.card.detail({prefix:s.title})+s.card.local({prefix:" and"})}</p>
</div>}));
"#;
    let board = pattern(&mut owner, near, DETAIL, 1).await;
    let leaf = instance(&mut owner, near, &board, 2, &[("title", text("A"))]).await;
    let middle = pattern(&mut owner, near, DETAIL_SPREAD, 3).await;
    let page = [("page", Value::Ref(leaf.1))];
    let page = instance(&mut owner, near, &middle, 4, &page).await;
    let lock = pattern(&mut owner, near, consumer, 5).await;
    let inputs = [("card", Value::Ref(page.1)), ("title", text("one "))];
    let app = instance(&mut owner, near, &lock, 6, &inputs).await;
    let mut reader = watch(&server, 1, app, &lock, "one A and here").await;
    bind_title(&mut owner, near, app.1, &lock, 7, text("two ")).await;
    assert_value(&direct_delta(&mut reader).await, text("two A and here"));
    bind_title(&mut owner, near, leaf.1, &board, 8, text("B")).await;
    assert_value(&direct_delta(&mut reader).await, text("two B and here"));
    server.stop().await;
}

// A query needs the instance that declares it. When that instance is gone, the
// page keeps the spread's other members, within a space and across spaces.
#[tokio::test]
async fn a_missing_query_keeps_the_other_members_of_a_spread() {
    let (_dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    let consumer = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Card={detail:(q:{prefix:string})=>string;local:(q:{prefix:string})=>string};
export const Page=pattern((s:PatternState<{card:InstanceRef<Card>}>)=>({
    [UI]: <p>{s.card.local({prefix:"still"})}</p>
}));
"#;
    let board = pattern(&mut owner, middle, DETAIL, 1).await;
    let leaf = instance(&mut owner, middle, &board, 2, &[("title", text("A"))]).await;
    let spread = pattern(&mut owner, middle, DETAIL_SPREAD, 3).await;
    let page = [("page", Value::Ref(leaf.1))];
    let page = instance(&mut owner, middle, &spread, 4, &page).await;
    let mut apps = vec![];
    for (n, space) in [(5, middle), (7, near)] {
        let lock = pattern(&mut owner, space, consumer, n).await;
        let card = [("card", address(&server, page))];
        let app = instance(&mut owner, space, &lock, n + 1, &card).await;
        shows(open(&server, 2, app, &lock).await, "still here");
        apps.push((app, lock));
    }
    let remove = event(middle, 9, SpaceVerbId::Remove, one(leaf.1), None);
    assert_eq!(result(&invoke(&mut owner, remove).await), &Value::Unit);
    for (app, lock) in &apps {
        shows(open(&server, 2, *app, lock).await, "still here");
    }
    server.stop().await;
}

// XSPACE-48. Neither count can use an index, so binding reports a scan. Both
// answer from the provider's current list.
#[tokio::test]
async fn queries_over_a_list_follow_items_added_in_another_space() {
    let (_dir, server, mut owner, [near, other, _]) = three_spaces().await;
    let source = r#"
import {pattern,handler,type Default,type PatternState} from "@commonfabric/pattern-language";
type State={items:Default<{day:string}[],[]>};
const add=handler<{},State>((_,s)=>{s.items.push({day:"tue"});});
export const Page=pattern((s:PatternState<State>)=>({
    add:add(s),
    on:(q:{day:string})=>s.items.filter(i=>i.day===q.day).length,
    except:(q:{day:string})=>s.items.filter(i=>i.day!==q.day).length
}));
"#;
    let consumer = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Days={on:(q:{day:string})=>number;except:(q:{day:string})=>number};
export const Page=pattern((s:PatternState<{days:InstanceRef<Days>}>)=>({
    [UI]: <p>{`on ${s.days.on({day:"tue"})} except ${s.days.except({day:"mon"})}`}</p>
}));
"#;
    let board = pattern(&mut owner, other, source, 1).await;
    let days = instance(&mut owner, other, &board, 2, &[]).await;
    let lock = pattern(&mut owner, near, consumer, 3).await;
    let inputs = [("days", address(&server, days))];
    let app = instance(&mut owner, near, &lock, 4, &inputs).await;
    let mut reader = watch(&server, 2, app, &lock, "on 0 except 0").await;
    invoke_unit(&mut owner, days, "add", 5).await;
    assert_value(&direct_delta(&mut reader).await, text("on 1 except 1"));
    server.stop().await;
}

const LINKED: &str = r#"
import {pattern,isUnavailable,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string,card?:InstanceRef<{title:string,far:string}>}>)=>({
    title:s.title,
    far:s.card===undefined ? "none" : s.card.title,
    [UI]: <div>
        <p>{s.card===undefined ? "none" : s.card.title}</p>
        <p>{s.card===undefined ? "none" : isUnavailable(s.card.far) ? "cycle" : "far available"}</p>
    </div>
}));
"#;

// XSPACE-59 marks the edge that closes a cycle unavailable. The other
// exports on the path keep their values and their subscriptions.
#[tokio::test]
async fn a_binding_cycle_leaves_both_pages_live() {
    let (_dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    let here = pattern(&mut owner, near, LINKED, 1).await;
    let there = pattern(&mut owner, middle, LINKED, 2).await;
    let b = instance(&mut owner, middle, &there, 3, &[("title", text("bee"))]).await;
    let a = instance(
        &mut owner,
        near,
        &here,
        4,
        &[("title", text("ay")), ("card", address(&server, b))],
    )
    .await;
    let mut reader = watch(&server, 1, a, &here, "bee").await;
    let card = there.exports.active["input:entry#Page.card"];
    bind_input(&mut owner, middle, b.1, card, 5, address(&server, a)).await;

    let far = shows(open(&server, 1, a, &here).await, "bee");
    assert_value(&far.rows, text("cycle"));
    let back = shows(open(&server, 1, b, &there).await, "ay");
    assert_value(&back.rows, text("cycle"));

    bind_title(&mut owner, middle, b.1, &there, 6, text("wasp")).await;
    loop {
        let bytes = receive(&mut reader).await;
        let (frame, ended) = FrameMessage::decode_batch(&bytes).unwrap();
        assert!(ended.is_empty(), "{ended:?}");
        if frame
            .deltas
            .iter()
            .any(|d| contains_value(&d.delta, text("wasp")))
        {
            break;
        }
    }
    server.stop().await;
}

// The consumer's space is already held while its page is read, so a path
// that returns to it stops there. The page must still open and stay live.
#[tokio::test]
async fn a_path_back_into_the_consumers_space_is_unavailable_at_once() {
    let (_dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    let here = pattern(&mut owner, near, LINKED, 1).await;
    let there = pattern(&mut owner, middle, LINKED, 2).await;
    let source = instance(&mut owner, near, &here, 3, &[("title", text("source"))]).await;
    let b = instance(
        &mut owner,
        middle,
        &there,
        4,
        &[("title", text("bee")), ("card", address(&server, source))],
    )
    .await;
    let a = instance(
        &mut owner,
        near,
        &here,
        5,
        &[("title", text("ay")), ("card", address(&server, b))],
    )
    .await;
    // A warm read of the middle page must not change the answer.
    for _ in 0..2 {
        let first = shows(open(&server, 1, a, &here).await, "bee");
        assert_value(&first.rows, text("cycle"));
        let middle = shows(open(&server, 1, b, &there).await, "source");
        assert_value(&middle.rows, text("far available"));
    }
    server.stop().await;
}

const LEAF: &str = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{items:{title:string}[],title:string}>)=>({
    items:s.items.filter(r=>r.title===s.title).map(r=>({title:r.title})), title:s.title
}));
"#;

const FORWARD: &str = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Leaf={title:string,items:{title:string}[]};
export const Page = pattern((s:PatternState<{card:InstanceRef<Leaf>}>)=>({
    title:s.card.title, items:s.card.items.map(r=>({title:r.title})), own:"middle"
}));
"#;

/// `title` is an error when the number of digits is out of range.
const FAILING: &str = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string,digits:number}>)=>({
    title:(1).toFixed(s.digits), own:s.title
}));
"#;

fn page(contract: &str, body: &str) -> String {
    format!(
        r#"
import {{pattern,isUnavailable,type InstanceRef,type PatternState,UI}} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{{card:InstanceRef<{contract}>}}>)=>({{ [UI]: {body} }}));
"#
    )
}

/// Reads frames until one satisfies the test.
pub(super) async fn until(reader: &mut Socket, test: impl Fn(&FrameMessage, usize) -> bool) {
    loop {
        let bytes = receive(reader).await;
        let (frame, ended) =
            FrameMessage::decode_batch(&bytes).unwrap_or_else(|e| panic!("{e:?}: {bytes:?}"));
        if test(&frame, ended.len()) {
            return;
        }
    }
}

/// Waits until an open page shows a value. For a moment after a provider's
/// save, another space cannot read it. A page that is open there recovers,
/// and a new one is refused. In the provider's own space, a save can end an
/// open page, and its client then reconnects.
async fn updates(page: &mut Socket, expected: &str) {
    until(page, |frame, _| {
        let mut deltas = frame.deltas.iter();
        deltas.any(|d| contains_value(&d.delta, text(expected)))
    })
    .await;
}

pub(super) fn removes(delta: &[u8]) -> bool {
    use commonfabric_core_protocol::payload::{Edit, decode_projection};
    decode_projection(delta, true)
        .unwrap()
        .values()
        .flatten()
        .any(|e| matches!(e, Edit::Remove(_)))
}

// VIEW-79 and CONN-5. Only who may read what a list depends on learns that the
// list failed. For everyone else the page ends, whether the list fails or not,
// and so it does for a page that cannot show a reason.
#[tokio::test]
async fn a_failed_list_tells_nothing_to_who_may_not_read_its_filter() {
    use commonfabric_core_ir::plan::UnavailableReason;
    use commonfabric_core_protocol::payload::{Edit, decode_projection};

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let source = r#"
import {type Confidential, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type Owner = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER" }];
type State = {note:string; secret:Confidential<string, Owner>; items:{title:string}[]};
const differs = (secret:string, title:string): boolean => {
    if (secret === "bad") throw new Error("bad");
    return secret !== title;
};
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<div><i>{s.note}</i><ul>{s.items.filter(i=>differs(s.secret, i.title)).map(i=><li>{i.title}</li>)}</ul></div>,
}));
"#
    .replace("OWNER", socket::key(1).did().as_ref());
    let lock = pattern(&mut owner, space, &source, 1).await;
    commit(
        &mut owner,
        space,
        2,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    let mut refusals = vec![];
    for (n, secret) in [(3, "good"), (4, "bad")] {
        let inputs = [
            ("note", text("here")),
            ("secret", text(secret)),
            ("items", items(&lock, "Tea")),
        ];
        let page = instance(&mut owner, space, &lock, n, &inputs).await;
        let ServerMessage::First(first) = open(&server, 1, page, &lock).await else {
            panic!("the owner may see the page")
        };
        let edits = decode_projection(&first.rows, false).unwrap();
        let reasons: Vec<_> = edits
            .values()
            .flatten()
            .filter_map(|edit| match edit {
                Edit::Reason(reason) => *reason,
                _ => None,
            })
            .collect();
        if secret == "bad" {
            assert_eq!(reasons, [UnavailableReason::Error]);
        } else {
            assert_eq!(reasons, []);
        }
        let reply = open(&server, 3, page, &lock).await;
        assert!(!matches!(reply, ServerMessage::First(_)), "{reply:?}");
        refusals.push(format!("{reply:?}"));

        // The server draws the reason as the page does (CLIENT-59).
        let url = format!("ws://{}/ws", server.addr);
        let view = lock.views.active["entry#Page.[UI]"];
        let tab = socket::authenticate_url(url.clone(), 1).await;
        let (space, instance) = (page.0.to_vec(), page.1.to_vec());
        let (_tab, mut first) = socket::subscription(tab, space, instance, true, view).await;
        first.seq = 1;
        first_drawing::check(&ServerMessage::First(first).encode().unwrap());

        let base = vec!["base".into()];
        let (mut older, _) =
            socket::open_with_features(url, 1, socket::browser(), None, base).await;
        let reply = open_view(&mut older, subscription(page.0, page.1, view)).await;
        assert_eq!(
            matches!(reply, ServerMessage::First(_)),
            secret == "good",
            "{reply:?}"
        );
    }
    assert_eq!(refusals[0], refusals[1]);
    server.stop().await;
}

// CONN-5. Tabs of one person share what the server computes. A tab that cannot
// show the reason of a list never receives it, whichever tab is served first.
#[tokio::test]
async fn a_tab_that_cannot_show_a_reason_receives_none() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let source = r#"
import {type Default, handler, pattern, type PatternState, UI} from "@commonfabric/pattern-language";
type State = {items:{title:string}[]; least:Default<number,0>};
const priced = (n:number):number => { if (n<0) throw new Error("negative"); return n; };
const lower = handler<void,Pick<State,"least">>((_,s)=>{s.least=-1;});
export const Page = pattern((s:PatternState<State>)=>({
    lower:lower(s),
    [UI]:<ul>{s.items.filter(i=>i.title.length>priced(s.least)).map(i=><li>{i.title}</li>)}</ul>,
}));
"#;
    let lock = pattern(&mut owner, space, source, 1).await;
    let inputs = [("items", items(&lock, "Tea"))];
    let page = instance(&mut owner, space, &lock, 2, &inputs).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let mut tabs = vec![];
    for features in [&["base", "list-reason"][..], &["base"]].repeat(2) {
        let url = format!("ws://{}/ws", server.addr);
        let understands = features.iter().map(|name| name.to_string()).collect();
        let (mut tab, _) =
            socket::open_with_features(url, 1, socket::browser(), None, understands).await;
        let reply = open_view(&mut tab, subscription(page.0, page.1, view)).await;
        shows(reply, "Tea");
        tabs.push((tab, features.len() == 1));
    }
    let argument = serde_json::json!({});
    let target = (space, page.1);
    let reply = call_verb(&server, dir.path(), target, "lower", argument, [9; 32]).await;
    assert_eq!(reply["status"], "committed", "{reply}");
    for (tab, older) in &mut tabs {
        if !*older {
            until(tab, |frame, ended| {
                assert_eq!(ended, 0);
                !frame.deltas.is_empty()
            })
            .await;
            continue;
        }
        // Its session ends, and the view is refused when its client returns.
        loop {
            let bytes = receive(tab).await;
            if let Some(Control::Closing { .. }) = Control::decode(&bytes) {
                break;
            }
            let (frame, _) = FrameMessage::decode_batch(&bytes).unwrap();
            assert!(frame.deltas.is_empty(), "{frame:?}");
        }
    }
    server.stop().await;
}

// XSPACE-51. A revoked reader loses what it already sees, whatever the shape
// of the view and however many spaces lie between.
#[tokio::test]
async fn revocation_withdraws_open_views_of_the_source() {
    let (_dir, server, mut owner, [near, middle, far]) = three_spaces().await;
    let leaf = pattern(&mut owner, far, LEAF, 1).await;
    let bindings = [("title", text("old")), ("items", items(&leaf, "old"))];
    let source = instance(&mut owner, far, &leaf, 2, &bindings).await;
    let forward = pattern(&mut owner, middle, FORWARD, 3).await;
    let bindings = [("card", address(&server, source))];
    let through = instance(&mut owner, middle, &forward, 4, &bindings).await;
    let list = page(
        "{title:string,items:{title:string}[]}",
        "<div>{s.card.items.map(r=><span>{r.title}</span>)}</div>",
    );
    let scalar = page("{title:string}", "<p>{s.card.title}</p>");
    let mut pages = Vec::new();
    for (n, (source, body)) in (10..).step_by(2).zip([
        (source, &list),
        (source, &scalar),
        (through, &list),
        (through, &scalar),
    ]) {
        let lock = pattern(&mut owner, near, body, n).await;
        let bindings = [("card", address(&server, source))];
        let app = instance(&mut owner, near, &lock, n + 1, &bindings).await;
        pages.push((n, app, lock));
    }
    // An installation restarts the sessions in its space.
    let mut readers = Vec::new();
    for (n, app, lock) in pages {
        let reader = watch(&server, 2, app, &lock, "old").await;
        readers.push((n, app, lock, reader));
    }
    commit(&mut owner, far, 40, SpaceVerb::Revoke(person(2))).await;
    for (n, app, lock, reader) in &mut readers {
        let withdrawn = until(reader, |frame, ended| {
            ended != 0 || frame.deltas.iter().any(|d| removes(&d.delta))
        });
        tokio::time::timeout(std::time::Duration::from_secs(8), withdrawn)
            .await
            .unwrap_or_else(|_| panic!("view {n} kept its old value"));
        assert!(
            matches!(
                open(&server, 2, *app, lock).await,
                ServerMessage::Refusal(_)
            ),
            "view {n}"
        );
    }
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, far, 41, grant).await;
    for (_, app, lock, _) in &readers {
        shows(open(&server, 2, *app, lock).await, "old");
    }
    server.stop().await;
}

// VIEW-79 to VIEW-81. A guard runs without the value, and the unavailable
// member does not affect the rest of the page.
#[tokio::test]
async fn a_guard_can_replace_the_value_it_tests() {
    let (_dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    let shapes = [
        "<p>{isUnavailable(s.card.title)?\"gone\":s.card.title}</p>",
        "<p>{isUnavailable(s.card.title)?\"gone\":s.card.title+\"!\"}</p>",
        "<div>{!isUnavailable(s.card.title) && <b>{s.card.title}</b>}{isUnavailable(s.card.title)?\"gone\":\"\"}</div>",
        "<div>{isUnavailable(s.card.title)?<p>{s.card.own}{\"gone\"}</p>:<p>{s.card.title}</p>}</div>",
    ];
    let digits = |n: f64| ("digits", Value::Number(n.to_bits()));
    let mut providers = Vec::new();
    for (n, space) in [(1, near), (4, middle)] {
        let lock = pattern(&mut owner, space, FAILING, n).await;
        let bindings = [("title", text("own")), digits(200.0)];
        providers.push(instance(&mut owner, space, &lock, n + 1, &bindings).await);
    }
    let mut n = 10;
    for shape in shapes {
        let source = page(
            "{title:string,own:string}",
            &format!("<section><p>{{s.card.own}}</p>{shape}</section>"),
        );
        let lock = pattern(&mut owner, near, &source, n).await;
        for (i, &provider) in providers.iter().enumerate() {
            let card = if i == 0 {
                Value::Ref(provider.1)
            } else {
                address(&server, provider)
            };
            n += 1;
            let app = instance(&mut owner, near, &lock, n, &[("card", card)]).await;
            for viewer in [1, 2] {
                let ServerMessage::First(first) = open(&server, viewer, app, &lock).await else {
                    panic!("{shape} refused provider {i} for viewer {viewer}")
                };
                let encoded = [first.rows, first.dictionaries.identifiers].concat();
                for expected in ["own", "gone"] {
                    assert!(
                        contains_value(&encoded, text(expected)),
                        "{shape} lacks {expected} for provider {i}"
                    );
                }
            }
        }
        n += 1;
    }
    server.stop().await;
}

// The middle page answers for itself even though its own source is closed
// to this viewer.
#[tokio::test]
async fn a_denied_source_leaves_the_middle_page_readable() {
    let (_dir, server, mut owner, [near, middle, far]) = three_spaces().await;
    commit(&mut owner, far, 40, SpaceVerb::Revoke(person(2))).await;
    let leaf = pattern(&mut owner, far, LEAF, 1).await;
    let bindings = [("title", text("secret")), ("items", items(&leaf, "secret"))];
    let source = instance(&mut owner, far, &leaf, 2, &bindings).await;
    let forward = pattern(&mut owner, middle, FORWARD, 3).await;
    let bindings = [("card", address(&server, source))];
    let through = instance(&mut owner, middle, &forward, 4, &bindings).await;
    let source = page(
        "{title:string,own:string}",
        "<div><p>{s.card.own}</p><p>{isUnavailable(s.card.title)?\"gone\":s.card.title}</p></div>",
    );
    let lock = pattern(&mut owner, near, &source, 5).await;
    let bindings = [("card", address(&server, through))];
    let app = instance(&mut owner, near, &lock, 6, &bindings).await;
    let first = shows(open(&server, 1, app, &lock).await, "middle");
    assert_value(&first.rows, text("secret"));
    let first = shows(open(&server, 2, app, &lock).await, "middle");
    assert_value(&first.rows, text("gone"));
    server.stop().await;
}

/// Reports whether a mounted child, rather than its parent, shows a value.
fn child_shows(table: &[u8], delta: bool, expected: &str) -> bool {
    commonfabric_core_abi::resolve::mount_delivery(table, delta)
        .unwrap()
        .windows
        .iter()
        .any(|window| contains_value(&table[window.clone()], text(expected)))
}

fn parent(slot: &str, contract: &str, child: &str, body: &str) -> String {
    // Not every kind of read is available through a record.
    let boxed = if body.contains("<Boxed") {
        child.replace("s.source", "s.box.source")
    } else {
        String::new()
    };
    format!(
        r#"
import {{pattern,isUnavailable,members,type InstanceRef,type PatternState,UI}} from "@commonfabric/pattern-language";
type Board={contract};
const Child = pattern((s:PatternState<{{source:InstanceRef<Board>}}>)=>({{ [UI]: <div>{child}</div> }}));
const Outer = pattern((s:PatternState<{{source:InstanceRef<Board>}}>)=>({{ [UI]: <div><Child source={{s.source}}/></div> }}));
const Boxed = pattern((s:PatternState<{{box:{{source:InstanceRef<Board>}}}}>)=>({{ [UI]: <div>{boxed}</div> }}));
export const Page = pattern((s:PatternState<{{{slot}:InstanceRef<Board>}}>)=>({{ [UI]: <div>{body}</div> }}));
export default Page;
"#
    )
}

// VIEW-80. A mounted child reads the instance its parent passes, for every
// kind of member and whatever else the parent reads from that instance.
#[tokio::test]
async fn a_mounted_child_reads_the_instance_its_parent_passes() {
    let (_dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    let contract = "{items:{title:string}[],title:string,note?:string}";
    let list = "{s.source.items.map(row=><span>{row.title}</span>)}";
    let scalar = "<p>{s.source.title}</p>";
    let slice = r#"<p>{s.source.items.slice(0,1).at(0)?.title ?? "empty"}</p>"#;
    let pass = "<Child source={s.card}/>";
    let present = "{s.card !== undefined && <Child source={s.card}/>}";
    let sliced = r#"<p>{s.card.items.slice(0,1).at(0)?.title ?? "empty"}</p>"#;
    let joined = r#"<p>{s.source.items.map(row=>row.title).at(0) ?? "empty"}</p>"#;
    let boxed = "<Boxed box={{source:s.card}}/>";
    let cases = [
        ("list", "card", list, pass.to_owned()),
        ("scalar", "card", scalar, pass.to_owned()),
        ("slice", "card", slice, pass.to_owned()),
        (
            "absent member",
            "card",
            r#"<p>{s.source.title}{s.source.note ?? "bare"}</p>"#,
            pass.to_owned(),
        ),
        ("parent slice", "card", list, format!("{sliced}{pass}")),
        ("both slice", "card", slice, format!("{sliced}{pass}")),
        (
            "parent list",
            "card",
            list,
            format!("{{s.card.items.map(r=><p>{{r.title}}</p>)}}{pass}"),
        ),
        (
            "one per row",
            "card",
            scalar,
            "{s.card.items.map(r=><Child source={s.card}/>)}".to_owned(),
        ),
        (
            "parent slice and one per row",
            "card",
            list,
            format!("{sliced}{{members().map(m=><Child source={{s.card}}/>)}}"),
        ),
        (
            "parent slice and a record",
            "card",
            joined,
            format!("{sliced}{boxed}"),
        ),
        ("optional list", "card?", list, present.to_owned()),
        ("optional scalar", "card?", scalar, present.to_owned()),
        (
            "grandchild",
            "card",
            list,
            "<Outer source={s.card}/>".to_owned(),
        ),
    ];
    let mut providers = Vec::new();
    for (n, space) in [(1, near), (4, middle)] {
        let leaf = pattern(&mut owner, space, LEAF, n).await;
        let [Value::Array(one), Value::Array(two)] = [items(&leaf, "one"), items(&leaf, "two")]
        else {
            unreachable!()
        };
        let both = Value::Array(one.into_iter().chain(two).collect());
        let bindings = [("title", text("one")), ("items", both)];
        let made = instance(&mut owner, space, &leaf, n + 1, &bindings).await;
        providers.push((space, made, leaf));
    }
    let mut pages = Vec::new();
    let mut n = 10;
    for (name, slot, child, body) in &cases {
        let source = parent(slot, contract, child, body);
        let lock = pattern(&mut owner, near, &source, n).await;
        for (i, (_, provider, _)) in providers.iter().enumerate() {
            let card = if i == 0 {
                Value::Ref(provider.1)
            } else {
                address(&server, *provider)
            };
            n += 1;
            let app = instance(&mut owner, near, &lock, n, &[("card", card)]).await;
            pages.push((format!("{name} from provider {i}"), app, lock.clone()));
        }
        n += 1;
    }
    let mut failures = Vec::new();
    let mut readers = Vec::new();
    for (name, app, lock) in pages {
        let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
        let request = subscription(app.0, app.1, lock.views.active["entry#Page.[UI]"]);
        match open_view(&mut tab, request).await {
            ServerMessage::First(first)
                if child_shows(&first.dictionaries.identifiers, false, "one") =>
            {
                readers.push((name, tab));
            }
            ServerMessage::First(_) => failures.push(format!("{name}: no value in the child")),
            other => failures.push(format!("{name}: {other:?}")),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
    for (n, (space, provider, leaf)) in (200..).zip(&providers) {
        bind_title(&mut owner, *space, provider.1, leaf, n, text("two")).await;
    }
    for (name, reader) in &mut readers {
        let updated = until(reader, |frame, ended| {
            assert_eq!(ended, 0, "{name}");
            child_shows(&frame.dictionaries.identifiers, true, "two")
        });
        tokio::time::timeout(std::time::Duration::from_secs(8), updated)
            .await
            .unwrap_or_else(|_| panic!("{name}: the child kept its old value"));
    }
    server.stop().await;
}

const SIGNED: &str = r#"
import {handler,pattern,type Default,type PatternState,UI} from "@commonfabric/pattern-language";
type State={signs:Default<{name:string}[],[]>;last:Default<string,"none">};
const sign=handler<{from:string},State>((event,s)=>{s.last=event.from;});
export const Page=pattern((s:PatternState<State>)=>({
    last:s.last, sign:sign(s), [UI]:<p>last {s.last}</p>
}));
"#;

const SIGNER: &str = r#"
import {type InstanceRef,pattern,type PatternState,UI,type Verb} from "@commonfabric/pattern-language";
type Board=InstanceRef<{last:string;sign:Verb<{from:string}>}>;
export const Page=pattern((s:PatternState<{board?:Board}>)=>{
    const {board}=s;
    return {[UI]:<div>{board!==undefined&&
        <button onClick={()=>board.sign({from:"view"})}>Sign there</button>}</div>};
});
"#;

/// A page of `SIGNER`, whose only content is a button that calls the board.
struct Signer {
    app: Space,
    plan: commonfabric_core_ir::plan::PlanHash,
    view: u32,
    /// The input that names the board.
    input: u32,
    handler: HandlerId,
    fields: Vec<(u32, bool)>,
}

impl Signer {
    async fn new(owner: &mut Socket, target: Space, board: Space) -> Self {
        Self::with(SIGNER, owner, target, board).await
    }

    async fn with(source: &str, owner: &mut Socket, target: Space, board: Space) -> Self {
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        use commonfabric_core_ir::plan::{TypeDef, decode_hashed_executable};
        let lock = pattern(owner, target, source, 21).await;
        let given = [("board", Value::Ref(board.1))];
        let app = instance(owner, target, &lock, 22, &given).await;
        let compiled = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compiled
        else {
            panic!("{compiled:?}")
        };
        let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
        let named = |lock: &PlanLock| {
            let mut handlers = lock.handlers.active.iter();
            let found = handlers.find(|(name, _)| name.ends_with(".sign"));
            HandlerId(*found.unwrap_or_else(|| panic!("{lock:?}")).1)
        };
        let argument = plan.handlers[&named(&compiled.updated_lock)].argument_row_type;
        let TypeDef::Row { fields } = &plan.types[argument.0 as usize] else {
            panic!("The button takes no record")
        };
        let reference = |ty: commonfabric_core_ir::plan::TypeId| {
            matches!(plan.types[ty.0 as usize], TypeDef::Reference { .. })
        };
        Self {
            app,
            plan: describe_app(owner, app).await.plan_hash,
            view: lock.views.active["entry#Page.[UI]"],
            input: lock.exports.active["input:entry#Page.board"],
            handler: named(&lock),
            fields: fields
                .iter()
                .map(|(id, f)| (id.0, reference(f.ty)))
                .collect(),
        }
    }

    async fn page(&self, server: &Server, member: u8) -> Socket {
        let socket = socket::authenticate_url(format!("ws://{}/ws", server.addr), member).await;
        let (space, instance) = (self.app.0.to_vec(), self.app.1.to_vec());
        socket::subscription(socket, space, instance, false, self.view)
            .await
            .0
    }

    /// Presses the button of a page that shows `board`.
    async fn press(&self, page: &mut Socket, board: Space, n: u8) -> Outcome {
        use commonfabric_core_exec::{Datum, Reference, Value as V};
        let public = commonfabric_core_kernel::LabelDictionary::new().public();
        let mut input = socket::browser_event(page, 10, self.plan, &[n; 32]);
        input.handler = self.handler;
        let arguments = self.fields.iter().map(|&(id, reference)| {
            let value = if reference {
                V::Reference(Reference::Handle(Id::from_bytes(board.1)))
            } else {
                V::Text("view".into())
            };
            (id, Datum::new(value, public.clone()))
        });
        input.arguments = arguments.collect();
        let bytes = commonfabric_core_abi::Core::encode_event(&input).unwrap();
        let ClientMessage::Event(mut event) = ClientMessage::decode(&bytes).unwrap() else {
            panic!("Expected an event")
        };
        event.space = self.app.0.to_vec();
        let id = event.client_event_id.clone();
        let bytes = ClientMessage::Event(event).encode().unwrap();
        page.send(Message::Binary(bytes.into())).await.unwrap();
        // An update of the page can arrive before the answer.
        loop {
            let ServerMessage::Frame(frame) = socket::receive(page).await else {
                continue;
            };
            let mut outcomes = frame.outcomes.into_iter();
            if let Some(outcome) = outcomes.find(|o| o.client_event_id == id) {
                return outcome.kind;
            }
        }
    }
}

// T-CALL-1. A page that shows nothing of an instance can still call it.
#[tokio::test]
async fn a_button_calls_an_instance_that_its_page_does_not_show() {
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    for (n, member, role) in [(230, 2, Role::Writer), (231, 3, Role::Reader)] {
        commit(&mut owner, space, n, SpaceVerb::Grant(person(member), role)).await;
    }
    let board = pattern(&mut owner, space, SIGNED, 1).await;
    let last = board.views.active["entry#Page.last"];
    let old = instance(&mut owner, space, &board, 2, &[]).await;
    let new = instance(&mut owner, space, &board, 3, &[]).await;
    let signer = Signer::new(&mut owner, space, old).await;

    // The board needs a person who may write in the space.
    let mut reader = signer.page(&server, 3).await;
    let refused = signer.press(&mut reader, old, 31).await;
    assert!(
        matches!(&refused, Outcome::Refused { reason } if reason.class() == ReasonClass::Role(Role::Writer)),
        "{refused:?}"
    );
    let unsigned = rows(&mut owner, old, last, None).await;
    assert_value(&unsigned, text("none"));
    let mut writer = signer.page(&server, 2).await;
    let signed = signer.press(&mut writer, old, 32).await;
    assert!(matches!(signed, Outcome::Committed { .. }), "{signed:?}");
    let signed = rows(&mut owner, old, last, None).await;
    assert_value(&signed, text("view"));

    // The page can call only the board that it holds, which can change while
    // the page is open.
    let absent = |outcome: &Outcome| matches!(outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::NotFound);
    let foreign = signer.press(&mut writer, new, 33).await;
    assert!(absent(&foreign), "{foreign:?}");
    let (app, input) = (signer.app.1, signer.input);
    bind_input(&mut owner, space, app, input, 34, Value::Ref(new.1)).await;
    let signed = signer.press(&mut writer, new, 35).await;
    assert!(matches!(signed, Outcome::Committed { .. }), "{signed:?}");
    let signed = rows(&mut owner, new, last, None).await;
    assert_value(&signed, text("view"));

    // A removed board is not found, and the page works again with another one.
    let remove = event(space, 36, SpaceVerbId::Remove, one(new.1), None);
    assert_eq!(result(&invoke(&mut owner, remove).await), &Value::Unit);
    let missing = signer.press(&mut writer, new, 37).await;
    assert!(absent(&missing), "{missing:?}");
    bind_input(&mut owner, space, app, input, 38, Value::Ref(old.1)).await;
    let signed = signer.press(&mut writer, old, 39).await;
    assert!(matches!(signed, Outcome::Committed { .. }), "{signed:?}");
    server.stop().await;
}

// SHARE-22. The called instance decides whom its verb admits, also in the space
// of the page.
#[tokio::test]
async fn a_readers_button_calls_an_instance_that_admits_readers() {
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    commit(
        &mut owner,
        space,
        230,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    let source = SIGNED
        .replace("import {", "import {type AdmitsSender,")
        .replace(
            "handler<{from:string},",
            "handler<AdmitsSender<{from:string}>,",
        );
    let lock = pattern(&mut owner, space, &source, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let signer = Signer::new(&mut owner, space, board).await;
    let mut reader = signer.page(&server, 3).await;
    let signed = signer.press(&mut reader, board, 31).await;
    assert!(matches!(signed, Outcome::Committed { .. }), "{signed:?}");
    let last = lock.views.active["entry#Page.last"];
    let signed = rows(&mut owner, board, last, None).await;
    assert_value(&signed, text("view"));
    server.stop().await;
}

// CLIENT-70 and T-LABEL-38. The handler of a rule can also be a verb that needs
// a reviewed press, or the writer of a field that does. No press causes the run
// when a member joins, so it is refused. The person joins, and the space keeps
// the refused event.
#[tokio::test]
async fn a_rule_on_joining_does_not_skip_the_review_that_a_verb_needs() {
    use commonfabric_core_store::log::{EventOutcome, RefusalReason};
    let source = r#"
import {handler,members,onInsert,pattern,type Default,type PatternState,type Principal}
    from "@commonfabric/pattern-language";
type State={history:Default<{count:number}[],[]>};
type Entry={role:"sender"|"reader"|"writer"|"owner";subject?:Principal};
const record=handler<Entry,State>((_,s)=>{s.history.push({count:members().length});});
export const Page=pattern((s:PatternState<State>)=>{
    const joined=record(s);
    onInsert(members(),joined);
    return {record:joined,counts:s.history.map(row=>row.count)};
});
"#;
    let (dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, source, 1).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    let writer = r#"
import {handler,members,onInsert,pattern,type Default,type PatternState,type Principal,
    type TrustedActionUiContract,type TrustedActionWrite} from "@commonfabric/pattern-language";
type State={last:TrustedActionWrite<Default<string,"none">,typeof record,"Record","Joined">};
type Entry={role:"sender"|"reader"|"writer"|"owner";subject?:Principal};
const record=handler<Entry,State>((_,s)=>{s.last="joined";});
export const Page=pattern((s:PatternState<State>)=>{
    const joined=record(s);
    onInsert(members(),joined);
    return {record:joined,last:s.last};
});
"#;
    // An event with this contract needs the press for any write.
    let field = r#"TrustedActionWrite<Default<string,"none">,typeof record,"Record","Joined">"#;
    let event = r#"handler<TrustedActionUiContract<Entry,"Record","Joined">,"#;
    let contract = writer
        .replace(field, r#"Default<string,"none">"#)
        .replace("handler<Entry,", event);
    let writer = pattern(&mut owner, space, writer, 3).await;
    let writer = instance(&mut owner, space, &writer, 4, &[]).await;
    let contract = pattern(&mut owner, space, &contract, 5).await;
    let contract = instance(&mut owner, space, &contract, 6, &[]).await;
    let counts = lock.views.active["entry#Page.counts"];
    let join = |n| SpaceVerb::Grant(person(n), Role::Reader);
    commit(&mut owner, space, 230, join(3)).await;
    let first = rows(&mut owner, app, counts, None).await;
    assert_eq!(ids(&first).len(), 1);

    commit(&mut owner, space, 231, join(4)).await;
    let mut member = server.connect(4).await;
    let second = rows(&mut member, app, counts, None).await;
    assert_eq!(ids(&second).len(), 2);
    server.stop().await;

    let data = sharded_path(&dir.path().join("spaces/data"), space.0);
    let database = rusqlite::Connection::open(data.join("space.sqlite")).unwrap();
    let last = "SELECT outcome FROM events WHERE substr(target,1,32)=?1
        ORDER BY ingress DESC LIMIT 1";
    for (instance, reason) in [
        (writer, ReasonClass::Evidence),
        (contract, ReasonClass::Evidence),
    ] {
        let outcome: Vec<u8> = database
            .query_row(last, [&instance.1[..]], |row| row.get(0))
            .unwrap();
        assert_eq!(
            EventOutcome::decode(&outcome).unwrap(),
            EventOutcome::Refused(RefusalReason::from(reason))
        );
    }
}

/// A board whose verb is the only writer of `last`, and needs a reviewed press
/// for that. The verb of a quiet board writes nothing.
pub(super) const CONFIRMED: &str = r#"
import {handler,pattern,type Default,type PatternState,type TrustedActionWrite,UI}
    from "@commonfabric/pattern-language";
type State={
    last:TrustedActionWrite<Default<string,"none">,typeof sign,"Sign","Board">;
    quiet:Default<boolean,false>;
};
const sign=handler<void,State>((_,s)=>{if (!s.quiet) s.last="view";});
export const Page=pattern((s:PatternState<State>)=>({
    last:s.last, sign:sign(s),
    [UI]:<section data-ui-pattern="Board" data-ui-event-integrity="Board">
        <p>{s.last}</p>
        <button data-ui-action="Sign" discloses={[s.last]} onClick={sign(s)}>Sign</button>
    </section>
}));
"#;

// CLIENT-70 and LIFE-23. A branch cannot take the evidence of a reviewed press. It
// refuses a verb that needs one and keeps the event. The merge refuses it too, and
// still runs the verb that needs no review.
#[tokio::test]
async fn a_merge_does_not_skip_the_review_that_a_verb_needs() {
    let source = r#"
import {handler,pattern,type Default,type PatternState,type TrustedActionUiContract} from "@commonfabric/pattern-language";
type State={items:Default<{title:string}[],[]>};
const save=handler<TrustedActionUiContract<void,"Save","Board">,State>((_,s)=>{s.items.push({title:"saved"});});
const note=handler<void,State>((_,s)=>{s.items.push({title:"noted"});});
export const Page=pattern((s:PatternState<State>)=>({save:save(s),note:note(s),titles:s.items.map(i=>i.title)}));
"#;
    let (dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, CONFIRMED, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let last = lock.views.active["entry#Page.last"];
    let lock = pattern(&mut owner, space, source, 3).await;
    let app = instance(&mut owner, space, &lock, 4, &[]).await;
    let titles = lock.views.active["entry#Page.titles"];
    let data = sharded_path(&dir.path().join("spaces/data"), space.0);
    let read = commonfabric_core_store::binding::ParkedRead::open(data.join("space.sqlite"));
    let at = one(read.unwrap().head().batch.to_le_bytes());
    let fork = invoke(&mut owner, event(space, 5, SpaceVerbId::Branch, at, None)).await;
    let Value::Bytes(id) = result(&fork).clone() else {
        panic!("{fork:?}")
    };
    let branch = u64::from_le_bytes(id.as_slice().try_into().unwrap());
    let review = Some(ReasonClass::Evidence);
    let steps = [
        (app, "save", review),
        (board, "sign", review),
        (app, "note", None),
    ];
    for (n, (target, verb, expected)) in (6..).zip(steps) {
        let press = unit_event(&mut owner, target, verb, n).await;
        let press = ClientMessage::Event(press).encode_scoped(Some(branch));
        let reply = exchange(&mut owner, press.unwrap()).await;
        let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
        assert_eq!(
            refused(&reply.outcomes[0].kind),
            expected,
            "{verb}: {reply:?}"
        );
    }
    let merge = event(space, 10, SpaceVerbId::Merge, one(id), None);
    let merged = invoke(&mut owner, merge).await;
    assert_merge(result(&merged), &steps.map(|(_, _, expected)| expected));
    let shown = rows(&mut owner, app, titles, None).await;
    assert!(
        holds(&shown, "noted") && !holds(&shown, "saved"),
        "{shown:?}"
    );
    let shown = rows(&mut owner, board, last, None).await;
    assert_value(&shown, text("none"));
    server.stop().await;
}

// T-LABEL-38. A field that only a reviewed press may write keeps its value when
// a page in the same space calls the verb that writes it. A call that does not
// write that field commits.
#[tokio::test]
async fn a_button_does_not_write_a_field_that_needs_a_reviewed_press() {
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, CONFIRMED, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let quiet = [("quiet", Value::Bool(true))];
    let quiet = instance(&mut owner, space, &lock, 3, &quiet).await;
    let source = SIGNER
        .replace("Verb<{from:string}>", "Verb<void>")
        .replace(r#"sign({from:"view"})"#, "sign()");
    let signer = Signer::with(&source, &mut owner, space, board).await;
    let mut page = signer.page(&server, 1).await;
    let pressed = signer.press(&mut page, board, 31).await;
    assert!(
        matches!(&pressed, Outcome::Refused { reason } if reason.class() == ReasonClass::Evidence),
        "{pressed:?}"
    );
    let last = lock.views.active["entry#Page.last"];
    let unsigned = rows(&mut owner, board, last, None).await;
    assert_value(&unsigned, text("none"));

    let (app, input) = (signer.app.1, signer.input);
    bind_input(&mut owner, space, app, input, 32, Value::Ref(quiet.1)).await;
    let pressed = signer.press(&mut page, quiet, 33).await;
    assert!(matches!(pressed, Outcome::Committed { .. }), "{pressed:?}");
    server.stop().await;
}

// SHARE-22. A reader can send a declared verb from a page. A session that acts
// for that reader gets no page, and cannot send the page's event without one.
#[tokio::test]
async fn a_session_that_acts_for_a_reader_presses_no_button() {
    let source = r#"
import {type AdmitsSender,handler,pattern,type Default,type PatternState,UI} from "@commonfabric/pattern-language";
type State={votes:Default<{text:string}[],[]>};
const vote=handler<AdmitsSender<void>,State>((_,s)=>{s.votes.push({text:"Voted"});});
export const Page=pattern((s:PatternState<State>)=>{
    const press=vote(s);
    return {vote:press,count:s.votes.length,[UI]:<button onClick={press}>Vote</button>};
});
"#;
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, source, 1).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    let plan = describe_app(&mut owner, app).await.plan_hash;
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(2),
        key(3).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55_000),
    );
    let chain = vec![link.unwrap().encode().unwrap()];
    let kind = ClientKind::Engine(commonfabric_core_abi::session::CoreSupport {
        formats: vec![1],
        profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
    });
    let base = vec!["base".into()];
    let (mut agent, control, _) =
        open_enrolled(server.addr, 3, kind, chain, None, vec![], base, None).await;
    assert!(matches!(control, Control::Welcome { .. }), "{control:?}");
    let reader = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
    let view = lock.views.active["entry#Page.[UI]"];
    assert_hidden(&mut agent, app, view).await;
    let (space, instance) = (app.0.to_vec(), app.1.to_vec());
    let (mut page, _) = socket::subscription(reader, space, instance, false, view).await;
    let mut outcomes = vec![];
    for (n, socket) in [(11, &mut agent), (12, &mut page)] {
        let mut press = event(app, n, SpaceVerbId::Leave, vec![0; 4], None);
        press.plan = Some(plan.0);
        press.handler = lock.handlers.active["entry#vote"];
        outcomes.push(invoke(socket, press).await.outcomes.remove(0).kind);
    }
    assert!(
        matches!(&outcomes[0], Outcome::Refused { reason } if reason.class() == ReasonClass::NotFound),
        "{outcomes:?}"
    );
    assert!(
        matches!(outcomes[1], Outcome::Committed { .. }),
        "{outcomes:?}"
    );
    let count = lock.views.active["entry#Page.count"];
    let count = rows(&mut owner, app, count, None).await;
    assert_value(&count, Value::number(1.));
    server.stop().await;
}

// T-CALL-1. The button of a page calls the instance that the page was created
// with, and that instance keeps the rows that its verb creates.
#[tokio::test]
async fn a_button_calls_the_instance_that_its_page_was_created_with() {
    let shelf = r#"
import {handler,pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type State={notes:Default<{text:string}[],[]>};
const note=handler<void,State>((_,s)=>{s.notes.push({text:"Noted"});});
export const Page=pattern((s:PatternState<State>)=>({note:note(s),count:s.notes.length}));
"#;
    let bell = r#"
import {handler,pattern,type InstanceRef,type PatternState,UI,type Verb} from "@commonfabric/pattern-language";
type State={shelf:InstanceRef<{note:Verb<void>}>};
const ring=handler<void,State>((_,s)=>{s.shelf.note();});
export const Page=pattern((s:PatternState<State>)=>({[UI]:<button onClick={ring(s)}>Ring</button>}));
"#;
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let shelf = pattern(&mut owner, space, shelf, 1).await;
    let called = instance(&mut owner, space, &shelf, 2, &[]).await;
    let bell = pattern(&mut owner, space, bell, 3).await;
    let given = [("shelf", Value::Ref(called.1))];
    let page = instance(&mut owner, space, &bell, 4, &given).await;
    let request = Describe {
        space: page.0,
        instance: page.1,
        request_id: 1,
    };
    let reply = exchange(&mut owner, request.encode().unwrap()).await;
    let plan = Described::decode(&reply).unwrap().plan_hash;

    let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    let view = bell.views.active["entry#Page.[UI]"];
    let (mut browser, _) =
        socket::subscription(browser, page.0.to_vec(), page.1.to_vec(), false, view).await;
    let mut ring = event(page, 8, SpaceVerbId::Leave, vec![0; 4], None);
    ring.plan = Some(plan.0);
    ring.handler = bell.handlers.active["entry#ring"];
    let rung = invoke(&mut browser, ring).await;
    assert_eq!(result(&rung), &Value::Unit);
    let count = shelf.views.active["entry#Page.count"];
    let count = rows(&mut owner, called, count, None).await;
    assert_value(&count, Value::number(1.));
    server.stop().await;
}

// VIEW-79 to VIEW-81 inside a mounted child.
#[tokio::test]
async fn a_mounted_child_can_replace_an_unavailable_member() {
    let (_dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    let mut locks = vec![];
    for (n, title) in [(10, "title"), (30, "title?")] {
        let source = parent(
            "card",
            &format!("{{{title}:string,own:string}}"),
            r#"<p>{s.source.own}</p><p>{isUnavailable(s.source.title)?"gone":s.source.title}</p>"#,
            "<Child source={s.card}/>",
        );
        locks.push((title, n, pattern(&mut owner, near, &source, n).await));
    }
    for (n, space) in [(1, near), (4, middle)] {
        let failing = pattern(&mut owner, space, FAILING, n).await;
        let digits = ("digits", Value::Number(200f64.to_bits()));
        let bindings = [("title", text("own")), digits];
        let provider = instance(&mut owner, space, &failing, n + 1, &bindings).await;
        let card = if space.0 == near.0 {
            Value::Ref(provider.1)
        } else {
            address(&server, provider)
        };
        for (title, at, lock) in &locks {
            let card = [("card", card.clone())];
            let app = instance(&mut owner, near, lock, at + n, &card).await;
            let ServerMessage::First(first) = open(&server, 2, app, lock).await else {
                panic!("{title}: the page is refused for provider {n}")
            };
            for expected in ["own", "gone"] {
                let table = &first.dictionaries.identifiers;
                let shows = child_shows(table, false, expected);
                assert!(shows, "{title}: {expected} from {n}");
            }
        }
    }
    server.stop().await;
}

// The choice of an instance is an observation. What a child reads from the
// chosen instance carries the label of the data that chose it.
#[tokio::test]
async fn a_child_labels_an_instance_chosen_by_private_data() {
    let (_dir, server, mut owner, [near, ..]) = three_spaces().await;
    let source = r#"
import {pattern,type Confidential,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Board={title:string};
type Private=Confidential<boolean,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}]>;
const Child = pattern((s:PatternState<{source:InstanceRef<Board>}>)=>({ [UI]: <p>{s.source.title}</p> }));
export const Page = pattern((s:PatternState<{first:Private,one:InstanceRef<Board>,two:InstanceRef<Board>}>)=>({
    [UI]: <div><Child source={s.first ? s.one : s.two}/></div>
}));
export default Page;
"#
    .replace("OWNER", &did(&id(1)));
    let card = pattern(&mut owner, near, CARD, 1).await;
    let one = instance(&mut owner, near, &card, 2, &[("title", text("one"))]).await;
    let two = instance(&mut owner, near, &card, 3, &[("title", text("two"))]).await;
    let lock = pattern(&mut owner, near, &source, 4).await;
    let bindings = [
        ("first", Value::Bool(true)),
        ("one", Value::Ref(one.1)),
        ("two", Value::Ref(two.1)),
    ];
    let app = instance(&mut owner, near, &lock, 5, &bindings).await;
    let ServerMessage::First(first) = open(&server, 1, app, &lock).await else {
        panic!("the owner cannot read the page")
    };
    let table = &first.dictionaries.identifiers;
    assert!(child_shows(table, false, "one"));
    let owner: Vec<_> = did(&id(1))
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let child = commonfabric_core_abi::resolve::mount_delivery(table, false).unwrap();
    assert!(
        child.windows.iter().all(|window| table[window.clone()]
            .windows(owner.len())
            .any(|bytes| bytes == owner)),
        "the child's value lacks the owner's label"
    );
    assert!(matches!(
        open(&server, 2, app, &lock).await,
        ServerMessage::Refusal(_)
    ));
    server.stop().await;
}

// Each instance input keeps the label of its own choice, also when two inputs
// receive one instance. A constant address in a link shows the label of its
// list, because the server releases it only if that label is public.
#[tokio::test]
async fn a_child_given_one_instance_twice_labels_each_list_on_its_own() {
    let (_dir, server, mut owner, [near, ..]) = three_spaces().await;
    let leaf = pattern(&mut owner, near, LEAF, 1).await;
    let bindings = [("title", text("one")), ("items", items(&leaf, "one"))];
    let card = instance(&mut owner, near, &leaf, 2, &bindings).await;
    for (n, private, public) in [(10, "a", "b"), (20, "b", "a")] {
        let source = r#"
import {pattern,type Confidential,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Board={items:{title:string}[]};
type Private=Confidential<boolean,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}]>;
const Child = pattern((s:PatternState<{a:InstanceRef<Board>,b:InstanceRef<Board>}>)=>({ [UI]: <div>
    {s.PRIVATE.items.map(row=><p><a href="https://private.example/">{row.title}</a></p>)}
    {s.PUBLIC.items.map(row=><p><a href="https://public.example/">{row.title}</a></p>)}
</div> }));
export const Page = pattern((s:PatternState<{first:Private,one:InstanceRef<Board>,two:InstanceRef<Board>}>)=>({
    [UI]: <div><Child PRIVATE={s.first ? s.one : s.two} PUBLIC={s.one}/></div>
}));
export default Page;
"#
        .replace("PRIVATE", private)
        .replace("PUBLIC", public)
        .replace("OWNER", &did(&id(1)));
        let lock = pattern(&mut owner, near, &source, n).await;
        let bindings = [
            ("first", Value::Bool(true)),
            ("one", Value::Ref(card.1)),
            ("two", Value::Ref(card.1)),
        ];
        let app = instance(&mut owner, near, &lock, n + 1, &bindings).await;
        let ServerMessage::First(first) = open(&server, 1, app, &lock).await else {
            panic!("the owner cannot read the page")
        };
        let table = &first.dictionaries.identifiers;
        assert!(child_shows(table, false, "one"));
        let shows = |url: &str| {
            table
                .windows(url.len())
                .any(|bytes| bytes == url.as_bytes())
        };
        assert!(!shows("https://private.example/"), "{private} is released");
        assert!(shows("https://public.example/"), "{public} is withheld");
    }
    server.stop().await;
}

// A literal property belongs to the page's own template. A condition that
// reads another space decides whether the element appears and adds nothing
// to the property.
#[tokio::test]
async fn a_condition_on_another_space_keeps_literal_component_properties() {
    let (_dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    let card = pattern(&mut owner, middle, CARD, 1).await;
    let title = [("title", text("heading"))];
    let card = instance(&mut owner, middle, &card, 2, &title).await;
    let body = r#"<div>{s.card.title==="heading" && <cf-heading level={2}>{s.card.title}</cf-heading>}</div>"#;
    let lock = pattern(&mut owner, near, &page("{title:string}", body), 3).await;
    let app = instance(
        &mut owner,
        near,
        &lock,
        4,
        &[("card", address(&server, card))],
    )
    .await;
    shows(open(&server, 2, app, &lock).await, "heading");
    server.stop().await;
}

// VIEW-80. A list longer than one array value can hold is unavailable. The
// provider's other members and a direct prefix of the list stay readable.
#[tokio::test]
async fn an_oversized_list_is_unavailable_on_its_own() {
    let (_dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    let body = r#"<div>
        <p>{isUnavailable(s.card.items) ? "gone" : `${s.card.items.length}`}</p>
        <p>{s.card.title}</p>
    </div>"#;
    let contract = "{title:string,items:{title:string}[]}";
    let guarded = pattern(&mut owner, near, &page(contract, body), 1).await;
    let body = r#"<p>{s.card.items.slice(0,1).at(0)?.title ?? "none"}</p>"#;
    let prefix = pattern(&mut owner, near, &page(contract, body), 2).await;
    let mut pages = vec![];
    for (n, space) in (10..).step_by(10).zip([near, middle]) {
        let leaf = pattern(&mut owner, space, LEAF, n).await;
        let Value::Array(one) = items(&leaf, "row") else {
            unreachable!()
        };
        let rows = Value::Array(vec![one[0].clone(); 4097]);
        let bindings = [("title", text("row")), ("items", rows)];
        let made = instance(&mut owner, space, &leaf, n + 1, &bindings).await;
        for (n, lock) in (n + 2..).zip([&guarded, &prefix]) {
            let card = if space == near {
                Value::Ref(made.1)
            } else {
                address(&server, made)
            };
            let app = instance(&mut owner, near, lock, n, &[("card", card)]).await;
            pages.push((app, lock));
        }
    }
    for (app, lock) in pages {
        let first = shows(open(&server, 2, app, lock).await, "row");
        let table = [first.rows, first.dictionaries.identifiers].concat();
        let gone = contains_value(&table, text("gone"));
        assert_eq!(gone, std::ptr::eq(lock, &guarded));
    }
    server.stop().await;
}

// VIEW-79, VIEW-80. A row keeps its other fields when one of them failed. A
// list of plain values with a failed element is unavailable as a whole, and so
// is a selection that the failed value could decide.
#[tokio::test]
async fn a_list_from_another_instance_shows_which_part_of_it_failed() {
    let (_dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    let source = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
const first=(text:string):string=>{ if(text==="")throw new Error("empty"); return text.slice(0,1); };
export const Page=pattern((s:PatternState<{items:{title:string}[]}>)=>({
    items:s.items.map(r=>({title:r.title,first:first(r.title)})),
    marks:s.items.map(r=>first(r.title))
}));
"#;
    let contract = "{items:{title:string,first:string}[],marks:string[]}";
    let mut wrong = vec![];
    let mut n = 1;
    let mut next = || {
        n += 1;
        n
    };
    let mut cards = vec![];
    for space in [near, middle] {
        let leaf = pattern(&mut owner, space, source, next()).await;
        let title = |title: &str| {
            let Value::Array(one) = items(&leaf, title) else {
                unreachable!()
            };
            one[0].clone()
        };
        let rows = Value::Array(vec![title("fig"), title("")]);
        let made = instance(&mut owner, space, &leaf, next(), &[("items", rows)]).await;
        cards.push(if space == near {
            Value::Ref(made.1)
        } else {
            address(&server, made)
        });
    }
    for (body, shown) in [
        (
            r#"<p>{isUnavailable(s.card.marks) ? "failed" : "ok"}</p>"#,
            "failed",
        ),
        (
            r#"<p>{isUnavailable(s.card.marks.slice(0,2)) ? "failed" : "ok"}</p>"#,
            "failed",
        ),
        (r#"<p>{`${s.card.items.length} rows`}</p>"#, "2 rows"),
        (
            r#"<div>{s.card.items.map(r=><p>{isUnavailable(r.first) ? "no first" : r.first}</p>)}</div>"#,
            "no first",
        ),
        (
            r#"<div>{s.card.items.slice(0,2).map(r=><p>{isUnavailable(r.first) ? "no first" : r.first}</p>)}</div>"#,
            "no first",
        ),
        (
            r#"<p>{isUnavailable(s.card.items.filter(r=>r.first==="f").slice(0,2)) ? "undecided" : "ok"}</p>"#,
            "undecided",
        ),
        (
            r#"<p>{`${s.card.items.filter(r=>r.title==="fig").slice(0,2).length} match`}</p>"#,
            "1 match",
        ),
    ] {
        let lock = pattern(&mut owner, near, &page(contract, body), next()).await;
        for card in &cards {
            let inputs = [("card", card.clone())];
            let app = instance(&mut owner, near, &lock, next(), &inputs).await;
            let ServerMessage::First(first) = open(&server, 1, app, &lock).await else {
                wrong.push((body, "refused"));
                continue;
            };
            let table = [first.rows, first.dictionaries.identifiers].concat();
            if !contains_value(&table, text(shown)) {
                wrong.push((body, shown));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// VIEW-80. A list that a pattern makes from a failed list, or orders by a
// failed row, fails for the same reason. The rest of its page stays.
#[tokio::test]
async fn a_list_made_from_a_failed_one_fails_alone() {
    let (_dir, server, mut owner, [near, ..]) = three_spaces().await;
    let source = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
const first=(text:string):string=>{ if(text==="")throw new Error("empty"); return text.slice(0,1); };
export const Page=pattern((s:PatternState<{items:{title:string}[]}>)=>({
    marks:s.items.map(r=>first(r.title))
}));
"#;
    let between = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
const sized=(title:string):{title:string;size:number}=>{
    if(title==="")throw new Error("empty");
    return {title,size:title.length};
};
export const Page=pattern((s:PatternState<{card:InstanceRef<{marks:string[]}>;items:{title:string}[]}>)=>({
    name:"named",
    again:s.card.marks.map(mark=>({mark})),
    top:s.items.map(r=>sized(r.title)).toSorted((a,b)=>a.size-b.size).slice(0,3)
}));
"#;
    let contract = "{name:string,again:{mark:string}[],top:{title:string,size:number}[]}";
    let leaf = pattern(&mut owner, near, source, 1).await;
    let middle = pattern(&mut owner, near, between, 2).await;
    let mut n = 2;
    let mut next = || {
        n += 1;
        n
    };
    let rows = |lock: &PlanLock, titles: [&str; 2]| {
        let one = |title| {
            let Value::Array(one) = items(lock, title) else {
                unreachable!()
            };
            one[0].clone()
        };
        Value::Array(titles.map(one).to_vec())
    };
    let mut wrong = vec![];
    for (titles, failed) in [(["fig", "plum"], false), (["fig", ""], true)] {
        let list = [("items", rows(&leaf, titles))];
        let card = instance(&mut owner, near, &leaf, next(), &list).await;
        let inputs = [
            ("card", Value::Ref(card.1)),
            ("items", rows(&middle, titles)),
        ];
        let made = instance(&mut owner, near, &middle, next(), &inputs).await;
        for list in ["again", "top"] {
            let guarded = format!(
                r#"<p>{{`${{s.card.name}} ${{isUnavailable(s.card.{list}) ? "gone" : "there"}}`}}</p>"#
            );
            let bare = format!(
                r#"<div><p>{{`${{s.card.name}} page`}}</p><p>{{s.card.{list}.length}}</p></div>"#
            );
            let answer = if failed { "named gone" } else { "named there" };
            for (body, shown) in [(guarded, answer), (bare, "named page")] {
                let page = pattern(&mut owner, near, &page(contract, &body), next()).await;
                let inputs = [("card", Value::Ref(made.1))];
                let app = instance(&mut owner, near, &page, next(), &inputs).await;
                let ServerMessage::First(first) = open(&server, 1, app, &page).await else {
                    wrong.push((body, "refused"));
                    continue;
                };
                let table = [first.rows, first.dictionaries.identifiers].concat();
                if !contains_value(&table, text(shown)) {
                    wrong.push((body, shown));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// VIEW-84. A handler does not run on with a value of which one part failed.
#[tokio::test]
async fn a_handler_stops_at_a_failed_part_of_another_instance() {
    let (_dir, server, mut owner, [near, ..]) = three_spaces().await;
    let source = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
const good=(text:string):boolean=>{ if(text==="")throw new Error("empty"); return text!=="new"; };
export const Page=pattern((s:PatternState<{title:string,text:string}>)=>({
    title:s.title,
    row:{title:s.title,phase:good(s.text)?"sent" as const:"draft" as const,paid:good(s.text),note:good(s.text)?"late":undefined},
    rows:[{title:s.title,phase:good(s.text)?"sent" as const:"draft" as const}]
}));
"#;
    let consumer = r#"
import {handler,pattern,type Default,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Row={title:string;phase:"draft"|"sent";paid:boolean;note?:string};
type Card={title:string;row:Row;rows:{title:string;phase:"draft"|"sent"}[]};
type State={cards:{card:InstanceRef<Card>}[];log:Default<string,"none">};
const phase=handler<{},State>((_,s)=>{for(const c of s.cards)if(c.card.row.phase!=="draft")s.log="phase";});
const paid=handler<{},State>((_,s)=>{for(const c of s.cards)if(c.card.row.paid===false)s.log="paid";});
const note=handler<{},State>((_,s)=>{for(const c of s.cards)if(c.card.row.note!==undefined)s.log="note";});
const list=handler<{},State>((_,s)=>{for(const c of s.cards)for(const r of c.card.rows)if(r.phase!=="draft")s.log="list";});
const title=handler<{},State>((_,s)=>{for(const c of s.cards)s.log=c.card.title;});
export const Page=pattern((s:PatternState<State>)=>({
    phase:phase(s),paid:paid(s),note:note(s),list:list(s),title:title(s),
    [UI]:<p>{s.log}</p>
}));
"#;
    let page = pattern(&mut owner, near, consumer, 1).await;
    let mut n = 1;
    let mut next = || {
        n += 1;
        n
    };
    let mut wrong = vec![];
    let leaf = pattern(&mut owner, near, source, next()).await;
    let relation = page.relations.active["entry#Page.cards"];
    let field = page.fields[&relation].active["card"];
    for content in ["new", "old", ""] {
        let inputs = [("title", text("fig")), ("text", text(content))];
        let made = instance(&mut owner, near, &leaf, next(), &inputs).await;
        let card = Value::Record([(field, Value::Ref(made.1))].into());
        let cards = Value::Array(vec![Some(card)]);
        let app = instance(&mut owner, near, &page, next(), &[("cards", cards)]).await;
        let mut writer = watch(&server, 1, app, &page, "none").await;
        for name in ["phase", "paid", "note", "list", "title"] {
            let event = unit_event(&mut writer, app, name, next()).await;
            let reply = invoke(&mut writer, event).await;
            let ran = matches!(reply.outcomes[0].kind, Outcome::Committed { .. });
            if ran != (!content.is_empty() || name == "title") {
                wrong.push((content, name, ran));
            }
        }
        shows(open(&server, 1, app, &page).await, "fig");
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    server.stop().await;
}

// VIEW-83. A reader who may not read what decided a value learns nothing from
// whether the page opens.
#[tokio::test]
async fn a_refused_value_does_not_tell_what_led_to_it() {
    let (_dir, server, mut owner, [near, middle, far]) = three_spaces().await;
    let between = r#"
import {myRole,pattern,type Confidential,type InstanceRef,type PatternState,type Principal,type UserRole} from "@commonfabric/pattern-language";
type State={team:Principal[];secret:Confidential<boolean,readonly [UserRole<"team">]>;card:InstanceRef<{title:string}>};
export const Page=pattern((s:PatternState<State>)=>({
    shown:s.secret?(myRole(s.card)==="owner"?"mine":"other"):"plain"
}));
"#;
    let consumer = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page=pattern((s:PatternState<{card:InstanceRef<{shown:string}>}>)=>({
    [UI]:<div><b>open</b><p>{s.card.shown}</p></div>
}));
"#;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    // The second person may open every space except the one of this card.
    commit(&mut owner, far, 230, SpaceVerb::Revoke(person(2))).await;
    let lock = pattern(&mut owner, far, CARD, next()).await;
    let card = instance(&mut owner, far, &lock, next(), &[("title", text("far"))]).await;
    let card = address(&server, card);
    let page = pattern(&mut owner, near, consumer, next()).await;
    let mut wrong = vec![];
    for space in [near, middle] {
        let lock = pattern(&mut owner, space, between, next()).await;
        let mut answers = vec![];
        for secret in [true, false] {
            let inputs = [
                ("team", team(1)),
                ("secret", Value::Bool(secret)),
                ("card", card.clone()),
            ];
            let made = instance(&mut owner, space, &lock, next(), &inputs).await;
            let card = if space == near {
                Value::Ref(made.1)
            } else {
                address(&server, made)
            };
            let app = instance(&mut owner, near, &page, next(), &[("card", card)]).await;
            let shown = if secret { "mine" } else { "plain" };
            let ServerMessage::First(first) = open(&server, 1, app, &page).await else {
                panic!("The owner may read all of it")
            };
            let table = [first.rows, first.dictionaries.identifiers].concat();
            assert!(contains_value(&table, text(shown)));
            answers.push(match open(&server, 2, app, &page).await {
                ServerMessage::Refusal(refusal) => format!("{:?}", refusal.reason),
                ServerMessage::First(_) => "opened".into(),
                other => panic!("{other:?}"),
            });
        }
        if answers[0] != answers[1] {
            wrong.push((space == near, answers));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// VIEW-79. A comparison with the role of a viewer who has none gives no answer.
// The rest of the page stays, and `isRefused` shows something in its place.
#[tokio::test]
async fn a_comparison_with_a_refused_role_shows_nothing() {
    let (_dir, server, mut owner, [near, _, far]) = three_spaces().await;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    // The second person may open the page, and not the card that it names.
    commit(&mut owner, far, 230, SpaceVerb::Revoke(person(2))).await;
    let lock = pattern(&mut owner, far, CARD, next()).await;
    let card = instance(&mut owner, far, &lock, next(), &[("title", text("Tea"))]).await;
    let card = address(&server, card);
    let mut wrong = vec![];
    // Each expression with what it shows to the owner and to the second person.
    for (body, expected) in [
        (
            r#"myRole(s.card)==="owner" ? "yes" : "no""#,
            ["yes", "nothing"],
        ),
        (
            r#"myRole(s.card)!=="owner" ? "yes" : "no""#,
            ["no", "nothing"],
        ),
        (
            r#"isRefused(myRole(s.card)) || myRole(s.card)==="sender" ? "yes" : "no""#,
            ["no", "yes"],
        ),
        // A role is shown as its number. This proves that the page opens.
        ("myRole(s.card)", ["nothing", "nothing"]),
    ] {
        let page = r#"
import {isRefused,myRole,pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page=pattern((s:PatternState<{card:InstanceRef<{title:string}>;note:string}>)=>({
    [UI]:<div><p>{BODY}</p><i>{s.note}</i></div>
}));
"#
        .replace("BODY", body);
        let page = pattern(&mut owner, near, &page, next()).await;
        let inputs = [("card", card.clone()), ("note", text("here"))];
        let app = instance(&mut owner, near, &page, next(), &inputs).await;
        let mut found = vec![];
        for reader in [1, 2] {
            found.push(match open(&server, reader, app, &page).await {
                ServerMessage::First(first) => {
                    let table = [first.rows, first.dictionaries.identifiers].concat();
                    assert!(contains_value(&table, text("here")), "{body}");
                    ["yes", "no"]
                        .into_iter()
                        .find(|shown| contains_value(&table, text(shown)))
                        .unwrap_or("nothing")
                }
                _ => "refused",
            });
        }
        if found != expected {
            wrong.push((body, found));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

#[tokio::test]
async fn query_results_follow_both_declarations_through_a_spread() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let other = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let source = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({
    detail:(q:{prefix:string})=>q.prefix+s.title
}));
"#;
    let wrapper = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Card={detail:(q:{prefix:string})=>string};
export const Page=pattern(({page}:PatternState<{page:InstanceRef<Card>}>)=>({
    ...page,
    local:(q:{prefix:string})=>q.prefix+" here"
}));
"#;
    let consumer = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Card = {detail:(q:{prefix:string})=>string;local:(q:{prefix:string})=>string};
export const Page = pattern((s:PatternState<{card:InstanceRef<Card>}>)=>({
    [UI]: <p>{s.card.detail({prefix:"first "})+s.card.local({prefix:" second"})}</p>
}));
"#;
    let board = pattern(&mut owner, other, source, 1).await;
    let leaf = instance(&mut owner, other, &board, 2, &[("title", text("A"))]).await;
    let middle = pattern(&mut owner, other, wrapper, 3).await;
    let page = instance(
        &mut owner,
        other,
        &middle,
        4,
        &[("page", Value::Ref(leaf.1))],
    )
    .await;
    let remote = pattern(&mut owner, target, consumer, 5).await;
    let address = text(&format!(
        "cf://{}/{}/cfrow1:{}",
        server.addr,
        did(&other.0),
        hex::encode(page.1)
    ));
    let app = instance(&mut owner, target, &remote, 6, &[("card", address)]).await;
    let local = pattern(&mut owner, other, consumer, 7).await;
    let same = instance(
        &mut owner,
        other,
        &local,
        8,
        &[("card", Value::Ref(page.1))],
    )
    .await;
    let mut reader = watch(&server, 1, app, &remote, "first A second here").await;
    let mut neighbor = watch(&server, 1, same, &local, "first A second here").await;
    bind_title(&mut owner, other, leaf.1, &board, 9, text("B")).await;
    assert_value(
        &direct_delta(&mut reader).await,
        text("first B second here"),
    );
    assert_value(
        &direct_delta(&mut neighbor).await,
        text("first B second here"),
    );
    server.stop().await;
}

// Each listed instance keeps its own answer when one has a list that is too
// large. None of them has the optional member.
#[tokio::test]
async fn each_listed_instance_keeps_its_own_missing_and_unavailable_members() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let source = r#"
import {pattern,isUnavailable,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Card={title:string;items:{title:string}[];note?:string};
export const Page=pattern((s:PatternState<{entries:{card:InstanceRef<Card>}[]}>)=>({
    [UI]:<div>{s.entries.map(e=><p>{
        `${e.card.title} ${isUnavailable(e.card.items) ? "gone" : e.card.items.length} ${e.card.note ?? "none"}`
    }</p>)}</div>
}));
"#;
    let list = pattern(&mut owner, space, source, 1).await;
    let relation = list.relations.active["entry#Page.entries"];
    let field = list.fields[&relation].active["card"];
    let mut entries = vec![];
    for (n, title, rows) in [(10, "small", 1), (20, "large", 4097)] {
        let leaf = pattern(&mut owner, space, LEAF, n).await;
        let Value::Array(one) = items(&leaf, title) else {
            unreachable!()
        };
        let rows = Value::Array(vec![one[0].clone(); rows]);
        let bindings = [("title", text(title)), ("items", rows)];
        let made = instance(&mut owner, space, &leaf, n + 1, &bindings).await;
        entries.push(Some(Value::Record([(field, Value::Ref(made.1))].into())));
    }
    let bindings = [("entries", Value::Array(entries))];
    let app = instance(&mut owner, space, &list, 40, &bindings).await;
    let first = shows(open(&server, 1, app, &list).await, "small 1 none");
    let table = [first.rows, first.dictionaries.identifiers].concat();
    assert!(contains_value(&table, text("large gone none")));
    server.stop().await;
}

const WRAPPER: &str = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
export const Page=pattern(({page}:PatternState<{page:InstanceRef<{title:string}>}>)=>({...page}));
"#;

#[tokio::test]
async fn a_skipping_list_shows_the_members_its_spreads_inherit() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let source = r#"
import {pattern,listWithSkip,type AllowListingSkip,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Entry={card:InstanceRef<{title:string}>};
export const Page=pattern((s:PatternState<{entries:AllowListingSkip<Entry[]>}>)=>({
    [UI]:<div>{listWithSkip(s.entries).map(e=><p>{e.card.title}</p>)}</div>
}));
"#;
    let list = pattern(&mut owner, space, source, 1).await;
    let relation = list.relations.active["entry#Page.entries"];
    let field = list.fields[&relation].active["card"];
    let card = pattern(&mut owner, space, CARD, 2).await;
    let wrapper = pattern(&mut owner, space, WRAPPER, 3).await;
    let mut entries = vec![];
    for (n, title) in [(10, "first"), (20, "second")] {
        let leaf = instance(&mut owner, space, &card, n, &[("title", text(title))]).await;
        let page = [("page", Value::Ref(leaf.1))];
        let spread = instance(&mut owner, space, &wrapper, n + 1, &page).await;
        entries.push(Some(Value::Record([(field, Value::Ref(spread.1))].into())));
    }
    let bindings = [("entries", Value::Array(entries))];
    let app = instance(&mut owner, space, &list, 30, &bindings).await;
    let first = shows(open(&server, 1, app, &list).await, "first");
    let table = [first.rows, first.dictionaries.identifiers].concat();
    assert!(contains_value(&table, text("second")));
    server.stop().await;
}

// An open page follows each instance that passes its values on, also one in the
// middle of a chain. One page stores the reference to the chain, and the other
// looks it up in the root of the person's home. Both have a reference in a list,
// because the engine follows a page that has references only in its inputs by
// itself. Everything is in the home, so no other space has to follow.
#[tokio::test]
async fn a_page_follows_every_instance_that_passes_its_values_on() {
    const ROOT: &str = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
export const Page=pattern((s:PatternState<{page:InstanceRef<{title:string}>}>)=>({page:s.page}));
"#;
    const LIST: &str = r#"
import {pattern,UI,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Titled=InstanceRef<{title:string}>;
export const Page=pattern((s:PatternState<{entries:{page:Titled}[]}>)=>({
    [UI]:<div>{s.entries.map(e=><p>{e.page.title}</p>)}</div>
}));
"#;
    const FINDER: &str = r#"
import {pattern,UI,type InstanceRef,type PatternState,type Wish} from "@commonfabric/pattern-language";
type Titled=InstanceRef<{title:string}>;
export const Page=pattern((s:PatternState<{entries:{page:Titled}[];page?:Wish<Titled,"home","page">}>)=>({
    [UI]:<div><p>{s.page===undefined ? "nothing" : s.page.title}</p>{s.entries.map(e=><p>{e.page.title}</p>)}</div>
}));
"#;
    let entries = |lock: &PlanLock, to: Space| {
        let relation = lock.relations.active["entry#Page.entries"];
        let field = lock.fields[&relation].active["page"];
        let entry = Value::Record([(field, Value::Ref(to.1))].into());
        [("entries", Value::Array(vec![Some(entry)]))]
    };
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let mut home = genesis(1, 1, 7);
    home.genesis.root = Some(commonfabric_core_ir::plan::LineageId([42; 32]));
    home.genesis.sign(&key(1)).unwrap();
    let space = (id(1), create(&mut owner, &home).await);
    let card = save_as(&mut owner, space, CARD, 1, false).await;
    let wrapper = pattern(&mut owner, space, WRAPPER, 2).await;
    let list = pattern(&mut owner, space, LIST, 3).await;
    let mut cards = vec![];
    // `designate` sends its event as number 5.
    for (n, title) in [(4, "first"), (6, "second"), (18, "third")] {
        cards.push(instance(&mut owner, space, &card, n, &[("title", text(title))]).await);
    }
    // The first of these is the one next to the card.
    let mut chain = vec![cards[0]];
    for n in 7..10 {
        let page = [("page", Value::Ref(chain.last().unwrap().1))];
        chain.push(instance(&mut owner, space, &wrapper, n, &page).await);
    }
    let stored = entries(&list, chain[3]);
    let stores = instance(&mut owner, space, &list, 10, &stored).await;
    let page = [("page", Value::Ref(chain[3].1))];
    let root = save_as(&mut owner, space, ROOT, 13, true).await;
    let root = instance(&mut owner, space, &root, 14, &page).await;
    designate(&mut owner, root).await;
    let finder = pattern(&mut owner, space, FINDER, 15).await;
    let other = [("title", text("other"))];
    let other = instance(&mut owner, space, &card, 17, &other).await;
    let other = entries(&finder, other);
    let finds = instance(&mut owner, space, &finder, 16, &other).await;
    let mut tabs = [
        watch(&server, 1, stores, &list, "first").await,
        watch(&server, 1, finds, &finder, "first").await,
    ];
    let input = wrapper.exports.active["input:entry#Page.page"];
    for (n, link, next, title) in [(11, 1, 1, "second"), (12, 2, 2, "third")] {
        let next = Value::Ref(cards[next].1);
        bind_input(&mut owner, space, chain[link].1, input, n, next).await;
        for tab in &mut tabs {
            updates(tab, title).await;
        }
    }
    server.stop().await;
}

// The provider's declared label covers its list whether or not the list is
// within the size limit. A reader outside the label sees the same for both.
#[tokio::test]
async fn a_list_keeps_its_providers_declared_label() {
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let body = r#"<p>{isUnavailable(s.card.items) ? "gone" : `${s.card.items.length} rows`}</p>"#;
    let direct = pattern(
        &mut owner,
        space,
        &page("{items:{title:string}[]}", body),
        1,
    )
    .await;
    let listed = r#"
import {pattern,isUnavailable,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Entry={card:InstanceRef<{items:{title:string}[]}>};
export const Page=pattern((s:PatternState<{entries:Entry[]}>)=>({
    [UI]:<div>{s.entries.map(e=><p>{
        isUnavailable(e.card.items) ? "gone" : `${e.card.items.length} rows`
    }</p>)}</div>
}));
"#;
    let listed = pattern(&mut owner, space, listed, 2).await;
    let source = r#"
import {pattern,type PatternState,type Confidential} from "@commonfabric/pattern-language";
type Item={title:string};
type Team=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Out={items:Confidential<Item[],Team>};
export const Page=pattern<{items:Item[]},Out>(s=>({items:s.items.filter(r=>r.title==="row")}));
"#
    .replace("OWNER", &did(&id(1)));
    let leaf = pattern(&mut owner, space, &source, 3).await;
    let relation = listed.relations.active["entry#Page.entries"];
    let field = listed.fields[&relation].active["card"];
    for (n, rows, shown) in [(10, 1, "1 rows"), (20, 4097, "gone")] {
        let Value::Array(one) = items(&leaf, "row") else {
            unreachable!()
        };
        let rows = Value::Array(vec![one[0].clone(); rows]);
        let made = instance(&mut owner, space, &leaf, n, &[("items", rows)]).await;
        let card = Value::Ref(made.1);
        let entry = Value::Record([(field, card.clone())].into());
        let entries = [("entries", Value::Array(vec![Some(entry)]))];
        let pages = [
            (
                instance(&mut owner, space, &direct, n + 1, &[("card", card)]).await,
                &direct,
            ),
            (
                instance(&mut owner, space, &listed, n + 2, &entries).await,
                &listed,
            ),
        ];
        for (app, lock) in pages {
            shows(open(&server, 1, app, lock).await, shown);
            shows(open(&server, 2, app, lock).await, "gone");
        }
    }
    server.stop().await;
}

const MACHINES: &str = r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({
    room:{machines:[{load:7,name:s.title,number:1}]},
    [UI]: <p>{s.title}</p>
}));
"#;

pub(super) async fn upgrade(
    owner: &mut Socket,
    target: Space,
    source: &str,
    lock: &PlanLock,
    n: u8,
    revision: u64,
) -> SaveResult {
    upgrade_on(owner, target, source, lock, n, revision, None).await
}

/// Saves a source again on a branch or in the space.
pub(super) async fn upgrade_on(
    owner: &mut Socket,
    target: Space,
    source: &str,
    lock: &PlanLock,
    n: u8,
    revision: u64,
    branch: Option<u64>,
) -> SaveResult {
    let condition = Condition::ExpectedRevision(revision);
    let options = Options {
        branch,
        ..options(n, condition)
    };
    save_next(owner, target, source, lock, options).await.0
}

/// Saves the second version and retires names that it does not use.
pub(super) async fn retiring(
    owner: &mut Socket,
    target: Space,
    source: &str,
    lock: &PlanLock,
    nonce: u8,
) -> SaveResult {
    let mut edits = vec![];
    loop {
        let options = Options {
            edits: edits.clone(),
            ..options(nonce, Condition::ExpectedRevision(1))
        };
        let (saved, _) = save_next(owner, target, source, lock, options).await;
        let Some((section, names)) = super::created_upgrades::missing_names(&saved) else {
            return saved;
        };
        edits.extend(names.into_iter().map(|name| LockEdit {
            section: section.clone(),
            rename_to: None,
            name,
        }));
    }
}

/// Saves a pattern's second version and its third. One save cannot remove a field
/// of a list that has rows and add another one with a default.
async fn save_two(owner: &mut Socket, target: Space, sources: [&str; 2], lock: &PlanLock) {
    let removed = accepted(upgrade(owner, target, sources[0], lock, 30, 1).await);
    accepted(upgrade(owner, target, sources[1], &removed, 31, 2).await);
}

/// Saves the next version of a pattern, with the changes to its lock that `options` confirm.
pub(super) async fn save_next(
    owner: &mut Socket,
    target: Space,
    source: &str,
    lock: &PlanLock,
    options: Options,
) -> (SaveResult, Options) {
    let bundle = SourceBundle {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: Some(lock.to_json().unwrap().into_bytes()),
    };
    let save = SourceMessage::SavePattern {
        request_id: 4,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle,
    };
    save_message(owner, save, options).await
}

async fn call_connect(server: &Server, dir: &Path, space: Space, app: Space, card: Space) {
    let reply = connect_reply(server, dir, space, app, card).await.unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
}

/// What the first person gets who passes an instance to a page's `connect`.
async fn connect_reply(
    server: &Server,
    dir: &Path,
    space: Space,
    app: Space,
    card: Space,
) -> Result<serde_json::Value, String> {
    use commonfabric_core_client::{Entity, at, parse_lenient};
    let base = parse_lenient(&format!("cf://{}/{}", server.addr, did(&card.0)), None).unwrap();
    let named = at(&base, Entity::Row(card.1), vec![]).unwrap();
    let argument = serde_json::json!({"card":named.to_string()});
    // Two instances can connect each other, so the order counts.
    let event = std::array::from_fn(|i| app.1[i] ^ card.1[(i + 1) % 32]);
    verb_reply(server, dir, (space, app.1), "connect", argument, event).await
}

/// Calls a verb of an instance without a page.
async fn call_verb(
    server: &Server,
    dir: &Path,
    target: (Space, [u8; 32]),
    name: &str,
    argument: serde_json::Value,
    event: [u8; 32],
) -> serde_json::Value {
    verb_reply(server, dir, target, name, argument, event)
        .await
        .unwrap()
}

async fn verb_reply(
    server: &Server,
    dir: &Path,
    (space, app): (Space, [u8; 32]),
    name: &str,
    argument: serde_json::Value,
    event: [u8; 32],
) -> Result<serde_json::Value, String> {
    use commonfabric_core_client::{Client, Credentials, Entity, Journal, at, parse_lenient};
    let credentials = Credentials {
        signer: key(1),
        chain: vec![],
        scope: None,
        deployment: Some(key(99).did().clone()),
    };
    let journal = Journal(dir.join("verb-journal"));
    let url = format!("ws://{}", server.addr);
    let mut client = Client::connect(&url, Arc::new(credentials), journal, None)
        .await
        .unwrap();
    let base = format!("cf://{}/{}", server.addr, did(&space.0));
    let base = parse_lenient(&base, None).unwrap();
    let verb = at(&base, Entity::Row(app), vec![name.into()]).unwrap();
    client
        .call(&verb, argument, event, &mut |_| Ok(false))
        .await
        .map_err(|error| format!("{error:?}"))
}

// VIEW-80, VIEW-84. A provider that no longer has what a reader declares is
// not available there, in the same space and in another one. The rest of the page
// stays, with what the provider still gives. No handler that uses the missing value
// runs, and the page recovers.
#[tokio::test]
async fn a_page_stays_when_its_provider_drops_an_export() {
    drops_an_export(Provider::Direct).await;
}

// The same for exports that another instance passes on.
#[tokio::test]
async fn a_page_stays_when_an_instance_behind_its_provider_drops_an_export() {
    drops_an_export(Provider::PassedOn).await;
}

// XSPACE-59. The same for a provider that reads its reader.
#[tokio::test]
async fn a_page_stays_when_a_provider_that_reads_it_drops_an_export() {
    drops_an_export(Provider::ReadsItsReader).await;
}

#[derive(PartialEq)]
enum Provider {
    Direct,
    PassedOn,
    ReadsItsReader,
}

/// Waits until an open page shows a value. A save can end a page that is open
/// in the same space, and its client then opens it again.
async fn follows(server: &Server, live: &mut Socket, app: Space, page: &PlanLock, value: &str) {
    let shown = std::cell::Cell::new(false);
    until(live, |frame, ended| {
        let mut deltas = frame.deltas.iter();
        shown.set(deltas.any(|d| contains_value(&d.delta, text(value))));
        shown.get() || ended > 0
    })
    .await;
    if !shown.get() {
        *live = watch(server, 1, app, page, value).await;
    }
}

// VIEW-84. A rule and a handler do not take a missing value for one that is
// there. Both ask whether an optional value is present, and the provider has it
// with another type.
#[tokio::test]
async fn nothing_runs_on_a_value_that_its_provider_gives_another_type() {
    let (dir, server, mut owner, [near, _, far]) = three_spaces().await;
    let task = r#"
import {handler,pattern,type PatternState} from "@commonfabric/pattern-language";
type State = {title:string;ended?:string};
const end = handler<void,Pick<State,"ended">>((_,s)=>{s.ended="now";});
export const Page = pattern((s:PatternState<State>)=>({name:s.title, ended:s.ended, end:end(s)}));
"#;
    let list = r#"
import {handler,once,pattern,type Default,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Task = {name:string;ended?:string};
type State = {entries:Default<{task:InstanceRef<Task>}[],[]>; saved:Default<{note:string}[],[]>; stamp:Default<number,0>};
const connect = handler<{card:InstanceRef<Task>},Pick<State,"entries">>(({card},s)=>{s.entries.push({task:card});});
const touch = handler<void,Pick<State,"stamp">>((_,s)=>{s.stamp+=1;});
const count = handler<void,State>((_,s)=>{s.stamp=s.entries.filter(e=>e.task.ended!==undefined).length;});
const save = handler<{note:string},Pick<State,"saved">>(({note},s)=>{s.saved.push({note});});
export const Page = pattern((s:PatternState<State>)=>{
    const send = save(s);
    const one = once(send, s.stamp===1 ? {note:"one"} : undefined);
    const two = once(send, s.stamp===2 ? {note:"two"} : undefined);
    return {connect:connect(s), touch:touch(s), count:count(s), send, one:one.pending, two:two.pending,
        entries:s.entries.map(e=>({pending:once(send, e.task.ended!==undefined ? {note:"ended"} : undefined).pending})),
        [UI]:<ul>{s.saved.map(row=><li>{row.note}</li>)}</ul>};
});
"#;
    let tasks = pattern(&mut owner, near, task, 1).await;
    let app = instance(&mut owner, near, &tasks, 2, &[("title", text("Tea"))]).await;
    let mut lists = vec![];
    for (n, space) in [(3, near), (5, far)] {
        let lock = pattern(&mut owner, space, list, n).await;
        let reader = instance(&mut owner, space, &lock, n + 1, &[]).await;
        call_connect(&server, dir.path(), space, reader, app).await;
        lists.push(((space, reader.1), reader, lock));
    }
    let other = task.replace("ended:s.ended,", "ended:7,");
    let updated = upgrade(&mut owner, near, &other, &tasks, 7, 1).await;
    let SaveResult::Accepted { lock, .. } = updated else {
        panic!("{updated:?}")
    };
    let tasks = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let mut event = 10;
    let mut wrong = vec![];
    for (target, reader, lock) in &lists {
        let mut call = async |verb| {
            event += 1;
            let argument = serde_json::json!({});
            call_verb(&server, dir.path(), *target, verb, argument, [event; 32]).await
        };
        let place = if target.0 == near { "near" } else { "far" };
        if call("count").await["status"] == "committed" {
            wrong.push((place, "handler"));
        }
        // Each step shows that the rules have run since the one before it.
        assert_eq!(call("touch").await["status"], "committed");
        drop(watch(&server, 1, *reader, lock, "one").await);
        assert_eq!(call("touch").await["status"], "committed");
        drop(watch(&server, 1, *reader, lock, "two").await);
        let ServerMessage::First(first) = open(&server, 1, *reader, lock).await else {
            panic!("no page")
        };
        let table = [first.rows, first.dictionaries.identifiers].concat();
        if contains_value(&table, text("ended")) {
            wrong.push((place, "rule"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    // The rule runs at the list's next event after the provider fits again and
    // has the value.
    let updated = upgrade(&mut owner, near, task, &tasks, 30, 2).await;
    assert!(
        matches!(updated, SaveResult::Accepted { .. }),
        "{updated:?}"
    );
    let target = (near, app.1);
    let reply = call_verb(
        &server,
        dir.path(),
        target,
        "end",
        serde_json::json!({}),
        [31; 32],
    )
    .await;
    assert_eq!(reply["status"], "committed", "{reply}");
    let (target, reader, lock) = &lists[0];
    let argument = serde_json::json!({});
    let reply = call_verb(&server, dir.path(), *target, "touch", argument, [32; 32]).await;
    assert_eq!(reply["status"], "committed", "{reply}");
    drop(watch(&server, 1, *reader, lock, "ended").await);
    server.stop().await;
}

// VIEW-79 and VIEW-84. A rule and a handler do not take a list that failed for
// one without rows.
#[tokio::test]
async fn nothing_runs_on_a_list_that_failed() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let source = r#"
import {handler,once,pattern,type Default,type PatternState,UI} from "@commonfabric/pattern-language";
type State = {items:{title:string}[]; saved:Default<{note:string}[],[]>; least:Default<number,0>; stamp:Default<number,0>};
const priced = (n:number):number => { if (n===0) throw new Error("zero"); return n; };
const raise = handler<void,Pick<State,"least">>((_,s)=>{s.least=5;});
const touch = handler<void,Pick<State,"stamp">>((_,s)=>{s.stamp+=1;});
const count = handler<void,State>((_,s)=>{s.stamp=s.items.filter(i=>i.title.length>priced(s.least)).length;});
const save = handler<{note:string},Pick<State,"saved">>(({note},s)=>{s.saved.push({note});});
export const Page = pattern((s:PatternState<State>)=>{
    const send = save(s);
    const one = once(send, s.stamp===1 ? {note:"one"} : undefined);
    return {raise:raise(s), touch:touch(s), count:count(s), send, one:one.pending,
        empty:once(send, s.items.filter(i=>i.title.length>priced(s.least)).length===0 ? {note:"empty"} : undefined).pending,
        [UI]:<ul>{s.saved.map(row=><li>{row.note}</li>)}</ul>};
});
"#;
    let lock = pattern(&mut owner, space, source, 1).await;
    let page = instance(
        &mut owner,
        space,
        &lock,
        2,
        &[("items", items(&lock, "Tea"))],
    )
    .await;
    let mut event = 10;
    let mut call = async |verb| {
        event += 1;
        let argument = serde_json::json!({});
        call_verb(
            &server,
            dir.path(),
            (space, page.1),
            verb,
            argument,
            [event; 32],
        )
        .await
    };
    let reply = call("count").await;
    assert_ne!(reply["status"], "committed", "{reply}");
    // The first note shows that the rules have run.
    assert_eq!(call("touch").await["status"], "committed");
    drop(watch(&server, 1, page, &lock, "one").await);
    let ServerMessage::First(first) = open(&server, 1, page, &lock).await else {
        panic!("no page")
    };
    let table = [first.rows, first.dictionaries.identifiers].concat();
    assert!(!contains_value(&table, text("empty")));
    // The same list without rows starts the rule.
    assert_eq!(call("raise").await["status"], "committed");
    drop(watch(&server, 1, page, &lock, "empty").await);
    server.stop().await;
}

// VIEW-79 and VIEW-80. A list that a missing value filters has a reason and no
// rows. Where it is part of what `isUnavailable` replaces, it is not there.
#[tokio::test]
async fn a_page_stays_when_a_dropped_export_filters_a_list() {
    use commonfabric_core_ir::plan::UnavailableReason;
    use commonfabric_core_protocol::payload::{Edit, decode_projection};

    let (dir, server, mut owner, [near, _, far]) = three_spaces().await;
    let topic = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({heading:s.title, name:s.title}));
"#;
    let topics = pattern(&mut owner, near, topic, 1).await;
    let app = instance(&mut owner, near, &topics, 2, &[("title", text("Tea"))]).await;
    let source = r#"
import {handler,isUnavailable,pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Topic = {heading:string;name:string};
type State = {topic?:InstanceRef<Topic>;note:string;items:{title:string}[]};
const connect = handler<{card:InstanceRef<Topic>},Pick<State,"topic">>(({card},s)=>{s.topic=card;});
export const Page = pattern((s:PatternState<State>)=>{
    const heading = s.topic===undefined ? "" : s.topic.heading;
    return {connect:connect(s), [UI]:<div><i>{s.note}</i>
        <b>{isUnavailable(heading) ? "gone" : heading}</b>LIST</div>};
});
"#;
    let list = "<ul>{s.items.filter(i=>i.title===heading).map(i=><li>{i.title}</li>)}</ul>";
    let source = source.replace(
        "LIST",
        &format!("{{isUnavailable(heading) ? null : {list}}}{list}"),
    );
    let mut pages = vec![];
    for (n, space) in [(3, near), (5, far)] {
        let lock = pattern(&mut owner, space, &source, n).await;
        let inputs = [("note", text("here")), ("items", items(&lock, "Tea"))];
        let page = instance(&mut owner, space, &lock, n + 1, &inputs).await;
        call_connect(&server, dir.path(), space, page, app).await;
        let live = watch(&server, 1, page, &lock, "Tea").await;
        pages.push((live, page, lock));
    }
    let without = topic.replace("heading:s.title, ", "");
    let updated = upgrade(&mut owner, near, &without, &topics, 20, 1).await;
    assert!(
        matches!(updated, SaveResult::Accepted { .. }),
        "{updated:?}"
    );
    for (live, page, lock) in &mut pages {
        follows(&server, live, *page, lock, "gone").await;
        let ServerMessage::First(first) = open(&server, 1, *page, lock).await else {
            panic!("no page")
        };
        let reasons: Vec<_> = decode_projection(&first.rows, false)
            .unwrap()
            .into_values()
            .flatten()
            .filter_map(|edit| match edit {
                Edit::Reason(reason) => reason,
                _ => None,
            })
            .collect();
        assert_eq!(reasons, [UnavailableReason::Error]);
        let table = [first.rows, first.dictionaries.identifiers].concat();
        assert!(contains_value(&table, text("here")));
        assert!(!contains_value(&table, text("Tea")));
    }
    server.stop().await;
}

// VIEW-79. A list of another instance that failed there has a reason too.
#[tokio::test]
async fn a_page_stays_when_the_list_of_another_instance_fails() {
    use commonfabric_core_ir::plan::UnavailableReason;
    use commonfabric_core_protocol::payload::{Edit, decode_projection};

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let topic = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
const named = (title:string):string[] => { if (title==="Bad") throw new Error("bad"); return [title]; };
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title, names:named(s.title)}));
"#;
    let source = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Topic = InstanceRef<{title:string;names:string[]}>;
export const Page = pattern((s:PatternState<{card:Topic;note:string}>)=>({
    [UI]:<div><i>{s.note}</i><ul>{s.card.names.map(name=><li>{name}</li>)}</ul></div>
}));
"#;
    let topics = pattern(&mut owner, space, topic, 1).await;
    let lock = pattern(&mut owner, space, source, 2).await;
    for (n, title, expected) in [
        (3, "Tea", vec![]),
        (5, "Bad", vec![UnavailableReason::Error]),
    ] {
        let card = instance(&mut owner, space, &topics, n, &[("title", text(title))]).await;
        let inputs = [("card", Value::Ref(card.1)), ("note", text("here"))];
        let page = instance(&mut owner, space, &lock, n + 1, &inputs).await;
        let ServerMessage::First(first) = open(&server, 1, page, &lock).await else {
            panic!("no page for {title}")
        };
        let edits = decode_projection(&first.rows, false).unwrap();
        let reasons: Vec<_> = edits
            .values()
            .flatten()
            .filter_map(|edit| match edit {
                Edit::Reason(reason) => *reason,
                _ => None,
            })
            .collect();
        assert_eq!(reasons, expected);
        let table = [first.rows, first.dictionaries.identifiers].concat();
        assert!(contains_value(&table, text("here")));
        assert_eq!(contains_value(&table, text("Tea")), title == "Tea");
    }
    server.stop().await;
}

// VIEW-80, DATA-12. That an instance behind a private input lacks an export tells
// where the input leads. The input's reader sees it but cannot make it public, and a
// page looks to everyone else as it did before.
#[tokio::test]
async fn a_dropped_export_behind_a_private_input_stays_private() {
    let note = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title, name:s.title}));
"#;
    let source = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string;name:string}>;
type State = {card?:Card;log:Default<string,"empty">;body:Default<Text,"">};
const connect = handler<{card:Card},Pick<State,"card">>(({card},s)=>{s.card=card;});
const asks = handler<void,State>((_,s)=>{s.log=s.card===undefined ? "none" : isUnavailable(s.card.name) ? "lacks" : "has";});
export const Page = pattern((s:PatternState<State>)=>({
    connect:connect(s), asks:asks(s),
    [UI]:<div>EDITOR<p>{s.log}</p><p>{s.card===undefined ? "none" : isUnavailable(s.card.name) ? "gone" : s.card.name}</p></div>
}));
"#;
    let mut wrong = vec![];
    for (editing, private) in [(false, false), (false, true), (true, false), (true, true)] {
        let (dir, server, mut owner, [near, ..]) = three_spaces().await;
        let writer = SpaceVerb::Grant(person(2), Role::Writer);
        commit(&mut owner, near, 1, writer).await;
        let notes = pattern(&mut owner, near, note, 2).await;
        let card = instance(&mut owner, near, &notes, 3, &[("title", text("first"))]).await;
        let wrapper = pattern(&mut owner, near, &wrapping("{title:string}", private), 4).await;
        let named = [("card", Value::Ref(card.1))];
        let middle = instance(&mut owner, near, &wrapper, 5, &named).await;
        let editor = if editing {
            "<cf-code-editor $value={s.body}/>"
        } else {
            ""
        };
        let page = pattern(&mut owner, near, &source.replace("EDITOR", editor), 6).await;
        // A page with a text editor reads another instance only through an input.
        let bound = [("card", Value::Ref(middle.1))];
        let bound = if editing { &bound[..] } else { &[] };
        let app = instance(&mut owner, near, &page, 7, bound).await;
        if !editing {
            call_connect(&server, dir.path(), near, app, middle).await;
        }
        for dropped in [false, true] {
            if dropped {
                let without = note.replace(", name:s.title", "");
                let updated = upgrade(&mut owner, near, &without, &notes, 8, 1).await;
                assert!(
                    matches!(updated, SaveResult::Accepted { .. }),
                    "{updated:?}"
                );
            }
            let case = (editing, private, dropped);
            for viewer in [1, 2] {
                let (shown, hidden) = if dropped || (private && viewer == 2) {
                    ("gone", "first")
                } else {
                    ("first", "gone")
                };
                let reply = open(&server, viewer, app, &page).await;
                if !matches!(&reply, ServerMessage::First(first)
                    if contains_value(&first.rows, text(shown))
                        && !contains_value(&first.rows, text(hidden)))
                {
                    wrong.push((case, format!("person {viewer}: {reply:?}")));
                }
            }
            let mut socket = server.connect(1).await;
            let event = unit_event(&mut socket, app, "asks", 20 + u8::from(dropped)).await;
            let outcome = &invoke(&mut socket, event).await.outcomes[0].kind;
            let expected = match outcome {
                Outcome::Committed { .. } => !private,
                Outcome::Refused { reason } => private && reason.class() == ReasonClass::Label,
                _ => false,
            };
            if !expected {
                wrong.push((case, format!("asks: {outcome:?}")));
            }
        }
        server.stop().await;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

async fn drops_an_export(kind: Provider) {
    let (dir, server, mut owner, [near, _, far]) = three_spaces().await;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    let provider = r#"
import {handler,isUnavailable,pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Seen = {seen:string};
type State = {title:string;page?:InstanceRef<Seen>};
const connect = handler<{card:InstanceRef<Seen>},Pick<State,"page">>(({card},s)=>{s.page=card;});
export const Page = pattern((s:PatternState<State>)=>({
    connect:connect(s), heading:s.title, name:"kept "+s.title, detail:(q:{prefix:string})=>q.prefix+s.title,
    [UI]: <p>{s.page===undefined || isUnavailable(s.page.seen) ? s.title : s.page.seen}</p>
}));
"#;
    let named = ("{heading:string;name:string}", "s.card.heading");
    let queried = (
        "{name:string;detail:(q:{prefix:string})=>string}",
        r#"s.card.detail({prefix:""})"#,
    );
    let query = "detail:(q:{prefix:string})=>q.prefix+s.title,";
    let mut wrong = vec![];
    for ((contract, value), old, new) in [
        (named, "heading:s.title,", ""),
        (named, "heading:s.title,", "heading:7,"),
        (queried, query, ""),
        (queried, query, "detail:(q:{prefix:string})=>7,"),
    ] {
        let reader = r#"
import {handler,isUnavailable,pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Card = CONTRACT;
type State = {card?:InstanceRef<Card>;note:string};
const connect = handler<{card:InstanceRef<Card>},Pick<State,"card">>(({card},s)=>{s.card=card;});
const take = handler<void,State>((_,s)=>{s.note=s.card===undefined ? "none" : s.card.TAKEN;});
export const Page = pattern((s:PatternState<State>)=>({
    connect:connect(s), take:take(s), seen:s.note, [UI]: <div>
        <p>{s.card===undefined ? "none" : isUnavailable(VALUE) ? "gone" : VALUE}</p><i>{s.note}</i>
        <b>{s.card===undefined ? "none" : VALUE}</b><em>{s.card===undefined ? "" : s.card.name}</em>
    </div>
}));
"#
        .replace("CONTRACT", contract)
        // A handler cannot ask a query.
        .replace("TAKEN", if value == named.1 { "heading" } else { "name" })
        .replace("VALUE", value);
        let mut cards = pattern(&mut owner, near, provider, next()).await;
        let card = instance(&mut owner, near, &cards, next(), &[("title", text("Tea"))]).await;
        // Another instance can pass on what the provider exports.
        let shown = if kind == Provider::PassedOn {
            let wrapper = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern(({page}:PatternState<{page:InstanceRef<{name:string}>}>)=>({...page}));
"#;
            let wrapper = pattern(&mut owner, near, wrapper, next()).await;
            let inputs = [("page", Value::Ref(card.1))];
            instance(&mut owner, near, &wrapper, next(), &inputs).await
        } else {
            card
        };
        let mut pages = vec![];
        for space in [near, far] {
            let page = pattern(&mut owner, space, &reader, next()).await;
            let inputs = [("note", text("here"))];
            let app = instance(&mut owner, space, &page, next(), &inputs).await;
            call_connect(&server, dir.path(), space, app, shown).await;
            pages.push((app, page));
        }
        if kind == Provider::ReadsItsReader {
            call_connect(&server, dir.path(), near, card, pages[0].0).await;
        }
        let mut live = vec![];
        for (app, page) in &pages {
            live.push(watch(&server, 1, *app, page, "Tea").await);
        }
        for (revision, source, present, absent) in [
            (1, provider.replace(old, new), "gone", "Tea"),
            (2, provider.to_owned(), "Tea", "gone"),
        ] {
            let updated = upgrade(&mut owner, near, &source, &cards, next(), revision).await;
            let SaveResult::Accepted { lock, .. } = updated else {
                panic!("{updated:?}")
            };
            cards = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
            // In the other space, a new page can be refused for a moment after
            // a save. The open one tells when the space can read the provider.
            for (live, (app, page)) in live.iter_mut().zip(&pages) {
                follows(&server, live, *app, page, present).await;
            }
            for (app, page) in &pages {
                let place = (new, app.0 == near.0, present);
                let reply = open(&server, 1, *app, page).await;
                let ServerMessage::First(first) = reply else {
                    wrong.push((place, format!("{reply:?}")));
                    continue;
                };
                let table = [first.rows, first.dictionaries.identifiers].concat();
                // What the provider still gives stays too.
                let kept = [("here", true), ("kept Tea", true)];
                for (part, shown) in kept.into_iter().chain([(present, true), (absent, false)]) {
                    if contains_value(&table, text(part)) != shown {
                        wrong.push((place, part.into()));
                    }
                }
                if present == "gone" && value == named.1 {
                    let event = [100 + next(); 32];
                    let space = if app.0 == near.0 { near } else { far };
                    let argument = serde_json::json!({});
                    let target = (space, app.1);
                    let reply = call_verb(&server, dir.path(), target, "take", argument, event);
                    let reply = reply.await;
                    // The person learns what is missing.
                    let missing = r#"The value "heading" of another instance is not available."#;
                    let missing: Vec<u16> = missing.encode_utf16().collect();
                    if reply["status"] != "refused"
                        || reply["class"] != "handler"
                        || reply["detail"] != serde_json::json!({"Handler": missing})
                    {
                        wrong.push((place, reply.to_string()));
                    }
                }
            }
        }
        bind_title(&mut owner, near, card.1, &cards, next(), text("Milk")).await;
        for (live, (app, page)) in live.iter_mut().zip(&pages) {
            follows(&server, live, *app, page, "Milk").await;
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// DATA-34, XSPACE-38. A reader selects the fields it declares by name, at
// every depth, from whatever its provider exports at the time of the read.
#[tokio::test]
async fn a_reader_keeps_its_fields_when_the_provider_adds_and_moves_others() {
    let (dir, server, mut owner, [near, _, far]) = three_spaces().await;
    let machines = pattern(&mut owner, near, MACHINES, 1).await;
    let source = instance(&mut owner, near, &machines, 2, &[("title", text("Bosch"))]).await;
    let contract = "{room:{machines:{number:number,name:string,load:number}[]}}";
    let shown = r#"{s.card.room.machines.map(m=>`${m.number} ${m.name} ${m.load}`).join(", ")}"#;
    let reader = page(contract, &format!("<p>{shown}</p>"));
    let local = pattern(&mut owner, near, &reader, 3).await;
    let bindings = [("card", Value::Ref(source.1))];
    let local_page = instance(&mut owner, near, &local, 4, &bindings).await;
    let remote = pattern(&mut owner, far, &reader, 5).await;
    let bindings = [("card", address(&server, source))];
    let remote_page = instance(&mut owner, far, &remote, 6, &bindings).await;
    // This reader stores the reference in a handler, so no creation binding
    // records its contract.
    let connect = format!(
        r#"
import {{handler,pattern,type InstanceRef,type PatternState,UI}} from "@commonfabric/pattern-language";
type Room = {contract};
type State = {{card?:InstanceRef<Room>}};
const connect = handler<{{card:InstanceRef<Room>}},State>(({{card}},s)=>{{s.card=card;}});
export const Page = pattern((s:PatternState<State>)=>({{
    connect:connect(s), [UI]: <p>{{s.card===undefined ? "none" : {}}}</p>
}}));
"#,
        shown.trim_start_matches('{').trim_end_matches('}')
    );
    let stored = pattern(&mut owner, near, &connect, 7).await;
    let stored_page = instance(&mut owner, near, &stored, 8, &[]).await;
    call_connect(&server, dir.path(), near, stored_page, source).await;
    // The page in the other space stays open throughout. A new one there can be
    // refused for a moment after its provider's save.
    let pages = [(local_page, &local), (stored_page, &stored)];
    for (app, lock) in pages {
        shows(open(&server, 2, app, lock).await, "1 Bosch 7");
    }
    let mut live = watch(&server, 2, remote_page, &remote, "1 Bosch 7").await;

    let wider = MACHINES
        .replace("room:{", "room:{floor:s.title,")
        .replace("{load:7,", "{dryer:true,load:7,maker:s.title,");
    let updated = upgrade(&mut owner, near, &wider, &machines, 20, 1).await;
    assert!(
        matches!(updated, SaveResult::Accepted { .. }),
        "{updated:?}"
    );
    bind_title(&mut owner, near, source.1, &machines, 21, text("Miele")).await;
    updates(&mut live, "1 Miele 7").await;
    for (app, lock) in pages {
        shows(open(&server, 2, app, lock).await, "1 Miele 7");
    }

    // No reader names the added fields, so the provider can take one back.
    let narrower = wider.replace("dryer:true,", "");
    let updated = upgrade(&mut owner, near, &narrower, &machines, 22, 2).await;
    assert!(
        matches!(updated, SaveResult::Accepted { .. }),
        "{updated:?}"
    );
    bind_title(&mut owner, near, source.1, &machines, 23, text("Smeg")).await;
    updates(&mut live, "1 Smeg 7").await;
    for (app, lock) in pages {
        shows(open(&server, 2, app, lock).await, "1 Smeg 7");
    }
    server.stop().await;
}

// DATA-34. A pattern computes an optional field as a value that is present or
// `undefined`. A reader takes it in the same way as a stored one, from a record
// of its own shape and from a wider one. The same holds for a record that can
// be `null`. A caller can also pass an optional field to a query.
#[tokio::test]
async fn a_reader_takes_the_optional_fields_that_its_provider_computes() {
    let wide = r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
type Door = {kind:"key";code?:number}|{kind:"none"};
type Room = {door:Door;last:{by:string;day:number}|null;open?:{breaks:number;hours:number};size?:number};
type State = {title:string};
const door = (title:string):Door => {
    if (title==="") return {kind:"none"};
    return {kind:"key",code: title==="shut" ? undefined : 5};
};
const room = (title:string):Room => ({
    door: door(title),
    last: title==="shut" ? null : {by:title,day:8},
    open: title==="shut" ? undefined : {breaks:1,hours:4},
    size: title==="shut" ? undefined : 9,
});
export const Page = pattern((s:PatternState<State>)=>({
    room:room(s.title),
    find:(q:{text:string;limit?:number})=>({all:true,limit:q.limit ?? 0}),
    [UI]: <p>{s.title}</p>
}));
"#;
    let same = wide.replace("breaks:number;", "").replace("breaks:1,", "");
    let same = same.replace("by:string;", "").replace("by:title,", "");
    let reader = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Door = {kind:"key";code?:number}|{kind:"none"};
type Room = {door:Door;last:{day:number}|null;open?:{hours:number};size?:number};
const shown = (room:Room):string =>
    `${room.door.kind==="key" ? room.door.code ?? 0 : -1} ${room.last===null ? 0 : room.last.day} ${room.open?.hours ?? 0} ${room.size ?? 0}`;
type Card = {room:Room;find:(q:{text:string;limit?:number})=>{limit:number}};
export const Page = pattern((s:PatternState<{card:InstanceRef<Card>}>)=>({
    [UI]: <p>{`${shown(s.card.room)} ${s.card.find({text:"a",limit:3}).limit}`}</p>
}));
"#;
    let (_dir, server, mut owner, [near, _, far]) = three_spaces().await;
    let shop = pattern(&mut owner, near, wide, 1).await;
    let source = instance(&mut owner, near, &shop, 2, &[("title", text("B"))]).await;
    let local = pattern(&mut owner, near, reader, 3).await;
    let bindings = [("card", Value::Ref(source.1))];
    let local_page = instance(&mut owner, near, &local, 4, &bindings).await;
    let remote = pattern(&mut owner, far, reader, 5).await;
    let bindings = [("card", address(&server, source))];
    let remote_page = instance(&mut owner, far, &remote, 6, &bindings).await;
    // The page in the other space stays open throughout. A new one there can be
    // refused for a moment after its provider's save.
    let mut live = watch(&server, 2, remote_page, &remote, "5 8 4 9 3").await;
    for (n, step) in (20..).step_by(3).zip([None, Some(same.as_str())]) {
        if let Some(changed) = step {
            let updated = upgrade(&mut owner, near, changed, &shop, n, 1).await;
            assert!(
                matches!(updated, SaveResult::Accepted { .. }),
                "{updated:?}"
            );
        }
        bind_title(&mut owner, near, source.1, &shop, n + 1, text("shut")).await;
        updates(&mut live, "0 0 0 0 3").await;
        shows(open(&server, 2, local_page, &local).await, "0 0 0 0 3");
        bind_title(&mut owner, near, source.1, &shop, n + 2, text("B")).await;
        updates(&mut live, "5 8 4 9 3").await;
        shows(open(&server, 2, local_page, &local).await, "5 8 4 9 3");
    }
    server.stop().await;
}

// LIFE-12. A provider cannot take away a field that a bound reader declares,
// or put another field of the same type at its position.
#[tokio::test]
async fn an_upgrade_that_removes_a_field_a_bound_reader_declares_is_refused() {
    let (_dir, server, mut owner, [near, ..]) = three_spaces().await;
    let machines = pattern(&mut owner, near, MACHINES, 1).await;
    let source = instance(&mut owner, near, &machines, 2, &[("title", text("Bosch"))]).await;
    let reader = page(
        "{room:{machines:{number:number,name:string,load:number}[]}}",
        "<p>{s.card.room.machines.map(m=>`${m.number} ${m.name} ${m.load}`).join()}</p>",
    );
    let lock = pattern(&mut owner, near, &reader, 3).await;
    let bindings = [("card", Value::Ref(source.1))];
    let app = instance(&mut owner, near, &lock, 4, &bindings).await;
    for (n, record) in (20..).zip([
        "{liters:907,name:s.title,number:1}",
        "{name:s.title,number:1}",
        "{load:\"7\",name:s.title,number:1}",
    ]) {
        let changed = MACHINES.replace("{load:7,name:s.title,number:1}", record);
        let reply = upgrade(&mut owner, near, &changed, &machines, n, 1).await;
        let SaveResult::Rejected { diagnostics } = &reply else {
            panic!("{record}: {reply:?}")
        };
        assert!(
            format!("{diagnostics:?}").contains("ConsumerContractBroken"),
            "{reply:?}"
        );
        shows(open(&server, 2, app, &lock).await, "1 Bosch 7");
    }
    server.stop().await;
}

// A sender may call a verb that admits senders. The addresses of the other
// exports must not tell a sender that they exist.
#[tokio::test]
async fn a_sender_resolves_only_the_verbs_that_admit_senders() {
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let inbox = Inbox::install(&mut owner, space).await;
    let grant = SpaceVerb::Grant(person(3), Role::Sender);
    commit(&mut owner, space, 30, grant).await;
    let mut sender = server.connect(3).await;
    let instance = format!(
        "cf://{}/{}/cfrow1:{}",
        server.addr,
        did(&inbox.app.0),
        hex::encode(inbox.app.1)
    );
    for (name, admitted) in [
        ("deliver", true),
        ("record", false),
        ("summary", false),
        ("missing", false),
    ] {
        let export = format!("{instance}/{name}");
        let resolved = lookup_address(&mut sender, export.clone()).await;
        assert_eq!(
            matches!(resolved, Resolved::Found { .. }),
            admitted,
            "{name}: {resolved:?}"
        );
        let resolved = lookup_address(&mut owner, export).await;
        assert_eq!(
            matches!(resolved, Resolved::Found { .. }),
            name != "missing",
            "{name}: {resolved:?}"
        );
    }
    server.stop().await;
}

#[tokio::test]
async fn a_rule_sends_its_event_after_an_instance_in_a_row_changes() {
    check_rule_over_an_instance_in_a_row(1, false).await;
}

#[tokio::test]
async fn a_rule_sees_a_change_in_another_instance_when_the_branch_merges() {
    check_rule_over_an_instance_in_a_row(1, true).await;
}

#[tokio::test]
async fn a_rule_reads_an_instance_in_a_row_as_a_creator_who_is_not_connected() {
    check_rule_over_an_instance_in_a_row(2, false).await;
}

/// Person 1 creates both instances. `member` makes the changes that cause the
/// event, after the sessions of person 1 have ended.
async fn check_rule_over_an_instance_in_a_row(member: u8, merge: bool) {
    use commonfabric_core_client::{Client, Credentials, Journal, Read, parse_lenient};
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let task = r#"
import {pattern, handler, type PatternState, type PerSpace, type Default} from "@commonfabric/pattern-language";
type State = {done:PerSpace<Default<boolean,false>>};
const finish = handler<void,State>((_,s)=>{s.done=true;});
export const Task = pattern((s:PatternState<State>)=>({done:s.done, finish:finish(s)}));
"#;
    let list = r#"
import {pattern, handler, once, type PatternState, type InstanceRef, type PerSpace, type Default} from "@commonfabric/pattern-language";
type Entry = {piece:InstanceRef<{done:boolean}>};
type State = {entries:Default<Entry[],[]>; saved:Default<{note:string}[],[]>; stamp:PerSpace<Default<number,0>>};
const append = handler<Entry,State>(({piece},s)=>{s.entries.push({piece});});
const touch = handler<void,State>((_,s)=>{s.stamp+=1;});
const save = handler<{note:string},State>(({note},s)=>{s.saved.push({note});});
export const List = pattern((s:PatternState<State>)=>{
    const send = save(s);
    return {append:append(s), touch:touch(s), send, saved:s.saved.map(row=>row.note),
        entries:s.entries.map(row=>({
            pending:once(send, row.piece.done ? {note:"finished"} : undefined).pending}))};
});
"#;
    let installed = pattern(&mut owner, space, task, 1).await;
    let task = instance(&mut owner, space, &installed, 2, &[]).await;
    let installed = pattern(&mut owner, space, list, 3).await;
    let list = instance(&mut owner, space, &installed, 4, &[]).await;
    if member != 1 {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut owner, space, 5, grant).await;
    }
    drop(owner);
    let mut client = Client::connect(
        &format!("ws://{}", server.addr),
        Arc::new(Credentials {
            signer: key(member),
            chain: vec![],
            scope: None,
            deployment: Some(key(99).did().clone()),
        }),
        Journal(dir.path().join("journal")),
        None,
    )
    .await
    .unwrap();
    let base = parse_lenient(&format!("cf://{}/{}", server.addr, did(&space.0)), None).unwrap();
    let at = |app: Space, path: &[&str]| {
        let path = path.iter().map(|&p| p.into()).collect();
        commonfabric_core_client::at(&base, commonfabric_core_client::Entity::Row(app.1), path)
            .unwrap()
    };
    let saved = at(list, &["saved"]);
    let piece = json!({"piece":at(task, &[]).to_string()});
    for (n, (target, verb, args)) in (10..).zip([
        (list, "append", piece),
        (list, "touch", json!({})),
        (task, "finish", json!({})),
    ]) {
        let rows = client.read_typed(&saved, Read::default()).await.unwrap();
        assert!(!contains(&rows, "finished"), "{verb}: {rows:?}");
        if merge && verb == "finish" {
            let mut owner = server.connect(member).await;
            let data = sharded_path(&dir.path().join("directory/data"), space.0);
            let read =
                commonfabric_core_store::binding::ParkedRead::open(data.join("space.sqlite"));
            let at = one(read.unwrap().head().batch.to_le_bytes());
            let fork = invoke(&mut owner, event(space, 20, SpaceVerbId::Branch, at, None)).await;
            let Value::Bytes(id) = result(&fork).clone() else {
                panic!("{fork:?}")
            };
            let branch = u64::from_le_bytes(id.as_slice().try_into().unwrap());
            let press = unit_event(&mut owner, target, verb, 21).await;
            let press = ClientMessage::Event(press).encode_scoped(Some(branch));
            let reply = exchange(&mut owner, press.unwrap()).await;
            let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
            assert_eq!(refused(&reply.outcomes[0].kind), None);
            let before = client.read_typed(&saved, Read::default()).await.unwrap();
            assert!(!contains(&before, "finished"), "{before:?}");
            let merge = event(space, 22, SpaceVerbId::Merge, one(id), None);
            let merged = invoke(&mut owner, merge).await;
            assert_merge(result(&merged), &[None]);
            continue;
        }
        let reply = client
            .call(&at(target, &[verb]), args, [n; 32], &mut |_| Ok(false))
            .await
            .unwrap();
        assert_eq!(reply["status"], "committed", "{verb}: {reply}");
    }
    let mut live = client.follow_handle(&saved, Read::default()).await.unwrap();
    let sent = async {
        loop {
            let next = live.next().await.unwrap();
            if contains(&next, "finished") {
                break;
            }
        }
    };
    timeout(LIMIT, sent).await.expect("the rule sent its event");
}

/// XSPACE-56. A handler reads another instance as the person who sent the
/// event, also when a handler of a third instance asked for it.
#[tokio::test]
async fn a_handler_reads_the_current_members_of_an_instance() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let reader = r#"
import {pattern,handler,type Default,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Board={count:number;items:{title:string}[]};
type State={board:InstanceRef<Board>;count:Default<number,0>;titles:Default<string,"">;first:Default<string,"">};
const copy=handler<{},State>((_,s)=>{s.count=s.board.count;});
const join=handler<{},State>((_,s)=>{
    let titles="";
    for(const item of s.board.items) titles+=item.title;
    s.titles=titles;
});
const start=handler<{},State>((_,s)=>{s.first=s.board.items.slice(0,1).at(0)?.title ?? "none";});
export const Page=pattern((s:PatternState<State>)=>({
    copy:copy(s), join:join(s), start:start(s),
    [UI]:<p>{`${s.count}/${s.titles}/${s.first}`}</p>
}));
"#;
    let caller = r#"
import {pattern,handler,type InstanceRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type State={reader:InstanceRef<{copy:Verb<{}>}>};
const send=handler<{},State>((_,s)=>{s.reader.copy({});});
export const Page=pattern((s:PatternState<State>)=>({send:send(s)}));
"#;
    let lock = pattern(&mut owner, space, COUNTED, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let page = pattern(&mut owner, space, reader, 3).await;
    let inputs = [("board", Value::Ref(board.1))];
    let app = instance(&mut owner, space, &page, 4, &inputs).await;
    let lock = pattern(&mut owner, space, caller, 5).await;
    let inputs = [("reader", Value::Ref(app.1))];
    let sender = instance(&mut owner, space, &lock, 6, &inputs).await;
    for (n, (target, verb, expected)) in (7..).zip([
        (app, "start", "0//none"),
        (board, "add", "0//none"),
        (app, "copy", "1//none"),
        (app, "join", "1/a/none"),
        (app, "start", "1/a/a"),
        (board, "add", "1/a/a"),
        (app, "join", "1/aa/a"),
        (sender, "send", "2/aa/a"),
    ]) {
        invoke_unit(&mut owner, target, verb, n).await;
        shows(open(&server, 1, app, &page).await, expected);
    }
    server.stop().await;
}

/// VIEW-84. Only another person can read the note. A handler runs if it does
/// not get to a read of the note, also if it stores the reference (XSPACE-56).
#[tokio::test]
async fn a_handler_needs_only_the_members_that_it_reads() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let board = r#"
import {pattern,type Confidential,type Default,type PatternState} from "@commonfabric/pattern-language";
type Reader=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"READER"}];
type State={text:Confidential<Default<string,"open">,Reader>;count:Default<number,3>};
type Board={note:Confidential<string,Reader>;count:number};
export const Page=pattern((s:PatternState<State>):Board=>({note:s.text, count:s.count}));
"#
    .replace("READER", &did(&id(2)));
    let reader = r#"
import {pattern,handler,type Default,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Board={note:string;count:number};
type State={board:InstanceRef<Board>;count:Default<number,0>;kept:Default<{board:InstanceRef<Board>}[],[]>};
const touch=handler<{},State>((_,s)=>{s.count+=1;});
const keep=handler<{},State>((_,s)=>{s.kept.push({board:s.board});});
const copy=handler<{},State>((_,s)=>{s.count=s.board.count;});
const either=handler<{},State>((_,s)=>{if(s.count>5) s.count=s.board.note.length; else s.count+=4;});
const check=handler<{},State>((_,s)=>{if(s.board.note==="open") s.count=0;});
export const Page=pattern((s:PatternState<State>)=>({
    touch:touch(s), keep:keep(s), copy:copy(s), either:either(s), check:check(s),
    [UI]:<p>{`${s.count}/${s.kept.length}`}</p>
}));
"#;
    let lock = pattern(&mut owner, space, &board, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let page = pattern(&mut owner, space, reader, 3).await;
    let inputs = [("board", Value::Ref(board.1))];
    let app = instance(&mut owner, space, &page, 4, &inputs).await;
    let steps = [
        ("touch", "1/0"),
        ("keep", "1/1"),
        ("copy", "3/1"),
        ("either", "7/1"),
    ];
    for (n, (verb, expected)) in (5..).zip(steps) {
        invoke_unit(&mut owner, app, verb, n).await;
        shows(open(&server, 1, app, &page).await, expected);
    }
    for (n, verb) in [(9, "either"), (10, "check")] {
        let event = unit_event(&mut owner, app, verb, n).await;
        let reply = invoke(&mut owner, event).await;
        assert_eq!(
            refusal_reason(&reply).class(),
            ReasonClass::NotFound,
            "{verb}"
        );
    }
    shows(open(&server, 1, app, &page).await, "7/1");
    server.stop().await;
}

/// Shows what a handler can do with a value of another space on the same
/// server, whose audience is the members of that space. It can use the value
/// and return it, but not store it where the members of its own space read it.
#[tokio::test]
async fn a_handler_reads_an_instance_of_another_space() {
    let (_dir, server, mut owner, [near, other, _]) = three_spaces().await;
    let reader = r#"
import {pattern,handler,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type State={board:InstanceRef<{count:number}>;count:Default<number,0>};
const read=handler<{},State>((_,s)=>s.board.count);
const copy=handler<{},State>((_,s)=>{s.count=s.board.count;});
export const Page=pattern((s:PatternState<State>)=>({read:read(s), copy:copy(s), count:s.count}));
"#;
    let lock = pattern(&mut owner, other, COUNTED, 1).await;
    let board = instance(&mut owner, other, &lock, 2, &[]).await;
    let lock = pattern(&mut owner, near, reader, 3).await;
    let inputs = [("board", address(&server, board))];
    let app = instance(&mut owner, near, &lock, 4, &inputs).await;
    for (n, count) in [(5, 1f64), (7, 2f64)] {
        invoke_unit(&mut owner, board, "add", n).await;
        let read = unit_event(&mut owner, app, "read", n + 1).await;
        let reply = invoke(&mut owner, read).await;
        assert_eq!(result(&reply), &Value::Number(count.to_bits()));
    }
    let copy = unit_event(&mut owner, app, "copy", 9).await;
    let reply = invoke(&mut owner, copy).await;
    assert_eq!(refusal_reason(&reply).class(), ReasonClass::Label);
    server.stop().await;
}

/// VIEW-90. A handler that `once` calls runs as the creator of its instance.
/// It reads the member although the creator has no session.
#[tokio::test]
async fn a_once_call_reads_a_member_while_its_creator_is_away() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 1, grant).await;
    let copier = r#"
import {pattern,handler,once,type Default,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type State={board:InstanceRef<{count:number}>;asked:Default<{name:string}[],[]>;last:Default<number,0>};
const ask=handler<{},State>((_,s)=>{s.asked.push({name:"fig"});});
const copy=handler<{name:string},State>((_,s)=>{s.last=s.board.count;});
export const Page=pattern((s:PatternState<State>)=>{
    const send=copy(s);
    return {ask:ask(s), send, sent:s.asked.map(row=>({pending:once(send,{name:row.name}).pending})),
        [UI]:<p>{`last ${s.last}`}</p>};
});
"#;
    let lock = pattern(&mut owner, space, COUNTED, 2).await;
    let board = instance(&mut owner, space, &lock, 3, &[]).await;
    let page = pattern(&mut owner, space, copier, 4).await;
    let inputs = [("board", Value::Ref(board.1))];
    let app = instance(&mut owner, space, &page, 5, &inputs).await;
    drop(owner);
    let mut writer = server.connect(2).await;
    for (target, verb, n) in [(board, "add", 6), (board, "add", 7), (app, "ask", 8)] {
        invoke_unit(&mut writer, target, verb, n).await;
    }
    let copied = async {
        while !matches!(open(&server, 2, app, &page).await,
            ServerMessage::First(first) if contains_value(&first.rows, text("last 2")))
        {
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(60), copied)
        .await
        .unwrap();
    server.stop().await;
}

/// A handler that calls a verb of another instance is refused for the reason
/// that the person would get for calling the verb. Only another person can
/// read the note.
#[tokio::test]
async fn a_forwarded_call_is_refused_as_a_direct_call_is() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let board = r#"
import {pattern,type Confidential,type Default,type PatternState} from "@commonfabric/pattern-language";
type Reader=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"READER"}];
type State={text:Confidential<Default<string,"open">,Reader>};
type Board={note:Confidential<string,Reader>};
export const Page=pattern((s:PatternState<State>):Board=>({note:s.text}));
"#
    .replace("READER", &did(&id(2)));
    let reader = r#"
import {pattern,handler,type Default,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type State={board:InstanceRef<{note:string}>;count:Default<number,0>};
const check=handler<{},State>((_,s)=>{if(s.board.note==="open") s.count=1;});
const stop=handler<{},State>((_,s)=>{s.count=2;if(s.count===2) throw new Error("no");});
const touch=handler<{},State>((_,s)=>{s.count+=1;});
export const Page=pattern((s:PatternState<State>)=>({
    check:check(s), stop:stop(s), touch:touch(s), [UI]:<p>{`${s.count}`}</p>
}));
"#;
    let caller = r#"
import {pattern,handler,type InstanceRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type State={reader:InstanceRef<{check:Verb<{}>;stop:Verb<{}>;touch:Verb<{}>}>};
const check=handler<{},State>((_,s)=>{s.reader.check({});});
const stop=handler<{},State>((_,s)=>{s.reader.stop({});});
const touch=handler<{},State>((_,s)=>{s.reader.touch({});});
export const Page=pattern((s:PatternState<State>)=>({check:check(s), stop:stop(s), touch:touch(s)}));
"#;
    let lock = pattern(&mut owner, space, &board, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let page = pattern(&mut owner, space, reader, 3).await;
    let inputs = [("board", Value::Ref(board.1))];
    let app = instance(&mut owner, space, &page, 4, &inputs).await;
    let lock = pattern(&mut owner, space, caller, 5).await;
    let inputs = [("reader", Value::Ref(app.1))];
    let sender = instance(&mut owner, space, &lock, 6, &inputs).await;
    let no = call::Detail::Handler("no".encode_utf16().collect());
    for (n, target, verb, class, detail) in [
        (7, app, "check", ReasonClass::NotFound, None),
        (8, sender, "check", ReasonClass::NotFound, None),
        (9, app, "stop", ReasonClass::Handler, Some(&no)),
        (10, sender, "stop", ReasonClass::Handler, Some(&no)),
    ] {
        let event = unit_event(&mut owner, target, verb, n).await;
        let reply = invoke(&mut owner, event).await;
        let reason = refusal_reason(&reply);
        assert_eq!((reason.class(), reason.detail()), (class, detail), "{n}");
        shows(open(&server, 1, app, &page).await, "0");
    }
    invoke_unit(&mut owner, sender, "touch", 11).await;
    shows(open(&server, 1, app, &page).await, "1");
    server.stop().await;
}

/// CORE-102. Each loop fits on its own. A send and the loop it calls
/// cannot both spend the whole event budget.
#[tokio::test]
async fn a_forwarded_call_spends_only_the_remaining_fuel() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let counter = r#"
import {pattern,handler,type Default,type PatternState,UI} from "@commonfabric/pattern-language";
type State={total:Default<number,0>};
const count=handler<{},State>((_,s)=>{
    let n=0;
    for (let i=0;i<10000;i++) n=n+1;
    s.total=n;
});
export const Page=pattern((s:PatternState<State>)=>({count:count(s),[UI]:<p>{`${s.total}`}</p>}));
"#;
    let caller = r#"
import {pattern,handler,type InstanceRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type State={counter:InstanceRef<{count:Verb<{}>}>};
const count=handler<{},State>((_,s)=>{
    let n=0;
    for (let i=0;i<10000;i++) n=n+1;
    if(n===10000) s.counter.count({});
});
export const Page=pattern((s:PatternState<State>)=>({count:count(s)}));
"#;
    let page = pattern(&mut owner, space, counter, 1).await;
    let app = instance(&mut owner, space, &page, 2, &[]).await;
    let lock = pattern(&mut owner, space, caller, 3).await;
    let sender = instance(
        &mut owner,
        space,
        &lock,
        4,
        &[("counter", Value::Ref(app.1))],
    )
    .await;
    let event = unit_event(&mut owner, sender, "count", 5).await;
    assert_eq!(
        refusal(&invoke(&mut owner, event).await),
        ReasonClass::Budget
    );
    shows(open(&server, 1, app, &page).await, "0");
    invoke_unit(&mut owner, app, "count", 6).await;
    shows(open(&server, 1, app, &page).await, "10000");
    server.stop().await;
}

/// CALL-16. The sender learns of a forwarded call what it would learn of a
/// direct one. Only another person can read the notes.
#[tokio::test]
async fn a_forwarded_call_is_answered_as_a_direct_call_when_its_caller_cannot_read_the_result() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 1, grant).await;
    let mut reader = server.connect(2).await;
    let notes = r#"
import {pattern,handler,type Confidential,type Default,type PatternState,UI} from "@commonfabric/pattern-language";
type Reader=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"READER"}];
type State={
    notes:Default<{text:Confidential<string,Reader>}[],[]>;
    count:Confidential<Default<number,0>,Reader>;
};
const open=handler<{},State>((_,s)=>{s.notes.push({text:"open"});});
const stop=handler<{},State>((_,s)=>{s.notes.push({text:"stop"});});
const check=handler<{},State>((_,s)=>{
    for (const note of s.notes) if (note.text==="stop") throw new Error("no");
});
const mark=handler<{},State>((_,s)=>{
    for (const note of s.notes) if (note.text==="open") s.count=s.count+1;
});
export const Page=pattern((s:PatternState<State>)=>({
    open:open(s), stop:stop(s), check:check(s), mark:mark(s), [UI]:<p>{`${s.count}`}</p>
}));
"#
    .replace("READER", &did(&id(2)));
    let caller = r#"
import {pattern,handler,type InstanceRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type State={notes:InstanceRef<{check:Verb<{}>;mark:Verb<{}>}>};
const check=handler<{},State>((_,s)=>{s.notes.check({});});
const mark=handler<{},State>((_,s)=>{s.notes.mark({});});
export const Page=pattern((s:PatternState<State>)=>({check:check(s), mark:mark(s)}));
"#;
    let page = pattern(&mut owner, space, &notes, 2).await;
    let app = instance(&mut owner, space, &page, 3, &[]).await;
    let lock = pattern(&mut owner, space, caller, 4).await;
    let inputs = [("notes", Value::Ref(app.1))];
    let sender = instance(&mut owner, space, &lock, 5, &inputs).await;
    let mut nonces = 6..;
    for note in ["open", "stop"] {
        invoke_unit(&mut owner, app, note, nonces.next().unwrap()).await;
        if note == "open" {
            for target in [app, sender] {
                let event = unit_event(&mut reader, target, "check", nonces.next().unwrap()).await;
                let reply = invoke(&mut reader, event).await;
                let Outcome::Receipt(receipt) = &reply.replies[0].kind else {
                    panic!("{reply:?}")
                };
                assert!(matches!(receipt.disposition, Disposition::Committed { .. }));
                let observed = receipt.observation.as_ref().unwrap();
                let reader = commonfabric_core_kernel::Atom::User(did(&id(2)));
                assert!(
                    observed.label.confidentiality.contains(&vec![reader]),
                    "{observed:?}"
                );
            }
        }
        for (target, verb) in [
            (app, "check"),
            (sender, "check"),
            (app, "mark"),
            (sender, "mark"),
        ] {
            let event = unit_event(&mut owner, target, verb, nonces.next().unwrap()).await;
            let reply = invoke(&mut owner, event).await;
            let Outcome::Receipt(receipt) = &reply.replies[0].kind else {
                panic!("{note} {verb}: {reply:?}")
            };
            let seen = &receipt.disposition;
            assert_eq!(seen, &Disposition::Undisclosed, "{note} {verb}");
        }
        shows(open(&server, 2, app, &page).await, "0");
    }
    let no = call::Detail::Handler("no".encode_utf16().collect());
    for target in [app, sender] {
        let event = unit_event(&mut reader, target, "check", nonces.next().unwrap()).await;
        let reply = invoke(&mut reader, event).await;
        let reason = refusal_reason(&reply);
        assert_eq!(
            (reason.class(), reason.detail()),
            (ReasonClass::Handler, Some(&no))
        );
    }
    server.stop().await;
}

/// LABEL-93. Only a reviewed score carries what the reader requires.
#[tokio::test]
async fn a_handler_runs_over_a_member_with_the_integrity_that_it_requires() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let board = r#"
import {pattern,handler,type AddIntegrity,type Default,type PatternState,type WriteAuthorizedBy} from "@commonfabric/pattern-language";
type State={score:WriteAuthorizedBy<AddIntegrity<Default<number,3>,"review">,typeof review>};
const review=handler<{},State>((_,s)=>{s.score=5;});
export const Page=pattern((s:PatternState<State>)=>({review:review(s), score:s.score}));
"#;
    let reader = r#"
import {pattern,handler,type Default,type InstanceRef,type PatternState,type RequiresIntegrity,UI} from "@commonfabric/pattern-language";
type State={board:InstanceRef<{score:RequiresIntegrity<number,["review"]>}>;count:Default<number,0>};
const copy=handler<{},State>((_,s)=>{s.count=s.board.score;});
export const Page=pattern((s:PatternState<State>)=>({copy:copy(s), [UI]:<p>{`${s.count}`}</p>}));
"#;
    let caller = r#"
import {pattern,handler,type InstanceRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type State={reader:InstanceRef<{copy:Verb<{}>}>};
const send=handler<{},State>((_,s)=>{s.reader.copy({});});
export const Page=pattern((s:PatternState<State>)=>({send:send(s)}));
"#;
    let lock = pattern(&mut owner, space, board, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let page = pattern(&mut owner, space, reader, 3).await;
    let inputs = [("board", Value::Ref(board.1))];
    let direct = instance(&mut owner, space, &page, 4, &inputs).await;
    let through = instance(&mut owner, space, &page, 5, &inputs).await;
    let lock = pattern(&mut owner, space, caller, 6).await;
    let inputs = [("reader", Value::Ref(through.1))];
    let sender = instance(&mut owner, space, &lock, 7, &inputs).await;
    for (n, app, target, verb) in [(8, direct, direct, "copy"), (9, through, sender, "send")] {
        let event = unit_event(&mut owner, target, verb, n).await;
        let reply = invoke(&mut owner, event).await;
        assert_eq!(
            refusal_reason(&reply).class(),
            ReasonClass::Evidence,
            "{verb}"
        );
        shows(open(&server, 1, app, &page).await, "0");
    }
    invoke_unit(&mut owner, board, "review", 10).await;
    for (n, app, target, verb) in [(11, direct, direct, "copy"), (12, through, sender, "send")] {
        invoke_unit(&mut owner, target, verb, n).await;
        shows(open(&server, 1, app, &page).await, "5");
    }
    server.stop().await;
}

/// LABEL-93. A stored `null` is a value, so it needs the integrity that the
/// reader requires.
#[tokio::test]
async fn a_handler_runs_over_a_stored_null_only_with_the_integrity_that_it_requires() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let board = r#"
import {pattern,handler,type AddIntegrity,type Default,type PatternState,type WriteAuthorizedBy} from "@commonfabric/pattern-language";
type Reviewed<T>=WriteAuthorizedBy<AddIntegrity<T,"review">,typeof review>;
type State={score:Reviewed<Default<number|null,null>>};
const review=handler<{},State>((_,s)=>{s.score=null;});
export const Page=pattern((s:PatternState<State>)=>({review:review(s), score:s.score}));
"#;
    let reader = r#"
import {pattern,handler,type Default,type InstanceRef,type PatternState,type RequiresIntegrity,UI} from "@commonfabric/pattern-language";
type Board={score:RequiresIntegrity<number|null,["review"]>};
type State={board:InstanceRef<Board>;seen:Default<string,"nothing">};
const copy=handler<{},State>((_,s)=>{s.seen=s.board.score===null?"null":"number";});
export const Page=pattern((s:PatternState<State>)=>({copy:copy(s), [UI]:<p>{s.seen}</p>}));
"#;
    let lock = pattern(&mut owner, space, board, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let page = pattern(&mut owner, space, reader, 3).await;
    let inputs = [("board", Value::Ref(board.1))];
    let app = instance(&mut owner, space, &page, 4, &inputs).await;
    let copy = unit_event(&mut owner, app, "copy", 5).await;
    let reply = invoke(&mut owner, copy).await;
    assert_eq!(refusal_reason(&reply).class(), ReasonClass::Evidence);
    shows(open(&server, 1, app, &page).await, "nothing");
    invoke_unit(&mut owner, board, "review", 6).await;
    invoke_unit(&mut owner, app, "copy", 7).await;
    shows(open(&server, 1, app, &page).await, "null");
    server.stop().await;
}

/// XSPACE-56. A failed member stops only the handlers that read it.
#[tokio::test]
async fn a_handler_runs_beside_a_member_that_its_provider_cannot_compute() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let board = r#"
import {pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type State={count:Default<number,3>};
const small=(n:number):number=>{if(n>2) throw new Error("large"); return n;};
export const Page=pattern((s:PatternState<State>)=>({
    count:s.count, small:small(s.count), pair:{good:s.count, bad:small(s.count)}
}));
"#;
    let reader = r#"
import {pattern,handler,type Default,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Board={count:number;small:number;pair:{good:number;bad:number}};
type State={board:InstanceRef<Board>;seen:Default<string,"nothing">};
const count=handler<{},State>((_,s)=>{s.seen=`count ${s.board.count}`;});
const small=handler<{},State>((_,s)=>{s.seen=`small ${s.board.small}`;});
const good=handler<{},State>((_,s)=>{s.seen=`good ${s.board.pair.good}`;});
const bad=handler<{},State>((_,s)=>{s.seen=`bad ${s.board.pair.bad}`;});
export const Page=pattern((s:PatternState<State>)=>({
    count:count(s), small:small(s), good:good(s), bad:bad(s), [UI]:<p>{s.seen}</p>
}));
"#;
    let lock = pattern(&mut owner, space, board, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let page = pattern(&mut owner, space, reader, 3).await;
    let inputs = [("board", Value::Ref(board.1))];
    let app = instance(&mut owner, space, &page, 4, &inputs).await;
    invoke_unit(&mut owner, app, "count", 5).await;
    // A handler does not read a record of which a part failed.
    for (n, verb, member) in [
        (6, "small", "small"),
        (7, "good", "pair"),
        (8, "bad", "pair"),
    ] {
        let event = unit_event(&mut owner, app, verb, n).await;
        let reply = invoke(&mut owner, event).await;
        let reason = refusal_reason(&reply);
        let message = format!(r#"The value "{member}" of another instance is not available."#);
        assert_eq!(reason.class(), ReasonClass::Handler, "{verb}");
        assert_eq!(
            reason.detail(),
            Some(&call::Detail::Handler(message.encode_utf16().collect())),
            "{verb}"
        );
    }
    shows(open(&server, 1, app, &page).await, "count 3");
    server.stop().await;
}

fn refusal_reason(frame: &FrameMessage) -> &call::ReceivedReason {
    match &frame.replies[0].kind {
        Outcome::Rejected { reason } => reason,
        Outcome::Receipt(receipt) => match &receipt.disposition {
            Disposition::Refused { reason } => reason,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

const COUNTED: &str = r#"
import {pattern,handler,type Default,type PatternState} from "@commonfabric/pattern-language";
type State={rows:Default<{title:string}[],[]>};
const add=handler<{},State>((_,s)=>{s.rows.push({title:"a"});});
export const Page=pattern((s:PatternState<State>)=>({
    add:add(s), count:s.rows.length, items:s.rows.map(row=>({title:row.title}))
}));
"#;

/// Declares an input for each kind of content that a caller can bind.
const SHAPES: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Principal,type Vector,UI} from "@commonfabric/pattern-language";
interface Titled { title:string }
type Choice = {kind:"count";n:number} | {kind:"words";words:string};
type State = {
  title:string; detail:{note:string;more?:string}; choice:Choice; place:Vector<"numbers">;
  owner:Principal; tags:string[]; peer?:InstanceRef<Titled>
};
const rename = handler<{},Pick<State,"title">>((_,s)=>{s.title="renamed";});
export const Page = pattern((s:PatternState<State>,{viewer})=>({
  title:s.title, note:s.detail.note, kind:s.choice.kind, tags:s.tags.length, mine:viewer===s.owner, place:s.place,
  peer:s.peer===undefined ? "none" : s.peer.title, rename:rename(s), [UI]:<p>{s.title}</p>
}));
"#;

/// Compiles the saved source again to read the numbers of its types.
pub(super) fn compiled(
    source: &str,
    lock: &PlanLock,
) -> commonfabric_core_ir::plan::ExecutablePlan {
    use commonfabric_core_compiler::{CompileRequest, CompileResponse, compile_in_process};
    let request = CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: Some(lock.clone()),
        lock_mode: commonfabric_core_compiler::LockMode::Update,
        limits: Default::default(),
        edits: Default::default(),
    };
    let result = compile_in_process(&request);
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = result
    else {
        panic!("{result:?}")
    };
    commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes).unwrap()
}

/// Builds a value that a type accepts.
fn sample(
    types: &[commonfabric_core_ir::plan::TypeDef],
    ty: commonfabric_core_ir::plan::TypeId,
) -> Value {
    use commonfabric_core_ir::plan::TypeDef;
    match &types[ty.0 as usize] {
        TypeDef::String => text("kept"),
        TypeDef::Number => Value::Number(1f64.to_bits()),
        TypeDef::Principal => principal(1),
        TypeDef::Enum { cases } => Value::Enum(*cases.keys().next().unwrap()),
        TypeDef::Record { fields } => Value::Record(
            fields
                .iter()
                .filter(|(_, field)| !field.optional)
                .map(|(&id, field)| (id, sample(types, field.ty)))
                .collect(),
        ),
        TypeDef::Union { cases } => {
            let (&tag, &ty) = cases.iter().next().unwrap();
            Value::Union(tag, Some(Box::new(sample(types, ty))))
        }
        TypeDef::Array { element } => Value::Array(vec![Some(sample(types, *element))]),
        TypeDef::Vector { .. } => Value::Vector(vec![1f32.to_bits()]),
        ty => panic!("{ty:?}"),
    }
}

/// An instance of `SHAPES` that has stored state, and another beside it.
struct Shaped {
    lock: PlanLock,
    plan: commonfabric_core_ir::plan::ExecutablePlan,
    target: Space,
    app: Space,
    other: Space,
    inputs: std::collections::BTreeMap<u32, Value>,
}

impl Shaped {
    async fn new(owner: &mut Socket, target: Space) -> Self {
        commit(owner, target, 10, SpaceVerb::Grant(person(2), Role::Reader)).await;
        let lock = pattern(owner, target, SHAPES, 11).await;
        let plan = compiled(SHAPES, &lock);
        let good = ["title", "detail", "choice", "place", "owner", "tags"].map(|name| {
            let input = lock.exports.active[&format!("input:entry#Page.{name}")];
            let slot = &plan.inputs[&commonfabric_core_ir::plan::InputId(input)];
            (name, sample(&plan.types, slot.ty))
        });
        let app = instance(owner, target, &lock, 12, &good).await;
        let other = instance(owner, target, &lock, 13, &good).await;
        invoke_unit(owner, app, "rename", 14).await;
        let mut shaped = Self {
            lock,
            plan,
            target,
            app,
            other,
            inputs: Default::default(),
        };
        shaped.inputs = good.map(|(name, value)| (shaped.input(name), value)).into();
        shaped
    }

    fn input(&self, name: &str) -> u32 {
        self.lock.exports.active[&format!("input:entry#Page.{name}")]
    }

    fn ty(&self, name: &str) -> &commonfabric_core_ir::plan::TypeDef {
        let input = commonfabric_core_ir::plan::InputId(self.input(name));
        &self.plan.types[self.plan.inputs[&input].ty.0 as usize]
    }

    fn view(&self, name: &str) -> u32 {
        self.lock.views.active[&format!("entry#Page.{name}")]
    }

    /// Binds an input of the instance that has stored state.
    fn bind(&self, n: u8, name: &str, value: Value) -> EventMessage {
        rebind(self.target, self.app, self.input(name), n, value)
    }

    /// Creates an instance that differs from the others in one input.
    fn create(&self, n: u8, name: &str, value: Value) -> EventMessage {
        let mut inputs = self.inputs.clone();
        inputs.insert(self.input(name), value);
        let mut request = instantiate(self.target, &self.lock, inputs);
        request.client_event_id = vec![n; 32];
        request
    }
}

fn rebind(target: Space, app: Space, input: u32, n: u8, value: Value) -> EventMessage {
    let args = [
        (1, Value::Bytes(app.1.to_vec())),
        (2, Value::Int(input.into())),
        (3, value),
    ];
    event(
        target,
        n,
        SpaceVerbId::Bind,
        arguments(&args.into()).unwrap(),
        None,
    )
}

/// Names a field of a stored row, as a caller writes it.
fn row_link(app: Space, row: [u8; 32], relation: u32, field: u32, map: &[(u32, u32)]) -> Value {
    let map = map.iter().map(|&(a, b)| (a, Value::Int(b.into())));
    Value::Record(
        [
            (1, Value::Ref(row)),
            (2, Value::Int(0)),
            (3, Value::Bytes(app.1.to_vec())),
            (4, Value::Int(relation.into())),
            (5, Value::Int(field.into())),
            (6, Value::Record(map.collect())),
        ]
        .into(),
    )
}

#[track_caller]
fn refusal(reply: &FrameMessage) -> ReasonClass {
    let Outcome::Refused { reason } = &reply.outcomes[0].kind else {
        panic!("{reply:?}")
    };
    reason.class()
}

/// Reads the number of batches that a stopped space holds.
fn batches(dir: &Path, space: Space) -> u64 {
    let data = sharded_path(&dir.join("directory/data"), space.0);
    let store = Store::open(data.join("space.sqlite")).unwrap();
    store
        .reader()
        .unwrap()
        .read(|s| s.image_positions())
        .unwrap()
        .batch
}

/// Sends each call and expects the reason. Another member reads the page
/// after every call, and none of the calls writes a batch.
async fn expect_refusals(
    dir: &Path,
    server: Server,
    shaped: &Shaped,
    calls: Vec<(String, EventMessage, ReasonClass)>,
) -> Server {
    expect_refusals_of(dir, server, shaped, async |_, _| calls).await
}

/// Makes the calls in the session that sends them, because the identifier of
/// a row is known only to the session that received it.
async fn expect_refusals_of(
    dir: &Path,
    server: Server,
    shaped: &Shaped,
    calls: impl AsyncFnOnce(&Server, &mut Socket) -> Vec<(String, EventMessage, ReasonClass)>,
) -> Server {
    server.stop().await;
    let before = batches(dir, shaped.target);
    let server = Server::start(dir, 99).await;
    let mut owner = server.connect(1).await;
    for (name, call, expected) in calls(&server, &mut owner).await {
        let reply = invoke(&mut owner, call).await;
        assert_eq!(refusal(&reply), expected, "{name}");
        shows(open(&server, 2, shaped.app, &shaped.lock).await, "renamed");
    }
    drop(owner);
    server.stop().await;
    assert_eq!(batches(dir, shaped.target), before);
    Server::start(dir, 99).await
}

#[tokio::test]
async fn a_bound_value_must_have_the_content_that_its_input_declares() {
    use commonfabric_core_ir::plan::TypeDef;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let shaped = Shaped::new(&mut owner, target).await;
    let TypeDef::Record { fields } = shaped.ty("detail") else {
        panic!()
    };
    let member = |optional| {
        *fields
            .iter()
            .find(|(_, f)| f.optional == optional)
            .unwrap()
            .0
    };
    let (note, more) = (member(false), member(true));
    let TypeDef::Union { cases } = shaped.ty("choice") else {
        panic!()
    };
    let case = *cases.keys().next().unwrap();
    let record = |fields: &[(u32, Value)]| Value::Record(fields.iter().cloned().collect());
    let union = |tag, payload: Option<Value>| Value::Union(tag, payload.map(Box::new));
    let mut calls = Vec::new();
    for (i, (kind, name, value)) in [
        ("a record without a required member", "detail", record(&[])),
        (
            "a record with an unknown member",
            "detail",
            record(&[(note, text("a")), (99, text("b"))]),
        ),
        (
            "a record with a member of another type",
            "detail",
            record(&[(note, Value::Unit)]),
        ),
        (
            "a record with an optional member of another type",
            "detail",
            record(&[(note, text("a")), (more, Value::Unit)]),
        ),
        ("an unknown case", "choice", union(99, None)),
        ("a case without its content", "choice", union(case, None)),
        (
            "a case with other content",
            "choice",
            union(case, Some(record(&[]))),
        ),
        (
            "a vector with a component that is no number",
            "place",
            Value::Vector(vec![f32::NAN.to_bits()]),
        ),
        ("an array with a gap", "tags", Value::Array(vec![None])),
        ("a name that is no identity", "owner", text("nobody")),
    ]
    .into_iter()
    .enumerate()
    {
        let n = 20 + 2 * i as u8;
        for (verb, call) in [
            ("bind", shaped.bind(n, name, value.clone())),
            ("create", shaped.create(n + 1, name, value)),
        ] {
            calls.push((format!("{verb}: {kind}"), call, ReasonClass::Invalid));
        }
    }
    expect_refusals(dir.path(), server, &shaped, calls)
        .await
        .stop()
        .await;
}

#[tokio::test]
async fn a_row_link_must_name_a_declared_relation() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let shaped = Shaped::new(&mut owner, target).await;
    let list = pattern(&mut owner, target, LIST, 1).await;
    let source = instance(
        &mut owner,
        target,
        &list,
        2,
        &[("items", items(&list, "row"))],
    )
    .await;
    let relation = list.relations.active["entry#Page.items"];
    let field = list.fields[&relation].active["title"];
    let calls = async |server: &Server, owner: &mut Socket| {
        // A session can name rows once it has looked up the space.
        let space = format!("cf://{}/{}", server.addr, did(&target.0));
        let found = lookup_address(owner, space).await;
        assert!(matches!(found, Resolved::Found { .. }), "{found:?}");
        // The view releases the identifiers of its row and of what holds it.
        // Only the link to the row reaches the check of the input's own type.
        let view = list.views.active["entry#Page.items"];
        let released = ids(&rows(owner, source, view, None).await);
        let mut found = Vec::new();
        for (id, n) in released.into_iter().zip(3..) {
            let link = row_link(source, id, relation, field, &[(field, field)]);
            let reply = invoke(owner, shaped.bind(n, "title", link)).await;
            if refusal(&reply) == ReasonClass::Invalid {
                found.push(id);
            }
        }
        let [row] = found[..] else {
            panic!("{found:?}")
        };
        let link =
            |relation, field, column| row_link(source, row, relation, field, &[(field, column)]);
        let mut calls = Vec::new();
        for (i, (kind, link, expected)) in [
            (
                "a correct link",
                link(relation, field, field),
                ReasonClass::Invalid,
            ),
            ("relation", link(99, field, field), ReasonClass::NotFound),
            (
                "row",
                row_link(source, [9; 32], relation, field, &[(field, field)]),
                ReasonClass::NotFound,
            ),
            ("field", link(relation, 99, field), ReasonClass::NotFound),
            ("column", link(relation, field, 99), ReasonClass::NotFound),
            (
                "instance",
                row_link((target.0, [9; 32]), row, relation, field, &[(field, field)]),
                ReasonClass::NotFound,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let n = 20 + 2 * i as u8;
            for (verb, call) in [
                ("bind", shaped.bind(n, "title", link.clone())),
                ("create", shaped.create(n + 1, "title", link)),
            ] {
                calls.push((format!("{verb}: {kind}"), call, expected));
            }
        }
        calls
    };
    expect_refusals_of(dir.path(), server, &shaped, calls)
        .await
        .stop()
        .await;
}

#[tokio::test]
async fn an_instance_input_keeps_to_another_instance() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let shaped = Shaped::new(&mut owner, target).await;
    let address = format!(
        "cf://{}/{}/{}",
        server.addr,
        did(&target.0),
        commonfabric_core_ir::identity::Id::from_bytes(shaped.app.1)
    );
    for (n, own) in [(15, Value::Ref(shaped.app.1)), (16, text(&address))] {
        let reply = invoke(&mut owner, shaped.bind(n, "peer", own)).await;
        assert_eq!(refusal(&reply), ReasonClass::Invalid);
    }
    let calls = vec![(
        "an unknown instance".into(),
        shaped.bind(17, "peer", Value::Ref([9; 32])),
        ReasonClass::NotFound,
    )];
    let server = expect_refusals(dir.path(), server, &shaped, calls).await;
    let mut owner = server.connect(1).await;
    let other = shaped.bind(18, "peer", Value::Ref(shaped.other.1));
    assert_eq!(result(&invoke(&mut owner, other).await), &Value::Unit);
    let peer = rows(&mut owner, shaped.app, shaped.view("peer"), None).await;
    assert_value(&peer, text("kept"));
    server.stop().await;
}

#[tokio::test]
async fn a_borrowed_list_does_not_become_a_row_link() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let list = pattern(&mut owner, target, LIST, 1).await;
    let first = [("items", items(&list, "first"))];
    let source = instance(&mut owner, target, &list, 2, &first).await;
    let borrowed = [("items", Value::Ref(source.1))];
    let borrower = instance(&mut owner, target, &list, 3, &borrowed).await;
    let relation = list.relations.active["entry#Page.items"];
    let field = list.fields[&relation].active["title"];
    let input = list.exports.active["input:entry#Page.items"];
    let view = list.views.active["entry#Page.items"];
    // The view releases the identifiers of its row and of what holds it. Only
    // the row passes the checks of the link itself.
    let mut reasons = Vec::new();
    for (id, n) in ids(&rows(&mut owner, source, view, None).await)
        .into_iter()
        .zip(4..)
    {
        let link = row_link(source, id, relation, field, &[(field, field)]);
        let reply = invoke(&mut owner, rebind(target, borrower, input, n, link)).await;
        reasons.push(refusal(&reply));
    }
    assert!(reasons.contains(&ReasonClass::Invalid), "{reasons:?}");
    shows(open(&server, 1, borrower, &list).await, "first");
    server.stop().await;
}

#[tokio::test]
async fn rebinding_an_instance_keeps_the_reader_of_the_input() {
    use commonfabric_core_ir::plan::InputId;
    use commonfabric_core_store::instances::Source;

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let notes = pattern(&mut owner, space, TITLED, 1).await;
    let first = instance(&mut owner, space, &notes, 2, &[("title", text("first"))]).await;
    let second = instance(&mut owner, space, &notes, 3, &[("title", text("second"))]).await;
    let consumer = r#"
import {pattern,type Confidential,type CurrentPrincipal,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Own = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
type State = {card:Confidential<InstanceRef<{title:string}>,Own>};
export const Page = pattern((s:PatternState<State>)=>({[UI]:<p>{s.card.title}</p>}));
"#;
    let page = pattern(&mut owner, space, consumer, 4).await;
    let app = instance(
        &mut owner,
        space,
        &page,
        5,
        &[("card", Value::Ref(first.1))],
    )
    .await;
    let input = page.exports.active["input:entry#Page.card"];
    let call = rebind(space, app, input, 6, Value::Ref(second.1));
    assert_eq!(result(&invoke(&mut owner, call).await), &Value::Unit);
    drop(owner);
    server.stop().await;

    let store = Store::open(database(dir.path(), space.0)).unwrap();
    let bindings = store.read(|s| s.bindings(Id::from_bytes(app.1))).unwrap();
    let Source::Instance(edge) = &bindings[&InputId(input)].source else {
        panic!("Expected a bound instance")
    };
    assert_eq!(edge.instance, second.1);
    let labels = LabelStore::open(&store).unwrap();
    let shape = labels.class_shape(edge.label).unwrap();
    assert_eq!(shape.confidentiality(), &[vec![Atom::User(did(&id(1)))]]);
}

#[tokio::test]
async fn a_bound_value_replaces_stored_state_of_every_kind() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let shaped = Shaped::new(&mut owner, target).await;
    let mine = shaped.view("mine");
    let mut reader = server.connect(2).await;
    assert_value(
        &rows(&mut reader, shaped.app, mine, None).await,
        Value::Bool(false),
    );
    let mut next = shaped.inputs.clone();
    next.insert(shaped.input("title"), text("bound"));
    next.insert(shaped.input("owner"), principal(2));
    for (i, (&input, value)) in next.iter().enumerate() {
        let call = rebind(target, shaped.app, input, 20 + i as u8, value.clone());
        assert_eq!(result(&invoke(&mut owner, call).await), &Value::Unit);
    }
    drop((owner, reader));
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    shows(open(&server, 2, shaped.app, &shaped.lock).await, "bound");
    let mut reader = server.connect(2).await;
    assert_value(
        &rows(&mut reader, shaped.app, mine, None).await,
        Value::Bool(true),
    );
    server.stop().await;
}

#[tokio::test]
async fn a_remote_reader_can_be_first_to_open_a_provider_with_private_state() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let other = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let provider = r#"
import {pattern,type PatternState,type PerUser,type Confidential,type CurrentPrincipal,type Default} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T, readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
type State = {title:string;shown:PerUser<Private<Default<number,50>>>};
export const Page = pattern((s:PatternState<State>)=>({title:s.title,shown:s.shown}));
"#;
    let consumer = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Board = {title:string};
export const Page = pattern((s:PatternState<{board:InstanceRef<Board>}>)=>({
    [UI]: <p>{s.board.title}</p>
}));
"#;
    let board = pattern(&mut owner, other, provider, 1).await;
    let remote = instance(&mut owner, other, &board, 2, &[("title", text("first"))]).await;
    let page = pattern(&mut owner, target, consumer, 3).await;
    let address = text(&format!(
        "cf://{}/{}/cfrow1:{}",
        server.addr,
        did(&remote.0),
        hex::encode(remote.1)
    ));
    let app = instance(&mut owner, target, &page, 4, &[("board", address)]).await;
    commit(
        &mut owner,
        target,
        5,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    commit(
        &mut owner,
        other,
        6,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let mut reader = watch(&server, 2, app, &page, "first").await;
    bind_title(&mut owner, other, remote.1, &board, 7, text("second")).await;
    assert_value(&direct_delta(&mut reader).await, text("second"));
    shows(open(&server, 1, app, &page).await, "second");
    server.stop().await;
}

/// CLIENT-54: a value per tab belongs to the tab that the event comes from, also
/// when a button of one instance calls the verb of another. The page of this view
/// shows the board in one case and only calls it in the other.
#[tokio::test]
async fn a_verb_of_another_instance_uses_the_values_of_the_calling_tab() {
    use super::gesture::{Harness, click};
    let board = r#"
import {handler,pattern,type Confidential,type CurrentPrincipal,type Default,type PatternState,type PerSession,type PerUser,UI} from "@commonfabric/pattern-language";
type Own=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
type State={free:Default<string,"in use">;note:Default<string,"">;held:PerSession<Default<string,"held">>;own:PerUser<Confidential<Default<string,"private">,Own>>;secret:PerSession<Confidential<Default<string,"">,Own>>;kept:PerUser<Confidential<Default<string,"">,Own>>};
const keep=handler<{text:string},Pick<State,"secret">>(({text},s)=>{s.secret=text;});
const stash=handler<void,Pick<State,"secret"|"kept">>((_,s)=>{s.kept=s.secret;});
const finish=handler<void,State>((_,s)=>{s.free="free";s.held="called";});
const pull=handler<void,State>((_,s)=>{s.secret=s.own;});
const mark=handler<void,Pick<State,"held">>((_,s)=>{s.held="marked";});
const copy=handler<void,State>((_,s)=>{s.note=s.held;});
const refuse=handler<void,State>((_,s)=>{s.held="refused";s.free="refused";if(s.note!=="never")throw new Error("no");});
export const Page=pattern((s:PatternState<State>)=>{const hold=keep(s);return {
    free:s.free, note:s.note, finish:finish(s), copy:copy(s), refuse:refuse(s), stash:stash(s),
    [UI]:<section><strong>{s.free}/{s.note}</strong><em>{s.held}</em><i>{s.own}</i><h2>{s.secret}</h2><h3>{s.kept}</h3><button onClick={finish(s)}>Own</button><button onClick={copy(s)}>Own copy</button><button onClick={mark(s)}>Mark</button><button onClick={pull(s)}>Pull</button><button onClick={()=>hold({text:s.own})}>Hold</button></section>
};});
"#;
    let view = |shown: &str| {
        format!(
            r#"
import {{handler,type InstanceRef,pattern,type PatternState,UI,type Verb}} from "@commonfabric/pattern-language";
type Board=InstanceRef<{{free:string;note:string;finish:Verb<void>;copy:Verb<void>;refuse:Verb<void>;stash:Verb<void>}}>;
type None={{none?:boolean}};
const ask=handler<None,{{board:Board}}>((_,s)=>{{s.board.copy();}});
const Inner=pattern((s:PatternState<{{ask:Verb<None>}}>)=>({{
    [UI]:<button onClick={{()=>s.ask({{}})}}>Inner copy</button>
}}));
const Part=pattern((s:PatternState<{{ask:Verb<None>}}>)=>({{
    [UI]:<div><button onClick={{()=>s.ask({{}})}}>Part copy</button><Inner ask={{s.ask}}/></div>
}}));
export const Page=pattern((s:PatternState<{{board:Board}}>)=>({{
    [UI]:<div>{shown}<p>{{s.board.free}}/{{s.board.note}}</p>
    <button onClick={{()=>s.board.finish()}}>There</button>
    <button onClick={{()=>s.board.copy()}}>Copy</button>
    <button onClick={{()=>s.board.refuse()}}>Refuse</button>
    <button onClick={{()=>s.board.stash()}}>Stash</button><Part ask={{ask(s)}}/></div>
}}));
"#
        )
    };
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, board, 1).await;
    let mut n = 1;
    let mut next = || {
        n += 1;
        n
    };
    for shown in [true, false] {
        let board = instance(&mut owner, space, &lock, next(), &[]).await;
        let source = view(if shown { "{s.board}" } else { "" });
        let paper = pattern(&mut owner, space, &source, next()).await;
        let bound = [("board", Value::Ref(board.1))];
        let page = instance(&mut owner, space, &paper, next(), &bound).await;
        let at = |lock: &PlanLock| lock.views.active["entry#Page.[UI]"];
        // A page can draw the private field once its owner has opened the board.
        shows(open(&server, 1, board, &lock).await, "in use");
        // Two tabs with the page, and one with the board alone.
        let mut app = Harness::visit(
            server.addr,
            &[
                (page, at(&paper), 1),
                (page, at(&paper), 1),
                (board, at(&lock), 1),
            ],
        )
        .await;
        let held = |app: &Harness, tab: usize| app.view(tab).one("em").text.clone();
        let stored = |app: &Harness, tab: usize| app.view(tab).one("p").text.clone();

        let refused = app.fire(0, click("Refuse")).await;
        assert!(!matches!(refused.outcome, Some(Outcome::Committed { .. })));
        app.fire(0, click("Copy")).await;
        assert_eq!(stored(&app, 0), "in use/held", "shown: {shown}");

        let pressed = app.fire(0, click("There")).await;
        assert!(
            matches!(pressed.outcome, Some(Outcome::Committed { .. })),
            "shown: {shown}: {:?}",
            pressed.outcome
        );
        assert_eq!(stored(&app, 0), "free/held", "shown: {shown}");
        if shown {
            assert_eq!(held(&app, 0), "called");
            assert_eq!(held(&app, 1), "held");
        }
        assert_eq!(held(&app, 2), "held", "shown: {shown}");

        // The next call reads what the last one left in the same tab.
        // The place of the button does not matter.
        for button in ["Copy", "Part copy", "Inner copy"] {
            let copied = app.fire(1, click(button)).await.outcome;
            assert_eq!(
                stored(&app, 0),
                "free/held",
                "shown: {shown}: {button}: {copied:?}"
            );
            app.fire(0, click(button)).await;
            assert_eq!(stored(&app, 1), "free/called", "shown: {shown}: {button}");
        }

        let missing = |outcome: &Option<Outcome>| {
            matches!(outcome, Some(Outcome::Refused { reason } | Outcome::Rejected { reason })
                if reason.class() == ReasonClass::Unavailable)
        };
        // The connection drops, and the tab continues with a new session, which
        // starts without the value. The browser sends one that it can read. If
        // the page does not show the board, the server refuses the call.
        app.fire(1, click("Copy")).await;
        app.reconnect_at(0, page, at(&paper)).await;
        let copied = app.fire(0, click("Copy")).await.outcome;
        assert_eq!(missing(&copied), !shown, "shown: {shown}: {copied:?}");
        let expected = if shown { "free/called" } else { "free/held" };
        assert_eq!(stored(&app, 1), expected, "shown: {shown}");

        // The same tab opens the board, which its page may not have shown. The
        // tab still has the value.
        app.turn(0, board, at(&lock)).await;
        assert_eq!(held(&app, 0), "called", "shown: {shown}");
        app.fire(0, click("Own copy")).await;
        assert_eq!(
            app.view(0).one("strong").text,
            "free/called",
            "shown: {shown}"
        );
        // The browser held the value. It comes with the call of the next page.
        app.fire(0, click("Mark")).await;
        assert_eq!(held(&app, 0), "marked", "shown: {shown}");
        app.turn(0, page, at(&paper)).await;
        app.fire(0, click("Copy")).await;
        assert_eq!(stored(&app, 1), "free/marked", "shown: {shown}");

        // The own buttons of the board follow the same rule.
        app.fire(2, click("Own copy")).await;
        assert_eq!(stored(&app, 0), "free/held", "shown: {shown}");
        app.fire(2, click("Own")).await;
        assert_eq!(held(&app, 2), "called", "shown: {shown}");
        if shown {
            app.fire(1, click("Own copy")).await;
            assert_eq!(stored(&app, 0), "free/held");
            app.fire(1, click("Own")).await;
            assert_eq!(held(&app, 1), "called");
            app.fire(1, click("Own copy")).await;
            assert_eq!(stored(&app, 0), "free/called");
        }

        // A tab that has left the board's page does not know how to add the label
        // of a private value again, so it may not send one that it still holds. The
        // server refuses the call, and reads no older value or default instead.
        let secret = |app: &Harness| {
            let view = app.view(1);
            (view.one("h2").text.clone(), view.one("h3").text.clone())
        };
        app.turn(1, board, at(&lock)).await;
        app.fire(1, click("Hold")).await;
        assert_eq!(secret(&app), ("private".into(), "".into()));
        app.turn(1, page, at(&paper)).await;
        let stashed = app.fire(1, click("Stash")).await.outcome;
        assert!(missing(&stashed), "shown: {shown}: {stashed:?}");
        app.turn(1, board, at(&lock)).await;
        assert_eq!(secret(&app), ("private".into(), "".into()));

        // The server returns a value only if it can add the label again. So the
        // tab may send one that the server's run of the board's own handler left.
        app.fire(1, click("Pull")).await;
        app.turn(1, page, at(&paper)).await;
        let stashed = app.fire(1, click("Stash")).await.outcome;
        assert!(
            matches!(stashed, Some(Outcome::Committed { .. })),
            "shown: {shown}: {stashed:?}"
        );
        app.turn(1, board, at(&lock)).await;
        assert_eq!(secret(&app), ("private".into(), "private".into()));

        // A tab can have the board's own page and the other one open together.
        app.open_beside(2, page, at(&paper)).await;
        app.fire(2, click("Copy")).await;
        assert_eq!(stored(&app, 0), "free/called", "shown: {shown}");
    }

    // A caller without a tab has no value, and leaves none.
    let board = instance(&mut owner, space, &lock, next(), &[]).await;
    for (verb, free, note) in [
        ("copy", "in use", "held"),
        ("finish", "free", "held"),
        ("copy", "free", "held"),
    ] {
        invoke_unit(&mut owner, board, verb, next()).await;
        let page = shows(open(&server, 1, board, &lock).await, free);
        assert_value(&page.rows, text(note));
    }
    server.stop().await;
}

/// CLIENT-41 and CLIENT-53: the page draws a board, and the board draws a card.
/// The tab keeps its values of the board when the card is removed. Then only a
/// verb that reads the card is refused.
#[tokio::test]
async fn a_shown_board_keeps_the_values_of_the_tab_without_its_card() {
    use super::gesture::{Harness, click};
    let card = r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page=pattern((s:PatternState<{title:string}>)=>({title:s.title,[UI]:<i>{s.title}</i>}));
"#;
    let board = r#"
import {handler,pattern,type Default,type InstanceRef,type PatternState,type PerSession,UI} from "@commonfabric/pattern-language";
type Card=InstanceRef<{title:string}>;
type State={card:Card;cards:Default<{card:Card}[],[]>;note:Default<string,"">;held:PerSession<Default<string,"none">>};
const list=handler<void,State>((_,s)=>{s.cards.push({card:s.card});});
const take=handler<void,State>((_,s)=>{s.note="after "+s.held;s.held="taken";});
const quote=handler<void,State>((_,s)=>{for(const {card} of s.cards)s.note=card.title+" "+s.held;s.held="quoted";});
export const Page=pattern((s:PatternState<State>)=>({
    note:s.note, list:list(s), take:take(s), quote:quote(s),
    [UI]:<section><strong>{s.note}</strong><em>{s.held}</em>{s.cards.map(row=><p>{row.card}</p>)}</section>
}));
"#;
    let page = r#"
import {type InstanceRef,pattern,type PatternState,UI,type Verb} from "@commonfabric/pattern-language";
type Board=InstanceRef<{note:string;take:Verb<void>;quote:Verb<void>}>;
export const Page=pattern((s:PatternState<{board:Board}>)=>({
    [UI]:<div>{s.board}<button onClick={()=>s.board.take()}>Take</button>
    <button onClick={()=>s.board.quote()}>Quote</button></div>
}));
"#;
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, card, 1).await;
    let card = instance(&mut owner, space, &lock, 2, &[("title", text("Card"))]).await;
    let lock = pattern(&mut owner, space, board, 3).await;
    let named = [("card", Value::Ref(card.1))];
    let board = instance(&mut owner, space, &lock, 4, &named).await;
    invoke_unit(&mut owner, board, "list", 5).await;
    let lock = pattern(&mut owner, space, page, 6).await;
    let named = [("board", Value::Ref(board.1))];
    let page = instance(&mut owner, space, &lock, 7, &named).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let mut app = Harness::visit(server.addr, &[(page, view, 1), (page, view, 1)]).await;
    let show = |app: &Harness, tab: usize| {
        let view = app.view(tab);
        ["strong", "em"].map(|tag| view.one(tag).text.clone())
    };

    app.fire(0, click("Take")).await;
    assert_eq!(show(&app, 0), ["after none", "taken"]);
    let quoted = app.fire(0, click("Quote")).await.outcome;
    assert_eq!(show(&app, 0), ["Card taken", "quoted"], "{quoted:?}");
    assert_eq!(show(&app, 1), ["Card taken", "none"]);

    let remove = event(space, 8, SpaceVerbId::Remove, one(card.1), None);
    assert_eq!(result(&invoke(&mut owner, remove).await), &Value::Unit);
    for tab in 0..2 {
        app.wait(tab, |view| view.all("i").next().is_none()).await;
    }
    assert_eq!(show(&app, 0), ["Card taken", "quoted"]);
    let refused = app.fire(0, click("Quote")).await.outcome;
    assert!(
        matches!(
            &refused,
            Some(Outcome::Refused { .. } | Outcome::Rejected { .. })
        ),
        "{refused:?}"
    );
    assert_eq!(show(&app, 0), ["Card taken", "quoted"]);
    let taken = app.fire(0, click("Take")).await.outcome;
    assert!(
        matches!(taken, Some(Outcome::Committed { .. })),
        "{taken:?}"
    );
    assert_eq!(show(&app, 0), ["after quoted", "taken"]);
    assert_eq!(show(&app, 1), ["after quoted", "none"]);
    server.stop().await;
}

/// A page that shows a board with fields and a list of the tab. The server draws
/// the board there. The page's own button calls it.
async fn page_with_drawn_board() -> (tempfile::TempDir, Server, super::gesture::Harness) {
    let board = r#"
import {handler,pattern,type Default,type PatternState,type PerSession,UI} from "@commonfabric/pattern-language";
type State={note:Default<string,"">;held:PerSession<Default<string,"none">>;lines:PerSession<Default<{text:string}[],[]>>};
const add=handler<void,Pick<State,"lines">>((_,s)=>{s.lines.push({text:"line"});});
const mark=handler<void,Pick<State,"held">>((_,s)=>{s.held="marked";});
const clear=handler<void,Pick<State,"lines">>((_,s)=>{for(const line of s.lines)s.lines.remove(line);});
const take=handler<void,State>((_,s)=>{s.note=`${s.held}${s.lines.length}`;});
export const Page=pattern((s:PatternState<State>)=>({
    note:s.note, take:take(s),
    [UI]:<section><strong>{s.note}</strong><em>{s.held}</em>{s.lines.map(line=><i>{line.text}</i>)}
    <button onClick={add(s)}>Add</button><button onClick={mark(s)}>Mark</button>
    <button onClick={clear(s)}>Clear</button></section>
}));
"#;
    let page = r#"
import {type InstanceRef,pattern,type PatternState,UI,type Verb} from "@commonfabric/pattern-language";
type Board=InstanceRef<{note:string;take:Verb<void>}>;
export const Page=pattern((s:PatternState<{board:Board}>)=>({
    [UI]:<div>{s.board}<button onClick={()=>s.board.take()}>Take</button></div>
}));
"#;
    let (dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, board, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let lock = pattern(&mut owner, space, page, 3).await;
    let named = [("board", Value::Ref(board.1))];
    let page = instance(&mut owner, space, &lock, 4, &named).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let app = super::gesture::Harness::visit(server.addr, &[(page, view, 1)]).await;
    (dir, server, app)
}

/// CLIENT-53: the browser cannot run the buttons of a board that the server
/// draws. A press that calls the board names the earlier one, and the server gives
/// it what that one left.
#[tokio::test]
async fn a_press_follows_a_press_of_the_drawn_instance_that_it_calls() {
    use super::gesture::click;
    let (_dir, server, mut app) = page_with_drawn_board().await;
    for (button, note) in [("Add", "none1"), ("Mark", "marked1"), ("Add", "marked2")] {
        let first = app.submit(0, click(button));
        let take = app.submit(0, click("Take"));
        assert!(take.event.is_some(), "{button}");
        let pressed = app.settle(first).await.outcome;
        let taken = app.settle(take).await;
        assert!(taken.restated.is_none(), "{button}");
        for outcome in [pressed, taken.outcome] {
            let committed = matches!(outcome, Some(Outcome::Committed { .. }));
            assert!(committed, "{button}: {outcome:?}");
        }
        assert_eq!(app.view(0).one("strong").text, note, "{button}");
    }
    server.stop().await;
}

/// A page with buttons for the verbs `one` and `two` of a board that it shows.
const BOARD_PAGE: &str = r#"
import {type InstanceRef,pattern,type PatternState,UI,type Verb} from "@commonfabric/pattern-language";
type Board=InstanceRef<{one:Verb<void>;two:Verb<void>;three:Verb<void>}>;
export const Page=pattern((s:PatternState<{board:Board}>)=>({
    [UI]:<div>{s.board}<button onClick={()=>s.board.one()}>One</button>
    <button onClick={()=>s.board.two()}>Two</button><button onClick={()=>s.board.three()}>Three</button></div>
}));
"#;

/// CLIENT-53: the board gets a new version after the first of two quick presses. The
/// server cannot fit what that press left to the new version, so the page sends the
/// second one again with its values.
#[tokio::test]
async fn a_press_is_sent_again_after_an_update_of_the_instance_that_it_calls() {
    use super::gesture::{Harness, click};
    let board = r#"
import {handler,pattern,type Default,type PatternState,type PerSession,UI} from "@commonfabric/pattern-language";
type State={seen:Default<string,"">;mark:PerSession<Default<string,"none">>};
const mark=handler<void,State>((_,s)=>{s.mark="marked";});
const look=handler<void,State>((_,s)=>{s.seen=s.mark;});
const clear=handler<void,State>((_,s)=>{s.seen="";});
export const Page=pattern((s:PatternState<State>)=>({
    one:mark(s),two:look(s),three:clear(s),[UI]:<p><b>{s.seen}</b></p>
}));
"#;
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, board, 1).await;
    let target = instance(&mut owner, space, &lock, 2, &[]).await;
    let page = pattern(&mut owner, space, BOARD_PAGE, 3).await;
    let named = [("board", Value::Ref(target.1))];
    let shown = instance(&mut owner, space, &page, 4, &named).await;
    let view = page.views.active["entry#Page.[UI]"];
    let mut app = Harness::visit(server.addr, &[(shown, view, 1)]).await;

    let [first, second] = ["One", "Two"].map(|name| app.submit(0, click(name)));
    assert!(second.event.is_some());
    let marked = app.settle(first).await.outcome;
    assert!(
        matches!(marked, Some(Outcome::Committed { .. })),
        "{marked:?}"
    );
    let next = board.replace("<b>{s.seen}</b>", "<b>{s.seen}</b><i>new</i>");
    accepted(upgrade(&mut owner, target, &next, &lock, 5, 1).await);
    let looked = app.settle(second).await;
    let outcome = looked.outcome;
    assert!(
        matches!(outcome, Some(Outcome::Committed { .. })),
        "{outcome:?}"
    );
    assert!(looked.restated.is_some());
    let view = app.view(0);
    assert_eq!(
        (&*view.one("b").text, &*view.one("i").text),
        ("marked", "new")
    );
    server.stop().await;
}

/// CLIENT-53: a statement that the server cannot read makes an event invalid, also
/// if the event names one that the server does not know. The page must not send it
/// again.
#[tokio::test]
async fn a_press_with_an_unreadable_statement_is_invalid_whatever_it_names() {
    use super::gesture::click;
    let (_dir, server, mut app) = page_with_drawn_board().await;
    let _unsent = app.submit(0, click("Mark"));
    let mut take = app.submit(0, click("Take"));
    take.event.as_mut().unwrap().statement = vec![255];
    app.send(&take).await;
    let answer = app.answer(&take).await;
    let class = super::cross_space_verbs::refused(&answer);
    assert_eq!(class, Some(ReasonClass::Invalid), "{answer:?}");
    server.stop().await;
}

/// CLIENT-54: a called verb cannot add a private row to a list of the tab, because the
/// result has no place for the row's readers. So no later event gets such a row. A
/// button of the board itself can add it, since the page runs that handler too.
#[tokio::test]
async fn a_called_verb_adds_no_private_row_to_a_list_of_the_tab() {
    use super::gesture::{Harness, click};
    let board = r#"
import {type Confidential,type CurrentPrincipal,handler,type MaxConfidentiality,pattern,type Default,type PatternState,type PerSession,UI} from "@commonfabric/pattern-language";
type Mine=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
type State={
    secret:Confidential<Default<string,"hidden">,Mine>;
    lines:PerSession<MaxConfidentiality<Default<{text:string}[],[]>,Mine>>;
};
const load=handler<void,State>((_,s)=>{s.lines.push({text:s.secret});});
const add=handler<void,State>((_,s)=>{s.lines.push({text:"open"});});
const clear=handler<void,State>((_,s)=>{s.secret="";});
export const Page=pattern((s:PatternState<State>)=>({
    one:load(s),two:add(s),three:clear(s),[UI]:<p><button onClick={load(s)}>Load</button></p>
}));
"#;
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, board, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let page = pattern(&mut owner, space, BOARD_PAGE, 3).await;
    let named = [("board", Value::Ref(board.1))];
    let shown = instance(&mut owner, space, &page, 4, &named).await;

    let beside = page.views.active["entry#Page.[UI]"];
    let own = lock.views.active["entry#Page.[UI]"];
    for (place, view, name, reason) in [
        (shown, beside, "One", Some(ReasonClass::Unavailable)),
        (shown, beside, "Two", None),
        (board, own, "Load", None),
    ] {
        let mut app = Harness::visit(server.addr, &[(place, view, 1)]).await;
        let outcome = app.fire(0, click(name)).await.outcome.unwrap();
        let class = super::cross_space_verbs::refused(&outcome);
        assert_eq!(class, reason, "{name}: {outcome:?}");
    }
    server.stop().await;
}

/// CLIENT-53: a value that the server puts into an event keeps its label. The board
/// can store it where only the person reads it, and nowhere else.
#[tokio::test]
async fn a_value_that_the_server_puts_into_a_press_keeps_its_readers() {
    use super::gesture::{Harness, click};
    let board = r#"
import {type Confidential,type CurrentPrincipal,handler,pattern,type Default,type PatternState,type PerSession,UI} from "@commonfabric/pattern-language";
type Mine=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
type State={
    secret:Confidential<Default<string,"hidden">,Mine>;held:PerSession<Confidential<Default<string,"">,Mine>>;
    kept:Confidential<Default<string,"">,Mine>;told:Default<string,"nothing">;
};
const load=handler<void,State>((_,s)=>{s.held=`${s.secret} text`;});
const keep=handler<void,State>((_,s)=>{s.kept=s.held;});
const tell=handler<void,State>((_,s)=>{s.told=s.held;});
export const Page=pattern((s:PatternState<State>)=>({
    one:load(s),two:keep(s),three:tell(s),[UI]:<p><b>{s.kept}</b><i>{s.told}</i></p>
}));
"#;
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, board, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let page = pattern(&mut owner, space, BOARD_PAGE, 3).await;
    let named = [("board", Value::Ref(board.1))];
    let shown = instance(&mut owner, space, &page, 4, &named).await;
    let view = page.views.active["entry#Page.[UI]"];
    let mut app = Harness::visit(server.addr, &[(shown, view, 1); 3]).await;

    for (tab, name, quick) in [(0, "Two", true), (1, "Three", true), (2, "Three", false)] {
        let first = app.submit(tab, click("One"));
        let quick = quick.then(|| app.submit(tab, click(name)));
        let loaded = app.settle(first).await.outcome;
        assert!(
            matches!(loaded, Some(Outcome::Committed { .. })),
            "{loaded:?}"
        );
        let second = quick.unwrap_or_else(|| app.submit(tab, click(name)));
        assert!(second.event.is_some());
        let answer = app.settle(second).await;
        assert!(answer.restated.is_none());
        let outcome = answer.outcome.unwrap();
        if name == "Two" {
            assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        } else {
            let class = super::cross_space_verbs::refused(&outcome);
            assert_eq!(class, Some(ReasonClass::Label), "{tab}: {outcome:?}");
        }
    }
    let view = app.view(0);
    assert_eq!(view.one("b").text, "hidden text");
    assert_eq!(view.one("i").text, "nothing");
    server.stop().await;
}

/// DATA-23: a list of the tab is there for the view and the buttons of a board
/// that the server draws.
#[tokio::test]
#[ignore = "a part that the server draws has no lists of the tab yet"]
async fn a_drawn_board_shows_and_empties_a_list_of_the_tab() {
    use super::gesture::click;
    let (_dir, server, mut app) = page_with_drawn_board().await;
    for (button, rows) in [("Add", 1), ("Clear", 0)] {
        let outcome = app.fire(0, click(button)).await.outcome;
        let committed = matches!(outcome, Some(Outcome::Committed { .. }));
        assert!(committed, "{button}: {outcome:?}");
        assert_eq!(app.view(0).all("i").count(), rows, "{button}");
    }
    server.stop().await;
}

/// The tab of a press that creates an instance and calls it has what those calls
/// left there. The next press reads it (CLIENT-54).
#[tokio::test]
async fn a_new_instance_keeps_the_values_of_the_tab_that_created_it() {
    use super::gesture::{Harness, click};
    let source = r#"
import {handler,type InstanceRef,pattern,type Default,type PatternState,type PerSession,UI,type Verb} from "@commonfabric/pattern-language";
type SlipState={seen:Default<string,"">;mark:PerSession<Default<string,"none">>;lines:PerSession<Default<{text:string}[],[]>>};
const take=handler<void,SlipState>((_,s)=>{
    s.seen=`${s.seen}${s.mark}${s.lines.length} `; s.mark="taken"; s.lines.push({text:"line"});
});
const Slip=pattern((s:PatternState<SlipState>)=>({take:take(s),[UI]:<p><b>{s.seen}</b><i>{s.mark}</i></p>}));
type State={slips:Default<{slip:InstanceRef<{take:Verb<void>}>}[],[]>};
const make=handler<void,State>((_,s)=>{
    const slip:InstanceRef<{take:Verb<void>}>=Slip({});
    s.slips.push({slip}); slip.take(); slip.take();
});
const again=handler<void,State>((_,s)=>{for(const row of s.slips)row.slip.take();});
export const Page=pattern((s:PatternState<State>)=>({
    [UI]:<div>{s.slips.map(row=><p>{row.slip}</p>)}
    <button onClick={make(s)}>Make</button><button onClick={again(s)}>Again</button></div>
}));
"#;
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, source, 1).await;
    let page = instance(&mut owner, space, &lock, 2, &[]).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let mut app = Harness::visit(server.addr, &[(page, view, 1), (page, view, 1)]).await;
    for (tab, button, seen, mark) in [
        (0, "Make", "none0 taken1 ", "taken"),
        (0, "Again", "none0 taken1 taken2 ", "taken"),
        (1, "Again", "none0 taken1 taken2 none0 ", "taken"),
    ] {
        let pressed = app.fire(tab, click(button)).await.outcome;
        let committed = matches!(pressed, Some(Outcome::Committed { .. }));
        assert!(committed, "{button}: {pressed:?}");
        app.wait(tab, |view| view.all("b").any(|b| b.text == seen))
            .await;
        assert_eq!(app.view(tab).one("i").text, mark, "{button} in {tab}");
        if button == "Make" {
            app.wait(1, |view| view.all("i").next().is_some()).await;
            assert_eq!(app.view(1).one("i").text, "none");
        }
    }
    server.stop().await;
}

/// The tab has values of an instance whose pattern then gets a new version. Its
/// verbs run without the values that have no place there (CLIENT-53).
#[tokio::test]
async fn a_button_works_after_an_update_of_the_pattern_that_it_calls() {
    use super::gesture::{Harness, click};
    let board = r#"
import {handler,pattern,type Default,type PatternState,type PerSession,UI} from "@commonfabric/pattern-language";
type State={note:Default<string,"">;kept:PerSession<Default<string,"none">>;gone:PerSession<Default<string,"none">>;
    lines:PerSession<Default<{text:string}[],[]>>;old:PerSession<Default<{text:string}[],[]>>};
const mark=handler<void,State>((_,s)=>{s.kept="kept";s.gone="gone";s.lines.push({text:"line"});s.old.push({text:"old"});});
const take=handler<void,State>((_,s)=>{s.note=`${s.kept} ${s.gone} ${s.lines.length} ${s.old.length}`;});
export const Page=pattern((s:PatternState<State>)=>({
    note:s.note, version:"first", mark:mark(s), take:take(s),
    [UI]:<section><button onClick={mark(s)}>Own mark</button></section>
}));
"#;
    let changed = board
        .replace(r#"gone:PerSession<Default<string,"none">>;"#, "")
        .replace("old:PerSession<Default<{text:string}[],[]>>", "")
        .replace(r#"s.gone="gone";"#, "")
        .replace(r#"s.old.push({text:"old"});"#, "")
        .replace(" ${s.gone}", "")
        .replace(" ${s.old.length}", "")
        .replace("first", "second");
    let page = r#"
import {type InstanceRef,pattern,type PatternState,UI,type Verb} from "@commonfabric/pattern-language";
type Board=InstanceRef<{note:string;version:string;mark:Verb<void>;take:Verb<void>}>;
export const Page=pattern((s:PatternState<{board:Board}>)=>({
    [UI]:<div>{s.board}<b>{s.board.version}</b><p>{s.board.note}</p>
    <button onClick={()=>s.board.mark()}>Mark</button>
    <button onClick={()=>s.board.take()}>Take</button></div>
}));
"#;
    let mut wrong = vec![];
    for button in ["Own mark", "Mark"] {
        let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
        let lock = pattern(&mut owner, space, board, 1).await;
        let made = instance(&mut owner, space, &lock, 2, &[]).await;
        let paper = pattern(&mut owner, space, page, 3).await;
        let bound = [("board", Value::Ref(made.1))];
        let paper_at = instance(&mut owner, space, &paper, 4, &bound).await;
        let view = paper.views.active["entry#Page.[UI]"];
        let mut app = Harness::visit(server.addr, &[(paper_at, view, 1)]).await;
        let marked = app.fire(0, click(button)).await.outcome;
        let taken = app.fire(0, click("Take")).await.outcome;
        let note = app.view(0).one("p").text.clone();
        assert_eq!(note, "kept gone 1 1", "{button}: {marked:?} {taken:?}");

        accepted(upgrade(&mut owner, space, &changed, &lock, 5, 1).await);
        app.wait(0, |view| view.one("b").text == "second").await;
        for _ in 0..2 {
            let taken = app.fire(0, click("Take")).await.outcome;
            let note = app.view(0).one("p").text.clone();
            if note != "kept 1" {
                wrong.push(format!("{button}: {note}: {taken:?}"));
            }
        }
        server.stop().await;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// CLIENT-53 and CLIENT-54: one press calls the note and the poll, and the note
/// calls the poll again. Each call reads what the earlier ones left in the tab,
/// and only this tab gets what they wrote.
#[tokio::test]
async fn the_calls_of_a_press_share_the_values_of_the_tab() {
    // The first engine serves one page. The directory serves the other, because
    // it asks a model.
    let model = r#"<h1>{generateText({prompt:""}).result??"idle"}</h1>"#;
    tokio::join!(calls_of_a_press(""), calls_of_a_press(model));
}

async fn calls_of_a_press(model: &str) {
    use super::gesture::{Harness, click};
    let poll = r#"
import {handler,pattern,type Default,type PatternState,type PerSession,UI} from "@commonfabric/pattern-language";
type State={sent:Default<number,0>;mark:PerSession<Default<string,"none">>;lines:PerSession<Default<{text:string}[],[]>>};
const write=handler<void,State>((_,s)=>{s.lines.push({text:"draft"});});
const take=handler<void,State>((_,s)=>{s.sent=s.sent*10+s.lines.length;for(const line of s.lines)s.lines.remove(line);s.lines.push({text:"again"});});
const count=handler<void,State>((_,s)=>{s.sent=s.lines.length;});
const flag=handler<void,State>((_,s)=>{s.mark=s.mark+" flagged";});
const empty=handler<void,State>((_,s)=>{s.sent=0;for(const line of s.lines)s.lines.remove(line);});
export const Page=pattern((s:PatternState<State>)=>({
    take:take(s), empty:empty(s), count:count(s), flag:flag(s),
    [UI]:<p><b>{s.sent}</b><i>{s.mark}</i><button onClick={write(s)}>Poll line</button></p>
}));
"#;
    let note = r#"
import {handler,type InstanceRef,pattern,type Default,type PatternState,type PerSession,UI,type Verb} from "@commonfabric/pattern-language";
type State={poll:InstanceRef<{take:Verb<void>}>;sent:Default<number,0>;mark:PerSession<Default<string,"none">>;lines:PerSession<Default<{text:string}[],[]>>};
const write=handler<void,State>((_,s)=>{s.lines.push({text:"draft"});});
const pass=handler<void,State>((_,s)=>{s.sent=s.lines.length;for(const line of s.lines)s.lines.remove(line);s.mark="passed";s.poll.take();});
export const Page=pattern((s:PatternState<State>)=>({
    pass:pass(s),
    [UI]:<p><strong>{s.sent}</strong><code>{s.mark}</code><button onClick={write(s)}>Note line</button></p>
}));
"#;
    let page = r#"
import {type Default,generateText,handler,type InstanceRef,pattern,type PatternState,type PerSession,UI,type Verb} from "@commonfabric/pattern-language";
type State={note:InstanceRef<{pass:Verb<void>}>;poll:InstanceRef<{take:Verb<void>;empty:Verb<void>;count:Verb<void>;flag:Verb<void>}>;mine:PerSession<Default<{text:string}[],[]>>};
const send=handler<void,State>((_,s)=>{s.poll.take();s.note.pass();s.mine.push({text:"sent"});});
export const Page=pattern((s:PatternState<State>)=>({
    send:send(s),
    [UI]:<main>{s.note}{s.poll}<h3>{s.mine.length}</h3><button onClick={send(s)}>Send</button>
    <button onClick={()=>s.poll.empty()}>Empty</button>
    <button onClick={()=>s.poll.count()}>Count</button><button onClick={()=>s.poll.flag()}>Flag</button>MODEL</main>
}));
"#;
    let page = &page.replace("MODEL", model);
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, poll, 1).await;
    let poll = instance(&mut owner, space, &lock, 2, &[]).await;
    let lock = pattern(&mut owner, space, note, 3).await;
    let named = [("poll", Value::Ref(poll.1))];
    let note = instance(&mut owner, space, &lock, 4, &named).await;
    let lock = pattern(&mut owner, space, page, 5).await;
    let named = [("note", Value::Ref(note.1)), ("poll", Value::Ref(poll.1))];
    let page = instance(&mut owner, space, &lock, 6, &named).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let mut app = Harness::visit(server.addr, &[(page, view, 1), (page, view, 1)]).await;
    let show = |app: &Harness, tab: usize| {
        let view = app.view(tab);
        ["strong", "code", "b", "h3"].map(|tag| view.one(tag).text.clone())
    };
    async fn press(app: &mut Harness, tab: usize, name: &str) {
        let pressed = app.fire(tab, click(name)).await.outcome;
        let committed = matches!(pressed, Some(Outcome::Committed { .. }));
        assert!(committed, "{name}: {pressed:?}");
    }
    // The page has no value of the poll yet, and draws it inside of its own view.
    for press in ["Flag"; 2].map(|name| app.submit(0, click(name))) {
        assert!(press.event.is_some());
        let answer = app.settle(press).await;
        let committed = matches!(answer.outcome, Some(Outcome::Committed { .. }));
        assert!(
            committed && answer.restated.is_none(),
            "{:?}",
            answer.outcome
        );
    }
    assert_eq!(app.view(0).one("i").text, "none flagged flagged");

    app.fire(0, click("Note line")).await;
    for tab in [0, 0, 0, 1] {
        app.fire(tab, click("Poll line")).await;
    }
    press(&mut app, 0, "Send").await;
    assert_eq!(show(&app, 0), ["1", "passed", "31", "1"]);
    app.wait(1, |view| view.one("b").text == "31").await;
    assert_eq!(show(&app, 1), ["1", "none", "31", "0"]);

    // The rows that a called verb added come with the next press, and on a new
    // session of the tab as well.
    app.reconnect_at(0, page, view).await;
    app.fire(0, click("Poll line")).await;
    press(&mut app, 0, "Send").await;
    assert_eq!(show(&app, 0), ["0", "passed", "3121", "2"]);

    // The button empties the list of the poll in this tab and in no other.
    press(&mut app, 0, "Empty").await;
    for (tab, lines) in [(0, "0"), (1, "1")] {
        press(&mut app, tab, "Count").await;
        assert_eq!(app.view(tab).one("b").text, lines);
    }

    // Nothing that a space stores changes here.
    for flags in [3, 4] {
        press(&mut app, 0, "Flag").await;
        let marks = format!("none{}", " flagged".repeat(flags));
        assert_eq!(app.view(0).one("i").text, marks);
    }

    // These presses go out before the page has any answer. The server puts in what
    // the earlier ones left.
    assert_eq!(app.view(0).one("b").text, "1");
    let presses = ["Flag", "Send", "Flag", "Send"].map(|name| app.submit(0, click(name)));
    for press in presses {
        assert!(press.event.is_some());
        let answer = app.settle(press).await;
        let committed = matches!(answer.outcome, Some(Outcome::Committed { .. }));
        assert!(
            committed && answer.restated.is_none(),
            "{:?}",
            answer.outcome
        );
    }
    let marks = app.view(0).one("i").text.clone();
    assert_eq!(marks, format!("none{}", " flagged".repeat(6)));
    assert_eq!(show(&app, 0), ["0", "passed", "10111", "4"]);
    press(&mut app, 0, "Empty").await;
    press(&mut app, 1, "Count").await;
    assert_eq!(app.view(1).one("i").text, "none");

    // A program has no tab. Its calls start with empty lists and share them, and
    // no tab gets what they leave.
    invoke_unit(&mut owner, page, "send", 7).await;
    for tab in 0..2 {
        app.wait(tab, |view| view.one("b").text == "101").await;
    }
    for (tab, lines) in [(0, "0"), (1, "1")] {
        press(&mut app, tab, "Count").await;
        assert_eq!(app.view(tab).one("b").text, lines);
    }
    server.stop().await;
}

// Handlers create notes from the page's own bundle. The page imports their plan
// as a library, and each note also runs it as an instance.
const NOTES: &str = r#"
import {handler,pattern,type Default,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
interface Card { title:string }
export const Note = pattern((s:PatternState<{title:string}>)=>({
    title:s.title, [UI]:<b>{s.title}</b>
}));
const Frame = pattern((s:PatternState<{size:number}>)=>({[UI]:<i>{s.size}</i>}));
interface State { notes:Default<{note:InstanceRef<Card>}[],[]> }
const add = handler<void,State>((_,s)=>{
    const note:InstanceRef<Card> = Note({title:"pinned"});
    s.notes.push({note});
});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),
    [UI]:<div>{s.notes.map(row=><p>{row.note}<Frame size={s.notes.length}/></p>)}</div>
}));
"#;

/// Returns how many of the page's children hold `title`.
fn children_with(reply: ServerMessage, title: &str) -> usize {
    let ServerMessage::First(first) = reply else {
        panic!("{reply:?}")
    };
    let table = &first.dictionaries.identifiers;
    let mounts = commonfabric_core_abi::resolve::mount_delivery(table, false).unwrap();
    mounts
        .windows
        .into_iter()
        .filter(|window| contains_value(&table[window.clone()], text(title)))
        .count()
}

/// Adds notes to `app` and checks that its page shows each of them.
async fn check_own_notes(server: &Server, owner: &mut Socket, app: Space, lock: &PlanLock, n: u8) {
    for count in 1..=3 {
        invoke_unit(owner, app, "add", n + count).await;
        let page = open(server, 1, app, lock).await;
        assert_eq!(children_with(page, "pinned"), usize::from(count));
    }
}

#[tokio::test]
async fn a_live_page_resolves_a_child_reference_only_on_a_negotiated_delivery() {
    use commonfabric_core_abi::Core;
    use commonfabric_core_protocol::Error;

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, NOTES, 1).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    invoke_unit(&mut owner, app, "add", 3).await;

    let url = format!("ws://{}/ws", server.addr);
    let features = vec!["base".into(), "mount-reuse".into()];
    let (tab, _) = socket::open_with_features(url, 1, socket::browser(), None, features).await;
    let view = lock.views.active["entry#Page.[UI]"];
    let (mut tab, first) =
        socket::subscription(tab, app.0.to_vec(), app.1.to_vec(), false, view).await;
    let mut core = Core::default();
    let initial = ServerMessage::First(first).encode().unwrap();
    assert!(holds(&socket::paint(&mut core, &initial), "pinned"));

    // The second note leaves the first unchanged. A relay receives an ordinary
    // frame but must tell the core that the session negotiated reuse (CONN-5).
    invoke_unit(&mut owner, app, "add", 4).await;
    let frame = timeout(LIMIT, socket::receive(&mut tab)).await.unwrap();
    let mut bytes = frame.encode().unwrap();
    assert_eq!(bytes[5], 5);
    assert_eq!(core.deliver(&bytes), Error::Encoding.reply());
    bytes[5] = 0x55;
    assert!(holds(&socket::paint(&mut core, &bytes), "pinned"));
    server.stop().await;
}

#[tokio::test]
async fn a_page_shows_instances_of_its_own_pattern_beside_a_child() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, NOTES, 1).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    check_own_notes(&server, &mut owner, app, &lock, 2).await;
    server.stop().await;
}

#[tokio::test]
async fn a_page_shows_instances_of_its_own_pattern_when_the_root_runs_it_too() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (_, lock, space) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", NOTES)], |_| {
            Default::default()
        })
        .await;
    let mut owner = server.connect(1).await;
    let app = instance(&mut owner, space, &lock, 6, &[]).await;
    check_own_notes(&server, &mut owner, app, &lock, 6).await;
    server.stop().await;
}

/// Subscribes to a view and waits until it shows `expected`.
async fn sees(server: &Server, viewer: u8, app: Space, view: u32, expected: &str) {
    let reader = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
    let (space, instance) = (app.0.to_vec(), app.1.to_vec());
    let (mut reader, first) = socket::subscription(reader, space, instance, false, view).await;
    if !contains_value(&first.rows, text(expected)) {
        updates(&mut reader, expected).await;
    }
}

// PLAN-12. The marker of `hidden` is private to the owner, and the marker of
// `open` is not. An update that removes one request leaves the other its own.
#[tokio::test]
async fn a_request_keeps_its_readers_when_an_update_removes_another() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = |hidden: &str, output: &str| {
        format!(
            r#"
import {{handler,once,pattern,UI,type Confidential,type CurrentPrincipal,type Default,type PatternState}} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T,readonly [{{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}}]>;
type State = {{secret:Private<Default<string,"">>;kept:Private<Default<string,"">>;log:Default<string,"">}};
const keep = handler<{{text:string}},State>(({{text}},s)=>{{s.kept=text;}});
const say = handler<{{text:string}},State>(({{text}},s)=>{{s.log=`${{s.log}}${{text}};`;}});
const start = handler<void,State>((_,s)=>{{s.log="start;";}});
export const Page = pattern((s:PatternState<State>)=>{{
    const store = keep(s);
    const speak = say(s);
    {hidden}
    const open = once(speak,{{text:"hello"}});
    return {{start:start(s),store,speak,{output}open:open.pending?"waiting":"done",[UI]:<p>{{s.log}}</p>}};
}});
"#
        )
    };
    let both = source(
        "const hidden = once(store,{text:s.secret});",
        r#"hidden:hidden.pending?"waiting":"done","#,
    );
    let before = pattern(&mut owner, target, &both, 1).await;
    let app = instance(&mut owner, target, &before, 2, &[]).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, target, 3, grant).await;
    // Only a commit that writes a row lets a request run (EFFECT-61).
    invoke_unit(&mut owner, app, "start", 5).await;
    let view = |lock: &PlanLock, name: &str| lock.views.active[&format!("entry#Page.{name}")];
    let (hidden, open) = (view(&before, "hidden"), view(&before, "open"));
    for (viewer, view) in [(1, hidden), (1, open), (2, open)] {
        sees(&server, viewer, app, view, "done").await;
    }
    // This person may not know that the owner's request was sent (LANG-136).
    sees(&server, 2, app, hidden, "waiting").await;
    let mut reader = server.connect(2).await;

    let updated = upgrade(&mut owner, target, &source("", ""), &before, 4, 1).await;
    let SaveResult::Accepted { lock, .. } = updated else {
        panic!("{updated:?}")
    };
    let after = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let marker = |name: &str| format!("entry#Page/const:{name}");
    let markers = |lock: &PlanLock, name: &str| {
        let relations = lock.relations.active.iter();
        let own = relations.filter(|(path, _)| path.starts_with(&marker(name)));
        own.map(|(_, id)| *id).collect::<Vec<_>>()
    };
    assert_eq!(markers(&after, "open"), markers(&before, "open"));
    assert!(markers(&after, "hidden").is_empty());
    for id in markers(&before, "hidden") {
        assert!(after.relations.retired.contains(&id));
    }
    for viewer in [1, 2] {
        sees(&server, viewer, app, view(&after, "open"), "done").await;
        sees(&server, viewer, app, view(&after, "[UI]"), "start;hello;").await;
    }
    assert_hidden(&mut reader, app, hidden).await;
    server.stop().await;
}

/// Declares a list whose rows have a column for each kind of plain content.
const TABLE: &str = r#"
import {pattern,type PatternState,type Principal,UI} from "@commonfabric/pattern-language";
type Item = {title:string; who:Principal; meta:{a:string;b?:string}; tags:string[]; n:number};
export const Page = pattern((s:PatternState<{items:Item[]}>,{viewer})=>({
  mine:s.items.filter(item=>item.who===viewer).map(item=>({title:item.title})),
  [UI]:<div>{s.items.map(item=><p>{item.title}</p>)}</div>
}));
"#;

#[tokio::test]
async fn a_list_row_must_have_the_content_that_its_columns_declare() {
    use commonfabric_core_ir::plan::{FieldId, RelationId, TypeDef};
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let shaped = Shaped::new(&mut owner, target).await;
    let lock = pattern(&mut owner, target, TABLE, 1).await;
    let plan = compiled(TABLE, &lock);
    let relation = lock.relations.active["entry#Page.items"];
    let column = |name: &str| lock.fields[&relation].active[name];
    let ty = |name: &str| {
        plan.relations[&RelationId(relation)].fields[&FieldId(column(name))]
            .ty
            .ty
    };
    let row: std::collections::BTreeMap<_, _> = ["title", "who", "meta", "tags", "n"]
        .map(|name| (column(name), sample(&plan.types, ty(name))))
        .into();
    let create = |n: u8, name: &str, value: Value| {
        let mut row = row.clone();
        row.insert(column(name), value);
        let items = Value::Array(vec![Some(Value::Record(row))]);
        let input = lock.exports.active["input:entry#Page.items"];
        let mut request = instantiate(target, &lock, [(input, items)].into());
        request.client_event_id = vec![n; 32];
        request
    };
    let TypeDef::Record { fields } = &plan.types[ty("meta").0 as usize] else {
        panic!()
    };
    let (&a, _) = fields.iter().find(|(_, field)| !field.optional).unwrap();
    let (&b, _) = fields.iter().find(|(_, field)| field.optional).unwrap();
    let record = |fields: &[(u32, Value)]| Value::Record(fields.iter().cloned().collect());
    let calls = [
        ("text that is no identity", "who", text("nobody")),
        (
            "bytes that are no identity",
            "who",
            Value::Opaque(b"nobody".to_vec()),
        ),
        ("a record without a required member", "meta", record(&[])),
        (
            "a record with an unknown member",
            "meta",
            record(&[(a, text("a")), (99, text("b"))]),
        ),
        (
            "a record with a member of another type",
            "meta",
            record(&[(a, text("a")), (b, Value::Unit)]),
        ),
        ("an array with a gap", "tags", Value::Array(vec![None])),
        (
            "an array with an item of another type",
            "tags",
            Value::Array(vec![Some(Value::Unit)]),
        ),
        ("text for a number", "n", text("1")),
        ("no text", "title", Value::Unit),
    ]
    .into_iter()
    .zip(20..)
    .map(|((kind, name, value), n)| (kind.into(), create(n, name, value), ReasonClass::Invalid))
    .collect();
    let server = expect_refusals(dir.path(), server, &shaped, calls).await;
    let mut owner = server.connect(1).await;
    // Both forms of an identity are stored in one form.
    let bytes = did(&id(2)).as_bytes().to_vec();
    let mut apps = Vec::new();
    for (n, who) in [(40, principal(2)), (41, Value::Opaque(bytes))] {
        let reply = invoke(&mut owner, create(n, "who", who)).await;
        let Value::Bytes(app) = result(&reply) else {
            panic!("{reply:?}")
        };
        apps.push((target.0, app.as_slice().try_into().unwrap()));
    }
    drop(owner);
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut reader = server.connect(2).await;
    let mine = lock.views.active["entry#Page.mine"];
    for app in apps {
        assert_value(&rows(&mut reader, app, mine, None).await, text("kept"));
        shows(open(&server, 2, app, &lock).await, "kept");
    }
    server.stop().await;
}

#[tokio::test]
async fn a_root_stores_an_identity_that_arrives_as_text() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern,handler,type PatternState,type Principal,UI} from "@commonfabric/pattern-language";
type State = {title:string; owner:Principal};
const rename = handler<{},Pick<State,"title">>((_,s)=>{s.title="renamed";});
export const Page = pattern((s:PatternState<State>,{viewer})=>({
  title:s.title, mine:viewer===s.owner, rename:rename(s), [UI]:<p>{s.title}</p>
}));
"#;
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", source)], |lock| {
            let input = |name: &str| lock.exports.active[&format!("input:entry#Page.{name}")];
            [
                (input("title"), text("first")),
                (input("owner"), principal(2)),
            ]
            .into()
        })
        .await;
    let Value::Bytes(app) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (target.0, app.as_slice().try_into().unwrap());
    let mine = lock.views.active["entry#Page.mine"];
    let mut writer = server.connect(2).await;
    assert_value(&rows(&mut writer, app, mine, None).await, Value::Bool(true));
    invoke_unit(&mut writer, app, "rename", 14).await;
    drop(writer);
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    shows(open(&server, 2, app, &lock).await, "renamed");
    let mut reader = server.connect(2).await;
    assert_value(&rows(&mut reader, app, mine, None).await, Value::Bool(true));
    server.stop().await;
}

#[tokio::test]
async fn a_label_that_a_caller_may_not_use_has_one_answer() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let shaped = Shaped::new(&mut owner, target).await;
    drop(owner);
    server.stop().await;
    let class = |n: u8| {
        let data = sharded_path(&dir.path().join("directory/data"), target.0);
        let mut store = Store::open(data.join("space.sqlite")).unwrap();
        let label = Label {
            confidentiality: vec![vec![Atom::User(did(&id(n)))]],
            ..Default::default()
        };
        LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| tx.intern_class(label))
            .unwrap()
    };
    let (own, other) = (class(1), class(2));
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let labeled =
        |class: u32| Value::Record([(1, text("labeled")), (2, Value::Int(class.into()))].into());
    for (n, class) in [(20, other), (22, other + 100)] {
        for call in [
            shaped.bind(n, "title", labeled(class)),
            shaped.create(n + 1, "title", labeled(class)),
        ] {
            let reply = invoke(&mut owner, call).await;
            assert_eq!(refusal(&reply), ReasonClass::NotFound, "{class}");
        }
    }
    let reply = invoke(&mut owner, shaped.bind(24, "title", labeled(own))).await;
    assert_eq!(result(&reply), &Value::Unit);
    shows(open(&server, 1, shaped.app, &shaped.lock).await, "labeled");
    server.stop().await;
}

// EFFECT-56. A row holds a file only in the space that stores its bytes.
#[tokio::test]
async fn a_file_stays_in_the_space_that_stores_it() {
    use commonfabric_core_store::schema::{BlobRef, RelationKey};
    let (dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    let source = r#"
import {pattern,handler,type BlobRef,type PatternState,UI} from "@commonfabric/pattern-language";
type State = {title:string;file?:BlobRef};
const rename = handler<{},Pick<State,"title">>((_,s)=>{s.title="renamed";});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, file:s.title === "none" ? undefined : s.file, rename:rename(s), [UI]:<p>{s.title}</p>
}));
"#;
    let keeper = r#"
import {pattern,handler,type BlobRef,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type State = {title:string;file?:BlobRef;card:InstanceRef<{title:string;file?:BlobRef}>};
const keep = handler<{},State>((_,s)=>{s.file=s.card.file;});
const copy = handler<{},State>((_,s)=>{s.title=s.card.title;});
const rename = handler<{},Pick<State,"title">>((_,s)=>{s.title="renamed";});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, keep:keep(s), copy:copy(s), rename:rename(s), [UI]:<p>{s.title}</p>
}));
"#;
    let there = pattern(&mut owner, middle, source, 1).await;
    let holder = instance(&mut owner, middle, &there, 2, &[("title", text("holder"))]).await;
    invoke_unit(&mut owner, holder, "rename", 5).await;
    let here = pattern(&mut owner, near, keeper, 3).await;
    let inputs = [("title", text("kept")), ("card", address(&server, holder))];
    let app = instance(&mut owner, near, &here, 4, &inputs).await;
    drop(owner);
    server.stop().await;
    {
        let data = sharded_path(&dir.path().join("spaces/data"), middle.0);
        let mut store = Store::open(data.join("space.sqlite")).unwrap();
        let relation = there.relations.active["entry#Page/PerSpace"];
        let key = RelationKey {
            lineage: commonfabric_core_ir::plan::LineageId(
                hex::decode(&there.lineage).unwrap().try_into().unwrap(),
            ),
            relation: commonfabric_core_ir::plan::RelationId(relation),
        };
        let mut row = store.read(|s| s.scan_relation(key)).unwrap().pop().unwrap();
        let file = BlobRef {
            space: middle.0,
            hash: content_hash(b"picture"),
            media_type: "image/png".into(),
            size: 7,
            upload: None,
        };
        let field = there.fields[&relation].active["file"];
        row.fields.insert(field, Value::Blob(Box::new(file)));
        store.write(|w| w.upsert(key, &row)).unwrap();
    }
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    // The label of the other space keeps both values out of this one.
    for (name, n) in [("copy", 7), ("keep", 8)] {
        let call = unit_event(&mut owner, app, name, n).await;
        let reply = invoke(&mut owner, call).await;
        assert_eq!(refusal(&reply), ReasonClass::Label, "{name}");
    }
    invoke_unit(&mut owner, app, "rename", 9).await;
    shows(open(&server, 2, app, &here).await, "renamed");
    server.stop().await;
}

// STORE-83 bounds one commit. A call that needs more is refused as a whole.
#[tokio::test]
async fn a_call_that_needs_too_many_pages_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = r#"
import {pattern,handler,type PatternState,UI} from "@commonfabric/pattern-language";
type State = {title:string};
const rename = handler<{},State>((_,s)=>{s.title="renamed "+s.title;});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, rename:rename(s), [UI]: <p>{s.title}</p>
}));
"#;
    let lock = pattern(&mut owner, target, source, 1).await;
    let app = instance(&mut owner, target, &lock, 2, &[("title", text("first"))]).await;
    invoke_unit(&mut owner, app, "rename", 3).await;
    let branches = [
        fork(&mut owner, target, 2, 4).await,
        fork(&mut owner, target, 2, 5).await,
    ];
    drop(owner);
    server.stop().await;
    // A new instance, a change to the space, a new plan, a changed row and a
    // save on a branch each write more than a commit may.
    limit_commits(
        dir.path(),
        target,
        &[
            "INSERT ON instances",
            "INSERT ON space_admin",
            "INSERT ON change_index",
            "INSERT ON plans",
            "INSERT ON meta WHEN NEW.k LIKE 'branch/%'",
        ],
    );
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let title = lock.exports.active["input:entry#Page.title"];
    let create = |n: u8| {
        let mut request = instantiate(target, &lock, [(title, text("second"))].into());
        request.client_event_id = vec![n; 32];
        request
    };
    let remove = |n: u8| event(target, n, SpaceVerbId::Remove, one(app.1), None);
    let undo = |n: u8| event(target, n, SpaceVerbId::Undo, one([3; 32]), None);
    let bind = |n: u8| {
        let values = [
            (1, Value::Bytes(app.1.to_vec())),
            (2, Value::Int(title.into())),
            (3, text("bound")),
        ];
        let args = arguments(&values.into()).unwrap();
        event(target, n, SpaceVerbId::Bind, args, None)
    };
    let number = |n: u8, verb, value: u64| event(target, n, verb, one(value.to_le_bytes()), None);
    let calls = [
        number(36, SpaceVerbId::Recover, 2),
        create(20),
        remove(30),
        undo(31),
        bind(32),
        number(33, SpaceVerbId::Branch, 2),
        number(34, SpaceVerbId::Discard, branches[0]),
        number(35, SpaceVerbId::Merge, branches[1]),
    ];
    // The same calls again answer from their receipts.
    for _ in 0..2 {
        for call in calls.clone() {
            let reply = invoke(&mut owner, call).await;
            assert_eq!(refusal(&reply), ReasonClass::Budget);
        }
        let update = SourceMessage::SavePattern {
            request_id: 4,
            space: target.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Update,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), source.replace("p>", "b>"))].into(),
                lock: Some(lock.to_json().unwrap().into_bytes()),
            },
        };
        let mut edit = options(42, Condition::ExpectedRevision(1));
        edit.branch = Some(branches[0]);
        let first = options(21, Condition::First);
        for (saved, about) in [
            save(&mut owner, target, LIST, None, first).await,
            save_message(&mut owner, update, edit).await,
        ] {
            let SaveResult::Rejected { diagnostics } = saved else {
                panic!("{saved:?}")
            };
            assert_eq!(diagnostics[0].rule, "commit-pages");
            assert_eq!(about.report.unwrap().refusal.as_deref(), Some("budget"));
        }
        shows(open(&server, 1, app, &lock).await, "renamed first");
    }
    drop(owner);
    server.stop().await;
    limit_commits(dir.path(), target, &[]);
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let reply = invoke(&mut owner, create(20)).await;
    assert_eq!(refusal(&reply), ReasonClass::Budget);
    let reply = invoke(&mut owner, create(22)).await;
    assert!(matches!(result(&reply), Value::Bytes(_)), "{reply:?}");
    pattern(&mut owner, target, LIST, 23).await;
    let undone = invoke(&mut owner, undo(24)).await;
    assert!(matches!(result(&undone), Value::Record(_)), "{undone:?}");
    fork(&mut owner, target, 2, 25).await;
    for call in [bind(26), number(27, SpaceVerbId::Discard, branches[0])] {
        let reply = invoke(&mut owner, call).await;
        assert_eq!(result(&reply), &Value::Unit);
    }
    let merged = invoke(&mut owner, number(28, SpaceVerbId::Merge, branches[1])).await;
    assert_merge(result(&merged), &[]);
    let recovery = number(40, SpaceVerbId::Recover, 2);
    let recovered = invoke(&mut owner, recovery).await;
    assert!(
        matches!(result(&recovered), Value::Record(_)),
        "{recovered:?}"
    );
    let removed = invoke(&mut owner, remove(41)).await;
    assert_eq!(result(&removed), &Value::Unit);
    server.stop().await;
}

/// Branches a space at one of its batches.
async fn fork(owner: &mut Socket, target: Space, batch: u64, n: u8) -> u64 {
    let args = one(batch.to_le_bytes());
    let frame = invoke(owner, event(target, n, SpaceVerbId::Branch, args, None)).await;
    let Value::Bytes(id) = result(&frame) else {
        panic!("{frame:?}")
    };
    u64::from_le_bytes(id.as_slice().try_into().unwrap())
}

/// Makes each of these statements write more than a commit may, in a space of
/// a server that has stopped. The statements of an earlier call end.
pub(super) fn limit_commits(dir: &Path, space: Space, statements: &[&str]) {
    let data = sharded_path(&dir.join("directory/data"), space.0);
    let db = rusqlite::Connection::open(data.join("space.sqlite")).unwrap();
    let mut old = db
        .prepare("SELECT name FROM sqlite_schema WHERE type='trigger' AND name LIKE 'large_%'")
        .unwrap();
    let old = old
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    for name in old {
        db.execute_batch(&format!("DROP TRIGGER {name};")).unwrap();
    }
    db.execute_batch("DROP TABLE IF EXISTS padding;").unwrap();
    if !statements.is_empty() {
        db.execute_batch("CREATE TABLE padding(data BLOB);")
            .unwrap();
    }
    let size = i64::from(commonfabric_core_store::binding::COMMIT_PAGES) * 4096;
    for (n, statement) in statements.iter().enumerate() {
        db.execute_batch(&format!(
            "CREATE TRIGGER large_{n} AFTER {statement} BEGIN
                 INSERT INTO padding VALUES(zeroblob({size}));
             END;"
        ))
        .unwrap();
    }
}

// LIFE-23. Each step of a merge can be refused, also for its size (STORE-83).
#[tokio::test]
async fn a_merge_refuses_a_step_that_needs_too_many_pages() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let lock = pattern(&mut owner, target, CARD, 1).await;
    let app = instance(&mut owner, target, &lock, 2, &[("title", text("first"))]).await;
    let spare = instance(&mut owner, target, &lock, 3, &[("title", text("spare"))]).await;
    let branch = fork(&mut owner, target, 3, 4).await;
    let remove = |n: u8| event(target, n, SpaceVerbId::Remove, one(spare.1), None);
    let scoped = ClientMessage::Event(remove(5))
        .encode_scoped(Some(branch))
        .unwrap();
    let reply = exchange(&mut owner, scoped).await;
    let removed = FrameMessage::decode_batch(&reply).unwrap().0;
    assert_eq!(result(&removed), &Value::Unit);
    let source = CARD.replace("<p>", "<b>").replace("</p>", "</b>");
    let update = SourceMessage::SavePattern {
        request_id: 4,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source)].into(),
            lock: Some(lock.to_json().unwrap().into_bytes()),
        },
    };
    let mut edit = options(6, Condition::ExpectedRevision(1));
    edit.branch = Some(branch);
    let (_, saved) = save_message(&mut owner, update.clone(), edit).await;
    assert_eq!(saved.revision, Some(2));
    drop(owner);
    server.stop().await;
    // Neither the result of the merge nor a new instance changes these rows.
    let removal = "INSERT ON space_admin WHEN instr(NEW.change, CAST('Remove' AS BLOB))";
    limit_commits(dir.path(), target, &[removal, "INSERT ON plans"]);
    let merge = event(
        target,
        7,
        SpaceVerbId::Merge,
        one(branch.to_le_bytes()),
        None,
    );
    let budget = Some(ReasonClass::Budget);
    let mut replies = vec![];
    for n in 0..2 {
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let merged = invoke(&mut owner, merge.clone()).await;
        // The space goes on with what it had.
        shows(open(&server, 1, app, &lock).await, "first");
        shows(open(&server, 1, spare, &lock).await, "spare");
        let more = [("title", text("more"))];
        instance(&mut owner, target, &lock, 10 + n, &more).await;
        assert_merge(result(&merged), &[budget, budget]);
        replies.push(merged.replies);
        drop(owner);
        server.stop().await;
    }
    assert_eq!(replies[0], replies[1]);
    limit_commits(dir.path(), target, &[]);
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let removed = invoke(&mut owner, remove(8)).await;
    assert_eq!(result(&removed), &Value::Unit);
    let edit = options(9, Condition::ExpectedRevision(1));
    let (_, saved) = save_message(&mut owner, update, edit).await;
    assert_eq!(saved.revision, Some(2));
    server.stop().await;
}

#[tokio::test]
#[ignore = "opening a page does not store the labels of the instances that it draws yet"]
async fn a_page_draws_a_private_field_of_a_board_that_nobody_has_opened() {
    let board = r#"
import {pattern,type Confidential,type CurrentPrincipal,type Default,type PatternState,type PerUser,UI} from "@commonfabric/pattern-language";
type Own=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
type State={free:Default<string,"in use">;own:PerUser<Confidential<Default<string,"private">,Own>>};
export const Page=pattern((s:PatternState<State>)=>({free:s.free,[UI]:<p>{s.free}<i>{s.own}</i></p>}));
"#;
    let page = r#"
import {type InstanceRef,pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page=pattern((s:PatternState<{board:InstanceRef<{free:string}>}>)=>({[UI]:<div><b>{s.board.free}</b>{s.board}</div>}));
"#;
    let (_dir, server, mut owner, [space, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, space, board, 1).await;
    let board = instance(&mut owner, space, &lock, 2, &[]).await;
    let lock = pattern(&mut owner, space, page, 3).await;
    let bound = [("board", Value::Ref(board.1))];
    let page = instance(&mut owner, space, &lock, 4, &bound).await;
    shows(open(&server, 1, page, &lock).await, "in use");
    server.stop().await;
}

const NOTE: &str = r#"
import {pattern,handler,type PatternState,UI} from "@commonfabric/pattern-language";
type State = {title:string};
const rename = handler<{title:string},State>(({title},s)=>{s.title=title;});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, rename:rename(s), [UI]: <p>{s.title}</p>
}));
"#;

/// A front page that reads a field of the instance that its owner chose.
const FRONT: &str = r#"
import {handler,pattern,type InstanceRef,type PatternState,type RequiresOwner,UI} from "@commonfabric/pattern-language";
type Titled = {title:string};
type State = {shown?:InstanceRef<Titled>};
const show = handler<RequiresOwner<{shown:InstanceRef<Titled>}>,State>(({shown},s)=>{s.shown=shown;});
export const Page = pattern((s:PatternState<State>)=>({
    title:"front", show:show(s),
    [UI]: <section><p>Hello you</p>{s.shown === undefined ? null : <p>{s.shown.title}</p>}</section>
}));
"#;

/// A [`FRONT`] page and the note that it can show.
struct Front {
    server: Server,
    client: commonfabric_core_client::Client,
    /// The page's space and the note's.
    spaces: [Space; 2],
    app: Space,
    page: PlanLock,
    note: Space,
    card: PlanLock,
}

impl Front {
    /// Installs a [`FRONT`] page as an ordinary instance or as the root of its space.
    /// The note is in the same space, or `elsewhere`. Person 2 reads both.
    async fn new(dir: &Path, source: &str, note: &str, rooted: bool, elsewhere: bool) -> Self {
        let server = Server::start(dir, 99).await;
        let modules = [("main.tsx", source)];
        let none = |_: &PlanLock| Default::default();
        let (made, page, space) =
            install_instance(&server, 10, "main.tsx", &modules, none, rooted).await;
        let Value::Bytes(app) = result(&made) else {
            panic!("{made:?}")
        };
        let app = (space.0, app.as_slice().try_into().unwrap());
        let mut owner = server.connect(1).await;
        let mut place = space;
        if elsewhere {
            place = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
            let grant = SpaceVerb::Grant(person(2), Role::Reader);
            commit(&mut owner, place, 4, grant).await;
        }
        let card = pattern(&mut owner, place, note, 5).await;
        let note = instance(&mut owner, place, &card, 6, &[("title", text("first"))]).await;
        let client = Self::client(&server, dir).await;
        Self {
            server,
            client,
            spaces: [space, place],
            app,
            page,
            note,
            card,
        }
    }

    /// Makes another note beside the first one.
    async fn another(&self, title: &str, n: u8) -> Space {
        let mut owner = self.server.connect(1).await;
        instance(
            &mut owner,
            self.spaces[1],
            &self.card,
            n,
            &[("title", text(title))],
        )
        .await
    }

    async fn client(server: &Server, dir: &Path) -> commonfabric_core_client::Client {
        use commonfabric_core_client::{Client, Credentials, Journal};
        let credentials = Credentials {
            signer: key(1),
            chain: vec![],
            scope: None,
            deployment: Some(key(99).did().clone()),
        };
        let url = format!("ws://{}", server.addr);
        let journal = Journal(dir.join("journal"));
        Client::connect(&url, Arc::new(credentials), journal, None)
            .await
            .unwrap()
    }

    fn at(&self, app: Space, path: &[&str]) -> commonfabric_core_client::Address {
        use commonfabric_core_client::{Entity, at, parse_lenient};
        let base = format!("cf://{}/{}", self.server.addr, did(&app.0));
        let path = path.iter().map(|&part| part.into()).collect();
        at(
            &parse_lenient(&base, None).unwrap(),
            Entity::Row(app.1),
            path,
        )
        .unwrap()
    }

    /// Calls a verb as the owner of both spaces.
    async fn call(&mut self, app: Space, verb: &str, args: serde_json::Value, n: u8) {
        let verb = self.at(app, &[verb]);
        let mut confirm = |_: &serde_json::Value| Ok(false);
        let call = self.client.call(&verb, args, [n; 32], &mut confirm);
        let reply = call.await.unwrap();
        assert_eq!(reply["status"], "committed", "{reply}");
    }

    async fn show_note(&mut self, n: u8) {
        self.show(self.app, self.note, n).await;
    }

    /// Has a [`FRONT`] page show another instance.
    async fn show(&mut self, app: Space, shown: Space, n: u8) {
        let shown = self.at(shown, &[]).to_string();
        let args = serde_json::json!({ "shown": shown });
        self.call(app, "show", args, n).await;
    }

    async fn rename(&mut self, title: &str, n: u8) {
        let args = serde_json::json!({ "title": title });
        self.call(self.note, "rename", args, n).await;
    }

    async fn open(&self, viewer: u8) -> ServerMessage {
        open(&self.server, viewer, self.app, &self.page).await
    }

    /// Opens the page and returns it with its first message.
    async fn read(&self, viewer: u8) -> (Socket, FirstMessage) {
        let reader = socket::authenticate_url(format!("ws://{}/ws", self.server.addr), viewer);
        socket::subscription(
            reader.await,
            self.app.0.to_vec(),
            self.app.1.to_vec(),
            false,
            self.page.views.active["entry#Page.[UI]"],
        )
        .await
    }

    /// Returns the page that a reader gets who already holds `positions` of it.
    async fn resumed(
        &self,
        viewer: u8,
        positions: commonfabric_core_protocol::protocol::Positions,
    ) -> (Socket, ServerMessage) {
        let url = format!("ws://{}/ws", self.server.addr);
        let mut tab = socket::authenticate_url(url, viewer).await;
        let view = self.page.views.active["entry#Page.[UI]"];
        let request = subscription(self.app.0, self.app.1, view);
        let Ok(ClientMessage::Subscribe(mut request)) = ClientMessage::decode(&request) else {
            panic!("a subscription")
        };
        request.positions = Some(positions);
        let request = ClientMessage::Subscribe(request).encode().unwrap();
        let reply = open_view(&mut tab, request).await;
        (tab, reply)
    }

    /// Starts the server again for each viewer and returns the page that they get.
    async fn restarted<const N: usize>(self, dir: &Path, viewers: [u8; N]) -> [ServerMessage; N] {
        self.restarted_after(dir, viewers, || {}).await
    }

    /// The same, with a `change` while no server runs.
    async fn restarted_after<const N: usize>(
        self,
        dir: &Path,
        viewers: [u8; N],
        change: impl FnOnce(),
    ) -> [ServerMessage; N] {
        let Self {
            server,
            client,
            app,
            page,
            ..
        } = self;
        drop(client);
        server.stop().await;
        change();
        let mut pages = vec![];
        for viewer in viewers {
            let server = Server::start(dir, 99).await;
            pages.push(open(&server, viewer, app, &page).await);
            server.stop().await;
        }
        pages.try_into().unwrap()
    }
}

/// Runs a case for an ordinary page and for a root, with the other instance in
/// the page's space and in another one.
pub(super) async fn each_front<F: Future<Output = ()> + 'static>(case: impl Fn(bool, bool) -> F) {
    each_case("another space", case).await;
}

/// Runs a case for an ordinary page and for a root, without and with `second`.
async fn each_case<F: Future<Output = ()> + 'static>(second: &str, case: impl Fn(bool, bool) -> F) {
    let mut failed = vec![];
    for (rooted, other) in [(false, false), (false, true), (true, false), (true, true)] {
        // The client's call stays on its thread.
        let local = tokio::task::LocalSet::new();
        let run = local.spawn_local(case(rooted, other));
        if local.run_until(run).await.is_err() {
            failed.push((rooted, other));
        }
    }
    assert!(failed.is_empty(), "(root, {second}): {failed:?}");
}

/// [`FRONT`], or the same page with a text editor.
fn front_page(editing: bool) -> String {
    if editing {
        editing_front()
    } else {
        FRONT.into()
    }
}

/// Waits until an open page shows `expected`.
async fn page_shows(reader: &mut Socket, expected: &str) {
    let shown = async {
        loop {
            let ServerMessage::Frame(frame) = socket::receive(reader).await else {
                panic!("the page ended")
            };
            let mut deltas = frame.deltas.iter();
            if deltas.any(|d| contains_value(&d.delta, text(expected))) {
                return;
            }
        }
    };
    timeout(LIMIT, shown).await.expect(expected);
}

/// A [`FRONT`] page with a text editor.
fn editing_front() -> String {
    let source = FRONT
        .replace("UI}", "type Default,type Text,UI}")
        .replace("type State = {", "type State = {body:Default<Text,\"\">,")
        .replace("<section>", "<section><cf-code-editor $value={s.body}/>");
    assert_eq!(source.matches("body").count(), 2);
    source
}

#[tokio::test]
async fn a_root_reads_another_instance_as_an_ordinary_instance_does() {
    each_front(|rooted, elsewhere| reads_and_follows(FRONT.into(), rooted, elsewhere)).await;
}

#[tokio::test]
async fn a_page_with_a_text_editor_reads_another_instance() {
    each_front(|rooted, elsewhere| reads_and_follows(editing_front(), rooted, elsewhere)).await;
}

async fn reads_and_follows(source: String, rooted: bool, elsewhere: bool) {
    let dir = tempfile::tempdir().unwrap();
    let mut front = Front::new(dir.path(), &source, NOTE, rooted, elsewhere).await;
    let (mut early, _) = front.read(2).await;
    // The page does not show the note yet, so this changes nothing on it.
    front.rename("draft", 18).await;
    front.rename("first", 19).await;
    front.show_note(20).await;
    page_shows(&mut early, "first").await;
    shows(front.open(1).await, "first");
    let (mut reader, first) = front.read(2).await;
    assert_value(&first.rows, text("first"));
    front.rename("second", 21).await;
    page_shows(&mut early, "second").await;
    page_shows(&mut reader, "second").await;
    drop((early, reader));
    let [page] = front.restarted(dir.path(), [2]).await;
    shows(page, "second");
}

// A page shows the card that it names no matter when it was bound, and a wrapper
// reads like the card behind it.
#[tokio::test]
async fn a_page_shows_a_card_whenever_it_was_connected() {
    let card = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title}));
"#;
    let page = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string}>;
type State = {card?:Card;body:Default<Text,"">};
const connect = handler<{card:Card},Pick<State,"card">>(({card},s)=>{s.card=card;});
export const Page = pattern((s:PatternState<State>)=>({
    connect:connect(s),
    [UI]:<div>EDITOR<p>{s.card===undefined?"none":isUnavailable(s.card.title)?"gone":s.card.title}</p></div>
}));
"#;
    let mut wrong = vec![];
    for editor in ["", "<cf-code-editor $value={s.body}/>"] {
        for wrapped in [false, true] {
            let (dir, server, mut owner, [near, ..]) = three_spaces().await;
            let cards = pattern(&mut owner, near, card, 1).await;
            let mut shown =
                instance(&mut owner, near, &cards, 2, &[("title", text("first"))]).await;
            if wrapped {
                let wrappers =
                    pattern(&mut owner, near, &wrapping("{title:string}", false), 3).await;
                let card = [("card", Value::Ref(shown.1))];
                shown = instance(&mut owner, near, &wrappers, 4, &card).await;
            }
            let page = pattern(&mut owner, near, &page.replace("EDITOR", editor), 5).await;
            for (n, when) in (6..).zip(["at creation", "before it opened", "while it was open"]) {
                let card = [("card", Value::Ref(shown.1))];
                let bound = if n == 6 { &card[..] } else { &[] };
                let app = instance(&mut owner, near, &page, n, bound).await;
                if n == 7 {
                    call_connect(&server, dir.path(), near, app, shown).await;
                }
                // A browser's session. A program's session does not draw the page.
                let url = format!("ws://{}/ws", server.addr);
                let mut tab = socket::authenticate_url(url, 1).await;
                let view = page.views.active["entry#Page.[UI]"];
                let reply = open_view(&mut tab, subscription(app.0, app.1, view)).await;
                let ServerMessage::First(first) = reply else {
                    panic!("{reply:?}")
                };
                let mut seen = contains_value(&first.rows, text("first"));
                if n == 8 {
                    assert_value(&first.rows, text("none"));
                    call_connect(&server, dir.path(), near, app, shown).await;
                    page_shows(&mut tab, "first").await;
                    seen = true;
                }
                let again = open(&server, 1, app, &page).await;
                let again = matches!(&again, ServerMessage::First(first)
                    if contains_value(&first.rows, text("first")));
                if !seen || !again {
                    wrong.push((editor, wrapped, when, seen, again));
                }
            }
            server.stop().await;
        }
    }
    assert!(
        wrong.is_empty(),
        "(editor, wrapped, connected, first, again): {wrong:#?}"
    );
}

// Nothing in the space is bound to an instance of the second card's pattern before.
#[tokio::test]
async fn a_page_with_a_text_editor_shows_a_card_of_another_pattern_instead_of_its_first() {
    let page = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string}>;
type State = {card:Card;body:Default<Text,"">};
const connect = handler<{card:Card},Pick<State,"card">>(({card},s)=>{s.card=card;});
export const Page = pattern((s:PatternState<State>)=>({
    connect:connect(s),
    [UI]:<div><cf-code-editor $value={s.body}/><p>{isUnavailable(s.card.title)?"gone":s.card.title}</p></div>
}));
"#;
    for wrapped in [false, true] {
        let (dir, server, mut owner, [near, ..]) = three_spaces().await;
        let notes = pattern(&mut owner, near, NOTE, 1).await;
        let first = instance(&mut owner, near, &notes, 2, &[("title", text("first"))]).await;
        let mut second = instance(&mut owner, near, &notes, 3, &[("title", text("second"))]).await;
        let other = if wrapped {
            wrapping("{title:string}", false)
        } else {
            NOTE.replace("title:s.title,", "title:s.title, second:true,")
        };
        let others = pattern(&mut owner, near, &other, 4).await;
        let input = if wrapped {
            ("card", Value::Ref(second.1))
        } else {
            ("title", text("second"))
        };
        second = instance(&mut owner, near, &others, 5, &[input]).await;
        let page = pattern(&mut owner, near, page, 6).await;
        let card = [("card", Value::Ref(first.1))];
        let app = instance(&mut owner, near, &page, 7, &card).await;
        shows(open(&server, 1, app, &page).await, "first");
        call_connect(&server, dir.path(), near, app, second).await;
        shows(open(&server, 1, app, &page).await, "second");
        server.stop().await;
    }
}

// The wrapper is the only instance of the page's space that the page leads to.
#[tokio::test]
async fn a_root_reads_the_own_field_of_a_wrapper_whose_instance_is_elsewhere() {
    each_case("text editor", |rooted, editing| async move {
        if !rooted && !editing {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let source = front_page(editing)
            .replace("{title:string}", "{own:string}")
            .replace("{s.shown.title}", "{s.shown.own}");
        let mut front = Front::new(dir.path(), &source, NOTE, rooted, true).await;
        let mut owner = front.server.connect(1).await;
        let place = front.spaces[0];
        let lock = pattern(&mut owner, place, PASSING, 30).await;
        let note = text(&front.at(front.note, &[]).to_string());
        let passing = instance(&mut owner, place, &lock, 31, &[("note", note)]).await;
        front.show(front.app, passing, 20).await;
        for viewer in [1, 2] {
            shows(front.open(viewer).await, "own");
        }
    })
    .await;
}

// A person who may not read an input of the card gets no answer from its method.
// The page can ask for that, and the rest of it stays.
#[tokio::test]
async fn a_page_with_a_text_editor_withholds_a_method_as_any_other_page_does() {
    let dir = tempfile::tempdir().unwrap();
    let link = field_reference(dir.path(), alice(), None).await;
    let source = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type Card = InstanceRef<{marked:(q:{mark:string})=>string}>;
type State = {card?:Card;body:Default<Text,"">};
const connect = handler<{card:Card},Pick<State,"card">>(({card},s)=>{s.card=card;});
export const Page = pattern((s:PatternState<State>)=>({
    connect:connect(s),
    [UI]:<div><cf-code-editor $value={s.body}/><p>{s.card===undefined?"none"
        :isUnavailable(s.card.marked({mark:"marked"}))?"gone":s.card.marked({mark:"marked"})}</p></div>
}));
"#;
    let plain = source
        .replace("<cf-code-editor $value={s.body}/>", "")
        .replace("body:Default<Text,\"\">", "");
    assert!(!plain.contains("Text,\""));
    let mut owner = link.server.connect(1).await;
    for (n, source) in [(15, plain.as_str()), (17, source)] {
        let page = pattern(&mut owner, link.target, source, n).await;
        let app = instance(&mut owner, link.target, &page, n + 1, &[]).await;
        call_connect(&link.server, dir.path(), link.target, app, link.consumer).await;
        shows(open(&link.server, 1, app, &page).await, "marked");
        let withheld = shows(open(&link.server, 2, app, &page).await, "gone");
        assert!(!contains_value(&withheld.rows, text("marked")));
    }
    link.server.stop().await;
}

// The page opened before the space had a pattern with a value for each person.
#[tokio::test]
async fn an_open_page_shows_an_instance_of_a_pattern_that_was_saved_later() {
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let mut front = Front::new(dir.path(), &front_page(editing), NOTE, rooted, false).await;
        front.show_note(20).await;
        let (mut reader, first) = front.read(2).await;
        assert_value(&first.rows, text("first"));
        let personal = r#"
import {pattern,type Default,type PatternState,type PerUser} from "@commonfabric/pattern-language";
type State = {title:string;mine:PerUser<Default<string,"mine">>};
export const Page = pattern((s:PatternState<State>)=>({title:s.title+" "+s.mine}));
"#;
        let mut owner = front.server.connect(1).await;
        let place = front.spaces[0];
        let lock = pattern(&mut owner, place, personal, 30).await;
        let later = instance(&mut owner, place, &lock, 31, &[("title", text("later"))]).await;
        front.show(front.app, later, 21).await;
        // The server may end the page instead, and the browser then opens it again.
        let updated = async {
            loop {
                let bytes = match reader.next().await {
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    Some(Ok(Message::Binary(bytes))) => bytes,
                    None | Some(Ok(Message::Close(_))) => return false,
                    other => panic!("Unexpected page message: {other:?}"),
                };
                if let Some(Control::Closing { .. }) = Control::decode(&bytes) {
                    return false;
                }
                let (frame, ended) = FrameMessage::decode_batch(&bytes).unwrap();
                if ended
                    .iter()
                    .any(|end| end.sub_id == first.sub_id && end.request_id == first.request_id)
                {
                    return false;
                }
                if frame.deltas.iter().any(|d| {
                    d.sub_id == first.sub_id && contains_value(&d.delta, text("later mine"))
                }) {
                    return true;
                }
            }
        };
        if !timeout(LIMIT, updated)
            .await
            .expect("neither shown nor ended")
        {
            shows(front.open(2).await, "later mine");
        }
    })
    .await;
}

// The page's own positions do not move when the other instance changes.
#[tokio::test]
async fn a_root_shows_what_changed_while_its_reader_was_away() {
    each_front(|rooted, elsewhere| async move {
        let dir = tempfile::tempdir().unwrap();
        let mut front = Front::new(dir.path(), FRONT, NOTE, rooted, elsewhere).await;
        let other = front.another("other", 40).await;
        front.show_note(20).await;
        let (reader, first) = front.read(2).await;
        assert_value(&first.rows, text("first"));
        drop(reader);
        front.rename("second", 21).await;
        let (mut reader, reply) = front.resumed(2, first.positions).await;
        let back = shows(reply, "second");
        front.show(front.app, other, 22).await;
        page_shows(&mut reader, "other").await;
        drop(reader);
        front.show_note(23).await;
        let (mut reader, reply) = front.resumed(2, back.positions).await;
        shows(reply, "second");
        front.rename("third", 24).await;
        page_shows(&mut reader, "third").await;
    })
    .await;
}

/// The page tests each field before it shows it.
fn guarded_front() -> String {
    guarded(FRONT.into())
}

/// The same page with a value of its own, which tests the title that it shows.
fn guarded(front: String) -> String {
    let source = front
        .replace("InstanceRef,", "Default,type InstanceRef,")
        .replace("type Default,type Text,", "type Text,")
        .replace("{handler,", "{handler,isUnavailable,")
        .replace(
            "type State = {",
            "type State = {own:Default<string,\"mine\">,",
        )
        .replace("<p>Hello you</p>", "<i>{s.own}</i>")
        .replace(
            "<p>{s.shown.title}</p>",
            r#"<p>{isUnavailable(s.shown.title)?"gone":s.shown.title}</p>"#,
        );
    assert_eq!(source.matches("type Default,").count(), 1);
    source
}

// LABEL-40 does not depend on how the page was installed: the export's label
// decides, and the rest of the page stays.
#[tokio::test]
async fn a_root_shows_only_the_fields_that_its_reader_may_read() {
    each_front(|rooted, elsewhere| async move {
        let dir = tempfile::tempdir().unwrap();
        let note = r#"
import {pattern,type Confidential,type PatternState} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
export const Page = pattern((s:PatternState<{title:string}>):{title:string;secret:Confidential<string,Owner>}=>({
    title:s.title, secret:s.title+" only"
}));
"#
        .replace("OWNER", &did(&id(1)));
        let shown = "<p>{s.shown.title}</p>";
        let source = |secret: &str| {
            FRONT
                .replace("{handler,", "{handler,isUnavailable,")
                .replace("{title:string}", "{title:string;secret:string}")
                .replace(shown, &format!("<p>{{s.shown.title}}<b>{{{secret}}}</b></p>"))
        };
        let guarded = source(r#"isUnavailable(s.shown.secret)?"hidden":s.shown.secret"#);
        let mut front = Front::new(dir.path(), &guarded, &note, rooted, elsewhere).await;
        front.show_note(20).await;
        assert_value(&shows(front.open(1).await, "first").rows, text("first only"));
        let page = shows(front.open(2).await, "first");
        assert_value(&page.rows, text("hidden"));
        assert!(!contains_value(&page.rows, text("first only")));
        drop(front);

        let dir = tempfile::tempdir().unwrap();
        let plain = source("s.shown.secret");
        let mut front = Front::new(dir.path(), &plain, &note, rooted, elsewhere).await;
        front.show_note(20).await;
        shows(front.open(1).await, "first only");
        let reply = front.open(2).await;
        assert!(matches!(reply, ServerMessage::Refusal(_)), "{reply:?}");
    })
    .await;
}

// The other instance keeps its version when a save makes the label of the lines
// that it was given stricter. Its title joins them.
#[tokio::test]
async fn a_page_withholds_what_an_instance_reads_of_a_list_whose_label_became_stricter() {
    let lender = r#"
import {handler,pattern,type Confidential,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Words<T> = T;
interface Line {rank:number;text:Words<string>}
interface Bare {}
export const Lent = pattern((s:PatternState<{lines:Line[]}>):{title:Words<string>}=>({title:s.lines.map(l=>l.text).join("; ")}));
type State = {lines:Line[];lent:Default<{piece:InstanceRef<Bare>}[],[]>};
const add = handler<void,State>((_,s)=>{s.lines.push({rank:1,text:`line ${s.lines.length}`});});
const lend = handler<void,State>((_,s)=>{const piece:InstanceRef<Bare> = Lent({lines:s.lines});s.lent.push({piece});});
export const Page = pattern((s:PatternState<State>)=>({add:add(s),lend:lend(s)}));
"#
    .replace("OWNER", &did(&id(1)));
    let stricter = lender
        .replace("Words<T> = T;", "Words<T> = Confidential<T,Owner>;")
        .replace("export const Lent =", "export const NextLent =")
        .replace("= Lent({", "= NextLent({");
    for editing in [false, true] {
        each_front(|rooted, elsewhere| {
            let (lender, stricter) = (lender.clone(), stricter.clone());
            async move {
                let dir = tempfile::tempdir().unwrap();
                let source = front_page(editing);
                let mut front = Front::new(dir.path(), &source, NOTE, rooted, elsewhere).await;
                let (mut owner, place) = (front.server.connect(1).await, front.spaces[1]);
                let lock = pattern(&mut owner, place, &lender, 30).await;
                let made = instance(&mut owner, place, &lock, 31, &[]).await;
                invoke_unit(&mut owner, made, "add", 32).await;
                let before = ids(&rows(&mut owner, place, 9, None).await);
                invoke_unit(&mut owner, made, "lend", 33).await;
                let after = ids(&rows(&mut owner, place, 9, None).await);
                let lent = after.into_iter().find(|id| !before.contains(id)).unwrap();
                front.show(front.app, (place.0, lent), 20).await;
                let has = |reply: &ServerMessage| {
                    matches!(reply, ServerMessage::First(first)
                    if contains_value(&first.rows, text("line 0")))
                };
                let before = [has(&front.open(1).await), has(&front.open(2).await)];
                let saved = retiring(&mut owner, place, &stricter, &lock, 34).await;
                assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
                let after = [has(&front.open(1).await), has(&front.open(2).await)];
                // A root and a page with an editor hold one version of each lineage in
                // their space, so they show nothing of this instance there.
                let shown = elsewhere || !(rooted || editing);
                assert_eq!(
                    (before, after),
                    ([shown; 2], [shown, false]),
                    "editor: {editing}"
                );
                front.server.stop().await;
            }
        })
        .await;
    }
}

/// Declares `Owner`, the label of what only the first person may read.
fn owned(source: &str) -> String {
    let owner =
        r#"type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State"#
            .replace("OWNER", &did(&id(1)));
    assert_eq!(source.matches("\ntype State").count(), 1);
    source
        .replacen("import {", "import {type Confidential,", 1)
        .replace("type State", &owner)
}

// The order of the fields must not matter. A person who cannot read the private
// field would learn from a missing value that both name the same instance.
#[tokio::test]
async fn a_root_shows_an_instance_that_a_private_field_names_too() {
    for private in ["aside", "zone"] {
        // One event cannot write both, because the public write would tell of the
        // private one.
        let state = format!(
            "shown?:InstanceRef<Titled>;{private}?:Confidential<InstanceRef<Titled>,Owner>}}"
        );
        let hide = format!(
            "const hide = handler<RequiresOwner<{{note:InstanceRef<Titled>}}>,State>((({{note}},s)=>{{s.{private}=note;}}));\nexport const Page"
        );
        let source = owned(FRONT)
            .replace("shown?:InstanceRef<Titled>}", &state)
            .replace("export const Page", &hide)
            .replace("show:show(s),", "show:show(s), hide:hide(s),");
        each_front(|rooted, elsewhere| {
            let source = source.clone();
            async move {
                let dir = tempfile::tempdir().unwrap();
                let mut front = Front::new(dir.path(), &source, NOTE, rooted, elsewhere).await;
                let note = front.at(front.note, &[]).to_string();
                let args = serde_json::json!({ "note": note });
                front.call(front.app, "hide", args, 19).await;
                front.show_note(20).await;
                for viewer in [1, 2] {
                    shows(front.open(viewer).await, "first");
                }
                let (mut reader, _) = front.read(2).await;
                front.rename("second", 21).await;
                page_shows(&mut reader, "second").await;
            }
        })
        .await;
    }
}

#[tokio::test]
async fn a_root_keeps_its_page_when_the_instance_that_it_reads_is_gone() {
    each_front(|rooted, elsewhere| async move {
        let dir = tempfile::tempdir().unwrap();
        let mut front = Front::new(dir.path(), &guarded_front(), NOTE, rooted, elsewhere).await;
        front.show_note(20).await;
        let (mut reader, first) = front.read(2).await;
        for expected in ["mine", "first"] {
            assert_value(&first.rows, text(expected));
        }
        let mut owner = front.server.connect(1).await;
        let mut withheld = None;
        let place = front.spaces[1];
        if elsewhere {
            commit(&mut owner, place, 30, SpaceVerb::Revoke(person(2))).await;
            page_shows(&mut reader, "gone").await;
            let page = shows(front.open(2).await, "gone");
            assert_value(&page.rows, text("mine"));
            withheld = Some((page.rows, page.support_rows));
            shows(front.open(1).await, "first");
            let grant = SpaceVerb::Grant(person(2), Role::Reader);
            commit(&mut owner, place, 31, grant).await;
            page_shows(&mut reader, "first").await;
        }
        let remove = event(place, 32, SpaceVerbId::Remove, one(front.note.1), None);
        assert_eq!(result(&invoke(&mut owner, remove).await), &Value::Unit);
        page_shows(&mut reader, "gone").await;
        drop((owner, reader));
        for viewer in [1, 2] {
            let page = shows(front.open(viewer).await, "gone");
            assert_value(&page.rows, text("mine"));
        }
        // Without access to its space, a reader cannot tell that the instance
        // was removed.
        if let Some(withheld) = withheld {
            let mut owner = front.server.connect(1).await;
            commit(&mut owner, place, 33, SpaceVerb::Revoke(person(2))).await;
            let page = shows(front.open(2).await, "gone");
            assert_eq!(withheld, (page.rows, page.support_rows));
        }
        let [page] = front.restarted(dir.path(), [2]).await;
        let page = shows(page, "gone");
        assert_value(&page.rows, text("mine"));
    })
    .await;
}

// The page reads a title that its provider reads from a third instance.
#[tokio::test]
async fn a_root_reads_through_another_instance() {
    each_front(|rooted, elsewhere| async move {
        let dir = tempfile::tempdir().unwrap();
        let source = FRONT.replace(
            r#"title:"front""#,
            r#"title:s.shown === undefined ? "none" : s.shown.title"#,
        );
        let mut front = Front::new(dir.path(), &source, NOTE, rooted, elsewhere).await;
        let mut owner = front.server.connect(1).await;
        let place = front.spaces[0];
        let lock = pattern(&mut owner, place, &source, 40).await;
        let middle = instance(&mut owner, place, &lock, 41, &[]).await;
        front.show(front.app, middle, 20).await;
        let (mut reader, first) = front.read(2).await;
        assert_value(&first.rows, text("none"));
        front.show(middle, front.note, 21).await;
        page_shows(&mut reader, "first").await;
        front.rename("second", 22).await;
        page_shows(&mut reader, "second").await;
    })
    .await;
}

#[tokio::test]
async fn a_root_reads_lists_and_queries_of_the_instances_in_its_rows() {
    each_front(|rooted, elsewhere| async move {
        let dir = tempfile::tempdir().unwrap();
        let note = r#"
import {handler,pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {title:string;items:Default<{name:string}[],[]>};
const rename = handler<{title:string},State>(({title},s)=>{s.title=title;s.items.push({name:title+" item"});});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, rename:rename(s), items:s.items.map(i=>({name:i.name})),
    marked:(q:{mark:string})=>s.title+q.mark
}));
"#;
        let source = r#"
import {handler,pattern,type Default,type InstanceRef,type PatternState,type RequiresOwner,UI} from "@commonfabric/pattern-language";
type Listed = {title:string;items:{name:string}[];marked:(q:{mark:string})=>string};
type State = {rows:Default<{shown:InstanceRef<Listed>}[],[]>};
const show = handler<RequiresOwner<{shown:InstanceRef<Listed>}>,State>(({shown},s)=>{s.rows.push({shown});});
export const Page = pattern((s:PatternState<State>)=>({
    show:show(s),
    [UI]: <section>{s.rows.map(row=><p>{row.shown.title}<b>{row.shown.marked({mark:"!"})}</b>
        <i>{row.shown.items.map(i=>i.name).join(",")}</i></p>)}</section>
}));
"#;
        let mut front = Front::new(dir.path(), source, note, rooted, elsewhere).await;
        front.show_note(20).await;
        let (mut reader, first) = front.read(2).await;
        assert_value(&first.rows, text("first"));
        front.rename("second", 21).await;
        page_shows(&mut reader, "second item").await;
        let page = shows(front.open(2).await, "second");
        for expected in ["second!", "second item"] {
            assert_value(&page.rows, text(expected));
        }
    })
    .await;
}

// Each instance has its own pattern, and most of them compute what they show.
#[tokio::test]
async fn a_root_shows_what_the_instances_in_its_list_compute() {
    each_front(|rooted, elsewhere| async move {
        let source = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type RequiresOwner,UI} from "@commonfabric/pattern-language";
type Note = InstanceRef<{shown:string}>;
type State = {notes:Default<{note:Note}[],[]>};
const show = handler<RequiresOwner<{shown:Note}>,State>(({shown},s)=>{s.notes.push({note:shown});});
export const Page = pattern((s:PatternState<State>)=>({
    show:show(s),
    [UI]: <ul>{s.notes.map(n=><li>{isUnavailable(n.note.shown)?"gone":n.note.shown}</li>)}</ul>
}));
"#;
        let titled = "title:string";
        let count = "count:Default<number,0>";
        let lines = "lines:Default<{text:string}[],[]>";
        let both = format!("{titled};{lines}");
        let notes = [
            (titled, "s.title", "first"),
            (titled, "s.title+\"!\"", "first!"),
            (count, "`count ${s.count}`", "count 0"),
            (lines, "`lines ${s.lines.length}`", "lines 0"),
            (both.as_str(), "`${s.title} ${s.lines.length}`", "first 0"),
        ];
        let dir = tempfile::tempdir().unwrap();
        let mut front = Front::new(dir.path(), source, NOTE, rooted, elsewhere).await;
        let mut owner = front.server.connect(1).await;
        let mut made = vec![];
        for (n, (state, shown, _)) in (0..).zip(notes) {
            let note = format!(
                r#"
import {{pattern,type Default,type PatternState}} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{{{state}}}>)=>({{shown:{shown}}}));
"#
            );
            let place = front.spaces[1];
            let card = pattern(&mut owner, place, &note, 40 + n).await;
            let title = [("title", text("first"))];
            let title = if state.contains(titled) { &title[..] } else { &[] };
            made.push(instance(&mut owner, place, &card, 50 + n, title).await);
        }
        // A new instance can end the connections of the pages that are open, so
        // the pages open after the last one is made.
        let mut early = [front.read(1).await.0, front.read(2).await.0];
        for (n, note) in made.into_iter().enumerate() {
            front.show(front.app, note, 60 + n as u8).await;
            for (reader, viewer) in early.iter_mut().zip([1, 2]) {
                page_shows(reader, notes[n].2).await;
                let ServerMessage::First(page) = front.open(viewer).await else {
                    panic!("the page did not open")
                };
                for (_, _, expected) in &notes[..=n] {
                    assert_value(&page.rows, text(expected));
                }
                assert!(!contains_value(&page.rows, text("gone")));
            }
        }
    })
    .await;
}

// A front page can show the titles of the front pages of other spaces.
#[tokio::test]
async fn a_root_reads_the_root_of_another_space() {
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let source = front_page(editing);
        let mut front = Front::new(dir.path(), &source, NOTE, rooted, false).await;
        let note = NOTE.replace("import {", "import {type Default,").replace(
            "{title:string};\nconst",
            "{title:Default<string,\"first\">};\nconst",
        );
        let modules = [("main.tsx", note.as_str())];
        let none = |_: &PlanLock| Default::default();
        let (made, _, space) =
            install_instance(&front.server, 12, "main.tsx", &modules, none, true).await;
        let Value::Bytes(root) = result(&made) else {
            panic!("{made:?}")
        };
        let root = (space.0, root.as_slice().try_into().unwrap());
        front.show(front.app, root, 20).await;
        let (mut reader, first) = front.read(2).await;
        assert_value(&first.rows, text("first"));
        let args = serde_json::json!({ "title": "second" });
        front.call(root, "rename", args, 21).await;
        page_shows(&mut reader, "second").await;
    })
    .await;
}

// The page holds the instance, and a part of the page reads its field.
#[tokio::test]
async fn a_part_of_a_root_reads_the_instance_that_it_was_given() {
    each_front(|rooted, elsewhere| async move {
        let dir = tempfile::tempdir().unwrap();
        // A browser draws the web view of a part that has one.
        let part = "const Card = pattern((c:PatternState<{note:InstanceRef<Titled>}>)=>({\
                    [UI]:<b>note</b>, [UI.web]:<b>{c.note.title}</b>}));\nexport const Page";
        let source = FRONT
            .replace("export const Page", part)
            .replace("<p>{s.shown.title}</p>", "<Card note={s.shown}/>");
        let mut front = Front::new(dir.path(), &source, NOTE, rooted, elsewhere).await;
        front.show_note(20).await;
        // The rows of a part travel beside the identifiers of the page.
        let ServerMessage::First(first) = front.open(1).await else {
            panic!("the page is refused")
        };
        assert_value(&first.dictionaries.identifiers, text("first"));
        let (mut reader, first) = front.read(2).await;
        assert_value(&first.dictionaries.identifiers, text("first"));
        front.rename("second", 21).await;
        let changed = async {
            loop {
                let ServerMessage::Frame(frame) = socket::receive(&mut reader).await else {
                    panic!("the page ended")
                };
                if contains_value(&frame.dictionaries.identifiers, text("second")) {
                    return;
                }
            }
        };
        timeout(LIMIT, changed).await.unwrap();
    })
    .await;
}

/// A note whose title is that of another instance once it shows one.
const PASSING_TITLE: &str = r#"
import {handler,pattern,type InstanceRef,type PatternState,type RequiresOwner} from "@commonfabric/pattern-language";
type Titled = {title:string};
type State = {title:string;shown?:InstanceRef<Titled>};
const show = handler<RequiresOwner<{shown:InstanceRef<Titled>}>,State>(({shown},s)=>{s.shown=shown;});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.shown === undefined ? s.title : s.shown.title, show:show(s)
}));
"#;

/// A [`FRONT`] page with a value of its own, which does not test whether the title
/// that it shows is there.
fn unguarded(editing: bool) -> String {
    let source = guarded(front_page(editing));
    let guard = r#"isUnavailable(s.shown.title)?"gone":s.shown.title"#;
    assert!(source.contains(guard));
    source.replace(guard, "s.shown.title")
}

// XSPACE-59. No label withholds the title, so only its place stays empty.
#[tokio::test]
async fn a_page_stays_when_the_instance_that_it_shows_leads_back_to_it() {
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let source = unguarded(editing);
        let mut front = Front::new(dir.path(), &source, PASSING_TITLE, rooted, false).await;
        front.show_note(20).await;
        front.show(front.note, front.app, 21).await;
        for viewer in [1, 2] {
            let page = shows(front.open(viewer).await, "mine");
            for text in ["front", "first"].map(text) {
                assert!(!contains_value(&page.rows, text));
            }
        }
    })
    .await;
}

// The same for a title that comes through more instances than a page follows.
#[tokio::test]
async fn a_page_stays_when_a_title_comes_through_too_many_instances() {
    each_case("text editor", |rooted, editing| async move {
        for (count, follows) in [(16, true), (17, false)] {
            let dir = tempfile::tempdir().unwrap();
            let source = unguarded(editing);
            let mut front = Front::new(dir.path(), &source, PASSING_TITLE, rooted, false).await;
            let mut notes = vec![front.note];
            for n in 1..count {
                notes.push(front.another("last", 40 + n).await);
            }
            for (n, pair) in notes.windows(2).enumerate().rev() {
                front.show(pair[0], pair[1], 100 + n as u8).await;
            }
            front.show_note(20).await;
            for viewer in [1, 2] {
                let page = shows(front.open(viewer).await, "mine");
                assert_eq!(contains_value(&page.rows, text("last")), follows, "{count}");
            }
        }
    })
    .await;
}

// A page that also has a place for the instance opens and has the title from it.
#[tokio::test]
async fn a_page_draws_an_instance_that_it_also_reads() {
    each_case("text editor", |rooted, editing| async move {
        let read = "<p>{s.shown.title}</p>";
        let source = front_page(editing).replace(read, "<div>{s.shown.title}{s.shown}</div>");
        assert!(source.contains("{s.shown}"));
        let dir = tempfile::tempdir().unwrap();
        let mut front = Front::new(dir.path(), &source, NOTE, rooted, false).await;
        front.show_note(20).await;
        for viewer in [1, 2] {
            shows(front.open(viewer).await, "first");
        }
    })
    .await;
}

// A handler makes an instance of a pattern from the page's own source. An engine
// that keeps one plan of each lineage does not hold that instance.
#[tokio::test]
async fn a_root_stays_open_when_it_reads_an_instance_that_it_made() {
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let source = guarded(front_page(editing))
            .replace("show:show(s),", "show:show(s), make:make(s),")
            .replace(
                "export const Page",
                r#"export const Note = pattern((s:PatternState<{title:string}>)=>({title:s.title, [UI]:<b>{s.title}</b>}));
const make = handler<{title:string},State>(({title},s)=>{
    const note:InstanceRef<Titled> = Note({title});
    s.shown = note;
});
export const Page"#,
            );
        let mut front = Front::new(dir.path(), &source, NOTE, rooted, false).await;
        let (mut reader, _) = front.read(2).await;
        front
            .call(front.app, "make", serde_json::json!({ "title": "made" }), 20)
            .await;
        let expected = if rooted || editing { "gone" } else { "made" };
        page_shows(&mut reader, expected).await;
        drop(reader);
        for page in front.restarted(dir.path(), [1, 2]).await {
            assert_value(&shows(page, "mine").rows, text(expected));
        }
    })
    .await;
}

// The page and the instance that it shows have the same plan, and only the
// title reads the tags.
#[tokio::test]
async fn a_root_reads_another_instance_of_its_own_pattern() {
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let source = front_page(editing)
            .replace("{handler,", "{handler,type Default,type PerUser,")
            .replace("type Default,type Text,", "type Text,")
            .replace(
                "type State = {",
                "type State = {tags:Default<{name:string;mine:PerUser<Default<string,\"plain\">>}[],[]>,",
            )
            .replace(r#"title:"front""#, r#"title:"tagged "+s.tags.map(t=>t.name+" "+t.mine).join(","), tag:tag(s)"#)
            .replace(
                "export const Page",
                r#"const tag = handler<{text:string},State>(({text},s)=>{
    s.tags.push({name:text});
    for (const tag of s.tags) tag.mine = "marked";
});
export const Page"#,
            );
        let mut front = Front::new(dir.path(), &source, NOTE, rooted, false).await;
        let mut owner = front.server.connect(1).await;
        let twin = instance(&mut owner, front.spaces[0], &front.page, 30, &[]).await;
        drop(owner);
        let args = |text: &str| serde_json::json!({ "text": text });
        front.call(twin, "tag", args("one"), 31).await;
        front.show(front.app, twin, 20).await;
        let (mut reader, first) = front.read(1).await;
        assert_value(&first.rows, text("tagged one marked"));
        front.call(twin, "tag", args("two"), 32).await;
        page_shows(&mut reader, "tagged one marked,two marked").await;
        drop(reader);
        let [mine, theirs] = front.restarted(dir.path(), [1, 2]).await;
        shows(mine, "tagged one marked,two marked");
        shows(theirs, "tagged one plain,two plain");
    })
    .await;
}

// The page opens while the note's own input leads nowhere. No page showed the
// instance that the owner binds next.
#[tokio::test]
async fn a_root_shows_what_an_instance_reads_after_it_is_bound_again() {
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let source = guarded(front_page(editing));
        let mut front = Front::new(dir.path(), &source, NOTE, rooted, false).await;
        let reading = r#"
import {isUnavailable,pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{card:InstanceRef<{title:string}>}>)=>({
    title:isUnavailable(s.card.title)?"nothing":s.card.title
}));
"#;
        let list = r#"
import {pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {title:string;tags:Default<{name:string}[],[{name:"kept"}]>};
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title+" "+s.tags.map(t=>t.name).join(",")
}));
"#;
        let mut owner = front.server.connect(1).await;
        let place = front.spaces[0];
        let list = pattern(&mut owner, place, list, 30).await;
        let next = instance(&mut owner, place, &list, 31, &[("title", text("next"))]).await;
        let lock = pattern(&mut owner, place, reading, 32).await;
        let card = [("card", Value::Ref(front.note.1))];
        let bound = instance(&mut owner, place, &lock, 33, &card).await;
        front.show(front.app, bound, 20).await;
        let remove = event(place, 34, SpaceVerbId::Remove, one(front.note.1), None);
        assert_eq!(result(&invoke(&mut owner, remove).await), &Value::Unit);
        let (mut reader, first) = front.read(2).await;
        for expected in ["mine", "nothing"] {
            assert_value(&first.rows, text(expected));
        }
        let input = lock.exports.active["input:entry#Page.card"];
        bind_input(&mut owner, place, bound.1, input, 35, Value::Ref(next.1)).await;
        page_shows(&mut reader, "next kept").await;
    })
    .await;
}

/// Has a page show a note, calls a verb of that note, starts the server again
/// and reads the page as its owner and as another person.
async fn reads_after_a_restart(
    note: &'static str,
    verb: &'static str,
    expected: [&'static str; 2],
) {
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let mut front = Front::new(dir.path(), &front_page(editing), note, rooted, false).await;
        front.show_note(20).await;
        let args = serde_json::json!({ "text": "marked" });
        front.call(front.note, verb, args, 21).await;
        let pages = front.restarted(dir.path(), [1, 2]).await;
        for (page, expected) in pages.into_iter().zip(expected) {
            shows(page, expected);
        }
    })
    .await;
}

#[tokio::test]
async fn a_root_reads_what_each_person_stored_after_a_restart() {
    let note = r#"
import {handler,pattern,type Default,type PatternState,type PerUser} from "@commonfabric/pattern-language";
type State = {title:string;mine:PerUser<Default<string,"nothing">>};
const mark = handler<{text:string},State>(({text},s)=>{s.mine=text;});
export const Page = pattern((s:PatternState<State>)=>({title:s.title+" "+s.mine, mark:mark(s)}));
"#;
    reads_after_a_restart(note, "mark", ["first marked", "first nothing"]).await;
}

/// Each person has a text of their own in the note. An open page follows the text
/// of its reader and no other one, also if it could not show the note at first.
#[tokio::test]
async fn an_open_page_follows_what_its_reader_stores_in_another_instance() {
    const MARKED: &str = r#"
import {handler,pattern,type Default,type PatternState,type PerUser} from "@commonfabric/pattern-language";
type State = {title:string;mine:PerUser<Default<string,"nothing">>};
const mark = handler<{text:string},State>(({text},s)=>{s.mine=text;});
export const Page = pattern((s:PatternState<State>)=>({title:s.title+" "+s.mine, mark:mark(s)}));
"#;
    for editing in [false, true] {
        each_front(move |rooted, elsewhere| async move {
            let dir = tempfile::tempdir().unwrap();
            let page = guarded(front_page(editing));
            let mut front = Front::new(dir.path(), &page, MARKED, rooted, elsewhere).await;
            front.show_note(20).await;
            let mut owner = front.server.connect(1).await;
            let place = front.spaces[1];
            if elsewhere {
                commit(&mut owner, place, 30, SpaceVerb::Revoke(person(2))).await;
            }
            let (mut first, page) = front.read(1).await;
            assert_value(&page.rows, text("first nothing"));
            let (mut second, page) = front.read(2).await;
            let seen = if elsewhere { "gone" } else { "first nothing" };
            assert_value(&page.rows, text(seen));
            let grant = SpaceVerb::Grant(person(2), Role::Writer);
            commit(&mut owner, place, 31, grant).await;
            if elsewhere {
                page_shows(&mut second, "first nothing").await;
            }

            let mut other = front.server.connect(2).await;
            for n in 0..2 {
                let [one, two] = ["one", "two"].map(|name| format!("{name}{n}"));
                send_text(&mut owner, front.note, "mark", &one, 40 + n).await;
                page_shows(&mut first, &format!("first {one}")).await;
                send_text(&mut other, front.note, "mark", &two, 50 + n).await;
                // The first message that the change of the other person could
                // have caused is among those before this one.
                let shown = async {
                    loop {
                        let ServerMessage::Frame(frame) = socket::receive(&mut second).await else {
                            panic!("the page ended")
                        };
                        let has = |title: &str| {
                            let title = text(&format!("first {title}"));
                            let mut deltas = frame.deltas.iter();
                            deltas.any(|d| contains_value(&d.delta, title.clone()))
                        };
                        assert!(!has(&one), "a text of another person");
                        if has(&two) {
                            return;
                        }
                    }
                };
                timeout(LIMIT, shown).await.expect("the reader's own text");
            }
        })
        .await;
    }
}

#[tokio::test]
async fn a_root_reads_what_each_person_stored_in_a_row_after_a_restart() {
    let note = r#"
import {handler,pattern,type Default,type PatternState,type PerUser} from "@commonfabric/pattern-language";
type Item = {name:string;mine:PerUser<Default<string,"nothing">>};
type State = {title:string;items:Default<Item[],[]>};
const add = handler<{text:string},State>(({text},s)=>{
    s.items.push({name:"item"});
    for (const item of s.items) item.mine = text;
});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.items.map(i=>i.name+" "+i.mine).join(","), add:add(s)
}));
"#;
    reads_after_a_restart(note, "add", ["item marked", "item nothing"]).await;
}

#[tokio::test]
async fn a_root_reads_the_fields_that_a_later_version_added() {
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let note = r#"
import {handler,pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type Item = {name:string;former:string};
type State = {title:string;items:Default<Item[],[]>};
const add = handler<{name:string},State>(({name},s)=>{s.items.push({name,former:"former"});});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title+s.items.map(i=>" "+i.name).join(""), add:add(s)
}));
"#;
        let removed = note
            .replace(",former:\"former\"", "")
            .replace(";former:string", "");
        let later = removed
            .replace(
                "{name:string};",
                "{name:string;kind:Default<string,\"plain\">};",
            )
            .replace(
                "{title:string;",
                "{title:string;mood:Default<string,\"calm\">;",
            )
            .replace("\" \"+i.name", "\" \"+i.name+\" \"+i.kind")
            .replace("title:s.title+", "title:s.title+\" \"+s.mood+");
        let mut front = Front::new(dir.path(), &front_page(editing), note, rooted, false).await;
        front.show_note(20).await;
        let args = serde_json::json!({ "name": "item" });
        front.call(front.note, "add", args, 21).await;
        shows(front.open(2).await, "first item");
        let mut owner = front.server.connect(1).await;
        save_two(&mut owner, front.spaces[1], [&removed, &later], &front.card).await;
        drop(owner);
        shows(front.open(2).await, "first calm item plain");
        for page in front.restarted(dir.path(), [1, 2]).await {
            shows(page, "first calm item plain");
        }
    })
    .await;
}

/// The page of an earlier card, which a handler of the note made. The note has the
/// title that [`Front::new`] gives it.
fn listing(field: &str, value: &str) -> String {
    let source = super::older_fields::page(field, value);
    assert_eq!(source.matches("type State = {").count(), 1);
    source.replace("type State = {", "type State = {title:string; ")
}

// A handler made the card, and it stays on its plan when saves change the fields
// of its lines. The engine of a root and of a page with a text editor holds one plan
// of each lineage, so such a page has no values of a card of its own space. It has
// them of a card in another space, and its other parts stay in any case.
#[tokio::test]
async fn a_page_shows_a_card_on_an_earlier_version_after_saves_changed_its_lines() {
    for elsewhere in [false, true] {
        each_case("text editor", |rooted, editing| async move {
            let dir = tempfile::tempdir().unwrap();
            let shown = r#"<p>{isUnavailable(s.shown.lines)?"gone":s.shown.lines.map(line=>line.text).join(" ")}</p><b>{isUnavailable(s.shown.turns)?"gone":`turns ${s.shown.turns}`}</b>"#;
            let guard = r#"<p>{isUnavailable(s.shown.title)?"gone":s.shown.title}</p>"#;
            let contract = "type Titled = {title:string};";
            let source = guarded(front_page(editing));
            assert!(source.contains(guard) && source.contains(contract));
            let source = source.replace(guard, &format!("<div>{shown}</div>")).replace(
                contract,
                "type Titled = {turns:number;lines:{text:string;rank:number}[]};",
            );
            let earlier = listing("; note:string", r#", note:"n""#);
            let mut front = Front::new(dir.path(), &source, &earlier, rooted, elsewhere).await;
            let place = front.spaces[1];
            let mut owner = front.server.connect(1).await;
            let before = ids(&rows(&mut owner, place, 9, None).await);
            invoke_unit(&mut owner, front.note, "keep", 60).await;
            let after = ids(&rows(&mut owner, place, 9, None).await);
            let mut made = after.into_iter().filter(|id| !before.contains(id));
            let card = (place.0, made.next().unwrap());
            assert_eq!(made.next(), None);
            front.show(front.app, card, 20).await;

            let has_values = elsewhere || !(rooted || editing);
            let check = |page: ServerMessage, values: [&str; 2]| {
                let page = shows(page, "mine");
                for value in if has_values { values } else { ["gone"; 2] } {
                    assert_value(&page.rows, text(value));
                }
            };
            check(front.open(2).await, ["first", "turns 0"]);
            let next = |field| listing(field, "")
                .replace("export const Card =", "export const NewCard =")
                .replace("= Card({", "= NewCard({");
            let removed = retiring(&mut owner, place, &next(""), &front.card, 30).await;
            let later = next(r#"; color:Default<string,"red">"#);
            accepted(upgrade(&mut owner, place, &later, &accepted(removed), 31, 2).await);
            check(front.open(2).await, ["first", "turns 0"]);
            invoke_unit(&mut owner, card, "add", 61).await;
            invoke_unit(&mut owner, card, "change", 62).await;
            drop(owner);
            check(front.open(2).await, ["first added", "turns 1"]);
            for page in front.restarted(dir.path(), [1, 2]).await {
                check(page, ["first added", "turns 1"]);
            }
        })
        .await;
    }
}

// The note takes its title from an instance that one of its inputs names.
#[tokio::test]
async fn a_root_reads_a_bound_field_after_a_restart() {
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let mut front = Front::new(dir.path(), &front_page(editing), NOTE, rooted, false).await;
        let source = DIRECT.replace("=>({[UI]", "=>({title:s.card.title,[UI]");
        let mut owner = front.server.connect(1).await;
        let place = front.spaces[1];
        let lock = pattern(&mut owner, place, &source, 30).await;
        let card = text(&front.at(front.note, &[]).to_string());
        let bound = instance(&mut owner, place, &lock, 31, &[("card", card)]).await;
        drop(owner);
        front.show(front.app, bound, 20).await;
        let (mut reader, first) = front.read(2).await;
        assert_value(&first.rows, text("first"));
        front.rename("second", 21).await;
        page_shows(&mut reader, "second").await;
        drop(reader);
        for page in front.restarted(dir.path(), [1, 2]).await {
            shows(page, "second");
        }
    })
    .await;
}

/// A `...note` in a pattern's result gives the exports of the other instance.
const PASSING: &str = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern(({note}:PatternState<{note:InstanceRef<{title:string}>}>)=>({
    ...note, own:"own"
}));
"#;

#[tokio::test]
async fn a_root_reads_what_an_instance_passes_on() {
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let mut front = Front::new(dir.path(), &front_page(editing), NOTE, rooted, false).await;
        let mut owner = front.server.connect(1).await;
        let place = front.spaces[0];
        let lock = pattern(&mut owner, place, PASSING, 30).await;
        let note = [("note", Value::Ref(front.note.1))];
        let passing = instance(&mut owner, place, &lock, 31, &note).await;
        front.show(front.app, passing, 20).await;
        let (mut reader, first) = front.read(2).await;
        assert_value(&first.rows, text("first"));
        front.rename("second", 21).await;
        page_shows(&mut reader, "second").await;
        drop((owner, reader));
        let [page] = front.restarted(dir.path(), [2]).await;
        shows(page, "second");
    })
    .await;
}

// The page declares the instance as an input, and that one leads to the note.
#[tokio::test]
async fn an_input_of_a_page_with_a_text_editor_reads_through_another_instance() {
    let local = tokio::task::LocalSet::new();
    let read = async {
        let dir = tempfile::tempdir().unwrap();
        let middle = FRONT.replace(
            r#"title:"front""#,
            r#"title:s.shown === undefined ? "none" : s.shown.title"#,
        );
        let mut front = Front::new(dir.path(), &middle, NOTE, false, false).await;
        let source = DIRECT
            .replace("UI}", "type Default,type Text,UI}")
            .replace("{card:", "{body:Default<Text,\"\">;card:")
            .replace(
                "<p>{s.card.title}</p>",
                "<p>{s.card.title}<cf-code-editor $value={s.body}/></p>",
            );
        let mut owner = front.server.connect(1).await;
        let place = front.spaces[0];
        let lock = pattern(&mut owner, place, &source, 30).await;
        let card = [("card", Value::Ref(front.app.1))];
        let page = instance(&mut owner, place, &lock, 31, &card).await;
        shows(open(&front.server, 2, page, &lock).await, "none");
        front.show_note(20).await;
        shows(open(&front.server, 2, page, &lock).await, "first");
    };
    local.run_until(read).await;
}

// Everyone may know the instance on the page, but not the one that it passes on.
#[tokio::test]
async fn a_root_does_not_show_a_protected_instance_that_another_one_passes_on() {
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let source = guarded(front_page(editing))
            .replace("{title:string}", "{title:string;own:string}")
            .replace("<i>{s.own}</i>", "<i>{s.own}</i><em>{s.shown?.own}</em>");
        let mut front = Front::new(dir.path(), &source, NOTE, rooted, false).await;
        let mut owner = front.server.connect(1).await;
        let place = front.spaces[0];
        let lock = pattern(&mut owner, place, PASSING, 30).await;
        let note = front.note.1;
        let passing = instance(&mut owner, place, &lock, 31, &[("note", Value::Ref(note))]).await;
        drop(owner);
        front.show(front.app, passing, 20).await;
        shows(front.open(2).await, "first");
        let protect = || protect(dir.path(), (place.0, note));
        for page in front.restarted_after(dir.path(), [1, 2], protect).await {
            let page = shows(page, "gone");
            for expected in ["mine", "own"] {
                assert_value(&page.rows, text(expected));
            }
            for rows in [&page.rows, &page.support_rows] {
                assert!(!contains_value(rows, text("first")));
            }
        }
    })
    .await;
}

// The space's root names the instance, so the page has no handle in its own rows.
// The handle that the wish returns does not say who may know of the instance.
#[tokio::test]
async fn a_page_with_a_text_editor_reads_the_instance_that_a_wish_returns() {
    let board = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{shown:InstanceRef<{title:string}>}>)=>({
    shown:s.shown, [UI]:<p>board</p>
}));
"#;
    for protected in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let place = space_for_root(&mut owner).await;
        let reader = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut owner, place, 10, reader).await;
        let lock = pattern(&mut owner, place, NOTE, 11).await;
        let note = instance(&mut owner, place, &lock, 12, &[("title", text("first"))]).await;
        let lock = save_as(&mut owner, place, board, 13, true).await;
        let shown = [("shown", Value::Ref(note.1))];
        let root = instance(&mut owner, place, &lock, 14, &shown).await;
        designate(&mut owner, root).await;
        let source = guarded(front_page(true));
        let handler = source
            .lines()
            .find(|l| l.starts_with("const show"))
            .unwrap();
        let source = source
            .replace(handler, "")
            .replace("show:show(s),", "")
            .replace("{handler,", "{type Wish,")
            .replace(
                "shown?:InstanceRef<Titled>",
                "shown?:Wish<InstanceRef<Titled>,\"space\",\"shown\">",
            );
        let page = pattern(&mut owner, place, &source, 15).await;
        let app = instance(&mut owner, place, &page, 16, &[]).await;
        shows(open(&server, 2, app, &page).await, "first");
        drop(owner);
        server.stop().await;
        if protected {
            protect(dir.path(), note);
        }
        let server = Server::start(dir.path(), 99).await;
        for viewer in [1, 2] {
            let readable = viewer == 1 || !protected;
            let expected = if readable { "first" } else { "gone" };
            let opened = shows(open(&server, viewer, app, &page).await, expected);
            assert_value(&opened.rows, text("mine"));
            for rows in [&opened.rows, &opened.support_rows] {
                assert!(readable || !contains_value(rows, text("first")));
            }
        }
        server.stop().await;
    }
}

// Collaborative text lives beside the rows.
#[tokio::test]
async fn a_root_reads_the_collaborative_text_of_an_instance_after_a_restart() {
    let note = r#"
import {pattern,type Default,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type State = {title:string;body:Default<Text,"written">};
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title+" "+s.body, [UI]:<cf-code-editor $value={s.body}/>
}));
"#;
    each_case("text editor", |rooted, editing| async move {
        let dir = tempfile::tempdir().unwrap();
        let mut front = Front::new(dir.path(), &front_page(editing), note, rooted, false).await;
        front.show_note(20).await;
        shows(front.open(2).await, "first written");
        for page in front.restarted(dir.path(), [1, 2]).await {
            shows(page, "first written");
        }
    })
    .await;
}

// Making a note in a handler does not make the note part of the page.
// Reading its title or giving a part a field to write needs the server.
#[tokio::test]
async fn a_root_keeps_its_rows_unless_it_shows_a_value_of_another_instance() {
    let reads = FRONT
        .replace("{handler,", "{handler,type Default,")
        .replace(
            "type State = {",
            "type State = {unused:Default<string,\"unseen\">,",
        );
    let plain = reads.replace("<p>{s.shown.title}</p>", "<p>shown</p>");
    let makes = plain
        .replace(
            "export const Page",
            r#"export const Note = pattern((s:PatternState<{name:string;shown?:InstanceRef<Titled>}>)=>({
    title:s.name, [UI]:<b>{s.shown === undefined ? s.name : s.shown.title}</b>
}));
const make = handler<{title:string},{made?:InstanceRef<Titled>}>(({title},s)=>{
    const note:InstanceRef<Titled> = Note({name:title});
    s.made = note;
});
const NewNote = pattern((s:PatternState<{made?:InstanceRef<Titled>}>)=>({make:make(s),[UI]:<b>new</b>}));
export const Page"#,
        )
        .replace("<p>Hello you</p>", "<NewNote/>");
    let writes = makes.replace("<NewNote/>", "<NewNote made={s.shown}/>");
    for (source, evaluated) in [
        (plain, false),
        (makes, false),
        (writes, true),
        (reads, true),
    ] {
        let local = tokio::task::LocalSet::new();
        let read = async {
            let dir = tempfile::tempdir().unwrap();
            let front = Front::new(dir.path(), &source, NOTE, true, false).await;
            let (_, first) = front.read(1).await;
            let kept = [&first.rows, &first.support_rows];
            let kept = kept.iter().any(|rows| contains_value(rows, text("unseen")));
            assert_eq!(kept, !evaluated, "{source}");
        };
        local.run_until(read).await;
    }
}

// Each note's title reads the titles of other notes, and all of them lead back to
// every note.
#[tokio::test]
async fn a_root_shows_a_note_when_the_notes_lead_back_to_each_other() {
    let local = tokio::task::LocalSet::new();
    let read = async {
        let names = ["a", "b", "c", "d", "e"];
        let parts = names.map(|name| {
            format!(
                r#"(s.{name} === undefined ? "" : isUnavailable(s.{name}.title) ? "gone" : " and")"#
            )
        });
        let note = r#"
import {handler,isUnavailable,pattern,type InstanceRef,type PatternState,type RequiresOwner} from "@commonfabric/pattern-language";
type Note = InstanceRef<{title:string}>;
type State = {title:string;a?:Note;b?:Note;c?:Note;d?:Note;e?:Note};
const link = handler<RequiresOwner<{a:Note;b:Note;c:Note;d:Note;e:Note}>,State>(({a,b,c,d,e},s)=>{
    s.a=a; s.b=b; s.c=c; s.d=d; s.e=e;
});
export const Page = pattern((s:PatternState<State>)=>({title:s.title+PARTS, link:link(s)}));
"#
        .replace("PARTS", &parts.join("+"));
        let dir = tempfile::tempdir().unwrap();
        let mut front = Front::new(dir.path(), &guarded_front(), &note, true, false).await;
        let mut notes = vec![front.note];
        for n in 0..4 {
            notes.push(front.another("other", 40 + n).await);
        }
        front.show_note(20).await;
        // A note that leads back to itself can be neither called nor passed on,
        // so the last call closes all the circles.
        for (n, ahead) in [(3, vec![4]), (2, vec![3, 4]), (1, vec![2, 3, 4])]
            .into_iter()
            .chain([(0, vec![1, 2, 3, 4]), (4, vec![0, 1, 2, 3])])
        {
            let args = names.iter().zip(ahead.iter().cycle()).map(|(name, &to)| {
                let address = front.at(notes[to], &[]).to_string();
                (name.to_string(), address.into())
            });
            let args = serde_json::Value::Object(args.collect());
            front.call(notes[n], "link", args, 100 + n as u8).await;
        }
        let page = shows(front.open(2).await, "first and and and and and");
        assert_value(&page.rows, text("mine"));
    };
    local.run_until(read).await;
}

/// A page whose verb writes what a wish for an export of the root gives.
fn noting(field: &str, export: &str, value: &str, scope: &str) -> String {
    r#"
import {handler,pattern,type AdmitsSender,type Default,type PatternState,type PerSpace,type PerUser,type Wish,UI} from "@commonfabric/pattern-language";
type State = {FIELD:Wish<string,"space","EXPORT">, seen:SCOPE<Default<string,"nothing">>};
const note = handler<AdmitsSender<{}>,State>((_,s)=>{ s.seen = VALUE; });
export const Page = pattern((s:PatternState<State>)=>({ note:note(s), [UI]: <p>{s.seen}</p> }));
"#
    .replace("FIELD", field)
    .replace("EXPORT", export)
    .replace("VALUE", value)
    .replace("SCOPE", scope)
}

const MAYBE: &str = r#"s.name ?? "missing""#;

/// A program calls the handler, so no page holds a copy of the root.
#[tokio::test]
async fn a_called_handler_reads_a_wish_that_the_root_exports() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let target = space_for_root(&mut owner).await;
    let source = r#"
import {handler,pattern,type Default,type PatternState,UI} from "@commonfabric/pattern-language";
type State = {title:Default<string,"first">};
const rename = handler<{},State>((_,s)=>{ s.title = "second"; });
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title, loud:s.title + "!", rename:rename(s), [UI]: <p>{s.title}</p>
}));
"#;
    let card = save_as(&mut owner, target, source, 1, true).await;
    let root = instance(&mut owner, target, &card, 2, &[]).await;
    designate(&mut owner, root).await;
    let grant = SpaceVerb::Grant(person(2), Role::Sender);
    commit(&mut owner, target, 3, grant).await;
    let mut sender = server.connect(2).await;

    let mut apps = Vec::new();
    for ((n, export), source, first, second) in [
        (
            (10, "title"),
            noting("name", "title", "s.name", "PerUser"),
            "first",
            "second",
        ),
        (
            (20, "title"),
            noting("name?", "title", MAYBE, "PerSpace"),
            "first",
            "second",
        ),
        (
            (30, "loud"),
            noting("name", "loud", "s.name", "PerUser"),
            "first!",
            "second!",
        ),
    ] {
        let page = pattern(&mut owner, target, &source, n).await;
        let app = instance(&mut owner, target, &page, n + 1, &[]).await;
        invoke_unit(&mut owner, app, "note", n + 2).await;
        shows(open(&server, 1, app, &page).await, first);

        // Someone who may only send to the space cannot read its root this way.
        let call = unit_event(&mut owner, app, "note", n + 3).await;
        let reply = invoke(&mut sender, call).await;
        assert_wish_refused(&reply, export);
        apps.push((n, app, page, second));
    }

    // A later call reads what the root says then.
    invoke_unit(&mut owner, root, "rename", 40).await;
    for (n, app, page, second) in apps {
        invoke_unit(&mut owner, app, "note", n + 4).await;
        shows(open(&server, 1, app, &page).await, second);
    }
    server.stop().await;
}

/// The page of someone who may not read the root's title shows it as missing.
#[tokio::test]
async fn a_called_handler_reads_a_private_root_as_absent() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, target, class) = private_space(dir.path()).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, target, 11, grant).await;
    let card = pattern(&mut owner, target, CARD, 1).await;
    let private = Value::Record([(1, text("Alice only")), (2, Value::Int(class.into()))].into());
    let root = instance(&mut owner, target, &card, 2, &[("title", private)]).await;
    designate(&mut owner, root).await;
    let source = noting("name?", "title", MAYBE, "PerSpace");
    let page = pattern(&mut owner, target, &source, 3).await;
    let app = instance(&mut owner, target, &page, 4, &[]).await;

    // Everybody may read `seen`, so the title cannot go there.
    let call = unit_event(&mut owner, app, "note", 6).await;
    let reply = invoke(&mut owner, call).await;
    assert!(
        matches!(&reply.outcomes[0].kind, Outcome::Refused { reason }
            if reason.class() == ReasonClass::Label),
        "{reply:?}"
    );
    shows(open(&server, 1, app, &page).await, "nothing");

    let mut writer = server.connect(2).await;
    invoke_unit(&mut writer, app, "note", 7).await;
    shows(open(&server, 2, app, &page).await, "missing");
    server.stop().await;
}

/// The export of a root can contain a call, whose marker the read needs, and a
/// field that only a tab of the root has.
#[tokio::test]
async fn a_called_handler_reads_exports_with_a_call_and_a_session_field() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let target = space_for_root(&mut owner).await;
    let source = r#"
import {handler,once,pattern,type Default,type PatternState,type PerSession,type PerUser,UI} from "@commonfabric/pattern-language";
type State = {visits:Default<number,0>, draft:PerSession<Default<string,"empty">>};
const visit = handler<{by:number},Pick<State,"visits">>(({by},s)=>{ s.visits = s.visits + by; });
export const Page = pattern((s:PatternState<State>)=>{
    const send = visit(s);
    const state = once<PerUser<boolean>>(send, {by:1}).pending ? "waits" : "sent";
    return { send, state, draft:s.draft, [UI]: <p>{state}{s.visits}</p> };
});
"#;
    let card = save_as(&mut owner, target, source, 1, true).await;
    let root = instance(&mut owner, target, &card, 2, &[]).await;
    designate(&mut owner, root).await;
    let mut apps = Vec::new();
    for (n, export) in [(10, "state"), (20, "draft")] {
        let source = noting("name", export, "s.name", "PerUser");
        let page = pattern(&mut owner, target, &source, n).await;
        let app = instance(&mut owner, target, &page, n + 1, &[]).await;
        apps.push((app, page));
    }
    let [(state, state_page), (draft, draft_page)] = &apps[..] else {
        unreachable!()
    };
    invoke_unit(&mut owner, *state, "note", 30).await;
    shows(open(&server, 1, *state, state_page).await, "waits");
    invoke_unit(&mut owner, *draft, "note", 31).await;
    shows(open(&server, 1, *draft, draft_page).await, "empty");

    // Opening the root's page sends the event, which writes the marker.
    open(&server, 1, root, &card).await;
    for n in 40..60 {
        invoke_unit(&mut owner, *state, "note", n).await;
        let ServerMessage::First(first) = open(&server, 1, *state, state_page).await else {
            panic!()
        };
        if contains_value(&first.rows, text("sent")) {
            server.stop().await;
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    panic!("the marker was never read");
}

/// A page over a state with a field that only the first person may read, and
/// with a text editor if `editing`.
pub(super) fn owned_page(state: &str, content: &str, editing: bool) -> String {
    let source = r#"
import {handler,isUnavailable,pattern,type Confidential,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Titled = {title:string;note?:string;items:{name:string}[]};
type State = {STATE;log:Default<string,"empty">;body:Default<Text,"">};
const copy = handler<void,State>((_,s)=>{s.log="none";});
export const Page = pattern((s:PatternState<State>)=>({
    copy:copy(s), [UI]:<div>EDITOR CONTENT</div>
}));
"#;
    let editor = if editing {
        "<cf-code-editor $value={s.body}/>"
    } else {
        ""
    };
    source
        .replace("OWNER", &did(&id(1)))
        .replace("STATE", state)
        .replace("EDITOR", editor)
        .replace("CONTENT", content)
}

const TITLED: &str = r#"
import {pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string;items:Default<{name:string}[],[{name:"listed"}]>}>)=>({
    title:s.title, items:s.items.map(i=>({name:i.name}))
}));
"#;

/// The ways that a page of the first space reaches [`TITLED`]: whether the
/// instance is in another space, and whether the page has a text editor.
const REACHES: [(bool, bool); 4] = [(false, false), (true, false), (false, true), (true, true)];

/// A field or a list that only the first person may read, and that a page holds
/// before or after its public fields. The numbers of a lock decide that order.
fn private_place(lock: &PlanLock, list: bool, before: bool) -> Option<&'static str> {
    let shared = lock.relations.active["entry#Page/PerSpace"];
    let fields = &lock.fields[&shared].active;
    if list {
        ["row0", "row1", "row2"]
            .into_iter()
            .find(|name| (lock.relations.active[&format!("entry#Page.{name}")] < shared) == before)
    } else {
        ["ref0", "ref1", "ref2"]
            .into_iter()
            .find(|&name| (fields[name] < fields["shown"]) == before)
    }
}

// DATA-12, CORE-55. The label of the place that names an instance says who may read
// through that place. A public field that names the same instance shows it to everyone,
// in whichever order the page holds the two.
#[tokio::test]
async fn a_public_field_shows_an_instance_that_a_private_field_names_too() {
    let (_dir, server, mut owner, [near, far, _]) = three_spaces().await;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    let mut notes = vec![];
    for space in [near, far] {
        let lock = pattern(&mut owner, space, TITLED, next()).await;
        let title = [("title", text("first"))];
        notes.push(instance(&mut owner, space, &lock, next(), &title).await);
    }
    let mut state = String::from("shown?:InstanceRef<Titled>");
    let mut handlers = String::new();
    let mut verbs = String::new();
    for i in 0..3 {
        state += &format!(";ref{i}?:Confidential<InstanceRef<Titled>,Owner>");
        state += &format!(";row{i}:Confidential<Default<{{card:InstanceRef<Titled>}}[],[]>,Owner>");
        handlers += &format!(
            "const add{i} = handler<void,State>((_,s)=>{{if (s.shown!==undefined) s.row{i}.push({{card:s.shown}});}});\n"
        );
        verbs += &format!("row{i}:add{i}(s), ");
    }
    let content = "{s.shown===undefined?null:<div><p>{s.shown.title}</p><p>{s.shown.note??\"no note\"}</p><p>{isUnavailable(s.shown.title)?\"gone\":\"there\"}</p></div>}";
    let mut wrong = vec![];
    for editing in [false, true] {
        let source = owned_page(&state, content, editing)
            .replace("const copy", &format!("{handlers}const copy"))
            .replace("copy:copy(s)", &format!("{verbs}copy:copy(s)"));
        for (list, before) in [(false, false), (false, true), (true, false), (true, true)] {
            // Another lineage has other numbers.
            let (page, name) = loop {
                let page = pattern(&mut owner, near, &source, next()).await;
                if let Some(name) = private_place(&page, list, before) {
                    break (page, name);
                }
            };
            for (elsewhere, _) in REACHES.iter().filter(|r| r.1 == editing) {
                let note = if *elsewhere {
                    address(&server, notes[1])
                } else {
                    Value::Ref(notes[0].1)
                };
                let bound = [("shown", note.clone()), (name, note)];
                let bound = &bound[..if list { 1 } else { 2 }];
                let app = instance(&mut owner, near, &page, next(), bound).await;
                if list {
                    invoke_unit(&mut owner, app, name, next()).await;
                }
                for viewer in [1, 2] {
                    let reply = open(&server, viewer, app, &page).await;
                    for expected in ["first", "no note", "there"] {
                        if !matches!(&reply, ServerMessage::First(first)
                            if contains_value(&first.rows, text(expected)))
                        {
                            wrong.push((expected, list, before, *elsewhere, editing, viewer));
                        }
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// DATA-12. A page gets each field of a bound instance as an input of its own.
// The field keeps the label of the input that names the instance.
#[tokio::test]
async fn a_private_input_keeps_the_fields_of_its_instance_private() {
    let (_dir, server, mut owner, [near, far, _]) = three_spaces().await;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    let mut notes = vec![];
    for space in [near, far] {
        let lock = pattern(&mut owner, space, TITLED, next()).await;
        notes.push(
            instance(
                &mut owner,
                space,
                &lock,
                next(),
                &[("title", text("first"))],
            )
            .await,
        );
    }
    let reads = [
        ("<p>{s.card.title}</p>", "first"),
        (
            "<ul>{s.card.items.map(i=><li>{i.name}</li>)}</ul>",
            "listed",
        ),
        (
            "<p>{isUnavailable(s.card.title)?\"gone\":\"there\"}</p>",
            "there",
        ),
    ];
    let mut wrong = vec![];
    for (read, private) in reads {
        for editing in [false, true] {
            let state = "card:Confidential<InstanceRef<Titled>,Owner>";
            let source = owned_page(state, read, editing);
            let page = pattern(&mut owner, near, &source, next()).await;
            for (elsewhere, _) in REACHES.iter().filter(|r| r.1 == editing) {
                let note = if *elsewhere {
                    address(&server, notes[1])
                } else {
                    Value::Ref(notes[0].1)
                };
                let app = instance(&mut owner, near, &page, next(), &[("card", note)]).await;
                shows(open(&server, 1, app, &page).await, private);
                if let ServerMessage::First(first) = open(&server, 2, app, &page).await {
                    for rows in [&first.rows, &first.support_rows] {
                        if contains_value(rows, text(private)) {
                            wrong.push((private, *elsewhere, editing));
                        }
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// VIEW-83. Other people cannot tell whether a private field or a private input of a
// page is set, whether or not the page asks if the value is available.
#[tokio::test]
async fn a_private_input_looks_the_same_whether_it_is_set() {
    let (_dir, server, mut owner, [near, far, _]) = three_spaces().await;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    let mut notes = vec![];
    for space in [near, far] {
        let lock = pattern(&mut owner, space, TITLED, next()).await;
        let title = [("title", text("first"))];
        notes.push(instance(&mut owner, space, &lock, next(), &title).await);
    }
    let state = "secret?:Confidential<string,Owner>;card?:Confidential<InstanceRef<Titled>,Owner>";
    let secret = text("first");
    let bindings = [
        vec![],
        vec![("secret", secret.clone()), ("card", Value::Ref(notes[0].1))],
        vec![("secret", secret), ("card", address(&server, notes[1]))],
    ];
    let mut wrong = vec![];
    for content in [
        "<p>{s.secret}</p>",
        "{isUnavailable(s.secret)?<p>{\"gone \"+s.log}</p>:<p>{s.secret}</p>}",
        "<p>{s.card?.title}</p>",
        "{isUnavailable(s.card?.title)?<p>{\"gone \"+s.log}</p>:<p>{s.card?.title}</p>}",
        "{s.card===undefined?<p>{\"no \"+s.log}</p>:isUnavailable(s.card.title)?<p>{\"gone \"+s.log}</p>:<p>{s.card.title}</p>}",
    ] {
        for editing in [false, true] {
            let source = owned_page(state, &format!("<p>{{s.log}}</p>{content}"), editing);
            let page = pattern(&mut owner, near, &source, next()).await;
            let mut answers = std::collections::BTreeSet::new();
            for bound in &bindings {
                let app = instance(&mut owner, near, &page, next(), bound).await;
                let expected = if bound.is_empty() { "empty" } else { "first" };
                shows(open(&server, 1, app, &page).await, expected);
                answers.insert(match open(&server, 2, app, &page).await {
                    ServerMessage::First(first) => ["empty", "first", "gone empty", "no empty"]
                        .map(|t| contains_value(&first.rows, text(t)))
                        .map(|shown| if shown { "yes" } else { "no" })
                        .join(" "),
                    ServerMessage::Refusal(refusal) => format!("{:?}", refusal.reason),
                    reply => panic!("{reply:?}"),
                });
            }
            if answers.len() != 1 {
                wrong.push((content, editing, answers));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// VIEW-83. A page reads instances through at most eleven references, and one with a
// text editor through twelve. The last of them can hold a private input that leads
// one further, and other people cannot tell that it does.
#[tokio::test]
async fn a_long_chain_looks_the_same_whether_its_last_private_input_is_set() {
    let last = r#"
import {pattern,type Confidential,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State = {title:string;card?:Confidential<InstanceRef<{title:string}>,Owner>};
export const Page = pattern((s:PatternState<State>)=>({title:s.title}));
"#
    .replace("OWNER", &did(&id(1)));
    let link = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern(({card}:PatternState<{card:InstanceRef<{title:string}>}>)=>({title:card.title}));
"#;
    let (_dir, server, mut owner, [near, ..]) = three_spaces().await;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    let titled = [("title", text("first"))];
    let lock = pattern(&mut owner, near, TITLED, next()).await;
    let note = instance(&mut owner, near, &lock, next(), &titled).await;
    let last = pattern(&mut owner, near, &last, next()).await;
    let link = pattern(&mut owner, near, link, next()).await;
    let content = "<p>{s.log}</p>{isUnavailable(s.card.title)?null:<p>{s.card.title}</p>}";
    for (editing, links) in [(false, 10), (true, 11)] {
        let source = owned_page("card:InstanceRef<{title:string}>", content, editing);
        let page = pattern(&mut owner, near, &source, next()).await;
        for set in [false, true] {
            let mut bound = titled.to_vec();
            if set {
                bound.push(("card", Value::Ref(note.1)));
            }
            let mut end = instance(&mut owner, near, &last, next(), &bound).await;
            for _ in 0..links {
                let bound = [("card", Value::Ref(end.1))];
                end = instance(&mut owner, near, &link, next(), &bound).await;
            }
            let bound = [("card", Value::Ref(end.1))];
            let app = instance(&mut owner, near, &page, next(), &bound).await;
            shows(open(&server, 2, app, &page).await, "first");
        }
    }
    server.stop().await;
}

// VIEW-83. A person whose connection was lost asks for the changes since then. The
// kind of answer does not tell them whether a private input of the page is set.
#[tokio::test]
async fn a_private_input_looks_the_same_after_a_lost_connection() {
    let source = r#"
import {handler,pattern,type Confidential,type Default,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State = {card?:Confidential<InstanceRef<{title:string}>,Owner>;log:Default<string,"empty">};
const copy = handler<void,State>((_,s)=>{s.log="none";});
export const Page = pattern((s:PatternState<State>)=>({copy:copy(s),[UI]:<p>{s.log}</p>}));
"#
    .replace("OWNER", &did(&id(1)));
    let mut answers = vec![];
    for set in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let space = space_for_root(&mut owner).await;
        let reader = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut owner, space, 10, reader).await;
        let lock = pattern(&mut owner, space, TITLED, 11).await;
        let title = [("title", text("first"))];
        let note = instance(&mut owner, space, &lock, 12, &title).await;
        let page = save_as(&mut owner, space, &source, 13, true).await;
        let bound = [("card", Value::Ref(note.1))];
        let bound = if set { &bound[..] } else { &[] };
        let root = instance(&mut owner, space, &page, 14, bound).await;
        designate(&mut owner, root).await;
        let first = shows(open(&server, 2, root, &page).await, "empty");

        let copy = unit_event(&mut owner, root, "copy", 15).await;
        result(&invoke_when_free(&mut owner, copy).await);
        let resume = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 43,
            space: space.0.to_vec(),
            instance: root.1.to_vec(),
            view: page.views.active["entry#Page.[UI]"],
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: Some(first.positions),
            include_changes: false,
            session_values: vec![],
        });
        let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
        answers.push(match open_view(&mut tab, resume.encode().unwrap()).await {
            ServerMessage::First(first) => {
                assert_value(&first.rows, text("none"));
                "a new view"
            }
            ServerMessage::Frame(frame) => {
                let mut deltas = frame.deltas.iter();
                assert!(deltas.any(|d| contains_value(&d.delta, text("none"))));
                "the changes"
            }
            reply => panic!("{reply:?}"),
        });
        server.stop().await;
    }
    assert_eq!(answers[0], answers[1]);
}

// DATA-12. A page that is open while its owner lets a private input name another
// instance tells other people nothing of either instance.
#[tokio::test]
async fn an_open_page_sends_nothing_when_a_private_input_changes() {
    let (_dir, server, mut owner, [near, far, _]) = three_spaces().await;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    let mut notes = vec![];
    for space in [near, far] {
        let lock = pattern(&mut owner, space, TITLED, next()).await;
        for title in ["first", "second"] {
            let title = [("title", text(title))];
            notes.push(instance(&mut owner, space, &lock, next(), &title).await);
        }
    }
    let state = "card:Confidential<InstanceRef<Titled>,Owner>";
    // The last page holds the input and shows nothing of it, so it opens for everyone.
    let reads = [
        "<p>{s.card.title}</p>",
        "<p>{isUnavailable(s.card.title)?\"gone\":s.card.title}</p>",
        "",
    ];
    let mut wrong = vec![];
    for read in reads {
        for editing in [false, true] {
            let content = format!("<p>{{s.log}}</p>{read}");
            let source = owned_page(state, &content, editing);
            let page = pattern(&mut owner, near, &source, next()).await;
            for (elsewhere, _) in REACHES.iter().filter(|r| r.1 == editing) {
                let named = |i: usize| match elsewhere {
                    true => address(&server, notes[2 + i]),
                    false => Value::Ref(notes[i].1),
                };
                let bound = [("card", named(0))];
                let app = instance(&mut owner, near, &page, next(), &bound).await;
                let mut open_page = match read {
                    "" => None,
                    _ => Some(watch(&server, 1, app, &page, "first").await),
                };
                let case = (read, *elsewhere, editing);
                let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
                let view = page.views.active["entry#Page.[UI]"];
                let reply = open_view(&mut tab, subscription(app.0, app.1, view)).await;
                let shown = matches!(&reply, ServerMessage::First(_));
                if shown != read.is_empty() {
                    wrong.push((case, format!("the page opens: {shown}")));
                }

                let card = page.exports.active["input:entry#Page.card"];
                bind_input(&mut owner, near, app.1, card, next(), named(1)).await;
                if let Some(page) = &mut open_page {
                    updates(page, "second").await;
                }
                let copy = unit_event(&mut owner, app, "copy", next()).await;
                result(&invoke_when_free(&mut owner, copy).await);
                if !shown {
                    continue;
                }
                loop {
                    let bytes = receive(&mut tab).await;
                    let (frame, _) = FrameMessage::decode_batch(&bytes).unwrap();
                    let has = |t| {
                        let mut deltas = frame.deltas.iter();
                        deltas.any(|d| contains_value(&d.delta, text(t)))
                    };
                    let last = has("none");
                    if has("second") || !last && !frame.deltas.is_empty() {
                        wrong.push((case, format!("{frame:?}")));
                    }
                    if last {
                        break;
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

/// Labels the existence of an instance as Alice's, while no server runs.
pub(super) fn protect(dir: &Path, instance: Space) {
    let class = intern(dir, instance.0, alice());
    let mut store = Store::open(database(dir, instance.0)).unwrap();
    let id = Id::from_bytes(instance.1);
    store.write(|w| w.label_instance(id, class)).unwrap();
}

// LABEL-38. An event can name an instance that lacks a value which its handler reads.
// Only a person who may know of the instance is told so. Anybody else gets the answer
// for an instance that does not exist.
#[tokio::test]
async fn an_event_does_not_tell_that_a_protected_instance_exists() {
    use super::part_lookups::verb_reply;
    use commonfabric_core_protocol::argument::Argument;
    let source = r#"
import {handler,pattern,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Noted = {title:string;note:string};
type State = {log:Default<string,"none">};
const read = handler<{card:InstanceRef<Noted>},State>(({card},s)=>{s.log=card.note;});
export const Page = pattern((s:PatternState<State>)=>({read:read(s),log:s.log}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let writer = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 10, writer).await;
    let lock = pattern(&mut owner, space, TITLED, 11).await;
    let title = [("title", text("first"))];
    let shared = instance(&mut owner, space, &lock, 12, &title).await;
    let private = instance(&mut owner, space, &lock, 13, &title).await;
    let lock = pattern(&mut owner, space, source, 14).await;
    let page = instance(&mut owner, space, &lock, 15, &[]).await;
    drop(owner);
    server.stop().await;
    protect(dir.path(), private);

    let server = Server::start(dir.path(), 99).await;
    let absent = (space.0, [9; 32]);
    let mut n = 20;
    for who in [1, 2] {
        let mut caller = server.connect(who).await;
        let mut missing = None;
        for (card, known) in [(shared, true), (absent, false), (private, who == 1)] {
            n += 1;
            let address = format!(
                "cf://{}/{}/cfrow1:{}",
                server.addr,
                did(&card.0),
                hex::encode(card.1)
            );
            let found = lookup_address(&mut caller, address).await;
            let shown = matches!(found, Resolved::Found { .. });
            assert_eq!(shown, known, "event {n}: {found:?}");
            let card = vec![("card", Argument::Handle(card.1))];
            let reply = verb_reply(&mut caller, page, "read", n, card).await;
            if known {
                let outcome = &reply.outcomes[0].kind;
                assert!(
                    matches!(outcome, Outcome::Refused { reason } if reason.class() == ReasonClass::Handler),
                    "event {n}: {outcome:?}"
                );
            } else {
                let answer = &reply.replies[0].kind;
                assert!(
                    matches!(answer, Outcome::Rejected { reason } if reason.class() == ReasonClass::NotFound),
                    "event {n}: {answer:?}"
                );
                if let Some(absent) = missing.replace(answer.clone()) {
                    assert_eq!(answer, &absent, "event {n}");
                }
            }
        }
    }
    server.stop().await;
}

// LABEL-32. A public field and a wish can name an instance that only one person may
// know of. What that person reads through them keeps the label of the instance's
// existence, and is the same whether or not a private field names the instance too.
#[tokio::test]
async fn a_protected_instance_keeps_its_values_private() {
    let home = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Titled = {title:string;note?:string;items:{name:string}[]};
export const Page = pattern((s:PatternState<{shown:InstanceRef<Titled>}>)=>({shown:s.shown}));
"#;
    let field = "shown?:InstanceRef<Titled>";
    let wish = "shown?:Wish<InstanceRef<Titled>,\"home\",\"shown\">";
    let content = "{s.shown===undefined?null:<p>{s.shown.title}</p>}";
    let cases = [
        (field, &["shown"][..], false),
        (field, &["shown"], true),
        (wish, &[], false),
        (wish, &["mine"], false),
        (wish, &[], true),
        (wish, &["mine"], true),
    ];
    let mut wrong = vec![];
    for (shown, names, editing) in cases {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        // A wish reads the first person's home, where nobody else has access.
        let number = if shown == wish { 1 } else { 10 };
        let mut space = genesis(number, 1, 7);
        space.genesis.root = Some(commonfabric_core_ir::plan::LineageId([42; 32]));
        space.genesis.sign(&key(number)).unwrap();
        let place = (id(number), create(&mut owner, &space).await);
        if shown == field {
            let writer = SpaceVerb::Grant(person(2), Role::Writer);
            commit(&mut owner, place, 10, writer).await;
        }
        let lock = pattern(&mut owner, place, TITLED, 11).await;
        let note = instance(&mut owner, place, &lock, 12, &[("title", text("first"))]).await;
        let lock = save_as(&mut owner, place, home, 13, true).await;
        let bound = [("shown", Value::Ref(note.1))];
        let root = instance(&mut owner, place, &lock, 14, &bound).await;
        designate(&mut owner, root).await;
        let state = format!("mine?:Confidential<InstanceRef<Titled>,Owner>;{shown}");
        let source = owned_page(&state, content, editing)
            .replace("{handler,", "{handler,type Wish,")
            .replace("\"none\"", "s.shown===undefined?\"none\":s.shown.title");
        let page = pattern(&mut owner, place, &source, 15).await;
        let bound = names
            .iter()
            .map(|&name| (name, Value::Ref(note.1)))
            .collect::<Vec<_>>();
        let app = instance(&mut owner, place, &page, 16, &bound).await;
        drop(owner);
        server.stop().await;
        protect(dir.path(), note);

        let server = Server::start(dir.path(), 99).await;
        let case = (shown, names, editing);
        let reply = open(&server, 1, app, &page).await;
        if !matches!(&reply, ServerMessage::First(first) if contains_value(&first.rows, text("first")))
        {
            wrong.push((case, format!("the first person gets {reply:?}")));
        }
        let mut owner = server.connect(1).await;
        let copy = unit_event(&mut owner, app, "copy", 20).await;
        let reply = invoke(&mut owner, copy).await;
        if !matches!(&reply.outcomes[0].kind, Outcome::Refused { reason }
            if reason.class() == ReasonClass::Label)
        {
            wrong.push((case, format!("the copy gets {:?}", reply.outcomes)));
        }
        if shown == field
            && let ServerMessage::First(first) = open(&server, 2, app, &page).await
        {
            for rows in [&first.rows, &first.support_rows] {
                if contains_value(rows, text("first")) {
                    wrong.push((case, "the second person gets the title".into()));
                }
            }
        }
        server.stop().await;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// XSPACE-59, LABEL-32. An instance that looks itself up reads nothing of itself. The
// reason is as private as a value of the instance would be.
#[tokio::test]
async fn the_reason_of_a_lookup_that_closes_a_cycle_has_the_label_of_the_instance() {
    let home = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type State = {shown:InstanceRef<{title:string}>};
export const Page = pattern((s:PatternState<State>)=>({shown:s.shown}));
"#;
    let source = r#"
import {isUnavailable,pattern,type InstanceRef,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
type State = {title:string;itself?:Wish<InstanceRef<{title:string}>,"home","shown">};
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title,
    [UI]:<p>{s.itself===undefined ? "none" : isUnavailable(s.itself.title) ? "bound" : s.itself.title}</p>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let mut space = genesis(1, 1, 7);
    space.genesis.root = Some(commonfabric_core_ir::plan::LineageId([42; 32]));
    space.genesis.sign(&key(1)).unwrap();
    let place = (id(1), create(&mut owner, &space).await);
    let page = pattern(&mut owner, place, source, 11).await;
    let app = instance(&mut owner, place, &page, 12, &[("title", text("first"))]).await;
    let lock = save_as(&mut owner, place, home, 13, true).await;
    let root = instance(
        &mut owner,
        place,
        &lock,
        14,
        &[("shown", Value::Ref(app.1))],
    )
    .await;
    designate(&mut owner, root).await;
    drop(owner);
    for protected in [false, true] {
        if protected {
            server.stop().await;
            protect(dir.path(), app);
            server = Server::start(dir.path(), 99).await;
        }
        let first = shows(open(&server, 1, app, &page).await, "bound");
        let labels = bound_labels(&first);
        let own = &alice().confidentiality[0];
        let private = labels
            .iter()
            .any(|label| label.confidentiality.contains(own));
        assert_eq!(private, protected, "{labels:?}");
    }
    server.stop().await;
}

// LABEL-32, LANG-125. Whatever a page reads of an instance that only one person may
// know of tells that it is there: a value, a list or one of its elements, whether a
// value is available, the person's role, the members and the result of a query. No
// handler makes it public.
#[tokio::test]
async fn nothing_that_is_read_of_a_protected_instance_becomes_public() {
    let titled = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page=pattern((s:PatternState<{title:string;kept:{name:string}[]}>)=>({
    title:s.title, items:[{name:s.title}], kept:s.kept.map(k=>({name:k.name})), found:(q:{limit:number})=>[{name:s.title}].slice(0,q.limit)
}));
"#;
    let between = r#"
import {members,myRole,pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type Card={found:(q:{limit:number})=>{name:string}[]};
type State={named?:InstanceRef<{}>;read?:InstanceRef<Card>};
export const Page=pattern((s:PatternState<State>)=>({
    role:s.named===undefined?"none":myRole(s.named)==="owner"?"mine":"other",
    people:s.named===undefined?0:members(s.named).length,
    first:s.named===undefined?"none":members(s.named).at(0)?.role==="owner"?"owner":"other",
    found:s.read===undefined?0:s.read.found({limit:1}).length,
    name:s.read===undefined?"none":s.read.found({limit:1}).at(0)?.name??"none"
}));
"#;
    let source = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type Card={title:string;items:{name:string}[];kept:{name:string}[]};
type Between={role:string;people:number;first:string;found:number;name:string};
type State={card:InstanceRef<Card>;between:InstanceRef<Between>;log:Default<string,"empty">;body:Default<Text,"">};
const title=handler<void,State>((_,s)=>{s.log=s.card.title;});
const list=handler<void,State>((_,s)=>{s.log=s.card.items.length===1?"one":"other";});
const item=handler<void,State>((_,s)=>{s.log=s.card.items.at(0)?.name??"none";});
const sought=handler<void,State>((_,s)=>{s.log=s.card.items.find(i=>i.name==="first")?.name??"none";});
const each=handler<void,State>((_,s)=>{for(const i of s.card.items){s.log=i.name;}});
const keptItem=handler<void,State>((_,s)=>{s.log=s.card.kept.at(0)?.name??"none";});
const keptSought=handler<void,State>((_,s)=>{s.log=s.card.kept.find(i=>i.name==="first")?.name??"none";});
const keptEach=handler<void,State>((_,s)=>{for(const i of s.card.kept){s.log=i.name;}});
const asks=handler<void,State>((_,s)=>{s.log=isUnavailable(s.card.title)?"gone":"there";});
const role=handler<void,State>((_,s)=>{s.log=s.between.role;});
const people=handler<void,State>((_,s)=>{s.log=s.between.people===1?"one":"other";});
const first=handler<void,State>((_,s)=>{s.log=s.between.first;});
const found=handler<void,State>((_,s)=>{s.log=s.between.found===1?"one":"other";});
const name=handler<void,State>((_,s)=>{s.log=s.between.name;});
export const Page=pattern((s:PatternState<State>)=>({
    title:title(s),list:list(s),asks:asks(s),role:role(s),people:people(s),first:first(s),
    found:found(s),name:name(s),item:item(s),sought:sought(s),each:each(s),
    keptItem:keptItem(s),keptSought:keptSought(s),keptEach:keptEach(s),
    [UI]:<div>EDITOR<p>{s.log}</p></div>
}));
"#;
    let mut wrong = vec![];
    for editing in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let place = space_for_root(&mut owner).await;
        let lock = pattern(&mut owner, place, titled, 11).await;
        let relation = lock.relations.active["entry#Page.kept"];
        let field = lock.fields[&relation].active["name"];
        let kept = Value::Array(vec![Some(Value::Record([(field, text("first"))].into()))]);
        let bound = [("title", text("first")), ("kept", kept)];
        let note = instance(&mut owner, place, &lock, 12, &bound).await;
        let lock = pattern(&mut owner, place, between, 13).await;
        let named = Value::Ref(note.1);
        let bound = [("named", named.clone()), ("read", named.clone())];
        let middle = instance(&mut owner, place, &lock, 14, &bound).await;
        let editor = if editing {
            "<cf-code-editor $value={s.body}/>"
        } else {
            ""
        };
        let page = pattern(&mut owner, place, &source.replace("EDITOR", editor), 15).await;
        let bound = [("card", named), ("between", Value::Ref(middle.1))];
        let app = instance(&mut owner, place, &page, 16, &bound).await;
        drop(owner);
        server.stop().await;

        for protected in [false, true] {
            if protected {
                protect(dir.path(), note);
            }
            let server = Server::start(dir.path(), 99).await;
            let mut owner = server.connect(1).await;
            let verbs = [
                "title",
                "list",
                "asks",
                "role",
                "people",
                "first",
                "found",
                "name",
                "item",
                "sought",
                "each",
                "keptItem",
                "keptSought",
                "keptEach",
            ];
            for (n, verb) in (20..).zip(verbs) {
                let event = unit_event(&mut owner, app, verb, n + 20 * u8::from(protected)).await;
                let reply = invoke(&mut owner, event).await;
                let outcome = &reply.outcomes[0].kind;
                let expected = match outcome {
                    Outcome::Committed { .. } => !protected,
                    Outcome::Refused { reason } => {
                        protected && reason.class() == ReasonClass::Label
                    }
                    _ => false,
                };
                if !expected {
                    wrong.push((editing, protected, verb, format!("{outcome:?}")));
                }
            }
            drop(owner);
            server.stop().await;
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Creates a page whose button calls the verb of a card, which writes a value per
/// tab. With a text on the page, the other server engine runs the call.
async fn leaving(
    dir: &Path,
    editing: bool,
) -> (
    PlanLock,
    ([u8; 32], [u8; 32]),
    ([u8; 32], [u8; 32]),
    [u8; 32],
) {
    let card = r#"
import {handler,pattern,type PatternState,type PerSession} from "@commonfabric/pattern-language";
type State={draft?:PerSession<string>};
const write=handler<void,State>((_,s)=>{s.draft="left";});
export const Page=pattern((s:PatternState<State>)=>({draft:s.draft,write:write(s)}));
"#;
    let source = r#"
import {handler,pattern,type Default,type InstanceRef,type PatternState,type Text,type Verb,UI} from "@commonfabric/pattern-language";
type Card={write:Verb<void>};
type State={card:InstanceRef<Card>;body:Default<Text,"">};
const call=handler<void,State>((_,s)=>{s.card.write();});
export const Page=pattern((s:PatternState<State>)=>({
    [UI]:<div>EDITOR<button onClick={call(s)}>Call</button></div>
}));
"#;
    let server = Server::start(dir, 99).await;
    let mut owner = server.connect(1).await;
    let place = space_for_root(&mut owner).await;
    let lock = pattern(&mut owner, place, card, 11).await;
    let note = instance(&mut owner, place, &lock, 12, &[]).await;
    let editor = if editing {
        "<cf-code-editor $value={s.body}/>"
    } else {
        ""
    };
    let page = pattern(&mut owner, place, &source.replace("EDITOR", editor), 13).await;
    let bound = [("card", Value::Ref(note.1))];
    let app = instance(&mut owner, place, &page, 14, &bound).await;
    let plan = describe_app(&mut owner, app).await.plan_hash.0;
    drop(owner);
    server.stop().await;
    (page, app, note, plan)
}

/// Whether the rows of a frame contain a text.
fn frame_holds(frame: &FrameMessage, text: &str) -> bool {
    let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut deltas = frame.deltas.iter();
    deltas.any(|d| d.delta.windows(bytes.len()).any(|w| w == bytes))
}

// LABEL-32. The values that a called verb leaves in the caller's tab are read of its
// instance too. They tell that it is there.
#[tokio::test]
async fn what_a_call_leaves_in_the_tab_tells_of_a_protected_instance() {
    let [clause] = &alice().confidentiality[..] else {
        panic!()
    };
    let [Atom::User(reader)] = &clause[..] else {
        panic!()
    };
    let mut wrong = vec![];
    for editing in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (page, app, note, plan) = leaving(dir.path(), editing).await;
        for protected in [false, true] {
            if protected {
                protect(dir.path(), note);
            }
            let server = Server::start(dir.path(), 99).await;
            let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
            let view = page.views.active["entry#Page.[UI]"];
            open_view(&mut tab, subscription(app.0, app.1, view)).await;

            // The page's own handler, as its button names it.
            let nonce = 20 + u8::from(protected);
            let mut press = event(app, nonce, SpaceVerbId::Leave, vec![0; 4], None);
            press.handler = page.handlers.active["entry#call"];
            press.plan = Some(plan);
            let frame = invoke(&mut tab, press).await;
            let committed = matches!(frame.outcomes[0].kind, Outcome::Committed { .. });
            let labeled = frame_holds(&frame, reader);
            if !committed || !frame_holds(&frame, "left") || labeled != protected {
                wrong.push((editing, protected, format!("{frame:?}")));
            }
            drop(tab);
            server.stop().await;
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// What a called verb leaves in a tab on a branch stays off the main line. A merge
/// runs the event with the values that its writer's tab named, and not with those of
/// the tab that merges.
#[tokio::test]
async fn a_branch_and_the_main_line_share_no_value_that_a_call_leaves_in_the_tab() {
    let card = r#"
import {handler,pattern,type Default,type PatternState,type PerSession} from "@commonfabric/pattern-language";
type State={draft?:PerSession<string>;log:Default<string,"log">};
const write=handler<void,State>((_,s)=>{s.draft="left";});
const note=handler<void,State>((_,s)=>{s.log=`${s.log}<${s.draft??"nothing"}>`;});
export const Page=pattern((s:PatternState<State>)=>({log:s.log,write:write(s),note:note(s)}));
"#;
    let source = r#"
import {handler,pattern,type InstanceRef,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
type State={card:InstanceRef<{write:Verb<void>;note:Verb<void>}>};
const write=handler<void,State>((_,s)=>{s.card.write();});
const note=handler<void,State>((_,s)=>{s.card.note();});
export const Page=pattern((s:PatternState<State>)=>({
    [UI]:<div><button onClick={write(s)}>Write</button><button onClick={note(s)}>Note</button></div>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let place = space_for_root(&mut owner).await;
    let lock = pattern(&mut owner, place, card, 11).await;
    let card = instance(&mut owner, place, &lock, 12, &[]).await;
    let page = pattern(&mut owner, place, source, 13).await;
    let app = instance(
        &mut owner,
        place,
        &page,
        14,
        &[("card", Value::Ref(card.1))],
    )
    .await;
    let plan = describe_app(&mut owner, app).await.plan_hash.0;
    let branch = fork_now(&mut owner, place, 15).await;
    let log = lock.views.active["entry#Page.log"];

    let url = format!("ws://{}/ws", server.addr);
    let mut tab = socket::authenticate_url(url.clone(), 1).await;
    let mut rehearsal = socket::authenticate_url(url, 1).await;
    let view = subscription(app.0, app.1, page.views.active["entry#Page.[UI]"]);
    for (tab, on) in [(&mut tab, None), (&mut rehearsal, Some(branch))] {
        let request = ClientMessage::decode(&view).unwrap().encode_scoped(on);
        let reply = open_view(tab, request.unwrap()).await;
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
    }
    for (n, handler, on, shown) in [
        (16, "write", Some(branch), "log"),
        (17, "note", None, "log<nothing>"),
        (18, "write", None, "log<nothing>"),
        (19, "note", Some(branch), "log<nothing>"),
        (20, "note", None, "log<nothing><left>"),
    ] {
        let mut press = event(app, n, SpaceVerbId::Leave, vec![0; 4], None);
        press.handler = page.handlers.active[&format!("entry#{handler}")];
        press.plan = Some(plan);
        let press = ClientMessage::Event(press).encode_scoped(on).unwrap();
        let tab = on.map_or(&mut tab, |_| &mut rehearsal);
        let reply = FrameMessage::decode_batch(&exchange(tab, press).await);
        let reply = reply.unwrap().0;
        let kind = &reply.outcomes[0].kind;
        assert!(matches!(kind, Outcome::Committed { .. }), "{n}: {kind:?}");
        assert!(
            holds(&rows(&mut owner, card, log, None).await, shown),
            "{n}"
        );
    }
    let merge = one(branch.to_le_bytes());
    let merge = event(place, 21, SpaceVerbId::Merge, merge, None);
    // A merge ends the connections that have a page of the space, also this one.
    exchange(&mut tab, ClientMessage::Event(merge).encode().unwrap()).await;
    let merged = rows(&mut owner, card, log, None).await;
    assert!(holds(&merged, "log<nothing><left><nothing>"));
    server.stop().await;
}

// LABEL-32. A tab field of the board that everyone may read cannot hold a reference to
// a protected instance, whichever instance's handler writes it. So a verb of the board
// that a later press calls cannot tell everyone that there is one.
#[tokio::test]
async fn a_called_verb_does_not_tell_of_a_protected_instance_through_the_tab() {
    use super::gesture::{Harness, click};
    let board = r#"
import {handler,pattern,type Default,type InstanceRef,type PatternState,type PerSession,UI} from "@commonfabric/pattern-language";
type Card=InstanceRef<{title:string}>;
type State={log:Default<string,"none">;picked:PerSession<Default<{card:Card}[],[]>>;one?:PerSession<Card>};
const pick=handler<{card:Card},State>(({card},s)=>{s.one=card;});
const add=handler<{card:Card},State>(({card},s)=>{s.picked.push({card});});
const tell=handler<void,State>((_,s)=>{s.log=s.one===undefined?"nothing":"one";});
const count=handler<void,State>((_,s)=>{for(const p of s.picked){s.log=p.card===undefined?"nothing":"some";}});
export const Page=pattern((s:PatternState<State>)=>({
    log:s.log, pick:pick(s), add:add(s), tell:tell(s), count:count(s), [UI]:<p>{s.log}</p>
}));
"#;
    let page = r#"
import {type InstanceRef,pattern,type PatternState,UI,type Verb} from "@commonfabric/pattern-language";
type Card=InstanceRef<{title:string}>;
type Board=InstanceRef<{log:string;pick:Verb<{card:Card}>;add:Verb<{card:Card}>;tell:Verb<void>;count:Verb<void>}>;
export const Page=pattern((s:PatternState<{board:Board;card:Card}>)=>({
    [UI]:<div>{s.board}
    <button onClick={()=>s.board.pick({card:s.card})}>Pick</button>
    <button onClick={()=>s.board.add({card:s.card})}>Add</button>
    <button onClick={()=>s.board.tell()}>Tell</button>
    <button onClick={()=>s.board.count()}>Count</button></div>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let place = space_for_root(&mut owner).await;
    let titled = pattern(&mut owner, place, TITLED, 11).await;
    let card = instance(&mut owner, place, &titled, 12, &[("title", text("first"))]).await;
    let lock = pattern(&mut owner, place, board, 13).await;
    let board = instance(&mut owner, place, &lock, 14, &[]).await;
    let lock = pattern(&mut owner, place, page, 15).await;
    let bound = [("board", Value::Ref(board.1)), ("card", Value::Ref(card.1))];
    let app = instance(&mut owner, place, &lock, 16, &bound).await;
    let view = lock.views.active["entry#Page.[UI]"];
    drop(owner);
    server.stop().await;

    let mut wrong = vec![];
    for protected in [false, true] {
        if protected {
            protect(dir.path(), card);
        }
        let server = Server::start(dir.path(), 99).await;
        for [fill, read] in [["Pick", "Tell"], ["Add", "Count"]] {
            let mut tab = Harness::visit(server.addr, &[(app, view, 1)]).await;
            let filled = tab.fire(0, click(fill)).await.outcome;
            for again in [false, true] {
                if again {
                    tab.reconnect_at(0, app, view).await;
                }
                tab.fire(0, click(read)).await;
                let log = tab.view(0).one("p").text.clone();
                let expected = match (read, protected) {
                    ("Tell", false) => "one",
                    (_, false) => "some",
                    // The other button finds an empty list and leaves the log.
                    (_, true) => "nothing",
                };
                if log != expected {
                    wrong.push(format!("{protected} {fill} {again}: {filled:?} {log}"));
                }
            }
        }
        server.stop().await;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// CLIENT-54. A browser of an earlier build cannot read a result that names the
// called instance. Its answer comes without one, so the next press works too.
#[tokio::test]
async fn a_session_that_does_not_name_called_values_gets_the_outcome_without_them() {
    let mut wrong = vec![];
    for editing in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (page, app, _, plan) = leaving(dir.path(), editing).await;
        let server = Server::start(dir.path(), 99).await;
        let url = format!("ws://{}/ws", server.addr);
        let view = page.views.active["entry#Page.[UI]"];
        for (named, nonces) in [(false, [30, 31]), (true, [32, 33])] {
            let mut tab = match named {
                true => socket::authenticate_url(url.clone(), 1).await,
                false => socket::authenticate_earlier(url.clone(), 1).await,
            };
            open_view(&mut tab, subscription(app.0, app.1, view)).await;
            for nonce in nonces {
                let mut press = event(app, nonce, SpaceVerbId::Leave, vec![0; 4], None);
                press.handler = page.handlers.active["entry#call"];
                press.plan = Some(plan);
                let frame = invoke(&mut tab, press).await;
                let committed = matches!(frame.outcomes[0].kind, Outcome::Committed { .. });
                if !committed || frame_holds(&frame, "left") != named {
                    wrong.push((editing, named, nonce, format!("{frame:?}")));
                }
            }
        }
        server.stop().await;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// LABEL-32. An event can name an instance that only some people may know of, if the
// sender is one of them. The reference in the argument then has the label of the
// instance's existence, also inside of a list. So the handler can keep the reference
// and what it reads through it only where that label allows it. To anybody else the
// answer is the one for an instance that does not exist.
#[tokio::test]
async fn an_event_passes_a_protected_instance_with_its_label() {
    use super::{
        cross_space_verbs::described,
        part_lookups::{send, verb_reply},
    };
    use commonfabric_core_protocol::{argument::Argument, describe::Type};
    let source = r#"
import {handler,pattern,type Confidential,type Default,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Card = InstanceRef<{title:string}>;
type State = {
    shown?:Card; rows:Default<{card:Card}[],[]>; log:Default<string,"empty">;
    mine?:Confidential<Card,Owner>; note:Confidential<Default<string,"empty">,Owner>;
};
type Event = {card:Card;cards:{card:Card}[]};
const show = handler<Event,State>(({card},s)=>{s.shown=card;});
const list = handler<Event,State>(({card},s)=>{s.rows.push({card});});
const tell = handler<Event,State>(({card},s)=>{s.log=card.title;});
const each = handler<Event,State>(({cards},s)=>{for(const c of cards){s.log=c.card.title;}});
const nested = handler<Event,State>(({cards},s)=>{for(const c of cards){s.shown=c.card;}});
const other = handler<Event,State>((_,s)=>{s.log="called";});
const write = handler<Event,State>(({card},s)=>{s.note=card.title;});
const keep = handler<Event,State>(({card},s)=>{s.mine=card;});
const recall = handler<void,State>((_,s)=>{s.note=s.mine===undefined?"none":s.mine.title;});
const clear = handler<void,State>((_,s)=>{s.note="cleared";});
export const Page = pattern((s:PatternState<State>)=>({
    show:show(s), list:list(s), tell:tell(s), each:each(s), nested:nested(s), other:other(s),
    write:write(s), keep:keep(s), recall:recall(s), clear:clear(s),
    [UI]:<div><p>{s.log}</p><p>{s.note}</p></div>
}));
"#
    .replace("OWNER", &did(&id(1)));
    let public = ["show", "list", "tell", "each", "nested"];
    for protected in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let place = space_for_root(&mut owner).await;
        let writer = SpaceVerb::Grant(person(2), Role::Writer);
        commit(&mut owner, place, 10, writer).await;
        let lock = pattern(&mut owner, place, TITLED, 11).await;
        let note = instance(&mut owner, place, &lock, 12, &[("title", text("first"))]).await;
        let page = pattern(&mut owner, place, &source, 13).await;
        let app = instance(&mut owner, place, &page, 14, &[]).await;
        drop(owner);
        server.stop().await;
        if protected {
            protect(dir.path(), note);
        }

        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let mut writer = server.connect(2).await;
        // A session can name only what the server has sent to it.
        for (socket, finds) in [(&mut owner, true), (&mut writer, !protected)] {
            for (instance, found) in [(app, true), (note, finds)] {
                let (space, row) = (did(&instance.0), hex::encode(instance.1));
                let address = format!("cf://{}/{space}/cfrow1:{row}", server.addr);
                let answer = lookup_address(socket, address).await;
                assert_eq!(
                    matches!(answer, Resolved::Found { .. }),
                    found,
                    "{answer:?}"
                );
            }
        }
        let exports = described(&mut owner, app).await.exports;
        let export = exports.iter().find(|e| e.name == "each").unwrap();
        let Some(Type::Record(fields)) = &export.event else {
            panic!("{export:?}")
        };
        let cards = fields.iter().find(|field| field.name == "cards").unwrap();
        let Type::Array(item) = &cards.ty else {
            panic!("{cards:?}")
        };
        let Type::Record(item) = &**item else {
            panic!("{item:?}")
        };
        let card = item[0].id;
        let named = |instance| {
            let row = Argument::Record([(card, Argument::Handle(instance))].into());
            vec![
                ("card", Argument::Handle(instance)),
                ("cards", Argument::Array(vec![row])),
            ]
        };

        let mut wrong = vec![];
        // The store does not withhold such a value from the other readers of a public
        // place, so the whole write is refused.
        for (n, verb) in (20..).zip(public) {
            let answer = send(&mut owner, app, verb, n, named(note.1)).await;
            if answer != protected.then_some(ReasonClass::Label) {
                wrong.push((verb, 1, answer));
            }
        }
        // The page does not hold the instance yet. A person who may not know of it
        // gets the same answer as for one that does not exist.
        for (n, verb) in (30..).zip(["other", "write", "tell"]) {
            let absent = verb_reply(&mut writer, app, verb, n, named([9; 32])).await;
            let missing = &absent.replies[0].kind;
            assert!(
                matches!(missing, Outcome::Rejected { reason } if reason.class() == ReasonClass::NotFound),
                "{missing:?}"
            );
            let reply = verb_reply(&mut writer, app, verb, n + 10, named(note.1)).await;
            if protected {
                assert_eq!(&reply.replies[0].kind, missing, "{verb}");
            } else if verb != "write" {
                let answer = &reply.outcomes[0].kind;
                assert!(matches!(answer, Outcome::Committed { .. }), "{answer:?}");
            }
        }
        for (n, verb) in (50..).zip(["other", "write"]) {
            let answer = send(&mut owner, app, verb, n, named(note.1)).await;
            if answer.is_some() {
                wrong.push((verb, 1, answer));
            }
        }
        assert!(wrong.is_empty(), "protected: {protected}, {wrong:?}");

        let shows = |reply: &ServerMessage, value| match reply {
            ServerMessage::First(first) => [&first.rows, &first.support_rows]
                .into_iter()
                .any(|rows| contains_value(rows, text(value))),
            _ => false,
        };
        let reply = open(&server, 1, app, &page).await;
        assert!(shows(&reply, "first"), "{reply:?}");
        assert!(shows(&reply, "called"), "{reply:?}");
        invoke_unit(&mut owner, app, "clear", 60).await;
        let reply = open(&server, 1, app, &page).await;
        assert!(shows(&reply, "cleared"), "{reply:?}");
        assert!(!shows(&reply, "first"), "{reply:?}");
        // The reference that the handler kept still leads to the title.
        let answer = send(&mut owner, app, "keep", 61, named(note.1)).await;
        assert_eq!(answer, None);
        invoke_unit(&mut owner, app, "recall", 62).await;
        let reply = open(&server, 1, app, &page).await;
        assert!(shows(&reply, "first"), "{reply:?}");
        let reply = open(&server, 2, app, &page).await;
        assert!(!shows(&reply, "first"), "{reply:?}");
        server.stop().await;
    }
}

/// A page that shows the text of a card, or of the main page of its space.
fn showing(field: &str, read: &str) -> String {
    r#"
import {pattern,handler,UI,isUnavailable,type InstanceRef,type PatternState,type Wish} from "@commonfabric/pattern-language";
type Card = {title:string};
type State = {title:string;card?:InstanceRef<Card>;FIELD};
const add = handler<{card:InstanceRef<Card>},State>(({card},s)=>{s.card=card;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), [UI]:<ol><li>{READ}</li><li>{s.title}</li></ol>
}));
"#
    .replace("FIELD", field)
    .replace("READ", read)
}

/// A text that only the first person may read reaches the sessions that act or read
/// for that person, on every way to it: the main page of a space, a lookup of what it
/// exports, an instance of the space and an instance of another space. The limit of a
/// session or of a grant withholds the text.
#[tokio::test]
async fn a_text_for_one_person_reaches_the_sessions_of_that_person() {
    use commonfabric_core_protocol::argument::Argument;

    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, space, class) = private_space(dir.path()).await;
    let modules = [("main.tsx", CARD)];
    let title = |lock: &PlanLock| {
        let title = lock.exports.active["input:entry#Page.title"];
        [(title, text("open"))].into()
    };
    let made = install_instance_of(&server, 1, 11, "main.tsx", &modules, title, false);
    let (_, outside, other) = made.await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, other, 11, grant).await;
    server.stop().await;
    let far_class = intern(dir.path(), other.0, alice());
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let private = |class: u32| {
        let value = [(1, text("secret")), (2, Value::Int(class.into()))];
        [("title", Value::Record(value.into()))]
    };
    let lock = pattern(&mut owner, space, CARD, 12).await;
    let root = instance(&mut owner, space, &lock, 13, &private(class)).await;
    designate(&mut owner, root).await;
    let near = instance(&mut owner, space, &lock, 14, &private(class)).await;
    let far = instance(&mut owner, other, &outside, 15, &private(far_class)).await;

    let card =
        r#"s.card===undefined ? "none" : isUnavailable(s.card.title) ? "withheld" : s.card.title"#;
    let lookup = r#"note?:Wish<string,"space","title">"#;
    let far = Argument::ExternalInstance {
        space: far.0,
        instance: far.1,
    };
    let mut pages = vec![("main page", root, lock)];
    for (n, name, field, read, card) in [
        (20, "lookup", lookup, r#"s.note ?? "none""#, None),
        (
            30,
            "near",
            "other?:string",
            card,
            Some(Argument::Handle(near.1)),
        ),
        (40, "far", "other?:string", card, Some(far)),
    ] {
        let lock = pattern(&mut owner, space, &showing(field, read), n).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[("title", text("own"))]).await;
        if let Some(card) = card {
            super::part_lookups::call(&mut owner, app, "add", n + 2, vec![("card", card)]).await;
        }
        pages.push((name, app, lock));
    }

    let limit = |persons: Vec<_>| {
        let scope = Scope {
            reads: Some(persons),
            ..Scope::ALL
        };
        Some(scope.encode().unwrap())
    };
    let agent = || {
        let start = now() - 1000;
        let deployment = Some(key(99).did().clone());
        let (delegate, kind, end) = (key(2).did().clone(), Kind::ActsFor, Some(start + 55_000));
        let grant = Delegation::issue(&key(1), delegate, deployment, kind, Scope::ALL, start, end);
        vec![grant.unwrap().encode().unwrap()]
    };
    let first = || vec![key(1).did().clone()];
    let second = || vec![key(2).did().clone()];
    let mut seen = vec![];
    for (name, app, lock) in &pages {
        // The owner, the owner's agent and a member. With a read grant the
        // member reads for the owner, with or without a public-only limit.
        let mut sessions = vec![
            (1, vec![], None, None),
            (1, vec![], limit(second()), None),
            (1, vec![], limit(first()), None),
            (2, agent(), None, None),
            (2, agent(), limit(second()), None),
            (2, agent(), limit(first()), None),
            (2, vec![], None, None),
            (2, vec![], None, Some(false)),
            (2, vec![], None, Some(true)),
        ];
        // A third person has no role of their own in the space.
        if matches!(*name, "main page" | "lookup") {
            sessions.extend([false, true].map(|limited| (3, vec![], None, Some(limited))));
        }
        let mut shown = vec![];
        for (signer, chain, scope, grant) in sessions {
            let mut tab = if let Some(limited) = grant {
                let url = format!("ws://{}/ws", server.addr);
                let grant =
                    super::observations::read_grant_to(signer, &[10], limited.then(Vec::new));
                let kind = socket::browser();
                let open = socket::open_with_reader(url, signer, kind, Some(&grant));
                open.await.0
            } else {
                let kind = if chain.is_empty() && scope.is_none() {
                    socket::browser()
                } else {
                    ClientKind::Row
                };
                let base = vec!["base".into()];
                let open =
                    open_enrolled(server.addr, signer, kind, chain, scope, vec![], base, None);
                open.await.0
            };
            let view = lock.views.active["entry#Page.[UI]"];
            let reply = open_view(&mut tab, subscription(app.0, app.1, view)).await;
            let text = match &reply {
                ServerMessage::First(page) => {
                    let has = |text: &&str| {
                        let text: Vec<u8> =
                            text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                        [&page.rows, &page.support_rows]
                            .iter()
                            .any(|rows| rows.windows(text.len()).any(|part| part == text))
                    };
                    let texts = ["secret", "withheld", "none"];
                    texts.into_iter().find(has).unwrap_or("nothing")
                }
                _ => "refused",
            };
            // Nothing beside the page carries a text that the page withholds.
            assert_eq!(
                carries(&reply, "secret"),
                text == "secret",
                "{name}, signer {signer}"
            );
            shown.push(text);
        }
        let [owner, agent, reader, profile] =
            [0..3, 3..6, 6..7, 7..shown.len()].map(|who| shown[who].join(" "));
        seen.push(format!("{name}: {owner} | {agent} | {reader} | {profile}"));
    }
    // The sessions in the order above. The main page has the private text as an input,
    // so nobody without access to the text opens it. A page that looks the text up
    // shows the rest if the session may read the space. A nonmember with a
    // public-only grant cannot read the space (IDENT-17).
    let expected = [
        "main page: secret refused secret | secret refused secret | refused | secret refused secret refused",
        "lookup: secret nothing secret | secret nothing secret | none | secret none secret refused",
        "near: secret withheld secret | secret withheld secret | withheld | secret withheld",
        "far: secret withheld secret | secret withheld secret | withheld | withheld withheld",
    ];
    assert_eq!(seen, expected);
    server.stop().await;
}

/// A page with a public list, and with one whose rows can have a private text or tell
/// something private by their place there.
const SOME_PRIVATE_ROWS: &str = r#"
import {handler,pattern,type Confidential,type Default,type MaxConfidentiality,type PatternState} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State = {
    secret:Confidential<Default<string,"">,Owner>;
    news:Default<{text:string}[],[]>;
    notes:MaxConfidentiality<Default<{text:string}[],[]>,Owner>;
};
const keep = handler<{text:string},State>(({text},s)=>{s.secret=text;});
const add = handler<{text:string},State>(({text},s)=>{s.news.push({text});s.notes.push({text});});
const tell = handler<{text:string},State>((_,s)=>{s.notes.push({text:s.secret});});
const hide = handler<{text:string},State>(({text},s)=>{if (s.secret!=="") {s.notes.push({text});}});
export const Page = pattern((s:PatternState<State>)=>({
    keep:keep(s), add:add(s), tell:tell(s), hide:hide(s),
    news:s.news.map(note=>note.text), notes:s.notes.map(note=>note.text)
}));
"#;

/// A session with a limit gets the rows of a list as somebody gets them who may read no
/// more. Without a limit, an agent gets them as its person does.
#[tokio::test]
async fn a_limited_session_reads_the_rows_that_its_limit_admits() {
    use commonfabric_core_protocol::argument::Argument;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let grant = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 10, grant).await;
    let source = SOME_PRIVATE_ROWS.replace("OWNER", &did(&id(1)));
    let page = pattern(&mut owner, space, &source, 11).await;
    let app = instance(&mut owner, space, &page, 20, &[]).await;
    let steps = [
        ("keep", "secret"),
        ("add", "public"),
        ("tell", ""),
        ("hide", "hidden"),
    ];
    for (n, (verb, text)) in (21..).zip(steps) {
        let text = vec![("text", Argument::Text(text.into()))];
        super::part_lookups::call(&mut owner, app, verb, n, text).await;
    }
    let mut wrong = vec![];
    for (name, private, mut program) in programs(&server).await {
        for (list, all, less) in [
            ("news", "public", "public"),
            ("notes", "public secret hidden", "refused"),
        ] {
            let view = page.views.active[&format!("entry#Page.{list}")];
            let read = open_view(&mut program, subscription(app.0, app.1, view)).await;
            let mut found = vec!["public", "secret", "hidden"];
            found.retain(|part| carries(&read, part));
            if matches!(read, ServerMessage::Refusal(_)) {
                found.push("refused");
            }
            if found.join(" ") != if private { all } else { less } {
                wrong.push(format!("{name}, {list}: {found:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

const PASSED: &str = r#"
import {handler,pattern,type AdmitsSender,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {title:string;renamed:Default<string,"no">};
const rename = handler<AdmitsSender<{}>,State>((_,s)=>{s.renamed="yes";});
export const Page = pattern((s:PatternState<State>)=>({title:s.title,renamed:s.renamed,rename:rename(s)}));
"#;

/// A card that says which role its viewer has. A handler cannot ask for a role itself.
const RANKED: &str = r#"
import {myRole,pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title,role:""+myRole()}));
"#;

/// The handler can copy the local card and can call a verb of another
/// space. It cannot decide to call based on the role, which has the label
/// of the space (LANG-125). The sender learns the disposition only when
/// the session admits every space that it depends on (IDENT-17, CALL-16).
#[tokio::test]
async fn a_handler_reads_a_card_beyond_the_bound_of_its_session() {
    let (_dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    commit(
        &mut owner,
        near,
        1,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    commit(
        &mut owner,
        near,
        2,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    // The second person may only send to the other space, and the third one reads the
    // space of the page alone.
    let grant = SpaceVerb::Grant(person(2), Role::Sender);
    commit(&mut owner, middle, 200, grant).await;
    let bounds = [None, Some(vec![key(3).did().clone()]), Some(vec![])];
    let mut tabs = vec![];
    for reads in bounds {
        let bounded = reads.is_some();
        let scope = Scope {
            reads,
            ..Scope::ALL
        };
        let scope = bounded.then(|| scope.encode().unwrap());
        let url = format!("ws://{}/ws", server.addr);
        tabs.push(socket::open_with_scope(url, 2, None, scope).await);
    }
    let called = pattern(&mut owner, middle, PASSED, 3).await;
    let mut n = 4;
    let mut seen = vec![];
    for (name, space) in [("near", near), ("other space", middle)] {
        let lock = pattern(&mut owner, space, RANKED, n).await;
        let card = instance(&mut owner, space, &lock, n + 1, &[("title", text("first"))]).await;
        let card = if space == near {
            Value::Ref(card.1)
        } else {
            address(&server, card)
        };
        n += 2;
        let copies = |read| format!("s.log=isUnavailable({read})?\"withheld\":{read};");
        for (read, runs) in [
            ("title", copies("s.card.title")),
            ("role", copies("s.card.role")),
            ("call", "s.far.rename({});".into()),
            (
                "choice",
                "if(!isUnavailable(s.card.role)) s.far.rename({});".into(),
            ),
        ] {
            for editing in [false, true] {
                let state = "card:InstanceRef<{title:string;role:string}>;
                    far:InstanceRef<{renamed:string;rename:Verb<{}>}>";
                let content = r#"<p>{s.log}</p><p>{s.far.renamed==="yes"?"called":"not yet"}</p>"#;
                let page = owned_page(state, content, editing)
                    .replace("import {", "import {type Verb,")
                    .replace("s.log=\"none\";", &runs);
                let page = pattern(&mut owner, near, &page, n).await;
                n += 1;
                let mut stored = vec![];
                for tab in &mut tabs {
                    let far = [("title", text("far"))];
                    let far = instance(&mut owner, middle, &called, n, &far).await;
                    let inputs = [("card", card.clone()), ("far", address(&server, far))];
                    let app = instance(&mut owner, near, &page, n + 1, &inputs).await;
                    let event = unit_event(&mut owner, app, "copy", n + 2).await;
                    n += 3;
                    let reply = invoke_when_free(tab, event).await;
                    let hidden = matches!(
                        &reply.outcomes[0].kind,
                        Outcome::Receipt(receipt) if receipt.disposition == Disposition::Undisclosed
                    );
                    // The other space gets the call after the event has ended.
                    let mut shown = open(&server, 1, app, &page).await;
                    for _ in 0..50 {
                        if read != "call" || gives(&shown, "called") {
                            break;
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                        shown = open(&server, 1, app, &page).await;
                    }
                    let texts = ["first", "sender", "writer", "withheld", "empty", "called"];
                    let mut texts: Vec<_> = texts
                        .into_iter()
                        .filter(|text| gives(&shown, text))
                        .collect();
                    if hidden {
                        texts.push("hidden");
                    }
                    stored.push(texts.join("+"));
                }
                let stored = stored.join(" | ");
                seen.push(format!("{name}, {read}, editor {editing}: {stored}"));
            }
        }
    }
    let expected = [
        ("near", "title", "first | first | first+hidden"),
        ("near", "role", "writer | writer | writer+hidden"),
        (
            "near",
            "call",
            "empty+called | empty+called+hidden | empty+called+hidden",
        ),
        // The middle session admits the page alone. A call, even a
        // refused one, depends on the other space. With the card there,
        // the choice sees no role and makes no call.
        ("near", "choice", "empty | empty+hidden | empty+hidden"),
        // A sender cannot read either member. The handler can store the
        // fallback it chose with isUnavailable, even for a limited session.
        (
            "other space",
            "title",
            "withheld | withheld | withheld+hidden",
        ),
        (
            "other space",
            "role",
            "withheld | withheld | withheld+hidden",
        ),
        (
            "other space",
            "call",
            "empty+called | empty+called+hidden | empty+called+hidden",
        ),
        ("other space", "choice", "empty | empty | empty+hidden"),
    ];
    let expected: Vec<_> = expected
        .into_iter()
        .flat_map(|(name, read, row)| {
            [false, true].map(|editing| format!("{name}, {read}, editor {editing}: {row}"))
        })
        .collect();
    assert_eq!(seen, expected);
    server.stop().await;
}

// IDENT-17, IDENT-24. A session with a bound that the readers of a space do not meet is
// sent nothing of that space, also where it reads for somebody. A page then shows
// neither a card of the space nor the role that the session's own person has there. The
// card is in the space of the page or in another one, and the page reads it for the
// first time or has read it before.
#[tokio::test]
async fn a_page_does_not_show_a_role_beyond_the_bound_of_its_session() {
    let (_dir, server, mut owner, [near, middle, _]) = three_spaces().await;
    let grant = SpaceVerb::Grant(person(3), Role::Reader);
    commit(&mut owner, near, 1, grant).await;
    let mut pages = vec![];
    let mut n = 2;
    for (name, space) in [("near", near), ("other space", middle)] {
        let lock = pattern(&mut owner, space, PASSED, n).await;
        let card = instance(&mut owner, space, &lock, n + 1, &[("title", text("first"))]).await;
        let card = if space == near {
            Value::Ref(card.1)
        } else {
            address(&server, card)
        };
        n += 2;
        for editing in [false, true] {
            let content = r#"<p>{isUnavailable(s.card.title)?"withheld":s.card.title}</p>
                <p>{isUnavailable(myRole(s.card))?"no role":myRole(s.card)}</p>"#;
            let page = owned_page("card:InstanceRef<{title:string}>", content, editing)
                .replace("import {", "import {myRole,");
            let page = pattern(&mut owner, near, &page, n).await;
            let app = instance(&mut owner, near, &page, n + 1, &[("card", card.clone())]).await;
            n += 2;
            pages.push((format!("{name}, editor {editing}"), app, page));
        }
    }

    // The third person reads the space of the page and not the other one.
    let bounds = [None, Some(vec![key(3).did().clone()]), Some(vec![])];
    let grant = observations::read_grant_for(&[10, 11], false);
    let mut tabs = vec![];
    for reads_for in [None, Some(&grant[..])] {
        for reads in &bounds {
            let scope = Scope {
                reads: reads.clone(),
                ..Scope::ALL
            };
            let scope = reads.is_some().then(|| scope.encode().unwrap());
            let url = format!("ws://{}/ws", server.addr);
            tabs.push(socket::open_with_scope(url, 2, reads_for, scope).await);
        }
    }
    let mut seen = vec![];
    for again in [false, true] {
        for (name, app, page) in &pages {
            let view = page.views.active["entry#Page.[UI]"];
            if again {
                // A change of the page makes it read its card again.
                let event = unit_event(&mut owner, *app, "copy", n).await;
                n += 1;
                let reply = invoke(&mut owner, event).await;
                assert!(matches!(reply.outcomes[0].kind, Outcome::Committed { .. }));
                for tab in &mut tabs {
                    let close = UnsubscribeMessage { sub_id: view };
                    let close = ClientMessage::Unsubscribe(close).encode().unwrap();
                    tab.send(Message::Binary(close.into())).await.unwrap();
                }
            }
            let mut shown = vec![];
            for tab in &mut tabs {
                let mut reply = open_view(tab, subscription(app.0, app.1, view)).await;
                while matches!(reply, ServerMessage::Frame(_)) {
                    reply = ServerMessage::decode(&receive(tab).await).unwrap();
                }
                shown.push(match &reply {
                    ServerMessage::First(first) => {
                        let has = |text: &&str| {
                            let text: Vec<u8> =
                                text.encode_utf16().flat_map(u16::to_le_bytes).collect();
                            [&first.rows, &first.support_rows]
                                .iter()
                                .any(|rows| rows.windows(text.len()).any(|part| part == text))
                        };
                        let texts = ["first", "withheld", "reader", "no role"];
                        texts.into_iter().filter(has).collect::<Vec<_>>().join("+")
                    }
                    ServerMessage::Refusal(refusal) => format!("{:?}", refusal.reason),
                    reply => panic!("{reply:?}"),
                });
            }
            seen.push(format!("{name}: {}", shown.join(" | ")));
        }
    }
    // A session without a bound, with a bound that the space of the page meets, and
    // with one that no space meets. The last three also read for the owner, and the
    // bound of the session holds for that too. A page that asks for the role in a space
    // beyond the bound is not sent at all, even if it guards the role.
    let near = "first+reader | first+reader | NotFound";
    let other = "first+reader | NotFound | NotFound";
    let expected: Vec<_> = [("near", near), ("other space", other)]
        .into_iter()
        .flat_map(|(name, row)| {
            [false, true].map(|editing| format!("{name}, editor {editing}: {row} | {row}"))
        })
        .collect();
    assert_eq!(seen, [expected.clone(), expected].concat());
    server.stop().await;
}

// IDENT-24, LANG-125. Someone who reads the space for a member sees what a page shows of
// another instance, also if they may only send or are no member. The grant gives them no
// role: the page shows their own, and they write only what their role admits. That the
// list of members (LANG-129) needs a role of their own is how it works today and not a
// rule. Change 8.1 of docs/plans/runtime-layers can give them the list of the person
// whom they read for.
#[tokio::test]
async fn a_page_shows_another_instance_to_a_reader_for_a_member() {
    let (_dir, server, mut owner, [near, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, near, PASSED, 1).await;
    let note = instance(&mut owner, near, &lock, 2, &[("title", text("first"))]).await;
    let content = r#"<p>{s.card.title}</p><button onClick={s.card.rename}>Rename</button>
        <p>{isUnavailable(myRole(s.card))?"no role":myRole(s.card)}</p>
        <p>{isUnavailable(members(s.card).length)?"no list":"the list"}</p>"#;
    let mut n = 3;
    let mut pages = vec![];
    for editing in [false, true] {
        let state = "card:InstanceRef<{title:string;rename:Verb<{}>}>";
        let page = owned_page(state, content, editing)
            .replace("import {", "import {members,myRole,type Verb,");
        let page = pattern(&mut owner, near, &page, n).await;
        let bound = [("card", Value::Ref(note.1))];
        let app = instance(&mut owner, near, &page, n + 1, &bound).await;
        n += 2;
        pages.push((editing, app, page));
    }
    let url = format!("ws://{}/ws", server.addr);
    let grant = observations::read_grant(10, false);
    let changes = [
        ("reader", None),
        ("sender", Some(SpaceVerb::Grant(person(2), Role::Sender))),
        ("no role", Some(SpaceVerb::Revoke(person(2)))),
    ];
    let mut wrong = vec![];
    for (role, change) in changes {
        if let Some(change) = change {
            commit(&mut owner, near, n, change).await;
            n += 1;
        }
        let kind = socket::browser();
        let (mut tab, _) = socket::open_with_reader(url.clone(), 2, kind, Some(&grant)).await;
        for (editing, app, page) in &pages {
            let view = page.views.active["entry#Page.[UI]"];
            let reply = open_view(&mut tab, subscription(app.0, app.1, view)).await;
            let list = if role == "reader" {
                "the list"
            } else {
                "no list"
            };
            for expected in ["first", role, list] {
                if !matches!(&reply, ServerMessage::First(first)
                    if contains_value(&first.rows, text(expected)))
                {
                    wrong.push(format!(
                        "{role}, editor {editing}: not {expected} but {reply:?}"
                    ));
                }
            }
        }
        for (target, verb, admitted) in [
            (note, "rename", role != "no role"),
            (pages[0].1, "copy", false),
        ] {
            n += 1;
            let event = unit_event(&mut owner, target, verb, n).await;
            let reply = invoke(&mut tab, event).await;
            let committed = matches!(reply.outcomes[0].kind, Outcome::Committed { .. });
            if committed != admitted {
                wrong.push(format!("{role}, {verb}: {:?}", reply.outcomes[0].kind));
            }
        }
        n += 1;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

/// An instance that passes on [`PASSED`] through an input that only the first
/// person may read, or through a public one.
fn passing_on(private: bool) -> String {
    wrapping("{title:string;renamed:string;rename:Verb<{}>}", private)
}

/// The same for an instance with other fields.
fn wrapping(fields: &str, private: bool) -> String {
    let source = r#"
import {pattern,type Confidential,type InstanceRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Card = InstanceRef<FIELDS>;
export const Page = pattern(({card}:PatternState<{card:DECLARED}>)=>({...card}));
"#;
    let declared = if private {
        "Confidential<Card,Owner>"
    } else {
        "Card"
    };
    source
        .replace("OWNER", &did(&id(1)))
        .replace("DECLARED", declared)
        .replace("FIELDS", fields)
}

/// What a person's own client gets from an address.
async fn client_of(server: &Server, dir: &Path, viewer: u8) -> commonfabric_core_client::Client {
    use commonfabric_core_client::{Client, Credentials, Journal};
    let credentials = Credentials {
        signer: key(viewer),
        chain: vec![],
        scope: None,
        deployment: Some(key(99).did().clone()),
    };
    let journal = Journal(dir.join(format!("journal-{viewer}")));
    let url = format!("ws://{}", server.addr);
    Client::connect(&url, Arc::new(credentials), journal, None)
        .await
        .unwrap()
}

// LANG-125. A session with a limited role sees that role for every instance of the
// space, however the page reaches it: `alone` reads only the role, `followed` a
// field too, and `named` names an instance of which it reads nothing.
#[tokio::test]
async fn a_reference_shows_the_role_that_the_session_may_use() {
    use commonfabric_core_identity::Scope;
    let between = r#"
import {myRole,pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
type State = {card:InstanceRef<{title:string}>;any:InstanceRef<{}>};
export const Page = pattern((s:PatternState<State>)=>({
    alone:myRole(s.card)==="owner"?"alone: owner":"alone: less",
    followed:`${s.card.title}: ${myRole(s.card)==="owner"?"owner":"less"}`,
    named:myRole(s.any)==="owner"?"named: owner":"named: less"
}));
"#;
    let source = r#"
import {myRole,pattern,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type State = {card:InstanceRef<{title:string}>;between:InstanceRef<{EXPORT:string}>;body:Default<Text,"">};
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<div>EDITOR<p>{s.between.EXPORT}</p><p>{myRole(s.card)==="owner"?"page: owner":"page: less"}</p></div>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let card = pattern(&mut owner, space, CARD, 1).await;
    let card = instance(&mut owner, space, &card, 2, &[("title", text("first"))]).await;
    let card = Value::Ref(card.1);
    let between = pattern(&mut owner, space, between, 3).await;
    let named = [("card", card.clone()), ("any", card.clone())];
    let between = instance(&mut owner, space, &between, 4, &named).await;
    let bound = [("card", card), ("between", Value::Ref(between.1))];
    let mut wrong = vec![];
    let mut n = 5;
    for (export, shown) in [
        ("alone", "alone"),
        ("followed", "first"),
        ("named", "named"),
    ] {
        for editor in ["", "<cf-code-editor $value={s.body}/>"] {
            let source = source.replace("EXPORT", export).replace("EDITOR", editor);
            let page = pattern(&mut owner, space, &source, n).await;
            let app = instance(&mut owner, space, &page, n + 1, &bound).await;
            n += 2;
            for (role, expected) in [(Ceiling::Owner, "owner"), (Ceiling::Reader, "less")] {
                let scope = Scope { role, ..Scope::ALL };
                let scope = scope.encode().unwrap();
                let (mut tab, _) = server.scoped(1, vec![], Some(scope)).await;
                let view = page.views.active["entry#Page.[UI]"];
                let reply = open_view(&mut tab, subscription(app.0, app.1, view)).await;
                let texts = [shown, "page"].map(|of| text(&format!("{of}: {expected}")));
                if !matches!(&reply, ServerMessage::First(first)
                    if texts.iter().all(|t| contains_value(&first.rows, t.clone())))
                {
                    wrong.push((export, editor, expected, format!("{reply:?}")));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// LABEL-32, DATA-12. An instance does not pass on the fields of one that only some
// people may know of, not even to them. If its own input is private, then only the
// input's readers learn that it passes on nothing. The role that a person has in the
// space of the instance is no secret in either case.
#[tokio::test]
async fn an_instance_does_not_pass_on_a_protected_one() {
    let between = r#"
import {myRole,pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern(({card}:PatternState<{card:InstanceRef<{title:string}>}>)=>({
    role:myRole(card)==="owner"?"mine":"other"
}));
"#;
    let source = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type State = {card:InstanceRef<{title:string}>;between:InstanceRef<{role:string}>;log:Default<string,"empty">;body:Default<Text,"">};
const asks = handler<void,State>((_,s)=>{s.log=isUnavailable(s.card.title)?"gone":"there";});
const role = handler<void,State>((_,s)=>{s.log=s.between.role;});
export const Page = pattern((s:PatternState<State>)=>({
    asks:asks(s), role:role(s),
    [UI]:<div>EDITOR<p>{s.log}</p><p>{isUnavailable(s.card.title)?"gone":s.card.title}</p></div>
}));
"#;
    let mut wrong = vec![];
    for (editing, private) in [(false, false), (false, true), (true, false), (true, true)] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let place = space_for_root(&mut owner).await;
        let lock = pattern(&mut owner, place, PASSED, 11).await;
        let note = instance(&mut owner, place, &lock, 12, &[("title", text("first"))]).await;
        let lock = pattern(&mut owner, place, &passing_on(private), 13).await;
        let named = [("card", Value::Ref(note.1))];
        let middle = instance(&mut owner, place, &lock, 14, &named).await;
        let lock = pattern(&mut owner, place, between, 15).await;
        let named = [("card", Value::Ref(middle.1))];
        let role = instance(&mut owner, place, &lock, 16, &named).await;
        let editor = if editing {
            "<cf-code-editor $value={s.body}/>"
        } else {
            ""
        };
        let page = pattern(&mut owner, place, &source.replace("EDITOR", editor), 17).await;
        let bound = [
            ("card", Value::Ref(middle.1)),
            ("between", Value::Ref(role.1)),
        ];
        let app = instance(&mut owner, place, &page, 18, &bound).await;
        drop(owner);
        server.stop().await;

        for protected in [false, true] {
            if protected {
                protect(dir.path(), note);
            }
            let server = Server::start(dir.path(), 99).await;
            let case = (editing, private, protected);
            let (shown, hidden) = match protected {
                false => ("first", "gone"),
                true => ("gone", "first"),
            };
            let reply = open(&server, 1, app, &page).await;
            if !matches!(&reply, ServerMessage::First(first)
                if contains_value(&first.rows, text(shown))
                    && !contains_value(&first.rows, text(hidden)))
            {
                wrong.push((case, format!("{reply:?}")));
            }
            let mut owner = server.connect(1).await;
            let verbs = [("asks", !private), ("role", true)];
            let verbs = &verbs[..if protected { 1 } else { 2 }];
            for (n, &(verb, public)) in (20..).zip(verbs) {
                let event = unit_event(&mut owner, app, verb, n + 10 * u8::from(protected)).await;
                let outcome = &invoke(&mut owner, event).await.outcomes[0].kind;
                let expected = match outcome {
                    Outcome::Committed { .. } => public,
                    Outcome::Refused { reason } => !public && reason.class() == ReasonClass::Label,
                    _ => false,
                };
                if !expected {
                    wrong.push((case, format!("{verb}: {outcome:?}")));
                }
            }
            drop(owner);
            server.stop().await;
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// LANG-61. A pattern that was installed as a release has no source in the space. Its
// instance passes on the fields of a public input beside a private one of its own.
#[tokio::test]
async fn an_instance_of_a_followed_release_passes_on_fields() {
    use commonfabric_core_client::releases::{Apply, Audience, Mode, Publish, Settings, Source};
    use commonfabric_core_client::{Entity, Read, at, parse_lenient};
    let wrapper = r#"
import {pattern,type Confidential,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State = {card:InstanceRef<{title:string}>;note:Confidential<string,Owner>};
export const Page = pattern(({card,note}:PatternState<State>)=>({...card,[UI]:<p>{note}</p>}));
"#
    .replace("OWNER", &did(&id(1)));
    let (dir, server, mut owner, [near, far, _]) = three_spaces().await;
    let released = pattern(&mut owner, near, &wrapper, 1).await;
    let lineage = hex::decode(&released.lineage).unwrap().try_into().unwrap();
    let base = |space: Space| {
        parse_lenient(&format!("cf://{}/{}", server.addr, did(&space.0)), None).unwrap()
    };
    let mut client = client_of(&server, dir.path(), 1).await;
    let publish = Publish {
        audience: Some(Audience::Everyone),
        base: 0,
        offer_source: false,
    };
    client
        .publish(&base(near), lineage, publish, [2; 32], |_| {})
        .await
        .unwrap();
    let source = Source {
        address: base(near),
        lineage,
        publisher: key(1).did().clone(),
    };
    let settings = Settings {
        mode: Mode::Review,
        hold_ms: 0,
        keeps_source: false,
    };
    // The owner who follows has no role in the publishing space.
    commit(&mut owner, far, 5, SpaceVerb::Grant(person(3), Role::Owner)).await;
    let mut client = client_of(&server, dir.path(), 3).await;
    client
        .follow_releases(&base(far), Some(&source), settings, [3; 32])
        .await
        .unwrap();
    let applied = client
        .apply(&base(far), lineage, Apply::Release(1), [4; 32])
        .await
        .unwrap();
    assert_eq!(applied["status"], "committed", "{applied}");

    let lock = pattern(&mut owner, far, PASSED, 10).await;
    let note = instance(&mut owner, far, &lock, 11, &[("title", text("first"))]).await;
    let bound = [("card", Value::Ref(note.1)), ("note", text("private"))];
    let middle = instance(&mut owner, far, &released, 12, &bound).await;
    let mut client = client_of(&server, dir.path(), 2).await;
    let title = at(&base(far), Entity::Row(middle.1), vec!["title".into()]).unwrap();
    client.read(&title, Read::default()).await.unwrap();
    for (n, editing) in (13..).step_by(2).zip([false, true]) {
        let content = "<p>{isUnavailable(s.card.title)?\"gone\":s.card.title}</p>";
        let source = owned_page("card:InstanceRef<{title:string}>", content, editing);
        let page = pattern(&mut owner, far, &source, n).await;
        let bound = [("card", Value::Ref(middle.1))];
        let app = instance(&mut owner, far, &page, n + 1, &bound).await;
        shows(open(&server, 2, app, &page).await, "first");
    }
    server.stop().await;
}

const READS_PASSED: &str = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type Text,type Verb,UI} from "@commonfabric/pattern-language";
type State = {card:InstanceRef<{title:string;rename:Verb<{}>}>;log:Default<string,"empty">;body:Default<Text,"">};
const copy = handler<void,State>((_,s)=>{s.log=s.card.title;});
const press = handler<void,State>((_,{card})=>{card.rename({});});
export const Page = pattern((s:PatternState<State>)=>({
    copy:copy(s), press:press(s),
    [UI]:<div>EDITOR<p>{s.log}</p><p>{isUnavailable(s.card.title)?"gone":s.card.title}</p></div>
}));
"#;

// DATA-12, CORE-55. An instance passes on the fields of another one through an
// input that only one person may read. Whoever may not read the input gets none
// of them: on a page, by address, in a description or through a verb. That holds
// for a public instance too that passes on what the first one passes on.
#[tokio::test]
async fn a_private_input_passes_on_its_fields_only_to_its_readers() {
    use commonfabric_core_client::{Entity, Read, at, parse_lenient};
    let mut wrong = vec![];
    for private in [false, true] {
        let (dir, server, mut owner, [near, far, _]) = three_spaces().await;
        let mut n = 0;
        let mut next = || {
            n += 1;
            n
        };
        for space in [near, far] {
            let writer = SpaceVerb::Grant(person(2), Role::Writer);
            commit(&mut owner, space, next(), writer).await;
        }
        let lock = pattern(&mut owner, near, PASSED, next()).await;
        let title = [("title", text("first"))];
        let note = instance(&mut owner, near, &lock, next(), &title).await;
        let mut passing = vec![note];
        for private in [private, false] {
            let lock = pattern(&mut owner, near, &passing_on(private), next()).await;
            let named = [("card", Value::Ref(passing.last().unwrap().1))];
            passing.push(instance(&mut owner, near, &lock, next(), &named).await);
        }
        let mut pages = vec![];
        for editing in [false, true] {
            let editor = if editing {
                "<cf-code-editor $value={s.body}/>"
            } else {
                ""
            };
            let source = READS_PASSED.replace("EDITOR", editor);
            for (depth, elsewhere) in [(1, false), (2, false), (1, true)] {
                let space = if elsewhere { far } else { near };
                let card = if elsewhere {
                    address(&server, passing[depth])
                } else {
                    Value::Ref(passing[depth].1)
                };
                let page = pattern(&mut owner, space, &source, next()).await;
                let app = instance(&mut owner, space, &page, next(), &[("card", card)]).await;
                pages.push((
                    format!("editor {editing}, depth {depth}, elsewhere {elsewhere}"),
                    elsewhere,
                    app,
                    page,
                ));
            }
        }
        let base = parse_lenient(&format!("cf://{}/{}", server.addr, did(&near.0)), None).unwrap();
        let of = |id: [u8; 32], name: Option<&str>| {
            let path = name.map(String::from).into_iter().collect();
            at(&base, Entity::Row(id), path).unwrap()
        };
        for viewer in [2, 1] {
            let expected = viewer == 1 || !private;
            let mut check = |what: String, got: bool, expected: bool| {
                if got != expected {
                    wrong.push((private, viewer, what, got));
                }
            };
            for (case, elsewhere, app, page) in &pages {
                let reply = open(&server, viewer, *app, page).await;
                let seen = |wanted| {
                    matches!(&reply, ServerMessage::First(first)
                        if [&first.rows, &first.support_rows]
                            .iter()
                            .any(|rows| contains_value(rows, text(wanted))))
                };
                check(format!("page, {case}"), seen("first"), expected);
                check(format!("placeholder, {case}"), seen("gone"), !expected);
                // Nobody can put a value of a private input, or one of another
                // space, where others read it.
                let mut socket = server.connect(viewer).await;
                let copy = unit_event(&mut socket, *app, "copy", 60).await;
                let reply = invoke(&mut socket, copy).await;
                let copied = matches!(reply.outcomes[0].kind, Outcome::Committed { .. });
                check(format!("copy, {case}"), copied, !private && !elsewhere);
                if !elsewhere {
                    let press = unit_event(&mut socket, *app, "press", 61).await;
                    let reply = invoke(&mut socket, press).await;
                    let sent = matches!(reply.outcomes[0].kind, Outcome::Committed { .. });
                    check(format!("press, {case}"), sent, !private);
                }
            }
            let mut client = client_of(&server, dir.path(), viewer).await;
            for depth in [1, 2] {
                let target = passing[depth].1;
                let read = client
                    .read(&of(target, Some("title")), Read::default())
                    .await;
                check(format!("read, depth {depth}"), read.is_ok(), expected);
                let resolved = client.resolve(&of(target, Some("title"))).await;
                check(
                    format!("resolve, depth {depth}"),
                    resolved.is_ok(),
                    expected,
                );
                let described = client.describe(&of(target, None)).await.unwrap();
                let described = described.to_string();
                let told = described.contains("title") || described.contains(&hex::encode(note.1));
                check(format!("describe, depth {depth}"), told, expected);
                let event = [90 + 2 * viewer + depth as u8; 32];
                let rename = of(target, Some("rename"));
                let called = client
                    .call(&rename, serde_json::json!({}), event, &mut |_| Ok(false))
                    .await
                    .is_ok_and(|reply| reply["status"] == "committed");
                check(format!("call, depth {depth}"), called, expected);
            }
        }
        server.stop().await;
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// LABEL-32, DATA-12. A page tells the reader of a private input that the instance
// behind it lacks a field, or is protected. That has the label of the input, as the
// value of the field has.
#[tokio::test]
async fn a_missing_value_has_the_label_of_the_private_input_before_it() {
    let provider = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title, note:s.title}));
"#;
    let reader = r#"
import {handler,isUnavailable,pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string;note:string}>;
type State = {card?:Card};
const connect = handler<{card:Card},State>(({card},s)=>{s.card=card;});
export const Page = pattern((s:PatternState<State>)=>({
    connect:connect(s),
    [UI]:<p>{s.card===undefined?"none":isUnavailable(s.card.note)?"gone":s.card.note}</p>
}));
"#;
    let (dir, server, mut owner, [near, _, far]) = three_spaces().await;
    let cards = pattern(&mut owner, near, provider, 1).await;
    let card = instance(&mut owner, near, &cards, 2, &[("title", text("first"))]).await;
    let lock = pattern(&mut owner, near, &wrapping("{title:string}", true), 3).await;
    let named = [("card", Value::Ref(card.1))];
    let wrapper = instance(&mut owner, near, &lock, 4, &named).await;
    let mut pages = vec![];
    for (n, space) in [(5, near), (7, far)] {
        let page = pattern(&mut owner, space, reader, n).await;
        let app = instance(&mut owner, space, &page, n + 1, &[]).await;
        call_connect(&server, dir.path(), space, app, wrapper).await;
        pages.push((space == far, app, page));
    }

    let mut wrong = vec![];
    let private = &alice().confidentiality[0];
    let mut check = async |server: &Server, state: &str, shown: &str| {
        for (elsewhere, app, page) in &pages {
            // A space learns of a save in another one after a moment. The open
            // page tells when it has.
            let url = format!("ws://{}/ws", server.addr);
            let mut live = socket::authenticate_url(url, 1).await;
            let view = page.views.active["entry#Page.[UI]"];
            let labels = loop {
                let request = subscription(app.0, app.1, view);
                let reply = open_view(&mut live, request).await;
                let ServerMessage::First(first) = reply else {
                    panic!("{state}, elsewhere {elsewhere}: {reply:?}")
                };
                if let Some(labels) = labels_of(&first, shown) {
                    break labels;
                }
                socket::receive(&mut live).await;
            };
            let mut clauses = labels.iter().flat_map(|label| &label.confidentiality);
            if !clauses.any(|clause| clause == private) {
                wrong.push(format!("{state}, elsewhere {elsewhere}: {labels:?}"));
            }
        }
    };
    check(&server, "present", "first").await;
    let without = provider.replace(", note:s.title", "");
    let updated = upgrade(&mut owner, near, &without, &cards, 20, 1).await;
    assert!(
        matches!(updated, SaveResult::Accepted { .. }),
        "{updated:?}"
    );
    check(&server, "missing", "gone").await;
    drop(owner);
    server.stop().await;
    protect(dir.path(), card);
    let server = Server::start(dir.path(), 99).await;
    check(&server, "protected", "gone").await;
    server.stop().await;
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// LANG-61, DATA-12. A person can bind a wrapper whose input they may not read, because
// a reference shows its values to nobody. The page that they make shows the values to
// the readers of the input only.
#[tokio::test]
async fn a_wrapper_can_be_bound_by_a_person_who_may_not_read_its_input() {
    let (_dir, server, mut owner, [near, ..]) = three_spaces().await;
    let mut other = server.connect(2).await;
    commit(
        &mut owner,
        near,
        1,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    let lock = pattern(&mut owner, near, PASSED, 2).await;
    let note = instance(&mut owner, near, &lock, 3, &[("title", text("first"))]).await;
    let mut wrong = vec![];
    let mut n = 10;
    for private in [false, true] {
        let wrapper = pattern(&mut owner, near, &passing_on(private), n).await;
        let bound = [("card", Value::Ref(note.1))];
        let wrapper = instance(&mut owner, near, &wrapper, n + 1, &bound).await;
        n += 2;
        for (contract, expected) in [
            ("{title:string;rename:Verb<{}>}", None),
            ("{title:number}", Some(ReasonClass::Invalid)),
            ("{later:string}", Some(ReasonClass::Invalid)),
        ] {
            let source = r#"
import {isUnavailable,pattern,type InstanceRef,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
export const Page = pattern(({card}:PatternState<{card:InstanceRef<CONTRACT>}>)=>({[UI]:<p>SHOWN</p>}));
"#;
            let shown = if expected.is_none() {
                r#"{isUnavailable(card.title)?"gone":card.title}"#
            } else {
                "nothing"
            };
            let source = source.replace("CONTRACT", contract).replace("SHOWN", shown);
            let page = pattern(&mut owner, near, &source, n).await;
            n += 1;
            for (viewer, socket) in [(1, &mut owner), (2, &mut other)] {
                let input = page.exports.active["input:entry#Page.card"];
                let bound = [(input, Value::Ref(wrapper.1))].into();
                let mut request = instantiate(near, &page, bound);
                request.client_event_id = vec![n; 32];
                n += 1;
                let reply = invoke(socket, request).await;
                let refused = match &reply.outcomes[0].kind {
                    Outcome::Refused { reason } => Some(reason.class()),
                    _ => None,
                };
                if refused != expected {
                    wrong.push(format!("{private} {contract} {viewer}: {refused:?}"));
                }
                if refused.is_some() {
                    continue;
                }
                let Value::Bytes(app) = result(&reply) else {
                    panic!("{reply:?}")
                };
                let app = (near.0, app.as_slice().try_into().unwrap());
                for reader in [1, 2] {
                    let title = if private && reader == 2 {
                        "gone"
                    } else {
                        "first"
                    };
                    let first = match open(&server, reader, app, &page).await {
                        ServerMessage::First(first) => first,
                        refused => panic!("{private} {viewer} {reader}: {refused:?}"),
                    };
                    if !contains_value(&first.rows, text(title)) {
                        wrong.push(format!("{private} {viewer}: {reader} misses {title}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// LANG-61, XSPACE-37. A person who may not read the input of a wrapper gets the same
// answers wherever it leads: to an instance of the space or of another one, to another
// wrapper, to an instance that they may not know of, or to one behind a reference with a
// label, which can be in a public input too. What they bind does not stop an upgrade of
// the wrapper or of their page.
#[tokio::test]
async fn a_private_input_decides_neither_a_binding_nor_an_upgrade() {
    let page = |contract: &str, more: &str| {
        r#"
import {isUnavailable,pattern,type InstanceRef,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
export const Page = pattern(({card}:PatternState<{card:InstanceRef<CONTRACT>}>)=>({MORE
    [UI]:<p>{isUnavailable(card.title)?"gone":card.title}</p>
}));
"#
        .replace("CONTRACT", contract)
        .replace("MORE", more)
    };
    let (dir, server, mut owner, [near, _, far]) = three_spaces().await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, near, 1, grant).await;
    let title = [("title", text("first"))];
    let lock = pattern(&mut owner, near, PASSED, 2).await;
    let note = instance(&mut owner, near, &lock, 3, &title).await;
    let guarded = instance(&mut owner, near, &lock, 4, &title).await;
    let lock = pattern(&mut owner, far, PASSED, 5).await;
    let distant = instance(&mut owner, far, &lock, 6, &title).await;
    let wrapper = pattern(&mut owner, near, &passing_on(true), 7).await;
    let mut wrappers = vec![];
    for (n, (name, target)) in (8..).zip([
        ("near", Value::Ref(note.1)),
        ("far", address(&server, distant)),
        ("guarded", Value::Ref(guarded.1)),
        ("labelled", Value::Ref(note.1)),
    ]) {
        let bound = [("card", target)];
        let made = instance(&mut owner, near, &wrapper, n, &bound).await;
        wrappers.push((name, made));
    }
    let bound = [("card", Value::Ref(wrappers[0].1.1))];
    let outer = instance(&mut owner, near, &wrapper, 12, &bound).await;
    wrappers.push(("wrapper", outer));
    let open_wrapper = pattern(&mut owner, near, &passing_on(false), 16).await;
    let bound = [("card", Value::Ref(note.1))];
    let made = instance(&mut owner, near, &open_wrapper, 17, &bound).await;
    wrappers.push(("public", made));
    let contracts = [
        ("{title:string;rename:Verb<{}>}", None),
        ("{title:number}", Some(ReasonClass::Invalid)),
        ("{title:string;later:string}", Some(ReasonClass::Invalid)),
    ];
    let mut pages = vec![];
    for (n, (contract, expected)) in (13..).zip(contracts) {
        let source = if expected.is_none() {
            page(contract, "")
        } else {
            page(contract, "").replace("{isUnavailable(card.title)?\"gone\":card.title}", "nothing")
        };
        pages.push((pattern(&mut owner, near, &source, n).await, expected));
    }
    drop(owner);
    server.stop().await;
    protect(dir.path(), guarded);
    let class = intern(dir.path(), near.0, alice());
    for (n, lock) in [(3, &wrapper), (5, &open_wrapper)] {
        super::root_upgrades::label_link(dir.path(), wrappers[n].1, lock, class);
    }

    let server = Server::start(dir.path(), 99).await;
    let mut other = server.connect(2).await;
    let mut wrong = vec![];
    let mut made = vec![];
    let mut n = 20;
    for &(name, wrapper) in &wrappers {
        for (page, expected) in &pages {
            let input = page.exports.active["input:entry#Page.card"];
            let mut request = instantiate(near, page, [(input, Value::Ref(wrapper.1))].into());
            request.client_event_id = vec![n; 32];
            n += 1;
            let reply = invoke(&mut other, request).await;
            let refused = match &reply.outcomes[0].kind {
                Outcome::Refused { reason } => Some(reason.class()),
                _ => None,
            };
            if refused != *expected {
                wrong.push(format!("{name}: {refused:?} instead of {expected:?}"));
            }
            if refused.is_none() {
                let Value::Bytes(app) = result(&reply) else {
                    panic!("{reply:?}")
                };
                made.push((name, (near.0, app.as_slice().try_into().unwrap())));
            }
        }
    }
    drop(other);

    let mut owner = server.connect(1).await;
    let [wider, open_wider] = [true, false]
        .map(|private| passing_on(private).replace("({...card})", "({...card,more:\"more\"})"));
    let changed = page(contracts[0].0, "more:\"more\",");
    for (n, source, lock) in [
        (50, &wider, &wrapper),
        (51, &changed, &pages[0].0),
        (52, &open_wider, &open_wrapper),
    ] {
        let updated = upgrade(&mut owner, near, source, lock, n, 1).await;
        if !matches!(updated, SaveResult::Accepted { .. }) {
            wrong.push(format!("{n}: {updated:?}"));
        }
    }
    drop(owner);
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    for (name, app) in made {
        for viewer in [1, 2] {
            let first = match open(&server, viewer, app, &pages[0].0).await {
                ServerMessage::First(first) => first,
                refused => panic!("{name} {viewer}: {refused:?}"),
            };
            let shown = match (viewer, name) {
                (1, "near" | "labelled" | "wrapper" | "public") => "first",
                _ => "gone",
            };
            if !contains_value(&first.rows, text(shown)) {
                wrong.push(format!("{name}: {viewer} does not get {shown}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// The other end of a binding can have a plan that this build refuses to run. What such a
// wrapper declares for an input that nobody can follow still decides for its page.
#[tokio::test]
async fn a_refused_wrapper_decides_for_its_page_by_what_it_declares() {
    use commonfabric_core_ir::plan::PlanHash;
    use commonfabric_core_verify::REFUSED;
    let page = |contract: &str, content: &str| {
        r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern(({card}:PatternState<{card:InstanceRef<CONTRACT>}>)=>({[UI]:<p>CONTENT</p>}));
"#
        .replace("CONTRACT", contract)
        .replace("CONTENT", content)
    };
    let (dir, server, mut owner, [near, _, far]) = three_spaces().await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, near, 10, grant).await;
    let lock = pattern(&mut owner, far, PASSED, 1).await;
    let distant = instance(&mut owner, far, &lock, 2, &[("title", text("first"))]).await;
    let first = pattern(&mut owner, near, &passing_on(true), 3).await;
    let bound = [("card", address(&server, distant))];
    let wrapper = instance(&mut owner, near, &first, 4, &bound).await;
    // The refused plan is one that no other test uses.
    let source = passing_on(true).replace("({...card})", "({...card,more:\"refused\"})");
    let saved = upgrade(&mut owner, near, &source, &first, 5, 1).await;
    let SaveResult::Accepted { plan_hash, .. } = saved else {
        panic!("{saved:?}")
    };
    let lock = pattern(&mut owner, near, &page("{title:string}", "one"), 6).await;
    // The owner may read the input, which leads into another space, so they cannot create
    // this page.
    let mut other = server.connect(2).await;
    let bound = [("card", Value::Ref(wrapper.1))];
    instance(&mut other, near, &lock, 7, &bound).await;
    drop((owner, other));
    server.stop().await;

    let refused = PlanHash(plan_hash);
    REFUSED.lock().unwrap().insert(refused);
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let describe = Describe {
        space: near.0,
        instance: wrapper.1,
        request_id: 5,
    };
    let reply = exchange(&mut owner, describe.encode().unwrap()).await;
    let reply = ServerMessage::decode(&reply).unwrap();
    assert!(
        matches!(&reply, ServerMessage::Refusal(refusal) if refusal.reason == Refusal::Unavailable),
        "{reply:?}"
    );
    for (n, contract, fits) in [
        (11, "{title:string;later:string}", false),
        (12, "{title:string;renamed:string}", true),
    ] {
        // The stored binding knows the contract by its number, which the save keeps.
        let options = options(n, Condition::ExpectedRevision(1));
        let changed = page(contract, "two");
        let (saved, _) = save_next(&mut owner, near, &changed, &lock, options).await;
        match saved {
            SaveResult::Accepted { .. } if fits => {}
            SaveResult::Rejected { diagnostics } if !fits => {
                let message = &diagnostics[0].message;
                assert!(message.starts_with("ConsumerContractBroken"), "{message}");
            }
            saved => panic!("{contract}: {saved:?}"),
        }
    }
    REFUSED.lock().unwrap().remove(&refused);
    drop(owner);
    server.stop().await;
}

// LANG-61. A wrapper passes on the fields of its public input also while another of its
// fields has no readers.
#[tokio::test]
async fn a_public_input_passes_on_its_fields_beside_a_field_without_readers() {
    let source = r#"
import {pattern,type Confidential,type InstanceRef,type PatternState,type Principal,type UserRole} from "@commonfabric/pattern-language";
type State = {team:Principal[];secret:Confidential<string,readonly [UserRole<"team">]>;card:InstanceRef<{title:string}>};
export const Page = pattern(({card}:PatternState<State>)=>({...card}));
"#;
    let (_dir, server, mut owner, [near, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, near, TITLED, 1).await;
    let note = instance(&mut owner, near, &lock, 2, &[("title", text("first"))]).await;
    let wrapper = pattern(&mut owner, near, source, 3).await;
    let bound = [
        ("team", team(2)),
        ("secret", text("secret")),
        ("card", Value::Ref(note.1)),
    ];
    let bound = instance(&mut owner, near, &wrapper, 4, &bound).await;
    let content = r#"<p>{isUnavailable(s.card.title)?"gone":s.card.title}</p>"#;
    let page = owned_page("card:InstanceRef<{title:string}>", content, true);
    let page = pattern(&mut owner, near, &page, 5).await;
    let app = [("card", Value::Ref(bound.1))];
    let app = instance(&mut owner, near, &page, 6, &app).await;
    shows(open(&server, 1, app, &page).await, "first");

    let roster = wrapper.exports.active["input:entry#Page.team"];
    let nobody = Value::Array(vec![]);
    bind_input(&mut owner, near, bound.1, roster, 7, nobody).await;
    for viewer in [1, 2] {
        shows(open(&server, viewer, app, &page).await, "first");
    }
    server.stop().await;
}

// DATA-12, LABEL-130. A reader for the owner gets what the owner's private
// input leads to, even without a membership. A declaration naming the current
// person binds the input to the owner who installed it. Only the reader's own
// access to the space lets them follow an input for the reader alone.
#[tokio::test]
async fn a_private_input_passes_on_its_fields_to_a_reader_for_its_owner() {
    let (dir, server, mut owner, [near, ..]) = three_spaces().await;
    let lock = pattern(&mut owner, near, PASSED, 1).await;
    let note = instance(&mut owner, near, &lock, 2, &[("title", text("first"))]).await;
    let private = passing_on(true);
    let fixed = format!("subject:\"{}\"", did(&id(1)));
    let current = private
        .replace(&fixed, "subject:CurrentPrincipal")
        .replace("import {", "import {type CurrentPrincipal,");
    let own = private.replace(&fixed, &format!("subject:\"{}\"", did(&id(2))));
    assert_ne!(private, current);
    assert_ne!(private, own);
    let content = r#"<p>{isUnavailable(s.card.title)?"gone":s.card.title}</p>"#;
    let mut n = 3;
    let mut wrappers = vec![];
    // Whether the second person reads the input with their own access, and
    // whether they read it with the owner's.
    let sources = [
        ("the owner", &private, false, true),
        ("the current person", &current, false, true),
        ("the reader", &own, true, false),
    ];
    for (name, source, direct, delegated) in sources {
        let wrapper = pattern(&mut owner, near, source, n).await;
        let bound = [("card", Value::Ref(note.1))];
        let wrapper = instance(&mut owner, near, &wrapper, n + 1, &bound).await;
        n += 2;
        let mut pages = vec![];
        for editing in [false, true] {
            let page = owned_page("card:InstanceRef<{title:string}>", content, editing);
            let page = pattern(&mut owner, near, &page, n).await;
            let bound = [("card", Value::Ref(wrapper.1))];
            let app = instance(&mut owner, near, &page, n + 1, &bound).await;
            n += 2;
            let expected = if direct { "first" } else { "gone" };
            shows(open(&server, 2, app, &page).await, expected);
            pages.push((app, page));
        }
        wrappers.push((name, wrapper, delegated, pages));
    }
    let url = format!("ws://{}/ws", server.addr);
    let grant = observations::read_grant(10, false);
    let changes = [
        ("a reader", None),
        ("a sender", Some(SpaceVerb::Grant(person(2), Role::Sender))),
        ("nobody", Some(SpaceVerb::Revoke(person(2)))),
    ];
    let mut wrong = vec![];

    // IDENT-17. A session is sent nothing above the bound that it states, also
    // if it reads for the owner and its own person is a reader of the space.
    let member = client_of(&server, dir.path(), 2).await;
    for granted in [false, true] {
        let limited = commonfabric_core_client::Credentials {
            signer: key(2),
            chain: vec![],
            scope: Some(Scope {
                reads: Some(vec![]),
                ..Scope::ALL
            }),
            deployment: Some(key(99).did().clone()),
        };
        let reads_for =
            granted.then(|| commonfabric_core_identity::ReadDelegation::decode(&grant).unwrap());
        let mut limited = member
            .open_further_session_with_grant(Arc::new(limited), reads_for)
            .await
            .unwrap();
        for (name, wrapper, ..) in &wrappers {
            let title = format!(
                "cf://{}/{}/cfrow1:{}/title",
                server.addr,
                did(&near.0),
                hex::encode(wrapper.1)
            );
            let title = commonfabric_core_client::parse_lenient(&title, None).unwrap();
            let found = limited.resolve(&title).await;
            if found.is_ok() {
                wrong.push(format!(
                    "an input for {name}, limited, granted {granted}: {found:?}"
                ));
            }
        }
    }
    drop(member);

    for (role, change) in changes {
        let member = change.is_none();
        if let Some(change) = change {
            commit(&mut owner, near, n, change).await;
            n += 1;
        }
        for (name, wrapper, delegated, pages) in &wrappers {
            let reads = member || *delegated;
            let kind = socket::browser();
            let (mut tab, _) = socket::open_with_reader(url.clone(), 2, kind, Some(&grant)).await;
            let title = format!(
                "cf://{}/{}/cfrow1:{}/title",
                server.addr,
                did(&near.0),
                hex::encode(wrapper.1)
            );
            let found = lookup_address(&mut tab, title).await;
            if matches!(found, Resolved::Found { .. }) != reads {
                wrong.push(format!(
                    "an input for {name}, by address, {role}: {found:?}"
                ));
            }
            // A session that reads only for somebody else gets no page that shows a
            // value of an instance, with or without a wrapper.
            if reads && !member {
                continue;
            }
            for (app, page) in pages {
                let view = page.views.active["entry#Page.[UI]"];
                let reply = open_view(&mut tab, subscription(app.0, app.1, view)).await;
                let expected = if reads { "first" } else { "gone" };
                if !matches!(&reply, ServerMessage::First(first)
                    if contains_value(&first.rows, text(expected)))
                {
                    wrong.push(format!("an input for {name}, on a page, {role}: {reply:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// DATA-12. A page opens for a person who may not read its private input, or that of
// an instance on it, wherever the input leads. Their role in the space of the
// instance on the page does not depend on that either.
#[tokio::test]
async fn a_page_does_not_tell_what_a_private_input_leads_to() {
    // Nobody may read the secret of a note without a team.
    let note = r#"
import {pattern,type Confidential,type PatternState,type Principal,type UserRole,UI} from "@commonfabric/pattern-language";
type State = {team:Principal[];title:string;secret:Confidential<string,readonly [UserRole<"team">]>};
export const Page = pattern((s:PatternState<State>)=>({title:s.title,[UI]:<p>{s.secret}</p>}));
"#;
    let link = r#"
import {pattern,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern(({card}:PatternState<{card:InstanceRef<{title:string}>}>)=>({title:card.title}));
"#;
    let reads = r#"
import {isUnavailable,myRole,pattern,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type State = {card:InstanceRef<{title:string}>;body:Default<Text,"">};
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<div>EDITOR<p>{myRole(s.card)==="writer"?"writes":"other"}</p><p>{isUnavailable(s.card.title)?"gone":s.card.title}</p></div>
}));
"#;
    let state = "card:Confidential<InstanceRef<{title:string}>,Owner>";
    let (_dir, server, mut owner, [near, far, _]) = three_spaces().await;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    for space in [near, far] {
        let writer = SpaceVerb::Grant(person(2), Role::Writer);
        commit(&mut owner, space, next(), writer).await;
    }
    let lock = pattern(&mut owner, near, note, next()).await;
    let roster = lock.exports.active["input:entry#Page.team"];
    let mut leads = vec![];
    for (name, empty) in [
        ("a note with a team", false),
        ("a note without a team", true),
    ] {
        let bound = [
            ("team", team(2)),
            ("title", text("first")),
            ("secret", text("secret")),
        ];
        let note = instance(&mut owner, near, &lock, next(), &bound).await;
        if empty {
            let nobody = Value::Array(vec![]);
            bind_input(&mut owner, near, note.1, roster, next(), nobody).await;
        }
        leads.push((name, note));
    }
    // No page follows this many references.
    let lock = pattern(&mut owner, near, link, next()).await;
    let mut last = leads[0].1;
    for _ in 0..13 {
        let bound = [("card", Value::Ref(last.1))];
        last = instance(&mut owner, near, &lock, next(), &bound).await;
    }
    leads.push(("a long chain", last));

    let passes = pattern(&mut owner, near, &wrapping("{title:string}", true), next()).await;
    let mut wrong = vec![];
    for editing in [false, true] {
        let editor = if editing {
            "<cf-code-editor $value={s.body}/>"
        } else {
            ""
        };
        let reads = reads.replace("EDITOR", editor);
        let holds = owned_page(state, "<p>{s.log}</p>", editing);
        let holds = pattern(&mut owner, near, &holds, next()).await;
        let beside = pattern(&mut owner, near, &reads, next()).await;
        let across = pattern(&mut owner, far, &reads, next()).await;
        for &(name, lead) in &leads {
            let bound = [("card", Value::Ref(lead.1))];
            let middle = instance(&mut owner, near, &passes, next(), &bound).await;
            for (place, page, space, card, expected) in [
                (
                    "own input",
                    &holds,
                    near,
                    Value::Ref(lead.1),
                    &["empty"][..],
                ),
                (
                    "wrapper",
                    &beside,
                    near,
                    Value::Ref(middle.1),
                    &["gone", "writes"],
                ),
                (
                    "wrapper elsewhere",
                    &across,
                    far,
                    address(&server, middle),
                    &["gone", "writes"],
                ),
            ] {
                let app = instance(&mut owner, space, page, next(), &[("card", card)]).await;
                let reply = open(&server, 2, app, page).await;
                let shown = matches!(&reply, ServerMessage::First(first)
                    if expected.iter().all(|t| contains_value(&first.rows, text(t))));
                if !shown {
                    let reply = format!("{reply:?}").chars().take(300).collect::<String>();
                    wrong.push((name, editing, place, reply));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// DATA-12. A private input that names an instance does not take it from a public
// reference on the same page, bound with the page or stored by a handler. An empty
// place would tell where the private input leads.
#[tokio::test]
async fn a_private_input_leaves_a_public_reference_alone() {
    let source = r#"
import {handler,pattern,type Confidential,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Titled = {title:string};
type Private = Confidential<InstanceRef<Titled>,Owner>;
type State = {a:Private;m?:InstanceRef<Titled>;z:Private;body:Default<Text,"">};
const connect = handler<{card:InstanceRef<Titled>},State>(({card},s)=>{s.m=card;});
export const Page = pattern((s:PatternState<State>)=>({
    connect:connect(s), [UI]:<div>EDITOR<p>{s.m===undefined?"none":s.m.title}</p></div>
}));
"#
    .replace("OWNER", &did(&id(1)));
    let (dir, server, mut owner, [near, far, _]) = three_spaces().await;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    let mut notes = vec![];
    for space in [near, far] {
        let lock = pattern(&mut owner, space, TITLED, next()).await;
        let title = [("title", text("first"))];
        notes.push(instance(&mut owner, space, &lock, next(), &title).await);
    }
    let mut wrong = vec![];
    for editing in [false, true] {
        let editor = if editing {
            "<cf-code-editor $value={s.body}/>"
        } else {
            ""
        };
        let page = source.replace("EDITOR", editor);
        let page = pattern(&mut owner, near, &page, next()).await;
        for (elsewhere, &note) in [false, true].into_iter().zip(&notes) {
            let named = || match elsewhere {
                true => address(&server, note),
                false => Value::Ref(note.1),
            };
            for stored in [false, true] {
                let mut bound = vec![("a", named()), ("z", named())];
                if !stored {
                    bound.push(("m", named()));
                }
                let app = instance(&mut owner, near, &page, next(), &bound).await;
                if stored {
                    call_connect(&server, dir.path(), near, app, note).await;
                }
                let reply = open(&server, 2, app, &page).await;
                if !matches!(&reply, ServerMessage::First(first)
                    if contains_value(&first.rows, text("first")))
                {
                    let reply = format!("{reply:?}").chars().take(300).collect::<String>();
                    wrong.push((editing, elsewhere, stored, reply));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// DATA-12. A person cannot find out by a guess which instance a private input names.
// The page and a call answer the same if the input names another instance.
#[tokio::test]
async fn a_guess_does_not_tell_which_instance_a_private_input_names() {
    use commonfabric_core_client::{Entity, at, parse_lenient};
    let note = r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title,[UI]:<p>{s.title}</p>}));
"#;
    let source = r#"
import {handler,isUnavailable,pattern,type Confidential,type Default,type InstanceRef,type JSX,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Titled = {title:string};
type Drawn = {[UI]:JSX.Element};
type State = {a:Confidential<InstanceRef<Titled>,Owner>;b:Confidential<InstanceRef<Drawn>,Owner>;m:InstanceRef<Drawn>;log:Default<string,"empty">;body:Default<Text,"">};
const guess = handler<{card:InstanceRef<Titled>},State>(({card},s)=>{s.log=isUnavailable(card.title)?"gone":card.title;});
export const Page = pattern((s:PatternState<State>)=>({
    guess:guess(s), [UI]:<div>EDITOR<p>{CONTENT}</p></div>
}));
"#;
    let source = source.replace("OWNER", &did(&id(1)));
    let (dir, server, mut owner, [near, _, _]) = three_spaces().await;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    let writer = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, near, 243, writer).await;
    let lock = pattern(&mut owner, near, note, next()).await;
    let mut notes = vec![];
    for title in ["first", "other"] {
        let title = [("title", text(title))];
        notes.push(instance(&mut owner, near, &lock, next(), &title).await);
    }
    let base = parse_lenient(&format!("cf://{}/{}", server.addr, did(&near.0)), None).unwrap();
    let card = at(&base, Entity::Row(notes[0].1), vec![]).unwrap();
    let mut client = client_of(&server, dir.path(), 2).await;
    let mut wrong = vec![];
    for editor in ["", "<cf-code-editor $value={s.body}/>"] {
        for content in [
            "s.log",
            r#"isUnavailable(s.m[UI])?"gone "+s.log:"there "+s.log"#,
        ] {
            let page = source.replace("EDITOR", editor).replace("CONTENT", content);
            let page = pattern(&mut owner, near, &page, next()).await;
            let mut answers = std::collections::BTreeSet::new();
            for named in &notes {
                let bound = [
                    ("a", Value::Ref(named.1)),
                    ("b", Value::Ref(named.1)),
                    ("m", Value::Ref(notes[0].1)),
                ];
                let app = instance(&mut owner, near, &page, next(), &bound).await;
                let mut seen = vec![];
                for called in [false, true] {
                    if called {
                        let verb = at(&base, Entity::Row(app.1), vec!["guess".into()]).unwrap();
                        let args = serde_json::json!({"card": card.to_string()});
                        let mut confirm = |_: &serde_json::Value| Ok(false);
                        let reply = client.call(&verb, args, app.1, &mut confirm).await.unwrap();
                        seen.push(format!("{} {}", reply["status"], reply["class"]));
                    }
                    seen.push(match open(&server, 2, app, &page).await {
                        ServerMessage::First(first) => ["empty", "first", "gone"]
                            .iter()
                            .flat_map(|log| ["", "gone ", "there "].map(|m| format!("{m}{log}")))
                            .filter(|shown| contains_value(&first.rows, text(shown)))
                            .collect(),
                        ServerMessage::Refusal(refusal) => format!("{:?}", refusal.reason),
                        reply => panic!("{reply:?}"),
                    });
                }
                answers.insert(seen);
            }
            if answers.len() != 1 {
                wrong.push((editor, content, answers));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

// LANG-61. A page that draws an instance shows other people nothing of the view that
// the instance passes on from a private input.
#[tokio::test]
async fn a_page_draws_a_private_input_for_nobody_else() {
    let note = r#"
import {pattern,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title,[UI]:<p>{s.title}</p>}));
"#;
    let draws = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{card:InstanceRef<{title:string}>}>)=>({[UI]:<div>{s.card}</div>}));
"#;
    let (_dir, server, mut owner, [near, _, _]) = three_spaces().await;
    let mut n = 0;
    let mut next = || {
        n += 1;
        n
    };
    let lock = pattern(&mut owner, near, note, next()).await;
    let note = instance(&mut owner, near, &lock, next(), &[("title", text("first"))]).await;
    let page = pattern(&mut owner, near, draws, next()).await;
    let mut wrong = vec![];
    for private in [false, true] {
        let passes = pattern(
            &mut owner,
            near,
            &wrapping("{title:string}", private),
            next(),
        )
        .await;
        let bound = [("card", Value::Ref(note.1))];
        let middle = instance(&mut owner, near, &passes, next(), &bound).await;
        let bound = [("card", Value::Ref(middle.1))];
        let app = instance(&mut owner, near, &page, next(), &bound).await;
        // The page opens for everyone, and its place for the instance can be
        // empty. The slot of a drawn instance takes public references only, so
        // it can be empty for the owner of a private one too.
        for (viewer, expected) in [(1, (!private).then_some(true)), (2, Some(!private))] {
            let first = match open(&server, viewer, app, &page).await {
                ServerMessage::First(first) => first,
                refused => {
                    wrong.push((private, viewer, format!("{refused:?}")));
                    continue;
                }
            };
            let shown = [
                &first.rows,
                &first.support_rows,
                &first.dictionaries.identifiers,
            ]
            .iter()
            .any(|table| contains_value(table, text("first")));
            if expected.is_some_and(|expected| shown != expected) {
                wrong.push((private, viewer, format!("shown: {shown}")));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    server.stop().await;
}

/// What the server answers to one request of a person's browser.
async fn answer(server: &Server, viewer: u8, request: Vec<u8>) -> Vec<u8> {
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
    loop {
        let bytes = exchange(&mut tab, request.clone()).await;
        match ServerMessage::decode(&bytes).unwrap() {
            ServerMessage::Refusal(RefusalMessage {
                reason: Refusal::Busy { retry_after_ms },
                ..
            }) => {
                tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
            }
            _ => return bytes,
        }
    }
}

/// Two people may read the prices, and the outputs declare no readers of their
/// own. A third person learns neither a price nor its length, whether they read
/// an output, ask a query or open a page of another space that shows it.
#[tokio::test]
async fn an_output_shows_only_to_the_two_people_who_may_read_its_field() {
    let (_dir, server, mut ana, [near, middle, _]) = three_spaces().await;
    for (n, space) in [(40, near), (41, middle)] {
        let grant = SpaceVerb::Grant(person(3), Role::Reader);
        commit(&mut ana, space, n, grant).await;
    }
    let offers = r#"
import {handler, pattern, type AnyOf, type Confidential, type Default,
    type PatternState} from "@commonfabric/pattern-language";
type Person<P> = {type: "https://commonfabric.org/cfc/atom/User"; subject: P};
type Readers = readonly [AnyOf<readonly [Person<"ANA">, Person<"BEN">]>];
type State = {
    prices: Confidential<Default<{text: string}[], []>, Readers>;
    title: Default<string, "open title">;
};
const add = handler<void, State>((_, s) => { s.prices.push({text: "the price"}); });
const addLong = handler<void, State>((_, s) => {
    s.prices.push({text: "the price of all the bread in the shop"});
});
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s), addLong: addLong(s), title: s.title,
    best: s.prices.at(0)?.text ?? "none", count: s.prices.length,
    find: (part: string) => s.prices.filter((p) => p.text.startsWith(part)).map((p) => p.text),
}));
"#
    .replace("ANA", &did(&id(1)))
    .replace("BEN", &did(&id(2)));
    let offers = pattern(&mut ana, near, &offers, 1).await;
    let shop = page(
        "{title: string; best: string}",
        r#"<div><p>{s.card.title}</p><p>{isUnavailable(s.card.best) ? "withheld" : s.card.best}</p></div>"#,
    );
    let shop = pattern(&mut ana, middle, &shop, 2).await;
    let ask = |app: Space, name: &str, parameters| {
        let view = offers.views.active[&format!("entry#Page.{name}")];
        let ClientMessage::Subscribe(mut request) =
            ClientMessage::decode(&subscription(app.0, app.1, view)).unwrap()
        else {
            panic!("a subscription")
        };
        request.parameters = parameters;
        ClientMessage::Subscribe(request).encode().unwrap()
    };
    // One text argument, "the", in the encoding of view parameters.
    let mut part = vec![1, 0, 0, 0, 4, 3, 0, 0, 0];
    part.extend("the".encode_utf16().flat_map(u16::to_le_bytes));

    let mut lengths = vec![];
    let view = shop.views.active["entry#Page.[UI]"];
    for (n, verb, price) in [
        (10, "add", "the price"),
        (20, "addLong", "the price of all the bread in the shop"),
    ] {
        let app = instance(&mut ana, near, &offers, n, &[]).await;
        let card = [("card", address(&server, app))];
        let linked = instance(&mut ana, middle, &shop, n + 1, &card).await;
        let none = answer(&server, 1, ask(app, "best", vec![])).await;
        assert!(holds(&none, "none"));
        // A page that is open tells when the other space has the new price.
        let mut open = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        let page = open_view(&mut open, subscription(linked.0, linked.1, view)).await;
        assert!(matches!(page, ServerMessage::First(_)), "{page:?}");
        invoke_unit(&mut ana, app, verb, n + 2).await;
        updates(&mut open, price).await;
        let requests = [
            ask(app, "best", vec![]),
            ask(app, "find", part.clone()),
            subscription(linked.0, linked.1, view),
        ];
        let mut answers = vec![];
        for (way, request) in requests.into_iter().enumerate() {
            for viewer in [1, 2] {
                let shown = answer(&server, viewer, request.clone()).await;
                assert!(holds(&shown, "the price"), "{way} {viewer}");
            }
            let withheld = answer(&server, 3, request).await;
            assert!(!holds(&withheld, "the pri"), "{way}");
            // A page that opens says that the value is withheld.
            if let ServerMessage::First(_) = ServerMessage::decode(&withheld).unwrap() {
                assert!(holds(&withheld, "withheld"), "{way}");
            }
            answers.push(withheld.len());
        }
        let count = answer(&server, 3, ask(app, "count", vec![])).await;
        assert!(matches!(
            ServerMessage::decode(&count),
            Ok(ServerMessage::Refusal(_))
        ));
        // The rest of the instance is open to everybody in the space.
        let title = answer(&server, 3, ask(app, "title", vec![])).await;
        assert!(holds(&title, "open title"));
        lengths.push(answers);
    }
    assert_eq!(lengths[0], lengths[1]);
    server.stop().await;
}

/// A session that reads for the first person gets the private texts of a page: a field,
/// the hits of a search, the drawn page and a single row. If the grant has a limit that
/// leaves them out, it gets none of them (IDENT-24).
#[tokio::test]
async fn the_limit_of_a_read_grant_holds_for_each_read_of_a_page() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let member = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 10, member).await;
    let source = r#"
import {handler,pattern,searchText,type Confidential,type Default,type JSX,type PatternState,type Verb,UI} from "@commonfabric/pattern-language";
type Private<T> = Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}]>;
interface Note {text:Private<string>}
type State = {title:Private<Default<string,"">>;notes:Default<Note[],[]>};
interface Shown {title:Private<string>;notes:Note[];found:Private<string>[];write:Verb<{}>;[UI]:JSX.Element}
const write = handler<{},State>((_,s)=>{s.title="secret title";s.notes.push({text:"secret words"});});
export const Page = pattern((s:PatternState<State>):Shown=>({
    write:write(s), title:s.title, notes:s.notes,
    found:searchText(s.notes,"secret",{fields:n=>[n.text]}).map(hit=>hit.row.text),
    [UI]:<p>{s.title}</p>
}));
"#
    .replace("OWNER", &did(&id(1)));
    let page = pattern(&mut owner, space, &source, 1).await;
    let app = instance(&mut owner, space, &page, 2, &[]).await;
    invoke_unit(&mut owner, app, "write", 3).await;

    let view = |name: &str| page.views.active[&format!("entry#Page.{name}")];
    let address = format!("cf://{}/{}", server.addr, did(&space.0));
    for (limited, private) in [(false, 4), (true, 0)] {
        let limit = limited.then(|| vec![key(2).did().clone()]);
        let grant = super::observations::read_grant_to(2, &[10], limit);
        for kind in [ClientKind::Row, socket::browser()] {
            let url = format!("ws://{}/ws", server.addr);
            let opened = socket::open_with_reader(url, 2, kind.clone(), Some(&grant)).await;
            let mut tab = opened.0;
            let mut replies = vec![];
            for name in ["title", "found", "[UI]"] {
                replies.push(open_view(&mut tab, subscription(app.0, app.1, view(name))).await);
            }
            lookup_address(&mut tab, address.clone()).await;
            for id in ids(&rows(&mut tab, app, view("notes"), None).await) {
                let row = commonfabric_core_server::describe::ROW;
                replies.push(read(&mut tab, space, row, preview_parameters(id, None), None).await);
            }
            let shown = replies.iter().filter(|r| carries(r, "secret")).count();
            assert_eq!(shown, private, "{kind:?}, limited {limited}: {replies:?}");
        }
    }
    server.stop().await;
}
