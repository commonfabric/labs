//! Reserves a host's ingress numbers before evaluation. The restore journal
//! outlives a replacement of the workload database by an earlier backup.

use std::{
    fs::{File, OpenOptions},
    path::Path,
};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use uuid::Uuid;

use crate::{Failure, Result};

const BLOCK_SIZE: u64 = 4096;

pub(super) struct Writer {
    _lock: File,
    journal: Connection,
    id: String,
    epoch: i64,
    next: u64,
    end: u64,
}

fn sidecar(path: &Path, suffix: &str) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

impl Writer {
    pub(super) fn lock(path: &Path) -> Result<File> {
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(sidecar(path, ".writer.lock"))
            .map_err(Failure::internal)?;
        lock.try_lock().map_err(|error| match error {
            std::fs::TryLockError::WouldBlock => {
                Failure::new(409, "Another row server owns this database")
            }
            other => Failure::internal(other),
        })?;
        Ok(lock)
    }

    pub(super) fn open(lock: File, path: &Path, db: &mut Connection) -> Result<Self> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS writer_meta(
                singleton INTEGER PRIMARY KEY CHECK(singleton=1), store_id TEXT NOT NULL,
                epoch INTEGER NOT NULL, reserved BLOB NOT NULL CHECK(length(reserved)=8),
                generation INTEGER NOT NULL DEFAULT 1 CHECK(generation>0)
             )",
        )?;
        let existing: Option<String> = db
            .query_row(
                "SELECT store_id FROM writer_meta WHERE singleton=1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let journal_path = sidecar(path, ".restore.sqlite");
        let flags = if existing.is_some() {
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
        } else {
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_CREATE
        };
        let mut journal = Connection::open_with_flags(journal_path, flags)?;
        journal.execute_batch("PRAGMA synchronous=FULL; PRAGMA fullfsync=ON;")?;
        let setup = journal.transaction_with_behavior(TransactionBehavior::Immediate)?;
        setup.execute_batch(
            "CREATE TABLE IF NOT EXISTS reservations(
                store_id TEXT NOT NULL, bound BLOB NOT NULL CHECK(length(bound)=8),
                PRIMARY KEY(store_id,bound)
            ) WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS lunch_calendars(
                store_id TEXT PRIMARY KEY, timezone TEXT NOT NULL
            ) STRICT, WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS civil_calendars(
                store_id TEXT NOT NULL, workload TEXT NOT NULL, timezone TEXT NOT NULL,
                PRIMARY KEY(store_id,workload)
            ) STRICT, WITHOUT ROWID;
            INSERT OR IGNORE INTO civil_calendars(store_id,workload,timezone)
                SELECT store_id,'lunch_poll',timezone FROM lunch_calendars;
            CREATE TABLE IF NOT EXISTS admitted_times(
                store_id TEXT NOT NULL, event_key TEXT NOT NULL, request TEXT NOT NULL,
                time_millis INTEGER NOT NULL CHECK(time_millis>=0),
                poll_day INTEGER,
                PRIMARY KEY(store_id,event_key)
            ) STRICT, WITHOUT ROWID;
            CREATE TABLE IF NOT EXISTS admitted_random_seeds(
                store_id TEXT NOT NULL, event_key TEXT NOT NULL, request TEXT NOT NULL,
                seed BLOB NOT NULL CHECK(length(seed)=8),
                PRIMARY KEY(store_id,event_key)
            ) STRICT, WITHOUT ROWID;",
        )?;
        let has_poll_day = setup.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('admitted_times') WHERE name='poll_day')",
            [],
            |row| row.get::<_, bool>(0),
        )?;
        if !has_poll_day {
            setup.execute_batch("ALTER TABLE admitted_times ADD COLUMN poll_day INTEGER")?;
        }
        let initialized = existing.is_some();
        let id = existing.unwrap_or_else(|| Uuid::new_v4().to_string());
        // A genesis entry makes a missing or unrelated journal distinguishable
        // from a crash after the first reservation but before its second sync.
        if !initialized {
            setup.execute("INSERT INTO reservations VALUES (?,zeroblob(8))", [&id])?;
        }
        setup.commit()?;
        if !initialized {
            db.execute("INSERT INTO writer_meta(singleton,store_id,epoch,reserved) VALUES (1,?,0,zeroblob(8))", [&id])?;
        }
        let epoch = db.query_row(
            "UPDATE writer_meta SET epoch=epoch+1 WHERE singleton=1 AND epoch<9223372036854775807 RETURNING epoch",
            [], |r| r.get(0)
        )?;
        let mut writer = Self {
            _lock: lock,
            journal,
            id,
            epoch,
            next: 0,
            end: 0,
        };
        commonfabric_core_store::labels::journal::install_schema(&writer.journal)
            .map_err(Failure::internal)?;
        writer.sync_labels(db)?;
        commonfabric_core_store::effects::journal::install_schema(&writer.journal)
            .map_err(Failure::internal)?;
        writer.sync_effects(db, None)?;
        commonfabric_core_store::reviews::journal::reopen(db, &mut writer.journal, &writer.id)
            .map_err(Failure::internal)?;
        writer.reserve(db)?;
        Ok(writer)
    }

    pub(super) fn sync_labels(&mut self, db: &Connection) -> Result<()> {
        commonfabric_core_store::labels::journal::checkpoint(db, &mut self.journal, &self.id)
            .map_err(Failure::internal)
    }

    pub(super) fn sync_effects(&mut self, db: &Connection, request: Option<&str>) -> Result<()> {
        commonfabric_core_store::effects::journal::checkpoint(
            db,
            &mut self.journal,
            &self.id,
            request,
        )
        .map_err(|error| match error {
            commonfabric_core_store::effects::Error::Database(error) => error.into(),
            other => Failure::internal(other),
        })
    }

    fn reserve(&mut self, db: &mut Connection) -> Result<()> {
        let last: [u8; 8] = self.journal.query_row(
            "SELECT bound FROM reservations WHERE store_id=? ORDER BY bound DESC LIMIT 1",
            [&self.id],
            |r| r.get(0),
        )?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let primary: [u8; 8] = tx.query_row(
            "SELECT reserved FROM writer_meta WHERE singleton=1 AND store_id=? AND epoch=?",
            params![self.id, self.epoch],
            |r| r.get(0),
        )?;
        let high = u64::from_be_bytes(primary.max(last));
        // Keep one past the end representable in the allocator.
        let end = high
            .checked_add(BLOCK_SIZE)
            .filter(|n| *n < u64::MAX)
            .ok_or_else(|| Failure::new(500, "Ingress identifiers are exhausted"))?;
        tx.execute(
            "UPDATE writer_meta SET reserved=? WHERE singleton=1",
            [end.to_be_bytes()],
        )?;
        tx.commit()?;
        #[cfg(test)]
        super::crash_tests::point("primary-reservation");
        let log = self.journal.transaction()?;
        if primary > last {
            log.execute(
                "INSERT INTO reservations VALUES (?,?)",
                params![self.id, primary],
            )?;
        }
        log.execute(
            "INSERT INTO reservations VALUES (?,?)",
            params![self.id, end.to_be_bytes()],
        )?;
        log.commit()?;
        #[cfg(test)]
        super::crash_tests::point("journal-reservation");
        self.next = high + 1;
        self.end = end;
        Ok(())
    }

    pub(super) fn prepare(&mut self, db: &mut Connection, count: usize) -> Result<()> {
        if count as u64 > BLOCK_SIZE {
            return Err(Failure::new(500, "Event batch exceeds an ingress block"));
        }
        if count as u64 > self.end + 1 - self.next {
            self.reserve(db)?;
        }
        Ok(())
    }

    pub(super) fn check_epoch(&self, db: &Connection) -> Result<()> {
        let live: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM writer_meta WHERE singleton=1 AND store_id=? AND epoch=?)",
            params![self.id, self.epoch],
            |r| r.get(0),
        )?;
        if !live {
            return Err(Failure::new(503, "The database writer epoch changed"));
        }
        Ok(())
    }

    pub(super) fn calendar_timezones(&self) -> Result<Vec<(String, String)>> {
        let mut query = self
            .journal
            .prepare("SELECT workload,timezone FROM civil_calendars WHERE store_id=?1")?;
        Ok(query
            .query_map([&self.id], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub(super) fn remember_calendar_timezone(&mut self, workload: &str, zone: &str) -> Result<()> {
        let tx = self
            .journal
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        remember_timezone(&tx, &self.id, workload, zone)?;
        tx.commit()?;
        Ok(())
    }

    pub(super) fn admission_random_seed(&mut self, key: &str, fingerprint: &str) -> Result<u64> {
        let tx = self
            .journal
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let previous: Option<(String, [u8; 8])> = tx
            .query_row(
                "SELECT request,seed FROM admitted_random_seeds WHERE store_id=?1 AND event_key=?2",
                params![self.id, key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((prior, seed)) = previous {
            if prior != fingerprint {
                return Err(Failure::new(
                    409,
                    "Event ID was already used with different input",
                ));
            }
            return Ok(u64::from_be_bytes(seed));
        }
        let entropy = Uuid::new_v4();
        let bytes = entropy.as_bytes();
        // The UUID's variant and version bits occupy distinct positions.
        let seed: [u8; 8] = std::array::from_fn(|i| bytes[i] ^ bytes[i + 8]);
        tx.execute(
            "INSERT INTO admitted_random_seeds VALUES (?1,?2,?3,?4)",
            params![self.id, key, fingerprint, seed],
        )?;
        tx.commit()?;
        Ok(u64::from_be_bytes(seed))
    }

    pub(super) fn admission_time(
        &mut self,
        key: &str,
        fingerprint: &str,
        workload: &str,
        calendar: Option<&super::civil_calendar::Clock>,
    ) -> Result<i64> {
        let tx = self
            .journal
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Some(clock) = calendar {
            remember_timezone(&tx, &self.id, workload, clock.name())?;
        }
        let previous: Option<(String, i64, Option<i64>)> = tx
            .query_row(
                "SELECT request,time_millis,poll_day FROM admitted_times WHERE store_id=?1 AND event_key=?2",
                params![self.id, key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()?;
        if let Some((prior, time, day)) = previous {
            if prior != fingerprint {
                return Err(Failure::new(
                    409,
                    "Event ID was already used with different input",
                ));
            }
            let admitted = match (calendar, day) {
                (Some(_), Some(day)) => day,
                (Some(clock), None) => {
                    // Legacy reservations kept the instant. Resolve it once using
                    // its configured calendar, even if the view has advanced since.
                    let day = clock.date_at(time)?;
                    tx.execute(
                        "UPDATE admitted_times SET poll_day=?3 WHERE store_id=?1 AND event_key=?2",
                        params![self.id, key, day],
                    )?;
                    day
                }
                (None, _) => time,
            };
            tx.commit()?;
            return Ok(admitted);
        }
        let now = super::view_clock::host_millis()?;
        let day = calendar.map(|clock| clock.admission_day(now)).transpose()?;
        tx.execute(
            "INSERT INTO admitted_times(store_id,event_key,request,time_millis,poll_day) VALUES (?1,?2,?3,?4,?5)",
            params![self.id, key, fingerprint, now, day],
        )?;
        tx.commit()?;
        Ok(day.unwrap_or(now))
    }

    pub(super) fn take(&mut self) -> u64 {
        debug_assert!(self.next <= self.end);
        let number = self.next;
        self.next += 1;
        number
    }
}

fn remember_timezone(journal: &Connection, id: &str, workload: &str, zone: &str) -> Result<()> {
    let previous: Option<String> = journal
        .query_row(
            "SELECT timezone FROM civil_calendars WHERE store_id=?1 AND workload=?2",
            params![id, workload],
            |row| row.get(0),
        )
        .optional()?;
    match previous {
        Some(previous) if previous != zone => Err(Failure::new(
            409,
            "The recovery journal records a different civil timezone",
        )),
        Some(_) => Ok(()),
        None => {
            journal.execute(
                "INSERT INTO civil_calendars VALUES(?1,?2,?3)",
                params![id, workload, zone],
            )?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{
        Store, batch_tests::TempDirectory, civil_calendar, view_clock::MILLIS_PER_DAY,
    };

    #[test]
    fn replay_of_legacy_reservation_keeps_the_civil_day_and_calendar_on_reopen() {
        let dir = TempDirectory::new();
        let path = dir.0.join("legacy.sqlite");
        let mut store = Store::open(&path, Default::default()).unwrap();
        let tx = store.db.transaction().unwrap();
        civil_calendar::configure(&tx, "lunch_poll", "America/Los_Angeles").unwrap();
        tx.commit().unwrap();
        let mut clock = civil_calendar::Clock::load(&store.db, "lunch_poll").unwrap();
        let midnight_utc = 20_000 * MILLIS_PER_DAY;
        clock.day_start = midnight_utc + MILLIS_PER_DAY;
        let writer = &mut store.writer;
        writer
            .journal
            .execute(
                "INSERT INTO admitted_times VALUES (?1,'vote','original',?2,NULL)",
                params![writer.id, midnight_utc],
            )
            .unwrap();
        assert!(
            writer
                .admission_time("vote", "different", "lunch_poll", Some(&clock))
                .is_err()
        );
        assert!(writer.calendar_timezones().unwrap().is_empty());
        let expected = midnight_utc - MILLIS_PER_DAY;
        assert_eq!(
            writer
                .admission_time("vote", "original", "lunch_poll", Some(&clock))
                .unwrap(),
            expected
        );
        drop(store);
        let mut reopened = Store::open(&path, Default::default()).unwrap();
        assert_eq!(
            reopened.writer.calendar_timezones().unwrap(),
            vec![("lunch_poll".to_owned(), "America/Los_Angeles".to_owned())]
        );
        let saved: i64 = reopened
            .writer
            .journal
            .query_row(
                "SELECT poll_day FROM admitted_times WHERE event_key='vote'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(saved, expected);
        assert!(
            reopened
                .writer
                .remember_calendar_timezone("lunch_poll", "Asia/Tokyo")
                .is_err()
        );
    }
}
