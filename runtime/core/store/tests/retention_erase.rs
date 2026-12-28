//! Exercises physical erase through sequenced source and search writes.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{collections::BTreeMap, fs, path::Path};

use commonfabric_core_ir::plan::{
    Direction, ExecutablePlan, FieldDef, FieldId, FieldType, Header, IndexDef, LineageId,
    OrderColumn, OrderKey, ProfileHash, RelationDef, RelationId, RelationSource, RowKind, Scope,
    SearchIndexId, StorageClass, TypeDef, TypeId, VectorSource,
};
use commonfabric_core_oplib::{
    Fuel,
    text::Text,
    vector::{Metric, Vector},
};
use commonfabric_core_store::{
    binding::{Error, Retention, Row, Store},
    log::{EventOutcome, history_floor, read_batch},
    schema::{Index, RelationKey, Value},
    search,
    sequencer::{
        BatchLimits, BatchOptions, ChangeWindow, EventOverlay, OverlayView, QueuedEvent, Sequencer,
        change_floor, read_change_range,
    },
    vectors,
};

const NOTES: RelationKey = RelationKey {
    lineage: LineageId([7; 32]),
    relation: RelationId(1),
};
const TEXT: search::Index = search::Index { id: 1, fields: 1 };
const VECTOR: vectors::Index = vectors::Index {
    id: 2,
    metric: Metric::Euclidean,
};
const ID: [u8; 32] = [9; 32];
const POLICY: Retention = Retention {
    keep_from: 4,
    now_ms: 1_000,
    retry_window_ms: 100,
    vacuum_pages: 3,
};

fn plan() -> ExecutablePlan {
    let fields = [
        StorageClass::Column,
        StorageClass::Column,
        StorageClass::Packed,
    ]
    .into_iter()
    .enumerate()
    .map(|(i, storage)| {
        (
            FieldId(i as u32),
            FieldDef {
                ty: FieldType {
                    ty: TypeId(i as u32),
                    optional: false,
                    requires_integrity: None,
                },
                nested_path: None,
                storage,
                default: None,
                floor: None,
                write_ceiling: None,
            },
        )
    })
    .collect::<BTreeMap<_, _>>();
    let relation = RelationDef {
        row_type: TypeId(3),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields,
        owner_column: None,
        policies: Default::default(),
        allow_skip: false,
        indexes: BTreeMap::from([(
            SearchIndexId(3),
            IndexDef::Ordered {
                keys: vec![OrderKey {
                    column: OrderColumn::Field { field: FieldId(1) },
                    direction: Direction::Descending,
                }],
            },
        )]),
        source: RelationSource::Stored,
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([0; 32]),
            lineage: NOTES.lineage,
        },
        types: vec![
            TypeDef::String,
            TypeDef::Bytes,
            TypeDef::Vector {
                source: VectorSource::Numbers,
            },
            TypeDef::Row {
                fields: relation
                    .fields
                    .iter()
                    .map(|(id, field)| (*id, field.ty.clone()))
                    .collect(),
            },
        ],
        relations: BTreeMap::from([(NOTES.relation, relation)]),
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

struct Note {
    token: &'static str,
    fields: [Text; 1],
    payload: Vec<u8>,
    embedding: vectors::Entry,
}

impl Note {
    fn new(position: u64, token: &'static str, payload: &[u8], values: &[f64]) -> Self {
        Self {
            token,
            fields: [Text::from(token)],
            payload: payload.repeat(4096),
            embedding: vectors::Entry {
                row: search::RowKey {
                    relation: NOTES.relation.0,
                    id: ID.to_vec(),
                },
                position,
                existence: 0,
                contribution: 0,
                key_label: 0,
                equality: vec![],
                key: Some(Vector::new("numbers", values, &mut Fuel::new(u64::MAX)).unwrap()),
            },
        }
    }

    fn document(&self) -> search::Document<'_> {
        search::Document {
            key: &self.embedding.row,
            position: self.embedding.position,
            existence: 0,
            contribution: 0,
            equality: &[],
            fields: &self.fields,
            tested: &[],
        }
    }

    fn components(&self) -> &[f32] {
        self.embedding.key.as_ref().unwrap().components()
    }

    fn row(&self, partition: u32) -> Row {
        Row {
            id: ID,
            partition,
            owner: [1; 32],
            issuer: None,
            labels: Default::default(),
            expiry: None,
            version: 0,
            occurrence: None,
            fields: BTreeMap::from([
                (0, Value::text(&self.fields[0])),
                (1, Value::Bytes(self.payload.clone())),
                (
                    2,
                    Value::Vector(self.components().iter().map(|v| v.to_bits()).collect()),
                ),
            ]),
            field_labels: BTreeMap::new(),
            reference_labels: BTreeMap::new(),
            visibility: BTreeMap::from([(Index::Owner, 0), (Index::Declared(3), 0)]),
        }
    }

    fn needles(&self) -> [Vec<u8>; 3] {
        [
            self.token.as_bytes().to_vec(),
            self.payload[..48].to_vec(),
            self.components()
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect(),
        ]
    }
}

