//! Populated-space plan changes, including interleaved durable event batches.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use commonfabric_core_exec::{Datum, Value, upgrade::*};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Atom, IntegrityAtom, Label, LabelDictionary};
use commonfabric_core_store::{
    binding::{self, Row, Store, Window},
    events::PrincipalId,
    instances::{Instance, Labeled, StateKey},
    labels::LabelStore,
    log::{EventOutcome, RefusalReason, read_batch},
    members::{Role, Subject},
    schema::{Index, RelationKey, Value as Stored},
    sequencer::{BatchOptions, EventOverlay, OutboxEntry, OverlayView, QueuedEvent},
};
use commonfabric_core_verify::{
    BOOTSTRAP_EXECUTION_PROFILE, VerifiedPlan, upgrade::*, verify_plan,
};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    time::{Duration, Instant},
};

const LINEAGE: LineageId = LineageId([1; 32]);
const R: RelationId = RelationId(1);
const F: FieldId = FieldId(2);
const G: FieldId = FieldId(3);
const P: PolicyId = PolicyId(4);
const INT: TypeId = TypeId(0);
const BOOL: TypeId = TypeId(1);
const ROW: TypeId = TypeId(2);
const FIELD: Target = Target::Field(R, F);
const VERB: VerbId = VerbId(5);
const HANDLER: HandlerId = HandlerId(7);
const CONSUMER: LineageId = LineageId([2; 32]);

fn field(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

fn stored(plan: &mut ExecutablePlan, fields: &[(FieldId, FieldType)]) {
    let types: PlanTable<_, _> = fields.iter().cloned().collect();
    plan.types[2] = TypeDef::Row {
        fields: types.clone(),
    };
    plan.relations.insert(
        R,
        RelationDef {
            row_type: ROW,
            kind: RowKind::Record,
            scope: Scope::PerSpace,
            fields: types
                .into_iter()
                .map(|(id, ty)| {
                    (
                        id,
                        FieldDef {
                            ty,
                            nested_path: None,
                            storage: StorageClass::Column,
                            default: None,
                            floor: None,
                            write_ceiling: None,
                        },
                    )
                })
                .collect(),
            owner_column: None,
            policies: Default::default(),
            allow_skip: false,
            indexes: Default::default(),
            source: RelationSource::Stored,
        },
    );
}

fn plan() -> ExecutablePlan {
    let mut plan = ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LINEAGE,
        },
        types: vec![TypeDef::Int, TypeDef::Bool, TypeDef::Unit],
        relations: Default::default(),
        inputs: Default::default(),
        queries: Default::default(),
        views: Default::default(),
        constants: vec![],
        functions: vec![],
        handlers: Default::default(),
        rules: Default::default(),
        effects: Default::default(),
        templates: Default::default(),
        sub_plans: Default::default(),
        policies: Default::default(),
        labels: Default::default(),
        interface: Default::default(),
    };
    stored(&mut plan, &[(F, field(INT))]);
    plan
}

type Entry = (u32, LockScope, Option<&'static str>);
const BASE: [Entry; 2] = [
    (1, LockScope::Relation, Some("r")),
    (2, LockScope::Fields(R), Some("f")),
];

fn lock(extra: &[Entry]) -> LockSnapshot<'static> {
    LockSnapshot::new(
        LINEAGE,
        BASE.into_iter().chain(extra.iter().copied()),
        BTreeMap::new(),
    )
    .unwrap()
}

fn atom(user: &str) -> PolicyAtom {
    PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![AtomParameter::Principal { value: user.into() }],
        guards: Default::default(),
        evidence: Default::default(),
    }
}

fn policy(readers: &[&str], integrity: IntegrityExpr) -> PolicyDef {
    let mut clauses = PlanKeys::new();
    if !readers.is_empty() {
        clauses.insert(PolicyClause {
            alternatives: readers.iter().map(|s| atom(s)).collect(),
        });
    }
    PolicyDef {
        confidentiality: Confidentiality { clauses },
        integrity,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    }
}
fn labeled(target: Target, policy: PolicyDef) -> ExecutablePlan {
    let mut plan = plan();
    plan.policies.insert(P, policy);
    let rel = plan.relations.get_mut(&R).unwrap();
    match target {
        Target::Relation(_) => rel.policies.declared_floor = Some(P),
        Target::Existence(_) => rel.policies.existence = Some(P),
        Target::Field(_, _) => rel.fields.get_mut(&F).unwrap().floor = Some(P),
        _ => unreachable!(),
    }
    plan
}
fn constant(
    plan: &mut ExecutablePlan,
    parameters: Vec<TypeId>,
    result: TypeId,
    kind: FunctionKind,
    result_label: LabelExpr,
) {
    let output = ValueId(parameters.len() as u32);
    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: parameters.clone(),
        result,
    });
    let value = if result == BOOL {
        Literal::Bool { value: true }
    } else {
        Literal::Int { value: 0 }
    };
    plan.constants.push(Constant::Value { ty: result, value });
    plan.functions.push(Function {
        signature,
        kind,
        locals: vec![],
        effects: Default::default(),
        calls: Default::default(),
        result_label,
        body: Block {
            parameters,
            result: None,
            instructions: vec![Instruction {
                result: Some(result),
                operation: Operation::Constant {
                    constant: ConstantId(0),
                },
            }],
            exit: Exit::Return {
                value: Some(output),
            },
        },
    });
}

fn param(id: u32) -> LabelExpr {
    LabelExpr::Param {
        parameter: ParameterId(id),
    }
}

fn name(s: &str) -> ExportName {
    ExportName {
        current: s.into(),
        former: Default::default(),
    }
}

fn work() -> WorkCounts {
    WorkCounts {
        rows_returned: false,
        changes_since_read: false,
        relations_scanned: Default::default(),
        reference_hops: 0,
        other_spaces: 0,
        first_result_round_trips: 0,
    }
}

fn provider(args: &[(FieldId, FieldType)], result: TypeId) -> ExecutablePlan {
    let mut p = plan();
    stored(&mut p, &[(F, field(INT)), (G, field(BOOL))]);
    let row = TypeId(3);
    p.types.push(TypeDef::Row {
        fields: args.iter().cloned().collect(),
    });
    constant(
        &mut p,
        vec![row],
        result,
        FunctionKind::Handler,
        LabelExpr::Dynamic,
    );
    p.handlers.insert(
        HANDLER,
        HandlerDef {
            function: FunctionId(0),
            argument_row_type: row,
            result,
            state: Default::default(),
            exported_verb: Some(VERB),
            bound: false,
            effects: Default::default(),
        },
    );
    p.interface.verbs.insert(
        VERB,
        ExportVerb {
            name: name("set"),
            handler: HANDLER,
            argument_row_type: row,
            result,
            effects: Default::default(),
            caller_requirements: None,
            work: work(),
        },
    );
    p
}

const OWNER: PrincipalId = PrincipalId([1; 32]);
const SECOND: PrincipalId = PrincipalId([2; 32]);
const WRITER: PrincipalId = PrincipalId([3; 32]);
const KEY: RelationKey = RelationKey {
    lineage: LINEAGE,
    relation: R,
};
const SPACE: [u8; 32] = [5; 32];

fn id(n: u64) -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes[24..].copy_from_slice(&n.to_be_bytes());
    bytes
}

fn row(n: u64, value: i64) -> Row {
    Row {
        id: id(n),
        partition: 0,
        owner: id(999),
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 0,
        occurrence: None,
        fields: [(F.0, Stored::Int(value))].into(),
        field_labels: Default::default(),
        reference_labels: Default::default(),
        visibility: [(Index::Owner, 0)].into(),
    }
}

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

impl Fixture {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "upgrade-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn open(&self) -> Store {
        Store::open(self.0.join("live")).unwrap()
    }

    fn populate(&self, plan: &ExecutablePlan, count: u64) -> Store {
        self.populate_stored(plan, count, verify_plan(plan).unwrap().hash())
    }

    fn populate_stored(&self, plan: &ExecutablePlan, count: u64, hash: PlanHash) -> Store {
        let mut store = self.open();
        store.prepare_instances().unwrap();
        store.install_plan(plan).unwrap();
        for (actor, role) in [
            (OWNER, Role::Owner),
            (SECOND, Role::Owner),
            (WRITER, Role::Writer),
        ] {
            store
                .set_member(Subject::Principal(actor), Some(role))
                .unwrap();
        }
        let root = store.configured_instance(LINEAGE).unwrap();
        store
            .write(|w| {
                for instance in [root, Id::from_bytes(id(42)), Id::from_bytes(id(43))] {
                    w.create_instance(
                        Instance {
                            id: instance,
                            plan: hash,
                            owner: (instance != root).then_some(root),
                            lineage: LINEAGE,
                        },
                        &Default::default(),
                    )?;
                }
                Ok(())
            })
            .unwrap();
        for start in (0..count).step_by(500) {
            store
                .write(|w| {
                    for n in start..count.min(start + 500) {
                        let mut r = row(n, n as i64);
                        if plan.relations[&R].fields.contains_key(&G) {
                            r.fields.insert(G.0, Stored::Bool(true));
                        }
                        w.upsert(KEY, &r)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        store
    }
}

fn event(ingress: u64) -> UpgradeEvent<'static> {
    UpgradeEvent {
        actor: SECOND,
        ingress,
        now_ms: 100,
        source: None,
    }
}

fn check<'a>(
    a: &'a VerifiedPlan<'a>,
    b: &'a VerifiedPlan<'a>,
    x: &'a LockSnapshot<'a>,
    y: &'a LockSnapshot<'a>,
) -> UpgradeCheckInput<'a> {
    UpgradeCheckInput::new(
        a,
        b,
        LockUpgradeInput {
            current: x,
            candidate: y,
        },
    )
}

fn finish(
    space: &mut UpgradeSpace<'_>,
    input: UpgradeCheckInput<'_>,
    event: UpgradeEvent<'_>,
) -> Result<UpgradeReport> {
    drive(UpgradeEngine::begin(
        space,
        input,
        event,
        Default::default(),
    )?)
}

fn drive(mut engine: UpgradeEngine<'_, '_>) -> Result<UpgradeReport> {
    while !engine.ready() {
        engine.wait_for_batch()?;
        engine.turn()?;
    }
    engine.cutover()
}

fn assert_instances(space: &UpgradeSpace<'_>, hash: PlanHash) {
    let root = space.home().configured_instance(LINEAGE).unwrap();
    space
        .home()
        .reader()
        .unwrap()
        .read(|s| {
            for instance in [root, Id::from_bytes(id(42)), Id::from_bytes(id(43))] {
                assert_eq!(s.instance(instance)?.unwrap().plan, hash);
            }
            Ok(())
        })
        .unwrap();
}

fn batch(store: &Store) -> u64 {
    store
        .reader()
        .unwrap()
        .read(|s| Ok(s.image_positions()?.batch))
        .unwrap()
}

fn mapping<'a>(
    module: &'a ExecutablePlan,
    fields: &[(RelationId, FieldId)],
) -> MigrationFunction<'a> {
    MigrationFunction {
        module,
        function: FunctionId(0),
        inputs: fields
            .iter()
            .map(|&(relation, field)| FieldUse { relation, field })
            .collect(),
    }
}

