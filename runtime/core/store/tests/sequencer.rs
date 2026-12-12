//! Exercises batch durability and rewind against the file-backed store.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{cell::Cell, collections::BTreeMap, path::Path};

use commonfabric_core_ir::plan::{
    Direction, ExecutablePlan, FieldDef, FieldId, FieldType, Header, IndexDef, LineageId,
    OrderColumn, OrderKey, ProfileHash, RefKind, RelationDef, RelationId, RelationSource, RowKind,
    Scope, SearchIndexId, StorageClass, TypeDef, TypeId, executable_hash,
};
use commonfabric_core_store::{
    binding::{Error, ReferenceLabels, Result, Row, RowLabels, Store},
    log::{
        BatchRecord, BlobKind, EventOutcome, LoggedArgument, PlaneRecord, PriorFieldValue,
        PriorRowState, RebuiltState, RefusalReason, RemoteBasisEntry, read_batch, rebuild_at_batch,
    },
    schema::{Index, RelationKey, Value},
    sequencer::{
        BatchLimits, BatchOptions, BatchView, DeriveHook, DerivedBatch, DerivedRows, EventOverlay,
        OutboxEntry, OverlayView, QueuedEvent, RowWrites, RuleFiring, Sequencer, SpacePositions,
    },
};
use rusqlite::{Connection, params};
use sha2::{Digest, Sha256};

const LINEAGE: LineageId = LineageId([42; 32]);
const RELATION: RelationKey = RelationKey {
    lineage: LINEAGE,
    relation: RelationId(29),
};
const DERIVED: RelationKey = RelationKey {
    lineage: LINEAGE,
    relation: RelationId(30),
};
const ORDERED: Index = Index::Declared(17);
const INVERSE: Index = Index::Inverse(3);
const SPACE_PRINCIPAL: [u8; 32] = [3; 32];

