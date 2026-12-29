//! Exercises verified bindings against SQLite. The pushdown measurement uses
//! a separate provider process and counts both directions on a loopback socket.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::PathBuf,
    process::Command,
    sync::LazyLock,
};

use commonfabric_core_exec::{
    VerifiedPlan,
    across::{Export, Viewer},
    instances::{Field, Shape},
    mirror::{
        Delta, Dependency, Display, Edit, Lease, Mirror, Reader, RepairRequest, Scope as Peer,
        VerifiedLease,
    },
    remote::{
        Evidence,
        Failure::{Refusal, Unavailable},
        Key, LeasePolicy, Missing, RemoteField, RemoteStageRequest, RemoteStageResponse, Stage,
        Subscription, encode_reply,
    },
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{
    Atom, FactoredLabel, IntegrityAtom, IntegrityPattern, Label, LabelDictionary,
};
use commonfabric_core_store::{
    binding::{Row, Store},
    events::{Admission, EventTarget, PrincipalId},
    labels::{Grant, LabelStore},
    log::EventOutcome,
    schema::{Index, RelationKey, Value as Stored, key::Kind},
    sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent},
    two_commit::Space,
};

const SOURCE: Key = [1; 32];
const RESOURCE: Key = [8; 32];
const GRANT: Key = [4; 32];
const PEER: Peer = Peer {
    grantee: [6; 32],
    resource: RESOURCE,
    grant: GRANT,
};
const REL: RelationKey = RelationKey {
    lineage: LineageId([4; 32]),
    relation: RelationId(1),
};
const GROUP: FieldId = FieldId(7);
const SCORE: FieldId = FieldId(9);
const INDEX: Index = Index::Declared(1);
const PARAM: ParameterId = ParameterId(1);
const POINTS: FieldId = FieldId(1);
const CATEGORY: FieldId = FieldId(2);
const DISPLAY: Display = Display::WithinLease;
static EMPTY: LazyLock<BTreeMap<FieldId, Vec<IntegrityPattern>>> = LazyLock::new(BTreeMap::new);

fn name(s: &str) -> ExportName {
    ExportName {
        current: s.into(),
        former: Default::default(),
    }
}

fn id(n: u32) -> [u8; 32] {
    let mut id = [0; 32];
    id[..4].copy_from_slice(&n.to_be_bytes());
    id
}

fn row(n: u32, value: i64) -> Row {
    Row {
        id: id(n),
        partition: 0,
        owner: [17; 32],
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 0,
        occurrence: None,
        fields: [(7, Stored::Int((n / 2).into())), (9, Stored::Int(value))].into(),
        field_labels: [(7, 1), (9, 2)].into(),
        reference_labels: BTreeMap::new(),
        visibility: [(Index::Owner, 0), (INDEX, 0)].into(),
    }
}

fn plan() -> ExecutablePlan {
    let ty = FieldType {
        ty: TypeId(0),
        optional: false,
        requires_integrity: None,
    };
    let fields = [GROUP, SCORE]
        .map(|id| {
            (
                id,
                FieldDef {
                    ty: ty.clone(),
                    nested_path: None,
                    storage: StorageClass::Column,
                    default: None,
                    floor: None,
                    write_ceiling: None,
                },
            )
        })
        .into();
    let def = RelationDef {
        row_type: TypeId(1),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields,
        owner_column: None,
        policies: Default::default(),
        allow_skip: false,
        indexes: [(
            SearchIndexId(1),
            IndexDef::Ordered {
                keys: vec![
                    OrderKey {
                        column: OrderColumn::Field { field: GROUP },
                        direction: Direction::Ascending,
                    },
                    OrderKey {
                        column: OrderColumn::RowIdentity,
                        direction: Direction::Ascending,
                    },
                ],
            },
        )]
        .into(),
        source: RelationSource::Stored,
    };
    let inputs = std::collections::BTreeSet::from([ViewInput::Relation {
        relation: REL.relation,
    }]);
    let query = QueryDef {
        parameters: vec![],
        nodes: vec![QueryNode {
            row_type: TypeId(1),
            operator: Operator::Scan {
                relation: REL.relation,
            },
        }],
        output: QueryEdge {
            node: NodeId(0),
            row_type: TypeId(1),
        },
        viewer_dependent: false,
        inputs: inputs.clone(),
        identity: ElementIdentity::Input { from: NodeId(0) },
        row_set_mode: RowSetMode::Strict,
        evaluation: Evaluation::Recompute,
        guards: vec![],
    };
    let view = ViewDef {
        query: QueryId(1),
        row_type: TypeId(1),
        demand: Demand::Cold,
        inputs,
        kept: None,
        template: None,
        label: LabelExpr::Dynamic,
    };
    let mut interface = InterfaceDef::default();
    interface.outputs.insert(
        ViewId(1),
        ExportOutput {
            name: name("values"),
            row_type: TypeId(1),
            label: LabelExpr::Dynamic,
            fields: [(SCORE, "points"), (GROUP, "group")]
                .into_iter()
                .map(|(id, f)| {
                    (
                        ExportFieldId(id.0),
                        ExportField {
                            name: name(f),
                            field: id,
                            ty: ty.clone(),
                        },
                    )
                })
                .collect(),
        },
    );
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE,
            lineage: REL.lineage,
        },
        types: vec![
            TypeDef::Int,
            TypeDef::Row {
                fields: [(SCORE, ty.clone()), (GROUP, ty)].into(),
            },
            TypeDef::Opaque,
        ],
        relations: [(REL.relation, def)].into(),
        inputs: BTreeMap::new(),
        queries: [(QueryId(1), query)].into(),
        views: [(ViewId(1), view)].into(),
        constants: vec![],
        functions: vec![],
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface,
    }
}

