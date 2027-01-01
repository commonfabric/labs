//! Hands large writes to the disk in portions, and lets commits go first
//! (STORE-92).

#![allow(unsafe_code)]

use std::{
    collections::BTreeSet,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

/// The longest time that a portion waits for commits, so that a sync that
/// stalls holds up no large write.
const PATIENCE: Duration = Duration::from_millis(50);

/// The commits and the copies of one disk.
struct Disk {
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    /// The commits that wait for the sync of their log, by number.
    commits: BTreeSet<u64>,
    next_commit: u64,
    /// The number for the next portion of a copy, and the number of the portion
    /// that may write. The disk has at most one of them to write at a time.
    next_copy: u64,
    copy: u64,
}

/// The server keeps all its spaces on one disk.
static DISK: Disk = Disk::new();

impl Disk {
    const fn new() -> Self {
        Self {
            state: Mutex::new(State {
                commits: BTreeSet::new(),
                next_commit: 0,
                next_copy: 0,
                copy: 0,
            }),
            changed: Condvar::new(),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn commit_starts(&self) -> u64 {
        let mut state = self.state();
        let commit = state.next_commit;
        state.next_commit += 1;
        state.commits.insert(commit);
        commit
    }

    fn commit_ends(&self, commit: u64) {
        self.state().commits.remove(&commit);
        self.changed.notify_all();
    }

    /// Waits for the commits that are waiting now. Later ones do not count, so
    /// constant commits do not hold up a copy.
    fn let_commits_pass(&self) {
        let state = self.state();
        let later = state.next_commit;
        drop(self.changed.wait_timeout_while(state, PATIENCE, |state| {
            state.commits.first().is_some_and(|&commit| commit < later)
        }));
    }

    /// Waits for the portions that other copies asked for earlier, and then for
    /// the commits, which may have come during those portions.
    fn copy_starts(&self) {
        let mut state = self.state();
        let copy = state.next_copy;
        state.next_copy += 1;
        drop(self.changed.wait_while(state, |state| state.copy != copy));
        self.let_commits_pass();
    }

    fn copy_ends(&self) {
        self.state().copy += 1;
        self.changed.notify_all();
    }
}

#[cfg(test)]
thread_local! {
    /// Tests run beside each other, so a test that counts has its own disk.
    static OWN: std::cell::Cell<Option<&'static Disk>> = const { std::cell::Cell::new(None) };
}

fn disk() -> &'static Disk {
    #[cfg(test)]
    if let Some(disk) = OWN.get() {
        return disk;
    }
    &DISK
}

#[unsafe(no_mangle)]
extern "C" fn cf_store_commit_starts() -> u64 {
    disk().commit_starts()
}

#[unsafe(no_mangle)]
extern "C" fn cf_store_commit_ends(commit: u64) {
    disk().commit_ends(commit);
}

/// Waits until a commit with a large log may write a portion of it.
#[unsafe(no_mangle)]
extern "C" fn cf_store_log_portion() {
    disk().let_commits_pass();
}

/// Waits until this copy may write a portion, which has to end with
/// `cf_store_copy_ends()`.
#[unsafe(no_mangle)]
extern "C" fn cf_store_copy_starts() {
    disk().copy_starts();
}

#[unsafe(no_mangle)]
extern "C" fn cf_store_copy_ends() {
    disk().copy_ends();
}

#[cfg(test)]
pub(super) mod tests {
    use std::{
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        thread,
        time::Instant,
    };

    use super::*;

    /// The commits and copies of the calling thread from now on.
    pub(in crate::binding) struct OwnDisk(&'static Disk);

    impl OwnDisk {
        pub(in crate::binding) fn new() -> Self {
            let disk = Box::leak(Box::new(Disk::new()));
            OWN.set(Some(disk));
            Self(disk)
        }

        /// How many small commits and portions of copies there were.
        pub(in crate::binding) fn counts(&self) -> [u64; 2] {
            let state = self.0.state();
            [state.next_commit, state.copy]
        }

        /// Runs `write` while a commit waits for its sync all the time.
        pub(in crate::binding) fn beside_a_stalled_commit(&self, write: impl FnOnce()) -> Duration {
            let commit = self.0.commit_starts();
            let start = Instant::now();
            write();
            self.0.commit_ends(commit);
            start.elapsed()
        }

        pub(in crate::binding) const PATIENCE: Duration = PATIENCE;
    }

    impl Drop for OwnDisk {
        fn drop(&mut self) {
            OWN.set(None);
        }
    }

    #[test]
    fn a_copy_looks_for_commits_after_the_copies_before_it() {
        let disk = Disk::new();
        disk.copy_starts();
        thread::scope(|scope| {
            let second = scope.spawn(|| {
                disk.copy_starts();
                let waited = disk.state().commits.is_empty();
                disk.copy_ends();
                waited
            });
            while disk.state().next_copy < 2 {
                thread::yield_now();
            }
            let commit = disk.commit_starts();
            let start = Instant::now();
            disk.copy_ends();
            thread::sleep(PATIENCE / 5);
            let in_time = start.elapsed() < PATIENCE;
            disk.commit_ends(commit);
            // A slow machine can use up the patience.
            assert!(second.join().unwrap() || !in_time);
        });
    }

    #[test]
    fn a_portion_waits_for_a_commit_but_not_for_a_stalled_one() {
        let disk = Disk::new();
        let (commit, committed) = (disk.commit_starts(), AtomicBool::new(false));
        thread::scope(|scope| {
            scope.spawn(|| {
                committed.store(true, Ordering::SeqCst);
                disk.commit_ends(commit);
            });
            let start = Instant::now();
            disk.let_commits_pass();
            // A slow machine can use up the patience.
            assert!(committed.load(Ordering::SeqCst) || start.elapsed() >= PATIENCE);
        });
        disk.commit_starts();
        let start = Instant::now();
        disk.let_commits_pass();
        assert!(start.elapsed() >= PATIENCE);
    }

    #[test]
    fn constant_commits_do_not_hold_up_a_copy() {
        let disk = Disk::new();
        let (first, stop) = (disk.commit_starts(), AtomicBool::new(false));
        thread::scope(|scope| {
            scope.spawn(|| {
                let mut commit = first;
                while !stop.load(Ordering::SeqCst) {
                    let next = disk.commit_starts();
                    disk.commit_ends(commit);
                    commit = next;
                    thread::yield_now();
                }
            });
            let passed = (0..20).any(|_| {
                let start = Instant::now();
                disk.let_commits_pass();
                start.elapsed() < PATIENCE
            });
            stop.store(true, Ordering::SeqCst);
            assert!(passed);
        });
    }

    #[test]
    fn copies_write_one_portion_at_a_time() {
        let disk = Disk::new();
        let writing = AtomicUsize::new(0);
        thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    for _ in 0..200 {
                        disk.copy_starts();
                        assert_eq!(writing.fetch_add(1, Ordering::SeqCst), 0);
                        thread::yield_now();
                        writing.fetch_sub(1, Ordering::SeqCst);
                        disk.copy_ends();
                    }
                });
            }
        });
        assert_eq!(disk.state().copy, 600);
    }
}
