#![forbid(unsafe_code)]

use std::{collections::BTreeMap, sync::Arc};

use commonfabric_core_ir::plan::{LineageId, RelationId};
use commonfabric_core_store::{
    image::{
        DeltaBatch, Error, FieldKind, MemoryImage, OrderColumn, OrderKey, Positions,
        ReferenceLabels, RelationColumnSpec, Root, Row, RowChange, Slot, Window,
    },
    schema::{Index, RelationKey, Value, key::Kind},
};

const RELATION: RelationKey = RelationKey {
    lineage: LineageId([6; 32]),
    relation: RelationId(1),
};
const TARGET: RelationKey = RelationKey {
    relation: RelationId(2),
    ..RELATION
};
const SCORE: u32 = 7;
const REF: u32 = 27;
const CLASS: u32 = 3;
const ORDERED: Index = Index::Declared(1);

fn id(number: u32) -> [u8; 32] {
    let mut bytes = [0; 32];
    bytes[28..].copy_from_slice(&number.to_be_bytes());
    bytes
}

fn score_row(number: u32, score: i64) -> Row {
    Row {
        id: id(number),
        fields: BTreeMap::from([(SCORE, Value::Int(score))]),
        ..Row::default()
    }
}

fn score_spec() -> RelationColumnSpec {
    RelationColumnSpec {
        fields: BTreeMap::from([(SCORE, FieldKind::Value(Kind::Int))]),
        ..RelationColumnSpec::default()
    }
}

fn positions(batch: u64) -> Positions {
    Positions {
        generation: 4,
        batch,
        space_position: batch,
        partitions: BTreeMap::new(),
    }
}

fn batch(batch: u64, changes: impl IntoIterator<Item = RowChange>) -> DeltaBatch {
    DeltaBatch {
        positions: positions(batch),
        changes: changes.into_iter().collect(),
    }
}

fn upsert(relation: RelationKey, row: Row) -> RowChange {
    RowChange::Upsert {
        relation,
        row: Box::new(row),
    }
}

fn delete(relation: RelationKey, number: u32) -> RowChange {
    RowChange::Delete {
        relation,
        id: id(number),
    }
}

fn install(
    image: &mut MemoryImage,
    key: RelationKey,
    spec: &RelationColumnSpec,
    rows: impl IntoIterator<Item = Row>,
) {
    let loaded = image.accounting().build_relation(key, spec, rows).unwrap();
    let positions = image.reader().durable().positions().clone();
    image.install_relation(loaded, &positions, &[]).unwrap();
}

fn commit(image: &mut MemoryImage, batch: DeltaBatch) {
    image.sequence(batch).unwrap();
    image.publish_durable();
}

fn row(root: &Root, relation: RelationKey, number: u32) -> Option<Row> {
    let loaded = root.relation(relation)?;
    loaded.row(loaded.slot(&id(number))?)
}

#[test]
fn store_34_shares_seven_of_eight_chunks_after_one_row_update() {
    let mut image = MemoryImage::new(positions(0));
    install(
        &mut image,
        RELATION,
        &score_spec(),
        (0..2_000).map(|n| score_row(n, i64::from(n))),
    );
    let reader = image.reader();
    let old = reader.durable();
    commit(&mut image, batch(1, [upsert(RELATION, score_row(300, -5))]));
    let new = reader.durable();

    let old_relation = old.relation(RELATION).unwrap();
    let new_relation = new.relation(RELATION).unwrap();
    for chunk in 0..8 {
        assert_eq!(
            Arc::ptr_eq(
                old_relation
                    .fixed_chunk_for_testing_only(SCORE, chunk)
                    .unwrap(),
                new_relation
                    .fixed_chunk_for_testing_only(SCORE, chunk)
                    .unwrap(),
            ),
            chunk != 1,
            "chunk {chunk}",
        );
    }
    assert!(
        new_relation
            .fixed_chunk_for_testing_only(SCORE, 8)
            .is_none()
    );
    assert_eq!(row(&old, RELATION, 300), Some(score_row(300, 300)));
    assert_eq!(row(&new, RELATION, 300), Some(score_row(300, -5)));
}

