//! T-SERVER-18 and T-XSPACE-16/17 on pinned heads and file-backed spaces.

#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_ir::plan::{
    Direction, ExecutablePlan, FieldDef, FieldId, FieldType, Header, IndexDef, LineageId,
    OrderColumn, OrderKey, RelationDef, RelationId, RelationSource, RowKind, Scope, SearchIndexId,
    StorageClass, TypeDef, TypeId, UnavailableReason,
};
use commonfabric_core_server::{
    HostResult,
    directory::{
        catalog::{Catalog, EdgeKind::*},
        catchup::*,
        config::BackgroundCatchup,
        wave::*,
    },
};
use commonfabric_core_store::{
    binding::{self, ParkedRead, Row, Snapshot, Store, Writer},
    events::{Admission, EventTarget, PrincipalId},
    log::EventOutcome,
    schema::{Index, RelationKey, Value as Stored},
    sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent},
    two_commit::Space,
    watermarks::*,
};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    sync::{Barrier, Mutex},
    time::Duration,
};

const KEY: ExportKey = ExportKey {
    instance: [5; 32],
    export: 7,
    params_digest: [9; 32],
};
const C: SpaceId = [1; 32];
const B: SpaceId = [2; 32];
const D: SpaceId = [3; 32];
const A: SpaceId = [4; 32];

fn mount(source: SpaceId) -> Mount {
    Mount {
        source,
        export: KEY,
        link_label: vec![source[0]],
        supplier_integrity: vec![7],
        authority_spaces: BTreeSet::new(),
    }
}
fn head(p: u64) -> Head {
    Head {
        position: p,
        exports: [(KEY, p)].into(),
        ..Default::default()
    }
}

#[test]
fn t_server_18_overlap_restarts_both_parallel_legs_before_one_join() {
    let mut graph = WaveCoordinator::default();
    for (to, slot, from) in [(B, 1, C), (D, 1, C), (A, 1, B), (A, 2, D)] {
        graph.retarget(to, slot, Some(mount(from))).unwrap();
    }
    graph.retain(A, head(0));
    for i in [B, D, C] {
        graph.seed(i, head(0));
    }
    assert_eq!(
        [graph.rank(C), graph.rank(D), graph.rank(B), graph.rank(A)],
        [0, 1, 1, 2]
    );
    let barrier = Barrier::new(2);
    let frames = Mutex::new(vec![]);
    let mut next = Some([(C, head(2))].into());
    graph
        .run(
            [(C, head(1))].into(),
            || next.take().unwrap_or_default(),
            |id, heads, _| {
                if id == A {
                    frames
                        .lock()
                        .unwrap()
                        .push((heads[&B].position, heads[&D].position));
                } else {
                    barrier.wait();
                }
                Ok(head(heads[&C].position))
            },
        )
        .unwrap();
    assert_eq!(frames.into_inner().unwrap(), [(2, 2)]);
    let mut changed = head(2);
    changed.position = 3;
    graph
        .run([(C, changed.clone())].into(), Heads::new, |_, _, _| {
            panic!("unrelated write")
        })
        .unwrap();
    for i in 0..3 {
        match i {
            0 => changed.policy_pos += 1,
            1 => changed.grant_pos += 1,
            _ => changed.role_snapshot = [42; 32],
        }
        let out = graph
            .run([(C, changed.clone())].into(), Heads::new, |id, h, auth| {
                assert_eq!(*auth, BTreeSet::from([C]));
                Ok(h[&id].clone())
            })
            .unwrap();
        assert_eq!(out.keys().copied().collect::<Vec<_>>(), [B, D, A]);
    }
    assert_eq!(graph.release(A), [A, D, B, C]);
}

