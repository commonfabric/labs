use super::{
    groups::{Demand, FirstRows},
    *,
};
use crate::browser_fixture as fixture;
use commonfabric_core_ir::plan::{LineageId, OrderKey, SearchIndexId};
use commonfabric_core_store::{
    image,
    tables::{self, Memory, groups::Groups},
};

const PAGE: LineageId = LineageId([7; 32]);
const LIST: RelationKey = RelationKey {
    lineage: PAGE,
    relation: fixture::REL,
};
const BY_KEY: Index = Index::Declared(3);
const CLASSES: [u32; 2] = [0, 4];
const ROWS: u8 = 40;
const PAST: i64 = 50;
const NOW: i64 = 100;

/// A list of numbers with an index on the number and the place in the list.
fn plan() -> ExecutablePlan {
    let mut plan = fixture::fixture();
    let number = OrderColumn::Field {
        field: fixture::KEY,
    };
    let keys = [number, OrderColumn::InputOrder, OrderColumn::RowIdentity]
        .map(|column| OrderKey {
            column,
            direction: Direction::Ascending,
        })
        .into();
    let list = plan.relations.get_mut(&fixture::REL).unwrap();
    list.indexes
        .insert(SearchIndexId(3), IndexDef::Ordered { keys });
    plan
}

/// Row `id` has one of five numbers and one of two classes. A higher `id` comes
/// earlier in the list. Every seventh row has expired.
fn row(id: u8) -> tables::Row {
    let class = CLASSES[usize::from(id.is_multiple_of(3))];
    tables::Row {
        id: [id; 32],
        partition: 0,
        owner: [9; 32],
        issuer: None,
        labels: Default::default(),
        expiry: id
            .is_multiple_of(7)
            .then_some(commonfabric_core_store::TimestampSecs(PAST)),
        version: 0,
        occurrence: Some(vec![ROWS - id]),
        fields: [(fixture::KEY.0, Value::Int(number(id)))].into(),
        field_labels: Default::default(),
        reference_labels: Default::default(),
        visibility: [Index::Owner, BY_KEY].map(|index| (index, class)).into(),
    }
}

fn number(id: u8) -> i64 {
    i64::from(id) * 13 % 5
}

fn in_tables(plan: &ExecutablePlan) -> Memory {
    let mut memory = Memory::new().unwrap();
    memory.install(PAGE, plan).unwrap();
    for id in 1..=ROWS {
        memory.put(LIST, &row(id)).unwrap();
    }
    memory
}

#[test]
fn a_window_has_the_same_rows_from_tables_as_from_an_image() {
    let plan = plan();
    let memory = in_tables(&plan);
    let tables = memory.read();

    let mut columns = crate::client::storage_columns(&plan, fixture::REL).unwrap();
    let ordered = |column| image::OrderKey {
        column,
        descending: false,
    };
    let number = image::OrderColumn::Field(fixture::KEY.0);
    let keys = [
        number,
        image::OrderColumn::Occurrence,
        image::OrderColumn::Id,
    ];
    columns.indexes.insert(BY_KEY, keys.map(ordered).into());
    let owner = vec![ordered(image::OrderColumn::Owner)];
    columns.indexes.insert(Index::Owner, owner);
    let image = image::MemoryAccounting::default()
        .build_relation(LIST, &columns, (1..=ROWS).map(|id| row(id).into()))
        .unwrap();

    let numbers = [None, Some(2)].map(|number| number.map(|n| [Some(Value::Int(n))]));
    for prefix in &numbers {
        for classes in [&CLASSES[..1], &CLASSES] {
            for reverse in [false, true] {
                for (count, offset) in [(3, 0), (5, 2), (100, 0)] {
                    let mut read = WindowRead::new(BY_KEY, count);
                    read.prefix = prefix.as_ref().map_or(&[], |p| p.as_slice());
                    read.offset = offset;
                    read.reverse = reverse;
                    read.now = NOW;
                    let (expected, end) = read.seek(Source::Loaded(&image), classes).unwrap();
                    assert!(!expected.is_empty());
                    let found = read.seek(Source::Sqlite(&tables, LIST), classes).unwrap();
                    assert_eq!(found, (expected, end.clone()));

                    // The next page starts after the last row of this one.
                    read.after = end.as_ref();
                    read.offset = 0;
                    assert_eq!(
                        read.seek(Source::Sqlite(&tables, LIST), classes).unwrap(),
                        read.seek(Source::Loaded(&image), classes).unwrap(),
                    );
                }
            }
        }
    }
}

#[test]
fn the_first_rows_of_groups_come_from_tables_without_a_log() {
    let memory = in_tables(&plan());
    let first = FirstRows {
        grouped: BY_KEY,
        demand: Demand::default(),
    };
    let read = |class: u32| {
        let groups = Groups {
            relation: LIST,
            grouped: BY_KEY,
            ordered: BY_KEY,
            scope: RowScope {
                owner: [9; 32],
                partition: 0,
            },
            time: NOW,
        };
        let rows = first
            .readable(&memory.read(), groups, &[class], &[class], 10)
            .unwrap();
        rows.unwrap()
            .into_iter()
            .map(|row| row.id[0])
            .collect::<BTreeSet<_>>()
    };
    let expected = |present: &dyn Fn(u8) -> bool| {
        (0..5)
            .filter_map(|n| (1..=ROWS).rfind(|&id| present(id) && number(id) == n))
            .collect::<BTreeSet<_>>()
    };
    let readable = |id: u8| !id.is_multiple_of(3) && !id.is_multiple_of(7);
    assert_eq!(read(CLASSES[0]), expected(&readable));

    // Without a log, the second read cannot use the order of the first one.
    let removed = expected(&readable).pop_last().unwrap();
    memory.remove(LIST, &[removed; 32]).unwrap();
    assert_eq!(
        read(CLASSES[0]),
        expected(&|id| readable(id) && id != removed)
    );
}
