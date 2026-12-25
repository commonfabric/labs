//! Uses independent SQLite files and real ingress reservations for every space.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
};

use super::*;
use commonfabric_core_exec::{
    Datum, Value,
    across::{Export, Viewer},
    availability::Reason,
    rules::{Action, Engine, Host, Rule, Stage, Trigger},
};
use commonfabric_core_kernel::{Atom, IntegrityAtom, IntegrityPattern, Label, LabelDictionary};
use commonfabric_core_oplib::Fuel;
use commonfabric_core_store::schema::outcome::ReasonClass;
use commonfabric_core_store::{
    binding::{self, Row, Store},
    events::EventTarget,
    labels::{Grant, LabelStore},
    log::{EventOutcome, RefusalReason},
    schema::{Index, RelationKey, Value as Stored},
    sequencer::{EventOverlay, OverlayView, QueuedEvent},
    two_commit::{Handoff, Space, SpaceId, Usage},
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
    fn engine(&self, rules: Vec<Rule>, limit: u32) -> Engine<'static> {
        Engine::open(vec![self.space(A), self.space(B)], rules, limit).unwrap()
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

fn rule(mode: RuleMode) -> Rule {
    Rule {
        id: 10,
        destination: B,
        trigger: Trigger::Writes {
            space: A,
            relation: REL,
            keys: id(0)..=id(100),
        },
        mode,
        principal: [4; 32],
        installer: [5; 32],
        target: target(10),
        plan: [9; 32],
        budget: RuleBudget {
            fuel: 1000,
            effects: 100,
            interval_seconds: 1,
        },
        cost: Usage {
            fuel: 5,
            effects: 1,
        },
    }
}

fn action(handler: u32, n: u32) -> Action {
    Action {
        principal: [7; 32],
        target: target(handler),
        plan: [9; 32],
        arguments: vec![],
        seed: id(n),
    }
}

#[derive(Default)]
struct TestHost {
    reject: Cell<bool>,
    fault: Cell<bool>,
    runs: RefCell<Vec<(u32, u32, u32)>>,
    stages: RefCell<Vec<u8>>,
    handlers: RefCell<Vec<(u64, u32)>>,
    commits: RefCell<Vec<(SpaceId, u64, u64)>>,
    crash: u8,
    observers: RefCell<Vec<binding::Reader>>,
}

impl Host for TestHost {
    fn access(&self, _: &Rule, principal: [u8; 32], labels: &LabelStore, _: i64) -> bool {
        let (original, restored, user) = if principal == [4; 32] {
            (A, [14; 32], "ada")
        } else {
            (B, [15; 32], "bea")
        };
        [original, restored].into_iter().any(|id| {
            labels
                .grant(&id)
                .is_some_and(|g| g.grantee == Atom::User(user.into()))
        })
    }
    fn run(
        &self,
        event: &QueuedEvent,
        h: Option<&Handoff>,
        source: Option<&Space<'_>>,
        view: &mut OverlayView<'_>,
        fuel: &mut Fuel,
    ) -> binding::Result<EventOverlay> {
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![1]));
        let handler = u32::from_le_bytes(event.target[32..36].try_into().unwrap());
        let n = u32::from_be_bytes(event.random_seed[..4].try_into().unwrap());
        self.handlers.borrow_mut().push((event.ingress, handler));
        let mut output = row(n, 1);
        if let Some(h) = h {
            if h.ticket.source != h.destination {
                let source = source.unwrap();
                assert_eq!(source.id(), h.ticket.source);
                assert!(source.durable().batch >= h.ticket.batch);
                if self.crash != 0 {
                    assert_eq!(direct(source).len(), 1)
                }
            }
            assert_eq!(event.principal, h.principal);
            assert_eq!(fuel.remaining(), 5);
            fuel.charge(5).unwrap();
            self.runs.borrow_mut().push((h.rule, n, h.depth));
            if self.fault.get() {
                return Ok(EventOverlay::new(EventOutcome::Refused(
                    RefusalReason::Fault,
                )));
            }
            if let Some(before) = view.get(REL, &id(n))?
                && let Stored::Int(count) = before.fields[&9]
            {
                output.fields.insert(9, Stored::Int(count + 1));
            }
        }
        match handler {
            2 => overlay.deletes.push((REL, id(n))),
            3 => overlay.upserts.push((OTHER, output)),
            4 => {
                output.labels.existence = 3;
                output.labels.derived = 3;
                output.visibility.insert(INDEX, 3);
                overlay.upserts.push((REL, output));
            }
            5 => {
                overlay.upserts.push((REL, output));
                overlay.upserts.push((REL, row(n + 1, 1)));
            }
            6 => {
                let mut score = 0;
                if let Some(before) = view.get(REL, &id(n))?
                    && let Stored::Int(value) = before.fields[&9]
                {
                    score = value;
                }
                overlay.upserts.push((REL, row(n, score * 10 + 2)));
            }
            _ => overlay.upserts.push((REL, output)),
        }
        if self.crash != 0 {
            overlay
                .outbox
                .push(commonfabric_core_store::sequencer::OutboxEntry {
                    idempotency_key: event.random_seed,
                    sink: vec![3],
                    payload: vec![1],
                    label: 0,
                    principal: event.principal,
                    expires_at_ms: 1000,
                });
        }
        Ok(overlay)
    }
    fn check(
        &self,
        _: &QueuedEvent,
        _: &OverlayView<'_>,
        _: &EventOverlay,
    ) -> Result<(), RefusalReason> {
        if self.reject.get() {
            Err(RefusalReason::class(ReasonClass::Policy))
        } else {
            Ok(())
        }
    }
    fn observe(&self, stage: Stage<'_>) {
        let point = match stage {
            Stage::BeforeSync(A) => 1,
            Stage::Synced(id, report) => {
                assert!(report.durable.batch > 0);
                for (ingress, _) in &report.outcomes {
                    self.commits
                        .borrow_mut()
                        .push((id, report.durable.batch, *ingress));
                }
                if self.crash != 0 {
                    assert_eq!(report.outbox.len(), 1);
                }
                if id == A { 2 } else { 5 }
            }
            Stage::Enqueued(_) => 3,
            Stage::BeforeSync(_) => 4,
        };
        // Independent SQLite connections see A only after its sync and B
        // only after the target sync, even inside the transaction hook.
        for (reader, boundary) in self.observers.borrow_mut().iter_mut().zip([2, 5]) {
            let visible = reader.read(|snapshot| snapshot.get(REL, &id(7))).unwrap();
            assert_eq!(visible.is_some(), point >= boundary);
        }
        self.stages.borrow_mut().push(point);
        if self.crash == point {
            assert_eq!(*self.stages.borrow(), (1..=point).collect::<Vec<_>>());
            std::process::exit(81);
        }
    }
}

