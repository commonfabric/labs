//! Configures SQLite connections and counts work at their shared boundary.

#![forbid(unsafe_code)]

use std::{cell::Cell, path::Path, time::Duration};

use rusqlite::{
    Connection, OpenFlags, Params, Row, StatementStatus, config::DbConfig, types::ValueRef,
};

use super::{Result, probe};

/// Work independently observed on a binding connection since it was opened
/// or its counters were taken.
#[derive(Clone, Copy, Debug, Default)]
pub struct Work {
    /// SQLite result rows crossing the binding, including metadata and blobs.
    pub rows_read: u64,
    /// SQLite pager cache misses, including reads from the WAL.
    pub pages_read: u64,
    /// Successful bytes read through the VFS's `xRead`.
    pub bytes_read: u64,
    /// Physical table changes reported by SQLite, including rolled back work.
    pub rows_written: u64,
    /// Successful bytes passed through the VFS's `xWrite`.
    pub bytes_written: u64,
    /// SQLite file sync requests observed by the binding.
    pub syncs: u64,
    /// Successful full syncs, using `F_FULLFSYNC` on macOS.
    pub full_syncs: u64,
    /// Relation rows entering the decoder.
    pub rows_decoded: u64,
    /// SQLite virtual machine instructions executed by read statements.
    pub read_steps: u64,
    /// Sort operations reported by SQLite for read statements.
    pub read_sorts: u64,
    /// SQLite transactions that committed on this connection.
    pub transactions: u64,
}

pub(crate) struct Database {
    pub(super) db: Connection,
    work: Cell<Work>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct DatabaseIdentity {
    pub(crate) instance_id: [u8; 32],
    pub(crate) generation: u64,
}

impl Database {
    pub(super) fn open(path: &Path, flags: OpenFlags) -> Result<Self> {
        probe::register()?;
        let db = Connection::open_with_flags_and_vfs(path, flags, probe::VFS)?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.pragma_update(None, "synchronous", "FULL")?;
        db.pragma_update(None, "wal_autocheckpoint", 0)?;
        db.pragma_update(None, "mmap_size", 0)?;
        #[cfg(target_os = "macos")]
        {
            db.pragma_update(None, "fullfsync", true)?;
            db.pragma_update(None, "checkpoint_fullfsync", true)?;
        }
        let pages_read = probe::take_page_reads(&db)?;
        Ok(Self {
            db,
            work: Cell::new(Work {
                pages_read,
                ..Work::default()
            }),
        })
    }

    pub(super) fn keep_wal_on_close(&self) -> Result<()> {
        self.db
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        Ok(())
    }

    pub(super) fn take_work(&self) -> Work {
        self.work.take()
    }

    pub(super) fn record_decode(&self) {
        self.update(|work| work.rows_decoded += 1);
    }

    pub(super) fn record_commit(&self) {
        self.update(|work| work.transactions += 1);
    }

    pub(crate) fn run<'a, T>(&'a self, f: impl FnOnce(&'a Connection) -> Result<T>) -> Result<T> {
        let before = probe::io_counts();
        let changes = self.db.total_changes();
        let result = f(&self.db);
        let after = probe::io_counts();
        let [read, written, syncs, full_syncs] =
            std::array::from_fn(|i| after[i].wrapping_sub(before[i]));
        let pages = probe::take_page_reads(&self.db);
        self.update(|work| {
            work.pages_read += pages.as_ref().copied().unwrap_or(0);
            work.rows_written += self.db.total_changes() - changes;
            work.bytes_read += read;
            work.bytes_written += written;
            work.syncs += syncs;
            work.full_syncs += full_syncs;
        });
        let value = result?;
        pages?;
        Ok(value)
    }

    pub(crate) fn execute(&self, sql: &str, params: impl Params) -> Result<usize> {
        self.run(|db| Ok(db.prepare_cached(sql)?.execute(params)?))
    }

    pub(crate) fn batch(&self, sql: &str) -> Result<()> {
        self.run(|db| Ok(db.execute_batch(sql)?))
    }

    /// Returns the persisted database identity and its current restore generation.
    pub(crate) fn identity(&self) -> Result<DatabaseIdentity> {
        self.run(|db| {
            Ok(db.query_row(
                "SELECT v, COALESCE((SELECT v FROM meta WHERE k = 'generation'), 0)
                 FROM meta WHERE k = 'store_instance_id'",
                [],
                |row| {
                    let generation = match row.get_ref(1)? {
                        ValueRef::Blob(_) => u64::from_le_bytes(row.get(1)?),
                        _ => row.get(1)?,
                    };
                    Ok(DatabaseIdentity {
                        instance_id: row.get(0)?,
                        generation,
                    })
                },
            )?)
        })
    }

    pub(crate) fn query<T>(
        &self,
        sql: &str,
        params: impl Params,
        mut read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        let mut values = Vec::new();
        self.scan(sql, params, |row| {
            values.push(read(row)?);
            Ok(true)
        })?;
        Ok(values)
    }

    /// Visits a statement's rows until the visitor returns false.
    pub(crate) fn scan(
        &self,
        sql: &str,
        params: impl Params,
        mut visit: impl FnMut(&Row<'_>) -> Result<bool>,
    ) -> Result<()> {
        self.run(|db| {
            let mut statement = db.prepare_cached(sql)?;
            statement.reset_status(StatementStatus::VmStep);
            statement.reset_status(StatementStatus::Sort);
            let result = (|| {
                let mut rows = statement.query(params)?;
                while let Some(row) = rows.next()? {
                    self.update(|work| work.rows_read += 1);
                    if !visit(row)? {
                        break;
                    }
                }
                Ok(())
            })();
            self.update(|work| {
                work.read_steps += statement.get_status(StatementStatus::VmStep) as u32 as u64;
                work.read_sorts += statement.get_status(StatementStatus::Sort) as u32 as u64;
            });
            result
        })
    }

    fn update(&self, update: impl FnOnce(&mut Work)) {
        let mut work = self.work.get();
        update(&mut work);
        self.work.set(work);
    }
}
