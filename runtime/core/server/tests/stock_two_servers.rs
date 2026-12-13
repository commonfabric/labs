//! A native consumer submits signed stages to one stock process. Only the
//! other stock process owns the populated SQLite space and export grant.
#![cfg(unix)]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;

use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::session::{ClientKind, Closing, Control, Open, Refused};
use commonfabric_core_exec::remote::{Key, RemoteField, RemoteStageRequest, RemoteStageResponse};
use commonfabric_core_identity::{Delegation, Kind, Revocation, Scope, SigningKey, Target};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Atom, FactoredLabel, Label};
use commonfabric_core_server::{auth::hex, peers::Query};
use commonfabric_core_store::{
    binding::{Row, Store},
    events::PrincipalId,
    labels::{Grant, LabelStore},
    members::{Role, Subject},
    schema::{Index, RelationKey, Value as Stored},
};
use serde_json::json;
use tokio_tungstenite::tungstenite::{Message, WebSocket, client, client::IntoClientRequest};

const SPACE: Key = [1; 32];
const SOURCE: Key = [2; 32];
const GRANT: Key = [6; 32];
const RESOURCE: Key = [7; 32];
const LIMIT: Duration = Duration::from_secs(20);

fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}

fn populate(path: &Path) -> PlanHash {
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
    let name = |s: &str| ExportName {
        current: s.into(),
        former: Default::default(),
    };
    let relation = RelationKey {
        lineage: plan.header.lineage,
        relation: fixture::REL,
    };
    plan.relations
        .get_mut(&fixture::REL)
        .unwrap()
        .indexes
        .insert(
            SearchIndexId(1),
            IndexDef::Ordered {
                keys: vec![
                    OrderKey {
                        column: OrderColumn::Field {
                            field: fixture::KEY,
                        },
                        direction: Direction::Ascending,
                    },
                    OrderKey {
                        column: OrderColumn::RowIdentity,
                        direction: Direction::Ascending,
                    },
                ],
            },
        );
    plan.interface.outputs.insert(
        fixture::VIEW,
        ExportOutput {
            name: name("rows"),
            row_type: fixture::ROW,
            label: LabelExpr::Dynamic,
            fields: [(
                ExportFieldId(1),
                ExportField {
                    name: name("key"),
                    field: fixture::KEY,
                    ty: fixture::field(fixture::INT),
                },
            )]
            .into(),
        },
    );
    let hash = executable_hash(&plan).unwrap();
    let mut store = Store::open(path).unwrap();
    store.install_plan(&plan).unwrap();
    store.prepare_instances().unwrap();
    let id = store.configured_instance(plan.header.lineage).unwrap();
    store
        .write(|w| {
            w.install_root_candidate(commonfabric_core_store::instances::Instance {
                id,
                plan: hash,
                lineage: plan.header.lineage,
                owner: None,
            })
        })
        .unwrap();
    for (n, role) in [(5, Role::Owner), (3, Role::Reader)] {
        store
            .set_member(
                Subject::Principal(PrincipalId(key(n).did().digest())),
                Some(role),
            )
            .unwrap();
    }
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |w| {
            w.intern_class(Label::default())?;
            w.record_grant(Grant {
                id: GRANT,
                resource: RESOURCE,
                kind: "read".into(),
                grantee: Atom::User(key(3).did().to_string()),
                deadline: None,
            })
        })
        .unwrap();
    for (id, value) in [(1, 12), (2, 42), (3, 42), (4, 42)] {
        let row = Row {
            id: [id; 32],
            partition: 0,
            owner: [20; 32],
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 0,
            occurrence: None,
            fields: [(fixture::KEY.0, Stored::Int(value))].into(),
            field_labels: Default::default(),
            reference_labels: Default::default(),
            visibility: [(Index::Owner, 0), (Index::Declared(1), 0)].into(),
        };
        store.write(|w| w.upsert(relation, &row)).unwrap();
    }
    store.park().unwrap();
    hash
}