fn setup() -> Files {
    let files = Files::new();
    files.seed(A, 0);
    files.seed(B, 0);
    files
}

fn drain(e: &mut Engine<'_>, host: &TestHost, now: i64) -> Vec<EventOutcome> {
    let mut outcomes = vec![];
    while let Some(report) = e.step(now, host).unwrap() {
        outcomes.push(report.outcomes[0].1.clone());
        assert!(outcomes.len() < 200);
    }
    outcomes
}

#[test]
fn occurrence_matches_events_in_ingress_then_rule_order() {
    for grouped in [false, true] {
        let files = setup();
        let first = rule(RuleMode::EveryOccurrence);
        let mut second = first.clone();
        second.id = 11;
        let mut e = files.engine(vec![second, first], 5);
        let host = TestHost::default();
        e.submit(A, vec![action(3, 1), action(1, 101)], 0, &host)
            .unwrap();
        assert_eq!(e.pending().count(), 0);
        let events = vec![action(1, 7), action(5, 2), action(1, 7)];
        if grouped {
            e.submit(A, events, 0, &host).unwrap();
        } else {
            for a in events {
                e.submit(A, vec![a], 0, &host).unwrap();
            }
        }
        assert_eq!(e.pending().count(), 6);
        assert_eq!(drain(&mut e, &host, 0).len(), 6);
        assert_eq!(
            *host.runs.borrow(),
            [
                (10, 7, 1),
                (11, 7, 1),
                (10, 2, 1),
                (11, 2, 1),
                (10, 7, 1),
                (11, 7, 1)
            ]
        );
    }
}

#[test]
fn latest_folds_pending_canceled_changes_and_carries_the_secret() {
    let files = setup();
    let mut e = files.engine(vec![rule(RuleMode::LatestState)], 3);
    let host = TestHost::default();
    e.submit(A, vec![action(1, 4), action(4, 4), action(1, 4)], 1, &host)
        .unwrap();
    assert_eq!(e.pending().count(), 1);
    e.submit(A, vec![action(2, 4)], 2, &host).unwrap();
    assert_eq!(e.pending().count(), 1);
    e.park().unwrap();
    let mut e = files.engine(vec![rule(RuleMode::LatestState)], 3);
    let (h, _, _) = e.pending().next().unwrap();
    assert_eq!(h.label.confidentiality(), &[vec![Atom::User("ada".into())]]);
    assert!(matches!(
        drain(&mut e, &host, 3).as_slice(),
        [EventOutcome::Refused(reason)] if *reason == RefusalReason::class(ReasonClass::Policy)
    ));
    assert!(direct(e.space(B)).is_empty());
}

