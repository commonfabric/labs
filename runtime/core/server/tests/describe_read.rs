//! Contract tests for structural reads over durable spaces and signed sockets.

#![cfg(not(target_arch = "wasm32"))]

#[path = "support/first_view.rs"]
mod first_view;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::{
    Core,
    describe::{Callable, Describe, Described, ExportKind, Type},
    resolve::{Kind, Resolved, ResolvedMessage},
    session::{ClientKind, Control, FIRST_VIEW},
};
use commonfabric_core_address::Authority;
use commonfabric_core_exec::roles::{Role, SpaceRoles, Subject};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::{
    auth::{Auth, did},
    http::serve_directory,
    lifecycle::{Features, Sessions},
    protocol::{
        ClientMessage, Positions, ReadOptions, ServerMessage, SubscribeMessage, UnsubscribeMessage,
        ViewWindow, WindowMessage,
    },
    resolve::{Resolver, SessionIds, space_instance},
};
use commonfabric_core_store::{
    binding::{Row, RowLabels, Store},
    events::PrincipalId,
    instances::Instance,
    labels::LabelStore,
    schema::{RelationKey, Value},
};
use first_view::engine_kind;
use futures_util::{SinkExt, StreamExt};
use socket::{LIMIT, Socket, key};
use std::net::SocketAddr;
use tokio::{net::TcpListener, sync::oneshot};
use tokio_tungstenite::tungstenite::Message;

const SPACE: [u8; 32] = [1; 32];
const REL: RelationKey = RelationKey {
    lineage: LineageId([1; 32]),
    relation: fixture::REL,
};

#[test]
fn shared_subscribe_vectors() {
    let file: serde_json::Value =
        serde_json::from_str(include_str!("../../abi/vectors/messages.json")).unwrap();
    for group in ["accepted", "skipped", "refused"] {
        for v in file["reads"][group].as_array().unwrap() {
            let bytes = hex::decode(v["hex"].as_str().unwrap()).unwrap();
            if bytes[5] != 0 {
                continue;
            }
            let decoded = ClientMessage::decode_read(&bytes);
            if group == "refused" {
                assert!(decoded.is_err(), "{v}");
                continue;
            }
            let (ClientMessage::Subscribe(m), o) = decoded.unwrap() else {
                panic!()
            };
            assert_eq!(
                o,
                ReadOptions {
                    generation: Some(8),
                    once: true,
                    projection: Some(vec![0, 4]),
                    rows: false,
                    row_image: None,
                    row_offer: None,
                }
            );
            assert_eq!(
                hex::encode(m.encode_read(&o).unwrap()),
                v.get("canonical").unwrap_or(&v["hex"]).as_str().unwrap()
            );
        }
    }
}

fn plan() -> ExecutablePlan {
    let mut p = fixture::fixture();
    fixture::scan_template(&mut p, fixture::REL, fixture::ROW);
    p
}

fn install(store: &mut Store, p: &ExecutablePlan) -> Instance {
    store.prepare_instances().unwrap();
    store.install_plan(p).unwrap();
    let root = Instance {
        id: store.configured_instance(p.header.lineage).unwrap(),
        owner: None,
        plan: executable_hash(p).unwrap(),
        lineage: p.header.lineage,
    };
    store
        .write(|w| {
            w.initialize_root(Some(PrincipalId([1; 32])))?;
            w.install_root_candidate(root)?;
            w.set_root(Some(root.id))
        })
        .unwrap();
    root
}

fn row_id(n: u32) -> [u8; 32] {
    let mut id = [7; 32];
    id[..4].copy_from_slice(&n.to_be_bytes());
    id
}

fn seed(store: &mut Store, n: u32, private: Option<i64>) -> u32 {
    let mut labels = LabelStore::open(store).unwrap();
    let indexes = store.indexes(REL).unwrap();
    let owner = *store
        .reader()
        .unwrap()
        .read(|s| s.root_instance())
        .unwrap()
        .unwrap()
        .id
        .as_bytes();
    let end = n + u32::from(private.is_some());
    let mut class = 0;
    for start in (0..end).step_by(250) {
        class = labels
            .write(store, |tx| {
                let public = tx.intern_class(Label::default())?;
                let secret = tx.intern_class(Label {
                    confidentiality: vec![vec![Atom::User(did(&[55; 32]))]],
                    ..Default::default()
                })?;
                for i in start..(start + 250).min(end) {
                    let id = row_id(i);
                    let existence = if i == n { secret } else { public };
                    let value = if i == n {
                        private.unwrap()
                    } else {
                        i64::from(i)
                    };
                    tx.upsert_row(
                        REL,
                        &Row {
                            id,
                            owner,
                            partition: 0,
                            issuer: None,
                            labels: RowLabels {
                                existence,
                                ..Default::default()
                            },
                            expiry: None,
                            version: 1,
                            occurrence: None,
                            fields: [(0, Value::Int(value))].into(),
                            field_labels: Default::default(),
                            reference_labels: Default::default(),
                            visibility: indexes.iter().map(|&i| (i, existence)).collect(),
                        },
                    )?;
                }
                Ok(secret)
            })
            .unwrap();
    }
    class
}

