//! Uses independent SQLite files and real ingress reservations for every space.

use std::path::PathBuf;

use super::*;
use commonfabric_core_exec::{
    Datum, Value,
    across::{Export, Viewer},
    availability::Reason,
};
use commonfabric_core_kernel::{Atom, IntegrityAtom, IntegrityPattern, Label, LabelDictionary};
use commonfabric_core_store::{
    binding::{Row, Store},
    events::{Admission, EventTarget, PrincipalId},
    labels::{Grant, LabelStore},
    log::EventOutcome,
    schema::{Index, RelationKey, Value as Stored},
    sequencer::{BatchOptions, EventOverlay, OutboxEntry, OverlayView, QueuedEvent},
    two_commit::{Handoff, Space, SpaceId, Ticket},
};

const A: SpaceId = [1; 32];
const B: SpaceId = [2; 32];
const REL: RelationKey = RelationKey {
    lineage: LineageId([4; 32]),
    relation: RelationId(1),
};
const OTHER: RelationKey = RelationKey {
    relation: RelationId(2),
    ..REL
};
const GROUP: FieldId = FieldId(7);
const SCORE: FieldId = FieldId(9);
const INDEX: Index = Index::Declared(1);
const PARAM: ParameterId = ParameterId(1);

struct Files(PathBuf);
impl Files {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "across-{}-{:?}-{}",
            std::process::id(),
            std::thread::current().id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn space(&self, id: SpaceId) -> Space<'static> {
        let store = Store::open(self.0.join(id[0].to_string())).unwrap();
        Space::open(id, store, 0, |_| Ok(())).unwrap()
    }
    fn seed(&self, id: SpaceId, size: u32) {
        self.seed_plan(id, size, &plan());
    }
    fn seed_plan(&self, id: SpaceId, size: u32, source: &ExecutablePlan) {
        let mut store = Store::open(self.0.join(id[0].to_string())).unwrap();
        store.install_plan(source).unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        labels
            .write(&mut store, |w| {
                w.intern_class(Label::default())?;
                for (n, user) in [(1, "ada"), (2, "bea")] {
                    w.record_grant(Grant {
                        id: [n; 32],
                        resource: [8; 32],
                        kind: "read".into(),
                        grantee: Atom::User(user.into()),
                        deadline: None,
                    })?;
                    let class = w.intern_class(Label {
                        confidentiality: vec![],
                        integrity: vec![IntegrityAtom::AuthoredBy {
                            sender: user.into(),
                            message_id: None,
                        }],
                    })?;
                    assert_eq!(class, u32::from(n));
                }
                assert_eq!(
                    w.intern_class(Label {
                        confidentiality: vec![vec![Atom::User("ada".into())]],
                        integrity: vec![]
                    })?,
                    3
                );
                Ok(())
            })
            .unwrap();
        for start in (0..size).step_by(100) {
            store
                .write(|w| {
                    for n in start..(start + 100).min(size) {
                        let mut record = row(n, n as i64);
                        record.field_labels = [(7, 1), (9, 2)].into();
                        w.upsert(REL, &record)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap()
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
        field_labels: BTreeMap::new(),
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
            name: field("values").name.unwrap(),
            row_type: TypeId(1),
            label: LabelExpr::Dynamic,
            fields: shapes()
                .1
                .fields
                .into_iter()
                .map(|(id, f)| {
                    (
                        ExportFieldId(id.0),
                        ExportField {
                            name: f.name.unwrap(),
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
        relations: [(REL.relation, def.clone()), (OTHER.relation, def)].into(),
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

fn binding<'a>(
    plan: &'a commonfabric_core_exec::VerifiedPlan<'a>,
    space: SpaceId,
    query: bool,
) -> commonfabric_core_exec::across::Binding<'a> {
    let (mut reader, _) = shapes();
    let mut parameters = vec![];
    if query {
        parameters.push(PARAM);
        reader.parameters.insert(PARAM, Kind::Int);
    }
    Export {
        space,
        resource: [8; 32],
        plan,
        view: ViewId(1),
        index: SearchIndexId(1),
        parameters,
    }
    .bind(&reader)
    .unwrap()
}

fn viewer() -> Viewer<'static> {
    Viewer {
        user: "ada",
        grant: A,
        now: 0,
        facts: &[],
        limit: None,
        required: std::sync::LazyLock::force(&EMPTY),
    }
}
static EMPTY: std::sync::LazyLock<BTreeMap<FieldId, Vec<IntegrityPattern>>> =
    std::sync::LazyLock::new(BTreeMap::new);

#[test]
fn source_refusal_unloaded_empty_and_revoked_are_distinct() {
    let files = Files::new();
    files.seed(A, 0);
    let mut a = files.space(A);
    let p = plan();
    let verified = commonfabric_core_verify::verify_plan(&p).unwrap();
    let read = binding(&verified, A, false);
    let pos = a.durable().clone();
    let mut labels = LabelDictionary::new();
    let mut get =
        |src: Option<&Space>, v: &Viewer| read.read(src, &pos, v, &BTreeMap::new(), &mut labels);
    assert_eq!(get(None, &viewer()).err().unwrap().reason, Reason::Syncing);
    assert!(get(Some(&a), &viewer()).unwrap().output.rows.is_empty());
    assert_eq!(
        get(
            Some(&a),
            &Viewer {
                user: "bea",
                ..viewer()
            }
        )
        .err()
        .unwrap()
        .reason,
        Reason::Refused
    );
    a.write_labels(|tx| tx.record_revocation(A)).unwrap();
    assert_eq!(
        read.read(Some(&a), &pos, &viewer(), &BTreeMap::new(), &mut labels)
            .err()
            .unwrap()
            .reason,
        Reason::Refused
    );
}

#[test]
fn cross_space_projection_keeps_the_expiry_second_and_drops_the_row_without_a_write() {
    let files = Files::new();
    files.seed(A, 0);
    let mut store = Store::open(files.0.join(A[0].to_string())).unwrap();
    let mut expiring = row(1, 7);
    expiring.expiry = Some(commonfabric_core_store::TimestampSecs(5));
    store.write(|writer| writer.upsert(REL, &expiring)).unwrap();
    store.park().unwrap();
    let source = files.space(A);
    let plan = plan();
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let read = binding(&verified, A, false);
    let mut labels = LabelDictionary::new();
    for (now, count) in [(4, 1), (5, 1), (6, 0)] {
        let result = read
            .read(
                Some(&source),
                source.durable(),
                &Viewer { now, ..viewer() },
                &BTreeMap::new(),
                &mut labels,
            )
            .unwrap();
        assert_eq!(result.output.rows.len(), count, "time {now}");
    }
}

#[test]
fn pushdown_reads_only_matches_and_preserves_both_authors() {
    for count in [100, 10_000] {
        let files = Files::new();
        files.seed(A, count);
        let a = files.space(A);
        let p = plan();
        let verified = commonfabric_core_verify::verify_plan(&p).unwrap();
        let read = binding(&verified, A, true);
        let mut labels = LabelDictionary::new();
        labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("unrelated".into())]],
                ..Default::default()
            })
            .unwrap();
        let args = [(PARAM, Datum::new(Value::Int(11), labels.public()))].into();
        let result = read
            .read(Some(&a), a.durable(), &viewer(), &args, &mut labels)
            .unwrap();
        assert_eq!(result.work.rows_decoded, 2, "{:?}", result.work);
        assert!(result.work.read_steps < 1000, "{:?}", result.work);
        assert_eq!(result.output.rows.len(), 2);
        for (n, r) in result.output.rows.iter().enumerate() {
            assert_eq!(
                *r.field(FieldId(1)).unwrap().value,
                Value::Int(22 + n as i64)
            );
            for (field, user) in [(1, "bea"), (2, "ada")] {
                let label = &r.field(FieldId(field)).unwrap().label;
                assert_eq!(
                    labels.resolve(label).unwrap().integrity(),
                    &[IntegrityAtom::AuthoredBy {
                        sender: user.into(),
                        message_id: None
                    }]
                );
            }
        }
        let required = [(
            FieldId(1),
            vec![IntegrityPattern::AuthoredBy {
                sender: Some("ada".into()),
                message_id: None,
            }],
        )]
        .into();
        assert_eq!(
            read.read(
                Some(&a),
                a.durable(),
                &Viewer {
                    required: &required,
                    ..viewer()
                },
                &args,
                &mut labels
            )
            .err()
            .unwrap()
            .reason,
            Reason::Refused
        );
    }
}

#[test]
fn source_seeks_on_a_field_the_reader_does_not_request() {
    let files = Files::new();
    files.seed(A, 100);
    let a = files.space(A);
    let p = plan();
    let verified = commonfabric_core_verify::verify_plan(&p).unwrap();
    let (mut input, _) = shapes();
    input.fields.remove(&FieldId(2));
    input.parameters.insert(PARAM, Kind::Int);
    let read = Export {
        space: A,
        resource: [8; 32],
        plan: &verified,
        view: ViewId(1),
        index: SearchIndexId(1),
        parameters: vec![PARAM],
    }
    .bind(&input)
    .unwrap();
    assert_eq!(read.fields(), &BTreeMap::from([(FieldId(1), SCORE)]));
    let mut labels = LabelDictionary::new();
    let args = [(PARAM, Datum::new(Value::Int(11), labels.public()))].into();
    let read = read
        .read(Some(&a), a.durable(), &viewer(), &args, &mut labels)
        .unwrap();
    assert_eq!(read.work.rows_decoded, 2);
    assert_eq!(read.output.rows.len(), 2);
    for (i, row) in read.output.rows.iter().enumerate() {
        let Value::Record(fields) = &*row.record.value else {
            panic!("Expected a record")
        };
        assert_eq!(fields.len(), 1);
        assert_eq!(*fields[&1].value, Value::Int(22 + i as i64));
    }
}

#[test]
fn source_enforces_view_export_and_order_policies_before_returning_rows() {
    for layer in 0..3 {
        let files = Files::new();
        let mut p = plan();
        let policy = PolicyId(0);
        p.policies.insert(
            policy,
            PolicyDef {
                confidentiality: Confidentiality {
                    clauses: [PolicyClause {
                        alternatives: [PolicyAtom {
                            kind: atom_kind::USER,
                            parameters: vec![AtomParameter::Principal {
                                value: "ada".into(),
                            }],
                            guards: Default::default(),
                            evidence: Default::default(),
                        }]
                        .into(),
                    }]
                    .into(),
                },
                integrity: IntegrityExpr::None,
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            },
        );
        let declared = LabelExpr::Declared { policy };
        match layer {
            0 => p.views.get_mut(&ViewId(1)).unwrap().label = declared,
            1 => p.interface.outputs.get_mut(&ViewId(1)).unwrap().label = declared,
            _ => {
                p.relations
                    .get_mut(&REL.relation)
                    .unwrap()
                    .fields
                    .get_mut(&GROUP)
                    .unwrap()
                    .floor = Some(policy)
            }
        }
        files.seed_plan(A, 4, &p);
        let a = files.space(A);
        let verified = commonfabric_core_verify::verify_plan(&p).unwrap();
        let read = binding(&verified, A, true);
        let mut labels = LabelDictionary::new();
        let args = [(PARAM, Datum::new(Value::Int(1), labels.public()))].into();
        let bea = Viewer {
            user: "bea",
            grant: B,
            ..viewer()
        };
        assert_eq!(
            read.read(Some(&a), a.durable(), &bea, &args, &mut labels)
                .err()
                .unwrap()
                .reason,
            Reason::Refused
        );
        let result = read
            .read(Some(&a), a.durable(), &viewer(), &args, &mut labels)
            .unwrap();
        assert_eq!(result.output.rows.len(), 2);
        assert_eq!(
            labels
                .resolve(&result.output.existence)
                .unwrap()
                .confidentiality(),
            &[vec![Atom::User("ada".into())]]
        );
        assert_eq!(
            labels
                .resolve(&result.output.rows[0].field(FieldId(2)).unwrap().label)
                .unwrap()
                .integrity(),
            &[IntegrityAtom::AuthoredBy {
                sender: "ada".into(),
                message_id: None
            }]
        );
    }
}

fn direct(space: &Space<'_>) -> Vec<Row> {
    space
        .store()
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(REL))
        .unwrap()
}

#[test]
fn viewer_class_parity_and_join_recompute_after_either_space_parks() {
    let files = Files::new();
    files.seed(A, 4);
    files.seed(B, 3);
    let p = plan();
    let verified = commonfabric_core_verify::verify_plan(&p).unwrap();
    let left = binding(&verified, A, false);
    let right = binding(&verified, B, true);
    let mut a = files.space(A);
    let mut b = files.space(B);
    for turn in 0..3 {
        match turn {
            1 => {
                a.park().unwrap();
                a = files.space(A);
            }
            2 => {
                b.park().unwrap();
                b = files.space(B);
            }
            _ => {}
        }
        for (user, grant) in [("ada", A), ("bea", B)] {
            let v = Viewer {
                user,
                grant,
                ..viewer()
            };
            let mut labels = LabelDictionary::new();
            let rows = left
                .read(Some(&a), a.durable(), &v, &BTreeMap::new(), &mut labels)
                .unwrap()
                .output
                .rows;
            let mut actual = vec![];
            let mut expected = vec![];
            let local = direct(&a);
            assert_eq!(rows.len(), local.len());
            for (r, source) in rows.iter().zip(local) {
                assert_eq!(r.id.as_bytes(), &source.id);
                let args = [(PARAM, r.field(FieldId(2)).unwrap().clone())].into();
                let joined = right
                    .read(Some(&b), b.durable(), &v, &args, &mut labels)
                    .unwrap();
                for other in joined.output.rows {
                    actual.push((*r.id.as_bytes(), *other.id.as_bytes()));
                }
                for other in direct(&b) {
                    if source.fields[&7] == other.fields[&7] {
                        expected.push((source.id, other.id))
                    }
                }
            }
            assert_eq!(actual, expected);
            assert_eq!(actual.len(), 6);
        }
    }
}

fn target(handler: u32) -> EventTarget {
    EventTarget {
        instance: [3; 32],
        handler,
        owning_row: None,
    }
}

fn setup() -> Files {
    let files = Files::new();
    files.seed(A, 0);
    files.seed(B, 0);
    files
}

/// Commits one row and its optional handoff. The observer can end the process
/// on either side of the sync, with independent readers on both databases.
fn commit(
    space: &mut Space<'_>,
    event: QueuedEvent,
    record: Row,
    send: Option<&Handoff>,
    mut observe: impl FnMut(bool),
) -> (u64, EventOutcome) {
    let mut apply = |q: &QueuedEvent, _: &mut OverlayView<'_>| {
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![1]));
        overlay.upserts.push((REL, record.clone()));
        overlay.outbox.push(OutboxEntry {
            idempotency_key: q.random_seed,
            sink: vec![3],
            payload: vec![1],
            label: 0,
            principal: q.principal,
            expires_at_ms: 1000,
        });
        Ok(overlay)
    };
    let report = space
        .submit(
            vec![event],
            &mut apply,
            BatchOptions {
                write_plane: Some(Box::new(|writer, _| {
                    if let Some(handoff) = send {
                        handoff.stage(writer)?;
                    }
                    observe(false);
                    Ok(())
                })),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(report.accepted, 1);
    assert_eq!(report.outbox.len(), 1);
    observe(true);
    report.outcomes[0].clone()
}

fn write_row(
    space: &mut Space<'_>,
    record: Row,
    send: Option<&Handoff>,
    observe: impl FnMut(bool),
) -> u64 {
    let Admission::New(event) = space
        .admit(PrincipalId([7; 32]), target(1), None, 0)
        .unwrap()
    else {
        panic!("Expected a new write")
    };
    let event = event.queue([9; 32], vec![], None, 0, record.id);
    commit(space, event, record, send, observe).0
}

fn deliver(space: &mut Space<'_>, handoff: &Handoff) -> Admission {
    space
        .admit(
            PrincipalId(handoff.principal),
            handoff.target,
            Some(handoff.ticket.retry_key()),
            0,
        )
        .unwrap()
}

#[test]
fn two_commit_crash_matrix() {
    if let Ok(dir) = std::env::var("CRR2_M6_CHILD") {
        let files = std::mem::ManuallyDrop::new(Files(dir.into()));
        let point: u8 = std::env::var("CRR2_M6_POINT").unwrap().parse().unwrap();
        let (mut a, mut b) = (files.space(A), files.space(B));
        let mut readers = [&a, &b].map(|space| space.store().reader().unwrap());
        let mut step = |at| {
            for (reader, boundary) in readers.iter_mut().zip([2, 5]) {
                let visible = reader.read(|snapshot| snapshot.get(REL, &id(7))).unwrap();
                assert_eq!(visible.is_some(), at >= boundary);
            }
            if at == point {
                std::process::exit(81);
            }
        };
        let handoff = Handoff {
            ticket: Ticket {
                source: A,
                generation: a.durable().generation,
                batch: 1,
                ordinal: 0,
            },
            destination: B,
            rule: 10,
            key: id(7),
            depth: 1,
            label: Default::default(),
            principal: [4; 32],
            target: target(10),
            plan: [9; 32],
            held_until: None,
        };
        write_row(&mut a, row(7, 1), Some(&handoff), |synced| {
            step(if synced { 2 } else { 1 })
        });
        let Admission::New(delivery) = deliver(&mut b, &handoff) else {
            panic!("Expected a new delivery")
        };
        step(3);
        let event = delivery.queue(handoff.plan, vec![], None, 0, handoff.key);
        commit(&mut b, event, row(7, 1), None, |synced| {
            step(if synced { 5 } else { 4 })
        });
        panic!("Crash point was missed")
    }
    for point in 1..=5 {
        let files = setup();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "across_spaces::native::two_commit_crash_matrix"])
            .env("CRR2_M6_CHILD", &files.0)
            .env("CRR2_M6_POINT", point.to_string())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(81));
        let (mut a, mut b) = (files.space(A), files.space(B));
        assert_eq!(a.durable().batch, u64::from(point >= 2));
        assert_eq!(b.durable().batch, u64::from(point == 5));
        assert_eq!(direct(&a).len(), usize::from(point >= 2));
        assert_eq!(direct(&b).len(), usize::from(point == 5));
        let pending = a.pending().unwrap();
        assert_eq!(pending.len(), usize::from(point >= 2));
        let mut restored = None;
        for h in pending {
            let outcome = match deliver(&mut b, &h) {
                Admission::New(delivery) => {
                    assert!(point < 5);
                    if point >= 3 {
                        assert!(delivery.ingress() > 1);
                    }
                    let event = delivery.queue(h.plan, vec![], None, 0, h.key);
                    let (ingress, outcome) = commit(&mut b, event, row(7, 1), None, |_| {});
                    restored = Some(ingress);
                    outcome
                }
                Admission::Redelivery { outcome, .. } => {
                    assert_eq!(point, 5);
                    EventOutcome::decode(&outcome).unwrap()
                }
                _ => panic!("Expected the durable outcome or a new delivery"),
            };
            assert_eq!(outcome, EventOutcome::Accepted(vec![1]));
            a.acknowledge(h.ticket, &outcome).unwrap();
            b.release_receipt(h.ticket, h.principal, &h.target.encode())
                .unwrap();
            assert_eq!(a.outcome(h.ticket).unwrap(), Some(outcome));
        }
        let local = write_row(&mut b, row(8, 2), None, |_| {});
        assert!(restored.is_none_or(|ingress| ingress < local));
        a.park().unwrap();
        b.park().unwrap();
        let (a, b) = (files.space(A), files.space(B));
        assert!(a.pending().unwrap().is_empty());
        assert!(b.receipts().unwrap().is_empty());
        assert_eq!(b.durable().batch, 1 + u64::from(point >= 2));
        assert_eq!(direct(&b).len(), 1 + usize::from(point >= 2));
    }
}

