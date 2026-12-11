#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Barrier,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};

use commonfabric_core_ir::plan::{
    Direction, ExecutablePlan, FieldDef, FieldId, FieldType, Header, IndexDef, LineageId,
    NestedMember, NestedPath, OrderColumn, OrderKey, ProfileHash, RefKind, RelationDef, RelationId,
    RelationSource, RowKind, Scope, SearchIndexId, StorageClass, TypeDef, TypeId,
};
use commonfabric_core_oplib::text::Text;
use commonfabric_core_store::{
    binding::{Reader, ReferenceLabels, Row, RowLabels, Store, Window},
    schema::{Index, RelationKey, Value},
};
use rusqlite::Connection;

const LINEAGE: LineageId = LineageId([42; 32]);
const RELATION: RelationKey = RelationKey {
    lineage: LINEAGE,
    relation: RelationId(29),
};
const ORDERED: Index = Index::Declared(17);
const INVERSE: Index = Index::Inverse(25);
const GRANTED: u32 = 3;
const WITHHELD: u32 = 7;

fn field_type(ty: u32) -> FieldType {
    FieldType {
        ty: TypeId(ty),
        optional: true,
        requires_integrity: None,
    }
}

fn field(ty: u32, storage: StorageClass) -> FieldDef {
    FieldDef {
        ty: field_type(ty),
        nested_path: None,
        storage,
        default: None,
        floor: None,
        write_ceiling: None,
    }
}