#[test]
fn store_34_one_insert_has_bounded_copy_cost_at_one_hundred_and_one_hundred_thousand_rows() {
    fn copy_bytes(count: u32) -> usize {
        let mut image = MemoryImage::new(positions(0));
        install(
            &mut image,
            RELATION,
            &score_spec(),
            (0..count).map(|n| score_row(n, i64::from(n))),
        );
        let old = image.reader().durable();
        let baseline = image.total_bytes();
        commit(
            &mut image,
            batch(1, [upsert(RELATION, score_row(count, 9))]),
        );
        let additional = image.total_bytes() - baseline;
        assert_eq!(row(&old, RELATION, count), None);
        assert!(row(&image.reader().durable(), RELATION, count).is_some());
        additional
    }

    let small = copy_bytes(100);
    let large = copy_bytes(100_000);
    assert!(
        large <= small + 8_192,
        "1-row insert retained {small} and {large} extra bytes"
    );
}

#[test]
fn store_37_deletion_preserves_the_historical_row_and_never_reuses_its_slot() {
    let mut image = MemoryImage::new(positions(0));
    install(&mut image, RELATION, &score_spec(), [score_row(7, 7)]);
    let reader = image.reader();
    let old = reader.durable();
    let dead = old.relation(RELATION).unwrap().slot(&id(7)).unwrap();

    commit(&mut image, batch(1, [delete(RELATION, 7)]));
    let deleted = reader.durable();
    commit(
        &mut image,
        batch(
            2,
            [
                upsert(RELATION, score_row(8, 8)),
                upsert(RELATION, score_row(7, 9)),
            ],
        ),
    );

    let new = reader.durable();
    let loaded = new.relation(RELATION).unwrap();
    assert_eq!(loaded.slot(&id(8)), Some(Slot(dead.0 + 1)));
    assert_eq!(loaded.slot(&id(7)), Some(Slot(dead.0 + 2)));
    assert_eq!(loaded.row(dead), None);
    assert_eq!(deleted.relation(RELATION).unwrap().slot(&id(7)), None);
    assert_eq!(
        old.relation(RELATION).unwrap().row(dead),
        Some(score_row(7, 7))
    );
}

#[test]
fn store_36_resolves_reference_slots_on_load_delete_reinsert_and_eviction() {
    let mut image = MemoryImage::new(positions(0));
    let source_spec = RelationColumnSpec {
        fields: BTreeMap::from([(REF, FieldKind::Ref(TARGET))]),
        ..RelationColumnSpec::default()
    };
    let labels = ReferenceLabels {
        link: 3,
        supplier: 8,
        requirement: 13,
    };
    let source = Row {
        id: id(11),
        fields: BTreeMap::from([(REF, Value::Ref(id(97)))]),
        field_labels: BTreeMap::from([(REF, 3)]),
        reference_labels: BTreeMap::from([(REF, labels)]),
        ..Row::default()
    };
    install(&mut image, RELATION, &source_spec, [source.clone()]);
    let reader = image.reader();
    let unloaded = reader.durable();
    let slot = unloaded
        .relation(RELATION)
        .unwrap()
        .slot(&source.id)
        .unwrap();
    assert_eq!(unloaded.follow_ref(RELATION, slot, REF), None);

    install(&mut image, TARGET, &score_spec(), [score_row(97, 4)]);
    let old = reader.durable();
    let first = old.relation(TARGET).unwrap().slot(&id(97)).unwrap();
    assert_eq!(
        old.relation(RELATION).unwrap().cached_ref_slot(slot, REF),
        Some(first)
    );
    assert_eq!(old.follow_ref(RELATION, slot, REF), Some((TARGET, first)));
    assert_eq!(
        old.relation(TARGET).unwrap().row(first),
        Some(score_row(97, 4))
    );
    assert_eq!(
        old.relation(RELATION).unwrap().reference_labels(slot, REF),
        Some(labels)
    );
    assert_eq!(
        old.relation(RELATION).unwrap().field_label(slot, REF),
        Some(3)
    );

    commit(&mut image, batch(1, [delete(TARGET, 97)]));
    let deleted = reader.durable();
    assert_eq!(
        deleted
            .relation(RELATION)
            .unwrap()
            .cached_ref_slot(slot, REF),
        None
    );
    assert_eq!(deleted.follow_ref(RELATION, slot, REF), None);
    assert_eq!(old.follow_ref(RELATION, slot, REF), Some((TARGET, first)));

    commit(&mut image, batch(2, [upsert(TARGET, score_row(97, 8))]));
    let new = reader.durable();
    let second = new.relation(TARGET).unwrap().slot(&id(97)).unwrap();
    assert_ne!(first, second);
    assert_eq!(new.follow_ref(RELATION, slot, REF), Some((TARGET, second)));

    image.advance_tick(5);
    assert_eq!(
        new.relation(RELATION).unwrap().cached_ref_slot(slot, REF),
        Some(second)
    );
    assert_eq!(image.drop_unused_relations(5, 5).unwrap(), [TARGET]);
    let evicted = reader.durable();
    assert_eq!(
        evicted
            .relation(RELATION)
            .unwrap()
            .cached_ref_slot(slot, REF),
        None
    );
    assert_eq!(evicted.follow_ref(RELATION, slot, REF), None);
    assert_eq!(new.follow_ref(RELATION, slot, REF), Some((TARGET, second)));

    // The target can reuse slot numbers after reload. Its new slot zero is
    // deliberately a different row.
    install(
        &mut image,
        TARGET,
        &score_spec(),
        [score_row(98, 1), score_row(97, 2)],
    );
    let reloaded = reader.durable();
    assert_eq!(
        reloaded.follow_ref(RELATION, slot, REF),
        Some((TARGET, Slot(1)))
    );

    let mut moved = source;
    moved.fields.insert(REF, Value::Ref(id(98)));
    commit(
        &mut image,
        batch(3, [upsert(RELATION, moved), delete(TARGET, 97)]),
    );
    assert_eq!(
        reader.durable().follow_ref(RELATION, slot, REF),
        Some((TARGET, Slot(0)))
    );
    assert_eq!(
        reloaded.follow_ref(RELATION, slot, REF),
        Some((TARGET, Slot(1)))
    );
}