#[test]
fn reads_reject_future_positions_and_check_visibility_on_every_viewer() {
    let files = setup();
    let mut a = files.space(A);
    let p = plan();
    let verified = commonfabric_core_verify::verify_plan(&p).unwrap();
    let read = binding(&verified, A, false);
    let mut future = a.durable().clone();
    future.batch += 1;
    let mut labels = LabelDictionary::new();
    assert_eq!(
        read.read(Some(&a), &future, &viewer(), &BTreeMap::new(), &mut labels)
            .err()
            .unwrap()
            .reason,
        Reason::Syncing
    );
    let mut private = row(1, 1);
    private.labels.existence = 3;
    private.labels.derived = 3;
    private.visibility.insert(INDEX, 3);
    write_row(&mut a, private, None, |_| {});
    let a = &a;
    let bea = Viewer {
        user: "bea",
        grant: B,
        ..viewer()
    };
    assert_eq!(
        read.read(Some(a), a.durable(), &bea, &BTreeMap::new(), &mut labels)
            .err()
            .unwrap()
            .reason,
        Reason::Refused
    );
    assert_eq!(
        read.read(
            Some(a),
            a.durable(),
            &viewer(),
            &BTreeMap::new(),
            &mut labels
        )
        .unwrap()
        .output
        .rows
        .len(),
        1
    );
}

