//! Exercises the native service API through signed directory sessions.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use commonfabric_core_abi::{Core, describe::Describe};
use commonfabric_core_client::{
    Address, Client, ClientConfig, ClientError, Condition, Credentials, Described, Entity, Journal,
    Read, Save, SourceBundle, TypedDelivery, TypedEdit, TypedRow, TypedValue, at, parse_lenient,
    space,
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_server::protocol::{ClientMessage, EventMessage, Outcome, ServerMessage};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value as Json, json};
use std::{fs, path::Path, sync::Arc, time::Duration};
use tokio::{net::TcpListener, time::timeout};
use tokio_tungstenite::tungstenite::Message;

const SOURCE: &str = r#"
import { BlobRef, Default, PerSpace, handler, pattern, PatternState } from "@commonfabric/pattern-language";
interface Item { title: string }
interface Attachment { file: BlobRef }
type State = { items: PerSpace<Default<Item[],[]>>; files: PerSpace<Default<Attachment[],[]>> };
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
const batch = handler<{messages:{body:string}[]},State>(({messages},s)=>{
    for (const message of messages) s.items.push({title:message.body});
});
const attach = handler<{file:BlobRef},State>(({file},s)=>{s.files.push({file});});
export const List = pattern((s:PatternState<State>)=>({
    add:append(s), append:batch(s), attach:attach(s), items:s.items.map(i=>i.title), files:s.files.map(i=>({file:i.file}))
}));
"#;

#[path = "support/client_server.rs"]
mod client_server;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;
use client_server::{Server, credentials, key};

fn export(app: &Address, name: &str) -> Address {
    at(app, app.entity().unwrap().clone(), vec![name.to_string()]).unwrap()
}

async fn install(client: &mut Client, base: &Address, lock: Option<Vec<u8>>, source: &str) -> Json {
    let upgrade = lock.is_some();
    let source = if upgrade {
        source.replace("add:append(s)", "count:s.items.length, add:append(s)")
    } else {
        source.to_owned()
    };
    let saved = client
        .send_save(
            base,
            Save {
                bundle: SourceBundle {
                    entry: "main.tsx".into(),
                    modules: [("main.tsx".into(), source)].into(),
                    lock,
                },
                condition: if upgrade {
                    Condition::Revision(1)
                } else {
                    Condition::First
                },
                check: false,
                update_lock: upgrade,
                edits: vec![],
                event_id: if upgrade { [4; 32] } else { [2; 32] },
            },
        )
        .await
        .unwrap();
    assert_eq!(saved["status"], "committed", "{saved}");
    saved
}

async fn setup(client: &mut Client) -> (Address, Vec<u8>) {
    setup_source(client, SOURCE).await
}

