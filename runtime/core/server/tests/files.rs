//! Receipt admission and field-addressed downloads on the signed directory.

#![cfg(not(target_arch = "wasm32"))]

#[path = "support/bundle.rs"]
mod bundle;
#[allow(dead_code)]
#[path = "support/client_server.rs"]
mod client_server;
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

use commonfabric_core_client::{Address, Client, Entity, Journal, at, parse_lenient, space};
use commonfabric_core_compiler::CompiledPlan;
use commonfabric_core_ir::plan::{PlanHash, SinkClass, decode_executable};
use commonfabric_core_protocol::argument::{Argument, BlobRef, encode_arguments};
use commonfabric_core_server::{
    auth::Auth,
    compile::{CompileConfig, CompileMode},
    directory::{CreationPolicy, measurement::Spaces},
    exec_core::Bootstrap,
    http::{PlanAssets, serve_directory},
    protocol::{ClientMessage, Outcome, ReasonClass, ServerMessage},
};
use commonfabric_core_store::{
    binding::Store,
    events::PrincipalId,
    members::{Role, Subject},
    schema::{Value, projection::Edit},
};
use futures_util::SinkExt;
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

/// Names each file that `rows` delivered to a page of `instance`.
fn locations(space: [u8; 32], instance: [u8; 32], rows: &[u8], delta: bool) -> Vec<Json> {
    let changes = commonfabric_core_abi::decode_projection(rows, delta).unwrap();
    let mut locations = Vec::new();
    for ((view, _), edits) in changes {
        for edit in edits {
            if let Edit::Update { id, fields, .. } = edit {
                for (column, field) in fields {
                    let path: Vec<u32> = match field.and_then(|f| f.value) {
                        Some(Value::Blob(_)) => vec![],
                        Some(Value::Record(map)) if matches!(map.get(&0), Some(Value::Blob(_))) => {
                            vec![0]
                        }
                        _ => continue,
                    };
                    locations.push(json!({"space":hex(&space),"instance":hex(&instance),"view":view.0,"row":hex(id.as_bytes()),"column":column,"path":path}));
                }
            }
        }
    }
    locations
}