fn live(ingress: u64, hash: PlanHash) -> Vec<QueuedEvent> {
    vec![QueuedEvent {
        ingress,
        principal: WRITER.0,
        target: b"edit".to_vec(),
        retry_key: None,
        plan_hash: hash.0,
        arguments: vec![],
        evidence: None,
        admitted_at_ms: 10,
        random_seed: [0; 32],
        provenance: None,
    }]
}

fn edit(
    n: u64,
    value: i64,
) -> impl FnMut(
    &QueuedEvent,
    &mut OverlayView<'_>,
) -> commonfabric_core_store::binding::Result<EventOverlay> {
    move |_, _| {
        let mut changes = EventOverlay::new(EventOutcome::Accepted(vec![]));
        changes.upserts.push((KEY, row(n, value)));
        Ok(changes)
    }
}

fn p95(values: &mut [Duration]) -> Duration {
    values.sort();
    values[(values.len() * 95).div_ceil(100) - 1]
}

fn under_load(count: u64) {
    let fixture = Fixture::new();
    let a = plan();
    let mut b = plan();
    b.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 123 },
    });
    let current = verify_plan(&a).unwrap();
    let candidate = verify_plan(&b).unwrap();
    let mut module = plan();
    constant(&mut module, vec![INT], INT, FunctionKind::Pure, param(0));
    module.functions[0].body.instructions[0].operation = Operation::IntNegate { value: ValueId(0) };
    let l = lock(&[]);
    let mut input = check(&current, &candidate, &l, &l);
    input.migrations.insert(
        FieldUse {
            relation: R,
            field: F,
        },
        mapping(&module, &[(R, F)]),
    );
    let mut store = fixture.populate(&a, count);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let mut baseline = vec![];
    for i in 1..=100 {
        let start = Instant::now();
        space
            .submit(
                R,
                live(i, current.hash()),
                &mut edit(0, i as i64),
                Default::default(),
            )
            .unwrap();
        baseline.push(start.elapsed());
    }
    let start = Instant::now();
    let mut engine =
        UpgradeEngine::begin(&mut space, input, event(1_000_000), Default::default()).unwrap();
    let mut times = vec![];
    let mut commits = vec![];
    let mut last = [0i64; 16];
    last[0] = 100;
    for (n, value) in last.iter_mut().enumerate().skip(1) {
        *value = n as i64;
    }
    while !engine.ready() {
        let before = engine.turns_run();
        let turn = Instant::now();
        engine.turn().unwrap();
        if engine.turns_run() != before {
            times.push(turn.elapsed());
        }
        let i = commits.len() as u64 + 1;
        let n = i % 16;
        let value = count as i64 + i as i64;
        let commit = Instant::now();
        let report = engine
            .submit(
                R,
                live(100 + i, current.hash()),
                &mut edit(n, value),
                BatchOptions::default(),
            )
            .unwrap();
        commits.push(commit.elapsed());
        assert_eq!(report.accepted, 1);
        assert_eq!(report.durable.batch, 100 + i);
        last[n as usize] = value;
    }
    assert_instances(engine.space(), current.hash());
    let final_start = Instant::now();
    let report = engine.cutover().unwrap();
    let cutover = final_start.elapsed();
    let elapsed = start.elapsed();
    let normal = p95(&mut baseline);
    let loaded = p95(&mut commits);
    eprintln!(
        "rows={count} turns={} live={} repeated={} total={elapsed:?} turn_p95={:?} baseline_p95={normal:?} live_p95={loaded:?} ratio={:.2} cutover={cutover:?}",
        report.turns_run,
        commits.len(),
        report.re_migrated_rows,
        p95(&mut times),
        loaded.as_secs_f64() / normal.as_secs_f64()
    );
    assert!(
        loaded < normal * 8,
        "durable commit p95 exceeds 8x baseline"
    );
    assert_eq!(report.rows_rewritten, count as usize);
    assert!(report.re_migrated_rows >= 16);
    assert_eq!(report.cutover_batch, 101 + commits.len() as u64);
    assert_instances(&space, candidate.hash());
    drop(space);
    drop(store);
    let mut store = fixture.open();
    let space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    assert_eq!(space.hash(), candidate.hash());
    let rows = space
        .storage(R)
        .unwrap()
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(KEY))
        .unwrap();
    assert_eq!(rows.len(), count as usize);
    for (n, r) in rows.iter().enumerate() {
        assert_eq!(r.id, id(n as u64));
        assert_eq!(
            r.fields[&F.0],
            Stored::Int(-last.get(n).copied().unwrap_or(n as i64))
        );
    }
    space
        .home()
        .reader()
        .unwrap()
        .read(|s| {
            let generation = s.image_positions()?.generation;
            for batch in [1, report.cutover_batch - 1, report.cutover_batch] {
                let record = read_batch(s, generation, batch)?.unwrap();
                assert_eq!(record.events[0].plan_hash, current.hash().0);
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_stored_handler_only_review_can_supply_rows_but_cannot_execute() {
    let mut previous = provider(&[], INT);
    let mut restriction = policy(&[], IntegrityExpr::None);
    restriction.authorized_writers = Some(Confidentiality {
        clauses: [PolicyClause {
            alternatives: [PolicyAtom {
                kind: atom_kind::REVIEWED_HANDLER,
                parameters: vec![AtomParameter::Int {
                    value: HANDLER.0.into(),
                }],
                guards: Default::default(),
                evidence: Default::default(),
            }]
            .into(),
        }]
        .into(),
    });
    previous.interface.reviewed_writers.insert(HANDLER);
    previous.policies.insert(P, restriction);
    previous
        .relations
        .get_mut(&R)
        .unwrap()
        .fields
        .get_mut(&F)
        .unwrap()
        .write_ceiling = Some(P);
    assert!(verify_plan(&previous).is_err());
    let hash = executable_hash(&previous).unwrap();
    let fixture = Fixture::new();
    let mut store = fixture.populate_stored(&previous, 1, hash);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    assert_eq!(space.hash(), hash);
    assert!(matches!(
        space.submit(R, live(1, hash), &mut edit(0, 1), Default::default()),
        Err(Error::StalePlan)
    ));
}

#[test]
fn transforming_migration_under_live_load() {
    under_load(10_000);
}

#[test]
#[ignore = "full T-LIFE-3 load measurement"]
fn hundred_thousand_rows() {
    under_load(100_000);
}

const G_LOCK: Entry = (3, LockScope::Fields(R), Some("flag"));
const POLICY: Entry = (4, LockScope::Policy, Some("policy"));

fn authored() -> IntegrityExpr {
    IntegrityExpr::Atom {
        atom: PolicyAtom {
            kind: atom_kind::AUTHORED_BY,
            ..atom("Ada")
        },
    }
}

fn attest(store: &mut Store, n: u64) {
    let mut labels = LabelStore::open(store).unwrap();
    let class = labels
        .write(store, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![],
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: "Ada".into(),
                    message_id: None,
                }],
            })
        })
        .unwrap();
    store
        .write(|w| {
            let mut r = w.get(KEY, &id(n))?.unwrap();
            r.labels.integrity = class;
            r.field_labels.insert(F.0, class);
            w.upsert(KEY, &r)
        })
        .unwrap();
}

#[test]
fn defaults_renames_and_retirement_preserve_physical_rows_and_never_attest_a_default() {
    let fixture = Fixture::new();
    let a = plan();
    let mut b = plan();
    stored(&mut b, &[(F, field(INT)), (G, field(BOOL))]);
    b.constants.push(Constant::Value {
        ty: BOOL,
        value: Literal::Bool { value: true },
    });
    let slot = b.relations.get_mut(&R).unwrap().fields.get_mut(&G).unwrap();
    slot.default = Some(ConstantId(0));
    slot.floor = Some(P);
    b.policies.insert(P, policy(&["Ada"], IntegrityExpr::None));
    let mut c = plan();
    c.policies = b.policies.clone();
    let (a, b, c) = (
        verify_plan(&a).unwrap(),
        verify_plan(&b).unwrap(),
        verify_plan(&c).unwrap(),
    );
    let base = lock(&[]);
    let extended = lock(&[G_LOCK, POLICY]);
    let rename = LockSnapshot::new(
        LINEAGE,
        [
            (1, LockScope::Relation, Some("records")),
            (2, LockScope::Fields(R), Some("amount")),
            G_LOCK,
            POLICY,
        ],
        Default::default(),
    )
    .unwrap();
    let retired = lock(&[(3, LockScope::Fields(R), None), POLICY]);
    let mut store = fixture.populate(&a, 3);
    attest(&mut store, 0);
    let physical = store
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(KEY))
        .unwrap();
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let report = finish(&mut space, check(&a, &b, &base, &extended), event(1)).unwrap();
    assert_eq!((report.rows_rewritten, report.turns_run), (0, 0));
    let old = space.row(R, id(0)).unwrap().unwrap();
    assert_eq!(old.fields[&G.0], Stored::Bool(true));
    // The default has neither evidence nor the rule of its field.
    assert_eq!(old.field_labels[&G.0], 0);
    assert_eq!(
        space
            .label(old.field_labels[&F.0])
            .unwrap()
            .integrity()
            .len(),
        1
    );
    assert_eq!(
        finish(&mut space, check(&b, &b, &extended, &rename), event(2))
            .unwrap()
            .rows_rewritten,
        0
    );
    assert_eq!(
        space.row(R, id(2)).unwrap().unwrap().fields[&F.0],
        Stored::Int(2)
    );
    let mut edited = space.row(R, id(2)).unwrap().unwrap();
    edited.fields.insert(G.0, Stored::Bool(false));
    edited.fields.insert(F.0, Stored::Int(202));
    space
        .submit(
            R,
            live(99, b.hash()),
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                overlay.upserts.push((KEY, edited.clone()));
                overlay.deletes.push((KEY, id(1)));
                Ok(overlay)
            },
            Default::default(),
        )
        .unwrap();
    assert_eq!(
        space.row(R, id(2)).unwrap().unwrap().fields[&G.0],
        Stored::Bool(false)
    );
    let report = finish(&mut space, check(&b, &c, &rename, &retired), event(3)).unwrap();
    drop(space);
    drop(store);
    let mut store = fixture.open();
    let space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    assert_eq!(space.maintenance(), &[Target::Field(R, G)]);
    assert!(space.row(R, id(1)).unwrap().is_none());
    let edited = space.row(R, id(2)).unwrap().unwrap();
    assert_eq!(edited.fields[&F.0], Stored::Int(202));
    assert!(!edited.fields.contains_key(&G.0));
    assert_eq!(report.rows_rewritten, 0);
    assert_eq!(report.maintenance, [Target::Field(R, G)]);
    assert!(
        !space
            .row(R, id(0))
            .unwrap()
            .unwrap()
            .fields
            .contains_key(&G.0)
    );
    assert_eq!(
        space
            .home()
            .reader()
            .unwrap()
            .read(|s| s.scan_relation(KEY))
            .unwrap(),
        physical
    );
}