struct Files(PathBuf);
impl Drop for Files {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn fixture(count: u32, private: bool) -> (Files, Space<'static>) {
    fixture_with_expiry(count, private, None)
}

fn fixture_with_expiry(count: u32, private: bool, expiry: Option<i64>) -> (Files, Space<'static>) {
    source_fixture(count, private, expiry, true)
}

fn source_fixture(
    count: u32,
    private: bool,
    expiry: Option<i64>,
    named: bool,
) -> (Files, Space<'static>) {
    let path = std::env::temp_dir().join(format!(
        "remote-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&path).unwrap();
    let files = Files(path);
    let mut store = Store::open(files.0.join("source")).unwrap();
    store.install_plan(&plan()).unwrap();
    if named {
        store.name_index(REL, INDEX).unwrap();
    }
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |w| {
            w.intern_class(Label::default())?;
            w.record_grant(Grant {
                id: GRANT,
                resource: RESOURCE,
                kind: "read".into(),
                grantee: Atom::User("ada".into()),
                deadline: Some(commonfabric_core_store::TimestampSecs(2)),
            })?;
            for (i, user) in [(1, "ada"), (2, "bea")] {
                assert_eq!(
                    w.intern_class(Label {
                        confidentiality: if private && i == 2 { secret() } else { vec![] },
                        integrity: vec![author(user)],
                    })?,
                    i
                );
            }
            Ok(())
        })
        .unwrap();
    for start in (0..count).step_by(100) {
        store
            .write(|tx| {
                for n in start..(start + 100).min(count) {
                    let mut item = row(n, n.into());
                    if n == 22 {
                        item.expiry = expiry.map(commonfabric_core_store::TimestampSecs);
                    }
                    tx.upsert(REL, &item)?;
                }
                Ok(())
            })
            .unwrap();
    }
    (files, Space::open(SOURCE, store, 0, |_| Ok(())).unwrap())
}

fn secret() -> Vec<Vec<Atom>> {
    vec![vec![Atom::Service("team".into())]]
}

fn evidence(private: bool) -> Evidence {
    FactoredLabel::try_from(Label {
        confidentiality: if private { secret() } else { vec![] },
        integrity: vec![],
    })
    .unwrap()
    .into()
}

fn author(user: &str) -> IntegrityAtom {
    IntegrityAtom::AuthoredBy {
        sender: user.into(),
        message_id: None,
    }
}

fn viewer() -> Viewer<'static> {
    Viewer {
        user: "ada",
        facts: &[],
        limit: None,
        grant: GRANT,
        now: 0,
        required: &EMPTY,
    }
}
fn reader() -> Reader<'static> {
    Reader {
        scope: PEER,
        facts: &[],
        limit: None,
        required: &EMPTY,
    }
}

fn stage<'a>(p: &'a VerifiedPlan<'a>, both: bool) -> Stage<'a> {
    let mut shape = Shape::default();
    shape.parameters.insert(PARAM, Kind::Int);
    for (field, s) in [(POINTS, "points"), (CATEGORY, "group")] {
        if both || field == POINTS {
            shape.fields.insert(
                field,
                Field {
                    name: Some(name(s)),
                    ..Field::required(Kind::Int)
                },
            );
        }
    }
    Stage::bind(
        Export {
            space: SOURCE,
            resource: RESOURCE,
            view: ViewId(1),
            plan: p,
            index: SearchIndexId(1),
            parameters: vec![PARAM],
        },
        &shape,
    )
    .unwrap()
}