fn plan() -> ExecutablePlan {
    let fields: BTreeMap<_, _> = [
        (1, 0, StorageClass::Column),
        (2, 1, StorageClass::Packed),
        (3, 2, StorageClass::Column),
        (4, 3, StorageClass::Packed),
        (5, 1, StorageClass::Packed),
    ]
    .into_iter()
    .map(|(id, ty, storage)| {
        (
            FieldId(id),
            FieldDef {
                ty: FieldType {
                    ty: TypeId(ty),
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
    })
    .collect();
    let relation = RelationDef {
        row_type: TypeId(4),
        kind: RowKind::Record,
        scope: Scope::PerSpace,
        fields: fields.clone(),
        owner_column: None,
        policies: Default::default(),
        allow_skip: false,
        indexes: BTreeMap::from([(
            SearchIndexId(17),
            IndexDef::Ordered {
                keys: vec![OrderKey {
                    column: OrderColumn::Field { field: FieldId(1) },
                    direction: Direction::Ascending,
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
            lineage: LINEAGE,
        },
        types: vec![
            TypeDef::Int,
            TypeDef::Bytes,
            TypeDef::Reference {
                kind: RefKind::RowRef {
                    row_type: TypeId(4),
                },
            },
            TypeDef::String,
            TypeDef::Row {
                fields: fields
                    .iter()
                    .map(|(&id, field)| (id, field.ty.clone()))
                    .collect(),
            },
        ],
        relations: BTreeMap::from([
            (RELATION.relation, relation.clone()),
            (DERIVED.relation, relation),
        ]),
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

fn installed(path: &Path) -> Store {
    let mut store = Store::open(path).unwrap();
    store.install_plan(&plan()).unwrap();
    store
}

fn id(number: u64) -> [u8; 32] {
    let mut id = [0; 32];
    id[24..].copy_from_slice(&number.to_be_bytes());
    id
}

fn row(number: u64, partition: u32, value: i64) -> Row {
    Row {
        id: id(number),
        partition,
        owner: id(500),
        issuer: None,
        labels: RowLabels {
            declared: 9,
            derived: 5,
            integrity: 1,
            existence: 2,
            link: 3,
        },
        expiry: None,
        version: -1,
        occurrence: None,
        fields: BTreeMap::from([(1, Value::Int(value)), (3, Value::Ref(id(1000)))]),
        field_labels: BTreeMap::from([(1, 8)]),
        reference_labels: BTreeMap::from([(
            3,
            ReferenceLabels {
                link: 6,
                supplier: 7,
                requirement: 10,
            },
        )]),
        visibility: BTreeMap::from([(Index::Owner, 2), (ORDERED, 8), (INVERSE, 6)]),
    }
}

fn event(ingress: u64) -> QueuedEvent {
    QueuedEvent {
        ingress,
        principal: SPACE_PRINCIPAL,
        target: b"test handler".to_vec(),
        retry_key: None,
        plan_hash: [2; 32],
        arguments: Vec::new(),
        evidence: None,
        admitted_at_ms: -5,
        random_seed: [4; 32],
    }
}

fn accepted() -> EventOverlay {
    EventOverlay::new(EventOutcome::Accepted(vec![1]))
}

fn put(row: Row) -> EventOverlay {
    let mut overlay = accepted();
    overlay.upserts.push((RELATION, row));
    overlay
}

fn rows(store: &Store) -> RebuiltState {
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            Ok(BTreeMap::from([(
                RELATION,
                snapshot
                    .scan_relation(RELATION)?
                    .into_iter()
                    .map(|row| (row.id, row))
                    .collect(),
            )]))
        })
        .unwrap()
}

fn record(store: &Store, batch: u64) -> BatchRecord {
    store
        .reader()
        .unwrap()
        .read(|snapshot| read_batch(snapshot, batch))
        .unwrap()
        .unwrap()
}

fn count(db: &Connection, table: &str) -> usize {
    db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
        row.get(0)
    })
    .unwrap()
}

fn tables(db: &Connection) -> Vec<String> {
    db.prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn relation_table(db: &Connection) -> String {
    db.query_row(
        "SELECT name FROM sqlite_schema WHERE type = 'table' AND name GLOB 'r_*_1d'",
        [],
        |row| row.get(0),
    )
    .unwrap()
}

fn stored_outcomes(path: &Path) -> Vec<(u64, EventOutcome)> {
    let db = Connection::open(path).unwrap();
    let mut query = db
        .prepare("SELECT ingress, outcome FROM events WHERE outcome IS NOT NULL ORDER BY ingress")
        .unwrap();
    query
        .query_map([], |row| Ok((row.get(0)?, row.get::<_, Vec<u8>>(1)?)))
        .unwrap()
        .map(|row| {
            let (ingress, bytes) = row.unwrap();
            (ingress, EventOutcome::decode(&bytes).unwrap())
        })
        .collect()
}

fn outbox(key: u64) -> OutboxEntry {
    OutboxEntry {
        idempotency_key: id(key),
        sink: b"test sink".to_vec(),
        payload: b"payload".to_vec(),
        label: 9,
        principal: SPACE_PRINCIPAL,
        expires_at_ms: 500,
    }
}

fn firing(source_ingress: u64, rule: u32, ingress: u64) -> RuleFiring {
    RuleFiring {
        source_ingress,
        rule,
        ingress,
        principal: SPACE_PRINCIPAL,
        target: b"rule".to_vec(),
    }
}

fn dirty_refusal(ingress: u64, outcome: EventOutcome) -> EventOverlay {
    let mut overlay = EventOverlay::new(outcome);
    overlay.upserts.push((RELATION, row(99, 8, 99)));
    overlay.deletes.push((RELATION, id(2)));
    overlay.outbox.push(outbox(ingress));
    overlay
        .rule_firings
        .push(firing(ingress, 5, 1000 + ingress));
    overlay
        .plane_records
        .push(PlaneRecord::ConsumedClaim { claim: id(ingress) });
    overlay
}

fn mixed(event: &QueuedEvent, view: &mut OverlayView<'_>) -> Result<EventOverlay> {
    let mut overlay = accepted();
    match event.ingress {
        1 => {
            overlay.upserts.push((RELATION, row(1, 0, 10)));
            overlay.upserts.push((RELATION, row(2, 7, 20)));
        }
        2 | 3 => {
            let number = event.ingress - 1;
            let mut prior = view.get(RELATION, &id(number))?.unwrap();
            overlay.version_guards.push((RELATION, prior.id, Some(1)));
            assert_eq!(prior.fields[&1], Value::Int(number as i64 * 10));
            prior.fields.insert(1, Value::Int(number as i64 + 100));
            prior.labels.existence += 1;
            overlay.upserts.push((RELATION, prior));
        }
        4 => {
            overlay = dirty_refusal(4, EventOutcome::Accepted(vec![]));
            overlay.version_guards.push((RELATION, id(2), Some(999)));
        }
        5 => overlay = dirty_refusal(5, EventOutcome::Accepted(vec![])),
        6 => {
            overlay = dirty_refusal(
                6,
                EventOutcome::Refused(RefusalReason::Fault("trap".into())),
            )
        }
        7 => overlay = dirty_refusal(7, EventOutcome::Refused(RefusalReason::OutOfFuel)),
        8 => {
            assert_eq!(
                view.get(RELATION, &id(1))?.unwrap().fields[&1],
                Value::Int(101)
            );
            overlay.deletes.push((RELATION, id(1)));
        }
        9 => {
            overlay.version_guards.push((RELATION, id(1), None));
            overlay.upserts.push((RELATION, row(1, 0, 999)));
        }
        n => overlay
            .upserts
            .push((RELATION, row(n, if n % 2 == 0 { 0 } else { 7 }, n as i64))),
    }
    Ok(overlay)
}

#[test]
fn batch_matches_sequential_effects_with_versions_assigned_per_partition_batch() {
    let dir = tempfile::tempdir().unwrap();
    let batched_path = dir.path().join("batched");
    let sequential_path = dir.path().join("sequential");
    let mut batched_store = installed(&batched_path);
    let mut sequential_store = installed(&sequential_path);
    let mut check = |event: &QueuedEvent, _: &OverlayView<'_>, _: &EventOverlay| {
        if event.ingress == 5 {
            Err(RefusalReason::CommitCheck("policy".into()))
        } else {
            Ok(())
        }
    };

    let mut batched = Sequencer::open(&mut batched_store, BatchLimits::default()).unwrap();
    let report = batched
        .submit(
            (1..=25).rev().map(event).collect(),
            &mut mixed,
            BatchOptions {
                check: Some(&mut check),
                ..BatchOptions::default()
            },
        )
        .unwrap();
    assert_eq!(
        (report.accepted, report.refused, report.relation_writes),
        (21, 4, 18)
    );
    assert_eq!(report.durable.space_position, 1);
    assert_eq!(report.durable.partition_positions, BTreeMap::from([(7, 1)]));
    assert_eq!(
        &report.outcomes[3..7],
        &[
            (4, EventOutcome::Refused(RefusalReason::VersionGuard)),
            (
                5,
                EventOutcome::Refused(RefusalReason::CommitCheck("policy".into()))
            ),
            (
                6,
                EventOutcome::Refused(RefusalReason::Fault("trap".into()))
            ),
            (7, EventOutcome::Refused(RefusalReason::OutOfFuel)),
        ]
    );
    assert!(report.outbox.is_empty());
    assert!(report.rule_firings.is_empty());
    let logged = record(batched.store(), 1);
    assert!(logged.plane_records.is_empty());
    assert_eq!(logged.prior_rows.len(), 18);

    let mut sequential = Sequencer::open(&mut sequential_store, BatchLimits::default()).unwrap();
    let mut outcomes = Vec::new();
    for n in 1..=25 {
        outcomes.extend(
            sequential
                .submit(
                    vec![event(n)],
                    &mut mixed,
                    BatchOptions {
                        check: Some(&mut check),
                        ..BatchOptions::default()
                    },
                )
                .unwrap()
                .outcomes,
        );
    }
    assert_eq!(outcomes, report.outcomes);
    assert_eq!(sequential.durable().space_position, 12);
    assert_eq!(
        sequential.durable().partition_positions,
        BTreeMap::from([(7, 10)])
    );

    let live = (rows(&batched_store), rows(&sequential_store));
    drop(batched_store);
    drop(sequential_store);
    let reopened = (
        rows(&Store::open(&batched_path).unwrap()),
        rows(&Store::open(&sequential_path).unwrap()),
    );
    assert_eq!(live, reopened);
    for (batched, sequential) in [live, reopened] {
        let sequential = &sequential[&RELATION];
        assert_eq!(batched[&RELATION].len(), sequential.len());
        for (&key, batched) in &batched[&RELATION] {
            let n = u64::from_be_bytes(key[24..].try_into().unwrap());
            let mut expected = sequential[&key].clone();
            let version = match n {
                1 => 4,
                2 => 2,
                n if n % 2 == 0 => 4 + (n as i64 - 8) / 2,
                n => 2 + (n as i64 - 9) / 2,
            };
            assert_eq!(expected.version, version, "row {n}");
            assert_eq!(batched.version, 1, "row {n}");
            expected.version = 1;
            assert_eq!(*batched, expected, "row {n}");
        }
    }
    assert_eq!(stored_outcomes(&batched_path), report.outcomes);
    assert_eq!(stored_outcomes(&sequential_path), report.outcomes);
}

#[test]
fn one_hundred_events_commit_with_one_sync_before_and_after_park() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("counts");
    let mut store = installed(&path);
    let mut handler = |event: &QueuedEvent, _: &mut OverlayView<'_>| {
        Ok(put(row(event.ingress, 0, event.ingress as i64)))
    };
    for batch in 1..=2 {
        {
            let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
            sequencer.store().take_work();
            let start = 100 * (batch - 1) + 1;
            let report = sequencer
                .submit(
                    (start..start + 100).map(event).collect(),
                    &mut handler,
                    BatchOptions::default(),
                )
                .unwrap();
            let work = sequencer.store().take_work();
            assert_eq!(work.transactions, 1, "{work:?}");
            assert_eq!(work.syncs, 1, "{work:?}");
            #[cfg(target_os = "macos")]
            assert_eq!(work.full_syncs, 1, "{work:?}");
            assert_eq!(
                (
                    report.events_processed,
                    report.relation_writes,
                    report.change_index_writes
                ),
                (100, 100, 300)
            );
            let db = Connection::open(&path).unwrap();
            assert_eq!(count(&db, &relation_table(&db)), batch as usize * 100);
            assert_eq!(count(&db, "events"), batch as usize * 100);
            assert_eq!(count(&db, "batch_log"), batch as usize);
            assert_eq!(count(&db, "change_index"), batch as usize * 300);
            let log_bytes: usize = db
                .query_row(
                    "SELECT length(record) FROM batch_log WHERE batch = ?",
                    [batch],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(report.log_record_bytes, log_bytes);
        }
        store.park().unwrap();
        store = Store::open(&path).unwrap();
    }

    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let refused = EventOutcome::Refused(RefusalReason::OutOfFuel);
    let report = sequencer
        .submit(
            vec![event(201)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(dirty_refusal(201, refused.clone())),
            BatchOptions::default(),
        )
        .unwrap();
    assert_eq!(
        (
            report.refused,
            report.relation_writes,
            report.change_index_writes
        ),
        (1, 0, 0)
    );
    assert_eq!(report.outcomes, [(201, refused.clone())]);
    assert_eq!(report.durable.space_position, 2);
    drop(store);
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, &relation_table(&db)), 200);
    assert_eq!(count(&db, "events"), 201);
    assert_eq!(count(&db, "batch_log"), 3);
    assert_eq!(count(&db, "change_index"), 600);
    assert_eq!(count(&db, "outbox"), 0);
    assert_eq!(stored_outcomes(&path).last(), Some(&(201, refused)));
}

#[test]
fn backward_rebuild_recovers_every_snapshot_and_retains_shared_large_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history");
    let large = vec![0x94; 16 * 1024];
    let hash: [u8; 32] = Sha256::digest(&large).into();
    let large_text = Value::text(&commonfabric_core_oplib::text::Text::from(
        "A".repeat(5000).as_str(),
    ));
    let mut store = installed(&path);
    let mut expected_tables = tables(&Connection::open(&path).unwrap());
    if !expected_tables.iter().any(|name| name == "outbox") {
        expected_tables.push("outbox".into());
        expected_tables.sort();
    }
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let mut saved = vec![rows(sequencer.store())];
    let mut handler = |event: &QueuedEvent, view: &mut OverlayView<'_>| {
        let mut overlay = accepted();
        match event.ingress {
            1 => {
                let mut original = row(1, 0, 11);
                original.fields.insert(2, Value::Bytes(large.clone()));
                original.fields.insert(4, large_text.clone());
                original.fields.insert(5, Value::Bytes(large.clone()));
                overlay.upserts.push((RELATION, original));
                overlay.upserts.push((RELATION, row(2, 7, 22)));
            }
            2 | 3 => {
                let mut changed = view.get(RELATION, &id(1))?.unwrap();
                changed.fields.insert(1, Value::Int(event.ingress as i64));
                changed.fields.insert(2, Value::Bytes(vec![7; 512]));
                changed.fields.remove(&4);
                changed.field_labels.clear();
                changed.reference_labels.clear();
                changed.visibility.insert(ORDERED, 18);
                changed.issuer = Some(id(94));
                changed.expiry = Some(100);
                changed.labels.derived = 40;
                overlay.upserts.push((RELATION, changed));
            }
            4 => overlay.deletes.push((RELATION, id(1))),
            5 => {
                let mut inserted = row(1, 7, 55);
                inserted.fields.remove(&1);
                overlay.upserts.push((RELATION, inserted));
            }
            6 => {
                let mut changed = view.get(RELATION, &id(1))?.unwrap();
                changed.fields.insert(1, Value::Int(66));
                overlay.upserts.push((RELATION, changed));
                overlay.deletes.push((RELATION, id(2)));
            }
            _ => unreachable!(),
        }
        Ok(overlay)
    };
    for batch in [vec![1], vec![3, 2], vec![4], vec![5], vec![6]] {
        sequencer
            .submit(
                batch.into_iter().map(event).collect(),
                &mut handler,
                BatchOptions::default(),
            )
            .unwrap();
        saved.push(rows(sequencer.store()));
    }
    let second = record(sequencer.store(), 2);
    assert_eq!(second.prior_rows.len(), 1);
    let PriorRowState::Existed(prior) = &second.prior_rows[0].prior else {
        panic!("expected an existing row")
    };
    assert_eq!(prior.prior_header.version, 1);
    assert_eq!(
        prior.changed_fields[&1],
        PriorFieldValue::Inline(Value::Int(11))
    );
    assert_eq!(
        prior.changed_fields[&2],
        PriorFieldValue::BlobHash {
            kind: BlobKind::Bytes,
            hash
        }
    );
    assert!(matches!(
        prior.changed_fields[&4],
        PriorFieldValue::BlobHash {
            kind: BlobKind::Text,
            ..
        }
    ));
    assert!(!prior.changed_fields.contains_key(&5));
    drop(store);

    let store = Store::open(&path).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            for (batch, expected) in saved.iter().enumerate() {
                assert_eq!(
                    &rebuild_at_batch(snapshot, batch as u64, &[RELATION])?,
                    expected,
                    "batch {batch}"
                );
            }
            assert!(rebuild_at_batch(snapshot, 6, &[RELATION]).is_err());
            Ok(())
        })
        .unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "blobs"), 2);
    let refs: u64 = db
        .query_row("SELECT refs FROM blobs WHERE hash = ?", [hash], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(refs, 2);
    let changes: Vec<(u32, i32)> = db.prepare(
        "SELECT vis, op FROM change_index WHERE id = ? AND idx = 17 AND part = 0 AND position = 2 ORDER BY op",
    ).unwrap().query_map([id(1)], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
        .collect::<rusqlite::Result<_>>().unwrap();
    assert_eq!(changes, [(8, -1), (18, 1)]);
    let records: Vec<Vec<u8>> = db
        .prepare("SELECT record FROM batch_log")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(records.iter().all(|record| record.len() < large.len()));
    assert_eq!(tables(&db), expected_tables);
    db.execute("DELETE FROM batch_log WHERE batch = 3", [])
        .unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            assert!(matches!(
                rebuild_at_batch(snapshot, 1, &[RELATION]),
                Err(Error::Format("Batch log has a gap in retained history"))
            ));
            Ok(())
        })
        .unwrap();
}