/// The first event of a batch fits into the log and the second does not. The
/// batch commits without the second, whose deletion must leave nothing behind.
#[test]
fn a_deletion_in_an_event_that_does_not_fit_leaves_its_inherited_row() {
    let fixture = Fixture::new();
    let a = plan();
    let mut b = plan();
    stored(&mut b, &[(F, field(INT)), (G, field(BOOL))]);
    b.constants.push(Constant::Value {
        ty: BOOL,
        value: Literal::Bool { value: true },
    });
    b.relations
        .get_mut(&R)
        .unwrap()
        .fields
        .get_mut(&G)
        .unwrap()
        .default = Some(ConstantId(0));
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let mut store = fixture.populate(&a, 3);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let locks = (lock(&[]), lock(&[G_LOCK]));
    finish(&mut space, check(&a, &b, &locks.0, &locks.1), event(1)).unwrap();

    let mut events = live(2, b.hash());
    events.extend(live(3, b.hash()));
    let report = space
        .submit(
            R,
            events,
            &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                if event.ingress == 2 {
                    overlay.deletes.push((KEY, id(0)));
                    return Ok(overlay);
                }
                overlay.deletes.push((KEY, id(1)));
                for n in 0..=binding::COMMIT_PAGES as u64 / 256 {
                    overlay.outbox.push(OutboxEntry {
                        idempotency_key: id(n),
                        sink: vec![0; 32],
                        payload: vec![0; 1024 * 1024],
                        label: 0,
                        principal: WRITER.0,
                        expires_at_ms: i64::MAX,
                    });
                }
                Ok(overlay)
            },
            Default::default(),
        )
        .unwrap();
    assert_eq!((report.accepted, report.refused), (1, 1));
    assert_eq!(
        report.outcomes[1].1,
        EventOutcome::Refused(RefusalReason::CommitPages)
    );
    assert_eq!(report.changed, [(KEY, id(0))]);
    let rows = |space: &UpgradeSpace<'_>| [0, 1, 2].map(|n| space.row(R, id(n)).unwrap().is_some());
    assert_eq!(rows(&space), [false, true, true]);
    drop(space);
    drop(store);
    let mut store = fixture.open();
    let space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    assert_eq!(rows(&space), [false, true, true]);
}

#[test]
fn index_build_visits_unread_rows_and_catches_inserts_and_deletes() {
    let fixture = Fixture::new();
    let a = plan();
    let mut b = a.clone();
    b.relations.get_mut(&R).unwrap().indexes.insert(
        SearchIndexId(10),
        IndexDef::Ordered {
            keys: vec![
                OrderKey {
                    column: OrderColumn::Field { field: F },
                    direction: Direction::Descending,
                },
                OrderKey {
                    column: OrderColumn::RowIdentity,
                    direction: Direction::Ascending,
                },
            ],
        },
    );
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let l = lock(&[]);
    let mut store = fixture.populate(&a, 20);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let mut engine = UpgradeEngine::begin(
        &mut space,
        check(&a, &b, &l, &l),
        event(3),
        MigrationTurnBudget {
            max_rows: 3,
            cutover_bound: 1,
            ..Default::default()
        },
    )
    .unwrap();
    engine.turn().unwrap();
    engine
        .submit(
            R,
            live(1, a.hash()),
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut changes = EventOverlay::new(EventOutcome::Accepted(vec![]));
                changes.deletes.push((KEY, id(0)));
                changes.upserts.push((KEY, row(20, 500)));
                changes.upserts.push((KEY, row(1, 88)));
                Ok(changes)
            },
            Default::default(),
        )
        .unwrap();
    assert_eq!(engine.dirty_rows(), 3);
    while !engine.ready() {
        engine.wait_for_batch().unwrap();
        engine.turn().unwrap();
    }
    assert!(engine.dirty_rows() <= 1);
    let report = engine.cutover().unwrap();
    assert_eq!(report.rows_rewritten, 0);
    assert!(report.turns_run >= 7);
    let rows = space
        .storage(R)
        .unwrap()
        .reader()
        .unwrap()
        .read(|s| {
            s.window(
                KEY,
                Window {
                    index: Index::Declared(10),
                    class: 0,
                    prefix: &[],
                    limit: 100,
                    reverse: false,
                },
            )
        })
        .unwrap();
    assert_eq!(
        rows.iter().map(|r| r.id).collect::<Vec<_>>(),
        [20, 1]
            .into_iter()
            .chain((2..20).rev())
            .map(id)
            .collect::<Vec<_>>()
    );
}

#[test]
fn raised_integrity_checks_the_last_row_and_cannot_borrow_the_row_issuer() {
    let fixture = Fixture::new();
    let a = plan();
    let b = labeled(FIELD, policy(&[], authored()));
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let base = lock(&[]);
    let next = lock(&[POLICY]);
    let mut store = fixture.populate(&a, 5);
    for i in 0..4 {
        attest(&mut store, i);
    }
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let old = space
        .home()
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(KEY))
        .unwrap();
    let mut engine = UpgradeEngine::begin(
        &mut space,
        check(&a, &b, &base, &next),
        event(1),
        MigrationTurnBudget {
            max_rows: 2,
            ..Default::default()
        },
    )
    .unwrap();
    let failure = loop {
        engine.wait_for_batch().unwrap();
        match engine.turn() {
            Ok(()) => assert!(!engine.ready()),
            Err(e) => break e,
        }
    };
    assert!(matches!(failure,Error::Integrity {target:FIELD,row,policy:P} if row==id(4)));
    assert!(matches!(engine.cutover(), Err(Error::Aborted)));
    // Owners see this text, and the row can be another person's.
    assert_eq!(
        failure.to_string(),
        format!("Integrity {{ target: {FIELD:?}, policy: {P:?} }}")
    );
    assert_eq!(batch(space.home()), 0);
    assert_instances(&space, a.hash());
    assert_eq!(
        space
            .home()
            .reader()
            .unwrap()
            .read(|s| s.scan_relation(KEY))
            .unwrap(),
        old
    );
    drop(space);
    attest(&mut store, 4);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let report = finish(&mut space, check(&a, &b, &base, &next), event(2)).unwrap();
    assert_eq!(report.rows_rewritten, 5);
    for n in 0..5 {
        let row = space.row(R, id(n)).unwrap().unwrap();
        assert_eq!(
            space
                .label(row.field_labels[&F.0])
                .unwrap()
                .integrity()
                .len(),
            1
        );
    }
}

/// A rule about who may read is added by each read, so a stricter one rewrites
/// no row, also where a rule that needs evidence rewrites it.
#[test]
fn a_stricter_label_is_not_written_into_stored_rows() {
    let public = policy(&[], authored());
    let stricter = policy(&["Ada"], IntegrityExpr::None);
    let both = policy(&["Ada"], authored());
    for (policy, rewritten) in [(stricter, 0), (both, 12), (public, 12)] {
        let fixture = Fixture::new();
        let a = plan();
        let mut b = labeled(FIELD, policy);
        b.relations.get_mut(&R).unwrap().policies.declared_floor = Some(P);
        let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
        let mut store = fixture.populate(&a, 12);
        for n in 0..12 {
            attest(&mut store, n);
        }
        let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
        let rows = |space: &UpgradeSpace<'_>| {
            let row = |n| space.row(R, id(n)).unwrap().unwrap();
            (0..12)
                .map(row)
                .map(|row| (row.fields, row.field_labels, row.labels, row.visibility))
                .collect::<Vec<_>>()
        };
        let before = rows(&space);
        let (old, new) = (lock(&[]), lock(&[POLICY]));
        let input = check(&a, &b, &old, &new);
        let report = finish(&mut space, input, event(1)).unwrap();
        assert_eq!(report.rows_rewritten, rewritten);
        assert_eq!(rows(&space), before);
    }
}

fn refused(
    space: &mut UpgradeSpace<'_>,
    input: UpgradeCheckInput<'_>,
    actor: PrincipalId,
) -> Error {
    let before = space.hash();
    let head = batch(space.home());
    let snapshot = |s: &UpgradeSpace<'_>| {
        s.home()
            .reader()
            .unwrap()
            .read(|db| Ok((db.scan_relation(KEY)?, db.plan_bytes(before)?)))
            .unwrap()
    };
    let rows = snapshot(space);
    let history = space.history().to_vec();
    let error = finish(space, input, UpgradeEvent { actor, ..event(23) }).unwrap_err();
    assert_eq!(batch(space.home()), head);
    assert_eq!(space.hash(), before);
    assert_instances(space, before);
    assert_eq!(snapshot(space), rows);
    assert_eq!(space.history(), history);
    error
}

#[test]
fn static_and_authorization_refusals_leave_no_trace() {
    use UpgradeRejection::*;
    let fixture = Fixture::new();
    let a = plan();
    let mut b = plan();
    stored(&mut b, &[(F, field(BOOL))]);
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let mut store = fixture.populate(&a, 4);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let l = lock(&[]);
    let input = || check(&a, &b, &l, &l);
    assert!(matches!(
        refused(&mut space, input(), WRITER),
        Error::Unauthorized
    ));
    assert!(matches!(
        refused(&mut space, input(), OWNER),
        Error::Rejected(IncompatibleTypeWithoutMigration(FIELD))
    ));
    let mut missing = input();
    missing.locks = None;
    assert!(matches!(
        refused(&mut space, missing, OWNER),
        Error::Rejected(InvalidLock)
    ));
    let foreign = LockSnapshot::new(CONSUMER, BASE, Default::default()).unwrap();
    assert!(matches!(
        refused(&mut space, check(&a, &b, &l, &foreign), OWNER),
        Error::Rejected(InvalidLock)
    ));
    let mut version = input();
    version.max_supported_fn_version = 0;
    assert!(matches!(
        refused(&mut space, version, OWNER),
        Error::Rejected(UnsupportedFunctionVersion(1))
    ));
    let mut invalid = input();
    invalid.migrations.insert(
        FieldUse {
            relation: R,
            field: F,
        },
        mapping(&a, &[(R, F)]),
    );
    assert!(matches!(
        refused(&mut space, invalid, OWNER),
        Error::Rejected(InvalidMigrationFunction(FIELD))
    ));
}

#[test]
fn neither_confidentiality_nor_integrity_may_loosen() {
    for (policy, expected) in [
        (
            policy(&["Ada"], IntegrityExpr::None),
            UpgradeRejection::LoosenedConfidentiality(FIELD),
        ),
        (
            policy(&[], authored()),
            UpgradeRejection::LoosenedIntegrity(FIELD),
        ),
    ] {
        let fixture = Fixture::new();
        let a = labeled(FIELD, policy);
        let b = plan();
        let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
        let mut store = fixture.populate(&a, 2);
        let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
        let l = lock(&[POLICY]);
        assert!(
            matches!(refused(&mut space,check(&a,&b,&l,&l),OWNER),Error::Rejected(r) if r==expected)
        );
    }
}