#[test]
fn store_39_builds_index_on_first_window_and_updates_only_affected_paths() {
    fn ordered_row(number: u32, score: Option<i64>, class: u32) -> Row {
        let mut row = Row {
            id: id(number),
            visibility: BTreeMap::from([(ORDERED, class)]),
            ..Row::default()
        };
        if let Some(score) = score {
            row.fields.insert(SCORE, Value::Int(score));
        }
        row
    }
    fn window(root: &Root, reverse: bool, prefix: &[Option<Value>], limit: u32) -> Vec<[u8; 32]> {
        let relation = root.relation(RELATION).unwrap();
        relation
            .window(Window {
                index: ORDERED,
                class: CLASS,
                prefix,
                reverse,
                limit,
            })
            .unwrap()
            .into_iter()
            .map(|slot| relation.row(slot).unwrap().id)
            .collect()
    }

    let mut spec = score_spec();
    spec.indexes.insert(
        ORDERED,
        vec![OrderKey {
            column: OrderColumn::Field(SCORE),
            descending: true,
        }],
    );
    let mut image = MemoryImage::new(positions(0));
    install(
        &mut image,
        RELATION,
        &spec,
        [
            ordered_row(1, Some(2), CLASS),
            ordered_row(2, Some(2), CLASS),
            ordered_row(3, None, CLASS),
            ordered_row(4, Some(9), CLASS + 1),
        ]
        .into_iter()
        .chain((5..2_005).map(|n| ordered_row(n, Some(-i64::from(n)), CLASS + 1))),
    );
    let reader = image.reader();
    let old = reader.durable();
    let loaded = old.relation(RELATION).unwrap();
    assert!(loaded.ordered_index(ORDERED).is_none());
    assert_eq!(window(&old, false, &[], 10), [id(1), id(2), id(3)]);
    assert_eq!(window(&old, true, &[None], 10), [id(3)]);
    assert!(loaded.ordered_index(ORDERED).is_some());
    let before = image.total_bytes();
    assert_eq!(image.relation_bytes(RELATION), before);

    commit(
        &mut image,
        batch(
            1,
            [
                upsert(RELATION, ordered_row(2, Some(7), CLASS)),
                upsert(RELATION, ordered_row(3, None, CLASS + 1)),
                delete(RELATION, 1),
                upsert(RELATION, ordered_row(0, Some(6), CLASS)),
                upsert(RELATION, ordered_row(2_005, None, CLASS)),
            ],
        ),
    );
    let new = reader.durable();
    assert!(
        new.relation(RELATION)
            .unwrap()
            .ordered_index(ORDERED)
            .is_some()
    );
    assert_eq!(window(&new, false, &[], 2), [id(2), id(0)]);
    assert_eq!(window(&new, true, &[], 10), [id(0), id(2), id(2_005)]);
    assert_eq!(window(&new, false, &[Some(Value::Int(7))], 10), [id(2)]);
    assert_eq!(window(&old, false, &[], 10), [id(1), id(2), id(3)]);
    assert!(
        image.total_bytes() - before < 64 * 1024,
        "an edit must share the large class's index"
    );
}