#[test]
fn t_read_2_role_and_existence_gate_the_interface_without_consulting_data() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("world")).unwrap();
    let mut p = plan();
    let mut ui = p.handlers[&fixture::HANDLER].clone();
    ui.exported_verb = None;
    p.handlers.insert(HandlerId(12), ui);
    let root = install(&mut store, &p);
    let request = Describe {
        request_id: 9,
        space: SPACE,
        instance: *root.id.as_bytes(),
    };
    let mut ids = SessionIds::default();
    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::new(store.members());
    let reader = |n| Resolver {
        verified: None,
        authority: &authority,
        roles: &roles,
        actor: PrincipalId([n; 32]),
        space: SPACE,
    };
    for (n, role) in [
        (1, Role::Owner),
        (2, Role::Writer),
        (3, Role::Reader),
        (4, Role::Sender),
    ] {
        store
            .set_member(Subject::Principal(reader(n).actor), Some(role))
            .unwrap();
    }
    assert!(
        reader(1)
            .describe(&store, &ids, &request, |_| true)
            .is_none()
    );
    ids.sent(SPACE, request.instance);
    assert!(
        reader(1)
            .describe(&store, &ids, &request, |_| false)
            .is_none()
    );
    assert!(
        reader(5)
            .describe(&store, &ids, &request, |_| true)
            .is_none()
    );
    let describe =
        |store: &Store, n| reader(n).describe(store, &ids, &request, |hash| hash == root.plan);
    for n in 1..=3 {
        let m = describe(&store, n).unwrap();
        assert_eq!(m.plan_hash, root.plan);
        assert_eq!(m.exports.len(), 2);
        let verb = m
            .exports
            .iter()
            .find(|e| e.kind == ExportKind::Verb)
            .unwrap();
        assert_eq!(verb.id, 0);
        assert_eq!(verb.name, "add");
        assert_eq!(
            verb.callable,
            Some(if n == 3 {
                Callable::DoesNotMeet
            } else {
                Callable::Meets
            })
        );
        assert!(matches!(verb.event, Some(Type::Record(_))));
    }
    assert!(describe(&store, 4).unwrap().exports.is_empty());
    let before = describe(&store, 2).unwrap().encode();
    let hidden = seed(&mut store, 3, Some(99));
    assert_eq!(before, describe(&store, 2).unwrap().encode());
    store.write(|w| w.label_instance(root.id, hidden)).unwrap();
    assert!(describe(&store, 2).is_none());
}

#[test]
fn t_read_1_row_is_a_scoped_reference_and_unreadable_equals_absent() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("world")).unwrap();
    let root = install(&mut store, &plan());
    seed(&mut store, 1, Some(99));
    let actor = PrincipalId([2; 32]);
    use commonfabric_core_store::members::{Role, Subject};
    store
        .set_member(Subject::Principal(actor), Some(Role::Owner))
        .unwrap();
    let roles = SpaceRoles::new(store.members());
    let r = Resolver {
        verified: None,
        authority: &Authority::new("host", None).unwrap(),
        space: SPACE,
        actor,
        roles: &roles,
    };
    let mut ids = SessionIds::default();
    let instance = *space_instance(&store).unwrap().as_bytes();
    ids.sent(SPACE, instance);
    assert!(r.row(&store, &ids, instance, row_id(0)).is_none());
    for n in 0..3 {
        ids.sent(SPACE, row_id(n));
    }
    let row = r.row(&store, &ids, instance, row_id(0)).unwrap();
    assert_eq!(row.plan_hash, root.plan);
    assert_eq!(row.fields[&0].0, Value::Int(0));
    assert_eq!(r.row(&store, &ids, instance, row_id(1)), None);
    assert_eq!(r.row(&store, &ids, instance, row_id(2)), None);
    let mut request = SubscribeMessage {
        sub_id: 1,
        request_id: 1,
        space: SPACE.to_vec(),
        instance: instance.to_vec(),
        view: commonfabric_core_server::describe::ROW,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 1,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
    };
    let reference = |n| {
        let mut bytes = 1u32.to_le_bytes().to_vec();
        bytes.push(5);
        bytes.extend(32u32.to_le_bytes());
        bytes.extend(row_id(n));
        bytes
    };
    request.parameters = reference(0);
    let (ClientMessage::Subscribe(mut query), options) =
        ClientMessage::decode_read(&request.encode_read(&once(Some(vec![0]))).unwrap()).unwrap()
    else {
        panic!()
    };
    assert_eq!(r.read_row(&store, &ids, &query, &options), Some(row));
    assert_eq!(
        r.read_row(&store, &ids, &query, &once(Some(vec![99]))),
        None
    );
    for parameter in [reference(1), reference(2), b"items".to_vec()] {
        query.parameters = parameter;
        assert_eq!(r.read_row(&store, &ids, &query, &options), None);
    }
    assert!(
        r.row(&store, &ids, *root.id.as_bytes(), row_id(0))
            .is_none()
    );
}