#[test]
fn type_conversion_uses_verified_results_and_retains_input_confidentiality() {
    let fixture = Fixture::new();
    let a = plan();
    let mut b = plan();
    stored(&mut b, &[(F, field(BOOL))]);
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let mut module = plan();
    constant(&mut module, vec![INT], BOOL, FunctionKind::Pure, param(0));
    let body = &mut module.functions[0].body;
    body.instructions[0].operation = Operation::IntCompare {
        op: Comparison::Equal,
        left: ValueId(0),
        right: ValueId(0),
    };
    let l = lock(&[]);
    let mut input = check(&a, &b, &l, &l);
    input.migrations.insert(
        FieldUse {
            relation: R,
            field: F,
        },
        mapping(&module, &[(R, F)]),
    );
    let mut store = fixture.populate(&a, 13);
    let class = LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User("Ada".into())]],
                integrity: vec![],
            })
        })
        .unwrap();
    store
        .write(|w| {
            let mut first = w.get(KEY, &id(0))?.unwrap();
            first.labels.existence = class;
            first.visibility.insert(Index::Owner, class);
            w.upsert(KEY, &first)
        })
        .unwrap();
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    assert_eq!(
        finish(&mut space, input, event(1)).unwrap().rows_rewritten,
        13
    );
    for n in 0..13 {
        let row = space.row(R, id(n)).unwrap().unwrap();
        assert_eq!(row.fields[&F.0], Stored::Bool(true));
        assert_eq!(row.field_labels[&F.0], if n == 0 { class } else { 0 });
    }
    assert!(matches!(
        refused(&mut space, check(&b, &a, &l, &l), SECOND),
        Error::Downgrade
    ));
}

#[test]
fn sites_instances_history_and_old_receipts_survive_reopen() {
    let fixture = Fixture::new();
    let (keep, remove, add) = (SiteId(id(4)), SiteId(id(5)), SiteId(id(6)));
    let mut a = plan();
    let mut b = plan();
    for site in [keep, remove] {
        a.interface
            .collection_read_sites
            .insert(site, CollectionRead::Point);
    }
    for site in [keep, add] {
        b.interface
            .collection_read_sites
            .insert(site, CollectionRead::Point);
    }
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let entries = [BASE[0], BASE[1], (4, LockScope::Site, Some("keep"))];
    let old = LockSnapshot::new(
        LINEAGE,
        entries
            .into_iter()
            .chain([(5, LockScope::Site, Some("removed"))]),
        [(4, keep), (5, remove)].into(),
    )
    .unwrap();
    let new = LockSnapshot::new(
        LINEAGE,
        entries.into_iter().chain([
            (5, LockScope::Site, None),
            (6, LockScope::Site, Some("added")),
        ]),
        [(4, keep), (6, add)].into(),
    )
    .unwrap();
    let mut store = fixture.populate(&a, 4);
    let source = commonfabric_core_store::binding::SourceBundleRecord {
        bundle_hash: commonfabric_core_ir::bundle::content_hash(b"source"),
        entry: "main.ts".into(),
        compiler_version: "1".into(),
        bytes: b"source".to_vec(),
    };
    store.install_plan_with_source(&a, Some(&source)).unwrap();
    let owner = Id::from_bytes(id(42));
    let value = |v| Labeled {
        value: Stored::Int(v),
        label: 0,
    };
    store
        .write(|w| {
            for site in [keep, remove] {
                w.handle_state(
                    StateKey {
                        site,
                        lineage: LINEAGE,
                        partition: b"user",
                    },
                    owner,
                    &value(0),
                    |_, _| Ok(value(99)),
                )?;
            }
            Ok(())
        })
        .unwrap();
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    space
        .submit(R, live(1, a.hash()), &mut edit(1, 123), Default::default())
        .unwrap();
    let receipt = |store: &Store| {
        store
            .reader()
            .unwrap()
            .read(|s| read_batch(s, s.image_positions()?.generation, 1))
            .unwrap()
            .unwrap()
    };
    let before = receipt(space.home());
    let report = finish(
        &mut space,
        check(&a, &b, &old, &new),
        UpgradeEvent {
            source: Some(&source),
            ..event(2)
        },
    )
    .unwrap();
    assert_eq!(report.cutover_batch, 2);
    assert_eq!(report.kept_sites, [keep].into());
    assert_eq!(report.added_sites, [add].into());
    assert_eq!(report.retired_sites_count, 1);
    assert!(report.succession.same_bundle);
    assert_instances(&space, b.hash());
    drop(space);
    drop(store);
    let mut store = fixture.open();
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    assert_instances(&space, b.hash());
    assert_eq!(
        space.site(keep, b"user", owner, value(0)).unwrap(),
        Some(value(99))
    );
    assert_eq!(
        space.site(add, b"user", owner, value(7)).unwrap(),
        Some(value(7))
    );
    assert_eq!(space.site(remove, b"user", owner, value(0)).unwrap(), None);
    assert_eq!(
        space
            .home()
            .reader()
            .unwrap()
            .read(|s| s.owned_state(
                StateKey {
                    site: remove,
                    lineage: LINEAGE,
                    partition: b"user"
                },
                &[owner]
            ))
            .unwrap()[&owner],
        value(99)
    );
    assert_eq!(space.history(), &[report.succession]);
    assert_eq!(receipt(space.home()), before);
    let mut replay = Store::open(fixture.0.join("replay")).unwrap();
    replay.install_plan(&a).unwrap();
    replay.write(|w| w.upsert(KEY, &row(1, 1))).unwrap();
    let mut seq =
        commonfabric_core_store::sequencer::Sequencer::open(&mut replay, Default::default())
            .unwrap();
    space
        .home()
        .reader()
        .unwrap()
        .read(|s| {
            seq.replay_batch(
                s,
                s.image_positions()?.generation,
                1,
                &mut |recorded, event, view| {
                    assert_eq!(executable_hash(recorded)?, a.hash());
                    edit(1, 123)(event, view)
                },
                Default::default(),
            )
        })
        .unwrap();
    assert_eq!(receipt(&replay), before);
    assert!(matches!(
        refused(&mut space, check(&b, &a, &new, &old), OWNER),
        Error::Downgrade
    ));
}

#[test]
fn a_bound_export_keeps_its_consumer_under_a_new_name() {
    let fixture = Fixture::new();
    let a = provider(&[(F, field(INT))], INT);
    let mut b = a.clone();
    b.interface.verbs.get_mut(&VERB).unwrap().name = name("renamed");
    let incompatible = provider(&[(F, field(BOOL))], INT);
    let (a, b, changed) = (
        verify_plan(&a).unwrap(),
        verify_plan(&b).unwrap(),
        verify_plan(&incompatible).unwrap(),
    );
    let l = lock(&[
        G_LOCK,
        (5, LockScope::Export, Some("set")),
        (7, LockScope::Handler, Some("handler")),
    ]);
    let consumers = [ConsumerContract {
        consumer: CONSUMER,
        bound: &a,
        verbs: [VERB].into(),
        views: Default::default(),
        read: Default::default(),
        queries: Default::default(),
    }];
    let mut store = fixture.populate(&a, 1);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let mut bad = check(&a, &changed, &l, &l);
    bad.consumers = &consumers;
    assert!(matches!(
        refused(&mut space, bad, OWNER),
        Error::Rejected(UpgradeRejection::ConsumerContractBroken(CONSUMER))
    ));
    let mut good = check(&a, &b, &l, &l);
    good.consumers = &consumers;
    finish(&mut space, good, event(1)).unwrap();
    assert!(consumers[0].accepts(&verify_plan(space.plan()).unwrap()));
}

#[test]
fn split_and_merge_by_row_identity_then_retire_the_source_relation() {
    let fixture = Fixture::new();
    let a = plan();
    let mut b = plan();
    let other = RelationId(9);
    let mut second = plan();
    stored(&mut second, &[(G, field(INT))]);
    let mut other_def = second.relations.remove(&R).unwrap();
    other_def.row_type = TypeId(3);
    b.types.push(second.types[2].clone());
    b.relations.insert(other, other_def);
    let mut c = plan();
    c.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 77 },
    });
    let base = lock(&[]);
    let split = lock(&[
        (9, LockScope::Relation, Some("second")),
        (3, LockScope::Fields(other), Some("other")),
    ]);
    let merged = lock(&[
        (9, LockScope::Relation, None),
        (3, LockScope::Fields(other), None),
    ]);
    let (a, b, c) = (
        verify_plan(&a).unwrap(),
        verify_plan(&b).unwrap(),
        verify_plan(&c).unwrap(),
    );
    let mut duplicate = plan();
    constant(&mut duplicate, vec![INT], INT, FunctionKind::Pure, param(0));
    duplicate.functions[0].body.instructions[0].operation =
        Operation::IntNegate { value: ValueId(0) };
    let mut subtract = plan();
    constant(
        &mut subtract,
        vec![INT, INT],
        INT,
        FunctionKind::Pure,
        LabelExpr::Join {
            terms: vec![param(0), param(1)],
        },
    );
    subtract.functions[0].body.instructions[0].operation = Operation::IntArithmetic {
        op: Arithmetic::Subtract,
        left: ValueId(0),
        right: ValueId(1),
    };
    let mut input = check(&a, &b, &base, &split);
    input.migrations.insert(
        FieldUse {
            relation: other,
            field: G,
        },
        mapping(&duplicate, &[(R, F)]),
    );
    let mut store = fixture.populate(&a, 30);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let report = finish(&mut space, input, event(1)).unwrap();
    assert_eq!(report.rows_rewritten, 30);
    for n in 0..30 {
        assert_eq!(
            space.row(other, id(n)).unwrap().unwrap().fields[&G.0],
            Stored::Int(-(n as i64))
        );
        assert_eq!(
            space.row(R, id(n)).unwrap().unwrap().fields[&F.0],
            Stored::Int(n as i64)
        );
    }
    let mut input = check(&b, &c, &split, &merged);
    input.migrations.insert(
        FieldUse {
            relation: R,
            field: F,
        },
        mapping(&subtract, &[(R, F), (other, G)]),
    );
    let report = finish(&mut space, input, event(2)).unwrap();
    assert_eq!(report.rows_rewritten, 30);
    assert_eq!(report.maintenance, [Target::Relation(other)]);
    assert!(space.row(other, id(0)).is_err());
    for n in 0..30 {
        assert_eq!(
            space.row(R, id(n)).unwrap().unwrap().fields[&F.0],
            Stored::Int(2 * n as i64)
        );
    }
}

fn indexed(plan: &ExecutablePlan) -> ExecutablePlan {
    let mut plan = plan.clone();
    let keys = [
        (OrderColumn::Field { field: F }, Direction::Descending),
        (OrderColumn::RowIdentity, Direction::Ascending),
    ]
    .map(|(column, direction)| OrderKey { column, direction });
    let index = IndexDef::Ordered { keys: keys.into() };
    let relation = plan.relations.get_mut(&R).unwrap();
    relation.indexes.insert(SearchIndexId(10), index);
    plan
}

