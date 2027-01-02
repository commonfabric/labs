//! Receipt admission and field-addressed downloads on the signed directory.

#![cfg(not(target_arch = "wasm32"))]

#[path = "support/bundle.rs"]
mod bundle;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/gesture.rs"]
mod gesture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_compiler::CompiledPlan;
use commonfabric_core_exec::space_instance::{SpaceVerb, SpaceVerbId};
use commonfabric_core_fetch::{Error, Hold, Network, Reply};
use commonfabric_core_ir::plan::{PlanHash, SinkClass, decode_executable};
use commonfabric_core_kernel::{ExternalIngest, IntegrityAtom};
use commonfabric_core_protocol::argument::{Argument, BlobRef, encode_arguments};
use commonfabric_core_server::{
    auth::Auth,
    compile::{CompileConfig, CompileMode},
    directory::CreationPolicy,
    exec_core::Bootstrap,
    http::{PlanAssets, serve_directory},
    protocol::{
        ClientMessage, EventMessage, FirstMessage, FrameMessage, Outcome, ReasonClass,
        ServerMessage, Unsupported,
    },
};
use commonfabric_core_store::{
    binding::Store,
    events::PrincipalId,
    labels::LabelStore,
    members::{Role, Subject},
    schema::{Value, projection::Edit},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value as Json, json};
use socket::{Socket, hex, key};
use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{Notify, oneshot},
};
use tokio_tungstenite::tungstenite::Message;

const SOURCE: &str = r#"
import { BlobRef, Default, PerSpace, handler, pattern, PatternState, UI } from "@commonfabric/pattern-language";
interface Entry { file:BlobRef; name:string }
type State={ files:PerSpace<Default<Entry[],[]>>; shared:PerSpace<Default<{file:BlobRef}[],[]>> };
const add=handler<{file:BlobRef},State>(({file},s)=>{s.files.push({file,name:"picture"});});
const publish=handler<{file:BlobRef},State>(({file},s)=>{s.shared.push({file});});
const copy=handler<void,State>((_,s)=>{const first=s.files.at(0);if(first!==undefined){s.files.push({file:first.file,name:"copy"});}});
const remove=handler<void,State>((_,s)=>{const first=s.files.at(0);if(first!==undefined){s.files.remove(first);}});
export const Files=pattern((s:PatternState<State>)=>{
 const append=add(s);
 const share=publish(s);
 const duplicate=copy(s);
 const drop=remove(s);
 return {append, share, duplicate, drop, shared:s.shared.map(f=>({file:f.file})), [UI]:<div>{s.files.map(f=><img src={f.file} alt={f.name}/>)}</div>};
});
"#;

/// An instance in a space of the running server.
struct Page {
    addr: SocketAddr,
    space: u8,
    instance: [u8; 32],
    administrative: [u8; 32],
    shared: u32,
    view: u32,
    hash: PlanHash,
    verbs: std::collections::BTreeMap<String, u32>,
}

struct Site {
    page: Page,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
}

impl std::ops::Deref for Site {
    type Target = Page;

    fn deref(&self) -> &Page {
        &self.page
    }
}

impl std::ops::DerefMut for Site {
    fn deref_mut(&mut self) -> &mut Page {
        &mut self.page
    }
}

/// Installs `compiled` as the root of `space`, which principal 1 owns. A
/// space that exists keeps what it has.
fn seed(path: &std::path::Path, space: u8, compiled: &CompiledPlan) {
    if installed::path(path, space).exists() {
        return;
    }
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let write = |hash: &[u8; 32], bytes: &[u8]| {
        let file = path.join(format!("{}.plan", hex(hash)));
        std::fs::write(&file, bytes).unwrap();
        file
    };
    let libraries = compiled
        .links
        .iter()
        .map(|link| write(&link.plan_hash, &link.plan_bytes))
        .collect::<Vec<_>>();
    let root = write(&compiled.plan_hash, &compiled.plan_bytes);
    installed::seed(
        path,
        space,
        &plan,
        PlanAssets::with_libraries(&[root], &libraries).unwrap(),
        &[1, 2, 3],
        Bootstrap {
            inputs: gesture::stored_inputs(compiled, &plan),
            ..Default::default()
        },
    );
    let mut store = Store::open(installed::path(path, space)).unwrap();
    // Another space can read the root only with the lock of its pattern.
    install_source(&mut store, compiled, "");
    store
        .set_member(
            Subject::Principal(PrincipalId(installed::id(3))),
            Some(Role::Reader),
        )
        .unwrap();
    store.park().unwrap();
}

/// Stores the source and the lock of `compiled`. The server needs the lock to
/// resolve a call from one instance to another.
fn install_source(store: &mut Store, compiled: &CompiledPlan, source: &str) {
    use commonfabric_core_store::binding::{SourceFiles, SourcePlan};
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.as_bytes().to_vec())].into(),
        lock: compiled.updated_lock.to_json().unwrap().into_bytes(),
    };
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let plan = SourcePlan {
        plan: &plan,
        entry: &files.entry,
        export: "default",
        debug: None,
    };
    let record = files.record("test").unwrap();
    store
        .install_plans_with_source(&[plan], &record, Some(&files))
        .unwrap();
}

/// Adds an instance of `source` beside the root of `space`. Returns its
/// identifier.
fn add_instance(path: &std::path::Path, space: u8, source: &str) -> [u8; 32] {
    add_compiled(path, space, source, &gesture::compile(source))
}

fn add_compiled(
    path: &std::path::Path,
    space: u8,
    source: &str,
    compiled: &CompiledPlan,
) -> [u8; 32] {
    use commonfabric_core_exec::space_instance::{Session, SpaceInstance};
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let mut store = Store::open(installed::path(path, space)).unwrap();
    install_source(&mut store, compiled, source);
    let principal = PrincipalId(installed::id(1));
    let session = Session {
        principal,
        session_signing_key: principal.0,
        acts_for: false,
    };
    let mut core = SpaceInstance::open(store, false).unwrap();
    let instance = core
        .instantiate(session, plan.header.lineage, &Default::default(), false, 8)
        .unwrap();
    core.into_store().unwrap().park().unwrap();
    *instance.instance_id.as_bytes()
}

impl Site {
    async fn start(path: &std::path::Path) -> Self {
        Self::with_lifetime(path, 60_000).await
    }

    async fn with_lifetime(path: &std::path::Path, upload_lifetime_ms: u64) -> Self {
        Self::install(path, upload_lifetime_ms, &gesture::compile(SOURCE)).await
    }

    async fn with_policy(path: &std::path::Path, policy: CreationPolicy) -> Self {
        Self::install_with_policy(path, policy, &gesture::compile(SOURCE)).await
    }

    async fn install(
        path: &std::path::Path,
        upload_lifetime_ms: u64,
        compiled: &CompiledPlan,
    ) -> Self {
        Self::install_with_policy(
            path,
            CreationPolicy {
                max_file_bytes: 16,
                max_pending_file_bytes: 18,
                upload_lifetime_ms,
                file_retention_ms: 0,
                ..Default::default()
            },
            compiled,
        )
        .await
    }

    async fn install_with_policy(
        path: &std::path::Path,
        policy: CreationPolicy,
        compiled: &CompiledPlan,
    ) -> Self {
        seed(path, 7, compiled);
        let public = path.join("public");
        std::fs::create_dir_all(&public).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let page = Page::new(path, listener.local_addr().unwrap(), 7, compiled);
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            Auth::new(key(99), Default::default()).unwrap(),
            path.join("spaces"),
            policy,
            CompileConfig {
                mode: CompileMode::InProcess,
                ..Default::default()
            },
            async {
                let _ = done.await;
            },
        ));
        Self { page, stop, task }
    }
}

impl Site {
    /// Serves a [`BOOKS`] whose shared view shows the picture of its cover.
    async fn shelf(path: &std::path::Path) -> Self {
        Self::shelf_of(path, BOOKS).await
    }

    /// Serves an instance of `source` with its shared view.
    async fn shelf_of(path: &std::path::Path, source: &str) -> Self {
        let mut site = Self::install(path, 60_000, &gesture::compile(HOME)).await;
        site.page = Page::beside_root(path, site.addr, 7, source);
        site.view = site.shared;
        site
    }

    /// Stops the server and returns the page that it served.
    async fn stop(self) -> Page {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
        self.page
    }
}

impl Page {
    /// Reads the installed root while no server holds the store.
    fn new(path: &std::path::Path, addr: SocketAddr, space: u8, compiled: &CompiledPlan) -> Self {
        let store = Store::open(installed::path(path, space)).unwrap();
        let root = *store
            .reader()
            .unwrap()
            .read(|s| s.root_instance())
            .unwrap()
            .unwrap()
            .id
            .as_bytes();
        store.park().unwrap();
        Self::of(path, addr, space, root, compiled)
    }

    /// Adds an instance of `source` beside a root that has nothing to do with
    /// it. The view of a root cannot read another instance.
    fn beside_root(path: &std::path::Path, addr: SocketAddr, space: u8, source: &str) -> Self {
        seed(path, space, &gesture::compile(HOME));
        let compiled = gesture::compile(source);
        let instance = add_compiled(path, space, source, &compiled);
        Self::of(path, addr, space, instance, &compiled)
    }

    fn of(
        path: &std::path::Path,
        addr: SocketAddr,
        space: u8,
        instance: [u8; 32],
        compiled: &CompiledPlan,
    ) -> Self {
        let store = Store::open(installed::path(path, space)).unwrap();
        let administrative = *commonfabric_core_server::resolve::space_instance(&store)
            .unwrap()
            .as_bytes();
        store.park().unwrap();
        let views = &compiled.updated_lock.views.active;
        let verbs = decode_executable(&compiled.plan_bytes)
            .unwrap()
            .interface
            .verbs
            .iter()
            .map(|(k, v)| (String::from_utf16(&v.name.current.to_utf16()).unwrap(), k.0))
            .collect();
        Self {
            addr,
            space,
            instance,
            administrative,
            shared: views[&format!("{}.shared", compiled.root)],
            view: views[&format!("{}.[UI]", compiled.root)],
            hash: PlanHash(compiled.plan_hash),
            verbs,
        }
    }

    fn locations(&self, rows: &[u8]) -> Vec<Json> {
        self.file_locations(rows, false)
    }

    fn file_locations(&self, rows: &[u8], delta: bool) -> Vec<Json> {
        let changes = commonfabric_core_abi::decode_projection(rows, delta).unwrap();
        let mut locations = Vec::new();
        for ((view, _), edits) in changes {
            for edit in edits {
                if let Edit::Update { id, fields, .. } = edit {
                    for (column, field) in fields {
                        let path: Vec<u32> = match field.and_then(|f| f.value) {
                            Some(Value::Blob(_)) => vec![],
                            Some(Value::Record(map))
                                if matches!(map.get(&0), Some(Value::Blob(_))) =>
                            {
                                vec![0]
                            }
                            _ => continue,
                        };
                        locations.push(json!({"space":hex(&installed::id(self.space)),"instance":hex(&self.instance),"view":view.0,"row":hex(id.as_bytes()),"column":column,"path":path}));
                    }
                }
            }
        }
        locations
    }

    async fn connect(&self, signer: u8) -> (Socket, [u8; 32], Vec<u8>) {
        let (socket, token) = socket::open_engine(format!("ws://{}/ws", self.addr), signer).await;
        let (socket, first) = self.subscribe(socket).await;
        (socket, token, first.rows)
    }

    async fn subscribe(&self, socket: Socket) -> (Socket, FirstMessage) {
        socket::subscription(
            socket,
            installed::id(self.space).to_vec(),
            self.instance.to_vec(),
            false,
            self.view,
        )
        .await
    }

