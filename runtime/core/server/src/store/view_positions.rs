//! Marks committed changes to verified local view inputs.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::Value;

use super::{Program, lunch_period, view_clock::MILLIS_PER_DAY};
use crate::Result;

#[derive(PartialEq, Eq)]
pub(super) enum Stamp {
    WholeSpace(i64, Option<i64>),
    IndexedTopics {
        revision: i64,
        head: i64,
        floor: i64,
    },
    Inputs {
        digest: String,
        positions: Vec<i64>,
    },
}

impl Stamp {
    pub(super) fn same_inputs(&self, current: &Self) -> bool {
        match (self, current) {
            (
                Self::IndexedTopics { revision, .. },
                Self::IndexedTopics {
                    revision: other, ..
                },
            ) => revision == other,
            _ => self == current,
        }
    }

    pub(super) fn below_history_floor(&self, current: &Self) -> bool {
        matches!((self, current),
            (Self::IndexedTopics { head, .. }, Self::IndexedTopics { floor, .. }) if head < floor)
    }

    pub(super) fn heap_bytes(&self) -> usize {
        match self {
            Self::WholeSpace(..) | Self::IndexedTopics { .. } => 0,
            Self::Inputs { digest, positions } => digest.len() + positions.len() * size_of::<i64>(),
        }
    }
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_view_inputs(
            workload TEXT NOT NULL,
            relation TEXT NOT NULL,
            position INTEGER NOT NULL,
            PRIMARY KEY(workload,relation)
         ) WITHOUT ROWID;",
    )?;
    Ok(())
}

/// The optimized cache is only for local, shared public source rows. The other
/// readers and producers still go through their existing authorization paths.
pub(super) fn selective(program: &Program, scope: &str) -> bool {
    scope.is_empty()
        && !program.private_space
        && !program.predict
        && program.layouts.is_empty()
        && program.windows.is_none()
        && program.compiled.direct_nearest().is_none()
        && program.compiled.all_rows_visible()
        && !program.compiled.view_inputs().request
        && !program.compiled.view_inputs().time_bucket
        && !lunch_period::supported(program)
}

