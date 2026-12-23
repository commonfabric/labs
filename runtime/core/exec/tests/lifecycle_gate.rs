//! Lifecycle acceptance on durable spaces. The same schema, instance set and
//! event path exercise upgrades, concurrent writers and sequenced history.
#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use commonfabric_core_exec::{Datum, Value, upgrade::*};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityAtom, Label, LabelDictionary, make_principal,
};
use commonfabric_core_store::{
    binding::{Row, Store},
    events::PrincipalId,
    history::{self, Branch, Input, Location, SkipReason, merge_branch, recover, undo},
    instances::{Instance, Labeled, StateKey},
    labels::{ConsumedClaim, Grant, LabelStore},
    log::{self, EventOutcome, LoggedArgument, RefusalReason},
    members::{Role, Subject},
    schema::{
        Index, RelationKey, Value as Stored,
        outcome::{Disposition, ReasonClass},
    },
    sequencer::{EventOverlay, OutboxEntry, OverlayView, QueuedEvent, Sequencer},
};
use commonfabric_core_verify::{
    BOOTSTRAP_EXECUTION_PROFILE, VerifiedPlan, upgrade::*, verify_plan,
};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const OWNER: PrincipalId = PrincipalId([1; 32]);
const WRITER: PrincipalId = PrincipalId([2; 32]);
const LINEAGE: LineageId = LineageId([3; 32]);
const OTHER: LineageId = LineageId([4; 32]);
const SPACE: [u8; 32] = [0; 32];
const R: RelationId = RelationId(1);
const KEY: RelationKey = RelationKey {
    lineage: LINEAGE,
    relation: R,
};
const F: FieldId = FieldId(2);
const FLAG: FieldId = FieldId(3);
const EXTRA: FieldId = FieldId(4);
const P: PolicyId = PolicyId(5);
const POLICY: (LineageId, PolicyId) = (LINEAGE, P);
const VERB: VerbId = VerbId(6);
const HANDLER: HandlerId = HandlerId(7);
const FIELD: Target = Target::Field(R, F);
const INT: TypeId = TypeId(0);
const BOOL: TypeId = TypeId(1);
const ROW: TypeId = TypeId(2);

fn policy(reader: Option<&str>, signed: bool) -> PolicyDef {
    let atom = |kind, who: &str| PolicyAtom {
        kind,
        parameters: vec![AtomParameter::Principal { value: who.into() }],
        guards: Default::default(),
        evidence: Default::default(),
    };
    PolicyDef {
        confidentiality: Confidentiality {
            clauses: reader
                .into_iter()
                .map(|who| PolicyClause {
                    alternatives: [atom(atom_kind::USER, who)].into(),
                })
                .collect(),
        },
        integrity: if signed {
            IntegrityExpr::Atom {
                atom: atom(atom_kind::AUTHORED_BY, "Ada"),
            }
        } else {
            IntegrityExpr::None
        },
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    }
}

fn field(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

fn schema(fields: &[(FieldId, TypeId)], floor: Option<PolicyDef>) -> ExecutablePlan {
    let columns: PlanTable<_, _> = fields.iter().map(|&(id, ty)| (id, field(ty))).collect();
    let relation = RelationDef {
        row_type: ROW,
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields: columns
            .iter()
            .map(|(&id, ty)| {
                (
                    id,
                    FieldDef {
                        ty: ty.clone(),
                        nested_path: None,
                        storage: StorageClass::Column,
                        default: None,
                        floor: (id == F && floor.is_some()).then_some(P),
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
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LINEAGE,
        },
        types: vec![
            TypeDef::Int,
            TypeDef::Bool,
            TypeDef::Row { fields: columns },
        ],
        relations: [(R, relation)].into(),
        policies: floor.into_iter().map(|p| (P, p)).collect(),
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
        labels: Default::default(),
        interface: Default::default(),
    }
}

fn plan() -> ExecutablePlan {
    schema(&[(F, INT)], None)
}

fn function(plan: &mut ExecutablePlan, arg: TypeId, kind: FunctionKind, op: Operation) {
    let signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: vec![arg],
        result: INT,
    });
    plan.functions.push(Function {
        signature,
        kind: kind.clone(),
        locals: vec![],
        effects: Default::default(),
        calls: Default::default(),
        result_label: if kind == FunctionKind::Pure {
            LabelExpr::Param {
                parameter: ParameterId(0),
            }
        } else {
            LabelExpr::Dynamic
        },
        body: Block {
            parameters: vec![arg],
            result: None,
            instructions: vec![Instruction {
                result: Some(INT),
                operation: op,
            }],
            exit: Exit::Return {
                value: Some(ValueId(1)),
            },
        },
    });
}

fn provider(argument: TypeId) -> ExecutablePlan {
    let mut p = plan();
    let args = TypeId(3);
    p.types.push(TypeDef::Row {
        fields: [(F, field(argument))].into(),
    });
    p.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 0 },
    });
    function(
        &mut p,
        args,
        FunctionKind::Handler,
        Operation::Constant {
            constant: ConstantId(0),
        },
    );
    p.handlers.insert(
        HANDLER,
        HandlerDef {
            function: FunctionId(0),
            argument_row_type: args,
            result: INT,
            state: Default::default(),
            exported_verb: Some(VERB),
            bound: false,
            effects: Default::default(),
        },
    );
    p.interface.verbs.insert(
        VERB,
        ExportVerb {
            name: ExportName {
                current: "set".into(),
                former: Default::default(),
            },
            handler: HANDLER,
            argument_row_type: args,
            result: INT,
            effects: Default::default(),
            caller_requirements: None,
            work: WorkCounts {
                rows_returned: false,
                changes_since_read: false,
                relations_scanned: Default::default(),
                reference_hops: 0,
                other_spaces: 0,
                first_result_round_trips: 0,
            },
        },
    );
    p
}

fn lock(lineage: LineageId) -> LockSnapshot<'static> {
    LockSnapshot::new(
        lineage,
        [
            (1, LockScope::Relation, Some("records")),
            (2, LockScope::Fields(R), Some("value")),
            (5, LockScope::Policy, Some("read")),
            (6, LockScope::Export, Some("set")),
            (7, LockScope::Handler, Some("set")),
        ],
        Default::default(),
    )
    .unwrap()
}

fn id(n: u64) -> [u8; 32] {
    let mut key = [0; 32];
    key[24..].copy_from_slice(&n.to_be_bytes());
    key
}