#[test]
fn logged_evidence_replays_across_plan_hashes_with_canonical_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original");
    let replay_path = dir.path().join("replay");
    let mut store = installed(&path);
    let old_plan = executable_hash(&plan()).unwrap().0;
    let mut updated = plan();
    updated.header.language_version += 1;
    let new_plan = executable_hash(&updated).unwrap().0;
    assert_ne!(old_plan, new_plan);
    let content = b"approved content";
    let proof: [u8; 32] = Sha256::digest(content).into();
    let consumed = Cell::new(0);
    let mut handler = |event: &QueuedEvent, _: &mut OverlayView<'_>| {
        assert_eq!(event.evidence.as_deref(), Some(proof.as_slice()));
        assert_eq!(event.arguments[0].value, content);
        let plan_value = match event.plan_hash {
            hash if hash == old_plan => 13,
            hash if hash == new_plan => 29,
            hash => panic!("unexpected replay plan hash {hash:?}"),
        };
        let mut written = row(
            event.ingress,
            0,
            event.admitted_at_ms + i64::from(event.random_seed[0]) + plan_value,
        );
        written.labels.derived = event.arguments[0].label;
        let mut overlay = put(written);
        overlay.plane_records.push(PlaneRecord::ConsumedClaim {
            claim: id(event.ingress),
        });
        Ok(overlay)
    };
    for (ingress, hash) in [(1, old_plan), (2, new_plan)] {
        if ingress == 2 {
            store.install_plan(&updated).unwrap();
        }
        let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        let mut queued = event(ingress);
        queued.plan_hash = hash;
        queued.evidence = Some(proof.to_vec());
        queued.admitted_at_ms = 50 + ingress as i64;
        queued.random_seed = [ingress as u8; 32];
        queued.arguments = vec![LoggedArgument {
            value: content.to_vec(),
            label: 34,
        }];
        seq.submit(
            vec![queued],
            &mut handler,
            BatchOptions {
                coarse_time_ms: 172,
                remote_basis: vec![
                    RemoteBasisEntry {
                        space_id: id(3),
                        generation: 2,
                        position: 9,
                    },
                    RemoteBasisEntry {
                        space_id: id(2),
                        generation: 4,
                        position: 12,
                    },
                ],
                write_plane: Some(Box::new(|writer, records| {
                    assert_eq!(records, [PlaneRecord::ConsumedClaim { claim: id(ingress) }]);
                    assert!(writer.get(RELATION, &id(ingress))?.is_some());
                    consumed.set(consumed.get() + records.len());
                    Ok(())
                })),
                ..BatchOptions::default()
            },
        )
        .unwrap();
    }

    drop(store);
    let store = Store::open(&path).unwrap();
    let mut replay = installed(&replay_path);
    let mut replay = Sequencer::open(&mut replay, BatchLimits::default()).unwrap();
    for batch in 1..=2 {
        let record = record(&store, batch);
        assert_eq!(record.header.coarse_time_ms, 172);
        assert_eq!(record.remote_basis[0].space_id, id(2));
        assert_eq!(record.remote_basis[1].position, 9);
        assert_eq!(
            record.events[0].plan_hash,
            if batch == 1 { old_plan } else { new_plan }
        );
        let encoded = record.encode().unwrap();
        assert_eq!(
            BatchRecord::decode(&encoded).unwrap().encode().unwrap(),
            encoded
        );
        for len in 0..encoded.len() {
            let error = BatchRecord::decode(&encoded[..len]).unwrap_err();
            assert!(error.offset <= len, "{error}");
            assert!(error.to_string().contains(" at byte "));
        }
        let mut wrong_version = encoded.clone();
        wrong_version[4] = 2;
        let error = BatchRecord::decode(&wrong_version).unwrap_err();
        assert_eq!(error.offset, 4);
        assert!(error.check.contains("version"));
        let mut wrong_tag = encoded;
        let tag = wrong_tag
            .windows(8)
            .position(|window| window == b"Accepted")
            .unwrap();
        wrong_tag[tag] = b'Z';
        let error = BatchRecord::decode(&wrong_tag).unwrap_err();
        assert!(error.check.contains("unknown variant"), "{error}");
        assert!(error.offset >= tag);

        let event = &record.events[0];
        let report = replay
            .submit(
                vec![QueuedEvent::from_logged(event)],
                &mut handler,
                BatchOptions::default(),
            )
            .unwrap();
        assert_eq!(report.outcomes, [(event.ingress, event.outcome.clone())]);
    }
    assert_eq!(consumed.get(), 2);
    assert_eq!(rows(&store), rows(replay.store()));
}

