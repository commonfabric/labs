use std::collections::BTreeMap;

use commonfabric_core_ir::plan::{LineageId, RelationId};
use commonfabric_core_oplib::text::Text;

use crate::schema::key::Kind;

use super::*;

const RELATION: RelationKey = RelationKey {
    lineage: LineageId([9; 32]),
    relation: RelationId(1),
};

fn id(number: u32) -> RowId {
    let mut id = [0; 32];
    id[..4].copy_from_slice(&number.to_be_bytes());
    id
}

#[test]
fn t_store_18_and_21_walk_two_hops_and_reclaim_the_wasm_compatible_arena() {
    let mut image = MemoryImage::new(Positions::default());
    let arena = image.accounting();
    let baseline = arena.total_bytes();
    let spec = RelationColumnSpec {
        fields: PlanTable::from([(7, FieldKind::Ref(RELATION))]),
        ..RelationColumnSpec::default()
    };
    let rows = (0..2_000).map(|number| Row {
        id: id(number),
        fields: PlanTable::from([(7, Value::Ref(id((number + 1) % 2_000)))]),
        field_labels: PlanTable::from([(7, number)]),
        ..Row::default()
    });

    let relation = arena.build_relation(RELATION, &spec, rows).unwrap();
    image
        .install_relation(relation, &Positions::default(), &[])
        .unwrap();
    let reader = image.reader();
    let held = reader.durable();
    let loaded = held.relation(RELATION).unwrap();
    let bytes = arena.total_bytes();
    assert_eq!(bytes - baseline, held.relation_bytes(RELATION));
    for number in 0..2_000 {
        let start = loaded.slot(&id(number)).unwrap();
        let (_, first) = held.follow_ref(RELATION, start, 7).unwrap();
        let (_, second) = held.follow_ref(RELATION, first, 7).unwrap();
        assert_eq!(loaded.field_label(second, 7), Some((number + 2) % 2_000));
    }
    let bindings: Vec<_> = (0..12).map(|_| reader.durable()).collect();
    assert_eq!(arena.total_bytes(), bytes);

    assert_eq!(image.drop_unused_relations(5, 5).unwrap(), [RELATION]);
    let retained = arena.total_bytes();
    assert_eq!(retained, bytes + arc_bytes::<Root>());
    drop(bindings);
    assert_eq!(arena.total_bytes(), retained);
    drop(held);
    assert_eq!(arena.total_bytes(), baseline);
}

