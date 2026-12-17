//! Count values crossing benchmark observation points and calls at the SQLite VFS.

use std::cell::Cell;

unsafe extern "C" {
    fn floor_install_probes() -> i32;
    fn floor_take_probes(counts: *mut u64);
    fn floor_watch_vector_chunks(connection: *mut rusqlite::ffi::sqlite3) -> i32;
    fn floor_take_vector_chunks() -> u64;
}

type LocalCounts = [u64; 15];

thread_local! {
    static COUNTS: Cell<LocalCounts> = const { Cell::new([0; 15]) };
}

pub(super) const NAMES: [&str; 18] = [
    "rowsRead",
    "rowsWritten",
    "indexEntriesRead",
    "vectorsRead",
    "memoChecks",
    "identifiersMinted",
    "candidatesRead",
    "logRowsWritten",
    "indexEntriesWritten",
    "signaturesVerified",
    "tagsChecked",
    "headsSwapped",
    "derivedSlots",
    "digests",
    "revertQueues",
    "pagesRead",
    "storeBytesRead",
    "syncs",
];

pub(super) fn install() {
    // SQLite initializes the default VFS before returning it. The benchmark owns
    // the process and installs the wrapper once before opening any connection.
    assert_eq!(unsafe { floor_install_probes() }, rusqlite::ffi::SQLITE_OK);
}

pub(super) fn watch_vector_chunks(db: &rusqlite::Connection) {
    // The callback only observes SQL row data during each invocation and
    // SQLite owns its registration for the lifetime of this connection.
    assert_eq!(
        unsafe { floor_watch_vector_chunks(db.handle()) },
        rusqlite::ffi::SQLITE_OK
    );
}

pub(super) fn take() -> [u64; 18] {
    let mut vfs = [0; 3];
    // The output array has the exact length and element type expected by C.
    unsafe { floor_take_probes(vfs.as_mut_ptr()) };
    let mut values = take_local();
    // This accessor drains a C atomic and holds no SQLite pointers.
    values[3] += unsafe { floor_take_vector_chunks() };
    std::array::from_fn(|index| {
        if index < values.len() {
            values[index]
        } else {
            vfs[index - values.len()]
        }
    })
}

/// Drain the current thread's counters so a worker can return them on join.
pub(super) fn take_local() -> LocalCounts {
    COUNTS.take()
}

/// Add a worker's counters to the current sample.
pub(super) fn merge_local(worker_counts: LocalCounts) {
    let mut counts = COUNTS.get();
    for (count, observed) in counts.iter_mut().zip(worker_counts) {
        *count += observed;
    }
    COUNTS.set(counts);
}

pub(super) fn observe<T>(column: usize, amount: usize, value: T) -> T {
    COUNTS.set({
        let mut counts = COUNTS.get();
        counts[column] += amount as u64;
        counts
    });
    value
}

pub(super) fn row<T>(value: T) -> T {
    observe(0, 1, value)
}
pub(super) fn written(amount: usize) {
    observe(1, amount, ());
}
pub(super) fn entry<T>(value: T) -> T {
    observe(2, 1, value)
}
pub(super) fn vector<T>(value: T) -> T {
    observe(3, 1, value)
}
pub(super) fn memo(value: bool) -> bool {
    observe(4, 1, value)
}
pub(super) fn identifier<T>(value: T) -> T {
    observe(5, 1, value)
}
pub(super) fn candidate<T>(value: T) -> T {
    observe(6, 1, value)
}

pub(super) fn log(amount: usize) {
    observe(7, amount, ());
}

pub(super) fn index_write(amount: usize) {
    observe(8, amount, ());
}

pub(super) fn signature<T>(value: T) -> T {
    observe(9, 1, value)
}

pub(super) fn tag<T>(value: T) -> T {
    observe(10, 1, value)
}

pub(super) fn swap<T>(value: T) -> T {
    observe(11, 1, value)
}

pub(super) fn derived<T>(value: T) -> T {
    observe(12, 1, value)
}

pub(super) fn digest<T>(value: T) -> T {
    observe(13, 1, value)
}

pub(super) fn enqueue<T>(value: T) -> T {
    observe(14, 1, value)
}
