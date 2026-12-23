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
use commonfabric_core_ir::plan::{PlanHash, SinkClass, decode_executable};
use commonfabric_core_protocol::argument::{Argument, BlobRef, encode_arguments};
use commonfabric_core_server::{
    auth::Auth,
    directory::CreationPolicy,
    exec_core::Bootstrap,
    http::{PlanAssets, serve_directory},
    protocol::{ClientMessage, Outcome, ReasonClass, ServerMessage},
};
use commonfabric_core_store::{
    binding::{SourceFiles, SourcePlan, Store},
    events::PrincipalId,
    members::{Role, Subject},
    schema::{Value, projection::Edit},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value as Json, json};
use socket::{Socket, hex, key};
use std::net::SocketAddr;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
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

/// A pattern installed as the root of a space of the running server.
struct Page {
    addr: SocketAddr,
    space: u8,
    root: [u8; 32],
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
            inputs: bundle::singleton_inputs(&compiled.updated_lock),
            ..Default::default()
        },
    );
    let mut store = Store::open(installed::path(path, space)).unwrap();
    // Another space can read the root only with the lock of its pattern.
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), vec![])].into(),
        lock: compiled.updated_lock.to_json().unwrap().into_bytes(),
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &plan,
                entry: &files.entry,
                export: "default",
                debug: None,
            }],
            &files.record("compiler-1").unwrap(),
            Some(&files),
        )
        .unwrap();
    store
        .set_member(
            Subject::Principal(PrincipalId(installed::id(3))),
            Some(Role::Reader),
        )
        .unwrap();
    store.park().unwrap();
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
            Default::default(),
            async {
                let _ = done.await;
            },
        ));
        Self { page, stop, task }
    }
}

