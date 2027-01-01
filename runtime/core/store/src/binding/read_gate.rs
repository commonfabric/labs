//! Pauses admission of new read requests when the WAL must be reset.

#![forbid(unsafe_code)]

use std::sync::{
    Arc, Condvar, Mutex, MutexGuard,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use super::{Error, Result, unwanted};

/// How long a commit lets a read go on that it could end.
const PATIENCE: Duration = Duration::from_millis(100);

#[derive(Default)]
pub(super) struct ReadGate {
    pub(super) combined: super::aggregate::Combined,
    /// Shared with the copies of the store that are being read. They hold no
    /// reference to the gate itself, which counts the open connections.
    running: Arc<Running>,
}

impl std::ops::Deref for ReadGate {
    type Target = Running;

    fn deref(&self) -> &Running {
        &self.running
    }
}

/// The reads that run on the log of a space.
#[derive(Default)]
pub(super) struct Running {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    paused: bool,
    closed: bool,
    running: usize,
    /// Those of the running reads that a commit can end.
    long: Vec<Long>,
    #[cfg(feature = "test-support")]
    waiter: Option<Box<dyn FnOnce() + Send>>,
    #[cfg(feature = "test-support")]
    pause_timeout: Option<Duration>,
}

impl State {
    /// Counts a read. The result is the flag that ends it, if it is `long`.
    fn begin(&mut self, long: bool) -> Option<Arc<AtomicBool>> {
        self.running += 1;
        let ended = long.then(Arc::<AtomicBool>::default);
        self.long.extend(ended.clone().map(|ended| Long {
            since: Instant::now(),
            ended,
            waiting: Vec::new(),
        }));
        ended
    }

    fn timeout(&self, usual: Duration) -> Duration {
        #[cfg(feature = "test-support")]
        let usual = self.pause_timeout.unwrap_or(usual);
        usual
    }
}

struct Long {
    since: Instant,
    ended: Arc<AtomicBool>,
    /// Each waiter holds its signal until the last read ends. A canceled
    /// wait frees its slot when the next waiter arrives.
    waiting: Vec<Arc<dyn Fn() -> bool + Send + Sync>>,
}

#[cfg(feature = "test-support")]
impl super::Reader {
    /// Sets the time this space's checkpointer gives active reads to drain.
    pub fn set_checkpoint_timeout_for_test(&self, timeout: Duration) {
        self.gate.state.lock().expect("read gate").pause_timeout = Some(timeout);
    }
}

pub(super) struct Request<'a> {
    gate: &'a Running,
    /// Set once a commit wants the read to end, if it is one that can end.
    pub(super) ended: Option<Arc<AtomicBool>>,
}

pub(super) struct Pause<'a>(&'a Running);

/// A long read that is not bound to a call, for as long as a copy of the store
/// is read.
pub(super) struct Held {
    running: Arc<Running>,
    /// Set once a commit wants the read to end, or the space closes.
    pub(super) ended: Arc<AtomicBool>,
}

impl Drop for Held {
    fn drop(&mut self) {
        self.running.leave(Some(&self.ended));
    }
}

impl ReadGate {
    /// Keeps new reads from starting, ends reuse of the snapshot and
    /// tells the long reads to end.
    pub(super) fn close(&self) {
        let mut state = self.state.lock().expect("read gate");
        state.closed = true;
        self.combined.close();
        self.end_reads(&state, Duration::ZERO);
    }

    /// Starts a long read that ends when the result drops. The caller holds the
    /// writer, so that no commit and no other work on the log can have paused
    /// the reads for longer than a moment. It fails if one has, and never waits.
    pub(super) fn hold(&self) -> Result<Held> {
        let mut state = self.state.lock().expect("read gate");
        if state.paused || state.closed {
            return Err(Error::CheckpointBusy);
        }
        let ended = state.begin(true).expect("long read");
        Ok(Held {
            running: self.running.clone(),
            ended,
        })
    }
}

impl Running {
    #[cfg(feature = "test-support")]
    pub(super) fn notify_waiter(&self, blocked: impl FnOnce() + Send + 'static) {
        self.state.lock().expect("read gate").waiter = Some(Box::new(blocked));
    }