/// Both inputs have independent field numbering. The verifier requires their
/// joined output to contain disjoint sets of fields.
fn join_plan() -> ExecutablePlan {
    let mut p = plan();
    p.relations.clear();
    p.queries.clear();
    p.views.clear();
    p.interface = Default::default();
    p.header.lineage = LineageId([22; 32]);
    p.types.truncate(1);
    let row_type = |range: std::ops::RangeInclusive<u32>| TypeDef::Row {
        fields: range
            .map(|i| {
                (
                    FieldId(i),
                    FieldType {
                        ty: TypeId(0),
                        optional: false,
                        requires_integrity: None,
                    },
                )
            })
            .collect(),
    };
    p.types
        .extend([row_type(1..=2), row_type(3..=4), row_type(1..=4)]);
    let mut nodes = vec![];
    for i in 1..=2 {
        p.types.push(TypeDef::Array { element: TypeId(i) });
        p.inputs.insert(
            InputId(i),
            InputDef {
                wish: None,
                scope: None,
                ty: TypeId(i + 3),
                kind: InputKind::Value,
                default: None,
                requires_integrity: None,
            },
        );
        nodes.push(QueryNode {
            row_type: TypeId(i),
            operator: Operator::Input {
                input: InputId(i),
                arguments: Default::default(),
            },
        });
    }
    let site = SiteId([5; 32]);
    let edge = |i| QueryEdge {
        node: NodeId(i),
        row_type: TypeId(i + 1),
    };
    nodes.push(QueryNode {
        row_type: TypeId(3),
        operator: Operator::Join {
            left: edge(0),
            right: edge(1),
            on: vec![JoinKey {
                left: FieldId(2),
                right: FieldId(4),
            }],
            kind: JoinKind::Inner,
            site,
        },
    });
    p.queries.insert(
        QueryId(1),
        QueryDef {
            nodes,
            output: edge(2),
            parameters: vec![],
            inputs: [1, 2]
                .map(|i| ViewInput::Binding { input: InputId(i) })
                .into(),
            viewer_dependent: false,
            identity: ElementIdentity::Join {
                left: NodeId(0),
                right: NodeId(1),
                site,
            },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        },
    );
    p
}