impl Page {
    /// Reads the installed root while no server holds the store.
    fn new(path: &std::path::Path, addr: SocketAddr, space: u8, compiled: &CompiledPlan) -> Self {
        let store = Store::open(installed::path(path, space)).unwrap();
        let administrative = *commonfabric_core_server::resolve::space_instance(&store)
            .unwrap()
            .as_bytes();
        let root = *store
            .reader()
            .unwrap()
            .read(|s| s.root_instance())
            .unwrap()
            .unwrap()
            .id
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
            root,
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
                        locations.push(json!({"space":hex(&installed::id(self.space)),"instance":hex(&self.root),"view":view.0,"row":hex(id.as_bytes()),"column":column,"path":path}));
                    }
                }
            }
        }
        locations
    }

    async fn connect(&self, signer: u8) -> (Socket, [u8; 32], Vec<u8>) {
        let (socket, token) = socket::open_engine(format!("ws://{}/ws", self.addr), signer).await;
        let (socket, first) = socket::subscription(
            socket,
            installed::id(self.space).to_vec(),
            self.root.to_vec(),
            false,
            self.view,
        )
        .await;
        (socket, token, first.rows)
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

    async fn invoke(&self, socket: &mut Socket, name: &str, file: Option<Argument>) -> Outcome {
        let mut event = socket::browser_event(
            socket,
            self.space,
            self.hash,
            &getrandom::u64().unwrap().to_le_bytes().repeat(2),
        );
        event.handler = commonfabric_core_ir::plan::HandlerId(self.verbs[name]);
        let id = event.id.clone();
        let ClientMessage::Event(mut message) =
            ClientMessage::decode(&commonfabric_core_abi::Core::encode_event(&event).unwrap())
                .unwrap()
        else {
            panic!()
        };
        message.plan = None;
        message.arguments = encode_arguments(&file.into_iter().map(|v| (0, v)).collect()).unwrap();
        socket
            .send(Message::Binary(
                ClientMessage::Event(message).encode().unwrap().into(),
            ))
            .await
            .unwrap();
        loop {
            let ServerMessage::Frame(frame) = socket::receive(socket).await else {
                panic!()
            };
            if let Some(item) = frame.outcomes.into_iter().find(|o| o.client_event_id == id) {
                if let Outcome::Refused { reason } = &item.kind {
                    assert_eq!(reason.class(), ReasonClass::Invalid, "{name}");
                }
                return item.kind;
            }
        }
    }

    /// Gives up the signer's own role in the space of this page.
    async fn leave(&self, socket: &mut Socket) {
        use commonfabric_core_exec::space_instance::SpaceVerb;
        let id = vec![11; 32];
        let leave = ClientMessage::Event(commonfabric_core_server::protocol::EventMessage {
            space: installed::id(self.space).to_vec(),
            instance: self.administrative.to_vec(),
            handler: SpaceVerb::Leave.id() as u32,
            created_at_ms: socket::browser_event(socket, self.space, self.hash, &id).created_at,
            client_event_id: id.clone(),
            plan: None,
            arguments: SpaceVerb::Leave.arguments(),
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
        });
        socket
            .send(Message::Binary(leave.encode().unwrap().into()))
            .await
            .unwrap();
        loop {
            let ServerMessage::Frame(frame) = socket::receive(socket).await else {
                panic!()
            };
            if let Some(item) = frame.outcomes.iter().find(|o| o.client_event_id == id) {
                assert!(matches!(item.kind, Outcome::Committed { .. }), "{item:?}");
                return;
            }
        }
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
async fn t_effect_20_upload_and_recheck_each_fetch() {
    let dir = tempfile::tempdir().unwrap();
    let site = Site::start(dir.path()).await;
    let (mut writer, token, _) = site.connect(2).await;
    let (reader, other, _) = site.connect(3).await;
    let data = b"picture";
    assert_eq!(site.post(other, "upload", data, "").await.0, 403);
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
export const Shelf=pattern((s:PatternState<State>)=>({add:add(s), shared:s.books.map(b=>({file:b.cover.picture})), [UI]:<p>Shelf</p>}));
"#;

/// A cover that takes its picture from another cover.
const COPIES: &str = r#"
import { type AdmitsSender, type BlobRef, type Default, handler, type InstanceRef, pattern, type PatternState, UI } from "@commonfabric/pattern-language";
type Cover={ picture?:BlobRef };
type State={ covers:Default<{cover:InstanceRef<Cover>}[],[]> };
const add=handler<AdmitsSender<{cover:InstanceRef<Cover>}>,State>(({cover},s)=>{s.covers.push({cover});});
export const Copies=pattern((s:PatternState<State>)=>({add:add(s), picture:s.covers.find(()=>true)?.cover.picture, shared:s.covers.map(c=>({file:c.cover.picture})), [UI]:<p>Copies</p>}));
"#;

/// Calls the page's `add` with the root of `other`, which the socket's session
/// must resolve first: it can name only an instance that the server showed it.
async fn add_link(page: &Page, socket: &mut Socket, other: &Page) {
    use commonfabric_core_protocol::resolve::{Resolve, Resolved, ResolvedMessage};
    let resolve = Resolve {
        request_id: 5,
        address: format!(
            "cf://{}/{}/cfrow1:{}",
            page.addr,
            key(other.space).did(),
            hex(&other.root)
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
    let instance = Argument::ExternalInstance {
        space: installed::id(other.space),
        instance: other.root,
    };
    let outcome = page.invoke(socket, "add", Some(instance)).await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
}

#[tokio::test]
async fn t_effect_20_a_file_can_come_through_a_third_space() {
    let dir = tempfile::tempdir().unwrap();
    let (cover, album) = (gesture::compile(COVER), gesture::compile(COPIES));
    seed(dir.path(), 8, &cover);
    seed(dir.path(), 9, &album);
    let mut site = Site::install(dir.path(), 60_000, &gesture::compile(BOOKS)).await;
    site.view = site.shared;
    let cover = Page::new(dir.path(), site.addr, 8, &cover);
    let album = Page::new(dir.path(), site.addr, 9, &album);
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
    let mut site = Site::install(dir.path(), 60_000, &gesture::compile(BOOKS)).await;
    site.view = site.shared;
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

    let (_stranger, stranger_token, rows) = site.connect(2).await;
    assert!(site.locations(&rows).is_empty());
    refused(&site, stranger_token, &locations[0]).await;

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

#[tokio::test]
async fn t_effect_20_a_files_label_keeps_its_page_and_bytes_from_other_readers() {
    let dir = tempfile::tempdir().unwrap();
    let (shelf, cover) = (gesture::compile(BOOKS), gesture::compile(COVER));
    seed(dir.path(), 8, &cover);
    let mut site = Site::install(dir.path(), 60_000, &shelf).await;
    site.view = site.shared;
    let page = Page::new(dir.path(), site.addr, 8, &cover);
    drop(add_picture(&page, 1, "choose").await);
    let (mut owner, ..) = site.connect(1).await;
    add_link(&site, &mut owner, &page).await;
    drop(owner);
    site.stop.send(()).unwrap();
    site.task.await.unwrap().unwrap();
    assert_eq!(restrict(dir.path(), 8, &[1, 2]), 1);

    let mut site = Site::install(dir.path(), 60_000, &shelf).await;
    site.view = site.shared;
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
        instance: page.root.to_vec(),
        view: page.view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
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
    let data = b"picture";
    let (status, _, body) = site.post(token, "upload", data, "").await;
    assert_eq!(status, 200);
    let reply: Json = serde_json::from_slice(&body).unwrap();
    let file = BlobRef {
        space: installed::id(site.space),
        hash: commonfabric_core_ir::bundle::content_hash(data),
        media_type: "image/png".into(),
        size: 7,
        upload: None,
    };
    let code = hex::decode(reply["receipt"].as_str().unwrap()).unwrap();
    let outcome = site
        .invoke(
            &mut writer,
            verb,
            Some(Argument::Blob(Box::new(file), code)),
        )
        .await;
    assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
    let mut metadata = reply;
    metadata.as_object_mut().unwrap().remove("receipt");
    (writer, metadata)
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
        edit.session_values.insert(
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