    /// Opens the page of principal 1 and waits until its browser shows that it has
    /// the picture that the home of principal 1 offers.
    async fn with_picture(&self) -> Socket {
        let text = "available".encode_utf16().flat_map(u16::to_le_bytes);
        let text = text.collect::<Vec<_>>();
        let shows = |render: Vec<u8>| render.windows(text.len()).any(|part| part == text);
        let (socket, _) = socket::open_engine(format!("ws://{}/ws", self.addr), 1).await;
        let (mut owner, first) = self.subscribe(socket).await;
        let mut browser = commonfabric_core_abi::Core::default();
        let first = ServerMessage::First(first).encode().unwrap();
        let mut shown = shows(socket::paint(&mut browser, &first));
        while !shown {
            let message = socket::receive(&mut owner).await;
            shown = shows(socket::paint(&mut browser, &message.encode().unwrap()));
        }
        owner
    }

    async fn post(
        &self,
        token: [u8; 32],
        path: &str,
        data: &[u8],
        range: &str,
    ) -> (u16, String, Vec<u8>) {
        let mut stream = TcpStream::connect(self.addr).await.unwrap();
        let headers = format!(
            "POST /api/{path} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\nAuthorization: Bearer {}\r\nX-CF-Space: {}\r\nContent-Type: image/png\r\n{range}Connection: close\r\n\r\n",
            self.addr,
            data.len(),
            hex(&token),
            hex(&installed::id(self.space))
        );
        stream.write_all(headers.as_bytes()).await.unwrap();
        stream.write_all(data).await.unwrap();
        let mut bytes = Vec::new();
        stream.read_to_end(&mut bytes).await.unwrap();
        let offset = bytes.windows(4).position(|v| v == b"\r\n\r\n").unwrap() + 4;
        (
            std::str::from_utf8(&bytes[9..12]).unwrap().parse().unwrap(),
            String::from_utf8(bytes[..offset].to_vec()).unwrap(),
            bytes[offset..].to_vec(),
        )
    }

    /// Uploads a picture and returns the file with the receipt of the server.
    async fn picture(&self, token: [u8; 32]) -> (BlobRef, Vec<u8>) {
        let data = b"picture";
        let (status, _, body) = self.post(token, "upload", data, "").await;
        assert_eq!(status, 200);
        let reply: Json = serde_json::from_slice(&body).unwrap();
        let file = BlobRef {
            space: installed::id(self.space),
            hash: commonfabric_core_ir::bundle::content_hash(data),
            media_type: "image/png".into(),
            size: 7,
            upload: None,
        };
        let code = hex::decode(reply["receipt"].as_str().unwrap()).unwrap();
        (file, code)
    }

    async fn invoke(&self, socket: &mut Socket, name: &str, file: Option<Argument>) -> Outcome {
        let outcome = self.send(socket, self.verbs[name], None, file).await;
        if let Outcome::Refused { reason } = &outcome {
            assert_eq!(reason.class(), ReasonClass::Invalid, "{name}");
        }
        outcome
    }

    /// Sends an exported verb, or the handler of a mounted control when `plan`
    /// names the plan that shows the control.
    async fn send(
        &self,
        socket: &mut Socket,
        handler: u32,
        plan: Option<[u8; 32]>,
        file: Option<Argument>,
    ) -> Outcome {
        let message = self.message(socket, handler, plan, file);
        let id = message.client_event_id.clone();
        let bytes = ClientMessage::Event(message).encode().unwrap();
        let frame = Self::deliver(socket, bytes, &id).await;
        let mut outcomes = frame.outcomes.into_iter();
        outcomes.find(|o| o.client_event_id == id).unwrap().kind
    }

    fn message(
        &self,
        socket: &Socket,
        handler: u32,
        plan: Option<[u8; 32]>,
        file: Option<Argument>,
    ) -> EventMessage {
        let mut event = socket::browser_event(
            socket,
            self.space,
            self.hash,
            &getrandom::u64().unwrap().to_le_bytes().repeat(2),
        );
        event.handler = commonfabric_core_ir::plan::HandlerId(handler);
        let ClientMessage::Event(mut message) =
            ClientMessage::decode(&commonfabric_core_abi::Core::encode_event(&event).unwrap())
                .unwrap()
        else {
            panic!()
        };
        message.plan = plan;
        message.arguments = encode_arguments(&file.into_iter().map(|v| (0, v)).collect()).unwrap();
        message
    }

    /// Sends an event and returns the frame that brings its outcome.
    async fn deliver(socket: &mut Socket, bytes: Vec<u8>, id: &[u8]) -> FrameMessage {
        socket.send(Message::Binary(bytes.into())).await.unwrap();
        loop {
            let Message::Binary(bytes) = socket.next().await.unwrap().unwrap() else {
                panic!("Expected binary reply")
            };
            let frame = match ServerMessage::decode(&bytes) {
                Ok(ServerMessage::Frame(frame)) => frame,
                // A reply about a branch has another form.
                _ => FrameMessage::decode_batch(&bytes).unwrap().0,
            };
            if frame.outcomes.iter().any(|o| o.client_event_id == id) {
                return frame;
            }
        }
    }

    /// Calls a verb of the space itself, which commits.
    async fn administer(
        &self,
        socket: &mut Socket,
        verb: SpaceVerbId,
        arguments: Vec<u8>,
    ) -> FrameMessage {
        let id = getrandom::u64().unwrap().to_le_bytes().repeat(4);
        let call = ClientMessage::Event(EventMessage {
            space: installed::id(self.space).to_vec(),
            instance: self.administrative.to_vec(),
            handler: verb as u32,
            created_at_ms: socket::browser_event(socket, self.space, self.hash, &id).created_at,
            client_event_id: id.clone(),
            plan: None,
            arguments,
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        });
        let frame = Self::deliver(socket, call.encode().unwrap(), &id).await;
        let mut outcomes = frame.outcomes.iter();
        let outcome = outcomes.find(|o| o.client_event_id == id).unwrap();
        assert!(
            matches!(outcome.kind, Outcome::Committed { .. }),
            "{outcome:?}"
        );
        frame
    }

    /// Gives up the signer's own role in the space of this page.
    async fn leave(&self, socket: &mut Socket) {
        let leave = SpaceVerb::Leave;
        self.administer(socket, leave.id(), leave.arguments()).await;
    }
}

#[tokio::test]
async fn t_effect_20_expired_upload_cannot_create_a_row() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::with_lifetime(dir.path(), 1).await;
    let (mut writer, token, _) = site.connect(2).await;
    let (status, _, body) = site.post(token, "upload", b"old", "").await;
    assert_eq!(status, 200);
    let reply: Json = serde_json::from_slice(&body).unwrap();
    let code = hex::decode(reply["receipt"].as_str().unwrap()).unwrap();
    let file = BlobRef {
        space: installed::id(7),
        hash: commonfabric_core_ir::bundle::content_hash(b"old"),
        size: 3,
        media_type: "image/png".into(),
        upload: None,
    };
    // Let the signed one-millisecond lifetime elapse before sending the event.
    tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    let outcome = site
        .invoke(
            &mut writer,
            "append",
            Some(Argument::Blob(Box::new(file), code)),
        )
        .await;
    assert!(matches!(outcome, Outcome::Refused { .. }));
    let (_reader, _, rows) = site.connect(3).await;
    assert!(site.locations(&rows).is_empty());
    drop(writer);
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
}

#[tokio::test]
async fn t_effect_20_a_reader_can_store_a_picture_in_their_draft_but_not_in_the_shared_list() {
    let dir = tempfile::tempdir().unwrap();
    let plan = gesture::compile(
        r#"
import { BlobRef, Default, PerSpace, PerUser, handler, pattern, PatternState, UI } from "@commonfabric/pattern-language";
type Photo={file:BlobRef};
type State={drafts:PerUser<Default<Photo[],[]>>; photos:PerSpace<Default<Photo[],[]>>};
const save=handler<Photo,State>(({file},s)=>{s.drafts.push({file});});
const publish=handler<Photo,State>(({file},s)=>{s.photos.push({file});});
export const Photos=pattern((s:PatternState<State>)=>{
  const draft=save(s);
  const share=publish(s);
  return {draft, share, shared:s.photos.map(f=>({file:f.file})),
    [UI]:<div>{s.drafts.map(f=><img src={f.file} alt="Draft"/>)}</div>};
});
"#,
    );
    let site = Site::install(dir.path(), 60_000, &plan).await;
    let (mut reader, token, rows) = site.connect(3).await;
    assert!(site.locations(&rows).is_empty());
    let bytes = b"picture";
    let (status, _, body) = site.post(token, "upload", bytes, "").await;
    assert_eq!(status, 200);
    let reply: Json = serde_json::from_slice(&body).unwrap();
    let code = hex::decode(reply["receipt"].as_str().unwrap()).unwrap();
    let argument = || {
        Some(Argument::Blob(
            Box::new(BlobRef {
                space: installed::id(7),
                hash: commonfabric_core_ir::bundle::content_hash(bytes),
                size: bytes.len() as u64,
                media_type: "image/png".into(),
                upload: None,
            }),
            code.clone(),
        ))
    };
    let denied = site
        .send(&mut reader, site.verbs["share"], None, argument())
        .await;
    assert!(
        matches!(&denied, Outcome::Refused {reason} if reason.class() == ReasonClass::Role(Role::Writer)),
        "{denied:?}"
    );
    let saved = site.invoke(&mut reader, "draft", argument()).await;
    assert!(matches!(saved, Outcome::Committed { .. }), "{saved:?}");
    let (again, fresh, rows) = site.connect(3).await;
    let at = site.locations(&rows)[0].to_string();
    assert_eq!(site.post(fresh, "fetch", at.as_bytes(), "").await.2, bytes);
    let (writer, other, rows) = site.connect(2).await;
    assert!(site.locations(&rows).is_empty());
    assert_eq!(site.post(other, "fetch", at.as_bytes(), "").await.0, 404);
    // The deployment allows 18 bytes for this person, including the seven held.
    assert_eq!(site.post(fresh, "upload", &[1; 12], "").await.0, 429);
    assert_eq!(site.post(fresh, "upload", &[1; 11], "").await.0, 200);
    assert_eq!(site.post(other, "upload", &[1; 12], "").await.0, 200);
    drop((reader, again, writer));
    site.stop().await;
}

#[tokio::test]
async fn t_effect_20_only_a_temporary_storage_failure_asks_the_uploader_to_retry() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::start(dir.path()).await;
    let (reader, token, _) = site.connect(3).await;
    assert_eq!(site.post(token, "upload", b"first", "").await.0, 200);
    let db =
        rusqlite::Connection::open(installed::path(dir.path(), 7).with_file_name("files.sqlite"))
            .unwrap();
    db.execute_batch(
        "CREATE TRIGGER disk_full BEFORE INSERT ON files
        BEGIN SELECT RAISE(ABORT, 'database or disk is full'); END;",
    )
    .unwrap();
    let (status, _, body) = site.post(token, "upload", b"next", "").await;
    assert_eq!(status, 500);
    assert!(body.is_empty());
    db.execute_batch("DROP TRIGGER disk_full; BEGIN EXCLUSIVE")
        .unwrap();
    let (status, headers, body) = site.post(token, "upload", b"next", "").await;
    assert_eq!(status, 503);
    assert!(headers.to_ascii_lowercase().contains("retry-after: 1"));
    assert!(body.is_empty());
    db.execute_batch("ROLLBACK").unwrap();
    assert_eq!(site.post(token, "upload", b"next", "").await.0, 200);
    drop((db, reader));
    site.stop().await;
}

