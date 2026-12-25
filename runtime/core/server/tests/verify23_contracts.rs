//! Exercises signed contracts across deployment process boundaries and abrupt exits.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]
#![allow(
    dead_code,
    reason = "The shared directory harness also supports in-process servers"
)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use std::{
    collections::BTreeSet,
    fs,
    io::{BufRead, BufReader},
    net::SocketAddr,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Arc, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::{
    administration::{Condition, Options},
    session::{ClientKind, Closing, Control, Further, Open, Refused, Routing},
    source::{LockMode, SaveResult, SourceBundle, SourceMessage},
    space::arguments,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::space_instance::{
    self as core, PrincipalId, ReviewSurface, Role, SpaceVerb, SpaceVerbId, Subject,
    space_review_signing_bytes,
};
use commonfabric_core_identity::{
    Covered, Delegation, DelegationId, Kind, MlDsa65Did, ReadDelegation, ReadsFor, Revocation,
    Role as Ceiling, Scope, Target,
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL, did},
    directory::{CreationPolicy, sharded_path},
    http::serve_directory,
    lifecycle::{
        SessionConfig,
        chain::{Policy, Revocations},
        open_proof, verify_description, verify_welcome,
    },
    protocol::{call::Value, *},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

use socket::{LIMIT, Socket, key};

include!("support/directory.rs");

struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Deployment {
    child: Process,
    addr: SocketAddr,
}

const SERVER: &str = env!("CARGO_BIN_EXE_commonfabric-row-server");

fn cli() -> &'static Path {
    static CLI: OnceLock<PathBuf> = OnceLock::new();
    CLI.get_or_init(|| {
        let dir = Path::new(SERVER).parent().unwrap();
        let mut build = Command::new(env!("CARGO"));
        build.args(["build", "--locked", "--workspace", "--bin", "cf"]);
        if dir.ends_with("release") {
            build.arg("--release");
        }
        assert!(build.status().unwrap().success());
        dir.join(format!("cf{}", std::env::consts::EXE_SUFFIX))
    })
}

impl Deployment {
    fn launch(root: &Path, serve: bool) -> Self {
        Self::launch_with_issuers(root, serve, &[])
    }

    fn launch_with_issuers(root: &Path, serve: bool, issuers: &[u8]) -> Self {
        let file = root.join("server.json");
        if !file.exists() {
            fs::create_dir(root.join("public")).unwrap();
            fs::write(root.join("seed"), [99; 32]).unwrap();
            let mut creators = json!({(did(&id(1))):4});
            for &issuer in issuers {
                creators[did(&id(issuer))] = json!(1);
            }
            fs::write(
                root.join("creation.json"),
                json!({"creators":creators,"invitation_lifetime_ms":60000}).to_string(),
            )
            .unwrap();
            fs::write(
                &file,
                json!({
                    "listen":"127.0.0.1:0", "server":did(&id(99)), "static_dir":root.join("public"),
                    "data_dir":root, "signing_seed_file":root.join("seed")
                })
                .to_string(),
            )
            .unwrap();
        }
        let mut cmd = if serve {
            let mut cmd = Command::new(cli());
            cmd.arg("serve").arg(root);
            cmd
        } else {
            let mut cmd = Command::new(SERVER);
            cmd.arg(file);
            cmd
        };
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().starts_with("CF_") {
                cmd.env_remove(k);
            }
        }
        let mut child = Process(
            cmd.env("CF_COMPILE_MODE", "in-process")
                .env("TOKIO_WORKER_THREADS", "2")
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut stderr = BufReader::new(child.0.stderr.take().unwrap());
        let mut line = String::new();
        stderr.read_line(&mut line).unwrap();
        let addr = line
            .trim()
            .strip_prefix("Compiled-row server listening on ")
            .unwrap_or_else(|| panic!("startup: {line}"))
            .parse()
            .unwrap();
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut stderr, &mut std::io::stderr());
        });
        Self { child, addr }
    }

    #[cfg(unix)]
    fn shutdown(mut self) {
        assert!(
            Command::new("kill")
                .arg("-TERM")
                .arg(self.child.0.id().to_string())
                .status()
                .unwrap()
                .success()
        );
        assert!(self.child.0.wait().unwrap().success());
    }

    fn crash(mut self) {
        self.child.0.kill().unwrap();
        let status = self.child.0.wait().unwrap();
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::process::ExitStatusExt::signal(&status),
            Some(9)
        );
        assert!(!status.success());
    }

    async fn connect(&self, n: u8) -> Socket {
        let (s, reply) = open_at(self.addr, n, vec![], None).await;
        assert!(matches!(reply,Control::Welcome{principal,..} if principal==did(&id(n))));
        s
    }
}

fn signed_open(addr: SocketAddr, challenge: &[u8], chain: Vec<Vec<u8>>) -> Open {
    assert_eq!(&challenge[..6], b"CRAB\x01\x0d");
    assert_eq!(
        u32::from_le_bytes(challenge[6..10].try_into().unwrap()) as usize,
        challenge.len() - 10
    );
    let Some(Control::Challenge {
        nonce,
        identity,
        offers,
        requires,
        ..
    }) = Control::decode(challenge)
    else {
        panic!("challenge")
    };
    assert_eq!(identity, did(&id(99)));
    assert_eq!(
        offers,
        [
            "base",
            "acts-for-write-bound",
            "lock-edits",
            "d52-compact",
            "first-view"
        ]
    );
    assert_eq!(requires, ["base"]);
    let socket::Detached { chain, keys, .. } = socket::detach(&chain, None);
    Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce: [7; 16],
        keys,
        signing_key: key(1).public_key().to_vec(),
        signature: open_proof(&key(1), &nonce, &identity, &addr.to_string()).unwrap(),
        chain,
        scope: None,
        client: None,
    }
}

async fn challenge(addr: SocketAddr) -> (Socket, Open) {
    let mut req = format!("ws://{addr}/ws").into_client_request().unwrap();
    req.headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (inner, response) = connect_async(req).await.unwrap();
    assert_eq!(response.headers()["sec-websocket-protocol"], PROTOCOL);
    let mut s = Socket {
        inner,
        instance: [0; 32],
    };
    let open = signed_open(addr, &receive(&mut s).await, vec![]);
    (s, open)
}

