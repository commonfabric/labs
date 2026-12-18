//! Directory instances opened by browser clients in a space with multiple bindings.

use super::*;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_store::{binding::Store, labels::LabelStore};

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

fn text(s: &str) -> Value {
    Value::text(&s.into())
}

async fn pattern(owner: &mut Socket, target: Space, source: &str, n: u8) -> PlanLock {
    let (saved, _) = if source == CARD {
        let bundle = SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: Some(
                PlanLock::new(hex::encode([42; 32]))
                    .unwrap()
                    .to_json()
                    .unwrap()
                    .into_bytes(),
            ),
        };
        save_message(
            owner,
            SourceMessage::SavePattern {
                request_id: 4,
                space: target.0.to_vec(),
                expected_plan_hash: None,
                lock_mode: LockMode::Update,
                bundle,
            },
            options(n, Condition::First),
        )
        .await
    } else {
        save(owner, target, source, None, options(n, Condition::First)).await
    };
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap()
}

async fn instance(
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
    let reply = invoke(owner, request).await;
    let Value::Bytes(id) = result(&reply) else {
        panic!("{reply:?}")
    };
    (target.0, id.as_slice().try_into().unwrap())
}

fn items(lock: &PlanLock, title: &str) -> Value {
    let relation = lock.relations.active["entry#Page.items"];
    let field = lock.fields[&relation].active["title"];
    Value::Array(vec![Some(Value::Record([(field, text(title))].into()))])
}

async fn open(server: &Server, viewer: u8, app: Space, lock: &PlanLock) -> ServerMessage {
    let mut tab = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
    let bytes = exchange(
        &mut tab,
        subscription(app.0, app.1, lock.views.active["entry#Page.[UI]"]),
    )
    .await;
    ServerMessage::decode(&bytes).unwrap()
}

