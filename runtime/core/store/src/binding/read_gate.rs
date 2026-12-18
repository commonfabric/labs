//! Pauses admission of new read requests when the WAL must be reset.

#![forbid(unsafe_code)]

use std::sync::{Condvar, Mutex};
use std::time::Duration;

use super::{Error, Result};

#[derive(Default)]
pub(super) struct ReadGate {
    pub(super) combined: super::aggregate::Combined,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    paused: bool,
    closed: bool,
    running: usize,
    #[cfg(feature = "test-support")]
    waiter: Option<Box<dyn FnOnce() + Send>>,
    #[cfg(feature = "test-support")]
    pause_timeout: Option<Duration>,
}

#[cfg(feature = "test-support")]
impl super::Reader {
    /// Sets the time this space's checkpointer gives active reads to drain.
    pub fn set_checkpoint_timeout_for_test(&self, timeout: Duration) {
        self.gate.state.lock().expect("read gate").pause_timeout = Some(timeout);
    }
}

pub(super) struct Request<'a>(&'a ReadGate);

pub(super) struct Pause<'a>(&'a ReadGate);

impl ReadGate {
    #[cfg(feature = "test-support")]
    pub(super) fn notify_waiter(&self, blocked: impl FnOnce() + Send + 'static) {
        self.state.lock().expect("read gate").waiter = Some(Box::new(blocked));
    }

    pub(super) fn enter(&self) -> Result<Request<'_>> {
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
                state.paused && !state.closed
            })
            .expect("read gate");
        if state.closed {
            return Err(Error::Format("The reader's space has closed"));
        }
        state.running += 1;
        Ok(Request(self))
    }

    pub(super) fn close(&self) {
        self.state.lock().expect("read gate").closed = true;
        self.changed.notify_all();
    }

    pub(super) fn pause(&self) -> Result<Pause<'_>> {
        let mut state = self.state.lock().expect("read gate");
        state.paused = true;
        #[cfg(test)]
        self.changed.notify_all();
        let pause = Pause(self);
        let timeout = Duration::from_secs(30);
        #[cfg(feature = "test-support")]
        let timeout = state.pause_timeout.unwrap_or(timeout);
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
        let mut state = self.0.state.lock().expect("read gate");
        state.running -= 1;
        if state.running == 0 && state.paused {
            self.0.changed.notify_all();
        }
    }
}

impl Drop for Pause<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().expect("read gate");
        state.paused = false;
        self.0.changed.notify_all();
    }
}
