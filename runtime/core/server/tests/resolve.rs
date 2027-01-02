//! File-backed resolution, names and session admission (ADDR-14 through ADDR-19).

#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;

use commonfabric_core_abi::resolve::{ExportKind, Kind, Resolved, ResolvedMessage};
use commonfabric_core_address::{Address, Authority, Entity};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::roles::{Role, SpaceRoles, Subject};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::{
    auth::did,
    resolve::{Resolver, space_instance},
};
use commonfabric_core_store::{
    binding::{Row, SourceFiles, SourcePlan, Store},
    events::PrincipalId,
    instances::{Instance, mint_instance},
    labels::LabelStore,
    names::Change,
    schema::{RelationKey, Value},
};

const SPACE: [u8; 32] = [10; 32];
const OWNER: PrincipalId = PrincipalId([1; 32]);
const WRITER: PrincipalId = PrincipalId([2; 32]);
const READER: PrincipalId = PrincipalId([3; 32]);
const OUTSIDER: PrincipalId = PrincipalId([4; 32]);
const ROW: [u8; 32] = [7; 32];
const PRIVATE: [u8; 32] = [8; 32];
const RELATION: RelationKey = RelationKey {
    lineage: LineageId([1; 32]),
    relation: fixture::REL,
};

fn address(entity: Option<Entity>, tokens: &[&str]) -> String {
    Address::new(
        Authority::new("host", None).unwrap(),
        Some(did(&SPACE)),
        entity,
        tokens.iter().map(|s| s.to_string()).collect(),
    )
    .unwrap()
    .to_string()
}

fn install(store: &mut Store, name: Option<&str>, verb: &str) -> Instance {
    install_scope(store, name, verb, Scope::PerSpace)
}

fn install_scope(store: &mut Store, name: Option<&str>, verb: &str, scope: Scope) -> Instance {
    install_with(store, name, verb, scope, |_| {})
}

fn install_with(
    store: &mut Store,
    name: Option<&str>,
    verb: &str,
    scope: Scope,
    configure: impl FnOnce(&mut ExecutablePlan),
) -> Instance {
    let mut plan = fixture::fixture();
    plan.relations.get_mut(&fixture::REL).unwrap().scope = scope;
    plan.interface
        .verbs
        .get_mut(&VerbId(0))
        .unwrap()
        .name
        .current = verb.into();
    let relation = plan.relations.get_mut(&fixture::REL).unwrap();
    let mut extra = relation.fields[&fixture::KEY].clone();
    extra.ty.optional = true;
    relation.fields.insert(FieldId(1), extra);
    let TypeDef::Row { fields } = &mut plan.types[fixture::ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(FieldId(1), relation.fields[&FieldId(1)].ty.clone());
    if verb == "insert" {
        plan.interface
            .verbs
            .get_mut(&VerbId(0))
            .unwrap()
            .name
            .former
            .insert("add".into());
    }
    let text = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::String);
    let args = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Row {
        fields: [
            (FieldId(0), fixture::field(text)),
            (FieldId(1), fixture::field(fixture::REF)),
        ]
        .into(),
    });
    plan.handlers
        .get_mut(&fixture::HANDLER)
        .unwrap()
        .argument_row_type = args;
    configure(&mut plan);
    let hash = executable_hash(&plan).unwrap();
    let lineage = plan.header.lineage;
    let mut lock = PlanLock::new(hex::encode(lineage.0)).unwrap();
    lock.relations.active.insert("items".into(), 0);
    let scope = lock.fields.entry(0).or_default();
    if let Some(name) = name {
        scope.active.insert(name.into(), 1);
    } else {
        scope.retired.push(1);
    }
    let files = SourceFiles {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), verb.as_bytes().to_vec())].into(),
        lock: lock.to_json().unwrap().into_bytes(),
    };
    let source = SourcePlan {
        plan: &plan,
        entry: &files.entry,
        export: "default",
        debug: None,
    };
    store
        .install_plans_with_source(&[source], &files.record("test").unwrap(), Some(&files))
        .unwrap();
    let root = Instance {
        id: store.configured_instance(lineage).unwrap(),
        owner: None,
        plan: hash,
        lineage,
    };
    store
        .write(|w| {
            w.initialize_root(Some(OWNER))?;
            w.install_root_candidate(root)?;
            w.set_root(Some(root.id))
        })
        .unwrap();
    root
}

fn setup(path: &std::path::Path) -> (Store, Instance) {
    setup_with(path, |_| {})
}

