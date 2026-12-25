//! Isolate process, arena, verification and SQLite observations from the parallel test runner.
use commonfabric_core_server::directory::measurement::{OBSERVER, Observation};
use std::{
    ffi::{CStr, c_char},
    process::Command,
    sync::{Mutex, atomic::Ordering::Relaxed},
};

#[path = "../../src/allocator.rs"]
mod allocator;
#[path = "../../../tests/live_heap.rs"]
mod live_heap;
use allocator::ServerAllocator;
use live_heap::LiveHeap;

#[global_allocator]
static HEAP: LiveHeap<ServerAllocator> = LiveHeap::new(ServerAllocator);

#[derive(Debug)]
pub struct Memory {
    pub allocator: &'static str,
    pub arena: usize,
    pub rust: usize,
    pub sqlite: Option<i64>,
    pub rss: usize,
}

static ARENA: Mutex<Option<commonfabric_core_store::image::MemoryAccounting>> = Mutex::new(None);

pub fn memory() -> Memory {
    let arena = ARENA.lock().unwrap().as_ref().unwrap().total_bytes();
    assert!(arena > 0);
    // Sample live bytes before allocating the command and output buffers.
    let rust = HEAP.bytes();
    // The test keeps SQLite accounting enabled. With stores open, zero
    // means the counter is unavailable, as in the production executable.
    // SAFETY: SQLite is initialized and this counter takes no connection.
    let sqlite = unsafe { ffi::sqlite3_memory_used() };
    let out = Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .unwrap();
    assert!(out.status.success());
    let rss = std::str::from_utf8(&out.stdout)
        .unwrap()
        .trim()
        .parse::<usize>()
        .unwrap()
        * 1024;
    Memory {
        allocator: std::any::type_name::<ServerAllocator>(),
        arena,
        rust,
        sqlite: (sqlite > 0).then_some(sqlite),
        rss,
    }
}

#[derive(Default, Debug)]
pub struct Work {
    pub messages: Vec<u8>,
    pub changed: usize,
    pub materialized: usize,
    pub verifies: usize,
    pub syncs: usize,
    pub journal: usize,
    pub journal_reads: usize,
    pub journal_rows: usize,
    pub space_rows: usize,
    pub all_space_rows: usize,
    pub interface_steps: usize,
    pub plan_scans: usize,
    pub plan_verifications: usize,
    pub directory_bytes: usize,
    pub other_syncs: usize,
    pub wakes: Vec<[u8; 32]>,
    pub refreshes: Vec<[u8; 32]>,
    pub parked_reads: usize,
    pub parked_bytes: usize,
}
thread_local! {
    static MAINTENANCE:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};
    static APPENDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub static FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static REFILLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static MAINTENANCE_SYNCS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static WORK: Mutex<Option<Work>> = Mutex::new(None);

pub fn start() {
    commonfabric_core_identity::VERIFICATIONS.store(0, Relaxed);
    *WORK.lock().unwrap() = Some(Work::default())
}
pub fn take() -> Work {
    let mut w = WORK.lock().unwrap().take().unwrap();
    w.verifies = commonfabric_core_identity::VERIFICATIONS.load(Relaxed);
    w
}

extern "C" fn io(path: *const c_char, read: i32, write: i32) {
    if MAINTENANCE.get() {
        if read == 0 && write == 0 {
            MAINTENANCE_SYNCS.fetch_add(1, Relaxed);
        }
        return;
    }
    let mut guard = WORK.lock().unwrap();
    let Some(w) = guard.as_mut() else { return };
    // The VFS retains each non-null SQLite filename through xClose.
    let path = unsafe { CStr::from_ptr(path) }.to_bytes();
    let has = |s: &[u8]| path.windows(s.len()).any(|b| b == s);
    if read > 0 && has(b".entries") {
        w.journal_reads += 1;
    }
    if has(b"/data/fa/ce/") {
        w.parked_reads += usize::from(read > 0);
        w.parked_bytes += write.unsigned_abs() as usize;
    }
    if !has(b"/space.sqlite") {
        w.directory_bytes += write.unsigned_abs() as usize
    }
    if read == 0 && write == 0 {
        if has(b"/space.sqlite") {
            w.syncs += 1
        } else if has(b".entries") {
            w.journal += 1
        } else {
            w.other_syncs += 1
        }
    }
}

// Count result rows independently of the store counters. Restore opens
// additional SQLite readers on both files outside the metered snapshot.
use rusqlite::ffi;
use std::ffi::{c_int, c_void};

