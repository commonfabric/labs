//! Exercises batch durability and rewind against the file-backed store.

#![cfg(all(feature = "server", not(target_arch = "wasm32")))]

use std::{cell::Cell, collections::BTreeMap, path::Path};

use commonfabric_core_ir::identity::{Id, SiteId};
use commonfabric_core_ir::plan::{
    Direction, ExecutablePlan, FieldDef, FieldId, FieldType, Header, IndexDef, LineageId,
    OrderColumn, OrderKey, ProfileHash, RefKind, RelationDef, RelationId, RelationSource, RowKind,
    Scope, SearchIndexId, StorageClass, TypeDef, TypeId, executable_hash,
};
use commonfabric_core_store::schema::outcome::{ReasonClass, Unsupported};
use commonfabric_core_store::{
    binding::{
        self, Error, ReferenceLabels, Result, Row, RowLabels, SenderLimits, Store, WAL_BATCH_FRAMES,
    },
    events::PrincipalId,
    instances::Labeled,
    log::{
        BatchRecord, BlobKind, EventOutcome, LaterRights, LoggedArgument, LoggedOrigin,
        LoggedProvenance, PlaneRecord, PriorFieldValue, PriorRowState, RebuiltState, RefusalReason,
        RemoteBasisEntry, last_time, read_batch, rebuild_at_batch, trim_batch_log,
    },
    schema::{BlobRef, Index, RelationKey, Value},
    sequencer::{
        BatchLimits, BatchOptions, BatchReport, BatchView, ChangeWindow, DeriveHook, DerivedBatch,
        DerivedRows, EventOverlay, IndexedChange, OutboxEntry, OverlayView, OwnedWrite,
        QueuedEvent, RowWrites, RuleFiring, Sequencer, SequencerState, SpacePositions,
        read_change_range, read_changes,
    },
    space::Genesis,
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
        (6, 6, StorageClass::Packed),
        (7, 7, StorageClass::Packed),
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
            execution_profile: commonfabric_core_ir::plan::BOOTSTRAP_EXECUTION_PROFILE,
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
            TypeDef::Array { element: TypeId(1) },
            TypeDef::Record {
                fields: BTreeMap::from([(
                    1,
                    FieldType {
                        ty: TypeId(5),
                        optional: false,
                        requires_integrity: None,
                    },
                )]),
            },
            TypeDef::Opaque,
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

/// A store in which a reader has named each index, so that every write has an
/// entry for each.
fn installed(path: &Path) -> Store {
    let mut store = Store::open(path).unwrap();
    store.install_plan(&plan()).unwrap();
    for index in [ORDERED, INVERSE] {
        store.name_index(RELATION, index).unwrap();
    }
    // Drain any passive checkpoint scheduled by plan DDL so tests measuring
    // writer syncs do not race an asynchronous WAL reset.
    store.park().unwrap();
    Store::open(path).unwrap()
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
        provenance: None,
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

fn record(store: &Store, generation: u64, batch: u64) -> BatchRecord {
    store
        .reader()
        .unwrap()
        .read(|snapshot| read_batch(snapshot, generation, batch))
        .unwrap()
        .unwrap()
}

#[test]
fn a_personal_column_of_a_transient_row_publishes_only_the_removal() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let mut store = installed(&dir.path().join("source"));
    let report = Sequencer::open(&mut store, BatchLimits::default())?.submit(
        vec![event(1)],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut overlay = put(row(1, 0, 10));
            overlay.personal_columns.push(((RELATION, id(1)), 7));
            overlay.deletes.push((RELATION, id(1)));
            Ok(overlay)
        },
        BatchOptions::default(),
    )?;
    assert!(report.changed.is_empty());
    assert!(report.removed.contains(&id(1)));
    Ok(())
}

#[test]
fn space_replay_restores_each_committed_row_version() -> Result<()> {
    use commonfabric_core_store::{
        events::{
            Admission, AdmissionConfig, EventTarget, IngressReservations, PrincipalId,
            ReadAdmission,
        },
        space::SpaceEvent,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    let mut source = installed(&path);
    let mut dest = installed(&dir.path().join("copy"));
    let mut snapshots = vec![];
    for value in [7, 8, 9] {
        let config = AdmissionConfig::default();
        let block = IngressReservations::open(&mut source, config.block_size, 0, |_| Ok(()))?
            .take_block(&mut source)?;
        let target = EventTarget {
            instance: [4; 32],
            handler: 16,
            owning_row: None,
        };
        let Admission::New(admission) = ReadAdmission::open(&source, config, block)?
            .admit(
                PrincipalId(SPACE_PRINCIPAL),
                target,
                Some(vec![value]),
                100,
                100,
            )?
            .unwrap()
        else {
            panic!("expected new event")
        };
        let event = SpaceEvent {
            admission: &admission,
            space: SPACE_PRINCIPAL,
            signer: None,
            review: None,
            provenance: None,
            arguments_digest: [value; 32],
            now_ms: 100,
        };
        let mut overlay = accepted();
        if value == 9 {
            overlay.deletes.push((RELATION, id(1)));
        } else {
            overlay = put(row(1, 0, i64::from(value)));
        }
        Sequencer::open(&mut source, BatchLimits::default())?.submit_space(
            &event,
            overlay,
            BatchOptions::default(),
            |_| Ok(Value::Unit.into()),
        )?;
        snapshots.push(rows(&source));
    }
    source.park()?;
    Connection::open(&path)?.execute("UPDATE meta SET v=x'35' WHERE k='format'", [])?;
    let source = Store::open(&path)?;
    for (index, expected) in snapshots.into_iter().enumerate() {
        let batch = index as u64 + 1;
        source.read(|snapshot| {
            Sequencer::open(&mut dest, BatchLimits::default())?.replay_batch(
                snapshot,
                0,
                batch,
                &mut |_, _, _| panic!("unexpected plan"),
                BatchOptions::default(),
            )
        })?;
        assert_eq!(rows(&dest), expected);
        assert_eq!(record(&dest, 0, batch), record(&source, 0, batch));
    }
    Ok(())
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

#[test]
fn t_call_8_durable_not_found_rejects_row_detail() {
    use commonfabric_core_store::schema::outcome::{Detail, Reason};
    let reason = Reason::not_found();
    let encoded = rmp_serde::to_vec(&reason).unwrap();
    assert_eq!(rmp_serde::from_slice::<Reason>(&encoded).unwrap(), reason);
    let malformed =
        rmp_serde::to_vec(&(ReasonClass::NotFound, Some(Detail::Row([7; 32])))).unwrap();
    assert!(rmp_serde::from_slice::<Reason>(&malformed).is_err());
}

#[test]
fn t_call_23_replay_skips_refused_invocations_and_retains_their_receipts() {
    use commonfabric_core_store::schema::outcome::{Disposition, Outcome, Reason, Shown};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    let mut store = installed(&path);
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let invocation = |disposition, applied| EventOutcome::Invocation {
        receipt: Box::new(Outcome {
            not_kept: vec![],
            observation: None,
            event: Some(vec![1]),
            request: Some(7),
            generation: 0,
            disposition,
        }),
        applied,
    };
    let thrown = Reason::message(vec![0xd800, 58, 0]);
    let refused = |reason| invocation(Disposition::Refused { reason }, false);
    let mut run = |event: &QueuedEvent, _: &mut OverlayView<'_>| {
        let mut overlay = dirty_refusal(event.ingress, refused(thrown.clone()));
        if event.ingress >= 2 {
            let disposition = if event.ingress == 2 {
                Disposition::Committed {
                    positions: Default::default(),
                    result: Shown::Value(Value::Unit),
                    minted: vec![],
                }
            } else {
                Disposition::Undisclosed
            };
            overlay.commit_decision = invocation(disposition, true);
            overlay.version_guards.push((RELATION, id(1), Some(1)));
        }
        Ok(overlay)
    };
    let report = seq
        .submit(
            vec![event(1), event(2), event(3)],
            &mut run,
            BatchOptions::default(),
        )
        .unwrap();
    assert_eq!(
        (report.accepted, report.refused, report.handler_row_writes),
        (0, 3, 0)
    );
    assert_eq!(
        report.outcomes,
        [
            (1, refused(thrown)),
            (2, refused(Reason::guard())),
            (3, invocation(Disposition::Undisclosed, false)),
        ]
    );
    assert_eq!(stored_outcomes(&path), report.outcomes);
    let mut dest = installed(&dir.path().join("replay"));
    let mut replay = Sequencer::open(&mut dest, BatchLimits::default()).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let replayed = replay.replay_batch(
                snapshot,
                0,
                1,
                &mut |_, _, _| panic!("Refused handler ran"),
                BatchOptions::default(),
            )?;
            assert_eq!(replayed.outcomes, report.outcomes);
            Ok(())
        })
        .unwrap();
}

/// A replay compares the bytes of an entry, so it must not leave a part out
/// that events do not have at present.
#[test]
fn a_replay_keeps_what_a_session_stated_with_an_event() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = installed(&dir.path().join("source"));
    let mut stated = event(1);
    stated.provenance = Some(Box::new(LoggedProvenance {
        trigger: LoggedOrigin {
            expires: Some(5),
            ..Default::default()
        },
        ..Default::default()
    }));
    let mut refuse = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
        let outcome = EventOutcome::Refused(RefusalReason::Fault);
        Ok(EventOverlay::new(outcome))
    };
    let events = vec![stated.clone(), event(2)];
    Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit(events, &mut refuse, BatchOptions::default())
        .unwrap();
    let mut copy = installed(&dir.path().join("replay"));
    let replayed = store.read(|snapshot| {
        Sequencer::open(&mut copy, BatchLimits::default())?.replay_batch(
            snapshot,
            0,
            1,
            &mut |_, _, _| panic!("Refused handler ran"),
            BatchOptions::default(),
        )
    });
    replayed.unwrap();
    let events = |store: &Store| {
        let batch = store.read(|snapshot| read_batch(snapshot, 0, 1));
        batch.unwrap().unwrap().events
    };
    assert_eq!(events(&copy)[0].provenance, stated.provenance);
    assert_eq!(events(&copy), events(&store));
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
        6 => overlay = dirty_refusal(6, EventOutcome::Refused(RefusalReason::Fault)),
        7 => {
            overlay = dirty_refusal(
                7,
                EventOutcome::Refused(RefusalReason::from(ReasonClass::Budget)),
            )
        }
        8 => {
            assert_eq!(
                view.get(RELATION, &id(1))?.unwrap().fields[&1],
                Value::Int(101)
            );
            overlay.deletes.push((RELATION, id(1)));
        }
        9 => overlay.upserts.push((RELATION, row(1, 0, 999))),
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
            Err(private_write())
        } else {
            Ok(())
        }
    };

    let mut batched = Sequencer::open(&mut batched_store, BatchLimits::default()).unwrap();
    let seed = batched
        .submit(vec![event(1)], &mut mixed, BatchOptions::default())
        .unwrap();
    let report = batched
        .submit(
            (2..=25).rev().map(event).collect(),
            &mut mixed,
            BatchOptions {
                check: Some(&mut check),
                ..BatchOptions::default()
            },
        )
        .unwrap();
    assert_eq!(
        (
            report.accepted,
            report.refused,
            report.handler_row_writes,
            report.physical_row_writes
        ),
        (20, 4, 20, 18)
    );
    assert_eq!(report.durable.space_position, 2);
    assert_eq!(report.durable.partition_positions, BTreeMap::from([(7, 2)]));
    assert_eq!(
        &report.outcomes[2..6],
        &[
            (
                4,
                EventOutcome::Refused(RefusalReason::from(ReasonClass::Guard))
            ),
            (5, EventOutcome::Refused(private_write())),
            (6, EventOutcome::Refused(RefusalReason::Fault)),
            (
                7,
                EventOutcome::Refused(RefusalReason::from(ReasonClass::Budget))
            ),
        ]
    );
    assert!(report.outbox.is_empty());
    assert!(report.rule_firings.is_empty());
    let logged = record(batched.store(), 0, 2);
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
    assert_eq!(outcomes, [seed.outcomes, report.outcomes].concat());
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
            assert_eq!(batched.version, 2, "row {n}");
            expected.version = 2;
            assert_eq!(*batched, expected, "row {n}");
        }
    }
    assert_eq!(stored_outcomes(&batched_path), outcomes);
    assert_eq!(stored_outcomes(&sequential_path), outcomes);
}

#[test]
fn version_guards_require_an_unchanged_pre_batch_observation() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = installed(&dir.path().join("guard"));
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    seq.submit(
        (1..=3).map(event).collect(),
        &mut |input: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(input.ingress, 7, 10))),
        BatchOptions::default(),
    )
    .unwrap();
    let report = seq
        .submit(
            (4..=13).map(event).collect(),
            &mut |input: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = accepted();
                match input.ingress {
                    4 | 5 => overlay.upserts.push((RELATION, row(1, 7, 20))),
                    6 => overlay.upserts.push((RELATION, row(4, 7, 40))),
                    7 => overlay.deletes.extend([2, 4, 5].map(|n| (RELATION, id(n)))),
                    ingress => {
                        let (number, expected) = match ingress {
                            8 => (1, Some(1)),
                            9 => (1, Some(2)),
                            10 => (2, None),
                            11 => (4, None),
                            12 => (3, Some(1)),
                            13 => (5, None),
                            _ => unreachable!(),
                        };
                        overlay
                            .version_guards
                            .push((RELATION, id(number), expected));
                        overlay.upserts.push((RELATION, row(number, 7, 100)));
                    }
                }
                Ok(overlay)
            },
            BatchOptions::default(),
        )
        .unwrap();
    let refused = EventOutcome::Refused(RefusalReason::from(ReasonClass::Guard));
    assert_eq!(
        report.outcomes[4..8],
        [8, 9, 10, 11].map(|n| (n, refused.clone()))
    );
    assert_eq!(
        report.outcomes[8..],
        [12, 13].map(|n| (n, EventOutcome::Accepted(vec![1])))
    );
    assert_eq!(
        (report.handler_row_writes, report.physical_row_writes),
        (8, 4)
    );
    let current = rows(seq.store());
    assert_eq!(current[&RELATION][&id(1)].fields[&1], Value::Int(20));
    assert!(!current[&RELATION].contains_key(&id(2)));
    assert!(!current[&RELATION].contains_key(&id(4)));
}

