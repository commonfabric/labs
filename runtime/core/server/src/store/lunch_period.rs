//! Durable calendar for the verified Lunch Poll plan.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::{Failure, Result};
use jiff::{Timestamp, tz::TimeZone};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use super::Program;

pub(crate) const MILLIS_PER_DAY: i64 = 86_400_000;

pub(crate) fn host_millis() -> Result<i64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(Failure::internal)?
        .as_millis()
        .try_into()
        .map_err(Failure::internal)
}

pub(super) fn supported(program: &Program) -> bool {
    program.digest == super::upgrade::LUNCH_V6
}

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

pub(super) struct Clock {
    name: String,
    zone: TimeZone,
    pub(super) day_start: i64,
}

impl Clock {
    pub(super) fn load(db: &Connection) -> Result<Self> {
        let name: String = db
            .query_row(
                "SELECT timezone FROM row_lunch_configuration WHERE singleton=1",
                [],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_else(|| "UTC".to_owned());
        let zone = TimeZone::get(&name).map_err(Failure::internal)?;
        Ok(Self {
            name,
            zone,
            day_start: 0,
        })
    }

    pub(super) fn name(&self) -> &str {
        &self.name
    }

    pub(super) fn date_at(&self, millis: i64) -> Result<i64> {
        // UTC is an encoding of the civil date only. It is not the instant at
        // which midnight occurs in the configured timezone.
        let day = Timestamp::from_millisecond(millis)
            .map_err(Failure::internal)?
            .to_zoned(self.zone.clone())
            .date();
        Ok(day
            .at(0, 0, 0, 0)
            .to_zoned(TimeZone::UTC)
            .map_err(Failure::internal)?
            .timestamp()
            .as_millisecond())
    }

    pub(super) fn admission_day(&self, millis: i64) -> Result<i64> {
        Ok(self.date_at(millis)?.max(self.day_start))
    }

    pub(super) fn metadata(&self) -> Result<Value> {
        let day = Timestamp::from_millisecond(self.day_start)
            .map_err(Failure::internal)?
            .to_zoned(TimeZone::UTC)
            .date();
        Ok(json!({"date":day.to_string(),"timezone":self.name}))
    }
}

pub(crate) fn validate_timezone(name: &str) -> Result<()> {
    TimeZone::get(name)
        .map(|_| ())
        .map_err(|_| Failure::new(422, "Use a known IANA timezone"))
}

pub(super) fn configure(tx: &Transaction<'_>, name: &str) -> Result<()> {
    validate_timezone(name)?;
    let previous = Clock::load(tx)?;
    let started = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM row_lunch_clock WHERE singleton=1)",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if started && name != previous.name {
        return Err(Failure::new(
            409,
            "The Lunch Poll calendar is already in use",
        ));
    }
    tx.execute(
        "INSERT INTO row_lunch_configuration VALUES(1,?1)
         ON CONFLICT(singleton) DO UPDATE SET timezone=excluded.timezone",
        [name],
    )?;
    Ok(())
}
// The stored day keeps reads monotone if wall time is corrected backwards.
// Advancing it changes projection inputs and therefore the board revision.
pub(super) fn observe(tx: &Transaction<'_>, clock_ms: i64, revision: i64) -> Result<(i64, Clock)> {
    let mut clock = Clock::load(tx)?;
    let day = clock.date_at(clock_ms)? / MILLIS_PER_DAY;
    if day <= 0 {
        return Err(Failure::new(503, "The poll clock is unavailable"));
    }
    let saved = tx
        .query_row(
            "SELECT day FROM row_lunch_clock WHERE singleton=1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()?;
    let (revision, day) = match saved {
        Some(previous) if day > previous => {
            tx.execute("UPDATE row_lunch_clock SET day=?1 WHERE singleton=1", [day])?;
            let next = tx.query_row(
                "UPDATE spaces SET revision=revision+1 WHERE workload='lunch_poll' AND scope='' RETURNING revision",
                [],
                |r| r.get(0),
            )?;
            (next, day)
        }
        Some(previous) => (revision, previous),
        None => {
            tx.execute("INSERT INTO row_lunch_clock VALUES (1,?1)", [day])?;
            (revision, day)
        }
    };
    clock.day_start = day * MILLIS_PER_DAY;
    Ok((revision, clock))
}

/// Copies the V5 visible ballots into round zero without changing any old vote,
/// receipt, or issuer. The day is a display boundary, never a claimed cast time.
pub(super) fn carry_undated(tx: &Transaction<'_>) -> Result<Value> {
    let revision = tx.query_row(
        "SELECT revision FROM spaces WHERE workload='lunch_poll' AND scope=''",
        [],
        |row| row.get(0),
    )?;
    let (_, clock) = observe(tx, host_millis()?, revision)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_poll_calendars_cross_midnight_and_dst_at_their_own_instants() {
        let make_poll = |zone| {
            let mut db = Connection::open_in_memory().unwrap();
            install(&db).unwrap();
            db.execute_batch(
                "CREATE TABLE spaces(workload TEXT, scope TEXT, revision INTEGER);
                 INSERT INTO spaces VALUES ('lunch_poll','',0);",
            )
            .unwrap();
            {
                let tx = db.transaction().unwrap();
                configure(&tx, zone).unwrap();
                tx.commit().unwrap();
            }
            db
        };
        let millis = |instant: &str| instant.parse::<Timestamp>().unwrap().as_millisecond();
        let read_at = |db: &mut Connection, instant| {
            let tx = db.transaction().unwrap();
            let (revision, clock) = observe(&tx, millis(instant), 0).unwrap();
            tx.commit().unwrap();
            (revision, clock.metadata().unwrap())
        };
        let mut pacific = make_poll("America/Los_Angeles");
        let mut tokyo = make_poll("Asia/Tokyo");
        assert_eq!(
            read_at(&mut pacific, "2026-03-08T07:59:59Z").1["date"],
            "2026-03-07"
        );
        assert_eq!(
            read_at(&mut tokyo, "2026-03-08T07:59:59Z").1["date"],
            "2026-03-08"
        );
        assert_eq!(read_at(&mut pacific, "2026-03-08T08:00:00Z").0, 1);
        assert_eq!(
            read_at(&mut pacific, "2026-03-08T10:00:00Z").1["date"],
            "2026-03-08"
        );
        assert_eq!(
            read_at(&mut pacific, "2026-03-09T06:59:59Z").1["date"],
            "2026-03-08"
        );
        assert_eq!(
            read_at(&mut pacific, "2026-03-09T07:00:00Z").1["date"],
            "2026-03-09"
        );
        assert_eq!(
            read_at(&mut tokyo, "2026-03-09T15:00:00Z").1["date"],
            "2026-03-10"
        );

        // The repeated local hour on the fall boundary is one voting date.
        assert_eq!(
            read_at(&mut pacific, "2026-11-01T08:30:00Z").1["date"],
            "2026-11-01"
        );
        assert_eq!(
            read_at(&mut pacific, "2026-11-01T09:30:00Z").1["date"],
            "2026-11-01"
        );
        assert_eq!(
            read_at(&mut pacific, "2026-11-02T07:59:59Z").1["date"],
            "2026-11-01"
        );
        assert_eq!(
            read_at(&mut pacific, "2026-11-02T08:00:00Z").1["date"],
            "2026-11-02"
        );
    }

    #[test]
    fn midnight_bumps_revision_once_and_a_backwards_clock_cannot_reopen_old_days() {
        let mut db = Connection::open_in_memory().unwrap();
        install(&db).unwrap();
        db.execute_batch(
            "CREATE TABLE spaces(workload TEXT, scope TEXT, revision INTEGER);
             INSERT INTO spaces VALUES ('lunch_poll','',7);",
        )
        .unwrap();
        let tx = db.transaction().unwrap();
        let observe =
            |tx, now, rev| super::observe(tx, now, rev).map(|(rev, clock)| (rev, clock.day_start));
        let start = 20_000 * MILLIS_PER_DAY;
        assert_eq!(
            observe(&tx, start + MILLIS_PER_DAY - 1, 7).unwrap(),
            (7, start)
        );
        assert_eq!(
            observe(&tx, start + MILLIS_PER_DAY, 7).unwrap(),
            (8, start + MILLIS_PER_DAY)
        );
        assert_eq!(
            observe(&tx, start + MILLIS_PER_DAY + 1, 8).unwrap(),
            (8, start + MILLIS_PER_DAY)
        );
        assert_eq!(observe(&tx, start, 8).unwrap(), (8, start + MILLIS_PER_DAY));
        tx.commit().unwrap();
    }
}