struct Server {
    sessions: Sessions,
    dir: tempfile::TempDir,
    addr: SocketAddr,
    instance: [u8; 32],
    hash: PlanHash,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
}

impl Server {
    async fn start(p: ExecutablePlan, n: u32, private: Option<i64>) -> Self {
        Self::run(tempfile::tempdir().unwrap(), p, n, private).await
    }

    async fn run(dir: tempfile::TempDir, p: ExecutablePlan, n: u32, private: Option<i64>) -> Self {
        let public = dir.path().join("public");
        std::fs::create_dir_all(&public).unwrap();
        let auth = Auth::new(key(99), Default::default()).unwrap();
        let sessions = auth.sessions();
        let instance = installed::root(dir.path(), 1, &key(1), &p);
        {
            let mut store = Store::open(installed::path(dir.path(), 1)).unwrap();
            seed(&mut store, n, private);
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            auth,
            dir.path().join("spaces"),
            Default::default(),
            commonfabric_core_server::compile::CompileConfig {
                mode: commonfabric_core_server::compile::CompileMode::InProcess,
                ..Default::default()
            },
            async {
                let _ = done.await;
            },
        ));
        Self {
            sessions,
            addr,
            instance,
            stop,
            task,
            dir,
            hash: executable_hash(&p).unwrap(),
        }
    }
    async fn connect(&self) -> Socket {
        self.connect_kind(ClientKind::Row).await
    }

    async fn connect_kind(&self, kind: ClientKind) -> Socket {
        self.connect_as(kind, 1).await
    }

    async fn connect_as(&self, kind: ClientKind, signer: u8) -> Socket {
        let (socket, reply) = self.open(kind, signer, &[]).await;
        assert!(
            matches!(reply, Control::Welcome { offers, .. } if !offers.iter().any(|name| name == FIRST_VIEW))
        );
        socket
    }

    async fn open(&self, kind: ClientKind, signer: u8, addresses: &[&[u8]]) -> (Socket, Control) {
        first_view::open(self.addr, self.instance, kind, signer, addresses).await
    }

    async fn opening(&self, signer: u8, target: &str) -> Socket {
        let address = format!("cf://{}/{}/{target}", self.addr, did(&installed::id(1)));
        let (socket, reply) = self
            .open(engine_kind(), signer, &[address.as_bytes()])
            .await;
        assert!(
            matches!(reply, Control::Welcome { offers, .. } if offers.iter().any(|name| name == FIRST_VIEW))
        );
        socket
    }

    async fn stop(self) -> tempfile::TempDir {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
        self.dir
    }
    fn describe(&self) -> Vec<u8> {
        Describe {
            space: installed::id(1),
            instance: self.instance,
            request_id: 11,
        }
        .encode()
        .unwrap()
    }
    fn request(&self, sub_id: u32) -> SubscribeMessage {
        SubscribeMessage {
            sub_id,
            request_id: 7,
            space: installed::id(1).to_vec(),
            instance: self.instance.to_vec(),
            view: 0,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 5,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
        }
    }
}

async fn exchange(s: &mut Socket, bytes: Vec<u8>) -> Vec<u8> {
    s.send(Message::Binary(bytes.into())).await.unwrap();
    receive(s).await
}