fn request(generation: u64) -> RemoteStageRequest {
    RemoteStageRequest {
        source_space: SOURCE,
        generation,
        export_view: ViewId(1),
        parameters: [(
            PARAM,
            RemoteField {
                value: Some(Stored::Int(11)),
                labels: vec![evidence(false)],
                references: BTreeMap::new(),
                wrapped: false,
            },
        )]
        .into(),
        projected_fields: [POINTS].into(),
        window: 2,
        viewer_clearance: GRANT,
    }
}

fn direct(
    stage: &Stage<'_>,
    space: &Space<'_>,
    request: &RemoteStageRequest,
    viewer: &Viewer<'_>,
) -> RemoteStageResponse {
    Stage::execute(Some(stage), Some(space), request, viewer)
        .unwrap()
        .0
}

fn send(socket: &mut TcpStream, bytes: &[u8]) {
    socket
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .unwrap();
    socket.write_all(bytes).unwrap();
}

fn receive(socket: &mut TcpStream) -> Vec<u8> {
    let mut n = [0; 4];
    socket.read_exact(&mut n).unwrap();
    let mut bytes = vec![0; u32::from_be_bytes(n) as usize];
    socket.read_exact(&mut bytes).unwrap();
    bytes
}

#[test]
fn t_xspace_4() {
    if let Ok(endpoint) = std::env::var("CRR_STAGE_ENDPOINT") {
        let count = std::env::var("CRR_STAGE_ROWS").unwrap().parse().unwrap();
        let mut socket = TcpStream::connect(endpoint).unwrap();
        let (_files, space) = fixture(count, false);
        let plan = plan();
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let stage = stage(&verified, false);
        socket
            .write_all(&space.durable().generation.to_be_bytes())
            .unwrap();
        let request = RemoteStageRequest::decode(&receive(&mut socket)).unwrap();
        let (image, work) =
            Stage::execute(Some(&stage), Some(&space), &request, &viewer()).unwrap();
        assert_eq!(work.rows_decoded, 2);
        assert!(work.read_steps < 1000);
        send(&mut socket, &image.encode().unwrap());
        return;
    }
    let measure = |count: u32| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut provider = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "t_xspace_4"])
            .env(
                "CRR_STAGE_ENDPOINT",
                listener.local_addr().unwrap().to_string(),
            )
            .env("CRR_STAGE_ROWS", count.to_string())
            .spawn()
            .unwrap();
        let (mut socket, _) = listener.accept().unwrap();
        let mut generation = [0; 8];
        socket.read_exact(&mut generation).unwrap();
        let query = request(u64::from_be_bytes(generation));
        let mut wire = generation.to_vec();
        let image = query
            .exchange(|bytes| {
                send(&mut socket, bytes);
                let reply = receive(&mut socket);
                for frame in [bytes, reply.as_slice()] {
                    wire.extend_from_slice(&(frame.len() as u32).to_be_bytes());
                    wire.extend_from_slice(frame);
                }
                Ok(reply)
            })
            .unwrap();
        assert!(provider.wait().unwrap().success());
        assert_eq!(image.rows.len(), 2);
        for (n, item) in image.rows.iter().enumerate() {
            assert_eq!(item.fields.len(), 1);
            assert_eq!(item.fields[&POINTS].value, Some(Stored::Int(22 + n as i64)));
            assert_eq!(item.fields[&POINTS].labels[0].integrity(), &[author("bea")]);
        }
        eprintln!(
            "{count} rows, 2 decoded, 2 crossed, {} framed bytes",
            wire.len()
        );
        wire
    };
    assert_eq!(measure(100), measure(10_000));
}

#[test]
fn t_xspace_1_preserves_empty_refused_and_each_unavailable_cause() {
    let (_files, space) = fixture(0, false);
    let plan = plan();
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let stage = stage(&verified, false);
    let q = request(space.durable().generation);
    let run = |binding, source, user| {
        q.exchange(|bytes| {
            let request = RemoteStageRequest::decode(bytes).unwrap();
            let result = Stage::execute(binding, source, &request, &Viewer { user, ..viewer() })
                .map(|x| x.0);
            Ok(encode_reply(result).unwrap())
        })
    };
    assert!(
        run(Some(&stage), Some(&space), "ada")
            .unwrap()
            .rows
            .is_empty()
    );
    assert_eq!(run(Some(&stage), Some(&space), "other"), Err(Refusal));
    assert_eq!(
        run(None, Some(&space), "ada"),
        Err(Unavailable(Missing::Binding))
    );
    assert_eq!(run(Some(&stage), None, "ada"), Err(Refusal));
    assert_eq!(
        q.exchange(|_| Err(std::io::ErrorKind::NotConnected.into())),
        Err(Unavailable(Missing::Unreachable))
    );
    assert_eq!(
        q.exchange(|_| Ok(encode_reply(Err(Unavailable(Missing::Lease))).unwrap())),
        Err(Unavailable(Missing::Lease))
    );
}

