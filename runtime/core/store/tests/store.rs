#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Barrier,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};
#[cfg(feature = "test-support")]
use std::{sync::mpsc, time::Duration};

use commonfabric_core_ir::plan::{
    Direction, ExecutablePlan, FieldDef, FieldId, FieldType, Header, IndexDef, InterfaceId,
    LineageId, NestedMember, NestedPath, OrderColumn, OrderKey, ProfileHash, RefKind, RelationDef,
    RelationId, RelationSource, RowKind, Scope, SearchIndexId, StorageClass, TypeDef, TypeId,
    encode_executable, executable_hash,
};
use commonfabric_core_oplib::text::Text;
#[cfg(feature = "test-support")]
use commonfabric_core_store::binding::COMMIT_PAGES;
use commonfabric_core_store::{
    binding::{self, Error, Reader, ReferenceLabels, Row, RowLabels, Store, Window},
    image::Cursor,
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

#[test]
fn a_reader_keeps_positions_only_at_the_same_read_mark() -> binding::Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("positions");
    let mut store = Store::open(&path)?;
    let mut reader = store.reader()?;
    let other = Connection::open(&path)?;
    let head = reader.read(|s| s.image_positions())?;
    reader.take_work();
    reader.read(|s| {
        assert_eq!(s.image_positions()?, head);
        other.execute("INSERT INTO partitions VALUES(7, zeroblob(32), 9)", [])?;
        assert_eq!(s.image_positions()?, head);
        Ok(())
    })?;
    assert_eq!(reader.take_work().rows_read, 0);
    let next = reader.read(|s| s.image_positions())?;
    assert_eq!(next.batch, head.batch);
    assert_eq!(next.partitions.get(&7), Some(&9));
    store.write(|_| Ok(()))?;
    reader.take_work();
    assert_eq!(reader.read(|s| s.image_positions())?, next);
    assert!(reader.take_work().rows_read > 1);
    Ok(())
}

#[test]
fn an_external_commit_leaves_an_older_snapshot_private() -> binding::Result<()> {
    use std::cell::RefCell;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("epochs");
    let store = Store::open(&path)?;
    let other = Connection::open(&path)?;
    let reader = RefCell::new(store.reader()?);
    let epoch = || reader.borrow_mut().read(|s| Ok(s.stable_epoch())).unwrap();
    let before = epoch().unwrap();
    store.reader()?.read(|older| {
        assert_eq!(older.stable_epoch(), Some(before));
        other.execute("INSERT INTO meta VALUES ('marker', X'01')", [])?;
        let after = Reader::with_snapshot(&reader, 0, || {
            let after = epoch().unwrap();
            assert_ne!(after, before);
            assert_eq!(epoch(), Some(after));
            after
        })?;
        assert_eq!(older.stable_epoch(), None);
        assert_eq!(epoch(), Some(after));
        Ok(())
    })
}

#[test]
fn a_pinned_reader_shares_one_catalog_and_instance_until_its_snapshot_ends() {
    use commonfabric_core_ir::{identity::Id, plan::PlanHash};
    use commonfabric_core_store::instances::Instance;
    use std::cell::RefCell;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("catalog");
    let mut store = Store::open(&path).unwrap();
    store.prepare_instances().unwrap();
    let id = Id::from_bytes([3; 32]);
    let root = Instance {
        id,
        plan: PlanHash([4; 32]),
        lineage: LINEAGE,
        owner: None,
    };
    store.write(|w| w.install_root_candidate(root)).unwrap();
    let reader = RefCell::new(store.reader().unwrap());
    let read = || {
        reader
            .borrow_mut()
            .read(|s| Ok((s.instance(id)?, s.instance_label(id)?, s.relations())))
            .unwrap()
    };
    assert_eq!(read(), (Some(root), None, vec![]));
    reader.borrow().take_work();
    let other = Connection::open(&path).unwrap();
    let next = Instance {
        plan: PlanHash([5; 32]),
        ..root
    };
    Reader::with_snapshot(&reader, 42, || {
        for _ in 0..10 {
            assert_eq!(read(), (Some(root), None, vec![]));
        }
        assert_eq!(reader.borrow().take_work().rows_read, 0);
        other
            .execute("UPDATE instances SET plan=?", [next.plan.0])
            .unwrap();
        other
            .execute("INSERT INTO instance_labels VALUES (?,7)", [id.as_bytes()])
            .unwrap();
        store.install_plan(&plan()).unwrap();
        assert_eq!(read(), (Some(root), None, vec![]));
    })
    .unwrap();
    assert_eq!(read(), (Some(next), Some(7), vec![RELATION]));
    store.take_work();
    assert_eq!(store.instance_label(id).unwrap(), Some(7));
    assert_eq!(store.take_work().rows_read, 1);
    other.execute("DELETE FROM instance_labels", []).unwrap();
    assert_eq!(store.instance_label(id).unwrap(), None);
    assert_eq!(store.take_work().rows_read, 0);
    other.execute("DELETE FROM instances", []).unwrap();
    assert_eq!(read(), (None, None, vec![RELATION]));
    other
        .execute_batch("BEGIN; DELETE FROM relation_schema; CREATE TABLE migrated(x); COMMIT;")
        .unwrap();
    assert_eq!(read().2, vec![]);
}

#[test]
fn image_counters_read_one_row_and_reject_malformed_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("positions");
    let store = Store::open(&path).unwrap();
    let other = Connection::open(&path).unwrap();
    for (key, n) in [("generation", 3u64), ("batch", 42), ("space_position", 19)] {
        other
            .execute(
                "INSERT OR REPLACE INTO meta VALUES (?,?)",
                rusqlite::params![key, n.to_le_bytes()],
            )
            .unwrap();
    }
    let mut reader = store.reader().unwrap();
    reader
        .read(|s| {
            let positions = s.image_positions()?;
            assert_eq!(
                (
                    positions.generation,
                    positions.batch,
                    positions.space_position
                ),
                (3, 42, 19)
            );
            Ok(())
        })
        .unwrap();
    // One row for both snapshot versions and one for the counters, even
    // on the first read of the catalog.
    assert_eq!(reader.take_work().rows_read, 2);
    reader.read(|s| s.image_positions()).unwrap();
    assert_eq!(reader.take_work().rows_read, 0);
    store.take_work();
    let (generation, batch, _) = store.plan_cache_position().unwrap();
    assert_eq!((generation, batch), (3, 42));
    assert_eq!(store.take_work().rows_read, 1);
    other
        .execute("UPDATE meta SET v=x'00' WHERE k='batch'", [])
        .unwrap();
    assert!(reader.read(|s| s.image_positions()).is_err());
    assert!(store.plan_cache_position().is_err());
}

fn relation_table(inspect: &Connection) -> String {
    inspect
        .query_row(
            "SELECT name FROM sqlite_schema WHERE type = 'table' AND name LIKE 'r!_%' ESCAPE '!'",
            [],
            |row| row.get(0),
        )
        .unwrap()
}

fn blob_count(inspect: &Connection) -> u64 {
    inspect
        .query_row("SELECT count(*) FROM blobs", [], |row| row.get(0))
        .unwrap()
}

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
            TypeDef::Array { element: TypeId(8) },
            TypeDef::Union {
                cases: BTreeMap::from([(1, TypeId(5))]),
            },
            TypeDef::Record {
                fields: BTreeMap::from([(14, field_type(6)), (82, field_type(4))]),
            },
            TypeDef::Optional { value: TypeId(4) },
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

#[test]
fn a_loaded_collection_needs_no_sql_count_for_its_tracked_owner() -> binding::Result<()> {
    use commonfabric_core_store::{
        image::{FieldKind, MemoryImage, RelationColumnSpec},
        schema::key::Kind,
    };

    let mut store = Store::open_in_memory()?;
    store.install_plan(&plan())?;
    store.write(|writer| {
        for n in 1..=2000 {
            writer.upsert(RELATION, &row(n, GRANTED))?;
        }
        writer.upsert(
            RELATION,
            &Row {
                owner: id(98),
                ..row(2001, WITHHELD)
            },
        )
    })?;
    let mut image = MemoryImage::new(store.read(|s| s.image_positions())?);
    let columns = RelationColumnSpec {
        fields: [
            (2, FieldKind::Value(Kind::Number)),
            (25, FieldKind::Ref(RELATION)),
        ]
        .into(),
        indexes: store.image_indexes(RELATION)?,
    };
    let (unloaded, scan) =
        store.read_counted(|s| s.collection_len_in(image.sequenced(), RELATION, &id(99)))?;
    assert_eq!(unloaded, 2000);
    store.read(|s| image.load_relation(s, RELATION, &columns))?;
    let count = |owner| {
        store.read_counted(|s| s.collection_len_in(image.sequenced(), RELATION, &id(owner)))
    };
    // Reading another owner also displaces the store's single saved count.
    assert_eq!(count(98)?.0, 1);
    let (_, empty) = store.read_counted(|_| Ok(()))?;
    let (loaded, work) = count(99)?;
    assert_eq!(loaded, unloaded);
    assert_eq!(work.rows_read, empty.rows_read);
    assert_eq!(work.read_steps, empty.read_steps);
    assert!(scan.read_steps > work.read_steps + 2000);
    Ok(())
}

/// The stored rows include the whole header, even for a row the viewer
/// cannot read. A different owner or snapshot needs its own scan.
#[test]
fn a_collection_scan_follows_the_reader_and_its_snapshot() -> binding::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("collection");
    let mut store = Store::open(&path)?;
    store.install_plan(&plan())?;
    let scope = binding::RowScope::space(id(99));
    let scan = |s: &binding::Snapshot<'_>| {
        let mut rows = vec![];
        s.scan_collection(RELATION, scope, |batch| {
            rows.extend(batch);
            Ok(())
        })?;
        Ok(rows)
    };
    let first = row(1, GRANTED);
    let second = row(2, WITHHELD);
    store.write(|w| {
        w.upsert(RELATION, &second)?;
        w.upsert(RELATION, &first)?;
        w.upsert(
            RELATION,
            &Row {
                owner: id(98),
                ..row(3, GRANTED)
            },
        )
    })?;
    let mut reader = store.reader()?;
    let expected = reader.read(|s| s.scan_relation(RELATION))?;
    assert_eq!(reader.read(scan)?, expected[..2]);
    reader.take_work();
    assert_eq!(reader.read(scan)?, expected[..2]);
    assert_eq!(reader.take_work().rows_decoded, 0);
    let mut other = store.reader()?;
    assert_eq!(other.read(scan)?, expected[..2]);
    assert_eq!(other.take_work().rows_decoded, 2);
    other.read(|s| {
        s.scan_collection(RELATION, binding::RowScope::space(id(98)), |batch| {
            assert_eq!(batch, expected[2..]);
            Ok(())
        })
    })?;
    reader.read(|older| {
        assert_eq!(scan(older)?, expected[..2]);
        store.write(|w| {
            w.upsert(
                RELATION,
                &Row {
                    version: 2,
                    ..row(1, WITHHELD)
                },
            )
        })?;
        assert_eq!(scan(older)?, expected[..2]);
        Ok(())
    })?;
    let replaced = reader.read(scan)?;
    assert_eq!(replaced[0].version, 2);
    assert_eq!(replaced[0].labels.existence, WITHHELD);
    let outside = Connection::open(&path)?;
    let table = relation_table(&outside);
    outside.execute(
        &format!("UPDATE {table} SET version=3 WHERE id=?"),
        [first.id],
    )?;
    assert_eq!(reader.read(scan)?[0].version, 3);
    Ok(())
}

/// The observer and the shared image need every row, in key order. Only
/// a complete collection from the same read mark can supply them.
#[test]
fn a_collection_supplies_the_image_only_when_it_covers_the_table() -> binding::Result<()> {
    use commonfabric_core_store::{
        binding::{RowScope, ScanBatch},
        image::{FieldKind, MemoryImage, RelationColumnSpec},
        schema::key::Kind,
    };
    for (count, sibling, decoded) in [(100, false, 0), (100, true, 101), (513, false, 513)] {
        let dir = tempfile::tempdir()?;
        let mut store = Store::open(dir.path().join("promotion"))?;
        store.install_plan(&plan())?;
        store.write(|w| {
            for n in 1..=count {
                w.upsert(
                    RELATION,
                    &row(n, if n % 2 == 0 { GRANTED } else { WITHHELD }),
                )?;
            }
            if sibling {
                w.upsert(
                    RELATION,
                    &Row {
                        owner: id(98),
                        ..row(count + 1, WITHHELD)
                    },
                )?;
            }
            Ok(())
        })?;
        let image = MemoryImage::new(store.read(|s| s.image_positions())?);
        let spec = RelationColumnSpec {
            fields: [
                (2, FieldKind::Value(Kind::Number)),
                (25, FieldKind::Ref(RELATION)),
            ]
            .into(),
            indexes: store.image_indexes(RELATION)?,
        };
        let expected = store.read(|s| s.scan_relation(RELATION))?;
        let scan = |s: &binding::Snapshot<'_>| {
            let mut n = 0;
            s.scan_collection(RELATION, RowScope::space(id(99)), |batch| {
                n += batch.len();
                Ok(())
            })?;
            Ok(n)
        };
        assert_eq!(store.read(scan)?, count as usize);
        assert_eq!(store.read(scan)?, count as usize);
        let mut headers = vec![];
        let mut rows = vec![];
        let ((head, loaded), work) = store.read_counted(|s| {
            s.load_inline(
                &image.accounting(),
                RELATION,
                &spec,
                |_| false,
                |batch| match batch {
                    ScanBatch::Headers(iter) => headers.extend(iter),
                    ScanBatch::Rows(batch) => rows.extend_from_slice(batch),
                },
            )
        })?;
        assert_eq!(work.rows_decoded, decoded);
        assert_eq!(work.hydration_rows, decoded);
        assert_eq!(&head, image.sequenced().positions());
        assert_eq!(rows, expected);
        assert!(
            headers
                .into_iter()
                .eq(expected.iter().map(|r| (r.id, r.partition, r.owner)))
        );
        assert_eq!(loaded.slots().count(), expected.len());
        for row in expected {
            assert_eq!(loaded.row(loaded.slot(&row.id).unwrap()), Some(row.into()));
        }
    }
    Ok(())
}

