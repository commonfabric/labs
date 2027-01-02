//! Ends a read whose answer nobody waits for any more.

#![forbid(unsafe_code)]

use std::{cell::RefCell, sync::Arc};

use rusqlite::ffi;

use super::Result;

type Question = Arc<dyn Fn() -> bool + Send + Sync>;

thread_local! {
    static UNWANTED: RefCell<Option<Question>> = const { RefCell::new(None) };
}

/// Runs `read`, and ends the statements of every reader that it uses
/// on this thread with an error once `unwanted` answers true. That includes the
/// reads of a store, but not what its writer connection does. What
/// ends the reads of the caller ends `read` too.
pub fn read_unless<T>(
    unwanted: impl Fn() -> bool + Send + Sync + 'static,
    read: impl FnOnce() -> T,
) -> T {
    let outer = UNWANTED.with_borrow(Clone::clone);
    let either = move || unwanted() || outer.as_ref().is_some_and(|ask| ask());
    ask(Some(Arc::new(either)), read)
}

/// Runs `work` whether or not somebody waits for the read that needs it. For
/// work that stores what it finds, which would keep the gap of a read that
/// ended early.
pub fn work_to_end<T>(work: impl FnOnce() -> T) -> T {
    ask(None, work)
}

/// What ends the reads of this thread, for another thread that reads for it.
pub struct Asked(Option<Question>);

pub fn asked() -> Asked {
    Asked(UNWANTED.with_borrow(Clone::clone))
}

impl Asked {
    pub fn during<T>(self, read: impl FnOnce() -> T) -> T {
        ask(self.0, read)
    }
}

fn ask<T>(question: Option<Question>, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<Question>);
    impl Drop for Restore {
        fn drop(&mut self) {
            UNWANTED.set(self.0.take());
        }
    }
    let _restore = Restore(UNWANTED.replace(question));
    run()
}

/// Whether the read of this thread has to end. What it has found can then have
/// gaps, and nothing may keep it.
pub fn is_unwanted() -> bool {
    UNWANTED.with_borrow(|question| question.as_ref().is_some_and(|ask| ask()))
}

/// Asks between two statements, which can each be too short to ask while they run.
pub(crate) fn check() -> Result<()> {
    if is_unwanted() {
        let interrupted = ffi::Error::new(ffi::SQLITE_INTERRUPT);
        return Err(rusqlite::Error::SqliteFailure(interrupted, None).into());
    }
    Ok(())
}
