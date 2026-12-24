#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{collections::BTreeMap, path::Path};

use commonfabric_core_ir::plan::{
    ExecutablePlan, FieldDef, FieldId, FieldType, Header, LineageId, ProfileHash, RelationDef,
    RelationId, RelationSource, RowKind, Scope, StorageClass, TypeDef, TypeId,
};
use commonfabric_core_store::{
    binding::{Row, RowLabels, Store, Window},
    image::{self, FieldKind, MemoryImage, RelationColumnSpec, Slot},
    park::{LoadError, ParkSchedule, ParkedSpace, SpaceLifecycle},
    schema::{Index, RelationKey, Value, key::Kind},
};

const A: RelationKey = RelationKey {
    lineage: LineageId([1; 32]),
    relation: RelationId(1),
};
const B: RelationKey = RelationKey {
    relation: RelationId(2),
    ..A
};
const KIB: usize = 1024;

fn plan() -> ExecutablePlan {
    let fields = BTreeMap::from([StorageClass::Packed, StorageClass::Column].map(|storage| {
        let n = u32::from(storage == StorageClass::Column);
        (
            FieldId(n + 1),
            FieldDef {
                ty: FieldType {
                    ty: TypeId(n),
                    optional: true,
                    requires_integrity: None,
                },
                nested_path: None,
                storage,
                default: None,
                floor: None,
                write_ceiling: None,
            },
        )
    }));
    let relation = RelationDef {
        row_type: TypeId(2),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        owner_column: None,
        policies: Default::default(),
        allow_skip: false,
        indexes: Default::default(),
        source: RelationSource::Stored,
        fields: fields.clone(),
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([1; 32]),
            lineage: A.lineage,
        },
        types: vec![
            TypeDef::Bytes,
            TypeDef::String,
            TypeDef::Row {
                fields: fields.into_iter().map(|(id, f)| (id, f.ty)).collect(),
            },
        ],
        relations: BTreeMap::from([(A.relation, relation.clone()), (B.relation, relation)]),
        inputs: Default::default(),
        queries: Default::default(),
        views: Default::default(),
        constants: vec![],
        functions: Default::default(),
        handlers: Default::default(),
        rules: Default::default(),
        effects: Default::default(),
        templates: Default::default(),
        sub_plans: Default::default(),
        policies: Default::default(),
        labels: Default::default(),
        interface: Default::default(),
    }
}

fn id(n: u32) -> [u8; 32] {
    format!("{n:032}").as_bytes().try_into().unwrap()
}

fn row(n: u32, len: usize) -> Row {
    let mut bytes = vec![n as u8; len];
    bytes[..4].copy_from_slice(&n.to_be_bytes());
    Row {
        id: id(n),
        partition: 0,
        owner: id(n % 50),
        issuer: None,
        labels: RowLabels::default(),
        expiry: None,
        version: 1,
        occurrence: None,
        fields: BTreeMap::from([
            (1, Value::Bytes(bytes)),
            (2, Value::Text(vec![b'a'; if n == 0 { 512 } else { 513 }])),
        ]),
        field_labels: BTreeMap::from([(1, 17)]),
        reference_labels: BTreeMap::new(),
        visibility: BTreeMap::from([(Index::Owner, 0)]),
    }
}

fn seed(path: &Path, count: u32, len: usize) -> RelationColumnSpec {
    let mut store = Store::open(path).unwrap();
    store.install_plan(&plan()).unwrap();
    let spec = RelationColumnSpec {
        fields: BTreeMap::from([
            (1, FieldKind::Value(Kind::Bytes)),
            (2, FieldKind::Value(Kind::Text)),
        ]),
        indexes: store.image_indexes(A).unwrap(),
    };
    for start in (0..count).step_by(16) {
        store
            .write(|w| {
                for n in start..(start + 16).min(count) {
                    w.upsert(A, &row(n, len))?;
                    w.upsert(B, &row(n, len))?;
                }
                Ok(())
            })
            .unwrap();
    }
    store.park().unwrap();
    spec
}