#[test]
fn t_xspace_16_retargets_release_at_last_handle_and_fail_closed() {
    let mut g = WaveCoordinator::default();
    for i in 1..=16 {
        g.retarget([i; 32], 1, Some(mount([i - 1; 32]))).unwrap();
    }
    assert_eq!(
        g.retarget([17; 32], 1, Some(mount([16; 32]))),
        Err(UnavailableReason::Error)
    );
    assert_eq!(g.input([17; 32], 1), Err(UnavailableReason::Error));
    assert_eq!(
        g.retarget([0; 32], 1, Some(mount([16; 32]))),
        Err(UnavailableReason::Error)
    );
    let mut g = WaveCoordinator::default();
    g.retarget(A, 0, Some(mount(B))).unwrap();
    g.retarget(A, 1, Some(mount(B))).unwrap();
    assert_eq!(g.retarget(A, 0, Some(mount(D))).unwrap(), None);
    assert_eq!(g.retarget(A, 1, Some(mount(D))).unwrap(), Some(B));
    assert_eq!(g.input(A, 1).unwrap(), Some(&mount(D)));
    assert_eq!(
        g.retarget(D, 0, Some(mount(A))),
        Err(UnavailableReason::Error)
    );
    g.retarget(D, 0, Some(mount(C))).unwrap();
    assert_eq!(g.input(D, 0).unwrap(), Some(&mount(C)));
}

#[test]
fn t_server_18_rule_backing_survives_park_and_reciprocal_rules() {
    let root = tempfile::tempdir().unwrap();
    let db = Catalog::open(root.path(), false).unwrap();
    for i in 0..2000 {
        db.replace_edges(id(i), &[(C, DerivedExport)]).unwrap();
    }
    assert!(db.parked_wakes(C).unwrap().is_empty());
    db.replace_dependencies(B, &[], &[(C, KEY)]).unwrap();
    let mut graph = WaveCoordinator::default();
    graph.retarget(A, 0, Some(mount(C))).unwrap();
    let mut metrics = ColdCatchup::default();
    metrics.measure_consumers((C, KEY), &db, &graph).unwrap();
    let m = &metrics.metrics[&(C, KEY)];
    assert_eq!((m.hot, m.parked), (1, 1));
    db.replace_edges(A, &[(B, RuleTrigger), (D, RuleTrigger)])
        .unwrap();
    db.replace_edges(D, &[(A, RuleTrigger)]).unwrap();
    drop(db);
    let db = Catalog::open(root.path(), false).unwrap();
    assert_eq!(db.parked_wakes(C).unwrap(), [B]);
    assert_eq!(db.parked_wakes(B).unwrap(), [A]);
    db.mark_open(A, D).unwrap();
    assert!(db.parked_wakes(B).unwrap().is_empty());
    db.parked(A).unwrap();
    db.replace_edges(A, &[]).unwrap();
    assert!(db.parked_wakes(C).unwrap().is_empty());
}

#[test]
fn t_server_18_idle_sweep_yields_between_bounded_units() {
    assert_eq!(BackgroundCatchup::default(), BackgroundCatchup::MeasureOnly);
    assert!("yes".parse::<BackgroundCatchup>().is_err());
    let mut sweep = IdleSweep::new("measure-only".parse().unwrap(), 2, 10);
    let mut m = ExportMetrics {
        parked: 2,
        wakes: 2,
        ..Default::default()
    };
    sweep.advanced(B, &mut m, 10);
    sweep.turn(|| true, |_, _| panic!("measure only")).unwrap();
    sweep.mode = "budgeted".parse().unwrap();
    sweep.advanced(B, &mut m, 9);
    sweep
        .turn(|| true, |_, _| panic!("below threshold"))
        .unwrap();
    sweep.advanced(B, &mut m, 10);
    sweep.turn(|| false, |_, _| panic!("live rule")).unwrap();
    let live = Cell::new(false);
    sweep
        .turn(
            || !live.get(),
            |hub, deadline| {
                assert_eq!(hub, B);
                assert!(
                    deadline.saturating_duration_since(std::time::Instant::now())
                        <= Duration::from_millis(1)
                );
                live.set(true);
                Ok(false)
            },
        )
        .unwrap();
    assert!(live.get());
    sweep
        .turn(
            || true,
            |_, _| {
                live.set(false);
                Ok(true)
            },
        )
        .unwrap();
    assert!(!live.get());
    sweep.turn(|| true, |_, _| panic!("hub retained")).unwrap();
    assert_eq!(m.changes_per_second(Duration::from_secs(1)), 3.0);
}