#[tokio::test]
async fn t_effect_20_upload_and_recheck_each_fetch() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::start(dir.path()).await;
    let (mut writer, token, _) = site.connect(2).await;
    let (reader, _, _) = site.connect(3).await;
    let data = b"picture";
    let (outsider, absent) = socket::open_engine(format!("ws://{}/ws", site.addr), 4).await;
    assert_eq!(site.post(absent, "upload", data, "").await.0, 403);
    drop(outsider);
    assert_eq!(site.post(token, "upload", &[0; 17], "").await.0, 413);
    assert!(
        !installed::path(dir.path(), 7)
            .with_file_name("files.sqlite")
            .exists()
    );
    let (status, _, body) = site.post(token, "upload", data, "").await;
    assert_eq!(status, 200);
    let reply: Json = serde_json::from_slice(&body).unwrap();
    let file = BlobRef {
        space: installed::id(7),
        hash: commonfabric_core_ir::bundle::content_hash(data),
        size: data.len() as u64,
        media_type: "image/png".into(),
        upload: None,
    };
    let code = hex::decode(reply["receipt"].as_str().unwrap()).unwrap();
    let arg = |receipt| Some(Argument::Blob(Box::new(file.clone()), receipt));
    assert!(matches!(
        site.invoke(&mut writer, "append", arg(vec![])).await,
        Outcome::Refused { .. }
    ));
    let mut forged = code.clone();
    *forged.last_mut().unwrap() ^= 1;
    assert!(matches!(
        site.invoke(&mut writer, "append", arg(forged)).await,
        Outcome::Refused { .. }
    ));
    let (mut owner, owner_token, _) = site.connect(1).await;
    assert!(matches!(
        site.invoke(&mut owner, "append", arg(code.clone())).await,
        Outcome::Refused { .. }
    ));
    let mut foreign = file.clone();
    foreign.space = installed::id(8);
    assert!(matches!(
        site.invoke(
            &mut writer,
            "append",
            Some(Argument::Blob(Box::new(foreign), code.clone()))
        )
        .await,
        Outcome::Refused { .. }
    ));
    let outcome = site.invoke(&mut writer, "append", arg(code.clone())).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    let outcome = site.invoke(&mut writer, "duplicate", None).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    let (mut viewer, view_token, rows) = site.connect(3).await;
    let locations = site.locations(&rows);
    assert_eq!(locations.len(), 2);
    let location = locations[0].to_string();
    let (status, headers, body) = site
        .post(view_token, "fetch", location.as_bytes(), "")
        .await;
    assert_eq!(status, 200);
    assert_eq!(body, data);
    assert!(headers.contains("nosniff") && headers.contains("image/png"));
    let (status, headers, body) = site
        .post(
            owner_token,
            "fetch",
            location.as_bytes(),
            "Range: bytes=1-3\r\n",
        )
        .await;
    assert_eq!(status, 206);
    assert_eq!(body, b"ict");
    assert!(headers.contains("bytes 1-3/7"));
    assert_eq!(
        site.post(view_token, "fetch", hex(&file.hash).as_bytes(), "")
            .await
            .0,
        404
    );
    // Revoke this session's access without replacing the connection or its token.
    site.leave(&mut viewer).await;
    refused(&site, view_token, &locations[0]).await;
    for remaining in [1, 0] {
        assert!(matches!(
            site.invoke(&mut writer, "drop", None).await,
            Outcome::Committed { .. }
        ));
        if remaining == 1 {
            let mut visible = 0;
            for at in &locations {
                if site
                    .post(owner_token, "fetch", at.to_string().as_bytes(), "")
                    .await
                    .0
                    == 200
                {
                    visible += 1;
                }
            }
            assert_eq!(visible, 1);
        }
    }
    assert_eq!(
        site.post(owner_token, "fetch", location.as_bytes(), "")
            .await
            .0,
        404
    );
    assert!(matches!(
        site.invoke(&mut writer, "append", arg(code)).await,
        Outcome::Refused { .. }
    ));
    drop((viewer, reader, writer, owner));
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
    let directory = commonfabric_core_server::directory::Directory::open(
        &dir.path().join("spaces"),
        Default::default(),
    )
    .unwrap();
    directory.collect_files().unwrap();
    drop(directory);
    let bytes =
        rusqlite::Connection::open(installed::path(dir.path(), 7).with_file_name("files.sqlite"))
            .unwrap();
    assert_eq!(
        bytes
            .query_row("SELECT COUNT(*) FROM files", [], |r| r.get::<_, u64>(0))
            .unwrap(),
        0
    );
    let db = Store::open(installed::path(dir.path(), 7)).unwrap();
    assert!(
        db.file_unheld_since(&file.hash)
            .unwrap()
            .is_some_and(|v| v > 0)
    );
}