fn space(path: &Path, budget: usize) -> SpaceLifecycle<'static> {
    let mut descriptor = ParkedSpace::new(path);
    descriptor.memory_budget = budget;
    SpaceLifecycle::new(descriptor)
}

fn indexed(open: &commonfabric_core_store::park::OpenSpace<'_>, n: u32) {
    let before = open.image_bytes();
    let (_, work) = open
        .read(|s| {
            for i in 0..1000 {
                assert_eq!(s.get(A, &id(i % n))?.unwrap().id, id(i % n));
            }
            for i in 0..50 {
                let rows = s.window(
                    A,
                    Window {
                        index: Index::Owner,
                        class: 0,
                        prefix: &[Some(Value::Ref(id(i)))],
                        reverse: false,
                        limit: 1,
                    },
                )?;
                assert_eq!(rows[0].owner, id(i));
            }
            assert_eq!(
                s.window(
                    A,
                    Window {
                        index: Index::Owner,
                        class: 0,
                        prefix: &[],
                        reverse: false,
                        limit: 20
                    }
                )?
                .len(),
                20
            );
            Ok(())
        })
        .unwrap();
    assert_eq!(work.rows_decoded, 1070);
    assert_eq!(work.read_sorts, 0);
    assert!(open.loaded_relation(A).is_none());
    assert_eq!(open.image_bytes(), before);
}

#[test]
fn t_store_28_refuses_a_pass_and_keeps_sqlite_seeks_available_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("budget");
    let spec = seed(&path, 1000, 600);
    let mut life = space(&path, 64 * KIB);
    for _ in 0..2 {
        let open = life.open_space(0, |_| Ok(())).unwrap();
        let arena = open.image_accounting();
        let baseline = arena.total_bytes();
        assert!(
            matches!(open.load_relation(A,&spec),Err(LoadError::BudgetExceeded{relation:A,budget:65536,resident}) if resident==baseline)
        );
        assert_eq!(open.image_bytes(), baseline);
        indexed(open, 1000);
        eprintln!("Refused pass and 1,070 indexed reads: {baseline} bytes");
        life.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
        assert_eq!(arena.total_bytes(), 0);
    }
}

#[test]
fn observed_rows_share_only_requested_blobs_with_the_image() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reuse");
    let spec = seed(&path, 4, KIB);
    let store = Store::open(&path).unwrap();
    for parallel in [false, true] {
        let arena = MemoryImage::new(Default::default()).accounting();
        let selected = |row: &image::Row| row.owner != id(0);
        let (_, loaded) = if parallel {
            store
                .relation_reader()
                .unwrap()
                .load_relation(&arena, A, &spec, selected, |_| {})
        } else {
            store.read(|s| s.load_inline(&arena, A, &spec, selected, |_| {}))
        }
        .unwrap();
        // Rows 1 through 3 share the same 513-byte column value.
        assert_eq!(arena.blob_cache_bytes(), 3 * KIB + 513);
        store.take_work();
        for n in 1..4 {
            assert_eq!(loaded.try_row(Slot(n)).unwrap(), Some(row(n, KIB).into()));
        }
        assert_eq!(store.take_work().rows_read, 0);
        assert_eq!(loaded.try_row(Slot(0)).unwrap(), Some(row(0, KIB).into()));
        assert_eq!(store.take_work().rows_read, 1);
        drop(loaded);
        assert_eq!(arena.blob_cache_bytes(), 0);
    }
}

#[test]
fn observed_blob_reuse_respects_the_space_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bounded");
    let spec = seed(&path, 16, 64 * KIB);
    let store = Store::open(&path).unwrap();
    let arena = MemoryImage::with_budget(Default::default(), 512 * KIB)
        .unwrap()
        .accounting();
    let (_, loaded) = store
        .read(|s| s.load_inline(&arena, A, &spec, |_| true, |_| {}))
        .unwrap();
    assert!(arena.blob_cache_bytes() <= 128 * KIB);
    assert!(arena.total_bytes() <= arena.budget_bytes());
    for n in 0..16 {
        assert_eq!(
            loaded.try_row(Slot(n)).unwrap(),
            Some(row(n, 64 * KIB).into())
        );
    }
    assert!(arena.blob_cache_bytes() <= 128 * KIB);
}