fn setup_with(
    path: &std::path::Path,
    configure: impl FnOnce(&mut ExecutablePlan),
) -> (Store, Instance) {
    let mut store = Store::open(path).unwrap();
    store.prepare_instances().unwrap();
    for (actor, role) in [
        (OWNER, Role::Owner),
        (WRITER, Role::Writer),
        (READER, Role::Reader),
    ] {
        store
            .set_member(Subject::Principal(actor), Some(role))
            .unwrap();
    }
    let root = install_with(&mut store, Some("title"), "add", Scope::PerSpace, configure);
    let mut labels = LabelStore::open(&store).unwrap();
    let indexes = store.indexes(RELATION).unwrap();
    labels
        .write(&mut store, |tx| {
            let public = tx.intern_class(Label::default())?;
            let private = tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User(did(&OWNER.0))]],
                ..Default::default()
            })?;
            for (id, existence) in [(ROW, public), (PRIVATE, private)] {
                tx.upsert_row(
                    RELATION,
                    &Row {
                        id,
                        partition: 0,
                        owner: *root.id.as_bytes(),
                        issuer: None,
                        labels: commonfabric_core_store::binding::RowLabels {
                            existence,
                            ..Default::default()
                        },
                        expiry: None,
                        version: 1,
                        occurrence: None,
                        fields: [(0, Value::Int(7)), (1, Value::Int(8))].into(),
                        field_labels: Default::default(),
                        reference_labels: Default::default(),
                        visibility: indexes.iter().map(|&i| (i, existence)).collect(),
                    },
                )?;
            }
            Ok(())
        })
        .unwrap();
    (store, root)
}

fn found(result: Resolved) -> (Kind, [u8; 32], String) {
    let Resolved::Found {
        kind,
        space: SPACE,
        entity,
        canonical,
    } = result
    else {
        panic!("{result:?}")
    };
    (kind, entity, canonical)
}

fn resolver<'a>(
    authority: &'a Authority,
    roles: &'a SpaceRoles,
    actor: PrincipalId,
) -> Resolver<'a> {
    Resolver {
        verified: None,
        authority,
        roles,
        actor,
        space: SPACE,
    }
}

#[test]
fn t_addr_4_and_7_hidden_removed_and_missing_designations_have_identical_replies() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, _) = setup(&dir.path().join("space"));
    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::default();
    let owner = resolver(&authority, &roles, OWNER);
    let (_, _, copied) = found(owner.resolve(&store, &address(Some(Entity::Row(PRIVATE)), &[])));
    let bytes = |result| {
        ResolvedMessage {
            seq: 3,
            request_id: 42,
            result,
        }
        .encode()
        .unwrap()
    };
    let missing = bytes(Resolved::NotFound);
    let reader = resolver(&authority, &roles, READER);
    for actor in [READER, OUTSIDER] {
        let r = resolver(&authority, &roles, actor);
        for text in [
            copied.clone(),
            address(Some(Entity::Row([99; 32])), &[]),
            address(Some(Entity::Row(ROW)), &["absent"]),
            address(Some(Entity::Name("unbound".into())), &[]),
            address(Some(Entity::Root), &["absent"]),
            copied.replace("host", "other"),
            copied.replace(&did(&SPACE), &did(&[88; 32])),
            copied.to_uppercase(),
        ] {
            assert_eq!(bytes(r.resolve(&store, &text)), missing, "{text}");
        }
    }
    assert_eq!(
        resolver(&authority, &roles, OUTSIDER).resolve(&store, &address(None, &[])),
        Resolved::NotFound
    );
    let before = bytes(reader.resolve(&store, &copied));
    store.write(|w| w.delete(RELATION, &PRIVATE)).unwrap();
    assert_eq!(bytes(reader.resolve(&store, &copied)), before);
    assert_eq!(bytes(owner.resolve(&store, &copied)), missing);
}

#[test]
fn t_addr_5_only_explicit_authorized_bindings_survive_reopen_and_rebinding_preserves_ids() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("space");
    let (mut store, root) = setup(&file);
    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::default();
    let writer = resolver(&authority, &roles, WRITER);
    let reader = resolver(&authority, &roles, READER);
    let owner = resolver(&authority, &roles, OWNER);
    let name = address(Some(Entity::Name("items".into())), &[]);
    assert!(
        store
            .reader()
            .unwrap()
            .read(|s| s.names(Role::Reader))
            .unwrap()
            .is_empty()
    );
    for id in [PRIVATE, [99; 32]] {
        assert_eq!(
            writer.bind_name(&mut store, "items", id).unwrap(),
            Change::NotFound
        );
    }
    for bad in ["~root", "~space", "A", "x--y", ""] {
        assert_eq!(
            owner.bind_name(&mut store, bad, ROW).unwrap(),
            Change::Guard
        );
    }
    assert_eq!(
        reader.bind_name(&mut store, "items", ROW).unwrap(),
        Change::Denied
    );
    assert_eq!(
        writer
            .bind_name(&mut store, "items", *root.id.as_bytes())
            .unwrap(),
        Change::Applied
    );
    assert_eq!(
        owner.bind_name(&mut store, "items", ROW).unwrap(),
        Change::Guard
    );
    drop(store);
    let mut store = Store::open(file).unwrap();
    let (_, first, canonical) = found(reader.resolve(&store, &name));
    assert_eq!(first, *root.id.as_bytes());
    assert_eq!(
        reader.release_name(&mut store, "items").unwrap(),
        Change::Denied
    );
    assert_eq!(
        writer.release_name(&mut store, "items").unwrap(),
        Change::Applied
    );
    assert_eq!(reader.resolve(&store, &name), Resolved::NotFound);
    let other = Instance {
        id: mint_instance(&store.space_identity().unwrap(), 1, SiteId([2; 32]), 0),
        ..root
    };
    store
        .write(|w| w.create_instance(other, &Default::default()))
        .unwrap();
    assert_eq!(
        writer
            .bind_name(&mut store, "items", *other.id.as_bytes())
            .unwrap(),
        Change::Applied
    );
    assert_eq!(found(reader.resolve(&store, &name)).1, *other.id.as_bytes());
    assert_ne!(first, *other.id.as_bytes());
    assert_eq!(found(reader.resolve(&store, &canonical)).1, first);
    assert_eq!(
        owner.release_name(&mut store, "items").unwrap(),
        Change::Applied
    );
}