#[test]
fn a_collection_window_rechecks_the_page_before_reusing_stored_rows() -> binding::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path().join("window"))?;
    store.install_plan(&plan())?;
    let owner = binding::RowScope::space(id(99));
    store.write(|w| {
        let mut expiring = row(1, GRANTED);
        expiring.expiry = Some(commonfabric_core_store::TimestampSecs(12));
        w.upsert(RELATION, &expiring)?;
        w.upsert(RELATION, &row(2, GRANTED))?;
        w.upsert(RELATION, &row(3, WITHHELD))
    })?;
    let page = |now| {
        store.read_counted(|s| {
            let ids = s.scoped_window_ids(RELATION, window(ORDERED), now, Some(owner))?;
            ids.into_iter()
                .map(|(key, _)| s.page_row(RELATION, &key))
                .collect::<binding::Result<Vec<_>>>()
        })
    };
    let (expected, first) = page(12)?;
    assert_eq!(expected.len(), 2);
    assert_eq!(first.rows_decoded, 2);
    let (next, repeat) = page(12)?;
    assert_eq!(next, expected);
    assert_eq!(repeat.rows_decoded, 0);
    assert_eq!(page(13)?.0, expected[1..]);
    let (_, outside) = store.read_counted(|s| {
        s.page_row(RELATION, &id(3))?;
        s.page_row(RELATION, &id(3))
    })?;
    assert_eq!(outside.rows_decoded, 2);
    store.write(|w| {
        w.upsert(
            RELATION,
            &Row {
                version: 2,
                ..row(2, GRANTED)
            },
        )
    })?;
    let (replacement, current) = store.read_counted(|s| {
        s.scoped_window_ids(RELATION, window(ORDERED), 12, Some(owner))?;
        s.page_row(RELATION, &id(2))
    })?;
    assert_eq!(current.rows_decoded, 1);
    assert_eq!(replacement.unwrap().version, 2);
    Ok(())
}

#[test]
fn a_collection_does_not_retain_a_failed_scan_or_an_oversized_value() -> binding::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path().join("bounds"))?;
    let mut plan = plan();
    let fields = &mut plan.relations.get_mut(&RELATION.relation).unwrap().fields;
    fields.insert(FieldId(80), field(3, StorageClass::Packed));
    store.install_plan(&plan)?;
    let mut small = row(1, GRANTED);
    small.fields.insert(80, Value::Bytes(vec![0; 1024]));
    store.write(|w| w.upsert(RELATION, &small))?;
    let owner = binding::RowScope::space(id(99));
    let scan = |s: &binding::Snapshot<'_>| s.scan_collection(RELATION, owner, |_| Ok(()));
    store.read(|s| {
        assert!(
            s.scan_collection(RELATION, owner, |_| Err(Error::Format("Rejected batch")))
                .is_err()
        );
        Ok(())
    })?;
    assert_eq!(store.read_counted(scan)?.1.rows_decoded, 1);
    assert_eq!(store.read_counted(scan)?.1.rows_decoded, 0);
    small.fields.insert(80, Value::Bytes(vec![0; 1024 * 1024]));
    store.write(|w| w.upsert(RELATION, &small))?;
    for _ in 0..2 {
        assert_eq!(store.read_counted(scan)?.1.rows_decoded, 1);
    }
    Ok(())
}

#[test]
fn repeated_collection_reads_seek_once_per_snapshot() -> binding::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut store = Store::open(dir.path().join("pages"))?;
    store.install_plan(&plan())?;
    store.write(|writer| {
        for n in 1..=100 {
            writer.upsert(RELATION, &row(n, GRANTED))?;
        }
        writer.upsert(RELATION, &row(101, WITHHELD))?;
        writer.upsert(
            RELATION,
            &Row {
                owner: id(98),
                ..row(102, GRANTED)
            },
        )
    })?;

    let owner = id(99);
    let read = |s: &binding::Snapshot<'_>| {
        Ok((
            s.collection_len(RELATION, binding::RowScope::space(owner))?,
            s.scoped_window_ids(
                RELATION,
                window(ORDERED),
                12,
                Some(binding::RowScope::space(owner)),
            )?,
        ))
    };
    let expected = (101, (1..=50).map(|n| (id(n), 0)).collect::<Vec<_>>());
    let mut readers = (0..10)
        .map(|_| store.reader())
        .collect::<binding::Result<Vec<_>>>()?;
    for reader in &mut readers {
        reader.read(|_| Ok(()))?;
        reader.take_work();
    }
    thread::scope(|scope| {
        for reader in &mut readers {
            scope.spawn(|| assert_eq!(reader.read(read).unwrap(), expected));
        }
    });
    let mut work = binding::Work::default();
    for reader in &readers {
        work += reader.take_work();
    }
    // One count and fifty IDs.
    assert_eq!(work.rows_read, 51, "{work:?}");
    assert!(work.read_steps < 1_300, "{work:?}");

    let mut reader = readers.pop().unwrap();
    readers[0].read(|pinned| {
        assert_eq!(read(pinned)?, expected);
        store.write(|writer| {
            writer.delete(RELATION, &id(1))?;
            writer.upsert(
                RELATION,
                &Row {
                    expiry: Some(commonfabric_core_store::TimestampSecs(12)),
                    ..row(2, GRANTED)
                },
            )
        })?;
        let (count, ids) = reader.read(read)?;
        assert_eq!(count, 100);
        assert_eq!(ids[0], (id(2), 0));
        assert_eq!(read(pinned)?, expected);
        Ok(())
    })?;
    let (count, ids) = reader.read(read)?;
    assert_eq!(count, 100);
    assert_eq!(ids[0], (id(2), 0));
    reader.read(|s| {
        let page = |window: Window<'_>, now, who| {
            s.scoped_window_ids(RELATION, window, now, Some(binding::RowScope::space(who)))
        };
        assert_eq!(page(window(ORDERED), 13, owner)?[0], (id(3), 0));
        assert_eq!(page(window(ORDERED), 12, owner)?, ids);
        let filtered = Window {
            prefix: &[Some(Value::number(72.0))],
            ..window(ORDERED)
        };
        assert_eq!(page(filtered, 12, owner)?, [(id(72), 0)]);
        let one = Window {
            limit: 1,
            ..window(ORDERED)
        };
        assert_eq!(page(one, 12, owner)?, [(id(2), 0)]);
        let reverse = Window {
            limit: 1,
            reverse: true,
            ..window(ORDERED)
        };
        assert_eq!(page(reverse, 12, owner)?, [(id(100), 0)]);
        let private = Window {
            class: WITHHELD,
            ..window(ORDERED)
        };
        assert_eq!(page(private, 12, owner)?, [(id(101), 0)]);
        assert_eq!(page(window(ORDERED), 12, owner)?, ids);
        assert_eq!(
            s.collection_len(RELATION, binding::RowScope::space(id(98)))?,
            1
        );
        assert_eq!(page(window(ORDERED), 12, id(98))?, [(id(102), 0)]);
        Ok(())
    })
}

#[test]
fn a_deferred_read_cannot_reuse_the_previous_writer_collection() -> binding::Result<()> {
    use std::cell::RefCell;

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("deferred");
    let mut store = Store::open(&path)?;
    store.install_plan(&plan())?;
    store.write(|writer| writer.upsert(RELATION, &row(1, GRANTED)))?;
    let reader = RefCell::new(store.reader()?);
    let read = || {
        reader.borrow_mut().read(|s| {
            Ok((
                s.collection_len(RELATION, binding::RowScope::space(id(99)))?,
                s.scoped_window_ids(
                    RELATION,
                    window(ORDERED),
                    12,
                    Some(binding::RowScope::space(id(99))),
                )?,
            ))
        })
    };
    assert_eq!(read()?, (1, vec![(id(1), 0)]));
    Reader::with_snapshot(&reader, 12, || {
        drop(store);
        let mut next = Store::open(&path)?;
        next.write(|writer| writer.delete(RELATION, &id(1)))?;
        assert_eq!(read()?, (0, vec![]));
        Ok(())
    })?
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
        assert_eq!(work.rows_read, 50, "{work:?}");
        assert!((1..=70).contains(&work.pages_read), "{work:?}");
        assert!(work.read_steps < 4_000, "{work:?}");
        assert_eq!(work.read_sorts, 0, "{work:?}");
    }
}

#[test]
fn a_group_read_can_end_between_index_lookups() -> binding::Result<()> {
    use binding::groups::{Groups, Range};
    use rusqlite::ErrorCode::OperationInterrupted;

    let mut plan = plan();
    let indexes = &mut plan.relations.get_mut(&RELATION.relation).unwrap().indexes;
    let ascending = |column| OrderKey {
        column,
        direction: Direction::Ascending,
    };
    let mut keys = vec![
        ascending(OrderColumn::Field { field: FieldId(2) }),
        ascending(OrderColumn::InputOrder),
        ascending(OrderColumn::RowIdentity),
    ];
    indexes.insert(SearchIndexId(17), IndexDef::Ordered { keys: keys.clone() });
    keys.insert(0, ascending(OrderColumn::Field { field: FieldId(25) }));
    indexes.insert(SearchIndexId(18), IndexDef::Ordered { keys });
    let mut store = Store::open_in_memory()?;
    store.install_plan(&plan)?;
    let mut item = row(1, GRANTED);
    let groups = Groups {
        relation: RELATION,
        grouped: Index::Declared(18),
        ordered: ORDERED,
        scope: binding::RowScope::space(item.owner),
        time: 0,
    };
    item.visibility.insert(groups.grouped, GRANTED);
    store.write(|write| write.upsert(RELATION, &item))?;
    let mut reader = store.reader()?;
    reader.read(|snapshot| {
        // Leave after finding the classes and before probing their ranks.
        let left = Arc::new(AtomicBool::new(false));
        let answer = left.clone();
        let ranks = binding::read_unless(
            move || answer.load(Ordering::Relaxed),
            || {
                groups.ordered_ranks(snapshot, |_| {
                    left.store(true, Ordering::Relaxed);
                    true
                })
            },
        );
        assert!(matches!(ranks, Err(Error::Sqlite(e)) if e.sqlite_error_code() == Some(OperationInterrupted)));
        let entries = binding::read_unless(
            || true,
            || groups.entries(snapshot, GRANTED, Range::Row(&item.id), |_| panic!("delivered after departure")),
        );
        assert!(matches!(entries, Err(Error::Sqlite(e)) if e.sqlite_error_code() == Some(OperationInterrupted)));

        // The same snapshot can still answer a different read.
        assert!(groups.ordered_ranks(snapshot, |_| true)?);
        let mut found = Vec::new();
        groups.entries(snapshot, GRANTED, Range::Order, |entry| {
            found.push(entry.position.2);
            Ok(true)
        })?;
        assert_eq!(found, [item.id]);
        Ok(())
    })
}

#[test]
fn t_store_9_window_stays_proportional_to_50_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = plan();
    let IndexDef::Ordered { keys } = plan
        .relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .indexes
        .get_mut(&SearchIndexId(17))
        .unwrap()
    else {
        unreachable!("ordered fixture")
    };
    keys.push(OrderKey {
        column: OrderColumn::RowIdentity,
        direction: Direction::Ascending,
    });
    for size in [100_u64, 1_000, 10_000] {
        let path = dir.path().join(size.to_string());
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&plan).unwrap();
        for start in (0..size).step_by(128) {
            store
                .write(|write| {
                    for number in start..size.min(start + 128) {
                        let mut row = row(number, GRANTED);
                        if number % 2 == 0 {
                            row.fields.insert(2, Value::number(4.0));
                        } else {
                            row.fields.remove(&2);
                        }
                        write.upsert(RELATION, &row)?;
                    }
                    Ok(())
                })
                .unwrap();
        }

        let check = |store: &Store| {
            for (prefix, parity) in [
                (&[][..], Some(0)),
                (&[Some(Value::number(4.0))][..], Some(0)),
                (&[None][..], Some(1)),
                (&[Some(Value::number(5.0))][..], None),
            ] {
                for reverse in [false, true] {
                    let mut reader = store.reader().unwrap();
                    reader.read(|_| Ok(())).unwrap();
                    reader.take_work();
                    let rows = reader
                        .read(|snapshot| {
                            snapshot.window(
                                RELATION,
                                Window {
                                    prefix,
                                    reverse,
                                    ..window(ORDERED)
                                },
                            )
                        })
                        .unwrap();
                    let expected = parity.map_or_else(Vec::new, |parity| {
                        (0..50)
                            .map(|step| {
                                id(if reverse {
                                    size - 2 - step * 2
                                } else {
                                    step * 2
                                } + parity)
                            })
                            .collect()
                    });
                    assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), expected);
                    let work = reader.take_work();
                    let n = expected.len() as u64;
                    assert_eq!((work.rows_read, work.rows_decoded), (n, n), "{work:?}");
                    assert!((1..=n + 12).contains(&work.pages_read), "{work:?}");
                    assert!(work.bytes_read > 0, "{work:?}");
                    assert!(work.read_steps < 100 + n * 80, "{work:?}");
                    assert_eq!(work.read_sorts, 0, "{work:?}");
                }
            }
        };
        check(&store);
        store.park().unwrap();
        check(&Store::open(&path).unwrap());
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
    for start in (0..5_050).step_by(128) {
        store
            .write(|write| {
                for number in start..5_050.min(start + 128) {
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
    }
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
fn an_index_keeps_absent_null_and_a_value_apart_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut plan = plan();
    let null = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Null);
    let mut nullable = |value| {
        plan.types.push(TypeDef::Union {
            cases: [(0, null), (1, TypeId(value))].into(),
        });
        plan.types.len() as u32 - 1
    };
    // `number | null` and `string | null`.
    let columns = [(80, nullable(0)), (81, nullable(4))];
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    for (id, ty) in columns {
        let def = field(ty, StorageClass::Column);
        relation.fields.insert(FieldId(id), def);
        let keys = vec![OrderKey {
            column: OrderColumn::Field { field: FieldId(id) },
            direction: Direction::Ascending,
        }];
        let index = IndexDef::Ordered { keys };
        relation.indexes.insert(SearchIndexId(id), index);
    }
    let null = Value::Union(0, Some(Box::new(Value::Unit)));
    let some = |value| Some(Value::Union(1, Some(Box::new(value))));
    let number = |n| some(Value::number(n));
    let text = |text: &str| some(Value::text(&text.into()));
    let long = "x".repeat(600);
    let values = [
        (None, None),
        (Some(null.clone()), Some(null.clone())),
        (number(0.0), text("")),
        (number(-0.0), text("null")),
        (number(1.0), text(&long)),
    ];
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan).unwrap();
    store
        .write(|write| {
            for number in 0..500 {
                let mut row = row(number, GRANTED);
                // One row in a hundred holds each of the values. The others are 7.
                let (first, second) = match values.get(number as usize % 100) {
                    Some(values) => values.clone(),
                    None => (some(Value::number(7.0)), text("7")),
                };
                for ((id, _), value) in columns.into_iter().zip([first, second]) {
                    row.fields.extend(value.map(|value| (id, value)));
                    row.visibility.insert(Index::Declared(id), GRANTED);
                }
                write.upsert(RELATION, &row)?;
            }
            Ok(())
        })
        .unwrap();
    let check = |store: &Store| {
        for (index, key, places) in [
            (80, None, &[0][..]),
            (80, Some(null.clone()), &[1]),
            (80, number(0.0), &[2, 3]),
            (80, number(-0.0), &[2, 3]),
            (80, number(1.0), &[4]),
            (80, number(2.0), &[]),
            (81, None, &[0]),
            (81, Some(null.clone()), &[1]),
            (81, text(""), &[2]),
            (81, text("null"), &[3]),
            (81, text(&long), &[4]),
            (81, text("0"), &[]),
        ] {
            let mut reader = store.reader().unwrap();
            reader.read(|_| Ok(())).unwrap();
            reader.take_work();
            let prefix = [key.clone()];
            let window = Window {
                prefix: &prefix,
                ..window(Index::Declared(index))
            };
            let rows = reader.read(|s| s.window(RELATION, window)).unwrap();
            let mut found: Vec<_> = rows.iter().map(|row| row.id).collect();
            found.sort_unstable();
            let hundreds = (0..5).map(|n| n * 100);
            let expected = hundreds.flat_map(|n| places.iter().map(move |place| id(n + place)));
            let mut expected: Vec<_> = expected.collect();
            expected.sort_unstable();
            assert_eq!(found, expected, "index {index}, {key:?}");
            let work = reader.take_work();
            assert!(work.rows_read <= found.len() as u64 + 1, "{work:?}");
            assert_eq!(work.read_sorts, 0, "{work:?}");
        }
    };
    check(&store);
    store.park().unwrap();
    check(&Store::open(&path).unwrap());
}

