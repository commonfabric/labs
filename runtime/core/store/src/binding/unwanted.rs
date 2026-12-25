//! Ends a read whose answer nobody waits for any more.

use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use rusqlite::{Connection, ffi};

use super::{Error, Result};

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

/// Runs `read`, and ends it in the same way once a commit has set `ended`. The
/// result is then [`Error::ReadEnded`], whatever `read` made of the errors.
pub(super) fn read_until<T>(ended: &Arc<AtomicBool>, read: impl FnOnce() -> T) -> Result<T> {
    let outer = UNWANTED.with_borrow(Clone::clone);
    let flag = ended.clone();
    let ends = move || flag.load(Ordering::Relaxed) || outer.as_ref().is_some_and(|ask| ask());
    let value = read_unless(ends, read);
    if ended.load(Ordering::Relaxed) {
        return Err(Error::ReadEnded);
    }
    Ok(value)
}

pub(super) fn unwanted() -> bool {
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