struct Server {
    child: Child,
    socket: PathBuf,
    http: SocketAddr,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start(root: &Path, args: &[String]) -> Self {
        let child = Command::new(env!("CARGO_BIN_EXE_commonfabric-row-server"))
            .current_dir(root)
            .args(args)
            .arg("config.json")
            .env("CF_ROW_SIGNING_SEED_FILE", "seed")
            .env_remove("CF_ROW_AUTHORITY")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut server = Self {
            child,
            socket: PathBuf::new(),
            http: ([127, 0, 0, 1], 0).into(),
        };
        let err = server.child.stderr.take().unwrap();
        let (send, recv) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut address = None;
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                eprintln!("{line}");
                if let Some(addr) = line.strip_prefix("Compiled-row server listening on ") {
                    address = Some(addr.parse().unwrap());
                }
                if let Some(path) = line.strip_prefix("Native peer socket ") {
                    let _ = send.send((PathBuf::from(path), address.unwrap()));
                }
            }
        });
        (server.socket, server.http) = recv.recv_timeout(LIMIT).expect("stock server startup");
        server
    }

    fn stop(mut self) {
        assert!(
            Command::new("kill")
                .args(["-TERM", &self.child.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
        assert!(self.child.wait().unwrap().success());
        assert!(!self.socket.exists());
    }

    fn request(&self, method: &str, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
        let mut socket = UnixStream::connect(&self.socket).unwrap();
        socket.set_read_timeout(Some(LIMIT)).unwrap();
        write!(socket, "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",body.len()).unwrap();
        socket.write_all(body).unwrap();
        let mut bytes = vec![];
        socket.read_to_end(&mut bytes).unwrap();
        let end = bytes.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let status = std::str::from_utf8(&bytes[..end])
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        (status, bytes.split_off(end + 4))
    }

    fn stage(&self, op: &str, query: &[u8]) -> (u16, Vec<u8>) {
        self.request(
            "POST",
            &format!("/spaces/{}/peers/{}/{op}", hex(&SPACE), key(2).did()),
            query,
        )
    }

    fn rows(&self, op: &str, query: &[u8]) {
        let (status, bytes) = self.stage(op, query);
        assert_eq!(status, 200, "{op}");
        let image = RemoteStageResponse::decode(&bytes).unwrap();
        assert_eq!(image.source_space, SOURCE);
        assert_eq!(image.resource, RESOURCE);
        assert_eq!(image.rows.len(), 2);
        for (row, expected) in image.rows.iter().zip([2, 3]) {
            assert_eq!(row.id.as_bytes(), &[expected; 32]);
            assert_eq!(row.fields[&fixture::KEY].value, Some(Stored::Int(42)));
        }
    }
}

fn signed(viewer: u8, source: u8) -> Vec<u8> {
    let stage = RemoteStageRequest {
        source_space: SOURCE,
        generation: 0,
        export_view: fixture::VIEW,
        parameters: BTreeMap::from([(
            ParameterId(1),
            RemoteField {
                value: Some(Stored::Int(42)),
                labels: vec![FactoredLabel::try_from(Label::default()).unwrap().into()],
                references: BTreeMap::new(),
                wrapped: false,
            },
        )]),
        projected_fields: [fixture::KEY].into(),
        window: 2,
        viewer_clearance: GRANT,
    };
    let until = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 120_000;
    Query::sign(
        stage,
        RESOURCE,
        until,
        &key(viewer),
        key(source).did(),
        key(1).did(),
    )
    .unwrap()
    .submission()
    .unwrap()
}

fn receive(socket: &mut WebSocket<std::net::TcpStream>) -> Control {
    let Message::Binary(bytes) = socket.read().unwrap() else {
        panic!("Expected session control")
    };
    Control::decode(&bytes).unwrap()
}

fn delegated(
    reader: &Server,
    delegation: &Delegation,
) -> (WebSocket<std::net::TcpStream>, Control) {
    use commonfabric_core_server::{auth::PROTOCOL, lifecycle::open_bytes};
    let tcp = std::net::TcpStream::connect(reader.http).unwrap();
    tcp.set_read_timeout(Some(LIMIT)).unwrap();
    let mut request = format!("ws://{}/ws", reader.http)
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (mut socket, _) = client(request, tcp).unwrap();
    let Control::Challenge {
        nonce, identity, ..
    } = receive(&mut socket)
    else {
        panic!("Expected challenge")
    };
    assert_eq!(identity, key(1).did().as_str());
    let open = Control::Open(Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce: [7; 16],
        signing_key: key(8).did().to_string(),
        signature: key(8)
            .try_sign(&open_bytes(&nonce, &identity, &reader.http.to_string()))
            .unwrap()
            .to_vec(),
        chain: vec![delegation.encode().unwrap()],
        scope: None,
        client: None,
    });
    socket
        .send(Message::Binary(open.encode().unwrap().into()))
        .unwrap();
    let reply = receive(&mut socket);
    (socket, reply)
}

fn check_home(reader: &Server) {
    let record = |target| {
        let proof = Revocation::sign(&key(3), key(3).did().clone(), target).unwrap();
        let path = format!("/peers/{}/revocations/0", key(2).did());
        assert_eq!(
            reader.request("POST", &path, &proof.encode().unwrap()).0,
            200
        );
    };
    // The first acknowledgment establishes a current home lease.
    record(Target::Delegate(key(9).did().clone()));
    let delegation = Delegation::issue(
        &key(3),
        key(8).did().clone(),
        Kind::Represents,
        Scope::ALL,
        0,
        None,
    )
    .unwrap();
    let (mut session, reply) = delegated(reader, &delegation);
    assert!(matches!(reply, Control::Welcome { .. }), "{reply:?}");
    record(Target::Id(delegation.id));
    assert!(matches!(
        receive(&mut session),
        Control::Closing {
            reason: Closing::Authority,
            ..
        }
    ));
    assert!(matches!(
        delegated(reader, &delegation).1,
        Control::Refused {
            reason: Refused::Authentication,
            ..
        }
    ));
}

fn address() -> SocketAddr {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
}

#[test]
fn stock_servers_push_down_reconnect_and_revoke_a_grant() {
    exercise(&format!("grants/{}", hex(&GRANT)), true)
}

#[test]
fn stock_servers_revoke_membership_and_close_delegated_sessions() {
    exercise(&format!("members/{}", key(3).did()), false)
}

fn exercise(target: &str, restart: bool) {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    fs::write(b.path().join("revocations"), "[]").unwrap();
    let source = populate(&b.path().join("export.sqlite"));
    let mut secret = [0; 32];
    getrandom::fill(&mut secret).unwrap();
    let addr_a = address();
    let addr_b = address();
    for (root, n, other) in [(a.path(), 1, 2), (b.path(), 2, 1)] {
        fs::create_dir(root.join("public")).unwrap();
        fs::write(root.join("seed"), [n; 32]).unwrap();
        fs::write(root.join("pair"), secret).unwrap();
        let mut config = json!({
            "listen":"127.0.0.1:0","static_dir":"public","database":"local.sqlite",
            "space":hex(&SPACE),"server":key(n).did().to_string(),
            "principals":[key(3).did().to_string(),key(4).did().to_string(),key(5).did().to_string()],
            "peer_homes":[{"issuer":key(3).did().to_string(),"peer":key(other).did().to_string(),"generation":0}],
            "peer_socket":true,"peer_secrets":{(key(other).did().to_string()):"pair"}
        });
        if n == 1 && restart {
            let plan = fixture::fixture();
            let hash = hex(&executable_hash(&plan).unwrap().0);
            fs::write(
                root.join(format!("{hash}.plan")),
                encode_executable(&plan).unwrap(),
            )
            .unwrap();
            let object = config.as_object_mut().unwrap();
            object.remove("space");
            object.remove("database");
            config["plans_dir"] = json!(".");
            config["spaces"] =
                json!([{"space_id":hex(&SPACE),"plan_hash":hash,"sqlite_path":"local.sqlite"}]);
        }
        if n == 2 {
            config["peer_homes"][0]["journal"] = json!("revocations");
            config["peer_listen"] = json!(addr_b);
            config["known_peers"] = json!({(key(1).did().to_string()):addr_a});
            config["peer_exports"] = json!([{
                "space_id":hex(&SOURCE),"plan_hash":hex(&source.0),"sqlite_path":"export.sqlite",
                "peer":key(1).did().to_string(),"resource":hex(&RESOURCE),"grant":hex(&GRANT),
                "view":fixture::VIEW.0,"index":1,"parameters":[1]
            }]);
        }
        fs::write(root.join("config.json"), config.to_string()).unwrap();
    }
    let provider = Server::start(b.path(), &[]);
    let reader = Server::start(
        a.path(),
        &[
            "--peer-listen".into(),
            addr_a.to_string(),
            "--peer".into(),
            format!("{}={addr_b}", key(2).did()),
        ],
    );
    let q = signed(3, 2);
    assert_eq!(
        reader
            .request(
                "POST",
                &format!("/spaces/{}/peers/{}/read", hex(&SPACE), key(6).did()),
                &q
            )
            .0,
        403
    );
    reader.rows("read", &q);
    for denied in [signed(4, 2), signed(5, 2), signed(3, 4)] {
        assert_eq!(reader.stage("read", &denied).0, 403);
    }
    let provider = if restart {
        reader.rows("subscribe", &q);
        provider.stop();
        reader.rows("mirror", &q);
        let config_path = b.path().join("config.json");
        let original = fs::read(&config_path).unwrap();
        let mut replacement: serde_json::Value = serde_json::from_slice(&original).unwrap();
        replacement["server"] = json!(key(6).did().to_string());
        fs::write(&config_path, replacement.to_string()).unwrap();
        fs::write(b.path().join("seed"), [6; 32]).unwrap();
        let wrong = Server::start(b.path(), &[]);
        // Even a valid proof for the replacement server cannot change A's pin.
        assert_eq!(reader.stage("read", &signed(3, 6)).0, 403);
        wrong.stop();
        fs::write(&config_path, original).unwrap();
        fs::write(b.path().join("seed"), [2; 32]).unwrap();
        let restarted = Server::start(b.path(), &[]);
        reader.rows("read", &q);
        restarted
    } else {
        provider
    };
    reader.rows("subscribe", &q);
    reader.rows("mirror", &q);
    assert_eq!(reader.stage("fence", &q).0, 200);
    assert_eq!(
        provider
            .request(
                "DELETE",
                &format!("/exports/{}/{target}", hex(&SOURCE)),
                &[]
            )
            .0,
        200
    );
    assert_eq!(reader.stage("mirror", &q).0, 503);
    assert_eq!(reader.stage("read", &q).0, 403);
    assert_eq!(reader.stage("fence", &q).0, 403);
    provider.stop();
    let provider = Server::start(b.path(), &[]);
    assert_eq!(reader.stage("read", &q).0, 403);
    if !restart {
        check_home(&reader);
    }
    reader.stop();
    provider.stop();
}
