//! Installs the store's SQLite WAL guard and native I/O counters.

#![allow(unsafe_code)]

use std::sync::OnceLock;

use rusqlite::{Connection, ffi};

unsafe extern "C" {
    fn cf_store_database_opens() -> u64;
    fn cf_store_install_probe() -> i32;
    fn cf_store_probe_counts(counts: *mut u64);
    fn cf_store_budget_begin(db: *mut ffi::sqlite3, page_size: i32, frames: i32) -> i32;
    fn cf_store_budget_end(db: *mut ffi::sqlite3) -> i32;
}

pub(super) const VFS: &str = "cf_store_observed";

/// Disables SQLite allocation counters so independent spaces avoid a shared
/// mutex on each allocation.
///
/// # Safety
/// Call only at single-threaded startup, before any use of SQLite, including
/// VFS registration or opening a directory catalog.
pub unsafe fn configure_sqlite() -> rusqlite::Result<()> {
    static RESULT: OnceLock<i32> = OnceLock::new();
    // SAFETY: the caller guarantees exclusive access before initialization.
    check(
        *RESULT.get_or_init(|| unsafe { ffi::sqlite3_config(ffi::SQLITE_CONFIG_MEMSTATUS, 0i32) }),
    )
}

pub(super) fn register() -> rusqlite::Result<()> {
    static RESULT: OnceLock<i32> = OnceLock::new();
    // The wrapper is registered once, with process-lifetime storage in C.
    check(*RESULT.get_or_init(|| unsafe { cf_store_install_probe() }))
}

/// Includes connections using SQLite's default VFS in an isolated test process.
#[cfg(feature = "test-support")]
pub fn observe_process_io() -> rusqlite::Result<()> {
    unsafe extern "C" {
        fn cf_store_observe_process() -> i32;
    }
    static RESULT: OnceLock<i32> = OnceLock::new();
    register()?;
    // SAFETY: both wrappers have process lifetime and are initialized once.
    check(*RESULT.get_or_init(|| unsafe { cf_store_observe_process() }))
}

/// Tracks the last successful restore database sync covering each page offset
/// in an isolated server test.
#[cfg(feature = "test-support")]
pub fn watch_entry_pages(first: i64, second: i64) -> impl Fn() -> [u64; 2] {
    unsafe extern "C" {
        fn cf_store_watch_pages(first: i64, second: i64);
        fn cf_store_page_syncs(counts: *mut u64);
    }
    // SAFETY: the probe stores atomic offsets and writes two counter values.
    unsafe { cf_store_watch_pages(first, second) };
    || {
        let mut counts = [0; 2];
        unsafe { cf_store_page_syncs(counts.as_mut_ptr()) };
        counts
    }
}

/// Process-wide SQLite counters for isolated server tests.
#[cfg(feature = "test-support")]
#[derive(Debug)]
pub struct ProcessIo {
    pub opens: u64,
    pub syncs: u64,
    pub entry_syncs: u64,
    pub bytes_read: u64,
}

/// Includes catalog, journal and space connections across all workers.
#[cfg(feature = "test-support")]
pub fn process_io() -> ProcessIo {
    unsafe extern "C" {
        fn cf_store_process_io(counts: *mut u64);
    }
    let mut counts = [0; 4];
    // SAFETY: the probe writes four atomic counter values into this array.
    unsafe { cf_store_process_io(counts.as_mut_ptr()) };
    let [opens, syncs, entry_syncs, bytes_read] = counts;
    ProcessIo {
        opens,
        syncs,
        entry_syncs,
        bytes_read,
    }
}

/// Cumulative observed VFS traffic on this thread, including transient
/// connections whose individual work counters are no longer available.
pub fn thread_io() -> ThreadIo {
    let [bytes_read, _, syncs, _] = io_counts();
    // SAFETY: this accessor reads a thread-local integer and takes no pointers.
    ThreadIo {
        opens: unsafe { cf_store_database_opens() },
        bytes_read,
        syncs,
    }
}

#[derive(Debug)]
pub struct ThreadIo {
    pub opens: u64,
    pub bytes_read: u64,
    pub syncs: u64,
}

pub(super) fn io_counts() -> [u64; 4] {
    let mut counts = [0; 4];
    // C writes exactly four uint64_t values into this stack array.
    unsafe { cf_store_probe_counts(counts.as_mut_ptr()) };
    counts
}

/// Encodes the synced record (STORE-62), which the VFS writes too.
pub(crate) fn encode_synced(salts: &[u8; 8], end: u64) -> [u8; 32] {
    unsafe extern "C" {
        fn cf_store_encode_synced(salts: *const u8, end: u64, record: *mut u8);
    }
    let mut record = [0; 32];
    // C reads the eight salt bytes and writes the 32 bytes of the array.
    unsafe { cf_store_encode_synced(salts.as_ptr(), end, record.as_mut_ptr()) };
    record
}

