//! Ends a read whose answer nobody waits for any more.

use std::{cell::RefCell, rc::Rc};

use rusqlite::{Connection, ffi};

use super::Result;

/// How many steps of a statement's program run between two questions. They
/// take well under a millisecond, and the question costs far less than they do.
const STEPS: std::ffi::c_int = 1_000;

type Question = Rc<dyn Fn() -> bool>;

thread_local! {
    static UNWANTED: RefCell<Option<Question>> = const { RefCell::new(None) };
}

/// Runs `read`, and ends the statements of every [`super::Reader`] that it uses
/// on this thread with an error once `unwanted` answers true. A
/// [`super::Store`] never asks, so a write runs to its end.
pub fn read_unless<T>(unwanted: impl Fn() -> bool + 'static, read: impl FnOnce() -> T) -> T {
    struct Restore(Option<Question>);
    impl Drop for Restore {
        fn drop(&mut self) {
            UNWANTED.set(self.0.take());
        }
    }
    let _restore = Restore(UNWANTED.replace(Some(Rc::new(unwanted))));
    read()
}

fn unwanted() -> bool {
    UNWANTED.with_borrow(|question| question.as_ref().is_some_and(|ask| ask()))
}

/// Makes the statements of a reader's connection ask while they run.
pub(super) fn watch(db: &Connection) {
    db.progress_handler(STEPS, Some(unwanted));
}

/// Asks between two statements, which can each be shorter than [`STEPS`].
pub(super) fn check() -> Result<()> {
    if unwanted() {
        let interrupted = ffi::Error::new(ffi::SQLITE_INTERRUPT);
        return Err(rusqlite::Error::SqliteFailure(interrupted, None).into());
    }
    Ok(())
}
