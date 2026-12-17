//! Isolate global allocator and SQLite observations from the parallel test runner.
use commonfabric_core_server::directory::measurement::{OBSERVER, Observation};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    ffi::{CStr, c_char},
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

struct Allocator;
#[global_allocator]
static ALLOCATOR: Allocator = Allocator;
static LIVE: AtomicUsize = AtomicUsize::new(0);

// All pointers and layouts pass through to System unchanged. Counting
// retained bytes also covers allocations outside the row image.
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = unsafe { System.alloc(l) };
        if !p.is_null() {
            LIVE.fetch_add(l.size(), Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}
pub fn memory() -> (usize, usize) {
    let arena = LIVE.load(Relaxed);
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
    (arena, rss)
}

#[derive(Default, Debug)]
pub struct Work {
    pub messages: Vec<u8>,
    pub changed: usize,
    pub materialized: usize,
    pub verifies: usize,
    pub syncs: usize,
    pub journal: usize,
    pub directory_bytes: usize,
    pub other_syncs: usize,
    pub wakes: Vec<[u8; 32]>,
    pub refreshes: Vec<[u8; 32]>,
    pub parked_reads: usize,
    pub parked_bytes: usize,
}
static WORK: Mutex<Option<Work>> = Mutex::new(None);

pub fn start() {
    *WORK.lock().unwrap() = Some(Work::default())
}
pub fn take() -> Work {
    WORK.lock().unwrap().take().unwrap()
}

extern "C" fn io(path: *const c_char, read: i32, write: i32) {
    let mut guard = WORK.lock().unwrap();
    let Some(w) = guard.as_mut() else { return };
    // The VFS retains each non-null SQLite filename through xClose.
    let path = unsafe { CStr::from_ptr(path) }.to_bytes();
    let has = |s: &[u8]| path.windows(s.len()).any(|b| b == s);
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
    assert!(
        OBSERVER
            .set(|event| {
                if let Some(w) = WORK.lock().unwrap().as_mut() {
                    match event {
                        Observation::Message(kind) => w.messages.push(kind),
                        Observation::DisclosureChanged => w.changed += 1,
                        Observation::Rows(n) => w.materialized += n,
                        Observation::Verify => w.verifies += 1,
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