#[test]
fn t_addr_9_reserved_entities_and_row_ids_survive_restore_and_move() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("space");
    let (mut store, root) = setup(&file);
    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::default();
    let r = resolver(&authority, &roles, OWNER);
    let (_, id, canonical) = found(r.resolve(&store, &address(Some(Entity::Root), &[])));
    assert_eq!(id, *root.id.as_bytes());
    let space = space_instance(&store).unwrap();
    assert_ne!(space, root.id);
    for entity in [None, Some(Entity::SpaceInstance)] {
        assert_eq!(
            found(r.resolve(&store, &address(entity, &[]))).1,
            *space.as_bytes()
        );
    }
    let row = found(r.resolve(&store, &address(Some(Entity::Row(ROW)), &[]))).2;
    install(&mut store, Some("heading"), "insert");
    assert_eq!(found(r.resolve(&store, &row)).1, ROW);
    drop(store);
    let copy = dir.path().join("restored");
    std::fs::copy(file, &copy).unwrap();
    let store = Store::open(copy).unwrap();
    assert_eq!(found(r.resolve(&store, &canonical)).1, id);
    assert_eq!(found(r.resolve(&store, &row)).1, ROW);
    let next = Authority::new("moved", None).unwrap();
    let moved = resolver(&next, &roles, OWNER);
    assert_eq!(moved.resolve(&store, &row), Resolved::NotFound);
    assert_eq!(
        found(moved.resolve(&store, &row.replace("host", "moved"))).1,
        ROW
    );
    assert_eq!(space_instance(&store).unwrap(), space);
}

#[test]
fn t_addr_3_renames_follow_permanent_ids_and_retirement_ends_lookup() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, root) = setup(&dir.path().join("space"));
    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::default();
    let r = resolver(&authority, &roles, READER);
    let field = |name| address(Some(Entity::Row(ROW)), &[name]);
    let export = |name| address(Some(Entity::Root), &[name]);
    let kind = Kind::Field {
        path: vec![FieldId(1)],
    };
    assert_eq!(found(r.resolve(&store, &field("title"))).0, kind);
    assert_eq!(
        found(r.resolve(&store, &export("add"))).0,
        Kind::Export {
            what: ExportKind::Verb,
            export: 0
        }
    );
    let next = install(&mut store, Some("heading"), "insert");
    assert_ne!(next.plan, root.plan);
    assert_eq!(next.id, root.id);
    for name in ["add", "insert"] {
        assert_eq!(
            found(r.resolve(&store, &export(name))).0,
            Kind::Export {
                export: 0,
                what: ExportKind::Verb
            }
        );
    }
    for name in ["title", "heading"] {
        assert_eq!(
            found(r.resolve(&store, &field(name))),
            (kind.clone(), ROW, field("heading"))
        );
    }
    install(&mut store, None, "append");
    for name in ["title", "heading"] {
        assert_eq!(r.resolve(&store, &field(name)), Resolved::NotFound);
    }
}

