//! Read-only operator inspection of the compiled row store.

use std::path::Path;

use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

pub(crate) fn summary(path: &Path) -> Result<Value, Box<dyn std::error::Error>> {
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    commonfabric_core_store::search::register(&db)?;
    let snapshot = db.transaction()?;
    let version: i64 = snapshot.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let projected: bool = snapshot.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='view' AND name='row_values')",
        [],
        |row| row.get(0),
    )?;
    let rows = if projected { "row_values" } else { "rows" };
    let instances = {
        let mut query = snapshot.prepare(&format!(
            "SELECT workload,scope,plan_hash,revision,
                    (SELECT count(*) FROM {rows} AS stored
                     WHERE stored.workload=spaces.workload AND stored.scope=spaces.scope)
             FROM spaces ORDER BY workload,scope",
        ))?;
        query
            .query_map([], |row| {
                Ok(json!({
                    "workload":row.get::<_, String>(0)?,
                    "scope":row.get::<_, String>(1)?,
                    "planHash":row.get::<_, String>(2)?,
                    "revision":row.get::<_, i64>(3)?,
                    "rows":row.get::<_, i64>(4)?,
                }))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let (batches, first, last): (i64, Option<i64>, Option<i64>) = snapshot.query_row(
        "SELECT count(*),min(sequence),max(sequence) FROM event_batches",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    let receipts = {
        let mut query = snapshot
            .prepare("SELECT status,count(*) FROM receipts GROUP BY status ORDER BY status")?;
        query
            .query_map([], |row| {
                Ok(json!({"status":row.get::<_, i64>(0)?,"count":row.get::<_, i64>(1)?}))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    snapshot.commit()?;
    Ok(json!({
        "kind":"commonfabric-compiled-row",
        "path":path,
        "version":version,
        "instances":instances,
        "batches":{"count":batches,"first":first,"last":last},
        "receipts":receipts
    }))
}