/// A decoder range holds 512 rows.
#[test]
fn a_collection_tells_whether_it_is_longer_than_a_number_of_rows() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space.db")).unwrap();
    store.install_plan(&plan()).unwrap();
    let answers = |store: &Store| {
        store
            .read_accounted(|s| {
                let longer = [0, 511, 512].map(|rows| s.longer_than(RELATION, rows).unwrap());
                Ok((longer, s.multiple_ranges(RELATION)?))
            })
            .unwrap()
    };
    assert_eq!(answers(&store), ([false, false, false], false));
    store
        .write(|w| (0..512).try_for_each(|n| w.upsert(RELATION, &row(n, GRANTED))))
        .unwrap();
    assert_eq!(answers(&store), ([true, true, false], false));
    store
        .write(|w| w.upsert(RELATION, &row(512, GRANTED)))
        .unwrap();
    assert_eq!(answers(&store), ([true, true, true], true));
}

#[test]
fn t_store_9_a_next_page_reads_only_its_own_rows() {
    const ROWS: u64 = 600;
    let dir = tempfile::tempdir().unwrap();
    let mut plan = plan();
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    // One row in ten lacks the number, one in ten the text, and every row
    // lacks the last field.
    for (id, ty) in [(80, 0), (81, 4), (82, 0)] {
        let def = field(ty, StorageClass::Column);
        relation.fields.insert(FieldId(id), def);
    }
    // Each order names its fields and whether they descend.
    let orders = [
        vec![(80, false)],
        vec![(80, true)],
        vec![(81, false)],
        vec![(81, true)],
        vec![(82, false)],
        vec![(82, true), (80, true)],
        vec![(2, false), (80, true)],
        vec![(80, true), (81, false)],
    ];
    let indexes: Vec<_> = (40..).map(SearchIndexId).take(orders.len()).collect();
    for (&index, order) in indexes.iter().zip(&orders) {
        let key = |&(field, descending): &(u32, bool)| OrderKey {
            column: OrderColumn::Field {
                field: FieldId(field),
            },
            direction: if descending {
                Direction::Descending
            } else {
                Direction::Ascending
            },
        };
        let keys = order.iter().map(key).collect();
        relation.indexes.insert(index, IndexDef::Ordered { keys });
    }
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store.install_plan(&plan).unwrap();
    for start in (0..ROWS).step_by(50) {
        store
            .write(|write| {
                for number in start..start + 50 {
                    let mut row = row(number, GRANTED);
                    row.fields.insert(2, Value::number((number % 3) as f64));
                    if number % 10 != 0 {
                        // Several rows share a value, also across two pages.
                        row.fields.insert(80, Value::number((number % 200) as f64));
                    }
                    if number % 10 != 1 {
                        // The index holds only the start of a long text.
                        let length = if number % 4 == 0 { 200 } else { 1 };
                        let text = format!("{:03}", number % 150).repeat(length);
                        row.fields.insert(81, Value::text(&text.as_str().into()));
                    }
                    for index in &indexes {
                        row.visibility.insert(Index::Declared(index.0), GRANTED);
                    }
                    write.upsert(RELATION, &row)?;
                }
                Ok(())
            })
            .unwrap();
    }
    let mut reader = store.reader().unwrap();
    let both = [false, true];
    let reads = indexes.iter().zip(&orders);
    for ((index, order), reverse) in reads.flat_map(|read| both.map(|reverse| (read, reverse))) {
        let mut page = |limit, after: Option<&Cursor>| {
            reader.read(|_| Ok(())).unwrap();
            reader.take_work();
            let window = Window {
                limit,
                reverse,
                ..window(Index::Declared(index.0))
            };
            let rows = reader
                .read(|read| read.ordered_page(RELATION, window, after))
                .unwrap();
            let ids: Vec<_> = rows.iter().map(|(_, _, row)| row.id).collect();
            let last = rows.into_iter().last().map(|(_, cursor, _)| cursor);
            (ids, last, reader.take_work())
        };
        let (all, ..) = page(ROWS as u32 + 1, None);
        assert_eq!(all.len(), ROWS as usize);
        // The value is present in 540 rows, so a page of 20 also ends exactly
        // before the first row that lacks it.
        for size in [7, 20] {
            let (mut found, mut after, _) = page(size, None);
            while let Some(cursor) = after {
                let (ids, last, work) = page(size, Some(&cursor));
                let place = format!("{order:?}, {reverse}, {size} rows after {}", found.len());
                assert_eq!(work.read_sorts, 0, "{place}: {work:?}");
                // An order with a text key takes a seek of its own for each
                // different value of its keys, and each counts as a row read.
                let size = u64::from(size);
                assert!(work.rows_read < 4 * size + 8, "{place}: {work:?}");
                assert!(work.read_steps < 1_000 + 250 * size, "{place}: {work:?}");
                found.extend(ids);
                after = last;
            }
            assert_eq!(found, all, "{order:?}, {reverse}");
        }
    }
}

#[test]
fn t_store_9_windows_seek_past_repeated_external_keys() {
    let dir = tempfile::tempdir().unwrap();
    let mut plan = plan();
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    relation
        .fields
        .insert(FieldId(80), field(3, StorageClass::Column));
    relation.indexes.insert(
        SearchIndexId(17),
        IndexDef::Ordered {
            keys: vec![OrderKey {
                column: OrderColumn::Field { field: FieldId(80) },
                direction: Direction::Ascending,
            }],
        },
    );
    let high = vec![b'x'; 513];
    let mut low = high.clone();
    low[512] = b'A';
    for distinct in [1, 2] {
        let path = dir.path().join(distinct.to_string());
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&plan).unwrap();
        for start in (0..10_000).step_by(128) {
            store
                .write(|write| {
                    for number in start..(start + 128).min(10_000) {
                        let mut row = row(number, GRANTED);
                        let bytes = if distinct == 2 && number >= 9_980 {
                            &low
                        } else {
                            &high
                        };
                        row.fields.insert(80, Value::Bytes(bytes.clone()));
                        write.upsert(RELATION, &row)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        store.park().unwrap();
        let store = Store::open(&path).unwrap();
        for reverse in [false, true] {
            let mut reader = store.reader().unwrap();
            reader.read(|_| Ok(())).unwrap();
            reader.take_work();
            let rows = reader
                .read(|snapshot| {
                    snapshot.window(
                        RELATION,
                        Window {
                            reverse,
                            ..window(ORDERED)
                        },
                    )
                })
                .unwrap();
            let work = reader.take_work();
            let expected = if distinct == 2 && !reverse {
                (9_980..10_000).chain(0..30).map(id).collect::<Vec<_>>()
            } else {
                (0..50).map(id).collect()
            };
            assert_eq!(rows.iter().map(|row| row.id).collect::<Vec<_>>(), expected);
            assert_eq!(work.rows_decoded, 50, "{work:?}");
            assert_eq!(
                work.rows_read,
                50 + 2 * distinct,
                "50 relation rows, one index key and one blob per distinct value: {work:?}"
            );
            assert!(work.read_steps < 4_000, "{work:?}");
            assert!((1..=100).contains(&work.pages_read), "{work:?}");
            assert_eq!(work.read_sorts, 0, "{work:?}");
        }
    }
}

#[test]
fn a_row_that_is_written_again_starts_from_its_stored_fields() {
    /// A field that only a later plan has.
    const LATER: u32 = 7;
    let plan = plan();
    let relation = &plan.relations[&RELATION.relation];
    let mut stored = row(1, GRANTED);
    stored.fields.insert(LATER, Value::number(1.0));
    stored.field_labels = [(2, WITHHELD), (LATER, GRANTED)].into();
    let reference = ReferenceLabels {
        link: GRANTED,
        supplier: GRANTED,
        requirement: GRANTED,
    };
    stored.reference_labels = [(2, reference), (LATER, reference)].into();

    let mut row = stored.clone();
    row.rewrite(relation, false);
    assert_eq!(row, stored);
    row.fields.remove(&2);
    // An optional field can be stored as absent. Its label says so.
    assert_eq!([2, 25, LATER].map(|id| row.has_stored(id, true)), [true; 3]);
    assert!(!row.has_stored(2, false));

    // An event that replaces the row writes all fields that its plan has.
    let mut row = stored;
    row.rewrite(relation, true);
    assert_eq!(
        [2, 25, LATER].map(|id| row.has_stored(id, true)),
        [false, false, true]
    );
    assert_eq!(row.reference_labels, [(LATER, reference)].into());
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
        let table = relation_table(&inspect);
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
    let promoted_value = Value::text(&Text::from("value".repeat(2000).as_str()));
    original.fields.insert(38, promoted_value.clone());
    original.expiry = Some(commonfabric_core_store::TimestampSecs(63));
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
        let prefix = [Some(promoted_value.clone())];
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
fn projection_classes_are_shared_but_admission_and_expiry_belong_to_the_reader()
-> binding::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("class-reads");
    let mut store = Store::open(&path)?;
    store.install_plan(&plan())?;
    let mut first = row(1, 0);
    first.expiry = Some(commonfabric_core_store::TimestampSecs(12));
    store.write(|w| w.upsert(RELATION, &first))?;
    let mut reader = store.reader()?;
    let owner = binding::RowScope::space(first.owner);
    reader.read(|s| {
        assert!(s.projection_admitted(RELATION, owner, |_| true, |c| c == 0)?);
        assert_eq!(s.projection_classes(RELATION, ORDERED, 12, owner)?, [0]);
        Ok(())
    })?;
    reader.take_work();
    reader.read(|s| {
        assert!(!s.projection_admitted(RELATION, owner, |_| false, |c| c != 0)?);
        assert_eq!(s.projection_classes(RELATION, ORDERED, 11, owner)?, [0]);
        Ok(())
    })?;
    // The second viewer ran its own admission.
    assert_eq!(reader.take_work().rows_read, 0);
    reader.read(|s| {
        let empty = binding::RowScope {
            partition: 1,
            ..owner
        };
        assert!(s.projection_admitted(RELATION, empty, |_| true, |_| false)?);
        assert!(
            s.projection_classes(RELATION, ORDERED, 12, empty)?
                .is_empty()
        );
        assert!(
            s.projection_classes(RELATION, ORDERED, 12, binding::RowScope::space(id(98)))?
                .is_empty()
        );
        assert!(
            s.projection_classes(RELATION, ORDERED, 13, owner)?
                .is_empty()
        );
        assert_eq!(s.projection_classes(RELATION, ORDERED, 12, owner)?, [0]);
        Ok(())
    })?;
    let mut second = row(2, WITHHELD);
    second.expiry = Some(commonfabric_core_store::TimestampSecs(4));
    store.write(|w| w.upsert(RELATION, &second))?;
    reader.read(|s| {
        assert!(!s.projection_admitted(RELATION, owner, |_| true, |c| c != WITHHELD)?);
        assert_eq!(s.projection_classes(RELATION, ORDERED, 12, owner)?, [0]);
        assert_eq!(
            s.projection_classes(RELATION, ORDERED, 4, owner)?,
            [0, WITHHELD]
        );
        Ok(())
    })?;
    let other = Connection::open(&path)?;
    other.execute(&format!("DELETE FROM {}", relation_table(&other)), [])?;
    reader.read(|s| {
        assert!(
            s.projection_classes(RELATION, ORDERED, 12, owner)?
                .is_empty()
        );
        Ok(())
    })
}

#[test]
fn projection_admission_for_an_empty_owner_costs_one_seek_at_any_width() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut plan = plan();
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    for id in 43..75 {
        relation
            .fields
            .insert(FieldId(id), field(3, StorageClass::Packed));
    }
    store.install_plan(&plan).unwrap();
    let mut other = row(1, GRANTED);
    other.fields.insert(74, Value::Bytes(vec![1]));
    other.field_labels.insert(74, WITHHELD);
    store.write(|w| w.upsert(RELATION, &other)).unwrap();
    let mut reader = store.reader().unwrap();
    reader.read(|_| Ok(())).unwrap();
    let mut measure = |owner, all| {
        reader.take_work();
        let admitted = reader
            .read(|s| {
                s.projection_admitted(
                    RELATION,
                    binding::RowScope::space(id(owner)),
                    |_| all,
                    |c| c != WITHHELD,
                )
            })
            .unwrap();
        (admitted, reader.take_work())
    };
    let (admitted, narrow) = measure(42, false);
    assert!(admitted);
    let (admitted, wide) = measure(42, true);
    assert!(admitted);
    assert_eq!(wide.read_steps, narrow.read_steps);
    assert_eq!(wide.rows_read, narrow.rows_read);
    assert!(measure(99, false).0);
    assert!(!measure(99, true).0);
}

#[test]
fn adding_a_field_keeps_projection_admission_covered() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    let mut plan = plan();
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    let IndexDef::Ordered { keys } = relation.indexes.get_mut(&SearchIndexId(17)).unwrap() else {
        panic!()
    };
    keys.extend(
        [OrderColumn::InputOrder, OrderColumn::RowIdentity].map(|column| OrderKey {
            column,
            direction: Direction::Ascending,
        }),
    );
    store.install_plan(&plan).unwrap();
    store
        .write(|w| w.upsert(RELATION, &row(1, GRANTED)))
        .unwrap();
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .insert(FieldId(43), field(3, StorageClass::Packed));
    store.install_plan(&plan).unwrap();
    let mut reader = store.reader().unwrap();
    reader.take_work();
    assert!(
        reader
            .read(|s| s.projection_admitted(
                RELATION,
                binding::RowScope::space(id(99)),
                |_| true,
                |class| class != WITHHELD
            ))
            .unwrap()
    );
    let work = reader.take_work();
    assert_eq!(work.read_sorts, 0);
    let mut private = row(2, GRANTED);
    private.fields.insert(43, Value::Bytes(vec![1]));
    private.field_labels.insert(43, WITHHELD);
    store.write(|w| w.upsert(RELATION, &private)).unwrap();
    // An instance on the earlier plan does not have the field.
    for (reads, admitted) in [(43, false), (0, true)] {
        let found = reader.read(|s| {
            let reads = |field| field != 43 || reads == 43;
            s.projection_admitted(RELATION, binding::RowScope::space(id(99)), reads, |class| {
                class != WITHHELD
            })
        });
        assert_eq!(found.unwrap(), admitted);
    }
}

/// Default keys need no dictionary entries. An unknown key class refuses
/// the installation before publication.
#[test]
fn t_store_17_a_new_index_puts_rows_with_default_labels_in_the_default_class() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    let mut plan = plan();
    store.install_plan(&plan).unwrap();
    let public = (0..3).map(|n| row(n, 0)).collect::<Vec<_>>();
    store
        .write(|write| {
            for row in &public {
                write.upsert(RELATION, row)?;
            }
            Ok(())
        })
        .unwrap();
    let added = Index::Declared(124);
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .indexes
        .insert(
            SearchIndexId(124),
            IndexDef::Ordered {
                keys: vec![OrderKey {
                    column: OrderColumn::Field { field: FieldId(2) },
                    direction: Direction::Descending,
                }],
            },
        );
    store.install_plan(&plan).unwrap();
    let newest = |store: &mut Store| {
        store
            .reader()
            .unwrap()
            .read(|read| {
                read.window(
                    RELATION,
                    Window {
                        class: 0,
                        ..window(added)
                    },
                )
            })
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(newest(&mut store), [id(2), id(1), id(0)]);
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    assert_eq!(newest(&mut store), [id(2), id(1), id(0)]);

    // A row with a label of its own: a field's label enters the class of an
    // index on that field, and only the host can join the two.
    let mut labeled = row(3, 0);
    labeled.field_labels.insert(2, GRANTED);
    labeled.visibility.insert(added, GRANTED);
    store
        .write(|write| write.upsert(RELATION, &labeled))
        .unwrap();
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .indexes
        .insert(
            SearchIndexId(125),
            IndexDef::Ordered {
                keys: vec![OrderKey {
                    column: OrderColumn::Field { field: FieldId(2) },
                    direction: Direction::Ascending,
                }],
            },
        );
    assert!(store.install_plan(&plan).is_err());
}

/// The first free position counts only one owner's rows of one partition. A
/// row with no position, or one that can expire, leaves it unknown.
#[test]
fn an_append_position_follows_the_rows_of_its_owner_and_partition() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store.install_plan(&plan()).unwrap();
    let at = |number: u64, owner: u64, partition: u32, position: Option<u64>| Row {
        owner: id(owner),
        partition,
        occurrence: position.map(|position| position.to_be_bytes().to_vec()),
        ..row(number, 0)
    };
    let mut expiring = at(5, 12, 0, Some(3));
    expiring.expiry = Some(commonfabric_core_store::TimestampSecs(63));
    let rows = [
        at(0, 10, 0, Some(4)),
        at(1, 10, 0, Some(300)),
        at(2, 10, 7, Some(9)),
        at(3, 11, 0, Some(1)),
        at(4, 11, 0, None),
        expiring,
    ];
    store
        .write(|write| {
            for row in &rows {
                write.upsert(RELATION, row)?;
            }
            Ok(())
        })
        .unwrap();
    let mut reader = store.reader().unwrap();
    let mut next = |owner, partition| {
        reader
            .read(|read| read.append_position(RELATION, &id(owner), partition))
            .unwrap()
    };
    assert_eq!(next(10, 0), Some(301));
    assert_eq!(next(10, 7), Some(10));
    assert_eq!(next(13, 0), Some(0), "an owner with no rows");
    assert_eq!(next(11, 0), None, "a row has no position");
    assert_eq!(next(12, 0), None, "a row can expire");
}