fn event(ingress: u64) -> QueuedEvent {
    QueuedEvent {
        ingress,
        principal: [1; 32],
        target: vec![3; 36],
        retry_key: Some(ingress.to_be_bytes().to_vec()),
        plan_hash: [4; 32],
        arguments: vec![],
        evidence: None,
        admitted_at_ms: ingress as i64 * 10,
        random_seed: [8; 32],
        provenance: None,
    }
}

fn commit(seq: &mut Sequencer<'_>, n: u64, old: Option<&Note>, new: Option<&Note>) {
    seq.submit(
        vec![event(n)],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            let receipt = if n == 1 {
                b"privateoutcomecinnamonwalnut".to_vec()
            } else {
                vec![]
            };
            let mut overlay = EventOverlay::new(EventOutcome::Accepted(receipt));
            if let Some(note) = new {
                overlay.upserts.push((NOTES, note.row(0)));
            } else if old.is_some() {
                overlay.deletes.push((NOTES, ID));
            }
            Ok(overlay)
        },
        BatchOptions {
            coarse_time_ms: n as i64 * 10,
            write_plane: Some(Box::new(|writer, _| {
                writer.change_text_index(
                    TEXT,
                    old.map(Note::document).as_ref(),
                    new.map(Note::document).as_ref(),
                )?;
                writer.change_vector_index(
                    VECTOR,
                    old.map(|v| &v.embedding),
                    new.map(|v| &v.embedding),
                )
            })),
            ..Default::default()
        },
    )
    .unwrap();
}

fn contains(path: &Path, bytes: &[u8]) -> bool {
    fs::read(path)
        .unwrap()
        .windows(bytes.len())
        .any(|window| window == bytes)
}

#[test]
fn t_search_6_sequenced_replacement_and_removal_erase_both_versions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let wal = path.with_extension("sqlite-wal");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    store
        .write(|w| {
            w.create_text_index(TEXT)?;
            w.create_vector_index(VECTOR)
        })
        .unwrap();
    let first = Note::new(
        1,
        "hemlockravenwintergarden",
        b"hidden-row-apple-",
        &[14.234567, -391.523, 75.2546, 55.452342],
    );
    let second = Note::new(
        2,
        "orchardmagpieautumnforest",
        b"hidden-row-pear-",
        &[1223.2345, -32.185135, 446.54531, 39.1792],
    );
    {
        let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        commit(&mut seq, 1, None, Some(&first));
        for needle in first.needles() {
            assert!(contains(&wal, &needle));
        }
        commit(&mut seq, 2, Some(&first), Some(&second));
    }
    store
        .retain_and_reclaim(Retention {
            keep_from: 0,
            ..POLICY
        })
        .unwrap();
    for needle in second.needles() {
        assert!(contains(&path, &needle));
    }
    {
        let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        commit(&mut seq, 3, Some(&second), None);
        commit(&mut seq, 4, None, None);
    }
    store
        .retain_and_reclaim(Retention {
            keep_from: 0,
            ..POLICY
        })
        .unwrap();
    let initial = fs::metadata(&path).unwrap().len();
    let receipt = b"privateoutcomecinnamonwalnut".to_vec();
    assert!(contains(&path, &receipt));
    for note in [&first, &second] {
        assert!(contains(&path, &note.payload[..48]));
    }

    let mut reclaimed = 0;
    for turn in 0..100 {
        let progress = store.retain_and_reclaim(POLICY).unwrap();
        assert_eq!(store.wal_bytes().unwrap(), 0);
        assert!(progress.pages_reclaimed <= u64::from(POLICY.vacuum_pages));
        reclaimed += progress.pages_reclaimed;
        if !progress.cleanup_pending && progress.free_pages == 0 {
            assert_eq!(progress.history_floor, 4);
            break;
        }
        assert!(turn < 99, "{progress:?}");
    }
    assert!(reclaimed > 10);
    assert!(fs::metadata(&path).unwrap().len() < initial);
    let needles = first
        .needles()
        .into_iter()
        .chain(second.needles())
        .chain([receipt]);
    for needle in needles.clone() {
        assert!(!contains(&wal, &needle));
        assert!(!contains(&path, &needle));
    }
    drop(store);
    for needle in needles {
        assert!(!contains(&path, &needle));
        assert!(!wal.try_exists().unwrap() || !contains(&wal, &needle));
    }
    let reopened = Store::open(&path).unwrap();
    reopened
        .reader()
        .unwrap()
        .read(|snapshot| {
            assert_eq!(history_floor(snapshot)?, 4);
            assert_eq!(change_floor(snapshot, 0)?, 3);
            assert!(snapshot.get(NOTES, &ID)?.is_none());
            assert!(read_batch(snapshot, 0, 3)?.is_none());
            assert!(read_batch(snapshot, 0, 4)?.is_some());
            Ok(())
        })
        .unwrap();
}

