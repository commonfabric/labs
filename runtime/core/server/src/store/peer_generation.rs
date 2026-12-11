//! Records verified peer generation floors in the consumer's SQLite writer.

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::{Failure, Result};

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_peer_generations (
          source TEXT NOT NULL, resource TEXT NOT NULL, generation INTEGER NOT NULL CHECK(generation>0),
          PRIMARY KEY(source,resource)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS row_peer_event_basis (
          workload TEXT NOT NULL, actor TEXT NOT NULL, action TEXT NOT NULL, event_id TEXT NOT NULL,
          source TEXT NOT NULL, resource TEXT NOT NULL, generation INTEGER NOT NULL, position INTEGER NOT NULL,
          PRIMARY KEY(workload,actor,action,event_id)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn observe(
    tx: &Transaction<'_>,
    source: &str,
    resource: &str,
    generation: i64,
) -> Result<()> {
    if generation <= 0 {
        return Err(Failure::new(503, "Invalid source generation"));
    }
    let current: Option<i64> = tx
        .query_row(
            "SELECT generation FROM row_peer_generations WHERE source=? AND resource=?",
            [source, resource],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(prior) = current {
        if prior > generation {
            return Err(Failure::new(503, "Source generation is stale"));
        }
        if prior == generation {
            return Ok(());
        }
    }
    tx.execute(
        "INSERT INTO row_peer_generations VALUES(?,?,?)
         ON CONFLICT(source,resource) DO UPDATE SET generation=excluded.generation",
        params![source, resource, generation],
    )?;
    Ok(())
}

pub(super) fn record(
    tx: &Transaction<'_>,
    fence: &crate::peers::live_mirror::Confirmed,
    event: &crate::Event,
    actor: &str,
) -> Result<()> {
    if !fence.fresh() {
        return Err(Failure::new(409, "Freshness confirmation expired"));
    }
    observe(tx, &fence.source, &fence.resource, fence.generation)?;
    tx.execute(
        "INSERT INTO row_peer_event_basis VALUES(?,?,?,?,?,?,?,?)",
        params![
            event.workload,
            actor,
            event.action,
            event.id.to_string(),
            fence.source,
            fence.resource,
            fence.generation,
            fence.position
        ],
    )?;
    Ok(())
}

pub(super) fn verify_replay(
    tx: &Transaction<'_>,
    fence: &crate::peers::live_mirror::Confirmed,
    event: &crate::Event,
    actor: &str,
) -> Result<()> {
    let same: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM row_peer_event_basis WHERE workload=? AND actor=? AND action=? AND event_id=?
            AND source=? AND resource=? AND generation=? AND position=?)",
        params![event.workload, actor, event.action, event.id.to_string(),
            fence.source, fence.resource, fence.generation, fence.position],
        |row| row.get(0),
    )?;
    if !same {
        return Err(Failure::new(
            409,
            "Event ID was already used with a different fence",
        ));
    }
    observe(tx, &fence.source, &fence.resource, fence.generation)
}
