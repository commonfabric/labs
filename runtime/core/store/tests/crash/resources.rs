//! Measures space resources from outside the store in isolated processes.

#![cfg(any(target_os = "macos", all(target_os = "linux", target_env = "gnu")))]
#![allow(unsafe_code)]

use std::{
    alloc::{GlobalAlloc, Layout, System},
    fs::{self, OpenOptions},
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, UNIX_EPOCH},
};

use crate::{
    binding::{Error, Store},
    labels::LabelStore,
    park::{ParkSchedule, WakeError, fault, lock::sidecar},
};

use super::{
    child_command, child_directory,
    fixture::{RELATION, admit, columns, id, lifecycle, plan, submit, wake},
};

// The test executable uses the system allocator. Count live Rust allocations
// outside the store so process-wide allocator bookkeeping has its own measure.
struct ObservedSystem;

#[global_allocator]
static ALLOCATOR: ObservedSystem = ObservedSystem;

static RUST_HEAP: AtomicUsize = AtomicUsize::new(0);

// Each operation forwards its pointer and layout to the same allocator.
unsafe impl GlobalAlloc for ObservedSystem {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let allocation = unsafe { System.alloc(layout) };
        if !allocation.is_null() {
            RUST_HEAP.fetch_add(layout.size(), Ordering::Relaxed);
        }
        allocation
    }

    unsafe fn dealloc(&self, allocation: *mut u8, layout: Layout) {
        RUST_HEAP.fetch_sub(layout.size(), Ordering::Relaxed);
        unsafe { System.dealloc(allocation, layout) };
    }
}

#[derive(Clone, Copy, Debug)]
struct Heap {
    process: usize,
    rust: usize,
    sqlite: i64,
}

impl Heap {
    fn read() -> Self {
        Self {
            process: live_heap_bytes(),
            rust: RUST_HEAP.load(Ordering::Relaxed),
            // SQLite's allocator reports all live allocations across connections.
            sqlite: unsafe { rusqlite::ffi::sqlite3_memory_used() },
        }
    }

    fn released_since(self, before: Self, context: &str) {
        assert!(
            self.rust <= before.rust && self.sqlite <= before.sqlite,
            "{context} baseline {before:?}, released {self:?}"
        );
    }
}

#[test]
fn park_and_all_failed_wake_steps_release_real_process_resources() {
    let directory = tempfile::tempdir().unwrap();
    let status = child_command("crash_tests::resources::resource_child", directory.path())
        .status()
        .unwrap();
    assert!(status.success(), "{status}");
}