fn policy() -> LeasePolicy {
    LeasePolicy {
        id: [5; 32],
        scope: PEER,
        ceiling: evidence(false),
        lifetime_ms: 100,
        skew_allowance_ms: 10,
    }
}

fn subscription(policy: &LeasePolicy) -> Subscription<'_> {
    Subscription {
        policy,
        peer: PEER.grantee,
        now_ms: 100,
    }
}

fn terms(image: &RemoteStageResponse) -> Lease {
    Lease {
        id: [5; 32],
        source_space: SOURCE,
        generation: image.generation,
        resource: RESOURCE,
        grant: GRANT,
        grantee: PEER.grantee,
        projection: image.projection,
        position: image.source_position,
        ceiling: evidence(false),
        issued_at_ms: 100,
        expires_at_ms: 200,
        skew_allowance_ms: 10,
    }
}

// The transport verifier is a test double. Altered terms must fail verification.
fn verified(lease: Lease) -> VerifiedLease {
    let expected = lease.encode().unwrap();
    Lease::decode(&expected)
        .unwrap()
        .verify(|received| received.encode().unwrap() == expected)
        .unwrap()
}

fn snapshot() -> RemoteStageResponse {
    let (_files, space) = fixture(24, false);
    let plan = plan();
    let p = commonfabric_core_verify::verify_plan(&plan).unwrap();
    direct(
        &stage(&p, false),
        &space,
        &request(space.durable().generation),
        &viewer(),
    )
}

fn install(image: RemoteStageResponse) -> Mirror {
    Mirror::install(verified(terms(&image)), PEER, image, 100).unwrap()
}

fn delta(image: &RemoteStageResponse, position: u64, edits: Vec<Edit>) -> Delta {
    Delta {
        lease: verified(Lease {
            position,
            ..terms(image)
        }),
        from: position - 1,
        labels: image.labels.clone(),
        edits,
    }
}

#[test]
fn viewer_classes_and_field_authors_match_the_durable_read() {
    let (_files, space) = fixture(24, true);
    let plan = plan();
    let p = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let stage = stage(&p, true);
    let mut q = request(space.durable().generation);
    q.projected_fields.insert(CATEGORY);
    q.window = 1;
    let facts = [Atom::Service("team".into())];
    let permitted = Viewer {
        facts: &facts,
        ..viewer()
    };
    let image = direct(&stage, &space, &q, &permitted);
    let delivered = q.exchange(|_| Ok(image.encode().unwrap())).unwrap();
    assert_eq!(image, delivered);
    assert_eq!(delivered.rows.len(), 1);
    let row = &delivered.rows[0];
    assert_eq!(row.owner, [17; 32]);
    let mut labels = LabelDictionary::new();
    labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("unrelated".into())]],
            ..Default::default()
        })
        .unwrap();
    for (local, remote, user) in [(POINTS, SCORE, "bea"), (CATEGORY, GROUP, "ada")] {
        let field = row.fields[&local]
            .restore(
                &plan,
                &plan.relations[&REL.relation].fields[&remote].ty,
                &mut labels,
            )
            .unwrap();
        let label = labels.resolve(&field.label).unwrap();
        assert_eq!(label.integrity(), &[author(user)]);
        assert_eq!(
            label.confidentiality(),
            if local == POINTS { secret() } else { vec![] }
        );
    }
    assert_eq!(
        Mirror::install(verified(terms(&image)), PEER, image.clone(), 100).err(),
        Some(Refusal)
    );
    let lease = Lease {
        ceiling: evidence(true),
        ..terms(&image)
    };
    let mut mirror = Mirror::install(verified(lease), PEER, delivered, 100).unwrap();
    let floor = |author: &str| {
        BTreeMap::from([(
            POINTS,
            vec![IntegrityPattern::AuthoredBy {
                sender: Some(author.into()),
                message_id: None,
            }],
        )])
    };
    let team = vec![facts.to_vec()];
    for (facts, required, limit, allowed) in [
        (&facts[..], floor("bea"), None, true),
        (&facts[..], floor("bea"), Some(&team), true),
        (&facts[..], floor("bea"), Some(&vec![]), false),
        (&facts[..], floor("ada"), None, false),
        (&[][..], floor("bea"), None, false),
    ] {
        let source = Stage::execute(
            Some(&stage),
            Some(&space),
            &q,
            &Viewer {
                facts,
                limit,
                required: &required,
                ..viewer()
            },
        );
        let local = mirror.read(
            &Reader {
                facts,
                limit,
                required: &required,
                ..reader()
            },
            100,
            DISPLAY,
        );
        if allowed {
            let (direct, _) = source.unwrap();
            let local = local.unwrap();
            assert_eq!(local.rows, direct.rows);
            assert_eq!(local.labels, &direct.labels);
            assert_eq!(
                local.token.dependency,
                Dependency {
                    source_space: SOURCE,
                    generation: direct.generation,
                    mirror_position: direct.source_position
                }
            );
        } else {
            assert_eq!(source.err(), Some(Refusal));
            assert_eq!(local.unwrap_err(), Refusal);
        }
    }
}

