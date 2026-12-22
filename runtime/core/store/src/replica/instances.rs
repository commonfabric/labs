//! Live output windows of native clients sharing one reader's SQLite file.
//! SQLite serializes slot assignment and eviction. The operating system
//! releases the slot lock even if the client exits without closing a view.

use super::*;
use std::{
    ffi::OsStr,
    fs::{File, OpenOptions},
};

pub(super) struct Instance {
    path: PathBuf,
    slot: i64,
    _lock: File,
}

fn open_lock(name: &OsStr) -> Result<File> {
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).write(true);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
    }
    let file = options.open(name)?;
    if !file.metadata()?.is_file() {
        return Err("Expected a lock file".into());
    }
    Ok(file)
}

pub(super) enum Hold {
    Shared,
    Exclusive,
}

/// Waits for a lock that other processes hold only while they open a file.
pub(super) fn lock_file(name: &OsStr, hold: Hold) -> Result<File> {
    let file = open_lock(name)?;
    #[cfg(unix)]
    {
        use rustix::fs::FlockOperation::{LockExclusive, LockShared};
        let operation = match hold {
            Hold::Shared => LockShared,
            Hold::Exclusive => LockExclusive,
        };
        while let Err(error) = rustix::fs::flock(&file, operation) {
            if error != rustix::io::Errno::INTR {
                return Err(error.into());
            }
        }
    }
    #[cfg(not(unix))]
    match hold {
        Hold::Shared => file.lock_shared()?,
        Hold::Exclusive => file.lock()?,
    }
    Ok(file)
}

fn lock(path: &Path, slot: i64) -> Result<Option<File>> {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".instance-{slot}"));
    let file = open_lock(&name)?;
    #[cfg(unix)]
    match rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(Some(file)),
        Err(rustix::io::Errno::WOULDBLOCK) => Ok(None),
        Err(error) => Err(error.into()),
    }
    #[cfg(not(unix))]
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

impl Instance {
    pub(super) fn claim(tx: &Transaction<'_>, path: PathBuf) -> Result<Self> {
        // Never unlink a lock. Two clients must agree on its inode even
        // while another process is exiting or starting up.
        for slot in 0..i64::MAX {
            if let Some(file) = lock(&path, slot)? {
                tx.execute("DELETE FROM instances WHERE slot=?", [slot])?;
                return Ok(Self {
                    path,
                    slot,
                    _lock: file,
                });
            }
        }
        Err("No available replica instance".into())
    }

    pub(super) fn mount(&self, tx: &Transaction<'_>, hold: Id) -> Result<()> {
        tx.execute(
            "INSERT OR IGNORE INTO instances(slot,hold) VALUES(?,?)",
            params![self.slot, hold],
        )?;
        Ok(())
    }

    pub(super) fn reap(&self, tx: &Transaction<'_>) -> Result<()> {
        let slots = tx
            .prepare("SELECT DISTINCT slot FROM instances WHERE slot<>?")?
            .query_map([self.slot], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for slot in slots {
            if let Some(_owner) = lock(&self.path, slot)? {
                tx.execute("DELETE FROM instances WHERE slot=?", [slot])?;
            }
        }
        Ok(())
    }
}

impl Database {
    /// Replace the live windows for this client. Other clients keep their
    /// own claims on the same windows until they close or exit.
    pub fn set_live_outputs(&mut self, holds: &[Id]) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        check_epoch(&tx, &self.epoch)?;
        tx.execute("DELETE FROM instances WHERE slot=?", [self.instance.slot])?;
        for &hold in holds {
            self.instance.mount(&tx, hold)?;
        }
        tx.commit()?;
        Ok(())
    }
}

/// A read-only view of sign-out for a native reader (REPLICA-56). It owns
/// no key. Its connection never waits for our output writer's mutex.
pub struct LoginObserver {
    db: Connection,
    login: Id,
    version: Option<i64>,
}

impl Database {
    pub fn observe_login(&self) -> Result<LoginObserver> {
        let db = Connection::open_with_flags(
            &self.instance.path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch("PRAGMA trusted_schema=OFF")?;
        Ok(LoginObserver {
            db,
            login: self.login,
            version: None,
        })
    }
}

impl LoginObserver {
    /// An epoch can retire while the login remains live. Only compare the
    /// login, including after another process removes and recreates meta.
    pub fn present(&mut self) -> Result<bool> {
        Ok(self.revision()?.is_some())
    }

    /// Compare only tokens from this observer. Every consumer keeps its
    /// own last token so that one read cannot consume another's notice.
    pub fn revision(&mut self) -> Result<Option<i64>> {
        // All writes happen on other connections. Read the counter first
        // so a commit racing the lookup triggers a second check next time.
        let version: i64 = self.db.query_row("PRAGMA data_version", [], |r| r.get(0))?;
        if self.version == Some(version) {
            return Ok(Some(version));
        }
        let present = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM meta WHERE format=1 AND login=?)",
            [self.login],
            |r| r.get::<_, bool>(0),
        )?;
        if present {
            self.version = Some(version);
        }
        Ok(present.then_some(version))
    }
}