#[tokio::test]
async fn t_conn_1_13_signed_description_extensions_and_feature_negotiation() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), true);
    let (status, body) = socket::get(server.addr, "/.well-known/cf-server").await;
    assert_eq!(status, 200);
    let mut body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    verify_description(&server.addr.to_string(), &mut body).unwrap();
    assert_eq!(body["socket"], "/ws");
    assert_eq!(body["identity"], did(&id(99)));
    assert_eq!(
        body["offers"],
        json!([
            "base",
            "acts-for-write-bound",
            "lock-edits",
            "d52-compact",
            "first-view"
        ])
    );
    assert_eq!(body["requires"], json!(["base"]));
    let (mut s, open) = challenge(server.addr).await;
    s.send(Message::Binary(
        b"CRAB\x01\xfe\x03\0\0\0abc".as_slice().into(),
    ))
    .await
    .unwrap();
    let mut bytes = Control::Open(open).encode().unwrap();
    bytes.extend([240, 2, 0, 0, 0, 0, 255]);
    let fields = u32::from_le_bytes(bytes[10..14].try_into().unwrap());
    bytes[10..14].copy_from_slice(&(fields + 1).to_le_bytes());
    let len = (bytes.len() - 10) as u32;
    bytes[6..10].copy_from_slice(&len.to_le_bytes());
    let reply = exchange(&mut s, bytes).await;
    let Some(Control::Welcome {
        principal,
        server_key,
        server_signature,
        ..
    }) = Control::decode(&reply)
    else {
        panic!("welcome")
    };
    assert_eq!(principal, did(&id(1)));
    verify_welcome(
        key(99).did().as_str(),
        &[7; 16],
        &principal,
        server_key.as_deref().unwrap(),
        &server_signature,
    )
    .unwrap();
    create(&mut s, &genesis(10, 1, 7)).await;
    for (reason, feature) in [
        (Refused::Features, "future"),
        (Refused::UpdateRequired, "base"),
    ] {
        let (mut s, mut open) = challenge(server.addr).await;
        if reason == Refused::Features {
            open.requires.push(feature.into())
        } else {
            open.understands.clear()
        }
        let reply = exchange(&mut s, Control::Open(open).encode().unwrap()).await;
        let Some(Control::Refused {
            reason: actual,
            features,
            ..
        }) = Control::decode(&reply)
        else {
            panic!("feature refusal")
        };
        assert_eq!(actual, reason);
        assert_eq!(features, [feature]);
    }
}

#[tokio::test]
async fn t_ident_13_only_ml_dsa_65_opens_a_session() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), false);
    // Two proofs made from the open's own valid one: cut to the length of a
    // bare Ed25519 signature, and followed by 64 more bytes. The listener
    // accepts neither.
    for extend in [false, true] {
        let (mut s, open) = challenge(server.addr).await;
        // The canonical encoder rejects both proof widths. Replace the proof
        // on an encoded open so the listener has to decide for itself.
        let signature = open.signature.clone();
        let proof = if extend {
            [signature.as_slice(), &[0; 64]].concat()
        } else {
            signature[..64].to_vec()
        };
        let mut bytes = Control::Open(open).encode().unwrap();
        let at = bytes
            .windows(signature.len())
            .position(|v| v == signature)
            .unwrap();
        bytes[at - 4..at].copy_from_slice(&(proof.len() as u32).to_le_bytes());
        bytes.splice(at..at + signature.len(), proof);
        let len = (bytes.len() - 10) as u32;
        bytes[6..10].copy_from_slice(&len.to_le_bytes());
        let reply = exchange(&mut s, bytes).await;
        assert!(matches!(
            Control::decode(&reply),
            Some(Control::Refused {
                reason: Refused::Authentication,
                ..
            })
        ));
    }
    let (mut s, mut open) = challenge(server.addr).await;
    open.signing_key = key(2).public_key().to_vec();
    let reply = exchange(&mut s, Control::Open(open).encode().unwrap()).await;
    assert!(matches!(
        Control::decode(&reply),
        Some(Control::Refused {
            reason: Refused::Authentication,
            ..
        })
    ));
    server.connect(1).await;
}

const LIST: &str = r#"
import {pattern,handler,UI,searchText,type PatternState,type Default} from '@commonfabric/pattern-language';
interface Item {title:string;body:string}
interface State {needle:Default<string,"alpha">; items:Default<Item[],[]>}
const add=handler<{},State>((_,s)=>{ s.items.push({title:"alpha result",body:"beta"}); });
const remove=handler<{},State>((_,s)=>{
    const row=s.items.find(r=>r.title==="alpha result");
    if(row!==undefined)s.items.remove(row);
});
const rename=handler<{},State>((_,s)=>{
    const row=s.items.find(r=>r.title==="alpha result");
    if(row!==undefined)row.title="omega";
});
export const List=pattern((s:PatternState<State>)=>({
    add:add(s), remove:remove(s), rename:rename(s), count:s.items.length,
    hits:searchText(s.items,s.needle,{fields:r=>[r.title]}).map(hit=>hit.row.title),
    [UI]:<div>{searchText(s.items,s.needle,{
        fields:r=>[r.title,r.body],weights:[2,1],prefix:true
    }).slice(0,10).map(hit=><p>{hit.row.title}</p>)}</div>
}));
"#;

async fn save(s: &mut Socket, space: [u8; 32], lock: Vec<u8>, revision: u8) -> (Vec<u8>, [u8; 32]) {
    let source = if revision == 1 {
        LIST.into()
    } else {
        LIST.replace(
            "count:s.items.length",
            "count:s.items.length,also:s.items.length",
        )
    };
    save_source(s, space, lock, revision, source).await
}

async fn save_source(
    s: &mut Socket,
    space: [u8; 32],
    lock: Vec<u8>,
    revision: u8,
    source: String,
) -> (Vec<u8>, [u8; 32]) {
    let msg = SourceMessage::SavePattern {
        request_id: 1,
        space: space.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source)].into(),
            lock: Some(lock),
        },
    };
    let options = Options {
        condition: Some(if revision == 1 {
            Condition::First
        } else {
            Condition::ExpectedRevision(1)
        }),
        client_event_id: Some(vec![revision; 32]),
        ..Default::default()
    };
    let bytes = exchange(s, msg.encode_with(&options).unwrap()).await;
    let (reply, opts) = SourceMessage::decode_with(&bytes).unwrap();
    let SourceMessage::SavePatternResult {
        result: SaveResult::Accepted {
            lock, plan_hash, ..
        },
        outcome: Some(_),
        ..
    } = reply
    else {
        panic!("{reply:?} {opts:?}")
    };
    assert_eq!(opts.revision, Some(revision.into()));
    (lock, plan_hash)
}

fn receipt(frame: &FrameMessage) -> &call::Outcome {
    let Outcome::Receipt(o) = &frame.replies[0].kind else {
        panic!("{frame:?}")
    };
    assert!(
        matches!(o.disposition, Disposition::Committed { .. }),
        "{o:?}"
    );
    o
}

async fn describe(s: &mut Socket, (space, instance): Space) -> Described {
    let bytes = exchange(
        s,
        Describe {
            space,
            instance,
            request_id: 1,
        }
        .encode()
        .unwrap(),
    )
    .await;
    Described::decode(&bytes).unwrap()
}

async fn list(s: &mut Socket, n: u8) -> (Space, Space, Described, Vec<u8>) {
    list_source(s, n, LIST.into()).await
}

async fn list_source(s: &mut Socket, n: u8, source: String) -> (Space, Space, Described, Vec<u8>) {
    let lineage = commonfabric_core_ir::plan::LineageId([42; 32]);
    let mut g = genesis(n, 1, 7);
    g.genesis.root = Some(lineage);
    g.genesis.sign(&key(n)).unwrap();
    let space = (id(n), create(s, &g).await);
    let lock = PlanLock::new(hex::encode(lineage.0))
        .unwrap()
        .to_json()
        .unwrap()
        .into_bytes();
    let (lock, hash) = save_source(s, space.0, lock, 1, source).await;
    let app = instantiate(s, space, 3, true).await;
    let desc = describe(s, app).await;
    assert_eq!(desc.plan_hash.0, hash);
    assert_ne!(app.1, hash);
    (space, app, desc, lock)
}