#[test]
fn writer_epoch_is_checked_again_inside_the_write_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("epoch");
    let mut first = installed(&path);
    let mut second = Store::open(&path).unwrap();
    let mut stale = Sequencer::open(&mut first, BatchLimits::default()).unwrap();
    stale.store().take_work();
    let ran = Cell::new(false);
    let result = stale.submit(
        vec![event(1)],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            ran.set(true);
            let replacement = Sequencer::open(&mut second, BatchLimits::default())?;
            assert_eq!(replacement.durable().batch, 0);
            Ok(put(row(1, 7, 10)))
        },
        BatchOptions::default(),
    );
    assert!(ran.get());
    assert!(matches!(result, Err(Error::Format("Stale writer epoch"))));
    assert_eq!(stale.sequenced(), stale.durable());
    assert_eq!(stale.durable().batch, 0);
    let work = stale.store().take_work();
    assert_eq!(
        (work.rows_written, work.transactions, work.syncs),
        (0, 0, 0)
    );

    drop(first);
    drop(second);
    let mut store = Store::open(&path).unwrap();
    let mut fresh = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    assert!(rows(fresh.store())[&RELATION].is_empty());
    assert_eq!(fresh.durable().batch, 0);
    assert_eq!(
        fresh
            .submit(
                vec![event(2)],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| { Ok(put(row(2, 7, 20))) },
                BatchOptions::default()
            )
            .unwrap()
            .durable
            .batch,
        1
    );
}