#[test]
fn a_file_of_another_space_refuses_only_the_event_that_stores_it() -> Result<()> {
    const SPACE: [u8; 32] = [7; 32];
    let file = |space| {
        Value::Blob(Box::new(BlobRef {
            space,
            hash: [8; 32],
            size: 3,
            media_type: "image/png".into(),
            upload: None,
        }))
    };
    let mut plan = plan();
    plan.types.push(TypeDef::Blob);
    let blob = TypeId(plan.types.len() as u32 - 1);
    plan.types.push(TypeDef::Record {
        fields: BTreeMap::from([(
            1,
            FieldType {
                ty: blob,
                optional: true,
                requires_integrity: None,
            },
        )]),
    });
    let nested = TypeId(plan.types.len() as u32 - 1);
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    for (id, ty) in [(8, blob), (9, nested)] {
        let mut field = relation.fields[&FieldId(2)].clone();
        field.ty.ty = ty;
        relation.fields.insert(FieldId(id), field.clone());
        let TypeDef::Row { fields } = &mut plan.types[4] else {
            unreachable!()
        };
        fields.insert(FieldId(id), field.ty);
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("files");
    let mut store = Store::open(&path)?;
    store.initialize_space(Genesis {
        space_id: SPACE,
        first_owner: PrincipalId(SPACE_PRINCIPAL),
        root_lineage: None,
        created_at_ms: 0,
    })?;
    store.install_plan(&plan)?;
    store.prepare_instances()?;
    let holds = |number, field, value| {
        let mut row = row(number, 0, 1);
        row.fields.insert(field, value);
        put(row)
    };
    let owned = |space| {
        let mut overlay = accepted();
        overlay.owned.push(OwnedWrite {
            lineage: LINEAGE,
            site: SiteId([5; 32]),
            owner: Id::from_bytes(id(1)),
            value: Labeled {
                value: file(space),
                label: 0,
            },
        });
        overlay
    };
    let nested = |space| Value::Record(BTreeMap::from([(1, file(space))]));
    let mut overlays = [
        holds(1, 8, file(SPACE)),
        holds(2, 8, file([9; 32])),
        holds(3, 9, nested(SPACE)),
        holds(4, 9, nested([9; 32])),
        owned(SPACE),
        owned([9; 32]),
        put(row(5, 0, 1)),
    ]
    .into_iter();
    let report = Sequencer::open(&mut store, BatchLimits::default())?.submit(
        (1..=7).map(event).collect(),
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlays.next().unwrap()),
        BatchOptions::default(),
    )?;
    let refused = EventOutcome::Refused(RefusalReason::from(ReasonClass::Unsupported(
        Unsupported::File,
    )));
    let stored = EventOutcome::Accepted(vec![1]);
    assert_eq!(
        report.outcomes,
        [
            (1, stored.clone()),
            (2, refused.clone()),
            (3, stored.clone()),
            (4, refused.clone()),
            (5, stored.clone()),
            (6, refused.clone()),
            (7, stored),
        ]
    );
    drop(store);
    let store = Store::open(&path)?;
    assert_eq!(record(&store, 0, 1).events[1].outcome, refused);
    let kept: Vec<u8> = Connection::open(&path)?.query_row(
        "SELECT outcome FROM events WHERE ingress=2",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(EventOutcome::decode(&kept)?, refused);
    assert_eq!(kept, refused.encode()?);
    let current = rows(&store);
    assert_eq!(
        current[&RELATION].keys().copied().collect::<Vec<_>>(),
        [id(1), id(3), id(5)]
    );
    Ok(())
}

/// The writer can run a plan with other fields or indexes than the table has.
#[test]
fn a_row_that_its_table_cannot_hold_refuses_only_its_event() -> Result<()> {
    let mut plan = plan();
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    relation.fields.get_mut(&FieldId(1)).unwrap().ty.optional = false;
    let TypeDef::Row { fields } = &mut plan.types[4] else {
        unreachable!()
    };
    fields.get_mut(&FieldId(1)).unwrap().optional = false;
    // The limits of a sender count the bytes of the rows before the commit.
    for limits in [None, Some(SenderLimits::default())] {
        refuses_unfit_rows(&plan, limits)?;
    }
    Ok(())
}

fn refuses_unfit_rows(plan: &ExecutablePlan, limits: Option<SenderLimits>) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("rows");
    let mut store = Store::open(&path)?;
    store.install_plan(plan)?;
    let changed = |number, change: &dyn Fn(&mut Row)| {
        let mut row = row(number, 0, 1);
        change(&mut row);
        put(row)
    };
    let mut overlays = [
        put(row(1, 0, 1)),
        changed(2, &|row| {
            row.fields.remove(&1);
            row.field_labels.remove(&1);
        }),
        changed(3, &|row| drop(row.fields.insert(1, Value::Bytes(vec![1])))),
        changed(4, &|row| drop(row.fields.insert(99, Value::Int(1)))),
        changed(5, &|row| {
            row.field_labels.insert(99, 0);
        }),
        changed(6, &|row| {
            row.visibility.remove(&ORDERED);
        }),
        // A save can replace an index while the event runs.
        changed(7, &|row| {
            let class = row.visibility.remove(&ORDERED).unwrap();
            row.visibility.insert(Index::Declared(99), class);
        }),
        put(row(8, 0, 1)),
    ]
    .into_iter();
    let report = Sequencer::open(&mut store, BatchLimits::default())?.submit(
        (1..=8).map(event).collect(),
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut overlay = overlays.next().unwrap();
            overlay.sender_limits = limits;
            Ok(overlay)
        },
        BatchOptions::default(),
    )?;
    let class = ReasonClass::Unsupported(Unsupported::Tables);
    let refused = EventOutcome::Refused(RefusalReason::from(class));
    let outcomes = (1..=8).map(|n| match n {
        1 | 8 => (n, EventOutcome::Accepted(vec![1])),
        _ => (n, refused.clone()),
    });
    assert_eq!(report.outcomes, outcomes.collect::<Vec<_>>());
    drop(store);
    let current = rows(&Store::open(&path)?);
    let stored: Vec<_> = current[&RELATION].keys().copied().collect();
    assert_eq!(stored, [id(1), id(8)]);
    Ok(())
}

#[test]
fn version_guard_refuses_a_version_ahead_of_its_partition() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = installed(&dir.path().join("partition guard"));
    let mut future = row(1, 7, 10);
    future.version = 1;
    store
        .write(|writer| writer.upsert(RELATION, &future))
        .unwrap();
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    seq.submit(
        vec![event(1)],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(2, 0, 20))),
        BatchOptions::default(),
    )
    .unwrap();
    assert_eq!(seq.durable().space_position, 1);
    assert!(!seq.durable().partition_positions.contains_key(&7));
    let report = seq
        .submit(
            vec![event(2)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = put(row(1, 7, 30));
                overlay.version_guards.push((RELATION, id(1), Some(1)));
                Ok(overlay)
            },
            BatchOptions::default(),
        )
        .unwrap();
    assert_eq!(
        report.outcomes,
        [(
            2,
            EventOutcome::Refused(RefusalReason::from(ReasonClass::Guard))
        )]
    );
    assert_eq!(rows(seq.store())[&RELATION][&id(1)], future);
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
                    report.handler_row_writes,
                    report.physical_row_writes,
                    report.change_index_writes
                ),
                (100, 100, 100, 300)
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
    let refused = EventOutcome::Refused(RefusalReason::from(ReasonClass::Budget));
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
            report.handler_row_writes,
            report.physical_row_writes,
            report.change_index_writes
        ),
        (1, 0, 0, 0)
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
                changed.expiry = Some(commonfabric_core_store::TimestampSecs(100));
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
    let second = record(sequencer.store(), 0, 2);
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
                    &rebuild_at_batch(snapshot, 0, batch as u64, &[RELATION])?,
                    expected,
                    "batch {batch}"
                );
            }
            assert!(rebuild_at_batch(snapshot, 0, 6, &[RELATION]).is_err());
            Ok(())
        })
        .unwrap();
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "blobs"), 2);
    let refs: u64 = db
        .query_row(
            "SELECT refs % (1 << 60) FROM blobs WHERE hash = ?",
            [hash],
            |r| r.get(0),
        )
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
                rebuild_at_batch(snapshot, 0, 1, &[RELATION]),
                Err(Error::Format("Batch log has a gap in retained history"))
            ));
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_batch_header_gives_the_time_of_its_batch_and_refuses_the_record_of_another() -> Result<()> {
    use commonfabric_core_store::log::batch_header;

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("headers");
    let mut store = installed(&path);
    for batch in 1..=2 {
        Sequencer::open(&mut store, BatchLimits::default())?.submit(
            vec![event(batch)],
            &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(event.ingress, 0, 1))),
            BatchOptions {
                coarse_time_ms: batch as i64 * 1000,
                ..Default::default()
            },
        )?;
    }
    let header = |batch| {
        store
            .reader()?
            .read(|snapshot| batch_header(snapshot, batch))
    };
    for batch in 1..=2 {
        let header = header(batch)?;
        assert_eq!(
            (header.batch, header.space_position, header.coarse_time_ms),
            (batch, batch, batch as i64 * 1000)
        );
    }

    Connection::open(&path)?.execute(
        "UPDATE batch_log SET record = (SELECT record FROM batch_log WHERE batch = 1)
         WHERE batch = 2",
        [],
    )?;
    assert!(matches!(
        header(2),
        Err(Error::Format(
            "Batch record number differs from its table key"
        ))
    ));
    Ok(())
}

#[test]
fn incomplete_wire_record_is_retained_as_one_opaque_argument() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opaque");
    // The first field is a complete binary value. The second is truncated.
    let mut value = vec![2, 0, 0, 0, 1, 0, 0, 0, 5];
    value.extend(1024u32.to_le_bytes());
    value.extend([0xff; 1024]);
    value.extend([2, 0, 0, 0, 4, 0xff, 0xff, 0xff, 0xff]);
    let mut input = event(1);
    input.arguments.push(LoggedArgument { value, label: 5 });
    let mut store = installed(&path);
    Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit(
            vec![input.clone()],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(accepted()),
            BatchOptions::default(),
        )
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(record(&store, 0, 1).events[0].arguments, input.arguments);
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "blobs"), 1);
    let bytes: Vec<u8> = db
        .query_row(
            "SELECT bytes FROM blobs WHERE refs % (1 << 60) = 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(bytes, input.arguments[0].value);
}

#[test]
fn logged_text_uses_the_row_byte_threshold() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("multibyte");
    // 171 code units occupy 342 wire bytes and 513 stored bytes.
    let text = "界".repeat(171);
    let mut value = vec![1, 0, 0, 0, 4, 0, 0, 0, 4];
    value.extend(171u32.to_le_bytes());
    value.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    let mut input = event(1);
    input.arguments.push(LoggedArgument { value, label: 5 });
    let mut store = installed(&path);
    let mut written = row(1, 0, 1);
    written.fields.insert(4, Value::Text(text.into_bytes()));
    Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit(
            vec![input.clone()],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(written.clone())),
            BatchOptions::default(),
        )
        .unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(record(&store, 0, 1).events[0].arguments, input.arguments);
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "blobs"), 1);
    let refs: usize = db
        .query_row(
            "SELECT refs % (1 << 60) FROM blobs WHERE length(bytes) = 513",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(refs, 2);
}

#[test]
fn t_store_29_argument_bytes_written_once() {
    use commonfabric_core_oplib::text::Text;
    use commonfabric_core_store::binding::Retention;

    const MIB: usize = 1 << 20;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space.sqlite");
    let body = "mail".repeat(MIB / 4);
    let hash: [u8; 32] = Sha256::digest(body.as_bytes()).into();

    // One event field, ID 4, containing a length-prefixed UTF-16 string.
    let mut prefix = vec![1, 0, 0, 0, 4, 0, 0, 0, 4];
    prefix.extend((MIB as u32).to_le_bytes());
    let mut value = prefix.clone();
    value.extend(body.encode_utf16().flat_map(u16::to_le_bytes));
    let mut input = event(1);
    input.plan_hash = executable_hash(&plan()).unwrap().0;
    input.arguments.push(LoggedArgument { value, label: 5 });
    let handler = |input: &QueuedEvent| {
        let bytes = input.arguments[0]
            .value
            .strip_prefix(prefix.as_slice())
            .unwrap();
        assert_eq!(bytes.len(), 2 * MIB);
        let units: Vec<_> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect();
        let mut written = row(1, 0, 1);
        written
            .fields
            .insert(4, Value::text(&Text::from_utf16(&units)));
        Ok(put(written))
    };
    let check_blob = |refs: usize| {
        let db = Connection::open(&path).unwrap();
        assert_eq!(count(&db, "blobs"), 1);
        let stored = db
            .query_row(
                "SELECT hash, length(bytes), refs % (1 << 60) FROM blobs",
                [],
                |r| {
                    Ok((
                        r.get::<_, [u8; 32]>(0)?,
                        r.get::<_, usize>(1)?,
                        r.get::<_, usize>(2)?,
                    ))
                },
            )
            .unwrap();
        assert_eq!(stored, (hash, MIB, refs));
    };
    let expected = {
        let mut store = installed(&path);
        let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        seq.store().take_work();
        let report = seq
            .submit(
                vec![input],
                &mut |input: &QueuedEvent, _: &mut OverlayView<'_>| handler(input),
                BatchOptions::default(),
            )
            .unwrap();
        let work = seq.store().take_work();
        assert_eq!(report.physical_row_writes, 1);
        assert!(report.log_record_bytes < 1024, "{report:?}");
        // Allow for WAL frames, indexes and metadata around the single payload.
        assert!(
            (MIB as u64..(MIB + MIB / 4) as u64).contains(&work.bytes_written),
            "{work:?}"
        );
        check_blob(2);
        let expected = rows(&store);
        assert_eq!(
            expected[&RELATION][&id(1)].fields[&4],
            Value::Text(body.into_bytes())
        );
        expected
    };
    let replay = |store: &Store, name: &str| {
        let mut copy = installed(&dir.path().join(name));
        store
            .read(|snapshot| {
                Sequencer::open(&mut copy, BatchLimits::default())?.replay_batch(
                    snapshot,
                    0,
                    1,
                    &mut |_, input, _| handler(input),
                    BatchOptions::default(),
                )
            })
            .unwrap();
        assert_eq!(rows(&copy), expected);
    };
    let mut store = Store::open(&path).unwrap();
    assert_eq!(rows(&store), expected);
    check_blob(2);
    replay(&store, "after restart");

    // Release only the row under the batch WAL budget. A handler delete
    // would also retain the old field for rewind in the second log record.
    Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit(
            vec![event(2)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(accepted()),
            BatchOptions {
                write_plane: Some(Box::new(|writer, _| {
                    assert!(writer.delete(RELATION, &id(1))?);
                    Ok(())
                })),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(rows(&store)[&RELATION].is_empty());
    check_blob(1);
    replay(&store, "after removal");

    // Reclaim pages freed by the row removal before measuring the trim.
    let policy = Retention {
        keep_from: 1,
        now_ms: 1000,
        retry_window_ms: 100,
        vacuum_pages: 64,
    };
    loop {
        let progress = store.retain_and_reclaim(policy).unwrap();
        assert_eq!(progress.history_floor, 1);
        if progress.free_pages == 0 {
            break;
        }
        assert!(progress.pages_reclaimed > 0);
    }
    check_blob(1);
    let before = path.metadata().unwrap().len();
    let progress = store
        .retain_and_reclaim(Retention {
            keep_from: 2,
            ..policy
        })
        .unwrap();
    assert_eq!(progress.history_floor, 2);
    assert!(progress.pages_reclaimed > 0);
    assert!(path.metadata().unwrap().len() < before);
    drop(store);
    let reopened = Store::open(&path).unwrap();
    assert!(reopened.read(|s| read_batch(s, 0, 1)).unwrap().is_none());
    assert_eq!(count(&Connection::open(&path).unwrap(), "blobs"), 0);
}

#[test]
fn large_packed_prior_values_are_retained_by_hash_after_update_and_delete() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("compound-history");
    let compound = |byte| {
        Value::Record(BTreeMap::from([(
            1,
            Value::Array(vec![Some(Value::Bytes(vec![byte; 20 * 1024]))]),
        )]))
    };
    let opaque = vec![3; 17 * 1024];
    let mut store = installed(&path);
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let mut handler = |event: &QueuedEvent, _: &mut OverlayView<'_>| {
        if event.ingress == 3 {
            let mut overlay = accepted();
            overlay.deletes.push((RELATION, id(1)));
            return Ok(overlay);
        }
        let mut changed = row(1, 0, 0);
        changed.fields.insert(6, compound(event.ingress as u8));
        changed.fields.insert(7, Value::Opaque(opaque.clone()));
        Ok(put(changed))
    };
    let mut saved = Vec::new();
    for batch in 1..=3 {
        let report = seq
            .submit(vec![event(batch)], &mut handler, BatchOptions::default())
            .unwrap();
        assert!(report.log_record_bytes < 1024, "{report:?}");
        saved.push(rows(seq.store()));
    }
    drop(store);

    let db = Connection::open(&path).unwrap();
    let opaque_hash: [u8; 32] = Sha256::digest(&opaque).into();
    let store = Store::open(&path).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            for batch in 1..=2 {
                assert_eq!(
                    rebuild_at_batch(snapshot, 0, batch, &[RELATION])?,
                    saved[batch as usize - 1]
                );
                let bytes = rmp_serde::to_vec(&compound(batch as u8)).unwrap();
                let hash: [u8; 32] = Sha256::digest(&bytes).into();
                let next = read_batch(snapshot, 0, batch + 1)?.unwrap();
                let PriorRowState::Existed(prior) = &next.prior_rows[0].prior else {
                    panic!("expected an existing row");
                };
                assert_eq!(
                    prior.changed_fields[&6],
                    PriorFieldValue::BlobHash {
                        kind: BlobKind::Compound,
                        hash
                    }
                );
                if batch == 2 {
                    assert_eq!(
                        prior.changed_fields[&7],
                        PriorFieldValue::BlobHash {
                            kind: BlobKind::Opaque,
                            hash: opaque_hash,
                        }
                    );
                }
                let retained: (u64, Vec<u8>) = db.query_row(
                    "SELECT refs % (1 << 60), bytes FROM blobs WHERE hash = ?",
                    [hash],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                assert_eq!(retained, (1, bytes));
            }
            assert!(rebuild_at_batch(snapshot, 0, 3, &[RELATION])?[&RELATION].is_empty());
            Ok(())
        })
        .unwrap();
    assert_eq!(count(&db, "blobs"), 3);
}