fn changes(
    snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
    partition: u32,
    after: u64,
) -> commonfabric_core_store::binding::Result<usize> {
    Ok(read_change_range(
        snapshot,
        NOTES,
        ChangeWindow {
            index: Index::Declared(3),
            partition,
            visibility: 0,
            lower: &[],
            upper: &[],
            after,
        },
    )?
    .len())
}

#[test]
fn t_store_15_partition_cursors_survive_interrupted_cleanup_and_shared_keys() {
    use commonfabric_core_store::{events::pending_internal, sequencer::RuleFiring};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("partitions.sqlite");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    store.name_index(NOTES, Index::Declared(3)).unwrap();
    let mut note = Note::new(1, "garden", b"shared", &[1., 2.]);
    note.payload.truncate(1024);
    {
        let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        for batch in 1..=4 {
            let mut input = event(batch);
            if batch == 2 {
                input.retry_key = Some(
                    commonfabric_core_store::two_commit::Ticket {
                        source: [4; 32],
                        generation: 1,
                        batch: 7,
                        ordinal: 3,
                    }
                    .retry_key(),
                );
            }
            seq.submit(
                vec![input],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                    if batch == 1 {
                        overlay.rule_firings.push(RuleFiring {
                            source_ingress: 1,
                            rule: 1,
                            ingress: 100,
                            principal: [1; 32],
                            target: vec![3; 36],
                        });
                    }
                    for id in 1..=12 {
                        let mut row = note.row(if batch == 1 || batch == 4 { 9 } else { 0 });
                        row.id = [if row.partition == 0 { id } else { id + 20 }; 32];
                        overlay.upserts.push((NOTES, row));
                    }
                    Ok(overlay)
                },
                BatchOptions::default(),
            )
            .unwrap();
        }
    }
    assert!(
        store
            .retain_and_reclaim(Retention {
                keep_from: 5,
                ..POLICY
            })
            .is_err()
    );
    assert!(
        store
            .retain_and_reclaim(Retention {
                vacuum_pages: 0,
                ..POLICY
            })
            .is_err()
    );
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            assert_eq!(history_floor(snapshot)?, 0);
            assert!(matches!(
                store.retain_and_reclaim(POLICY),
                Err(Error::CheckpointBusy)
            ));
            assert_eq!(history_floor(snapshot)?, 0);
            Ok(())
        })
        .unwrap();
    for _ in 0..4 {
        assert!(store.retain_and_reclaim(POLICY).unwrap().cleanup_pending);
    }
    drop(store);
    let mut store = Store::open(&path).unwrap();
    for turn in 0..12 {
        if !store.retain_and_reclaim(POLICY).unwrap().cleanup_pending {
            break;
        }
        assert!(turn < 11);
    }
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            assert_eq!(history_floor(snapshot)?, 4);
            assert_eq!(change_floor(snapshot, 0)?, 2);
            assert_eq!(change_floor(snapshot, 9)?, 1);
            assert_eq!(changes(snapshot, 0, 2)?, 0);
            assert_eq!(changes(snapshot, 9, 1)?, 12);
            assert!(matches!(
                changes(snapshot, 9, 0),
                Err(Error::BelowChangeFloor {
                    partition: 9,
                    floor: 1
                })
            ));
            assert_eq!(pending_internal(snapshot)?.len(), 1);
            assert_eq!(
                snapshot.get(NOTES, &[21; 32])?.unwrap().fields[&1],
                Value::Bytes(note.payload.clone())
            );
            Ok(())
        })
        .unwrap();
    let inspect =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    for (query, expected) in [
        ("SELECT count(*) FROM change_index", 24),
        ("SELECT refs FROM change_index_blobs", 12),
        ("SELECT refs % (1 << 60) FROM blobs", 25),
        ("SELECT count(*) FROM events", 3),
        ("SELECT count(*) FROM events WHERE ingress = 2", 1),
    ] {
        assert_eq!(
            inspect
                .query_row(query, [], |row| row.get::<_, i64>(0))
                .unwrap(),
            expected,
            "{query}"
        );
    }
    // The handoff survived ordinary retention. A late acknowledgment
    // removes it even though this batch will never be visited again.
    let mut destination =
        commonfabric_core_store::two_commit::Space::open([7; 32], store, 0, |_| Ok(())).unwrap();
    let receipts = destination.receipts().unwrap();
    assert_eq!(receipts.len(), 1);
    let receipt = &receipts[0];
    destination
        .release_receipt(receipt.ticket, receipt.principal, &receipt.target)
        .unwrap();
    let left: i64 = inspect
        .query_row("SELECT count(*) FROM events WHERE ingress=2", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(left, 0);
}