/// Sends one request with a session's token and returns the status, the
/// headers and the body.
async fn post(
    addr: SocketAddr,
    space: [u8; 32],
    token: [u8; 32],
    path: &str,
    data: &[u8],
    range: &str,
) -> (u16, String, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let headers = format!(
        "POST /api/{path} HTTP/1.1\r\nHost: {addr}\r\nContent-Length: {}\r\nAuthorization: Bearer {}\r\nX-CF-Space: {}\r\nContent-Type: image/png\r\n{range}Connection: close\r\n\r\n",
        data.len(),
        hex(&token),
        hex(&space)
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

struct Site {
    addr: SocketAddr,
    root: [u8; 32],
    administrative: [u8; 32],
    shared: u32,
    view: u32,
    hash: PlanHash,
    verbs: std::collections::BTreeMap<String, u32>,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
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
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let view = compiled.updated_lock.views.active[&format!("{}.[UI]", compiled.root)];
        let shared = compiled.updated_lock.views.active[&format!("{}.shared", compiled.root)];
        let verbs = plan
            .interface
            .verbs
            .iter()
            .map(|(k, v)| (String::from_utf16(&v.name.current.to_utf16()).unwrap(), k.0))
            .collect();
        let file = path.join("files.plan");
        std::fs::write(&file, &compiled.plan_bytes).unwrap();
        let libraries = compiled
            .links
            .iter()
            .map(|link| {
                let file = path.join(format!("{}.plan", hex(&link.plan_hash)));
                std::fs::write(&file, &link.plan_bytes).unwrap();
                file
            })
            .collect::<Vec<_>>();
        let assets = PlanAssets::with_libraries(&[file], &libraries).unwrap();
        if !installed::path(path, 7).exists() {
            installed::seed(
                path,
                7,
                &plan,
                assets,
                &[1, 2, 3],
                Bootstrap {
                    inputs: bundle::singleton_inputs(&compiled.updated_lock),
                    ..Default::default()
                },
            );
            let mut store = Store::open(installed::path(path, 7)).unwrap();
            store
                .set_member(
                    Subject::Principal(PrincipalId(installed::id(3))),
                    Some(Role::Reader),
                )
                .unwrap();
            store.park().unwrap();
        }
        let store = Store::open(installed::path(path, 7)).unwrap();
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
        let public = path.join("public");
        std::fs::create_dir_all(&public).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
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
        Self {
            addr,
            root,
            administrative,
            shared,
            view,
            hash: PlanHash(compiled.plan_hash),
            verbs,
            stop,
            task,
        }
    }

    fn locations(&self, rows: &[u8]) -> Vec<Json> {
        self.file_locations(rows, false)
    }

    fn file_locations(&self, rows: &[u8], delta: bool) -> Vec<Json> {
        locations(installed::id(7), self.root, rows, delta)
    }

    async fn connect(&self, signer: u8) -> (Socket, [u8; 32], Vec<u8>) {
        let (socket, token) = socket::open_engine(format!("ws://{}/ws", self.addr), signer).await;
        let (socket, first) = socket::subscription(
            socket,
            installed::id(7).to_vec(),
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
        post(self.addr, installed::id(7), token, path, data, range).await
    }

    async fn invoke(&self, socket: &mut Socket, name: &str, file: Option<Argument>) -> Outcome {
        let mut event = socket::browser_event(
            socket,
            7,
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
    use commonfabric_core_exec::space_instance::SpaceVerb;
    let leave = ClientMessage::Event(commonfabric_core_server::protocol::EventMessage {
        space: file.space.to_vec(),
        instance: site.administrative.to_vec(),
        handler: SpaceVerb::Leave.id() as u32,
        client_event_id: vec![11; 32],
        plan: None,
        created_at_ms: socket::browser_event(&viewer, 7, site.hash, &[11; 32]).created_at,
        arguments: SpaceVerb::Leave.arguments(),
        evidence: None,
        session_values: vec![],
        owning_row: None,
        dependencies: vec![],
    });
    viewer
        .send(Message::Binary(leave.encode().unwrap().into()))
        .await
        .unwrap();
    let ServerMessage::Frame(frame) = socket::receive(&mut viewer).await else {
        panic!()
    };
    assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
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

fn restrict(path: &std::path::Path, readers: &[u8]) {
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_store::labels::LabelStore;
    let mut store = Store::open(installed::path(path, 7)).unwrap();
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
    assert_eq!(files.len(), 2);
    let (relation, mut row, field, _) = files[0].clone();
    let Value::Blob(file) = row.fields.get_mut(&field).unwrap() else {
        panic!()
    };
    file.space = installed::id(8);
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
}

async fn refused(site: &Site, token: [u8; 32], at: &Json) {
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

async fn add_picture(site: &Site, signer: u8, verb: &str) -> (Socket, Json) {
    let (mut writer, token, _) = site.connect(signer).await;
    let data = b"picture";
    let (status, _, body) = site.post(token, "upload", data, "").await;
    assert_eq!(status, 200);
    let reply: Json = serde_json::from_slice(&body).unwrap();
    let file = BlobRef {
        space: installed::id(7),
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
        restrict(dir.path(), readers);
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
                let (mut socket, token) =
                    socket::open_engine(format!("ws://{}/ws", site.addr), signer).await;
                use commonfabric_core_server::protocol::{SubscribeMessage, ViewWindow};
                let subscribe = ClientMessage::Subscribe(SubscribeMessage {
                    sub_id: 1,
                    request_id: 42,
                    space: installed::id(7).to_vec(),
                    instance: site.root.to_vec(),
                    view: site.view,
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
                assert!(matches!(
                    socket::receive(&mut socket).await,
                    ServerMessage::Refusal(_)
                ));
                refused(&site, token, known.as_ref().unwrap()).await;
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

const PROFILE: &str = r#"
import { Default, handler, pattern, PatternState, PerSpace } from "@commonfabric/pattern-language";
type State={ name:PerSpace<Default<string,"">> };
const rename=handler<{name:string},State>(({name},s)=>{s.name=name;});
export const Profile=pattern((s:PatternState<State>)=>({
 rename:rename(s), profile:s.name===""?undefined:{displayName:s.name}
}));
"#;

const HOME: &str = r#"
import { Default, handler, InstanceRef, pattern, PatternState, PerSpace } from "@commonfabric/pattern-language";
interface ProfileView { profile?:{displayName:string} }
interface Entry { target:InstanceRef<ProfileView> }
type State={ profiles:PerSpace<Default<Entry[],[]>> };
const add=handler<Entry,State>(({target},s)=>{s.profiles.push({target});});
export const Home=pattern((s:PatternState<State>)=>({
 add:add(s), profile:s.profiles.at(0)?.target
}));
"#;

const GREETING: &str = r#"
import { BlobRef, Default, handler, InstanceRef, isUnavailable, pattern, PatternState, PerSpace, PerUser, UI, Wish } from "@commonfabric/pattern-language";
interface ProfileView { profile?:{displayName:string} }
interface Entry { file:BlobRef; name:string }
type State={ profile?:Wish<InstanceRef<ProfileView>,"home","profile">; files:PerSpace<Default<Entry[],[]>>; mine:PerUser<Default<Entry[],[]>> };
const add=handler<{file:BlobRef},State>(({file},s)=>{s.files.push({file,name:"picture"});});
const keep=handler<{file:BlobRef},State>(({file},s)=>{s.mine.push({file,name:"private"});});
const remove=handler<void,State>((_,s)=>{const first=s.files.at(0);if(first!==undefined){s.files.remove(first);}});
export const Files=pattern((s:PatternState<State>)=>{
 const known=s.profile===undefined||isUnavailable(s.profile.profile)?undefined:s.profile.profile;
 return {append:add(s), keep:keep(s), drop:remove(s),
  [UI]:<div><h1>{known?.displayName??"nobody"}</h1>{s.files.map(f=><img src={f.file} alt={f.name}/>)}{s.mine.map(f=><img src={f.file} alt={f.name}/>)}</div>};
});
"#;

/// Calls an exported verb of `app` and requires that it commits.
async fn call(client: &mut Client, app: &Address, verb: &str, arguments: Json) -> Json {
    let entity = app.entity().cloned().unwrap_or(Entity::SpaceInstance);
    let target = at(app, entity, vec![verb.into()]).unwrap();
    let id = getrandom::u64().unwrap().to_le_bytes().repeat(4);
    let reply = client
        .call(&target, arguments, id.try_into().unwrap(), &mut |_| {
            Ok(true)
        })
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    reply
}

/// Creates a space with an instance of `source` as its root. Returns the
/// instance and the source's lock.
async fn publish(
    client: &mut Client,
    home: bool,
    source: &str,
) -> (Address, commonfabric_core_compiler::PlanLock) {
    use commonfabric_core_client::{Condition, Save, SourceBundle};
    use commonfabric_core_compiler::PlanLock;
    let lineage = [42; 32];
    let id = || -> [u8; 32] {
        let id = getrandom::u64().unwrap().to_le_bytes().repeat(4);
        id.try_into().unwrap()
    };
    let created = client.create(home, Some(lineage), id()).await.unwrap();
    assert_eq!(created["status"], "committed", "{created}");
    let base = parse_lenient(created["address"].as_str().unwrap(), None).unwrap();
    let lock = PlanLock::new(hex(&lineage)).unwrap().to_json().unwrap();
    let saved = client
        .send_save(
            &base,
            Save {
                bundle: SourceBundle {
                    entry: "main.tsx".into(),
                    modules: [("main.tsx".into(), source.into())].into(),
                    lock: Some(lock.into_bytes()),
                },
                condition: Condition::First,
                check: false,
                update_lock: true,
                edits: vec![],
                event_id: id(),
            },
        )
        .await
        .unwrap();
    assert_eq!(saved["status"], "committed", "{saved}");
    let arguments = json!({"lineage":saved["lineage"],"bindings":{},"root":true});
    let made = call(client, &base, "instantiate", arguments).await;
    (
        parse_lenient(made["instance"].as_str().unwrap(), None).unwrap(),
        PlanLock::parse(saved["lock"].as_str().unwrap()).unwrap(),
    )
}

/// The address of the space that holds `app`.
fn space_of(app: &Address) -> Address {
    parse_lenient(
        &format!("cf://{}/{}", app.authority(), app.space().unwrap()),
        None,
    )
    .unwrap()
}

/// A board of files that greets its reader. Principal 1 has a home whose
/// profile is in a space of its own. Principals 2 and 3 have no home, and
/// principal 2 keeps a file that nobody else can read.
struct Greeting {
    server: client_server::Server,
    spaces: Spaces,
    person: Client,
    profile: Address,
    board: Client,
    app: Address,
    view: u32,
}

/// One open page, with the files that it was sent.
struct Page {
    socket: Socket,
    token: [u8; 32],
    text: String,
    files: Vec<Json>,
}

impl Greeting {
    async fn start(dir: &std::path::Path) -> Self {
        let directory = client_server::open(dir);
        let spaces = Spaces::of(&directory);
        let server = client_server::Server::serve(directory, dir, None, 99).await;
        let mut person = server.connect(Journal(dir.join("person")), 1).await;
        let (profile, _) = publish(&mut person, false, PROFILE).await;
        call(&mut person, &profile, "rename", json!({"name":"Ada"})).await;
        let public = json!({"subject":"","role":Role::Reader as u8});
        call(&mut person, &space_of(&profile), "grant", public).await;
        let (home, _) = publish(&mut person, true, HOME).await;
        let target = json!({"target":profile.to_string()});
        call(&mut person, &home, "add", target).await;
        let mut board = server.connect(Journal(dir.join("board")), 2).await;
        let (app, lock) = publish(&mut board, false, GREETING).await;
        for reader in [1, 3] {
            let grant = json!({"subject":hex(&installed::id(reader)),"role":Role::Reader as u8});
            call(&mut board, &space_of(&app), "grant", grant).await;
        }
        for (verb, data) in [("append", "picture"), ("keep", "private")] {
            let file = dir.join(data);
            std::fs::write(&file, data).unwrap();
            let receipt = board
                .upload_file(space(&app).unwrap(), &file, "image/png")
                .await
                .unwrap();
            call(&mut board, &app, verb, json!({"file":receipt})).await;
        }
        Self {
            server,
            spaces,
            person,
            profile,
            board,
            app,
            view: lock.views.active["entry#Files.[UI]"],
        }
    }

    /// Opens the page as a browser does.
    async fn open(&self, signer: u8) -> Page {
        let Some(Entity::Row(instance)) = self.app.entity() else {
            panic!()
        };
        let space = space(&self.app).unwrap();
        let url = format!("ws://{}/ws", self.server.addr);
        let (socket, token) = socket::open_engine(url, signer).await;
        let (socket, first) =
            socket::subscription(socket, space.to_vec(), instance.to_vec(), false, self.view).await;
        Page {
            socket,
            token,
            text: String::from_utf8_lossy(&first.rows).replace('\0', ""),
            files: locations(space, *instance, &first.rows, false),
        }
    }

    /// Returns the status, the body and `Retry-After` of a fetch.
    async fn fetch(&self, page: &Page, at: &Json) -> (u16, Vec<u8>, bool) {
        let body = at.to_string();
        let space = space(&self.app).unwrap();
        let (status, headers, bytes) = post(
            self.server.addr,
            space,
            page.token,
            "fetch",
            body.as_bytes(),
            "",
        )
        .await;
        let again = headers.to_ascii_lowercase().contains("retry-after: 1\r\n");
        (status, bytes, again)
    }
}

const REFUSED: (u16, Vec<u8>, bool) = (404, vec![], false);
const AGAIN: (u16, Vec<u8>, bool) = (503, vec![], true);

fn found(text: &str) -> (u16, Vec<u8>, bool) {
    (200, text.as_bytes().to_vec(), false)
}

#[tokio::test]
async fn a_page_that_reads_a_profile_shows_its_files() {
    let dir = tempfile::tempdir().unwrap();
    let mut greeting = Greeting::start(dir.path()).await;
    for (signer, name) in [(1, "Ada"), (3, "nobody")] {
        let page = greeting.open(signer).await;
        assert!(page.text.contains(name), "{signer}: {}", page.text);
        let [at] = page.files.as_slice() else {
            panic!("{signer}: {:?}", page.files)
        };
        assert_eq!(
            greeting.fetch(&page, at).await,
            found("picture"),
            "{signer}"
        );
    }
    let page = greeting.open(1).await;
    let at = &page.files[0];
    for name in ["Grace", "Edsger"] {
        let rename = json!({"name":name});
        call(&mut greeting.person, &greeting.profile, "rename", rename).await;
        assert_eq!(greeting.fetch(&page, at).await, found("picture"), "{name}");
    }
    call(&mut greeting.board, &greeting.app, "drop", json!({})).await;
    assert_eq!(greeting.fetch(&page, at).await, REFUSED);
}

#[tokio::test]
async fn a_reader_learns_nothing_of_a_file_that_the_page_did_not_send() {
    let dir = tempfile::tempdir().unwrap();
    let mut greeting = Greeting::start(dir.path()).await;
    let owner = greeting.open(2).await;
    let (person, other) = (greeting.open(1).await, greeting.open(3).await);
    let mut private = None;
    for at in &owner.files {
        let result = greeting.fetch(&owner, at).await;
        if result == found("private") {
            private = Some(at);
        } else {
            assert_eq!(result, found("picture"));
        }
    }
    let private = private.unwrap();
    let mut absent = private.clone();
    absent["row"] = "77".repeat(32).into();
    // A reader who was not sent the row is refused at once, also while the
    // page's own files have to wait for the profile.
    let held = greeting
        .spaces
        .hold(space(&greeting.profile).unwrap())
        .await;
    for page in [&person, &other] {
        for at in [private, &absent] {
            assert_eq!(greeting.fetch(page, at).await, REFUSED, "{at}");
        }
    }
    drop(held);
    for page in [&person, &other] {
        for at in [private, &absent] {
            assert_eq!(greeting.fetch(page, at).await, REFUSED, "{at}");
        }
    }
    let revoke = json!({"subject":hex(&installed::id(3))});
    let space = space_of(&greeting.app);
    call(&mut greeting.board, &space, "revoke", revoke).await;
    assert_eq!(greeting.fetch(&other, &other.files[0]).await, REFUSED);
    assert_eq!(
        greeting.fetch(&person, &person.files[0]).await,
        found("picture")
    );
}

#[tokio::test]
async fn a_file_waits_for_the_spaces_that_its_page_reads() {
    let dir = tempfile::tempdir().unwrap();
    let mut greeting = Greeting::start(dir.path()).await;
    let (page, other) = (greeting.open(1).await, greeting.open(3).await);
    let at = &page.files[0];
    let profile = space(&greeting.profile).unwrap();

    let held = greeting.spaces.hold(profile).await;
    // Only a page that reads the profile waits for it.
    assert_eq!(greeting.fetch(&other, at).await, found("picture"));
    assert_eq!(greeting.fetch(&page, at).await, AGAIN);
    drop(held);
    assert_eq!(greeting.fetch(&page, at).await, found("picture"));

    // The refusal of `other` follows the first turn of the waiting request.
    let held = greeting.spaces.hold(profile).await;
    let mut absent = at.clone();
    absent["row"] = "77".repeat(32).into();
    let release = async {
        assert_eq!(greeting.fetch(&other, &absent).await, REFUSED);
        drop(held);
    };
    let (result, ()) = tokio::join!(greeting.fetch(&page, at), release);
    assert_eq!(result, found("picture"));

    // A reader who lost access is refused at once, as for an absent file.
    let held = greeting.spaces.hold(profile).await;
    let reader = json!({"subject":hex(&installed::id(1))});
    let board = space_of(&greeting.app);
    call(&mut greeting.board, &board, "revoke", reader.clone()).await;
    for at in [at, &absent] {
        assert_eq!(greeting.fetch(&page, at).await, REFUSED);
    }
    drop(held);
    let mut grant = reader;
    grant["role"] = json!(Role::Reader as u8);
    call(&mut greeting.board, &board, "grant", grant).await;
    let page = greeting.open(1).await;

    // The page itself was sent the removal, so its session no longer holds
    // the reference and does not wait.
    let held = greeting.spaces.hold(profile).await;
    call(&mut greeting.board, &greeting.app, "drop", json!({})).await;
    assert_eq!(greeting.fetch(&page, at).await, REFUSED);
    drop(held);
    assert_eq!(greeting.fetch(&page, at).await, REFUSED);
}

/// Every stored row of the space at `path`, by table.
fn stored(path: &std::path::Path) -> Vec<(String, Vec<String>)> {
    let db = rusqlite::Connection::open(path).unwrap();
    let mut names = db
        .prepare("SELECT name FROM sqlite_schema WHERE type='table' ORDER BY name")
        .unwrap();
    let names = names
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    let mut tables = Vec::new();
    for name in names {
        let mut query = db.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
        let count = query.column_count();
        let mut rows = query
            .query_map([], |row| {
                (0..count)
                    .map(|i| Ok(format!("{:?}", row.get_ref(i)?)))
                    .collect::<Result<Vec<_>, _>>()
                    .map(|fields| fields.join(" "))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        rows.sort();
        tables.push((name, rows));
    }
    tables
}

#[tokio::test]
async fn a_fetch_leaves_no_row_no_subscription_and_no_presence() {
    let dir = tempfile::tempdir().unwrap();
    let mut greeting = Greeting::start(dir.path()).await;
    let (mut page, mut other) = (greeting.open(1).await, greeting.open(3).await);
    let board = space(&greeting.app).unwrap();
    let data = dir.path().join("spaces/data");
    let path = commonfabric_core_server::directory::sharded_path(&data, board).join("space.sqlite");
    let before = stored(&path);
    let at = page.files[0].clone();
    for _ in 0..3 {
        assert_eq!(greeting.fetch(&page, &at).await, found("picture"));
    }
    assert!(before == stored(&path));
    // The next message of each page is the one update of its one
    // subscription.
    call(&mut greeting.board, &greeting.app, "drop", json!({})).await;
    for page in [&mut page, &mut other] {
        let message = socket::receive(&mut page.socket).await;
        let ServerMessage::Frame(frame) = message else {
            panic!("{message:?}")
        };
        let subs: Vec<_> = frame.deltas.iter().map(|delta| delta.sub_id).collect();
        assert_eq!(subs, [1]);
    }
}