fn row(n: u64, v: i64) -> Row {
    Row {
        id: id(n),
        partition: 0,
        owner: OWNER.0,
        issuer: None,
        labels: Default::default(),
        expiry: None,
        version: 0,
        occurrence: None,
        fields: [(F.0, Stored::Int(v))].into(),
        field_labels: Default::default(),
        reference_labels: Default::default(),
        visibility: [(Index::Owner, 0)].into(),
    }
}

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "lifecycle-{}-{:?}",
            std::process::id(),
            thread::current().id()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn open(&self, n: u8) -> Store {
        Store::open(self.0.join(n.to_string())).unwrap()
    }
    fn install(&self, n: u8, plan: &ExecutablePlan) -> Store {
        let mut store = self.open(n);
        store.prepare_instances().unwrap();
        store.install_plan(plan).unwrap();
        let hash = verify_plan(plan).unwrap().hash();
        for (actor, role) in [(OWNER, Role::Owner), (WRITER, Role::Writer)] {
            store
                .set_member(Subject::Principal(actor), Some(role))
                .unwrap();
        }
        let [root, a, b] = instances(&store);
        store
            .write(|w| {
                for instance in [root, a, b] {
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
        store
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn instances(store: &Store) -> [Id; 3] {
    [
        store.configured_instance(LINEAGE).unwrap(),
        Id::from_bytes(id(42)),
        Id::from_bytes(id(43)),
    ]
}

fn check_instances(space: &UpgradeSpace<'_>, hash: PlanHash) {
    assert_eq!(space.hash(), hash);
    let all = instances(space.home());
    space
        .home()
        .reader()
        .unwrap()
        .read(|s| {
            for key in all {
                assert_eq!(s.instance(key)?.unwrap().plan, hash);
            }
            Ok(())
        })
        .unwrap();
}

fn physical(store: &Store) -> Vec<Row> {
    store
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(KEY))
        .unwrap()
}
fn head(store: &Store) -> u64 {
    store
        .reader()
        .unwrap()
        .read(|s| Ok(s.image_positions()?.batch))
        .unwrap()
}
fn batch(store: &Store, n: u64) -> log::BatchRecord {
    store
        .reader()
        .unwrap()
        .read(|s| log::read_batch(s, s.image_positions()?.generation, n))
        .unwrap()
        .unwrap()
}

fn event(hash: PlanHash, ingress: u64) -> QueuedEvent {
    QueuedEvent {
        ingress,
        principal: WRITER.0,
        target: b"edit".to_vec(),
        retry_key: None,
        plan_hash: hash.0,
        arguments: vec![LoggedArgument {
            value: ingress.to_le_bytes().to_vec(),
            label: 0,
        }],
        evidence: None,
        admitted_at_ms: 10,
        random_seed: [0; 32],
    }
}
fn writes(rows: impl IntoIterator<Item = Row>) -> EventOverlay {
    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
    overlay.upserts = rows.into_iter().map(|r| (KEY, r)).collect();
    overlay
}

fn edit(
    row: Row,
) -> impl FnMut(
    &QueuedEvent,
    &mut OverlayView<'_>,
) -> commonfabric_core_store::binding::Result<EventOverlay> {
    move |_, _| Ok(writes([row.clone()]))
}
fn commit(space: &mut UpgradeSpace<'_>, i: u64, row: Row) -> Duration {
    let start = Instant::now();
    let report = space
        .submit(
            R,
            vec![event(space.hash(), i)],
            &mut edit(row),
            Default::default(),
        )
        .unwrap();
    assert_eq!(report.accepted, 1);
    start.elapsed()
}
fn upgrade(ingress: u64) -> UpgradeEvent<'static> {
    UpgradeEvent {
        actor: OWNER,
        ingress,
        now_ms: 100,
        source: None,
    }
}
fn change<'a>(
    a: &'a VerifiedPlan<'a>,
    b: &'a VerifiedPlan<'a>,
    current: &'a LockSnapshot<'a>,
    candidate: &'a LockSnapshot<'a>,
) -> UpgradeCheckInput<'a> {
    UpgradeCheckInput::new(a, b, LockUpgradeInput { current, candidate })
}
fn finish(
    space: &mut UpgradeSpace<'_>,
    input: UpgradeCheckInput<'_>,
    i: u64,
) -> Result<UpgradeReport> {
    let mut engine = UpgradeEngine::begin(space, input, upgrade(i), Default::default())?;
    while !engine.ready() {
        engine.wait_for_batch()?;
        engine.turn()?;
    }
    engine.cutover()
}

fn transform<'a>(
    mut input: UpgradeCheckInput<'a>,
    module: &'a ExecutablePlan,
) -> UpgradeCheckInput<'a> {
    let column = FieldUse {
        relation: R,
        field: F,
    };
    input.migrations.insert(
        column.clone(),
        MigrationFunction {
            module,
            function: FunctionId(0),
            inputs: vec![column],
        },
    );
    input
}

fn p95(samples: &mut [Duration]) -> Duration {
    samples.sort_unstable();
    samples[(95 * samples.len()).div_ceil(100) - 1]
}

// T-SERVER-2. Keep the same four writer threads and round-robin order in
// both arms. Each owns 23 open spaces and records each one's latency separately.
fn neighbors(
    dir: &Directory,
    first: u8,
    ready: mpsc::Sender<()>,
    signal: mpsc::Receiver<()>,
) -> Vec<(u8, Duration, Duration)> {
    let plan = plan();
    let mut stores: Vec<_> = (first..=92)
        .step_by(4)
        .map(|n| (n, dir.install(n, &plan)))
        .collect();
    let mut peers: Vec<_> = stores
        .iter_mut()
        .map(|(n, s)| {
            (
                *n,
                UpgradeSpace::open(s, [*n; 32], LINEAGE).unwrap(),
                vec![],
                vec![],
            )
        })
        .collect();
    let mut i = 0;
    for arm in 0..2 {
        let mut rounds = 0;
        'sample: loop {
            i += 1;
            for (_, space, idle, loaded) in &mut peers {
                if arm == 1 && signal.try_recv() != Err(mpsc::TryRecvError::Empty) {
                    break 'sample;
                }
                let elapsed = commit(space, i, row(1, i as i64));
                if arm == 1 {
                    loaded.push(elapsed);
                } else if rounds >= 4 {
                    idle.push(elapsed);
                }
            }
            rounds += 1;
            if arm == 0 && rounds == 64 {
                break;
            }
        }
        if arm == 0 {
            ready.send(()).unwrap();
            signal.recv().unwrap();
        }
    }
    peers
        .into_iter()
        .map(|(n, space, mut idle, mut loaded)| {
            assert!(
                loaded.len() >= 20,
                "Space {n} completed only {} rounds",
                loaded.len()
            );
            let i = 64 + loaded.len() as u64;
            assert_eq!(head(space.home()), i);
            assert_eq!(
                space.row(R, id(1)).unwrap().unwrap().fields[&F.0],
                Stored::Int(i as i64)
            );
            (n, p95(&mut idle), p95(&mut loaded))
        })
        .collect()
}