#[test]
fn t_view_27() {
    let files = setup();
    let mut writer = rule(RuleMode::LatestState);
    writer.trigger = Trigger::Writer {
        space: A,
        relation: REL,
        keys: id(0)..=id(100),
    };
    let mut engine = files.engine(vec![writer.clone()], 3);
    let host = TestHost::default();
    engine.submit(A, vec![action(1, 4)], 1, &host).unwrap();
    let ticket = engine.pending().next().unwrap().0.ticket;
    engine.park().unwrap();
    let mut engine = files.engine(vec![writer.clone()], 3);
    assert_eq!(engine.pending().next().unwrap().0.ticket, ticket);
    assert_eq!(engine.pending().next().unwrap().0.principal, [7; 32]);
    assert_eq!(drain(&mut engine, &host, 2).len(), 1);
    engine.park().unwrap();
    let mut engine = files.engine(vec![writer], 3);
    assert!(drain(&mut engine, &host, 2).is_empty());
    assert_eq!(direct(engine.space(B)).len(), 1);
    assert_eq!(direct(engine.space(B))[0].id, id(4));
    engine.submit(A, vec![action(4, 5)], 3, &host).unwrap();
    let (pending, _, _) = engine.pending().next().unwrap();
    assert_eq!(
        pending.label.confidentiality(),
        &[vec![Atom::User("ada".into())]]
    );
    engine
        .write_labels(B, |tx| tx.record_revocation(B))
        .unwrap();
    assert_eq!(engine.step(4, &host).unwrap().unwrap().refused, 1);
    assert_eq!(host.runs.borrow().len(), 1);
}

#[test]
fn feedback_stops_at_engine_depth_across_spaces() {
    let files = setup();
    let forward = rule(RuleMode::EveryOccurrence);
    let mut reverse = forward.clone();
    reverse.destination = A;
    reverse.trigger = Trigger::Writes {
        space: B,
        relation: REL,
        keys: id(0)..=id(100),
    };
    let mut e = files.engine(vec![forward, reverse], 3);
    let host = TestHost::default();
    e.submit(A, vec![action(1, 3)], 0, &host).unwrap();
    let results = drain(&mut e, &host, 0);
    assert_eq!(results.len(), 4);
    assert!(matches!(results.last(), Some(EventOutcome::Refused(_))));
    assert_eq!(*host.runs.borrow(), [(10, 3, 1), (10, 3, 2), (10, 3, 3)]);
}

#[test]
fn fifty_firings_charge_faults_and_refusals_hold_until_next_interval() {
    let files = setup();
    let mut r = rule(RuleMode::EveryOccurrence);
    r.budget.fuel = 6;
    let mut e = files.engine(vec![r.clone()], 5);
    let host = TestHost::default();
    e.submit(A, (0..50).map(|n| action(1, n)).collect(), 0, &host)
        .unwrap();
    host.fault.set(true);
    assert_eq!(drain(&mut e, &host, 1).len(), 1);
    assert_eq!(e.pending().filter(|w| w.2 == Some(1000)).count(), 49);
    assert_eq!(host.runs.borrow().len(), 1);
    e.park().unwrap();
    let mut e = files.engine(vec![r], 5);
    e.submit(B, vec![action(3, 1)], 999, &host).unwrap();
    assert_eq!(e.pending().filter(|w| w.2 == Some(1000)).count(), 49);
    assert!(e.step(999, &host).unwrap().is_none());
    host.fault.set(false);
    host.reject.set(true);
    assert!(matches!(
        drain(&mut e, &host, 1000).as_slice(),
        [EventOutcome::Refused(reason)] if *reason == RefusalReason::class(ReasonClass::Policy)
    ));
    assert_eq!(host.runs.borrow().len(), 2);
    host.reject.set(false);
    assert_eq!(
        drain(&mut e, &host, 2000),
        [EventOutcome::Accepted(vec![1])]
    );
    assert_eq!(host.runs.borrow().len(), 3);
}