#[test]
fn t_xspace_17_floor_is_independent_of_transients_and_user_batches() {
    let w = Watermark {
        source_space: C,
        source_batch: 2,
        next_clock_ms: Some(10),
        ..Default::default()
    };
    let plan = |new: &Watermark, time, bucket, delta| {
        Invalidation::between(Some(&w), new, 3, time, bucket, delta)
    };
    assert_eq!(plan(&w, 9, None, None), Invalidation::default());
    let mut new = w.clone();
    new.export_rev += 1;
    let d = TransientExportDelta::default();
    let gap = plan(&new, 10, None, Some(&d));
    assert!(gap.floor_miss && gap.full && gap.transient);
    assert!(plan(&w, 10, Some(10), None).full);
    assert_eq!(plan(&w, 10, None, None).expiry_from, Some(10));
    new.source_gen += 1;
    assert!(plan(&new, 1, None, None).reset_labels);
    let mut auth = w.clone();
    auth.authority_deps.push((D, 0, 0, 1));
    assert!(plan(&auth, 1, None, None).auth_changed);
}

const REL: RelationKey = RelationKey {
    lineage: LineageId([4; 32]),
    relation: RelationId(1),
};
const GROUP: FieldId = FieldId(7);
const SCORE: FieldId = FieldId(9);
const INDEX: Index = Index::Declared(1);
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
        queries: Default::default(),
        views: Default::default(),
        constants: vec![],
        functions: vec![],
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface: Default::default(),
    }
}
fn admitted(space: &mut Space<'_>, n: u32) -> QueuedEvent {
    let target = EventTarget {
        instance: [3; 32],
        handler: 1,
        owning_row: None,
    };
    let Admission::New(event) = space.admit(PrincipalId(C), target, None, 100).unwrap() else {
        panic!("admission failed")
    };
    event.queue([9; 32], vec![], None, 100, id(n))
}

#[derive(Default)]
struct Engine {
    audit: Option<QueuedEvent>,
    auth: u64,
    refreshed: Vec<(SpaceId, Invalidation, usize)>,
    resets: Vec<SpaceId>,
    values: Rows,
    persisted: Cell<Vec<usize>>,
    evaluated: Option<std::sync::mpsc::Sender<()>>,
}

impl ColdEngine for Engine {
    fn authority(&self, _: Export) -> HostResult<Vec<Authority>> {
        Ok(vec![(C, 0, 0, self.auth)])
    }
    fn next_clock(&self, _: Export) -> HostResult<Option<u64>> {
        Ok(Some(1000))
    }
    fn reset_translations(&mut self, source: SpaceId) {
        self.resets.push(source)
    }
    fn reevaluate(
        &mut self,
        id: SpaceId,
        _: &Snapshot<'_>,
        inputs: &[Refresh],
    ) -> HostResult<BTreeMap<ExportKey, TransientExportDelta>> {
        let u = &inputs[0];
        self.refreshed.push((id, u.invalidation, u.rows.len()));
        self.values = u.rows.clone();
        if let Some(signal) = self.evaluated.take() {
            signal.send(())?;
        }
        if self.values.is_empty() {
            return Ok(BTreeMap::new());
        }
        Ok([(
            KEY,
            TransientExportDelta {
                full: u.invalidation.full,
                rows: self.values.clone(),
            },
        )]
        .into())
    }
    fn owes_skip_audit(&self, space: SpaceId) -> bool {
        space == A && self.audit.is_some()
    }

    fn commit_skip_audit(
        &mut self,
        space: SpaceId,
        writer: &mut commonfabric_core_store::sequencer::Sequencer<'_>,
    ) -> HostResult<()> {
        assert_eq!(space, A);
        let report = writer.submit(
            vec![self.audit.take().unwrap()],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
            },
            BatchOptions {
                coarse_time_ms: 100,
                ..Default::default()
            },
        )?;
        assert_eq!(report.accepted, 1);
        Ok(())
    }

    fn persist(&self, _: SpaceId, w: &Writer<'_>, inputs: &[Refresh]) -> binding::Result<()> {
        let mut sizes = self.persisted.take();
        sizes.push(inputs.iter().map(|i| i.rows.len()).sum());
        self.persisted.set(sizes);
        for (id, r) in &inputs[0].rows {
            if let Some(row) = r {
                w.upsert(REL, row)?;
            } else {
                w.delete(REL, id)?;
            }
        }
        Ok(())
    }
}

