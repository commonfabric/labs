//! Compatibility for the retained undated Lunch Poll migration.

use crate::{Failure, Result};
use rusqlite::{Connection, Transaction, params};
use serde_json::{Value, json};

use super::view_clock::{MILLIS_PER_DAY, host_millis};

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_lunch_configuration(
           singleton INTEGER PRIMARY KEY CHECK(singleton=1), timezone TEXT NOT NULL
         ) STRICT;
         CREATE TABLE IF NOT EXISTS row_lunch_clock(
           singleton INTEGER PRIMARY KEY CHECK(singleton=1), day INTEGER NOT NULL CHECK(day>0)
         ) STRICT;
         CREATE TABLE IF NOT EXISTS row_lunch_carry(
           row_key TEXT PRIMARY KEY, legacy_key TEXT NOT NULL UNIQUE,
           carried_day INTEGER NOT NULL, superseded INTEGER NOT NULL DEFAULT 0
           CHECK(superseded IN (0,1))
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

pub(super) fn adopt(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "INSERT OR IGNORE INTO civil_calendars(workload,timezone)
           SELECT 'lunch_poll',timezone FROM row_lunch_configuration;
         INSERT OR IGNORE INTO row_view_days(workload,scope,day)
           SELECT 'lunch_poll','',day FROM row_lunch_clock
           WHERE EXISTS(SELECT 1 FROM spaces WHERE workload='lunch_poll' AND scope='');",
    )?;
    Ok(())
}

/// Copies the V5 visible ballots into round zero without changing any old vote,
/// receipt, or issuer. The day is a display boundary, never a claimed cast time.
pub(super) fn carry_undated(tx: &Transaction<'_>) -> Result<Value> {
    let revision = tx.query_row(
        "SELECT revision FROM spaces WHERE workload='lunch_poll' AND scope=''",
        [],
        |row| row.get(0),
    )?;
    let (_, clock) =
        super::civil_calendar::observe(tx, "lunch_poll", "", host_millis()?, revision)?;
    let day = clock.day_start / MILLIS_PER_DAY;
    let mut carried = 0;
    let malformed = || Failure::new(409, "Cannot carry a malformed legacy Lunch Poll vote");
    super::row_storage::visit(tx, "lunch_poll", "", Some("votes"), |_, old_key, source| {
        let mut row = source.decode()?;
        let issuer = row
            .get("issuer")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        let option = row
            .get("optionId")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        let color = row
            .get("color")
            .and_then(Value::as_str)
            .ok_or_else(malformed)?;
        let canonical_key = json!([issuer, option]).to_string();
        if issuer.is_empty()
            || !matches!(color, "red" | "yellow" | "green")
            || canonical_key.as_str() != old_key
        {
            return Err(malformed());
        }
        if super::row_storage::seek(tx, "lunch_poll", "", "options", option)?.is_none() {
            return Ok(true);
        }
        let key = json!([issuer, option, day, 0]).to_string();
        if super::row_storage::seek(tx, "lunch_poll", "", "periodVotes", &key)?.is_some() {
            return Err(Failure::new(
                409,
                "A dated mark already occupies a carry key",
            ));
        }
        row.insert("day".into(), json!(day));
        row.insert("round".into(), json!(0));
        super::row_storage::write(tx, "lunch_poll", "", "periodVotes", &key, Some(&row))?;
        tx.execute(
            "INSERT INTO row_lunch_carry(row_key,legacy_key,carried_day) VALUES (?1,?2,?3)",
            params![key, old_key, day],
        )?;
        carried += 1;
        Ok(true)
    })?;
    Ok(json!({"day":day,"marks":carried}))
}

/// A live cast that replaces a carried mark is no longer derived from the
/// legacy value. Keep the provenance record for the original migration copy.
pub(super) fn mark_superseded(tx: &Transaction<'_>, patches: &Value) -> Result<()> {
    let malformed = || Failure::new(500, "Invalid patch from the engine");
    for patch in patches.as_array().ok_or_else(malformed)? {
        if patch["table"] == "periodVotes" {
            let key = patch["key"].as_str().ok_or_else(malformed)?;
            tx.prepare_cached(
                "UPDATE row_lunch_carry SET superseded=1 WHERE row_key=?1 AND superseded=0",
            )?
            .execute([key])?;
        }
    }
    Ok(())
}
