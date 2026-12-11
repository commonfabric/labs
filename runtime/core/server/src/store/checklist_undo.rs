//! Conditional reversal of one retained check in the public Checklist fixture.

use rusqlite::{OptionalExtension, Transaction, params};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{Failure, Program, Result};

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

pub(super) fn record(
    tx: &Transaction<'_>,
    ingress: u64,
    patches: &Value,
    direct_check: bool,
) -> Result<()> {
    let invalid = || Failure::new(500, "Invalid Checklist event patch");
    match patches.as_array().map(Vec::as_slice) {
        Some([]) => Ok(()),
        Some([patch]) if patch["table"] == "items" => {
            let key = patch["key"].as_str().ok_or_else(invalid)?;
            let after = patch["row"]["done"].as_bool().ok_or_else(invalid)?;
            let before = row_storage::seek(tx, "checklist", "", "items", key)?
                .map(|row| row["done"].as_bool().ok_or_else(invalid))
                .transpose()?;
            tx.execute(
                "INSERT INTO crr_checklist_event_changes VALUES(?,?,?,?,?)",
                params![ingress.to_be_bytes(), key, before, after, direct_check],
            )?;
            Ok(())
        }
        _ => Err(invalid()),
    }
}

struct EventChange {
    key: String,
    before: Option<bool>,
    after: bool,
    direct_check: bool,
}

fn event_change(tx: &Transaction<'_>, ingress: &[u8; 8]) -> Result<Option<EventChange>> {
    Ok(tx
        .query_row(
            "SELECT row_key,before_done,after_done,direct_check FROM crr_checklist_event_changes
         WHERE ingress=?",
            [ingress],
            |row| {
                Ok(EventChange {
                    key: row.get(0)?,
                    before: row.get(1)?,
                    after: row.get(2)?,
                    direct_check: row.get(3)?,
                })
            },
        )
        .optional()?)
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
        if let Some(index) = events.iter().position(|event| event == &original) {
            if row.get::<_, Option<String>>(2)?.as_deref() != Some(lifecycle::PLAN) {
                return Ok(Outcome::Unavailable);
            }
            let before = match event_change(tx, &ingress)? {
                Some(EventChange {
                    key,
                    before: Some(before),
                    after,
                    direct_check: true,
                }) if key == check.id && after == check.done => {
                    for later in &events[index + 1..] {
                        let Ok(later) = later.parse::<u64>() else {
                            return Ok(Outcome::Unavailable);
                        };
                        touched_later |= event_change(tx, &later.to_be_bytes())?
                            .is_some_and(|change| change.key == check.id);
                    }
                    before
                }
                // Before per-event evidence, only an unambiguous singleton
                // could be reconstructed from the batch's prior-row image.
                None if events.len() == 1 => {
                    let Some(before) = previous.and_then(|row| row["done"].as_bool()) else {
                        return Ok(Outcome::Unavailable);
                    };
                    before
                }
                _ => return Ok(Outcome::Unavailable),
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
         CREATE TABLE IF NOT EXISTS crr_checklist_event_changes(
             ingress BLOB PRIMARY KEY CHECK(length(ingress)=8),
             row_key TEXT NOT NULL, before_done INTEGER CHECK(before_done IN (0,1)),
             after_done INTEGER NOT NULL CHECK(after_done IN (0,1)),
             direct_check INTEGER NOT NULL CHECK(direct_check IN (0,1))
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_checklist_undo_receipts(
             actor TEXT NOT NULL, event_id TEXT NOT NULL, request TEXT NOT NULL,
             status INTEGER NOT NULL, response TEXT NOT NULL, ingress BLOB NOT NULL CHECK(length(ingress)=8),
             PRIMARY KEY(actor,event_id)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::store::{Store, batch_tests::TempDirectory};

    #[test]
    fn same_batch_aba_skips_earlier_check_and_restores_latest_prior_value() {
        let folder = TempDirectory::new();
        let mut store = Store::open(&folder.0.join("undo.db"), Default::default()).unwrap();
        let tx = store.db.transaction().unwrap();
        tx.execute(
            "INSERT INTO spaces VALUES('checklist','',?,0)",
            [lifecycle::PLAN],
        )
        .unwrap();
        let update = |done: bool| {
            let row = Map::from_iter([
                ("done".into(), json!(done)),
                ("title".into(), json!("Item")),
            ]);
            row_storage::write(&tx, "checklist", "", "items", "key", Some(&row)).unwrap();
        };
        update(false);
        let mut inputs = Vec::new();
        for (position, actor, done) in [
            (1u64, "first", true),
            (2, "second", false),
            (3, "second", true),
        ] {
            let event = uuid::Uuid::from_u128(position.into());
            record(
                &tx,
                position,
                &json!([{"table":"items","key":"key","row":{"title":"Item","done":done}}]),
                true,
            )
            .unwrap();
            update(done);
            tx.execute(
                "INSERT INTO receipts(workload,scope,actor,action,event_id,request,status,response,ingress)
                 VALUES('checklist','',?,'check',?,?,200,'{}',?)",
                params![actor, event.to_string(), json!(["check", {"id":"key","done":done}]).to_string(), position.to_be_bytes()],
            ).unwrap();
            inputs.push(Request {
                id: uuid::Uuid::new_v4(),
                original_event_id: event,
            });
        }
        tx.execute(
            "INSERT INTO event_batches(sequence,workload,scope,events,prior_rows)
             VALUES(1,'checklist','','[\"1\",\"2\",\"3\"]',?)",
            [json!({"items":{"key":{"title":"Item","done":false}}}).to_string()],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO crr_batch_plan(sequence,digest) VALUES(1,?)",
            [lifecycle::PLAN],
        )
        .unwrap();
        assert!(matches!(
            prepare(&tx, "first", &inputs[0]).unwrap(),
            Outcome::Changed
        ));
        assert!(matches!(
            prepare(&tx, "first", &inputs[2]).unwrap(),
            Outcome::Unavailable
        ));
        let Outcome::Restore(args) = prepare(&tx, "second", &inputs[2]).unwrap() else {
            panic!("latest check should use its own before value");
        };
        assert_eq!(args["done"], false);
        tx.execute("DELETE FROM crr_checklist_event_changes", [])
            .unwrap();
        assert!(matches!(
            prepare(&tx, "first", &inputs[0]).unwrap(),
            Outcome::Unavailable
        ));
        tx.execute(
            "UPDATE event_batches SET events=? WHERE sequence=1",
            [r#"["1"]"#],
        )
        .unwrap();
        assert!(matches!(
            prepare(&tx, "first", &inputs[0]).unwrap(),
            Outcome::Restore(_)
        ));
    }
}