/// A page may load a part of a list only while every reference in the list names
/// a row that is there, and that no clock can remove.
#[test]
fn the_references_of_a_list_resolve_until_a_row_that_they_name_is_removed() {
    let mut store = Store::open_in_memory().unwrap();
    store.install_plan(&plan()).unwrap();
    let scope = binding::RowScope::space(id(99));
    let resolve = |store: &Store, field| {
        store
            .read(|read| read.collection_references(RELATION, scope, field, RELATION, scope))
            .unwrap()
    };
    let size = |store: &Store| {
        let ids = store.read(|read| read.collection_ids(RELATION, scope));
        let len = store.read(|read| read.collection_len(RELATION, scope));
        assert_eq!(ids.unwrap().len(), len.unwrap());
        store.read(|read| read.collection_len(RELATION, scope))
    };
    // Each row names row 74.
    let rows = [1, 2, 74].map(|number| row(number, 0));
    store
        .write(|write| rows.iter().try_for_each(|row| write.upsert(RELATION, row)))
        .unwrap();
    assert!(resolve(&store, 25));
    assert!(!resolve(&store, 2), "a number is not a reference");
    assert_eq!(size(&store).unwrap(), 3);

    store
        .write(|write| write.delete(RELATION, &id(74)))
        .unwrap();
    assert!(!resolve(&store, 25));
    assert_eq!(size(&store).unwrap(), 2);

    let mut expiring = row(74, 0);
    expiring.expiry = Some(commonfabric_core_store::TimestampSecs(63));
    store
        .write(|write| write.upsert(RELATION, &expiring))
        .unwrap();
    assert!(!resolve(&store, 25), "the row can expire");
}

fn append_fallback(position: Option<u64>, expiry: Option<i64>) {
    let mut store = Store::open_in_memory().unwrap();
    store.install_plan(&plan()).unwrap();
    let mut row = row(1, 0);
    row.occurrence = position.map(|n| n.to_be_bytes().to_vec());
    row.expiry = expiry.map(commonfabric_core_store::TimestampSecs);
    store
        .write(|write| {
            write.upsert(RELATION, &row)?;
            Ok(())
        })
        .unwrap();
    assert_eq!(
        store
            .read(|s| s.append_position(RELATION, &row.owner, row.partition))
            .unwrap(),
        None
    );
}

#[test]
fn an_expiring_row_requires_a_full_append_load() {
    append_fallback(Some(3), Some(63));
}

#[test]
fn an_unpositioned_row_requires_a_full_append_load() {
    append_fallback(None, None);
}

#[test]
fn the_last_position_requires_a_full_append_load() {
    append_fallback(Some(u64::MAX), None);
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
                .query_row(
                    "SELECT refs % (1 << 60), length(bytes) FROM blobs",
                    [],
                    |r| Ok((r.get::<_, u32>(0)?, r.get::<_, u32>(1)?))
                )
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
    let store = Store::open(&path).unwrap();
    assert_eq!(blob_count(&Connection::open(&path).unwrap()), 0);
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
    let read = |store: &Store, expected: &Row| {
        let mut reader = store.reader().unwrap();
        assert_eq!(
            reader
                .read(|r| r.window(RELATION, window(ORDERED)))
                .unwrap(),
            std::slice::from_ref(expected)
        );
        let work = reader.take_work();
        assert!(work.pages_read > 0 && work.bytes_read > 0, "{work:?}");
    };
    let mut row = row(0, GRANTED);
    for version in [1, 2] {
        if version == 2 {
            read(&store, &row);
        }
        row.version = version;
        store.take_work();
        store.write(|tx| tx.upsert(RELATION, &row)).unwrap();
        let work = store.take_work();
        assert!(work.syncs >= 1 && work.bytes_written > 0, "{work:?}");
        #[cfg(target_os = "macos")]
        assert!(work.full_syncs > 0, "{work:?}");
        drop(store);
        store = Store::open(&path).unwrap();
    }
    read(&store, &row);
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

/// A copy of the log can take seconds. A small commit has room in the log until
/// the copy has ended.
#[cfg(feature = "test-support")]
#[test]
fn t_store_34_a_small_commit_does_not_wait_for_a_copy_of_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store.install_plan(&plan()).unwrap();
    let held = store.hold_log_copies_for_test().unwrap();
    store.fill_wal_for_test(COMMIT_PAGES as u32).unwrap();
    assert!(store.log_is_full().unwrap());
    let (saved, wait) = mpsc::channel();
    let release = thread::spawn(move || {
        let in_time = wait.recv_timeout(Duration::from_secs(10)).is_ok();
        drop(held);
        in_time
    });
    store
        .write(|tx| tx.upsert(RELATION, &row(1, GRANTED)))
        .unwrap();
    saved.send(()).unwrap();
    assert!(release.join().unwrap());
}

/// A copy leaves out what is committed after it has started, so a wait for one
/// that was under way does not show that the log is copied.
#[cfg(feature = "test-support")]
#[test]
fn t_store_34_a_copy_under_way_does_not_count_as_a_copy_of_the_whole_log() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store.install_plan(&plan()).unwrap();
    let held = store.hold_log_copies_for_test().unwrap();
    store.fill_wal_for_test(COMMIT_PAGES as u32).unwrap();
    assert!(store.is_copying_log());
    let (ended, wait) = mpsc::channel();
    let wait_for_copy = || {
        let ended = ended.clone();
        let copied = move |copied| ended.send(copied).unwrap();
        store.copy_log(copied).unwrap();
    };
    wait_for_copy();
    drop(held);
    assert!(!wait.recv_timeout(Duration::from_secs(60)).unwrap());
    assert!(!store.is_copying_log());
    wait_for_copy();
    assert!(wait.recv_timeout(Duration::from_secs(60)).unwrap());
}

#[test]
fn t_store_8_bounded_wal_with_readers_and_reopen() {
    verify_wal(500);
}

#[test]
fn t_store_8_concurrent_writers_bound_each_wal_with_draining_readers() {
    let ready = Barrier::new(4);
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let dir = tempfile::tempdir().unwrap();
                let mut store = Store::open(dir.path().join("space")).unwrap();
                store.install_plan(&plan()).unwrap();
                ready.wait();
                let (peak, requests) = commit_with_readers(&mut store, 200);
                assert!(peak <= store.wal_bound_bytes());
                assert!(requests > 0);
                assert!(store.take_checkpoint_work().unwrap().syncs > 0);
                store.park().unwrap();
            });
        }
    });
}

#[test]
#[ignore = "Exercises 100,000 durable commits with concurrent readers"]
fn t_store_8_stress_100000_commits() {
    verify_wal(100_000);
}

#[test]
fn handled_row_failures_roll_back_the_batch_and_blob_references() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("atomic");
    let mut store = Store::open(&path).unwrap();
    let mut plan = plan();
    let fields = &mut plan.relations.get_mut(&RELATION.relation).unwrap().fields;
    fields.insert(FieldId(80), field(3, StorageClass::Packed));
    fields.insert(FieldId(81), field(3, StorageClass::Column));
    store.install_plan(&plan).unwrap();
    let mut original = row(1, GRANTED);
    original.fields.insert(80, Value::Bytes(vec![1; 1024]));
    original.fields.insert(81, Value::Bytes(vec![2; 1024]));
    store.write(|tx| tx.upsert(RELATION, &original)).unwrap();

    let inspect = Connection::open(&path).unwrap();
    let table = relation_table(&inspect);
    inspect
        .execute_batch(&format!(
            "CREATE TRIGGER fail_row BEFORE INSERT ON {table} WHEN NEW.version = 9
         BEGIN SELECT RAISE(ABORT, 'row insert refused'); END;"
        ))
        .unwrap();
    let mut refused = original.clone();
    refused.version = 9;
    refused.fields.insert(80, Value::Bytes(vec![3; 1024]));
    assert!(matches!(
        store.write(|tx| {
            tx.upsert(RELATION, &row(2, GRANTED))?;
            assert!(matches!(
                tx.upsert(RELATION, &refused),
                Err(Error::Sqlite(_))
            ));
            assert!(matches!(
                tx.delete(RELATION, &original.id),
                Err(Error::WritePoisoned)
            ));
            Ok(())
        }),
        Err(Error::WritePoisoned)
    ));

    inspect
        .execute_batch(
            "DROP TRIGGER fail_row;
         CREATE TRIGGER fail_release BEFORE DELETE ON blobs
         WHEN (SELECT count(*) FROM blobs) = 1
         BEGIN SELECT RAISE(ABORT, 'last blob release refused'); END;",
        )
        .unwrap();
    assert!(matches!(
        store.write(|tx| {
            assert!(matches!(
                tx.delete(RELATION, &original.id),
                Err(Error::Sqlite(_))
            ));
            Ok(())
        }),
        Err(Error::WritePoisoned)
    ));
    drop(inspect);
    drop(store);

    let mut store = Store::open(&path).unwrap();
    let mut reader = store.reader().unwrap();
    assert_eq!(
        reader
            .read(|r| r.window(RELATION, window(ORDERED)))
            .unwrap(),
        [original.clone()]
    );
    let inspect = Connection::open(&path).unwrap();
    let (count, references): (u64, u64) = inspect
        .query_row(
            "SELECT count(*), sum(refs % (1 << 60)) FROM blobs",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((count, references), (2, 2));
    inspect.execute_batch("DROP TRIGGER fail_release").unwrap();
    assert!(store.write(|tx| tx.delete(RELATION, &original.id)).unwrap());
    assert_eq!(blob_count(&inspect), 0);
}