#[test]
fn lease_scope_signature_and_strict_skew_boundary() {
    let image = snapshot();
    let lease = terms(&image);
    let mut altered = lease.clone();
    altered.expires_at_ms += 1;
    assert_eq!(
        altered.verify(|statement| statement == &lease).err(),
        Some(Refusal)
    );
    let mut mirror = install(image.clone());
    assert_eq!(
        mirror.read(&reader(), 100, Display::default()).unwrap_err(),
        Refusal
    );
    for scope in [
        Peer {
            grantee: [99; 32],
            ..PEER
        },
        Peer {
            resource: [99; 32],
            ..PEER
        },
        Peer {
            grant: [99; 32],
            ..PEER
        },
    ] {
        assert_eq!(
            Mirror::install(verified(lease.clone()), scope, image.clone(), 100).err(),
            Some(Refusal)
        );
        assert_eq!(
            mirror
                .read(&Reader { scope, ..reader() }, 100, DISPLAY)
                .unwrap_err(),
            Refusal
        );
    }
    for source_now in [200, 201, u64::MAX] {
        let mut mirror = install(image.clone());
        assert_eq!(mirror.read(&reader(), 189, DISPLAY).unwrap().rows.len(), 2);
        assert_eq!(
            mirror
                .read(&reader(), source_now - 10, DISPLAY)
                .unwrap_err(),
            Unavailable(Missing::Lease)
        );
        assert_eq!(mirror.retained_rows(), 0);
        assert_eq!(
            mirror.heartbeat(verified(lease.clone()), 100),
            Err(Unavailable(Missing::Lease))
        );
    }
    mirror
        .heartbeat(
            verified(Lease {
                expires_at_ms: 300,
                ..lease
            }),
            189,
        )
        .unwrap();
    assert!(mirror.read(&reader(), 190, DISPLAY).is_ok());
    mirror.expire(u64::MAX);
    assert_eq!(mirror.retained_rows(), 0);
}

#[test]
fn revocation_invalidates_parked_and_in_flight_results_and_discards_late_pushes() {
    let image = snapshot();
    let mut mirror = install(image.clone());
    let token = mirror.read(&reader(), 100, DISPLAY).unwrap().token;
    let n = image.source_position;
    let put = Edit::Put {
        at: 0,
        row: Box::new(image.rows[0].clone()),
    };
    mirror
        .push(
            delta(&image, n + 1, vec![Edit::Remove(image.rows[0].id)]),
            110,
        )
        .unwrap();
    assert_eq!(
        mirror.resume(token, &reader(), 110, DISPLAY).unwrap_err(),
        Unavailable(Missing::Obsolete)
    );
    assert_eq!(
        mirror.read(&reader(), 110, DISPLAY).unwrap().rows,
        &image.rows[1..]
    );
    mirror
        .push(delta(&image, n + 2, vec![put.clone()]), 120)
        .unwrap();
    let current = mirror.read(&reader(), 120, DISPLAY).unwrap();
    assert_eq!(current.rows, image.rows);
    let pending = current.token;
    assert_eq!(pending.dependency.mirror_position, n + 2);
    let late = delta(&image, n + 3, vec![put]);
    assert!(!mirror.revoke(SOURCE, [99; 32]));
    assert!(mirror.revoke(SOURCE, GRANT));
    assert_eq!(mirror.retained_rows(), 0);
    assert_eq!(mirror.push(late, 130), Err(Unavailable(Missing::Lease)));
    assert_eq!(
        mirror.resume(pending, &reader(), 130, DISPLAY).unwrap_err(),
        Unavailable(Missing::Lease)
    );
    assert_eq!(
        mirror.read(&reader(), 130, DISPLAY).unwrap_err(),
        Unavailable(Missing::Lease)
    );
    assert_eq!(mirror.retained_rows(), 0);
}