#[test]
fn a_failed_batch_releases_nothing_and_reopens_at_the_durable_position() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollback");
    let mut store = installed(&path);
    let mut handler = |event: &QueuedEvent, _: &mut OverlayView<'_>| {
        let mut overlay = put(row(1, 0, event.ingress as i64));
        if event.ingress == 2 {
            overlay.upserts.push((RELATION, row(2, 8, 50)));
            overlay.outbox.push(outbox(9));
            overlay.rule_firings.push(firing(2, 4, 100));
            overlay
                .plane_records
                .push(PlaneRecord::ConsumedClaim { claim: id(2) });
        }
        Ok(overlay)
    };
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let first = sequencer
        .submit(vec![event(1)], &mut handler, BatchOptions::default())
        .unwrap();
    let before = rows(sequencer.store());
    let db = Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TRIGGER fail_batch BEFORE INSERT ON batch_log
        WHEN NEW.batch = 2 BEGIN SELECT RAISE(ABORT, 'batch log refused'); END;",
    )
    .unwrap();
    let mut reader = sequencer.store().reader().unwrap();
    let saw_provisional = Cell::new(false);
    sequencer.store().take_work();
    let failure = sequencer.submit(
        vec![event(2)],
        &mut handler,
        BatchOptions {
            write_plane: Some(Box::new(|writer, records| {
                assert_eq!(records.len(), 1);
                assert!(writer.get(RELATION, &id(2))?.is_some());
                reader.read(|snapshot| {
                    assert_eq!(
                        snapshot.get(RELATION, &id(1))?.unwrap().fields[&1],
                        Value::Int(1)
                    );
                    assert!(snapshot.get(RELATION, &id(2))?.is_none());
                    assert!(read_batch(snapshot, 2)?.is_none());
                    Ok(())
                })?;
                saw_provisional.set(true);
                Ok(())
            })),
            ..BatchOptions::default()
        },
    );
    assert!(saw_provisional.get());
    assert!(matches!(failure, Err(Error::Sqlite(_))));
    assert_eq!(sequencer.sequenced(), &first.durable);
    assert_eq!(sequencer.durable(), &first.durable);
    let work = sequencer.store().take_work();
    assert_eq!(work.transactions, 0);
    assert_eq!(work.syncs, 0);
    assert!(work.rows_written > 0, "{work:?}");
    assert_eq!(rows(sequencer.store()), before);
    assert_eq!(count(&db, "events"), 1);
    assert_eq!(count(&db, "batch_log"), 1);
    assert_eq!(count(&db, "change_index"), 3);
    assert_eq!(count(&db, "partitions"), 0);
    assert_eq!(count(&db, "outbox"), 0);
    assert!(
        sequencer
            .submit(vec![event(2)], &mut handler, BatchOptions::default())
            .is_err()
    );
    db.execute_batch("DROP TRIGGER fail_batch").unwrap();
    drop(reader);
    drop(db);
    drop(store);

    let mut store = Store::open(&path).unwrap();
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    assert_eq!(sequencer.durable(), &first.durable);
    assert_eq!(rows(sequencer.store()), before);
    let report = sequencer
        .submit(vec![event(2)], &mut handler, BatchOptions::default())
        .unwrap();
    assert_eq!(report.outcomes, [(2, EventOutcome::Accepted(vec![1]))]);
    assert_eq!(report.outbox, [outbox(9)]);
    assert_eq!(report.rule_firings, [firing(2, 4, 100)]);
    drop(store);
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "outbox"), 1);
    assert_eq!(count(&db, "events"), 3);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM events WHERE ingress = 100 AND outcome IS NULL",
            [],
            |row| row.get::<_, u64>(0)
        )
        .unwrap(),
        1
    );
}

