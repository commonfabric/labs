//! Transactional source feed and target admission receipts for public rules.

use commonfabric_core_kernel::Label;
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};
use sha2::{Digest, Sha256};

pub const MAX_HOPS: u32 = 8;
type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    Database(rusqlite::Error),
    Scope,
    HopBound,
    RetryCollision,
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(error) => write!(formatter, "Public rule storage failed: {error}"),
            Self::Scope => formatter.write_str("Invalid public rule scope"),
            Self::HopBound => formatter.write_str("Public rule hop bound exceeded"),
            Self::RetryCollision => {
                formatter.write_str("Public rule retry disagrees with the retained outcome")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Change {
    pub source: String,
    pub position: i64,
    pub ordinal: u32,
    pub target: String,
    pub operation: String,
    pub actor: String,
    pub hops: u32,
    pub payload: Vec<u8>,
}

pub fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_public_feed (
            source TEXT NOT NULL, position INTEGER NOT NULL, ordinal INTEGER NOT NULL,
            target TEXT NOT NULL, operation TEXT NOT NULL, actor TEXT NOT NULL,
            hops INTEGER NOT NULL, payload BLOB NOT NULL, outcome BLOB,
            PRIMARY KEY(source,position,ordinal)
         ) STRICT, WITHOUT ROWID;
         CREATE INDEX IF NOT EXISTS row_public_pending ON row_public_feed(source,position,ordinal)
           WHERE outcome IS NULL;
         CREATE INDEX IF NOT EXISTS row_public_pending_operation
           ON row_public_feed(source,operation,position,ordinal) WHERE outcome IS NULL;
         CREATE TABLE IF NOT EXISTS row_public_inbox (
            source TEXT NOT NULL, position INTEGER NOT NULL, ordinal INTEGER NOT NULL,
            digest BLOB NOT NULL, outcome BLOB NOT NULL,
            PRIMARY KEY(source,position,ordinal)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

impl Change {
    fn digest(&self) -> Vec<u8> {
        let mut digest = Sha256::new();
        digest.update(b"cf-row-public-cross-space-event-v1");
        for part in [
            self.source.as_bytes(),
            self.target.as_bytes(),
            self.operation.as_bytes(),
            self.actor.as_bytes(),
            self.payload.as_slice(),
        ] {
            digest.update((part.len() as u64).to_be_bytes());
            digest.update(part);
        }
        digest.update(self.position.to_be_bytes());
        digest.update(self.ordinal.to_be_bytes());
        digest.update(self.hops.to_be_bytes());
        digest.finalize().to_vec()
    }

    fn check(&self) -> Result<()> {
        if self.source.is_empty()
            || self.source == self.target
            || self.target.is_empty()
            || self.actor.is_empty()
            || self.operation.is_empty()
            || self.position <= 0
        {
            return Err(Error::Scope);
        }
        if !(1..=MAX_HOPS).contains(&self.hops) {
            return Err(Error::HopBound);
        }
        Ok(())
    }
}

/// Adds a pre-admitted public rule event to the source transaction that caused it.
/// The host supplies the configured rule target and source's durable position.
pub fn enqueue(tx: &Transaction<'_>, change: &Change, label: &Label) -> Result<()> {
    if label != &Label::default() {
        return Err(Error::Scope);
    }
    change.check()?;
    tx.execute(
        "INSERT INTO row_public_feed VALUES(?,?,?,?,?,?,?,?,NULL)",
        params![
            change.source,
            change.position,
            change.ordinal,
            change.target,
            change.operation,
            change.actor,
            change.hops,
            change.payload
        ],
    )?;
    Ok(())
}

fn change(row: &Row<'_>) -> rusqlite::Result<Change> {
    Ok(Change {
        source: row.get(0)?,
        position: row.get(1)?,
        ordinal: row.get(2)?,
        target: row.get(3)?,
        operation: row.get(4)?,
        actor: row.get(5)?,
        hops: row.get(6)?,
        payload: row.get(7)?,
    })
}

/// Reopens the source feed at its first unacknowledged event.
pub fn pending(db: &Connection, source: &str, limit: u32) -> Result<Vec<Change>> {
    Ok(db.prepare_cached(
        "SELECT source,position,ordinal,target,operation,actor,hops,payload FROM row_public_feed
         WHERE source=? AND outcome IS NULL ORDER BY position,ordinal LIMIT ?",
    )?.query_map(params![source, limit], change)?.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Reads the earliest pending position across the operations for one destination.
pub fn pending_for<'a>(
    db: &Connection,
    source: &str,
    operations: impl IntoIterator<Item = &'a str>,
) -> Result<Option<Change>> {
    let mut first = db.prepare_cached(
        "SELECT position,ordinal FROM row_public_feed
         WHERE source=?1 AND operation=?2 AND outcome IS NULL
         ORDER BY position,ordinal LIMIT 1",
    )?;
    let mut earliest: Option<(i64, u32)> = None;
    for operation in operations {
        let head = first
            .query_row([source, operation], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?;
        if let Some(head) = head {
            earliest = Some(earliest.map_or(head, |previous| previous.min(head)));
        }
    }
    let Some((position, ordinal)) = earliest else {
        return Ok(None);
    };
    Ok(Some(db.query_row(
        "SELECT source,position,ordinal,target,operation,actor,hops,payload FROM row_public_feed
         WHERE source=?1 AND position=?2 AND ordinal=?3 AND outcome IS NULL",
        params![source, position, ordinal],
        change,
    )?))
}

/// Seeks past an operation's entire backlog when finding the next operation.
pub fn next_pending_operation(
    db: &Connection,
    source: &str,
    after: &str,
) -> Result<Option<String>> {
    Ok(db
        .prepare_cached(
            "SELECT operation FROM row_public_feed
         WHERE source=?1 AND operation>?2 AND outcome IS NULL ORDER BY operation LIMIT 1",
        )?
        .query_row([source, after], |row| row.get(0))
        .optional()?)
}

/// Runs target admission with the ordinary target transaction and an authenticated
/// principal supplied by the host's configured rule. A typed refusal may be
/// returned as an outcome. An admission infrastructure error rolls back both
/// the target's writes and its receipt.
pub fn deliver(
    db: &mut Connection,
    target: &str,
    change: &Change,
    admit: impl FnOnce(&Transaction<'_>, &Change) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    if change.target != target {
        return Err(Error::Scope);
    }
    change.check()?;
    let tx = db.transaction()?;
    if let Some(outcome) = completed(&tx, change)? {
        return Ok(outcome);
    }
    let outcome = admit(&tx, change)?;
    record_completion(&tx, change, &outcome)?;
    tx.commit()?;
    Ok(outcome)
}

/// Retrieves a durable target result by the full retry key and content digest.
pub fn completed(tx: &Transaction<'_>, change: &Change) -> Result<Option<Vec<u8>>> {
    change.check()?;
    let retained: Option<(Vec<u8>, Vec<u8>)> = tx.query_row(
        "SELECT digest,outcome FROM row_public_inbox WHERE source=? AND position=? AND ordinal=?",
        params![change.source, change.position, change.ordinal],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional()?;
    match retained {
        Some((stored, _)) if stored != change.digest() => Err(Error::RetryCollision),
        Some((_, outcome)) => Ok(Some(outcome)),
        None => Ok(None),
    }
}

/// Stores the outcome in the ordinary target admission transaction.
pub fn record_completion(tx: &Transaction<'_>, change: &Change, outcome: &[u8]) -> Result<()> {
    change.check()?;
    tx.execute(
        "INSERT INTO row_public_inbox VALUES(?,?,?,?,?)",
        params![
            change.source,
            change.position,
            change.ordinal,
            change.digest(),
            outcome
        ],
    )?;
    Ok(())
}

/// Records the acknowledged receipt only after the target transaction returns.
pub fn acknowledge(source: &Connection, change: &Change, outcome: &[u8]) -> Result<()> {
    let count = source.execute(
        "UPDATE row_public_feed SET outcome=?1 WHERE source=?2 AND position=?3 AND ordinal=?4
         AND target=?5 AND operation=?6 AND actor=?7 AND hops=?8 AND payload=?9
         AND (outcome IS NULL OR outcome=?1)",
        params![
            outcome,
            change.source,
            change.position,
            change.ordinal,
            change.target,
            change.operation,
            change.actor,
            change.hops,
            change.payload
        ],
    )?;
    if count != 1 {
        return Err(Error::RetryCollision);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::Atom;
    use std::path::PathBuf;

    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn open(path: PathBuf) -> Connection {
        let db = Connection::open(path).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
             CREATE TABLE IF NOT EXISTS fixture (body BLOB NOT NULL);",
        )
        .unwrap();
        install(&db).unwrap();
        db
    }

    fn admit(tx: &Transaction<'_>, change: &Change) -> Result<Vec<u8>> {
        if change.actor != "writer" {
            return Ok(b"refused".to_vec());
        }
        tx.execute("INSERT INTO fixture VALUES(?)", [&change.payload])?;
        Ok(b"applied".to_vec())
    }

    fn change() -> Change {
        Change {
            source: "first".into(),
            position: 1,
            ordinal: 1,
            target: "second".into(),
            operation: "copy".into(),
            actor: "writer".into(),
            hops: 1,
            payload: b"public".to_vec(),
        }
    }

    #[test]
    fn reopen_redelivers_once_through_target_admission_and_retains_exact_outcome() {
        let path = std::env::temp_dir().join(format!("row-feed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        let scratch = Scratch(path);
        let source_path = scratch.0.join("source.sqlite");
        let target_path = scratch.0.join("target.sqlite");
        let mut source = open(source_path.clone());
        let first = change();
        let mut denied = first.clone();
        denied.ordinal += 1;
        denied.actor = "reader".into();
        {
            let tx = source.transaction().unwrap();
            tx.execute("INSERT INTO fixture VALUES(?)", [&first.payload])
                .unwrap();
            enqueue(&tx, &first, &Label::default()).unwrap();
            enqueue(&tx, &denied, &Label::default()).unwrap();
            tx.commit().unwrap();
        }
        drop(source);

        let mut target = open(target_path.clone());
        assert_eq!(
            deliver(&mut target, "second", &first, admit).unwrap(),
            b"applied"
        );
        drop(target);
        let source = open(source_path);
        let mut target = open(target_path);
        assert_eq!(
            pending(&source, "first", 5).unwrap(),
            [first.clone(), denied.clone()]
        );
        let receipt = deliver(&mut target, "second", &first, |_, _| {
            panic!("duplicate application")
        })
        .unwrap();
        assert_eq!(receipt, b"applied");
        assert_eq!(
            deliver(&mut target, "second", &denied, admit).unwrap(),
            b"refused"
        );
        acknowledge(&source, &first, &receipt).unwrap();
        acknowledge(&source, &first, &receipt).unwrap();
        assert!(acknowledge(&source, &first, b"other").is_err());
        let mut changed = first.clone();
        changed.payload = b"different".to_vec();
        assert!(matches!(
            deliver(&mut target, "second", &changed, admit),
            Err(Error::RetryCollision)
        ));
        acknowledge(&source, &denied, b"refused").unwrap();
        assert!(pending(&source, "first", 5).unwrap().is_empty());
        assert_eq!(
            target
                .query_row("SELECT COUNT(*) FROM fixture", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn destination_head_preserves_ingress_and_ordinal_across_its_operations() {
        let mut db = Connection::open_in_memory().unwrap();
        install(&db).unwrap();
        let blocked = Change {
            operation: "blocked".into(),
            ..change()
        };
        let earlier = Change {
            position: 2,
            operation: "z-earlier".into(),
            ..change()
        };
        let same_position = Change {
            ordinal: 2,
            operation: "a-later".into(),
            ..earlier.clone()
        };
        let later = Change {
            position: 3,
            ..earlier.clone()
        };
        let tx = db.transaction().unwrap();
        for row in [&blocked, &earlier, &same_position, &later] {
            enqueue(&tx, row, &Label::default()).unwrap();
        }
        tx.commit().unwrap();

        let head = || pending_for(&db, "first", ["a-later", "z-earlier"]).unwrap();
        assert_eq!(head(), Some(earlier.clone()));
        acknowledge(&db, &earlier, b"first").unwrap();
        assert_eq!(head(), Some(same_position.clone()));
        acknowledge(&db, &same_position, b"second").unwrap();
        assert_eq!(head(), Some(later));
        assert_eq!(
            pending_for(&db, "first", ["blocked"]).unwrap(),
            Some(blocked)
        );
        assert_eq!(
            next_pending_operation(&db, "first", "a-later")
                .unwrap()
                .as_deref(),
            Some("blocked")
        );
    }

    #[test]
    fn private_and_over_limit_events_are_refused_and_target_errors_rollback() {
        let mut db = Connection::open_in_memory().unwrap();
        install(&db).unwrap();
        db.execute("CREATE TABLE fixture(body BLOB)", []).unwrap();
        let first = change();
        let tx = db.transaction().unwrap();
        let private = Label {
            confidentiality: vec![vec![Atom::User("writer".into())]],
            integrity: vec![],
        };
        assert!(matches!(enqueue(&tx, &first, &private), Err(Error::Scope)));
        let mut over = first.clone();
        over.hops = MAX_HOPS + 1;
        assert!(matches!(
            enqueue(&tx, &over, &Label::default()),
            Err(Error::HopBound)
        ));
        tx.commit().unwrap();
        assert!(pending(&db, "first", 5).unwrap().is_empty());
        assert!(
            deliver(&mut db, "second", &first, |tx, change| {
                admit(tx, change)?;
                Err(Error::Scope)
            })
            .is_err()
        );
        assert_eq!(
            db.query_row("SELECT COUNT(*) FROM fixture", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            deliver(&mut db, "second", &first, admit).unwrap(),
            b"applied"
        );
    }
}