#[test]
fn migration_keeps_all_92_neighbors_writing_and_revisits_live_edits() {
    const COUNT: u64 = 100_000;
    let dir = Directory::new();
    let old = plan();
    let mut new = plan();
    new.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 1 },
    });
    let (a, b) = (verify_plan(&old).unwrap(), verify_plan(&new).unwrap());
    let mut module = plan();
    function(
        &mut module,
        INT,
        FunctionKind::Pure,
        Operation::IntNegate { value: ValueId(0) },
    );
    let l = lock(LINEAGE);
    let mut store = dir.install(0, &old);
    for start in (0..COUNT).step_by(500) {
        store
            .write(|w| {
                for n in start..start + 500 {
                    w.upsert(KEY, &row(n, n as i64))?;
                }
                Ok(())
            })
            .unwrap();
    }
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    let last = thread::scope(|scope| {
        let (ready, wait) = mpsc::channel();
        let mut workers = vec![];
        for first in 1..=4 {
            let (send, receive) = mpsc::channel();
            let ready = ready.clone();
            let dir = &dir;
            workers.push((
                send,
                scope.spawn(move || neighbors(dir, first, ready, receive)),
            ));
        }
        drop(ready);
        let mut baseline: Vec<_> = (1..=120)
            .map(|i| commit(&mut space, i, row(0, i as i64)))
            .collect();
        for _ in &workers {
            wait.recv().unwrap();
        }
        let mut engine = UpgradeEngine::begin(
            &mut space,
            transform(change(&a, &b, &l, &l), &module),
            upgrade(1_000_000),
            MigrationTurnBudget {
                duration: Duration::from_millis(5),
                ..Default::default()
            },
        )
        .unwrap();
        let mut times = vec![];
        let mut last = 120;
        for (start, _) in &workers {
            start.send(()).unwrap();
        }
        while !engine.ready() {
            engine.wait_for_batch().unwrap();
            engine.turn().unwrap();
            if engine.ready() {
                break;
            }
            last += 1;
            let start = Instant::now();
            let report = engine
                .submit(
                    R,
                    vec![event(a.hash(), last)],
                    &mut edit(row(0, last as i64)),
                    Default::default(),
                )
                .unwrap();
            times.push(start.elapsed());
            assert_eq!(report.accepted, 1);
            assert_eq!(report.durable.batch, last);
        }
        check_instances(engine.space(), a.hash());
        let report = engine.cutover().unwrap();
        for (stop, _) in &workers {
            stop.send(()).unwrap();
        }
        let mut measurements: Vec<_> = workers
            .into_iter()
            .flat_map(|(_, worker)| worker.join().unwrap())
            .collect();
        measurements.sort_by_key(|m| m.0);
        assert_eq!(measurements.len(), 92);
        let worst = measurements
            .iter()
            .max_by(|a, b| {
                (a.2.as_secs_f64() / a.1.as_secs_f64())
                    .total_cmp(&(b.2.as_secs_f64() / b.1.as_secs_f64()))
            })
            .unwrap();
        let (idle, busy) = (p95(&mut baseline), p95(&mut times));
        eprintln!(
            "T-SERVER-2 p95 (space, idle, migrating) B={:?} C={:?} worst={worst:?}; T-LIFE-3 A={idle:?} -> {busy:?} ({} writes)",
            measurements[0],
            measurements[1],
            times.len()
        );
        assert!(
            worst.2 < 8 * worst.1,
            "Neighbor p95 exceeds 8x baseline: {worst:?}"
        );
        assert!(busy < 8 * idle, "Migrating space p95 exceeds 8x baseline");
        assert_eq!(report.rows_rewritten, COUNT as usize);
        assert!(report.re_migrated_rows >= 1);
        assert_eq!(report.cutover_batch, last + 1);
        check_instances(&space, b.hash());
        last
    });
    drop(space);
    drop(store);
    let mut store = dir.open(0);
    let space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    check_instances(&space, b.hash());
    let rows = physical(space.storage(R).unwrap());
    assert_eq!(rows.len(), COUNT as usize);
    for (n, r) in rows.iter().enumerate() {
        assert_eq!(r.id, id(n as u64));
        assert_eq!(
            r.fields[&F.0],
            Stored::Int(-if n == 0 { last as i64 } else { n as i64 })
        );
    }
}