#[test]
fn reopening_recovers_generation_and_positions_even_for_partitions_untouched_at_the_head() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("positions");
    let mut store = installed(&path);
    let db = Connection::open(&path).unwrap();
    db.execute(
        "INSERT INTO meta VALUES ('generation', ?)",
        [11_u64.to_le_bytes()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO partitions VALUES (?, ?, 0)",
        params![9, id(90)],
    )
    .unwrap();
    drop(db);

    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let mut handler = |event: &QueuedEvent, _: &mut OverlayView<'_>| {
        let mut overlay = put(row(1, 0, event.ingress as i64));
        let partition = if event.ingress == 1 { 9 } else { 7 };
        overlay
            .upserts
            .push((RELATION, row(event.ingress + 1, partition, 44)));
        Ok(overlay)
    };
    for n in 1..=2 {
        sequencer
            .submit(vec![event(n)], &mut handler, BatchOptions::default())
            .unwrap();
    }
    let expected = SpacePositions {
        generation: 11,
        batch: 2,
        space_position: 2,
        partition_positions: BTreeMap::from([(7, 1), (9, 1)]),
    };
    assert_eq!(sequencer.durable(), &expected);
    drop(store);

    let mut store = Store::open(&path).unwrap();
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    assert_eq!(
        record(sequencer.store(), 2).header.partition_positions,
        BTreeMap::from([(0, 2), (7, 1)])
    );
    assert_eq!(sequencer.durable(), &expected);
    assert_eq!(sequencer.sequenced(), &expected);
    let report = sequencer
        .submit(vec![event(3)], &mut handler, BatchOptions::default())
        .unwrap();
    assert_eq!(
        report.durable,
        SpacePositions {
            batch: 3,
            space_position: 3,
            partition_positions: BTreeMap::from([(7, 2), (9, 1)]),
            ..expected
        }
    );
    let rows = rows(sequencer.store());
    assert_eq!(rows[&RELATION][&id(1)].version, 3);
    assert_eq!(rows[&RELATION][&id(2)].version, 1);
    assert_eq!(rows[&RELATION][&id(4)].version, 2);
    let db = Connection::open(&path).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT principal FROM partitions WHERE part = 9",
            [],
            |row| row.get::<_, [u8; 32]>(0)
        )
        .unwrap(),
        id(90)
    );
}

