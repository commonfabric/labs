//! Ends a read whose answer nobody waits for any more.

use std::{
    cell::RefCell,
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

type Question = Arc<dyn Fn() -> bool + Send + Sync>;

thread_local! {
    static UNWANTED: RefCell<Option<Question>> = const { RefCell::new(None) };
}

/// Runs `read`, and ends the statements of every [`super::Reader`] that it uses
/// on this thread with an error once `unwanted` answers true. That includes the
/// reads of a [`super::Store`], but not what its writer connection does. What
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

/// Runs `read`, and ends it in the same way once a commit has set `ended`. The
/// result is then [`Error::ReadEnded`], whatever `read` made of the errors.
pub(super) fn read_until<T>(ended: &Arc<AtomicBool>, read: impl FnOnce() -> T) -> Result<T> {
    let flag = ended.clone();
    let value = read_unless(move || flag.load(Ordering::Relaxed), read);
    if ended.load(Ordering::Relaxed) {
        return Err(Error::ReadEnded);
    }
    Ok(value)
}

/// Whether the read of this thread has to end. What it has found can then have
/// gaps, and nothing may keep it.
pub fn is_unwanted() -> bool {
    UNWANTED.with_borrow(|question| question.as_ref().is_some_and(|ask| ask()))
}

/// Makes the statements of a reader's connection ask while they run.
pub(super) fn watch(db: &mut Connection) -> Result<()> {
    Ok(db.progress_handler(STEPS, Some(is_unwanted))?)
}

/// Asks between two statements, which can each be shorter than [`STEPS`].
pub(crate) fn check() -> Result<()> {
    if is_unwanted() {
        let interrupted = ffi::Error::new(ffi::SQLITE_INTERRUPT);
        return Err(rusqlite::Error::SqliteFailure(interrupted, None).into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::{
        super::{Error, Snapshot, Store},
        *,
    };

    fn counts_to(snapshot: &Snapshot<'_>, end: u32) -> Result<Vec<u32>> {
        let sql = "WITH RECURSIVE numbers(n) AS (
            VALUES(1) UNION ALL SELECT n + 1 FROM numbers WHERE n < ?
        ) SELECT max(n) FROM numbers";
        snapshot.db.query(sql, [end], |row| row.get(0))
    }

    fn is_interrupted<T>(result: &Result<T>) -> bool {
        use rusqlite::ErrorCode::OperationInterrupted;
        matches!(result, Err(Error::Sqlite(e)) if e.sqlite_error_code() == Some(OperationInterrupted))
    }

    #[test]
    fn a_running_statement_ends_when_nobody_waits_for_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path().join("space"))?;
        let mut reader = store.reader()?;
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let third = move || count.fetch_add(1, Ordering::Relaxed) >= 2;
        let read = read_unless(third, || reader.read(|s| counts_to(s, 100_000)));
        assert!(is_interrupted(&read), "{read:?}");
        assert!(asked.load(Ordering::Relaxed) >= 3, "it went on before");
        // The connection can be used again.
        assert_eq!(reader.read(|s| counts_to(s, 100_000))?, [100_000]);
        Ok(())
    }

    #[test]
    fn a_read_that_nobody_waits_for_does_not_start() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path().join("space"))?;
        let mut reader = store.reader()?;
        let read = read_unless(|| true, || reader.read(|_| Ok(())));
        assert!(is_interrupted(&read), "{read:?}");
        reader.read(|_| Ok(()))
    }

    #[test]
    fn only_the_work_that_the_question_is_about_asks_it() {
        let unwanted = Arc::new(AtomicBool::new(true));
        let answer = unwanted.clone();
        read_unless(
            move || answer.load(Ordering::Relaxed),
            || {
                assert!(is_unwanted());
                assert!(!work_to_end(is_unwanted));
                assert!(is_unwanted());
                let question = asked();
                std::thread::scope(|threads| {
                    threads.spawn(|| {
                        assert!(!is_unwanted());
                        assert!(question.during(is_unwanted));
                        assert!(!is_unwanted());
                    });
                });
                unwanted.store(false, Ordering::Relaxed);
                assert!(!is_unwanted());
                unwanted.store(true, Ordering::Relaxed);
            },
        );
        assert!(!is_unwanted());
    }
}