#[test]
fn three_versions_project_defaults_and_retire_fields_without_touching_old_rows() {
    let dir = Directory::new();
    let v1 = plan();
    let version = |id, ty, value| {
        let mut p = schema(&[(F, INT), (id, ty)], None);
        p.constants.push(Constant::Value { ty, value });
        p.policies.insert(P, policy(Some("Ada"), false));
        let column = p
            .relations
            .get_mut(&R)
            .unwrap()
            .fields
            .get_mut(&id)
            .unwrap();
        column.default = Some(ConstantId(0));
        column.floor = Some(P);
        p
    };
    let v2 = version(FLAG, BOOL, Literal::Bool { value: true });
    let v3 = version(EXTRA, INT, Literal::Int { value: 9 });
    let (a, b, c) = (
        verify_plan(&v1).unwrap(),
        verify_plan(&v2).unwrap(),
        verify_plan(&v3).unwrap(),
    );
    let locks = |n| {
        let mut entries = vec![
            (1, LockScope::Relation, Some("records")),
            (
                2,
                LockScope::Fields(R),
                Some(if n == 1 { "value" } else { "amount" }),
            ),
        ];
        if n >= 2 {
            entries.extend([
                (3, LockScope::Fields(R), (n == 2).then_some("flag")),
                (5, LockScope::Policy, Some("read")),
            ]);
        }
        if n == 3 {
            entries.push((4, LockScope::Fields(R), Some("quantity")));
        }
        LockSnapshot::new(LINEAGE, entries, Default::default()).unwrap()
    };
    let (one, two, three) = (locks(1), locks(2), locks(3));
    let mut store = dir.install(0, &v1);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    commit(&mut space, 1, row(1, 11));
    let first = physical(space.home());
    let report = finish(&mut space, change(&a, &b, &one, &two), 2).unwrap();
    assert_eq!((report.rows_rewritten, report.turns_run), (0, 0));
    assert_eq!(physical(space.home()), first);
    let old = space.row(R, id(1)).unwrap().unwrap();
    assert_eq!(old.fields[&FLAG.0], Stored::Bool(true));
    let label = space.label(old.field_labels[&FLAG.0]).unwrap();
    assert_eq!(label.confidentiality(), &[vec![Atom::User("Ada".into())]]);
    assert!(label.integrity().is_empty());
    let mut second = row(2, 22);
    second.fields.insert(FLAG.0, Stored::Bool(false));
    commit(&mut space, 3, second);
    let mut layer = space.installed().reader().unwrap();
    let before = physical(space.installed());
    assert_eq!(before.len(), 1);
    assert_eq!(batch(space.installed(), 1).events[0].plan_hash, b.hash().0);
    assert_eq!(
        space.row(R, id(2)).unwrap().unwrap().fields[&FLAG.0],
        Stored::Bool(false)
    );
    let report = finish(&mut space, change(&b, &c, &two, &three), 4).unwrap();
    assert_eq!((report.rows_rewritten, report.turns_run), (0, 0));
    assert_eq!(report.maintenance, [Target::Field(R, FLAG)]);
    let mut third = row(3, 33);
    third.fields.insert(EXTRA.0, Stored::Int(42));
    commit(&mut space, 5, third);
    assert_eq!(layer.read(|s| s.scan_relation(KEY)).unwrap(), before);
    drop(space);
    drop(store);
    let mut store = dir.open(0);
    let space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    check_instances(&space, c.hash());
    assert_eq!(physical(space.home()), first);

    for (n, extra) in [(1, 9), (2, 9), (3, 42)] {
        let read = space.row(R, id(n)).unwrap().unwrap();
        assert_eq!(
            read.fields,
            [
                (F.0, Stored::Int(11 * n as i64)),
                (EXTRA.0, Stored::Int(extra))
            ]
            .into()
        );
    }
    assert_eq!(batch(space.home(), 1).events[0].plan_hash, a.hash().0);
    assert_eq!(batch(space.installed(), 1).events[0].plan_hash, c.hash().0);
}

#[test]
fn one_cutover_keeps_per_instance_state_and_quarantines_retired_sites() {
    let dir = Directory::new();
    let sites = [8, 9, 10, 11].map(|n| SiteId(id(n)));
    let version = |new: bool| {
        let mut plan = provider(INT);
        let mut entries = vec![
            (1, LockScope::Relation, Some("records")),
            (2, LockScope::Fields(R), Some("value")),
            (6, LockScope::Export, Some("set")),
            (7, LockScope::Handler, Some("set")),
        ];
        let mut active = BTreeMap::new();
        for (index, name) in ["first", "second", "removed", "added"]
            .into_iter()
            .enumerate()
        {
            if index == 3 && !new {
                continue;
            }
            let number = index as u32 + 8;
            let present = index != 2 || !new;
            entries.push((number, LockScope::Site, present.then_some(name)));
            if present {
                plan.interface
                    .collection_read_sites
                    .insert(sites[index], CollectionRead::Point);
                active.insert(number, sites[index]);
            }
        }
        (plan, LockSnapshot::new(LINEAGE, entries, active).unwrap())
    };
    let (v1, old) = version(false);
    let (v2, new) = version(true);
    let (a, b) = (verify_plan(&v1).unwrap(), verify_plan(&v2).unwrap());
    let mut store = dir.install(0, &v1);
    let owners = instances(&store);
    let value = |v| Labeled {
        value: Stored::Int(v),
        label: 0,
    };
    let key = |site| StateKey {
        site,
        lineage: LINEAGE,
        partition: b"user",
    };
    store
        .write(|w| {
            for (i, &owner) in owners.iter().enumerate() {
                for (j, &site) in sites[..3].iter().enumerate() {
                    w.handle_state(key(site), owner, &value(0), |_, _| {
                        Ok(value((10 * i + j + 1) as i64))
                    })?;
                }
            }
            Ok(())
        })
        .unwrap();
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    commit(&mut space, 1, row(7, 74));
    let receipt = batch(space.home(), 1);
    let consumers = [consumer(&a)];
    let mut input = change(&a, &b, &old, &new);
    input.consumers = &consumers;
    let engine = UpgradeEngine::begin(&mut space, input, upgrade(2), Default::default()).unwrap();
    check_instances(engine.space(), a.hash());
    let report = engine.cutover().unwrap();
    assert_eq!(report.kept_sites, [sites[0], sites[1]].into());
    assert_eq!(report.retired_sites_count, 1);
    assert_eq!(report.added_sites, [sites[3]].into());
    assert_eq!(report.cutover_batch, 2);
    assert_eq!(batch(space.home(), 2).events.len(), 1);
    check_instances(&space, b.hash());
    drop(space);
    drop(store);
    let mut store = dir.open(0);
    let space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    check_instances(&space, b.hash());
    assert!(consumers[0].accepts(&verify_plan(space.plan()).unwrap()));
    assert_eq!(space.history(), &[report.succession]);
    assert_eq!(batch(space.home(), 1), receipt);
    let retained = space
        .home()
        .reader()
        .unwrap()
        .read(|s| s.owned_state(key(sites[2]), &owners))
        .unwrap();
    for (i, &owner) in owners.iter().enumerate() {
        for (j, &site) in sites[..2].iter().enumerate() {
            assert_eq!(
                space.site(site, b"user", owner, value(0)).unwrap(),
                Some(value((10 * i + j + 1) as i64))
            );
        }
        assert_eq!(retained[&owner], value((10 * i + 3) as i64));
        assert_eq!(
            space.site(sites[2], b"user", owner, value(0)).unwrap(),
            None
        );
        assert_eq!(
            space.site(sites[3], b"user", owner, value(77)).unwrap(),
            Some(value(77))
        );
    }
    let mut replay = dir.open(1);
    replay.install_plan(&a).unwrap();
    let mut seq = Sequencer::open(&mut replay, Default::default()).unwrap();
    space
        .home()
        .reader()
        .unwrap()
        .read(|s| {
            seq.replay_batch(
                s,
                s.image_positions()?.generation,
                1,
                &mut |plan, event, view| {
                    assert_eq!(executable_hash(plan)?, a.hash());
                    edit(row(7, 74))(event, view)
                },
                Default::default(),
            )
        })
        .unwrap();
    assert_eq!(batch(&replay, 1), receipt);
}