#[derive(Default)]
struct Derive {
    previews: usize,
    passes: usize,
}

impl Derive {
    fn derived(view: &BatchView<'_>) -> Result<Row> {
        let mut row = view.get(RELATION, &id(1))?.unwrap();
        row.id = id(5);
        Ok(row)
    }
}

impl DeriveHook for Derive {
    fn flush(&mut self, relation: RelationKey, view: &BatchView<'_>) -> Result<DerivedRows> {
        assert_eq!(relation, DERIVED);
        self.previews += 1;
        Ok(DerivedRows {
            upserts: vec![Self::derived(view)?],
            deletes: vec![],
        })
    }

    fn finish(&mut self, view: &BatchView<'_>) -> Result<DerivedBatch> {
        self.passes += 1;
        assert_eq!(view.changes().len(), 1);
        assert!(view.changes()[&(RELATION, id(1))].before.is_none());
        Ok(DerivedBatch {
            rows: RowWrites {
                upserts: vec![(DERIVED, Self::derived(view)?)],
                deletes: vec![],
            },
            rule_firings: vec![firing(2, 15, 103)],
        })
    }
}

#[test]
fn derived_reads_flush_predecessors_and_only_final_derivation_is_durable() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("derive");
    let mut store = installed(&path);
    let mut derive = Derive::default();
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let report = sequencer
        .submit(
            (1..=3).map(event).collect(),
            &mut |event: &QueuedEvent, view: &mut OverlayView<'_>| {
                if event.ingress > 1 {
                    let expected = if event.ingress == 2 { 10 } else { 20 };
                    for _ in 0..2 {
                        let preview = view.read_derived(DERIVED)?;
                        assert_eq!(preview.len(), 1);
                        assert_eq!(preview[0].fields[&1], Value::Int(expected));
                        assert_eq!(preview[0].version, 1);
                    }
                    assert_eq!(
                        view.get(DERIVED, &id(5))?.unwrap().fields[&1],
                        Value::Int(expected)
                    );
                }
                let mut overlay = put(row(1, 0, event.ingress as i64 * 10));
                if event.ingress == 1 {
                    overlay
                        .rule_firings
                        .extend([firing(1, 20, 102), firing(1, 10, 101)]);
                }
                if event.ingress == 3 {
                    overlay.commit_decision = EventOutcome::Refused(RefusalReason::OutOfFuel);
                }
                Ok(overlay)
            },
            BatchOptions {
                derive: Some(&mut derive),
                ..BatchOptions::default()
            },
        )
        .unwrap();
    assert_eq!((derive.previews, derive.passes), (2, 1));
    assert_eq!((report.accepted, report.relation_writes), (2, 2));
    assert_eq!(
        report.rule_firings,
        [firing(1, 10, 101), firing(1, 20, 102), firing(2, 15, 103)]
    );
    drop(store);

    let mut store = Store::open(&path).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            assert_eq!(
                snapshot.get(DERIVED, &id(5))?.unwrap().fields[&1],
                Value::Int(20)
            );
            assert!(rebuild_at_batch(snapshot, 0, &[RELATION, DERIVED])?[&DERIVED].is_empty());
            Ok(())
        })
        .unwrap();
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let mut internal = event(101);
    internal.target = b"rule".to_vec();
    sequencer
        .submit(
            vec![internal],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(accepted()),
            BatchOptions::default(),
        )
        .unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "events"), 6);
    assert_eq!(
        db.query_row("SELECT batch FROM events WHERE ingress = 101", [], |row| {
            row.get::<_, u64>(0)
        })
        .unwrap(),
        2
    );
}