#[test]
fn semantic_types_survive_reopen_and_reject_incompatible_changes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("types");
    let mut plan = plan();
    plan.types.push(TypeDef::Decimal { scale: 2 });
    let fields = &mut plan.relations.get_mut(&RELATION.relation).unwrap().fields;
    fields.insert(FieldId(32), field(7, StorageClass::Packed));
    fields.insert(FieldId(53), field(9, StorageClass::Column));
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan).unwrap();
    let mut original = row(1, GRANTED);
    original.fields.insert(
        53,
        Value::Decimal {
            coefficient: 123,
            scale: 2,
        },
    );
    original.fields.insert(
        32,
        Value::Record(BTreeMap::from([(
            14,
            Value::Union(
                1,
                Some(Box::new(Value::Array(vec![
                    Some(Value::text(&Text::from("right type"))),
                    None,
                ]))),
            ),
        )])),
    );
    store.write(|tx| tx.upsert(RELATION, &original)).unwrap();
    drop(store);

    let mut store = Store::open(&path).unwrap();
    for (field, value) in [
        (53, Value::Int(123)),
        (
            53,
            Value::Decimal {
                coefficient: 123,
                scale: 3,
            },
        ),
        (32, Value::Array(Vec::new())),
        (
            32,
            Value::Record(BTreeMap::from([(82, Value::Bytes(vec![42]))])),
        ),
        (32, Value::Record(BTreeMap::from([(777, Value::Unit)]))),
        (
            32,
            Value::Record(BTreeMap::from([(14, Value::Union(2, None))])),
        ),
        (
            32,
            Value::Record(BTreeMap::from([(14, Value::Union(1, None))])),
        ),
        (
            32,
            Value::Record(BTreeMap::from([(
                14,
                Value::Union(1, Some(Box::new(Value::Array(vec![Some(Value::Int(42))])))),
            )])),
        ),
    ] {
        let mut malformed = original.clone();
        malformed.fields.insert(field, value);
        assert!(matches!(
            store.write(|tx| tx.upsert(RELATION, &malformed)),
            Err(Error::Format(
                "Row value differs from its stored semantic type"
            ))
        ));
    }

    for (slot, replacement) in [
        (9, TypeDef::Decimal { scale: 3 }),
        (5, TypeDef::Array { element: TypeId(3) }),
        (
            6,
            TypeDef::Union {
                cases: BTreeMap::from([(2, TypeId(5))]),
            },
        ),
    ] {
        let mut changed = plan.clone();
        changed.types[slot] = replacement;
        assert!(matches!(
            store.install_plan(&changed),
            Err(Error::Format(
                "Removing fields or changing their semantic type requires a lifecycle migration"
            ))
        ));
    }

    // Moving a type to a different plan-local slot preserves the stored type.
    plan.types.push(plan.types[9].clone());
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .get_mut(&FieldId(53))
        .unwrap()
        .ty
        .ty = TypeId(10);
    store.install_plan(&plan).unwrap();
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|r| r.window(RELATION, window(ORDERED)))
            .unwrap(),
        [original]
    );
}

#[test]
fn a_new_plan_can_number_the_contracts_of_stored_references_differently() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("contracts")).unwrap();
    let kinds = |pattern, instance| {
        let mut plan = plan();
        let fields = &mut plan.relations.get_mut(&RELATION.relation).unwrap().fields;
        for (id, kind) in [(FieldId(61), pattern), (FieldId(62), instance)] {
            fields.insert(id, field(plan.types.len() as u32, StorageClass::Column));
            plan.types.push(TypeDef::Reference { kind });
        }
        plan
    };
    let pattern = |id| RefKind::PatternRef {
        interface: InterfaceId(id),
    };
    let instance = |id| RefKind::Instance {
        interface: InterfaceId(id),
    };
    store.install_plan(&kinds(pattern(1), instance(2))).unwrap();
    let mut original = row(1, GRANTED);
    for (field, target) in [(61, 5), (62, 6)] {
        original.fields.insert(field, Value::Ref(id(target)));
        original.visibility.insert(Index::Inverse(field), GRANTED);
    }
    store.write(|tx| tx.upsert(RELATION, &original)).unwrap();
    store.install_plan(&kinds(pattern(4), instance(3))).unwrap();
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|r| r.window(RELATION, window(ORDERED)))
            .unwrap(),
        [original]
    );
    assert!(matches!(
        store.install_plan(&kinds(instance(4), instance(3))),
        Err(Error::Format(
            "Removing fields or changing their semantic type requires a lifecycle migration"
        ))
    ));
}

#[test]
fn full_row_upsert_requires_every_nonoptional_top_level_field() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("required-fields")).unwrap();
    let mut plan = plan();
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .get_mut(&FieldId(2))
        .unwrap()
        .ty
        .optional = false;
    store.install_plan(&plan).unwrap();
    let original = row(1, GRANTED);
    store.write(|tx| tx.upsert(RELATION, &original)).unwrap();
    let mut incomplete = original.clone();
    incomplete.fields.remove(&2);
    assert!(matches!(
        store.write(|tx| tx.upsert(RELATION, &incomplete)),
        Err(Error::Format("Row is missing a required top-level field"))
    ));
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|snapshot| snapshot.window(RELATION, window(ORDERED)))
            .unwrap(),
        [original]
    );
}

#[test]
fn public_column_defaults_leave_prior_rows_and_writer_evidence_untouched() {
    use commonfabric_core_ir::plan::{
        Confidentiality, Constant, ConstantId, IntegrityExpr, Literal, Number, PolicyDef, PolicyId,
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("column-default");
    let mut store = Store::open(&path).unwrap();
    let mut p = plan();
    store.install_plan(&p).unwrap();
    let mut first = row(1, GRANTED);
    first.labels.derived = WITHHELD;
    first.labels.integrity = GRANTED;
    first.version = 17;
    let second = row(2, GRANTED);
    store
        .write(|tx| {
            tx.upsert(RELATION, &first)?;
            tx.upsert(RELATION, &second)
        })
        .unwrap();

    let mut column = field(0, StorageClass::Column);
    column.ty.optional = false;
    column.default = Some(ConstantId(0));
    p.constants.push(Constant::Value {
        ty: TypeId(0),
        value: Literal::Number {
            value: Number::new(-0.0),
        },
    });
    let fields = &mut p.relations.get_mut(&RELATION.relation).unwrap().fields;
    fields.insert(FieldId(80), column);
    let mut missing = p.clone();
    missing.constants.clear();
    assert!(store.read(|r| r.needs_column_migration(&missing)).unwrap());
    assert!(store.install_plan(&missing).is_err());
    let mut protected = p.clone();
    protected
        .relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .get_mut(&FieldId(80))
        .unwrap()
        .floor = Some(PolicyId(1));
    assert!(matches!(
        store.install_plan(&protected),
        Err(Error::Format(
            "Adding a required field to a populated relation requires a lifecycle migration"
        ))
    ));
    // A rule about who may read asks nothing of the old rows.
    let mut rule = PolicyDef {
        confidentiality: Confidentiality {
            clauses: Default::default(),
        },
        integrity: IntegrityExpr::None,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    };
    protected.policies.insert(PolicyId(1), rule.clone());
    assert!(
        !store
            .read(|r| r.needs_column_migration(&protected))
            .unwrap()
    );
    rule.integrity = IntegrityExpr::Any { terms: vec![] };
    protected.policies.insert(PolicyId(1), rule);
    assert!(
        store
            .read(|r| r.needs_column_migration(&protected))
            .unwrap()
    );
    store.install_plan(&p).unwrap();
    assert!(matches!(
        store.write(|tx| tx.upsert(RELATION, &first)),
        Err(Error::Format("Row is missing a required top-level field"))
    ));
    // The label states that the value is absent, as in the shared row of a
    // scoped field without a default.
    let mut absent = row(3, GRANTED);
    absent.field_labels = [(80, GRANTED)].into();
    store.write(|tx| tx.upsert(RELATION, &absent)).unwrap();
    let written = store.read(|r| r.get(RELATION, &absent.id)).unwrap();
    assert_eq!(written, Some(absent.clone()));
    store.write(|tx| tx.delete(RELATION, &absent.id)).unwrap();
    store.park().unwrap();
    let copy = dir.path().join("copy");
    std::fs::copy(&path, &copy).unwrap();
    let mut store = Store::open(&copy).unwrap();
    // Removing the index rebuilds the table and materializes its defaults.
    p.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .indexes
        .remove(&SearchIndexId(17));
    store.install_plan(&p).unwrap();
    for mut expected in [first, second] {
        expected.visibility.remove(&ORDERED);
        expected.fields.insert(80, Value::number(-0.0));
        expected.field_labels.insert(80, 0);
        let read = |store: &Store| {
            store
                .read(|r| r.get(RELATION, &expected.id))
                .unwrap()
                .unwrap()
        };
        assert_eq!(read(&store), expected);
        expected.fields.insert(80, Value::number(7.0));
        expected.field_labels.insert(80, GRANTED);
        store.write(|tx| tx.upsert(RELATION, &expected)).unwrap();
        assert_eq!(read(&store), expected);
    }
}

#[test]
fn adding_a_required_field_needs_an_empty_relation() {
    let dir = tempfile::tempdir().unwrap();
    let initial = plan();
    let mut updated = initial.clone();
    let mut required = field(0, StorageClass::Column);
    required.ty.optional = false;
    updated
        .relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .insert(FieldId(80), required);

    let mut empty = Store::open(dir.path().join("empty")).unwrap();
    empty.install_plan(&initial).unwrap();
    empty.install_plan(&updated).unwrap();
    let mut complete = row(1, GRANTED);
    complete.fields.insert(80, Value::number(7.0));
    empty.write(|tx| tx.upsert(RELATION, &complete)).unwrap();

    let path = dir.path().join("populated");
    let mut populated = Store::open(&path).unwrap();
    populated.install_plan(&initial).unwrap();
    let original = row(1, GRANTED);
    populated
        .write(|tx| tx.upsert(RELATION, &original))
        .unwrap();
    assert!(matches!(
        populated.install_plan(&updated),
        Err(Error::Format(
            "Adding a required field to a populated relation requires a lifecycle migration"
        ))
    ));
    populated.park().unwrap();
    let mut populated = Store::open(&path).unwrap();
    populated
        .write(|tx| tx.upsert(RELATION, &original))
        .unwrap();
    updated
        .relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .get_mut(&FieldId(80))
        .unwrap()
        .ty
        .optional = true;
    populated.install_plan(&updated).unwrap();
    populated
        .write(|tx| tx.upsert(RELATION, &original))
        .unwrap();
    assert_eq!(
        populated
            .reader()
            .unwrap()
            .read(|snapshot| snapshot.window(RELATION, window(ORDERED)))
            .unwrap(),
        [original]
    );
}

/// An added column keeps its first value for the rows from before, also after the
/// field no longer needs a value.
#[test]
fn a_required_field_can_become_optional() {
    use commonfabric_core_ir::plan::{Constant, ConstantId, Literal, Number};

    let number = |n| Constant::Value {
        ty: TypeId(0),
        value: Literal::Number {
            value: Number::new(n),
        },
    };
    let required = |default| {
        let mut column = field(0, StorageClass::Column);
        column.ty.optional = false;
        column.default = Some(ConstantId(default));
        column
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("optional");
    let mut store = Store::open(&path).unwrap();
    let mut p = plan();
    let edit = |p: &mut ExecutablePlan, id, def| {
        let relation = p.relations.get_mut(&RELATION.relation).unwrap();
        relation.fields.insert(FieldId(id), def);
    };
    store.install_plan(&p).unwrap();
    let mut first = row(1, GRANTED);
    store.write(|tx| tx.upsert(RELATION, &first)).unwrap();
    p.constants.push(number(1.0));
    edit(&mut p, 80, required(0));
    store.install_plan(&p).unwrap();

    // The same update adds another required field with a default.
    p.constants.push(number(2.0));
    edit(&mut p, 80, field(0, StorageClass::Column));
    edit(&mut p, 81, required(1));
    let needs =
        |store: &Store, p: &ExecutablePlan| store.read(|r| r.needs_column_migration(p)).unwrap();
    assert!(!needs(&store, &p));
    store.install_plan(&p).unwrap();
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    for (id, value) in [(80, 1.0), (81, 2.0)] {
        first.fields.insert(id, Value::number(value));
        first.field_labels.insert(id, 0);
    }
    let read = |store: &Store, id: &[u8; 32]| store.read(|r| r.get(RELATION, id)).unwrap();
    assert_eq!(read(&store, &first.id).as_ref(), Some(&first));
    let mut second = row(2, GRANTED);
    second.fields.insert(81, Value::number(3.0));
    store.write(|tx| tx.upsert(RELATION, &second)).unwrap();
    first.fields.remove(&80);
    first.field_labels.remove(&80);
    store.write(|tx| tx.upsert(RELATION, &first)).unwrap();
    for row in [&first, &second] {
        assert_eq!(read(&store, &row.id).as_ref(), Some(row));
    }

    // A row can lack the value now, so the field cannot require it again.
    edit(&mut p, 80, required(0));
    assert!(matches!(store.install_plan(&p), Err(Error::Format(_))));
}

#[test]
fn reinstall_after_reopen_rejects_a_changed_field_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("field-path");
    let mut plan = plan();
    let TypeDef::Record { fields } = &mut plan.types[7] else {
        unreachable!("test record")
    };
    fields.insert(83, field_type(4));
    let mut selected = field(4, StorageClass::Column);
    selected.nested_path = Some(NestedPath {
        root: FieldId(32),
        members: vec![NestedMember::RecordField { slot: 82 }],
    });
    let fields = &mut plan.relations.get_mut(&RELATION.relation).unwrap().fields;
    fields.insert(FieldId(32), field(7, StorageClass::Packed));
    fields.insert(FieldId(45), selected);
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan).unwrap();
    let mut original = row(1, GRANTED);
    original.fields.insert(32, Value::Record(BTreeMap::new()));
    original
        .fields
        .insert(45, Value::text(&Text::from("original")));
    store.write(|tx| tx.upsert(RELATION, &original)).unwrap();
    store.park().unwrap();

    let mut store = Store::open(&path).unwrap();
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .get_mut(&FieldId(45))
        .unwrap()
        .nested_path
        .as_mut()
        .unwrap()
        .members = vec![NestedMember::RecordField { slot: 83 }];
    assert!(matches!(
        store.install_plan(&plan),
        Err(Error::Format(
            "Changing an existing field path requires a lifecycle migration"
        ))
    ));
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|snapshot| snapshot.window(RELATION, window(ORDERED)))
            .unwrap(),
        [original]
    );
}

