//! Replaces a file that cannot be read (REPLICA-45). The rows in it can be
//! delivered again. A person's unsettled calls exist nowhere else, so each
//! one that still opens moves to the new file.

use super::*;
use instances::{Hold, lock_file};
use rusqlite::{ErrorCode, config::DbConfig};

/// The file opens as a database, and this build cannot read what it holds.
#[derive(Debug)]
pub(super) struct Unreadable(pub(super) &'static str);

impl std::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for Unreadable {}

/// Tells a file that will never open from one that is busy, locked by the
/// device, or on a disk that is full or failing.
fn unreadable(error: &(dyn std::error::Error + Send + Sync + 'static)) -> bool {
    if error.is::<Unreadable>() {
        return true;
    }
    match error.downcast_ref::<rusqlite::Error>() {
        Some(rusqlite::Error::SqliteFailure(failure, _)) => matches!(
            failure.code,
            ErrorCode::DatabaseCorrupt
                | ErrorCode::NotADatabase
                | ErrorCode::ConstraintViolation
                | ErrorCode::TypeMismatch
                // An absent table or column.
                | ErrorCode::Unknown
        ),
        Some(
            rusqlite::Error::FromSqlConversionFailure(..)
            | rusqlite::Error::IntegralValueOutOfRange(..)
            | rusqlite::Error::InvalidColumnType(..)
            | rusqlite::Error::SqlInputError { .. },
        ) => true,
        _ => false,
    }
}

struct Finished {
    event: Id,
    expires: u64,
    failure: bool,
    record: Vec<u8>,
}

/// What remains of a login after its file is replaced. The records stay
/// sealed under the same login.
pub(super) struct Kept {
    login: Id,
    calls: Vec<(Id, u64, bool, Vec<u8>)>,
    finished: Vec<Finished>,
}

fn salvage(db: &Connection, owner: Id, key: &LessSafeKey) -> (Option<Kept>, bool) {
    let login = (|| -> Result<Id> {
        let (login, epoch, mut proof): (Id, Id, Vec<u8>) =
            db.query_row("SELECT login,epoch,proof FROM meta", [], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })?;
        open(key, &[owner, login, epoch].concat(), &mut proof)?;
        Ok(login)
    })();
    let Ok(login) = login else {
        return (None, false);
    };
    let mut kept = Kept {
        login,
        calls: vec![],
        finished: vec![],
    };
    // Read every row that comes before a damaged page.
    let calls = (|| -> Result<bool> {
        let mut statement =
            db.prepare("SELECT event,created,uncertain,record FROM calls ORDER BY ordinal")?;
        let mut rows = statement.query([])?;
        let mut complete = true;
        while let Some(row) = rows.next()? {
            let (event, created, uncertain) = (row.get(0)?, row.get(1)?, row.get(2)?);
            let record: Vec<u8> = row.get(3)?;
            let context = calls::binding(login, event, created, uncertain);
            if open(key, &context, &mut record.clone()).is_ok() {
                kept.calls.push((event, created, uncertain, record));
            } else {
                complete = false;
            }
        }
        Ok(complete)
    })();
    let finished = (|| -> Result<bool> {
        let mut statement =
            db.prepare("SELECT event,expires,failure,record FROM finished ORDER BY rowid")?;
        let mut rows = statement.query([])?;
        let mut complete = true;
        while let Some(row) = rows.next()? {
            let item = Finished {
                event: row.get(0)?,
                expires: row.get(1)?,
                failure: row.get(2)?,
                record: row.get(3)?,
            };
            // A dismissed report keeps only its identifier.
            let context = calls::summary_binding(login, item.event, item.expires);
            if item.record.is_empty() || open(key, &context, &mut item.record.clone()).is_ok() {
                kept.finished.push(item);
            } else {
                complete = false;
            }
        }
        Ok(complete)
    })();
    let complete = calls.unwrap_or(false) && finished.unwrap_or(false);
    (Some(kept), complete)
}

/// Empties a damaged file in place. Another process with the file open sees
/// its records disappear, as it would after a sign-out.
fn reset(db: &Connection) -> Result<()> {
    // SQLite keeps the write-ahead log only if it tried to read the schema.
    let _ = db.query_row("SELECT count(*) FROM sqlite_schema", [], |_| Ok(()));
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_RESET_DATABASE, true)?;
    let result = db.execute_batch("VACUUM");
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_RESET_DATABASE, false)?;
    Ok(result?)
}

impl Kept {
    pub(super) fn login(&self) -> Id {
        self.login
    }

    /// A damaged index can yield a row twice.
    pub(super) fn store(self, tx: &Transaction<'_>) -> Result<()> {
        for (event, created, uncertain, record) in self.calls {
            tx.execute(
                "INSERT OR IGNORE INTO calls(event,created,uncertain,record) VALUES(?,?,?,?)",
                params![event, created, uncertain, record],
            )?;
        }
        for item in self.finished {
            tx.execute(
                "INSERT OR IGNORE INTO finished VALUES(?,?,?,?)",
                params![item.event, item.expires, item.failure, item.record],
            )?;
        }
        Ok(())
    }
}

impl Database {
    /// Opens the file, or replaces one that is damaged or has a format this
    /// build does not read. `notice` joins the failures that the person reads
    /// unless every call was kept. A file that another key wrote stays as it
    /// is, and the call returns an error.
    pub fn open_or_replace(
        path: &Path,
        owner: Id,
        key: Id,
        budget: u64,
        notice: &[u8],
    ) -> Result<Self> {
        let mut name = path.as_os_str().to_owned();
        name.push(".replace");
        let guard = lock_file(&name, Hold::Shared)?;
        let error = match Self::open(path, owner, key, budget) {
            Err(error) if unreadable(&*error) => error,
            result => return result,
        };
        drop(guard);
        let _guard = lock_file(&name, Hold::Exclusive)?;
        // Another process may have replaced the file while this one waited.
        match Self::open(path, owner, key, budget) {
            Err(error) if unreadable(&*error) => (),
            result => return result,
        }
        drop(error);
        let sealer = aead(key)?;
        let kept = {
            let db = connect(&resolve(path)?)?;
            db.execute_batch("PRAGMA trusted_schema=OFF")?;
            let (kept, complete) = salvage(&db, owner, &sealer);
            reset(&db)?;
            (kept, (!complete).then_some(notice))
        };
        Self::create(path, owner, key, budget, kept)
    }
}

#[cfg(all(test, unix))]
#[path = "recovery_tests.rs"]
mod tests;
