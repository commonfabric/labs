//! Operator-selected civil dates for verified timed patterns.

use crate::{Failure, Result};
use jiff::{Timestamp, tz::TimeZone};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use super::view_clock;

pub(super) fn uses_instant(value: &Value) -> bool {
    match value {
        Value::Object(fields) => {
            fields.get("$").and_then(Value::as_str) == Some("time")
                || fields.values().any(uses_instant)
        }
        Value::Array(items) => items.iter().any(uses_instant),
        _ => false,
    }
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS civil_calendars(
           workload TEXT PRIMARY KEY, timezone TEXT NOT NULL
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
    pub(super) fn load(db: &Connection, workload: &str) -> Result<Self> {
        let name: String = db
            .query_row(
                "SELECT timezone FROM civil_calendars WHERE workload=?1",
                [workload],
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

pub(super) fn configure(tx: &Transaction<'_>, workload: &str, name: &str) -> Result<()> {
    validate_timezone(name)?;
    let previous = Clock::load(tx, workload)?;
    let started = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM row_view_days WHERE workload=?1)",
        [workload],
        |row| row.get::<_, bool>(0),
    )?;
    if started && name != previous.name {
        return Err(Failure::new(409, "The civil calendar is already in use"));
    }
    tx.execute(
        "INSERT INTO civil_calendars VALUES(?1,?2)
         ON CONFLICT(workload) DO UPDATE SET timezone=excluded.timezone",
        params![workload, name],
    )?;
    Ok(())
}

pub(super) fn observe(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    now: i64,
    revision: i64,
) -> Result<(i64, Clock)> {
    let mut clock = Clock::load(tx, workload)?;
    let civil = clock.date_at(now)?;
    let (revision, time) = view_clock::observe(tx, workload, scope, revision, civil)?;
    clock.day_start = time;
    Ok((revision, clock))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn midnight_advances_only_its_partition_and_backward_clock_keeps_its_day() {
        let mut db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE spaces(workload TEXT,scope TEXT,revision INTEGER,PRIMARY KEY(workload,scope));
             INSERT INTO spaces VALUES ('stock','',0),('stock','other',0),('schedule','',0);",
        )
        .unwrap();
        view_clock::install(&db).unwrap();
        install(&db).unwrap();
        let tx = db.transaction().unwrap();
        configure(&tx, "stock", "America/Los_Angeles").unwrap();
        configure(&tx, "schedule", "Asia/Tokyo").unwrap();
        let samples = |workload, scope, now: &str, revision| {
            let now = now.parse::<Timestamp>().unwrap().as_millisecond();
            let (revision, clock) = observe(&tx, workload, scope, now, revision).unwrap();
            (
                revision,
                clock.metadata().unwrap()["date"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
            )
        };

        let just_before = "2026-03-08T07:59:59Z";
        let midnight = "2026-03-08T08:00:00Z";
        let next_midnight = "2026-03-09T07:00:00Z";
        assert_eq!(
            samples("stock", "", just_before, 0),
            (0, "2026-03-07".into())
        );
        assert_eq!(
            samples("stock", "other", just_before, 0),
            (0, "2026-03-07".into())
        );
        assert_eq!(
            samples("schedule", "", just_before, 0),
            (0, "2026-03-08".into())
        );
        assert_eq!(samples("stock", "", midnight, 0), (1, "2026-03-08".into()));
        assert_eq!(
            samples("stock", "", just_before, 1),
            (1, "2026-03-08".into())
        );
        assert_eq!(
            samples("stock", "", next_midnight, 1),
            (2, "2026-03-09".into())
        );
        assert_eq!(
            samples("stock", "other", just_before, 0),
            (0, "2026-03-07".into())
        );
        assert_eq!(
            samples("schedule", "", midnight, 0),
            (0, "2026-03-08".into())
        );
    }
}
