//! Passive maintenance of the main database WAL, independent of the writer.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use rusqlite::{Connection, OpenFlags, config::DbConfig};

use crate::Result;

pub(crate) const CHECK_INTERVAL: Duration = Duration::from_millis(250);
pub(crate) const CHECK_BYTES: u64 = 4 * 1024 * 1024;
const PRESSURE_BYTES: u64 = 8 * 1024 * 1024;
const RETAIN_BYTES: u64 = 2 * 1024 * 1024;
const REUSE_WINDOW: Duration = Duration::from_millis(24);

pub(crate) fn path(database: &Path) -> PathBuf {
    let mut name = database.as_os_str().to_owned();
    name.push("-wal");
    name.into()
}

pub(super) fn configure_writer(db: &Connection) -> Result<()> {
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    db.pragma_update(None, "wal_autocheckpoint", 0)?;
    db.pragma_update(None, "journal_size_limit", RETAIN_BYTES)?;
    Ok(())
}

pub(crate) struct Checkpoint {
    pub(crate) busy: i64,
    pub(crate) frames: i64,
    pub(crate) backfilled: i64,
}

impl Checkpoint {
    pub(crate) fn complete(&self) -> bool {
        self.busy == 0 && self.frames == self.backfilled
    }
}

fn connection(database: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    // Neither opening nor closing this short-lived handle runs a checkpoint.
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
    db.busy_timeout(Duration::from_secs(5))?;
    commonfabric_core_store::search::register(&db)?;
    db.execute_batch(
        "PRAGMA synchronous=FULL; PRAGMA fullfsync=ON; PRAGMA checkpoint_fullfsync=ON;",
    )?;
    Ok(db)
}

fn checkpoint(db: &Connection) -> Result<Checkpoint> {
    Ok(db.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
        Ok(Checkpoint {
            busy: row.get(0)?,
            frames: row.get(1)?,
            backfilled: row.get(2)?,
        })
    })?)
}

pub(crate) fn passive(database: &Path) -> Result<Checkpoint> {
    checkpoint(&connection(database)?)
}

pub(crate) fn backfill_for_reuse(database: &Path) -> Result<()> {
    let db = connection(database)?;
    let end = Instant::now() + REUSE_WINDOW;
    loop {
        checkpoint(&db)?;
        if !above_threshold(database)? || Instant::now() >= end {
            return Ok(());
        }
        // SQLite resets an entirely backfilled log when the next writer can
        // start it without an old read mark. Keep new snapshots out briefly
        // so that writer can reuse the log while the gate is still closed.
        std::thread::sleep(Duration::from_millis(1));
    }
}

pub(crate) fn above_threshold(database: &Path) -> Result<bool> {
    above(database, CHECK_BYTES)
}

pub(super) fn under_pressure(database: &Path) -> Result<bool> {
    above(database, PRESSURE_BYTES)
}

fn above(database: &Path, bytes: u64) -> Result<bool> {
    match fs::metadata(path(database)) {
        Ok(metadata) => Ok(metadata.len() >= bytes),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(crate::Failure::internal(error)),
    }
}
