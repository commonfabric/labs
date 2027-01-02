//! Pauses inside SQLite's real WAL and checkpoint I/O in the crash child.

#![allow(unsafe_code)]

use std::{ptr, sync::OnceLock};

use rusqlite::{Connection, ffi};

use crate::park::fault;

/// SQLite has written the page of a commit's last frame and not its header.
pub(crate) const COMMIT_HEADER: &str = "before a commit's WAL header";

static WAL: OnceLock<Methods> = OnceLock::new();
static DATABASE: OnceLock<Methods> = OnceLock::new();

struct Methods {
    original: ffi::sqlite3_io_methods,
    traced: ffi::sqlite3_io_methods,
}

/// Restores the original methods before the binding inspects the WAL guard.
pub(crate) struct Trace(Option<(*mut ffi::sqlite3_file, *const ffi::sqlite3_io_methods)>);

impl Trace {
    pub(crate) fn writer(connection: &Connection) -> Self {
        let points = ["during WAL write", COMMIT_HEADER, "during WAL sync"];
        if points.into_iter().any(fault::selected) {
            return Self::install(
                connection,
                ffi::SQLITE_FCNTL_JOURNAL_POINTER,
                &WAL,
                wal_write,
                Some(wal_sync),
                None,
            );
        }
        Self(None)
    }

    pub(crate) fn checkpoint(connection: &Connection) -> Self {
        if fault::selected("before checkpoint truncation") {
            // Opening a pager snapshot gives the checkpointer a WAL handle.
            connection
                .query_row("PRAGMA page_count", [], |row| row.get::<_, u64>(0))
                .unwrap();
            return Self::install(
                connection,
                ffi::SQLITE_FCNTL_JOURNAL_POINTER,
                &WAL,
                wal_write,
                None,
                Some(wal_truncate),
            );
        }
        if fault::selected("during checkpoint") {
            return Self::install(
                connection,
                ffi::SQLITE_FCNTL_FILE_POINTER,
                &DATABASE,
                db_write,
                None,
                None,
            );
        }
        Self(None)
    }

    fn install(
        connection: &Connection,
        command: i32,
        methods: &'static OnceLock<Methods>,
        write: unsafe extern "C" fn(
            *mut ffi::sqlite3_file,
            *const std::ffi::c_void,
            i32,
            i64,
        ) -> i32,
        sync: Option<unsafe extern "C" fn(*mut ffi::sqlite3_file, i32) -> i32>,
        truncate: Option<unsafe extern "C" fn(*mut ffi::sqlite3_file, i64) -> i32>,
    ) -> Self {
        let mut file = ptr::null_mut::<ffi::sqlite3_file>();
        // SQLite owns the file. The caller keeps the connection alive and
        // performs one synchronous commit or checkpoint before restoring it.
        unsafe {
            assert_eq!(
                ffi::sqlite3_file_control(
                    connection.handle(),
                    c"main".as_ptr(),
                    command,
                    (&raw mut file).cast(),
                ),
                ffi::SQLITE_OK
            );
            assert!(!file.is_null());
            let original = (*file).pMethods;
            let methods = methods.get_or_init(|| Methods {
                original: *original,
                traced: ffi::sqlite3_io_methods {
                    xWrite: Some(write),
                    xSync: sync.or((*original).xSync),
                    xTruncate: truncate.or((*original).xTruncate),
                    ..*original
                },
            });
            (*file).pMethods = &methods.traced;
            Self(Some((file, original)))
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        if let Some((file, original)) = self.0 {
            // The traced operation has finished and the file is still open.
            unsafe { (*file).pMethods = original };
        }
    }
}

unsafe extern "C" fn wal_write(
    file: *mut ffi::sqlite3_file,
    bytes: *const std::ffi::c_void,
    len: i32,
    offset: i64,
) -> i32 {
    if offset >= 32 && len == 24 {
        // SQLite has written the page of this frame.
        fault::crash("during WAL write");
        // SQLite passes the 24 bytes of a frame header. The database size in
        // it is zero except in the last frame of a commit.
        let header = unsafe { std::slice::from_raw_parts(bytes.cast::<u8>(), 24) };
        if header[4..8] != [0; 4] {
            fault::crash(COMMIT_HEADER);
        }
    }
    // Forward the write to the original VFS with SQLite's arguments.
    unsafe { (WAL.get().unwrap().original.xWrite.unwrap())(file, bytes, len, offset) }
}

unsafe extern "C" fn wal_sync(file: *mut ffi::sqlite3_file, flags: i32) -> i32 {
    fault::crash("during WAL sync");
    // Forward the sync to the original VFS with SQLite's arguments.
    unsafe { (WAL.get().unwrap().original.xSync.unwrap())(file, flags) }
}

unsafe extern "C" fn db_write(
    file: *mut ffi::sqlite3_file,
    bytes: *const std::ffi::c_void,
    len: i32,
    offset: i64,
) -> i32 {
    // Forward the write to the original VFS with SQLite's arguments.
    let rc =
        unsafe { (DATABASE.get().unwrap().original.xWrite.unwrap())(file, bytes, len, offset) };
    if rc == ffi::SQLITE_OK {
        fault::crash("during checkpoint");
    }
    rc
}

unsafe extern "C" fn wal_truncate(file: *mut ffi::sqlite3_file, len: i64) -> i32 {
    fault::crash("before checkpoint truncation");
    // Forward the truncate to the original VFS with SQLite's arguments.
    unsafe { (WAL.get().unwrap().original.xTruncate.unwrap())(file, len) }
}