fn consumer<'a>(plan: &'a VerifiedPlan<'a>) -> ConsumerContract<'a> {
    ConsumerContract {
        consumer: OTHER,
        bound: plan,
        verbs: [VERB].into(),
        views: Default::default(),
        read: Default::default(),
        queries: Default::default(),
    }
}

fn refused(input: UpgradeCheckInput<'_>) -> Error {
    let dir = Directory::new();
    let hash = input.current.hash();
    let mut store = dir.install(0, input.current);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    commit(&mut space, 1, row(1, 17));
    let before = physical(space.home());
    let receipt = batch(space.home(), 1);
    let error = finish(&mut space, input, 2).unwrap_err();
    check_instances(&space, hash);
    drop(space);
    drop(store);
    let mut store = dir.open(0);
    let space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    check_instances(&space, hash);
    assert_eq!(head(space.home()), 1);
    assert_eq!(physical(space.home()), before);
    assert_eq!(batch(space.home(), 1), receipt);
    assert!(space.history().is_empty());
    assert!(space.maintenance().is_empty());
    error
}

#[test]
fn every_static_refusal_preserves_the_durable_generation() {
    use UpgradeRejection::*;
    let l = lock(LINEAGE);
    let foreign = lock(OTHER);
    let original = plan();
    let a = verify_plan(&original).unwrap();
    let mut next = original.clone();
    next.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 1 },
    });
    let b = verify_plan(&next).unwrap();
    let valid = || change(&a, &b, &l, &l);
    fn reject(input: UpgradeCheckInput, expected: UpgradeRejection) {
        match refused(input) {
            Error::Rejected(actual) => assert_eq!(actual, expected),
            err => panic!("Expected {expected:?}, got {err:?}"),
        }
    }
    let mut missing = valid();
    missing.locks = None;
    reject(missing, InvalidLock);
    reject(change(&a, &b, &l, &foreign), InvalidLock);
    let mut unsupported = valid();
    unsupported.max_supported_fn_version = 0;
    reject(unsupported, UnsupportedFunctionVersion(1));
    let incompatible = schema(&[(F, BOOL)], None);
    let changed = verify_plan(&incompatible).unwrap();
    reject(
        change(&a, &changed, &l, &l),
        IncompatibleTypeWithoutMigration(FIELD),
    );
    reject(
        transform(valid(), &original),
        InvalidMigrationFunction(FIELD),
    );
    let mut impure = plan();
    function(
        &mut impure,
        INT,
        FunctionKind::Handler,
        Operation::IntNegate { value: ValueId(0) },
    );
    reject(transform(valid(), &impure), InvalidMigrationFunction(FIELD));
    for (floor, expected) in [
        (policy(Some("Ada"), false), LoosenedConfidentiality(FIELD)),
        (policy(None, true), LoosenedIntegrity(FIELD)),
    ] {
        let labeled = schema(&[(F, INT)], Some(floor));
        let current = verify_plan(&labeled).unwrap();
        reject(change(&current, &a, &l, &l), expected);
    }
    let (old, new) = (provider(INT), provider(BOOL));
    let (old, new) = (verify_plan(&old).unwrap(), verify_plan(&new).unwrap());
    let bound = [consumer(&old)];
    let mut input = change(&old, &new, &l, &l);
    input.consumers = &bound;
    reject(input, ConsumerContractBroken(OTHER));
    let label = LabelDictionary::new().public();
    let args = Datum::new(
        Value::Record([(F.0, Datum::new(Value::Int(1), label.clone()))].into()),
        label,
    );
    assert_eq!(
        route_pending_event_after_cutover(&old, &new, HANDLER, &args).refusal(),
        Some(Disposition::PlanChanged)
    );
}

#[test]
fn raised_integrity_requires_evidence_on_existing_rows() {
    let (a, b) = (plan(), schema(&[(F, INT)], Some(policy(None, true))));
    let l = lock(LINEAGE);
    let (a, b) = (verify_plan(&a).unwrap(), verify_plan(&b).unwrap());
    assert!(
        matches!(refused(change(&a,&b,&l,&l)),Error::Integrity{target:FIELD,row,policy:P} if row==id(1))
    );
}

fn declare(store: &mut Store, p: PolicyDef) {
    LabelStore::open(store)
        .unwrap()
        .write(store, |tx| tx.record_policy(POLICY, p))
        .unwrap();
}

fn history_store(dir: &Directory) -> (Store, PlanHash) {
    let mut p = schema(&[(F, INT)], Some(policy(None, false)));
    let TypeDef::Row { fields } = &mut p.types[ROW.0 as usize] else {
        unreachable!()
    };
    fields.get_mut(&F).unwrap().optional = true;
    p.relations
        .get_mut(&R)
        .unwrap()
        .fields
        .get_mut(&F)
        .unwrap()
        .ty
        .optional = true;
    let mut store = dir.install(0, &p);
    declare(&mut store, p.policies[&P].clone());
    (store, executable_hash(&p).unwrap())
}

fn input(hash: PlanHash, ingress: u64) -> Input {
    Input {
        actor: OWNER,
        ingress,
        now_ms: 100,
        plan_hash: hash.0,
        author: None,
    }
}
fn location(n: u64, field: Option<FieldId>) -> Location {
    Location {
        relation: KEY,
        id: id(n),
        field: field.map(|f| f.0),
    }
}
fn submit(store: &mut Store, e: QueuedEvent, overlay: EventOverlay) -> EventOutcome {
    let mut overlay = Some(overlay);
    Sequencer::open(store, Default::default())
        .unwrap()
        .submit(
            vec![e],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.take().unwrap()),
            Default::default(),
        )
        .unwrap()
        .outcomes
        .remove(0)
        .1
}

const CLAIM: ConsumedClaim = ConsumedClaim {
    class: 0,
    id: [8; 32],
};
fn grant(i: u8) -> Grant {
    Grant {
        id: [i; 32],
        kind: "send".into(),
        resource: [7; 32],
        grantee: Atom::User("Ada".into()),
        deadline: Some(commonfabric_core_store::TimestampSecs(200)),
    }
}
fn effect() -> OutboxEntry {
    OutboxEntry {
        idempotency_key: [5; 32],
        sink: vec![8; 32],
        payload: vec![4],
        label: 0,
        principal: WRITER.0,
        expires_at_ms: 200,
    }
}