/// Creates an instance of the list, as the root of the space or beside it.
async fn instantiate(s: &mut Socket, space: Space, n: u8, root: bool) -> Space {
    let args = arguments(
        &[
            (1, Value::Bytes(vec![42; 32])),
            (2, Value::Record(Default::default())),
            (3, Value::Bool(root)),
        ]
        .into(),
    )
    .unwrap();
    let created = invoke(s, event(space, n, SpaceVerbId::Instantiate, args, None)).await;
    let Disposition::Committed {
        result: Shown::Value(Value::Bytes(instance)),
        ..
    } = &receipt(&created).disposition
    else {
        panic!("{created:?}")
    };
    (space.0, instance.as_slice().try_into().unwrap())
}

fn export(desc: &Described, name: &str) -> u32 {
    let names = || desc.exports.iter().map(|e| &e.name).collect::<Vec<_>>();
    let found = desc.exports.iter().find(|e| e.name == name);
    found
        .unwrap_or_else(|| panic!("{name} is not among {:?}", names()))
        .id
}

fn add(app: Space, desc: &Described, n: u8) -> EventMessage {
    call(app, desc, n, "add")
}

fn call(app: Space, desc: &Described, n: u8, name: &str) -> EventMessage {
    EventMessage {
        space: app.0.to_vec(),
        instance: app.1.to_vec(),
        handler: export(desc, name),
        plan: Some(desc.plan_hash.0),
        client_event_id: vec![n; 32],
        created_at_ms: now() as f64,
        arguments: arguments(&Default::default()).unwrap(),
        session_values: vec![],
        owning_row: None,
        dependencies: vec![],
        evidence: None,
    }
}

async fn settled(s: &mut Socket, m: &EventMessage) -> SettledState {
    let query = OutcomeQuery {
        request_id: 1,
        space_id: m.space.as_slice().try_into().unwrap(),
        target: m.outcome_target().unwrap(),
        client_event_id: m.client_event_id.as_slice().try_into().unwrap(),
    };
    Settled::decode(&exchange(s, query.encode().unwrap()).await)
        .unwrap()
        .state
}
async fn read(s: &mut Socket, target: Space, view: u32) -> ServerMessage {
    let ClientMessage::Subscribe(m) =
        ClientMessage::decode(&subscription(target.0, target.1, view)).unwrap()
    else {
        panic!()
    };
    let bytes = m
        .encode_scoped(
            &ReadOptions {
                once: true,
                ..Default::default()
            },
            None,
        )
        .unwrap();
    ServerMessage::decode(&exchange(s, bytes).await).unwrap()
}
fn assert_value(rows: &[u8], value: Value) {
    assert!(holds_value(rows, value), "{rows:?}");
}

fn holds_value(rows: &[u8], value: Value) -> bool {
    // Skip the single-field argument count and ID to match the typed value.
    let encoded = arguments(&[(1, value)].into()).unwrap();
    rows.windows(encoded.len() - 8).any(|v| v == &encoded[8..])
}
async fn lookup_address(s: &mut Socket, address: String) -> Resolved {
    let request = Resolve {
        request_id: 5,
        address,
    }
    .encode()
    .unwrap();
    ResolvedMessage::decode(&exchange(s, request).await)
        .unwrap()
        .result
}

async fn check_list(s: &mut Socket, app: Space, desc: &Described) {
    for (name, value) in [
        ("count", Value::number(1.0)),
        ("hits", Value::text(&"alpha result".into())),
    ] {
        let msg = read(s, app, export(desc, name)).await;
        let ServerMessage::First(first) = msg else {
            panic!("{msg:?}")
        };
        assert_value(&first.rows, value);
    }
}

#[tokio::test]
async fn t_addr_9_root_address_survives_a_real_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    let (_, app, desc, lock) = list(&mut owner, 10).await;
    let root = format!("cf://{}/{}/~root", server.addr, did(&app.0));
    let Resolved::Found {
        canonical, entity, ..
    } = lookup_address(&mut owner, root.clone()).await
    else {
        panic!("root")
    };
    assert_eq!(entity, app.1);
    receipt(&invoke(&mut owner, add(app, &desc, 4)).await);
    let (_, new_hash) = save(&mut owner, app.0, lock, 2).await;
    assert_ne!(new_hash, desc.plan_hash.0);
    for address in [root, canonical.clone()] {
        let resolved = lookup_address(&mut owner, address).await;
        let Resolved::Found {
            entity,
            kind: commonfabric_core_abi::resolve::Kind::Instance { plan, .. },
            canonical: address,
            ..
        } = resolved
        else {
            panic!("{resolved:?}")
        };
        assert_eq!(entity, app.1);
        assert_eq!(plan.0, new_hash);
        assert_eq!(address, canonical);
    }
    let upgraded = describe(&mut owner, app).await;
    assert_eq!(upgraded.plan_hash.0, new_hash);
    check_list(&mut owner, app, &upgraded).await;
}

async fn search_view(server: &Deployment, app: Space, desc: &Described) -> (Socket, FirstMessage) {
    search_view_of(server, app, desc, 1).await
}

async fn search_view_of(
    server: &Deployment,
    app: Space,
    desc: &Described,
    person: u8,
) -> (Socket, FirstMessage) {
    let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), person).await;
    socket::subscription(
        browser,
        app.0.to_vec(),
        app.1.to_vec(),
        false,
        export(desc, "[UI]"),
    )
    .await
}