#[test]
fn t_view_1_verified_join_tracks_changes_and_stable_identity_across_wakes() {
    use commonfabric_core_exec::{World, cfc::Session, eval::Evaluator};
    use commonfabric_core_kernel::{Clearance, make_principal};
    let files = setup();
    let p = plan();
    let verified = commonfabric_core_verify::verify_plan(&p).unwrap();
    let consumer = join_plan();
    let query = commonfabric_core_verify::verify_plan(&consumer).unwrap();
    let left = binding(&verified, A, false);
    let (mut input, _) = shapes();
    input.fields = input
        .fields
        .into_iter()
        .map(|(k, f)| (FieldId(k.0 + 2), f))
        .collect();
    let right = Export {
        space: B,
        resource: [8; 32],
        plan: &verified,
        view: ViewId(1),
        index: SearchIndexId(1),
        parameters: vec![],
    }
    .bind(&input)
    .unwrap();
    let mut spaces = [files.space(A), files.space(B)];
    let mut previous = None;
    for (iteration, (space, key)) in [(0, 2), (1, 2), (0, 3), (1, 3)].into_iter().enumerate() {
        write_row(&mut spaces[space], row(key, 1), None, |_| {});
        for wake in [false, true] {
            if wake {
                for space in spaces {
                    space.park().unwrap();
                }
                spaces = [files.space(A), files.space(B)];
            }
            let mut labels = LabelDictionary::new();
            let session = Session::authenticated(
                "ada".into(),
                labels.public(),
                Clearance::new(&make_principal(0, &[]), &[], Default::default(), None),
                vec![],
                vec![],
                0,
            );
            let mut bindings = BTreeMap::new();
            for (i, binding, s) in [(1, &left, &spaces[0]), (2, &right, &spaces[1])] {
                let read = binding
                    .read(
                        Some(s),
                        s.durable(),
                        &viewer(),
                        &BTreeMap::new(),
                        &mut labels,
                    )
                    .unwrap();
                bindings.insert(InputId(i), read.output.rows);
            }
            let joined = Evaluator::new(
                &query,
                &World::default(),
                &session,
                &spaces[0].store().space_identity().unwrap(),
                &bindings,
                &BTreeMap::new(),
            )
            .query(
                QueryId(1),
                &[],
                &mut labels,
                100_000,
                &mut Default::default(),
            )
            .unwrap();
            let ids = joined.rows.iter().map(|row| row.id).collect::<Vec<_>>();
            assert_eq!(ids.len(), [0, 1, 2, 4][iteration]);
            if wake {
                assert_eq!(previous.as_ref(), Some(&ids))
            }
            previous = Some(ids);
        }
    }
}