#[test]
fn undo_skips_intervening_edits_joins_confidentiality_and_discards_old_integrity() {
    let dir = Directory::new();
    let (mut store, hash) = history_store(&dir);
    let old = LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User("old".into())]],
                integrity: vec![IntegrityAtom::AuthoredBy {
                    sender: "Ada".into(),
                    message_id: Some("original".into()),
                }],
            })
        })
        .unwrap();
    let mut signed = row(1, 10);
    signed.field_labels.insert(F.0, old);
    signed.labels.integrity = old;
    submit(&mut store, event(hash, 1), writes([signed, row(2, 20)]));
    let mut update = writes([row(1, 11), row(2, 21)]);
    update.outbox.push(effect());
    let mut own = event(hash, 2);
    own.principal = OWNER.0;
    submit(&mut store, own, update);
    submit(&mut store, event(hash, 3), writes([row(2, 22)]));
    declare(&mut store, policy(Some("new"), false));
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| tx.record_consumed_claim(CLAIM))
        .unwrap();
    let report = undo(&mut store, 2, input(hash, 4)).unwrap();
    assert_eq!(report.restored, [location(1, Some(F))]);
    assert_eq!(
        report.skipped,
        [(
            location(2, Some(F)),
            SkipReason::ModifiedSince { by_batch: 3 }
        )]
    );
    drop(store);
    let store = dir.open(0);
    let rows = physical(&store);
    assert_eq!(rows[0].fields, row(1, 10).fields);
    assert_eq!(rows[0].version, 4);
    assert_eq!(rows[1].fields, row(2, 22).fields);
    assert_eq!(batch(&store, 4).events[0].principal, OWNER.0);
    let labels = LabelStore::open(&store).unwrap();
    assert!(labels.is_consumed(&CLAIM));
    let value = labels.class_shape(rows[0].field_labels[&F.0]).unwrap();
    assert_eq!(
        value.confidentiality(),
        &[
            vec![Atom::User("new".into())],
            vec![Atom::User("old".into())]
        ]
    );
    assert!(value.integrity().is_empty());
    assert!(
        labels
            .class_shape(rows[0].labels.integrity)
            .unwrap()
            .integrity()
            .is_empty()
    );
}

#[test]
fn branch_reads_its_snapshot_but_obeys_live_revocation_and_merge_replays_in_order() {
    let dir = Directory::new();
    let (mut store, hash) = history_store(&dir);
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            for i in 2..=4 {
                tx.record_grant(grant(i))?;
            }
            Ok(())
        })
        .unwrap();
    submit(&mut store, event(hash, 1), writes([row(1, 10)]));
    let mut branch = Branch::fork(&mut store, WRITER, 1, 1).unwrap();
    submit(&mut store, event(hash, 2), writes([row(1, 20)]));
    let public = Clearance::new(&make_principal(10, &[]), &[], Default::default());
    assert_eq!(
        branch
            .get(&store, WRITER, &public, KEY, &id(1))
            .unwrap()
            .unwrap()
            .fields,
        row(1, 10).fields
    );
    for i in 2..=4 {
        let mut overlay = writes([row(1, 999), row(99, 99)]);
        if i == 2 {
            overlay.outbox.push(effect());
        }
        branch.record(&mut store, event(hash, i), overlay).unwrap();
    }
    branch
        .tighten(&mut store, OWNER, POLICY, policy(Some("Ada"), false))
        .unwrap();
    assert!(matches!(
        branch.get(&store, WRITER, &public, KEY, &id(1)),
        Err(history::Error::Unauthorized(_))
    ));
    assert_eq!(physical(&store)[0].fields, row(1, 20).fields);
    assert_eq!(
        LabelStore::open(&store).unwrap().policies()[&POLICY],
        policy(None, false)
    );
    let allowed = |s: &Store| {
        branch
            .allows(s, WRITER, |_| Atom::User("Ada".into()), &grant(3), 10, None)
            .unwrap()
    };
    assert!(allowed(&store));
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| tx.record_revocation(grant(3).id))
        .unwrap();
    assert!(!allowed(&store));
    let branch = Branch::open(&store, WRITER, 1).unwrap();
    assert_eq!(branch.effects()[0].payload, effect().payload);
    let denial = EventOutcome::Refused(RefusalReason::class(ReasonClass::Policy));
    let report = merge_branch(&mut store, &branch, input(hash, 3), |s, e| {
        let labels = LabelStore::open(s).unwrap();
        assert_eq!(labels.policies()[&POLICY], policy(Some("Ada"), false));
        let mut replay = event(hash, e.ingress + 2);
        replay.arguments.clone_from(&e.arguments);
        replay.target.clone_from(&e.target);
        replay.principal = e.principal;
        let mut seq = Sequencer::open(s, Default::default())?;
        let report = seq.submit(
            vec![replay],
            &mut |event: &QueuedEvent, view: &mut OverlayView<'_>| {
                let delta =
                    u64::from_le_bytes(event.arguments[0].value.as_slice().try_into().unwrap());
                let mut current = view.get(KEY, &id(1))?.unwrap();
                let Stored::Int(value) = current.fields[&F.0] else {
                    panic!("Expected an integer")
                };
                current
                    .fields
                    .insert(F.0, Stored::Int(value * 10 + delta as i64));
                let mut overlay = writes([current]);
                if labels.grant(&grant(delta as u8).id).is_none() {
                    overlay.commit_decision = denial.clone();
                }
                Ok(overlay)
            },
            Default::default(),
        )?;
        Ok(report.outcomes[0].1.clone())
    })
    .unwrap();
    assert_eq!(report.policy_batch, Some(3));
    assert_eq!(
        report.outcomes,
        [
            (2, EventOutcome::Accepted(vec![])),
            (3, denial.clone()),
            (4, EventOutcome::Accepted(vec![]))
        ]
    );
    drop(store);
    let store = dir.open(0);
    assert_eq!(batch(&store, 5).events[0].outcome, denial);
    assert_eq!(
        batch(&store, 6).events[0].arguments,
        branch.events()[2].arguments
    );
    let rows = physical(&store);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].fields, row(1, 2024).fields);
}