async fn setup_source(client: &mut Client, source: &str) -> (Address, Vec<u8>) {
    let created = client.create(false, None, [1; 32]).await.unwrap();
    assert_eq!(created["status"], "committed", "{created}");
    let base = parse_lenient(created["address"].as_str().unwrap(), None).unwrap();
    let saved = install(client, &base, None, source).await;
    let instantiate = at(&base, Entity::SpaceInstance, vec!["instantiate".into()]).unwrap();
    let reply = client
        .call(
            &instantiate,
            json!({"lineage":saved["lineage"],"bindings":{},"root":false}),
            [3; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    (
        parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap(),
        saved["lock"].as_str().unwrap().as_bytes().to_vec(),
    )
}

fn update(delivery: &TypedDelivery) -> &TypedRow {
    delivery
        .changes
        .values()
        .flatten()
        .find_map(|edit| match edit {
            TypedEdit::Update(row) => Some(row),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{delivery:?}"))
}

#[tokio::test]
async fn indexed_mail_round_trips_a_million_utf16_units_on_one_session() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut client = server.connect(Journal(dir.path().join("journal")), 1).await;
    let (app, _) = setup_source(&mut client, include_str!("../../workloads/mail/main.ts")).await;
    let body = "a".repeat(1 << 20);
    let message = json!({
        "0": body, "1": "thread", "2": false, "3": "key",
        "4": "sender", "5": 1, "6": "snippet", "7": "subject"
    });
    let reply = client
        .call(
            &export(&app, "append"),
            json!({"batch":[message]}),
            [5; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    let reply = client
        .call(
            &export(&app, "select"),
            json!({"conversation":"thread"}),
            [6; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    let read = client
        .read(&export(&app, "thread"), Read::default())
        .await
        .unwrap();
    assert_eq!(read["status"], "first");
    assert_eq!(read["rows"].as_array().unwrap().len(), 1);
    let fields = read["edits"]
        .as_array()
        .unwrap()
        .iter()
        .find(|edit| edit["op"] == "update")
        .unwrap()["fields"]
        .as_object()
        .unwrap();
    assert!(fields.values().any(|field| field == &body));
    server.stop().await;
}

#[tokio::test]
async fn nested_message_body_shares_one_blob_with_the_application_log() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut client = server.connect(Journal(dir.path().join("journal")), 1).await;
    let (app, _) = setup(&mut client).await;
    let body = "mail".repeat(1 << 18);
    // The first body contains the bytes of a binary tag and length in UTF-16.
    let reply = client
        .call(
            &export(&app, "append"),
            json!({"messages":[{"0":"\u{5}a\0"},{"0":body}]}),
            [5; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    server.stop().await;

    let path = commonfabric_core_server::directory::sharded_path(
        &dir.path().join("spaces/data"),
        space(&app).unwrap(),
    );
    let db = rusqlite::Connection::open(path.join("space.sqlite")).unwrap();
    let blobs = db
        .prepare("SELECT hash, length(bytes), refs % (1 << 60) FROM blobs WHERE length(bytes) >= ?")
        .unwrap()
        .query_map([body.len()], |row| {
            Ok((
                row.get::<_, [u8; 32]>(0)?,
                row.get::<_, usize>(1)?,
                row.get::<_, usize>(2)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(blobs, [(content_hash(body.as_bytes()), body.len(), 2)]);
    let largest: usize = db
        .query_row("SELECT max(length(record)) FROM batch_log", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert!(largest < body.len(), "{largest}");
}

#[tokio::test]
async fn concurrent_calls_reads_and_two_follows_share_one_lease() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal(dir.path().join("journal"));
    let server = Server::start(dir.path(), None, 99).await;
    let mut client = server.connect(journal.clone(), 1).await;
    let (app, _) = setup(&mut client).await;
    let items = export(&app, "items");
    let add = export(&app, "add");
    let handle = client.handle();
    let mut a = handle.follow_handle(&items, Read::default()).await.unwrap();
    let mut b = client.follow_handle(&items, Read::default()).await.unwrap();
    assert!(!a.next().await.unwrap().delta);
    assert!(!b.next().await.unwrap().delta);
    let mut confirm = |_: &Json| Ok(false);
    let args = json!({"title":"violet"});
    let (reply, read, first, second) = timeout(Duration::from_secs(30), async {
        tokio::join!(
            handle.call(&add, args.clone(), [5; 32], &mut confirm),
            handle.read(&items, Read::default()),
            a.next(),
            b.next()
        )
    })
    .await
    .unwrap();
    assert_eq!(reply.unwrap()["status"], "committed");
    assert_eq!(read.unwrap()["status"], "first");
    let delta = first.unwrap();
    assert!(delta.delta);
    assert_eq!(delta, second.unwrap());
    let delivery = handle.read_typed(&items, Read::default()).await.unwrap();
    let row = update(&delivery);
    assert!(row.row_label.is_some());
    let field = &row.fields[0];
    assert_eq!(field.field_name.as_deref(), Some("items"), "{delivery:?}");
    assert_eq!(field.value, Some(TypedValue::Text("violet".into())));
    assert!(!field.labels.is_empty());
    assert_eq!(update(&delta).fields, row.fields);
    a.unfollow().await.unwrap();
    drop(b);
    assert!(client.is_connected());
    assert!(matches!(
        handle.call(&add, args.clone(), [5; 32], &mut confirm).await,
        Err(ClientError::JournalAlreadyUsed(_))
    ));
    assert_eq!(
        handle
            .call(&add, args, [6; 32], &mut confirm)
            .await
            .unwrap()["status"],
        "committed"
    );
    assert_eq!(
        handle.read(&items, Read::default()).await.unwrap()["rows"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        journal
            .prune_settled(Some(Duration::from_secs(3600)))
            .unwrap(),
        0
    );
    let pending = journal.0.join(format!("{}.receipt", hex::encode([6; 32])));
    fs::remove_file(pending).unwrap();
    assert!(matches!(
        journal.clear([6; 32]),
        Err(ClientError::JournalPending(_))
    ));
    journal.clear([5; 32]).unwrap();
    assert!(matches!(
        handle.replay([5; 32]).await,
        Err(ClientError::JournalUnknown(_))
    ));
    assert_eq!(journal.prune_settled(None).unwrap(), 3);
    assert_eq!(journal.list(true).unwrap().len(), 1);
    assert_eq!(handle.replay([6; 32]).await.unwrap()["status"], "committed");
    assert_eq!(journal.prune_settled(None).unwrap(), 1);
    assert!(journal.list(false).unwrap().is_empty());
    server.stop().await;
}

#[tokio::test]
async fn cache_tracks_upgrades_and_visibility() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let journal = Journal(dir.path().join("journal"));
    let mut client = server.connect(journal.clone(), 1).await;
    let (app, lock) = setup(&mut client).await;
    let handle = client.handle();
    let old = handle.describe(&app).await.unwrap();
    handle
        .read(&export(&app, "items"), Read::default())
        .await
        .unwrap();
    assert_eq!(handle.describe(&app).await.unwrap().seq, old.seq);
    handle.clear_cache();
    assert!(handle.describe(&app).await.unwrap().seq > old.seq);
    let mut editor = server.connect(journal, 1).await;
    let base = Address::new(
        app.authority().clone(),
        app.space().map(str::to_owned),
        None,
        vec![],
    )
    .unwrap();
    install(&mut editor, &base, Some(lock), SOURCE).await;
    let new = handle.describe(&app).await.unwrap();
    assert_ne!(old.plan_hash, new.plan_hash);
    assert!(new.exports.iter().any(|e| e.name == "count"));
    let subject = hex::encode(key(2).did().digest());
    let reader = server.connect(Journal(dir.path().join("reader")), 2).await;
    let reader = reader.handle();
    for (verb, args, id) in [
        ("grant", json!({"subject":subject,"role":1}), 7),
        ("revoke", json!({"subject":subject}), 8),
    ] {
        let target = at(&app, Entity::SpaceInstance, vec![verb.into()]).unwrap();
        let reply = client
            .call(&target, args, [id; 32], &mut |_| Ok(true))
            .await
            .unwrap();
        assert_eq!(reply["status"], "committed", "{reply}");
        let result = reader.describe(&app).await;
        if verb == "grant" {
            assert_eq!(result.unwrap().plan_hash, new.plan_hash);
        } else {
            assert!(
                matches!(result, Err(ClientError::NotFound(_))),
                "{result:?}"
            );
        }
    }
    server.stop().await;
}

/// The handler writes without a read, because a read of the space would bring
/// a stale image up to date before the write reaches it.
const COUNTER: &str = r#"
import { Default, PerSpace, handler, pattern, PatternState, UI } from "@commonfabric/pattern-language";
interface Item { title: string }
type State = { items: PerSpace<Default<Item[],[]>> };
const touch = handler<void,State>((_,s)=>{s.items.push({title:"x"});});
export const List = pattern((s:PatternState<State>)=>({
    touch:touch(s), count:s.items.length, items:s.items.map(i=>i.title), [UI]: <button onClick={touch(s)}>{`Items: ${s.items.length}`}</button>
}));
"#;

/// Commits that reach the space outside its row queue.
#[derive(Clone, Copy, Debug)]
enum Outside {
    NewLineage,
    SourceOnlySave,
    RefusedVerb,
    Name,
    Root,
    ChangedSave,
}

/// A space with one `COUNTER` instance, its owner, and a second session that
/// commits outside the row queue.
struct Counter {
    owner: Client,
    editor: Client,
    app: Address,
    base: Address,
    lineage: Json,
    lock: Vec<u8>,
    next: u8,
}

async fn send(session: &mut socket::Socket, message: Vec<u8>) {
    session.send(Message::Binary(message.into())).await.unwrap();
}

async fn receive(session: &mut socket::Socket) -> Vec<u8> {
    let message = timeout(Duration::from_secs(30), session.next()).await;
    let Ok(Some(Ok(Message::Binary(bytes)))) = message else {
        panic!("{message:?}")
    };
    bytes.to_vec()
}

impl Counter {
    /// The genesis names the root lineage, which a lock from another space
    /// already identifies.
    async fn new(server: &Server, dir: &Path) -> Self {
        let mut owner = server.connect(Journal(dir.join("journal")), 1).await;
        let (app, lock) = setup_source(&mut owner, COUNTER).await;
        let lineage = owner.handle().describe(&app).await.unwrap().lineage.0;
        let created = owner.create(false, Some(lineage), [4; 32]).await.unwrap();
        let base = parse_lenient(created["address"].as_str().unwrap(), None).unwrap();
        let mut counter = Self {
            owner,
            editor: server.connect(Journal(dir.join("editor")), 1).await,
            app,
            base,
            lineage: json!(hex::encode(lineage)),
            lock,
            next: 4,
        };
        counter.save(COUNTER.into(), Condition::First, true).await;
        let arguments = json!({"lineage":counter.lineage,"bindings":{},"root":false});
        let reply = counter.verb("instantiate", arguments).await;
        assert_eq!(reply["status"], "committed", "{reply}");
        counter.app = parse_lenient(reply["instance"].as_str().unwrap(), None).unwrap();
        counter
    }

    /// An event identifier that no earlier request used.
    fn id(&mut self) -> [u8; 32] {
        self.next += 1;
        [self.next; 32]
    }

    async fn save(&mut self, source: String, condition: Condition, locked: bool) {
        let event_id = self.id();
        let update_lock = matches!(condition, Condition::Revision(_));
        let saved = self
            .editor
            .send_save(
                &self.base,
                Save {
                    bundle: SourceBundle {
                        entry: "main.tsx".into(),
                        modules: [("main.tsx".into(), source)].into(),
                        lock: locked.then(|| self.lock.clone()),
                    },
                    condition,
                    check: false,
                    update_lock,
                    edits: vec![],
                    event_id,
                },
            )
            .await
            .unwrap();
        assert_eq!(saved["status"], "committed", "{saved}");
    }

    async fn verb(&mut self, name: &str, arguments: Json) -> Json {
        let id = self.id();
        let verb = at(&self.base, Entity::SpaceInstance, vec![name.into()]).unwrap();
        self.editor
            .call(&verb, arguments, id, &mut |_| Ok(true))
            .await
            .unwrap()
    }

    async fn commit(&mut self, outside: Outside) {
        match outside {
            Outside::NewLineage => {
                let source = COUNTER.replace("List", "Other");
                self.save(source, Condition::First, false).await;
            }
            Outside::SourceOnlySave => {
                let before = self.owner.handle().describe(&self.app).await.unwrap();
                let source = format!("{COUNTER}// A comment.\n");
                self.save(source, Condition::Revision(1), true).await;
                let after = self.owner.handle().describe(&self.app).await.unwrap();
                assert_eq!(before.plan_hash, after.plan_hash);
            }
            Outside::ChangedSave => {
                let before = self.owner.handle().describe(&self.app).await.unwrap();
                let source = COUNTER.replace("count:s.items.length", "count:s.items.length > 0");
                self.save(source, Condition::Revision(1), true).await;
                let after = self.owner.handle().describe(&self.app).await.unwrap();
                assert_ne!(before.plan_hash, after.plan_hash);
            }
            // The space keeps a lineage that still has an instance.
            Outside::RefusedVerb => {
                let reply = self.verb("forget", json!({"lineage":self.lineage})).await;
                assert_eq!(reply["status"], "refused", "{reply}");
            }
            Outside::Root => {
                let (id, instance) = (self.id(), self.instance());
                let reply = self.editor.set_root(&self.base, instance, id).await;
                assert_eq!(reply.unwrap()["status"], "committed");
            }
            Outside::Name => {
                let instance = hex::encode(self.instance());
                let reply = self
                    .verb("name", json!({"name":"list","entity":instance}))
                    .await;
                assert_eq!(reply["status"], "committed", "{reply}");
            }
        }
    }

    fn instance(&self) -> [u8; 32] {
        let Some(Entity::Row(instance)) = self.app.entity() else {
            panic!("{:?}", self.app)
        };
        *instance
    }

    /// Describes the instance and calls `touch` on an engine session. A
    /// fenced space closes the session, which then receives no outcome.
    async fn touch(&mut self, session: &mut socket::Socket) {
        let space = space(&self.app).unwrap();
        let instance = self.instance();
        let describe = Describe {
            request_id: 1,
            space,
            instance,
        };
        send(session, describe.encode().unwrap()).await;
        let described = Described::decode(&receive(session).await).unwrap();
        let mut exports = described.exports.iter();
        let touch = exports.find(|e| e.name == "touch").unwrap();
        let id = self.id();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        let event = ClientMessage::Event(EventMessage {
            space: space.to_vec(),
            instance: instance.to_vec(),
            handler: touch.id,
            client_event_id: id.to_vec(),
            plan: Some(described.plan_hash.0),
            created_at_ms: now.unwrap().as_millis() as f64,
            arguments: vec![0; 4],
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        });
        send(session, event.encode().unwrap()).await;
        let reply = ServerMessage::decode(&receive(session).await);
        let Ok(ServerMessage::Frame(frame)) = &reply else {
            panic!("Expected an outcome: {reply:?}")
        };
        let [outcome] = &frame.outcomes[..] else {
            panic!("{frame:?}")
        };
        assert_eq!(outcome.client_event_id, id);
        assert!(
            matches!(outcome.kind, Outcome::Committed { .. }),
            "{outcome:?}"
        );
    }

    async fn items(&self) -> usize {
        let read = self
            .owner
            .handle()
            .read(&export(&self.app, "items"), Read::default())
            .await
            .unwrap();
        read["rows"].as_array().unwrap().len()
    }
}

#[tokio::test]
async fn an_engine_session_calls_an_export_after_another_session_saves_a_version() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut counter = Counter::new(&server, dir.path()).await;
    let (mut engine, _) = socket::open_engine(format!("ws://{}/ws", server.addr), 1).await;
    counter.commit(Outside::ChangedSave).await;
    counter.touch(&mut engine).await;
    assert_eq!(counter.items().await, 1);
    server.stop().await;
}

/// The commits that leave an open view's engine attached. Each call leaves the
/// image at the durable head, so each commit in turn is the only one the next
/// call must account for. The refused verb comes first, because one that
/// follows a row write closes the open view.
const OUTSIDE: [Outside; 4] = [
    Outside::RefusedVerb,
    Outside::Root,
    Outside::NewLineage,
    Outside::SourceOnlySave,
];

#[tokio::test]
async fn an_engine_session_calls_an_export_after_commits_outside_the_row_queue() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut counter = Counter::new(&server, dir.path()).await;
    let (mut engine, _) = socket::open_engine(format!("ws://{}/ws", server.addr), 1).await;
    let commits = OUTSIDE.into_iter().chain([Outside::Name]);
    for (index, commit) in commits.enumerate() {
        counter.commit(commit).await;
        counter.touch(&mut engine).await;
        assert_eq!(counter.items().await, index + 1, "{commit:?}");
    }
    server.stop().await;
}

#[tokio::test]
async fn an_open_view_receives_a_call_after_commits_outside_the_row_queue() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut counter = Counter::new(&server, dir.path()).await;
    let url = format!("ws://{}/ws", server.addr);
    let (mut engine, _) = socket::open_engine(url.clone(), 1).await;
    let lock: Json = serde_json::from_slice(&counter.lock).unwrap();
    let entry = lock["views"]["active"]["entry#List.[UI]"].as_u64().unwrap();
    let (tab, _) = socket::open_engine(url, 1).await;
    let instance = counter.instance().to_vec();
    let space = space(&counter.app).unwrap().to_vec();
    let (mut view, first) = socket::subscription(tab, space, instance, false, entry as u32).await;
    let mut core = Core::default();
    let first = ServerMessage::First(first).encode().unwrap();
    socket::paint(&mut core, &first);
    for (index, commit) in OUTSIDE.into_iter().enumerate() {
        counter.commit(commit).await;
        counter.touch(&mut engine).await;
        let text = format!("Items: {}", index + 1);
        let text: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        loop {
            let bytes = receive(&mut view).await;
            let message = ServerMessage::decode(&bytes);
            if !matches!(message, Ok(ServerMessage::Frame(_))) {
                panic!("{commit:?} ended the view: {message:?}")
            }
            let painted = socket::paint(&mut core, &bytes);
            if painted.windows(text.len()).any(|bytes| bytes == text) {
                break;
            }
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn restart_reopens_only_the_pinned_deployment() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let addr = server.addr;
    let mut client = server.connect(Journal(dir.path().join("journal")), 1).await;
    assert!(client.is_connected());
    let base = client.home_address().unwrap();
    server.stop().await;
    assert!(client.resolve(&base).await.is_err());
    assert!(!client.is_connected());
    assert!(matches!(
        client.reconnect().await,
        Err(ClientError::Unreachable(_))
    ));
    let other = Server::start(dir.path(), Some(addr), 98).await;
    assert!(
        client
            .reconnect()
            .await
            .unwrap_err()
            .to_string()
            .contains("identity mismatch")
    );
    assert!(!client.is_connected());
    other.stop().await;
    let server = Server::start(dir.path(), Some(addr), 99).await;
    client.reconnect().await.unwrap();
    assert!(client.is_connected());
    assert_eq!(
        client.create(true, None, [1; 32]).await.unwrap()["status"],
        "committed"
    );
    server.stop().await;
}

#[tokio::test]
async fn create_and_save_retries_reserve_ids_on_each_reopened_session() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let addr = server.addr;
    let mut client = server.connect(Journal(dir.path().join("journal")), 1).await;
    let home = client.home_address().unwrap();
    assert!(client.resolve(&home).await.is_err());
    server.stop().await;
    assert!(client.resolve(&home).await.is_err());

    let server = Server::start(dir.path(), Some(addr), 99).await;
    let created = client.create(false, None, [1; 32]).await.unwrap();
    assert_eq!(created["status"], "committed", "{created}");
    let base = parse_lenient(created["address"].as_str().unwrap(), None).unwrap();
    let instance = parse_lenient(created["space_instance"].as_str().unwrap(), None).unwrap();
    // In each fresh session the retry, resolve and describe consume IDs 1, 2 and 3.
    assert_eq!(
        client.describe_labeled(&instance).await.unwrap().request_id,
        3
    );
    server.stop().await;
    assert!(client.resolve(&base).await.is_err());

    let server = Server::start(dir.path(), Some(addr), 99).await;
    install(&mut client, &base, None, SOURCE).await;
    // D52 CALL-10 checks outcome (1) before reissuing the signed save (2),
    // then resolve (3) and describe (4).
    assert_eq!(
        client.describe_labeled(&instance).await.unwrap().request_id,
        4
    );
    server.stop().await;
}

#[tokio::test]
async fn stalled_discovery_obeys_the_connect_timeout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let config = ClientConfig {
        connect_timeout: Duration::from_millis(20),
        ..Default::default()
    };
    let result = Client::connect_with_config(
        &format!("ws://{}", listener.local_addr().unwrap()),
        credentials(1, 99),
        Journal(Default::default()),
        None,
        config,
    )
    .await;
    assert!(matches!(result, Err(ClientError::Timeout)));
}

#[tokio::test]
async fn upload_receipt_commits_and_fetches_exact_file_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut client = server.connect(Journal(dir.path().join("journal")), 1).await;
    let (app, _) = setup(&mut client).await;
    let space = space(&app).unwrap();
    let Some(Entity::Row(instance)) = app.entity() else {
        panic!()
    };
    let src = dir.path().join("data.bin");
    let dest = dir.path().join("download.bin");
    let data = (0..180_123).map(|n| n as u8).collect::<Vec<_>>();
    fs::write(&src, &data).unwrap();
    let receipt = client
        .upload_file(space, &src, "application/octet-stream")
        .await
        .unwrap();
    assert_eq!(receipt.hash, hex::encode(content_hash(&data)));
    assert_eq!(receipt.size, data.len() as u64);
    let reply = client
        .call(
            &export(&app, "attach"),
            json!({"file":receipt}),
            [5; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    let delivery = client
        .read_typed(&export(&app, "files"), Read::default())
        .await
        .unwrap();
    let view = delivery.changes.first_key_value().unwrap().0.0;
    let row = update(&delivery);
    let column = row.fields[0].field_id;
    client
        .fetch_to_file(space, *instance, view, row.id, column, &dest)
        .await
        .unwrap();
    assert_eq!(fs::read(&dest).unwrap(), data);
    // Reserve a unique bare name without changing the other tests' working directory.
    let relative = tempfile::NamedTempFile::new_in(".")
        .unwrap()
        .into_temp_path();
    let filename = Path::new(relative.file_name().unwrap());
    client
        .fetch_to_file(space, *instance, view, row.id, column, filename)
        .await
        .unwrap();
    assert_eq!(fs::read(filename).unwrap(), data);
    assert!(
        client
            .fetch_to_file(space, *instance, view, [0xff; 32], column, &dest)
            .await
            .unwrap_err()
            .is_not_found()
    );
    assert_eq!(fs::read(&dest).unwrap(), data);
    server.stop().await;
}

async fn create_home(server: &Server, dir: &Path, signer: u8) {
    let mut client = server
        .connect(Journal(dir.join(format!("home-{signer}"))), signer)
        .await;
    assert_eq!(
        client.create(true, None, [90; 32]).await.unwrap()["status"],
        "committed"
    );
}

fn delegated_writer() -> (Arc<Credentials>, commonfabric_core_store::space::Provenance) {
    use commonfabric_core_identity::{Delegation, Kind, Scope};
    use commonfabric_core_store::{events::PrincipalId, space::Provenance};

    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let link = |from, to, kind| {
        Delegation::issue(
            &key(from),
            key(to).did().clone(),
            Some(key(99).did().clone()),
            kind,
            Scope::ALL,
            now,
            Some(now + 120_000),
        )
        .unwrap()
    };
    let delegate = link(1, 2, Kind::ActsFor);
    let device = link(2, 3, Kind::Represents);
    let expected = Provenance {
        delegate: PrincipalId(key(2).did().digest()),
        delegation_ids: vec![delegate.id, device.id],
    };
    let mut auth = credentials(3, 99);
    Arc::get_mut(&mut auth).unwrap().chain = vec![delegate, device];
    (auth, expected)
}

#[tokio::test]
async fn a_branch_refuses_a_delegates_write_to_a_field_that_declares_authorship() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut owner = server.connect(Journal(dir.path().join("owner")), 1).await;
    let source = r#"
import { Default, PerSpace, handler, pattern, PatternState, type AuthoredForCurrentUser,
    type WriteAuthorizedBy } from "@commonfabric/pattern-language";
interface Item { title: AuthoredForCurrentUser<WriteAuthorizedBy<string, typeof append>> }
type State = { items: PerSpace<Default<Item[],[]>> };
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({
    add:append(s), items:s.items.map(i=>i.title)
}));
"#;
    let (app, _) = setup_source(&mut owner, source).await;
    let admin = |name: &str| at(&app, Entity::SpaceInstance, vec![name.into()]).unwrap();
    let fork = owner
        .call(
            &admin("branch"),
            json!({"position":hex::encode(2u64.to_le_bytes())}),
            [4; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    let id = fork["branch"].as_u64().unwrap_or_else(|| panic!("{fork}"));
    create_home(&server, dir.path(), 1).await;
    create_home(&server, dir.path(), 2).await;
    let mut writer = Client::connect(
        &format!("ws://{}", server.addr),
        delegated_writer().0,
        Journal(dir.path().join("branch")),
        Some(id),
    )
    .await
    .unwrap();
    for request in [5, 6] {
        let reply = writer
            .call(
                &export(&app, "add"),
                json!({"title":"delegated"}),
                [request; 32],
                &mut |_| Ok(false),
            )
            .await
            .unwrap();
        assert_eq!(reply["class"], "unsupported", "{reply}");
    }
    let mut principal = Client::connect(
        &format!("ws://{}", server.addr),
        credentials(1, 99),
        Journal(dir.path().join("principal")),
        Some(id),
    )
    .await
    .unwrap();
    let reply = principal
        .call(
            &export(&app, "add"),
            json!({"title":"direct"}),
            [7; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["class"], "unsupported", "{reply}");
    let items = export(&app, "items");
    let read = principal.read(&items, Read::default()).await.unwrap();
    assert_eq!(read["rows"], json!([]), "{read}");
    let reply = owner
        .call(
            &export(&app, "add"),
            json!({"title":"direct"}),
            [8; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    drop(principal);
    drop((writer, owner));
    server.stop().await;
}

#[tokio::test]
async fn branch_merge_records_the_original_delegate_and_chain_after_reopen() {
    use commonfabric_core_kernel::{IntegrityAtom, Label};
    use commonfabric_core_store::{binding::Store, labels::LabelStore, log::read_batch};

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut owner = server.connect(Journal(dir.path().join("owner")), 1).await;
    let (app, _) = setup_source(&mut owner, SOURCE).await;
    let admin = |name: &str| at(&app, Entity::SpaceInstance, vec![name.into()]).unwrap();
    let fork = owner
        .call(
            &admin("branch"),
            json!({"position":hex::encode(2u64.to_le_bytes())}),
            [4; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    let id = fork["branch"].as_u64().unwrap_or_else(|| panic!("{fork}"));
    create_home(&server, dir.path(), 1).await;
    create_home(&server, dir.path(), 2).await;
    let (auth, expected) = delegated_writer();
    let mut writer = Client::connect(
        &format!("ws://{}", server.addr),
        auth,
        Journal(dir.path().join("branch")),
        Some(id),
    )
    .await
    .unwrap();
    let reply = writer
        .call(
            &export(&app, "add"),
            json!({"title":"delegated"}),
            [5; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    let addr = server.addr;
    drop((writer, owner));
    server.stop().await;

    let server = Server::start(dir.path(), Some(addr), 99).await;
    let mut owner = server.connect(Journal(dir.path().join("merge")), 1).await;
    let merge = owner
        .call(
            &admin("merge"),
            json!({"branch":hex::encode(id.to_le_bytes())}),
            [6; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(merge["result"][0]["2"], "committed", "{merge}");
    server.stop().await;
    let path = commonfabric_core_server::directory::sharded_path(
        &dir.path().join("spaces/data"),
        space(&app).unwrap(),
    )
    .join("space.sqlite");
    let store = Store::open(&path).unwrap();
    let written = Label {
        integrity: vec![IntegrityAtom::AuthoredFor {
            principal: key(1).did().to_string(),
            delegate: key(2).did().to_string(),
        }],
        ..Label::default()
    };
    let labels = LabelStore::open(&store).unwrap();
    assert!(labels.find_class(&written.try_into().unwrap()).is_some());
    let ingress = store
        .read(|s| {
            let head = s.image_positions()?;
            let batch = read_batch(s, head.generation, head.batch - 1)?.unwrap();
            let [event] = batch.events.as_slice() else {
                panic!("Expected one replayed event")
            };
            assert!(event.outcome.applied());
            Ok(event.ingress)
        })
        .unwrap();
    assert_eq!(store.event_provenance(ingress).unwrap(), Some(expected));
}

#[tokio::test]
async fn detached_signature_counts_toward_the_event_byte_limit() {
    use commonfabric_core_store::sequencer::BatchLimits;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut client = server.connect(Journal(dir.path().join("journal")), 1).await;
    let (app, _) = setup(&mut client).await;
    let limit = BatchLimits::default().max_bytes;
    // Five UTF-16 strings leave room for framing but not the signature.
    let body = "a".repeat((limit - 1024) / 10);
    let reply = client
        .call(
            &export(&app, "append"),
            json!({"messages": vec![json!({"0":body}); 5]}),
            [5; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "rejected", "{reply}");
    assert_eq!(
        reply["detail"],
        json!({"Limit":{"limit":"event-bytes","value":limit}})
    );
    // A fresh journal lets the server decide whether the ID is still free.
    let mut client = server.connect(Journal(dir.path().join("retry")), 1).await;
    let retry = client
        .call(
            &export(&app, "append"),
            json!({"messages":[{"0":"small"}]}),
            [5; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(retry["status"], "committed", "{retry}");
    server.stop().await;
}

#[tokio::test]
async fn detached_signature_survives_branch_reopen_and_merge_with_one_body_blob() {
    use commonfabric_core_identity::{Delegation, Kind, Scope};
    use commonfabric_core_store::{
        binding::Store, events::PrincipalId, history::Branch, log::read_batch, signers,
    };

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut client = server.connect(Journal(dir.path().join("journal")), 1).await;
    let source = r#"
import { Default, PerSpace, Principal, handler, pattern, PatternState } from "@commonfabric/pattern-language";
interface Item { title: string; issuer: Principal; sessionKey: Principal }
type State = { items: PerSpace<Default<Item[],[]>>; count: PerSpace<Default<number,0>> };
const append = handler<{title:string},State>(({title},s,{issuer,sessionKey})=>{
    s.items.push({title,issuer,sessionKey});
});
const independent = handler<{},State>((_,s)=>{s.count += 1;});
export const List = pattern((s:PatternState<State>)=>({
    add:append(s), independent:independent(s), issuers:s.items.map(i=>i.issuer), keys:s.items.map(i=>i.sessionKey)
}));
"#;
    let (app, _) = setup_source(&mut client, source).await;
    let admin = |name: &str| at(&app, Entity::SpaceInstance, vec![name.into()]).unwrap();
    let grant = client
        .call(
            &admin("grant"),
            json!({"subject":hex::encode(key(2).did().digest()), "role":3}),
            [7; 32],
            &mut |_| Ok(true),
        )
        .await
        .unwrap();
    assert_eq!(grant["status"], "committed", "{grant}");
    let fork = client
        .call(
            &admin("branch"),
            json!({"position":hex::encode(2u64.to_le_bytes())}),
            [4; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    let id = fork["branch"].as_u64().unwrap_or_else(|| panic!("{fork}"));
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    create_home(&server, dir.path(), 1).await;
    let device = Delegation::issue(
        &key(1),
        key(3).did().clone(),
        Some(key(99).did().clone()),
        Kind::Represents,
        Scope::ALL,
        now,
        Some(now + 120_000),
    )
    .unwrap();
    let mut device_credentials = credentials(3, 99);
    Arc::get_mut(&mut device_credentials)
        .unwrap()
        .chain
        .push(device);
    let mut writer = Client::connect(
        &format!("ws://{}", server.addr),
        device_credentials,
        Journal(dir.path().join("branch")),
        Some(id),
    )
    .await
    .unwrap();
    for (verb, args, nonce) in [
        ("add", json!({"title":"needs the original signer"}), 8),
        ("independent", json!({}), 9),
    ] {
        let reply = writer
            .call(&export(&app, verb), args, [nonce; 32], &mut |_| Ok(false))
            .await
            .unwrap();
        assert_eq!(reply["status"], "committed", "{reply}");
    }
    let body = "mail".repeat(1 << 18);
    let reply = writer
        .call(
            &export(&app, "add"),
            json!({"title":body}),
            [5; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    let addr = server.addr;
    drop((writer, client));
    server.stop().await;

    let path = commonfabric_core_server::directory::sharded_path(
        &dir.path().join("spaces/data"),
        space(&app).unwrap(),
    )
    .join("space.sqlite");
    let original = {
        let store = Store::open(&path).unwrap();
        let branch = Branch::open(&store, PrincipalId(key(1).did().digest()), id).unwrap();
        let [_, _, event] = branch.events() else {
            panic!("Expected three branch events")
        };
        assert!(event.evidence.is_none());
        assert!(event.signature.as_ref().unwrap().signature().is_some());
        let signer = store
            .read(|s| signers::by_id(s, event.signer_id.unwrap()))
            .unwrap();
        assert_eq!(signer.as_ref(), Some(key(3).public_key()));
        event.clone()
    };
    for sequence in [1, 2] {
        remove_branch_proof(&path, id, sequence);
    }
    let assert_one_body = || {
        let db = rusqlite::Connection::open(&path).unwrap();
        let largest: usize = db
            .query_row(
                "SELECT max(size) FROM (
                    SELECT length(v) AS size FROM meta WHERE k LIKE 'branch/%' OR k LIKE 'step/%'
                    UNION ALL SELECT length(record) FROM batch_log
                )",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(largest < body.len(), "{largest}");
        let blobs: usize = db
            .query_row(
                "SELECT count(*) FROM blobs WHERE length(bytes) >= ?",
                [body.len()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(blobs, 1);
    };
    assert_one_body();
    let server = Server::start(dir.path(), Some(addr), 99).await;
    let mut client = server.connect(Journal(dir.path().join("merge")), 2).await;
    let merge = client
        .call(
            &admin("merge"),
            json!({"branch":hex::encode(id.to_le_bytes())}),
            [6; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(merge["status"], "committed", "{merge}");
    assert_eq!(merge["result"][0]["2"], "refused", "{merge}");
    assert_eq!(merge["result"][1]["2"], "committed", "{merge}");
    assert_eq!(merge["result"][2]["2"], "committed", "{merge}");
    for (field, expected) in [("issuers", 1), ("keys", 3)] {
        let delivery = client
            .read_typed(&export(&app, field), Read::default())
            .await
            .unwrap();
        assert_eq!(
            update(&delivery).fields[0].value,
            Some(TypedValue::Opaque(
                key(expected).did().as_str().as_bytes().to_vec()
            )),
            "{field}"
        );
    }
    server.stop().await;
    let store = Store::open(&path).unwrap();
    store
        .read(|s| {
            let head = s.image_positions()?;
            let batch = read_batch(s, head.generation, head.batch - 1)?.unwrap();
            let [event] = batch.events.as_slice() else {
                panic!("Expected one replayed event")
            };
            assert_eq!(event.target, original.target);
            assert!(event.outcome.applied());
            assert_eq!(event.signature, original.signature);
            assert_eq!(event.signer_id, original.signer_id);
            assert!(event.evidence.is_none());
            assert_eq!(event.arguments[0], original.arguments[0]);
            Ok(())
        })
        .unwrap();
    assert_one_body();
}

// Model branch records written without a detached session proof.
fn remove_branch_proof(path: &Path, id: u64, sequence: u64) {
    use commonfabric_core_store::{
        history::RecordedBranchEffect,
        log::{LoggedEvent, PriorRowChange},
    };
    #[derive(serde::Serialize, serde::Deserialize)]
    enum Entry {
        Event {
            event: LoggedEvent,
            changes: Vec<PriorRowChange>,
            effects: Vec<RecordedBranchEffect>,
            external: bool,
        },
    }
    let db = rusqlite::Connection::open(path).unwrap();
    let key = format!("branch/{id:016x}/{sequence:016x}");
    let bytes: Vec<u8> = db
        .query_row("SELECT v FROM meta WHERE k=?", [&key], |r| r.get(0))
        .unwrap();
    let mut entry: Entry = rmp_serde::from_slice(&bytes).unwrap();
    let Entry::Event { event, .. } = &mut entry;
    assert!(event.signer_id.take().is_some());
    assert!(event.signature.take().is_some());
    db.execute(
        "UPDATE meta SET v=? WHERE k=?",
        rusqlite::params![rmp_serde::to_vec(&entry).unwrap(), key],
    )
    .unwrap();
}

#[tokio::test]
async fn branch_merge_keeps_the_distinct_save_and_removal_signatures() {
    merge_save_and_removal(false).await;
}

#[tokio::test]
async fn branch_merge_keeps_the_save_and_removal_delegation() {
    merge_save_and_removal(true).await;
}

async fn merge_save_and_removal(delegated: bool) {
    use commonfabric_core_store::{
        binding::Store, events::PrincipalId, history::Branch, log::read_batch, signers,
    };
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut client = server.connect(Journal(dir.path().join("journal")), 1).await;
    let (app, lock) = setup(&mut client).await;
    let admin = |name: &str| at(&app, Entity::SpaceInstance, vec![name.into()]).unwrap();
    let fork = client
        .call(
            &admin("branch"),
            json!({"position":hex::encode(2u64.to_le_bytes())}),
            [8; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    let id = fork["branch"].as_u64().unwrap_or_else(|| panic!("{fork}"));
    let (auth, expected) = if delegated {
        create_home(&server, dir.path(), 1).await;
        create_home(&server, dir.path(), 2).await;
        let (auth, proof) = delegated_writer();
        (auth, Some(proof))
    } else {
        (credentials(1, 99), None)
    };
    let mut writer = Client::connect(
        &format!("ws://{}", server.addr),
        auth,
        Journal(dir.path().join("branch")),
        Some(id),
    )
    .await
    .unwrap();
    let base = Address::new(
        app.authority().clone(),
        app.space().map(str::to_owned),
        None,
        vec![],
    )
    .unwrap();
    install(&mut writer, &base, Some(lock), SOURCE).await;
    let Some(Entity::Row(instance)) = app.entity() else {
        panic!("Expected an instance")
    };
    let removal = writer
        .call(
            &admin("remove"),
            json!({"instance":hex::encode(instance)}),
            [9; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(removal["status"], "committed", "{removal}");
    let addr = server.addr;
    drop((writer, client));
    server.stop().await;
    let path = commonfabric_core_server::directory::sharded_path(
        &dir.path().join("spaces/data"),
        space(&app).unwrap(),
    )
    .join("space.sqlite");
    let auth_key = key(if delegated { 3 } else { 1 });
    let (original, removal) = {
        let store = Store::open(&path).unwrap();
        let branch = Branch::open(&store, PrincipalId(key(1).did().digest()), id).unwrap();
        let [save, remove] = branch.events() else {
            panic!("Expected a branch save and removal")
        };
        assert!(save.signature.as_ref().unwrap().signature().is_some());
        assert_eq!(
            store
                .read(|s| signers::by_id(s, save.signer_id.unwrap()))
                .unwrap()
                .as_ref(),
            Some(auth_key.public_key())
        );
        assert_eq!(remove.target, b"cf-space/remove");
        assert_eq!(remove.signer_id, save.signer_id);
        assert!(remove.signature.as_ref().unwrap().signature().is_some());
        assert_ne!(save.signature, remove.signature);
        (save.clone(), remove.clone())
    };
    let server = Server::start(dir.path(), Some(addr), 99).await;
    let mut client = server.connect(Journal(dir.path().join("merge")), 1).await;
    let merge = client
        .call(
            &admin("merge"),
            json!({"branch":hex::encode(id.to_le_bytes())}),
            [6; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(merge["status"], "committed", "{merge}");
    server.stop().await;
    let store = Store::open(&path).unwrap();
    let ingresses = store
        .read(|s| {
            let head = s.image_positions()?;
            let batch = read_batch(s, head.generation, head.batch - 1)?.unwrap();
            let [remove] = batch.events.as_slice() else {
                panic!("Expected a replayed removal")
            };
            assert!(remove.outcome.applied());
            assert_eq!(remove.signer_id, removal.signer_id);
            assert_eq!(remove.signature, removal.signature);
            let batch = read_batch(s, head.generation, head.batch - 2)?.unwrap();
            let [save] = batch.events.as_slice() else {
                panic!("Expected a replayed save")
            };
            assert!(save.outcome.applied());
            assert_eq!(save.plan_hash, original.plan_hash);
            assert_eq!(save.signer_id, original.signer_id);
            assert_eq!(save.signature, original.signature);
            Ok([save.ingress, remove.ingress])
        })
        .unwrap();
    for ingress in ingresses {
        assert_eq!(store.event_provenance(ingress).unwrap(), expected);
    }
}

/// Four outputs with the same items, each delivered in another form.
const LISTS: &str = r#"
import { Default, PerSpace, handler, pattern, PatternState } from "@commonfabric/pattern-language";
interface Item { title: string; at: number }
type State = { items: PerSpace<Default<Item[],[]>> };
const add = handler<Item,State>(({title,at},s)=>{s.items.push({title,at});});
export const Lists = pattern((s:PatternState<State>)=>({
    add:add(s),
    array:s.items.length ? s.items.map(i=>({title:i.title,at:i.at})) : [],
    items:s.items.map(i=>({title:i.title,at:i.at})),
    columns:s.items.filter(i=>i.at > 0),
    titles:s.items.map(i=>i.title),
}));
"#;

#[tokio::test]
async fn a_list_reads_the_same_in_each_form_of_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut client = server.connect(Journal(dir.path().join("journal")), 1).await;
    let (app, _) = setup_source(&mut client, LISTS).await;
    let lists = ["array", "items", "columns"].map(|name| export(&app, name));
    let record = |at: f64, title: &str| {
        let fields = [
            (0, TypedValue::Number(at)),
            (1, TypedValue::Text(title.into())),
        ];
        Some(TypedValue::Record(fields.into()))
    };
    let mut follows = Vec::new();
    for list in &lists {
        assert_eq!(client.read_list(list).await.unwrap(), [], "{list}");
        let mut follow = client.follow_list(list).await.unwrap();
        assert_eq!(follow.next().await.unwrap(), [], "{list}");
        follows.push(follow);
    }
    let mut expected = Vec::new();
    for (at, title) in [(1u8, "one"), (2, "two")] {
        let reply = client
            .call(
                &export(&app, "add"),
                json!({"title":title,"at":at}),
                [at + 10; 32],
                &mut |_| Ok(false),
            )
            .await
            .unwrap();
        assert_eq!(reply["status"], "committed", "{reply}");
        expected.push(record(at.into(), title));
        for (list, follow) in lists.iter().zip(&mut follows) {
            let next = timeout(Duration::from_secs(30), follow.next()).await;
            assert_eq!(next.unwrap().unwrap(), expected, "{list}");
        }
    }
    for list in &lists {
        assert_eq!(client.read_list(list).await.unwrap(), expected, "{list}");
    }
    let titles = client.read_list(&export(&app, "titles")).await.unwrap();
    assert_eq!(
        titles,
        ["one", "two"].map(|title| Some(TypedValue::Text(title.into())))
    );
    // The outputs have to differ in their form for this test to mean anything.
    let mut rows = Vec::new();
    for list in &lists {
        let delivery = client.read_typed(list, Read::default()).await.unwrap();
        let updates = delivery.changes.values().flatten();
        let updates = updates.filter(|edit| matches!(edit, TypedEdit::Update(_)));
        rows.push((updates.count(), update(&delivery).fields.len()));
    }
    assert_eq!(rows, [(1, 1), (2, 1), (2, 2)]);
}

#[tokio::test]
async fn only_a_writer_of_the_field_can_delete_its_row() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), None, 99).await;
    let mut owner = server.connect(Journal(dir.path().join("owner")), 1).await;
    let source = r#"
import { Default, handler, pattern, PatternState, type WriteAuthorizedBy } from "@commonfabric/pattern-language";
interface Note { title: WriteAuthorizedBy<string, typeof edit> }
type State = { notes: Default<Note[], []> };
const edit = handler<void, State>((_, s) => {
    const note = s.notes.at(0);
    if (note !== undefined) s.notes.remove(note);
    else s.notes.push({ title: "saved" });
});
const erase = handler<void, State>((_, s) => {
    const note = s.notes.at(0);
    if (note !== undefined) s.notes.remove(note);
});
export const List = pattern((s: PatternState<State>) => ({
    edit: edit(s), erase: erase(s), items: s.notes.map(n => n.title)
}));
"#;
    let (app, _) = setup_source(&mut owner, source).await;
    for (id, verb, status, count) in [
        (5, "edit", "committed", 1),
        (6, "erase", "refused", 1),
        (7, "edit", "committed", 0),
    ] {
        let response = owner
            .call(&export(&app, verb), json!({}), [id; 32], &mut |_| Ok(false))
            .await
            .unwrap();
        assert_eq!(response["status"], status, "{response}");
        let read = owner
            .read(&export(&app, "items"), Read::default())
            .await
            .unwrap();
        assert_eq!(read["rows"].as_array().unwrap().len(), count, "{read}");
    }
    drop(owner);
    server.stop().await;
}