#[cfg(all(
    any(test, feature = "test-support"),
    any(target_os = "macos", target_os = "linux")
))]
#[derive(Clone, Copy, Debug)]
#[repr(i32)]
// Discriminants match the fault modes passed to `cf_store_fail_fullfsync()`.
pub enum FullSyncFailure {
    Commit = 1,
    CommitAndCleanup = 2,
    CommitAndCleanupSync = 3,
    SyncedRecord = 4,
    /// The commit is synced and recorded, and SQLite does not publish it.
    Publication = 5,
}

#[cfg(all(
    any(test, feature = "test-support"),
    any(target_os = "macos", target_os = "linux")
))]
pub fn with_failed_fullfsync<T>(failure: FullSyncFailure, write: impl FnOnce() -> T) -> T {
    unsafe extern "C" {
        fn cf_store_fail_fullfsync(fail: i32);
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            // The C flag belongs to the current thread.
            unsafe { cf_store_fail_fullfsync(0) };
        }
    }
    let _reset = Reset;
    // The commit runs on the calling thread.
    unsafe { cf_store_fail_fullfsync(failure as i32) };
    write()
}

/// Outcome of the WAL guard for one write transaction.
pub(super) enum WalStatus {
    Ok,
    LimitHit,
    AbortUnconfirmed,
}

pub(super) struct WalBudget<'a> {
    connection: &'a Connection,
    active: bool,
}

impl<'a> WalBudget<'a> {
    pub(super) fn start(
        connection: &'a Connection,
        page_size: i32,
        frames: i32,
    ) -> rusqlite::Result<Self> {
        // SQLite owns the VFS file. C enables the guard on this connection's WAL.
        check(unsafe { cf_store_budget_begin(connection.handle(), page_size, frames) })?;
        Ok(Self {
            connection,
            active: true,
        })
    }

    pub(super) fn finish(mut self) -> WalStatus {
        self.active = false;
        // The connection lives through the call and owns its WAL file.
        match unsafe { cf_store_budget_end(self.connection.handle()) } {
            0 => WalStatus::Ok,
            1 => WalStatus::LimitHit,
            2 => WalStatus::AbortUnconfirmed,
            status => unreachable!("Unknown WAL guard status {status}"),
        }
    }
}

impl Drop for WalBudget<'_> {
    fn drop(&mut self) {
        if self.active {
            // The connection stays live through the guard's drop.
            unsafe { cf_store_budget_end(self.connection.handle()) };
        }
    }
}

/// Bytes that an ordinary user can still write to the disk that holds `path`.
#[cfg(unix)]
pub(super) fn free_bytes(path: &std::path::Path) -> std::io::Result<u64> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(path.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    // SAFETY: the path ends in NUL, and a zero result means the call filled `stat`.
    let stat = unsafe {
        if libc::statvfs(path.as_ptr(), stat.as_mut_ptr()) != 0 {
            return Err(std::io::Error::last_os_error());
        }
        stat.assume_init()
    };
    // The width of these fields depends on the platform.
    #[allow(clippy::unnecessary_cast)]
    Ok(stat.f_bavail as u64 * stat.f_frsize as u64)
}

#[cfg(not(unix))]
pub(super) fn free_bytes(_: &std::path::Path) -> std::io::Result<u64> {
    Ok(u64::MAX)
}

pub(super) fn take_page_reads(connection: &Connection) -> rusqlite::Result<u64> {
    let mut current = 0;
    let mut high_water = 0;
    // The connection lives through this call and SQLite retains no pointers.
    check(unsafe {
        ffi::sqlite3_db_status(
            connection.handle(),
            ffi::SQLITE_DBSTATUS_CACHE_MISS,
            &mut current,
            &mut high_water,
            1,
        )
    })?;
    Ok(current as u32 as u64)
}

fn check(code: i32) -> rusqlite::Result<()> {
    if code == ffi::SQLITE_OK {
        Ok(())
    } else {
        Err(rusqlite::Error::SqliteFailure(ffi::Error::new(code), None))
    }
}

pub(super) fn watch_wal(connection: &Connection) {
    // The callback keeps no connection pointer or callback context.
    unsafe { cf_store_watch_wal(connection.handle()) };
}

pub(super) fn take_wal_frames() -> u32 {
    // SQLite reports the last WAL frame count on this writer thread.
    unsafe { cf_store_take_wal_frames() as u32 }
}

unsafe extern "C" {
    fn cf_store_watch_wal(db: *mut ffi::sqlite3);
    fn cf_store_take_wal_frames() -> i32;
}