#[test]
fn recovery_respects_expiry_live_authority_and_the_retained_log() {
    let dir = Directory::new();
    let (mut store, hash) = history_store(&dir);
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| tx.record_grant(grant(1)))
        .unwrap();
    let mut expired = row(2, 20);
    expired.expiry = Some(commonfabric_core_store::TimestampSecs(0));
    submit(&mut store, event(hash, 1), writes([row(1, 10), expired]));
    submit(&mut store, event(hash, 2), writes([row(1, 11), row(3, 30)]));
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            tx.record_revocation(grant(1).id)?;
            tx.record_grant(grant(2))
        })
        .unwrap();
    assert!(matches!(
        recover(
            &mut store,
            1,
            Input {
                actor: WRITER,
                ..input(hash, 3)
            }
        ),
        Err(history::Error::Unauthorized(WRITER))
    ));
    let report = recover(&mut store, 1, input(hash, 3)).unwrap();
    assert_eq!((report.batch, report.restored, report.removed), (3, 1, 2));
    assert_eq!(report.expired, [location(2, None)]);
    drop(store);
    let mut store = dir.open(0);
    let rows = physical(&store);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].fields, row(1, 10).fields);
    let labels = LabelStore::open(&store).unwrap();
    assert_eq!(labels.grant(&grant(1).id), None);
    assert_eq!(labels.grant(&grant(2).id), Some(&grant(2)));
    for floor in 1..=2 {
        assert_eq!(log::trim_batch_log(&mut store, 2).unwrap(), floor);
    }
    assert!(matches!(
        recover(&mut store, 1, input(hash, 4)),
        Err(history::Error::OutsideHistory { floor: 2, .. })
    ));
    assert!(matches!(
        undo(&mut store, 1, input(hash, 4)),
        Err(history::Error::OutsideHistory { floor: 2, .. })
    ));
    assert_eq!(head(&store), 3);
}

#[test]
fn one_invalid_field_blocks_every_recovery_write_and_deletion() {
    let dir = Directory::new();
    let (mut store, hash) = history_store(&dir);
    let mut passing = row(1, 10);
    passing.fields.clear();
    submit(&mut store, event(hash, 1), writes([passing, row(2, 20)]));
    let mut overlay = writes([row(2, 99), row(3, 30)]);
    overlay.deletes.push((KEY, id(1)));
    submit(&mut store, event(hash, 2), overlay);
    declare(&mut store, policy(None, true));
    let before = physical(&store);
    let Err(history::Error::RecoveryRefused(report)) = recover(&mut store, 1, input(hash, 3))
    else {
        panic!("Expected a floor refusal")
    };
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].location, location(2, Some(F)));
    assert_eq!(report.failures[0].policy, POLICY);
    drop(store);
    let store = dir.open(0);
    assert_eq!(head(&store), 2);
    assert_eq!(physical(&store), before);
}

// T-LIFE-10. Resolve each child's stored input, including the supplier
// integrity check, on every access. A held link carries no cached row value.
#[test]
fn two_children_share_one_field_across_edits_and_an_upgrade() {
    use commonfabric_core_exec::{Reference, Refusal, instances::field_reference};
    use commonfabric_core_kernel::IntegrityPattern;
    use commonfabric_core_store::instances::{Binding, Link, Source};

    let dir = Directory::new();
    let old = plan();
    let mut new = old.clone();
    new.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 3 },
    });
    let (a, b) = (verify_plan(&old).unwrap(), verify_plan(&new).unwrap());
    let mut store = dir.install(0, &old);
    let provider = instances(&store)[0];
    let children = [51, 52].map(|n| Id::from_bytes(id(n)));
    let input = InputId(9);
    let binding = Binding {
        source: Source::Reference(Link {
            instance: *provider.as_bytes(),
            relation: R.0,
            row: id(1),
            field: F.0,
            label: 0,
            supplier: 0,
            writable: true,
        }),
        fields: Default::default(),
        allow_skip: false,
    };
    store
        .write(|w| {
            for child in children {
                w.create_instance(
                    Instance {
                        id: child,
                        owner: Some(provider),
                        lineage: OTHER,
                        plan: a.hash(),
                    },
                    &[(input, binding.clone())].into(),
                )?;
            }
            Ok(())
        })
        .unwrap();
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| tx.record_grant(grant(1)))
        .unwrap();
    let link = |store: &Store, child| {
        let bindings = store.reader().unwrap().read(|s| s.bindings(child)).unwrap();
        let Source::Reference(link) = &bindings[&input].source else {
            panic!("Expected a field binding")
        };
        link.clone()
    };
    let resolve = |link: &Link, floor: &Clearance| {
        let mut labels = LabelDictionary::new();
        field_reference(
            link,
            provider,
            &[(0, labels.public())].into(),
            Some(floor),
            &mut labels,
        )
    };
    let public = Clearance::new(&make_principal(10, &[]), &[], Default::default());
    let signed = Clearance::new(
        &make_principal(10, &[]),
        &[IntegrityPattern::AuthoredBy {
            sender: Some("Ada".into()),
            message_id: None,
        }],
        Default::default(),
    );
    let access = |space: &mut UpgradeSpace<'_>, link: &Link, edit: Option<(u64, i64)>| {
        let target = resolve(link, &public).unwrap();
        let Value::Reference(Reference::Field {
            row,
            field,
            writable: true,
        }) = &*target.value
        else {
            panic!("Expected a writable field")
        };
        assert_eq!(row.relation, R);
        let mut current = space
            .row(row.relation, *row.id.as_bytes())
            .unwrap()
            .unwrap();
        if let Some((i, value)) = edit {
            current.fields.insert(field.0, Stored::Int(value));
            commit(space, i, current.clone());
        }
        current.fields[&field.0].clone()
    };
    let [first, second] = children.map(|child| link(&store, child));
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    commit(&mut space, 1, row(1, 0));
    access(&mut space, &first, Some((2, 11)));
    assert_eq!(access(&mut space, &second, None), Stored::Int(11));
    access(&mut space, &second, Some((3, 22)));
    assert_eq!(access(&mut space, &first, None), Stored::Int(22));
    let receipt = batch(space.home(), 3);
    let l = lock(LINEAGE);
    finish(&mut space, change(&a, &b, &l, &l), 4).unwrap();
    drop(space);
    drop(store);
    let mut store = dir.open(0);
    assert_eq!(
        LabelStore::open(&store).unwrap().grant(&grant(1).id),
        Some(&grant(1))
    );
    let refreshed = link(&store, children[1]);
    assert_eq!(refreshed, second);
    let mut space = UpgradeSpace::open(&mut store, SPACE, LINEAGE).unwrap();
    assert!(matches!(resolve(&first, &signed), Err(Refusal::Refused)));
    assert_eq!(head(space.home()), 4);
    access(&mut space, &first, Some((5, 33)));
    assert_eq!(access(&mut space, &refreshed, None), Stored::Int(33));
    assert_eq!(batch(space.home(), 3), receipt);
}

