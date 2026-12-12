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
        fields: BTreeMap::from([(7, FieldKind::Ref(RELATION))]),
        ..RelationColumnSpec::default()
    };
    let rows = (0..2_000).map(|number| Row {
        id: id(number),
        fields: BTreeMap::from([(7, Value::Ref(id((number + 1) % 2_000)))]),
        field_labels: BTreeMap::from([(7, number)]),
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
        field_labels: BTreeMap::from([(0, 0)]),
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