fn commit(space: &mut Space<'_>, n: u32, value: Option<i64>) {
    let target = EventTarget {
        instance: [3; 32],
        handler: 1,
        owning_row: None,
    };
    let Admission::New(admitted) = space.admit(PrincipalId(GRANT), target, None, 100).unwrap()
    else {
        panic!("admission failed")
    };
    let event = admitted.queue([9; 32], vec![], None, 100, id(n));
    let mut run = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
        let mut result = EventOverlay::new(EventOutcome::Accepted(vec![]));
        if let Some(v) = value {
            result.upserts.push((REL, row(n, v)));
        } else {
            result.deletes.push((REL, id(n)));
        }
        Ok(result)
    };
    assert_eq!(
        space
            .submit(
                vec![event],
                &mut run,
                BatchOptions {
                    coarse_time_ms: 100,
                    ..Default::default()
                }
            )
            .unwrap()
            .accepted,
        1
    );
}

#[test]
fn a_mirror_without_index_history_refreshes_a_row_that_kept_its_place() {
    let (_files, mut space) = source_fixture(24, false, None, false);
    let plan = plan();
    let p = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let stage = stage(&p, false);
    let q = request(space.durable().generation);
    let policy = policy();
    let sub = subscription(&policy);
    let (lease, image) = stage.issue(&space, &q, &viewer(), sub).unwrap();
    let mut mirror = Mirror::install(verified(lease), PEER, image.clone(), 100).unwrap();
    commit(&mut space, 22, Some(123));
    let latest = direct(&stage, &space, &q, &viewer());
    assert_eq!(image.rows[0].id, latest.rows[0].id);
    assert_ne!(image.rows[0], latest.rows[0]);
    let gap = RepairRequest::from_image(policy.id, &image, latest.source_position);
    let update = stage
        .changes(&space, &q, &viewer(), &gap, sub)
        .unwrap()
        .verify(|lease| *lease == terms(&latest))
        .unwrap();
    mirror.push(update, 120).unwrap();
    assert_eq!(
        mirror.read(&reader(), 120, DISPLAY).unwrap().rows,
        latest.rows
    );
}

#[test]
fn lost_push_blocks_until_change_index_repair_at_the_latest_observed_position() {
    let (_files, mut space) = fixture(24, false);
    let plan = plan();
    let p = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let stage = stage(&p, false);
    let q = request(space.durable().generation);
    let policy = policy();
    let sub = subscription(&policy);
    let (lease, image) = stage.issue(&space, &q, &viewer(), sub).unwrap();
    let mut mirror = Mirror::install(verified(lease), PEER, image.clone(), 100).unwrap();
    let before = mirror.read(&reader(), 100, DISPLAY).unwrap().token;
    commit(&mut space, 22, Some(123));
    let intermediate = direct(&stage, &space, &q, &viewer());
    let lost = stage
        .changes(
            &space,
            &q,
            &viewer(),
            &RepairRequest::from_image(policy.id, &image, intermediate.source_position),
            sub,
        )
        .unwrap();
    assert!(matches!(&lost.edits[..], [Edit::Put { at: 0, .. }]));
    commit(&mut space, 23, None);
    let head = direct(&stage, &space, &q, &viewer());
    assert_eq!(head.source_position, image.source_position + 2);
    let cursor = RepairRequest::from_image(policy.id, &intermediate, head.source_position);
    let bytes = stage
        .changes(&space, &q, &viewer(), &cursor, sub)
        .unwrap()
        .encode()
        .unwrap();
    let late = Delta::<Lease>::decode(&bytes)
        .unwrap()
        .verify(|lease| *lease == terms(&head))
        .unwrap();
    assert!(matches!(&late.edits[..], [Edit::Remove(_)]));
    assert_eq!(mirror.push(late, 120), Err(Unavailable(Missing::Gap)));
    assert_eq!(
        mirror.read(&reader(), 120, DISPLAY).unwrap_err(),
        Unavailable(Missing::Gap)
    );
    let bytes = mirror.repair_request().unwrap().encode().unwrap();
    let gap = RepairRequest::decode(&bytes).unwrap();
    assert_eq!(gap.after, before.dependency);
    assert_eq!(
        stage
            .changes(
                &space,
                &q,
                &viewer(),
                &gap,
                Subscription {
                    peer: [77; 32],
                    ..sub
                }
            )
            .err(),
        Some(Refusal)
    );
    let bytes = stage
        .changes(&space, &q, &viewer(), &gap, sub)
        .unwrap()
        .encode()
        .unwrap();
    let repair = Delta::<Lease>::decode(&bytes)
        .unwrap()
        .verify(|lease| *lease == terms(&head))
        .unwrap();
    assert!(matches!(
        &repair.edits[..],
        [Edit::Remove(_), Edit::Put { at: 0, .. }]
    ));
    commit(&mut space, 0, Some(777));
    let latest = direct(&stage, &space, &q, &viewer());
    assert_eq!(
        mirror.heartbeat(verified(terms(&latest)), 130),
        Err(Unavailable(Missing::Gap))
    );
    assert_eq!(mirror.repair(repair, 130), Err(Unavailable(Missing::Gap)));
    let bytes = mirror.repair_request().unwrap().encode().unwrap();
    let gap = RepairRequest::decode(&bytes).unwrap();
    let bytes = stage
        .changes(&space, &q, &viewer(), &gap, sub)
        .unwrap()
        .encode()
        .unwrap();
    let repair = Delta::<Lease>::decode(&bytes)
        .unwrap()
        .verify(|lease| *lease == terms(&latest))
        .unwrap();
    mirror.repair(repair, 140).unwrap();
    assert!(mirror.repair_request().is_none());
    let restored = mirror.read(&reader(), 140, DISPLAY).unwrap();
    assert_eq!(restored.rows, latest.rows);
    assert_eq!(
        restored.rows[0].fields[&POINTS].value,
        Some(Stored::Int(123))
    );
    assert_eq!(
        restored.token.dependency.mirror_position,
        latest.source_position
    );
    assert_eq!(
        mirror.resume(before, &reader(), 140, DISPLAY).unwrap_err(),
        Unavailable(Missing::Obsolete)
    );
}