#[test]
fn t_lang_26_ten_spaces_resolve_only_the_viewers_role() {
    use commonfabric_core_exec::{
        RowKey, World,
        across::Source,
        cfc::Session,
        space_instance::{PrincipalId, Role, Subject},
    };
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_kernel::{Clearance, MemoPosition, make_principal};

    let files = Files::new();
    let plan = plan();
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let key = SigningKey::from_seed(&[42; 32]);
    let name = key.did().to_string();
    let session = |user: &str| {
        Session::authenticated(
            user.into(),
            labels.public(),
            Clearance::new(
                &make_principal(0, &[Atom::User(user.into())]),
                &[],
                MemoPosition::default(),
                None,
            ),
            vec![1],
            vec![],
            0,
        )
    };
    let me = session(&name);
    let other = session("bea");
    let mut world = World::default();
    for n in 1..=10 {
        let id = [n; 32];
        files.seed(id, 1);
        let role = match n {
            1..=3 => Some(Role::Owner),
            4..=6 => Some(Role::Writer),
            7 => Some(Role::Reader),
            8 => Some(Role::Sender),
            _ => None,
        };
        if role.is_some() {
            let mut store = Store::open(files.0.join(n.to_string())).unwrap();
            store
                .set_member(Subject::Principal(PrincipalId([13; 32])), Some(Role::Owner))
                .unwrap();
            store
                .set_member(Subject::Principal(PrincipalId(key.did().digest())), role)
                .unwrap();
        }
        let room = files.space(id);
        let local = RowKey {
            relation: REL.relation,
            id: Id::from_bytes(id),
        };
        let reader = Viewer {
            user: &name,
            ..viewer()
        };
        let source = if n == 10 {
            Source::Refused
        } else {
            Source::Loaded(&room)
        };
        binding(&verified, id, false)
            .project_reference(
                source,
                &reader,
                Id::from_bytes([0; 32]),
                local.clone(),
                &mut world,
                &mut labels,
            )
            .unwrap();
        let projection = &world.references[&local];
        assert_eq!(
            projection.viewer_role(&me),
            role.ok_or(UnavailableReason::Refused)
        );
        assert_eq!(
            projection.viewer_role(&other),
            Err(UnavailableReason::Refused)
        );
    }
}