fn plan() -> ExecutablePlan {
    let fields = BTreeMap::from([
        (FieldId(2), field(0, StorageClass::Column)),
        (FieldId(25), field(1, StorageClass::Column)),
    ]);
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([0; 32]),
            lineage: LINEAGE,
        },
        types: vec![
            TypeDef::Number,
            TypeDef::Reference {
                kind: RefKind::RowRef {
                    row_type: TypeId(2),
                },
            },
            TypeDef::Row {
                fields: fields
                    .iter()
                    .map(|(&id, field)| (id, field.ty.clone()))
                    .collect(),
            },
            TypeDef::Bytes,
            TypeDef::String,
            TypeDef::Array { element: TypeId(4) },
            TypeDef::Union {
                cases: BTreeMap::from([(1, TypeId(5))]),
            },
            TypeDef::Record {
                fields: BTreeMap::from([(14, field_type(6)), (82, field_type(4))]),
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
                    SearchIndexId(17),
                    IndexDef::Ordered {
                        keys: vec![OrderKey {
                            column: OrderColumn::Field { field: FieldId(2) },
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

fn id(number: u64) -> [u8; 32] {
    let mut id = [0; 32];
    id[24..].copy_from_slice(&number.to_be_bytes());
    id
}

fn row(number: u64, class: u32) -> Row {
    Row {
        id: id(number),
        partition: 0,
        owner: id(99),
        issuer: None,
        labels: RowLabels {
            existence: class,
            ..RowLabels::default()
        },
        expiry: None,
        version: 0,
        occurrence: None,
        fields: BTreeMap::from([(2, Value::number(number as f64)), (25, Value::Ref(id(74)))]),
        field_labels: BTreeMap::new(),
        reference_labels: BTreeMap::new(),
        visibility: BTreeMap::from([(Index::Owner, class), (ORDERED, class), (INVERSE, class)]),
    }
}

fn window(index: Index) -> Window<'static> {
    Window {
        index,
        class: GRANTED,
        prefix: &[],
        reverse: false,
        limit: 50,
    }
}

fn measure_windows(store: &Store, indexes: &[Index], checksum: u64) {
    for &index in indexes {
        // Each access path starts with its own cold SQLite pager.
        let mut reader = store.reader().unwrap();
        reader.read(|_| Ok(())).unwrap();
        reader.take_work();
        let rows = reader
            .read(|read| read.window(RELATION, window(index)))
            .unwrap();
        let work = reader.take_work();
        assert_eq!(rows.len(), 50);
        assert_eq!(
            rows.iter()
                .map(|row| u64::from_be_bytes(row.id[24..].try_into().unwrap()))
                .sum::<u64>(),
            checksum
        );
        assert!(rows.iter().all(|row| row.visibility[&index] == GRANTED));
        assert_eq!(work.rows_decoded, 50);
        assert_eq!(
            work.rows_read, 51,
            "50 data rows and one schema version row: {work:?}"
        );
        assert!((1..=70).contains(&work.pages_read), "{work:?}");
        assert!(work.read_steps < 4_000, "{work:?}");
        assert_eq!(work.read_sorts, 0, "{work:?}");
    }
}

#[test]
fn t_store_9_window_stays_proportional_to_50_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    for size in [100_u64, 1_000, 10_000] {
        let path = dir.path().join(size.to_string());
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&plan()).unwrap();
        store
            .write(|write| {
                for number in 0..size {
                    let class = if number >= size - 50 {
                        GRANTED
                    } else {
                        WITHHELD
                    };
                    write.upsert(RELATION, &row(number, class))?;
                }
                Ok(())
            })
            .unwrap();
        let expected = (size - 50..size).sum();
        measure_windows(&store, &[ORDERED], expected);
        store.park().unwrap();
        measure_windows(&Store::open(&path).unwrap(), &[ORDERED], expected);
    }
}

#[test]
fn t_store_24_class_led_indexes_skip_withheld_entries_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    let mut plan = plan();
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .insert(FieldId(77), field(3, StorageClass::Packed));
    store.install_plan(&plan).unwrap();
    store
        .write(|write| {
            for number in 0..5_050 {
                let mut row = row(number, GRANTED);
                if number < 5_000 {
                    if number % 2 == 0 {
                        row.labels.existence = WITHHELD;
                    } else {
                        row.field_labels.insert(2, WITHHELD);
                        row.reference_labels.insert(
                            25,
                            ReferenceLabels {
                                link: WITHHELD,
                                supplier: GRANTED,
                                requirement: GRANTED,
                            },
                        );
                        row.owner = id(187);
                    }
                    row.visibility
                        .values_mut()
                        .for_each(|class| *class = WITHHELD);
                } else {
                    row.fields.insert(77, Value::Bytes(vec![1, 2, 3]));
                    row.field_labels.insert(77, WITHHELD);
                }
                write.upsert(RELATION, &row)?;
            }
            Ok(())
        })
        .unwrap();
    let check = |store: &Store| {
        measure_windows(
            store,
            &[ORDERED, INVERSE, Index::Owner],
            (5_000..5_050).sum(),
        );
        let mut reader = store.reader().unwrap();
        let rows = reader
            .read(|read| read.window(RELATION, window(ORDERED)))
            .unwrap();
        assert_eq!(rows[0].field_labels[&77], WITHHELD);
    };
    check(&store);
    store.park().unwrap();
    check(&Store::open(&path).unwrap());
}

#[test]
fn t_store_23_and_24_pack_nested_values_and_compare_absence_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    let mut plan = plan();
    let fields = &mut plan.relations.get_mut(&RELATION.relation).unwrap().fields;
    fields.insert(FieldId(32), field(7, StorageClass::Packed));
    fields.insert(FieldId(36), field(3, StorageClass::Packed));
    fields.insert(FieldId(40), field(3, StorageClass::Packed));
    let nested = Value::Record(BTreeMap::from([(
        14,
        Value::Union(
            1,
            Some(Box::new(Value::Array(vec![
                Some(Value::text(&Text::from("🧵"))),
                None,
            ]))),
        ),
    )]));
    let mut selected = field(4, StorageClass::Column);
    selected.nested_path = Some(NestedPath {
        root: FieldId(32),
        members: vec![NestedMember::RecordField { slot: 82 }],
    });
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .insert(FieldId(45), selected);
    store.install_plan(&plan).unwrap();
    store
        .write(|write| {
            for number in 0..8 {
                let mut row = row(number, GRANTED);
                let key = match number {
                    0 | 1 => None,
                    2 => Some(-0.0),
                    3 => Some(0.0),
                    4 => Some(f64::NAN),
                    _ => Some(number as f64 - 6.0),
                };
                row.fields.remove(&2);
                if let Some(key) = key {
                    row.fields.insert(2, Value::number(key));
                }
                if number == 0 {
                    let Value::Record(mut fields) = nested.clone() else {
                        unreachable!("test record")
                    };
                    fields.insert(82, Value::text(&Text::from("hoisted")));
                    row.fields.insert(32, Value::Record(fields));
                    row.fields.insert(36, Value::Bytes(vec![]));
                    row.field_labels.insert(32, WITHHELD);
                }
                write.upsert(RELATION, &row)?;
            }
            Ok(())
        })
        .unwrap();
    let check = |store: &Store| {
        let mut reader = store.reader().unwrap();
        reader
            .read(|read| {
                let asc = read.window(RELATION, window(ORDERED))?;
                let desc = read.window(
                    RELATION,
                    Window {
                        reverse: true,
                        ..window(ORDERED)
                    },
                )?;
                let absent = read.window(
                    RELATION,
                    Window {
                        prefix: &[None],
                        ..window(ORDERED)
                    },
                )?;
                let zeros = read.window(
                    RELATION,
                    Window {
                        prefix: &[Some(Value::number(0.0))],
                        ..window(ORDERED)
                    },
                )?;
                let ids = |rows: &[Row]| rows.iter().map(|row| row.id[31]).collect::<Vec<_>>();
                assert_eq!(ids(&asc), [5, 2, 3, 6, 7, 4, 0, 1]);
                assert_eq!(ids(&desc), [4, 7, 2, 3, 6, 5, 0, 1]);
                assert_eq!(ids(&absent), [0, 1]);
                assert_eq!(ids(&zeros), [2, 3, 6]);
                assert_eq!(zeros[0].fields[&2], Value::number(-0.0));
                assert_eq!(absent[0].fields[&32], nested);
                assert_eq!(absent[0].fields[&45], Value::text(&Text::from("hoisted")));
                assert_eq!(absent[0].fields[&36], Value::Bytes(vec![]));
                assert_eq!(absent[0].field_labels[&32], WITHHELD);
                assert!(!absent[0].fields.contains_key(&2));
                assert!(!absent[0].fields.contains_key(&40));
                Ok(())
            })
            .unwrap();
        let inspect = Connection::open(&path).unwrap();
        let table: String = inspect.query_row(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name LIKE 'r!_%' ESCAPE '!'",
            [], |row| row.get(0),
        ).unwrap();
        let (is_null, packed): (bool, Vec<u8>) = inspect
            .query_row(
                &format!("SELECT f_2 IS NULL, rest FROM {table} WHERE id = ?"),
                [id(0)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert!(is_null);
        assert_eq!(packed[4], 0b011);
    };
    check(&store);
    store.park().unwrap();
    check(&Store::open(&path).unwrap());
}

#[test]
fn t_store_17_migrates_layouts_and_promotes_columns_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    let mut plan = plan();
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .insert(FieldId(38), field(4, StorageClass::Packed));
    store.install_plan(&plan).unwrap();
    let mut original = row(1, GRANTED);
    original
        .fields
        .insert(38, Value::text(&Text::from("value")));
    original.expiry = Some(63);
    store
        .write(|write| write.upsert(RELATION, &original))
        .unwrap();

    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .insert(FieldId(43), field(3, StorageClass::Packed));
    store.take_work();
    store.install_plan(&plan).unwrap();
    let ddl = store.take_work();
    assert_eq!(ddl.rows_decoded, 0);
    let mut reader = store.reader().unwrap();
    assert_eq!(
        reader
            .read(|read| read.window(RELATION, window(ORDERED)))
            .unwrap(),
        [original.clone()]
    );

    drop(reader);
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    let mut reader = store.reader().unwrap();
    assert_eq!(
        reader
            .read(|read| read.window(RELATION, window(ORDERED)))
            .unwrap(),
        [original.clone()],
    );

    let promoted = Index::Declared(123);
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    relation.indexes.insert(
        SearchIndexId(123),
        IndexDef::Ordered {
            keys: vec![OrderKey {
                column: OrderColumn::Field { field: FieldId(38) },
                direction: Direction::Descending,
            }],
        },
    );
    assert!(store.install_plan(&plan).is_err());
    assert_eq!(
        reader
            .read(|read| read.window(RELATION, window(ORDERED)))
            .unwrap(),
        [original.clone()]
    );
    store
        .install_plan_with_visibility(&plan, |key, index, row| {
            assert_eq!((key, index, row.id), (RELATION, promoted, id(1)));
            Ok(GRANTED)
        })
        .unwrap();
    original.visibility.insert(promoted, GRANTED);
    let check = |reader: &mut Reader| {
        let prefix = [Some(Value::text(&Text::from("value")))];
        assert_eq!(
            reader
                .read(|read| read.window(
                    RELATION,
                    Window {
                        prefix: &prefix,
                        ..window(promoted)
                    }
                ))
                .unwrap(),
            [original.clone()]
        );
    };
    check(&mut reader);
    assert_eq!(
        store
            .write(|write| write.expiring(RELATION, 63, 1))
            .unwrap(),
        [id(1)]
    );
    drop(reader);
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    check(&mut store.reader().unwrap());
    assert_eq!(
        store
            .write(|write| write.expiring(RELATION, 63, 1))
            .unwrap(),
        [id(1)]
    );
}

#[test]
fn t_store_23_repeated_edits_do_not_rewrite_large_payloads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    let mut plan = plan();
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .insert(FieldId(80), field(3, StorageClass::Packed));
    store.install_plan(&plan).unwrap();
    let control_path = dir.path().join("control");
    let mut control = Store::open(&control_path).unwrap();
    control.install_plan(&plan).unwrap();
    let large = Value::Bytes(vec![127; 16 * 1024]);
    let mut row = row(1, GRANTED);
    let mut control_row = row.clone();
    control_row.fields.insert(80, Value::Bytes(vec![127; 32]));
    row.fields.insert(80, large.clone());
    let hidden = Row {
        id: id(2),
        visibility: row.visibility.keys().map(|&key| (key, WITHHELD)).collect(),
        ..row.clone()
    };
    store
        .write(|tx| {
            tx.upsert(RELATION, &row)?;
            tx.upsert(RELATION, &hidden)
        })
        .unwrap();
    control
        .write(|tx| {
            tx.upsert(RELATION, &control_row)?;
            tx.upsert(
                RELATION,
                &Row {
                    fields: control_row.fields.clone(),
                    ..hidden.clone()
                },
            )
        })
        .unwrap();
    let check = |store: &Store| {
        let mut reader = store.reader().unwrap();
        let rows = reader
            .read(|read| read.window(RELATION, window(ORDERED)))
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].fields[&80], large);
        let inspect = Connection::open(&path).unwrap();
        assert_eq!(
            inspect
                .query_row("SELECT refs, length(bytes) FROM blobs", [], |r| Ok((
                    r.get::<_, u32>(0)?,
                    r.get::<_, u32>(1)?
                )))
                .unwrap(),
            (2, 16 * 1024)
        );
    };
    for epoch in 0..2 {
        check(&store);
        for revision in 1..=500 {
            row.version = epoch * 500 + revision;
            control_row.version = row.version;
            store.take_work();
            control.take_work();
            store.write(|tx| tx.upsert(RELATION, &row)).unwrap();
            control
                .write(|tx| tx.upsert(RELATION, &control_row))
                .unwrap();
            let work = store.take_work();
            let control_work = control.take_work();
            assert_eq!(work.rows_written, 1);
            assert_eq!(work.transactions, 1);
            assert!(work.syncs >= 1);
            // One connection may be starting a fresh WAL, adding its 32-byte header.
            assert!(
                work.bytes_written <= control_work.bytes_written + 32,
                "{work:?} versus {control_work:?}"
            );
        }
        store.park().unwrap();
        control.park().unwrap();
        store = Store::open(&path).unwrap();
        control = Store::open(&control_path).unwrap();
    }
    check(&store);
    store
        .write(|tx| {
            assert!(tx.delete(RELATION, &row.id)?);
            assert!(tx.delete(RELATION, &hidden.id)?);
            Ok(())
        })
        .unwrap();
    store.park().unwrap();
    let store = Store::open(path).unwrap();
    assert!(
        store
            .reader()
            .unwrap()
            .read(|read| read.window(RELATION, window(ORDERED)))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn t_store_7_full_durability_settings_and_observed_sync_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    store.park().unwrap();
    for version in [1, 2] {
        let mut store = Store::open(&path).unwrap();
        let mut row = row(0, GRANTED);
        row.version = version;
        store.write(|tx| tx.upsert(RELATION, &row)).unwrap();
        let work = store.take_work();
        assert!(work.syncs >= 1);
        #[cfg(target_os = "macos")]
        assert!(work.full_syncs >= 1);
        assert!(work.bytes_written > 0);
        let mut reader = store.reader().unwrap();
        assert_eq!(
            reader
                .read(|r| r.window(RELATION, window(ORDERED)))
                .unwrap(),
            [row]
        );
        drop(reader);
        store.park().unwrap();
    }
}

