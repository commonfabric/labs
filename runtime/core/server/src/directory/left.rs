//! Ends the evaluation of a view when the session that asked for it no longer
//! waits for the answer. The evaluation holds its space's turn, so that a save
//! of the same space waits for as long.

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

/// Whether the session that asked for one read has closed its connection or
/// has unsubscribed from it. Each read has its own, so that the read of
/// another session goes on.
#[derive(Clone, Default)]
pub(crate) struct Left(Arc<State>);

#[derive(Default)]
struct State {
    left: AtomicBool,
    /// How many more times a test's read finds its session waiting.
    #[cfg(test)]
    patience: Option<std::sync::atomic::AtomicUsize>,
    /// Told by a test's read that it runs. The read then goes on only when its
    /// session has left.
    #[cfg(test)]
    running: Option<std::sync::mpsc::Sender<()>>,
    /// Runs when a test's read asks for the first time.
    #[cfg(test)]
    meanwhile: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Stops a test's read once.
    #[cfg(test)]
    pause: Option<std::sync::Mutex<Option<Pause>>>,
}

#[cfg(test)]
struct Pause {
    /// How many more times the read asks before it stops.
    questions: usize,
    reached: std::sync::mpsc::Sender<()>,
    go_on: std::sync::mpsc::Receiver<()>,
}

impl Left {
    pub(crate) fn set(&self) {
        self.0.left.store(true, Ordering::Relaxed);
    }

    pub(crate) fn is_set(&self) -> bool {
        #[cfg(test)]
        if let Some(patience) = &self.0.patience
            && patience
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
                .is_err()
        {
            self.set();
        }
        #[cfg(test)]
        if let Some(running) = &self.0.running {
            let _ = running.send(());
            while !self.0.left.load(Ordering::Relaxed) {
                std::thread::yield_now();
            }
        }
        #[cfg(test)]
        if let Some(pause) = &self.0.pause {
            let mut pause = pause.lock().unwrap();
            if let Some(Pause { questions: 0, .. }) = &*pause {
                let now = pause.take().unwrap();
                let _ = now.reached.send(());
                // The test drops its end when the read can go on.
                let _ = now.go_on.recv();
            } else if let Some(later) = &mut *pause {
                later.questions -= 1;
            }
        }
        self.0.left.load(Ordering::Relaxed)
    }

    /// Runs `read`, and fails its next statement once the session has left.
    pub(super) fn during<T>(left: Option<&Self>, read: impl FnOnce() -> T) -> T {
        let Some(left) = left.cloned() else {
            return read();
        };
        let ends = move || {
            #[cfg(test)]
            {
                let act = left.0.meanwhile.lock().unwrap().take();
                if let Some(act) = act {
                    act();
                }
            }
            left.is_set()
        };
        commonfabric_core_store::binding::read_unless(ends, read)
    }

    /// Leaves when the read asks for the time after `questions`.
    #[cfg(test)]
    pub(crate) fn after(questions: usize) -> Self {
        Self(Arc::new(State {
            patience: Some(questions.into()),
            ..Default::default()
        }))
    }

    /// Runs `act` when the read asks for the first time. The session stays.
    #[cfg(test)]
    pub(crate) fn meanwhile(act: impl FnOnce() + Send + 'static) -> Self {
        Self(Arc::new(State {
            meanwhile: std::sync::Mutex::new(Some(Box::new(act))),
            ..Default::default()
        }))
    }

    /// Tells `running` when the read asks, and keeps the read there until the
    /// session leaves.
    #[cfg(test)]
    pub(crate) fn held(running: std::sync::mpsc::Sender<()>) -> Self {
        Self(Arc::new(State {
            running: Some(running),
            ..Default::default()
        }))
    }

    /// Tells `reached` when the read asks for the time after `questions`, and
    /// keeps the read there until the sender of `go_on` drops.
    #[cfg(test)]
    pub(crate) fn paused(
        questions: usize,
        reached: std::sync::mpsc::Sender<()>,
        go_on: std::sync::mpsc::Receiver<()>,
    ) -> Self {
        let pause = Pause {
            questions,
            reached,
            go_on,
        };
        Self(Arc::new(State {
            pause: Some(std::sync::Mutex::new(Some(pause))),
            ..Default::default()
        }))
    }
}
