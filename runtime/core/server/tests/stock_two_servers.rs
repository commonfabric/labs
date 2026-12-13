//! Exercises stock peer deployments through both CRAB and the native operator socket.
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
    os::unix::{net::UnixStream, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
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

fn exported() -> ExecutablePlan {
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
    let name = |s: &str| ExportName {
        current: s.into(),
        former: Default::default(),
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
    plan
}

fn populate(path: &Path) -> PlanHash {
    let plan = exported();
    let relation = RelationKey {
        lineage: plan.header.lineage,
        relation: fixture::REL,
    };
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

#[derive(Debug, PartialEq)]
enum PeerWork {
    Decoded(u64),
    Pushed(usize),
    ExecutionLimit,
}

struct Server {
    child: Child,
    socket: PathBuf,
    http: SocketAddr,
    work: mpsc::Receiver<PeerWork>,
    stderr: mpsc::Receiver<String>,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start(root: &Path, args: &[String]) -> Self {
        Self::launch(root, args, true)
    }

    fn launch(root: &Path, args: &[String], native: bool) -> Self {
        let child = Command::new(env!("CARGO_BIN_EXE_commonfabric-row-server"))
            .current_dir(root)
            .args(args)
            .arg("config.json")
            .env("CF_ROW_SIGNING_SEED_FILE", "seed")
            .env_remove("CF_ROW_AUTHORITY")
            .env("CF_ROW_PEER_WORK", "1")
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (report, work) = mpsc::channel();
        let (log, stderr) = mpsc::channel();
        let mut server = Self {
            work,
            stderr,
            child,
            socket: PathBuf::new(),
            http: ([127, 0, 0, 1], 0).into(),
        };
        let err = server.child.stderr.take().unwrap();
        let (send, recv) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut address = None;
            let mut output = String::new();
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                output.push_str(&line);
                output.push('\n');
                if let Some(count) = line.strip_prefix("Peer stage rows_decoded=") {
                    let _ = report.send(PeerWork::Decoded(count.parse().unwrap()));
                    continue;
                }
                if let Some(count) = line.strip_prefix("Peer push rows=") {
                    let _ = report.send(PeerWork::Pushed(count.parse().unwrap()));
                    continue;
                }
                if line.starts_with("Execution refused ") && line.ends_with(" error=Limit") {
                    let _ = report.send(PeerWork::ExecutionLimit);
                }
                eprintln!("{line}");
                if let Some(addr) = line.strip_prefix("Compiled-row server listening on ") {
                    let bound = addr.parse().unwrap();
                    address = Some(bound);
                    if !native {
                        let _ = send.send((PathBuf::new(), bound));
                    }
                }
                if let Some(path) = line.strip_prefix("Native peer socket ") {
                    let _ = send.send((PathBuf::from(path), address.unwrap()));
                }
            }
            let _ = log.send(output);
        });
        (server.socket, server.http) = recv.recv_timeout(LIMIT).expect("stock server startup");
        server
    }

    fn next_work(&self) -> PeerWork {
        self.work.recv_timeout(LIMIT).expect("Peer work report")
    }

    fn stop(mut self, role: &str) {
        assert!(
            Command::new("kill")
                .args(["-TERM", &self.child.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
        let status = self.child.wait().unwrap();
        assert!(
            status.success(),
            "{role} exited after SIGTERM with code {:?}, signal {:?}\nstderr:\n{}",
            status.code(),
            status.signal(),
            self.stderr.recv().unwrap_or_default()
        );
        assert!(self.socket.as_os_str().is_empty() || !self.socket.exists());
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
    signed_window(viewer, source, 2)
}

fn signed_window(viewer: u8, source: u8, window: u32) -> Vec<u8> {
    signed_parameter(viewer, source, window, ParameterId(1), Stored::Int(42))
}

fn signed_parameter(
    viewer: u8,
    source: u8,
    window: u32,
    id: ParameterId,
    value: Stored,
) -> Vec<u8> {
    let stage = RemoteStageRequest {
        source_space: SOURCE,
        generation: 0,
        export_view: fixture::VIEW,
        parameters: BTreeMap::from([(
            id,
            RemoteField {
                value: Some(value),
                labels: vec![FactoredLabel::try_from(Label::default()).unwrap().into()],
                references: BTreeMap::new(),
                wrapped: false,
            },
        )]),
        projected_fields: [fixture::KEY].into(),
        window,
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
        provider.stop("provider");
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
        wrong.stop("replacement provider");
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
    let second = signed_window(3, 2, 1);
    assert_eq!(reader.stage("subscribe", &second).0, 200);
    let (status, bytes) = reader.stage("mirror", &second);
    assert_eq!(status, 200);
    assert_eq!(RemoteStageResponse::decode(&bytes).unwrap().rows.len(), 1);
    reader.rows("mirror", &q);
    assert_eq!(reader.stage("release", &second).0, 200);
    assert_ne!(reader.stage("mirror", &second).0, 200);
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
    provider.stop("provider");
    let provider = Server::start(b.path(), &[]);
    assert_eq!(reader.stage("read", &q).0, 403);
    if !restart {
        check_home(&reader);
    }
    reader.stop("reader");
    provider.stop("provider");
}

mod application {
    use super::*;
    use commonfabric_core_exec::{Datum, Value, client::Event};
    use commonfabric_core_kernel::LabelDictionary;
    use commonfabric_core_server::{
        auth::did,
        protocol::{
            ClientMessage, ReadOptions, Resolve, Resolved, ResolvedMessage, ServerMessage,
            SubscribeMessage, UnsubscribeMessage, ViewWindow,
        },
    };

    type Socket = WebSocket<std::net::TcpStream>;
    const SECOND: Key = [9; 32];

    fn provider_plan() -> ExecutablePlan {
        let mut plan = exported();
        let TypeDef::Row { fields } = &mut plan.types[fixture::ROW.0 as usize] else {
            panic!()
        };
        fields.insert(fixture::COUNT, fixture::field(fixture::INT));
        let relation = plan.relations.get_mut(&fixture::REL).unwrap();
        relation
            .fields
            .insert(fixture::COUNT, relation.fields[&fixture::KEY].clone());
        let output = plan.interface.outputs.get_mut(&fixture::VIEW).unwrap();
        let mut column = output.fields[&ExportFieldId(1)].clone();
        column.name.current = "second".into();
        column.field = fixture::COUNT;
        output.fields.insert(ExportFieldId(2), column);
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW)
            .arguments
            .insert(
                fixture::COUNT,
                EventArgument::Constant {
                    value: ConstantId(0),
                },
            );
        plan
    }

    fn consumer_plan() -> ExecutablePlan {
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        for (n, row_type) in [(0, fixture::ROW), (1, fixture::GROUP)] {
            let ty = TypeId(plan.types.len() as u32);
            plan.types.push(TypeDef::Reference {
                kind: RefKind::Collection { row_type },
            });
            let mut query = plan.queries[&QueryId(1)].clone();
            query.inputs.clear();
            query.nodes.clear();
            let mut sources = vec![];
            for i in 0..2 {
                let input = InputId(n * 2 + i);
                plan.inputs.insert(
                    input,
                    InputDef {
                        ty,
                        kind: InputKind::Reference {
                            reads: Default::default(),
                            writes: Default::default(),
                        },
                        wish: None,
                        scope: None,
                        requires_integrity: None,
                        default: None,
                    },
                );
                query.inputs.insert(ViewInput::Binding { input });
                query.nodes.push(QueryNode {
                    row_type,
                    operator: Operator::Input {
                        input,
                        arguments: Default::default(),
                    },
                });
                sources.push(QueryEdge {
                    node: NodeId(i),
                    row_type,
                });
            }
            query.nodes.push(QueryNode {
                row_type,
                operator: Operator::Union { sources },
            });
            query.output = QueryEdge {
                node: NodeId(2),
                row_type,
            };
            query.identity = ElementIdentity::Untraced;
            let mut view = plan.views[&fixture::VIEW].clone();
            view.query = QueryId(n + 2);
            view.row_type = row_type;
            view.inputs = query.inputs.clone();
            if n == 1 {
                view.template = None;
                let mut output = provider_plan()
                    .interface
                    .outputs
                    .remove(&fixture::VIEW)
                    .unwrap();
                output.row_type = row_type;
                plan.interface.outputs.insert(ViewId(n), output);
            }
            plan.queries.insert(view.query, query);
            plan.views.insert(ViewId(n), view);
        }
        plan
    }

    fn parameterized_consumer() -> ExecutablePlan {
        let mut plan = consumer_plan();
        let signature = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Signature {
            parameters: vec![fixture::INT],
            result: fixture::ROW,
        });
        let input = InputId(0);
        let binding = plan.inputs.get_mut(&input).unwrap();
        plan.types[binding.ty.0 as usize] = TypeDef::Reference {
            kind: RefKind::Query { signature },
        };
        let parameter = |id| Parameter {
            id: ParameterId(id),
            ty: fixture::INT,
            source: ParameterSource::Caller,
        };
        binding.kind = InputKind::Query {
            parameters: vec![parameter(1)],
        };
        plan.inputs.remove(&InputId(1));
        let view = plan.views.get_mut(&fixture::VIEW).unwrap();
        let query = plan.queries.get_mut(&view.query).unwrap();
        query.parameters = vec![parameter(0)];
        query.inputs = [ViewInput::Binding { input }].into();
        view.inputs = query.inputs.clone();
        query.nodes = vec![QueryNode {
            row_type: fixture::ROW,
            operator: Operator::Input {
                input,
                arguments: [(
                    ParameterId(1),
                    QueryArgument::Parameter { id: ParameterId(0) },
                )]
                .into(),
            },
        }];
        query.output.node = NodeId(0);
        plan
    }

    /// Seeds two fixed matches between unrelated keys in the declared index.
    fn seed(store: &mut Store, plan: &ExecutablePlan, count: usize) {
        let relation = RelationKey {
            lineage: plan.header.lineage,
            relation: fixture::REL,
        };
        store.install_plan(plan).unwrap();
        for start in (0..count).step_by(100) {
            store
                .write(|w| {
                    for i in start..count.min(start + 100) {
                        let mut id = [0; 32];
                        id[..8].copy_from_slice(&(i as u64 + 1).to_be_bytes());
                        let value = match i {
                            0 | 1 => 10007,
                            n if n % 2 == 0 => -(n as i64),
                            n => 20000 + n as i64,
                        };
                        w.upsert(
                            relation,
                            &Row {
                                id,
                                partition: 0,
                                owner: [20; 32],
                                issuer: None,
                                labels: Default::default(),
                                expiry: None,
                                version: 0,
                                // A live append assigns dense occurrence positions.
                                // Seed them so only the new row needs a write.
                                occurrence: Some((i as u64).to_be_bytes().to_vec()),
                                fields: [
                                    (fixture::KEY.0, Stored::Int(value)),
                                    (fixture::COUNT.0, Stored::Int(20007)),
                                ]
                                .into(),
                                field_labels: Default::default(),
                                reference_labels: Default::default(),
                                visibility: [(Index::Owner, 0), (Index::Declared(1), 0)].into(),
                            },
                        )?;
                    }
                    Ok(())
                })
                .unwrap();
        }
    }

    fn configure(
        root: &Path,
        server: u8,
        peer_addr: SocketAddr,
        addr: SocketAddr,
        scale: Option<usize>,
    ) -> (PlanHash, Vec<Key>) {
        let other = 3 - server;
        let plan = match (server, scale) {
            (1, Some(_)) => parameterized_consumer(),
            (1, None) => consumer_plan(),
            _ => provider_plan(),
        };
        let hash = executable_hash(&plan).unwrap();
        let bytes = encode_executable(&plan).unwrap();
        commonfabric_core_exec::InstalledPlan::install(&bytes, hash).unwrap();
        fs::create_dir(root.join("public")).unwrap();
        fs::write(root.join("seed"), [server; 32]).unwrap();
        fs::write(root.join("pair"), [71; 32]).unwrap();
        fs::write(root.join(format!("{}.plan", hex(&hash.0))), bytes).unwrap();
        let mut config = json!({
            "listen":"127.0.0.1:0","static_dir":"public","plans_dir":".",
            "server":key(server).did().to_string(),"peer_listen":addr,
            "principals":[key(3).did().to_string(),key(5).did().to_string()],
            "known_peers":{(key(other).did().to_string()):peer_addr},
            "peer_secrets":{(key(other).did().to_string()):"pair"},
            "spaces":[],"peer_inputs":[],"peer_exports":[]
        });
        let mut instances = vec![];
        for space in if server == 1 {
            vec![SPACE]
        } else if scale.is_some() {
            vec![SOURCE]
        } else {
            vec![SOURCE, SECOND]
        } {
            let path = format!("{}.sqlite", hex(&space));
            let mut store = Store::open(root.join(&path)).unwrap();
            instances.push(
                *store
                    .configured_instance(plan.header.lineage)
                    .unwrap()
                    .as_bytes(),
            );
            config["spaces"]
                .as_array_mut()
                .unwrap()
                .push(json!({"space_id":hex(&space),"plan_hash":hex(&hash.0),"sqlite_path":path}));
            if server == 2 {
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
                    .write(&mut store, |tx| {
                        tx.record_grant(Grant {
                            id: GRANT,
                            resource: RESOURCE,
                            kind: "read".into(),
                            grantee: Atom::User(key(3).did().to_string()),
                            deadline: None,
                        })
                    })
                    .unwrap();
                if let Some(count) = scale {
                    seed(&mut store, &plan, count);
                }
                config["peer_exports"].as_array_mut().unwrap().push(json!({
                    "space_id":hex(&space),"plan_hash":hex(&hash.0),"peer":key(1).did().to_string(),
                    "parameters": if scale.is_some() {vec![1]} else {vec![]},
                    "view":0,"index":1,"resource":hex(&RESOURCE),"grant":hex(&GRANT),"trust_sessions":true
                }));
            }
            store.park().unwrap();
        }
        if server == 1 {
            config["peer_socket"] = json!(scale.is_some());
            for input in 0..if scale.is_some() { 1 } else { 4 } {
                let source = if input % 2 == 0 { SOURCE } else { SECOND };
                config["peer_inputs"].as_array_mut().unwrap().push(json!({
                    "space_id":hex(&SPACE),"plan_hash":hex(&hash.0),"view":input/2,"input":input,
                    "peer":key(2).did().to_string(),"source_space":hex(&source),"generation":0,
                    "export_view":0,"resource":hex(&RESOURCE),"grant":hex(&GRANT)
                }));
            }
        }
        fs::write(root.join("config.json"), config.to_string()).unwrap();
        (hash, instances)
    }

    fn connect(server: &Server, viewer: u8) -> Socket {
        use commonfabric_core_server::{auth::PROTOCOL, lifecycle::open_bytes};
        let tcp = std::net::TcpStream::connect(server.http).unwrap();
        tcp.set_read_timeout(Some(LIMIT)).unwrap();
        let mut request = format!("ws://{}/ws", server.http)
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
            panic!()
        };
        let proof = key(viewer);
        let open = Control::Open(Open {
            kind: ClientKind::Row,
            understands: vec!["base".into()],
            requires: vec![],
            client_nonce: [11; 16],
            signing_key: proof.did().to_string(),
            signature: proof
                .try_sign(&open_bytes(&nonce, &identity, &server.http.to_string()))
                .unwrap()
                .to_vec(),
            chain: vec![],
            scope: None,
            client: None,
        });
        socket
            .send(Message::Binary(open.encode().unwrap().into()))
            .unwrap();
        assert!(matches!(receive(&mut socket), Control::Welcome { .. }));
        socket
    }

    fn next(socket: &mut Socket) -> ServerMessage {
        let Message::Binary(bytes) = socket.read().unwrap() else {
            panic!("expected binary delivery")
        };
        ServerMessage::decode(&bytes).unwrap()
    }

    fn subscribe(socket: &mut Socket, space: Key, instance: Key, view: u32) -> ServerMessage {
        read(socket, space, instance, view, 1, false, vec![])
    }

    fn read(
        socket: &mut Socket,
        space: Key,
        instance: Key,
        view: u32,
        request_id: u32,
        once: bool,
        parameters: Vec<u8>,
    ) -> ServerMessage {
        let message = SubscribeMessage {
            sub_id: 1,
            request_id,
            space: space.to_vec(),
            instance: instance.to_vec(),
            view,
            parameters,
            window: ViewWindow {
                cursor: vec![],
                count: 64,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
        };
        let options = ReadOptions {
            once,
            ..Default::default()
        };
        socket
            .send(Message::Binary(
                message.encode_read(&options).unwrap().into(),
            ))
            .unwrap();
        next(socket)
    }

    fn insert(server: &Server, space: Key, instance: Key, hash: PlanHash, n: u8) {
        let mut socket = connect(server, 5);
        // Resolve the writer's instance without subscribing to the full collection.
        let resolve = Resolve {
            request_id: 1,
            address: format!(
                "cf://{}/{}/cfrow1:{}",
                server.http,
                did(&space),
                hex(&instance)
            ),
        };
        socket
            .send(Message::Binary(resolve.encode().unwrap().into()))
            .unwrap();
        let Message::Binary(bytes) = socket.read().unwrap() else {
            panic!("Expected instance resolution")
        };
        assert!(matches!(
            ResolvedMessage::decode(&bytes).unwrap().result,
            Resolved::Found { entity, .. } if entity == instance
        ));
        let datum = |value| Datum::new(Value::Int(value), LabelDictionary::new().public());
        let event = Event {
            subscription: 1,
            id: vec![n; 32],
            space: space.to_vec(),
            instance: instance.to_vec(),
            plan: hash,
            handler: fixture::HANDLER,
            target: None,
            causes: Default::default(),
            session_values: Default::default(),
            created_at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as f64,
            owning_row: None,
            arguments: [(0, datum(10000 + n as i64)), (1, datum(20000 + n as i64))].into(),
            dependencies: vec![],
        };
        let bytes = commonfabric_core_abi::Core::encode_event(&event).unwrap();
        socket.send(Message::Binary(bytes.into())).unwrap();
        let ServerMessage::Frame(f) = next(&mut socket) else {
            panic!()
        };
        assert!(
            matches!(
                f.outcomes[0].kind,
                commonfabric_core_server::protocol::Outcome::Committed { .. }
            ),
            "{f:?}"
        );
    }

    fn rows(message: ServerMessage, sequence: u64, wide: bool, expected: &[u8]) {
        let delta = matches!(message, ServerMessage::Frame(_));
        let encoded = match message {
            ServerMessage::First(f) => {
                assert_eq!(f.seq, sequence);
                assert_eq!(f.sub_id, 1);
                f.rows
            }
            ServerMessage::Frame(mut f) => {
                assert_eq!(f.seq, sequence);
                assert_eq!(f.deltas.len(), 1);
                assert_eq!(f.deltas[0].sub_id, 1);
                f.deltas.remove(0).delta
            }
            other => panic!("expected view delivery, got {other:?}"),
        };
        // Decode every projected column, including the public class dictionary.
        // A value occurring in an identifier or an extra row cannot satisfy this check.
        fn take<const N: usize>(input: &mut &[u8]) -> [u8; N] {
            let mut bytes = [0; N];
            input.read_exact(&mut bytes).unwrap();
            bytes
        }
        fn word(input: &mut &[u8]) -> u32 {
            u32::from_le_bytes(take(input))
        }
        let mut data = encoded.as_slice();
        assert_eq!(word(&mut data), u32::from(delta));
        if delta {
            assert_eq!(take(&mut data), [3]);
        }
        assert_eq!(word(&mut data), 1);
        assert_eq!(word(&mut data), u32::from(wide));
        assert_eq!(word(&mut data), 0);
        let mut classes = 0;
        let mut label = |data: &mut &[u8]| {
            let id = word(data);
            assert!(id <= classes);
            if id == classes {
                classes += 1;
                let size = word(data) as usize;
                *data = &data[size..];
            }
        };
        let mut rows = Vec::new();
        for _ in 0..word(&mut data) {
            let [tag] = take(&mut data);
            if tag == 3 {
                label(&mut data);
                continue;
            }
            take::<32>(&mut data);
            if tag == 1 {
                word(&mut data);
                continue;
            }
            assert_eq!(tag, 2);
            if take::<1>(&mut data) == [1] {
                label(&mut data);
            }
            let mut row = BTreeMap::new();
            for _ in 0..word(&mut data) {
                let field = FieldId(word(&mut data));
                assert_eq!(take(&mut data), [1, 0, 1, 2]);
                let value = i64::from_le_bytes(take(&mut data));
                assert!(row.insert(field, value).is_none());
                assert_eq!(word(&mut data), 1);
                label(&mut data);
                assert_eq!(word(&mut data), 0);
            }
            rows.push(row);
        }
        assert!(data.is_empty());
        rows.sort();
        let mut want: Vec<_> = expected
            .iter()
            .map(|&n| {
                let mut values = BTreeMap::from([(fixture::KEY, 10000 + i64::from(n))]);
                if wide {
                    values.insert(fixture::COUNT, 20000 + i64::from(n));
                }
                values
            })
            .collect();
        want.sort();
        assert_eq!(rows, want);
    }

    /// Counts both directions of the stock connection, including framing and
    /// authentication. A completed empty read separates setup from the sample.
    fn meter(target: SocketAddr) -> (SocketAddr, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let bytes = Arc::new(AtomicUsize::new(0));
        let counter = bytes.clone();
        std::thread::spawn(move || {
            let (a, _) = listener.accept().unwrap();
            let b = std::net::TcpStream::connect(target).unwrap();
            a.set_nodelay(true).unwrap();
            b.set_nodelay(true).unwrap();
            for (mut from, mut to) in [(a.try_clone().unwrap(), b.try_clone().unwrap()), (b, a)] {
                let counter = counter.clone();
                std::thread::spawn(move || {
                    let mut buf = [0; 16384];
                    while let Ok(n) = from.read(&mut buf) {
                        if n == 0 {
                            break;
                        }
                        counter.fetch_add(n, Ordering::Relaxed);
                        if to.write_all(&buf[..n]).is_err() {
                            break;
                        }
                    }
                    let _ = to.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        (address, bytes)
    }

    #[test]
    fn accepts_sigterm_as_soon_as_the_server_announces_its_address() {
        let dir = tempfile::tempdir().unwrap();
        configure(dir.path(), 2, address(), ([127, 0, 0, 1], 0).into(), None);
        Server::launch(dir.path(), &[], false).stop("provider");
    }

    #[test]
    fn m10_3_stock_live_index_seeks_two_rows_at_both_scales() {
        use PeerWork::{Decoded, Pushed};

        let mut baseline = None;
        let query = signed_parameter(3, 2, 64, ParameterId(1), Stored::Int(10007));
        for count in [100, 10_000] {
            let a = tempfile::tempdir().unwrap();
            let b = tempfile::tempdir().unwrap();
            let aa = address();
            let bb = address();
            let (proxy, bytes) = meter(bb);
            let (_, consumer) = configure(a.path(), 1, proxy, aa, Some(count));
            let (hash, source) = configure(b.path(), 2, aa, bb, Some(count));
            let provider = Server::launch(b.path(), &[], false);
            let reader = Server::start(a.path(), &[]);
            let (status, body) = reader.stage("read", &signed(3, 2));
            assert_eq!(status, 200);
            assert!(RemoteStageResponse::decode(&body).unwrap().rows.is_empty());
            assert_eq!(provider.next_work(), Decoded(0));

            bytes.store(0, Ordering::Relaxed);
            let start = Instant::now();
            let (status, body) = reader.stage("read", &query);
            let elapsed = start.elapsed();
            let wire_bytes = bytes.load(Ordering::Relaxed);
            assert_eq!(status, 200);
            let image = RemoteStageResponse::decode(&body).unwrap();
            assert_eq!(image.rows.len(), 2);
            for (i, row) in image.rows.iter().enumerate() {
                assert_eq!(row.fields[&fixture::KEY].value, Some(Stored::Int(10007)));
                assert_eq!(&row.id.as_bytes()[..8], &(i as u64 + 1).to_be_bytes());
            }
            let Decoded(decoded) = provider.next_work() else {
                panic!("Expected indexed stage read")
            };
            assert_eq!(decoded, 2);
            assert!(wire_bytes > 0);
            assert_eq!(*baseline.get_or_insert(wire_bytes), wire_bytes);
            if count == 100 {
                assert!(matches!(
                    subscribe(&mut connect(&reader, 3), SPACE, consumer[0], 0),
                    ServerMessage::Refusal(_)
                ));
                for invalid in [
                    signed_parameter(3, 2, 64, ParameterId(0), Stored::Int(10007)),
                    signed_parameter(3, 2, 64, ParameterId(1), Stored::Bool(true)),
                ] {
                    assert_eq!(reader.stage("read", &invalid).0, 403);
                }
            }
            let mut socket = connect(&reader, 3);
            let params = [1u32.to_le_bytes().as_slice(), &[2], &10007i64.to_le_bytes()].concat();
            let first = read(&mut socket, SPACE, consumer[0], 0, 1, false, params);
            assert!(matches!(first, ServerMessage::First(_)));
            rows(first, 1, false, &[7, 7]);
            assert_eq!(provider.next_work(), Decoded(2));
            insert(&provider, SOURCE, source[0], hash, 8);
            // Wait for the unchanged projection to advance on the same lease.
            assert_eq!(provider.next_work(), Decoded(2));
            assert_eq!(provider.next_work(), Pushed(2));
            insert(&provider, SOURCE, source[0], hash, 7);
            assert_eq!(provider.next_work(), Decoded(3));
            assert_eq!(provider.next_work(), Pushed(3));
            let update = next(&mut socket);
            assert!(matches!(update, ServerMessage::Frame(_)));
            rows(update, 2, false, &[7]);
            println!(
                "{}",
                json!({
                    "milestone":"M10.3", "rows":count, "rows_decoded":decoded,
                    "wire_bytes":wire_bytes, "elapsed_us":elapsed.as_micros(),
                    "live_pushes":2, "live_records":3,
                    "plan":"hand-built", "source":"seeded", "processes":2, "records":image.rows.len()
                })
            );
            drop(socket);
            reader.stop("reader");
            provider.stop("provider");
        }
    }

    #[test]
    fn one_stock_connection_serves_an_independent_read_while_a_space_wakes() {
        use commonfabric_core_server::peers::Peer;

        let dir = tempfile::tempdir().unwrap();
        let addr = address();
        let (hash, instances) = configure(dir.path(), 2, address(), addr, None);
        let provider = Server::launch(dir.path(), &[], false);
        insert(&provider, SECOND, instances[1], hash, 7);

        let mut stream = std::net::TcpStream::connect(addr).unwrap();
        stream.write_all(&key(1).did().digest()).unwrap();
        let (peer, _incoming) = Peer::open(
            stream,
            key(1).into(),
            key(2).did().clone(),
            &[71; 32],
            LIMIT,
        )
        .unwrap();
        let query = |space| {
            Query::sign(
                RemoteStageRequest {
                    source_space: space,
                    generation: 0,
                    export_view: fixture::VIEW,
                    parameters: BTreeMap::new(),
                    projected_fields: [fixture::KEY].into(),
                    window: 2,
                    viewer_clearance: GRANT,
                },
                RESOURCE,
                (SystemTime::now().duration_since(UNIX_EPOCH).unwrap() + LIMIT).as_millis() as u64,
                &key(3),
                peer.remote(),
                peer.local(),
            )
            .unwrap()
        };
        // The writer can open the FIFO only once the first read is inside
        // wake. Hold the journal until the other space has returned its row.
        let journal = dir.path().join(format!("{}.sqlite.ingress", hex(&SOURCE)));
        let bound = if journal.exists() {
            let bytes = fs::read(&journal).unwrap();
            fs::remove_file(&journal).unwrap();
            bytes
        } else {
            0u64.to_le_bytes().to_vec()
        };
        assert!(
            Command::new("mkfifo")
                .arg(&journal)
                .status()
                .unwrap()
                .success()
        );
        let (send, opened) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(fs::OpenOptions::new().write(true).open(journal).unwrap());
        });
        // A single batch fills the host's sixteen shared worker slots if
        // requests waiting for the same space each occupy a worker.
        let slow = vec![query(SOURCE); 17];
        let fast = query(SECOND);
        std::thread::scope(|scope| {
            let batch = scope.spawn(|| peer.fanout(&slow).unwrap());
            let mut pipe = opened.recv_timeout(LIMIT).expect("source wake");
            let image = peer.read(&fast).unwrap();
            assert_eq!(image.source_space, SECOND);
            assert_eq!(image.rows.len(), 1);
            assert_eq!(
                image.rows[0].fields[&fixture::KEY].value,
                Some(Stored::Int(10007))
            );
            pipe.write_all(&bound).unwrap();
            drop(pipe);
            let replies = batch.join().unwrap();
            assert_eq!(replies.len(), slow.len());
            for reply in replies {
                let image = reply.unwrap();
                assert_eq!(image.source_space, SOURCE);
                assert!(image.rows.is_empty());
            }
        });
        provider.stop("provider");
    }

    #[test]
    fn compiled_union_follows_both_writers_and_independent_projections_across_restart() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let aa = address();
        let bb = address();
        let (_, consumer) = configure(a.path(), 1, bb, aa, None);
        let (hash, source) = configure(b.path(), 2, aa, bb, None);
        let provider = Server::launch(b.path(), &[], false);
        let reader = Server::launch(a.path(), &[], false);
        insert(&provider, SOURCE, source[0], hash, 1);
        insert(&provider, SECOND, source[1], hash, 2);
        // The source owner has no grant for this projection.
        assert!(matches!(
            subscribe(&mut connect(&reader, 5), SPACE, consumer[0], 0),
            ServerMessage::Refusal(_)
        ));
        let mut narrow = connect(&reader, 3);
        rows(
            subscribe(&mut narrow, SPACE, consumer[0], 0),
            1,
            false,
            &[1, 2],
        );
        let mut wide = connect(&reader, 3);
        rows(
            subscribe(&mut wide, SPACE, consumer[0], 1),
            1,
            true,
            &[1, 2],
        );
        insert(&provider, SOURCE, source[0], hash, 3);
        rows(next(&mut narrow), 2, false, &[3]);
        rows(next(&mut wide), 2, true, &[3]);
        narrow
            .send(Message::Binary(
                ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 1 })
                    .encode()
                    .unwrap()
                    .into(),
            ))
            .unwrap();
        insert(&provider, SECOND, source[1], hash, 4);
        rows(next(&mut wide), 3, true, &[4]);
        // Reuse the released ID on the original socket. A late push from
        // either previous subscription would precede the next baseline.
        let once = read(&mut narrow, SPACE, consumer[0], 0, 2, true, vec![]);
        assert!(matches!(once, ServerMessage::First(ref f) if f.request_id == 2));
        rows(once, 3, false, &[1, 2, 3, 4]);
        provider.stop("provider");
        let provider = Server::launch(b.path(), &[], false);
        insert(&provider, SOURCE, source[0], hash, 5);
        rows(next(&mut wide), 4, true, &[5]);
        insert(&provider, SECOND, source[1], hash, 6);
        rows(next(&mut wide), 5, true, &[6]);
        let again = read(&mut narrow, SPACE, consumer[0], 0, 3, true, vec![]);
        assert!(matches!(again, ServerMessage::First(ref f) if f.request_id == 3));
        rows(again, 4, false, &[1, 2, 3, 4, 5, 6]);
        drop((narrow, wide));
        reader.stop("reader");
        provider.stop("provider");
    }
}