fn commit_with_readers(store: &mut Store, commits: u64) -> (u64, usize) {
    let stop = Arc::new(AtomicBool::new(false));
    let read_count = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Barrier::new(3));
    let max_wal = thread::scope(|scope| {
        for _ in 0..2 {
            let mut reader = store.reader().unwrap();
            let (stop, read_count, started) = (stop.clone(), read_count.clone(), started.clone());
            scope.spawn(move || {
                let read_request = |snapshot: &commonfabric_core_store::binding::Snapshot<'_>| {
                    let before = snapshot.window(RELATION, window(ORDERED))?;
                    let owned = snapshot.window(RELATION, window(Index::Owner))?;
                    assert_eq!(before, owned);
                    Ok(())
                };
                reader
                    .read(|snapshot| {
                        read_request(snapshot)?;
                        started.wait();
                        read_request(snapshot)
                    })
                    .unwrap();
                while !stop.load(Ordering::Acquire) {
                    reader.read(read_request).unwrap();
                    read_count.fetch_add(1, Ordering::Relaxed);
                }
            });
        }
        started.wait();
        let mut max = 0;
        let mut written = 0;
        let result = (|| -> commonfabric_core_store::binding::Result<()> {
            for _ in 0..commits {
                let mut row = row(1, GRANTED);
                row.version = written + 1;
                store.write(|tx| tx.upsert(RELATION, &row))?;
                written += 1;
                max = max.max(store.wal_bytes()?);
                if written % 10_000 == 0 {
                    println!("{written}/{commits} commits, peak WAL {max} bytes");
                }
                if max > store.wal_bound_bytes() {
                    break;
                }
            }
            Ok(())
        })();
        stop.store(true, Ordering::Release);
        result.unwrap();
        assert_eq!(written as u64, commits, "WAL high water {max}");
        max
    });
    (max_wal, read_count.load(Ordering::Relaxed))
}

fn verify_wal(commits: u64) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    store
        .write(|tx| tx.upsert(RELATION, &row(1, GRANTED)))
        .unwrap();
    for count in [commits, 350] {
        let (bytes, requests) = commit_with_readers(&mut store, count);
        assert!(bytes <= store.wal_bound_bytes(), "{bytes} WAL bytes");
        assert!(requests >= 2, "{requests} completed requests");
        assert!(store.take_checkpoint_work().unwrap().syncs > 0);
        println!(
            "{count} commits, {requests} read requests, peak WAL {bytes} of {} bytes",
            store.wal_bound_bytes()
        );
        store.park().unwrap();
        store = Store::open(&path).unwrap();
        let mut reader = store.reader().unwrap();
        let rows = reader
            .read(|read| read.window(RELATION, window(ORDERED)))
            .unwrap();
        assert_eq!(rows[0].version, count as i64);
    }
}

#[test]
fn t_store_8_bounded_wal_with_readers_and_reopen() {
    verify_wal(500);
}

#[test]
#[ignore = "Exercises 100,000 durable commits with concurrent readers"]
fn t_store_8_stress_100000_commits() {
    verify_wal(100_000);
}