/// A new default needs the evidence of its field even when `undefined`
/// has no bytes in the row. An installed default keeps its empty evidence.
#[test]
fn an_undefined_default_is_checked_when_the_release_introduces_it() {
    let mut plan = plan();
    plan.types[1] = TypeDef::Optional { value: INT };
    stored(&mut plan, &[(F, field(INT)), (G, field(TypeId(1)))]);
    let mut claim = policy(&[], IntegrityExpr::None);
    claim.represented_principal = Some(PolicyAtom {
        kind: atom_kind::REPRESENTS_PRINCIPAL,
        parameters: vec![AtomParameter::Context {
            value: ContextValue::Principal,
        }],
        ..atom("")
    });
    plan.policies.insert(P, claim);
    let slot = plan
        .relations
        .get_mut(&R)
        .unwrap()
        .fields
        .get_mut(&G)
        .unwrap();
    slot.floor = Some(P);
    let mut next = indexed(&plan);
    next.constants.push(Constant::Value {
        ty: TypeId(1),
        value: Literal::None,
    });
    let slot = next
        .relations
        .get_mut(&R)
        .unwrap()
        .fields
        .get_mut(&G)
        .unwrap();
    slot.default = Some(ConstantId(0));
    let next = verify_plan(&next).unwrap();
    let lock = lock(&[G_LOCK, POLICY]);
    for installed in [false, true] {
        if installed {
            plan.constants = next.constants.clone();
            let slot = plan
                .relations
                .get_mut(&R)
                .unwrap()
                .fields
                .get_mut(&G)
                .unwrap();
            slot.default = Some(ConstantId(0));
        }
        let current = verify_plan(&plan).unwrap();
        let fixture = Fixture::new();
        let mut store = fixture.populate(&current, 0);
        store
            .write(|w| {
                let mut r = row(0, 7);
                r.field_labels.insert(G.0, 0);
                w.upsert(KEY, &r)
            })
            .unwrap();
        let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
        let input = check(&current, &next, &lock, &lock);
        if installed {
            finish(&mut space, input, event(1)).unwrap();
            let row = space.row(R, id(0)).unwrap().unwrap();
            assert!(!row.fields.contains_key(&G.0));
            assert!(
                space
                    .label(row.field_labels[&G.0])
                    .unwrap()
                    .integrity()
                    .is_empty()
            );
        } else {
            let error = refused(&mut space, input, SECOND);
            assert!(
                matches!(
                    error,
                    Error::Integrity {
                        target: Target::Field(R, G),
                        ..
                    }
                ),
                "{error:?}"
            );
        }
    }
}

/// A row without a value has nothing that anybody wrote, so a copy of it for a
/// new index needs no evidence. A value that is there still needs it.
#[test]
fn a_copied_row_needs_no_evidence_for_a_value_that_it_does_not_have() {
    let mut old = plan();
    old.types[1] = TypeDef::Optional { value: INT };
    let maybe = FieldType {
        optional: true,
        ..field(TypeId(1))
    };
    let mut next = old.clone();
    let mut both = old.clone();
    stored(&mut both, &[(F, field(INT)), (G, maybe.clone())]);
    stored(&mut next, &[(F, field(INT)), (G, maybe)]);
    next.policies.insert(P, policy(&[], authored()));
    let fields = &mut next.relations.get_mut(&R).unwrap().fields;
    fields.get_mut(&G).unwrap().floor = Some(P);
    let next = indexed(&next);
    let next = verify_plan(&next).unwrap();
    let lock = lock(&[G_LOCK, POLICY]);
    for (installed, value) in [(&old, None), (&both, None), (&both, Some(9))] {
        let current = verify_plan(installed).unwrap();
        let fixture = Fixture::new();
        let mut store = fixture.populate(&current, 0);
        store
            .write(|w| {
                let mut r = row(0, 7);
                r.fields
                    .extend(value.map(|value| (G.0, Stored::Int(value))));
                w.upsert(KEY, &r)
            })
            .unwrap();
        let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
        let input = check(&current, &next, &lock, &lock);
        if value.is_some() {
            let error = refused(&mut space, input, SECOND);
            let target = Target::Field(R, G);
            assert!(
                matches!(error, Error::Integrity { target: t, .. } if t == target),
                "{error:?}"
            );
            continue;
        }
        finish(&mut space, input, event(1)).unwrap();
        let row = space.row(R, id(0)).unwrap().unwrap();
        assert!(!row.fields.contains_key(&G.0));
        let class = row.field_labels.get(&G.0).copied().unwrap_or_default();
        assert!(space.label(class).unwrap().integrity().is_empty());
    }
}

/// A nested field names a value inside another field. An old row can have that
/// value already, and nobody attested it.
#[test]
fn a_rule_for_a_nested_field_is_checked_against_the_value_in_its_parent() {
    let mut plan = plan();
    let maybe = FieldType {
        optional: true,
        ..field(INT)
    };
    plan.types[1] = TypeDef::Record {
        fields: [(0, maybe.clone())].into(),
    };
    stored(&mut plan, &[(F, field(TypeId(1)))]);
    let mut next = plan.clone();
    next.policies.insert(P, policy(&[], authored()));
    let fields = &mut next.relations.get_mut(&R).unwrap().fields;
    let nested = FieldDef {
        ty: maybe,
        nested_path: Some(NestedPath {
            root: F,
            members: vec![NestedMember::RecordField { slot: 0 }],
        }),
        floor: Some(P),
        ..fields[&F].clone()
    };
    fields.insert(G, nested);
    let (current, next) = (verify_plan(&plan).unwrap(), verify_plan(&next).unwrap());
    let fixture = Fixture::new();
    let mut store = fixture.populate(&current, 0);
    store
        .write(|w| {
            let mut r = row(0, 7);
            let value = Stored::Record([(0, Stored::Int(9))].into());
            r.fields.insert(F.0, value);
            w.upsert(KEY, &r)
        })
        .unwrap();
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let lock = lock(&[G_LOCK, POLICY]);
    let error = refused(&mut space, check(&current, &next, &lock, &lock), SECOND);
    let target = Target::Field(R, G);
    assert!(
        matches!(error, Error::Integrity { target: t, .. } if t == target),
        "{error:?}"
    );
}

/// LIFE-7: a rule that both plans have adds nothing to a row that is copied for
/// a new index, and asks for no new evidence. The rule can name the current
/// principal, although nobody is that in a migration.
#[test]
fn a_copied_row_keeps_its_labels_under_an_unchanged_rule() {
    const Q: PolicyId = PolicyId(5);
    let l = lock(&[POLICY, (5, LockScope::Policy, Some("own"))]);
    let current = |kind| PolicyAtom {
        kind,
        parameters: vec![AtomParameter::Context {
            value: ContextValue::Principal,
        }],
        ..atom("")
    };
    let mut claim = policy(&[], IntegrityExpr::None);
    claim.represented_principal = Some(current(atom_kind::REPRESENTS_PRINCIPAL));
    let mut claimed = labeled(FIELD, claim);
    claimed.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 7 },
    });
    let slot = claimed.relations.get_mut(&R).unwrap().fields.get_mut(&F);
    slot.unwrap().default = Some(ConstantId(0));
    let mut own = policy(&[], IntegrityExpr::None);
    own.confidentiality.clauses.insert(PolicyClause {
        alternatives: [current(atom_kind::USER)].into(),
    });
    let mut private = claimed.clone();
    private.policies.insert(Q, own);
    private
        .relations
        .get_mut(&R)
        .unwrap()
        .policies
        .declared_floor = Some(Q);
    let mut stricter = private.clone();
    let rule = &mut stricter.policies.get_mut(&Q).unwrap().confidentiality;
    rule.clauses.insert(PolicyClause {
        alternatives: [atom("Ada")].into(),
    });
    let next = [indexed(&claimed), indexed(&stricter)];
    let [claimed, private, stricter, next_claimed, next_private] =
        [&claimed, &private, &stricter, &next[0], &next[1]].map(|plan| verify_plan(plan).unwrap());

    let populate = |fixture: &Fixture, plan: &VerifiedPlan<'_>| {
        let mut store = fixture.populate(plan, 3);
        let mut labels = LabelStore::open(&store).unwrap();
        for (n, name) in [(0, "Ada"), (1, "Bo"), (2, "Cy")] {
            let mut integrity = vec![IntegrityAtom::RepresentsPrincipal {
                subject: name.into(),
            }];
            // The last row lacks the evidence, and must not gain it.
            if n == 2 {
                integrity.clear();
            }
            let label = Label {
                confidentiality: vec![vec![Atom::User(name.into())]],
                integrity,
            };
            let class = labels
                .write(&mut store, |tx| tx.intern_class(label))
                .unwrap();
            store
                .write(|w| {
                    let mut row = w.get(KEY, &id(n))?.unwrap();
                    row.labels.existence = class;
                    row.labels.derived = class;
                    row.field_labels.insert(F.0, class);
                    w.upsert(KEY, &row)
                })
                .unwrap();
        }
        store
    };
    let rows = |space: &UpgradeSpace<'_>| {
        [0, 1, 2].map(|n| {
            let row = space.row(R, id(n)).unwrap().unwrap();
            (row.fields, row.labels, row.field_labels)
        })
    };

    let fixture = Fixture::new();
    let mut store = populate(&fixture, &private);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let before = rows(&space);
    // A tighter confidentiality rule applies at each read, even when
    // one of its clauses names the current principal (LABEL-72).
    finish(&mut space, check(&private, &stricter, &l, &l), event(1)).unwrap();
    assert_eq!(rows(&space), before);
    finish(
        &mut space,
        check(&stricter, &next_private, &l, &l),
        event(2),
    )
    .unwrap();
    assert_eq!(rows(&space), before);
    drop(space);
    drop(store);
    // The next fixture has the same directory.
    drop(fixture);

    // The first row has a label and no value, as where a wish supplied it, so
    // the plan gives it the default.
    let fixture = Fixture::new();
    let mut store = populate(&fixture, &claimed);
    store
        .write(|w| {
            let mut row = w.get(KEY, &id(0))?.unwrap();
            row.fields.remove(&F.0);
            w.upsert(KEY, &row)
        })
        .unwrap();
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let before = rows(&space);

    // The evidence is for the value that was stored, not for a computed one.
    let mut negate = plan();
    constant(&mut negate, vec![INT], INT, FunctionKind::Pure, param(0));
    negate.functions[0].body.instructions[0].operation = Operation::IntNegate { value: ValueId(0) };
    let mut input = check(&claimed, &next_claimed, &l, &l);
    let field = FieldUse {
        relation: R,
        field: F,
    };
    input.migrations.insert(field, mapping(&negate, &[(R, F)]));
    let refusal = refused(&mut space, input, SECOND);
    assert!(
        matches!(refusal, Error::Integrity { target: FIELD, .. }),
        "{refusal:?}"
    );

    // The copy stores the default, which does not take over any evidence.
    let next = check(&claimed, &next_claimed, &l, &l);
    finish(&mut space, next, event(1)).unwrap();
    assert_eq!(rows(&space), before);
    let row = space.row(R, id(0)).unwrap().unwrap();
    assert_eq!(row.fields[&F.0], Stored::Int(7));
    let [row, field] = [row.labels.derived, row.field_labels[&F.0]]
        .map(|class| space.label(class).unwrap().integrity().len());
    assert_eq!((row, field), (1, 0));
}