#[test]
fn moved_duplicate_attachments_follow_live_permissions_and_deletions() {
    use commonfabric_core_exec::{
        availability::{Reason, Unavailable},
        instances::Shape,
        members::{Collection, Member},
    };
    let dir = Directory::new();
    let (mut store, hash) = history_store(&dir);
    submit(&mut store, event(hash, 1), writes([row(1, 11), row(2, 22)]));
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| tx.record_grant(grant(1)))
        .unwrap();
    let mut files = Collection::new(Shape::default());
    let key = |n| Id::from_bytes(id(n));
    for (occurrence, file) in [(3, 1), (4, 2), (5, 1)] {
        files
            .add(
                key(occurrence),
                Member {
                    instance: key(file),
                    plan: hash,
                },
                &Shape::default(),
            )
            .unwrap();
    }
    let read = |store: &Store, files: &Collection| {
        let labels = LabelDictionary::new();
        let grants = LabelStore::open(store).unwrap();
        files
            .read(&labels, |plan, _, ids| {
                assert_eq!(plan, hash);
                assert_eq!(ids.len(), 2);
                let mut values = BTreeMap::new();
                for &file in ids {
                    if file == key(1) && grants.grant(&grant(1).id).is_none() {
                        values.insert(
                            file,
                            Err(Unavailable {
                                label: labels.public(),
                                reason: Reason::Refused,
                            }),
                        );
                    } else if let Some(r) = store
                        .reader()
                        .unwrap()
                        .read(|s| s.get(KEY, file.as_bytes()))
                        .unwrap()
                    {
                        values.insert(file, Ok(r.fields[&F.0].clone()));
                    }
                }
                Ok(values)
            })
            .into_iter()
            .map(|v| v.map_err(|e| e.reason))
            .collect::<Vec<_>>()
    };
    let a = Ok(Stored::Int(11));
    let b = Ok(Stored::Int(22));
    assert_eq!(read(&store, &files), [a.clone(), b.clone(), a.clone()]);
    files.move_before(key(5), key(4)).unwrap();
    assert_eq!(files.order(), [key(3), key(5), key(4)]);
    assert_eq!(read(&store, &files), [a.clone(), a, b]);
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| tx.record_revocation(grant(1).id))
        .unwrap();
    let mut deletion = writes([]);
    deletion.deletes.push((KEY, id(2)));
    submit(&mut store, event(hash, 2), deletion);
    drop(store);
    assert_eq!(
        read(&dir.open(0), &files),
        [
            Err(Reason::Refused),
            Err(Reason::Refused),
            Err(Reason::Syncing)
        ]
    );
}

// Rebuild the rule and its demand after reopening. The stored pending row
// must suppress the second enqueue even when no in-memory cache survives.
#[test]
fn repeated_demand_after_restart_writes_and_queues_only_once() {
    use commonfabric_core_exec::{
        demand::Consumer,
        outbox::{
            OutboxCheck, SinkSpec,
            derived::{Binding, Demand, DerivedRequests, PayerConfig, Site, embedding_parameters},
        },
    };
    use commonfabric_core_store::{
        events::{AdmissionConfig, EventAdmission},
        outbox::Outbox,
    };
    let dir = Directory::new();
    let source = dir.0.join("main.ts");
    fs::write(
        &source,
        r#"import { embed, pattern, type PerSpace } from "@commonfabric/pattern-language";
    export const Lookup=pattern<{ text: PerSpace<string> },{ pending:boolean }>(state=>({
      pending:embed({sink:"encoder",text:state.text,freshness_interval_ms:1000}).pending
    }));"#,
    )
    .unwrap();
    let output = std::process::Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "run",
            "--quiet",
            "--locked",
            "-p",
            "commonfabric-core-compiler",
            "--",
            "--compile",
        ])
        .arg(source)
        .arg("--out-dir")
        .arg(&dir.0)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let (plan, hash) =
        decode_hashed_executable(&fs::read(dir.0.join("root.plan")).unwrap()).unwrap();
    let site = Site::from_plan(
        &verify_plan(&plan).unwrap(),
        id(5),
        *plan.rules.keys().next().unwrap(),
        "encoder",
    )
    .unwrap();
    let mut store = dir.open(0);
    store.install_plan(&plan).unwrap();
    store
        .set_member(Subject::Principal(WRITER), Some(Role::Owner))
        .unwrap();
    let grant = grant(1);
    let sink_id = grant.resource;
    let binding = Binding {
        sink_id,
        parameters: embedding_parameters([7; 32], 256),
        allow_demand: true,
        payer: Some(PayerConfig::Viewer),
        grant: grant.id,
        expires_at_ms: 150,
        debounce_ms: 0,
        max_requests: 10,
        charge_per_request: 1,
        charge_limit: 10,
        interval_ms: 1000.try_into().unwrap(),
    };
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| tx.record_grant(grant))
        .unwrap();
    drop(store);
    let sink = SinkSpec {
        sink_id,
        ceiling: vec![],
        integrity: vec![],
        response_confidentiality: vec![],
        repeatable: true,
        idempotent: true,
        max_retries: 0,
        max_response_bytes: 1024,
    };
    let check = OutboxCheck {
        sinks: &[(sink_id, sink)].into(),
        subject: |_| "Ada".into(),
    };
    let mut pending = None;
    for i in 1..=2 {
        let mut outbox = Outbox::open(
            EventAdmission::open(dir.open(0), AdmissionConfig::default(), 0, |_| Ok(())).unwrap(),
        )
        .unwrap();
        let mut rule = DerivedRequests::new(site.clone(), binding.clone());
        rule.demand(
            Demand {
                consumer: Consumer::Subscription { session: i, id: 1 },
                row: id(0),
            },
            WRITER,
            0,
            b"unchanged".to_vec(),
            i,
        );
        let mut e = event(hash, i);
        e.target = site.target().encode();
        e.arguments.clear();
        e.admitted_at_ms = i as i64;
        let report = rule.fire(&mut outbox, &check, e).unwrap();
        if i == 1 {
            assert_eq!(report.handler_row_writes, 1);
            assert_eq!(report.outbox.len(), 1);
            pending = Some(report.outbox[0].idempotency_key);
        } else {
            assert_eq!(report.handler_row_writes, 0);
            assert!(report.outbox.is_empty());
        }
        assert_eq!(outbox.ready().unwrap(), [pending.unwrap()]);
    }
}