#[test]
fn branch_declarations_follow_local_installs_and_external_replacements() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("declarations");
    let mut store = Store::open(&path)?;
    assert!(store.retained_declarations()?.plans.is_empty());
    let mut installed = plan();
    store.install_plan(&installed)?;
    assert_eq!(
        store.retained_declarations()?.plans[0].relations,
        installed.relations
    );

    installed.relations.remove(&DERIVED.relation);
    let bytes = commonfabric_core_ir::plan::encode_executable(&installed)?;
    let db = Connection::open(&path)?;
    db.execute("UPDATE plans SET executable = ?", [&bytes])?;
    assert!(matches!(
        store.retained_declarations(),
        Err(Error::Format("Retained plan hash mismatch"))
    ));
    assert!(matches!(
        store.retained_plans(),
        Err(Error::Format("Retained plan hash mismatch"))
    ));
    db.execute(
        "UPDATE plans SET hash = ?",
        [executable_hash(&installed)?.0],
    )?;
    assert_eq!(
        store.retained_declarations()?.plans[0].relations,
        installed.relations
    );
    Ok(())
}

#[test]
fn render_rewinds_the_first_retained_change_without_reopening_trimmed_batches() -> Result<()> {
    use commonfabric_core_store::log::{rebuild_at_positions, rebuild_render, trim_batch_log};

    let dir = tempfile::tempdir().unwrap();
    let mut store = installed(&dir.path().join("render"));
    let mut seq = Sequencer::open(&mut store, BatchLimits::default())?;
    let mut edit = |e: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(1, 0, e.ingress as i64)));
    seq.submit(vec![event(1)], &mut edit, BatchOptions::default())?;
    let rendered = rows(seq.store());
    seq.submit(vec![event(2)], &mut edit, BatchOptions::default())?;
    while trim_batch_log(&mut store, 2)? < 2 {}
    store.read(|s| {
        assert!(read_batch(s, 0, 1)?.is_none());
        assert!(rebuild_at_batch(s, 0, 1, &[RELATION]).is_err());
        assert_eq!(rebuild_at_positions(s, 0, 1, None, &[RELATION])?, rendered);
        // A member source can be discovered only after loading its interface version.
        let mut render = rebuild_render(s, 0, 1, None, &[])?;
        assert_eq!(render.batch, 1);
        assert_eq!(
            render.source(s, RELATION, &id(1))?,
            Some(rendered[&RELATION][&id(1)].clone())
        );
        assert!(rebuild_at_positions(s, 0, 0, None, &[RELATION]).is_err());
        Ok(())
    })
}

/// A read goes on at its position while commits change rows that it has read.
/// What decides who may see such a row is in the log, and the rest is not told.
#[test]
fn later_rights_name_each_new_label_of_a_row_that_was_there() -> Result<()> {
    use commonfabric_core_store::log::trim_batch_log;

    type Change = fn(&mut Row);
    let labels = |classes: &[u32]| LaterRights {
        classes: classes.iter().copied().collect(),
        ..Default::default()
    };
    let moved = || LaterRights {
        moved: true,
        ..Default::default()
    };
    let cases: [(&str, Change, LaterRights); 14] = [
        (
            "a value",
            |r| {
                r.fields.insert(1, Value::Int(7));
            },
            labels(&[]),
        ),
        ("declared", |r| r.labels.declared = 20, labels(&[20])),
        ("derived", |r| r.labels.derived = 21, labels(&[21])),
        ("existence", |r| r.labels.existence = 22, labels(&[22])),
        ("link", |r| r.labels.link = 23, labels(&[23])),
        ("integrity", |r| r.labels.integrity = 24, moved()),
        (
            "a field",
            |r| r.field_labels = [(1, 25)].into(),
            labels(&[25]),
        ),
        (
            "another field",
            |r| {
                r.fields.insert(2, Value::Bytes(vec![1]));
                r.field_labels.insert(2, 26);
            },
            labels(&[26]),
        ),
        ("no field", |r| r.field_labels.clear(), moved()),
        (
            "an index",
            |r| {
                r.visibility.insert(ORDERED, 27);
            },
            labels(&[27]),
        ),
        (
            "a reference",
            |r| r.reference_labels.get_mut(&3).unwrap().link = 28,
            labels(&[28]),
        ),
        (
            "a supplier",
            |r| r.reference_labels.get_mut(&3).unwrap().supplier = 29,
            LaterRights {
                moved: true,
                ..labels(&[6])
            },
        ),
        ("an owner", |r| r.owner = id(501), moved()),
        (
            "a time limit",
            |r| r.expiry = Some(commonfabric_core_store::TimestampSecs(9)),
            moved(),
        ),
    ];
    for (name, change, expected) in cases {
        let dir = tempfile::tempdir().unwrap();
        let mut store = installed(&dir.path().join("later"));
        let mut seq = Sequencer::open(&mut store, BatchLimits::default())?;
        let mut commit = |ingress, row: Option<Row>| {
            seq.submit(
                vec![event(ingress)],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                    Ok(row.clone().map_or_else(accepted, put))
                },
                BatchOptions::default(),
            )
        };
        assert_eq!(commit(1, Some(row(1, 0, 1)))?.accepted, 1, "{name}");
        let mut changed = row(1, 0, 2);
        change(&mut changed);
        let owner = changed.owner;
        assert_eq!(commit(2, Some(changed))?.accepted, 1, "{name}");
        // A row that was not there cannot have been read.
        let mut new = row(2, 0, 1);
        new.labels.declared = 30;
        new.owner = id(502);
        assert_eq!(commit(3, Some(new))?.accepted, 1, "{name}");
        store.read(|snapshot| {
            let mut later = LaterRights::new(1);
            assert!(later.extend(snapshot, 0)?, "{name}");
            let expected = LaterRights {
                through: 3,
                owners: [id(500), owner, id(502)].into(),
                ..expected
            };
            assert_eq!(later, expected, "{name}");
            assert!(later.extend(snapshot, 0)?, "{name}");
            assert_eq!(later, expected, "{name}");
            assert!(!LaterRights::new(4).extend(snapshot, 0)?, "{name}");
            Ok(())
        })?;
        while trim_batch_log(&mut store, 3)? < 3 {}
        store.read(|snapshot| {
            assert!(!LaterRights::new(1).extend(snapshot, 0)?, "{name}");
            assert!(LaterRights::new(2).extend(snapshot, 0)?, "{name}");
            Ok(())
        })?;
    }
    Ok(())
}

#[test]
fn position_reads_reject_a_stale_generation_after_restore() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("restored-history");
    let mut store = installed(&path);
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    seq.submit(
        vec![event(1)],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(1, 0, 1))),
        BatchOptions::default(),
    )
    .unwrap();
    let saved = rows(seq.store());
    drop(store);

    Connection::open(&path)
        .unwrap()
        .execute(
            "UPDATE meta SET v = ? WHERE k = 'generation'",
            [1_u64.to_le_bytes()],
        )
        .unwrap();
    let store = Store::open(&path).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let stale = |error: Error| {
                assert_eq!(
                    error.to_string(),
                    "Requested generation differs from the store generation"
                )
            };
            stale(rebuild_at_batch(snapshot, 0, 1, &[RELATION]).unwrap_err());
            stale(read_batch(snapshot, 0, 1).unwrap_err());
            assert_eq!(rebuild_at_batch(snapshot, 1, 1, &[RELATION])?, saved);
            assert!(read_batch(snapshot, 1, 1)?.is_some());
            Ok(())
        })
        .unwrap();
}

#[test]
fn an_intact_plan_that_no_longer_decodes_keeps_its_lineage() -> Result<()> {
    use commonfabric_core_ir::{
        bundle::content_hash,
        plan::{PlanHash, encode_executable},
    };

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("space");
    let original = plan();
    let hash = executable_hash(&original)?;
    let lineage = original.header.lineage;
    let mut store = Store::open(&path)?;
    store.install_plan(&original)?;
    drop(store);

    // The bytes match their hash, and this build does not know their form.
    let mut bytes = encode_executable(&original)?;
    bytes.push(0);
    let undecodable = PlanHash(content_hash(&bytes));
    let mut both = [(hash, lineage), (undecodable, lineage)];
    both.sort();
    let other = LineageId([9; 32]);
    for names_its_lineage in [true, false] {
        if !names_its_lineage {
            bytes[0] ^= 1;
        }
        Connection::open(&path)?.execute(
            "INSERT INTO plans (hash, executable) VALUES (?, ?)",
            (content_hash(&bytes), &bytes),
        )?;
        let store = Store::open(&path)?;
        assert_eq!(store.retained_lineages()?, both);
        for plans in [[hash, undecodable], [undecodable, hash]] {
            assert_eq!(store.first_decodable(&plans)?, Some(hash));
        }
        let none = store.first_decodable(&[undecodable])?;
        assert_eq!(none, Some(undecodable));
        let declared = store.retained_declarations()?;
        assert!(!declared.complete(lineage));
        assert_eq!(declared.complete(other), names_its_lineage);
        assert_eq!(declared.plans.len(), 1);
        assert_eq!(declared.plans[0].relations, original.relations);
        assert!(matches!(store.retained_plans(), Err(Error::Plan(_))));
    }
    Ok(())
}

#[test]
fn installation_and_replay_refuse_conflicting_retained_bytes() -> Result<()> {
    use commonfabric_core_ir::{bundle::content_hash, plan::encode_executable};
    use commonfabric_core_store::binding::SourceBundleRecord;

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("destination");
    let mut source = installed(&dir.path().join("source"));
    let mut destination = Store::open(&path)?;
    let original = plan();
    let hash = executable_hash(&original)?;
    let bytes = b"destination source".to_vec();
    let bundle = SourceBundleRecord {
        bundle_hash: content_hash(&bytes),
        bytes,
        entry: "main.ts".into(),
        compiler_version: "compiler-1".into(),
    };
    destination.install_plan_with_source(&original, Some(&bundle))?;
    let saved = destination.source_bundle(hash)?.unwrap();
    let mut changed = original.clone();
    changed.header.language_version += 1;
    let conflict = encode_executable(&changed)?;
    let replace = |bytes: &[u8]| {
        Connection::open(&path)?.execute(
            "UPDATE plans SET executable=? WHERE hash=?",
            params![bytes, hash.0],
        )
    };
    assert_eq!(replace(&conflict)?, 1);
    assert!(matches!(
        destination.install_plan(&original),
        Err(Error::Format("Conflicting retained executable"))
    ));

    Sequencer::open(&mut source, BatchLimits::default())?.submit(
        vec![QueuedEvent {
            plan_hash: hash.0,
            ..event(1)
        }],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(1, 0, 7))),
        BatchOptions::default(),
    )?;
    let replay = |store: &mut Store| {
        source.read(|snapshot| {
            Sequencer::open(store, BatchLimits::default())?.replay_batch(
                snapshot,
                0,
                1,
                &mut |_, _, _| Ok(put(row(1, 0, 7))),
                BatchOptions::default(),
            )
        })
    };
    assert!(matches!(
        replay(&mut destination),
        Err(Error::Format("Conflicting retained executable"))
    ));
    drop(destination);
    let mut destination = Store::open(&path)?;
    assert!(destination.retained_plans().is_err());
    assert_eq!(destination.read(|s| s.plan_bytes(hash))?, Some(conflict));
    assert!(rows(&destination)[&RELATION].is_empty());
    assert!(
        destination
            .read(|snapshot| read_batch(snapshot, 0, 1))?
            .is_none()
    );

    assert_eq!(replace(&encode_executable(&original)?)?, 1);
    destination.install_plan(&original)?;
    assert_eq!(destination.source_bundle(hash)?.as_ref(), Some(&saved));
    replay(&mut destination)?;
    assert_eq!(destination.source_bundle(hash)?, Some(saved));
    assert_eq!(record(&destination, 0, 1), record(&source, 0, 1));
    assert_eq!(rows(&destination), rows(&source));
    Ok(())
}