fn check_indexes(path: &Path, roots: &[usize], directory: &[usize]) {
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    // The core tokenizer is registered on store connections. Check each
    // ordinary table and FTS shadow table without opening the virtual table.
    let mut tables = db
        .prepare(
            "SELECT name FROM pragma_table_list WHERE schema='main' AND type IN ('table','shadow')",
        )
        .unwrap();
    for name in tables.query_map([], |r| r.get::<_, String>(0)).unwrap() {
        let name = name.unwrap();
        let check = "SELECT * FROM pragma_integrity_check(?1)";
        assert_eq!(
            db.query_row(check, [&name], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok",
            "{name}"
        );
    }
    assert_eq!(published(path), [roots.to_vec(), directory.to_vec()]);
    let members: usize = db
        .query_row("SELECT count(*) FROM search_members", [], |r| r.get(0))
        .unwrap();
    assert_eq!(members, roots.iter().chain(directory).sum::<usize>());
}

/// Counts the rows in each published index of the roots and the directory.
fn published(path: &Path) -> [Vec<usize>; 2] {
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let mut sites = db
        .prepare(
            "SELECT idx, count(m.n) FROM search_formats JOIN text_sites USING(idx)
             LEFT JOIN search_members m USING(idx) WHERE ready=1 GROUP BY idx ORDER BY idx",
        )
        .unwrap();
    // Directory ordinals start at the high bit. Verify each layout so
    // an extra index cannot mask a missing one in the other layout.
    let rows = sites
        .query_map([], |r| Ok((r.get::<_, u32>(0)?, r.get::<_, usize>(1)?)))
        .unwrap();
    let mut root_counts = Vec::new();
    let mut directory_counts = Vec::new();
    for row in rows {
        let (idx, count) = row.unwrap();
        if idx < 1 << 31 {
            root_counts.push(count);
        } else {
            directory_counts.push(count);
        }
    }
    [root_counts, directory_counts]
}

fn shows_result(rows: &[u8]) -> bool {
    shows(rows, "result")
}

fn shows(rows: &[u8], text: &str) -> bool {
    let text: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    rows.windows(text.len()).any(|part| part == text)
}

#[cfg(unix)]
#[tokio::test]
async fn t_search_5_empty_index_tracks_directory_writes_across_restarts_and_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    let (_, app, desc, lock) = list(&mut owner, 10).await;
    let db = sharded_path(&dir.path().join("spaces/data"), app.0).join("space.sqlite");
    let (_browser, empty) = search_view(&server, app, &desc).await;
    assert!(!shows_result(&empty.rows));
    // Opening the empty collection publishes both root search sites
    // before the first insert, even before a client subscribes to hits.
    check_indexes(&db, &[0, 0], &[]);

    let mut viewer = server.connect(1).await;
    let hits = export(&desc, "hits");
    let initial = subscribe(&mut viewer, app, hits).await;
    assert_eq!(
        commonfabric_core_abi::resolve::released_rows(&initial.rows, false).as_deref(),
        Some(&[][..]),
    );
    receipt(&invoke(&mut owner, add(app, &desc, 4)).await);
    let (frame, _) = FrameMessage::decode_batch(&receive(&mut viewer).await).unwrap();
    assert_eq!(frame.deltas.len(), 1);
    assert!(shows_result(&frame.deltas[0].delta));
    check_indexes(&db, &[1, 1], &[1, 1]);
    // Directory mutations retire the browser engine. Reopen it while
    // the same process still owns the space.
    assert!(shows_result(&search_view(&server, app, &desc).await.1.rows));
    server.shutdown();

    let server = Deployment::launch(dir.path(), true);
    let mut owner = server.connect(1).await;
    check_indexes(&db, &[1, 1], &[1, 1]);
    check_list(&mut owner, app, &desc).await;
    assert!(shows_result(&search_view(&server, app, &desc).await.1.rows));
    server.shutdown();

    // The writer has only the durable site catalog until a browser connects.
    let server = Deployment::launch(dir.path(), true);
    let mut owner = server.connect(1).await;
    let desc = describe(&mut owner, app).await;
    let mut remove = add(app, &desc, 5);
    remove.handler = export(&desc, "remove");
    receipt(&invoke(&mut owner, remove).await);
    check_indexes(&db, &[0, 0], &[0, 0]);
    assert!(!shows_result(
        &search_view(&server, app, &desc).await.1.rows
    ));
    receipt(&invoke(&mut owner, add(app, &desc, 6)).await);
    server.crash();

    check_indexes(&db, &[1, 1], &[1, 1]);
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    check_list(&mut owner, app, &desc).await;
    assert!(shows_result(&search_view(&server, app, &desc).await.1.rows));
    // The first site now searches only bodies. A second site searches
    // titles and displays the matching row's body.
    let source = LIST
        .replace("[r.title,r.body],weights:[2,1]", "[r.body]")
        .replace(
            "=>({\n",
            "=>{const titles=searchText(s.items,s.needle,{fields:r=>[r.title]}).slice(0,10);return {\n",
        )
        .replace(
            "</div>\n}));",
            "{titles.map(hit=><p>{hit.row.body}</p>)}</div>\n};});",
        );
    let (_, hash) = save_source(&mut owner, app.0, lock, 2, source).await;
    let upgraded = describe(&mut owner, app).await;
    assert_eq!(upgraded.plan_hash.0, hash);
    assert_ne!(hash, desc.plan_hash.0);
    check_list(&mut owner, app, &upgraded).await;
    let (_, first) = search_view(&server, app, &upgraded).await;
    assert!(!shows_result(&first.rows));
    assert!(first.rows.windows(8).any(|s| s == b"b\0e\0t\0a\0"));
    // `hits` still searches titles, so the upgrade kept its index in each
    // layout.
    check_indexes(&db, &[1, 1, 1], &[1, 1, 1]);
    let mut remove = add(app, &upgraded, 7);
    remove.handler = export(&upgraded, "remove");
    receipt(&invoke(&mut owner, remove).await);
    check_indexes(&db, &[0, 0, 0], &[0, 0, 0]);
}

/// SEARCH-17. The first instance's searches publish the indexes before the
/// second instance writes its starting row.
#[tokio::test]
async fn t_search_5_a_search_finds_the_starting_rows_of_a_later_instance() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    let source = LIST.replace(
        "Default<Item[],[]>",
        r#"Default<Item[],[{title:"alpha result";body:"beta"}]>"#,
    );
    assert_ne!(source, LIST);
    let (space, app, desc, _) = list_source(&mut owner, 10, source).await;
    check_hits(&server, &mut owner, app, &desc, 1).await;
    let later = instantiate(&mut owner, space, 4, false).await;
    let desc = describe(&mut owner, later).await;
    check_hits(&server, &mut owner, later, &desc, 1).await;
    receipt(&invoke(&mut owner, call(later, &desc, 20, "remove")).await);
    check_hits(&server, &mut owner, later, &desc, 0).await;
    check_hits(&server, &mut owner, app, &desc, 1).await;
}

/// SEARCH-17. The second revision adds an output and keeps both searches.
#[tokio::test]
async fn t_search_5_an_upgrade_keeps_the_indexes_of_unchanged_searches() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    let (_, app, desc, lock) = list(&mut owner, 10).await;
    let db = sharded_path(&dir.path().join("spaces/data"), app.0).join("space.sqlite");
    check_hits(&server, &mut owner, app, &desc, 0).await;
    receipt(&invoke(&mut owner, call(app, &desc, 20, "add")).await);
    check_hits(&server, &mut owner, app, &desc, 1).await;
    check_indexes(&db, &[1, 1], &[1, 1]);

    let writer = rusqlite::Connection::open(&db).unwrap();
    writer
        .execute_batch(
            "CREATE TRIGGER no_postings BEFORE INSERT ON search_members
             BEGIN SELECT RAISE(ABORT, 'unexpected posting'); END;",
        )
        .unwrap();
    let (_, hash) = save(&mut owner, app.0, lock, 2).await;
    check_indexes(&db, &[1, 1], &[1, 1]);
    let upgraded = describe(&mut owner, app).await;
    assert_eq!(upgraded.plan_hash.0, hash);
    assert_ne!(hash, desc.plan_hash.0);
    check_hits(&server, &mut owner, app, &upgraded, 1).await;
    check_indexes(&db, &[1, 1], &[1, 1]);
    writer.execute_batch("DROP TRIGGER no_postings").unwrap();
    drop(writer);

    receipt(&invoke(&mut owner, call(app, &upgraded, 21, "remove")).await);
    check_hits(&server, &mut owner, app, &upgraded, 0).await;
    receipt(&invoke(&mut owner, call(app, &upgraded, 22, "add")).await);
    check_hits(&server, &mut owner, app, &upgraded, 1).await;
    check_indexes(&db, &[1, 1], &[1, 1]);
}

