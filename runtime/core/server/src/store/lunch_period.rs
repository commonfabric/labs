//! Compatibility for the retained undated Lunch Poll migration.

use crate::Result;
use rusqlite::{Connection, Transaction};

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
         ) STRICT, WITHOUT ROWID;
         CREATE TRIGGER IF NOT EXISTS mirror_lunch_carry_insert AFTER INSERT ON crr_period_carries
         WHEN NEW.workload='lunch_poll' AND NEW.scope='' AND NEW.relation='periodVotes'
              AND NEW.source_relation='votes'
         BEGIN
           INSERT OR IGNORE INTO row_lunch_carry VALUES
             (NEW.row_key,NEW.source_key,NEW.carried_day,NEW.superseded);
         END;
         CREATE TRIGGER IF NOT EXISTS mirror_lunch_carry_update AFTER UPDATE OF superseded ON crr_period_carries
         WHEN NEW.workload='lunch_poll' AND NEW.scope='' AND NEW.relation='periodVotes'
              AND NEW.source_relation='votes'
         BEGIN
           UPDATE row_lunch_carry SET superseded=NEW.superseded WHERE row_key=NEW.row_key;
         END;",
    )?;
    Ok(())
}

pub(super) fn adopt(tx: &Transaction<'_>) -> Result<()> {
    tx.execute_batch(
        "INSERT OR IGNORE INTO civil_calendars(workload,timezone)
           SELECT 'lunch_poll',timezone FROM row_lunch_configuration;
         INSERT OR IGNORE INTO row_view_days(workload,scope,day)
           SELECT 'lunch_poll','',day FROM row_lunch_clock
           WHERE EXISTS(SELECT 1 FROM spaces WHERE workload='lunch_poll' AND scope='');
         INSERT INTO crr_period_carries(workload,scope,relation,row_key,source_relation,source_key,carried_day,superseded)
           SELECT 'lunch_poll','','periodVotes',row_key,'votes',legacy_key,carried_day,superseded
           FROM row_lunch_carry WHERE true
         ON CONFLICT(workload,scope,relation,row_key) DO UPDATE SET
           superseded=max(crr_period_carries.superseded,excluded.superseded)
           WHERE excluded.superseded>crr_period_carries.superseded;",
    )?;
    Ok(())
}