const COVER: &str = r#"
import { type BlobRef, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type State={ picture?:BlobRef };
const choose=handler<{file:BlobRef},State>(({file},s)=>{s.picture=file;});
const clear=handler<void,State>((_,s)=>{s.picture=undefined;});
export const Cover=pattern((s:PatternState<State>)=>({picture:s.picture, shared:s.picture, choose:choose(s), clear:clear(s), [UI]:<p>Cover</p>}));
"#;

const BOOKS: &str = r#"
import { type AdmitsSender, type BlobRef, type Default, handler, type InstanceRef, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type Cover={ picture?:BlobRef };
type State={ books:Default<{cover:InstanceRef<Cover>}[],[]> };
const add=handler<AdmitsSender<{cover:InstanceRef<Cover>}>,State>(({cover},s)=>{s.books.push({cover});});
export const Shelf=pattern((s:PatternState<State>)=>({add:add(s), shared:s.books.find(()=>true)?.cover.picture, [UI]:<p>Shelf</p>}));
"#;

/// A cover that takes its picture from another cover.
const COPIES: &str = r#"
import { type AdmitsSender, type BlobRef, type Default, handler, type InstanceRef, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type Cover={ picture?:BlobRef };
type State={ covers:Default<{cover:InstanceRef<Cover>}[],[]> };
const add=handler<AdmitsSender<{cover:InstanceRef<Cover>}>,State>(({cover},s)=>{s.covers.push({cover});});
export const Copies=pattern((s:PatternState<State>)=>({add:add(s), picture:s.covers.find(()=>true)?.cover.picture, shared:s.covers.find(()=>true)?.cover.picture, [UI]:<p>Copies</p>}));
"#;

const HOME: &str = r#"
import { type BlobRef, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type State={ picture?:BlobRef };
const choose=handler<{file:BlobRef},State>(({file},s)=>{s.picture=file;});
export const Home=pattern((s:PatternState<State>)=>({picture:s.picture, shared:s.picture, choose:choose(s), [UI]:<p>Home</p>}));
"#;

const ALBUM: &str = r#"
import { type BlobRef, type Default, handler, pattern, type PatternState, type PerSession, type PerUser, UI, type Wish } from "@commonfabric/pattern-language";
type Entry={ name:string; picture?:BlobRef; own?:PerUser<BlobRef> };
type State={ picture?:Wish<BlobRef,"home","picture">; entries:Default<Entry[],[]>; open?:PerSession<BlobRef> };
const write=handler<void,Pick<State,"entries">>((_,s)=>{s.entries.push({name:"written"});});
const row=handler<void,State>((_,s)=>{const file=s.picture;if(file!==undefined)s.entries.push({name:"row",picture:file});});
const user=handler<void,State>((_,s)=>{const file=s.picture;const first=s.entries.at(0);if(file!==undefined&&first!==undefined)first.own=file;});
const session=handler<void,State>((_,s)=>{const file=s.picture;if(file!==undefined)s.open=file;});
export const Album=pattern((s:PatternState<State>)=>({
 shared:s.entries.map(e=>e.name), available:s.picture!==undefined,
 write:write(s), row:row(s), user:user(s), session:session(s),
 [UI]:<div>
  <button onClick={write(s)}>Write</button><button onClick={row(s)}>Row</button>
  <button onClick={user(s)}>User</button><button onClick={session(s)}>Session</button>
  <p>{s.picture===undefined?"":"available"}{s.open===undefined?"":"open"}</p>
  {s.entries.map(e=><p>{e.name}{e.own===undefined?"":"own"}</p>)}
 </div>,
}));
"#;

#[tokio::test]
async fn t_effect_20_a_file_of_another_space_refuses_its_event_and_no_other() {
    let dir = tempfile::tempdir().unwrap();
    let home = gesture::compile(HOME);
    let album = gesture::compile(ALBUM);
    seed(dir.path(), 1, &home);
    let site = Site::install(dir.path(), 60_000, &album).await;
    let home = Page::new(dir.path(), site.addr, 1, &home);
    let (_picture, _) = add_picture(&home, 1, "choose").await;
    let handlers = &album.updated_lock.handlers.active;
    for mounted in [false, true] {
        let mut owner = site.with_picture().await;
        for name in ["write", "row", "user", "session", "write"] {
            // An exported verb cannot write a session's own value.
            if name == "session" && !mounted {
                continue;
            }
            let outcome = if mounted {
                let handler = handlers[&format!("entry#{name}")];
                site.send(&mut owner, handler, Some(site.hash.0), None)
                    .await
            } else {
                site.send(&mut owner, site.verbs[name], None, None).await
            };
            // A session's own value is never stored.
            if matches!(name, "write" | "session") {
                assert!(
                    matches!(outcome, Outcome::Committed { .. }),
                    "{name}, mounted: {mounted}: {outcome:?}"
                );
            } else {
                let Outcome::Refused { reason } = outcome else {
                    panic!("{name}, mounted: {mounted}: {outcome:?}")
                };
                assert_eq!(
                    reason.class(),
                    ReasonClass::Unsupported(Unsupported::File),
                    "{name}, mounted: {mounted}"
                );
            }
        }
    }
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
    let store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let rows = store
        .reader()
        .unwrap()
        .read(|s| {
            Ok(s.relations()
                .into_iter()
                .map(|relation| s.scan_relation(relation))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .count())
        })
        .unwrap();
    // The entries of the four writes.
    assert_eq!(rows, 4);
    let owned: i64 = rusqlite::Connection::open(store.path())
        .unwrap()
        .query_row("SELECT count(*) FROM owner_state", [], |r| r.get(0))
        .unwrap();
    assert_eq!(owned, 0);
}

/// Finds `instance` of `space` by its address. A session can name only an
/// instance that the server sent to it.
async fn resolve(page: &Page, socket: &mut Socket, space: u8, instance: &[u8; 32]) {
    use commonfabric_core_protocol::resolve::{Resolve, Resolved, ResolvedMessage};
    let resolve = Resolve {
        request_id: 5,
        address: format!(
            "cf://{}/{}/cfrow1:{}",
            page.addr,
            key(space).did(),
            hex(instance)
        ),
    };
    socket
        .send(Message::Binary(resolve.encode().unwrap().into()))
        .await
        .unwrap();
    let resolved = loop {
        let Message::Binary(reply) = socket.next().await.unwrap().unwrap() else {
            continue;
        };
        if let Some(message) = ResolvedMessage::decode(&reply) {
            break message.result;
        }
    };
    assert!(matches!(resolved, Resolved::Found { .. }), "{resolved:?}");
}

/// Calls the page's `add` with the root of `other`.
async fn add_link(page: &Page, socket: &mut Socket, other: &Page) {
    resolve(page, socket, other.space, &other.instance).await;
    let instance = Argument::ExternalInstance {
        space: installed::id(other.space),
        instance: other.instance,
    };
    let outcome = page.invoke(socket, "add", Some(instance)).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
}

#[tokio::test]
async fn t_effect_20_a_file_can_come_through_a_third_space() {
    let dir = tempfile::tempdir().unwrap();
    let cover = gesture::compile(COVER);
    seed(dir.path(), 8, &cover);
    let site = Site::shelf(dir.path()).await;
    let cover = Page::new(dir.path(), site.addr, 8, &cover);
    let album = Page::beside_root(dir.path(), site.addr, 9, COPIES);
    let (author, _) = add_picture(&cover, 1, "choose").await;
    let (mut editor, ..) = album.connect(1).await;
    add_link(&album, &mut editor, &cover).await;
    let (mut owner, ..) = site.connect(1).await;
    add_link(&site, &mut owner, &album).await;

    let (mut viewer, token, rows) = site.connect(3).await;
    let locations = site.locations(&rows);
    assert_eq!(locations.len(), 1);
    let at = locations[0].to_string();
    let (status, _, body) = site.post(token, "fetch", at.as_bytes(), "").await;
    assert_eq!((status, body.as_slice()), (200, b"picture".as_slice()));
    cover.leave(&mut viewer).await;
    refused(&site, token, &locations[0]).await;
    drop((author, editor, owner, viewer));
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
}

#[tokio::test]
async fn t_effect_20_a_file_of_another_space_needs_a_role_there() {
    let dir = tempfile::tempdir().unwrap();
    let cover = gesture::compile(COVER);
    seed(dir.path(), 8, &cover);
    let mut store = Store::open(installed::path(dir.path(), 8)).unwrap();
    store
        .set_member(Subject::Principal(PrincipalId(installed::id(2))), None)
        .unwrap();
    store.park().unwrap();
    let site = Site::shelf(dir.path()).await;
    let cover = Page::new(dir.path(), site.addr, 8, &cover);
    let (mut author, _) = add_picture(&cover, 1, "choose").await;

    let (mut owner, owner_token, _) = site.connect(1).await;
    add_link(&site, &mut owner, &cover).await;

    let (mut viewer, token, rows) = site.connect(3).await;
    let locations = site.locations(&rows);
    assert_eq!(locations.len(), 1);
    let at = locations[0].to_string();
    let requests = (0..16).map(|_| site.post(token, "fetch", at.as_bytes(), ""));
    for (status, _, body) in futures_util::future::join_all(requests).await {
        assert_eq!((status, body.as_slice()), (200, b"picture".as_slice()));
    }
    let range = "Range: bytes=1-3\r\n";
    let (status, _, body) = site.post(token, "fetch", at.as_bytes(), range).await;
    assert_eq!((status, body.as_slice()), (206, b"ict".as_slice()));

    denied(&site, 2, &locations[0]).await;

    cover.leave(&mut viewer).await;
    refused(&site, token, &locations[0]).await;

    let (_owner, second, rows) = site.connect(1).await;
    assert_eq!(site.locations(&rows), locations);
    assert_eq!(site.post(second, "fetch", at.as_bytes(), "").await.0, 200);
    let outcome = cover.invoke(&mut author, "clear", None).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    refused(&site, second, &locations[0]).await;
    refused(&site, owner_token, &locations[0]).await;
    drop((author, owner, viewer));
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
}

#[tokio::test]
async fn t_effect_20_a_list_shows_the_files_of_the_instances_that_have_one() {
    let dir = tempfile::tempdir().unwrap();
    let first = "s.books.find(()=>true)?.cover.picture";
    assert!(BOOKS.contains(first));
    let all = BOOKS.replace(first, "s.books.map(b=>({file:b.cover.picture}))");
    let cover = gesture::compile(COVER);
    for space in [8, 9] {
        seed(dir.path(), space, &cover);
    }
    let site = Site::shelf_of(dir.path(), &all).await;
    let empty = Page::new(dir.path(), site.addr, 9, &cover);
    let cover = Page::new(dir.path(), site.addr, 8, &cover);
    let (author, _) = add_picture(&cover, 1, "choose").await;
    let (mut owner, ..) = site.connect(1).await;
    for book in [&empty, &cover] {
        add_link(&site, &mut owner, book).await;
    }

    let (mut viewer, token, rows) = site.connect(3).await;
    let locations = site.locations(&rows);
    assert_eq!(locations.len(), 1, "{locations:?}");
    let at = locations[0].to_string();
    let (status, _, body) = site.post(token, "fetch", at.as_bytes(), "").await;
    assert_eq!((status, body.as_slice()), (200, b"picture".as_slice()));
    cover.leave(&mut viewer).await;
    refused(&site, token, &locations[0]).await;
    drop((author, owner, viewer));
    site.stop().await;
}

/// Places the picture of [`add_picture`] where the server has not put it, as the
/// page does for a view that it computes itself.
fn computed(page: &Page, file_space: u8) -> Json {
    json!({
        "space": hex(&installed::id(page.space)), "instance": hex(&page.instance),
        "view": page.view, "row": hex(&[111; 32]), "column": 0, "path": [],
        "file": {
            "space": hex(&installed::id(file_space)),
            "hash": hex(&commonfabric_core_ir::bundle::content_hash(b"picture")),
            "mediaType": "image/png",
        },
    })
}

/// Checks that the server sends the bytes of the picture at `at`.
async fn served(page: &Page, token: [u8; 32], at: &Json) {
    let request = at.to_string();
    let (status, _, body) = page.post(token, "fetch", request.as_bytes(), "").await;
    assert_eq!((status, body.as_slice()), (200, b"picture".as_slice()));
}

#[tokio::test]
async fn t_effect_59_a_page_names_the_file_in_a_view_that_it_computes() {
    let source = SOURCE
        .replace("Default, PerSpace,", "Default, PerSpace, PerUser,")
        .replace("type State={", "type State={ mine:PerUser<Default<Entry[],[]>>;")
        .replace(
            "const copy=",
            r#"const keep=handler<{file:BlobRef},State>(({file},s)=>{s.mine.push({file,name:"own"});});
const empty=handler<void,State>((_,s)=>{for(const own of s.mine)s.mine.remove(own);});
const copy="#,
        )
        .replace("return {append,", "return {keep:keep(s), append,")
        .replace(
            "<div>{",
            "<div><button onClick={duplicate}>Copy</button><button onClick={empty(s)}>Empty</button>{s.mine.map(f=><img src={f.file} alt={f.name}/>)}{",
        );
    let dir = tempfile::tempdir().unwrap();
    let site = Site::install(dir.path(), 60_000, &gesture::compile(&source)).await;
    let at = computed(&site, 7);
    let mut unnamed = at.clone();
    unnamed.as_object_mut().unwrap().remove("file");

    // The picture that one person keeps is no one else's.
    let (mut writer, _) = add_picture(&site, 2, "keep").await;
    let (_own, own_token, _) = site.connect(2).await;
    served(&site, own_token, &at).await;
    refused(&site, own_token, &unnamed).await;
    let (_before, token, _) = site.connect(3).await;
    refused(&site, token, &at).await;

    let (_shared, _) = add_picture(&site, 2, "append").await;
    let (mut reader, token, _) = site.connect(3).await;
    served(&site, token, &at).await;
    for (field, other) in [
        ("hash", hex(&[5; 32])),
        ("space", hex(&installed::id(8))),
        ("mediaType", "image/gif".into()),
    ] {
        let mut another = at.clone();
        another["file"][field] = json!(other);
        refused(&site, token, &another).await;
    }

    let outcome = site.invoke(&mut writer, "drop", None).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    refused(&site, token, &at).await;
    served(&site, own_token, &at).await;
    site.leave(&mut reader).await;
    refused(&site, token, &at).await;
    site.stop().await;
}

#[tokio::test]
async fn t_effect_59_a_page_names_the_file_of_an_instance_that_it_reads() {
    let source = BOOKS
        .replace(
            "export const Shelf=",
            "const clear=handler<void,State>((_,s)=>{for(const b of s.books)s.books.remove(b);});\nexport const Shelf=",
        )
        .replace(
            "<p>Shelf</p>",
            r#"<div><button onClick={clear(s)}>Clear</button>
 {s.books.map(b=>b.cover.picture!==undefined&&<img src={b.cover.picture} alt="Cover"/>)}</div>"#,
        );
    let dir = tempfile::tempdir().unwrap();
    let cover = gesture::compile(COVER);
    seed(dir.path(), 8, &cover);
    let mut site = Site::install(dir.path(), 60_000, &gesture::compile(HOME)).await;
    site.page = Page::beside_root(dir.path(), site.addr, 7, &source);
    let cover = Page::new(dir.path(), site.addr, 8, &cover);
    let (author, _) = add_picture(&cover, 1, "choose").await;
    let (mut owner, ..) = site.connect(1).await;
    add_link(&site, &mut owner, &cover).await;

    let (mut viewer, token, _) = site.connect(3).await;
    let at = computed(&site, 8);
    served(&site, token, &at).await;
    cover.leave(&mut viewer).await;
    refused(&site, token, &at).await;
    drop((author, owner, viewer));
    site.stop().await;
}

#[tokio::test]
async fn t_effect_20_two_spaces_show_each_others_files_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let cover = gesture::compile(COVER);
    seed(dir.path(), 8, &cover);
    let site = Site::shelf(dir.path()).await;
    let cover = Page::new(dir.path(), site.addr, 8, &cover);
    let home = Page::new(dir.path(), site.addr, 7, &gesture::compile(HOME));
    let mut other = Page::beside_root(dir.path(), site.addr, 8, BOOKS);
    other.view = other.shared;
    let mut open = Vec::new();
    let mut readers = Vec::new();
    for (page, picture) in [(&*site, &cover), (&other, &home)] {
        open.push(add_picture(picture, 1, "choose").await.0);
        let (mut owner, ..) = page.connect(1).await;
        add_link(page, &mut owner, picture).await;
        let (viewer, token, rows) = page.connect(3).await;
        let locations = page.locations(&rows);
        assert_eq!(locations.len(), 1);
        open.extend([owner, viewer]);
        readers.push((page, token, locations[0].to_string()));
    }
    // Each read starts with the space in which the other one ends.
    let requests = (0..16).map(|n| {
        let (page, token, at) = &readers[n % 2];
        page.post(*token, "fetch", at.as_bytes(), "")
    });
    for (status, _, body) in futures_util::future::join_all(requests).await {
        assert_eq!((status, body.as_slice()), (200, b"picture".as_slice()));
    }
    drop(open);
    site.stop().await;
}

/// Changes the stored references to files of `space` into references to files
/// of `other`. The store refuses such a write, so it takes the identity of
/// `other` while it makes this one.
fn move_file(path: &std::path::Path, space: u8, other: u8) {
    let open = |space| rusqlite::Connection::open(installed::path(path, space)).unwrap();
    let genesis = |space| -> Vec<u8> {
        open(space)
            .query_row("SELECT v FROM meta WHERE k='space_genesis'", [], |r| {
                r.get(0)
            })
            .unwrap()
    };
    let become_space = |genesis: &[u8]| {
        let changed = open(space)
            .execute("UPDATE meta SET v=? WHERE k='space_genesis'", [genesis])
            .unwrap();
        assert_eq!(changed, 1);
    };
    let own = genesis(space);
    become_space(&genesis(other));
    let mut store = Store::open(installed::path(path, space)).unwrap();
    let mut moved = 0;
    for relation in store.read(|s| Ok(s.relations())).unwrap() {
        for mut row in store.read(|s| s.scan_relation(relation)).unwrap() {
            let mut found = false;
            for value in row.fields.values_mut() {
                if let Value::Blob(file) = value {
                    file.space = installed::id(other);
                    found = true;
                }
            }
            if found {
                store.write(|w| w.upsert(relation, &row)).unwrap();
                moved += 1;
            }
        }
    }
    store.park().unwrap();
    become_space(&own);
    assert_eq!(moved, 1);
}

#[tokio::test]
async fn t_effect_20_a_reference_gives_no_right_to_a_file_of_another_space() {
    let dir = tempfile::tempdir().unwrap();
    let cover = gesture::compile(COVER);
    seed(dir.path(), 8, &cover);
    let mut store = Store::open(installed::path(dir.path(), 8)).unwrap();
    store
        .set_member(Subject::Principal(PrincipalId(installed::id(2))), None)
        .unwrap();
    store.park().unwrap();
    let site = Site::start(dir.path()).await;
    let cover = Page::new(dir.path(), site.addr, 8, &cover);
    drop(add_picture(&cover, 1, "choose").await);
    drop(add_picture(&site, 1, "append").await);
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
    move_file(dir.path(), 7, 8);

    let site = Site::start(dir.path()).await;
    for (signer, role) in [(1, true), (2, false), (3, true)] {
        let (_socket, token, rows) = site.connect(signer).await;
        let locations = site.locations(&rows);
        assert_eq!(locations.len(), 1);
        if role {
            let at = locations[0].to_string();
            let (status, _, body) = site.post(token, "fetch", at.as_bytes(), "").await;
            assert_eq!((status, body.as_slice()), (200, b"picture".as_slice()));
        } else {
            refused(&site, token, &locations[0]).await;
        }
    }
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
}

/// Keeps the files and the calls it receives.
const SHELF: &str = r#"
import { type BlobRef, type Default, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type State={ files:Default<{file:BlobRef}[],[]>; notes:Default<{text:string}[],[]> };
const keep=handler<{file:BlobRef},State>(({file},s)=>{s.files.push({file});});
const note=handler<void,State>((_,s)=>{s.notes.push({text:"called"});});
export const Shelf=pattern((s:PatternState<State>)=>({
 keep:keep(s), note:note(s), [UI]:<ul>{s.notes.map(row=><li>{row.text}</li>)}</ul>,
}));
"#;

/// Passes files and calls on to a [`SHELF`].
const RELAY: &str = r#"
import { type BlobRef, handler, type InstanceRef, pattern, type PatternState, UI, type Verb, type Wish } from "@commonfabric/pattern-language";
interface Shelf { keep:Verb<{file:BlobRef}>; note:Verb<void> }
type State={ picture?:Wish<BlobRef,"home","picture">; shelf?:InstanceRef<Shelf> };
const link=handler<{shelf:InstanceRef<Shelf>},State>(({shelf},s)=>{s.shelf=shelf;});
const give=handler<{file:BlobRef},State>(({file},s)=>{const shelf=s.shelf;if(shelf!==undefined)shelf.keep({file});});
const pass=handler<void,State>((_,s)=>{const file=s.picture;const shelf=s.shelf;if(file!==undefined&&shelf!==undefined)shelf.keep({file});});
const tell=handler<void,State>((_,s)=>{const shelf=s.shelf;if(shelf!==undefined)shelf.note();});
export const Relay=pattern((s:PatternState<State>)=>({
 shared:s.picture!==undefined, link:link(s), give:give(s), pass:pass(s), tell:tell(s),
 [UI]:<p>{s.picture===undefined?"":"available"}</p>,
}));
"#;

#[tokio::test]
async fn t_effect_20_a_call_to_another_instance_cannot_store_a_foreign_file() {
    let dir = tempfile::tempdir().unwrap();
    let home = gesture::compile(HOME);
    let relay = gesture::compile(RELAY);
    seed(dir.path(), 1, &home);
    seed(dir.path(), 7, &relay);
    let shelf = add_instance(dir.path(), 7, SHELF);
    let site = Site::install(dir.path(), 60_000, &relay).await;
    let home = Page::new(dir.path(), site.addr, 1, &home);
    let (_picture, _) = add_picture(&home, 1, "choose").await;
    let mut owner = site.with_picture().await;
    resolve(&site, &mut owner, 7, &shelf).await;
    let link = site.verbs["link"];
    let outcome = site
        .send(&mut owner, link, None, Some(Argument::Handle(shelf)))
        .await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    // The shelf stores a file of its own space.
    let (_own, _) = add_picture(&site, 1, "give").await;
    for name in ["tell", "pass", "tell"] {
        let outcome = site.send(&mut owner, site.verbs[name], None, None).await;
        match outcome {
            Outcome::Committed { .. } if name == "tell" => {}
            Outcome::Refused { reason } if name == "pass" => {
                assert_eq!(reason.class(), ReasonClass::Unsupported(Unsupported::File));
            }
            outcome => panic!("{name}: {outcome:?}"),
        }
    }
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
}

/// Passes files and calls on to the shelves that its space lists.
const SHELVES: &str = r#"
import { type BlobRef, type Default, handler, type InstanceRef, type Members, pattern, type PatternState, UI, type Verb, type Wish } from "@commonfabric/pattern-language";
type Kept={ files:Default<{file:BlobRef}[],[]>; notes:Default<{text:string}[],[]> };
const keep=handler<{file:BlobRef},Kept>(({file},s)=>{s.files.push({file});});
const note=handler<void,Kept>((_,s)=>{s.notes.push({text:"called"});});
export const Board=pattern((s:PatternState<Kept>)=>({
 title:"Shelf", keep:keep(s), note:note(s), [UI]:<ul>{s.notes.map(row=><li>{row.text}</li>)}</ul>,
}));
interface Shelf { title:string; keep:Verb<{file:BlobRef}>; note:Verb<void> }
const Adapter=pattern((s:PatternState<{item:InstanceRef<Shelf>}>)=>({[UI]:<div>{s.item}</div>}));
export const Gallery=pattern((_:PatternState<{}>)=>{const board=Board({});return {[UI]:<Adapter item={board}/>};});
type State={ picture?:Wish<BlobRef,"home","picture">; items:Members<Shelf>; cards:Default<{name:string}[],[]> };
const pass=handler<{item:InstanceRef<Shelf>},Pick<State,"picture">>(({item},s)=>{const file=s.picture;if(file!==undefined)item.keep({file});});
const tell=handler<{item:InstanceRef<Shelf>},{}>(({item})=>{item.note();});
export default pattern((s:PatternState<State>)=>{
 const passOn=pass(s);
 const tellOn=tell(s);
 return {[UI]:<div>
  <p>{s.picture===undefined?"":"available"}</p>
  {s.cards.map(card=><i>{card.name}</i>)}
  {s.items.map(item=><div>
   <button type="button" onClick={()=>passOn({item})}>Pass</button><button type="button" onClick={()=>tellOn({item})}>Tell</button>
  </div>)}
 </div>};
});
"#;

#[tokio::test]
async fn t_effect_20_a_button_cannot_pass_a_foreign_file_to_another_instance() {
    let dir = tempfile::tempdir().unwrap();
    let home = gesture::compile(HOME);
    seed(dir.path(), 1, &home);
    let mut home = Page::new(dir.path(), ([127, 0, 0, 1], 0).into(), 1, &home);
    let shelves = gesture::compile(SHELVES);
    let policy = CreationPolicy {
        max_file_bytes: 16,
        max_pending_file_bytes: 18,
        upload_lifetime_ms: 60_000,
        ..Default::default()
    };
    let mut app = gesture::Harness::members_in(dir, shelves, &[1], None, Some(policy), 0).await;
    home.addr = app.addr;
    let (_picture, _) = add_picture(&home, 1, "choose").await;
    app.shows(0, "available").await;
    // The same page and shelf accept a call that carries no file.
    for name in ["Tell", "Pass", "Tell"] {
        match app.fire(0, gesture::click(name)).await.outcome {
            Some(Outcome::Committed { .. }) if name == "Tell" => {}
            Some(Outcome::Refused { reason }) if name == "Pass" => {
                assert_eq!(reason.class(), ReasonClass::Unsupported(Unsupported::File));
            }
            outcome => panic!("{name}: {outcome:?}"),
        }
    }
    app.shutdown().await;
}

#[tokio::test]
async fn t_effect_20_a_files_label_keeps_its_page_and_bytes_from_other_readers() {
    let dir = tempfile::tempdir().unwrap();
    let cover = gesture::compile(COVER);
    seed(dir.path(), 8, &cover);
    let site = Site::shelf(dir.path()).await;
    let page = Page::new(dir.path(), site.addr, 8, &cover);
    drop(add_picture(&page, 1, "choose").await);
    let (mut owner, ..) = site.connect(1).await;
    add_link(&site, &mut owner, &page).await;
    drop(owner);
    let shelf = site.stop().await;
    assert_eq!(restrict(dir.path(), 8, &[1, 2]), 1);

    let mut site = Site::install(dir.path(), 60_000, &gesture::compile(HOME)).await;
    site.page = Page {
        addr: site.addr,
        ..shelf
    };
    let (_owner, token, rows) = site.connect(1).await;
    let locations = site.locations(&rows);
    assert_eq!(locations.len(), 1);
    let at = locations[0].to_string();
    assert_eq!(site.post(token, "fetch", at.as_bytes(), "").await.0, 200);
    denied(&site, 3, &locations[0]).await;
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
}

/// Lets only `readers` read the files of `space`. Returns how many it holds.
fn restrict(path: &std::path::Path, space: u8, readers: &[u8]) -> usize {
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_store::labels::LabelStore;
    let mut store = Store::open(installed::path(path, space)).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let mut files = Vec::new();
    for relation in store.read(|s| Ok(s.relations())).unwrap() {
        for row in store.read(|s| s.scan_relation(relation)).unwrap() {
            for (&field, value) in &row.fields {
                if let Value::Blob(file) = value {
                    let evidence = commonfabric_core_exec::runtime::file_evidence(file).unwrap();
                    let integrity = labels
                        .class_shape(row.field_labels[&field])
                        .unwrap()
                        .integrity()
                        .to_vec();
                    assert!(integrity.contains(&evidence), "{integrity:?}");
                    assert_eq!(
                        file.hash,
                        commonfabric_core_ir::bundle::content_hash(b"picture")
                    );
                    files.push((relation, row.clone(), field, integrity));
                }
            }
        }
    }
    let count = files.len();
    let (relation, mut row, field, _) = files[0].clone();
    let Value::Blob(file) = row.fields.get_mut(&field).unwrap() else {
        panic!()
    };
    file.space = installed::id(space + 1);
    assert!(store.write(|w| w.upsert(relation, &row)).is_err());
    labels
        .write(&mut store, |tx| {
            for (relation, mut row, field, integrity) in files {
                let class = tx.intern_class(Label {
                    confidentiality: vec![
                        readers
                            .iter()
                            .map(|&id| Atom::User(key(id).did().to_string()))
                            .collect(),
                    ],
                    integrity,
                })?;
                row.field_labels.insert(field, class);
                tx.upsert_row(relation, &row)?;
            }
            Ok(())
        })
        .unwrap();
    store.park().unwrap();
    count
}

/// Checks that the server refuses the signer the page and the file at `at`.
async fn denied(page: &Page, signer: u8, at: &Json) {
    use commonfabric_core_server::protocol::{SubscribeMessage, ViewWindow};
    let (mut socket, token) = socket::open_engine(format!("ws://{}/ws", page.addr), signer).await;
    let subscribe = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 1,
        request_id: 42,
        space: installed::id(page.space).to_vec(),
        instance: page.instance.to_vec(),
        view: page.view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    });
    socket
        .send(Message::Binary(subscribe.encode().unwrap().into()))
        .await
        .unwrap();
    let reply = socket::receive(&mut socket).await;
    assert!(matches!(reply, ServerMessage::Refusal(_)), "{reply:?}");
    refused(page, token, at).await;
}

async fn refused(site: &Page, token: [u8; 32], at: &Json) {
    let mut missing = at.clone();
    missing["row"] = json!(hex(&[222; 32]));
    let (status, _, body) = site
        .post(token, "fetch", at.to_string().as_bytes(), "")
        .await;
    let (absent, _, empty) = site
        .post(token, "fetch", missing.to_string().as_bytes(), "")
        .await;
    assert_eq!(status, 404);
    assert_eq!((status, body), (absent, empty));
}

async fn add_picture(site: &Page, signer: u8, verb: &str) -> (Socket, Json) {
    let (mut writer, token, _) = site.connect(signer).await;
    let (file, code) = site.picture(token).await;
    let metadata = json!({"hash":hex(&file.hash),"mediaType":file.media_type,"size":file.size});
    let outcome = site
        .invoke(
            &mut writer,
            verb,
            Some(Argument::Blob(Box::new(file), code)),
        )
        .await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    (writer, metadata)
}

/// The upload belongs to the space, so the merge accepts it as the branch did.
#[tokio::test]
async fn a_merge_keeps_a_file_that_was_added_on_a_branch() {
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_server::protocol::{Disposition, Shown, call};
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), 7, &gesture::compile(SOURCE));
    let read = commonfabric_core_store::binding::ParkedRead::open(installed::path(dir.path(), 7));
    let head = read.unwrap().head().batch;
    let site = Site::start(dir.path()).await;
    // A new branch ends the sessions that have a page of the space open, so this
    // person calls the verbs of the pattern without one.
    let url = format!("ws://{}/ws", site.addr);
    let kind = commonfabric_core_abi::session::ClientKind::Row;
    let (mut owner, token) = socket::open_kind(url, 1, kind).await;
    let bytes = |value: Vec<u8>| arguments(&[(1, call::Value::Bytes(value))].into()).unwrap();
    let at = bytes(head.to_le_bytes().to_vec());
    let fork = site.administer(&mut owner, SpaceVerbId::Branch, at).await;
    let Outcome::Receipt(receipt) = &fork.replies[0].kind else {
        panic!("{fork:?}")
    };
    let Disposition::Committed {
        result: Shown::Value(call::Value::Bytes(branch)),
        ..
    } = &receipt.disposition
    else {
        panic!("{receipt:?}")
    };

    let (picture, code) = site.picture(token).await;
    let picture = Some(Argument::Blob(Box::new(picture), code));
    let mut append = site.message(&owner, site.verbs["append"], None, picture);
    append.instance = site.instance.to_vec();
    let id = append.client_event_id.clone();
    let scope = u64::from_le_bytes(branch.as_slice().try_into().unwrap());
    let append = ClientMessage::Event(append).encode_scoped(Some(scope));
    let added = Page::deliver(&mut owner, append.unwrap(), &id).await;
    assert!(
        matches!(added.outcomes[0].kind, Outcome::Committed { .. }),
        "{added:?}"
    );
    let (_reader, _, rows) = site.connect(3).await;
    assert!(site.locations(&rows).is_empty());

    let merge = bytes(branch.clone());
    site.administer(&mut owner, SpaceVerbId::Merge, merge).await;
    let (_reader, token, rows) = site.connect(3).await;
    let [location] = &site.locations(&rows)[..] else {
        panic!("{rows:?}")
    };
    let location = location.to_string();
    let (status, _, data) = site.post(token, "fetch", location.as_bytes(), "").await;
    assert_eq!((status, &data[..]), (200, &b"picture"[..]));
    site.stop().await;
}