/// More rows than a search reads without its index, with texts so long that a page
/// opens before the index is ready.
const LARGE: &str = r#"
import {pattern,handler,UI,searchText,type PatternState,type Default} from '@commonfabric/pattern-language';
interface Item {title:string;body:string}
interface State {items:Default<Item[],[]>; found:Default<{hits:number}[],[]>}
const add=handler<{},State>((_,s)=>{ s.items.push({title:"alpha result",body:"needle"}); });
const fill=handler<{},State>((_,s)=>{
    const body="other ".repeat(200);
    for(let i=0;i<500;i++) s.items.push({title:"row",body});
});
const look=handler<{},State>((_,s)=>{});
export const List=pattern((s:PatternState<State>)=>({
    add:add(s), fill:fill(s), look:look(s), count:s.items.length, found:s.found.length,
    [UI]:<div>{s.items.length}</div>
}));
"#;

/// A list of 10,501 rows, one of them with the word that the tests search.
async fn large_list(owner: &mut Socket) -> (Space, Vec<u8>) {
    let (_, app, desc, lock) = list_source(owner, 10, LARGE.into()).await;
    for n in 0..21 {
        receipt(&invoke(owner, call(app, &desc, 20 + n, "fill")).await);
    }
    receipt(&invoke(owner, call(app, &desc, 50, "add")).await);
    (app, lock)
}

/// SEARCH-17. Nobody can send the event of a rule again. The rule runs once,
/// with the whole index, whether its handler or its condition searches.
#[tokio::test]
async fn t_search_5_a_rule_that_searches_gets_its_index() {
    const HITS: &str = r#"searchText(s.items,"needle",{fields:r=>[r.body]})"#;
    let handler = LARGE
        .replace("{pattern,handler,", "{pattern,handler,once,")
        .replace(
            "const look=",
            &format!(
                "const tell=handler<{{hits:number}},State>((_,s)=>{{
                    let hits=0;
                    for (const hit of {HITS}.slice(0,10)) hits+=hit.row.title.length>0?1:0;
                    s.found.push({{hits}});
                }});
                const look="
            ),
        )
        .replace(
            "look=handler<{},State>((_,s)=>{});",
            "look=handler<{},State>((_,s)=>{ s.asked.push({n:1}); });",
        )
        .replace(
            "interface State {",
            "interface State {asked:Default<{n:number}[],[]>;",
        )
        .replace(
            "=>({\n    add:",
            "=>{\n const told=tell(s); return {\n    add:",
        )
        .replace("\n}));", "\n};});");
    let condition = handler
        .replace(
            &format!("for (const hit of {HITS}.slice(0,10)) hits+=hit.row.title.length>0?1:0;"),
            "hits=1;",
        )
        .replace(
            "count:s.items.length",
            &format!(
                "told, asked:{HITS}.slice(0,10)
                    .map(hit=>({{title:hit.row.title,pending:once(told,{{hits:1}}).pending}})),
                count:s.items.length"
            ),
        );
    let handler = handler.replace(
        "count:s.items.length",
        "told, asked:s.asked.map(a=>({pending:once(told,{hits:a.n}).pending})),
        count:s.items.length",
    );
    for (name, source) in [("handler", handler), ("condition", condition)] {
        let dir = tempfile::tempdir().unwrap();
        let server = Deployment::launch(dir.path(), false);
        let mut owner = server.connect(1).await;
        let (app, lock) = large_list(&mut owner).await;
        let (_, hash) = save_source(&mut owner, app.0, lock, 2, source).await;
        let desc = describe(&mut owner, app).await;
        assert_eq!(desc.plan_hash.0, hash);
        receipt(&invoke(&mut owner, call(app, &desc, 60, "look")).await);
        // No other event follows. A rule that failed would stay failed.
        let ran = async {
            loop {
                let found = read(&mut owner, app, export(&desc, "found")).await;
                if let ServerMessage::First(found) = &found
                    && holds_value(&found.rows, Value::number(1.0))
                {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        };
        assert!(timeout(LIMIT, ran).await.is_ok(), "{name}");
        receipt(&invoke(&mut owner, call(app, &desc, 61, "fill")).await);
        let ServerMessage::First(found) = read(&mut owner, app, export(&desc, "found")).await
        else {
            panic!("{name}")
        };
        assert_value(&found.rows, Value::number(1.0));
    }
}

/// SEARCH-17. A large list gets the index of a new search between the commits.
/// Until it is there, a page is open without the search's rows, and an event
/// whose handler searches is tried again.
#[tokio::test]
async fn t_search_5_commits_go_on_while_a_large_list_gets_an_index() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    let (app, lock) = large_list(&mut owner).await;
    let source = LARGE
        .replace(
            "look=handler<{},State>((_,s)=>{});",
            r#"look=handler<{},State>((_,s)=>{
                let hits=0;
                for (const hit of searchText(s.items,"needle",{fields:r=>[r.body]}).slice(0,10)) {
                    hits+=hit.row.title.length>0?1:0;
                }
                s.found.push({hits});
            });"#,
        )
        .replace(
            "count:s.items.length",
            r#"hits:searchText(s.items,"needle",{fields:r=>[r.body]}).slice(0,10).map(hit=>hit.row.title),
            count:s.items.length"#,
        )
        .replace(
            "<div>{s.items.length}</div>",
            r#"<div>{searchText(s.items,"needle",{fields:r=>[r.body]}).slice(0,10)
                .map(hit=><p>{hit.row.title}</p>)}<b>the rest</b></div>"#,
        );
    let (_, hash) = save_source(&mut owner, app.0, lock, 2, source).await;
    let desc = describe(&mut owner, app).await;
    assert_eq!(desc.plan_hash.0, hash);
    let (mut page, first) = search_view(&server, app, &desc).await;
    assert!(!shows_result(&first.rows));
    let mut hits = server.connect(1).await;
    let waiting = subscribe(&mut hits, app, export(&desc, "hits")).await;
    assert!(!shows_result(&waiting.rows));

    // A commit goes through, and a handler that searches waits.
    let look = call(app, &desc, 60, "look");
    let answer = invoke(&mut owner, look.clone()).await;
    let Outcome::Busy { retry_after_ms } = answer.outcomes[0].kind else {
        panic!("{answer:?}")
    };
    assert!(matches!(
        settled(&mut owner, &look).await,
        SettledState::NotRecorded { .. } | SettledState::NotRecordedWithRestore { .. }
    ));
    receipt(&invoke(&mut owner, call(app, &desc, 61, "add")).await);

    // Nobody has to change anything for the pages to show the result.
    for viewer in [&mut page, &mut hits] {
        let shown = async {
            loop {
                let frame = receive(viewer).await;
                let (frame, _) = FrameMessage::decode_batch(&frame).unwrap();
                if frame.deltas.iter().any(|d| shows_result(&d.delta)) {
                    break;
                }
            }
        };
        timeout(LIMIT, shown).await.unwrap();
    }
    let mut wait = retry_after_ms;
    let answer = loop {
        tokio::time::sleep(std::time::Duration::from_millis(wait.into())).await;
        let answer = invoke(&mut owner, look.clone()).await;
        match answer.outcomes[0].kind {
            Outcome::Busy { retry_after_ms } => wait = retry_after_ms,
            _ => break answer,
        }
    };
    receipt(&answer);
    let found = read(&mut owner, app, export(&desc, "found")).await;
    let ServerMessage::First(found) = found else {
        panic!("{found:?}")
    };
    assert_value(&found.rows, Value::number(1.0));
}