#[test]
fn t_store_76_reads_only_requested_fields_and_parks_the_cache_and_order() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large");
    const LEN: usize = 64 * KIB;
    let spec = seed(&path, 160, LEN);
    let mut life = space(&path, 1024 * KIB);
    for _ in 0..2 {
        let open = life.open_space(0, |_| Ok(())).unwrap();
        let arena = open.image_accounting();
        open.load_relation(A, &spec).unwrap();
        let loaded = open.loaded_relation(A).unwrap();
        let baseline = arena.total_bytes();
        assert!(baseline < 128 * KIB);
        assert_eq!(loaded.field_label(Slot(1), 1), Some(17));
        assert_eq!(loaded.field(Slot(0), 2), Some(Value::Text(vec![b'a'; 512])));
        assert_eq!(arena.blob_cache_bytes(), 0);
        assert_eq!(loaded.field(Slot(1), 2), Some(Value::Text(vec![b'a'; 513])));
        assert_eq!(arena.blob_cache_bytes(), 513);
        let mut peak = 0;
        for n in 0..160 {
            assert_eq!(
                loaded.try_field(Slot(n), 1).unwrap().unwrap(),
                row(n, LEN).fields[&1]
            );
            peak = peak.max(arena.total_bytes());
            assert!(arena.total_bytes() <= arena.budget_bytes());
            assert!(arena.blob_cache_bytes() <= 4 * LEN);
            if n >= 3 {
                assert_eq!(arena.total_bytes(), baseline + 4 * LEN);
            }
        }
        assert_eq!(open.image_row(A, &id(0)), Some(row(0, LEN).into()));
        loaded
            .window(image::Window {
                index: Index::Owner,
                class: 0,
                prefix: &[],
                reverse: false,
                limit: 1,
            })
            .unwrap();
        assert!(arena.total_bytes() > peak);
        eprintln!(
            "10 MiB read: loaded {baseline}, scan peak {peak}, ordered {}, cache {}",
            arena.total_bytes(),
            arena.blob_cache_bytes()
        );
        let mut views = BTreeMap::from([(A, vec![0u8; KIB])]);
        life.park_with_views(&ParkSchedule::default(), |_| Ok(()), || views.clear())
            .unwrap();
        assert!(views.is_empty());
        assert_eq!(arena.total_bytes(), 0);
        assert_eq!(arena.blob_cache_bytes(), 0);
    }
}

#[test]
fn pressure_releases_idle_images_only_after_the_last_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pressure");
    let spec = seed(&path, 512, 1024);
    let store = Store::open(&path).unwrap();
    let mut image =
        MemoryImage::with_budget(store.read(|s| s.image_positions()).unwrap(), 200 * KIB).unwrap();
    let baseline = image.total_bytes();
    store.read(|s| image.load_relation(s, A, &spec)).unwrap();
    let pinned = image.reader().durable();
    let bytes = image.total_bytes();
    assert!(store.read(|s| image.load_relation(s, B, &spec)).is_err());
    assert_eq!(image.relation_bytes(A), 0);
    assert!(image.total_bytes() >= bytes && image.total_bytes() <= 200 * KIB);
    assert!(pinned.relation(A).unwrap().field(Slot(1), 1).is_some());
    drop(pinned);
    assert_eq!(image.total_bytes(), baseline);
    store.read(|s| image.load_relation(s, B, &spec)).unwrap();
    store.read(|s| image.load_relation(s, A, &spec)).unwrap();
    assert_eq!(image.relation_bytes(B), 0);
    assert!(image.sequenced().relation(A).is_some());
    assert!(store.read(|s| image.load_relation(s, B, &spec)).is_err());
    assert!(image.relation_bytes(A) > 0);
    assert_eq!(image.drop_unused_relations(12, 2).unwrap(), [A]);
    assert_eq!(image.total_bytes(), baseline);
    eprintln!("Pressure: one relation {bytes}, released to {baseline}");
}

