//! Conditional reversal of one retained check in the public Checklist fixture.

use rusqlite::{OptionalExtension, Transaction, params};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{Program, Result};

use super::{lifecycle, row_storage};

const LOOKBACK_BATCHES: u32 = 257;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Request {
    pub(crate) id: uuid::Uuid,
    pub(crate) original_event_id: uuid::Uuid,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    id: String,
    done: bool,
}

pub(super) enum Outcome {
    Restore(Map<String, Value>),
    Changed,
    Unavailable,
}

pub(super) fn allowed(tx: &Transaction<'_>, program: &Program, workload: &str) -> Result<bool> {
    Ok(workload == "checklist"
        && program.digest == lifecycle::PLAN
        && !program.private_space
        && program.compiled.all_rows_visible()
        && !program.compiled.has_scheduled_effects()
        && lifecycle::unlabeled_checklist(tx)?)
}

pub(super) fn prepare(tx: &Transaction<'_>, actor: &str, undo: &Request) -> Result<Outcome> {
    let receipt: Option<(String, [u8; 8])> = tx
        .query_row(
            "SELECT request,ingress FROM receipts
             WHERE workload='checklist' AND scope='' AND actor=? AND action='check'
             AND event_id=? AND status=200 AND length(ingress)=8",
            params![actor, undo.original_event_id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((request, ingress)) = receipt else {
        return Ok(Outcome::Unavailable);
    };
    let ("check", check): (&str, Check) = serde_json::from_str(&request)? else {
        return Ok(Outcome::Unavailable);
    };
    let original = u64::from_be_bytes(ingress).to_string();
    let mut logs = tx.prepare_cached(
        "SELECT batch.events,batch.prior_rows,plan.digest FROM event_batches batch
         LEFT JOIN crr_batch_plan plan USING(sequence)
         WHERE batch.workload='checklist' AND batch.scope=''
         ORDER BY batch.sequence DESC LIMIT ?",
    )?;
    let mut records = logs.query([LOOKBACK_BATCHES])?;
    let mut touched_later = false;
    while let Some(row) = records.next()? {
        let events: Vec<String> = serde_json::from_str(&row.get::<_, String>(0)?)?;
        let prior: Value = serde_json::from_str(&row.get::<_, String>(1)?)?;
        let previous = prior["items"].get(&check.id);
        if events.contains(&original) {
            if events.len() != 1
                || row.get::<_, Option<String>>(2)?.as_deref() != Some(lifecycle::PLAN)
            {
                return Ok(Outcome::Unavailable);
            }
            let Some(before) = previous.and_then(|row| row["done"].as_bool()) else {
                return Ok(Outcome::Unavailable);
            };
            let current = row_storage::seek(tx, "checklist", "", "items", &check.id)?;
            if touched_later
                || current
                    .as_ref()
                    .and_then(|row| row.get("done"))
                    .and_then(Value::as_bool)
                    != Some(check.done)
            {
                return Ok(Outcome::Changed);
            }
            return Ok(Outcome::Restore(Map::from_iter([
                ("id".into(), Value::String(check.id)),
                ("done".into(), Value::Bool(before)),
            ])));
        }
        touched_later |= previous.is_some();
    }
    Ok(Outcome::Unavailable)
}

pub(super) fn install(db: &rusqlite::Connection) -> Result<()> {
    db.execute_batch(
        "CREATE INDEX IF NOT EXISTS crr_checklist_batch_history ON event_batches(sequence)
         WHERE workload='checklist' AND scope='';
         CREATE TABLE IF NOT EXISTS crr_checklist_undo_receipts(
             actor TEXT NOT NULL, event_id TEXT NOT NULL, request TEXT NOT NULL,
             status INTEGER NOT NULL, response TEXT NOT NULL, ingress BLOB NOT NULL CHECK(length(ingress)=8),
             PRIMARY KEY(actor,event_id)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}