#[test]
fn t_addr_3_the_same_field_address_selects_each_principals_state() {
    use commonfabric_core_ir::identity::{Cause, Partition, mint};
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store.prepare_instances().unwrap();
    let root = install_scope(&mut store, Some("title"), "add", Scope::PerUser);
    let identity = store.space_identity().unwrap();
    let mut site = root.lineage.0;
    site[..4].copy_from_slice(&fixture::REL.0.to_le_bytes());
    let state = |partition: Partition<'_>| {
        *mint(
            &identity,
            &Cause::State {
                owner: root.id,
                site: SiteId(site),
                partition,
            },
        )
        .as_bytes()
    };
    let logical = state(Partition::Space);
    let text = address(Some(Entity::Row(logical)), &["title"]);
    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::default();
    store
        .set_member(Subject::Principal(OWNER), Some(Role::Owner))
        .unwrap();
    let mut rows = Vec::new();
    for actor in [READER, WRITER] {
        store
            .set_member(Subject::Principal(actor), Some(Role::Reader))
            .unwrap();
        let id = state(Partition::User(
            &did(&actor.0).encode_utf16().collect::<Vec<_>>(),
        ));
        let indexes = store.indexes(RELATION).unwrap();
        LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| {
                let class = tx.intern_class(Label::default())?;
                tx.upsert_row(
                    RELATION,
                    &Row {
                        id,
                        partition: u32::from_le_bytes(actor.0[..4].try_into().unwrap()),
                        owner: actor.0,
                        issuer: None,
                        labels: commonfabric_core_store::binding::RowLabels {
                            existence: class,
                            ..Default::default()
                        },
                        expiry: None,
                        version: 1,
                        occurrence: None,
                        fields: [(0, Value::Int(7)), (1, Value::Int(actor.0[0].into()))].into(),
                        field_labels: Default::default(),
                        reference_labels: Default::default(),
                        visibility: indexes.iter().map(|&i| (i, class)).collect(),
                    },
                )?;
                Ok(())
            })
            .unwrap();
        rows.push((actor, id));
    }
    for &(actor, expected) in &rows {
        let r = resolver(&authority, &roles, actor);
        let (kind, id, canonical) = found(r.resolve(&store, &text));
        assert_eq!(
            kind,
            Kind::Field {
                path: vec![FieldId(1)]
            }
        );
        assert_eq!(canonical, text);
        assert_eq!(id, expected);
        let row = store
            .reader()
            .unwrap()
            .read(|s| s.get(RELATION, &id))
            .unwrap()
            .unwrap();
        assert_eq!(row.fields[&1], Value::Int(actor.0[0].into()));
        for &(_, other) in &rows {
            if other != expected {
                assert_eq!(
                    r.resolve(&store, &address(Some(Entity::Row(other)), &["title"])),
                    Resolved::NotFound
                );
            }
        }
    }
}

#[test]
fn event_admission_checks_each_principal_in_the_installed_handler_arguments() {
    use commonfabric_core_protocol::argument::{Argument, encode_arguments};
    use commonfabric_core_server::{protocol::EventMessage, resolve::SessionIds};

    let dir = tempfile::tempdir().unwrap();
    let (store, root) = setup_with(&dir.path().join("space"), |plan| {
        let principal = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Principal);
        let roster = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Array { element: principal });
        let args = plan.handlers[&fixture::HANDLER].argument_row_type;
        plan.types[args.0 as usize] = TypeDef::Row {
            fields: [
                (FieldId(0), fixture::field(principal)),
                (FieldId(1), fixture::field(roster)),
            ]
            .into(),
        };
    });
    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::default();
    let r = resolver(&authority, &roles, WRITER);
    let mut ids = SessionIds::default();
    ids.sent(SPACE, *root.id.as_bytes());
    let admit = |principal, roster| {
        let event = EventMessage {
            space: SPACE.to_vec(),
            instance: root.id.as_bytes().to_vec(),
            handler: fixture::HANDLER.0,
            plan: Some(root.plan.0),
            client_event_id: vec![5; 32],
            created_at_ms: 0.,
            arguments: encode_arguments(&[(0, principal), (1, Argument::Array(roster))].into())
                .unwrap(),
            evidence: None,
            session_values: vec![0; 4],
            owning_row: None,
            dependencies: vec![],
            statement: vec![],
        };
        r.event_arguments(&store, &ids, &event).map(|_| ())
    };
    let owner = || Argument::Principal(did(&OWNER.0).as_str().into());
    let reader = || Argument::Principal(did(&READER.0).as_str().into());
    let invalid = || Argument::Principal("did:peer:3zQm".into());
    assert_eq!(admit(owner(), vec![owner(), reader()]), Ok(()));
    assert_eq!(
        [
            admit(invalid(), vec![reader()]),
            admit(owner(), vec![reader(), invalid()]),
        ],
        [Err(ReasonClass::Invalid); 2]
    );
}