/// Reads the public search through the directory and the displayed one
/// through the browser engine.
async fn check_hits(
    server: &Deployment,
    s: &mut Socket,
    app: Space,
    desc: &Described,
    count: usize,
) {
    let msg = read(s, app, export(desc, "hits")).await;
    let ServerMessage::First(first) = msg else {
        panic!("{msg:?}")
    };
    // The wire names one row in both its placement and its fields.
    let rows = commonfabric_core_abi::resolve::released_rows(&first.rows, false).unwrap();
    assert_eq!(BTreeSet::from_iter(rows).len(), count);
    assert_eq!(shows_result(&first.rows), count > 0);
    let (_, first) = search_view(server, app, desc).await;
    assert_eq!(shows_result(&first.rows), count > 0);
}

/// Invokes a handler of the list with no arguments.
fn one(bytes: &[u8]) -> Vec<u8> {
    arguments(&[(1, Value::Bytes(bytes.to_vec()))].into()).unwrap()
}

/// SEARCH-16. No handler of the pattern makes these changes.
#[tokio::test]
async fn t_search_5_searches_match_the_rows_after_an_undo() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    let (space, app, desc, _) = list(&mut owner, 10).await;
    let db = sharded_path(&dir.path().join("spaces/data"), app.0).join("space.sqlite");
    let undo = |n, target| event(space, n, SpaceVerbId::Undo, one(&[target; 32]), None);
    check_hits(&server, &mut owner, app, &desc, 0).await;
    check_indexes(&db, &[0, 0], &[0, 0]);

    receipt(&invoke(&mut owner, call(app, &desc, 20, "add")).await);
    check_hits(&server, &mut owner, app, &desc, 1).await;
    receipt(&invoke(&mut owner, undo(21, 20)).await);
    check_hits(&server, &mut owner, app, &desc, 0).await;
    check_indexes(&db, &[0, 0], &[0, 0]);

    // The undo itself writes the entries, before a read can rebuild them.
    receipt(&invoke(&mut owner, call(app, &desc, 22, "add")).await);
    for (n, name) in [(23, "remove"), (25, "rename")] {
        receipt(&invoke(&mut owner, call(app, &desc, n, name)).await);
        check_hits(&server, &mut owner, app, &desc, 0).await;
        receipt(&invoke(&mut owner, undo(n + 1, n)).await);
        check_indexes(&db, &[1, 1], &[1, 1]);
        check_hits(&server, &mut owner, app, &desc, 1).await;
    }
}

const NOTES: &str = r#"
import {pattern,handler,UI,searchText,type Confidential,type CurrentPrincipal,type PatternState,type Default} from '@commonfabric/pattern-language';
type Mine = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface Note {title:Confidential<string,Mine>;body:string;room:string;done:boolean}
interface State {needle:Default<string,"alpha">; room:Default<string,"attic">; notes:Default<Note[],[]>}
const add=handler<{},State>((_,s)=>{
    for(const note of [
        {title:"alpha one",body:"first",room:"attic",done:false},
        {title:"alpha two",body:"second",room:"cellar",done:false},
        {title:"alpha three",body:"third",room:"attic",done:true}
    ])s.notes.push(note);
});
const move=handler<{},State>((_,s)=>{
    const note=s.notes.find(n=>n.body==="first");
    if(note!==undefined)note.room="cellar";
});
const finish=handler<{},State>((_,s)=>{
    const note=s.notes.find(n=>n.body==="second");
    if(note!==undefined)note.done=true;
});
const enter=handler<{},State>((_,s)=>{ s.room="cellar"; });
export const List=pattern((s:PatternState<State>)=>({
    add:add(s), move:move(s), finish:finish(s), enter:enter(s),
    hits:searchText(s.notes.filter(n=>!n.done&&n.room===s.room).map(n=>({text:`${n.title} ${n.body}`})),s.needle,{
        fields:r=>[r.text]
    }).map(hit=>hit.row.text),
    [UI]:<div>{searchText(s.notes.filter(n=>n.room===s.room),s.needle,{
        fields:r=>[r.title]
    }).slice(0,10).map(hit=><p>{hit.row.title}</p>)}</div>
}));
"#;

/// Reads the exported search through the directory and the displayed one
/// through the browser engine. Each lists the notes it shows.
async fn notes_found(
    server: &Deployment,
    s: &mut Socket,
    app: Space,
    desc: &Described,
) -> [Vec<&'static str>; 2] {
    notes_found_by(server, (s, 1), app, desc).await
}

async fn notes_found_by(
    server: &Deployment,
    (s, person): (&mut Socket, u8),
    app: Space,
    desc: &Described,
) -> [Vec<&'static str>; 2] {
    let ServerMessage::First(first) = read(s, app, export(desc, "hits")).await else {
        panic!("no first message")
    };
    let (_, shown) = search_view_of(server, app, desc, person).await;
    [first.rows, shown.rows].map(|rows| {
        let mut titles = vec!["one", "two", "three"];
        titles.retain(|title| {
            let title = format!("alpha {title}");
            let text: Vec<u8> = title.encode_utf16().flat_map(u16::to_le_bytes).collect();
            rows.windows(text.len()).any(|bytes| bytes == text)
        });
        titles
    })
}