    /// Starts a read. A commit that needs the room in the log can end it if it
    /// is `long`. A read inside of one that has to end does not start.
    pub(super) fn enter(&self, long: bool) -> Result<Request<'_>> {
        let state = self.state.lock().expect("read gate");
        let mut state = self
            .changed
            .wait_while(state, |state| {
                #[cfg(feature = "test-support")]
                if state.paused
                    && let Some(signal) = state.waiter.take()
                {
                    signal();
                }
                state.paused && !state.closed && !unwanted::is_unwanted()
            })
            .expect("read gate");
        if state.closed {
            return Err(Error::Format("The reader's space has closed"));
        }
        if state.paused {
            unwanted::check()?;
        }
        let ended = state.begin(long);
        Ok(Request { gate: self, ended })
    }

    fn leave(&self, ended: Option<&Arc<AtomicBool>>) {
        let mut state = self.state.lock().expect("read gate");
        state.running -= 1;
        if state.running == 0 && state.paused {
            self.changed.notify_all();
        }
        let Some(ended) = ended else {
            return;
        };
        let own = state.long.iter().position(|l| Arc::ptr_eq(ended, &l.ended));
        let own = own.map(|own| state.long.swap_remove(own));
        drop(state);
        // This tells those that wait for the read, without the lock.
        drop(own);
    }

    /// Whether a read is running.
    pub(super) fn is_read(&self) -> bool {
        self.state.lock().expect("read gate").running != 0
    }

    /// Drops `done` when the long reads that run now have ended. Returns whether
    /// there are any.
    pub(super) fn after_long_reads(&self, done: Arc<dyn Fn() -> bool + Send + Sync>) -> bool {
        let mut state = self.state.lock().expect("read gate");
        for read in &mut state.long {
            read.waiting.retain(|waiting| waiting());
            read.waiting.push(done.clone());
        }
        !state.long.is_empty()
    }

    /// Tells the long reads to end that have had their time, without waiting for
    /// them.
    pub(super) fn end_long_reads(&self) {
        let state = self.state.lock().expect("read gate");
        self.end_reads(&state, state.timeout(PATIENCE));
    }

    /// Fails if a long read is running, for work that would take the room in the
    /// log from commits.
    pub(super) fn require_no_long_read(&self) -> Result<()> {
        if self.state.lock().expect("read gate").long.is_empty() {
            Ok(())
        } else {
            Err(Error::CheckpointBusy)
        }
    }

    fn end_reads(&self, state: &State, patience: Duration) {
        for read in &state.long {
            if read.since.elapsed() >= patience {
                read.ended.store(true, Ordering::Relaxed);
            }
        }
        // One of them can wait at this gate for a second read to start.
        self.changed.notify_all();
    }

    /// Keeps new reads from starting, unless one is running.
    pub(super) fn pause_if_idle(&self) -> Option<Pause<'_>> {
        let mut state = self.state.lock().expect("read gate");
        if state.running != 0 {
            return None;
        }
        state.paused = true;
        Some(Pause(self))
    }

    /// Keeps new reads from starting, and waits a moment for those that run. For
    /// work that can also be done later, so it neither waits for a long read nor
    /// ends one.
    pub(super) fn pause_briefly(&self) -> Result<Pause<'_>> {
        let mut state = self.state.lock().expect("read gate");
        if !state.long.is_empty() {
            return Err(Error::CheckpointBusy);
        }
        state.paused = true;
        let timeout = state.timeout(PATIENCE);
        self.drain(state, timeout)
    }

    /// Keeps new reads from starting, and waits for those that run. The long
    /// ones are told to end after a moment.
    pub(super) fn pause(&self) -> Result<Pause<'_>> {
        let mut state = self.state.lock().expect("read gate");
        state.paused = true;
        #[cfg(test)]
        self.changed.notify_all();
        let timeout = state.timeout(Duration::from_secs(30));
        if !state.long.is_empty() {
            let patience = state.timeout(PATIENCE);
            (state, _) = self
                .changed
                .wait_timeout_while(state, patience, |state| state.running != 0)
                .expect("read gate");
            self.end_reads(&state, Duration::ZERO);
        }
        self.drain(state, timeout)
    }

    /// Waits until no read is running. The caller has set `paused`.
    fn drain<'a>(&'a self, state: MutexGuard<'a, State>, timeout: Duration) -> Result<Pause<'a>> {
        let pause = Pause(self);
        let (state, _) = self
            .changed
            .wait_timeout_while(state, timeout, |state| state.running != 0)
            .expect("read gate");
        let busy = state.running != 0;
        drop(state);
        if busy {
            return Err(Error::CheckpointBusy);
        }
        Ok(pause)
    }

    #[cfg(test)]
    pub(super) fn wait_for_pause(&self) {
        let state = self.state.lock().expect("read gate");
        let (state, _) = self
            .changed
            .wait_timeout_while(state, Duration::from_secs(30), |state| !state.paused)
            .expect("read gate");
        assert!(state.paused, "writer did not pause admission");
    }

    #[cfg(test)]
    pub(super) fn is_paused(&self) -> bool {
        self.state.lock().expect("read gate").paused
    }
}

impl Drop for Request<'_> {
    fn drop(&mut self) {
        self.gate.leave(self.ended.as_ref());
    }
}

impl Drop for Pause<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().expect("read gate");
        state.paused = false;
        self.0.changed.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_canceled_wait_leaves_room_for_the_next_one() {
        let gate = ReadGate::default();
        let _read = gate.enter(true).unwrap();
        let canceled = Arc::new(|| false);
        let first = Arc::downgrade(&canceled);
        assert!(gate.after_long_reads(canceled));
        assert!(gate.after_long_reads(Arc::new(|| true)));
        assert!(first.upgrade().is_none());
    }
}