/// The event stages a label class for its upload. The new instance has a
/// policy that names a person, so its creation registers a class as well.
#[tokio::test]
async fn an_upload_and_a_created_instance_with_a_policy_commit_together() {
    let source = SOURCE
        .replace(
            "import { BlobRef,",
            "import { BlobRef, Confidential, InstanceRef,",
        )
        .replace(
            "type State={",
            r#"type Reader=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"READER"}];
type AlbumState={ title:string; pages:Default<{text:string}[],[]>; note:Confidential<Default<string,"">,Reader> };
export const Album=pattern((s:PatternState<AlbumState>)=>({title:s.title, [UI]:<p>{s.note}</p>}));
type Shown=InstanceRef<{title:string}>;
type State={ albums:Default<{album:Shown}[],[]>; "#,
        )
        .replace(
            "{s.files.push({file,name:\"picture\"});}",
            "{const album:Shown=Album({title:\"New\",pages:[{text:\"one\"}]});s.files.push({file,name:\"picture\"});s.albums.push({album});}",
        )
        .replace("READER", key(9).did().as_ref());
    let dir = tempfile::tempdir().unwrap();
    let compiled = gesture::compile(&source);
    let site = Site::install(dir.path(), 60_000, &compiled).await;
    let lock = &compiled.updated_lock;
    socket::save_pattern(site.addr, installed::id(7), lock, 1, &source).await;
    let (writer, _) = add_picture(&site, 2, "append").await;
    drop(writer);
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
}

async fn observe_upload(site: &mut Site) -> (Json, Vec<u8>) {
    site.view = site.shared;
    let (_writer, reply) = add_picture(site, 2, "share").await;
    let (_viewer, token, rows) = site.connect(2).await;
    let locations = site.locations(&rows);
    assert_eq!(locations.len(), 1);
    let (status, _, body) = site
        .post(token, "fetch", locations[0].to_string().as_bytes(), "")
        .await;
    assert_eq!(status, 200);
    (reply, body)
}

#[tokio::test]
async fn engine_client_uploads_and_fetches_through_the_same_plan() {
    let root = tempfile::tempdir().unwrap();
    let mut site = Site::start(root.path()).await;
    let (_, body) = observe_upload(&mut site).await;
    assert_eq!(body, b"picture");
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
}

#[tokio::test]
async fn read_only_engine_file_requires_a_delivered_column() {
    check_gallery(false).await;
}

#[tokio::test]
async fn engine_fetch_tracks_only_the_delivering_sessions_filter() {
    check_gallery(true).await;
}

async fn check_gallery(filtered: bool) {
    use commonfabric_core_exec::{Datum, Value as Input, client};
    use commonfabric_core_ir::plan::{FieldId, RelationId};
    use commonfabric_core_store::{binding::Row, schema::RelationKey};
    let root = tempfile::tempdir().unwrap();
    let source = r#"
import { BlobRef, Default, PerSpace, pattern, PatternState, UI } from "@commonfabric/pattern-language";
type State={ files:PerSpace<Default<{file:BlobRef}[],[]>> };
export const Files=pattern((s:PatternState<State>)=>({
 shared:s.files.map(f=>({file:f.file})), [UI]:<div>{s.files.map(f=><img src={f.file} alt="picture"/>)}</div>
}));
"#;
    let filtered_source = source
        .replace("Default, PerSpace", "Default, PerSession, PerSpace")
        .replace(
            "type State={",
            r#"type State={ filter:PerSession<Default<string,"">>;"#,
        )
        .replace(
            "{s.files.map(f=><img",
            r#"{s.filter}{s.files.filter(f=>s.filter==="show").map(f=><img"#,
        );
    let compiled = gesture::compile(if filtered { &filtered_source } else { source });
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let site = Site::install(root.path(), 60000, &compiled).await;
    let (writer, token, _) = site.connect(1).await;
    assert_eq!(site.post(token, "upload", b"picture", "").await.0, 200);
    drop(writer);
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
    let (&relation, fields) = compiled
        .updated_lock
        .fields
        .iter()
        .find(|(_, f)| f.active.contains_key("file"))
        .unwrap();
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: RelationId(relation),
    };
    let mut store = Store::open(installed::path(root.path(), 7)).unwrap();
    let file = Value::Blob(Box::new(BlobRef {
        space: installed::id(7),
        hash: commonfabric_core_ir::bundle::content_hash(b"picture"),
        size: 7,
        media_type: "image/png".into(),
        upload: None,
    }));
    let row = Row {
        id: [44; 32],
        partition: 0,
        owner: installed::id(1),
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 0,
        occurrence: Some(1u64.to_be_bytes().to_vec()),
        fields: [(fields.active["file"], file)].into(),
        field_labels: Default::default(),
        reference_labels: Default::default(),
        visibility: store
            .indexes(key)
            .unwrap()
            .into_iter()
            .map(|i| (i, 0))
            .collect(),
    };
    store.write(|w| w.upsert(key, &row)).unwrap();
    store.park().unwrap();
    let site = Site::install(root.path(), 60000, &compiled).await;
    let (mut reader, token, rows) = site.connect(3).await;
    let filter = async |socket: &mut Socket, value: &str, n: u8| {
        let mut edit = socket::browser_event(socket, 7, site.hash, &[n; 32]);
        edit.handler = client::views::REFRESH;
        edit.target = Some(client::Target::Refresh);
        edit.arguments.clear();
        let lock = &compiled.updated_lock;
        let relation = lock.relations.active["entry#Files/PerSession"];
        let partition = u32::from_le_bytes(installed::id(3)[..4].try_into().unwrap()).max(1);
        edit.session_values.fields.insert(
            (
                client::session_key(socket.instance, RelationId(relation), partition),
                FieldId(lock.fields[&relation].active["filter"]),
            ),
            Datum::new(
                Input::Text(value.into()),
                commonfabric_core_kernel::LabelDictionary::new().public(),
            ),
        );
        socket
            .send(Message::Binary(
                commonfabric_core_abi::Core::encode_event(&edit)
                    .unwrap()
                    .into(),
            ))
            .await
            .unwrap();
        let ServerMessage::Frame(frame) = socket::receive(socket).await else {
            panic!()
        };
        assert_eq!(frame.deltas.len(), 1, "{frame:?}");
        site.file_locations(&frame.deltas[0].delta, true)
    };
    let mut location = if filtered {
        assert!(site.locations(&rows).is_empty());
        filter(&mut reader, "show", 1).await.pop().unwrap()
    } else {
        site.locations(&rows).pop().unwrap()
    };
    let (status, _, data) = site
        .post(token, "fetch", location.to_string().as_bytes(), "")
        .await;
    assert_eq!(status, 200);
    assert_eq!(data, b"picture");
    if filtered {
        let (_other, other_token, _) = site.connect(3).await;
        refused(&site, other_token, &location).await;
        assert!(filter(&mut reader, "", 2).await.is_empty());
        refused(&site, token, &location).await;
    }
    location["column"] = json!(u32::MAX);
    assert_ne!(
        site.post(token, "fetch", location.to_string().as_bytes(), "")
            .await
            .0,
        200
    );
    drop(reader);
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
}

