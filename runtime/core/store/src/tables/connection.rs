//! One SQLite connection to the tables, and the work that its statements do.

#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};

use rusqlite::{Params, Row, Statement, StatementStatus};

use super::{Result, aggregate::Changes, unwanted};
use crate::schema::Schema;

/// Work independently observed on a connection since it was opened
/// or its counters were taken.
#[derive(Clone, Copy, Debug, Default)]
pub struct Work {
    /// SQLite result rows crossing the binding, including metadata and blobs.
    pub rows_read: u64,
    /// SQLite pager cache misses, including reads from the WAL.
    pub pages_read: u64,
    /// Successful bytes read through the VFS or by WAL validation.
    pub bytes_read: u64,
    /// The portion of `bytes_read` read by the open-time WAL validator.
    pub wal_validation_bytes: u64,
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
    /// The subset decoded while loading a relation into the sequenced image.
    pub hydration_rows: u64,
    /// SQLite virtual machine instructions executed by read statements.
    pub read_steps: u64,
    /// Sort operations reported by SQLite for read statements.
    pub read_sorts: u64,
    /// Combined orders built after a class walk reached its budget.
    pub combined_builds: u64,
    /// SQLite transactions that committed on this connection.
    pub transactions: u64,
}

impl std::ops::AddAssign for Work {
    fn add_assign(&mut self, other: Self) {
        self.rows_read += other.rows_read;
        self.pages_read += other.pages_read;
        self.bytes_read += other.bytes_read;
        self.wal_validation_bytes += other.wal_validation_bytes;
        self.combined_builds += other.combined_builds;
        self.transactions += other.transactions;
        self.rows_decoded += other.rows_decoded;
        self.hydration_rows += other.hydration_rows;
        self.rows_written += other.rows_written;
        self.bytes_written += other.bytes_written;
        self.syncs += other.syncs;
        self.full_syncs += other.full_syncs;
        self.read_steps += other.read_steps;
        self.read_sorts += other.read_sorts;
    }
}

/// How a connection learns what its file system did. The browser's tables have no
/// file, and nothing to ask.
#[derive(Clone, Copy)]
pub(crate) struct Probe {
    /// The bytes read and written and the syncs, of which some are full ones, on
    /// this thread so far.
    pub(crate) io: fn() -> [u64; 4],
    /// The pages that the connection read since the last question.
    pub(crate) pages: fn(&rusqlite::Connection) -> rusqlite::Result<u64>,
}

pub(crate) struct Connection {
    pub(crate) db: rusqlite::Connection,
    /// The groups that the open transaction changed, if somebody asks.
    pub(crate) changed_groups: RefCell<Changes>,
    /// Whether the tables lack some of the indexes that their schemas name.
    pub(crate) partial_projections: bool,
    /// Whether the statements belong to reads that can end early.
    pub(crate) can_end: Cell<bool>,
    probe: Option<Probe>,
    work: Cell<Work>,
}

impl Connection {
    pub(crate) fn new(db: rusqlite::Connection, probe: Option<Probe>, work: Work) -> Self {
        Self {
            db,
            changed_groups: Default::default(),
            partial_projections: false,
            can_end: Cell::new(false),
            probe,
            work: Cell::new(work),
        }
    }

    /// Opens tables that end with the connection.
    pub(crate) fn in_memory() -> Result<Self> {
        let db = rusqlite::Connection::open_in_memory()?;
        db.set_prepared_statement_cache_capacity(64);
        let mut db = Self::new(db, None, Work::default());
        // Such tables are small, and to make an index takes longer than it saves.
        db.partial_projections = true;
        Ok(db)
    }

    pub(crate) fn take_work(&self) -> Work {
        self.work.take()
    }

    pub(crate) fn add_work(&self, other: Work) {
        self.update(|work| *work += other);
    }

    /// Keeps request counters separate from wake work, including on unwind.
    pub(crate) fn request_work<T>(&self, request: impl FnOnce() -> Result<T>) -> Result<(T, Work)> {
        struct Restore<'a>(&'a Cell<Work>, Work);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let _restore = Restore(&self.work, self.work.take());
        Ok((request()?, self.take_work()))
    }

    pub(crate) fn record_decode(&self) {
        self.update(|work| work.rows_decoded += 1);
    }

    pub(crate) fn record_build(&self) {
        let mut work = self.work.get();
        work.combined_builds += 1;
        self.work.set(work);
    }

    pub(crate) fn run<'a, T>(
        &'a self,
        f: impl FnOnce(&'a rusqlite::Connection) -> Result<T>,
    ) -> Result<T> {
        let io = || self.probe.map_or([0; 4], |probe| (probe.io)());
        let before = io();
        let changes = self.db.total_changes();
        let result = f(&self.db);
        let after = io();
        let [read, written, syncs, full_syncs] =
            std::array::from_fn(|i| after[i].wrapping_sub(before[i]));
        let pages = self.probe.map_or(Ok(0), |probe| (probe.pages)(&self.db));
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

    /// Runs a single-row insert and returns the row ID assigned by SQLite.
    pub(crate) fn insert(&self, sql: &str, params: impl Params) -> Result<i64> {
        self.run(|db| Ok(db.prepare_cached(sql)?.insert(params)?))
    }

    pub(crate) fn batch(&self, sql: &str) -> Result<()> {
        self.run(|db| Ok(db.execute_batch(sql)?))
    }

    /// Creates an empty table with its indexes.
    pub(crate) fn create(&self, schema: &Schema, table: &str) -> Result<()> {
        self.batch(&schema.create_table(table))?;
        let mut indexes = schema.create_indexes(table).into_iter();
        indexes.try_for_each(|index| self.batch(&index))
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
        visit: impl FnMut(&Row<'_>) -> Result<bool>,
    ) -> Result<()> {
        self.run(|db| {
            let mut statement = db.prepare_cached(sql)?;
            self.visit_rows(&mut statement, params, visit)
        })
    }

    pub(crate) fn visit_rows(
        &self,
        statement: &mut Statement<'_>,
        params: impl Params,
        mut visit: impl FnMut(&Row<'_>) -> Result<bool>,
    ) -> Result<()> {
        if self.can_end.get() {
            unwanted::check()?;
        }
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
    }

    pub(crate) fn update(&self, update: impl FnOnce(&mut Work)) {
        let mut work = self.work.get();
        update(&mut work);
        self.work.set(work);
    }
}