#[test]
fn wrong_generation_and_over_ceiling_pushes_cannot_publish() {
    let image = snapshot();
    let mut mirror = install(image.clone());
    let pos = image.source_position + 1;
    let mut change = delta(&image, pos, vec![]);
    change.lease = verified(Lease {
        generation: image.generation + 1,
        position: pos,
        ..terms(&image)
    });
    assert_eq!(
        mirror.push(change, 110),
        Err(Unavailable(Missing::Generation))
    );
    let mut row = image.rows[1].clone();
    row.fields.get_mut(&POINTS).unwrap().labels[0] = evidence(true);
    let edits = vec![
        Edit::Remove(image.rows[0].id),
        Edit::Put {
            at: 0,
            row: Box::new(row),
        },
    ];
    assert_eq!(mirror.push(delta(&image, pos, edits), 110), Err(Refusal));
    assert_eq!(mirror.retained_rows(), 2);
    assert_eq!(
        mirror.read(&reader(), 110, DISPLAY).unwrap_err(),
        Unavailable(Missing::Gap)
    );
    mirror.release();
    assert_eq!(mirror.retained_rows(), 0);
}

#[test]
fn row_expiry_limits_the_lease_after_the_last_readable_second() {
    let (_files, space) = fixture_with_expiry(24, false, Some(0));
    let plan = plan();
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let stage = stage(&verified, false);
    let q = request(space.durable().generation);
    let mut policy = policy();
    policy.lifetime_ms = 5000;
    let (lease, image) = stage
        .issue(&space, &q, &viewer(), subscription(&policy))
        .unwrap();
    assert_eq!(image.rows.len(), 2);
    assert_eq!(lease.expires_at_ms, 1000);
    let (lease, image) = stage
        .issue(
            &space,
            &q,
            &Viewer { now: 1, ..viewer() },
            Subscription {
                now_ms: 1000,
                ..subscription(&policy)
            },
        )
        .unwrap();
    assert_eq!(image.rows.len(), 1);
    assert_eq!(lease.expires_at_ms, 2000);
}

