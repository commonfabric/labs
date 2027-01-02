//! Ends a read that a commit must not wait for.

#![forbid(unsafe_code)]

use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use super::{Error, Result, read_unless};

/// Runs `read`, and ends it as [`read_unless`] does once a commit has set
/// `ended`. The result is then [`Error::ReadEnded`], whatever `read` made of the errors.
pub(super) fn read_until<T>(ended: &Arc<AtomicBool>, read: impl FnOnce() -> T) -> Result<T> {
    let flag = ended.clone();
    let value = read_unless(move || flag.load(Ordering::Relaxed), read);
    if ended.load(Ordering::Relaxed) {
        return Err(Error::ReadEnded);
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::{
        super::{Error, Snapshot, Store, asked, is_unwanted, work_to_end},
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