#[test]
fn logged_evidence_replays_across_plan_hashes_with_canonical_errors() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("original");
    let replay_path = dir.path().join("replay");
    let mut store = installed(&path);
    let original = plan();
    let old_plan = executable_hash(&original).unwrap().0;
    let mut updated = original.clone();
    updated.header.language_version += 1;
    let new_plan = executable_hash(&updated).unwrap().0;
    assert_ne!(old_plan, new_plan);
    let content = b"approved content";
    let proof: [u8; 32] = Sha256::digest(content).into();
    let consumed = Cell::new(0);
    let execute = |plan: &ExecutablePlan, event: &QueuedEvent| {
        assert_eq!(event.evidence.as_deref(), Some(proof.as_slice()));
        assert_eq!(event.arguments[0].value, content);
        assert_eq!(executable_hash(plan).unwrap().0, event.plan_hash);
        let plan_value = i64::from(plan.header.language_version) * 13;
        let mut written = row(
            event.ingress,
            0,
            event.admitted_at_ms + i64::from(event.random_seed[0]) + plan_value,
        );
        written.labels.derived = event.arguments[0].label;
        put(written)
    };
    let policy = PlaneRecord::Policy {
        id: 17,
        record: vec![19],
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
        let mut events = vec![queued];
        if ingress == 2 {
            events.push(event(3));
        }
        let mut check = |event: &QueuedEvent, _: &OverlayView<'_>, _: &EventOverlay| {
            if event.ingress == 3 {
                Err(private_write())
            } else {
                Ok(())
            }
        };
        seq.submit(
            events,
            &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| {
                if event.ingress == 3 {
                    return Ok(dirty_refusal(3, EventOutcome::Accepted(vec![])));
                }
                let mut overlay = execute(if ingress == 1 { &original } else { &updated }, event);
                overlay
                    .plane_records
                    .push(PlaneRecord::ConsumedClaim { claim: id(ingress) });
                if ingress == 2 {
                    overlay.plane_records.push(policy.clone());
                }
                Ok(overlay)
            },
            BatchOptions {
                coarse_time_ms: 172,
                check: Some(&mut check),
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
                    assert_eq!(
                        records[0],
                        PlaneRecord::ConsumedClaim { claim: id(ingress) }
                    );
                    assert_eq!(records.get(1), (ingress == 2).then_some(&policy));
                    assert!(writer.get(RELATION, &id(ingress))?.is_some());
                    consumed.set(consumed.get() + 1);
                    Ok(())
                })),
                ..BatchOptions::default()
            },
        )
        .unwrap();
    }

    store.park().unwrap();
    Connection::open(&path)
        .unwrap()
        .execute("UPDATE meta SET v=x'35' WHERE k='format'", [])
        .unwrap();
    let store = Store::open(&path).unwrap();
    let mut replay_store = installed(&replay_path);
    let mut replay = Sequencer::open(&mut replay_store, BatchLimits::default()).unwrap();
    let replay_plane_calls = Cell::new(0);
    for batch in 1..=2 {
        let logged = record(&store, 0, batch);
        assert_eq!(logged.header.coarse_time_ms, 172);
        assert_eq!(logged.remote_basis[0].space_id, id(2));
        assert_eq!(logged.remote_basis[1].position, 9);
        assert_eq!(
            logged.events[0].plan_hash,
            if batch == 1 { old_plan } else { new_plan }
        );
        let encoded = logged.encode().unwrap();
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
        assert_eq!(error.offset, tag - 1);

        let event = &logged.events[0];
        let mut live_check = |_: &QueuedEvent, _: &OverlayView<'_>, _: &EventOverlay| {
            panic!("replay should use the recorded verdict");
        };
        let report = store
            .reader()
            .unwrap()
            .read(|source| {
                replay.replay_batch(
                    source,
                    0,
                    batch,
                    &mut |plan, input, _| {
                        assert_eq!(input.ingress, event.ingress);
                        assert_eq!(input.admitted_at_ms, event.admitted_at_ms);
                        assert_eq!(input.random_seed, event.random_seed);
                        Ok(execute(plan, input))
                    },
                    BatchOptions {
                        check: Some(&mut live_check),
                        write_plane: Some(Box::new(|_, records| {
                            assert_eq!(batch, 2);
                            assert_eq!(records, std::slice::from_ref(&policy));
                            replay_plane_calls.set(replay_plane_calls.get() + 1);
                            Ok(())
                        })),
                        ..BatchOptions::default()
                    },
                )
            })
            .unwrap();
        assert_eq!(
            report.outcomes,
            logged
                .events
                .iter()
                .map(|event| { (event.ingress, event.outcome.clone()) })
                .collect::<Vec<_>>()
        );
        assert_eq!(record(replay.store(), 0, batch), logged);
    }
    assert_eq!(consumed.get(), 2);
    assert_eq!(replay_plane_calls.get(), 1);
    assert_eq!(rows(&store), rows(replay.store()));

    drop(replay_store);
    let replay_source = Store::open(&replay_path).unwrap();
    let mut chained_store = installed(&dir.path().join("chained replay"));
    let mut chained = Sequencer::open(&mut chained_store, BatchLimits::default()).unwrap();
    for batch in 1..=2 {
        replay_source
            .reader()
            .unwrap()
            .read(|source| {
                chained.replay_batch(
                    source,
                    0,
                    batch,
                    &mut |plan, input, _| Ok(execute(plan, input)),
                    BatchOptions {
                        write_plane: Some(Box::new(|_, records| {
                            assert_eq!(records, std::slice::from_ref(&policy));
                            Ok(())
                        })),
                        ..BatchOptions::default()
                    },
                )
            })
            .unwrap();
        assert_eq!(record(chained.store(), 0, batch), record(&store, 0, batch));
    }
    assert_eq!(rows(chained.store()), rows(&store));

    let mut verdict = EventOutcome::Refused(RefusalReason::from(ReasonClass::Budget))
        .encode()
        .unwrap();
    let tag = verdict
        .windows(6)
        .position(|window| window == b"Budget")
        .unwrap();
    verdict[tag] = b'Z';
    let error = EventOutcome::decode(&verdict).unwrap_err();
    assert!(error.check.contains("unknown variant"), "{error}");
    assert_eq!(error.offset, tag - 1);
    verdict[tag - 1..=tag].copy_from_slice(&[0xcc, 0xff]);
    let error = EventOutcome::decode(&verdict).unwrap_err();
    assert!(error.check.contains("expected variant index"), "{error}");
    assert_eq!(error.offset, tag - 1);
}

#[test]
fn semantic_codec_errors_point_to_the_offending_entry() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = installed(&dir.path().join("codec"));
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    seq.submit(
        vec![event(1), event(2)],
        &mut |event: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(event.ingress, 0, 1))),
        BatchOptions::default(),
    )
    .unwrap();
    let mut logged = record(seq.store(), 0, 1);
    logged.events[1].ingress = logged.events[0].ingress;
    logged.events[1].target = b"second event for byte offset".to_vec();
    let second = rmp_serde::to_vec(&logged.events[1]).unwrap();
    let unchecked = [b"CFBL\x01".as_slice(), &rmp_serde::to_vec(&logged).unwrap()].concat();
    let offset = unchecked
        .windows(second.len())
        .position(|bytes| bytes == second)
        .unwrap();
    for error in [
        logged.encode().unwrap_err(),
        BatchRecord::decode(&unchecked).unwrap_err(),
    ] {
        assert_eq!(error.offset, offset);
        assert!(error.check.contains("strictly increasing ingress"));
    }

    seq.submit(
        vec![event(3)],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(1, 0, 2))),
        BatchOptions::default(),
    )
    .unwrap();
    let mut logged = record(seq.store(), 0, 2);
    let PriorRowState::Existed(prior) = &mut logged.prior_rows[0].prior else {
        panic!("expected an existing row");
    };
    let oversized = PriorFieldValue::Inline(Value::Bytes(vec![42; 513]));
    let field_bytes = rmp_serde::to_vec(&oversized).unwrap();
    prior.changed_fields.insert(2, oversized);
    let unchecked = [b"CFBL\x01".as_slice(), &rmp_serde::to_vec(&logged).unwrap()].concat();
    let offset = unchecked
        .windows(field_bytes.len())
        .position(|bytes| bytes == field_bytes)
        .unwrap();
    for error in [
        logged.encode().unwrap_err(),
        BatchRecord::decode(&unchecked).unwrap_err(),
    ] {
        assert_eq!(error.offset, offset);
        assert!(error.check.contains("large prior values"));
    }
}

#[test]
fn live_plane_changes_require_an_atomic_writer() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("plane-writer");
    let mut store = installed(&path);
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    seq.store().take_work();
    for plane in [
        PlaneRecord::Policy {
            id: 1,
            record: vec![1],
        },
        PlaneRecord::Grant {
            id: id(2),
            record: vec![2],
        },
        PlaneRecord::Revocation {
            grant: id(2),
            record: vec![3],
        },
        PlaneRecord::ConsumedClaim { claim: id(3) },
    ] {
        let mut handler = |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut overlay = put(row(1, 0, 1));
            overlay.plane_records.push(plane.clone());
            Ok(overlay)
        };
        let error = seq
            .submit(vec![event(1)], &mut handler, BatchOptions::default())
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Batch plane records require an atomic plane writer"
        );
    }
    assert_eq!(seq.durable().batch, 0);
    assert_eq!(seq.sequenced().batch, 0);
    assert!(rows(seq.store())[&RELATION].is_empty());
    let db = Connection::open(&path).unwrap();
    assert_eq!(count(&db, "events"), 0);
    assert_eq!(count(&db, "batch_log"), 0);
    let work = seq.store().take_work();
    assert_eq!((work.transactions, work.syncs), (0, 0));
}

#[test]
fn a_store_notes_the_rows_that_change_without_a_batch() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("unlogged");
    let mut store = installed(&path);
    let opened = store.unlogged_row_writes();
    store.write(|w| w.upsert(RELATION, &row(1, 0, 1)))?;
    let written = store.unlogged_row_writes();
    assert_ne!(written, opened);
    let mut seq = Sequencer::open(&mut store, BatchLimits::default())?;
    let mut handler = |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(3, 0, 1)));
    seq.submit(vec![event(1)], &mut handler, BatchOptions::default())?;
    store.write(|w| w.delete(RELATION, &id(9)))?;
    assert_eq!(store.unlogged_row_writes(), written);
    store.write(|w| w.delete(RELATION, &id(1)))?;
    let deleted = store.unlogged_row_writes();
    assert!(![opened, written].contains(&deleted));
    store.park()?;
    let reopened = Store::open(&path)?.unlogged_row_writes();
    assert!(![opened, written, deleted].contains(&reopened));
    Ok(())
}

#[test]
fn a_batch_checks_its_prior_rows_once_and_detects_an_intervening_write() -> Result<()> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prior-rows");
    let mut store = installed(&path);
    let mut seq = Sequencer::open(&mut store, BatchLimits::default())?;
    let replace = |value| {
        let mut overlay = accepted();
        overlay.upserts = (1..=100).map(|n| (RELATION, row(n, 0, value))).collect();
        overlay
    };
    let submit = |seq: &mut Sequencer<'_>, n, value| {
        seq.submit(
            vec![event(n)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(replace(value)),
            BatchOptions::default(),
        )
    };
    submit(&mut seq, 1, 10)?;
    seq.store().take_work();
    let report = submit(&mut seq, 2, 20)?;
    let work = seq.store().take_work();
    assert_eq!(report.physical_row_writes, 100);
    assert!(work.rows_read <= 110, "{work:?}");
    assert!(work.read_steps <= 5400, "{work:?}");
    assert_eq!(
        record(seq.store(), seq.durable().generation, 2)
            .prior_rows
            .len(),
        100
    );

    // A separate connection can change rows without moving the log head.
    let other = Connection::open(&path)?;
    let table = relation_table(&other);
    let result = seq.submit(
        vec![event(3)],
        &mut |_: &QueuedEvent, view: &mut OverlayView<'_>| {
            assert_eq!(view.get(RELATION, &id(1))?.unwrap().labels.existence, 2);
            assert_eq!(
                other.execute(&format!("UPDATE {table} SET exist = exist + 1"), [])?,
                100
            );
            Ok(replace(30))
        },
        BatchOptions::default(),
    );
    assert!(matches!(
        result,
        Err(Error::Format("Durable row changed outside the sequencer"))
    ));
    assert_eq!(seq.durable().batch, 2);
    let kept = rows(seq.store());
    assert_eq!(kept[&RELATION].len(), 100);
    assert!(
        kept[&RELATION]
            .values()
            .all(|r| r.labels.existence == 3 && r.fields[&1] == Value::Int(20))
    );
    Ok(())
}

#[test]
fn writer_epoch_is_checked_again_inside_the_write_transaction() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("epoch");
    let mut first = installed(&path);
    let second = Connection::open(&path).unwrap();
    let mut stale = Sequencer::open(&mut first, BatchLimits::default()).unwrap();
    stale.store().take_work();
    let ran = Cell::new(false);
    let result = stale.submit(
        vec![event(1)],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            ran.set(true);
            // Simulate a writer bypassing the advisory lock after preparation.
            second.execute(
                "UPDATE meta SET v = ? WHERE k = 'writer_epoch'",
                [2_u64.to_le_bytes()],
            )?;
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

/// STORE-49: a writer resumes the epoch it claimed while the store still
/// holds it, and claims again once another sequencer has opened the store.
#[test]
fn a_kept_state_holds_until_another_sequencer_opens_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("kept");
    let mut store = installed(&path);
    let mut kept = SequencerState::open(&mut store, BatchLimits::default()).unwrap();
    assert!(kept.holds(&store).unwrap());
    store.take_work();
    for ingress in 1..=3 {
        assert!(kept.holds(&store).unwrap());
        Sequencer::resume(&mut store, &mut kept)
            .submit(
                vec![event(ingress)],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(ingress, 7, 10))),
                BatchOptions::default(),
            )
            .unwrap();
    }
    let work = store.take_work();
    assert_eq!((work.transactions, work.syncs), (3, 3), "{work:?}");

    let mut other = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    other
        .submit(
            vec![event(4)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(4, 7, 10))),
            BatchOptions::default(),
        )
        .unwrap();
    assert!(!kept.holds(&store).unwrap());
    // The fence does not depend on the caller asking first.
    let stale = Sequencer::resume(&mut store, &mut kept).submit(
        vec![event(5)],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(5, 7, 10))),
        BatchOptions::default(),
    );
    assert!(matches!(stale, Err(Error::Format("Stale writer epoch"))));
    assert!(!kept.holds(&store).unwrap());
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
                    assert!(read_batch(snapshot, 0, 2)?.is_none());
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
        .submit(
            vec![event(2)],
            &mut handler,
            BatchOptions {
                write_plane: Some(Box::new(|_, records| {
                    assert_eq!(records, [PlaneRecord::ConsumedClaim { claim: id(2) }]);
                    Ok(())
                })),
                ..BatchOptions::default()
            },
        )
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
            .submit(
                vec![event(n)],
                &mut handler,
                BatchOptions {
                    coarse_time_ms: n as i64 * 1_000,
                    ..BatchOptions::default()
                },
            )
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
        record(sequencer.store(), 11, 2).header.partition_positions,
        BTreeMap::from([(0, 2), (7, 1), (9, 1)])
    );
    assert_eq!(sequencer.durable(), &expected);
    assert_eq!(sequencer.sequenced(), &expected);
    assert_eq!(sequencer.coarse_time_ms(), 2_000);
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
                    overlay.commit_decision =
                        EventOutcome::Refused(RefusalReason::from(ReasonClass::Budget));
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
    assert_eq!(
        (
            report.accepted,
            report.handler_row_writes,
            report.physical_row_writes,
            report.derived_row_writes
        ),
        (2, 2, 1, 1)
    );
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
            assert!(rebuild_at_batch(snapshot, 0, 0, &[RELATION, DERIVED])?[&DERIVED].is_empty());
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
    assert_eq!(record(&store, 0, 1).events[1].ingress, u64::MAX);
}