/// SEARCH-38, SEARCH-39. The parts of a filter follow every way a row changes.
#[cfg(unix)]
#[tokio::test]
async fn t_search_15_a_filtered_search_follows_its_rows_and_its_parameter() {
    const NONE: [&str; 0] = [];
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    let (space, app, desc, lock) = list_source(&mut owner, 10, NOTES.into()).await;
    let db = sharded_path(&dir.path().join("spaces/data"), app.0).join("space.sqlite");
    let undo = |n, target| event(space, n, SpaceVerbId::Undo, one(&[target; 32]), None);
    assert_eq!(
        notes_found(&server, &mut owner, app, &desc).await,
        [NONE, NONE]
    );

    receipt(&invoke(&mut owner, call(app, &desc, 20, "add")).await);
    let found = notes_found(&server, &mut owner, app, &desc).await;
    assert_eq!(found, [vec!["one"], vec!["one", "three"]]);
    // Both layouts hold each note, also one that no search finds.
    check_indexes(&db, &[3, 3], &[3, 3]);

    receipt(&invoke(&mut owner, call(app, &desc, 21, "move")).await);
    let found = notes_found(&server, &mut owner, app, &desc).await;
    assert_eq!(found, [vec![], vec!["three"]]);
    receipt(&invoke(&mut owner, undo(22, 21)).await);
    check_indexes(&db, &[3, 3], &[3, 3]);
    let found = notes_found(&server, &mut owner, app, &desc).await;
    assert_eq!(found, [vec!["one"], vec!["one", "three"]]);

    receipt(&invoke(&mut owner, call(app, &desc, 23, "enter")).await);
    let found = notes_found(&server, &mut owner, app, &desc).await;
    assert_eq!(found, [["two"], ["two"]]);
    server.shutdown();

    // The writer has only the durable site catalog until a browser connects.
    let server = Deployment::launch(dir.path(), true);
    let mut owner = server.connect(1).await;
    let desc = describe(&mut owner, app).await;
    receipt(&invoke(&mut owner, call(app, &desc, 24, "finish")).await);
    check_indexes(&db, &[3, 3], &[3, 3]);
    server.crash();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    let found = notes_found(&server, &mut owner, app, &desc).await;
    assert_eq!(found, [vec![], vec!["two"]]);

    // Another filter divides the same rows in another way.
    let source = NOTES.replace("!n.done&&n.room===s.room", "n.done&&n.room===s.room");
    let (_, hash) = save_source(&mut owner, app.0, lock, 2, source).await;
    let upgraded = describe(&mut owner, app).await;
    assert_eq!(upgraded.plan_hash.0, hash);
    let found = notes_found(&server, &mut owner, app, &upgraded).await;
    assert_eq!(found, [["two"], ["two"]]);
    // The engine builds only the index that the open view reads.
    check_indexes(&db, &[3], &[3, 3]);
}

const OWN_NOTES: &str = r#"
import {pattern,handler,UI,searchText,type PatternState,type Default,type Principal} from '@commonfabric/pattern-language';
interface Note {title:string;by:Principal}
interface State {needle:Default<string,"alpha">; notes:Default<Note[],[]>}
const one=handler<{},State>((_,s,{issuer})=>{ s.notes.push({title:"alpha one",by:issuer}); });
const two=handler<{},State>((_,s,{issuer})=>{ s.notes.push({title:"alpha two",by:issuer}); });
export const List=pattern((s:PatternState<State>,{viewer})=>({
    one:one(s), two:two(s),
    hits:searchText(s.notes.filter(n=>n.by===viewer),s.needle,{
        fields:n=>[n.title]
    }).map(hit=>hit.row.title),
    [UI]:<div>{searchText(s.notes.filter(n=>viewer===n.by),s.needle,{
        fields:n=>[n.title]
    }).slice(0,10).map(hit=><p>{hit.row.title}</p>)}</div>
}));
"#;

/// SEARCH-39. Two people search one index at the same time.
#[tokio::test]
async fn t_search_15_a_search_compared_with_the_viewer_differs_between_people() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    let (space, app, desc, _) = list_source(&mut owner, 10, OWN_NOTES.into()).await;
    let grant = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, space, 4, grant).await;
    let mut other = server.connect(2).await;
    receipt(&invoke(&mut owner, call(app, &desc, 20, "one")).await);
    let theirs = describe(&mut other, app).await;
    receipt(&invoke(&mut other, call(app, &theirs, 21, "two")).await);
    for _ in 0..2 {
        let found = notes_found_by(&server, (&mut owner, 1), app, &desc).await;
        assert_eq!(found, [["one"], ["one"]]);
        let found = notes_found_by(&server, (&mut other, 2), app, &theirs).await;
        assert_eq!(found, [["two"], ["two"]]);
    }
    let db = sharded_path(&dir.path().join("spaces/data"), app.0).join("space.sqlite");
    // The engine builds only the index that the open view reads. Both people's
    // notes are in it.
    check_indexes(&db, &[2], &[2, 2]);
}

/// SEARCH-17. Recovery restores a changed title and removes later rows.
#[tokio::test]
async fn t_search_5_searches_match_the_rows_after_a_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    let (space, app, desc, _) = list(&mut owner, 10).await;
    let db = sharded_path(&dir.path().join("spaces/data"), app.0).join("space.sqlite");
    receipt(&invoke(&mut owner, call(app, &desc, 20, "add")).await);
    check_hits(&server, &mut owner, app, &desc, 1).await;
    let position: Vec<u8> = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row("SELECT v FROM meta WHERE k='batch'", [], |r| r.get(0))
        .unwrap();
    for (n, name) in [(21, "rename"), (22, "add"), (23, "add")] {
        receipt(&invoke(&mut owner, call(app, &desc, n, name)).await);
    }
    check_hits(&server, &mut owner, app, &desc, 2).await;

    let args = one(&position);
    let challenge = nonce(&mut owner, space.0, SpaceVerbId::Recover).await;
    let proof = evidence(1, space.0, SpaceVerbId::Recover, &args, challenge);
    let recover = event(space, 24, SpaceVerbId::Recover, args, Some(proof));
    receipt(&invoke(&mut owner, recover).await);
    check_hits(&server, &mut owner, app, &desc, 1).await;

    // The directory builds both of its indexes again. The engine builds
    // the one that the open view reads.
    receipt(&invoke(&mut owner, call(app, &desc, 25, "add")).await);
    assert_eq!(published(&db), [vec![2_usize], vec![2, 2]]);
    check_hits(&server, &mut owner, app, &desc, 2).await;
}

#[tokio::test]
async fn t_call_1_23_sigkill_preserves_receipt_grant_save_and_postings() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), true);
    let mut owner = server.connect(1).await;
    let (space, app, desc, _) = list(&mut owner, 10).await;
    commit(
        &mut owner,
        space,
        4,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let m = add(app, &desc, 5);
    let frame = invoke(&mut owner, m.clone()).await;
    let recorded = receipt(&frame);
    assert_eq!(recorded.event.as_ref(), Some(&m.client_event_id));
    assert!(matches!(
        recorded.disposition,
        Disposition::Committed {
            result: Shown::Value(Value::Unit),
            ..
        }
    ));
    server.crash();

    let db = sharded_path(&dir.path().join("spaces/data"), space.0).join("space.sqlite");
    for restart in 0..2 {
        // The first kill follows the commit acknowledgement immediately.
        // The second leaves a live engine subscription and a populated index.
        if restart == 1 {
            check_indexes(&db, &[1], &[1, 1]);
        }
        let server = Deployment::launch(dir.path(), true);
        let mut owner = server.connect(1).await;
        assert_eq!(
            settled(&mut owner, &m).await,
            SettledState::Found(recorded.clone())
        );
        assert_eq!(receipt(&invoke(&mut owner, m.clone()).await), recorded);
        let mut reader = server.connect(2).await;
        let after = describe(&mut reader, app).await;
        assert_eq!(after.plan_hash, desc.plan_hash);
        check_list(&mut reader, app, &after).await;
        let (_view, first) = search_view(&server, app, &after).await;
        assert!(shows_result(&first.rows), "{:?}", first.rows);
        if restart == 0 {
            server.crash();
        }
    }
}

