//! Transactional materialization of verified row-local flatMap views.

use commonfabric_core_engine::KeptFlatMap;
use rusqlite::{Connection, Transaction, params};
use serde_json::{Value, json};

use super::Program;
use crate::{Failure, Result};

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_kept_flat_map(
           workload TEXT NOT NULL, scope TEXT NOT NULL, output TEXT NOT NULL,
           owner_key TEXT NOT NULL, ordinal INTEGER NOT NULL, issuer TEXT NOT NULL,
           body TEXT NOT NULL, PRIMARY KEY(workload,scope,output,owner_key,ordinal)
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS row_kept_by_issuer
           ON row_kept_flat_map(workload,scope,output,issuer,owner_key,ordinal);
         CREATE TABLE IF NOT EXISTS row_kept_revisions(
           workload TEXT NOT NULL, scope TEXT NOT NULL, issuer TEXT NOT NULL,
           revision INTEGER NOT NULL, PRIMARY KEY(workload,scope,issuer)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn apply(
    tx: &Transaction<'_>,
    program: &Program,
    workload: &str,
    scope: &str,
    patches: &Value,
) -> Result<()> {
    let Some(spec) = program.compiled.kept_flat_map() else {
        return Ok(());
    };
    let mut clear = tx.prepare_cached(
        "DELETE FROM row_kept_flat_map WHERE workload=?1 AND scope=?2 AND output=?3 AND owner_key=?4",
    )?;
    let mut put =
        tx.prepare_cached("INSERT INTO row_kept_flat_map VALUES(?1,?2,?3,?4,?5,?6,?7)")?;
    for patch in patches
        .as_array()
        .into_iter()
        .flatten()
        .filter(|patch| patch["table"] == spec.relation)
    {
        let key = patch["key"]
            .as_str()
            .ok_or_else(|| Failure::internal("Invalid kept source key"))?;
        clear.execute(params![workload, scope, spec.output, key])?;
        if let Some(source) = patch["row"].as_object() {
            let issuer = if spec.issuer_scoped {
                source
                    .get("issuer")
                    .and_then(Value::as_str)
                    .ok_or_else(|| Failure::internal("Kept source row has no issuer"))?
            } else {
                ""
            };
            let emissions = program
                .compiled
                .kept_flat_map_row(key, source)
                .map_err(Failure::internal)?;
            for (order, element) in emissions.iter().enumerate() {
                put.execute(params![
                    workload,
                    scope,
                    spec.output,
                    key,
                    order as i64,
                    issuer,
                    element.to_string()
                ])?;
            }
        }
    }
    Ok(())
}

pub(super) fn advance(
    tx: &Transaction<'_>,
    program: &Program,
    workload: &str,
    scope: &str,
    actor: &str,
    patches: &Value,
) -> Result<()> {
    let Some(map) = program.compiled.kept_flat_map() else {
        return Ok(());
    };
    if patches
        .as_array()
        .into_iter()
        .flatten()
        .any(|patch| patch["table"] == map.relation)
    {
        let audience = if map.issuer_scoped { actor } else { "" };
        tx.execute(
            "INSERT INTO row_kept_revisions VALUES(?1,?2,?3,1)
             ON CONFLICT(workload,scope,issuer) DO UPDATE SET revision=revision+1",
            params![workload, scope, audience],
        )?;
    }
    Ok(())
}

pub(super) fn revision(
    tx: &Transaction<'_>,
    map: &KeptFlatMap<'_>,
    workload: &str,
    scope: &str,
    actor: &str,
) -> Result<i64> {
    let audience = if map.issuer_scoped { actor } else { "" };
    Ok(tx.query_row(
        "SELECT coalesce((SELECT revision FROM row_kept_revisions
          WHERE workload=?1 AND scope=?2 AND issuer=?3),0)",
        params![workload, scope, audience],
        |row| row.get(0),
    )?)
}

pub(super) fn read(
    tx: &Transaction<'_>,
    map: &KeptFlatMap<'_>,
    workload: &str,
    scope: &str,
    actor: &str,
) -> Result<Value> {
    let mut select = tx.prepare_cached(if map.issuer_scoped {
        "SELECT body FROM row_kept_flat_map INDEXED BY row_kept_by_issuer
          WHERE workload=?1 AND scope=?2 AND output=?3 AND issuer=?5 ORDER BY owner_key,ordinal LIMIT ?4"
    } else {
        "SELECT body FROM row_kept_flat_map WHERE workload=?1 AND scope=?2 AND output=?3
          ORDER BY owner_key,ordinal LIMIT ?4"
    })?;
    let base = params![workload, scope, map.output, map.limit as i64, actor];
    let count = select.parameter_count();
    let mut rows = select.query(&base[..count])?;
    let mut output = Vec::<Value>::new();
    while let Some(row) = rows.next()? {
        output.push(serde_json::from_str(
            row.get_ref(0)?.as_str().map_err(Failure::internal)?,
        )?);
    }
    Ok(json!({map.output:output}))
}
