//! Hands large writes to the disk in portions, and lets commits go first
//! (STORE-92).

#![allow(unsafe_code)]

use std::{
    collections::BTreeSet,
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

/// The longest time that a portion waits for commits. A sync that stalls then
/// holds up no copy, and a large write keeps at least 20 portions a second.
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

    /// Waits for the portions that other copies asked for earlier.
    fn copy_starts(&self) {
        let mut state = self.state();
        let copy = state.next_copy;
        state.next_copy += 1;
        drop(self.changed.wait_while(state, |state| state.copy != copy));
    }

    fn copy_ends(&self) {
        self.state().copy += 1;
        self.changed.notify_all();
    }
}

#[unsafe(no_mangle)]
extern "C" fn cf_store_commit_starts() -> u64 {
    DISK.commit_starts()
}

#[unsafe(no_mangle)]
extern "C" fn cf_store_commit_ends(commit: u64) {
    DISK.commit_ends(commit);
}

#[unsafe(no_mangle)]
extern "C" fn cf_store_let_commits_pass() {
    DISK.let_commits_pass();
}

/// Waits for the turn of this copy among the copies of all spaces. Its portion
/// has to end with `cf_store_copy_ends()`.
#[unsafe(no_mangle)]
extern "C" fn cf_store_copy_starts() {
    DISK.copy_starts();
}

#[unsafe(no_mangle)]
extern "C" fn cf_store_copy_ends() {
    DISK.copy_ends();
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        thread,
        time::Instant,
    };

    use super::*;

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