/// Each write has one entry, under the owner of the row. The keys of another
/// index are recorded only from the time when a reader names it.
#[test]
fn a_write_has_one_change_entry_until_a_reader_names_another_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("one entry");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    let submit = |store: &mut Store, number, overlay: EventOverlay| {
        let mut sequencer = Sequencer::open(store, BatchLimits::default()).unwrap();
        let mut run = |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.clone());
        let report = sequencer
            .submit(vec![event(number)], &mut run, BatchOptions::default())
            .unwrap();
        report.change_index_writes
    };
    let changes = |store: &Store, after| {
        store.reader().unwrap().read(|snapshot| {
            let window = ChangeWindow {
                index: ORDERED,
                partition: 0,
                visibility: 8,
                lower: &[],
                upper: &[],
                after,
            };
            let changes = read_change_range(snapshot, RELATION, window)?;
            Ok(changes.len())
        })
    };
    assert_eq!(submit(&mut store, 1, put(row(1, 0, 1))), 1);
    assert_eq!(submit(&mut store, 2, put(row(1, 0, 2))), 1);
    // No position is recent enough for an index that nobody records.
    let refused = changes(&store, 2);
    assert!(matches!(
        refused,
        Err(Error::BelowChangeFloor {
            floor: u64::MAX,
            ..
        })
    ));

    let unknown = store.name_index(RELATION, Index::Declared(99));
    assert!(matches!(
        unknown,
        Err(Error::Format("Unknown change index"))
    ));
    for _ in 0..2 {
        store.name_index(RELATION, ORDERED).unwrap();
    }
    assert_eq!(submit(&mut store, 3, put(row(2, 0, 3))), 2);
    let refused = changes(&store, 1);
    assert!(matches!(
        refused,
        Err(Error::BelowChangeFloor { floor: 2, .. })
    ));
    assert_eq!(changes(&store, 2).unwrap(), 1);

    // The name outlives the process.
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(submit(&mut store, 4, put(row(3, 0, 4))), 2);
    assert_eq!(changes(&store, 2).unwrap(), 2);

    // Another definition gives other keys, which nobody has named. The rows go
    // first, because their label class has no shape in this store.
    let mut empty = accepted();
    empty.deletes = (1..=3).map(|n| (RELATION, id(n))).collect();
    submit(&mut store, 5, empty);
    let mut later = plan();
    let relation = later.relations.get_mut(&RELATION.relation).unwrap();
    let ordered = relation.indexes.get_mut(&SearchIndexId(17));
    let Some(IndexDef::Ordered { keys }) = ordered else {
        panic!("another index")
    };
    keys[0].direction = match keys[0].direction {
        Direction::Ascending => Direction::Descending,
        Direction::Descending => Direction::Ascending,
    };
    store.install_plan(&later).unwrap();
    assert!(matches!(
        changes(&store, 5),
        Err(Error::BelowChangeFloor {
            floor: u64::MAX,
            ..
        })
    ));
}

/// The entries under an owner name every row of that owner which changed, also
/// a row that is gone, that went to another owner or that is in another class.
#[test]
fn the_changed_rows_of_an_owner_include_those_that_left() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("owners")).unwrap();
    store.install_plan(&plan()).unwrap();
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let owned = |number, owner, class| {
        let mut row = row(number, 0, 1);
        row.owner = id(owner);
        row.visibility.insert(Index::Owner, class);
        row
    };
    let mut deletion = accepted();
    deletion.deletes.push((RELATION, id(1)));
    let steps = [
        put(owned(1, 500, 0)),
        put(owned(2, 500, 7)),
        put(owned(3, 501, 0)),
        put(owned(2, 501, 7)),
        deletion,
    ];
    for (number, overlay) in (1..).zip(steps) {
        let mut run = |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.clone());
        sequencer
            .submit(vec![event(number)], &mut run, BatchOptions::default())
            .unwrap();
    }
    // Each class can take fewer steps than the SQLite progress interval.
    let mut reader = sequencer.store().reader().unwrap();
    let stopped = reader.read(|snapshot| {
        commonfabric_core_store::binding::read_unless(
            || true,
            || snapshot.changed_rows(RELATION, &id(500), 0),
        )
    });
    assert!(matches!(
        stopped,
        Err(Error::Sqlite(e)) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::OperationInterrupted)
    ));
    let changed = |owner, after| -> Vec<_> {
        let mut reader = sequencer.store().reader().unwrap();
        let changed = reader.read(|s| s.changed_rows(RELATION, &id(owner), after));
        changed.unwrap().into_iter().collect()
    };
    assert_eq!(changed(500, 0), [id(1), id(2)]);
    assert_eq!(changed(500, 3), [id(1), id(2)]);
    assert_eq!(changed(500, 4), [id(1)]);
    assert_eq!(changed(501, 0), [id(2), id(3)]);
    assert_eq!(changed(501, 3), [id(2)]);
    assert_eq!(changed(500, 5), [[0; 32]; 0]);
}

#[test]
fn change_index_seeks_shared_prefixes_with_bounded_small_field_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("long keys");
    let db = Connection::open(&path).unwrap();
    // Small pages keep WAL framing overhead below the value-size budget.
    db.pragma_update(None, "page_size", 512).unwrap();
    db.execute_batch("VACUUM").unwrap();
    drop(db);
    let mut plan = plan();
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    relation.fields.get_mut(&FieldId(2)).unwrap().storage = StorageClass::Column;
    relation.fields.get_mut(&FieldId(3)).unwrap().storage = StorageClass::Packed;
    relation.indexes.clear();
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
    store.name_index(RELATION, Index::Declared(24)).unwrap();
    let large_key = |number: u64| {
        let size = match number {
            2 => 16 * 1024,
            5 => 64 * 1024,
            _ => 1024,
        };
        let mut key = vec![b'X'; 512];
        key.push(number as u8);
        key.resize(size, b'Y');
        Value::Bytes(key)
    };
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let mut insert = |input: &QueuedEvent, _: &mut OverlayView<'_>| {
        let mut written = row(input.ingress, 0, 0);
        written.fields.insert(2, large_key(input.ingress));
        written.reference_labels.clear();
        written.visibility.remove(&ORDERED);
        written.visibility.remove(&INVERSE);
        written.visibility.insert(Index::Declared(24), 3);
        Ok(put(written))
    };
    sequencer
        .submit(
            [2, 5].map(event).to_vec(),
            &mut insert,
            BatchOptions::default(),
        )
        .unwrap();
    for number in [2, 5] {
        sequencer.store().take_work();
        let report = sequencer
            .submit(
                vec![event(number + 6)],
                &mut |_: &QueuedEvent, view: &mut OverlayView<'_>| {
                    let mut changed = view.get(RELATION, &id(number))?.unwrap();
                    changed.fields.insert(5, Value::Bytes(vec![1]));
                    Ok(put(changed))
                },
                BatchOptions::default(),
            )
            .unwrap();
        assert_eq!(report.change_index_writes, 2);
        assert!(report.log_record_bytes < 1024);
        let work = sequencer.store().take_work();
        assert!(work.bytes_written < 12 * 1024, "row {number}: {work:?}");
    }
    sequencer
        .submit(
            [1, 6].map(event).to_vec(),
            &mut insert,
            BatchOptions::default(),
        )
        .unwrap();
    let seek = |store: &Store, after| {
        let mut changes = store
            .reader()
            .unwrap()
            .read(|snapshot| {
                read_changes(
                    snapshot,
                    RELATION,
                    ChangeWindow {
                        index: Index::Declared(24),
                        partition: 0,
                        visibility: 3,
                        lower: &[Some(large_key(5))],
                        upper: &[Some(large_key(2))],
                        after,
                    },
                )
            })
            .unwrap();
        changes.sort_by_key(|change| change.position);
        changes
    };
    assert_eq!(
        seek(sequencer.store(), 1),
        [
            IndexedChange {
                id: id(2),
                position: 2,
                present: true
            },
            IndexedChange {
                id: id(5),
                position: 3,
                present: true
            },
        ]
    );

    let db = Connection::open(&path).unwrap();
    let max_key: usize = db
        .query_row(
            "SELECT max(length(key)) FROM change_index WHERE idx = 24",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(max_key < 1200);
    assert_eq!(count(&db, "blobs"), 4);
    assert_eq!(count(&db, "change_index_blobs"), 4);

    sequencer
        .submit(
            vec![event(13)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = accepted();
                overlay.deletes.push((RELATION, id(2)));
                Ok(overlay)
            },
            BatchOptions::default(),
        )
        .unwrap();
    assert_eq!(
        seek(sequencer.store(), 4),
        [IndexedChange {
            id: id(2),
            position: 5,
            present: false
        }]
    );
}

/// A reader that missed a few batches takes the changes from the log. They are
/// the ones that the change index holds.
#[test]
fn a_short_gap_gives_the_changes_of_the_index_without_reading_its_range() {
    const ROWS: u64 = 40_000;
    // The space and one person, with the same number of rows each.
    const PARTITIONS: [(u32, u64); 2] = [(0, 0), (7, 100_000)];
    let mut seed = 7_u64;
    let mut random = |below: u64| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (seed >> 33) % below
    };
    let written = |number, partition, key: u64, class| {
        let mut row = row(number, partition, key as i64);
        row.visibility.insert(ORDERED, class);
        (RELATION, row)
    };

    let dir = tempfile::tempdir().unwrap();
    let mut store = installed(&dir.path().join("space.sqlite"));
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let mut ingress = 0;
    let mut submit = |overlay: EventOverlay| {
        ingress += 1;
        let mut overlay = Some(overlay);
        let mut handler =
            |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.take().expect("one event"));
        sequencer
            .submit(vec![event(ingress)], &mut handler, BatchOptions::default())
            .unwrap();
        sequencer.store().reader().unwrap()
    };
    // Each window's changes, with the steps that the log and the index took.
    // A row that moves inside a window leaves one key and arrives at another.
    let compare = |reader: &mut binding::Reader, partition, visibility, after| {
        let (all, lowest, highest) = ([], [Some(Value::Int(-1))], [Some(Value::Int(1 << 40))]);
        let mut read = |lower: &[Option<Value>], upper: &[Option<Value>]| {
            let window = ChangeWindow {
                index: ORDERED,
                partition,
                visibility,
                lower,
                upper,
                after,
            };
            reader.take_work();
            let changes = reader
                .read(|snapshot| read_change_range(snapshot, RELATION, window))
                .unwrap();
            let mut last = BTreeMap::new();
            for change in changes {
                *last.entry((change.id, change.position)).or_insert(false) |= change.present;
            }
            (last, reader.take_work().read_steps)
        };
        let ((found, log), (expected, index)) = (read(&all, &all), read(&lowest, &highest));
        assert_eq!(found, expected, "{partition} {visibility} after {after}");
        (log, index)
    };
    let positions = |reader: &mut binding::Reader| {
        let positions = reader.read(|s| s.image_positions()).unwrap();
        let person = positions.partitions.get(&7).copied().unwrap();
        [positions.space_position, person]
    };

    let mut present = std::collections::BTreeSet::new();
    for start in (0..ROWS).step_by(1_000) {
        let mut overlay = accepted();
        for (partition, first) in PARTITIONS {
            for number in first + start..first + start + 1_000 {
                present.insert(number);
                let class = 8 + (number % 2) as u32;
                overlay
                    .upserts
                    .push(written(number, partition, number, class));
            }
        }
        submit(overlay);
    }
    // A range has 20,000 entries. The last batch names 2,000 rows, so the index
    // is less work for it.
    let mut reader = submit(accepted());
    let [space, person] = positions(&mut reader);
    for (partition, after) in [(0, space - 1), (7, person - 1)] {
        let (log, index) = compare(&mut reader, partition, 8, after);
        assert!(log >= index, "a large batch: {log} of {index} steps");
    }

    for round in 0..60 {
        let before = positions(&mut reader);
        for _ in 0..=random(12) {
            let mut overlay = accepted();
            let mut named = std::collections::BTreeSet::new();
            for _ in 0..random(5) {
                // Few rows, so that one often changes several times in a gap,
                // and sometimes between the two partitions.
                let number = random(16);
                if !named.insert(number) {
                    continue;
                }
                if random(4) == 0 && present.remove(&number) {
                    overlay.deletes.push((RELATION, id(number)));
                } else {
                    present.insert(number);
                    let (partition, _) = PARTITIONS[random(2) as usize];
                    let class = 8 + random(2) as u32;
                    overlay
                        .upserts
                        .push(written(number, partition, random(ROWS), class));
                }
            }
            reader = submit(overlay);
        }
        let missed = positions(&mut reader);
        for (at, (partition, _)) in PARTITIONS.into_iter().enumerate() {
            for class in [8, 9] {
                let (log, index) = compare(&mut reader, partition, class, before[at]);
                if missed[at] != before[at] {
                    assert!(log * 2 < index, "round {round}: {log} of {index} steps");
                } else {
                    assert!(log * 1_000 < index, "round {round}: {log} of {index} steps");
                }
            }
        }
    }

    // Batches of one partition do not move the position of the other one.
    let mut of_person = |key| {
        let mut overlay = accepted();
        overlay.upserts.push(written(100_000, 7, key, 8));
        submit(overlay)
    };
    let [space, person] = positions(&mut reader);
    for key in 0..32 {
        reader = of_person(key);
    }
    let (log, index) = compare(&mut reader, 7, 8, person);
    assert!(log * 2 < index, "32 batches: {log} of {index} steps");
    let (log, index) = compare(&mut reader, 7, 8, person - 1);
    assert!(log >= index, "33 batches: {log} of {index} steps");
    // 32 batches of the person came after the last one of the space.
    let (log, index) = compare(&mut reader, 0, 8, space - 1);
    assert!(log >= index, "33 batches: {log} of {index} steps");

    // The log still holds one missed batch, and then not all of them.
    let head = reader.read(|s| Ok(s.image_positions()?.batch)).unwrap();
    drop(reader);
    drop(sequencer);
    while trim_batch_log(&mut store, head - 1).unwrap() < head - 1 {}
    let mut reader = store.reader().unwrap();
    let [_, person] = positions(&mut reader);
    let (log, index) = compare(&mut reader, 7, 8, person - 1);
    assert!(log * 2 < index, "one batch: {log} of {index} steps");
    let (log, index) = compare(&mut reader, 7, 8, person - 2);
    assert!(log >= index, "trimmed: {log} of {index} steps");
}

