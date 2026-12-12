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
