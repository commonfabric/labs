//! External tombstones for locally committed review consumption.

use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use super::{Binding, Error, Hash, Nonce, RecordedReview, consume};

pub fn install_schema(journal: &Connection) -> Result<(), Error> {
    journal.execute_batch(
        "PRAGMA synchronous=FULL;
         PRAGMA fullfsync=ON;
         CREATE TABLE IF NOT EXISTS review_journal (
             store_id TEXT NOT NULL,
             nonce BLOB NOT NULL CHECK(length(nonce) = 32),
             PRIMARY KEY(store_id, nonce)
         ) STRICT, WITHOUT ROWID",
    )?;
    Ok(())
}

/// Recover an internally enabled store before admitting any reads or writes.
pub fn reopen(primary: &Connection, journal: &mut Connection, store_id: &str) -> Result<(), Error> {
    let has_table = |db: &Connection, name: &str| {
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1)",
            [name],
            |row| row.get::<_, bool>(0),
        )
    };
    let primary_enabled = has_table(primary, "row_review_claims")?;
    let journal_enabled = has_table(journal, "review_journal")?;
    match (primary_enabled, journal_enabled) {
        (false, false) => Ok(()),
        (true, true) => checkpoint(primary, journal, store_id),
        _ => Err(Error::Refused),
    }
}

/// Repair a commit interrupted before checkpointing. The caller holds the
/// same exclusive host writer fence used for stopped restore. A journal ahead
/// of the primary requires explicit restore reconciliation.
fn checkpoint(primary: &Connection, journal: &mut Connection, store_id: &str) -> Result<(), Error> {
    let journal_tx = journal.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut existing = journal_tx.prepare("SELECT nonce FROM review_journal WHERE store_id=?1")?;
    let mut has = primary.prepare(
        "SELECT EXISTS(SELECT 1 FROM row_review_claims WHERE nonce=?1 AND snapshot IS NULL)",
    )?;
    let mut distinct = existing.query([store_id])?;
    while let Some(row) = distinct.next()? {
        let nonce: Nonce = row.get(0)?;
        if !has.query_row([nonce], |row| row.get::<_, bool>(0))? {
            return Err(Error::Refused);
        }
    }
    drop(distinct);
    drop(existing);

    let mut consumed =
        primary.prepare("SELECT nonce FROM row_review_claims WHERE snapshot IS NULL")?;
    let mut rows = consumed.query([])?;
    while let Some(row) = rows.next()? {
        let nonce: Nonce = row.get(0)?;
        append(&journal_tx, store_id, nonce)?;
    }
    journal_tx.commit()?;
    Ok(())
}

fn append(journal: &Connection, store_id: &str, nonce: Nonce) -> Result<(), Error> {
    journal.execute(
        "INSERT INTO review_journal VALUES (?1, ?2) ON CONFLICT DO NOTHING",
        params![store_id, nonce],
    )?;
    Ok(())
}

/// Commit a checked claim and its local update together. Under the writer
/// fence, the caller must checkpoint at open and recover before serving again
/// on error. A journal error can follow an already committed primary update.
pub fn commit<T>(
    primary: &mut Connection,
    journal: &mut Connection,
    store_id: &str,
    nonce: Nonce,
    binding: &Binding<'_>,
    digest: Hash,
    apply: impl FnOnce(&Transaction<'_>, RecordedReview) -> Result<T, Error>,
) -> Result<T, Error> {
    let tx = primary.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let stored = consume(&tx, nonce, binding, digest)?;
    let result = apply(&tx, stored)?;
    tx.commit()?;
    append(journal, store_id, nonce)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::process::Command;

    use super::*;

    fn binding(positions: &BTreeMap<String, u64>) -> Binding<'_> {
        Binding {
            principal: "alice",
            workload: "receipt-notebook",
            instance: "ledger",
            row: Some("row-a"),
            plan: [1; 32],
            template: [2; 32],
            action: "edit",
            positions,
        }
    }

    #[test]
    fn child_primary_commit_without_journal_ack() {
        let Some(directory) = std::env::var_os("CF_REVIEW_CRASH_TEST") else {
            return;
        };
        let mut primary = Connection::open(Path::new(&directory).join("primary.sqlite")).unwrap();
        let positions = BTreeMap::from([("local".into(), 1)]);
        let tx = primary.transaction().unwrap();
        consume(
            &tx,
            [2; 32],
            &binding(&positions),
            super::super::hash(b"Review"),
        )
        .unwrap();
        tx.execute("INSERT INTO writes VALUES ('child')", [])
            .unwrap();
        tx.commit().unwrap();
        // Exit after the primary commit and before the writer can publish or checkpoint.
        std::process::exit(71);
    }

    #[test]
    fn process_exit_recovers_external_consumption_without_reapplying_write() {
        let directory =
            std::env::temp_dir().join(format!("core-review-journal-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let path = directory.join("primary.sqlite");
        let mut primary = Connection::open(&path).unwrap();
        let mut journal =
            Connection::open(directory.join("primary.sqlite.restore.sqlite")).unwrap();
        primary
            .execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE writes (origin TEXT)")
            .unwrap();
        super::super::install(&primary).unwrap();
        install_schema(&journal).unwrap();
        let positions = BTreeMap::from([("local".into(), 1)]);
        let bound = binding(&positions);
        let tx = primary.transaction().unwrap();
        let digest = super::super::record(&tx, [1; 32], &bound, b"Review").unwrap();
        super::super::record(&tx, [2; 32], &bound, b"Review").unwrap();
        tx.commit().unwrap();

        reopen(&primary, &mut journal, "store").unwrap();
        commit(
            &mut primary,
            &mut journal,
            "store",
            [1; 32],
            &bound,
            digest,
            |tx, _| {
                tx.execute("INSERT INTO writes VALUES ('parent')", [])?;
                Ok(())
            },
        )
        .unwrap();
        drop(primary);

        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "reviews::journal::tests::child_primary_commit_without_journal_ack",
            ])
            .env("CF_REVIEW_CRASH_TEST", &directory)
            .status()
            .unwrap();
        assert_eq!(child.code(), Some(71));
        let mut primary = Connection::open(&path).unwrap();
        let count =
            |db: &Connection, sql: &str| db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
        assert_eq!(count(&journal, "SELECT count(*) FROM review_journal"), 1);
        reopen(&primary, &mut journal, "store").unwrap();
        reopen(&primary, &mut journal, "store").unwrap();
        assert_eq!(count(&journal, "SELECT count(*) FROM review_journal"), 2);
        assert!(matches!(
            commit(
                &mut primary,
                &mut journal,
                "store",
                [2; 32],
                &bound,
                digest,
                |_, _| { panic!("replay reached the update") }
            ),
            Err::<(), _>(Error::Refused)
        ));
        assert_eq!(count(&primary, "SELECT count(*) FROM writes"), 2);
        drop(primary);
        drop(journal);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