#[test]
#[ignore = "isolated child for process heap and descriptor measurements"]
fn resource_child() {
    let Some(directory) = child_directory() else {
        return;
    };
    let directory = directory.canonicalize().unwrap();
    let path = directory.join("space.sqlite");
    let mut store = Store::open(&path).unwrap();
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |_| Ok(()))
        .unwrap();
    store.park().unwrap();
    let mut space = lifecycle(&path, 4096);
    let open = wake(&mut space, &path).unwrap();
    open.install_plan(&plan()).unwrap();
    for batch in 0_u16..10 {
        let events = (0..100_u16)
            .map(|offset| admit(open, &(batch * 100 + offset).to_le_bytes()))
            .collect();
        submit(open, events, true, None).unwrap();
    }
    open.load_relation(RELATION, &columns()).unwrap();
    assert!(open.image_row(RELATION, &id(2)).is_some());
    let schedule = ParkSchedule {
        next_due: Some(UNIX_EPOCH + Duration::from_secs(1234)),
        watched_spaces: vec![[4; 32]],
    };
    let retained_arena = open.image_bytes();
    assert!(retained_arena > 100_000, "{retained_arena}");
    let first_heap = Heap::read();
    let fds = space_fds(&path);
    assert!(
        fds >= 3,
        "Expected an open database, WAL and lock, got {fds}"
    );
    probe_lock(&directory, false);
    let mut wrote = false;
    space
        .park(&schedule, |record| {
            assert_eq!(record, &schedule);
            wrote = true;
            Ok(())
        })
        .unwrap();
    assert!(wrote);
    assert!(space.is_parked());
    assert_eq!(space_fds(&path), 0);
    probe_lock(&directory, true);
    let first_parked = Heap::read();
    assert!(
        first_heap.process >= first_parked.process + retained_arena,
        "Opened {first_heap:?}, parked {first_parked:?}, arena {retained_arena}"
    );

    // Warm process-wide SQLite and allocator metadata before taking the
    // baseline for each freshly opened and fully released instance.
    for _ in 0..2 {
        wake(&mut space, &path)
            .unwrap()
            .load_relation(RELATION, &columns())
            .unwrap();
        assert!(
            space
                .park(&schedule, |_| Err(Error::Format("Directory failed")))
                .is_err()
        );
        space.park(&schedule, |_| Ok(())).unwrap();
        assert_eq!(space_fds(&path), 0);
        probe_lock(&directory, true);
    }

    for step in [
        "lock",
        "database",
        "format and generation",
        "catalog",
        "label dictionary",
        "sequencer",
        "admission",
    ] {
        let baseline = Heap::read();
        fault::fail_wake(step);
        let error = wake(&mut space, &path)
            .err()
            .expect("Injected wake must fail");
        assert!(
            matches!(error, WakeError::Store(Error::Format(failed)) if failed == step),
            "{error}"
        );
        drop(error);
        assert!(space.is_parked(), "{step}");
        assert_eq!(space_fds(&path), 0, "{step}");
        let failed_heap = Heap::read();
        probe_lock(&directory, true);
        failed_heap.released_since(baseline, step);

        let open = wake(&mut space, &path).unwrap();
        assert!(open.labels().label(0).is_some());
        open.load_relation(RELATION, &columns()).unwrap();
        assert!(open.image_row(RELATION, &id(2)).is_some());
        let held = Heap::read();
        let failure = space.park(&schedule, |_| Err(Error::Format("Directory failed")));
        assert!(matches!(failure, Err(Error::Format("Directory failed"))));
        assert!(!space.is_parked());
        space.park(&schedule, |_| Ok(())).unwrap();
        assert_eq!(space_fds(&path), 0, "{step}");
        let parked = Heap::read();
        probe_lock(&directory, true);
        assert!(
            held.process >= parked.process + retained_arena,
            "Opened {held:?}, parked {parked:?}, arena {retained_arena}"
        );
        parked.released_since(baseline, step);
    }
}

fn probe_lock(directory: &Path, available: bool) {
    let status = child_command("crash_tests::resources::lock_child", directory)
        .env(
            "CF_EXPECT_SPACE_LOCK",
            if available { "free" } else { "held" },
        )
        .output()
        .unwrap();
    assert!(
        status.status.success(),
        "{}",
        String::from_utf8_lossy(&status.stdout)
    );
}

#[test]
#[ignore = "external lock contender for lifecycle resource tests"]
fn lock_child() {
    let Some(directory) = child_directory() else {
        return;
    };
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .open(sidecar(&directory.join("space.sqlite"), "-lock"))
        .unwrap();
    let state = std::env::var("CF_EXPECT_SPACE_LOCK").unwrap();
    match state.as_str() {
        "free" => lock.try_lock().unwrap(),
        "held" => assert!(matches!(
            lock.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        )),
        _ => panic!("{state}"),
    }
}

fn space_fds(path: &Path) -> usize {
    let paths = [
        path.to_owned(),
        sidecar(path, "-wal"),
        sidecar(path, "-shm"),
        sidecar(path, "-lock"),
    ];
    #[cfg(target_os = "macos")]
    let fd_dir = "/dev/fd";
    #[cfg(target_os = "linux")]
    let fd_dir = "/proc/self/fd";
    fs::read_dir(fd_dir)
        .unwrap()
        .filter_map(|entry| fd_path(&entry.unwrap().path()))
        .filter(|target| paths.contains(target))
        .count()
}