/// LIFE-7: whoever may know of a row that a migration made may also know of
/// each row that it came from. Stored rows do not hold the rules of their
/// relation, so the migration adds them.
#[test]
fn a_migrated_row_keeps_each_sources_rule_about_existence() {
    const OTHER: RelationId = RelationId(9);
    const Q: PolicyId = PolicyId(10);
    let rules: [fn(&mut RelationPolicies, PolicyId); 3] = [
        |policies, id| policies.declared_floor = Some(id),
        |policies, id| policies.existence = Some(id),
        |policies, id| policies.write_ceiling = Some(id),
    ];
    for (case, rule) in rules.into_iter().enumerate() {
        // The rows of `R` move to a second relation, which states no rule. A
        // later plan states one there, and the last one joins both in `R`, whose own
        // rule each read adds.
        let mut a = plan();
        a.policies.insert(P, policy(&["Ada"], IntegrityExpr::None));
        rule(&mut a.relations.get_mut(&R).unwrap().policies, P);
        let mut b = a.clone();
        let mut second = plan();
        stored(&mut second, &[(G, field(INT))]);
        let mut other = second.relations.remove(&R).unwrap();
        other.row_type = TypeId(3);
        b.types.push(second.types[2].clone());
        b.relations.insert(OTHER, other);
        let mut c = b.clone();
        c.policies.insert(Q, policy(&["Bo"], IntegrityExpr::None));
        rule(&mut c.relations.get_mut(&OTHER).unwrap().policies, Q);
        let mut d = a.clone();
        d.constants.push(Constant::Value {
            ty: INT,
            value: Literal::Int { value: 1 },
        });

        let relation = (9, LockScope::Relation, Some("second"));
        let column = (3, LockScope::Fields(OTHER), Some("other"));
        let bo = (10, LockScope::Policy, Some("bo"));
        let locks = [
            lock(&[POLICY]),
            lock(&[POLICY, relation, column]),
            lock(&[POLICY, relation, column, bo]),
            lock(&[
                POLICY,
                (9, LockScope::Relation, None),
                (3, LockScope::Fields(OTHER), None),
                (10, LockScope::Policy, None),
            ]),
        ];
        let plans = [&a, &b, &c, &d].map(|plan| verify_plan(plan).unwrap());
        let mut negate = plan();
        constant(&mut negate, vec![INT], INT, FunctionKind::Pure, param(0));
        negate.functions[0].body.instructions[0].operation =
            Operation::IntNegate { value: ValueId(0) };
        let mut add = plan();
        let terms = vec![param(0), param(1)];
        let label = LabelExpr::Join { terms };
        constant(&mut add, vec![INT, INT], INT, FunctionKind::Pure, label);
        add.functions[0].body.instructions[0].operation = Operation::IntArithmetic {
            op: Arithmetic::Add,
            left: ValueId(0),
            right: ValueId(1),
        };

        let fixture = Fixture::new();
        let mut store = fixture.populate(&plans[0], 1);
        let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
        let readers = |space: &UpgradeSpace<'_>, relation| {
            let row = space.row(relation, id(0)).unwrap().unwrap();
            // The owner index decides which rows a session is told about.
            [row.labels.existence, row.visibility[&Index::Owner]].map(|class| {
                let label = space.label(class).unwrap();
                let clauses = label.confidentiality().iter().flatten();
                clauses.cloned().collect::<Vec<_>>()
            })
        };
        let [ada, bo] = ["Ada", "Bo"].map(|name| Atom::User(name.into()));

        let mut input = check(&plans[0], &plans[1], &locks[0], &locks[1]);
        let moved = FieldUse {
            relation: OTHER,
            field: G,
        };
        input.migrations.insert(moved, mapping(&negate, &[(R, F)]));
        finish(&mut space, input, event(1)).unwrap();
        assert_eq!(
            readers(&space, OTHER),
            [[ada.clone()], [ada.clone()]],
            "{case}"
        );

        let input = check(&plans[1], &plans[2], &locks[1], &locks[2]);
        finish(&mut space, input, event(2)).unwrap();
        // A row that is written again stores no rule.
        let mut replace = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut changes = EventOverlay::new(EventOutcome::Accepted(vec![]));
            let mut row = row(0, 5);
            row.fields = [(G.0, Stored::Int(5))].into();
            changes.upserts.push((
                RelationKey {
                    lineage: LINEAGE,
                    relation: OTHER,
                },
                row,
            ));
            Ok(changes)
        };
        space
            .submit(
                OTHER,
                live(9, plans[2].hash()),
                &mut replace,
                Default::default(),
            )
            .unwrap();
        assert_eq!(readers(&space, OTHER), [[], []], "{case}");

        let mut input = check(&plans[2], &plans[3], &locks[2], &locks[3]);
        let joined = FieldUse {
            relation: R,
            field: F,
        };
        input
            .migrations
            .insert(joined, mapping(&add, &[(R, F), (OTHER, G)]));
        finish(&mut space, input, event(3)).unwrap();
        assert_eq!(readers(&space, R), [[bo.clone()], [bo]], "{case}");
    }
}

#[test]
fn interruption_before_publication_keeps_the_old_plan_and_live_writes() {
    let fixture = Fixture::new();
    let a = plan();
    let b = labeled(FIELD, policy(&[], authored()));
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let (old, new) = (lock(&[]), lock(&[POLICY]));
    {
        let mut store = fixture.populate(&a, 32);
        for n in 0..32 {
            attest(&mut store, n);
        }
        let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
        let mut engine = UpgradeEngine::begin(
            &mut space,
            check(&a, &b, &old, &new),
            event(2),
            MigrationTurnBudget {
                max_rows: 3,
                ..Default::default()
            },
        )
        .unwrap();
        engine.turn().unwrap();
        engine
            .submit(R, live(1, a.hash()), &mut edit(0, 500), Default::default())
            .unwrap();
        assert!(matches!(engine.cutover(), Err(Error::Pending)));
    }
    let mut store = fixture.open();
    let space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    assert_eq!(batch(space.home()), 1);
    assert_eq!(
        space.row(R, id(0)).unwrap().unwrap().fields[&F.0],
        Stored::Int(500)
    );
    assert_instances(&space, a.hash());
    assert!(space.history().is_empty());
}

/// STORE-83 bounds the commits of a migration and the one that publishes it.
#[test]
fn an_upgrade_with_a_commit_that_is_too_large_keeps_the_old_plan() {
    let a = plan();
    let b = labeled(FIELD, policy(&[], authored()));
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let (old, new) = (lock(&[]), lock(&[POLICY]));
    for (file, table) in [
        ("live", "plans"),
        ("live.upgrade-0000000000000002/rows", "change_index"),
    ] {
        let fixture = Fixture::new();
        let mut store = fixture.populate(&a, 3);
        for n in 0..3 {
            attest(&mut store, n);
        }
        let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
        let engine = UpgradeEngine::begin(
            &mut space,
            check(&a, &b, &old, &new),
            event(2),
            Default::default(),
        )
        .unwrap();
        let size = i64::from(binding::COMMIT_PAGES) * 4096;
        rusqlite::Connection::open(fixture.0.join(file))
            .unwrap()
            .execute_batch(&format!(
                "CREATE TABLE padding(data BLOB);
                 CREATE TRIGGER large AFTER INSERT ON {table} BEGIN
                     INSERT INTO padding VALUES(zeroblob({size}));
                 END;"
            ))
            .unwrap();
        let refused = drive(engine);
        assert!(
            matches!(
                refused,
                Err(Error::Store(binding::Error::WalBudgetExceeded))
            ),
            "{table}"
        );
        assert_eq!(space.hash(), a.hash());
        assert_instances(&space, a.hash());
        assert!(space.history().is_empty());
        assert!(!fixture.0.join("live.upgrade-0000000000000002").exists());
    }
}

#[test]
fn catch_up_rechecks_integrity_after_a_live_replacement() {
    let fixture = Fixture::new();
    let a = plan();
    let b = labeled(FIELD, policy(&[], authored()));
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let (old, new) = (lock(&[]), lock(&[POLICY]));
    let mut store = fixture.populate(&a, 1);
    attest(&mut store, 0);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let mut engine = UpgradeEngine::begin(
        &mut space,
        check(&a, &b, &old, &new),
        event(2),
        Default::default(),
    )
    .unwrap();
    engine.turn().unwrap();
    engine.wait_for_batch().unwrap();
    engine
        .submit(R, live(1, a.hash()), &mut edit(0, 900), Default::default())
        .unwrap();
    assert!(matches!(engine.cutover(),Err(Error::Integrity {target:FIELD,row,..}) if row==id(0)));
    assert_eq!(batch(space.home()), 1);
    assert_instances(&space, a.hash());
    assert_eq!(
        space.row(R, id(0)).unwrap().unwrap().fields[&F.0],
        Stored::Int(900)
    );
}

#[test]
fn crash_at_batch_boundaries_reopens_exactly_one_generation() {
    let a = plan();
    let mut b = plan();
    b.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 71 },
    });
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    if let Some(dir) = std::env::var_os("CF_UPGRADE_CHILD_DIR") {
        let fixture = std::mem::ManuallyDrop::new(Fixture(PathBuf::from(dir)));
        let mut store = fixture.populate(&a, 3);
        let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
        let l = lock(&[]);
        let mut module = plan();
        constant(&mut module, vec![INT], INT, FunctionKind::Pure, param(0));
        module.functions[0].body.instructions[0].operation =
            Operation::IntNegate { value: ValueId(0) };
        let mut input = check(&a, &b, &l, &l);
        input.migrations.insert(
            FieldUse {
                relation: R,
                field: F,
            },
            mapping(&module, &[(R, F)]),
        );
        let mut engine = UpgradeEngine::begin(
            &mut space,
            input,
            event(10),
            MigrationTurnBudget {
                max_rows: 1,
                ..Default::default()
            },
        )
        .unwrap();
        let stop: usize = std::env::var("CF_UPGRADE_STOP").unwrap().parse().unwrap();
        for i in 1..=3 {
            engine.turn().unwrap();
            engine.wait_for_batch().unwrap();
            if i == stop {
                std::process::exit(42);
            }
        }
        while !engine.ready() {
            engine.wait_for_batch().unwrap();
            engine.turn().unwrap();
        }
        engine.cutover().unwrap();
        std::process::exit(42);
    }
    for stop in 1..=4 {
        let fixture = Fixture::new();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "crash_at_batch_boundaries_reopens_exactly_one_generation",
            ])
            .env("CF_UPGRADE_CHILD_DIR", &fixture.0)
            .env("CF_UPGRADE_STOP", stop.to_string())
            .status()
            .unwrap();
        assert_eq!(status.code(), Some(42));
        let mut store = fixture.open();
        let space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
        let hash = if stop == 4 { b.hash() } else { a.hash() };
        assert_eq!(space.hash(), hash);
        assert_instances(&space, hash);
        for n in 0..3 {
            assert_eq!(
                space.row(R, id(n)).unwrap().unwrap().fields[&F.0],
                Stored::Int(if stop == 4 { -(n as i64) } else { n as i64 })
            );
        }
    }
}

fn retained_input() -> ExecutablePlan {
    let mut p = plan();
    p.types.push(TypeDef::Reference {
        kind: RefKind::RowRef { row_type: ROW },
    });
    p.inputs.insert(
        InputId(8),
        InputDef {
            ty: TypeId(3),
            kind: InputKind::Reference {
                reads: [F].into(),
                writes: Default::default(),
            },
            default: None,
            requires_integrity: None,
            wish: None,
            scope: None,
        },
    );
    p
}

fn row_binding(local: FieldId) -> commonfabric_core_store::instances::Binding {
    use commonfabric_core_store::instances::{Binding, Link, Source};
    Binding {
        source: Source::Reference(Link {
            instance: id(42),
            relation: R.0,
            field: F.0,
            row: id(0),
            label: 0,
            supplier: 0,
            writable: false,
        }),
        fields: [(local.0, F.0)].into(),
        allow_skip: false,
    }
}

