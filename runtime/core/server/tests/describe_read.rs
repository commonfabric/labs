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
    session::{ClientKind, Control, FIRST_DRAWING, FIRST_VIEW, HELD_PLANS},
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
        ClientMessage, FirstMessage, Positions, ReadOptions, ServerMessage, SubscribeMessage,
        UnsubscribeMessage, ViewWindow, WindowMessage,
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
                    page: None,
                    provenance: None,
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

/// A second field of each row, which holds `LONG_NOTE`.
const NOTE: FieldId = FieldId(1);

fn plan_with_notes() -> ExecutablePlan {
    let mut p = plan();
    let text = fixture::field(TypeId(p.types.len() as u32));
    p.types.push(TypeDef::String);
    let TypeDef::Row { fields } = &mut p.types[fixture::ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(NOTE, text.clone());
    let fields = &mut p.relations.get_mut(&fixture::REL).unwrap().fields;
    let note = FieldDef {
        ty: text,
        ..fields[&fixture::KEY].clone()
    };
    fields.insert(NOTE, note);
    // The button supplies no note for the row that it would create.
    let root = &mut p.templates.get_mut(&TemplateId(0)).unwrap().root;
    if let TemplateNode::Element { events, .. } = root {
        events.clear();
    }
    p.handlers.get_mut(&fixture::HANDLER).unwrap().bound = false;
    p
}

fn long_note() -> String {
    "A long note about one topic. ".repeat(40)
}

fn seed(store: &mut Store, n: u32, private: Option<i64>) -> u32 {
    seed_rows(store, n, private, None)
}

fn seed_rows(store: &mut Store, n: u32, private: Option<i64>, note: Option<String>) -> u32 {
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
                    let mut fields: std::collections::BTreeMap<_, _> =
                        [(0, Value::Int(value))].into();
                    fields.extend(
                        note.iter()
                            .map(|text| (NOTE.0, Value::Text(text.clone().into()))),
                    );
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
                            fields,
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
        session_values: vec![],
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
    let runs = |plan| plan == root.plan;
    assert_eq!(r.read_row(&store, |_| false, &ids, &query, &options), None);
    assert_eq!(r.read_row(&store, runs, &ids, &query, &options), Some(row));
    assert_eq!(
        r.read_row(&store, runs, &ids, &query, &once(Some(vec![99]))),
        None
    );
    for parameter in [reference(1), reference(2), b"items".to_vec()] {
        query.parameters = parameter;
        assert_eq!(r.read_row(&store, runs, &ids, &query, &options), None);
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
            let notes = p.relations[&fixture::REL].fields.contains_key(&NOTE);
            seed_rows(&mut store, n, private, notes.then(long_note));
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

    /// Opens the root as `opening` does, with the hashes of kept plans.
    async fn opening_with(&self, signer: u8, held: &[[u8; 32]]) -> Socket {
        let features = [FIRST_VIEW, FIRST_DRAWING, HELD_PLANS];
        self.opening_as(signer, held, &features).await
    }

    /// Opens the root as `opening_with` does, listing only these features.
    async fn opening_as(&self, signer: u8, held: &[[u8; 32]], features: &[&str]) -> Socket {
        let address = format!("cf://{}/{}/~root", self.addr, did(&installed::id(1)));
        let fields = [(15, address.as_bytes()), (17, held.as_flattened())];
        let kind = engine_kind();
        let (socket, reply) =
            first_view::open_with(self.addr, self.instance, kind, signer, &fields, features).await;
        assert!(matches!(reply, Control::Welcome { .. }), "{reply:?}");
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
            session_values: vec![],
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
    // The page can draw the screen before its core has started (CLIENT-59).
    let drawn = first.changes.clone().expect("changes of the first screen");
    let paint = |changes| {
        // The host numbers the deliveries of a core from 1.
        let message = ServerMessage::First(FirstMessage {
            seq: 1,
            changes,
            ..first.clone()
        });
        let mut core = Core::default();
        let reply = core.deliver(&message.encode().unwrap());
        assert!(reply.starts_with(b"CRAB\x01\x00"), "{reply:?}");
        let tick = [b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat();
        let paint = core.tick(&tick);
        assert!(paint.starts_with(b"CRAB\x01\x00"), "{paint:?}");
        paint[6..].to_vec()
    };
    let whole = paint(None);
    assert!(whole.starts_with(&drawn));
    // The core renders the same screen, so its first paint adds nothing.
    let adds = paint(Some(drawn.clone()));
    assert!(adds.starts_with(&[0; 8]), "{adds:?}");
    // It replaces a screen that another version of the server drew.
    let mut other = drawn;
    *other.last_mut().unwrap() ^= 1;
    let replaced = paint(Some(other));
    let count = std::iter::zip(&whole, &replaced)
        .position(|(whole, replaced)| whole != replaced)
        .expect("another number of changes");
    assert_eq!(replaced[count], whole[count] + 1);
    let unmount = [1, 0, 0, 0, 0, 0];
    assert_eq!(
        replaced[count + 4..],
        [&unmount, &whole[count + 4..]].concat()
    );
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
async fn an_opening_view_carries_changes_only_for_a_browser_that_draws_them() {
    let server = Server::start(plan(), 1, None).await;
    let address = format!("cf://{}/{}/~root", server.addr, did(&installed::id(1)));
    for draws in [false, true] {
        let features: &[&str] = if draws {
            &[FIRST_VIEW, FIRST_DRAWING]
        } else {
            &[FIRST_VIEW]
        };
        let (mut browser, reply) = first_view::open_with(
            server.addr,
            server.instance,
            engine_kind(),
            1,
            &[(15, address.as_bytes())],
            features,
        )
        .await;
        let Control::Welcome { offers, .. } = reply else {
            panic!("Expected a session")
        };
        assert_eq!(offers.iter().any(|name| name == FIRST_DRAWING), draws);
        ResolvedMessage::decode(&receive(&mut browser).await).unwrap();
        Described::decode(&receive(&mut browser).await).unwrap();
        let ServerMessage::First(first) =
            ServerMessage::decode(&receive(&mut browser).await).unwrap()
        else {
            panic!("Expected a mounted view")
        };
        assert_eq!(first.changes.is_some(), draws);
    }
    server.stop().await;
}

#[tokio::test]
async fn a_long_text_is_compressed_only_for_a_client_that_restores_it() {
    use commonfabric_core_protocol::compressed;
    use std::io::Read;

    let server = Server::start(plan_with_notes(), 1, None).await;
    let address = format!("cf://{}/{}/~root", server.addr, did(&installed::id(1)));
    let mut rows = vec![];
    // Both sessions keep the plan of the page, so that the message is shortened
    // before it is compressed.
    let fields = [(15, address.as_bytes()), (17, &server.hash.0[..])];
    for features in [
        &[FIRST_VIEW, HELD_PLANS][..],
        &[FIRST_VIEW, HELD_PLANS, compressed::FEATURE],
    ] {
        let restores = features.contains(&compressed::FEATURE);
        let (mut browser, reply) = first_view::open_with(
            server.addr,
            server.instance,
            engine_kind(),
            1,
            &fields,
            features,
        )
        .await;
        let Control::Welcome { offers, .. } = reply else {
            panic!("Expected a session")
        };
        assert_eq!(
            offers.iter().any(|name| name == compressed::FEATURE),
            restores
        );
        ResolvedMessage::decode(&receive(&mut browser).await).unwrap();
        Described::decode(&receive(&mut browser).await).unwrap();
        let mut bytes = receive(&mut browser).await;
        assert_eq!(bytes[5] == compressed::COMPRESSED, restores);
        if let Some((size, stream)) = compressed::decode(&bytes) {
            assert!(bytes.len() < size);
            let mut message = vec![];
            flate2::read::DeflateDecoder::new(stream)
                .read_to_end(&mut message)
                .unwrap();
            bytes = message;
        }
        assert_eq!(compressed::long_texts(&bytes).len(), 1);
        let ServerMessage::First(first) = ServerMessage::decode(&bytes).unwrap() else {
            panic!("Expected a mounted view")
        };
        assert_eq!(first.dictionaries.plans, plan_table(server.hash, &[]));
        rows.push(first.rows);
    }
    assert_eq!(rows[0], rows[1]);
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

/// Reads the resolution, the description and the baseline of an opening.
async fn opened(browser: &mut Socket) -> FirstMessage {
    receive(browser).await;
    receive(browser).await;
    let ServerMessage::First(first) = ServerMessage::decode(&receive(browser).await).unwrap()
    else {
        panic!("Expected a mounted view")
    };
    first
}

/// The plan table of one plan.
fn plan_table(hash: PlanHash, plan: &[u8]) -> Vec<u8> {
    [
        &1u32.to_le_bytes(),
        hash.0.as_slice(),
        &(plan.len() as u32).to_le_bytes(),
        plan,
    ]
    .concat()
}

#[tokio::test]
async fn a_second_opening_names_a_kept_plan_without_its_bytes() {
    let server = Server::start(plan(), 1, None).await;
    let whole = opened(&mut server.opening(1, "~root").await).await;
    let bytes = encode_executable(&plan()).unwrap();
    assert_eq!(whole.dictionaries.plans, plan_table(server.hash, &bytes));

    // The page does not use the second plan, and the message does not name it.
    let mut held = [server.hash.0, [0x55; 32]];
    held.sort();
    let mut browser = server.opening_with(1, &held).await;
    let shorter = opened(&mut browser).await;
    assert_eq!(shorter.dictionaries.plans, plan_table(server.hash, &[]));
    assert_eq!(shorter.rows, whole.rows);
    assert_eq!(shorter.support_rows, whole.support_rows);
    // The drawing still needs the plan on the server.
    assert!(shorter.changes.is_some());
    assert_eq!(shorter.changes, whole.changes);

    // Every view of the session leaves the bytes out.
    let request = server.request(1).encode_read(&Default::default()).unwrap();
    let ServerMessage::First(next) =
        ServerMessage::decode(&exchange(&mut browser, request).await).unwrap()
    else {
        panic!("Expected a second view")
    };
    assert_eq!(next.dictionaries.plans, plan_table(server.hash, &[]));
    server.stop().await;
}

#[tokio::test]
async fn a_browser_without_the_drawing_can_name_a_kept_plan() {
    let server = Server::start(plan(), 1, None).await;
    let features = [FIRST_VIEW, HELD_PLANS];
    let mut browser = server.opening_as(1, &[server.hash.0], &features).await;
    let first = opened(&mut browser).await;
    assert_eq!(first.dictionaries.plans, plan_table(server.hash, &[]));
    assert!(first.changes.is_none());
    server.stop().await;
}

#[tokio::test]
async fn a_kept_plan_that_the_page_does_not_use_has_no_effect() {
    let server = Server::start(plan(), 1, None).await;
    let whole = opened(&mut server.opening(1, "~root").await).await;
    let same = opened(&mut server.opening_with(1, &[[0x55; 32]]).await).await;
    assert_eq!(same.dictionaries.plans, whole.dictionaries.plans);
    server.stop().await;
}

#[tokio::test]
async fn naming_a_plan_tells_a_stranger_nothing_about_it() {
    let server = Server::start(plan(), 1, None).await;
    let mut replies = Vec::new();
    for held in [server.hash.0, [0x55; 32]] {
        let mut stranger = server.opening_with(2, &[held]).await;
        let resolved = receive(&mut stranger).await;
        assert_eq!(
            ResolvedMessage::decode(&resolved).unwrap().result,
            Resolved::NotFound
        );
        let described = exchange(&mut stranger, server.describe()).await;
        replies.push((resolved, described));
    }
    assert_eq!(replies[0], replies[1]);
    server.stop().await;
}

#[tokio::test]
async fn a_server_that_does_not_offer_held_plans_sends_every_plan() {
    let server = Server::start(plan(), 1, None).await;
    let mut features = Features::default();
    features.offers.retain(|name| name != HELD_PLANS);
    server.sessions.set_features(features);
    let whole = opened(&mut server.opening_with(1, &[server.hash.0]).await).await;
    let bytes = encode_executable(&plan()).unwrap();
    assert_eq!(whole.dictionaries.plans, plan_table(server.hash, &bytes));
    server.stop().await;
}

#[tokio::test]
async fn the_held_plans_are_ordered_hashes_from_an_engine() {
    let server = Server::start(plan(), 1, None).await;
    let hashes = |values: &[u8]| values.iter().flat_map(|h| [*h; 32]).collect::<Vec<_>>();
    for (kind, field) in [
        (engine_kind(), vec![]),
        (engine_kind(), vec![1; 33]),
        (engine_kind(), hashes(&[2, 1])),
        (engine_kind(), hashes(&[1, 1])),
        (ClientKind::Row, hashes(&[1])),
    ] {
        let fields = [(17, field.as_slice())];
        let (_, reply) = first_view::open_with(
            server.addr,
            server.instance,
            kind,
            1,
            &fields,
            &[HELD_PLANS],
        )
        .await;
        assert!(matches!(reply, Control::Refused { .. }));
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