#[tokio::test]
async fn t_call_8_rejections_leave_no_record_and_hide_existence() {
    let dir = tempfile::tempdir().unwrap();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    let (_, app, desc, _) = list(&mut owner, 10).await;
    let m = add(app, &desc, 9);
    for class in [ReasonClass::Invalid, ReasonClass::NotFound] {
        let mut bad = m.clone();
        if class == ReasonClass::Invalid {
            bad.arguments.clear()
        } else {
            bad.owning_row = Some(vec![9; 32])
        }
        let frame = invoke(&mut owner, bad.clone()).await;
        assert_eq!(
            frame.replies[0].kind,
            Outcome::Rejected {
                reason: Reason::new(class)
            }
        );
        assert!(matches!(
            settled(&mut owner, &bad).await,
            SettledState::NotRecorded { .. }
        ));
    }
    let mut missing = m.clone();
    missing.space = id(42).to_vec();
    let mut replies = vec![];
    for call in [missing, m.clone()] {
        let mut guest = server.connect(3).await;
        let reply = exchange(&mut guest, ClientMessage::Event(call).encode().unwrap()).await;
        let frame = FrameMessage::decode_batch(&reply).unwrap().0;
        assert_eq!(
            frame.replies[0].kind,
            Outcome::Rejected {
                reason: Reason::new(ReasonClass::NotFound)
            }
        );
        replies.push(reply);
    }
    assert_eq!(replies[0], replies[1]);
    receipt(&invoke(&mut owner, m).await);
}

async fn profile(
    s: &mut Socket,
    addr: SocketAddr,
    chain: Vec<Vec<u8>>,
    grant: &[u8],
) -> (u32, Control) {
    let challenge = exchange(s, Further.encode()).await;
    let mut open = signed_open(addr, &challenge, chain);
    let socket::Detached { grant, keys, .. } = socket::detach(&[], Some(grant));
    for key in keys {
        open.present(&key);
    }
    let open = Control::Open(open);
    let message = Routing {
        reads_for: grant.as_deref(),
        ..Default::default()
    }
    .attach(open.encode().unwrap())
    .unwrap();
    let reply = exchange(s, message).await;
    (
        Routing::decode(&reply).unwrap().session,
        Control::decode(&reply).unwrap(),
    )
}

#[tokio::test]
async fn t_conn_14_ident_14_profile_grant_and_revocation_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    // The profile and controller each need a home for revocation checks.
    let issuers = [2, 4];
    let server = Deployment::launch_with_issuers(dir.path(), false, &issuers);
    for issuer in issuers {
        let mut socket = server.connect(issuer).await;
        create(&mut socket, &genesis(issuer, issuer, 7)).await;
    }
    let mut owner = server.connect(1).await;
    let (home, app, desc, _) = list(&mut owner, 1).await;
    receipt(&invoke(&mut owner, add(app, &desc, 5)).await);
    let start = now() - 1000;
    let chain = vec![
        Delegation::issue(
            &key(2),
            key(4).did().clone(),
            None,
            Kind::Represents,
            Scope::ALL,
            0,
            None,
        )
        .unwrap()
        .encode()
        .unwrap(),
        Delegation::issue(
            &key(4),
            key(1).did().clone(),
            Some(key(99).did().clone()),
            Kind::Represents,
            Scope::ALL,
            start,
            Some(start + 60000),
        )
        .unwrap()
        .encode()
        .unwrap(),
    ];
    let issue = |lifetime| {
        ReadDelegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(99).did().clone()),
            ReadsFor,
            Scope {
                spaces: Covered::Only(vec![key(1).did().clone()]),
                role: Ceiling::Reader,
                further: false,
                verbs: Covered::Only(vec![]),
                reads: None,
            },
            start,
            Some(start + lifetime),
        )
        .unwrap()
    };
    let lifetime = 30 * 86_400_000u64;
    let too_long = issue(lifetime + 1000).encode().unwrap();
    assert!(matches!(
        profile(&mut owner, server.addr, chain.clone(), &too_long).await,
        (
            _,
            Control::Refused {
                reason: Refused::Authentication,
                ..
            }
        )
    ));
    let grant = issue(lifetime);
    let bytes = grant.encode().unwrap();
    let mut bad = chain.clone();
    // The last byte of the signature, which the byte string of the
    // issuer's key follows.
    let at = bad[0].len() - commonfabric_core_identity::cose::KEY_ITEM_BYTES - 1;
    bad[0][at] ^= 1;
    assert!(matches!(
        profile(&mut owner, server.addr, bad, &bytes).await,
        (
            _,
            Control::Refused {
                reason: Refused::Authentication,
                ..
            }
        )
    ));
    let (session, welcome) = profile(&mut owner, server.addr, chain.clone(), &bytes).await;
    assert_eq!(session, 1);
    assert!(matches!(welcome,Control::Welcome{principal,..} if principal==did(&id(2))));
    let view = subscription(app.0, app.1, export(&desc, "count"));
    let reply = exchange(
        &mut owner,
        Routing {
            session,
            ..Default::default()
        }
        .attach(view)
        .unwrap(),
    )
    .await;
    assert_eq!(Routing::decode(&reply).unwrap().session, session);
    let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
        panic!("profile read")
    };
    assert_value(&first.rows, Value::number(1.0));
    let write = ClientMessage::Event(add(app, &desc, 6)).encode().unwrap();
    let denied = exchange(
        &mut owner,
        Routing {
            session,
            ..Default::default()
        }
        .attach(write)
        .unwrap(),
    )
    .await;
    assert_eq!(Routing::decode(&denied).unwrap().session, session);
    let frame = FrameMessage::decode_batch(&denied).unwrap().0;
    assert!(matches!(
        frame.replies[0].kind,
        Outcome::Rejected { .. } | Outcome::Refused { .. }
    ));
    let revocation = Revocation::sign(&key(1), key(1).did().clone(), Target::Id(grant.id)).unwrap();
    let args = arguments(&[(1, Value::Bytes(revocation.encode().unwrap()))].into()).unwrap();
    let revoke = event(home, 7, SpaceVerbId::RevokeDelegation, args, None);
    let first = exchange(&mut owner, ClientMessage::Event(revoke).encode().unwrap()).await;
    let mut replies = [first, receive(&mut owner).await];
    replies.sort_by_key(|b| Routing::decode(b).unwrap().session);
    receipt(&FrameMessage::decode_batch(&replies[0]).unwrap().0);
    assert_eq!(Routing::decode(&replies[1]).unwrap().session, session);
    assert!(matches!(
        Control::decode(&replies[1]),
        Some(Control::Closing {
            reason: Closing::Authority,
            ..
        })
    ));
    server.crash();
    let server = Deployment::launch(dir.path(), false);
    let mut owner = server.connect(1).await;
    assert!(matches!(
        profile(&mut owner, server.addr, chain, &bytes).await,
        (
            _,
            Control::Refused {
                reason: Refused::Authentication,
                ..
            }
        )
    ));
    check_list(&mut owner, app, &desc).await;
}