#[test]
#[ignore = "builds the million-row T-STORE-28 SQLite fixture"]
fn t_store_28_million_rows_and_ten_gb_logical_payload() {
    use commonfabric_core_kernel::LabelDictionary;
    use commonfabric_core_oplib::{search::Options, text::Text};
    use commonfabric_core_store::search::{
        Access, Document, Index as TextIndex, RowKey, RowMode, Source, Window as TextWindow,
    };

    const TEXT: TextIndex = TextIndex { id: 1, fields: 1 };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scale");
    let spec = seed(&path, 1000, 10000);
    let mut store = Store::open(&path).unwrap();
    store
        .write(|w| {
            w.create_text_index(TEXT)?;
            let mut first = row(0, 10000);
            first.fields.insert(2, Value::Text(b"needle".to_vec()));
            w.upsert(A, &first)?;
            w.change_text_index(
                TEXT,
                None,
                Some(&Document {
                    key: &RowKey {
                        relation: 1,
                        id: id(0).to_vec(),
                    },
                    position: 0,
                    existence: 0,
                    contribution: 0,
                    equality: b"",
                    fields: &[Text::from("needle")],
                    tested: &[],
                }),
            )?;
            Ok(())
        })
        .unwrap();
    store.park().unwrap();
    let mut baseline = None;
    for count in [1000, 1_000_000] {
        if count > 1000 {
            // Replicate only the packed address. The 10 GB logical column
            // uses the binding's normal deduplication and reference count.
            let mut db = rusqlite::Connection::open(&path).unwrap();
            let table = format!("r_{}_1", "01".repeat(32));
            let tx = db.transaction().unwrap();
            tx.execute(&format!(
                "WITH RECURSIVE seq(n) AS (VALUES(1000) UNION ALL SELECT n+1 FROM seq WHERE n<999999)
                 INSERT INTO {table}(id,part,owner,decl,deriv,integ,exist,link,version,rest,v_owner)
                 SELECT CAST(printf('%032d',n) AS BLOB),0,CAST(printf('%032d',n%50) AS BLOB),0,0,0,0,0,1,
                        (SELECT rest FROM {table} WHERE id=?),0 FROM seq"
            ),[id(0)]).unwrap();
            assert_eq!(tx.execute(&format!("UPDATE blobs SET refs=refs+999000 WHERE hash=(SELECT substr(rest,-32) FROM {table} WHERE id=?)"),[id(0)]).unwrap(),1);
            tx.commit().unwrap();
            db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
        }
        let mut life = space(&path, image::DEFAULT_MEMORY_BUDGET);
        let open = life.open_space(0, |_| Ok(())).unwrap();
        let arena = open.image_accounting();
        assert_eq!(
            *baseline.get_or_insert(arena.total_bytes()),
            arena.total_bytes()
        );
        indexed(open, count);
        let (results, _) = open
            .read(|s| {
                let mut dictionary = LabelDictionary::new();
                let mut access = Access {
                    known_existence: &[0].into(),
                    readable: &[(0, dictionary.public())].into(),
                    dictionary: &mut dictionary,
                    mode: RowMode::Strict,
                };
                Ok(s.search_text(
                    &[Source {
                        index: TEXT,
                        equality: b"",
                    }],
                    &mut access,
                    &Text::from("needle"),
                    &Options {
                        weights: None,
                        any: false,
                        prefix: false,
                    },
                    TextWindow {
                        offset: 0,
                        limit: 10,
                        after: None,
                    },
                    |s, _, key| {
                        let row = s.get(A, &key.id.as_slice().try_into().unwrap())?.unwrap();
                        let Value::Text(bytes) = &row.fields[&2] else {
                            panic!("Missing text")
                        };
                        Ok(vec![Text::from_index_key(bytes).unwrap()])
                    },
                ))
            })
            .unwrap();
        assert_eq!(results.unwrap().hits.len(), 1);
        if count > 1000 {
            assert!(matches!(
                open.load_relation(A, &spec),
                Err(LoadError::BudgetExceeded { .. })
            ));
        }
        assert!(open.loaded_relation(A).is_none());
        assert!(open.read(|s| s.get(A, &id(count - 1))).unwrap().0.is_some());
        assert_eq!(Some(arena.total_bytes()), baseline);
        eprintln!("T-STORE-28 {count} rows, {} bytes", arena.total_bytes());
        life.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
        assert_eq!(arena.total_bytes(), 0);
    }
}