unsafe extern "C" fn trace(kind: u32, _: *mut c_void, stmt: *mut c_void, _: *mut c_void) -> c_int {
    if let Some(work) = WORK.lock().unwrap().as_mut() {
        if kind == ffi::SQLITE_TRACE_PROFILE as u32 {
            // SQLite keeps the statement and SQL text alive through the profile callback.
            unsafe {
                let sql = ffi::sqlite3_sql(stmt.cast());
                if !sql.is_null() {
                    let sql = CStr::from_ptr(sql).to_bytes();
                    work.plan_scans += usize::from(sql == b"SELECT hash, executable FROM plans");
                    if sql.starts_with(b"SELECT r.occurrence,")
                        && sql.windows(18).any(|s| s == b"interface_versions")
                    {
                        work.interface_steps += ffi::sqlite3_stmt_status(
                            stmt.cast(),
                            ffi::SQLITE_STMTSTATUS_VM_STEP,
                            1,
                        ) as usize;
                    }
                }
            }
            return 0;
        }
        // SQLITE_TRACE_ROW provides a live statement. The connection owns the
        // filename for the duration of this callback.
        unsafe {
            let db = ffi::sqlite3_db_handle(stmt.cast());
            let path = ffi::sqlite3_db_filename(db, c"main".as_ptr());
            if !path.is_null() {
                let name = CStr::from_ptr(path).to_bytes();
                work.journal_rows += usize::from(name.ends_with(b".entries"));
                work.all_space_rows += usize::from(name.ends_with(b"/space.sqlite"));
                if name.ends_with(b"/space.sqlite") && APPENDING.get() {
                    work.space_rows += 1;
                }
            }
        }
    }
    0
}

unsafe extern "C" fn observe(
    db: *mut ffi::sqlite3,
    _: *mut *mut c_char,
    _: *const ffi::sqlite3_api_routines,
) -> c_int {
    // SQLite invokes the extension once for each new connection.
    unsafe {
        ffi::sqlite3_trace_v2(
            db,
            (ffi::SQLITE_TRACE_ROW | ffi::SQLITE_TRACE_PROFILE) as u32,
            Some(trace),
            std::ptr::null_mut(),
        )
    }
}

pub fn child() -> bool {
    if std::env::var_os("CF_TGT15_CHILD").is_none() {
        let tmp = tempfile::tempdir().unwrap();
        let current = std::thread::current();
        let name = current.name().unwrap();
        assert!(
            Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--nocapture"])
                .env("CF_TGT15_CHILD", "1")
                .env("CF_BACKGROUND_CATCHUP", "measure-only")
                .env("CF_WORK_LOG", tmp.path().join("work"))
                .status()
                .unwrap()
                .success()
        );
        return false;
    }
    unsafe extern "C" {
        fn cf_store_observe_io(cb: extern "C" fn(*const c_char, i32, i32)) -> i32;
    }
    let tmp = tempfile::tempdir().unwrap();
    commonfabric_core_store::binding::Store::open(tmp.path().join("probe"))
        .unwrap()
        .park()
        .unwrap();
    // Register once, after SQLite initialization and before any server thread.
    assert_eq!(unsafe { cf_store_observe_io(io) }, 0);
    assert_eq!(
        unsafe { ffi::sqlite3_auto_extension(Some(observe)) },
        ffi::SQLITE_OK
    );
    assert!(
        OBSERVER
            .set(|event| {
                match event {
                    Observation::JournalMaintenance(active) => {
                        MAINTENANCE.set(active);
                        return;
                    }
                    Observation::JournalFrames(n) => {
                        FRAMES.fetch_add(n, Relaxed);
                        return;
                    }
                    Observation::IngressReplenished => {
                        REFILLS.fetch_add(1, Relaxed);
                        return;
                    }
                    _ => {}
                }
                if MAINTENANCE.get() {
                    return;
                }
                if let Observation::Arena(space, meter) = event {
                    static BOARD: std::sync::LazyLock<[u8; 32]> =
                        std::sync::LazyLock::new(|| super::id(7));
                    if space == *BOARD {
                        *ARENA.lock().unwrap() = Some(meter);
                    }
                    return;
                }
                if let Some(w) = WORK.lock().unwrap().as_mut() {
                    match event {
                        Observation::JournalAppend(active) => APPENDING.set(active),
                        Observation::Message(kind) => w.messages.push(kind),
                        Observation::DisclosureChanged => w.changed += 1,
                        Observation::PlanVerification => w.plan_verifications += 1,
                        Observation::Rows(n) => w.materialized += n,
                        Observation::RegistrationRead
                        | Observation::LockParsed
                        | Observation::DescriptionSigned => {}
                        Observation::Arena(..)
                        | Observation::JournalMaintenance(_)
                        | Observation::JournalFrames(_)
                        | Observation::IngressReplenished => unreachable!(),
                        Observation::Wake(id) => w.wakes.push(id),
                        Observation::Refresh(id) => w.refreshes.push(id),
                        Observation::Checkpoint(bytes) => {
                            w.other_syncs += 1;
                            w.directory_bytes += bytes
                        }
                    }
                }
            })
            .is_ok()
    );
    true
}