#[test]
fn source_binds_grantee_resource_ceiling_and_lifetime_to_current_grant() {
    let (_files, mut space) = fixture(24, true);
    let plan = plan();
    let p = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let stage = stage(&p, false);
    let q = request(space.durable().generation);
    let facts = [Atom::Service("team".into())];
    let v = Viewer {
        facts: &facts,
        ..viewer()
    };
    let mut policy = policy();
    assert_eq!(
        stage.issue(&space, &q, &v, subscription(&policy)).err(),
        Some(Refusal)
    );
    policy.ceiling = evidence(true);
    policy.lifetime_ms = 5000;
    let (lease, image) = stage.issue(&space, &q, &v, subscription(&policy)).unwrap();
    assert_eq!(lease.expires_at_ms, 2000);
    assert_eq!(lease.ceiling, evidence(true));
    let mut mirror = Mirror::install(verified(lease), PEER, image, 100).unwrap();
    let r = Reader {
        facts: &facts,
        ..reader()
    };
    assert!(mirror.read(&r, 1989, DISPLAY).is_ok());
    assert_eq!(
        mirror.read(&r, 1990, DISPLAY).unwrap_err(),
        Unavailable(Missing::Lease)
    );
    let other = Subscription {
        peer: [99; 32],
        ..subscription(&policy)
    };
    assert_eq!(stage.issue(&space, &q, &v, other).err(), Some(Refusal));
    policy.scope.resource = [99; 32];
    assert_eq!(
        stage.issue(&space, &q, &v, subscription(&policy)).err(),
        Some(Refusal)
    );
    policy.scope = PEER;
    space
        .write_labels(|tx| tx.record_revocation(GRANT))
        .unwrap();
    assert_eq!(
        stage.issue(&space, &q, &v, subscription(&policy)).err(),
        Some(Refusal)
    );
}

#[test]
fn a_push_already_sent_over_the_socket_cannot_cross_revocation_acknowledgment() {
    if let Ok(endpoint) = std::env::var("CRR_MIRROR_ENDPOINT") {
        let mut socket = TcpStream::connect(endpoint).unwrap();
        let (_files, mut space) = fixture(24, false);
        let plan = plan();
        let p = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let stage = stage(&p, false);
        let policy = policy();
        let sub = subscription(&policy);
        let q = request(space.durable().generation);
        let (lease, image) = stage.issue(&space, &q, &viewer(), sub).unwrap();
        send(&mut socket, &lease.encode().unwrap());
        send(&mut socket, &image.encode().unwrap());
        commit(&mut space, 22, Some(555));
        let cursor = RepairRequest::from_image(lease.id, &image, space.durable().space_position);
        let push = stage.changes(&space, &q, &viewer(), &cursor, sub).unwrap();
        send(&mut socket, &push.encode().unwrap());
        space
            .write_labels(|tx| tx.record_revocation(GRANT))
            .unwrap();
        send(&mut socket, &lease.id);
        assert_eq!(receive(&mut socket), lease.id);
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut source = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "a_push_already_sent_over_the_socket_cannot_cross_revocation_acknowledgment",
        ])
        .env(
            "CRR_MIRROR_ENDPOINT",
            listener.local_addr().unwrap().to_string(),
        )
        .spawn()
        .unwrap();
    let (mut socket, _) = listener.accept().unwrap();
    let lease = Lease::decode(&receive(&mut socket)).unwrap();
    let image = RemoteStageResponse::decode(&receive(&mut socket)).unwrap();
    let expected = terms(&image);
    let mut mirror =
        Mirror::install(lease.verify(|l| *l == expected).unwrap(), PEER, image, 100).unwrap();
    let pending = mirror.read(&reader(), 100, DISPLAY).unwrap().token;
    let delayed = receive(&mut socket);
    let revoked = receive(&mut socket).try_into().unwrap();
    assert!(mirror.revoke_lease(SOURCE, revoked));
    assert_eq!(mirror.retained_rows(), 0);
    send(&mut socket, &revoked);
    assert!(source.wait().unwrap().success());
    let next = Lease {
        position: expected.position + 1,
        ..expected
    };
    let push = Delta::<Lease>::decode(&delayed)
        .unwrap()
        .verify(|l| *l == next)
        .unwrap();
    assert_eq!(mirror.push(push, 110), Err(Unavailable(Missing::Lease)));
    assert_eq!(
        mirror.resume(pending, &reader(), 110, DISPLAY).unwrap_err(),
        Unavailable(Missing::Lease)
    );
    assert_eq!(mirror.retained_rows(), 0);
}

#[test]
fn malformed_payloads_and_replies_for_another_binding_fail_closed() {
    let image = snapshot();
    let mut q = request(image.generation);
    let bytes = image.encode().unwrap();
    for end in 0..bytes.len() {
        assert_eq!(RemoteStageResponse::decode(&bytes[..end]), Err(Refusal));
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert_eq!(RemoteStageResponse::decode(&extra), Err(Refusal));
    q.parameters.get_mut(&PARAM).unwrap().value = Some(Stored::Int(12));
    assert_eq!(q.exchange(|_| Ok(bytes.clone())), Err(Refusal));
    q.generation += 1;
    assert_eq!(
        q.exchange(|_| Ok(bytes)),
        Err(Unavailable(Missing::Generation))
    );
}