pub(super) fn current(
    db: &Connection,
    program: &Program,
    workload: &str,
    scope: &str,
    revision: i64,
    time: Option<i64>,
) -> Result<Stamp> {
    if workload == "topics"
        && scope.is_empty()
        && program.windows.is_some()
        && super::topics_activity::supported(program)
    {
        let (head, floor): (i64, i64) = db.query_row(
            "SELECT coalesce((SELECT max(sequence) FROM event_batches),0),
                    coalesce((SELECT floor FROM crr_history_floor WHERE singleton=1),0)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        // Both coordinates belong to the same database snapshot as the view inputs.
        return Ok(Stamp::IndexedTopics {
            revision,
            head: head.max(floor),
            floor,
        });
    }
    if !selective(program, scope) {
        let bucket = if program.compiled.view_inputs().time_bucket {
            time.map(|day_start| day_start / MILLIS_PER_DAY)
        } else {
            None
        };
        return Ok(Stamp::WholeSpace(revision, bucket));
    }
    let inputs = &program.compiled.view_inputs().relations;
    let mut lookup = db
        .prepare_cached("SELECT position FROM row_view_inputs WHERE workload=?1 AND relation=?2")?;
    let mut positions = Vec::with_capacity(inputs.len());
    for name in inputs.keys() {
        positions.push(
            lookup
                .query_row(params![workload, name], |row| row.get(0))
                .optional()?
                .unwrap_or(0),
        );
    }
    Ok(Stamp::Inputs {
        digest: program.digest.clone(),
        positions,
    })
}

pub(super) fn advance(
    tx: &Transaction<'_>,
    program: &Program,
    workload: &str,
    scope: &str,
    revision: i64,
    patches: &Value,
) -> Result<()> {
    if !selective(program, scope) {
        return Ok(());
    }
    let inputs = &program.compiled.view_inputs().relations;
    let affected: BTreeSet<_> = patches
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|patch| patch["table"].as_str())
        .filter(|table| inputs.contains_key(*table))
        .collect();
    if affected.is_empty() {
        return Ok(());
    }
    let mut upsert = tx.prepare_cached(
        "INSERT INTO row_view_inputs VALUES(?1,?2,?3)
         ON CONFLICT(workload,relation) DO UPDATE SET position=excluded.position",
    )?;
    for relation in affected {
        upsert.execute(params![workload, relation, revision])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, sync::Arc};

    use serde_json::json;
    use tokio::sync::oneshot;
    use uuid::Uuid;

    use super::*;
    use crate::{
        Event,
        sequencer::Admission,
        session_role::{Role, Session},
        store::{Store, batch_tests::TempDirectory},
    };

    const NAME: &str = "input-check";

    fn program() -> Program {
        Program::load(json!({
            "tables":{
                "posts":{"write":"writer","fields":{"parent":"string"}},
                "parents":{"write":"writer","fields":{"title":"string"}},
                "spare":{"write":"writer","fields":{"tag":"string"}}
            },
            "initial":{"posts":{"a":{"parent":"p"}}},"events":{
                "hidden":[{"op":"put","table":"spare","key":"a","fields":{"tag":"unused"}}],
                "join":[{"op":"put","table":"parents","key":"p","fields":{"title":"parent"}}],
                "disjoin":[{"op":"delete","table":"parents","key":"p"}]
            },
            "view":{"posts":{"$":"rows","table":"posts","requireKey":{"table":"parents","field":"parent"}}},
            "viewInputs":{"relations":{"posts":"public","parents":"public"},"timeBucket":false,"request":false,"viewer":false}
        }), false, false).unwrap()
    }

    fn submit(store: &mut Store, token: &str, action: &str) {
        let (reply, _) = oneshot::channel();
        let request = Admission {
            fence: None,
            incoming: None,
            attachments: None,
            token: Some(token.into()),
            event: Event {
                id: Uuid::new_v4(),
                workload: NAME.into(),
                action: action.into(),
                args: json!({}),
                instance: None,
            },
            reply,
        };
        let event = store.submit(&[request]).unwrap().pop().unwrap().unwrap();
        assert_eq!(event.status, 200, "{}", event.reply);
    }

    fn cache(store: &Store) -> Arc<commonfabric_core_engine::PreparedView> {
        let stamp = current(&store.db, &store.programs[NAME], NAME, "", 0, None).unwrap();
        store.shared_views.get(NAME, Role::Writer, &stamp).unwrap()
    }

    #[test]
    fn durable_dependency_positions_reuse_unrelated_views_and_catch_up_parked_joins() {
        let temp = TempDirectory::new();
        let path = temp.0.join("view-inputs.sqlite");
        let open = || Store::open(&path, BTreeMap::from([(NAME.into(), program())])).unwrap();
        let mut store = open();
        let (id, token) = store.register().unwrap();
        let viewer = Session {
            id,
            role: Role::Writer,
        };
        let lease = store.retain_shared_view(NAME, &viewer, None).unwrap();
        let first = store.read_as(NAME, &viewer, None).unwrap();
        assert_eq!(first.reply["view"]["posts"], json!([]));
        let initial = cache(&store);

        submit(&mut store, &token, "hidden");
        let unchanged = store.read_as(NAME, &viewer, None).unwrap();
        assert_ne!(unchanged.reply["revision"], first.reply["revision"]);
        assert_eq!(unchanged.reply["view"], first.reply["view"]);
        assert!(Arc::ptr_eq(&initial, &cache(&store)));

        drop(lease);
        submit(&mut store, &token, "join");
        let changed = store.read_as(NAME, &viewer, None).unwrap();
        assert_eq!(
            changed.reply["view"]["posts"],
            json!([{"$key":"a","parent":"p"}])
        );
        drop(store);

        let mut store = open();
        assert_eq!(
            store.read_as(NAME, &viewer, None).unwrap().reply,
            changed.reply
        );
        submit(&mut store, &token, "disjoin");
        assert_eq!(
            store.read_as(NAME, &viewer, None).unwrap().reply["view"]["posts"],
            json!([])
        );
    }

    #[test]
    fn time_changes_the_raw_cache_stamp_without_a_store_revision() {
        let db = Connection::open_in_memory().unwrap();
        let program = Program::load(
            json!({
                "tables":{},"initial":{},"events":{},"view":{"day":{"$":"utcDay"}}
            }),
            false,
            false,
        )
        .unwrap();
        let before = current(&db, &program, NAME, "", 8, Some(86_400_000)).unwrap();
        let after = current(&db, &program, NAME, "", 8, Some(172_800_000)).unwrap();
        assert!(before != after);
    }
}