#[test]
fn bounds_and_duplicate_ingress_reject_the_whole_submission_before_running() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bounds");
    let mut store = installed(&path);
    let input = event(u64::MAX);
    let mut seq = Sequencer::open(
        &mut store,
        BatchLimits {
            max_events: 2,
            max_bytes: input.byte_len() * 2,
        },
    )
    .unwrap();
    seq.store().take_work();
    let mut oversized = event(1);
    oversized.arguments.push(LoggedArgument {
        value: vec![3; input.byte_len() * 2],
        label: 1,
    });
    let mut reject =
        |_: &QueuedEvent, _: &mut OverlayView<'_>| panic!("handler ran for invalid input");
    for events in [
        vec![event(1), event(2), event(3)],
        vec![oversized],
        vec![event(1), event(1)],
    ] {
        assert!(
            seq.submit(events, &mut reject, BatchOptions::default())
                .is_err()
        );
    }
    assert_eq!(seq.durable().batch, 0);
    assert_eq!(seq.store().take_work().transactions, 0);
    let report = seq
        .submit(
            vec![input, event(1)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(accepted()),
            BatchOptions::default(),
        )
        .unwrap();
    assert_eq!(
        report.outcomes,
        [
            (1, EventOutcome::Accepted(vec![1])),
            (u64::MAX, EventOutcome::Accepted(vec![1]))
        ]
    );
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(record(&store, 1).events[1].ingress, u64::MAX);
}

#[test]
fn change_index_orders_large_keys_past_the_external_column_prefix() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long keys");
    let mut plan = plan();
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    relation.fields.get_mut(&FieldId(2)).unwrap().storage = StorageClass::Column;
    relation.indexes.insert(
        SearchIndexId(24),
        IndexDef::Ordered {
            keys: vec![OrderKey {
                column: OrderColumn::Field { field: FieldId(2) },
                direction: Direction::Descending,
            }],
        },
    );
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan).unwrap();
    let large_key = |tail| {
        let mut key = vec![b'X'; 1024];
        key.push(tail);
        Value::Bytes(key)
    };
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    sequencer
        .submit(
            vec![event(1), event(2)],
            &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut written = row(event.ingress, 0, 0);
                written.fields.insert(2, large_key(event.ingress as u8));
                written.visibility.insert(Index::Declared(24), 3);
                Ok(put(written))
            },
            BatchOptions::default(),
        )
        .unwrap();
    drop(store);

    let db = Connection::open(&path).unwrap();
    let actual: Vec<([u8; 32], Vec<u8>)> = db
        .prepare("SELECT id, key FROM change_index WHERE idx = 24 AND vis = 3 ORDER BY key")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let expected: Vec<_> = [2, 1]
        .into_iter()
        .map(|n| {
            let key = commonfabric_core_store::schema::key::encode(
                commonfabric_core_store::schema::key::Kind::Bytes,
                Some(&large_key(n)),
                true,
            )
            .unwrap();
            (id(u64::from(n)), [LINEAGE.0.as_slice(), &key].concat())
        })
        .collect();
    assert_eq!(actual, expected);
}
