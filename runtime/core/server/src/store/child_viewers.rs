//! Actor-scoped state and visible positions for shared item occurrences.

use rusqlite::{Connection, params};
use serde_json::json;

use super::{Program, Session};
use crate::Result;

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_child_positions(
            workload TEXT NOT NULL, scope TEXT NOT NULL, viewer TEXT NOT NULL,
            position INTEGER NOT NULL, PRIMARY KEY(workload,scope,viewer)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn install_owner_index(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS row_child_viewer_owner
         ON rows(workload,scope,relation,json_extract(body,'$.ownerId'),row_key)
         WHERE json_type(body,'$.ownerId')='text';",
    )?;
    Ok(())
}

pub(super) fn key(viewer: &str, owner: &str) -> String {
    json!([viewer, owner]).to_string()
}

pub(super) fn enabled(program: &Program) -> bool {
    program
        .child_bindings
        .values()
        .any(|binding| binding.state.as_ref().is_some_and(|state| state.per_user))
}

pub(super) fn revision(
    db: &Connection,
    program: &Program,
    workload: &str,
    scope: &str,
    actor: &Session,
    global: i64,
) -> Result<i64> {
    if !enabled(program) {
        return Ok(global);
    }
    Ok(db.query_row(
        "SELECT coalesce(sum(position),0) FROM crr_child_positions
         WHERE workload=?1 AND scope=?2 AND viewer IN ('',?3)",
        params![workload, scope, actor.id],
        |row| row.get(0),
    )?)
}

pub(super) fn advance(
    db: &Connection,
    program: &Program,
    workload: &str,
    scope: &str,
    actor: &Session,
    verb: &str,
) -> Result<()> {
    if enabled(program) {
        let viewer = if program
            .child_bindings
            .get(verb)
            .and_then(|binding| binding.state.as_ref())
            .is_some_and(|state| state.per_user)
        {
            actor.id.as_str()
        } else {
            ""
        };
        db.execute(
            "INSERT INTO crr_child_positions VALUES(?1,?2,?3,1)
             ON CONFLICT(workload,scope,viewer) DO UPDATE SET position=position+1",
            params![workload, scope, viewer],
        )?;
    }
    Ok(())
}

pub(super) fn owned(
    db: &Connection,
    workload: &str,
    scope: &str,
    relation: &str,
    owner: &str,
) -> Result<Vec<String>> {
    let mut statement = db.prepare_cached(
        "SELECT row_key FROM rows INDEXED BY row_child_viewer_owner
         WHERE workload=?1 AND scope=?2 AND relation=?3
           AND json_type(body,'$.ownerId')='text' AND json_extract(body,'$.ownerId')=?4
         ORDER BY row_key",
    )?;
    let rows = statement
        .query_map(params![workload, scope, relation, owner], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}