#[test]
fn t_xspace_17_once_overlays_fifty_indexed_changes_then_promotes_only_consumers() {
    let dir = tempfile::tempdir().unwrap();
    let mut nodes = vec![];
    for (i, space) in [C, B, A].into_iter().enumerate() {
        let path = dir.path().join(i.to_string());
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&plan()).unwrap();
        store.name_index(REL, INDEX).unwrap();
        let mut inputs = vec![];
        if i > 0 {
            let source = [C, B][i - 1];
            store
                .write(|w| {
                    w.absorb(
                        KEY,
                        &Watermark {
                            source_space: source,
                            authority_deps: vec![(C, 0, 0, 0)],
                            next_clock_ms: Some(1000),
                            ..Default::default()
                        },
                    )
                })
                .unwrap();
            inputs.push(Input {
                source: (source, KEY),
                bucket_ms: None,
                ranges: vec![BoundRange {
                    relation: REL,
                    index: INDEX,
                    visibility: 0,
                    prefix: vec![],
                    lower: vec![],
                    upper: vec![],
                }],
            });
        }
        for start in (0..if i == 0 { 10000 } else { 50 }).step_by(100) {
            store
                .write(|w| {
                    for n in start..start + if i == 0 { 100 } else { 50 } {
                        w.upsert(REL, &row(n, 0))?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        if i == 0 {
            let mut source = Space::open(C, store, 0, |_| Ok(())).unwrap();
            let event = admitted(&mut source, 1);
            source
                .submit(
                    vec![event],
                    &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                        let mut edit = EventOverlay::new(EventOutcome::Accepted(vec![]));
                        for n in 0..50 {
                            let mut r = row(n, 123);
                            if n == 0 {
                                r.expiry = Some(commonfabric_core_store::TimestampSecs(1));
                            }
                            edit.upserts.push((REL, r));
                        }
                        Ok(edit)
                    },
                    BatchOptions {
                        coarse_time_ms: 100,
                        ..Default::default()
                    },
                )
                .unwrap();
            source.park().unwrap();
        } else {
            store.park().unwrap();
            use commonfabric_core_store::park::{ParkSchedule, ParkedSpace, SpaceLifecycle};
            let mut managed = SpaceLifecycle::new(ParkedSpace::new(&path));
            managed.open_writer(0, |_| Ok(())).unwrap();
            managed.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
        }
        nodes.push(Node {
            id: space,
            path,
            inputs,
        });
    }
    let files = || {
        nodes
            .iter()
            .map(|n| std::fs::read(&n.path).unwrap())
            .collect::<Vec<_>>()
    };
    let before = files();
    let mut wave = ColdCatchup::default();
    wave.metrics.entry((B, KEY)).or_default().parked = 2;
    let mut engine = Engine::default();
    let work = wave.run(&nodes, Demand::Once, 100, &mut engine).unwrap();
    assert!(
        work.values()
            .all(|w| w.syncs == 0 && w.bytes_written == 0 && w.rows_written == 0)
    );
    assert_eq!(before, files());
    assert_eq!(engine.refreshed.len(), 2);
    assert_eq!(engine.refreshed[0].1.changes_after, Some(0));
    assert!(engine.refreshed[1].1.transient);
    assert_eq!(engine.values.len(), 50);
    assert!(
        engine
            .values
            .values()
            .all(|r| r.as_ref().unwrap().fields[&9] == Stored::Int(123))
    );
    assert_eq!(wave.depths[1], 1);
    assert!(wave.metrics[&(B, KEY)].hub_time > Duration::ZERO);
    assert_eq!(wave.metrics[&(C, KEY)].span, 1);
    let work = wave
        .run(&nodes, Demand::Sustained, 100, &mut engine)
        .unwrap();
    assert_eq!(work[&C].syncs, 0);
    for n in &nodes[1..] {
        assert_eq!(work[&n.id].syncs, 1);
        let read = ParkedRead::open(&n.path).unwrap();
        assert_eq!(
            read.snapshot().get(REL, &id(49)).unwrap().unwrap().fields[&9],
            Stored::Int(123)
        );
    }
    engine.refreshed.clear();
    let work = wave.run(&nodes, Demand::Once, 100, &mut engine).unwrap();
    assert!(engine.refreshed.is_empty());
    assert_eq!(work[&C].rows_decoded, 0);
    engine.auth = 1;
    wave.run(&nodes, Demand::Once, 100, &mut engine).unwrap();
    assert_eq!(engine.refreshed.len(), 2);
    assert!(
        engine
            .refreshed
            .iter()
            .all(|(_, p, n)| p.auth_changed && *n == 0)
    );
    wave.run(&nodes, Demand::Once, 1000, &mut engine).unwrap();
    assert_eq!(engine.values[&id(0)], None);
    let mut source = Space::open(C, Store::open(&nodes[0].path).unwrap(), 1, |_| Ok(())).unwrap();
    for n in 2..=3 {
        let event = admitted(&mut source, n);
        source
            .submit(
                vec![event],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    let mut edit = EventOverlay::new(EventOutcome::Accepted(vec![]));
                    edit.upserts.push((REL, row(n, 456)));
                    Ok(edit)
                },
                BatchOptions {
                    coarse_time_ms: 100,
                    ..Default::default()
                },
            )
            .unwrap();
    }
    source.park().unwrap();
    engine.refreshed.clear();
    wave.run(&nodes, Demand::Once, 1000, &mut engine).unwrap();
    let dual = engine.refreshed[0].1;
    assert_eq!(
        (dual.changes_after, dual.expiry_from),
        (Some(1), Some(1000))
    );
    let mut store = Store::open(&nodes[0].path).unwrap();
    for _ in 0..2 {
        commonfabric_core_store::log::trim_batch_log(&mut store, 3).unwrap();
    }
    store.park().unwrap();
    engine.refreshed.clear();
    wave.run(&nodes, Demand::Once, 100, &mut engine).unwrap();
    assert!(engine.refreshed[0].1.floor_miss);
    assert_eq!(wave.metrics[&(C, KEY)].misses, 1);
    assert_eq!(
        engine.values[&id(3)].as_ref().unwrap().fields[&9],
        Stored::Int(456)
    );
    let mut store = Store::open(&nodes[0].path).unwrap();
    store.write(|w| w.fork_generation(4)).unwrap();
    store.park().unwrap();
    wave.run(&nodes, Demand::Once, 100, &mut engine).unwrap();
    assert_eq!(engine.resets, [C]);
    assert!(engine.refreshed.last().unwrap().1.full);
}

#[test]
fn t_xspace_17_skip_audit_promotes_only_the_space_that_owes_the_event() {
    let dir = tempfile::tempdir().unwrap();
    let mut nodes = vec![];
    let mut engine = Engine::default();
    for id in [C, B, A] {
        let path = dir.path().join(id[0].to_string());
        let mut space = Space::open(id, Store::open(&path).unwrap(), 0, |_| Ok(())).unwrap();
        if id == A {
            engine.audit = Some(admitted(&mut space, 1));
        }
        space.park().unwrap();
        nodes.push(Node {
            id,
            path,
            inputs: vec![],
        });
    }
    let work = ColdCatchup::default()
        .run(&nodes, Demand::Once, 100, &mut engine)
        .unwrap();
    for n in nodes {
        assert_eq!(work[&n.id].syncs > 0, n.id == A);
        assert_eq!(
            ParkedRead::open(n.path).unwrap().head().batch,
            u64::from(n.id == A)
        );
    }
}

#[test]
fn overlapping_local_commit_recomputes_branch_before_join() {
    let mut graph = WaveCoordinator::default();
    for (to, slot, from) in [(B, 1, C), (D, 1, C), (A, 1, B), (A, 2, D)] {
        graph.retarget(to, slot, Some(mount(from))).unwrap();
    }
    for id in [A, B, C, D] {
        graph.seed(id, head(0));
    }
    let mut arrivals = [Heads::from([(C, head(2))]), Heads::from([(B, head(1))])].into_iter();
    let frames = Mutex::new(vec![]);
    let result = graph
        .run(
            [(C, head(1))].into(),
            || arrivals.next().unwrap_or_default(),
            |id, cut, _| {
                if id == A {
                    frames
                        .lock()
                        .unwrap()
                        .push((cut[&B].position, cut[&D].position));
                }
                Ok(head(cut[&C].position))
            },
        )
        .unwrap();
    assert_eq!(frames.into_inner().unwrap(), [(2, 2)]);
    assert_eq!(result[&B].position, 2);
}

#[test]
fn cold_seek_reads_only_the_bound_group() {
    cold_seek(true);
}

#[test]
fn a_cold_seek_without_index_history_refreshes_the_bound_group() {
    cold_seek(false);
}

fn cold_seek(named: bool) {
    let root = tempfile::tempdir().unwrap();
    let mut nodes = vec![];
    for space in [C, B] {
        let path = root.path().join(space[0].to_string());
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&plan()).unwrap();
        if named {
            store.name_index(REL, INDEX).unwrap();
        }
        let mut inputs = vec![];
        if space == C {
            let mut source = Space::open(C, store, 0, |_| Ok(())).unwrap();
            let event = admitted(&mut source, 1);
            source
                .submit(
                    vec![event],
                    &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                        let mut edit = EventOverlay::new(EventOutcome::Accepted(vec![]));
                        for n in 0..1024 {
                            edit.upserts.push((REL, row(n, 123)));
                        }
                        Ok(edit)
                    },
                    BatchOptions {
                        coarse_time_ms: 100,
                        ..Default::default()
                    },
                )
                .unwrap();
            source.park().unwrap();
        } else {
            store
                .write(|w| {
                    w.absorb(
                        KEY,
                        &Watermark {
                            source_space: C,
                            ..Default::default()
                        },
                    )
                })
                .unwrap();
            store.park().unwrap();
            inputs.push(Input {
                source: (C, KEY),
                bucket_ms: None,
                ranges: vec![BoundRange {
                    relation: REL,
                    index: INDEX,
                    visibility: 0,
                    prefix: vec![Some(Stored::Int(23))],
                    lower: vec![],
                    upper: vec![],
                }],
            });
        }
        nodes.push(Node {
            id: space,
            path,
            inputs,
        });
    }
    let mut engine = Engine::default();
    let work = ColdCatchup::default()
        .run(&nodes, Demand::Once, 100, &mut engine)
        .unwrap();
    assert_eq!(engine.refreshed[0].1.full, !named);
    assert_eq!(work[&C].rows_decoded, 2);
    assert!(work[&C].rows_read < 100);
    assert_eq!(
        engine.values.keys().copied().collect::<Vec<_>>(),
        [id(46), id(47)]
    );
    nodes[1].inputs[0].ranges[0].prefix.clear();
    let mut cold = ColdCatchup::default();
    let mut sweep = IdleSweep::new(BackgroundCatchup::Budgeted, 0, 0);
    sweep.advanced(
        B,
        &mut ExportMetrics {
            parked: 2,
            ..Default::default()
        },
        1,
    );
    std::thread::scope(|scope| {
        let mut job = cold.background(scope, &nodes, 100, &mut engine).unwrap();
        let mut chunks = 0;
        let mut complete = false;
        let idle = Cell::new(true);
        for _ in 0..4096 {
            sweep
                .turn(
                    || idle.get(),
                    |hub, deadline| {
                        assert_eq!(hub, B);
                        chunks += 1;
                        complete = job.resume(deadline, || idle.get())?.is_some();
                        idle.set(false);
                        Ok(complete)
                    },
                )
                .unwrap();
            if complete {
                break;
            }
            sweep
                .turn(|| false, |_, _| panic!("live rule has priority"))
                .unwrap();
            if chunks == 10 {
                // A live reader can finish while this job holds its source
                // cut. The incomplete hub still exposes the previous watermark.
                let mut foreground = Engine::default();
                ColdCatchup::default()
                    .run(&nodes, Demand::Once, 100, &mut foreground)
                    .unwrap();
                assert_eq!(foreground.values.len(), 1024);
                let hub = ParkedRead::open(&nodes[1].path).unwrap();
                assert_eq!(
                    hub.snapshot()
                        .watermark(C, KEY)
                        .unwrap()
                        .unwrap()
                        .source_space_pos,
                    0
                );
            }
            idle.set(true);
        }
        assert!(complete && chunks > 10);
    });
    assert_eq!(engine.values.len(), 1024);
    let hub = ParkedRead::open(&nodes[1].path).unwrap();
    assert_eq!(
        hub.snapshot()
            .watermark(C, KEY)
            .unwrap()
            .unwrap()
            .source_space_pos,
        1
    );
    assert!(hub.snapshot().get(REL, &id(1023)).unwrap().is_some());
}

