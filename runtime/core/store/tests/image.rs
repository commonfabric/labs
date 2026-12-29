#![forbid(unsafe_code)]

use std::sync::Arc;

use commonfabric_core_ir::plan::{LineageId, PlanTable, RelationId};
use commonfabric_core_store::{
    image::{
        DeltaBatch, FieldKind, MemoryImage, OrderColumn, OrderKey, PositionDelta, Positions,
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
        fields: PlanTable::from([(SCORE, Value::Int(score))]),
        ..Row::default()
    }
}

fn score_spec() -> RelationColumnSpec {
    RelationColumnSpec {
        fields: PlanTable::from([(SCORE, FieldKind::Value(Kind::Int))]),
        ..RelationColumnSpec::default()
    }
}

fn positions(batch: u64) -> Positions {
    Positions {
        generation: 4,
        batch,
        space_position: batch,
        partitions: Default::default(),
    }
}

fn batch(batch: u64, changes: impl IntoIterator<Item = RowChange>) -> DeltaBatch {
    DeltaBatch {
        positions: PositionDelta {
            generation: 4,
            batch,
            space_position: batch,
            partitions: PlanTable::new(),
        },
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
fn store_34_shares_unchanged_number_chunks_and_preserves_signed_zero() {
    let mut spec = score_spec();
    spec.fields.insert(REF, FieldKind::Value(Kind::Number));
    let mut first = score_row(0, 1);
    first.fields.insert(REF, Value::number(0.0));
    let mut second = score_row(1, 2);
    second.fields.insert(REF, Value::number(-0.0));

    let mut image = MemoryImage::new(positions(0));
    install(&mut image, RELATION, &spec, [first.clone(), second.clone()]);
    let reader = image.reader();
    let old = reader.durable();
    first.fields.insert(SCORE, Value::Int(5));
    second.fields.insert(SCORE, Value::Int(6));
    commit(
        &mut image,
        batch(
            1,
            [upsert(RELATION, first.clone()), upsert(RELATION, second)],
        ),
    );
    let current = reader.durable();
    let number_chunk = |root: &Root| {
        root.relation(RELATION)
            .unwrap()
            .fixed_chunk_for_testing_only(REF, 0)
            .unwrap()
            .clone()
    };
    assert!(Arc::ptr_eq(&number_chunk(&old), &number_chunk(&current)));

    first.fields.insert(REF, Value::number(-0.0));
    commit(&mut image, batch(2, [upsert(RELATION, first)]));
    let next = reader.durable();
    assert!(!Arc::ptr_eq(&number_chunk(&current), &number_chunk(&next)));
    assert_eq!(
        row(&current, RELATION, 0).unwrap().fields[&REF],
        Value::Number(0.0_f64.to_bits())
    );
    assert_eq!(
        row(&next, RELATION, 0).unwrap().fields[&REF],
        Value::Number((-0.0_f64).to_bits())
    );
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

/// A mark says that the row of the reference was removed (DATA-15). It is another
/// value than the reference, although both have the same identifier.
#[test]
fn a_reference_keeps_the_mark_that_its_row_was_removed() {
    let target = id(97);
    let gone = Value::Opaque(target.to_vec());
    for kind in [FieldKind::Ref(TARGET), FieldKind::Handle] {
        let mut image = MemoryImage::new(positions(0));
        let spec = RelationColumnSpec {
            fields: PlanTable::from([(REF, kind)]),
            ..RelationColumnSpec::default()
        };
        let source = |value: &Value| Row {
            id: id(11),
            fields: PlanTable::from([(REF, value.clone())]),
            ..Row::default()
        };
        let read = |image: &MemoryImage| {
            let root = image.reader().durable();
            let slot = root.relation(RELATION).unwrap().slot(&id(11)).unwrap();
            let value = root.relation(RELATION).unwrap().row(slot).unwrap().fields[&REF].clone();
            (value, root.follow_ref(RELATION, slot, REF).is_some())
        };
        install(&mut image, RELATION, &spec, [source(&gone)]);
        assert_eq!(read(&image), (gone.clone(), false));
        // The arrival of a row with the identifier does not take the mark away.
        install(&mut image, TARGET, &score_spec(), [score_row(97, 4)]);
        assert_eq!(read(&image), (gone.clone(), false));

        let there = Value::Ref(target);
        let follows = matches!(kind, FieldKind::Ref(_));
        for (n, value, found) in [
            (1, &there, follows),
            (2, &gone, false),
            (3, &there, follows),
        ] {
            commit(&mut image, batch(n, [upsert(RELATION, source(value))]));
            assert_eq!(read(&image), (value.clone(), found));
        }
        let accounting = image.accounting();
        for damaged in [Value::Opaque(vec![1; 31]), Value::Int(1)] {
            assert!(
                accounting
                    .build_relation(RELATION, &spec, [source(&damaged)])
                    .is_err()
            );
        }
    }
}

#[test]
fn store_36_resolves_reference_slots_on_load_delete_reinsert_and_eviction() {
    let mut image = MemoryImage::new(positions(0));
    let source_spec = RelationColumnSpec {
        fields: PlanTable::from([(REF, FieldKind::Ref(TARGET))]),
        ..RelationColumnSpec::default()
    };
    let labels = ReferenceLabels {
        link: 3,
        supplier: 8,
        requirement: 13,
    };
    let source = Row {
        id: id(11),
        fields: PlanTable::from([(REF, Value::Ref(id(97)))]),
        field_labels: PlanTable::from([(REF, 3)]),
        reference_labels: PlanTable::from([(REF, labels)]),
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
        Some(first)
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
        Some(first)
    );
    assert_eq!(image.drop_unused_relations(5, 5).unwrap(), [TARGET]);
    let evicted = reader.durable();
    assert_eq!(
        evicted
            .relation(RELATION)
            .unwrap()
            .cached_ref_slot(slot, REF),
        Some(first)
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
fn store_34_target_delete_and_reinsert_leave_one_hundred_thousand_references_shared() {
    let mut image = MemoryImage::new(positions(0));
    install(&mut image, TARGET, &score_spec(), [score_row(0, 7)]);
    let spec = RelationColumnSpec {
        fields: PlanTable::from([(REF, FieldKind::Ref(TARGET))]),
        ..RelationColumnSpec::default()
    };
    install(
        &mut image,
        RELATION,
        &spec,
        (0..100_000).map(|number| Row {
            id: id(number),
            fields: PlanTable::from([(REF, Value::Ref(id(0)))]),
            ..Row::default()
        }),
    );
    let reader = image.reader();
    let initial = reader.durable();
    let source = initial.relation(RELATION).unwrap();
    let bytes = image.total_bytes();
    commit(&mut image, batch(1, [delete(TARGET, 0)]));
    let deleted = reader.durable();
    commit(&mut image, batch(2, [upsert(TARGET, score_row(0, 9))]));
    let reinserted = reader.durable();
    assert!(std::ptr::eq(source, deleted.relation(RELATION).unwrap()));
    assert!(std::ptr::eq(source, reinserted.relation(RELATION).unwrap()));
    assert!(image.total_bytes() - bytes < 64 * 1024);
    for number in [0, 50_000, 99_999] {
        let slot = source.slot(&id(number)).unwrap();
        assert_eq!(source.cached_ref_slot(slot, REF), Some(Slot(0)));
        assert_eq!(
            initial.follow_ref(RELATION, slot, REF),
            Some((TARGET, Slot(0)))
        );
        assert_eq!(deleted.follow_ref(RELATION, slot, REF), None);
        assert_eq!(
            reinserted.follow_ref(RELATION, slot, REF),
            Some((TARGET, Slot(1)))
        );
    }
}

#[test]
fn store_39_builds_index_on_first_window_and_updates_only_affected_paths() {
    fn ordered_row(number: u32, score: Option<i64>, class: u32) -> Row {
        let mut row = Row {
            id: id(number),
            visibility: PlanTable::from([(ORDERED, class)]),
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
    let baseline = image.total_bytes();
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

    image
        .sequence(batch(
            1,
            [
                upsert(RELATION, ordered_row(2, Some(7), CLASS)),
                upsert(RELATION, ordered_row(3, None, CLASS + 1)),
                delete(RELATION, 1),
                upsert(RELATION, ordered_row(0, Some(6), CLASS)),
                upsert(RELATION, ordered_row(2_005, None, CLASS)),
            ],
        ))
        .unwrap();
    assert_eq!(window(&old, false, &[], 10), [id(1), id(2), id(3)]);
    assert_eq!(window(&old, true, &[None], 10), [id(3)]);
    assert!(loaded.ordered_index(ORDERED).is_some());
    let before = baseline + image.relation_bytes(RELATION);
    image.publish_durable();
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

#[cfg(feature = "server")]
#[test]
fn store_46_and_47_stage_abort_and_retain_exact_positions() {
    use commonfabric_core_store::image::Error;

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
    let mut staged_positions = positions(1);
    staged_positions.partitions.insert(12, 15);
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
            fields: PlanTable::from([(SCORE, Value::Bool(true))]),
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
    commit(&mut image, batch(2, []));
    assert_eq!(reader.durable().positions().partitions.get(&12), Some(&15));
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

#[cfg(feature = "server")]
#[test]
fn store_40_and_47_pin_the_current_root_at_an_unchanged_position() {
    let mut image = MemoryImage::new(positions(0));
    let reader = image.reader();
    let baseline = image.total_bytes();
    let before_load = reader.pin_durable();
    install(&mut image, RELATION, &score_spec(), [score_row(0, 7)]);
    let loaded = reader.retain_for_snapshot(&positions(0)).unwrap();
    assert!(before_load.relation(RELATION).is_none());
    assert_eq!(row(&loaded, RELATION, 0), Some(score_row(0, 7)));

    assert_eq!(image.drop_unused_relations(5, 5).unwrap(), [RELATION]);
    let after_eviction = reader.pin_durable();
    let matched = reader.retain_for_snapshot(&positions(0)).unwrap();
    assert!(after_eviction.relation(RELATION).is_none());
    assert!(matched.relation(RELATION).is_none());
    assert_eq!(row(&loaded, RELATION, 0), Some(score_row(0, 7)));
    drop((before_load, loaded));
    let one_entry = image.total_bytes();
    assert!(one_entry > baseline);
    drop(after_eviction);
    assert_eq!(image.total_bytes(), one_entry);
    drop(matched);
    assert_eq!(image.total_bytes(), baseline);
}

#[cfg(feature = "server")]
#[test]
fn store_41_and_42_account_for_positions_and_snapshot_registrations_without_relations() {
    let mut initial = positions(0);
    initial.partitions = (1..=10_000).map(|id| (id, 24)).collect();
    let mut image = MemoryImage::new(initial);
    let reader = image.reader();
    let baseline = image.total_bytes();
    assert_eq!(image.relation_bytes(RELATION), 0);
    assert!(baseline > 10_000 * std::mem::size_of::<u64>());

    let admission = reader.admit_snapshot();
    assert!(image.total_bytes() > baseline);
    let old = reader.pin_durable();
    let pinned = image.total_bytes();
    let mut delta = batch(1, []);
    delta.positions.partitions.insert(5_000, 26);
    assert!(image.sequence(delta.clone()).is_err());
    assert_eq!(image.total_bytes(), pinned);
    delta.positions.partitions.insert(5_000, 25);
    commit(&mut image, delta);
    let retained = image.total_bytes();
    assert!(retained > pinned);
    assert!(retained - baseline < 8 * 1024);
    assert_eq!(reader.durable().positions().partitions.get(&1), Some(&24));
    assert_eq!(
        reader.durable().positions().partitions.get(&5_000),
        Some(&25)
    );
    assert_eq!(old.positions().partitions.get(&5_000), Some(&24));
    drop(admission);
    assert!(image.total_bytes() < retained);
    assert!(image.total_bytes() > baseline);
    drop(old);
    assert_eq!(image.total_bytes(), baseline);
}

#[test]
fn t_store_18_accounts_for_buffers_until_the_last_root_drops() {
    let mut image = MemoryImage::new(positions(0));
    let arena = image.accounting();
    let baseline = arena.total_bytes();
    let spec = RelationColumnSpec {
        fields: PlanTable::from([(SCORE, FieldKind::Value(Kind::Bytes))]),
        ..RelationColumnSpec::default()
    };
    install(
        &mut image,
        RELATION,
        &spec,
        (0..2_000).map(|number| Row {
            id: id(number),
            fields: PlanTable::from([(SCORE, Value::Bytes(vec![42; 1_024]))]),
            ..Row::default()
        }),
    );
    let reader = image.reader();
    let old = reader.durable();
    let loaded_bytes = arena.total_bytes();
    assert!(loaded_bytes >= 2_000 * 1_024);
    assert_eq!(loaded_bytes - baseline, image.relation_bytes(RELATION));

    let loaded = old.relation(RELATION).unwrap();
    image.advance_tick(3);
    assert!(loaded.field(Slot(0), SCORE).is_some());
    assert!(image.drop_unused_relations(7, 5).unwrap().is_empty());
    assert_eq!(image.drop_unused_relations(8, 5).unwrap(), [RELATION]);
    assert!(reader.durable().relation(RELATION).is_none());
    assert_eq!(image.relation_bytes(RELATION), 0);
    assert!(arena.total_bytes() > loaded_bytes);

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
    use std::{collections::BTreeMap, path::Path, sync::mpsc, thread};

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
            expiry: Some(commonfabric_core_store::TimestampSecs(530)),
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

    fn persist_fixture_positions(path: &Path, head: &Positions, partitions: &[(u32, u64)]) {
        let mut metadata = rusqlite::Connection::open(path).unwrap();
        let tx = metadata.transaction().unwrap();
        for (key, value) in [
            ("generation", head.generation),
            ("batch", head.batch),
            ("space_position", head.space_position),
        ] {
            tx.execute(
                "INSERT OR REPLACE INTO meta VALUES (?, ?)",
                rusqlite::params![key, value.to_le_bytes()],
            )
            .unwrap();
        }
        for &(part, position) in partitions {
            tx.execute(
                "INSERT INTO partitions VALUES (?, ?, ?) ON CONFLICT(part) DO UPDATE SET position = excluded.position",
                rusqlite::params![part, id(part), position],
            ).unwrap();
        }
        tx.commit().unwrap();
    }

    #[test]
    fn promoted_order_keys_agree_in_scans_and_windows_after_restart() {
        use commonfabric_core_ir::plan::Text;

        let decimal = |coefficient| Value::Decimal {
            coefficient,
            scale: 2,
        };
        let text = |s: &str| Value::text(&Text::from(s));
        let tags = TypeDef::Enum {
            cases: [(1, "z".into()), (256, "a".into())].into(),
        };
        // CORE-91. Each pair is in ascending order, independent of the key encoder.
        for (ty, kind, low, high) in [
            (
                TypeDef::Bool,
                Kind::Bool,
                Value::Bool(false),
                Value::Bool(true),
            ),
            (
                TypeDef::Int,
                Kind::Int,
                Value::Int(i64::MIN),
                Value::Int(i64::MAX),
            ),
            (
                TypeDef::Decimal { scale: 2 },
                Kind::Decimal(2),
                decimal(-10),
                decimal(1),
            ),
            (
                TypeDef::Number,
                Kind::Number,
                Value::number(-0.0),
                Value::number(f64::NAN),
            ),
            (
                TypeDef::String,
                Kind::Text,
                text("\u{e000}"),
                text("\u{10000}"),
            ),
            (TypeDef::Time, Kind::Int, Value::Int(255), Value::Int(256)),
            (TypeDef::Date, Kind::Int, Value::Int(-1), Value::Int(0)),
            (tags, Kind::Enum, Value::Enum(1), Value::Enum(256)),
            (
                TypeDef::Opaque,
                Kind::Opaque,
                Value::Opaque(vec![]),
                Value::Opaque(vec![0]),
            ),
        ] {
            let tied = if kind == Kind::Number {
                Value::number(0.0)
            } else {
                low.clone()
            };
            check_promoted_order(ty, kind, low, tied, high);
        }
    }

    fn check_promoted_order(ty: TypeDef, kind: Kind, low: Value, tied: Value, high: Value) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("space.sqlite");
        let mut store = Store::open(&path).unwrap();
        let mut indexed = plan();
        indexed.types[0] = ty;
        const DESCENDING: Index = Index::Declared(2);
        // Verified plans end each order with an explicit row identity.
        // Reversing a whole index would reverse that key too.
        let indexes = &mut indexed
            .relations
            .get_mut(&RELATION.relation)
            .unwrap()
            .indexes;
        for (id, direction) in [(1, Direction::Ascending), (2, Direction::Descending)] {
            indexes.insert(
                SearchIndexId(id),
                IndexDef::Ordered {
                    keys: vec![
                        PlanOrderKey {
                            column: PlanColumn::Field {
                                field: FieldId(SCORE),
                            },
                            direction,
                        },
                        PlanOrderKey {
                            column: PlanColumn::RowIdentity,
                            direction: Direction::Ascending,
                        },
                    ],
                },
            );
        }
        let mut packed = indexed.clone();
        let relation = packed.relations.get_mut(&RELATION.relation).unwrap();
        relation.indexes.clear();
        relation.fields.get_mut(&FieldId(SCORE)).unwrap().storage = StorageClass::Packed;
        store.install_plan(&packed).unwrap();

        let scores = [
            None,
            Some(high.clone()),
            Some(low.clone()),
            Some(tied),
            None,
            Some(high),
        ];
        let rows = scores
            .iter()
            .enumerate()
            .map(|(n, score)| {
                let mut row = sql_row(n as u32, 0.0, 0);
                row.visibility.remove(&ORDERED);
                if let Some(value) = score {
                    row.fields.insert(SCORE, value.clone());
                } else {
                    row.fields.remove(&SCORE);
                    row.field_labels.remove(&SCORE);
                }
                row
            })
            .collect::<Vec<_>>();
        store
            .write(|writer| {
                for row in rows.iter().rev() {
                    writer.upsert(RELATION, row)?;
                }
                Ok(())
            })
            .unwrap();
        store
            .install_plan_with_visibility(&indexed, |_, index, _| {
                assert!(matches!(index, ORDERED | DESCENDING));
                Ok(CLASS)
            })
            .unwrap();
        store.park().unwrap();

        let store = Store::open(&path).unwrap();
        let mut columns = spec();
        columns.fields.insert(SCORE, FieldKind::Value(kind));
        columns.indexes = store.image_indexes(RELATION).unwrap();
        let arena = MemoryImage::new(positions(0)).accounting();
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let scan = snapshot.scan_relation(RELATION)?;
                let ty = &indexed.types[0];
                assert_eq!(scan.len(), rows.len(), "{ty:?}");
                for (actual, expected) in scan.iter().zip(&rows) {
                    assert_eq!(actual.id, expected.id, "{ty:?}");
                    assert_eq!(actual.fields, expected.fields, "{ty:?}");
                    assert_eq!(actual.field_labels, expected.field_labels, "{ty:?}");
                }
                let (_, image) = arena.load_relation_from_snapshot(snapshot, RELATION, &columns)?;
                // Ties keep row ID order and absence stays last in both directions.
                for (index, prefix, limit, expected) in [
                    (ORDERED, &[][..], 10, &[2, 3, 1, 5, 0, 4][..]),
                    (DESCENDING, &[], 10, &[1, 5, 2, 3, 0, 4]),
                    (DESCENDING, &[], 3, &[1, 5, 2]),
                    (ORDERED, &[Some(low)], 10, &[2, 3]),
                    (DESCENDING, &[None], 10, &[0, 4]),
                ] {
                    let expected = expected
                        .iter()
                        .map(|&n| scan[n].clone())
                        .collect::<Vec<_>>();
                    let sql = snapshot.window(
                        RELATION,
                        binding::Window {
                            index,
                            class: CLASS,
                            prefix,
                            reverse: false,
                            limit,
                        },
                    )?;
                    let slots = image
                        .window(Window {
                            index,
                            class: CLASS,
                            prefix,
                            reverse: false,
                            limit,
                        })
                        .unwrap();
                    assert_eq!(sql, expected, "{ty:?}, index={index:?}, prefix={prefix:?}");
                    let loaded = slots
                        .into_iter()
                        .map(|slot| image.row(slot).unwrap())
                        .collect::<Vec<_>>();
                    assert_eq!(
                        loaded,
                        expected.into_iter().map(Row::from).collect::<Vec<_>>(),
                        "{ty:?}, index={index:?}, prefix={prefix:?}"
                    );
                }
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn store_38_loads_one_sqlite_snapshot_and_applies_intervening_durable_deltas() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("space.sqlite");
        let mut store = Store::open(&path).unwrap();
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
        let mut base = positions(0);
        base.partitions.insert(12, 70);
        base.partitions.insert(99, 90);
        persist_fixture_positions(&path, &base, &[(12, 70), (99, 90)]);
        let mut image = MemoryImage::new(base.clone());
        let arena = image.accounting();
        let mut sqlite = store.reader().unwrap();
        let changed = sql_row(1, 0.0, 1);
        let inserted = sql_row(4, 18.0, 1);
        let mut intervening = batch(
            1,
            [
                upsert(RELATION, changed.clone().into()),
                delete(RELATION, 3),
                upsert(RELATION, inserted.clone().into()),
            ],
        );

        intervening.positions.partitions.insert(12, 71);
        let mut head = positions(1);
        head.partitions.insert(12, 71);
        head.partitions.insert(99, 90);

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
            persist_fixture_positions(&path, &head, &[(12, 71)]);
            image.publish_durable();
            committed.send(()).unwrap();
            loader.join().unwrap()
        });
        let ((observed, loaded), work) = loaded;
        assert_eq!(observed, base);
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
                .install_loaded_relation((observed.clone(), loaded.clone()), &[])
                .is_err()
        );
        let mut wrong_delta = intervening.clone();
        wrong_delta.positions.partitions.clear();
        assert!(
            image
                .install_loaded_relation((observed.clone(), loaded.clone()), &[wrong_delta])
                .is_err()
        );
        image
            .install_loaded_relation((observed, loaded), &[intervening])
            .unwrap();

        let mut sqlite = store.reader().unwrap();
        let root = reader.durable();
        assert_eq!(root.positions(), &head);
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

        let unrelated = sql_row(2, 11.0, 2);
        store
            .write(|writer| writer.upsert(RELATION, &unrelated))
            .unwrap();
        let mut delta = batch(2, [upsert(RELATION, unrelated.into())]);
        delta.positions.partitions.insert(12, 72);
        let mut basis = positions(2);
        basis.partitions.insert(12, 72);
        basis.partitions.insert(99, 90);
        persist_fixture_positions(&path, &basis, &[(12, 72)]);
        commit(&mut image, delta);

        let admission = reader.admit_snapshot();
        sqlite
            .read(|snapshot| {
                let visible = snapshot.get(RELATION, &id(1))?.unwrap();
                assert_eq!(visible.version, 1);
                let replacement = sql_row(1, 20.0, 3);
                let mut next = positions(3);
                next.partitions = basis.partitions.clone();
                image
                    .sequence(batch(3, [upsert(RELATION, replacement.clone().into())]))
                    .unwrap();
                store.write(|writer| writer.upsert(RELATION, &replacement))?;
                persist_fixture_positions(&path, &next, &[]);
                assert!(reader.retain_for_snapshot(&next).is_none());
                image.publish_durable();

                let observed = snapshot.image_positions()?;
                assert_eq!(observed, basis);
                let matched = admission.retain_for_snapshot(&observed).unwrap();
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

#[test]
fn a_relation_finds_the_rows_that_name_a_row() {
    let mut image = MemoryImage::new(positions(0));
    let spec = RelationColumnSpec {
        fields: PlanTable::from([
            (REF, FieldKind::Ref(TARGET)),
            (SCORE, FieldKind::Value(Kind::Int)),
        ]),
        ..RelationColumnSpec::default()
    };
    let row = |own, target: Option<u32>| Row {
        id: id(own),
        fields: target
            .map(|t| (REF, Value::Ref(id(t))))
            .into_iter()
            .collect(),
        ..Row::default()
    };
    let rows = [
        row(1, Some(96)),
        row(2, Some(97)),
        row(3, None),
        row(4, Some(97)),
        row(5, Some(98)),
    ];
    install(&mut image, RELATION, &spec, rows);
    let named = |image: &MemoryImage, target| {
        let root = image.reader().durable();
        let relation = root.relation(RELATION).unwrap();
        let slots = relation.sources(REF, &id(target)).unwrap();
        let mut ids: Vec<_> = slots.map(|s| relation.row_header(s).unwrap().id).collect();
        ids.sort();
        ids
    };
    assert_eq!(named(&image, 97), [id(2), id(4)]);
    assert!(named(&image, 99).is_empty());
    let root = image.reader().durable();
    let relation = root.relation(RELATION).unwrap();
    assert!(relation.sources(SCORE, &id(97)).is_none());
}