#[test]
fn t_store_23_external_columns_preserve_full_order_and_release_their_blobs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("column-blobs");
    let mut plan = plan();
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    for (id, ty) in [(80, 4), (81, 3), (82, 4), (83, 3)] {
        relation
            .fields
            .insert(FieldId(id), field(ty, StorageClass::Column));
    }
    let text_index = Index::Declared(80);
    let bytes_index = Index::Declared(81);
    for id in [80, 81] {
        relation.indexes.insert(
            SearchIndexId(id),
            IndexDef::Ordered {
                keys: vec![OrderKey {
                    column: OrderColumn::Field { field: FieldId(id) },
                    direction: Direction::Ascending,
                }],
            },
        );
    }
    let composite = Index::Declared(84);
    relation.indexes.insert(
        SearchIndexId(84),
        IndexDef::Ordered {
            keys: [
                (2, Direction::Ascending),
                (80, Direction::Descending),
                (81, Direction::Ascending),
            ]
            .map(|(id, direction)| OrderKey {
                column: OrderColumn::Field { field: FieldId(id) },
                direction,
            })
            .into(),
        },
    );
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan).unwrap();
    let mut rows = BTreeMap::new();
    for (number, length, last) in [
        (1, 701, b'}'),
        (2, 512, b'x'),
        (3, 513, b'\0'),
        (4, 701, b'}'),
        (5, 701, b'A'),
    ] {
        let mut row = row(number, GRANTED);
        row.visibility.insert(text_index, GRANTED);
        row.visibility.insert(bytes_index, GRANTED);
        row.visibility.insert(composite, GRANTED);
        row.fields
            .insert(2, Value::number(if number == 1 { -0.0 } else { 0.0 }));
        let mut key = vec![b'x'; length];
        key[length - 1] = last;
        row.fields.insert(
            80,
            Value::text(&Text::from(std::str::from_utf8(&key).unwrap())),
        );
        // Keep the byte hashes distinct from the text hashes.
        key[0] = 0x80;
        if number == 4 {
            key[length - 1] = b'A';
        }
        row.fields.insert(81, Value::Bytes(key));
        row.fields.insert(
            82,
            Value::text(&Text::from("unordered".repeat(2000).as_str())),
        );
        // The indexed and unindexed columns share one reference per owning row.
        row.fields.insert(83, row.fields[&81].clone());
        store.write(|tx| tx.upsert(RELATION, &row)).unwrap();
        rows.insert(number, row);
    }
    drop(store);

    let mut store = Store::open(&path).unwrap();
    let inspect = Connection::open(&path).unwrap();
    let table = relation_table(&inspect);
    let widths: (u64, u64, u64, u64) = inspect.query_row(
        &format!("SELECT length(f_80), length(f_81), length(f_82), length(f_83) FROM {table} WHERE id = ?"),
        [id(1)],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    ).unwrap();
    assert_eq!(widths, (546, 546, 546, 546));
    for (field, name) in [(80, "x80"), (81, "x81")] {
        let physical = format!("{table}_{name}");
        let (storage, tag, key): (String, Vec<u8>, Vec<u8>) = inspect
            .query_row(
                &format!(
                    "SELECT typeof(f_{field}), substr(f_{field}, 514, 1), f_{field}
                     FROM {table} WHERE id = ?"
                ),
                [id(1)],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(storage, "blob");
        assert_eq!(tag, [1]);
        let plan: String = inspect
            .query_row(
                &format!(
                    "EXPLAIN QUERY PLAN SELECT id FROM {table} INDEXED BY {physical}
                     WHERE v_{name} = ? AND (f_{field} IS NULL) = 0 AND f_{field} = ?
                     ORDER BY id"
                ),
                rusqlite::params![GRANTED, key],
                |row| row.get(3),
            )
            .unwrap();
        assert!(
            plan.contains(&format!("USING COVERING INDEX {physical}"))
                && plan.contains(&format!("f_{field}=?")),
            "{plan}"
        );
    }
    assert_eq!(blob_count(&inspect), 7);
    assert_eq!(
        inspect
            .query_row("SELECT sum(refs % (1 << 60)) FROM blobs", [], |row| row
                .get::<_, u64>(0))
            .unwrap(),
        13
    );
    let mut reader = store.reader().unwrap();
    let mut read = |index, reverse, prefix: &[Option<Value>], limit| {
        reader
            .read(|snapshot| {
                snapshot.window(
                    RELATION,
                    Window {
                        prefix,
                        reverse,
                        limit,
                        ..window(index)
                    },
                )
            })
            .unwrap()
            .into_iter()
            .map(|row| row.id[31])
            .collect::<Vec<_>>()
    };
    for (index, asc, desc) in [
        (text_index, [2, 3, 5, 1, 4], [1, 4, 5, 3, 2]),
        (bytes_index, [2, 3, 4, 5, 1], [1, 4, 5, 3, 2]),
        (composite, [4, 1, 5, 3, 2], [2, 3, 5, 1, 4]),
    ] {
        for (reverse, order) in [(false, asc), (true, desc)] {
            assert_eq!(read(index, reverse, &[], 50), order);
            assert_eq!(read(index, reverse, &[], 2), order[..2]);
        }
    }
    for reverse in [false, true] {
        for (index, field, number, matches) in
            [(text_index, 80, 1, [1, 4]), (bytes_index, 81, 5, [4, 5])]
        {
            assert_eq!(
                read(
                    index,
                    reverse,
                    &[Some(rows[&number].fields[&field].clone())],
                    50
                ),
                matches,
            );
        }
    }
    let prefix = [Some(Value::number(0.0)), Some(rows[&1].fields[&80].clone())];
    assert_eq!(read(composite, false, &prefix, 50), [4, 1]);
    let mut replacement = rows[&1].clone();
    replacement.fields.insert(80, rows[&3].fields[&80].clone());
    replacement.fields.insert(81, rows[&3].fields[&81].clone());
    replacement.fields.insert(83, rows[&3].fields[&83].clone());
    store.write(|tx| tx.upsert(RELATION, &replacement)).unwrap();
    store
        .write(|tx| {
            for row in rows.values() {
                assert!(tx.delete(RELATION, &row.id)?);
            }
            Ok(())
        })
        .unwrap();
    drop(reader);
    drop(inspect);
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(blob_count(&Connection::open(&path).unwrap()), 0);
    assert!(
        store
            .reader()
            .unwrap()
            .read(|r| r.window(RELATION, window(text_index)))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn t_store_8_rejects_a_transaction_over_the_frame_budget_and_reopens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget");
    let mut store = Store::open(&path).unwrap();
    let mut plan = plan();
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .insert(FieldId(80), field(3, StorageClass::Column));
    store.install_plan(&plan).unwrap();
    let original = row(1, GRANTED);
    store.write(|tx| tx.upsert(RELATION, &original)).unwrap();
    let mut oversized = original.clone();
    oversized.version = 1;
    oversized
        .fields
        .insert(80, Value::Bytes(vec![255; 3 * 1024 * 1024]));
    store.take_work();
    assert!(matches!(
        store.write(|tx| {
            tx.upsert(RELATION, &row(2, GRANTED))?;
            tx.upsert(RELATION, &oversized)
        }),
        Err(Error::WalBudgetExceeded)
    ));
    let work = store.take_work();
    assert_eq!(work.transactions, 0);
    // One WAL header and at most one ordinary transaction's frames.
    let frame = (store.wal_bound_bytes() - 32) / binding::WAL_PAGE_BOUND;
    let bound = 32 + binding::WAL_BATCH_FRAMES as u64 * frame;
    assert!(work.bytes_written <= bound, "{work:?}");
    assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|r| r.window(RELATION, window(ORDERED)))
            .unwrap(),
        std::slice::from_ref(&original)
    );
    store
        .write(|tx| tx.upsert(RELATION, &row(3, GRANTED)))
        .unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|r| r.window(RELATION, window(ORDERED)))
            .unwrap(),
        [original, row(3, GRANTED)]
    );
    assert_eq!(blob_count(&Connection::open(&path).unwrap()), 0);
}

#[test]
fn t_store_8_rejects_an_oversized_schema_rebuild_atomically() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rebuild-budget");
    let mut store = Store::open(&path).unwrap();
    let mut plan = plan();
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    relation
        .fields
        .insert(FieldId(80), field(3, StorageClass::Packed));
    store.install_plan(&plan).unwrap();
    for start in (0..1800).step_by(128) {
        store
            .write(|tx| {
                for n in start..1800.min(start + 128) {
                    let mut row = row(n, GRANTED);
                    let mut bytes = vec![0; 512];
                    bytes[..8].copy_from_slice(&n.to_be_bytes());
                    row.fields.insert(80, Value::Bytes(bytes));
                    tx.upsert(RELATION, &row)?;
                }
                Ok(())
            })
            .unwrap();
    }
    let index = Index::Declared(80);
    plan.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .indexes
        .insert(
            SearchIndexId(80),
            IndexDef::Ordered {
                keys: vec![OrderKey {
                    column: OrderColumn::Field { field: FieldId(80) },
                    direction: Direction::Ascending,
                }],
            },
        );
    assert!(matches!(
        store.install_plan_with_visibility(&plan, |_, _, _| Ok(GRANTED)),
        Err(Error::WalBudgetExceeded)
    ));
    assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
    drop(store);
    let mut store = Store::open(&path).unwrap();
    let mut reader = store.reader().unwrap();
    let rows = reader
        .read(|snapshot| snapshot.window(RELATION, window(ORDERED)))
        .unwrap();
    assert_eq!(rows.len(), 50);
    assert_eq!(rows[1].id, id(1));
    let mut bytes = vec![0; 512];
    bytes[7] = 1;
    assert_eq!(rows[1].fields[&80], Value::Bytes(bytes));
    assert!(
        reader
            .read(|snapshot| snapshot.window(RELATION, window(index)))
            .is_err()
    );
    let mut updated = rows[1].clone();
    updated.version = 1;
    store.write(|tx| tx.upsert(RELATION, &updated)).unwrap();
}

#[test]
fn relation_scan_checks_shared_blobs_and_reads_one_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut plan = plan();
    let fields = &mut plan.relations.get_mut(&RELATION.relation).unwrap().fields;
    fields.insert(FieldId(80), field(3, StorageClass::Packed));
    fields.insert(FieldId(81), field(3, StorageClass::Column));
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan).unwrap();
    let rows = (0..2100)
        .map(|n| {
            let mut row = row(n, GRANTED);
            let mut bytes = vec![5; 600];
            bytes[590..598].copy_from_slice(&(n % 2000).to_le_bytes());
            row.fields.insert(80, Value::Bytes(bytes.clone()));
            row.fields.insert(81, Value::Bytes(bytes));
            row
        })
        .collect::<Vec<_>>();
    for chunk in rows.chunks(40) {
        store
            .write(|w| {
                for row in chunk {
                    w.upsert(RELATION, row)?;
                }
                Ok(())
            })
            .unwrap();
    }
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    let mut reader = store.relation_reader().unwrap();
    reader.read(|s| s.image_positions()).unwrap();
    reader.take_work();
    reader
        .read(|snapshot| {
            store.write(|w| w.delete(RELATION, &rows[0].id))?;
            assert_eq!(snapshot.scan_relation(RELATION)?, rows);
            Ok(())
        })
        .unwrap();
    // One row per ID, and one lookup per distinct blob.
    let work = reader.take_work();
    assert_eq!(work.rows_read, rows.len() as u64 + 2000);
    assert_eq!(work.rows_decoded, rows.len() as u64);
    assert!(work.bytes_read > 0);
    assert_eq!(
        reader.read(|s| s.scan_relation(RELATION)).unwrap(),
        rows[1..]
    );
    use commonfabric_core_store::{
        binding::ScanBatch,
        image::{self, FieldKind},
        schema::key::Kind,
    };
    let columns = image::RelationColumnSpec {
        fields: [
            (2, FieldKind::Value(Kind::Number)),
            (25, FieldKind::Ref(RELATION)),
            (80, FieldKind::Value(Kind::Bytes)),
            (81, FieldKind::Value(Kind::Bytes)),
        ]
        .into(),
        indexes: store.image_indexes(RELATION).unwrap(),
    };
    let arena = image::MemoryImage::new(Default::default()).accounting();
    let headers = std::sync::OnceLock::new();
    let batches = std::sync::Mutex::new(Vec::new());
    let (_, loaded) = reader
        .load_relation(
            &arena,
            RELATION,
            &columns,
            |_| false,
            |batch| match batch {
                ScanBatch::Headers(ids) => headers.set(ids.collect::<Vec<_>>()).unwrap(),
                ScanBatch::Rows(rows) => {
                    assert!(headers.get().is_some());
                    batches.lock().unwrap().extend_from_slice(rows);
                }
            },
        )
        .unwrap();
    assert!(
        headers
            .into_inner()
            .unwrap()
            .into_iter()
            .eq(rows[1..].iter().map(|r| (r.id, r.partition, r.owner)))
    );
    let mut observed = batches.into_inner().unwrap();
    observed.sort_unstable_by_key(|r| r.id);
    assert_eq!(observed, rows[1..]);
    assert!(
        loaded
            .slots()
            .map(|slot| loaded.row(slot).unwrap())
            .eq(observed.into_iter().map(image::Row::from))
    );
    drop(reader);
    store.park().unwrap();

    // Damage the suffix, leaving the indexed prefix intact.
    let inspect = Connection::open(&path).unwrap();
    inspect
        .execute(
            "UPDATE blobs SET bytes = CAST(substr(bytes, 1, 599) || x'00' AS BLOB)",
            [],
        )
        .unwrap();
    drop(inspect);
    let store = Store::open(&path).unwrap();
    assert!(
        store
            .relation_reader()
            .unwrap()
            .load_relation(&arena, RELATION, &columns, |_| false, |_| {})
            .is_err()
    );
    assert!(
        store
            .relation_reader()
            .unwrap()
            .read(|s| s.scan_relation(RELATION))
            .is_err()
    );
}