#[test]
fn held_confidential_work_cannot_exhaust_public_effects() {
    let files = setup();
    let mut r = rule(RuleMode::EveryOccurrence);
    r.budget.effects = 1;
    let mut e = files.engine(vec![r], 5);
    let host = TestHost::default();
    e.submit(A, vec![action(4, 1), action(4, 2), action(1, 3)], 0, &host)
        .unwrap();
    assert_eq!(drain(&mut e, &host, 0).len(), 2);
    assert_eq!(*host.runs.borrow(), [(10, 1, 1), (10, 3, 1)]);
    assert_eq!(e.pending().count(), 1);
}

#[test]
fn current_access_and_commit_check_gate_each_firing() {
    let files = setup();
    let mut e = files.engine(vec![rule(RuleMode::EveryOccurrence)], 5);
    let host = TestHost::default();
    e.submit(A, (1..=4).map(|n| action(1, n)).collect(), 0, &host)
        .unwrap();
    for (original, restored, user) in [(A, [14; 32], "ada"), (B, [15; 32], "bea")] {
        e.write_labels(B, |tx| tx.record_revocation(original))
            .unwrap();
        assert_eq!(e.step(0, &host).unwrap().unwrap().refused, 1);
        assert!(host.runs.borrow().is_empty());
        e.write_labels(B, |tx| {
            tx.record_grant(Grant {
                id: restored,
                resource: [8; 32],
                kind: "read".into(),
                grantee: Atom::User(user.into()),
                deadline: None,
            })
        })
        .unwrap();
    }
    host.reject.set(true);
    assert_eq!(e.step(0, &host).unwrap().unwrap().refused, 1);
    assert!(direct(e.space(B)).is_empty());
    assert_eq!(
        e.submit(A, vec![action(1, 9)], 0, &host).unwrap().refused,
        1
    );
    host.reject.set(false);
    assert_eq!(drain(&mut e, &host, 0).len(), 1);
    assert_eq!(direct(e.space(B))[0].id, id(4));
}

#[test]
fn two_commit_crash_matrix() {
    if let Ok(dir) = std::env::var("CRR2_M6_CHILD") {
        let files = std::mem::ManuallyDrop::new(Files(dir.into()));
        let mut e = files.engine(vec![rule(RuleMode::EveryOccurrence)], 3);
        let host = TestHost {
            crash: std::env::var("CRR2_M6_POINT").unwrap().parse().unwrap(),
            observers: RefCell::new(
                [A, B]
                    .into_iter()
                    .map(|id| e.space(id).store().reader().unwrap())
                    .collect(),
            ),
            ..Default::default()
        };
        e.submit(A, vec![action(1, 7)], 0, &host).unwrap();
        e.step(0, &host).unwrap();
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
        let mut e = files.engine(vec![rule(RuleMode::EveryOccurrence)], 3);
        assert_eq!(e.space(A).durable().batch, u64::from(point >= 2));
        assert_eq!(e.space(B).durable().batch, u64::from(point == 5));
        assert_eq!(direct(e.space(A)).len(), usize::from(point >= 2));
        assert_eq!(direct(e.space(B)).len(), usize::from(point == 5));
        let host = TestHost::default();
        let pending = e
            .pending()
            .map(|(h, ingress, _)| (h.ticket, ingress))
            .collect::<Vec<_>>();
        assert_eq!(pending.len(), usize::from((2..5).contains(&point)));
        if (3..5).contains(&point) {
            // The killed process reserved the first block in B before it died.
            assert!(pending[0].1 > 1);
        }
        // The handoff adds one and the local action appends a decimal digit.
        let fresh = e.submit(B, vec![action(6, 7)], 1, &host).unwrap();
        let local = fresh.outcomes[0].0;
        let batch = 1 + u64::from(point >= 2);
        assert_eq!(fresh.durable.batch, batch);
        let mut handlers = vec![];
        let mut commits = vec![];
        if let Some((ticket, ingress)) = pending.first() {
            assert!(*ingress < local);
            handlers.push((*ingress, 10));
            commits.push((B, 1, *ingress));
            assert_eq!(
                e.space(A).outcome(*ticket).unwrap(),
                Some(EventOutcome::Accepted(vec![1]))
            );
        }
        handlers.push((local, 6));
        commits.push((B, batch, local));
        assert_eq!(*host.handlers.borrow(), handlers);
        assert_eq!(*host.commits.borrow(), commits);
        assert_eq!(e.pending().count(), 0);
        e.park().unwrap();
        let mut e = files.engine(vec![rule(RuleMode::EveryOccurrence)], 3);
        assert!(drain(&mut e, &host, 1).is_empty());
        assert_eq!(e.space(B).durable().batch, batch);
        assert!(e.space(B).receipts().unwrap().is_empty());
        let rows = direct(e.space(B));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, id(7));
        assert_eq!(
            rows[0].fields[&9],
            Stored::Int(if point >= 2 { 12 } else { 2 })
        );
    }
}