fn create_reader(
    w: &commonfabric_core_store::binding::Writer<'_>,
    plan: PlanHash,
) -> commonfabric_core_store::binding::Result<()> {
    w.create_instance(
        Instance {
            id: Id::from_bytes(id(90)),
            owner: None,
            plan,
            lineage: LINEAGE,
        },
        &[(InputId(8), row_binding(F))].into(),
    )
}

#[test]
fn retained_binding_created_during_migration_blocks_cutover() {
    let fixture = Fixture::new();
    let (a, b) = (retained_input(), plan());
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let locks = lock(&[]);
    let mut store = fixture.populate(&a, 1);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let mut engine = UpgradeEngine::begin(
        &mut space,
        check(&a, &b, &locks, &locks),
        event(2),
        Default::default(),
    )
    .unwrap();
    engine
        .submit(
            R,
            live(1, a.hash()),
            &mut edit(0, 900),
            BatchOptions {
                write_plane: Some(Box::new(|w, _| create_reader(w, a.hash()))),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(matches!(
        engine.cutover(),
        Err(Error::Rejected(UpgradeRejection::ConsumerContractBroken(
            LINEAGE
        )))
    ));
    assert_eq!(batch(space.home()), 1);
    assert_instances(&space, a.hash());
}

#[test]
fn retained_binding_blocks_followed_release_without_row_work() {
    let fixture = Fixture::new();
    let (a, b) = (retained_input(), plan());
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let locks = lock(&[]);
    let mut store = fixture.populate(&a, 1);
    store.write(|w| create_reader(w, a.hash())).unwrap();
    let input = check(&a, &b, &locks, &locks);
    assert!(matches!(
        follow::Migration::begin(&mut store, &|_| false, &input, false),
        Err(Error::Rejected(UpgradeRejection::ConsumerContractBroken(
            LINEAGE
        )))
    ));
    // The journal records acceptance with the bindings in effect at the time.
    assert!(matches!(
        follow::Migration::begin(&mut store, &|_| false, &input, true),
        Ok(None)
    ));
    // The binding of an instance that the space has removed holds nothing back.
    assert!(follow::Migration::begin(&mut store, &|_| true, &input, false).is_ok());
}

#[test]
fn a_removed_instance_does_not_block_a_followed_release() {
    let fixture = Fixture::new();
    let (a, b) = (retained_input(), plan());
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    let locks = lock(&[]);
    let mut store = fixture.populate(&a, 1);
    store.write(|w| create_reader(w, a.hash())).unwrap();
    let input = check(&a, &b, &locks, &locks);
    let removed = |instance| instance == Id::from_bytes(id(90));
    assert!(follow::Migration::begin(&mut store, &removed, &input, false).is_ok());
}

#[test]
fn retained_instance_rejects_a_retyped_verb_and_dispatches_with_an_added_optional_argument() {
    use commonfabric_core_store::instances::Source;
    let fixture = Fixture::new();
    let mut consumer = retained_input();
    consumer.header.lineage = CONSUMER;
    let interface = InterfaceId(8);
    consumer.interface.requires.insert(
        interface,
        MinimumInterface {
            outputs: Default::default(),
            inputs: Default::default(),
            queries: Default::default(),
            allow_skip: false,
            verbs: [(
                VERB,
                ContractVerb {
                    name: name("set"),
                    argument_row_type: ROW,
                    result: INT,
                    caller_requirements: None,
                },
            )]
            .into(),
        },
    );
    consumer.types[3] = TypeDef::Reference {
        kind: RefKind::Instance { interface },
    };
    consumer.inputs.get_mut(&InputId(8)).unwrap().kind = InputKind::Reference {
        reads: Default::default(),
        writes: Default::default(),
    };
    let implementation = |args: &[(FieldId, FieldType)]| {
        let mut plan = provider(args, INT);
        let mut provided = consumer.interface.requires[&interface].clone();
        provided.verbs.get_mut(&VERB).unwrap().argument_row_type =
            plan.handlers[&HANDLER].argument_row_type;
        plan.interface.provides.insert(interface, provided);
        plan
    };
    let before = implementation(&[(F, field(INT))]);
    let changed = implementation(&[(F, field(BOOL))]);
    let a = verify_plan(&before).unwrap();
    let b = verify_plan(&changed).unwrap();
    let locks = lock(&[
        G_LOCK,
        (5, LockScope::Export, Some("set")),
        (7, LockScope::Handler, Some("handler")),
    ]);
    let mut store = fixture.populate(&a, 1);
    let reader = verify_plan(&consumer).unwrap();
    let hash = reader.hash();
    assert_eq!(reader.member_verb(interface, VERB, &a).unwrap(), HANDLER);
    store.install_plan(&consumer).unwrap();
    let child = Instance {
        id: Id::from_bytes(id(91)),
        plan: hash,
        lineage: CONSUMER,
        owner: None,
    };
    let link = instance_binding(a.hash(), hash, interface.0);
    store
        .write(|w| w.create_linked(child, &[(InputId(8), link)].into()))
        .unwrap();
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    assert!(matches!(
        refused(&mut space, check(&a, &b, &locks, &locks), OWNER),
        Error::Rejected(UpgradeRejection::ConsumerContractBroken(CONSUMER))
    ));
    let compatible = implementation(&[
        (F, field(INT)),
        (
            G,
            FieldType {
                optional: true,
                ..field(BOOL)
            },
        ),
    ]);
    let next = verify_plan(&compatible).unwrap();
    finish(&mut space, check(&a, &next, &locks, &locks), event(2)).unwrap();
    let inputs = space
        .home()
        .read(|s| s.authenticated_bindings(child))
        .unwrap();
    let Source::Instance(target) = &inputs[&InputId(8)].source else {
        panic!()
    };
    assert_eq!(target.provider, next.hash().0);
    assert_eq!(target.consumer, hash.0);

    use commonfabric_core_exec::{
        Reference,
        members::Member,
        runtime::{Change, Destination, Staged},
    };
    let mut labels = LabelDictionary::new();
    let member = Member {
        instance: Id::from_bytes(target.instance),
        plan: PlanHash(target.provider),
    };
    let send = Staged {
        change: Change::SendMember(
            Datum::new(
                Value::Reference(Reference::Handle(member.instance)),
                labels.public(),
            ),
            interface,
            VERB,
            Datum::new(
                Value::Record([(F.0, Datum::new(Value::Int(42), labels.public()))].into()),
                labels.public(),
            ),
        ),
        destination: Destination::Member(interface, VERB),
        site: InstructionSite {
            function: FunctionId(0),
            block_path: vec![],
            instruction: 0,
        },
        label: labels.public(),
        text: None,
        bound_verbs: Default::default(),
    };
    let (handler, argument) = member
        .resolve_send(&reader, &next, &send, &mut labels)
        .unwrap();
    assert_eq!(handler, HANDLER);
    let Value::Record(values) = &*argument.value else {
        panic!()
    };
    assert_eq!(*values[&F.0].value, Value::Int(42));
    assert_eq!(*values[&G.0].value, Value::Undefined);
}

fn instance_binding(
    provider: PlanHash,
    consumer: PlanHash,
    interface: u32,
) -> commonfabric_core_store::instances::Binding {
    use commonfabric_core_store::instances::{Binding, InstanceSource, Source};
    Binding {
        source: Source::Instance(InstanceSource {
            instance: id(42),
            provider: provider.0,
            consumer: consumer.0,
            input: 8,
            interface,
            label: 0,
        }),
        fields: Default::default(),
        allow_skip: false,
    }
}

fn consumer_root(
    store: &mut Store,
    plan: &VerifiedPlan<'_>,
    binding: commonfabric_core_store::instances::Binding,
) {
    store.install_plan(plan).unwrap();
    let child = Instance {
        id: store.configured_instance(CONSUMER).unwrap(),
        plan: plan.hash(),
        lineage: CONSUMER,
        owner: None,
    };
    store
        .write(|w| w.create_instance(child, &[(InputId(8), binding)].into()))
        .unwrap();
}

#[test]
fn retained_field_must_still_fit_the_provider_when_reads_resume() {
    let fixture = Fixture::new();
    let mut store = fixture.populate(&plan(), 1);
    let mut first = retained_input();
    first.header.lineage = CONSUMER;
    first.relations.clear();
    first.types[ROW.0 as usize] = TypeDef::Row {
        fields: [(G, field(INT))].into(),
    };
    first.inputs.get_mut(&InputId(8)).unwrap().kind = InputKind::Reference {
        reads: [G].into(),
        writes: Default::default(),
    };
    let mut unused = first.clone();
    unused.types[ROW.0 as usize] = TypeDef::Row {
        fields: [(G, field(BOOL))].into(),
    };
    let resumed = unused.clone();
    unused.inputs.get_mut(&InputId(8)).unwrap().kind = InputKind::Reference {
        reads: Default::default(),
        writes: Default::default(),
    };
    let (a, b, c) = (
        verify_plan(&first).unwrap(),
        verify_plan(&unused).unwrap(),
        verify_plan(&resumed).unwrap(),
    );
    consumer_root(&mut store, &a, row_binding(G));
    let locks = LockSnapshot::new(CONSUMER, BASE, Default::default()).unwrap();
    let mut space = UpgradeSpace::open(&mut store, SPACE, CONSUMER).unwrap();
    finish(&mut space, check(&a, &b, &locks, &locks), event(1)).unwrap();
    assert!(matches!(
        finish(&mut space, check(&b, &c, &locks, &locks), event(2)),
        Err(Error::Rejected(UpgradeRejection::ConsumerContractBroken(
            CONSUMER
        )))
    ));
    assert_eq!(space.hash(), b.hash());
    let mut compatible = first.clone();
    compatible.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 1 },
    });
    let valid = verify_plan(&compatible).unwrap();
    finish(&mut space, check(&b, &valid, &locks, &locks), event(3)).unwrap();
}

#[test]
fn retained_collection_checks_the_pinned_child_relation_across_parent_upgrades() {
    let fixture = Fixture::new();
    let mut parent = plan();
    stored(&mut parent, &[(F, field(INT)), (G, field(BOOL))]);
    let mut next = parent.clone();
    next.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 3 },
    });
    let incompatible = plan();
    let mut child = retained_input();
    stored(&mut child, &[(F, field(INT)), (G, field(BOOL))]);
    child.types[3] = TypeDef::Reference {
        kind: RefKind::Collection { row_type: ROW },
    };
    child.inputs.get_mut(&InputId(8)).unwrap().kind = InputKind::Reference {
        reads: Default::default(),
        writes: Default::default(),
    };
    let (a, b, c) = (
        verify_plan(&parent).unwrap(),
        verify_plan(&next).unwrap(),
        verify_plan(&incompatible).unwrap(),
    );
    let mut store = fixture.populate(&a, 1);
    let pinned = Instance {
        id: Id::from_bytes(id(90)),
        owner: None,
        plan: verify_plan(&child).unwrap().hash(),
        lineage: LINEAGE,
    };
    store
        .write(|w| {
            w.install_child(&child)?;
            w.create_linked(
                pinned,
                &[(InputId(8), instance_binding(a.hash(), pinned.plan, ROW.0))].into(),
            )
        })
        .unwrap();
    let locks = lock(&[G_LOCK]);
    let retired = lock(&[(G.0, LockScope::Fields(R), None)]);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    finish(&mut space, check(&a, &b, &locks, &locks), event(1)).unwrap();
    assert_eq!(
        space
            .home()
            .read(|s| s.authenticated_bindings(pinned))
            .unwrap()[&InputId(8)],
        instance_binding(b.hash(), pinned.plan, ROW.0)
    );
    assert!(matches!(
        refused(&mut space, check(&b, &c, &locks, &retired), OWNER),
        Error::Rejected(UpgradeRejection::ConsumerContractBroken(LINEAGE))
    ));
}