#[tokio::test]
async fn child_file_fetch_requires_a_delivered_and_current_window() {
    let compiled = gesture::compile(
        r#"
import { BlobRef, Default, PerSpace, handler, pattern, PatternState, UI } from "@commonfabric/pattern-language";
interface Entry { file: BlobRef }
type State = { files: PerSpace<Default<{file: BlobRef; visible: boolean}[], []>> };
const add = handler<Entry, State>(({file}, s) => { s.files.push({file, visible: true}); });
const toggle = handler<void, State>((_, s) => {
  const first = s.files.at(0);
  if (first !== undefined) first.visible = !first.visible;
});
const remove = handler<void, State>((_, s) => {
  const first = s.files.at(0);
  if (first !== undefined) s.files.remove(first);
});
const Preview = pattern((entry: PatternState<Entry>) => ({
  [UI]: <div>{entry.file.type.startsWith("image/") && <img src={entry.file} alt="Picture"/>}</div>
}));
const Panel = pattern((entry: PatternState<Entry>) => ({
  [UI]: <div><Preview file={entry.file}/></div>
}));
export const Files = pattern((s: PatternState<State>) => ({
  append: add(s), drop: remove(s), toggle: toggle(s), shared: s.files.map(f => ({size: f.file.size})),
  [UI]: <div>{s.files.map(f => <li>{f.visible && <Panel file={f.file}/>}</li>)}</div>
}));
"#,
    );
    let dir = tempfile::tempdir().unwrap();
    let mut site = Site::install(dir.path(), 60_000, &compiled).await;
    let (mut writer, _) = add_picture(&site, 2, "append").await;
    let (viewer, token, rows) = site.connect(3).await;
    let (view, column) = compiled
        .links
        .iter()
        .flat_map(|link| {
            decode_executable(&link.plan_bytes)
                .unwrap()
                .templates
                .into_values()
        })
        .find_map(|template| {
            let hole = template
                .holes
                .values()
                .find(|h| h.sink == SinkClass::BlobSource)?;
            Some((template.view.0, hole.field.0))
        })
        .unwrap();
    // The list supplies the occurrence key. The region supplies the
    // child's view and column, even through the intermediate panel.
    let [mut at] = site.locations(&rows).try_into().unwrap();
    at["view"] = json!(view);
    at["column"] = json!(column);
    let (status, _, bytes) = site
        .post(token, "fetch", at.to_string().as_bytes(), "")
        .await;
    assert_eq!(status, 200);
    assert_eq!(bytes, b"picture");

    let mut wrong = at.clone();
    wrong["row"] = json!(hex(&[0; 32]));
    refused(&site, token, &wrong).await;

    // The same member subscribed only to file sizes has no preview.
    site.view = site.shared;
    let (other, unsent, sizes) = site.connect(3).await;
    assert!(site.locations(&sizes).is_empty());
    refused(&site, unsent, &at).await;
    for visible in [false, true] {
        assert!(matches!(
            site.invoke(&mut writer, "toggle", None).await,
            Outcome::Committed { .. }
        ));
        if visible {
            assert_eq!(
                site.post(token, "fetch", at.to_string().as_bytes(), "")
                    .await
                    .2,
                b"picture"
            );
        } else {
            refused(&site, token, &at).await;
        }
    }
    assert!(matches!(
        site.invoke(&mut writer, "drop", None).await,
        Outcome::Committed { .. }
    ));
    refused(&site, token, &at).await;
    drop((writer, viewer, other));
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
}

