//! Configures SQLite connections and counts work at their shared boundary.

#![forbid(unsafe_code)]

use std::{
    cell::Cell,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use rusqlite::{
    Connection, OpenFlags, Params, Row, Statement, StatementStatus,
    config::DbConfig,
    hooks::{AuthAction, AuthContext, Authorization},
    types::ValueRef,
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

pub(crate) struct Database {
    pub(super) declarations: std::cell::RefCell<Option<super::DeclarationCache>>,
    pub(crate) grants: std::cell::RefCell<Option<crate::labels::GrantCache>>,
    pub(super) changed_groups: std::cell::RefCell<super::aggregate::Changes>,
    pub(super) db: Connection,
    pub(super) memory: bool,
    work: Cell<Work>,
    // File-backed images can outlive the scan connection that installed them.
    pub(crate) blob_work: Arc<std::sync::Mutex<Work>>,
    authorizing_read: Arc<AtomicBool>,
}

/// Query access to the store connection, with writes denied by SQLite.
pub(crate) struct ReadOnlyDb<'a>(&'a Database);

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct DatabaseIdentity {
    pub(crate) instance_id: [u8; 32],
    pub(crate) generation: u64,
}

impl Database {
    pub(super) fn memory(path: &Path) -> Result<Self> {
        let db = Self::open(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_MEMORY
                | OpenFlags::SQLITE_OPEN_URI,
        )?;
        db.batch("PRAGMA temp_store = MEMORY; PRAGMA journal_mode = MEMORY;")?;
        Ok(db)
    }

    pub(super) fn open(path: &Path, flags: OpenFlags) -> Result<Self> {
        let db = Self::connect(path, flags)?;
        db.configure()?;
        Ok(db)
    }

    /// SQLite keeps its WAL index in memory when it is the first opener of
    /// a read-only shared-memory file. A missing index needs normal recovery.
    pub(super) fn open_lease(path: &Path) -> Result<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY;
        #[cfg(unix)]
        if crate::park::lock::sidecar(path, "-shm").try_exists()?
            || !crate::park::lock::sidecar(path, "-wal").try_exists()?
        {
            use std::os::unix::ffi::{OsStrExt, OsStringExt};
            let mut uri = b"file:".to_vec();
            for &byte in path.as_os_str().as_bytes() {
                match byte {
                    b'%' => uri.extend_from_slice(b"%25"),
                    b'?' => uri.extend_from_slice(b"%3F"),
                    b'#' => uri.extend_from_slice(b"%23"),
                    _ => uri.push(byte),
                }
            }
            // With no WAL, the space lock makes the main file immutable.
            if crate::park::lock::sidecar(path, "-wal").try_exists()? {
                uri.extend_from_slice(b"?readonly_shm=1");
            } else {
                uri.extend_from_slice(b"?immutable=1");
            }
            return Self::open(
                Path::new(&std::ffi::OsString::from_vec(uri)),
                flags | OpenFlags::SQLITE_OPEN_URI,
            );
        }
        Self::open(path, flags)
    }

    pub(crate) fn connect(path: &Path, flags: OpenFlags) -> Result<Self> {
        probe::register()?;
        let before = probe::io_counts()[0];
        let db = Connection::open_with_flags_and_vfs(path, flags, probe::VFS)?;
        // A bulk transition alternates row, history, blob and FTS statements.
        // Keep their prepared forms together for the next row.
        db.set_prepared_statement_cache_capacity(64);
        db.busy_timeout(Duration::from_secs(30))?;
        let pages_read = probe::take_page_reads(&db)?;
        let bytes_read = probe::io_counts()[0].wrapping_sub(before);
        let authorizing_read = Arc::new(AtomicBool::new(false));
        let read_only = authorizing_read.clone();
        db.authorizer(Some(move |context: AuthContext<'_>| {
            if read_only.load(Ordering::Relaxed) {
                match context.action {
                    AuthAction::Read { .. } | AuthAction::Select | AuthAction::Recursive => {}
                    AuthAction::Function { function_name }
                        if !function_name.eq_ignore_ascii_case("load_extension") => {}
                    _ => return Authorization::Deny,
                }
            }
            Authorization::Allow
        }));
        Ok(Self {
            changed_groups: Default::default(),
            declarations: Default::default(),
            grants: Default::default(),
            db,
            memory: flags.contains(OpenFlags::SQLITE_OPEN_MEMORY),
            blob_work: Default::default(),
            work: Cell::new(Work {
                pages_read,
                bytes_read,
                ..Work::default()
            }),
            authorizing_read,
        })
    }

    pub(super) fn configure(&self) -> Result<()> {
        self.run(|db| {
            db.pragma_update(None, "foreign_keys", true)?;
            db.pragma_update(None, "synchronous", "FULL")?;
            db.pragma_update(None, "secure_delete", true)?;
            db.pragma_update(None, "wal_autocheckpoint", 0)?;
            db.pragma_update(None, "mmap_size", 0)?;
            #[cfg(target_os = "macos")]
            {
                db.pragma_update(None, "fullfsync", true)?;
                db.pragma_update(None, "checkpoint_fullfsync", true)?;
            }
            Ok(())
        })
    }

    pub(super) fn keep_wal_on_close(&self) -> Result<()> {
        self.db
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        Ok(())
    }

    pub(crate) fn take_work(&self) -> Work {
        self.work.take()
    }

    pub(super) fn take_with_blobs(&self) -> Work {
        let mut work = self.take_work();
        work += std::mem::take(&mut *self.blob_work.lock().expect("Blob work"));
        work
    }

    pub(super) fn add_work(&self, other: Work) {
        self.update(|work| *work += other);
    }

    pub(super) fn record_wal_validation(&self, bytes: u64) {
        self.update(|work| {
            work.bytes_read += bytes;
            work.wal_validation_bytes += bytes;
        });
    }

    /// Keeps request counters separate from wake work, including on unwind.
    pub(super) fn request_work<T>(&self, request: impl FnOnce() -> Result<T>) -> Result<(T, Work)> {
        struct Restore<'a>(&'a Cell<Work>, Work);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.set(self.1);
            }
        }
        let _restore = Restore(&self.work, self.work.take());
        Ok((request()?, self.take_work()))
    }

    pub(super) fn include_work(&self, other: Work) {
        self.update(|work| *work += other);
    }

    pub(crate) fn read_only(&self) -> ReadOnlyDb<'_> {
        ReadOnlyDb(self)
    }

    pub(super) fn record_decode(&self) {
        self.update(|work| work.rows_decoded += 1);
    }

    pub(super) fn record_build(&self) {
        let mut work = self.work.get();
        work.combined_builds += 1;
        self.work.set(work);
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
        visit: impl FnMut(&Row<'_>) -> Result<bool>,
    ) -> Result<()> {
        self.run(|db| {
            let mut statement = db.prepare_cached(sql)?;
            self.visit_rows(&mut statement, params, visit)
        })
    }

    pub(super) fn visit_rows(
        &self,
        statement: &mut Statement<'_>,
        params: impl Params,
        mut visit: impl FnMut(&Row<'_>) -> Result<bool>,
    ) -> Result<()> {
        statement.reset_status(StatementStatus::VmStep);
        statement.reset_status(StatementStatus::Sort);
        let mut seen = 0;
        let result = (|| {
            let mut rows = statement.query(params)?;
            while let Some(row) = rows.next()? {
                seen += 1;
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
        let steps = statement.get_status(StatementStatus::VmStep);
        if (seen >= 50 || steps >= 1000) && TRACE_ROWS.load(std::sync::atomic::Ordering::SeqCst) {
            let sql = statement.expanded_sql().unwrap_or_default();
            let sql = sql.split_whitespace().collect::<Vec<_>>().join(" ");
            let sql: String = sql.chars().take(400).collect();
            trace(&format!("{seen} rows, {steps} steps: {sql}"));
        }
        result
    }

    fn update(&self, update: impl FnOnce(&mut Work)) {
        let mut work = self.work.get();
        update(&mut work);
        self.work.set(work);
    }
}

impl ReadOnlyDb<'_> {
    pub(crate) fn identity(&self) -> Result<DatabaseIdentity> {
        self.0.identity()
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

    pub(crate) fn scan(
        &self,
        sql: &str,
        params: impl Params,
        visit: impl FnMut(&Row<'_>) -> Result<bool>,
    ) -> Result<()> {
        struct Restore<'a>(&'a AtomicBool, bool);
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.0.store(self.1, Ordering::Relaxed);
            }
        }

        let flag = &self.0.authorizing_read;
        let _restore = Restore(flag, flag.swap(true, Ordering::Relaxed));
        self.0.run(|db| {
            // Prepare under the authorizer even if the writer cached this SQL.
            let mut statement = db.prepare(sql)?;
            self.0.visit_rows(&mut statement, params, visit)
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::binding::{Error, Store};

    #[test]
    fn store_queries_cannot_execute_writes_or_change_connection_settings() {
        let directory = tempfile::tempdir().unwrap();
        let mut store = Store::open(directory.path().join("space.sqlite")).unwrap();
        let insert = "INSERT INTO meta VALUES ('test', x'01') RETURNING k";
        for sql in [
            insert,
            "PRAGMA writable_schema = ON",
            "BEGIN",
            "ATTACH ':memory:' AS other",
        ] {
            assert!(
                matches!(
                    store.db().query(sql, [], |_| Ok(())),
                Err(Error::Sqlite(rusqlite::Error::SqliteFailure(error, _)))
                        if error.code == rusqlite::ErrorCode::AuthorizationForStatementDenied
                ),
                "{sql}"
            );
        }
        let select = "SELECT k FROM meta WHERE k = 'test'";
        assert!(
            store
                .db()
                .query(select, [], |row| row.get::<_, String>(0))
                .unwrap()
                .is_empty()
        );
        store
            .write(|writer| {
                writer.write_op(|db| {
                    db.query(insert, [], |row| row.get::<_, String>(0))
                        .map(drop)
                })
            })
            .unwrap();
        assert_eq!(
            store
                .db()
                .query(select, [], |row| row.get::<_, String>(0))
                .unwrap(),
            ["test"]
        );
    }
}

/// Trial only: whether a read of many rows prints where it comes from.
pub static TRACE_ROWS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Trial only: prints what does much work, when, and where it comes from.
pub fn trace(what: &str) {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let at = START.get_or_init(std::time::Instant::now).elapsed();
    if !TRACE_ROWS.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let trace = std::backtrace::Backtrace::force_capture().to_string();
    let names: Vec<_> = trace
        .lines()
        .filter(|line| line.contains("commonfabric") && !line.trim_start().starts_with("at "))
        .skip(1)
        .take(22)
        .map(|line| line.trim().to_owned())
        .collect();
    eprintln!(
        "TRACE {:.1} ms, {what}\n    {}",
        at.as_secs_f64() * 1000.0,
        names.join("\n    ")
    );
}