fn shows(reply: ServerMessage, title: &str) -> FirstMessage {
    let ServerMessage::First(first) = reply else {
        panic!("{reply:?}")
    };
    assert_value(&first.rows, text(title));
    first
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

fn alice() -> Label {
    Label {
        confidentiality: vec![vec![Atom::User(did(&id(1)))]],
        ..Default::default()
    }
}

async fn private_space(dir: &Path) -> (Server, Socket, Space, u32) {
    let server = Server::start(dir, 99).await;
    let mut owner = server.connect(1).await;
    let mut space = genesis(10, 1, 7);
    space.genesis.root = Some(commonfabric_core_ir::plan::LineageId([42; 32]));
    space.genesis.signature = key(10)
        .try_sign(&space.genesis.signing_bytes())
        .unwrap()
        .to_vec();
    let target = (id(10), create(&mut owner, &space).await);
    commit(
        &mut owner,
        target,
        10,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    server.stop().await;
    let class = {
        let database = sharded_path(&dir.join("directory/data"), target.0).join("space.sqlite");
        let mut store = Store::open(database).unwrap();
        LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| tx.intern_class(alice()))
            .unwrap()
    };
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

struct FieldReference {
    server: Server,
    provider: Space,
    list: PlanLock,
    plan: [u8; 32],
    consumer: Space,
    page: PlanLock,
}

impl FieldReference {
    async fn read(&self, viewer: u8) -> ServerMessage {
        open(&self.server, viewer, self.consumer, &self.page).await
    }

    async fn writer(&self) -> Socket {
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

    async fn write(&self, writer: &mut Socket, n: u8, handler: &str) {
        let mut write = event(self.provider, n, SpaceVerbId::Leave, vec![0; 4], None);
        write.handler = self.list.handlers.active[handler];
        write.plan = Some(self.plan);
        assert_eq!(result(&invoke(writer, write).await), &Value::Unit);
    }
}

async fn field_reference(
    dir: &Path,
    edge_label: Label,
    field_label: Option<Label>,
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
    let page = pattern(
        &mut owner,
        target,
        r#"
import {pattern,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:Text}>)=>({[UI]: <p>{s.title}</p>}));
"#,
        3,
    )
    .await;
    server.stop().await;
    let (b, provider_plan) = {
        use commonfabric_core_ir::plan::{InputId, LineageId, RelationId};
        use commonfabric_core_store::{
            instances::{Binding, Link, Source},
            schema::RelationKey,
        };
        let database = sharded_path(&dir.join("directory/data"), target.0).join("space.sqlite");
        let mut store = Store::open(database).unwrap();
        let lineage =
            |lock: &PlanLock| LineageId(hex::decode(&lock.lineage).unwrap().try_into().unwrap());
        let key = RelationKey {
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
        let row = provider.id;
        let local = *page
            .fields
            .values()
            .find_map(|fields| fields.active.get("title"))
            .unwrap();
        let mut space = core::SpaceInstance::open(store, true).unwrap();
        let class = space.admin_class(edge_label).unwrap();
        if let Some(joined) = joined {
            let labels = LabelStore::open(space.store()).unwrap();
            assert!(labels.find_class(&joined.try_into().unwrap()).is_none());
        }
        let link = Binding {
            source: Source::Reference(Link {
                instance: a.1,
                relation,
                row,
                field,
                label: class,
                supplier: 0,
                writable: false,
            }),
            fields: [(local, field)].into(),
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
                lineage(&page),
                &[(input, link)].into(),
                false,
                now() as i64,
                Some((&[4; 32], 6)),
            )
            .unwrap();
        (
            (target.0, *view.instance_id.as_bytes()),
            space
                .creation_plan(session.principal, lineage(&list))
                .unwrap()
                .0,
        )
    };
    let server = Server::start(dir, 99).await;
    FieldReference {
        server,
        provider: a,
        list,
        plan: provider_plan.0,
        consumer: b,
        page,
    }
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

fn bound_labels(first: &FirstMessage) -> Vec<Label> {
    use commonfabric_core_protocol::payload::{Edit, decode_projection};
    let projection = decode_projection(&first.rows, false).unwrap();
    projection
        .values()
        .flatten()
        .find_map(|edit| match edit {
            Edit::Update { fields, .. } => fields
                .values()
                .flatten()
                .find(|f| f.value == Some(text("bound")))
                .map(|f| f.labels.clone()),
            _ => None,
        })
        .unwrap()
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

#[tokio::test]
async fn a_direct_instance_reference_renders_the_provider_export() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let card = pattern(&mut owner, target, CARD, 1).await;
    let a = instance(&mut owner, target, &card, 2, &[("title", text("provider"))]).await;
    let source = r#"
import {pattern,type PatternState,type InstanceRef,UI} from "@commonfabric/pattern-language";
type Card = {title:string};
export const Page = pattern((s:PatternState<{card:InstanceRef<Card>}>)=>({[UI]: <p>{s.card.title}</p>}));
"#;
    let page = pattern(&mut owner, target, source, 3).await;
    let b = instance(&mut owner, target, &page, 4, &[("card", Value::Ref(a.1))]).await;
    shows(open(&server, 1, b, &page).await, "provider");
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
    invoke_unit(&mut owner, app, "select", 3).await;
    shows(open(&server, 1, app, &page).await, "selected");
    shows(open(&server, 2, app, &page).await, "clear");
    server.stop().await;
}

#[tokio::test]
async fn a_private_root_publishes_only_to_its_reader() {
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, target, class) = private_space(dir.path()).await;
    let card = pattern(&mut owner, target, CARD, 1).await;
    let private = Value::Record([(1, text("Alice only")), (2, Value::Int(class.into()))].into());
    let root = instance(&mut owner, target, &card, 2, &[("title", private)]).await;
    let designate = ClientMessage::DesignateRoot {
        space: target.0.to_vec(),
        instance: Some(root.1.to_vec()),
        client_event_id: vec![5; 32],
    };
    let reply = exchange(&mut owner, designate.encode().unwrap()).await;
    let outcome = FrameMessage::decode_batch(&reply).unwrap().0;
    assert!(
        matches!(outcome.outcomes[0].kind, Outcome::Committed { .. }),
        "{outcome:?}"
    );
    let page = pattern(
        &mut owner,
        target,
        r#"
import {pattern,type PatternState,type Wish,UI} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{name?:Wish<string,"space","title">}>)=>({
    [UI]: <p>{s.name ?? "missing"}</p>
}));
"#,
        3,
    )
    .await;
    let app = instance(&mut owner, target, &page, 4, &[]).await;
    shows(open(&server, 1, app, &page).await, "Alice only");
    shows(open(&server, 2, app, &page).await, "missing");
    server.stop().await;
}