#[test]
fn upgrade_checks_historical_executables_before_changing_the_database() -> Result<()> {
    use commonfabric_core_ir::plan::{CodecError, encode_executable};

    for version in [b"3", b"4", b"5"] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("legacy.sqlite");
        let mut store = installed(&path);
        let old = executable_hash(&plan())?;
        Sequencer::open(&mut store, BatchLimits::default())?.submit(
            vec![QueuedEvent {
                plan_hash: old.0,
                ..event(1)
            }],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(accepted()),
            BatchOptions::default(),
        )?;
        let mut current = plan();
        current.types.push(TypeDef::Unit);
        store.install_plan(&current)?;
        store.park()?;

        let db = Connection::open(&path)?;
        db.execute("UPDATE meta SET v=? WHERE k='format'", [version])?;
        if version != b"5" {
            db.execute_batch("DROP TABLE retry_limits; PRAGMA auto_vacuum=NONE; VACUUM;")?;
        }
        drop(db);
        let mut unknown = encode_executable(&plan())?;
        // The format follows the five-byte CRPL prefix.
        unknown[5] = 0;
        let replace = |bytes: &[u8]| -> Result<()> {
            assert_eq!(
                Connection::open(&path)?.execute(
                    "UPDATE plans SET executable=? WHERE hash=?",
                    params![bytes, old.0]
                )?,
                1
            );
            Ok(())
        };
        replace(&unknown)?;
        let metadata = || {
            Connection::open(&path)?.query_row(
                "SELECT v, (SELECT schema_version FROM pragma_schema_version),
                 (SELECT auto_vacuum FROM pragma_auto_vacuum),
                 (SELECT journal_mode FROM pragma_journal_mode) FROM meta WHERE k='format'",
                [],
                |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
        };
        let before = metadata()?;
        assert_eq!(before.3, "wal");
        assert!(matches!(
            Store::open(&path),
            Err(Error::Plan(CodecError::UnsupportedFormat))
        ));
        assert_eq!(metadata()?, before);
        replace(&encode_executable(&current)?)?;
        assert!(matches!(
            Store::open(&path),
            Err(Error::Format("Retained plan hash mismatch"))
        ));
        assert_eq!(metadata()?, before);

        assert_eq!(
            Connection::open(&path)?.execute("DELETE FROM plans WHERE hash=?", [old.0])?,
            1
        );
        assert!(matches!(
            Store::open(&path),
            Err(Error::Format(
                "Logged plan is missing from the source store"
            ))
        ));
        assert_eq!(metadata()?, before);
    }
    Ok(())
}

#[test]
fn upgrade_checks_handler_plans_only_in_the_retained_window() -> Result<()> {
    use commonfabric_core_store::log::trim_batch_log;

    // Exercise a missing plan, one unsupported plan, and more unsupported
    // revisions than the upgrade can cache.
    for unavailable in [0, 1, 257] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("legacy.sqlite");
        let mut store = installed(&path);
        let first = store.write(|writer| {
            let mut old = plan();
            // A zero hash alone cannot identify a space transaction.
            let mut hash = [0; 32];
            for revision in 0..unavailable {
                old.header.execution_profile = ProfileHash(id(revision));
                hash = writer.retain_executable(&old)?.0;
            }
            Ok(hash)
        })?;
        for (ingress, plan_hash) in [(1, first), (2, executable_hash(&plan())?.0)] {
            Sequencer::open(&mut store, BatchLimits::default())?.submit(
                vec![QueuedEvent {
                    plan_hash,
                    ..event(ingress)
                }],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(accepted()),
                BatchOptions::default(),
            )?;
        }
        store.park()?;
        let get_format = || {
            Connection::open(&path)?.query_row("SELECT v FROM meta WHERE k='format'", [], |r| {
                r.get::<_, Vec<u8>>(0)
            })
        };
        let format = get_format()?;
        let set_format = |v: &[u8]| {
            Connection::open(&path)?.execute("UPDATE meta SET v=? WHERE k='format'", [v])
        };
        set_format(b"5")?;
        let expected = if unavailable > 0 {
            "Unsupported replay execution profile"
        } else {
            "Logged plan is missing from the source store"
        };
        assert!(matches!(Store::open(&path), Err(Error::Format(reason)) if reason == expected));
        assert_eq!(get_format()?, b"5");
        set_format(&format)?;
        let mut store = Store::open(&path)?;
        while trim_batch_log(&mut store, 2)? < 2 {}
        store.park()?;
        set_format(b"5")?;
        let store = Store::open(&path)?;
        assert_eq!(
            record(&store, 0, 2).events[0].plan_hash,
            executable_hash(&plan())?.0
        );
    }
    Ok(())
}

/// The time of the last commit survives the park of a space, for a server that
/// has the log and for one that keeps the state of its sequencer (SERVER-16).
#[test]
fn the_time_of_the_last_commit_is_known_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("time");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&plan()).unwrap();
    assert_eq!(store.read(last_time).unwrap(), 0);
    Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit(
            vec![event(1)],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(1, 0, 7))),
            BatchOptions {
                coarse_time_ms: 9_000,
                ..BatchOptions::default()
            },
        )
        .unwrap();
    drop(store);

    let mut store = Store::open(&path).unwrap();
    assert_eq!(store.read(last_time).unwrap(), 9_000);
    let state = SequencerState::open(&mut store, BatchLimits::default()).unwrap();
    assert_eq!(state.coarse_time_ms(), 9_000);
}

#[test]
fn opening_a_legacy_space_rebuilds_large_files_and_retains_index_blob_ownership() {
    use commonfabric_core_store::binding::Retention;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("legacy.sqlite");
    let mut store = Store::open(&path).unwrap();
    let mut plan = plan();
    let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
    relation.fields.get_mut(&FieldId(2)).unwrap().storage = StorageClass::Column;
    relation.indexes.insert(
        SearchIndexId(17),
        IndexDef::Ordered {
            keys: vec![OrderKey {
                column: OrderColumn::Field { field: FieldId(2) },
                direction: Direction::Descending,
            }],
        },
    );
    store.install_plan(&plan).unwrap();
    store.name_index(RELATION, Index::Declared(17)).unwrap();
    use commonfabric_core_ir::identity::{Cause, SiteId, mint};
    let cause = Cause::Created {
        ingress: 1,
        site: SiteId([4; 32]),
        ordinal: 1,
    };
    let identity = mint(&store.space_identity().unwrap(), &cause);
    let plan_hash = executable_hash(&plan).unwrap();
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    for n in 1..=3 {
        seq.submit(
            vec![QueuedEvent {
                plan_hash: plan_hash.0,
                ..event(n)
            }],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = accepted();
                match n {
                    1 => {
                        let mut item = row(1, 7, 9);
                        item.fields.insert(2, Value::Bytes(vec![123; 8192]));
                        overlay.upserts.push((RELATION, item));
                    }
                    2 => overlay.deletes.push((RELATION, id(1))),
                    _ => {}
                }
                Ok(overlay)
            },
            BatchOptions::default(),
        )
        .unwrap();
    }
    let deletion = record(&store, 0, 2);
    let before_delete = store
        .reader()
        .unwrap()
        .read(|snapshot| rebuild_at_batch(snapshot, 0, 1, &[RELATION]))
        .unwrap();
    assert_eq!(
        before_delete[&RELATION][&id(1)].fields[&2],
        Value::Bytes(vec![123; 8192])
    );
    store.park().unwrap();
    // Reproduce a format-4 file larger than the entire recovery WAL allowance.
    let legacy = Connection::open(&path).unwrap();
    legacy
        .execute_batch(
            "PRAGMA journal_mode = DELETE;
        ALTER TABLE change_index DROP COLUMN hashes;
        DROP TABLE change_cursor;
        DROP TABLE change_floors;
        DROP TABLE retry_limits;
        DROP INDEX completed_batch;
        UPDATE meta SET v = x'34' WHERE k = 'format';
        INSERT INTO meta VALUES ('large', zeroblob(5242880));
        PRAGMA auto_vacuum = NONE;
        VACUUM;
        PRAGMA journal_mode = WAL;",
        )
        .unwrap();
    drop(legacy);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(mint(&store.space_identity().unwrap(), &cause), identity);
    let migrated = record(&store, 0, 2);
    assert_eq!(migrated.header.partition_positions[&7], 2);
    assert_eq!(migrated, deletion);
    let recorded = commonfabric_core_ir::plan::PlanHash(migrated.events[0].plan_hash);
    assert_eq!(recorded, plan_hash);
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            assert_eq!(
                snapshot.plan_bytes(recorded)?,
                Some(commonfabric_core_ir::plan::encode_executable(&plan)?)
            );
            assert_eq!(
                rebuild_at_batch(snapshot, 0, 1, &[RELATION])?,
                before_delete
            );
            Ok(())
        })
        .unwrap();
    let inspect = Connection::open(&path).unwrap();
    assert_eq!(
        inspect
            .query_row("PRAGMA auto_vacuum", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        inspect
            .query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "wal"
    );
    assert_eq!(count(&inspect, "change_index_blobs"), 1);
    for _ in 0..3 {
        store
            .retain_and_reclaim(Retention {
                keep_from: 3,
                now_ms: 100,
                retry_window_ms: 10,
                vacuum_pages: 1,
            })
            .unwrap();
    }
    assert_eq!(count(&inspect, "blobs"), 0);
    assert_eq!(count(&inspect, "change_index_blobs"), 0);
    assert_eq!(count(&inspect, "events"), 1);
    assert_eq!(count(&inspect, "batch_log"), 1);
    assert!(store.wal_bytes().unwrap() <= store.wal_bound_bytes());
    drop(inspect);
    drop(store);
    assert_eq!(record(&Store::open(&path).unwrap(), 0, 3).header.batch, 3);
}

fn save_source_fixture(
    store: Store,
    declarations: &[(&ExecutablePlan, &str)],
    text: &str,
    signer: Option<Box<commonfabric_core_identity::PublicKey>>,
    provenance: Option<commonfabric_core_store::space::Provenance>,
) -> (Store, Result<BatchReport>) {
    let saver = PrincipalId(SPACE_PRINCIPAL);
    save_source_as(saver, store, declarations, text, signer, provenance)
}

fn save_source_as(
    saver: PrincipalId,
    store: Store,
    declarations: &[(&ExecutablePlan, &str)],
    text: &str,
    signer: Option<Box<commonfabric_core_identity::PublicKey>>,
    provenance: Option<commonfabric_core_store::space::Provenance>,
) -> (Store, Result<BatchReport>) {
    save_with_created(saver, store, declarations, vec![], text, signer, provenance)
}

fn save_with_created(
    saver: PrincipalId,
    store: Store,
    declarations: &[(&ExecutablePlan, &str)],
    created: Vec<commonfabric_core_store::binding::CreatedUpgrade>,
    text: &str,
    signer: Option<Box<commonfabric_core_identity::PublicKey>>,
    provenance: Option<commonfabric_core_store::space::Provenance>,
) -> (Store, Result<BatchReport>) {
    use commonfabric_core_store::{
        binding::{SourceFiles, SourceInstall, SourcePlan},
        events::{Admission, EventAdmission, EventTarget},
    };
    let mut queue = EventAdmission::open(store, Default::default(), 0, |_| Ok(())).unwrap();
    let target = EventTarget {
        instance: [42; 32],
        handler: 0,
        owning_row: None,
    };
    let Admission::New(entry) = queue.admit(saver, target, None, 10, 10).unwrap() else {
        panic!()
    };
    let mut store = queue.into_store();
    let mut sequencer = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    let files = SourceFiles {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), text.as_bytes().to_vec())].into(),
        lock: b"exact lock".to_vec(),
    };
    let plans = declarations
        .iter()
        .map(|&(plan, export)| SourcePlan {
            plan,
            entry: &files.entry,
            export,
            debug: Some(b"frame"),
        })
        .collect::<Vec<_>>();
    let record = files.record("build-17").unwrap();
    let install = SourceInstall::new(entry, 10, &plans, &record, &files)
        .unwrap()
        .with_created(created);
    let result = sequencer.save_source_with_provenance(
        install.with_signer(signer.map(|key| {
            Box::new(commonfabric_core_store::signers::SignedBy {
                key: *key,
                signature: commonfabric_core_store::log::LoggedSignature::new(
                    &[7; commonfabric_core_identity::SIGNATURE_LEN],
                )
                .unwrap(),
            })
        })),
        None,
        provenance,
    );
    (store, result)
}