#[test]
fn t_addr_6_event_text_is_inert_and_declared_references_check_readability() {
    use commonfabric_core_exec::{Datum, Reference, Value};
    use commonfabric_core_kernel::LabelDictionary;
    use commonfabric_core_server::{protocol::ReasonClass, resolve::SessionIds};
    let dir = tempfile::tempdir().unwrap();
    let (store, root) = setup(&dir.path().join("space"));
    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::default();
    let r = resolver(&authority, &roles, WRITER);
    let mut ids = SessionIds::default();
    ids.resolved(&r.resolve(&store, &address(Some(Entity::Root), &[])));
    let input = |id| {
        Datum::new(
            Value::Text(Text::from(address(Some(Entity::Row(id)), &[]).as_str())),
            LabelDictionary::new().public(),
        )
    };
    let event = |arguments| {
        let bytes = Core::encode_event(&commonfabric_core_exec::client::Event {
            subscription: 1,
            id: vec![5],
            space: SPACE.to_vec(),
            instance: root.id.as_bytes().to_vec(),
            plan: root.plan,
            handler: fixture::HANDLER,
            target: None,
            causes: Default::default(),
            session_values: Default::default(),
            spare_values: Default::default(),
            created_at: 0.,
            owning_row: None,
            provenance: Default::default(),
            arguments,
            dependencies: vec![],
        })
        .unwrap();
        let ClientMessage::Event(message) = ClientMessage::decode(&bytes).unwrap() else {
            unreachable!()
        };
        message
    };
    let message = event([(0, input(ROW)), (1, input(ROW))].into());
    let result = r.event_arguments(&store, &ids, &message).unwrap();
    let Value::Record(record) = &*result.value else {
        panic!()
    };
    assert_eq!(record[&0].value, input(ROW).value);
    assert!(
        matches!(&*record[&1].value, Value::Reference(Reference::Row(key)) if *key.id.as_bytes() == ROW)
    );
    assert!(!ids.contains(SPACE, ROW));
    let literal = event(record.clone());
    assert!(!ids.permits(&literal, 1));
    for id in [PRIVATE, [0; 32]] {
        let hidden = event([(0, input(ROW)), (1, input(id))].into());
        assert_eq!(
            r.event_arguments(&store, &ids, &hidden),
            Err(ReasonClass::NotFound)
        );
    }
    ids.resolved(&r.resolve(&store, &address(Some(Entity::Row(ROW)), &[])));
    assert!(ids.permits(&literal, 1));
}

#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::{
    Core,
    resolve::Resolve,
    session::{ClientKind, Control, Open},
};
use commonfabric_core_server::{
    auth::{Auth, PROTOCOL},
    http::serve_directory,
    lifecycle::open_proof,
    protocol::{ClientMessage, Outcome, ReasonClass, ServerMessage, SubscribeMessage, ViewWindow},
};
use futures_util::{SinkExt, StreamExt};
use socket::{LIMIT, Socket, key};
use std::net::SocketAddr;
use tokio::{net::TcpListener, sync::oneshot};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