#[cfg(target_os = "macos")]
fn fd_path(entry: &Path) -> Option<std::path::PathBuf> {
    use std::{ffi::CStr, os::unix::ffi::OsStrExt};

    let fd: libc::c_int = entry.file_name()?.to_str()?.parse().ok()?;
    let mut name = [0 as libc::c_char; libc::MAXPATHLEN as usize];
    // F_GETPATH writes at most MAXPATHLEN bytes to the supplied buffer.
    let result = unsafe { libc::fcntl(fd, libc::F_GETPATH, name.as_mut_ptr()) };
    if result != 0 {
        return None;
    }
    // F_GETPATH returns a terminated path on success.
    let path = unsafe { CStr::from_ptr(name.as_ptr()) };
    Some(std::ffi::OsStr::from_bytes(path.to_bytes()).into())
}

#[cfg(target_os = "linux")]
fn fd_path(entry: &Path) -> Option<std::path::PathBuf> {
    fs::read_link(entry).ok()
}

#[cfg(target_os = "macos")]
fn live_heap_bytes() -> usize {
    let mut stats = std::mem::MaybeUninit::uninit();
    // A null zone requests statistics for all malloc zones.
    unsafe {
        libc::malloc_zone_statistics(std::ptr::null_mut(), stats.as_mut_ptr());
        stats.assume_init().size_in_use
    }
}

#[cfg(target_os = "linux")]
fn live_heap_bytes() -> usize {
    // mallinfo2 reports live heap allocations and mmap-backed allocations.
    let stats = unsafe { libc::mallinfo2() };
    stats.uordblks + stats.hblkhd
}

#[test]
fn wake_reads_a_bounded_head_and_first_batch_has_one_sync() {
    let directory = tempfile::tempdir().unwrap();
    let mut observations = Vec::new();
    for rows in [100_u64, 1_000, 10_000] {
        let path = directory.path().join(format!("history-{rows}.sqlite"));
        let mut space = lifecycle(&path, 32_768);
        let open = wake(&mut space, &path).unwrap();
        open.install_plan(&plan()).unwrap();
        for n in 1..=rows {
            let event = admit(open, &n.to_le_bytes());
            submit(open, vec![event], false, None).unwrap();
        }
        space.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
        assert!(fs::metadata(sidecar(&path, "-wal")).unwrap().len() > 0);
        let open = wake(&mut space, &path).unwrap();
        let wake = open.take_work();
        assert_eq!(wake.rows_decoded, 0, "{wake:?}");
        assert_eq!(open.durable().batch, rows);
        let (found, read) = open
            .read(|snapshot| snapshot.get(RELATION, &id(2)))
            .unwrap();
        assert!(found.is_some());
        assert_eq!(read.rows_decoded, 1, "{read:?}");
        observations.push((
            wake.pages_read,
            read.pages_read,
            wake.rows_read,
            wake.read_steps,
        ));

        let events = (rows + 1..rows + 101)
            .map(|number| admit(open, &number.to_le_bytes()))
            .collect();
        let admission = open.take_work();
        assert_eq!(
            (admission.transactions, admission.syncs),
            (1, 1),
            "{admission:?}"
        );
        let report = submit(open, events, false, None).unwrap();
        let work = open.take_work();
        assert_eq!((work.transactions, work.syncs), (1, 1), "{work:?}");
        assert_eq!(report.physical_row_writes, 100);
        if cfg!(target_os = "macos") {
            assert_eq!(work.full_syncs, 1);
        }
    }
    eprintln!("Wake pages, keyed read pages, wake rows, and wake VM steps {observations:?}");
    let (first_wake, first_read, rows, steps) = observations[0];
    assert!(first_wake <= 20 && first_read <= 10, "{observations:?}");
    for (wake, read, wake_rows, wake_steps) in observations {
        assert_eq!((wake_rows, wake_steps), (rows, steps));
        // A point lookup can acquire one more B-tree level as the file grows.
        assert!(first_wake.abs_diff(wake) <= 1 && first_read.abs_diff(read) <= 1);
    }
}