/// A card that the installed pattern created leaves its plan at a save. The
/// store tells which one it was for as long as it has the log of that save.
#[test]
fn a_save_moves_created_instances_and_keeps_their_earlier_plan() -> Result<()> {
    use commonfabric_core_store::{binding::CreatedUpgrade, instances::Instance};

    let only = |relation: RelationId| {
        let mut plan = plan();
        plan.relations.retain(|&id, _| id == relation);
        plan
    };
    let with_field = |number: u32, ty: u32| {
        let mut plan = only(RELATION.relation);
        let relation = plan.relations.get_mut(&RELATION.relation).unwrap();
        let mut field = relation.fields[&FieldId(2)].clone();
        field.ty.ty = TypeId(ty);
        relation.fields.insert(FieldId(number), field);
        let fields = relation.fields.iter();
        plan.types[4] = TypeDef::Row {
            fields: fields.map(|(&id, field)| (id, field.ty.clone())).collect(),
        };
        plan
    };
    let (root, first) = (only(DERIVED.relation), only(RELATION.relation));
    let (next, retyped) = (with_field(8, 1), with_field(2, 0));
    let hash = |plan| executable_hash(plan).unwrap();
    let card = Id::from_bytes([7; 32]);
    let dir = tempfile::tempdir()?;
    let seed = |name: &str, card_has_rows: bool| -> Result<Store> {
        let mut store = Store::open(dir.path().join(name))?;
        assert!(!store.read(|s| s.tracks_instances())?);
        store.prepare_instances()?;
        assert!(store.read(|s| s.tracks_instances())?);
        store.install_plan(&root)?;
        store.write(|w| {
            w.install_child(&first)?;
            let instance = Instance {
                id: card,
                plan: w.retain_executable(&first)?,
                owner: None,
                lineage: LINEAGE,
            };
            w.create_linked(instance, &BTreeMap::new())
        })?;
        if card_has_rows {
            let mut line = row(1, 0, 1);
            line.labels = Default::default();
            line.field_labels.clear();
            line.fields = [(1, Value::Int(1)), (2, Value::Bytes(vec![1]))].into();
            line.reference_labels.clear();
            line.visibility = [(Index::Owner, 0), (ORDERED, 0), (INVERSE, 0)].into();
            store.write(|w| w.upsert(RELATION, &line))?;
        }
        Ok(store)
    };

    let store = seed("live", true)?;
    let list = vec![RELATION.relation];
    for (plan, unfit, fits) in [
        (&root, vec![], true),
        (&first, vec![], true),
        (&next, list.clone(), true),
        (&retyped, list.clone(), false),
    ] {
        assert_eq!(store.unfit_tables(plan)?, unfit);
        assert_eq!(store.layout_fits(plan)?, fits);
        assert_eq!(store.changed_release_layouts(plan)?, unfit);
    }
    // Without rows, the table can take the other type.
    let empty = seed("empty", false)?;
    assert_eq!(empty.unfit_tables(&retyped)?, list);
    assert!(empty.layout_fits(&retyped)?);

    let plans = [(&next, "Card"), (&root, "Entry")];
    let moves = |plan| {
        let from = vec![hash(&first)];
        vec![CreatedUpgrade { plan, from }]
    };
    // The last plan is the installed pattern.
    let (_, refused) = save_with_created(
        PrincipalId(SPACE_PRINCIPAL),
        empty,
        &plans,
        moves(1),
        "wrong",
        None,
        None,
    );
    assert!(matches!(
        refused,
        Err(Error::Format("Unknown created pattern"))
    ));

    assert_eq!(
        store.read(|s| s.created_plans(LINEAGE))?,
        [hash(&first)].into()
    );
    let (store, saved) = save_with_created(
        PrincipalId(SPACE_PRINCIPAL),
        store,
        &plans,
        moves(0),
        "moved",
        None,
        None,
    );
    let at = saved?.durable;
    let mut replica = seed("replica", true)?;
    store.read(|log| {
        Sequencer::open(&mut replica, BatchLimits::default())?.replay_source_batch(
            log,
            at.generation,
            at.batch,
        )?;
        Ok(())
    })?;
    for store in [&store, &replica] {
        let plans = store.read(|s| s.created_plans(LINEAGE))?;
        assert_eq!(plans, [hash(&next)].into());
        assert_eq!(store.read(|s| s.last_move(card))?, Some(at.batch));
        for (base, plan) in [(at.batch - 1, Some(hash(&first))), (at.batch, None)] {
            assert_eq!(store.read(|s| s.plan_before_move(card, base))?, plan);
        }
        // The table has each field of both versions.
        assert!(store.unfit_tables(&first)?.is_empty());
        assert!(store.unfit_tables(&next)?.is_empty());
        let line = store.read(|s| s.get(RELATION, &id(1)))?.unwrap();
        assert_eq!(line.fields[&2], Value::Bytes(vec![1]));
    }

    let (mut store, later) = save_source_fixture(store, &plans, "later", None, None);
    let later = later?.durable.batch;
    for _ in 0..later {
        commonfabric_core_store::log::trim_batch_log(&mut store, later)?;
    }
    let earlier = store.read(|s| s.plan_before_move(card, at.batch - 1))?;
    assert_eq!(earlier, None);
    assert_eq!(store.read(|s| s.last_move(card))?, Some(at.batch));
    Ok(())
}

#[test]
fn only_the_host_saves_a_lineage_that_the_space_follows() {
    use commonfabric_core_store::{
        history::HOST,
        space::follow::{Mode, Origin, Settings, Target},
    };
    let owner = PrincipalId(SPACE_PRINCIPAL);
    let root = plan();
    let mut store = Store::open_in_memory().unwrap();
    let origin = Origin {
        owner,
        position: 1,
        recorded_at_ms: 1,
        delegate: None,
    };
    let target = Target {
        lineage: root.header.lineage.0,
        source_space: [8; 32],
        publisher: PrincipalId([9; 32]),
    };
    let settings = Settings {
        mode: Mode::Auto,
        hold_ms: 0,
        keeps_source: true,
    };
    store
        .write(|w| w.record_follow(origin, target, settings))
        .unwrap();
    let plans = [(&root, "Entry")];
    let (store, saved) = save_source_as(owner, store, &plans, "one", None, None);
    let refused = Error::Format("Cannot save a followed lineage").to_string();
    assert_eq!(saved.unwrap_err().to_string(), refused);
    let (store, saved) = save_source_as(HOST, store, &plans, "one", None, None);
    saved.unwrap();
    assert!(store.is_lineage_followed(root.header.lineage.0).unwrap());
}

#[test]
fn t_store_24_source_backfill_replay_and_key_relabel_use_only_each_index_key() {
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_store::labels::LabelStore;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("live");
    let replica = dir.path().join("replica");
    let mut root = plan();
    let mut before = root.clone();
    before
        .relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .indexes
        .clear();
    let link = Index::Declared(18);
    root.relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .indexes
        .insert(
            SearchIndexId(18),
            IndexDef::Inverse {
                reference: FieldId(3),
            },
        );
    let seed = |path: &Path| {
        let mut store = Store::open(path).unwrap();
        store.install_plan(&before).unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        labels
            .write(&mut store, |tx| {
                for (n, name) in ["body", "rank", "link", "membership"]
                    .into_iter()
                    .enumerate()
                {
                    assert_eq!(
                        tx.intern_class(Label {
                            confidentiality: vec![vec![Atom::User(name.into())]],
                            ..Default::default()
                        })?,
                        n as u32 + 1
                    );
                }
                Ok(())
            })
            .unwrap();
        store
            .write(|w| {
                for n in 0..3 {
                    let mut item = row(n, 0, 1);
                    item.labels = RowLabels {
                        existence: if n == 2 { 4 } else { 0 },
                        ..Default::default()
                    };
                    item.fields.insert(2, Value::Bytes(vec![1]));
                    item.field_labels = [(2, 1), (1, if n == 0 { 0 } else { 2 })].into();
                    item.reference_labels.insert(
                        3,
                        ReferenceLabels {
                            link: 3,
                            supplier: 0,
                            requirement: 0,
                        },
                    );
                    item.visibility.remove(&ORDERED);
                    item.visibility.insert(Index::Owner, item.labels.existence);
                    item.visibility.insert(INVERSE, 3);
                    w.upsert(RELATION, &item)?;
                }
                Ok(())
            })
            .unwrap();
        store
    };
    let key = [9; 1952];
    let provenance = commonfabric_core_store::space::Provenance {
        delegate: commonfabric_core_store::events::PrincipalId([8; 32]),
        delegation_ids: vec![[1; 16], [2; 16]],
    };
    let (store, result) = save_source_fixture(
        seed(&path),
        &[(&root, "Entry")],
        "indexed",
        Some(Box::new(key)),
        Some(provenance.clone()),
    );
    let pos = result.unwrap().durable;
    let mut copy = seed(&replica);
    store
        .read(|snapshot| {
            Sequencer::open(&mut copy, BatchLimits::default())?.replay_source_batch(
                snapshot,
                pos.generation,
                pos.batch,
            )?;
            Ok(())
        })
        .unwrap();
    for db in [&store, &copy] {
        let batch = record(db, pos.generation, pos.batch);
        let id = batch.events[0].signer_id.unwrap();
        assert_eq!(
            db.event_provenance(batch.events[0].ingress)
                .unwrap()
                .as_ref(),
            Some(&provenance)
        );
        assert_eq!(
            batch.events[0].signature,
            commonfabric_core_store::log::LoggedSignature::new(
                &[7; commonfabric_core_identity::SIGNATURE_LEN]
            )
        );
        assert_eq!(
            db.read(|snapshot| commonfabric_core_store::signers::by_id(snapshot, id))
                .unwrap(),
            Some(key)
        );
    }
    drop(store);
    drop(copy);
    for path in [&path, &replica] {
        let mut store = Store::open(path).unwrap();
        let labels = LabelStore::open(&store).unwrap();
        let get = |n| store.read(|s| s.get(RELATION, &id(n))).unwrap().unwrap();
        assert_eq!(get(0).visibility[&ORDERED], 0);
        assert_eq!(get(1).visibility[&ORDERED], 2);
        assert_eq!(get(0).visibility[&link], 3);
        let mut item = get(2);
        let joined = |key| {
            labels
                .class_shape(4)
                .unwrap()
                .join(labels.class_shape(key).unwrap())
        };
        assert_eq!(labels.class_shape(item.visibility[&link]), Some(&joined(3)));
        assert_eq!(
            labels.class_shape(item.visibility[&ORDERED]),
            Some(&joined(2))
        );
        item.field_labels.insert(1, 0);
        let relation = &root.relations[&RELATION.relation];
        assert_eq!(
            item.index_label(relation, ORDERED, |id| labels.class_shape(id))
                .as_ref(),
            labels.class_shape(4)
        );
        let shape = item
            .index_label(relation, ORDERED, |id| labels.class_shape(id))
            .unwrap();
        item.visibility
            .insert(ORDERED, labels.find_class(&shape).unwrap());
        store
            .write(|w| {
                w.upsert(RELATION, &item)?;
                Ok(())
            })
            .unwrap();
        drop(store);
        let reopened = Store::open(path).unwrap();
        let saved = reopened
            .read(|s| s.get(RELATION, &item.id))
            .unwrap()
            .unwrap();
        assert_eq!(saved.visibility[&ORDERED], 4);
        assert_eq!(saved.visibility[&link], item.visibility[&link]);
    }
}

#[test]
fn a_save_drops_the_deadlines_of_a_redefined_index_and_keeps_those_of_fields() {
    use commonfabric_core_kernel::{Atom, FactoredLabel, Label};
    use commonfabric_core_store::binding::ReleaseMigration;
    use commonfabric_core_store::labels::{LabelPosition, LabelStore};
    // A save copies few rows in its own commit and many rows before it.
    for rows in [10, 100] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live");
        let before = plan();
        let mut root = before.clone();
        let indexes = &mut root.relations.get_mut(&RELATION.relation).unwrap().indexes;
        indexes.clear();
        indexes.insert(
            SearchIndexId(17),
            IndexDef::Inverse {
                reference: FieldId(3),
            },
        );
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&before).unwrap();
        store.name_index(RELATION, ORDERED).unwrap();
        let timed = FactoredLabel::try_from(Label {
            confidentiality: vec![vec![Atom::Expires(10)]],
            ..Default::default()
        })
        .unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        let class = labels
            .write(&mut store, |tx| {
                let class = tx.intern_class_shape(&timed)?;
                for n in 0..rows {
                    let mut item = row(n, 0, 1);
                    item.labels = Default::default();
                    item.field_labels = [(1, class)].into();
                    item.reference_labels.insert(
                        3,
                        ReferenceLabels {
                            link: 0,
                            supplier: 0,
                            requirement: 0,
                        },
                    );
                    item.visibility = [(Index::Owner, 0), (ORDERED, class), (INVERSE, 0)].into();
                    tx.upsert_row_with_deadlines(
                        RELATION,
                        &item,
                        &[
                            (LabelPosition::Field(1), timed.clone()),
                            (LabelPosition::Visibility(ORDERED), timed.clone()),
                        ],
                    )?;
                }
                Ok(class)
            })
            .unwrap();
        // An attempt that stopped leaves its private table.
        let work = [(RELATION.relation, [RELATION.relation].into())].into();
        drop(ReleaseMigration::begin(&mut store, &root, work).unwrap());
        let (mut store, result) =
            save_source_fixture(store, &[(&root, "Entry")], "another index", None, None);
        assert_eq!(result.unwrap().accepted, 1);
        let floor = store
            .read(|s| {
                commonfabric_core_store::sequencer::index_change_floor(s, RELATION, ORDERED, 0)
            })
            .unwrap();
        assert_eq!(floor, u64::MAX, "{rows} rows");
        for n in [0, rows - 1] {
            let item = store.read(|s| s.get(RELATION, &id(n))).unwrap().unwrap();
            assert_eq!(item.field_labels, [(1, class)].into());
            assert_eq!(item.visibility[&ORDERED], 0);
        }
        assert!(!store.reclaim_release(LINEAGE, 1).unwrap(), "tables left");
        drop(store);
        let db = Connection::open(&path).unwrap();
        let kept: (i64, i64, u64) = db
            .query_row(
                "SELECT min(position), max(position), count(*) FROM label_deadlines",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        let field = (5 << 32) | 1;
        assert_eq!(kept, (field, field, rows));
    }
}

#[test]
fn upgrade_checks_profiles_in_source_imports_and_roots() -> Result<()> {
    for unsupported in [0, 1] {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("save.sqlite");
        let mut plans = [plan(), plan()];
        plans[0].header.lineage = LineageId([43; 32]);
        plans[unsupported].header.execution_profile = ProfileHash([42; 32]);
        let (store, report) = save_source_fixture(
            Store::open(&path)?,
            &[(&plans[0], "Child"), (&plans[1], "Entry")],
            "source",
            None,
            None,
        );
        report?;
        store.park()?;
        let db = Connection::open(&path)?;
        db.execute("UPDATE meta SET v=x'35' WHERE k='format'", [])?;
        // The installation carries these plans independently of the catalog.
        assert_eq!(db.execute("DELETE FROM plans", [])?, 2);
        assert!(matches!(
            Store::open(&path),
            Err(Error::Format("Unsupported replay execution profile"))
        ));
        assert_eq!(
            db.query_row("SELECT v FROM meta WHERE k='format'", [], |r| r
                .get::<_, Vec<u8>>(0))?,
            b"5"
        );
    }
    Ok(())
}

#[test]
fn upgrade_checks_source_installations_even_with_an_intact_catalog() -> Result<()> {
    use commonfabric_core_ir::{
        bundle::content_hash,
        plan::{CodecError, encode_executable},
    };

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("save.sqlite");
    let root = plan();
    let mut import = plan();
    import.header.lineage = LineageId([43; 32]);
    let (store, report) = save_source_fixture(
        Store::open(&path)?,
        &[(&import, "Child"), (&root, "Entry")],
        &"x".repeat(8192),
        None,
        None,
    );
    let generation = report?.durable.generation;
    let original = record(&store, generation, 1);
    store.park()?;

    let db = Connection::open(&path)?;
    db.execute("UPDATE meta SET v=x'35' WHERE k='format'", [])?;
    let external: Vec<u8> =
        db.query_row("SELECT record FROM batch_log WHERE batch=1", [], |row| {
            row.get(0)
        })?;
    let replace = |bytes: &[u8]| db.execute("UPDATE batch_log SET record=? WHERE batch=1", [bytes]);
    let format = || {
        db.query_row("SELECT v FROM meta WHERE k='format'", [], |row| {
            row.get::<_, Vec<u8>>(0)
        })
    };
    for plan in [&import, &root] {
        let mut broken = original.clone();
        let event = &mut broken.events[0];
        let evidence = event.evidence.as_mut().unwrap();
        let frame = encode_executable(plan)?;
        let start = evidence
            .windows(frame.len())
            .position(|bytes| bytes == frame)
            .unwrap();
        // Keep the envelope digest valid so the failure comes from decoding the plan.
        evidence[start + 5] = 0;
        event.outcome = EventOutcome::Accepted(content_hash(evidence).to_vec());
        replace(&broken.encode()?)?;
        assert!(matches!(
            Store::open(&path),
            Err(Error::Plan(CodecError::UnsupportedFormat))
        ));
        assert_eq!(format()?, b"5");
    }
    let mut wrong = original.clone();
    wrong.events[0].plan_hash = [0; 32];
    replace(&wrong.encode()?)?;
    assert!(matches!(
        Store::open(&path),
        Err(Error::Format("Invalid source installation batch"))
    ));
    assert_eq!(format()?, b"5");

    replace(&external)?;
    let evidence = original.events[0].evidence.as_deref().unwrap();
    let set_blob = |bytes: &[u8]| {
        db.execute(
            "UPDATE blobs SET bytes=? WHERE hash=?",
            params![bytes, content_hash(evidence)],
        )
    };
    assert_eq!(set_blob(b"damaged")?, 1);
    assert!(matches!(
        Store::open(&path),
        Err(Error::Format("Invalid logged argument reference"))
    ));
    assert_eq!(format()?, b"5");

    assert_eq!(set_blob(evidence)?, 1);
    drop(db);
    let store = Store::open(&path)?;
    assert_eq!(record(&store, generation, 1), original);
    Ok(())
}