#[tokio::test]
async fn t_label_40_copied_evidence_and_tighter_field_release() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::start(dir.path()).await;
    let data = b"picture";
    let (mut writer, _) = add_picture(&site, 1, "append").await;
    assert!(matches!(
        site.invoke(&mut writer, "duplicate", None).await,
        Outcome::Committed { .. }
    ));
    drop(writer);
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();

    let mut known = None;
    for readers in [&[1, 2][..], &[1]] {
        assert_eq!(restrict(dir.path(), 7, readers), 2);
        let site = Site::start(dir.path()).await;
        for signer in 1..=3 {
            if readers.contains(&signer) {
                let (_socket, token, rows) = site.connect(signer).await;
                let sent = site.locations(&rows);
                assert_eq!(sent.len(), 2);
                for at in sent {
                    assert_eq!(
                        site.post(token, "fetch", at.to_string().as_bytes(), "")
                            .await
                            .2,
                        data
                    );
                    known = Some(at);
                }
            } else {
                denied(&site, signer, known.as_ref().unwrap()).await;
            }
        }
        site.stop.send(()).unwrap();
        site.task.await.unwrap().unwrap();
    }
    let empty = tempfile::tempdir().unwrap();
    let mut baseline = Site::start(empty.path()).await;
    let expected = observe_upload(&mut baseline).await;
    baseline.stop.send(()).unwrap();
    baseline.task.await.unwrap().unwrap();
    let mut hidden = Site::start(dir.path()).await;
    assert_eq!(observe_upload(&mut hidden).await, expected);
    hidden.stop.send(()).unwrap();
    hidden.task.await.unwrap().unwrap();
}

#[tokio::test]
async fn upload_early_reject_with_large_body_returns_clean_status_without_reset() {
    let payload = vec![b'x'; 1024 * 1024];

    // Disabled uploads (`max_file_bytes: 0`, matching an unconfigured server) must
    // deliver 403 cleanly instead of resetting the TCP connection mid-upload.
    let disabled_dir = tempfile::tempdir().unwrap();
    let disabled = Site::with_policy(disabled_dir.path(), CreationPolicy::default()).await;
    let (writer, token, _) = disabled.connect(1).await;
    let (status, _, _) = disabled.post(token, "upload", &payload, "").await;
    assert_eq!(status, 403);
    drop(writer);
    disabled.stop.send(()).unwrap();
    disabled.task.await.unwrap().unwrap();

    // Oversized uploads (`payload.len() > max_file_bytes`) must deliver 413 cleanly
    // instead of resetting the TCP connection while the client streams the body.
    let limited_dir = tempfile::tempdir().unwrap();
    let limited = Site::start(limited_dir.path()).await;
    let (writer, token, _) = limited.connect(1).await;
    let (status, _, _) = limited.post(token, "upload", &payload, "").await;
    assert_eq!(status, 413);
    drop(writer);
    limited.stop.send(()).unwrap();
    limited.task.await.unwrap().unwrap();
}

const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\nloaf";

/// Outside hosts for a server under test. Every connection reaches one
/// listener on this machine, whatever address the server chose.
struct Outside {
    listener: SocketAddr,
    dialed: Mutex<Vec<SocketAddr>>,
    /// Signals that a lookup of `stalled.example` began, and that it ended.
    lookup: Arc<Notify>,
    /// Ends the lookup of `stalled.example`.
    answer: Arc<Notify>,
}

impl Network for Outside {
    fn resolve<'a>(&'a self, host: &'a str, port: u16, hold: Hold) -> Reply<'a, Vec<SocketAddr>> {
        if host == "stalled.example" {
            // Like a system's lookup, this goes on when its caller stops.
            let (lookup, answer) = (self.lookup.clone(), self.answer.clone());
            tokio::spawn(async move {
                lookup.notify_one();
                answer.notified().await;
                drop(hold);
                lookup.notify_one();
            });
            return Box::pin(std::future::pending());
        }
        let ip = match host {
            "pictures.example" => Ok([93, 184, 216, 34]),
            "pantry.example" => Ok([10, 0, 0, 7]),
            _ => Err(Error::Network),
        };
        Box::pin(async move { Ok(vec![SocketAddr::from((ip?, port))]) })
    }

    fn connect(&self, address: SocketAddr) -> Reply<'_, TcpStream> {
        self.dialed.lock().unwrap().push(address);
        Box::pin(async {
            TcpStream::connect(self.listener)
                .await
                .map_err(|_| Error::Network)
        })
    }
}

/// A site that can store pictures of `max_file_bytes` from `Outside`.
struct PictureSite {
    site: Site,
    outside: Arc<Outside>,
    /// Signals that the outside host has a request for `/slow`.
    waiting: Arc<Notify>,
    /// Lets the outside host answer `/slow`.
    release: Arc<Notify>,
}

impl PictureSite {
    async fn start(path: &std::path::Path, max_file_bytes: usize) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let outside = Arc::new(Outside {
            listener: listener.local_addr().unwrap(),
            dialed: Default::default(),
            lookup: Default::default(),
            answer: Default::default(),
        });
        let (waiting, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let (asked, answer) = (waiting.clone(), release.clone());
        tokio::spawn(async move {
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let (asked, answer) = (asked.clone(), answer.clone());
                tokio::spawn(async move {
                    let mut request = vec![];
                    while !request.ends_with(b"\r\n\r\n") {
                        request.push(stream.read_u8().await.unwrap());
                    }
                    let request = String::from_utf8(request).unwrap();
                    let redirect = |to| format!("302 Found\r\nLocation: {to}\r\n\r\n").into_bytes();
                    let ok =
                        |body: &[u8]| [b"200 OK\r\nContent-Type: image/png\r\n\r\n", body].concat();
                    let reply = match request.split(' ').nth(1).unwrap() {
                        "/loaf" => ok(PICTURE),
                        "/moved" => redirect("/loaf"),
                        "/pantry" => redirect("http://pantry.example/loaf"),
                        "/metadata" => redirect("http://169.254.169.254/loaf"),
                        "/large" => ok(&[PICTURE, b"and more"].concat()),
                        "/page" => ok(b"<p>loaf</p>"),
                        "/slow" => {
                            asked.notify_one();
                            answer.notified().await;
                            ok(PICTURE)
                        }
                        _ => b"404 Not Found\r\nContent-Type: image/png\r\n\r\n".to_vec(),
                    };
                    let reply = [b"HTTP/1.1 ", reply.as_slice()].concat();
                    // The server hangs up on a reply that it does not want.
                    let _ = stream.write_all(&reply).await;
                });
            }
        });
        let policy = CreationPolicy {
            max_file_bytes,
            max_pending_file_bytes: 1000,
            upload_lifetime_ms: 60_000,
            network: Some(outside.clone()),
            ..Default::default()
        };
        Self {
            site: Site::with_policy(path, policy).await,
            outside,
            waiting,
            release,
        }
    }

    /// Asks the server to add the picture at `address`.
    async fn add(&self, token: [u8; 32], address: &str) -> (u16, Vec<u8>) {
        let body = json!({ "address": address }).to_string();
        let path = "upload/address";
        let (status, _, reply) = self.site.post(token, path, body.as_bytes(), "").await;
        (status, reply)
    }

    /// The number of connections that the server made since the last call.
    fn dialed(&self) -> usize {
        std::mem::take(&mut *self.outside.dialed.lock().unwrap()).len()
    }

    async fn stop(self) {
        self.site.stop.send(()).unwrap();
        self.site.task.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn t_effect_20_a_picture_from_an_address_is_a_stored_file() {
    let dir = tempfile::tempdir().unwrap();
    let pictures = PictureSite::start(dir.path(), PICTURE.len()).await;
    let site = &pictures.site;
    let (mut writer, token, _) = site.connect(2).await;
    let (status, body) = pictures.add(token, "http://pictures.example/moved").await;
    assert_eq!((status, pictures.dialed()), (200, 2));
    let mut reply: Json = serde_json::from_slice(&body).unwrap();
    let code = hex::decode(reply["receipt"].take().as_str().unwrap()).unwrap();
    let hash = commonfabric_core_ir::bundle::content_hash(PICTURE);
    // The reply does not repeat the address or say where it led.
    assert_eq!(
        reply,
        json!({"hash": hex(&hash), "mediaType": "image/png", "size": PICTURE.len(), "receipt": null})
    );
    let file = BlobRef {
        space: installed::id(7),
        hash,
        size: PICTURE.len() as u64,
        media_type: "image/png".into(),
        upload: None,
    };
    let argument = Some(Argument::Blob(Box::new(file), code));
    let outcome = site.invoke(&mut writer, "append", argument).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    let (viewer, view_token, rows) = site.connect(3).await;
    let at = site.locations(&rows)[0].to_string();
    let (status, _, body) = site.post(view_token, "fetch", at.as_bytes(), "").await;
    assert_eq!((status, body.as_slice()), (200, PICTURE));
    drop((writer, viewer));
    pictures.stop().await;

    // The label says that the picture is from the web, and not from where.
    let store = Store::open(installed::path(dir.path(), 7)).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    let mut channels = Vec::new();
    for relation in store.read(|s| Ok(s.relations())).unwrap() {
        for row in store.read(|s| s.scan_relation(relation)).unwrap() {
            for (field, value) in &row.fields {
                if !matches!(value, Value::Blob(_)) {
                    continue;
                }
                let label = labels.class_shape(row.field_labels[field]).unwrap();
                assert!(!format!("{label:?}").contains("pictures.example"));
                for atom in label.integrity() {
                    if let IntegrityAtom::ExternalIngest(ingest) = atom {
                        let ExternalIngest::Channel {
                            channel,
                            value_digest,
                            ..
                        } = ingest
                        else {
                            panic!("{ingest:?}");
                        };
                        assert_eq!(*value_digest, hex(&hash));
                        channels.push(channel.clone());
                    }
                }
            }
        }
    }
    assert_eq!(channels, ["picture-address"]);
}

#[tokio::test]
async fn t_effect_20_an_address_that_yields_no_picture_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let pictures = PictureSite::start(dir.path(), PICTURE.len()).await;
    let (writer, token, _) = pictures.site.connect(2).await;
    for (address, status, dialed) in [
        // The server reaches no private address, at first or by a redirect.
        ("http://127.0.0.1/loaf", 422, 0),
        ("http://169.254.169.254/loaf", 422, 0),
        ("http://pantry.example/loaf", 422, 0),
        ("http://pictures.example/pantry", 422, 1),
        ("http://pictures.example/metadata", 422, 1),
        ("http://unknown.example/loaf", 422, 0),
        ("http://pictures.example/missing", 422, 1),
        ("file:///etc/passwd", 422, 0),
        ("loaf.png", 422, 0),
        ("http://pictures.example/large", 413, 1),
        ("http://pictures.example/page", 415, 1),
    ] {
        let (answer, body) = pictures.add(token, address).await;
        assert_eq!((answer, pictures.dialed()), (status, dialed), "{address}");
        assert!(body.is_empty(), "{address}");
    }
    for body in [
        "",
        "{}",
        r#"{"address":"http://pictures.example/loaf","follow":1}"#,
    ] {
        let (status, ..) = pictures
            .site
            .post(token, "upload/address", body.as_bytes(), "")
            .await;
        assert_eq!((status, pictures.dialed()), (400, 0), "{body}");
    }
    assert!(
        !installed::path(dir.path(), 7)
            .with_file_name("files.sqlite")
            .exists()
    );
    drop(writer);
    pictures.stop().await;
}

