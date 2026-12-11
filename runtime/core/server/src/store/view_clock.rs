//! Trusted UTC dates for authored views; a changed date advances the partition.

use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::{Failure, Result};

pub(super) const MILLIS_PER_DAY: i64 = 86_400_000;
const MAX_CLOCK: i64 = (1_i64 << 53) - 1;

fn utc_day(millis: i64) -> Result<i64> {
    if !(0..=MAX_CLOCK).contains(&millis) {
        return Err(Failure::new(503, "The host clock is out of range"));
    }
    Ok(millis / MILLIS_PER_DAY)
}

pub(super) fn host_millis() -> Result<i64> {
    let millis: i64 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(Failure::internal)?
        .as_millis()
        .try_into()
        .map_err(Failure::internal)?;
    utc_day(millis)?;
    Ok(millis)
}

pub(super) fn install(db: &Connection) -> Result<()> {
    let max_day = MAX_CLOCK / MILLIS_PER_DAY;
    db.execute_batch(&format!(
        "CREATE TABLE IF NOT EXISTS row_view_days(
            workload TEXT NOT NULL, scope TEXT NOT NULL,
            day INTEGER NOT NULL CHECK(day>=0 AND day<={max_day}),
            PRIMARY KEY(workload,scope),
            FOREIGN KEY(workload,scope) REFERENCES spaces(workload,scope)
         ) STRICT, WITHOUT ROWID;",
    ))?;
    Ok(())
}

fn saved(db: &Connection, workload: &str, scope: &str) -> Result<Option<i64>> {
    Ok(db
        .prepare_cached("SELECT day FROM row_view_days WHERE workload=? AND scope=?")?
        .query_row(params![workload, scope], |row| row.get(0))
        .optional()?)
}

pub(super) fn day_start(db: &Connection, workload: &str, scope: &str, now: i64) -> Result<i64> {
    let day = utc_day(now)?;
    Ok(day.max(saved(db, workload, scope)?.unwrap_or(day)) * MILLIS_PER_DAY)
}

pub(super) fn observe(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    revision: i64,
    now: i64,
) -> Result<(i64, i64)> {
    let day = utc_day(now)?;
    match saved(tx, workload, scope)? {
        Some(previous) if previous >= day => Ok((revision, previous * MILLIS_PER_DAY)),
        Some(_) => {
            tx.execute(
                "UPDATE row_view_days SET day=?3 WHERE workload=?1 AND scope=?2",
                params![workload, scope, day],
            )?;
            let next = tx.query_row(
                "UPDATE spaces SET revision=revision+1 WHERE workload=? AND scope=? RETURNING revision",
                params![workload, scope], |row| row.get(0),
            )?;
            Ok((next, day * MILLIS_PER_DAY))
        }
        None => {
            tx.execute(
                "INSERT INTO row_view_days VALUES(?,?,?)",
                params![workload, scope, day],
            )?;
            Ok((revision, day * MILLIS_PER_DAY))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        session_role::{Role, Session},
        store::{Change, Program, Store, batch_tests::TempDirectory},
    };
    use serde_json::json;

    #[test]
    fn a_read_only_day_change_advances_the_revision_and_replaces_the_prepared_view() {
        let path = TempDirectory::new();
        let name = "clock-check";
        let plan = Program::load(
            json!({"tables":{},"events":{},"view":{"day":{"$":"utcDay"}}}),
            false,
            false,
        )
        .unwrap();
        let mut store =
            Store::open(&path.0.join("clock.sqlite"), [(name.into(), plan)].into()).unwrap();
        let reader = Session {
            id: "first".into(),
            role: Role::Writer,
        };
        let revision: i64 = store.read_as(name, &reader, None).unwrap().reply["revision"]
            .as_i64()
            .unwrap();
        let later = host_millis().unwrap() / MILLIS_PER_DAY + 2;
        let scope = Change {
            workload: name.into(),
            scope: String::new(),
        };

        // Take a clock-only transition over an otherwise unchanged SQLite partition.
        let tx = store.db.transaction().unwrap();
        let (next, stamp) = observe(&tx, name, "", revision, later * MILLIS_PER_DAY).unwrap();
        assert_eq!((next, stamp), (revision + 1, later * MILLIS_PER_DAY));
        assert_eq!(observe(&tx, name, "", next, 0).unwrap(), (next, stamp));
        tx.commit().unwrap();

        let sample = store
            .clock_days(vec![
                scope,
                Change {
                    workload: "absent".into(),
                    scope: String::new(),
                },
            ])
            .unwrap();
        assert_eq!(sample.len(), 1);
        assert_eq!(sample[0].1, stamp);
        let changed = store.read_as(name, &reader, None).unwrap().reply;
        assert_eq!(changed["revision"], next);
        assert_eq!(changed["view"]["day"], later);
        store.reopen().unwrap();
        assert_eq!(store.read_as(name, &reader, None).unwrap().reply, changed);
    }
}