#[test]
fn store_46_and_47_stage_abort_and_retain_exact_positions() {
    let mut initial = positions(0);
    initial.partitions.insert(12, 14);
    let mut image = MemoryImage::new(initial.clone());
    install(&mut image, RELATION, &score_spec(), [score_row(0, 7)]);
    let reader = image.reader();

    let mut update = batch(
        1,
        [
            upsert(RELATION, score_row(0, 8)),
            upsert(RELATION, score_row(2, 10)),
        ],
    );
    update.positions.partitions.insert(12, 15);
    let staged_positions = update.positions.clone();
    let initial_guard = reader.pin_durable();
    image.sequence(update.clone()).unwrap();
    assert_eq!(row(image.sequenced(), RELATION, 0), Some(score_row(0, 8)));
    let aborted_slot = image
        .sequenced()
        .relation(RELATION)
        .unwrap()
        .slot(&id(2))
        .unwrap();
    assert_eq!(reader.durable().positions(), &initial);
    assert!(reader.retain_for_snapshot(&staged_positions).is_none());
    assert!(image.sequence(update.clone()).is_err());
    image.abort_sequenced();
    assert_eq!(image.sequenced().positions(), &initial);
    assert_eq!(row(image.sequenced(), RELATION, 0), Some(score_row(0, 7)));

    let mut invalid = update.clone();
    invalid.changes.push(upsert(
        RELATION,
        Row {
            id: id(1),
            fields: BTreeMap::from([(SCORE, Value::Bool(true))]),
            ..Row::default()
        },
    ));
    let size = image.total_bytes();
    assert_eq!(image.sequence(invalid), Err(Error::InvalidValue));
    assert_eq!(image.total_bytes(), size);
    assert_eq!(image.sequenced().positions(), &initial);
    let mut earlier_generation = update.clone();
    earlier_generation.positions.generation -= 1;
    assert!(image.sequence(earlier_generation).is_err());

    let admission = reader.admit_snapshot();
    commit(&mut image, update);
    let mut next = batch(2, []);
    next.positions.partitions.insert(12, 15);
    commit(&mut image, next);
    let previous = admission.retain_for_snapshot(&staged_positions).unwrap();
    drop(admission);
    assert_eq!(previous.positions(), &staged_positions);
    assert!(previous.relation(RELATION).unwrap().slot(&id(2)).unwrap() > aborted_slot);
    assert_eq!(row(&previous, RELATION, 0), Some(score_row(0, 8)));
    let second_guard = reader.retain_for_snapshot(&initial).unwrap();
    assert_eq!(row(&initial_guard, RELATION, 0), Some(score_row(0, 7)));
    drop(initial_guard);
    let mut wrong = initial.clone();
    wrong.partitions.insert(12, 99);
    assert!(reader.retain_for_snapshot(&wrong).is_none());
    wrong = initial.clone();
    wrong.generation -= 1;
    assert!(reader.retain_for_snapshot(&wrong).is_none());
    reader.release_snapshot(second_guard);
    assert!(reader.retain_for_snapshot(&initial).is_none());
    drop(previous);
    assert!(reader.retain_for_snapshot(&staged_positions).is_none());
}