#[test]
fn advances_while_a_hub_is_paused_schedule_one_fresh_snapshot() {
    let mut sweep = IdleSweep::new(BackgroundCatchup::Budgeted, 0, 0);
    let mut metrics = ExportMetrics {
        parked: 2,
        ..Default::default()
    };
    sweep.advanced(B, &mut metrics, 1);
    let idle = Cell::new(true);
    sweep
        .turn(
            || idle.get(),
            |_, _| {
                idle.set(false);
                Ok(false)
            },
        )
        .unwrap();
    for _ in 0..3 {
        sweep.advanced(B, &mut metrics, 2);
    }
    let mut runs = 0;
    for _ in 0..2 {
        idle.set(true);
        sweep
            .turn(
                || idle.get(),
                |hub, _| {
                    assert_eq!(hub, B);
                    idle.set(false);
                    runs += 1;
                    Ok(true)
                },
            )
            .unwrap();
    }
    sweep
        .turn(|| true, |_, _| panic!("duplicate rerun"))
        .unwrap();
    assert_eq!(runs, 2);
}

#[test]
fn live_writer_commits_before_background_rows_and_watermark_publish_together() {
    let root = tempfile::tempdir().unwrap();
    let mut nodes = vec![];
    for space in [C, B] {
        let path = root.path().join(space[0].to_string());
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&plan()).unwrap();
        let mut inputs = vec![];
        if space == C {
            store
                .write(|w| {
                    for n in 0..35 {
                        w.upsert(REL, &row(n, 123))?;
                    }
                    Ok(())
                })
                .unwrap();
        } else {
            inputs.push(Input {
                source: (C, KEY),
                bucket_ms: None,
                ranges: vec![BoundRange {
                    relation: REL,
                    index: INDEX,
                    visibility: 0,
                    prefix: vec![],
                    lower: vec![],
                    upper: vec![],
                }],
            });
        }
        store.park().unwrap();
        nodes.push(Node {
            id: space,
            path,
            inputs,
        });
    }

    let (signal, evaluated) = std::sync::mpsc::channel();
    let mut engine = Engine {
        evaluated: Some(signal),
        ..Default::default()
    };
    let mut cold = ColdCatchup::default();
    let path = &nodes[1].path;
    std::thread::scope(|scope| {
        let mut job = cold.background(scope, &nodes, 100, &mut engine).unwrap();
        let mut wrote = false;
        while job
            .resume(std::time::Instant::now() + IDLE_BUDGET, || true)
            .unwrap()
            .is_none()
        {
            if job.running() || wrote || evaluated.try_recv().is_err() {
                continue;
            }
            let hub = ParkedRead::open(path).unwrap();
            assert!(hub.snapshot().get(REL, &id(0)).unwrap().is_none());
            assert!(hub.snapshot().get(REL, &id(16)).unwrap().is_none());
            assert!(hub.snapshot().watermark(C, KEY).unwrap().is_none());
            drop(hub);
            let store = Store::open(path).unwrap();
            let mut live = Space::open(B, store, 0, |_| Ok(())).unwrap();
            let event = admitted(&mut live, 1);
            live.submit(
                vec![event],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    let mut edit = EventOverlay::new(EventOutcome::Accepted(vec![]));
                    edit.upserts.push((REL, row(99, 456)));
                    Ok(edit)
                },
                BatchOptions {
                    coarse_time_ms: 100,
                    ..Default::default()
                },
            )
            .unwrap();
            live.park().unwrap();
            wrote = true;
        }
        assert!(wrote);
    });
    assert_eq!(engine.refreshed.len(), 2);
    assert_eq!(engine.persisted.into_inner(), [16, 16, 3]);
    let hub = ParkedRead::open(path).unwrap();
    assert!(hub.snapshot().watermark(C, KEY).unwrap().is_some());
    assert!(hub.snapshot().get(REL, &id(0)).unwrap().is_some());
    assert!(hub.snapshot().get(REL, &id(16)).unwrap().is_some());
    assert!(hub.snapshot().get(REL, &id(34)).unwrap().is_some());
    assert!(hub.snapshot().get(REL, &id(99)).unwrap().is_some());
}