#[test]
fn a_retry_at_the_inclusive_window_keeps_its_outcome_and_history() {
    use commonfabric_core_store::events::{
        Admission, AdmissionConfig, EventAdmission, EventTarget, PrincipalId,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("retry.sqlite");
    let mut store = Store::open(&path).unwrap();
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    for n in 1..=2 {
        seq.submit(
            vec![event(n)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                Ok(EventOverlay::new(EventOutcome::Accepted(vec![42])))
            },
            BatchOptions::default(),
        )
        .unwrap();
    }
    let policy = Retention {
        keep_from: 2,
        now_ms: 110,
        ..POLICY
    };
    assert_eq!(store.retain_and_reclaim(policy).unwrap().history_floor, 1);
    let progress = store.retain_and_reclaim(policy).unwrap();
    assert!(progress.retry_pending);
    assert_eq!(progress.history_floor, 1);

    let config = AdmissionConfig {
        retry_window_ms: 100,
        ..Default::default()
    };
    let target = EventTarget {
        instance: [3; 32],
        handler: u32::from_le_bytes([3; 4]),
        owning_row: None,
    };
    let retry = |admission: &mut EventAdmission<'_>, n: u64, created, now| {
        admission
            .admit(
                PrincipalId([1; 32]),
                target,
                Some(n.to_be_bytes().to_vec()),
                created,
                now,
            )
            .unwrap()
    };
    let mut admission = EventAdmission::open(store, config, 0, |_| Ok(())).unwrap();
    assert!(matches!(
        retry(&mut admission, 1, 10, 110),
        Admission::Redelivery { ingress: 1, .. }
    ));
    let mut store = admission.into_store();
    let progress = store
        .retain_and_reclaim(Retention {
            now_ms: 111,
            ..policy
        })
        .unwrap();
    assert_eq!(progress.history_floor, 2);
    let mut admission = EventAdmission::open(store, config, 0, |_| Ok(())).unwrap();
    assert!(matches!(
        retry(&mut admission, 1, 10, 111),
        Admission::Refused(_)
    ));
    assert!(matches!(
        retry(&mut admission, 1, 111, 111),
        Admission::New(_)
    ));
    assert!(matches!(
        retry(&mut admission, 2, 20, 111),
        Admission::Redelivery { ingress: 2, .. }
    ));
}