#[test]
fn a_cache_hit_refreshes_recency_and_a_miss_checks_the_digest() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("cache");
    let spec = seed(&path, 6, 32 * KIB);
    let mut life = space(&path, 512 * KIB);
    let open = life.open_writer(0, |_| Ok(())).unwrap();
    // A damaged value cannot prevent loading other fields or other rows.
    let db = rusqlite::Connection::open(&path).unwrap();
    let damage = |n| {
        let Value::Bytes(bytes) = &row(n, 32 * KIB).fields[&1] else {
            unreachable!()
        };
        assert_eq!(
            db.execute("UPDATE blobs SET bytes=x'ee' WHERE bytes=?", [bytes])
                .unwrap(),
            1
        );
    };
    damage(5);
    open.load_relation(A, &spec).unwrap();
    let loaded = open.loaded_relation(A).unwrap();
    assert!(loaded.try_field(Slot(5), 1).is_err());
    assert!(loaded.try_row(Slot(5)).is_err());
    assert_eq!(loaded.field_label(Slot(5), 1), Some(17));
    for n in [0, 1, 2, 3, 0, 4] {
        assert_eq!(
            loaded.try_field(Slot(n), 1).unwrap().unwrap(),
            row(n, 32 * KIB).fields[&1]
        );
    }
    damage(0);
    damage(1);
    assert_eq!(
        loaded.try_field(Slot(0), 1).unwrap().unwrap(),
        row(0, 32 * KIB).fields[&1]
    );
    assert!(loaded.try_field(Slot(1), 1).is_err());
}

#[test]
fn staged_values_are_private_and_release_on_abort_or_publication() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("stage");
    let spec = seed(&path, 2, 1024);
    let mut store = Store::open(&path).unwrap();
    let positions = store.read(|s| s.image_positions()).unwrap();
    let mut image = MemoryImage::with_budget(positions.clone(), 512 * KIB).unwrap();
    store.read(|s| image.load_relation(s, A, &spec)).unwrap();
    let arena = image.accounting();
    let before = arena.total_bytes();
    let batch = |len| image::DeltaBatch {
        positions: image::PositionDelta {
            batch: positions.batch + 1,
            generation: positions.generation,
            space_position: positions.space_position,
            ..Default::default()
        },
        changes: vec![image::RowChange::Upsert {
            relation: A,
            row: Box::new(row(0, len).into()),
        }],
    };
    assert_eq!(
        image.sequence(batch(1024 * KIB)),
        Err(image::Error::BUDGET_EXCEEDED)
    );
    assert_eq!(arena.total_bytes(), before);
    image.sequence(batch(192 * KIB)).unwrap();
    assert_eq!(
        image.sequenced().relation(A).unwrap().row(Slot(0)),
        Some(row(0, 192 * KIB).into())
    );
    assert_eq!(arena.blob_cache_bytes(), 0);
    image.abort_sequenced();
    assert_eq!(arena.total_bytes(), before);
    let old = image.reader().durable();
    image.sequence(batch(192 * KIB)).unwrap();
    store.write(|w| w.upsert(A, &row(0, 192 * KIB))).unwrap();
    image.publish_durable();
    assert!(arena.total_bytes() < before + 96 * KIB);
    let now = image.sequenced().relation(A).unwrap();
    assert_eq!(
        now.try_row(Slot(0)).unwrap(),
        Some(row(0, 192 * KIB).into())
    );
    assert_eq!(arena.blob_cache_bytes(), 0);
    assert_eq!(
        old.relation(A).unwrap().try_row(Slot(0)).unwrap(),
        Some(row(0, 1024).into())
    );
    assert_eq!(arena.blob_cache_bytes(), 1024);
}
