//! Configures SQLite connections and counts work at their shared boundary.

#![forbid(unsafe_code)]

use std::{
    cell::Cell,
    ops::{Deref, DerefMut},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use rusqlite::{
    OpenFlags, Params, Row,
    config::DbConfig,
    hooks::{AuthAction, AuthContext, Authorization},
    types::ValueRef,
};

use super::{Result, probe};
use crate::tables::{Connection, Probe, Work, unwanted};

/// How many steps of a statement's program run between two questions whether its
/// read has to end. They take well under a millisecond, and the question costs
/// far less than they do.
const STEPS: std::ffi::c_int = 1_000;

/// How long a statement waits for a lock of another connection.
pub(super) const BUSY_TIMEOUT: Duration = Duration::from_secs(30);

/// A connection to the file of a space, with what the store remembers of it.
pub(crate) struct Database {
    tables: Connection,
    reader_version: Cell<Option<(i64, u64)>>,
    pub(super) writer_data: std::cell::RefCell<Option<Arc<i64>>>,
    pub(crate) positions: std::cell::RefCell<Option<crate::image::Positions>>,
    pub(crate) instances: std::cell::RefCell<crate::instances::StoredInstances>,
    pub(super) writer_position: Cell<Option<super::WriterPosition>>,
    pub(super) saved_lock: std::cell::RefCell<Option<super::source::SavedLock>>,
    pub(super) declarations: std::cell::RefCell<Option<super::DeclarationCache>>,
    pub(crate) labels: std::cell::RefCell<crate::labels::LabelCache>,
    pub(super) memory: bool,
    // File-backed images can outlive the scan connection that installed them.
    pub(crate) blob_work: Arc<std::sync::Mutex<Work>>,
    authorizing_read: Arc<AtomicBool>,
}

impl Deref for Database {
    type Target = Connection;

    fn deref(&self) -> &Connection {
        &self.tables
    }
}

impl DerefMut for Database {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.tables
    }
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
        let mut db = rusqlite::Connection::open_with_flags_and_vfs(path, flags, probe::VFS)?;
        // A bulk transition alternates row, history, blob and FTS statements.
        // Keep their prepared forms together for the next row.
        db.set_prepared_statement_cache_capacity(64);
        db.busy_timeout(BUSY_TIMEOUT)?;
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
        }))?;
        let probe = Probe {
            io: probe::io_counts,
            pages: probe::take_page_reads,
        };
        let opening = Work {
            pages_read,
            bytes_read,
            ..Work::default()
        };
        Ok(Self {
            tables: Connection::new(db, Some(probe), opening),
            reader_version: Default::default(),
            writer_data: Default::default(),
            positions: Default::default(),
            instances: Default::default(),
            writer_position: Default::default(),
            saved_lock: Default::default(),
            declarations: Default::default(),
            labels: Default::default(),
            memory: flags.contains(OpenFlags::SQLITE_OPEN_MEMORY),
            blob_work: Default::default(),
            authorizing_read,
        })
    }

    /// Whether the statement that is being prepared belongs to a [`ReadOnlyDb`].
    pub(super) fn authorizing_read(&self) -> Arc<AtomicBool> {
        self.authorizing_read.clone()
    }

    /// The same allocation identifies the connection and its last observed
    /// external commit. A lease can change connections without changing gates.
    pub(super) fn writer_mark(&self) -> Result<Arc<i64>> {
        let mut mark = self.writer_data.borrow_mut();
        if let Some(data) = mark.as_ref() {
            return Ok(data.clone());
        }
        let data = if self.memory {
            0
        } else {
            self.query("PRAGMA data_version", [], |r| r.get(0))?[0]
        };
        Ok(mark.insert(Arc::new(data)).clone())
    }

    /// Pins the read mark, returning a row only for an external change.
    /// The caller checks writes by this connection separately. Resolve the
    /// pragma outside the durable schema, which can shadow its name.
    pub(super) fn unchanged_since(&self, data: i64) -> Result<bool> {
        let sql = "SELECT 1 FROM temp.pragma_data_version() WHERE data_version IS NOT ?";
        Ok(self.query(sql, [data], |_| Ok(()))?.is_empty())
    }

    pub(super) fn start_snapshot(&self, data: i64, epoch: u64) {
        self.reader_version.set(Some((data, epoch)));
        self.positions.take();
        self.instances.take();
    }

    /// The data version and even writer epoch of a file reader.
    pub(crate) fn snapshot_version(&self) -> Option<(i64, u64)> {
        self.reader_version
            .get()
            .filter(|&(_, epoch)| !self.memory && epoch.is_multiple_of(2))
    }

    pub(crate) fn reader_snapshot(&self) -> bool {
        self.reader_version.get().is_some()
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

    /// Makes the statements ask whether the read of their thread has to end,
    /// before they start and while they run.
    pub(super) fn let_reads_end(&mut self) -> Result<()> {
        self.can_end.set(true);
        let ask = Some(unwanted::is_unwanted);
        Ok(self.db.progress_handler(STEPS, ask)?)
    }

    pub(super) fn keep_wal_on_close(&self) -> Result<()> {
        self.db
            .set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE, true)?;
        Ok(())
    }

    pub(super) fn take_with_blobs(&self) -> Work {
        let mut work = self.take_work();
        work += std::mem::take(&mut *self.blob_work.lock().expect("Blob work"));
        work
    }

    pub(super) fn record_wal_validation(&self, bytes: u64) {
        self.update(|work| {
            work.bytes_read += bytes;
            work.wal_validation_bytes += bytes;
        });
    }

    pub(crate) fn read_only(&self) -> ReadOnlyDb<'_> {
        ReadOnlyDb(self)
    }

    pub(super) fn record_commit(&self) {
        self.update(|work| work.transactions += 1);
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
