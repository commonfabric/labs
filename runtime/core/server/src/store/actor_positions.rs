//! Scope revision changes by the audience of verified actor-keyed view rows.

use commonfabric_core_engine::ReadClass;
use rusqlite::{Connection, Transaction, params};
use serde_json::Value;

use super::{Program, child_viewers};
use crate::Result;

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_actor_positions(
            workload TEXT NOT NULL, scope TEXT NOT NULL, viewer TEXT NOT NULL,
            hidden_turns INTEGER NOT NULL,
            PRIMARY KEY(workload,scope,viewer)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

fn enabled(program: &Program) -> bool {
    let inputs = program.compiled.view_inputs();
    !program.private_space
        && !program.predict
        && !inputs.time_bucket
        && !inputs.request
        && !child_viewers::enabled(program)
        && program.compiled.direct_nearest().is_none()
        && program.compiled.kept_flat_map().is_none()
        && (program.query_parameter_relation().is_some()
            || inputs
                .relations
                .values()
                .any(|class| *class == ReadClass::ActorKey))
}

pub(super) fn advance(
    tx: &Transaction<'_>,
    program: &Program,
    workload: &str,
    scope: &str,
    actor: &str,
    patches: &Value,
) -> Result<()> {
    if !enabled(program) {
        return Ok(());
    }
    let inputs = &program.compiled.view_inputs().relations;
    let Some(patches) = patches.as_array() else {
        return Ok(());
    };
    if patches.is_empty()
        || patches.iter().any(|patch| {
            let relation = patch["table"].as_str();
            patch["key"] != actor
                || (relation.and_then(|table| inputs.get(table)) != Some(&ReadClass::ActorKey)
                    && program
                        .query_parameter_relation()
                        .is_none_or(|parameter| relation != Some(parameter)))
        })
    {
        return Ok(());
    }
    // The empty audience row tracks the total, while each principal gets its
    // own private advances back. Other viewers need only these two point reads.
    tx.execute(
        "INSERT INTO row_actor_positions VALUES(?1,?2,'' ,1), (?1,?2,?3,1)
         ON CONFLICT(workload,scope,viewer) DO UPDATE SET hidden_turns=hidden_turns+1",
        params![workload, scope, actor],
    )?;
    Ok(())
}

pub(super) fn revision(
    tx: &Transaction<'_>,
    program: &Program,
    workload: &str,
    scope: &str,
    actor: &str,
    global: i64,
) -> Result<i64> {
    if !enabled(program) {
        return Ok(global);
    }
    // Historical space positions remain the baseline. New actor-only turns are
    // deducted for other viewers without changing committed receipts or cursors.
    Ok(tx.query_row(
        "SELECT ?4 - coalesce((SELECT hidden_turns FROM row_actor_positions
                               WHERE workload=?1 AND scope=?2 AND viewer=''),0)
                   + coalesce((SELECT hidden_turns FROM row_actor_positions
                               WHERE workload=?1 AND scope=?2 AND viewer=?3 AND ?3<>''),0)",
        params![workload, scope, actor, global],
        |row| row.get(0),
    )?)
}