async fn exchange(s: &mut Socket, bytes: Vec<u8>) -> Vec<u8> {
    s.send(Message::Binary(bytes.into())).await.unwrap();
    tokio::time::timeout(LIMIT, s.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_data()
        .to_vec()
}

async fn open(addr: SocketAddr, n: u8, instance: [u8; 32]) -> Socket {
    let mut request = format!("ws://{addr}/ws").into_client_request().unwrap();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (inner, _) = connect_async(request).await.unwrap();
    let mut s = Socket { inner, instance };
    let Some(Control::Challenge {
        identity,
        nonce,
        requires,
        ..
    }) = Control::decode(&s.next().await.unwrap().unwrap().into_data())
    else {
        panic!()
    };
    let signature = open_proof(&key(n), &nonce, &identity, &addr.to_string()).unwrap();
    let data = Control::Open(Open {
        kind: ClientKind::Row,
        understands: requires,
        requires: vec!["base".into()],
        client_nonce: [n; 16],
        keys: vec![],
        signing_key: key(n).public_key().to_vec(),
        signature,
        chain: vec![],
        scope: None,
        client: None,
    });
    assert!(matches!(
        Control::decode(&exchange(&mut s, data.encode().unwrap()).await),
        Some(Control::Welcome { .. })
    ));
    s
}

#[tokio::test]
async fn t_addr_10_and_7_only_a_found_reply_admits_the_same_event_on_the_same_socket() {
    let dir = tempfile::tempdir().unwrap();
    let plan = fixture::fixture();
    let hash = executable_hash(&plan).unwrap();
    let instance = installed::root(dir.path(), 10, &key(1), &plan);
    let space_row = {
        let mut store = Store::open(installed::path(dir.path(), 10)).unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        let indexes = store.indexes(RELATION).unwrap();
        labels
            .write(&mut store, |tx| {
                let hidden = tx.intern_class(Label {
                    confidentiality: vec![vec![Atom::User(did(&OUTSIDER.0))]],
                    ..Default::default()
                })?;
                for id in [PRIVATE, ROW, [9; 32]] {
                    let mut row = Row {
                        id,
                        partition: 0,
                        owner: instance,
                        issuer: None,
                        labels: Default::default(),
                        expiry: None,
                        version: 1,
                        occurrence: None,
                        fields: [(0, Value::Int(7))].into(),
                        field_labels: Default::default(),
                        reference_labels: Default::default(),
                        visibility: indexes.iter().map(|&i| (i, 0)).collect(),
                    };
                    if id == PRIVATE {
                        row.labels.declared = hidden;
                    }
                    if id == ROW {
                        row.field_labels.insert(0, hidden);
                    }
                    tx.upsert_row(RELATION, &row)?;
                }
                Ok(())
            })
            .unwrap();
        *space_instance(&store).unwrap().as_bytes()
    };
    let public = dir.path().join("public");
    std::fs::create_dir(&public).unwrap();
    let auth = Auth::new(key(99), Default::default()).unwrap();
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
    let mut s = open(addr, 1, instance).await;
    let mut e = socket::browser_event(&s, 10, hash, &[5; 32]);
    e.space = installed::id(10).to_vec();
    let event = Core::encode_event(&e).unwrap();
    let request = |id| {
        Resolve {
            request_id: 13,
            address: Address::new(
                Authority::new("127.0.0.1", Some(addr.port())).unwrap(),
                Some(did(&installed::id(10))),
                Some(Entity::Row(id)),
                vec![],
            )
            .unwrap()
            .to_string(),
        }
        .encode()
        .unwrap()
    };
    let refused = |bytes: &[u8]| {
        let ServerMessage::Frame(frame) = ServerMessage::decode(bytes).unwrap() else {
            panic!()
        };
        assert!(
            matches!(&frame.replies[0].kind,Outcome::Rejected{reason} if reason.class()==ReasonClass::NotFound)
        );
    };
    refused(&exchange(&mut s, event.clone()).await);
    let miss = ResolvedMessage::decode(&exchange(&mut s, request([0; 32])).await).unwrap();
    assert_eq!(miss.result, Resolved::NotFound);
    refused(&exchange(&mut s, event.clone()).await);
    let hit = ResolvedMessage::decode(&exchange(&mut s, request(instance)).await).unwrap();
    assert_eq!((hit.seq, hit.request_id), (4, 13));
    let Resolved::Found {
        entity: id,
        canonical,
        ..
    } = hit.result
    else {
        panic!()
    };
    assert_eq!(id, instance);
    let ServerMessage::Frame(frame) =
        ServerMessage::decode(&exchange(&mut s, event.clone()).await).unwrap()
    else {
        panic!()
    };
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    let mut peer = open(addr, 1, instance).await;
    refused(&exchange(&mut peer, event).await);
    let mut outsider = open(addr, 2, instance).await;
    let copy = Resolve {
        request_id: 13,
        address: canonical,
    }
    .encode()
    .unwrap();
    assert_eq!(
        ResolvedMessage::decode(&exchange(&mut outsider, copy).await)
            .unwrap()
            .result,
        Resolved::NotFound
    );
    let sub = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 1,
        request_id: 1,
        space: installed::id(10).to_vec(),
        instance: id.to_vec(),
        view: 0,
        parameters: vec![],
        window: ViewWindow {
            count: 1,
            cursor: vec![],
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    });
    assert!(matches!(
        ServerMessage::decode(&exchange(&mut outsider, sub.encode().unwrap()).await),
        Ok(ServerMessage::Refusal(_))
    ));
    let lookup = ResolvedMessage::decode(&exchange(&mut s, request(PRIVATE)).await).unwrap();
    assert_eq!(lookup.result, Resolved::NotFound);
    for id in [space_row, ROW, [9; 32]] {
        let reply = ResolvedMessage::decode(&exchange(&mut s, request(id)).await).unwrap();
        assert!(
            matches!(reply.result, Resolved::Found {space,entity,..} if space == installed::id(10) && entity == id),
            "{reply:?}"
        );
    }
    for (index, id) in [[9; 32], ROW].into_iter().enumerate() {
        let mut parameters = 1u32.to_le_bytes().to_vec();
        parameters.push(5);
        parameters.extend(32u32.to_le_bytes());
        parameters.extend(id);
        let read = SubscribeMessage {
            sub_id: 20 + index as u32,
            request_id: 20 + index as u32,
            space: installed::id(10).to_vec(),
            instance: space_row.to_vec(),
            view: commonfabric_core_server::describe::ROW,
            parameters,
            window: ViewWindow {
                count: 1,
                cursor: vec![],
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        }
        .encode_read(&commonfabric_core_server::protocol::ReadOptions {
            once: true,
            ..Default::default()
        })
        .unwrap();
        let reply = ServerMessage::decode(&exchange(&mut s, read).await).unwrap();
        if id == ROW {
            assert!(matches!(reply, ServerMessage::Refusal(_)));
        } else {
            assert!(matches!(reply, ServerMessage::First(_)));
        }
    }
    drop((s, peer, outsider));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

/// Instances of a pattern can run different versions. A person's own row has the rules
/// of the version that its instance runs.
#[test]
fn a_personal_row_has_the_rules_of_its_own_instance() {
    use commonfabric_core_ir::{bundle::content_hash, identity::Id};
    use commonfabric_core_store::space::AdminChange;

    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::default();
    let other = Id::from_bytes([30; 32]);
    for strict_root in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        store.prepare_instances().unwrap();
        for (person, role) in [(OWNER, Role::Owner), (WRITER, Role::Reader)] {
            store
                .set_member(Subject::Principal(person), Some(role))
                .unwrap();
        }
        let mut version = |strict: bool| {
            install_with(&mut store, Some("title"), "add", Scope::PerUser, |plan| {
                if strict {
                    let (atom, mut def) = owner_only();
                    def.confidentiality.clauses.insert(PolicyClause {
                        alternatives: [atom].into(),
                    });
                    plan.policies.insert(PolicyId(42), def);
                    let relation = plan.relations.get_mut(&fixture::REL).unwrap();
                    relation.policies.write_ceiling = Some(PolicyId(42));
                }
            })
        };
        let earlier = version(!strict_root);
        let root = version(strict_root);
        let child = Instance {
            id: other,
            ..earlier
        };
        store
            .write(|w| {
                w.create_instance(child, &Default::default())?;
                let change = AdminChange::Instantiate {
                    id: *other.as_bytes(),
                    lineage: root.lineage.0,
                    root: false,
                    delegate: None,
                };
                w.record_admin(1, OWNER, change)
            })
            .unwrap();
        for (instance, strict) in [(root.id, strict_root), (other, !strict_root)] {
            let id = content_hash(&[*instance.as_bytes(), ROW].concat());
            let indexes = store.indexes(RELATION).unwrap();
            LabelStore::open(&store)
                .unwrap()
                .write(&mut store, |tx| {
                    let class = tx.intern_class(Label::default())?;
                    let row = Row {
                        id,
                        partition: u32::from_le_bytes(WRITER.0[..4].try_into().unwrap()),
                        owner: content_hash(&[*instance.as_bytes(), WRITER.0].concat()),
                        issuer: None,
                        labels: commonfabric_core_store::binding::RowLabels {
                            existence: class,
                            ..Default::default()
                        },
                        expiry: None,
                        version: 1,
                        occurrence: None,
                        fields: [(0, Value::Int(7)), (1, Value::Int(8))].into(),
                        field_labels: Default::default(),
                        reference_labels: Default::default(),
                        visibility: indexes.iter().map(|&i| (i, class)).collect(),
                    };
                    tx.upsert_row(RELATION, &row)?;
                    Ok(())
                })
                .unwrap();
            let actor = resolver(&authority, &roles, WRITER);
            for tokens in [&[][..], &["title"]] {
                let found = actor.resolve(&store, &address(Some(Entity::Row(id)), tokens));
                let found = matches!(found, Resolved::Found { .. });
                assert_eq!(found, !strict, "{strict_root}, {tokens:?}");
            }
        }
    }
}

/// A policy to which the caller adds the space's owner.
fn owner_only() -> (PolicyAtom, PolicyDef) {
    let atom = PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![AtomParameter::Principal {
            value: did(&OWNER.0).as_str().into(),
        }],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let def = PolicyDef {
        confidentiality: Confidentiality {
            clauses: Default::default(),
        },
        integrity: IntegrityExpr::None,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    };
    (atom, def)
}

#[test]
fn direct_describe_and_resolve_check_every_row_and_field_component() {
    use commonfabric_core_server::resolve::SessionIds;
    let dir = tempfile::tempdir().unwrap();
    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::default();
    let actor = resolver(&authority, &roles, READER);
    let title = address(Some(Entity::Row(ROW)), &["title"]);
    let bare = address(Some(Entity::Row(ROW)), &[]);
    for component in [
        "public",
        "declared",
        "link",
        "derived",
        "field",
        "existence",
        "relation_floor",
        "field_floor",
        "integrity",
        "write_ceiling",
    ] {
        let (mut store, _) = setup_with(&dir.path().join(component), |plan| {
            let policy = PolicyId(42);
            let (mut atom, mut def) = owner_only();
            let relation = plan.relations.get_mut(&fixture::REL).unwrap();
            let field = relation.fields.get_mut(&FieldId(1)).unwrap();
            match component {
                "existence" => relation.policies.existence = Some(policy),
                "relation_floor" => relation.policies.declared_floor = Some(policy),
                "field_floor" => field.floor = Some(policy),
                "write_ceiling" => relation.policies.write_ceiling = Some(policy),
                "integrity" => {
                    field.ty.requires_integrity = Some(policy);
                    let TypeDef::Row { fields } = &mut plan.types[fixture::ROW.0 as usize] else {
                        unreachable!()
                    };
                    fields.insert(FieldId(1), field.ty.clone());
                }
                _ => return,
            }
            if component == "integrity" {
                atom.kind = atom_kind::AUTHORED_BY;
                def.integrity = IntegrityExpr::Atom { atom };
            } else {
                def.confidentiality.clauses.insert(PolicyClause {
                    alternatives: [atom].into(),
                });
            }
            plan.policies.insert(policy, def);
        });
        let instance = *space_instance(&store).unwrap().as_bytes();
        let mut ids = SessionIds::default();
        ids.sent(SPACE, instance);
        ids.sent(SPACE, ROW);
        let mut row = store.read(|s| s.get(RELATION, &ROW)).unwrap().unwrap();
        let private = store
            .read(|s| s.get(RELATION, &PRIVATE))
            .unwrap()
            .unwrap()
            .labels
            .existence;
        match component {
            "declared" => row.labels.declared = private,
            "link" => row.labels.link = private,
            "derived" => row.labels.derived = private,
            "field" => {
                row.field_labels.insert(1, private);
            }
            _ => {}
        }
        let mut labels = LabelStore::open(&store).unwrap();
        labels
            .write(&mut store, |tx| tx.upsert_row(RELATION, &row))
            .unwrap();
        assert_eq!(
            actor.row(&store, &ids, instance, ROW).is_some(),
            component == "public",
            "{component}"
        );
        let row_visible = !matches!(
            component,
            "declared" | "link" | "existence" | "relation_floor" | "write_ceiling"
        );
        for (address, allowed) in [(&title, component == "public"), (&bare, row_visible)] {
            let result = actor.resolve(&store, address);
            if allowed {
                assert!(matches!(result, Resolved::Found { .. }), "{component}");
            } else {
                assert_eq!(result, Resolved::NotFound, "{component}");
            }
        }
    }
}

fn bounded_owner() -> commonfabric_core_server::lifecycle::chain::Verified {
    use commonfabric_core_identity::{Delegation, Kind as DelegationKind, Scope as SessionScope};
    use commonfabric_core_server::lifecycle::SessionConfig;
    use commonfabric_core_server::lifecycle::chain::verify_open;
    let signer = key(2);
    let link = Delegation::issue(
        &key(1),
        signer.did().clone(),
        Some(key(99).did().clone()),
        DelegationKind::Represents,
        SessionScope {
            reads: Some(vec![]),
            ..SessionScope::ALL
        },
        0,
        Some(60_000),
    )
    .unwrap();
    let open = Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce: [7; 16],
        keys: vec![link.issuer_key.to_vec()],
        signing_key: signer.public_key().to_vec(),
        signature: signer.try_sign1(b"scope").unwrap(),
        chain: vec![link.encode_detached().unwrap()],
        scope: None,
        client: None,
    };
    let config = SessionConfig::default();
    verify_open(&key(99), &open, b"scope", config.delegations.as_ref(), 1).unwrap()
}