#[test]
fn admission_pins_a_future_dated_retry_across_restart_and_log_only_trim() {
    use commonfabric_core_store::events::{
        Admission, AdmissionConfig, EventAdmission, EventTarget, PrincipalId,
    };
    use commonfabric_core_store::log::trim_batch_log;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("future.sqlite");
    let store = Store::open(&path).unwrap();
    let config = AdmissionConfig {
        retry_window_ms: 100,
        ..Default::default()
    };
    let target = EventTarget {
        instance: [3; 32],
        handler: 1,
        owning_row: None,
    };
    let mut admission = EventAdmission::open(store, config, 0, |_| Ok(())).unwrap();
    let Admission::New(fresh) = admission
        .admit(PrincipalId([1; 32]), target, Some(vec![42]), 900, 50)
        .unwrap()
    else {
        panic!("expected a fresh event")
    };
    let first = fresh.queue([7; 32], vec![], None, 50, [8; 32]);
    let mut store = admission.into_store();
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    for input in [first, event(2)] {
        seq.submit(
            vec![input],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                Ok(EventOverlay::new(EventOutcome::Accepted(vec![42])))
            },
            BatchOptions::default(),
        )
        .unwrap();
    }
    store.park().unwrap();
    let mut store = Store::open(&path).unwrap();
    let policy = Retention {
        keep_from: 2,
        ..POLICY
    };
    assert_eq!(store.retain_and_reclaim(policy).unwrap().history_floor, 1);
    assert!(store.retain_and_reclaim(policy).unwrap().retry_pending);
    assert_eq!(trim_batch_log(&mut store, 2).unwrap(), 2);
    store.retain_and_reclaim(policy).unwrap();
    let mut admission = EventAdmission::open(store, config, 0, |_| Ok(())).unwrap();
    let retry = |admission: &mut EventAdmission<'_>, created, now| {
        admission
            .admit(PrincipalId([1; 32]), target, Some(vec![42]), created, now)
            .unwrap()
    };
    assert!(matches!(
        retry(&mut admission, 900, 1000),
        Admission::Redelivery { ingress: 1, .. }
    ));
    let mut store = admission.into_store();
    store
        .retain_and_reclaim(Retention {
            now_ms: 1001,
            ..policy
        })
        .unwrap();
    let mut admission = EventAdmission::open(store, config, 0, |_| Ok(())).unwrap();
    assert!(matches!(
        retry(&mut admission, 1001, 1001),
        Admission::New(_)
    ));
}

#[test]
fn t_store_15_a_steady_stream_of_large_replacements_keeps_the_file_bounded() {
    use commonfabric_core_store::sequencer::SequencerState;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("steady.sqlite");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    store.name_index(NOTES, Index::Declared(3)).unwrap();
    let mut state = SequencerState::open(&mut store, BatchLimits::default()).unwrap();
    let mut note = Note::new(1, "steady", b"changing-payload", &[1., 2.]);
    for batch in 1..=32 {
        note.payload[0] = batch as u8;
        Sequencer::resume(&mut store, &mut state)
            .submit(
                vec![event(batch)],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                    overlay.upserts.push((NOTES, note.row(0)));
                    Ok(overlay)
                },
                BatchOptions::default(),
            )
            .unwrap();
        let progress = store
            .retain_and_reclaim(Retention {
                keep_from: batch,
                vacuum_pages: 64,
                ..POLICY
            })
            .unwrap();
        assert_eq!(progress.history_floor, batch);
        assert!(!progress.cleanup_pending);
        assert_eq!(progress.free_pages, 0);
        assert_eq!(store.wal_bytes().unwrap(), 0);
        // Two 64 KiB values (the current and prior row), schema, and indexes.
        assert!(fs::metadata(&path).unwrap().len() < 512 * 1024);
    }
    store.park().unwrap();
    let store = Store::open(&path).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            assert_eq!(
                snapshot.get(NOTES, &ID)?.unwrap().fields[&1],
                Value::Bytes(note.payload)
            );
            assert_eq!(change_floor(snapshot, 0)?, 31);
            assert_eq!(changes(snapshot, 0, 31)?, 2);
            Ok(())
        })
        .unwrap();
}

#[test]
fn retirement_splits_blob_deletes_that_together_exceed_the_wal_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.sqlite");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    for batch in 1..=5 {
        seq.submit(
            vec![event(batch)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
                if batch <= 3 {
                    let mut row = Note::new(batch, "large", b"payload", &[1., 2.]).row(0);
                    row.id = [batch as u8; 32];
                    row.fields
                        .insert(1, Value::Bytes(vec![batch as u8; 900_000]));
                    overlay.upserts.push((NOTES, row));
                } else if batch == 4 {
                    overlay.deletes.extend((1..=3).map(|n| (NOTES, [n; 32])));
                }
                Ok(overlay)
            },
            BatchOptions::default(),
        )
        .unwrap();
    }
    let policy = Retention {
        keep_from: 5,
        vacuum_pages: 64,
        ..POLICY
    };
    for _ in 0..32 {
        let progress = store.retain_and_reclaim(policy).unwrap();
        assert_eq!(store.wal_bytes().unwrap(), 0);
        if !progress.cleanup_pending && progress.free_pages == 0 {
            assert_eq!(progress.history_floor, 5);
            assert!(fs::metadata(&path).unwrap().len() < 512 * 1024);
            return;
        }
    }
    panic!("Retirement did not finish");
}