#[tokio::test]
async fn t_effect_20_a_reader_can_request_an_address_until_they_leave() {
    let dir = tempfile::tempdir().unwrap();
    let pictures = PictureSite::start(dir.path(), PICTURE.len()).await;
    let address = "http://pictures.example/loaf";
    let (mut reader, token, _) = pictures.site.connect(3).await;
    assert_eq!(pictures.add(token, address).await.0, 200);
    pictures.site.leave(&mut reader).await;
    assert_eq!(pictures.add(token, address).await.0, 403);
    assert_eq!(pictures.add([9; 32], address).await.0, 401);
    assert_eq!(pictures.dialed(), 1);
    drop(reader);
    pictures.stop().await;

    let dir = tempfile::tempdir().unwrap();
    let disabled = PictureSite::start(dir.path(), 0).await;
    let (writer, token, _) = disabled.site.connect(2).await;
    assert_eq!(disabled.add(token, address).await.0, 403);
    assert_eq!(disabled.dialed(), 0);
    drop(writer);
    disabled.stop().await;
}

#[tokio::test]
async fn t_effect_20_a_space_that_cannot_open_asks_for_its_address_again() {
    let dir = tempfile::tempdir().unwrap();
    seed(dir.path(), 8, &gesture::compile(SOURCE));
    let mut pictures = PictureSite::start(dir.path(), PICTURE.len()).await;
    let (writer, token, _) = pictures.site.connect(2).await;
    std::fs::write(installed::path(dir.path(), 8), b"damaged").unwrap();
    pictures.site.page.space = 8;
    let address = "http://pictures.example/loaf";
    assert_eq!(pictures.add(token, address).await.0, 503);
    assert_eq!(pictures.dialed(), 0);
    drop(writer);
    pictures.stop().await;
}

#[tokio::test]
async fn t_effect_20_one_download_at_a_time_for_each_person() {
    let dir = tempfile::tempdir().unwrap();
    let pictures = PictureSite::start(dir.path(), PICTURE.len()).await;
    let (writer, token, _) = pictures.site.connect(2).await;
    let (other, other_token, _) = pictures.site.connect(1).await;
    let mut slow = Box::pin(pictures.add(token, "http://pictures.example/slow"));
    tokio::select! {
        early = &mut slow => panic!("{early:?}"),
        () = pictures.waiting.notified() => {}
    }
    let address = "http://pictures.example/loaf";
    assert_eq!(pictures.add(token, address).await.0, 429);
    assert_eq!(pictures.add(other_token, address).await.0, 200);
    pictures.release.notify_one();
    assert_eq!(slow.await.0, 200);
    let again = pictures.add(token, address).await;
    assert_eq!(again.0, 200);
    drop((writer, other));
    pictures.stop().await;
}

#[tokio::test]
async fn t_effect_20_a_download_ends_with_its_session() {
    let dir = tempfile::tempdir().unwrap();
    let pictures = PictureSite::start(dir.path(), PICTURE.len()).await;
    let address = "http://pictures.example/loaf";

    let (writer, token, _) = pictures.site.connect(2).await;
    let mut slow = Box::pin(pictures.add(token, "http://pictures.example/slow"));
    tokio::select! {
        early = &mut slow => panic!("{early:?}"),
        () = pictures.waiting.notified() => {}
    }
    drop(writer);
    assert_eq!(slow.await.0, 401);

    // A lookup goes on after its session closed, and still counts.
    let (writer, token, _) = pictures.site.connect(2).await;
    let mut stalled = Box::pin(pictures.add(token, "http://stalled.example/loaf"));
    tokio::select! {
        early = &mut stalled => panic!("{early:?}"),
        () = pictures.outside.lookup.notified() => {}
    }
    drop(writer);
    assert_eq!(stalled.await.0, 401);
    let (writer, token, _) = pictures.site.connect(2).await;
    assert_eq!(pictures.add(token, address).await.0, 429);
    pictures.outside.answer.notify_one();
    pictures.outside.lookup.notified().await;
    assert_eq!(pictures.add(token, address).await.0, 200);
    drop(writer);
    pictures.stop().await;
}

#[tokio::test]
async fn t_effect_20_a_writer_who_leaves_during_a_download_stores_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let pictures = PictureSite::start(dir.path(), PICTURE.len()).await;
    let (mut writer, token, _) = pictures.site.connect(2).await;
    let mut slow = Box::pin(pictures.add(token, "http://pictures.example/slow"));
    tokio::select! {
        early = &mut slow => panic!("{early:?}"),
        () = pictures.waiting.notified() => {}
    }
    pictures.site.leave(&mut writer).await;
    pictures.release.notify_one();
    assert_eq!(slow.await.0, 403);
    assert!(
        !installed::path(dir.path(), 7)
            .with_file_name("files.sqlite")
            .exists()
    );
    drop(writer);
    pictures.stop().await;
}

#[tokio::test]
async fn a_file_named_for_a_reader_without_a_role_returns_the_bytes_of_a_missing_space() {
    let source = r#"
import {handler, pattern, UI, type BlobRef, type Confidential, type Default, type PatternState}
    from "@commonfabric/pattern-language";
type Eve = readonly [{type:"https://commonfabric.org/cfc/atom/User"; subject:"EVE"}];
type State = {files:Default<{file:Confidential<BlobRef,Eve>}[],[]>};
const append = handler<{file:BlobRef},State>(({file},s)=>{s.files.push({file});});
export const Page = pattern((s:PatternState<State>)=>({
    append:append(s), shared:s.files.length, [UI]:<div>{s.files.map(f=><img src={f.file} alt="picture"/>)}</div>
}));
"#
    .replace("EVE", key(2).did().as_ref());
    let dir = tempfile::tempdir().unwrap();
    let site = Site::install(dir.path(), 60_000, &gesture::compile(&source)).await;
    let (writer, _) = add_picture(&site, 2, "append").await;
    let (mut eve, token, rows) = site.connect(2).await;
    let mut locations = site.locations(&rows);
    assert_eq!(locations.len(), 1);
    let mut at = locations.pop().unwrap();
    let data = at.to_string();
    let (status, _, bytes) = site.post(token, "fetch", data.as_bytes(), "").await;
    assert_eq!((status, bytes.as_slice()), (200, b"picture".as_slice()));
    site.leave(&mut eve).await;
    let (status, _, bytes) = site.post(token, "fetch", data.as_bytes(), "").await;
    assert_eq!(status, 404);
    let missing = Page {
        space: 42,
        ..site.page
    };
    at["space"] = json!(hex(&installed::id(missing.space)));
    let (absent, _, empty) = missing
        .post(token, "fetch", at.to_string().as_bytes(), "")
        .await;
    assert_eq!((status, bytes), (absent, empty));
    drop((writer, eve));
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
}

/// A file belongs to this page. The profile beside it belongs to its reader.
#[tokio::test]
async fn a_page_that_reads_a_profile_shows_its_files() {
    let profile = r#"
import { Default, pattern, PatternState, UI } from "@commonfabric/pattern-language";
type State={ name:Default<string,"Ada"> };
export const Profile=pattern((s:PatternState<State>)=>({
 profile:{displayName:s.name}, shared:s.name, [UI]:<p>{s.name}</p>
}));
"#;
    let home = r#"
import { AdmitsSender, Default, handler, InstanceRef, pattern, PatternState, UI } from "@commonfabric/pattern-language";
interface Entry { target:InstanceRef<{profile:{displayName:string}}> }
type State={ profiles:Default<Entry[],[]> };
const add=handler<AdmitsSender<Entry>,State>(({target},s)=>{s.profiles.push({target});});
export const Home=pattern((s:PatternState<State>)=>({
 add:add(s), profile:s.profiles.at(0)?.target, shared:s.profiles.length, [UI]:<p>Home</p>
}));
"#;
    let gallery = r#"
import { BlobRef, Default, handler, InstanceRef, isUnavailable, pattern, PatternState, PerSession, PerUser, UI, Wish } from "@commonfabric/pattern-language";
interface ProfileView { profile:{displayName:string} }
interface Entry { file:BlobRef; kind:number }
type State={ profile?:Wish<InstanceRef<ProfileView>,"home","profile">; files:Default<Entry[],[]>; mine:PerUser<Default<Entry[],[]>>; user:PerUser<Default<number,1>>; session:PerSession<Default<number,1>> };
const add=handler<{file:BlobRef},State>(({file},s)=>{s.files.push({file,kind:1});});
const keep=handler<{file:BlobRef},State>(({file},s)=>{s.mine.push({file,kind:1});});
const remove=handler<void,State>((_,s)=>{const first=s.files.at(0);if(first!==undefined)s.files.remove(first);});
export const Files=pattern((s:PatternState<State>)=>{
 const known=s.profile===undefined||isUnavailable(s.profile.profile)?undefined:s.profile.profile;
 return {append:add(s), keep:keep(s), drop:remove(s), shared:s.files.length,
  [UI]:<div><h1>{known?.displayName??"nobody"}</h1>
  {s.files.filter(f=>f.kind===1).map(f=><audio controls src={f.file}/>)}
  {s.user!==0&&<section>{s.files.filter(f=>f.kind===1).map(f=><audio controls src={f.file}/>)}</section>}
  {s.session!==0&&<section>{s.files.filter(f=>f.kind===1).map(f=><audio controls src={f.file}/>)}</section>}
  {s.files.filter(f=>f.kind===s.user).map(f=><audio controls src={f.file}/>)}
  {s.files.filter(f=>f.kind===s.session).map(f=><audio controls src={f.file}/>)}
  {s.mine.map(f=><img src={f.file} alt="private"/>)}
  </div>};
});
"#;
    let dir = tempfile::tempdir().unwrap();
    let home = gesture::compile(home);
    let profile = gesture::compile(profile);
    seed(dir.path(), 1, &home);
    seed(dir.path(), 8, &profile);
    let site = Site::install(dir.path(), 60_000, &gesture::compile(gallery)).await;
    let home = Page::new(dir.path(), site.addr, 1, &home);
    let profile = Page::new(dir.path(), site.addr, 8, &profile);
    let (mut person, ..) = home.connect(1).await;
    add_link(&home, &mut person, &profile).await;
    // The private and shared locations name the same bytes. Access to one
    // gives no right to the other, even after the shared row is removed.
    let (mut writer, _) = add_picture(&site, 2, "keep").await;
    let (_owner, owner_token, rows) = site.connect(2).await;
    let [private]: [Json; 1] = site.locations(&rows).try_into().unwrap();
    let (status, _, body) = site
        .post(owner_token, "fetch", private.to_string().as_bytes(), "")
        .await;
    assert_eq!((status, body.as_slice()), (200, b"picture".as_slice()));
    let (_shared, _) = add_picture(&site, 2, "append").await;
    let mut readers = Vec::new();
    for (signer, name) in [(1, "Ada"), (3, "nobody")] {
        let (socket, token, rows) = site.connect(signer).await;
        let text = String::from_utf8_lossy(&rows).replace('\0', "");
        assert!(text.contains(name), "{signer}: {text}");
        let locations = site.locations(&rows);
        assert_eq!(locations.len(), 5, "{signer}: {locations:?}");
        refused(&site, token, &private).await;
        for at in &locations {
            let (status, _, body) = site
                .post(token, "fetch", at.to_string().as_bytes(), "")
                .await;
            assert_eq!(
                (status, body.as_slice()),
                (200, b"picture".as_slice()),
                "{signer}"
            );
        }
        readers.push((socket, token, locations));
    }
    let (mut departing, token, locations) = readers.pop().unwrap();
    site.leave(&mut departing).await;
    refused(&site, token, &locations[0]).await;
    let outcome = site.invoke(&mut writer, "drop", None).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    for (_socket, token, locations) in readers {
        for at in &locations {
            refused(&site, token, at).await;
        }
    }
    let (status, _, _) = site
        .post(owner_token, "fetch", private.to_string().as_bytes(), "")
        .await;
    assert_eq!(status, 200);
    site.stop().await;
}