#[test]
fn retained_consumer_can_upgrade_after_provider_migration_and_reopen() {
    let fixture = Fixture::new();
    let parent = plan();
    let next = labeled(FIELD, policy(&[], authored()));
    let mut consumer = retained_input();
    consumer.header.lineage = CONSUMER;
    let interface = InterfaceId(8);
    consumer.interface.requires.insert(
        interface,
        MinimumInterface {
            outputs: Default::default(),
            inputs: Default::default(),
            queries: Default::default(),
            allow_skip: false,
            verbs: Default::default(),
        },
    );
    consumer.types[3] = TypeDef::Reference {
        kind: RefKind::Instance { interface },
    };
    consumer.inputs.get_mut(&InputId(8)).unwrap().kind = InputKind::Reference {
        reads: Default::default(),
        writes: Default::default(),
    };
    let mut changed = consumer.clone();
    changed.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 3 },
    });
    let (a, b, c, d) = (
        verify_plan(&parent).unwrap(),
        verify_plan(&next).unwrap(),
        verify_plan(&consumer).unwrap(),
        verify_plan(&changed).unwrap(),
    );
    {
        let mut store = fixture.populate(&a, 1);
        attest(&mut store, 0);
        consumer_root(
            &mut store,
            &c,
            instance_binding(a.hash(), c.hash(), interface.0),
        );
        let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
        let report = finish(
            &mut space,
            check(&a, &b, &lock(&[]), &lock(&[POLICY])),
            event(1),
        )
        .unwrap();
        assert_eq!(report.rows_rewritten, 1);
    }
    let mut store = fixture.open();
    let locks = LockSnapshot::new(CONSUMER, BASE, Default::default()).unwrap();
    let mut space = UpgradeSpace::open(&mut store, SPACE, CONSUMER).unwrap();
    finish(&mut space, check(&c, &d, &locks, &locks), event(2)).unwrap();
    assert_eq!(space.hash(), d.hash());
}

#[test]
fn retained_binding_written_in_an_active_generation_blocks_cutover() {
    let fixture = Fixture::new();
    let first = plan();
    let mut active = retained_input();
    stored(
        &mut active,
        &[
            (F, field(INT)),
            (
                G,
                FieldType {
                    optional: true,
                    ..field(BOOL)
                },
            ),
        ],
    );
    let mut next = active.clone();
    next.inputs.clear();
    let (a, b, c) = (
        verify_plan(&first).unwrap(),
        verify_plan(&active).unwrap(),
        verify_plan(&next).unwrap(),
    );
    let mut store = fixture.populate(&a, 1);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let locks = lock(&[G_LOCK]);
    finish(&mut space, check(&a, &b, &lock(&[]), &locks), event(1)).unwrap();
    let mut engine = UpgradeEngine::begin(
        &mut space,
        check(&b, &c, &locks, &locks),
        event(3),
        Default::default(),
    )
    .unwrap();
    engine
        .submit(
            R,
            live(2, b.hash()),
            &mut edit(0, 900),
            BatchOptions {
                write_plane: Some(Box::new(|w, _| create_reader(w, b.hash()))),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        engine
            .space()
            .installed()
            .read(|s| s.instance(Id::from_bytes(id(90))))
            .unwrap()
            .is_some()
    );
    assert!(matches!(
        engine.cutover(),
        Err(Error::Rejected(UpgradeRejection::ConsumerContractBroken(
            LINEAGE
        )))
    ));
    assert_eq!(space.hash(), b.hash());
    assert_eq!(
        space.row(R, id(0)).unwrap().unwrap().fields[&F.0],
        Stored::Int(900)
    );
    let mut compatible = active.clone();
    compatible.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 1 },
    });
    let valid = verify_plan(&compatible).unwrap();
    finish(&mut space, check(&b, &valid, &locks, &locks), event(4)).unwrap();
}

#[test]
fn provider_cutover_checks_a_reader_in_another_lineages_active_generation() {
    cross_generation_binding(false);
}

#[test]
fn cutover_checks_a_provider_and_reader_in_separate_generations() {
    cross_generation_binding(true);
}

fn create_in_generation(
    space: &mut UpgradeSpace<'_>,
    ingress: u64,
    instance: Instance,
    bindings: BTreeMap<InputId, commonfabric_core_store::instances::Binding>,
) {
    space
        .submit(
            R,
            live(ingress, instance.plan),
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
            },
            BatchOptions {
                write_plane: Some(Box::new(|w, _| w.create_instance(instance, &bindings))),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        space.installed().read(|s| s.instance(instance.id)).unwrap(),
        Some(instance)
    );
    assert_eq!(
        space.home().read(|s| s.instance(instance.id)).unwrap(),
        None
    );
}

fn cross_generation_binding(generated_provider: bool) {
    let fixture = Fixture::new();
    let mut parent = plan();
    stored(&mut parent, &[(F, field(INT)), (G, field(INT))]);
    parent.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 0 },
    });
    parent
        .relations
        .get_mut(&R)
        .unwrap()
        .fields
        .get_mut(&G)
        .unwrap()
        .default = Some(ConstantId(0));
    let retired = plan();
    let mut first = plan();
    first.header.lineage = CONSUMER;
    let mut active = retained_input();
    active.header.lineage = CONSUMER;
    stored(
        &mut active,
        &[
            (F, field(INT)),
            (
                G,
                FieldType {
                    optional: true,
                    ..field(BOOL)
                },
            ),
        ],
    );
    let (a, b, c, d) = (
        verify_plan(&parent).unwrap(),
        verify_plan(&retired).unwrap(),
        verify_plan(&first).unwrap(),
        verify_plan(&active).unwrap(),
    );
    {
        let mut store = if generated_provider {
            let mut initial = plan();
            initial.constants.push(Constant::Value {
                ty: INT,
                value: Literal::Int { value: 1 },
            });
            let initial = verify_plan(&initial).unwrap();
            let mut store = fixture.populate(&initial, 0);
            let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
            finish(
                &mut space,
                check(&initial, &a, &lock(&[]), &lock(&[G_LOCK])),
                event(1),
            )
            .unwrap();
            let provider = Instance {
                id: Id::from_bytes(id(41)),
                owner: None,
                plan: a.hash(),
                lineage: LINEAGE,
            };
            create_in_generation(&mut space, 2, provider, Default::default());
            store
        } else {
            fixture.populate(&a, 0)
        };
        store.install_plan(&c).unwrap();
        let root = Instance {
            id: store.configured_instance(CONSUMER).unwrap(),
            plan: c.hash(),
            lineage: CONSUMER,
            owner: None,
        };
        store
            .write(|w| w.create_instance(root, &Default::default()))
            .unwrap();
        let mut space = UpgradeSpace::open(&mut store, SPACE, CONSUMER).unwrap();
        let base = LockSnapshot::new(CONSUMER, BASE, Default::default()).unwrap();
        let extended =
            LockSnapshot::new(CONSUMER, [BASE[0], BASE[1], G_LOCK], Default::default()).unwrap();
        finish(&mut space, check(&c, &d, &base, &extended), event(3)).unwrap();
        let mut link = row_binding(F);
        let commonfabric_core_store::instances::Source::Reference(reference) = &mut link.source
        else {
            unreachable!()
        };
        if generated_provider {
            reference.instance = id(41);
        }
        reference.field = G.0;
        link.fields.insert(F.0, G.0);
        let child = Instance {
            id: Id::from_bytes(id(90)),
            plan: d.hash(),
            ..root
        };
        create_in_generation(&mut space, 4, child, [(InputId(8), link)].into());
    }
    let mut store = fixture.open();
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let result = finish(
        &mut space,
        check(
            &a,
            &b,
            &lock(&[G_LOCK]),
            &lock(&[(3, LockScope::Fields(R), None)]),
        ),
        event(5),
    );
    assert!(
        matches!(
            result,
            Err(Error::Rejected(UpgradeRejection::ConsumerContractBroken(
                CONSUMER
            )))
        ),
        "{result:?}"
    );
    assert_eq!(space.hash(), a.hash());
    drop(space);

    let mut space = UpgradeSpace::open(&mut store, SPACE, CONSUMER).unwrap();
    let mut compatible = active.clone();
    compatible.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 3 },
    });
    let next = verify_plan(&compatible).unwrap();
    let locks =
        LockSnapshot::new(CONSUMER, [BASE[0], BASE[1], G_LOCK], Default::default()).unwrap();
    finish(&mut space, check(&d, &next, &locks, &locks), event(6)).unwrap();
}

#[test]
fn consumer_upgrade_reads_the_published_schema_of_an_inherited_provider() {
    let fixture = Fixture::new();
    let initial = plan();
    let first = labeled(FIELD, policy(&[], authored()));
    let mut second = first.clone();
    stored(&mut second, &[(F, field(INT)), (G, field(INT))]);
    let fields = &mut second.relations.get_mut(&R).unwrap().fields;
    fields.get_mut(&F).unwrap().floor = Some(P);
    fields.get_mut(&G).unwrap().default = Some(ConstantId(0));
    second.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 0 },
    });
    let (a, b, c) = (
        verify_plan(&initial).unwrap(),
        verify_plan(&first).unwrap(),
        verify_plan(&second).unwrap(),
    );
    let provider = Instance {
        id: Id::from_bytes(id(41)),
        owner: None,
        plan: b.hash(),
        lineage: LINEAGE,
    };
    {
        let mut store = fixture.populate(&a, 1);
        attest(&mut store, 0);
        let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
        finish(
            &mut space,
            check(&a, &b, &lock(&[]), &lock(&[POLICY])),
            event(1),
        )
        .unwrap();
        create_in_generation(&mut space, 2, provider, Default::default());
        finish(
            &mut space,
            check(&b, &c, &lock(&[POLICY]), &lock(&[POLICY, G_LOCK])),
            event(3),
        )
        .unwrap();
        assert_eq!(
            space
                .storage(R)
                .unwrap()
                .read(|s| s.instance(provider.id))
                .unwrap(),
            Some(provider)
        );
    }
    let mut store = fixture.open();
    let mut reader = retained_input();
    reader.header.lineage = CONSUMER;
    let mut next = reader.clone();
    next.types.push(TypeDef::String);
    let (before, after) = (verify_plan(&reader).unwrap(), verify_plan(&next).unwrap());
    let mut link = row_binding(F);
    let commonfabric_core_store::instances::Source::Reference(reference) = &mut link.source else {
        unreachable!()
    };
    reference.instance = *provider.id.as_bytes();
    reference.field = G.0;
    link.fields.insert(F.0, G.0);
    consumer_root(&mut store, &before, link);
    let locks = LockSnapshot::new(CONSUMER, BASE, Default::default()).unwrap();
    let mut space = UpgradeSpace::open(&mut store, SPACE, CONSUMER).unwrap();
    finish(&mut space, check(&before, &after, &locks, &locks), event(4)).unwrap();
    assert_eq!(space.hash(), after.hash());
}