#[test]
fn column_encodings_round_trip_present_values_and_independent_labels() {
    let arena = MemoryAccounting::default();
    let all_values = [
        (Kind::Unit, Value::Unit),
        (Kind::Bool, Value::Bool(false)),
        (Kind::Int, Value::Int(i64::MIN)),
        (Kind::Number, Value::number(-0.0)),
        (
            Kind::Decimal(3),
            Value::Decimal {
                coefficient: -8,
                scale: 3,
            },
        ),
        (Kind::Enum, Value::Enum(u32::MAX)),
        (Kind::Text, Value::text(&Text::from("fabric"))),
        (Kind::Bytes, Value::Bytes(vec![])),
        (Kind::Opaque, Value::Opaque(vec![0xff])),
        (
            Kind::Compound,
            Value::Record(BTreeMap::from([(17, Value::Unit)])),
        ),
        (Kind::Compound, Value::Union(0, Some(Box::new(Value::Unit)))),
        (Kind::Compound, Value::Array(vec![None, Some(Value::Unit)])),
        (Kind::Compound, Value::Vector(vec![1.0_f32.to_bits()])),
    ];
    let mut spec = RelationColumnSpec::default();
    let mut row = Row {
        id: id(0),
        owner: id(9),
        issuer: Some(id(7)),
        partition: 20,
        labels: RowLabels {
            declared: 1,
            derived: 2,
            integrity: 3,
            existence: 4,
            link: 5,
        },
        expiry: Some(0),
        version: 17,
        occurrence: Some(vec![]),
        ..Row::default()
    };
    for (index, (kind, value)) in all_values.into_iter().enumerate() {
        let field = (index as u32) << 27;
        spec.fields.insert(field, FieldKind::Value(kind));
        row.fields.insert(field, value);
    }
    spec.fields.insert(u32::MAX, FieldKind::Ref(RELATION));
    row.fields.insert(u32::MAX, Value::Ref(id(0)));
    row.reference_labels.insert(
        u32::MAX,
        ReferenceLabels {
            link: 20,
            supplier: 30,
            requirement: 40,
        },
    );
    let absent = Row {
        id: id(1),
        field_labels: PlanTable::from([(0, 0)]),
        ..Row::default()
    };

    let loaded = arena
        .build_relation(RELATION, &spec, [row.clone(), absent.clone()])
        .unwrap();
    assert_eq!(loaded.row(Slot(0)), Some(row));
    assert_eq!(loaded.row(Slot(1)), Some(absent));
    assert_eq!(loaded.field_label(Slot(1), 0), Some(0));
    assert_eq!(loaded.field(Slot(1), 0), None);
    assert_eq!(loaded.reference_labels(Slot(1), u32::MAX), None);
    assert_eq!(arena.total_bytes(), loaded.bytes());
    drop(loaded);
    assert_eq!(arena.total_bytes(), 0);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn store_39_windows_apply_both_commits_after_a_paused_index_build() {
    use std::{sync::mpsc, thread, time::Duration};

    const ORDERED: Index = Index::Declared(1);
    const SCORE: u32 = 7;
    let positions = Positions::default();
    let mut image = MemoryImage::new(positions.clone());
    let spec = RelationColumnSpec {
        fields: PlanTable::from([(SCORE, FieldKind::Value(Kind::Int))]),
        indexes: PlanTable::from([(
            ORDERED,
            vec![OrderKey {
                column: OrderColumn::Field(SCORE),
                descending: false,
            }],
        )]),
    };
    let ordered_row = |number, score| Row {
        id: id(number),
        fields: PlanTable::from([(SCORE, Value::Int(score))]),
        visibility: PlanTable::from([(ORDERED, 0)]),
        ..Row::default()
    };
    let loaded = image
        .accounting()
        .build_relation(RELATION, &spec, [ordered_row(1, 10), ordered_row(2, 20)])
        .unwrap();
    image.install_relation(loaded, &positions, &[]).unwrap();
    let reader = image.reader();
    let initial = reader.durable();
    let window = || Window {
        index: ORDERED,
        class: 0,
        prefix: &[],
        reverse: false,
        limit: 10,
    };
    let upsert = |number, score| RowChange::Upsert {
        relation: RELATION,
        row: Box::new(ordered_row(number, score)),
    };
    thread::scope(|scope| {
        let (paused, entered) = mpsc::channel();
        let (resume, released) = mpsc::channel();
        let (committed, observed) = mpsc::channel();
        let builder = scope.spawn(move || {
            initial
                .relation(RELATION)
                .unwrap()
                .window_with_scan(window(), || {
                    paused.send(()).unwrap();
                    released.recv().unwrap();
                })
                .unwrap()
        });
        entered.recv().unwrap();
        scope.spawn(move || {
            for (batch, change) in [(1, upsert(1, 30)), (2, upsert(3, 25))] {
                image
                    .sequence(DeltaBatch {
                        positions: PositionDelta {
                            batch,
                            ..PositionDelta::default()
                        },
                        changes: vec![change],
                    })
                    .unwrap();
                image.publish_durable();
            }
            committed.send(()).unwrap();
        });
        let result = observed.recv_timeout(Duration::from_secs(5));
        resume.send(()).unwrap();
        result.unwrap();
        assert_eq!(builder.join().unwrap(), [Slot(0), Slot(1)]);

        let newest = reader.durable();
        assert_eq!(newest.positions().batch, 2);
        let slots = newest
            .relation(RELATION)
            .unwrap()
            .window_with_scan(window(), || {
                panic!("A completed predecessor supplies the index")
            })
            .unwrap();
        assert_eq!(slots, [Slot(1), Slot(2), Slot(0)]);
    });
}

#[test]
fn path_copies_preserve_a_historical_map_through_mixed_insertions_and_removals() {
    let arena = MemoryAccounting::default();
    let mut map = Map::default();
    let mut expected = BTreeMap::new();
    for index in 0..257 {
        let key = index * 17 % 257;
        map.insert(&arena, key, index);
        expected.insert(key, index);
    }
    let old = map.clone();
    let old_expected = expected.clone();
    for index in 0..257 {
        let key = index * 99 % 257;
        map.remove(&key);
        expected.remove(&key);
        if index % 3 == 0 {
            map.insert(&arena, key + 300, index);
            expected.insert(key + 300, index);
        }

        assert!(map.iter().eq(expected.iter()));
        assert!(map.range_from(&key).eq(expected.range(key..)));
    }
    assert!(old.iter().eq(old_expected.iter()));
    drop((old, map));
    assert_eq!(arena.total_bytes(), 0);
}

#[test]
fn unordered_images_reject_indexes_at_build_and_install() {
    let positions = Positions::default();
    let mut image = UnorderedImage::new(positions.clone());
    let spec = RelationColumnSpec {
        indexes: PlanTable::from([(
            Index::Declared(1),
            vec![OrderKey {
                column: OrderColumn::Id,
                descending: false,
            }],
        )]),
        ..Default::default()
    };
    assert!(image.build_relation(RELATION, &spec, []).is_err());
    let loaded = image
        .accounting()
        .build_relation(RELATION, &spec, [])
        .unwrap();
    assert!(image.install_relation(loaded, &positions, &[]).is_err());
    assert!(image.reader().durable().relation(RELATION).is_none());
}

#[test]
fn unordered_images_publish_only_committed_rows() {
    let positions = Positions::default();
    let mut image = UnorderedImage::new(positions.clone());
    let loaded = image
        .build_relation(RELATION, &Default::default(), [])
        .unwrap();
    image.install_relation(loaded, &positions, &[]).unwrap();
    let reader = image.reader();
    let batch = |row| DeltaBatch {
        positions: PositionDelta {
            batch: 1,
            ..Default::default()
        },
        changes: vec![RowChange::Upsert {
            relation: RELATION,
            row: Box::new(row),
        }],
    };
    let row = Row {
        id: id(1),
        ..Default::default()
    };
    assert!(
        image
            .sequence(batch(Row {
                visibility: PlanTable::from([(Index::Declared(1), 0)]),
                ..row.clone()
            }))
            .is_err()
    );
    image.sequence(batch(row.clone())).unwrap();
    assert!(
        reader
            .durable()
            .relation(RELATION)
            .unwrap()
            .slot(&row.id)
            .is_none()
    );
    image.abort_sequenced();
    image.sequence(batch(row.clone())).unwrap();
    image.publish_durable();
    let root = reader.durable();
    let loaded = root.relation(RELATION).unwrap();
    assert_eq!(loaded.row(loaded.slot(&row.id).unwrap()), Some(row));
}

#[test]
fn a_reader_sees_only_committed_batches_and_abort_restores_the_root() {
    let mut image = MemoryImage::new(Positions::default());
    let reader = image.reader();
    let batch = || DeltaBatch {
        positions: PositionDelta {
            batch: 1,
            ..Default::default()
        },
        changes: Vec::new(),
    };
    image.sequence(batch()).unwrap();
    assert_eq!(reader.durable().positions().batch, 0);
    assert_eq!(image.sequenced().positions().batch, 1);
    image.abort_sequenced();
    assert_eq!(image.sequenced().positions().batch, 0);
    image.sequence(batch()).unwrap();
    image.publish_durable();
    assert_eq!(reader.durable().positions().batch, 1);
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
#[test]
fn sorted_load_preserves_sparse_columns_and_slot_identity_across_edits() {
    let arena = MemoryAccounting::default();
    let spec = RelationColumnSpec {
        fields: PlanTable::from([
            (1, FieldKind::Value(Kind::Text)),
            (2, FieldKind::Value(Kind::Compound)),
            (3, FieldKind::Ref(RELATION)),
        ]),
        indexes: PlanTable::from([(
            Index::Declared(1),
            vec![OrderKey {
                column: OrderColumn::Field(1),
                descending: false,
            }],
        )]),
    };
    let row = |n: u32| {
        let mut fields = PlanTable::from([
            (
                2,
                Value::Array(vec![
                    None,
                    Some(Value::Union(n, Some(Box::new(Value::Int(-1))))),
                ]),
            ),
            (3, Value::Ref(id(0))),
        ]);
        if !n.is_multiple_of(3) {
            fields.insert(1, Value::text(&Text::from_utf16(&[0xd800, n as u16])));
        }
        Row {
            id: id(n),
            fields,
            field_labels: PlanTable::from([(1, n)]),
            reference_labels: PlanTable::from([(
                3,
                ReferenceLabels {
                    supplier: n,
                    ..Default::default()
                },
            )]),
            visibility: PlanTable::from([(Index::Declared(1), n % 2)]),
            ..Row::default()
        }
    };
    let rows: Vec<_> = (0..513).map(row).collect();
    let build = |rows: &[Row]| -> Result<RelationImage> {
        let mut image = RelationImage::new::<true>(&arena, RELATION, &spec)?;
        let mut ids = vec![];
        for chunk in rows.chunks(127) {
            image.append_sorted(&mut ids, chunk)?;
        }
        image.finish_sorted(&ids)?;
        Ok(image)
    };
    let mut image = build(&rows).unwrap();
    let expected = arena.build_relation(RELATION, &spec, rows).unwrap();
    for slot in expected.slots() {
        assert_eq!(image.row(slot), expected.row(slot));
        let mut portable = expected.row(slot).unwrap();
        portable.visibility.clear();
        assert_eq!(image.unindexed_row(slot), Some(portable.clone()));
        portable.fields.clear();
        portable.field_labels.clear();
        portable.reference_labels.clear();
        assert_eq!(image.row_header(slot), Some(portable));
    }
    let window = || Window {
        index: Index::Declared(1),
        class: 1,
        prefix: &[],
        reverse: true,
        limit: 35,
    };
    assert_eq!(
        image.window(window()).unwrap(),
        expected.window(window()).unwrap()
    );
    drop(expected);
    let previous = image.clone();
    image.upsert::<true>(&row(513)).unwrap();
    assert_eq!(image.slot(&id(513)), Some(Slot(513)));
    assert_eq!(previous.slot(&id(513)), None);
    assert_eq!(previous.row(Slot(512)), Some(row(512)));
    drop((image, previous));
    assert_eq!(arena.total_bytes(), 0);
    for out_of_order in [125, 126] {
        let mut invalid = (0..127).map(row).collect::<Vec<_>>();
        invalid.push(row(out_of_order));
        assert!(build(&invalid).is_err());
        assert_eq!(arena.total_bytes(), 0);
    }
}

#[test]
fn growing_directories_preserve_snapshots_and_distinguish_high_bits() {
    let arena = MemoryAccounting::default();
    let mut directory = storage::Directory::default();
    for index in [0, 1, 15, 16, 255, 256, 65536, u32::MAX] {
        assert!(directory.get(index).is_none());
        let snapshot = directory.clone();
        directory.edit(index, &arena, || (index, 0));
        assert!(snapshot.get(index).is_none());
        assert_eq!(***directory.get(index).unwrap(), index);
        assert_eq!(***directory.get(0).unwrap(), 0);
    }
    let snapshot = directory.clone();
    **directory.edit(0, &arena, || unreachable!()) = 9;
    assert_eq!(***snapshot.get(0).unwrap(), 0);
    assert_eq!(***directory.get(0).unwrap(), 9);
    drop(snapshot);
    assert_eq!(directory.bytes(|_| 0), arena.total_bytes());
}

#[test]
fn subscription_loads_cycles_and_publishes_whole_batches() {
    let other = RelationKey {
        relation: RelationId(2),
        ..RELATION
    };
    let load = |source, target, from, to| {
        let spec = RelationColumnSpec {
            fields: PlanTable::from([(7, FieldKind::Ref(target))]),
            ..Default::default()
        };
        let row = Row {
            id: id(from),
            fields: PlanTable::from([(7, Value::Ref(id(to)))]),
            ..Default::default()
        };
        (source, spec, vec![row])
    };
    let first = || load(RELATION, other, 1, 2);
    assert!(SubscriptionImage::load(vec![first(), first()]).is_err());
    let mut image = SubscriptionImage::load(vec![first(), load(other, RELATION, 2, 1)]).unwrap();
    let root = image.sequenced();
    let a = image.relation(RELATION).unwrap().slot(&id(1)).unwrap();
    let b = image.relation(other).unwrap().slot(&id(2)).unwrap();
    assert_eq!(root.follow_ref(RELATION, a, 7), Some((other, b)));
    assert_eq!(root.follow_ref(other, b, 7), Some((RELATION, a)));

    let delete = || RowChange::Delete {
        relation: other,
        id: id(2),
    };
    image.stage(vec![delete()]).unwrap();
    assert_eq!(image.sequenced().follow_ref(RELATION, a, 7), None);
    assert!(image.stage(vec![]).is_err());
    image.finish(false);
    assert_eq!(
        image.sequenced().follow_ref(RELATION, a, 7),
        Some((other, b))
    );
    let invalid = Row {
        id: id(1),
        fields: PlanTable::from([(7, Value::Bool(true))]),
        ..Default::default()
    };
    assert!(
        image
            .stage(vec![
                delete(),
                RowChange::Upsert {
                    relation: RELATION,
                    row: Box::new(invalid)
                }
            ])
            .is_err()
    );
    assert_eq!(image.batch(), 0);
    assert_eq!(
        image.sequenced().follow_ref(RELATION, a, 7),
        Some((other, b))
    );
    image.stage(vec![delete()]).unwrap();
    image.finish(true);
    assert_eq!(image.batch(), 1);
    assert_eq!(image.sequenced().follow_ref(RELATION, a, 7), None);
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
#[test]
fn column_growth_and_sorted_maps_displace_blobs_admitted_after_the_room_check() {
    let db = crate::binding::Database::connect(":memory:".as_ref(), Default::default()).unwrap();
    let image = MemoryImage::with_budget(Positions::default(), 64 * 1024).unwrap();
    let arena = image.accounting();
    let blobs = arena.blob_source(":memory:", &db).unwrap();
    let mut column = arena.allocate((), 0);
    let column = Arc::get_mut(&mut column).unwrap();
    let limit = MemoryAccounting::usable(arena.budget_bytes());
    let capacity = limit - arena.total_bytes();
    let admit = || {
        let bytes = vec![7; 1024];
        let hash = crate::binding::external_hash(&bytes).unwrap();
        arena.check_room(bytes.len()).unwrap();
        blobs.remember(&arena, hash, bytes);
        assert_eq!(arena.blob_cache_bytes(), 1024);
        assert_eq!(arena.total_bytes(), limit);
    };

    column.resize(capacity - 1024).unwrap();
    admit();
    column.resize(capacity).unwrap();
    assert_eq!(arena.blob_cache_bytes(), 0);

    column.resize(capacity - 1024).unwrap();
    admit();
    let slots = Map::from_sorted(&arena, &[(id(1), Slot(0))]).unwrap();
    assert_eq!(arena.blob_cache_bytes(), 0);
    assert!(matches!(
        column.resize(capacity),
        Err(Error::BUDGET_EXCEEDED)
    ));
    drop(slots);
    column.resize(capacity).unwrap();
    assert_eq!(arena.total_bytes(), limit);
}

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
#[test]
fn an_oversized_pass_is_refused_before_the_first_row_and_index_builds_roll_back() {
    let image = MemoryImage::new(Positions::default());
    let arena = image.accounting();
    let baseline = arena.total_bytes();
    let rows = (0..1_000_000).map(|_| panic!("Oversized relation reached the decoder"));
    assert!(matches!(
        arena.build_relation(RELATION, &RelationColumnSpec::default(), rows),
        Err(Error::BUDGET_EXCEEDED)
    ));
    assert_eq!(arena.total_bytes(), baseline);
    let mut small = MemoryImage::with_budget(Positions::default(), 64 * 1024).unwrap();
    let arena = small.accounting();
    let spec = RelationColumnSpec {
        indexes: PlanTable::from([(
            Index::Owner,
            vec![OrderKey {
                column: OrderColumn::Owner,
                descending: false,
            }],
        )]),
        ..Default::default()
    };
    let rows = (1..=200).map(|n| Row {
        id: id(n),
        visibility: PlanTable::from([(Index::Owner, 0)]),
        ..Default::default()
    });
    let loaded = arena.build_relation(RELATION, &spec, rows).unwrap();
    small
        .install_relation(loaded, &Positions::default(), &[])
        .unwrap();
    let bytes = arena.total_bytes();
    let relation = small.sequenced().relation(RELATION).unwrap();
    assert_eq!(
        relation.window(Window {
            index: Index::Owner,
            class: 0,
            prefix: &[],
            reverse: false,
            limit: 1
        }),
        Err(Error::BUDGET_EXCEEDED)
    );
    assert_eq!(arena.total_bytes(), bytes);
    assert!(relation.ordered_index(Index::Owner).is_none());
    assert_eq!(relation.slot(&id(1)), Some(Slot(0)));
}