#[test]
fn t_store_18_accounts_for_buffers_until_the_last_root_drops() {
    let mut image = MemoryImage::new(positions(0));
    let arena = image.accounting();
    let baseline = arena.total_bytes();
    let spec = RelationColumnSpec {
        fields: BTreeMap::from([(SCORE, FieldKind::Value(Kind::Bytes))]),
        ..RelationColumnSpec::default()
    };
    install(
        &mut image,
        RELATION,
        &spec,
        (0..2_000).map(|number| Row {
            id: id(number),
            fields: BTreeMap::from([(SCORE, Value::Bytes(vec![42; 1_024]))]),
            ..Row::default()
        }),
    );
    let reader = image.reader();
    let old = reader.durable();
    let loaded_bytes = arena.total_bytes();
    assert!(loaded_bytes >= 2_000 * 1_024);
    assert_eq!(loaded_bytes, image.relation_bytes(RELATION));

    let loaded = old.relation(RELATION).unwrap();
    image.advance_tick(3);
    assert!(loaded.field(Slot(0), SCORE).is_some());
    assert!(image.drop_unused_relations(7, 5).unwrap().is_empty());
    assert_eq!(image.drop_unused_relations(8, 5).unwrap(), [RELATION]);
    assert!(reader.durable().relation(RELATION).is_none());
    assert_eq!(image.relation_bytes(RELATION), 0);
    assert_eq!(arena.total_bytes(), loaded_bytes);

    drop(old);
    assert_eq!(arena.total_bytes(), baseline);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn t_store_10_concurrent_readers_see_only_complete_durable_batches() {
    use std::{
        sync::{
            Barrier,
            atomic::{AtomicBool, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    const BATCHES: u64 = 500;
    struct Finish<'a>(&'a AtomicBool);

    impl Drop for Finish<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    fn update(n: u64) -> DeltaBatch {
        let make_row = |id| {
            let mut row = score_row(id, n as i64);
            row.version = n as i64;
            row
        };
        batch(
            n,
            [upsert(RELATION, make_row(1)), upsert(TARGET, make_row(2))],
        )
    }

    fn observe(root: &Root) -> u64 {
        let batch = root.positions().batch;
        assert_eq!(root.positions().space_position, batch);
        for (relation, number) in [(RELATION, 1), (TARGET, 2)] {
            let relation = root.relation(relation).unwrap();
            let slot = relation.slot(&id(number)).unwrap();
            assert_eq!(relation.field(slot, SCORE), Some(Value::Int(batch as i64)));
            assert_eq!(relation.row(slot).unwrap().version, batch as i64);
        }
        batch
    }

    fn run(readers: usize) -> Duration {
        let mut image = MemoryImage::new(positions(0));
        install(&mut image, RELATION, &score_spec(), [score_row(1, 0)]);
        install(&mut image, TARGET, &score_spec(), [score_row(2, 0)]);
        let reader = image.reader();
        image.sequence(update(1)).unwrap();
        let ready = Barrier::new(readers + 1);
        let done = AtomicBool::new(false);
        let mut elapsed = Vec::with_capacity(BATCHES as usize - 1);
        thread::scope(|scope| {
            for _ in 0..readers {
                let reader = reader.clone();
                let ready = &ready;
                let done = &done;
                scope.spawn(move || {
                    let held = reader.durable();
                    ready.wait();
                    assert_eq!(observe(&held), 0);
                    let mut last = 0;
                    while !done.load(Ordering::Acquire) {
                        let position = observe(&reader.durable());
                        assert!(position >= last);
                        last = position;
                        thread::yield_now();
                    }
                    assert_eq!(observe(&reader.durable()), BATCHES);
                    assert_eq!(observe(&held), 0);
                });
            }
            let finish = Finish(&done);
            ready.wait();
            assert_eq!(observe(&reader.durable()), 0);
            image.publish_durable();
            for n in 2..=BATCHES {
                let delta = update(n);
                let start = Instant::now();
                commit(&mut image, delta);
                elapsed.push(start.elapsed());
            }
            drop(finish);
        });
        elapsed.sort_unstable();
        elapsed[elapsed.len() / 2]
    }

    let baseline = run(0);
    for readers in [1, 4, 8, 64] {
        let median = run(readers);
        eprintln!("{readers} readers, median {median:?} vs {baseline:?} with zero readers");
        assert!(
            median <= baseline * 12 + Duration::from_micros(25),
            "publication under {readers} readers took {median:?} vs {baseline:?}",
        );
    }
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod server {
    use std::{sync::mpsc, thread};

    use commonfabric_core_ir::plan::{
        Direction, ExecutablePlan, FieldDef, FieldId, FieldType, Header, IndexDef,
        OrderColumn as PlanColumn, OrderKey as PlanOrderKey, ProfileHash, RelationDef,
        RelationSource, RowKind, Scope, SearchIndexId, StorageClass, TypeDef, TypeId,
    };
    use commonfabric_core_store::binding::{self, Store};

    use super::*;

    fn plan() -> ExecutablePlan {
        let fields: BTreeMap<_, _> = [(SCORE, TypeId(0)), (REF, TypeId(1))]
            .into_iter()
            .map(|(id, ty)| {
                (
                    FieldId(id),
                    FieldDef {
                        ty: FieldType {
                            ty,
                            optional: true,
                            requires_integrity: None,
                        },
                        nested_path: None,
                        storage: StorageClass::Column,
                        default: None,
                        floor: None,
                        write_ceiling: None,
                    },
                )
            })
            .collect();
        ExecutablePlan {
            header: Header {
                format_version: 1,
                language_version: 1,
                execution_profile: ProfileHash([0; 32]),
                lineage: RELATION.lineage,
            },
            types: vec![
                TypeDef::Number,
                TypeDef::Bytes,
                TypeDef::Row {
                    fields: fields
                        .iter()
                        .map(|(&id, field)| (id, field.ty.clone()))
                        .collect(),
                },
            ],
            relations: BTreeMap::from([(
                RELATION.relation,
                RelationDef {
                    row_type: TypeId(2),
                    kind: RowKind::Record,
                    scope: Scope::PerSpace,
                    fields,
                    owner_column: None,
                    policies: Default::default(),
                    allow_skip: false,
                    indexes: BTreeMap::from([(
                        SearchIndexId(1),
                        IndexDef::Ordered {
                            keys: vec![PlanOrderKey {
                                column: PlanColumn::Field {
                                    field: FieldId(SCORE),
                                },
                                direction: Direction::Ascending,
                            }],
                        },
                    )]),
                    source: RelationSource::Stored,
                },
            )]),
            inputs: BTreeMap::new(),
            queries: BTreeMap::new(),
            views: BTreeMap::new(),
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

    fn spec() -> RelationColumnSpec {
        RelationColumnSpec {
            fields: BTreeMap::from([
                (SCORE, FieldKind::Value(Kind::Number)),
                (REF, FieldKind::Value(Kind::Bytes)),
            ]),
            indexes: BTreeMap::from([
                (
                    Index::Owner,
                    vec![OrderKey {
                        column: OrderColumn::Owner,
                        descending: false,
                    }],
                ),
                (
                    ORDERED,
                    vec![OrderKey {
                        column: OrderColumn::Field(SCORE),
                        descending: false,
                    }],
                ),
            ]),
        }
    }

    fn sql_row(number: u32, value: f64, version: i64) -> binding::Row {
        binding::Row {
            id: id(number),
            partition: 0,
            owner: id(77),
            issuer: Some(id(88)),
            labels: binding::RowLabels {
                declared: 1,
                derived: 2,
                integrity: 4,
                existence: CLASS,
                link: 9,
            },
            expiry: Some(530),
            version,
            occurrence: Some(vec![0, 41, 0]),
            fields: BTreeMap::from([
                (SCORE, Value::number(value)),
                (REF, Value::Bytes(vec![7; 850])),
            ]),
            field_labels: BTreeMap::from([(SCORE, 2), (REF, 9)]),
            reference_labels: BTreeMap::new(),
            visibility: BTreeMap::from([(Index::Owner, CLASS), (ORDERED, CLASS)]),
        }
    }

    #[test]
    fn store_38_loads_one_sqlite_snapshot_and_applies_intervening_durable_deltas() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = Store::open(directory.path().join("space.sqlite")).unwrap();
        store.install_plan(&plan()).unwrap();
        let initial = [sql_row(1, 9.0, 0), sql_row(2, -0.0, 0), sql_row(3, 4.0, 0)];
        store
            .write(|writer| {
                for row in &initial {
                    writer.upsert(RELATION, row)?;
                }
                Ok(())
            })
            .unwrap();

        let spec = spec();
        let mut image = MemoryImage::new(positions(0));
        let arena = image.accounting();
        let mut sqlite = store.reader().unwrap();
        let changed = sql_row(1, 0.0, 1);
        let inserted = sql_row(4, 18.0, 1);
        let intervening = batch(
            1,
            [
                upsert(RELATION, changed.clone().into()),
                delete(RELATION, 3),
                upsert(RELATION, inserted.clone().into()),
            ],
        );

        let loaded = thread::scope(|scope| {
            let (opened, wait_opened) = mpsc::channel();
            let (committed, wait_committed) = mpsc::channel();
            let spec = &spec;
            let loader = scope.spawn(move || {
                let scanned = sqlite
                    .read(|snapshot| {
                        opened.send(()).unwrap();
                        wait_committed.recv().unwrap();
                        arena.load_relation_from_snapshot(snapshot, RELATION, spec)
                    })
                    .unwrap();
                (scanned, sqlite.take_work())
            });
            wait_opened.recv().unwrap();
            image.sequence(intervening.clone()).unwrap();
            store
                .write(|writer| {
                    writer.upsert(RELATION, &changed)?;
                    assert!(writer.delete(RELATION, &id(3))?);
                    writer.upsert(RELATION, &inserted)
                })
                .unwrap();
            image.publish_durable();
            committed.send(()).unwrap();
            loader.join().unwrap()
        });
        let (loaded, work) = loaded;
        assert_eq!(work.rows_decoded, initial.len() as u64);
        assert_eq!(
            loaded
                .slots()
                .map(|slot| loaded.row(slot).unwrap())
                .collect::<Vec<_>>(),
            initial.into_iter().map(Row::from).collect::<Vec<_>>()
        );
        let reader = image.reader();
        assert!(reader.durable().relation(RELATION).is_none());
        assert!(
            image
                .install_relation(loaded.clone(), &positions(0), &[])
                .is_err()
        );
        image
            .install_relation(loaded, &positions(0), &[intervening])
            .unwrap();

        let mut sqlite = store.reader().unwrap();
        let root = reader.durable();
        assert_eq!(root.positions(), &positions(1));
        let relation = root.relation(RELATION).unwrap();
        sqlite
            .read(|snapshot| {
                let stored = snapshot
                    .scan_relation(RELATION)?
                    .into_iter()
                    .map(Row::from)
                    .collect::<Vec<_>>();
                assert_eq!(
                    relation
                        .slots()
                        .map(|slot| relation.row(slot).unwrap())
                        .collect::<Vec<_>>(),
                    stored
                );
                for reverse in [false, true] {
                    for prefix in [&[][..], &[Some(Value::number(0.0))][..]] {
                        let stored = snapshot
                            .window(
                                RELATION,
                                binding::Window {
                                    index: ORDERED,
                                    class: CLASS,
                                    prefix,
                                    reverse,
                                    limit: 10,
                                },
                            )?
                            .into_iter()
                            .map(|row| row.id)
                            .collect::<Vec<_>>();
                        let slots = relation
                            .window(Window {
                                index: ORDERED,
                                class: CLASS,
                                prefix,
                                reverse,
                                limit: 10,
                            })
                            .unwrap();
                        assert_eq!(
                            slots
                                .into_iter()
                                .map(|slot| relation.row(slot).unwrap().id)
                                .collect::<Vec<_>>(),
                            stored
                        );
                    }
                }
                Ok(())
            })
            .unwrap();
        sqlite.take_work();
        assert_eq!(
            relation.field_label(relation.slot(&id(1)).unwrap(), REF),
            Some(9)
        );
        let image_read = sqlite.take_work();
        assert_eq!(
            (
                image_read.rows_read,
                image_read.read_steps,
                image_read.rows_decoded
            ),
            (0, 0, 0)
        );

        let admission = reader.admit_snapshot();
        sqlite
            .read(|snapshot| {
                let visible = snapshot.get(RELATION, &id(1))?.unwrap();
                // In this fixture every batch writes just the space partition,
                // so the persisted row version also identifies the snapshot batch.
                let basis = positions(u64::try_from(visible.version).unwrap());
                let replacement = sql_row(1, 20.0, 2);
                image
                    .sequence(batch(2, [upsert(RELATION, replacement.clone().into())]))
                    .unwrap();
                store.write(|writer| writer.upsert(RELATION, &replacement))?;
                assert!(reader.retain_for_snapshot(&positions(2)).is_none());
                image.publish_durable();

                let matched = admission.retain_for_snapshot(&basis).unwrap();
                assert_eq!(matched.positions(), &basis);
                assert_eq!(row(&matched, RELATION, 1), Some(visible.into()));
                assert_eq!(
                    row(&reader.durable(), RELATION, 1),
                    Some(replacement.into())
                );
                Ok(())
            })
            .unwrap();
    }
}