#[test]
fn schedule_survives_park_and_demand_requires_a_missing_response() {
    let files = setup();
    let mut scheduled = rule(RuleMode::EveryOccurrence);
    scheduled.trigger = Trigger::Schedule { due_ms: 100 };
    let mut demand = scheduled.clone();
    demand.id = 11;
    demand.trigger = Trigger::Demand {
        key: id(2),
        response: REL,
    };
    let rules = vec![scheduled, demand];
    let mut e = files.engine(rules.clone(), 3);
    let schedule = e.schedule(B, 0);
    assert_eq!(
        schedule
            .next_due
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
        100
    );
    e.wake_due(99).unwrap();
    assert_eq!(e.pending().count(), 0);
    e.park().unwrap();
    let mut e = files.engine(rules.clone(), 3);
    e.wake_due(100).unwrap();
    e.first_consumer(B, 11, 1, 100).unwrap();
    e.first_consumer(B, 11, 1, 100).unwrap();
    let host = TestHost::default();
    assert_eq!(drain(&mut e, &host, 100).len(), 2);
    e.park().unwrap();
    let mut e = files.engine(rules, 3);
    e.wake_due(101).unwrap();
    e.first_consumer(B, 11, 2, 101).unwrap();
    assert_eq!(e.pending().count(), 0);
}

#[test]
fn refused_change_discards_all_its_firings() {
    let files = setup();
    let mut e = files.engine(vec![rule(RuleMode::EveryOccurrence)], 3);
    let host = TestHost::default();
    host.reject.set(true);
    let report = e.submit(A, vec![action(1, 1)], 1, &host).unwrap();
    assert_eq!(report.refused, 1);
    assert_eq!(e.pending().count(), 0);
    assert!(e.space(A).pending().unwrap().is_empty());
    assert!(direct(e.space(A)).is_empty());
}

#[test]
fn reads_reject_future_positions_and_check_visibility_on_every_viewer() {
    let files = setup();
    let mut e = files.engine(vec![rule(RuleMode::EveryOccurrence)], 3);
    let host = TestHost::default();
    let p = plan();
    let verified = commonfabric_core_verify::verify_plan(&p).unwrap();
    let read = binding(&verified, A, false);
    let mut future = e.space(A).durable().clone();
    future.batch += 1;
    let mut labels = LabelDictionary::new();
    assert_eq!(
        read.read(
            Some(e.space(A)),
            &future,
            &viewer(),
            &BTreeMap::new(),
            &mut labels
        )
        .err()
        .unwrap()
        .reason,
        Reason::Syncing
    );
    e.submit(A, vec![action(4, 1)], 0, &host).unwrap();
    let a = e.space(A);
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
    let mut e = files.engine(vec![], 3);
    let host = TestHost::default();
    let mut previous = None;
    for (iteration, (space, key)) in [(A, 2), (B, 2), (A, 3), (B, 3)].into_iter().enumerate() {
        e.submit(space, vec![action(1, key)], 0, &host).unwrap();
        for wake in [false, true] {
            if wake {
                e.park().unwrap();
                e = files.engine(vec![], 3);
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
            for (i, binding, space) in [(1, &left, A), (2, &right, B)] {
                let s = e.space(space);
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
                &e.space(A).store().space_identity().unwrap(),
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
fn local_pending_ingress_is_restored_in_order_before_new_work() {
    let files = setup();
    let mut r = rule(RuleMode::EveryOccurrence);
    r.destination = A;
    r.target = target(3);
    let mut e = files.engine(vec![r.clone()], 3);
    let host = TestHost::default();
    e.submit(A, vec![action(1, 7), action(1, 1)], 0, &host)
        .unwrap();
    let last = e.pending().last().unwrap().1;
    e.park().unwrap();
    let mut e = files.engine(vec![r], 3);
    let restored = e.pending().map(|(_, id, _)| id).collect::<Vec<_>>();
    assert_eq!(restored.len(), 2);
    assert!(last < restored[0] && restored[0] < restored[1]);
    let next = e.submit(A, vec![action(3, 3)], 0, &host).unwrap().outcomes[0].0;
    assert!(next > restored[1]);
    assert_eq!(
        &host.commits.borrow()[2..],
        &[(A, 2, restored[0]), (A, 3, restored[1]), (A, 4, next)]
    );
    assert!(drain(&mut e, &host, 0).is_empty());
    assert_eq!(*host.runs.borrow(), [(10, 7, 1), (10, 1, 1)]);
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
