//! Kills maintenance transactions and checks durable progress before resuming.

use std::{collections::BTreeSet, path::Path};

use commonfabric_core_ir::plan::{
    DerivedKind, ElementIdentity, Evaluation, ExecutablePlan, FieldId, NodeId, Operator, QueryDef,
    QueryEdge, QueryId, QueryNode, RelationDef, RelationId, RelationSource, RowSetMode, TypeId,
    ViewInput, executable_hash,
};

use crate::{
    binding::{Backfill, Store},
    log::{history_floor, read_batch, rebuild_at_batch, trim_batch_log},
    park::fault,
    schema::RelationKey,
};

use super::{
    assert_redelivery,
    fixture::{RELATION, admit, id, lifecycle, plan, row, wake},
    kill_child_at,
};

const DERIVED: RelationKey = RelationKey {
    relation: RelationId(2),
    ..RELATION
};

#[test]
fn derived_backfill_resumes_from_the_last_committed_chunk() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("space.sqlite");
    kill_child_at(directory.path(), "during derived backfill");

    let mut store = Store::open(&path).unwrap();
    let backfill = backfill(&derived_plan());
    let mut reader = store.reader().unwrap();
    let cursor = reader
        .read(|snapshot| {
            assert!(snapshot.get(DERIVED, &id(2))?.is_some());
            assert!(snapshot.get(DERIVED, &id(4))?.is_none());
            backfill.progress(snapshot)
        })
        .unwrap();
    assert_eq!(cursor, Some(id(2)));
    backfill
        .commit_chunk(&mut store, cursor, id(4), &[row(4, 0)])
        .unwrap();
    reader
        .read(|snapshot| {
            assert_eq!(backfill.progress(snapshot)?, Some(id(4)));
            assert_eq!(snapshot.scan_relation(DERIVED)?, [row(2, 0), row(4, 0)]);
            Ok(())
        })
        .unwrap();
    drop(reader);
    drop(store);

    assert_maintenance_preserved_batches(&path);
}

#[test]
fn history_trim_preserves_every_batch_from_the_recovered_floor() {
    for (point, floor) in [("during history trim", 1), ("after history trim sync", 2)] {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("space.sqlite");
        kill_child_at(directory.path(), point);

        let mut store = Store::open(&path).unwrap();
        let mut reader = store.reader().unwrap();
        reader
            .read(|snapshot| {
                assert_eq!(history_floor(snapshot)?, floor);
                assert_eq!(read_batch(snapshot, 0, 1)?.is_some(), floor == 1);
                for batch in floor..=2 {
                    assert_eq!(
                        read_batch(snapshot, 0, batch)?.unwrap().events[0].ingress,
                        batch
                    );
                }
                assert!(
                    rebuild_at_batch(snapshot, 0, floor, &[RELATION])?[&RELATION]
                        .contains_key(&id(2))
                );
                Ok(())
            })
            .unwrap();
        assert_eq!(trim_batch_log(&mut store, 2).unwrap(), 2);
        reader
            .read(|snapshot| {
                assert_eq!(history_floor(snapshot)?, 2);
                assert!(read_batch(snapshot, 0, 1)?.is_none());
                assert!(read_batch(snapshot, 0, 2)?.is_some());
                Ok(())
            })
            .unwrap();
        drop(reader);
        drop(store);

        assert_maintenance_preserved_batches(&path);
    }
}

fn assert_maintenance_preserved_batches(path: &Path) {
    let mut space = lifecycle(path, 1);
    let open = wake(&mut space, path).unwrap();
    assert_eq!(open.durable().batch, 2);
    open.read(|snapshot| {
        for id in [2, 3, 4, 5].map(id) {
            assert!(snapshot.get(RELATION, &id)?.is_some());
        }
        Ok(())
    })
    .unwrap();
    assert_redelivery(open, b"acknowledged", 1);
    assert_redelivery(open, b"candidate", 2);
    assert_eq!(admit(open, b"next").ingress, 3);
}

pub(super) fn crash_at(point: &str, path: &Path) -> ! {
    let mut store = Store::open(path).unwrap();
    match point {
        "during derived backfill" => {
            let plan = derived_plan();
            store.install_plan(&plan).unwrap();
            let backfill = backfill(&plan);
            backfill
                .commit_chunk(&mut store, None, id(2), &[row(2, 0)])
                .unwrap();
            fault::arm();
            backfill
                .commit_chunk(&mut store, Some(id(2)), id(4), &[row(4, 0)])
                .unwrap();
        }
        "during history trim" | "after history trim sync" => {
            assert_eq!(trim_batch_log(&mut store, 2).unwrap(), 1);
            fault::arm();
            trim_batch_log(&mut store, 2).unwrap();
        }
        _ => unreachable!("{point}"),
    }
    panic!("Did not reach {point}");
}

fn backfill(plan: &ExecutablePlan) -> Backfill {
    Backfill {
        relation: DERIVED,
        plan: executable_hash(plan).unwrap(),
    }
}

fn derived_plan() -> ExecutablePlan {
    let mut plan = plan();
    let query = QueryId(1);
    plan.relations.insert(
        DERIVED.relation,
        RelationDef {
            source: RelationSource::Derived {
                query,
                key: vec![FieldId(1)],
                kind: DerivedKind::Kept,
            },
            ..plan.relations[&RELATION.relation].clone()
        },
    );
    plan.queries.insert(
        query,
        QueryDef {
            parameters: Vec::new(),
            nodes: vec![QueryNode {
                row_type: TypeId(1),
                operator: Operator::Scan {
                    relation: RELATION.relation,
                },
            }],
            output: QueryEdge {
                node: NodeId(0),
                row_type: TypeId(1),
            },
            viewer_dependent: false,
            inputs: BTreeSet::from([ViewInput::Relation {
                relation: RELATION.relation,
            }]),
            identity: ElementIdentity::Input { from: NodeId(0) },
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Incremental,
            guards: Vec::new(),
        },
    );
    plan
}