#[test]
fn t_xspace_15_references_are_projected_as_each_reader() {
    use commonfabric_core_exec::{RowKey, World, across::Source, cfc::Session};
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_kernel::{Clearance, MemoPosition, make_principal};
    let files = Files::new();
    let p = plan();
    let verified = commonfabric_core_verify::verify_plan(&p).unwrap();
    let mut rooms: Vec<_> = (1..=10)
        .map(|n| {
            files.seed([n; 32], 1);
            files.space([n; 32])
        })
        .collect();
    let key = |n| RowKey {
        relation: REL.relation,
        id: Id::from_bytes([n; 32]),
    };
    let mut labels = LabelDictionary::new();
    let mut world = World::default();
    let session = |name: &str| {
        Session::authenticated(
            name.into(),
            LabelDictionary::new().public(),
            Clearance::new(
                &make_principal(0, &[Atom::User(name.into())]),
                &[],
                MemoPosition::default(),
                None,
            ),
            vec![1],
            vec![],
            0,
        )
    };
    let ada = session("ada");
    let bea = session("bea");
    let mut load = |world: &mut World, n: u8, source: Source<'_>, reader: Viewer<'_>| {
        binding(&verified, [n; 32], false)
            .project_reference(
                source,
                &reader,
                Id::from_bytes(id(0)),
                key(n),
                world,
                &mut labels,
            )
            .unwrap();
    };
    for (n, room) in (1..=10).zip(&rooms) {
        load(&mut world, n, Source::Loaded(room), viewer());
        let read = &world.references[&key(n)];
        assert!(read.get(&ada).unwrap().fields.contains_key(&FieldId(1)));
        assert_eq!(read.get(&bea).err(), Some(UnavailableReason::Refused));
    }
    rooms[0].write_labels(|tx| tx.record_revocation(A)).unwrap();
    load(&mut world, 1, Source::Loaded(&rooms[0]), viewer());
    load(&mut world, 2, Source::Refused, viewer());
    load(&mut world, 3, Source::Refused, viewer());
    load(&mut world, 4, Source::Syncing, viewer());
    for n in 1..=10 {
        assert_eq!(
            world.references[&key(n)].get(&ada).err(),
            match n {
                1..=3 => Some(UnavailableReason::Refused),
                4 => Some(UnavailableReason::Syncing),
                _ => None,
            }
        );
    }
    load(
        &mut world,
        1,
        Source::Loaded(&rooms[0]),
        Viewer {
            user: "bea",
            grant: B,
            ..viewer()
        },
    );
    assert!(world.references[&key(1)].get(&bea).is_ok());
    assert_eq!(
        world.references[&key(1)].get(&ada).err(),
        Some(UnavailableReason::Refused)
    );
    assert!(world.rows.is_empty());
}
