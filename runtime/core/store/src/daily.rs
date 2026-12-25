//! How many paid requests a space sent today (EFFECT-87).

use rusqlite::params;

use crate::binding::{Result, Store};

/// The length of a day. Days start at midnight UTC.
pub const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// The paid requests of one day.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DailyCalls {
    /// The requests that count for a person.
    pub attended: u32,

    /// The requests of chains that nobody started.
    pub unattended: u32,
}

const TABLE: &str = "CREATE TABLE IF NOT EXISTS daily_calls(
    day INTEGER NOT NULL, unattended INTEGER NOT NULL, calls INTEGER NOT NULL,
    PRIMARY KEY(day, unattended)) WITHOUT ROWID;";

/// Reads the requests of the day that contains `now_ms`.
pub fn daily_calls(store: &Store, now_ms: u64) -> Result<DailyCalls> {
    let db = store.db();
    let mut calls = DailyCalls::default();
    let tables = db.query(
        "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='daily_calls'",
        [],
        |_| Ok(()),
    )?;
    if tables.is_empty() {
        return Ok(calls);
    }
    let rows = db.query(
        "SELECT unattended,calls FROM daily_calls WHERE day=?",
        [now_ms / DAY_MS],
        |row| Ok((row.get::<_, bool>(0)?, row.get::<_, u32>(1)?)),
    )?;
    for (unattended, count) in rows {
        match unattended {
            true => calls.unattended = count,
            false => calls.attended = count,
        }
    }
    Ok(calls)
}

/// Adds to the requests of the day that contains `now_ms` and forgets the days
/// before it.
pub fn count_daily_calls(
    store: &mut Store,
    now_ms: u64,
    unattended: bool,
    calls: u32,
) -> Result<()> {
    let day = now_ms / DAY_MS;
    store.write(|w| {
        w.write_op(|db| {
            db.execute_batch(TABLE)?;
            db.execute("DELETE FROM daily_calls WHERE day<?", [day])?;
            db.execute(
                "INSERT INTO daily_calls VALUES(?1,?2,?3)
                 ON CONFLICT(day,unattended) DO UPDATE
                 SET calls=min(calls+excluded.calls,4294967295)",
                params![day, unattended, calls],
            )?;
            Ok(())
        })
    })
}