#[test]
fn source_events_replay_the_original_files_and_roll_back_with_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("save.sqlite");
    let open = || Store::open(&path).unwrap();
    let root = plan();
    let hash = executable_hash(&root).unwrap();
    let save =
        |store, text: &str| save_source_fixture(store, &[(&root, "Entry")], text, None, None);
    let store = open();
    let db = Connection::open(&path).unwrap();
    db.execute_batch("CREATE TRIGGER fail_log BEFORE INSERT ON batch_log BEGIN SELECT RAISE(ABORT, 'fail log'); END;").unwrap();
    let (store, failed) = save(store, "rollback");
    assert!(failed.is_err());
    assert!(store.retained_plans().unwrap().is_empty());
    assert!(store.succession_history(LINEAGE).unwrap().is_empty());
    assert!(store.check_layout(&root).is_err());
    assert!(stored_outcomes(&path).is_empty());
    db.execute_batch("DROP TRIGGER fail_log").unwrap();
    store.park().unwrap();
    let (store, first) = save(open(), "before");
    let generation = first.unwrap().durable.generation;
    let original = store.source_bundle(hash).unwrap().unwrap();
    let (store, second) = save(store, "after");
    let second = second.unwrap();
    assert_eq!(second.durable.batch, 2);
    let second_ingress = second.outcomes[0].0;
    let edited = store.source_bundle(hash).unwrap().unwrap();
    assert_ne!(original.bundle_hash, edited.bundle_hash);
    let counts: (i64, i64, i64) = db
        .query_row(
            "SELECT (SELECT count(*) FROM events), (SELECT count(*) FROM batch_log),
         count(*) FROM events JOIN batch_log USING(batch) WHERE outcome IS NOT NULL",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(counts, (2, 2, 2));
    store.park().unwrap();
    // Both installations must replay from evidence alone.
    assert_eq!(
        db.execute("DELETE FROM plans WHERE hash=?", [hash.0])
            .unwrap(),
        1
    );
    db.execute("UPDATE meta SET v=x'35' WHERE k='format'", [])
        .unwrap();
    drop(db);
    let store = open();

    let mut copy = Store::open(dir.path().join("copy.sqlite")).unwrap();
    let mut replay = Sequencer::open(&mut copy, BatchLimits::default()).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            for (batch, expected) in [(1, original), (2, edited)] {
                let report = replay.replay_source_batch(snapshot, generation, batch)?;
                assert_eq!(report.accepted, 1);
                assert_eq!(replay.store().source_bundle(hash)?, Some(expected));
                assert_eq!(
                    replay.store().retained_plans()?,
                    std::slice::from_ref(&root)
                );
                replay.store().check_layout(&root)?;
                let logged = read_batch(snapshot, generation, batch)?;
                assert!(logged.as_ref().unwrap().is_source_install());
                let copied = replay
                    .store()
                    .reader()?
                    .read(|s| read_batch(s, generation, batch))?;
                assert_eq!(copied, logged);
            }
            Ok(())
        })
        .unwrap();
    let (_, next) = save(copy, "continue");
    let report = next.unwrap();
    assert_eq!(report.durable.batch, 3);
    assert!(report.outcomes[0].0 > second_ingress);
}

#[test]
fn membership_survives_rewind_restore_and_plan_upgrade() {
    use commonfabric_core_store::{
        events::PrincipalId,
        members::{Role, Subject},
    };

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let backup = dir.path().join("backup");
    let founder = Subject::Principal(PrincipalId([0; 32]));
    let second = Subject::Principal(PrincipalId([1; 32]));
    let mut store = installed(&path);
    store.set_member(founder, Some(Role::Owner)).unwrap();
    store
        .set_member(Subject::Everyone, Some(Role::Reader))
        .unwrap();
    store.park().unwrap();
    std::fs::copy(&path, &backup).unwrap();

    let mut store = Store::open(&path).unwrap();
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    seq.submit(
        vec![event(1)],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(put(row(1, 0, 1))),
        BatchOptions::default(),
    )
    .unwrap();
    store.set_member(second, Some(Role::Owner)).unwrap();
    store.set_member(founder, None).unwrap();
    store
        .set_member(Subject::Everyone, Some(Role::Writer))
        .unwrap();
    let check = |store: &Store| {
        assert_eq!(store.members().get(founder), None);
        assert_eq!(store.members().get(second).unwrap().role, Role::Owner);
        let everyone = store.members().get(Subject::Everyone).unwrap();
        assert_eq!((everyone.role, everyone.changed_at), (Role::Writer, 5));
    };
    assert_eq!(rows(&store)[&RELATION].len(), 1);
    let old = store
        .reader()
        .unwrap()
        .read(|s| rebuild_at_batch(s, 0, 0, &[RELATION]))
        .unwrap();
    assert!(old[&RELATION].is_empty());
    check(&store);
    let records = store.authority_records().unwrap();
    store.park().unwrap();

    std::fs::copy(backup, &path).unwrap();
    let mut store = Store::open(&path).unwrap();
    store.restore_authority(&records).unwrap();
    assert!(rows(&store)[&RELATION].is_empty());
    check(&store);
    let mut upgrade = plan();
    upgrade.types.push(TypeDef::Unit);
    store.install_plan(&upgrade).unwrap();
    store.park().unwrap();
    check(&Store::open(&path).unwrap());
}

#[test]
fn t_store_25_text_history_and_positions_share_the_commit_and_replay() {
    use commonfabric_core_ir::collaborative::{Change, Error as Invalid};
    use commonfabric_core_store::{
        log::trim_batch_log,
        sequencer::text::{self, Anchor, Field},
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("text");
    let field = Field {
        relation: RELATION,
        row: id(1),
        field: 4,
    };
    let holder = Field {
        row: id(2),
        ..field
    };
    let mut schema = plan();
    schema
        .relations
        .get_mut(&RELATION.relation)
        .unwrap()
        .fields
        .get_mut(&FieldId(4))
        .unwrap()
        .storage = StorageClass::CollaborativeText;
    let installed = |path: &Path| {
        let mut store = Store::open(path).unwrap();
        store.install_plan(&schema).unwrap();
        store
    };
    let hash = executable_hash(&schema).unwrap().0;
    let input = |n| QueuedEvent {
        plan_hash: hash,
        ..event(n)
    };
    let insert = || {
        vec![Change {
            from: 0,
            to: 0,
            insert: vec![65],
        }]
    };
    let mut run = |event: &QueuedEvent, view: &mut OverlayView<'_>| {
        let mut overlay = accepted();
        match event.ingress {
            1 => {
                let mut note = row(1, 0, 1);
                note.fields.insert(4, Value::Text(b"abc".to_vec()));
                note.field_labels.insert(4, 8);
                overlay.upserts.push((RELATION, note));
                overlay.upserts.push((RELATION, row(2, 0, 2)));
            }
            3 => {
                let anchor = Anchor {
                    holder,
                    slot: 0,
                    offset: 1,
                    right: false,
                    writer_label: 11,
                    field_label: 0,
                };
                let mapped = view
                    .anchor_text(&mut overlay, field, Some(0), anchor)?
                    .unwrap();
                assert_eq!(mapped.offset, 2);
            }
            _ => {
                view.edit_text(&mut overlay, field, Some(0), insert())?
                    .unwrap();
            }
        }
        Ok(overlay)
    };
    {
        let mut store = installed(&path);
        let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
        seq.submit(vec![input(1)], &mut run, Default::default())
            .unwrap();
        let report = seq
            .submit((2..=52).map(input).collect(), &mut run, Default::default())
            .unwrap();
        assert_eq!(report.physical_row_writes, 1);
        assert_eq!(report.handler_row_writes, 50);
        let report = seq
            .submit(
                vec![input(53)],
                &mut run,
                BatchOptions {
                    check: Some(
                        &mut |_: &QueuedEvent, _: &OverlayView<'_>, _: &EventOverlay| {
                            Err(private_write())
                        },
                    ),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(report.refused, 1);
        let failed = seq.submit(
            vec![input(54)],
            &mut run,
            BatchOptions {
                write_plane: Some(Box::new(|_, _| {
                    Err(Error::Format("abort after row writes"))
                })),
                ..Default::default()
            },
        );
        assert!(failed.is_err());
    }
    let mut store = Store::open(&path).unwrap();
    let check = |store: &Store| {
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                assert_eq!(text::version(snapshot, field)?, 50);
                let log = text::since(snapshot, field, 0)?.unwrap();
                assert_eq!(log.len(), 50);
                assert!(
                    log.iter()
                        .all(|e| e.label == 8 && e.principal == SPACE_PRINCIPAL)
                );
                let anchors = text::anchors(snapshot, field)?;
                assert_eq!(anchors.len(), 1);
                assert_eq!(
                    (
                        anchors[0].offset,
                        anchors[0].field_label,
                        anchors[0].writer_label
                    ),
                    (51, 8, 11)
                );
                let current = snapshot.get(RELATION, &id(1))?.unwrap();
                assert_eq!(
                    current.fields[&4],
                    Value::Text(format!("{}abc", "A".repeat(50)).into_bytes())
                );
                Ok(())
            })
            .unwrap()
    };
    check(&store);
    let mut other = installed(&dir.path().join("replay"));
    let mut replay = Sequencer::open(&mut other, BatchLimits::default()).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            for batch in 1..=3 {
                replay.replay_batch(
                    snapshot,
                    0,
                    batch,
                    &mut |_, e, v| run(e, v),
                    Default::default(),
                )?;
            }
            Ok(())
        })
        .unwrap();
    check(&other);
    // The edit starts after the anchor, but the new label covers the whole field.
    let mut seq = Sequencer::open(&mut other, BatchLimits::default()).unwrap();
    seq.submit(
        vec![input(55)],
        &mut |_: &QueuedEvent, view: &mut OverlayView<'_>| {
            let mut overlay = accepted();
            let tail = Change {
                from: 53,
                to: 53,
                insert: vec![66],
            };
            view.edit_text(&mut overlay, field, Some(50), vec![tail])?
                .unwrap();
            overlay.set_text_label(field, 12)?;
            Ok(overlay)
        },
        Default::default(),
    )
    .unwrap();
    other
        .reader()
        .unwrap()
        .read(|snapshot| {
            let anchors = text::anchors(snapshot, field)?;
            assert_eq!(anchors.len(), 1);
            assert_eq!(anchors[0].field_label, 12);
            Ok(())
        })
        .unwrap();
    // A restored row starts at version zero even while the log holds its old edits.
    let mut seq = Sequencer::open(&mut other, BatchLimits::default()).unwrap();
    for n in 56..=58 {
        seq.submit(
            vec![input(n)],
            &mut |_: &QueuedEvent, view: &mut OverlayView<'_>| {
                let mut overlay = accepted();
                match n {
                    56 => overlay.deletes.push((RELATION, field.row)),
                    57 => {
                        let mut note = row(1, 0, 1);
                        note.fields.insert(4, Value::Text(b"abc".to_vec()));
                        overlay.upserts.push((RELATION, note));
                    }
                    _ => assert_eq!(
                        view.edit_text(&mut overlay, field, Some(0), insert())?,
                        Ok(1)
                    ),
                }
                Ok(overlay)
            },
            Default::default(),
        )
        .unwrap();
    }
    for _ in 0..3 {
        trim_batch_log(&mut store, 3).unwrap();
    }
    let mut seq = Sequencer::open(&mut store, BatchLimits::default()).unwrap();
    seq.submit(
        vec![input(55)],
        &mut |_: &QueuedEvent, view: &mut OverlayView<'_>| {
            let mut overlay = accepted();
            assert_eq!(
                view.edit_text(&mut overlay, field, Some(49), insert())?,
                Err(Invalid::Stale)
            );
            assert_eq!(
                view.edit_text(&mut overlay, field, Some(51), insert())?,
                Err(Invalid::Future)
            );
            assert_eq!(
                view.edit_text(&mut overlay, field, Some(50), insert())?,
                Ok(51)
            );
            Ok(overlay)
        },
        Default::default(),
    )
    .unwrap();
    seq.submit(
        vec![input(56)],
        &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
            let mut overlay = accepted();
            overlay.deletes.push((RELATION, holder.row));
            Ok(overlay)
        },
        Default::default(),
    )
    .unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            assert!(text::anchors(snapshot, field)?.is_empty());
            assert_eq!(text::since(snapshot, field, 50)?.unwrap().len(), 1);
            Ok(())
        })
        .unwrap();
}

/// The index holds no event that has an outcome, so its creation writes a few
/// pages, however large the table is.
#[test]
fn a_store_with_many_events_gets_the_index_of_waiting_events_when_it_opens() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    drop(Store::open(&path).unwrap());
    let old = Connection::open(&path).unwrap();
    old.execute_batch(
        "DROP INDEX waiting_batch;
         WITH RECURSIVE number(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM number WHERE n < 5000)
         INSERT INTO events SELECT n, zeroblob(32), zeroblob(1000), NULL, 1, x'00' FROM number;",
    )
    .unwrap();
    let count = |sql: &str| old.query_row(sql, [], |row| row.get::<_, i32>(0)).unwrap();
    assert!(count("SELECT page_count FROM pragma_page_count") > 2 * WAL_BATCH_FRAMES);
    drop(Store::open(&path).unwrap());
    let index = "SELECT count(*) FROM sqlite_schema WHERE name = 'waiting_batch'";
    assert_eq!(count(index), 1);
}

#[path = "sequencer/bulk.rs"]
mod bulk;

fn private_write() -> commonfabric_core_store::log::RefusalReason {
    let private = commonfabric_core_kernel::Label {
        confidentiality: vec![vec![]],
        ..Default::default()
    };
    let reason = commonfabric_core_store::schema::outcome::Reason::check_bound(
        Some(&private),
        &Default::default(),
    )
    .unwrap()
    .unwrap();
    commonfabric_core_store::log::RefusalReason::Denied(reason)
}