#[test]
fn paired_projections_keep_one_snapshot_and_expiry_time_across_a_commit() {
    use commonfabric_core_store::binding::Reader;
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("paired")).unwrap();
    store.install_plan(&plan()).unwrap();
    let reader = std::cell::RefCell::new(store.reader().unwrap());
    let count = || {
        reader
            .borrow_mut()
            .read(|s| s.scan_relation(RELATION))
            .unwrap()
            .len()
    };
    Reader::with_snapshot(&reader, 42, || {
        assert_eq!(count(), 0);
        store
            .write(|w| {
                w.upsert(RELATION, &row(1, 0))?;
                Ok(())
            })
            .unwrap();
        Reader::with_snapshot(&reader, 43, || {
            assert_eq!(reader.borrow().snapshot_time(), Some(42));
            assert_eq!(count(), 0);
        })
        .unwrap();
    })
    .unwrap();
    assert_eq!(reader.borrow().snapshot_time(), None);
    assert_eq!(count(), 1);
}

/// A table has the fields and the indexes of the installed plan. A reader on an
/// earlier plan has to learn where the table differs from its own plan.
#[test]
fn a_snapshot_compares_its_table_with_an_earlier_plan() {
    let mut store = Store::open_in_memory().unwrap();
    let earlier = plan();
    let mut later = plan();
    let relation = later.relations.get_mut(&RELATION.relation).unwrap();
    let added = field(0, StorageClass::Column);
    let TypeDef::Row { fields } = &mut later.types[relation.row_type.0 as usize] else {
        panic!()
    };
    fields.insert(FieldId(31), added.ty.clone());
    relation.fields.insert(FieldId(31), added);
    // The number of the index now stands for another order.
    let IndexDef::Ordered { keys } = relation.indexes.get_mut(&SearchIndexId(17)).unwrap() else {
        panic!()
    };
    keys[0].direction = Direction::Descending;
    let mut unindexed = earlier.relations[&RELATION.relation].clone();
    unindexed.indexes.clear();
    let absent = RelationKey {
        lineage: LineageId([43; 32]),
        ..RELATION
    };
    let compare = |store: &Store, plan: &ExecutablePlan| {
        let def = &plan.relations[&RELATION.relation];
        let compared = store.read(|s| {
            // It misses no index, and a row that it writes lacks one.
            assert!(s.has_indexes(RELATION, &unindexed));
            assert!(!s.follows(RELATION, &unindexed));
            assert!(s.has_indexes(absent, def) && s.follows(absent, def));
            assert_eq!(s.other_fields(absent, def), None);
            assert_eq!(s.follows(RELATION, def), s.has_indexes(RELATION, def));
            Ok((
                s.active_plan(LINEAGE)?,
                s.other_fields(RELATION, def),
                s.has_indexes(RELATION, def),
            ))
        });
        compared.unwrap()
    };
    store.install_plan(&earlier).unwrap();
    store
        .write(|write| write.upsert(RELATION, &row(1, GRANTED)))
        .unwrap();
    let installed = executable_hash(&earlier).unwrap();
    assert_eq!(compare(&store, &earlier), (Some(installed), None, true));

    store
        .install_plan_with_visibility(&later, |_, _, _| Ok(GRANTED))
        .unwrap();
    let installed = executable_hash(&later).unwrap();
    assert_eq!(compare(&store, &later), (Some(installed), None, true));
    let fields = Some([2, 25, 31].into());
    assert_eq!(compare(&store, &earlier), (Some(installed), fields, false));
}

/// A field that becomes optional keeps its values where they are. For other
/// changes of a type the store names the field.
#[test]
fn a_required_field_becomes_optional_without_a_new_table() {
    let with = |change: &dyn Fn(&mut FieldDef)| {
        let mut plan = plan();
        let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
        let field = relation.fields.get_mut(&FieldId(2)).unwrap();
        change(field);
        let ty = field.ty.clone();
        let TypeDef::Row { fields } = &mut plan.types[relation.row_type.0 as usize] else {
            panic!()
        };
        fields.insert(FieldId(2), ty);
        plan
    };
    let required = with(&|field| field.ty.optional = false);
    let optional = with(&|_| {});
    let another = with(&|field| field.ty.ty = TypeId(4));
    let changed = |store: &Store, prior: Option<&ExecutablePlan>, plan: &ExecutablePlan| {
        let changed = store.read(|s| binding::changed_type(s, prior, plan));
        changed.unwrap()
    };
    let named = Some((RELATION.relation, FieldId(2)));

    let mut store = Store::open_in_memory().unwrap();
    assert_eq!(changed(&store, None, &required), None);
    store.install_plan(&required).unwrap();
    let first = row(1, GRANTED);
    store.write(|write| write.upsert(RELATION, &first)).unwrap();
    assert_eq!(changed(&store, None, &optional), None);
    assert_eq!(changed(&store, None, &another), named);
    // A branch compares with its own plan.
    assert_eq!(changed(&store, Some(&another), &another), None);
    assert_eq!(changed(&store, Some(&another), &optional), named);

    store.install_plan(&optional).unwrap();
    let mut second = row(2, GRANTED);
    second.fields.remove(&2);
    store
        .write(|write| write.upsert(RELATION, &second))
        .unwrap();
    for row in [&first, &second] {
        let stored = store.read(|s| s.get(RELATION, &row.id)).unwrap().unwrap();
        assert_eq!(stored.fields, row.fields);
    }
    // The second row has no value that it could keep.
    assert_eq!(changed(&store, None, &required), named);
    for refused in [&required, &another] {
        let error = store.install_plan(refused).unwrap_err();
        assert!(matches!(error, Error::Format(_)), "{error:?}");
    }
}

/// LANG-96. A field whose own type is optional is optional too. The store reads the
/// rows of either form with the other, and neither needs a value.
#[test]
fn a_field_can_state_in_either_way_that_it_is_optional() {
    let form = |wrapped: bool| {
        let mut plan = plan();
        let ty = TypeId(plan.types.len() as u32);
        let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
        let field = relation.fields.get_mut(&FieldId(2)).unwrap();
        if wrapped {
            plan.types.push(TypeDef::Optional { value: field.ty.ty });
            (field.ty.ty, field.ty.optional) = (ty, false);
        }
        let ty = field.ty.clone();
        let TypeDef::Row { fields } = &mut plan.types[relation.row_type.0 as usize] else {
            panic!()
        };
        fields.insert(FieldId(2), ty);
        plan
    };
    for (first, second) in [(false, true), (true, false)] {
        let mut store = Store::open_in_memory().unwrap();
        store.install_plan(&form(first)).unwrap();
        let rows = [1, 2, 3, 4].map(|n| {
            let mut row = row(n, GRANTED);
            if n % 2 == 0 {
                row.fields.remove(&2);
            }
            row
        });
        for row in &rows[..2] {
            store.write(|write| write.upsert(RELATION, row)).unwrap();
        }
        let changed = store.read(|s| binding::changed_type(s, None, &form(second)));
        assert_eq!(changed.unwrap(), None);
        store.install_plan(&form(second)).unwrap();
        for row in &rows[2..] {
            store.write(|write| write.upsert(RELATION, row)).unwrap();
        }
        for row in &rows {
            let stored = store.read(|s| s.get(RELATION, &row.id)).unwrap().unwrap();
            assert_eq!(stored.fields, row.fields);
        }
    }
}

#[test]
fn upgraded_projection_indexes_isolate_colliding_partitions() -> binding::Result<()> {
    use binding::RowScope;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("personal");
    let mut store = Store::open(&path)?;
    let mut plan = plan();
    let definition = plan.relations.get_mut(&RELATION.relation).unwrap();
    definition.scope = Scope::PerUser;
    let IndexDef::Ordered { keys } = definition.indexes.get_mut(&SearchIndexId(17)).unwrap() else {
        unreachable!()
    };
    keys.extend(
        [OrderColumn::InputOrder, OrderColumn::RowIdentity].map(|column| OrderKey {
            column,
            direction: Direction::Ascending,
        }),
    );
    store.install_plan(&plan)?;
    let mine = RowScope {
        owner: id(99),
        partition: 7,
    };
    let other = RowScope {
        owner: id(100),
        ..mine
    };
    let different = RowScope {
        partition: 8,
        ..mine
    };
    for start in (1..=10_000u64).step_by(250) {
        store.write(|w| {
            for n in start..start + 250 {
                let mut sibling = row(n, if n == 1 { GRANTED } else { WITHHELD });
                sibling.partition = other.partition;
                sibling.owner = other.owner;
                w.upsert(RELATION, &sibling)?;
            }
            Ok(())
        })?;
    }
    store.write(|w| {
        for (n, scope) in [(10_001, mine), (10_002, different), (10_003, different)] {
            let mut item = row(n, GRANTED);
            item.partition = scope.partition;
            if scope == different {
                item.labels.derived = GRANTED;
            }
            item.occurrence = Some(n.to_be_bytes().to_vec());
            w.upsert(RELATION, &item)?;
        }
        Ok(())
    })?;
    store.park().unwrap();
    let db = Connection::open(&path).unwrap();
    let table = relation_table(&db);
    db.execute_batch(&format!(
        "UPDATE meta SET v=X'03' WHERE k='projection_indexes';
         DROP INDEX {table}_x17_scoped;
         DROP INDEX {table}_x17_rev_scoped;
         DROP INDEX {table}_scoped_exp;
         DROP INDEX {table}_admit_exist;
         DROP INDEX {table}_admit_deriv;
         CREATE INDEX {table}_admit_deriv ON {table} (owner, deriv) WHERE part=0 AND deriv<>exist;
         CREATE INDEX {table}_x17_scoped ON {table} (v_x17, owner, f_2, id, expiry) WHERE part=0;
         CREATE INDEX {table}_x17_rev_scoped ON {table} (owner, v_x17, f_2 DESC, id) WHERE part=0;
         CREATE INDEX {table}_admit_exist ON {table} (owner, exist) WHERE part=0;"
    ))
    .unwrap();
    assert!(matches!(
        binding::ParkedRead::open(&path),
        Err(Error::Format("Parked space requires migration"))
    ));
    db.execute("UPDATE meta SET v=X'01' WHERE k='projection_indexes'", [])?;
    drop(db);

    let check_scopes = |s: &binding::Snapshot<'_>| -> binding::Result<()> {
        assert!(s.projection_admitted(RELATION, mine, |_| true, |class| class != WITHHELD)?);
        assert_eq!(s.projection_classes(RELATION, ORDERED, 0, mine)?, [GRANTED]);
        assert_eq!(
            s.projection_classes(RELATION, ORDERED, 0, other)?,
            [GRANTED, WITHHELD]
        );
        for (scope, n) in [(mine, 1), (different, 2), (mine, 1)] {
            assert_eq!(s.collection_len(RELATION, scope)?, n);
            let ids = s.scoped_window_ids(RELATION, window(ORDERED), 0, Some(scope))?;
            assert_eq!(ids.len(), n);
            assert!(ids.iter().all(|(_, part)| *part == scope.partition));
            let rows = s.scoped_window(RELATION, window(ORDERED), Some((scope, 0)))?;
            assert_eq!(rows.len(), n);
            assert!(
                rows.iter()
                    .all(|row| row.partition == scope.partition && row.owner == scope.owner)
            );
        }
        assert_eq!(s.seek_append_position(RELATION, mine, 0)?, 10_002);
        Ok(())
    };
    let check_references = |s: &binding::Snapshot<'_>| -> binding::Result<()> {
        assert!(!s.uses_derived_labels(RELATION, mine)?);
        assert!(s.uses_derived_labels(RELATION, different)?);
        assert_eq!(s.collection_ids(RELATION, mine)?, [id(10_001)]);
        let mut selected = Vec::new();
        s.scan_selected(RELATION, Some(different), |rows| {
            selected.extend(rows.into_iter().map(|row| row.id));
            Ok(())
        })?;
        assert_eq!(selected, [id(10_002), id(10_003)]);
        // Field 25 names row 74. Only the other owner in partition 7 has it.
        assert!(s.collection_references(RELATION, mine, 25, RELATION, other)?);
        for supplier in [mine, different] {
            assert!(!s.collection_references(RELATION, mine, 25, RELATION, supplier)?);
        }
        Ok(())
    };
    let parked = binding::ParkedRead::open(&path)?;
    let snapshot = parked.snapshot();
    check_scopes(&snapshot)?;
    check_references(&snapshot)?;
    assert_eq!(snapshot.scoped_expiry(RELATION, mine, 0)?, None);
    let reverse = Window {
        reverse: true,
        ..window(ORDERED)
    };
    assert_eq!(
        snapshot.scoped_window_ids(RELATION, reverse, 0, Some(different))?,
        [
            (id(10_003), different.partition),
            (id(10_002), different.partition)
        ]
    );
    let scope = Some((different, 0));
    let first = snapshot.scoped_ordered_page(
        RELATION,
        Window {
            limit: 1,
            ..window(ORDERED)
        },
        None,
        scope,
    )?;
    assert_eq!(first.len(), 1);
    let next = snapshot.scoped_ordered_page(RELATION, window(ORDERED), Some(&first[0].1), scope)?;
    assert_eq!(next.len(), 1);
    assert_eq!([first[0].2.id, next[0].2.id], [id(10_002), id(10_003)]);
    drop(parked);

    let version = || {
        Connection::open(&path)
            .unwrap()
            .query_row("SELECT v FROM meta WHERE k='projection_indexes'", [], |r| {
                r.get::<_, Vec<u8>>(0)
            })
            .unwrap()
    };
    assert_eq!(version(), [1]);
    let store = Store::open(&path)?;
    assert_eq!(version(), [2]);
    let db = Connection::open(&path).unwrap();
    let sql: String = db
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name=?",
            [format!("{table}_x17_scoped")],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        sql.contains("v_x17, owner, part,")
            && sql.contains("expiry")
            && !sql.contains("WHERE part=0"),
        "{sql}"
    );
    drop(db);
    drop(store);
    // A previous deployment may have added another partial index while
    // leaving the current metadata version intact.
    let db = Connection::open(&path).unwrap();
    db.execute_batch(&format!(
        "DROP INDEX {table}_admit_exist;
         CREATE INDEX {table}_admit_exist ON {table} (owner, exist) WHERE part=0;"
    ))
    .unwrap();
    drop(db);
    let parked = binding::ParkedRead::open(&path)?;
    check_scopes(&parked.snapshot())?;
    check_references(&parked.snapshot())?;
    drop(parked);
    let store = Store::open(&path)?;
    store.read(check_references)?;
    let (_, work) = store.read_counted(check_scopes)?;
    assert!(
        work.rows_read < 60 && work.read_steps < 2000 && work.read_sorts == 0,
        "{work:?}"
    );
    Ok(())
}