async fn receive(s: &mut Socket) -> Vec<u8> {
    tokio::time::timeout(LIMIT, s.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_data()
        .to_vec()
}

fn once(fields: Option<Vec<u32>>) -> ReadOptions {
    ReadOptions {
        once: true,
        projection: fields,
        ..Default::default()
    }
}

#[tokio::test]
async fn opening_an_engine_mounts_the_authorized_ui_in_session_order() {
    let server = Server::start(plan(), 1, None).await;
    let mut browser = server.opening(1, "~root").await;
    let resolved = ResolvedMessage::decode(&receive(&mut browser).await).unwrap();
    assert_eq!((resolved.seq, resolved.request_id), (1, 1));
    assert!(
        matches!(resolved.result, Resolved::Found { kind: Kind::Instance { .. }, entity, .. } if entity == server.instance)
    );
    let description = Described::decode(&receive(&mut browser).await).unwrap();
    assert_eq!((description.seq, description.request_id), (2, 2));
    assert_eq!(description.plan_hash, server.hash);
    let ServerMessage::First(first) = ServerMessage::decode(&receive(&mut browser).await).unwrap()
    else {
        panic!("Expected a mounted view")
    };
    assert_eq!((first.seq, first.request_id, first.sub_id), (3, 3, 65536));
    assert_ne!(first.dictionaries.plans, [0; 4]);
    let next = Described::decode(&exchange(&mut browser, server.describe()).await).unwrap();
    assert_eq!((next.seq, next.request_id), (4, 11));
    server.stop().await;
}

#[tokio::test]
async fn opening_an_explicit_presentation_mounts_its_declared_view() {
    let mut p = plan();
    p.interface
        .presentations
        .insert(fixture::VIEW, UiTarget::member("terminal").unwrap());
    let server = Server::start(p, 1, None).await;
    let mut browser = server.opening(1, "~root/%5BUI.terminal%5D").await;
    let resolved = ResolvedMessage::decode(&receive(&mut browser).await).unwrap();
    assert!(
        matches!(resolved.result, Resolved::Found {
        kind: Kind::Export { export, what: ExportKind::View }, ..
    } if export == fixture::VIEW.0),
        "{resolved:?}"
    );
    let description = Described::decode(&receive(&mut browser).await).unwrap();
    assert!(
        description
            .exports
            .iter()
            .any(|e| e.name == "[UI.terminal]")
    );
    assert!(!description.exports.iter().any(|e| e.name == "[UI]"));
    let ServerMessage::First(first) = ServerMessage::decode(&receive(&mut browser).await).unwrap()
    else {
        panic!("Expected a mounted presentation")
    };
    assert_eq!((first.seq, first.request_id, first.sub_id), (3, 3, 65536));
    server.stop().await;
}

#[tokio::test]
async fn opening_a_visible_row_mounts_its_owning_instance() {
    let server = Server::start(plan(), 1, None).await;
    let row = commonfabric_core_ir::identity::Id::from_bytes(row_id(0));
    let mut browser = server.opening(1, &row.to_string()).await;
    let resolved = ResolvedMessage::decode(&receive(&mut browser).await).unwrap();
    assert!(matches!(
        resolved.result,
        Resolved::Found { kind: Kind::OwnedRow { instance }, entity, .. }
            if instance == server.instance && entity == *row.as_bytes()
    ));
    let description = Described::decode(&receive(&mut browser).await).unwrap();
    assert_eq!(description.plan_hash, server.hash);
    assert!(matches!(
        ServerMessage::decode(&receive(&mut browser).await),
        Ok(ServerMessage::First(_))
    ));
    server.stop().await;
}

#[tokio::test]
async fn a_missing_or_unauthorized_opening_target_releases_the_mailbox() {
    let server = Server::start(plan(), 1, None).await;
    for (signer, target) in [(1, "~absent"), (2, "~root")] {
        let mut browser = server.opening(signer, target).await;
        let resolved = ResolvedMessage::decode(&receive(&mut browser).await).unwrap();
        assert_eq!(resolved.result, Resolved::NotFound);
        let reply = exchange(&mut browser, server.describe()).await;
        if signer == 1 {
            assert_eq!(Described::decode(&reply).unwrap().request_id, 11);
        } else {
            let ServerMessage::Refusal(refusal) = ServerMessage::decode(&reply).unwrap() else {
                panic!("Expected a denied description")
            };
            assert_eq!(refusal.request_id, 11);
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn an_opening_verb_with_the_view_number_does_not_mount_the_view() {
    let server = Server::start(plan(), 1, None).await;
    let mut browser = server.opening(1, "~root/add").await;
    browser
        .send(Message::Binary(server.describe().into()))
        .await
        .unwrap();
    let resolved = ResolvedMessage::decode(&receive(&mut browser).await).unwrap();
    assert!(matches!(
        resolved.result,
        Resolved::Found {
            kind: Kind::Export {
                export: 0,
                what: ExportKind::Verb
            },
            ..
        }
    ));
    assert_eq!(
        Described::decode(&receive(&mut browser).await)
            .unwrap()
            .request_id,
        2
    );
    let next = Described::decode(&receive(&mut browser).await).unwrap();
    assert_eq!((next.seq, next.request_id), (3, 11));
    server.stop().await;
}

#[tokio::test]
async fn a_disabled_first_view_neither_acknowledges_nor_dispatches_the_address() {
    let server = Server::start(plan(), 1, None).await;
    let mut features = Features::default();
    features.offers.retain(|name| name != FIRST_VIEW);
    server.sessions.set_features(features);
    let address = format!("cf://{}/{}/~root", server.addr, did(&installed::id(1)));
    let (mut browser, reply) = server.open(engine_kind(), 1, &[address.as_bytes()]).await;
    assert!(
        matches!(reply, Control::Welcome { offers, .. } if !offers.iter().any(|name| name == FIRST_VIEW))
    );
    let next = Described::decode(&exchange(&mut browser, server.describe()).await).unwrap();
    assert_eq!((next.seq, next.request_id), (1, 11));
    server.stop().await;
}

#[tokio::test]
async fn the_opening_address_is_single_bounded_utf8_and_engine_only() {
    let server = Server::start(plan(), 1, None).await;
    for (kind, fields) in [
        (engine_kind(), vec![b"".as_slice()]),
        (engine_kind(), vec![&[0xff]]),
        (engine_kind(), vec![&[b'a'; 2049]]),
        (engine_kind(), vec![b"a", b"b"]),
        (ClientKind::Row, vec![b"a"]),
    ] {
        let (_, reply) = server.open(kind, 1, &fields).await;
        assert!(matches!(reply, Control::Refused { .. }));
    }
    server.stop().await;
}

#[tokio::test]
async fn a_retained_export_only_saves_the_rows_of_an_identical_release() {
    let server = Server::start(plan(), 1, None).await;
    let mut socket = server.connect().await;
    let mut request = server.request(1);
    let bytes = exchange(
        &mut socket,
        request.encode_read(&Default::default()).unwrap(),
    )
    .await;
    let (ServerMessage::First(first), Some(generation)) =
        ServerMessage::decode_positioned(&bytes).unwrap()
    else {
        panic!("Expected a positioned baseline");
    };
    drop(socket);
    let digest = commonfabric_core_identity::sha256(&first.rows);
    let mut options = ReadOptions {
        rows: true,
        generation: Some(generation),
        row_image: Some(digest),
        ..Default::default()
    };
    assert!(request.encode_read(&options).is_err());
    request.positions = Some(first.positions);
    for (key, epoch, hit) in [
        (digest, generation, true),
        ([0; 32], generation, false),
        (digest, generation + 1, false),
    ] {
        options.row_image = Some(key);
        options.generation = Some(epoch);
        let mut reader = server.connect_kind(engine_kind()).await;
        let reply = exchange(&mut reader, request.encode_read(&options).unwrap()).await;
        let (packet, actual) = ServerMessage::decode_positioned(&reply).unwrap();
        assert_eq!(actual, Some(generation));
        match packet {
            ServerMessage::Frame(frame) if hit => {
                assert_eq!(frame.deltas.len(), 1);
                assert!(frame.deltas[0].delta.is_empty());
                assert_eq!(frame.deltas[0].request_id, Some(request.request_id));
                assert_eq!(frame.deltas[0].positions, first.positions);
                assert_eq!(
                    frame.dictionaries.identifiers,
                    first.dictionaries.identifiers
                );
            }
            ServerMessage::First(replacement) if !hit => assert_eq!(replacement.rows, first.rows),
            _ => panic!("Unexpected resume response for epoch {epoch}"),
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn changed_export_reuses_only_updates_in_the_fresh_release() {
    use commonfabric_core_server::protocol::catch_up::{RowOffer, compressed, expand};
    let server = Server::start(plan(), 100, None).await;
    let mut request = server.request(1);
    request.window.count = 120;
    let mut reader = server.connect().await;
    let original = exchange(
        &mut reader,
        request.encode_read(&Default::default()).unwrap(),
    )
    .await;
    let (ServerMessage::First(before), Some(generation)) =
        ServerMessage::decode_positioned(&original).unwrap()
    else {
        panic!("Expected a positioned baseline");
    };
    let event =
        Core::encode_event(&socket::browser_event(&reader, 1, server.hash, &[42; 32])).unwrap();
    let update = exchange(&mut reader, event).await;
    assert!(matches!(
        ServerMessage::decode(&update),
        Ok(ServerMessage::Frame(_))
    ));
    drop(reader);

    let mut peer = server.connect_kind(engine_kind()).await;
    let options = ReadOptions {
        rows: true,
        ..Default::default()
    };
    let cold = request.encode_read(&options).unwrap();
    let fresh = exchange(&mut peer, cold.clone()).await;
    let ServerMessage::First(after) = ServerMessage::decode(&fresh).unwrap() else {
        panic!("Expected a fresh baseline");
    };
    assert_ne!(before.positions, after.positions);
    assert_ne!(before.rows, after.rows);
    drop(peer);
    request.positions = Some(before.positions);
    let mut options = ReadOptions {
        generation: Some(generation),
        row_image: Some(commonfabric_core_identity::sha256(&before.rows)),
        row_offer: Some(RowOffer::new(server.hash, &before.rows).unwrap()),
        ..options
    };
    let mut peer = server.connect_kind(engine_kind()).await;
    let warm = request.encode_read(&options).unwrap();
    let reply = exchange(&mut peer, warm.clone()).await;
    let ServerMessage::First(mut page) = ServerMessage::decode(&reply).unwrap() else {
        panic!("Expected a replacement window");
    };
    assert!(compressed(&page));
    assert!(warm.len() + reply.len() < cold.len() + fresh.len());
    let word = |at: usize| u32::from_le_bytes(page.rows[at..at + 4].try_into().unwrap()) as usize;
    let matches = (0..word(36)).fold(40, |at, _| at + 4 + word(at));
    let first = matches + 4;
    let first_index = first + 4 + word(first);
    let second = first_index + 4;
    let second_index = second + 4 + word(second);
    assert_ne!(word(first_index), word(second_index));
    for offset in [4, 36, matches, first, first_index, second_index] {
        let mut damaged = page.clone();
        if offset == second_index {
            damaged
                .rows
                .copy_within(first_index..first_index + 4, second_index);
        } else {
            damaged.rows[offset..offset + 4].fill(255);
        }
        assert!(expand(&damaged, server.hash, before.positions, &before.rows).is_err());
    }
    assert!(expand(&page, PlanHash([0; 32]), before.positions, &before.rows).is_err());
    assert!(expand(&page, server.hash, after.positions, &before.rows).is_err());
    page.rows = expand(&page, server.hash, before.positions, &before.rows).unwrap();
    assert_eq!(page, after);
    drop(peer);

    for (plan, epoch) in [
        (PlanHash([0; 32]), generation),
        (server.hash, generation + 1),
    ] {
        options.row_offer = RowOffer::new(plan, &before.rows);
        options.generation = Some(epoch);
        let mut peer = server.connect_kind(engine_kind()).await;
        let reply = exchange(&mut peer, request.encode_read(&options).unwrap()).await;
        assert_eq!(fresh, reply);
    }
    server.stop().await;
}

#[tokio::test]
async fn t_read_1_and_6_row_sessions_follow_the_interface_and_resume() {
    let server = Server::start(plan(), 1, None).await;
    let mut s = server.connect().await;
    let before = Described::decode(&exchange(&mut s, server.describe()).await).unwrap();
    assert_eq!(before.plan_hash, server.hash);
    let request = server.request(1);
    let bytes = exchange(&mut s, request.encode_read(&Default::default()).unwrap()).await;
    let ServerMessage::First(first) = ServerMessage::decode(&bytes).unwrap() else {
        panic!()
    };
    let interface = Described::decode(&exchange(&mut s, server.describe()).await).unwrap();
    assert_eq!(interface.plan_hash, server.hash);
    assert_eq!(first.dictionaries.plans, [0; 4]);
    assert_eq!(&first.dictionaries.identifiers[36..68], &server.hash.0);
    assert!(first.support_rows.is_empty() && first.changes.is_none());
    assert!(first.positions.user.is_none());
    let mut browser = server.connect_kind(engine_kind()).await;
    let engine = exchange(
        &mut browser,
        request.encode_read(&Default::default()).unwrap(),
    )
    .await;
    let ServerMessage::First(engine) = ServerMessage::decode(&engine).unwrap() else {
        panic!()
    };
    assert_ne!(engine.dictionaries.plans, [0; 4]);
    let rows = exchange(
        &mut browser,
        server
            .request(2)
            .encode_read(&ReadOptions {
                rows: true,
                once: true,
                ..Default::default()
            })
            .unwrap(),
    )
    .await;
    let ServerMessage::First(rows) = ServerMessage::decode(&rows).unwrap() else {
        panic!("Expected the same export on the engine session")
    };
    assert_eq!(rows.dictionaries.plans, [0; 4]);
    assert_eq!(rows.rows, first.rows);
    assert!(rows.support_rows.is_empty());
    // Engine deliveries also carry prediction rows. Compare the exported
    // scan at the same window size for first delivery, update and resume.
    let exported = |rows: &[u8], delta| {
        commonfabric_core_abi::describe::project_rows(
            rows,
            delta,
            fixture::VIEW.0,
            &[fixture::KEY.0].into(),
            request.window.count,
        )
        .unwrap()
        .0
    };
    assert_eq!(first.rows, exported(&engine.rows, false));
    let event = Core::encode_event(&socket::browser_event(&s, 1, server.hash, &[42; 32])).unwrap();
    let packet = exchange(&mut s, event).await;
    let ServerMessage::Frame(frame) = ServerMessage::decode(&packet).unwrap() else {
        panic!()
    };
    assert_eq!(&frame.dictionaries.identifiers[36..68], &server.hash.0);
    assert_eq!(frame.dictionaries.plans, [0; 4]);
    let ServerMessage::Frame(peer) = tokio::time::timeout(LIMIT, socket::receive(&mut browser))
        .await
        .unwrap()
    else {
        panic!("Expected the attached browser to receive the row write")
    };
    assert_eq!(peer.deltas.len(), 1);
    assert_eq!(
        peer.deltas[0].positions.space,
        frame.deltas[0].positions.space
    );
    assert_eq!(frame.deltas[0].delta, exported(&peer.deltas[0].delta, true));
    drop(browser);
    let mut browser = server.connect_kind(engine_kind()).await;
    let bytes = exchange(
        &mut browser,
        request.encode_read(&Default::default()).unwrap(),
    )
    .await;
    let ServerMessage::First(refreshed) = ServerMessage::decode(&bytes).unwrap() else {
        panic!()
    };
    drop(browser);
    drop(s);
    let mut peer = server.connect().await;
    let mut resume = server.request(1);
    resume.positions = Some(first.positions);
    let bytes = exchange(
        &mut peer,
        resume
            .encode_read(&ReadOptions {
                generation: Some(0),
                ..Default::default()
            })
            .unwrap(),
    )
    .await;
    let ServerMessage::First(caught) = ServerMessage::decode(&bytes).unwrap() else {
        panic!()
    };
    assert_eq!(caught.rows, exported(&refreshed.rows, false));
    assert_eq!(caught.positions, frame.deltas[0].positions);
    server.stop().await;
}

#[tokio::test]
async fn a_resumed_row_subscription_keeps_its_binding_beside_a_live_mount() {
    use commonfabric_core_protocol::{
        describe::row_binding,
        payload::{Edit, decode_projection},
    };

    let server = Server::start(plan(), 2, None).await;
    let mut browser = server.connect_kind(engine_kind()).await;
    let mounted = server
        .request(1)
        .encode_read(&ReadOptions::default())
        .unwrap();
    let ServerMessage::First(mount) =
        ServerMessage::decode(&exchange(&mut browser, mounted).await).unwrap()
    else {
        panic!("Expected a mounted view")
    };
    assert_ne!(mount.dictionaries.plans, [0; 4]);

    // A discontinuity replaces the resumed baseline on the same ID.
    let mut request = server.request(2);
    for positions in [Some(mount.positions), None] {
        request.request_id += 1;
        request.positions = positions;
        let bytes = request
            .encode_read(&ReadOptions {
                rows: true,
                generation: positions.map(|_| 0),
                ..Default::default()
            })
            .unwrap();
        let ServerMessage::First(first) =
            ServerMessage::decode(&exchange(&mut browser, bytes).await).unwrap()
        else {
            panic!("Expected an exported row baseline")
        };
        assert_eq!(first.request_id, request.request_id);
        assert_eq!(first.dictionaries.plans, [0; 4]);
        assert_eq!(
            row_binding(&first.dictionaries.identifiers, [2].into_iter(), 2)
                .unwrap()
                .unwrap()
                .instance,
            server.instance
        );
    }

    // A window carries no read options. Its delivery uses the retained demand.
    request.window.count = 1;
    let window = ClientMessage::Window(WindowMessage {
        sub_id: request.sub_id,
        request_id: request.request_id + 1,
        window: request.window,
    });
    let bytes = exchange(&mut browser, window.encode().unwrap()).await;
    let ServerMessage::Frame(frame) = ServerMessage::decode(&bytes).unwrap() else {
        panic!("Expected an exported row window")
    };
    let ids = frame.deltas.iter().map(|d| d.sub_id);
    let binding = row_binding(&frame.dictionaries.identifiers, ids, 2)
        .unwrap()
        .unwrap();
    assert_eq!(binding.instance, server.instance);
    assert_eq!(binding.plan_hash, server.hash);
    let [delta] = frame.deltas.as_slice() else {
        panic!("Expected only the resized subscription")
    };
    assert_eq!(delta.request_id, Some(request.request_id + 1));
    let changes = decode_projection(&delta.delta, true).unwrap();
    assert!(
        changes[&(fixture::VIEW, 0)]
            .iter()
            .any(|edit| matches!(edit, Edit::Remove(_)))
    );
    server.stop().await;
}

#[tokio::test]
async fn t_read_2_missing_and_unauthorized_descriptions_have_equal_bytes() {
    let server = Server::start(plan(), 1, None).await;
    let mut unknown = server.connect().await;
    let mut stranger = server.connect_as(ClientKind::Row, 2).await;
    let mut existing = server.connect().await;
    let mut missing = Describe::decode(&server.describe()).unwrap();
    missing.instance = [99; 32];
    let absent = exchange(&mut unknown, missing.encode().unwrap()).await;
    let denied = exchange(&mut stranger, server.describe()).await;
    assert_eq!(absent, denied);
    assert!(matches!(
        ServerMessage::decode(&denied),
        Ok(ServerMessage::Refusal(_))
    ));
    let subscribe = server
        .request(1)
        .encode_read(&ReadOptions::default())
        .unwrap();
    exchange(&mut existing, subscribe).await;
    assert!(Described::decode(&exchange(&mut existing, server.describe()).await).is_some());
    let unsubscribe = ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 1 });
    existing
        .send(Message::Binary(unsubscribe.encode().unwrap().into()))
        .await
        .unwrap();
    assert!(Described::decode(&exchange(&mut existing, server.describe()).await).is_some());
    server.stop().await;
}

#[tokio::test]
async fn t_read_3_one_thousand_ephemeral_reads_leave_no_subscription() {
    let server = Server::start(plan(), 2, None).await;
    let mut s = server.connect().await;
    let first = exchange(
        &mut s,
        server.request(1).encode_read(&Default::default()).unwrap(),
    )
    .await;
    let ServerMessage::First(first) = ServerMessage::decode(&first).unwrap() else {
        panic!()
    };
    let mut baseline = None;
    for i in 2..1002 {
        let mut desc = Described::decode(&exchange(&mut s, server.describe()).await).unwrap();
        desc.seq = 1;
        assert_eq!(baseline.get_or_insert_with(|| desc.clone()), &desc);
        let bytes = exchange(&mut s, server.request(i).encode_read(&once(None)).unwrap()).await;
        let ServerMessage::First(read) = ServerMessage::decode(&bytes).unwrap() else {
            panic!()
        };
        assert_eq!(read.positions, first.positions);
    }
    let window = ClientMessage::Window(WindowMessage {
        sub_id: 1001,
        request_id: 12,
        window: server.request(1).window,
    });
    assert!(matches!(
        ServerMessage::decode(&exchange(&mut s, window.encode().unwrap()).await),
        Ok(ServerMessage::Refusal(_))
    ));
    let dir = server.stop().await;
    let store = Store::open(installed::path(dir.path(), 1)).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snap| {
            assert_eq!(snap.image_positions()?.batch, 1);
            assert_eq!(snap.scan_relation(REL)?.len(), 2);
            Ok(())
        })
        .unwrap();
}

#[tokio::test]
async fn t_read_4_narrows_ten_thousand_rows_and_refuses_unknown_columns() {
    let mut p = plan();
    let limit = ConstantId(p.constants.len() as u32);
    p.constants.push(Constant::Value {
        ty: fixture::INT,
        value: Literal::Int { value: 64 },
    });
    let query = p.queries.get_mut(&QueryId(1)).unwrap();
    query.nodes.push(QueryNode {
        row_type: fixture::ROW,
        operator: Operator::Window {
            from: query.output.clone(),
            spec: Window {
                order: vec![OrderKey {
                    column: OrderColumn::RowIdentity,
                    direction: Direction::Ascending,
                }],
                anchor: WindowAnchor::Start,
                direction: Direction::Ascending,
                offset: None,
                count: QueryArgument::Constant { id: limit },
            },
        },
    });
    query.output.node = NodeId(1);
    let server = Server::start(p, 10_000, None).await;
    let mut s = server.connect().await;
    let request = server.request(1);
    let mut sizes = vec![];
    for fields in [None, Some(vec![]), Some(vec![0]), Some(vec![99])] {
        let bytes = exchange(&mut s, request.encode_read(&once(fields.clone())).unwrap()).await;
        if fields == Some(vec![99]) {
            assert!(matches!(
                ServerMessage::decode(&bytes),
                Ok(ServerMessage::Refusal(_))
            ));
            continue;
        }
        let ServerMessage::First(read) = ServerMessage::decode(&bytes).unwrap() else {
            panic!()
        };
        assert_eq!(read.dictionaries.identifiers.last(), Some(&1));
        assert_eq!(
            commonfabric_core_abi::resolve::released_rows(&read.rows, false)
                .unwrap()
                .len(),
            10
        );
        sizes.push(bytes.len());
    }
    assert_eq!(sizes[0], sizes[2]);
    assert_eq!(sizes[0] - sizes[1], 5 * 28);
    assert!(sizes[0] < 1024);
    server.stop().await;
}

#[tokio::test]
async fn t_read_5_listings_are_indistinguishable_across_hidden_values() {
    for skip in [false, true] {
        let mut p = plan();
        if skip {
            p.relations.get_mut(&fixture::REL).unwrap().allow_skip = true;
            p.queries.get_mut(&QueryId(1)).unwrap().row_set_mode = RowSetMode::Skip;
        }
        let mut worlds = vec![];
        let mut dir = tempfile::tempdir().unwrap();
        for secret in [None, Some(17), Some(91)] {
            if secret.is_none() && !skip {
                continue;
            }
            let server = Server::run(dir, p.clone(), 6, secret).await;
            let mut s = server.connect().await;
            let bytes = exchange(&mut s, server.request(1).encode_read(&once(None)).unwrap()).await;
            match ServerMessage::decode(&bytes).unwrap() {
                ServerMessage::First(read) if skip => {
                    assert_eq!(read.dictionaries.identifiers.last(), Some(&1));
                    assert_eq!(read.positions, Positions::default());
                }
                ServerMessage::Refusal(_) if !skip => {}
                result => panic!("Unexpected listing {result:?} skip={skip} private={secret:?}"),
            }
            worlds.push(bytes);
            dir = server.stop().await;
        }
        assert!(worlds.iter().all(|bytes| bytes == &worlds[0]));
    }
}

#[tokio::test]
async fn t_read_7_no_identifier_selects_a_table_or_expression() {
    let server = Server::start(plan(), 2, None).await;
    let mut s = server.connect().await;
    for invalid in ["items", "sqlite_master", "1 + 2", "history", "events"] {
        let mut m = server.request(2);
        m.instance = invalid.as_bytes().to_vec();
        assert!(matches!(
            ServerMessage::decode(&exchange(&mut s, m.encode_read(&once(None)).unwrap()).await),
            Ok(ServerMessage::Refusal(_))
        ));
        let mut m = server.request(3);
        m.view = u32::MAX;
        m.parameters = invalid.as_bytes().to_vec();
        assert!(matches!(
            ServerMessage::decode(&exchange(&mut s, m.encode_read(&once(None)).unwrap()).await),
            Ok(ServerMessage::Refusal(_))
        ));
    }
    server.stop().await;
}

#[test]
fn t_read_8_debug_attachments_do_not_change_executable_identity() {
    let with_debug = |text: &str| Plan {
        executable: plan(),
        debug: Some(DebugInfo {
            compiler_version: "test".into(),
            files: vec![],
            spans: vec![],
            diagnostics: vec![Diagnostic {
                severity: DiagnosticSeverity::Notice,
                message: text.into(),
                span: None,
                related: vec![],
            }],
            author_names: Default::default(),
            influences: Default::default(),
        }),
    };
    let (a, b) = (with_debug("old"), with_debug("new"));
    assert_ne!(encode_plan(&a).unwrap(), encode_plan(&b).unwrap());
    assert_eq!(plan_hash(&a).unwrap(), plan_hash(&b).unwrap());
}
