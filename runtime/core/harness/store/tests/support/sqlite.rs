//! SQLite instrumentation for a single measurement process. Register before
//! opening any connections. The writer and every reader inherit the same
//! VFS and statement trace, including connections opened by the store.

use rusqlite::ffi::*;
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    ptr,
    sync::{Mutex, Once},
};

#[derive(Default, Debug)]
pub struct Counts {
    pub database: u64,
    pub wal: u64,
    pub other: u64,
    pub syncs: usize,
    pub rows: usize,
    pub scans: usize,
    /// Includes index walks that FULLSCAN_STEP does not count.
    pub instructions: usize,
}

impl Counts {
    pub fn written(&self) -> u64 {
        self.database + self.wal + self.other
    }
}

static COUNTS: Mutex<Option<Counts>> = Mutex::new(None);

fn record(f: impl FnOnce(&mut Counts)) {
    f(COUNTS.lock().unwrap().get_or_insert_default());
}

/// Starts a new interval and returns the preceding interval.
pub fn take() -> Counts {
    COUNTS.lock().unwrap().take().unwrap_or_default()
}

/// Drains the WAL at a measurement boundary. A successful TRUNCATE
/// leaves zero frames in both counts. A busy or non-WAL result fails.
pub fn checkpoint(root: &std::path::Path) {
    let db = rusqlite::Connection::open(root.join(harness_store::STORE_FILE)).unwrap();
    let result: (i64, i64, i64) = db
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap();
    assert_eq!(result, (0, 0, 0), "checkpoint (busy, log, checkpointed)");
}

// SQLite dispatches through the first field. Each open file owns its
// table until xClose, and the original VFS still owns the file itself.
#[repr(C)]
struct Methods {
    table: sqlite3_io_methods,
    original: *const sqlite3_io_methods,
    flags: c_int,
}

unsafe extern "C" fn close(file: *mut sqlite3_file) -> c_int {
    // SAFETY: open installed this allocation on this file only. SQLite
    // closes it once, after the file's last operation.
    unsafe {
        let methods = Box::from_raw((*file).pMethods.cast_mut().cast::<Methods>());
        (*file).pMethods = methods.original;
        (*methods.original).xClose.unwrap()(file)
    }
}

unsafe extern "C" fn write(
    file: *mut sqlite3_file,
    data: *const c_void,
    len: c_int,
    offset: i64,
) -> c_int {
    // SAFETY: SQLite holds the file and buffer for this call. The copied
    // table and original methods live until close.
    unsafe {
        let methods = &*(*file).pMethods.cast::<Methods>();
        let result = (*methods.original).xWrite.unwrap()(file, data, len, offset);
        if result == SQLITE_OK {
            record(|counts| {
                let bytes = if methods.flags & SQLITE_OPEN_WAL != 0 {
                    &mut counts.wal
                } else if methods.flags & SQLITE_OPEN_MAIN_DB != 0 {
                    &mut counts.database
                } else {
                    &mut counts.other
                };
                *bytes += len as u64;
            });
        }
        result
    }
}

unsafe extern "C" fn sync(file: *mut sqlite3_file, flags: c_int) -> c_int {
    // SAFETY: as for write, forwarding SQLite's arguments unchanged.
    unsafe {
        let methods = &*(*file).pMethods.cast::<Methods>();
        let result = (*methods.original).xSync.unwrap()(file, flags);
        if result == SQLITE_OK {
            record(|counts| {
                counts.syncs += 1;
            });
            if let Some(notify) = NOTIFY.get()
                && notify().is_err()
            {
                return SQLITE_IOERR_FSYNC;
            }
        }
        result
    }
}

#[repr(C)]
struct Vfs {
    table: sqlite3_vfs,
    original: *mut sqlite3_vfs,
}

unsafe extern "C" fn open(
    vfs: *mut sqlite3_vfs,
    name: sqlite3_filename,
    file: *mut sqlite3_file,
    flags: c_int,
    out: *mut c_int,
) -> c_int {
    // SAFETY: install registers this function only on Vfs.table. The
    // original xOpen initializes pMethods on success.
    unsafe {
        let original = (*vfs.cast::<Vfs>()).original;
        let result = (*original).xOpen.unwrap()(original, name, file, flags, out);
        if result == SQLITE_OK {
            let original = (*file).pMethods;
            let methods = Box::new(Methods {
                table: sqlite3_io_methods {
                    xClose: Some(close),
                    xWrite: Some(write),
                    xSync: Some(sync),
                    ..*original
                },
                original,
                flags,
            });
            (*file).pMethods = Box::into_raw(methods).cast();
        }
        result
    }
}

unsafe extern "C" fn trace(kind: u32, _: *mut c_void, stmt: *mut c_void, _: *mut c_void) -> c_int {
    // SAFETY: ROW and PROFILE supply the live prepared statement. Column
    // metadata remains owned by SQLite throughout the callback.
    unsafe {
        let stmt = stmt.cast::<sqlite3_stmt>();
        if kind == SQLITE_TRACE_ROW as u32 {
            let event = (0..sqlite3_column_count(stmt)).any(|index| {
                let table = sqlite3_column_table_name(stmt, index);
                !table.is_null() && CStr::from_ptr(table) == c"event"
            });
            if event {
                record(|counts| counts.rows += 1);
            }
        } else {
            let scans = sqlite3_stmt_status(stmt, SQLITE_STMTSTATUS_FULLSCAN_STEP, 1);
            let steps = sqlite3_stmt_status(stmt, SQLITE_STMTSTATUS_VM_STEP, 1);
            record(|counts| {
                counts.scans += scans as usize;
                counts.instructions += steps as usize;
            });
        }
    }
    0
}

unsafe extern "C" fn connect(
    db: *mut sqlite3,
    _: *mut *mut c_char,
    _: *const sqlite3_api_routines,
) -> c_int {
    // SAFETY: SQLite invokes the extension once per live connection.
    unsafe {
        sqlite3_trace_v2(
            db,
            (SQLITE_TRACE_ROW | SQLITE_TRACE_PROFILE) as u32,
            Some(trace),
            ptr::null_mut(),
        )
    }
}

type Notify = fn() -> std::io::Result<()>;
static NOTIFY: std::sync::OnceLock<Notify> = std::sync::OnceLock::new();

pub fn install(notify: Option<Notify>) {
    if let Some(notify) = notify {
        NOTIFY.set(notify).unwrap();
    }
    static INSTALL: Once = Once::new();
    // SAFETY: the default VFS and our registered copy live for the process.
    // Preserve its file size, application data and all non-open callbacks.
    INSTALL.call_once(|| unsafe {
        let original = sqlite3_vfs_find(ptr::null());
        assert!(!original.is_null());
        let vfs = Box::new(Vfs {
            table: sqlite3_vfs {
                zName: c"harness-meter".as_ptr(),
                pNext: ptr::null_mut(),
                xOpen: Some(open),
                ..*original
            },
            original,
        });
        assert_eq!(
            sqlite3_vfs_register(Box::into_raw(vfs).cast(), 1),
            SQLITE_OK
        );
        assert_eq!(sqlite3_auto_extension(Some(connect)), SQLITE_OK);
    });
}