#[test]
fn projection_seeks_skip_sibling_classes_after_a_store_upgrade() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("upgrade");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    for start in (0..10_000).step_by(250) {
        store
            .write(|w| {
                for n in start..start + 250 {
                    let mut sibling = row(n, n as u32);
                    sibling.owner = id(101);
                    w.upsert(RELATION, &sibling)?;
                }
                Ok(())
            })
            .unwrap();
    }
    store
        .write(|w| w.upsert(RELATION, &row(10_001, GRANTED)))
        .unwrap();
    store.park().unwrap();
    // A catalog written without scoped indexes still has all the row labels.
    let db = Connection::open(&path).unwrap();
    let table = relation_table(&db);
    db.execute("DELETE FROM meta WHERE k='projection_indexes'", [])
        .unwrap();
    let names = db.prepare("SELECT name FROM sqlite_schema WHERE type='index' AND tbl_name=? AND (name GLOB '*_scoped' OR name GLOB '*_admit_*')")
        .unwrap().query_map([table], |row| row.get::<_, String>(0)).unwrap().collect::<Result<Vec<_>, _>>().unwrap();
    for name in names {
        db.execute_batch(&format!("DROP INDEX {name}")).unwrap();
    }
    drop(db);
    let store = Store::open(&path).unwrap();
    let mut reader = store.reader().unwrap();
    reader.read(|_| Ok(())).unwrap();
    reader.take_work();
    let classes = reader
        .read(|s| {
            assert!(s.projection_admitted(
                RELATION,
                binding::RowScope::space(id(99)),
                |_| true,
                |class| class != WITHHELD
            )?);
            s.projection_classes(RELATION, ORDERED, 0, binding::RowScope::space(id(99)))
        })
        .unwrap();
    assert_eq!(classes, [GRANTED]);
    let work = reader.take_work();
    assert!(
        work.rows_read < 10 && work.read_steps < 500 && work.read_sorts == 0,
        "{work:?}"
    );
}

#[test]
fn upgraded_interface_rows_are_visible_at_the_baseline_batch()
-> Result<(), Box<dyn std::error::Error>> {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::{
        binding::Result,
        instances::{InterfaceCell, InterfaceRow, Labeled},
        log::EventOutcome,
        schema::key::Kind,
        sequencer::{BatchLimits, BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
    };

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("space.sqlite");
    let mut store = Store::open(&path)?;
    store.prepare_instances()?;
    let collection = Id::from_bytes(id(1));
    let occurrence = Id::from_bytes(id(2));
    let row = InterfaceRow {
        instance: id(3),
        plan: id(4),
        existence: 0,
        allow_skip: false,
        fields: [(
            1,
            InterfaceCell::Value(Labeled {
                value: Value::Bool(true),
                label: 0,
            }),
        )]
        .into(),
    };
    let kinds = [(FieldId(1), Kind::Bool)].into();
    let other = Id::from_bytes(id(5));
    store.write(|w| {
        w.put_interface(collection, occurrence, &row, &kinds, &[])?;
        w.put_interface(other, occurrence, &row, &kinds, &[])
    })?;
    store.park()?;
    Connection::open(&path)?.execute("DROP TABLE interface_versions", [])?;

    let mut store = Store::open(&path)?;
    store.prepare_instances()?;
    let check = |store: &Store, collection: Id, current: Option<&InterfaceRow>| -> Result<()> {
        for order in [None, Some(FieldId(1))] {
            let scan = |batch, removed: &[[u8; 32]]| {
                store.read(|s| {
                    s.projected_interfaces(
                        collection,
                        order,
                        batch,
                        removed,
                        |_, _| unreachable!(),
                        |_, _, _| unreachable!(),
                    )
                })
            };
            assert_eq!(scan(Some(0), &[])?, [(occurrence, row.clone())]);
            assert!(scan(Some(0), &[row.instance])?.is_empty());
            let live = scan(None, &[])?;
            assert_eq!(live, current.map(|r| (occurrence, r.clone())).as_slice());
            assert_eq!(scan(Some(1), &[])?, live);
        }
        Ok(())
    };
    check(&store, collection, Some(&row))?;
    check(&store, other, Some(&row))?;

    let mut replacement = row.clone();
    replacement.fields.insert(
        1,
        InterfaceCell::Value(Labeled {
            value: Value::Bool(false),
            label: 0,
        }),
    );
    let event = QueuedEvent {
        ingress: 1,
        principal: id(6),
        target: b"update members".to_vec(),
        retry_key: None,
        plan_hash: row.plan,
        arguments: vec![],
        evidence: None,
        admitted_at_ms: 0,
        random_seed: id(7),
        provenance: None,
    };
    Sequencer::open(&mut store, BatchLimits::default())?.submit(
        vec![event],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            Ok(EventOverlay::new(EventOutcome::Accepted(vec![])))
        },
        BatchOptions {
            write_plane: Some(Box::new(|w, _| {
                w.put_interface(collection, occurrence, &replacement, &kinds, &[])?;
                w.delete_interface(other, occurrence)
            })),
            ..Default::default()
        },
    )?;
    check(&store, collection, Some(&replacement))?;
    check(&store, other, None)?;
    Ok(())
}

#[test]
fn external_handles_share_a_snapshot_and_skip_an_empty_mapping() {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::instances::ExternalInstance;

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space.sqlite")).unwrap();
    store.prepare_instances().unwrap();
    let mut reader = store.reader().unwrap();
    let first = ExternalInstance {
        space: [5; 32],
        instance: Id::from_bytes([4; 32]),
    };
    let last = ExternalInstance {
        space: [3; 32],
        instance: Id::from_bytes([2; 32]),
    };
    let mut candidates = vec![first.handle()];
    for i in 1_u32..1024 {
        let mut id = [0; 32];
        id[..4].copy_from_slice(&i.to_le_bytes());
        candidates.push(Id::from_bytes(id));
    }
    candidates.push(last.handle());
    reader.read(|_| Ok(())).unwrap();
    reader.take_work();
    assert!(
        reader
            .read(|s| s.external_instances(&candidates))
            .unwrap()
            .is_empty()
    );
    let work = reader.take_work();
    assert!(work.rows_read <= 2 && work.read_steps < 100, "{work:?}");

    store
        .write(|w| {
            w.bind_external_instance(first)?;
            w.bind_external_instance(last)
        })
        .unwrap();
    let found = reader.read(|s| s.external_instances(&candidates)).unwrap();
    assert_eq!(
        found,
        [(first.handle(), first), (last.handle(), last)].into()
    );
    assert_eq!(
        reader.read(|s| s.external_instance(last.handle())).unwrap(),
        Some(last)
    );

    reader.take_work();
    assert_eq!(
        reader.read(|s| s.external_instance(last.handle())).unwrap(),
        Some(last)
    );
    assert_eq!(reader.take_work().rows_read, 0);

    Connection::open(dir.path().join("space.sqlite"))
        .unwrap()
        .execute(
            "UPDATE external_instances SET space=zeroblob(32) WHERE handle=?",
            [last.handle().as_bytes()],
        )
        .unwrap();
    assert!(matches!(
        reader.read(|s| s.external_instances(&candidates)),
        Err(Error::Format("Mismatched instance address"))
    ));
    assert!(matches!(
        reader.read(|s| s.external_instance(last.handle())),
        Err(Error::Format("Mismatched instance address"))
    ));
}

/// A server that keeps verified plans asks a store which plans it has, and
/// which lineages have an installation.
#[test]
fn a_store_names_the_lineage_of_each_plan_and_installation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.retained_lineages().unwrap(), []);
    assert_eq!(store.installed_lineages().unwrap(), []);

    let [first, second, linked] = [42, 0xab, 7].map(|n| {
        let mut plan = plan();
        plan.header.lineage = LineageId([n; 32]);
        plan
    });
    for plan in [&second, &first] {
        let lineage = plan.header.lineage;
        store.install_plan(plan).unwrap();
        store.record_installation(lineage, b"descriptor").unwrap();
    }
    store
        .write(|write| write.retain_executable(&linked))
        .unwrap();
    let named = |plans: &[&ExecutablePlan]| {
        plans
            .iter()
            .map(|plan| (executable_hash(plan).unwrap(), plan.header.lineage))
            .collect::<BTreeMap<_, _>>()
    };
    let retained = |store: &Store| store.retained_lineages().map(BTreeMap::from_iter);
    let all = named(&[&first, &second, &linked]);
    assert_eq!(retained(&store).unwrap(), all);
    assert_eq!(
        store.installed_lineages().unwrap(),
        [first.header.lineage, second.header.lineage],
        "a retained plan without an installation is left out"
    );

    // Damage after the header stays unnoticed until something reads the plan.
    let damaged = executable_hash(&linked).unwrap();
    let inspect = Connection::open(&path).unwrap();
    let damage = |executable: &str| {
        let update = format!("UPDATE plans SET executable = {executable} WHERE hash = ?");
        assert_eq!(inspect.execute(&update, [damaged.0]).unwrap(), 1);
    };
    damage("CAST(executable || x'00' AS BLOB)");
    assert_eq!(retained(&store).unwrap(), all);
    assert!(store.first_decodable(&[damaged]).is_err());
    assert!(store.retained_plans().is_err());
    damage("x'00'");
    assert!(retained(&store).is_err());
}

/// A server from before the index leaves files without it, and can write to a
/// file that has it.
#[test]
fn a_store_names_the_plans_that_a_server_without_the_index_stored() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    drop(Store::open(&path).unwrap());
    let other = Connection::open(&path).unwrap();
    let mut expected = BTreeMap::new();
    let mut insert = |n: u8| {
        let mut plan = plan();
        plan.header.lineage = LineageId([n; 32]);
        let hash = executable_hash(&plan).unwrap();
        other
            .execute(
                "INSERT INTO plans (hash, executable) VALUES (?, ?)",
                (hash.0, encode_executable(&plan).unwrap()),
            )
            .unwrap();
        expected.insert(hash, plan.header.lineage);
        expected.clone()
    };
    let retained = |store: &Store| BTreeMap::from_iter(store.retained_lineages().unwrap());

    other.execute_batch("DROP INDEX plans_header").unwrap();
    let before = insert(1);
    let pinned = binding::ParkedRead::open(&path).unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(retained(&store), before);
    drop(pinned);
    let index = "SELECT count(*) FROM sqlite_schema WHERE name = 'plans_header'";
    let indexes = other.query_row(index, [], |row| row.get::<_, i32>(0));
    assert_eq!(indexes.unwrap(), 1);
    let while_open = insert(2);
    assert_eq!(retained(&store), while_open);
    drop(store);
    let after = insert(3);
    assert_eq!(retained(&Store::open(&path).unwrap()), after);
}

#[test]
fn a_space_opens_when_its_plan_headers_exceed_the_wal_batch_limit() {
    // At 512 bytes per page the first index exceeds the metadata batch
    // and the second exceeds even a bulk commit.
    for (count, indexed) in [(3_000u32, true), (60_000, false)] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space");
        let db = Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA page_size = 512; VACUUM").unwrap();
        drop(db);
        drop(Store::open(&path).unwrap());
        let mut db = Connection::open(&path).unwrap();
        let tx = db.transaction().unwrap();
        tx.execute_batch("DROP INDEX plans_header").unwrap();
        let mut version = plan();
        let mut expected = BTreeMap::new();
        let mut insert = tx
            .prepare("INSERT INTO plans (hash, executable) VALUES (?, ?)")
            .unwrap();
        for n in 0..count {
            version.header.lineage.0[..4].copy_from_slice(&n.to_le_bytes());
            let hash = executable_hash(&version).unwrap();
            insert
                .execute((hash.0, encode_executable(&version).unwrap()))
                .unwrap();
            expected.insert(hash, version.header.lineage);
        }
        drop(insert);
        tx.commit().unwrap();
        drop(db);

        for _ in 0..2 {
            let store = Store::open(&path).unwrap();
            assert_eq!(
                BTreeMap::from_iter(store.retained_lineages().unwrap()),
                expected
            );
        }
        let db = Connection::open(&path).unwrap();
        let sql = "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='plans_header'),
                          EXISTS(SELECT 1 FROM meta WHERE k='plans_header_too_large')";
        let status = db.query_row(sql, [], |row| {
            Ok((row.get::<_, bool>(0)?, row.get::<_, bool>(1)?))
        });
        assert_eq!(status.unwrap(), (indexed, !indexed));
    }
}

#[test]
fn a_store_refuses_an_installation_key_that_names_no_lineage() {
    for lineage in ["2a", &"é".repeat(32), &"zz".repeat(32)] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("space");
        let mut store = Store::open(&path).unwrap();
        store.record_installation(LINEAGE, b"descriptor").unwrap();
        assert_eq!(store.installed_lineages().unwrap(), [LINEAGE]);
        let key = format!("installation/{lineage}");
        let insert = "INSERT INTO meta VALUES (?, x'00')";
        Connection::open(&path)
            .unwrap()
            .execute(insert, [key])
            .unwrap();
        let error = store.installed_lineages().unwrap_err();
        assert!(
            matches!(error, Error::Format("Invalid installation key")),
            "{lineage}: {error:?}"
        );
    }
}
