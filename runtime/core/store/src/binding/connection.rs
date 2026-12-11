//! Configures SQLite connections and counts work at their shared boundary.

#![forbid(unsafe_code)]

use std::{cell::Cell, path::Path, time::Duration};

use rusqlite::{Connection, OpenFlags, Params, Row, StatementStatus};

use super::{Error, Result, probe};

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
    /// Calls to the platform VFS's `xSync`.
    pub syncs: u64,
    /// VFS sync calls issued with SQLite’s full synchronization flag.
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

impl Database {
    pub(super) fn open(path: &Path, flags: OpenFlags) -> Result<Self> {
        probe::register()?;
        let db = Connection::open_with_flags_and_vfs(path, flags, probe::VFS)?;
        probe::install_collation(&db)?;
        db.busy_timeout(Duration::from_secs(2))?;
        db.pragma_update(None, "synchronous", "FULL")?;
        db.pragma_update(None, "wal_autocheckpoint", 0)?;
        db.pragma_update(None, "mmap_size", 0)?;
        // The index collation resolves ties through the calling connection.
        db.pragma_update(None, "threads", 0)?;
        #[cfg(target_os = "macos")]
        {
            db.pragma_update(None, "fullfsync", true)?;
            db.pragma_update(None, "checkpoint_fullfsync", true)?;
        }
        probe::take_page_reads(&db)?;
        Ok(Self {
            db,
            work: Cell::default(),
        })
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

    pub(super) fn run<'a, T>(&'a self, f: impl FnOnce(&'a Connection) -> Result<T>) -> Result<T> {
        let before = probe::io_counts();
        let changes = self.db.total_changes();
        let result = f(&self.db);
        let after = probe::io_counts();
        let [
            read,
            written,
            syncs,
            full_syncs,
            comparison_rows,
            comparison_steps,
        ] = std::array::from_fn(|i| after[i].wrapping_sub(before[i]));
        let pages = probe::take_page_reads(&self.db);
        self.update(|work| {
            work.pages_read += pages.as_ref().copied().unwrap_or(0);
            work.rows_written += self.db.total_changes() - changes;
            work.bytes_read += read;
            work.bytes_written += written;
            work.syncs += syncs;
            work.full_syncs += full_syncs;
            work.rows_read += comparison_rows;
            work.read_steps += comparison_steps;
        });
        if probe::take_comparison_error() {
            return Err(Error::Format(
                "An indexed large value could not be compared",
            ));
        }
        result.and_then(|value| pages.map(|_| value).map_err(Error::from))
    }

    pub(super) fn execute(&self, sql: &str, params: impl Params) -> Result<usize> {
        self.run(|db| Ok(db.prepare_cached(sql)?.execute(params)?))
    }

    pub(super) fn batch(&self, sql: &str) -> Result<()> {
        self.run(|db| Ok(db.execute_batch(sql)?))
    }

    pub(super) fn query<T>(
        &self,
        sql: &str,
        params: impl Params,
        mut read: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
    ) -> Result<Vec<T>> {
        self.run(|db| {
            let mut statement = db.prepare_cached(sql)?;
            statement.reset_status(StatementStatus::VmStep);
            statement.reset_status(StatementStatus::Sort);
            let result = (|| {
                let mut rows = statement.query(params)?;
                let mut values = Vec::new();
                while let Some(row) = rows.next()? {
                    self.update(|work| work.rows_read += 1);
                    values.push(read(row)?);
                }
                Ok(values)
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