#[test]
fn instance_read_ceiling_applies_to_the_instance_and_its_public_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, root) = setup(&dir.path().join("scope"));
    let verified = bounded_owner();
    let actor = verified.access_principal();
    store
        .set_member(Subject::Principal(actor), Some(Role::Owner))
        .unwrap();
    let class = LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User(did(&actor.0))]],
                ..Default::default()
            })
        })
        .unwrap();
    store.write(|w| w.label_instance(root.id, class)).unwrap();
    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::default();
    let admitted = resolver(&authority, &roles, actor);
    let bounded = Resolver {
        verified: Some(&verified),
        ..admitted
    };
    for id in [*root.id.as_bytes(), ROW] {
        let text = address(Some(Entity::Row(id)), &[]);
        found(admitted.resolve(&store, &text));
        assert_eq!(bounded.resolve(&store, &text), Resolved::NotFound);
    }
}

#[test]
fn direct_reads_apply_the_verified_read_ceiling_even_to_an_owner() {
    use commonfabric_core_server::resolve::SessionIds;
    let dir = tempfile::tempdir().unwrap();
    let (mut store, _) = setup(&dir.path().join("scope"));
    let verified = bounded_owner();
    let actor = verified.access_principal();
    store
        .set_member(Subject::Principal(actor), Some(Role::Owner))
        .unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let mut row = store.read(|s| s.get(RELATION, &ROW)).unwrap().unwrap();
    labels
        .write(&mut store, |tx| {
            row.labels.declared = tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User(did(&actor.0))]],
                ..Default::default()
            })?;
            tx.upsert_row(RELATION, &row)
        })
        .unwrap();
    let authority = Authority::new("host", None).unwrap();
    let roles = SpaceRoles::default();
    let mut reader = resolver(&authority, &roles, actor);
    let instance = *space_instance(&store).unwrap().as_bytes();
    let mut ids = SessionIds::default();
    ids.sent(SPACE, instance);
    ids.sent(SPACE, ROW);
    let text = address(Some(Entity::Row(ROW)), &["title"]);
    assert!(reader.row(&store, &ids, instance, ROW).is_some());
    found(reader.resolve(&store, &text));
    reader.verified = Some(&verified);
    assert!(reader.row(&store, &ids, instance, ROW).is_none());
    assert_eq!(reader.resolve(&store, &text), Resolved::NotFound);
}
