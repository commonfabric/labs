//! Internal reviewed-snapshot storage.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::json;
use sha2::{Digest, Sha256};

pub mod journal;

const MAX_IDENTIFIER_BYTES: usize = 1024;
const MAX_POSITIONS: usize = 64;
const MAX_SNAPSHOT_BYTES: usize = 256 * 1024;

pub type Nonce = [u8; 32];
pub type Hash = [u8; 32];

#[derive(Debug)]
pub enum Error {
    Database(rusqlite::Error),
    Refused,
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(error) => write!(formatter, "Review storage failed: {error}"),
            Self::Refused => formatter.write_str("Review refused"),
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Database(error)
    }
}

/// Exact repository identities associated with one materialized review.
pub struct Binding<'a> {
    pub principal: &'a str,
    pub workload: &'a str,
    pub instance: &'a str,
    pub row: Option<&'a str>,
    pub plan: Hash,
    pub template: Hash,
    pub action: &'a str,
    pub positions: &'a BTreeMap<String, u64>,
}

impl Binding<'_> {
    fn encode(&self) -> Result<String, Error> {
        let mut identifiers = [self.principal, self.workload, self.instance, self.action]
            .into_iter()
            .chain(self.row)
            .chain(self.positions.keys().map(String::as_str));
        if self.positions.is_empty()
            || self.positions.len() > MAX_POSITIONS
            || identifiers
                .any(|identifier| identifier.is_empty() || identifier.len() > MAX_IDENTIFIER_BYTES)
        {
            return Err(Error::Refused);
        }
        Ok(json!({
            "principal": self.principal,
            "workload": self.workload,
            "instance": self.instance,
            "row": self.row,
            "plan": self.plan,
            "template": self.template,
            "action": self.action,
            "positions": self.positions,
        })
        .to_string())
    }
}

pub fn install(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS row_review_claims (
            nonce BLOB PRIMARY KEY CHECK(length(nonce) = 32),
            binding TEXT,
            digest BLOB,
            snapshot BLOB,
            CHECK((binding IS NULL AND digest IS NULL AND snapshot IS NULL)
                OR (binding IS NOT NULL AND digest IS NOT NULL AND length(digest) = 32
                    AND snapshot IS NOT NULL AND length(snapshot) BETWEEN 1 AND 262144))
        ) STRICT, WITHOUT ROWID",
    )?;
    Ok(())
}

fn hash(snapshot: &[u8]) -> Hash {
    Sha256::digest(snapshot).into()
}

/// Record bytes from the server's canonical labeled review materializer.
/// The caller supplies a fresh unpredictable nonce.
pub fn record(
    tx: &Transaction<'_>,
    nonce: Nonce,
    binding: &Binding<'_>,
    canonical_snapshot: &[u8],
) -> Result<Hash, Error> {
    if canonical_snapshot.is_empty() || canonical_snapshot.len() > MAX_SNAPSHOT_BYTES {
        return Err(Error::Refused);
    }
    let digest = hash(canonical_snapshot);
    let inserted = tx.execute(
        "INSERT INTO row_review_claims VALUES (?1, ?2, ?3, ?4) ON CONFLICT(nonce) DO NOTHING",
        params![nonce, binding.encode()?, digest, canonical_snapshot],
    )?;
    if inserted != 1 {
        return Err(Error::Refused);
    }
    Ok(digest)
}

/// Stored target and materialized review. This value carries no admission authority.
#[derive(Debug, PartialEq, Eq)]
pub struct RecordedReview {
    pub workload: String,
    pub instance: String,
    pub row: Option<String>,
    pub snapshot: Vec<u8>,
}

/// Consume a matching record within the caller's handler transaction.
/// Signature, position, and policy checks are separate prerequisites.
fn consume(
    tx: &Transaction<'_>,
    nonce: Nonce,
    signed_binding: &Binding<'_>,
    signed_digest: Hash,
) -> Result<RecordedReview, Error> {
    let stored = tx
        .query_row(
            "SELECT json_extract(binding, '$.workload'), json_extract(binding, '$.instance'),
                    json_extract(binding, '$.row'), snapshot FROM row_review_claims
             WHERE nonce = ?1 AND binding = ?2 AND digest = ?3",
            params![nonce, signed_binding.encode()?, signed_digest],
            |row| {
                Ok(RecordedReview {
                    workload: row.get(0)?,
                    instance: row.get(1)?,
                    row: row.get(2)?,
                    snapshot: row.get(3)?,
                })
            },
        )
        .optional()?
        .ok_or(Error::Refused)?;
    if hash(&stored.snapshot) != signed_digest {
        return Err(Error::Refused);
    }
    let consumed = tx.execute(
        "UPDATE row_review_claims SET binding = NULL, digest = NULL, snapshot = NULL
         WHERE nonce = ?1 AND snapshot IS NOT NULL",
        [nonce],
    )?;
    if consumed != 1 {
        return Err(Error::Refused);
    }
    Ok(stored)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIRST: Nonce = [1; 32];
    const SECOND: Nonce = [2; 32];
    const SNAPSHOT: &[u8] = br#"{"holes":[{"label":"public","value":"Identical"}]}"#;

    fn binding(positions: &BTreeMap<String, u64>) -> Binding<'_> {
        Binding {
            principal: "actor-1",
            workload: "workshop-ledger",
            instance: "notebook-1",
            row: Some("item-1"),
            plan: [3; 32],
            template: [4; 32],
            action: "reviewed-edit",
            positions,
        }
    }

    #[test]
    fn equal_disclosures_cannot_transfer_between_rows_or_patterns() {
        let mut db = Connection::open_in_memory().unwrap();
        install(&db).unwrap();
        let tx = db.transaction().unwrap();
        let positions = BTreeMap::from([("local".into(), 19)]);
        let moved = BTreeMap::from([("local".into(), 20)]);
        let row = binding(&positions);
        let other = Binding {
            workload: "photo-notebook",
            row: Some("item-2"),
            ..binding(&positions)
        };
        let digest = record(&tx, FIRST, &row, SNAPSHOT).unwrap();
        assert_eq!(record(&tx, SECOND, &other, SNAPSHOT).unwrap(), digest);
        assert!(matches!(
            record(&tx, FIRST, &row, b"changed"),
            Err(Error::Refused)
        ));
        for substituted in [
            Binding {
                row: Some("item-2"),
                ..binding(&positions)
            },
            Binding {
                row: None,
                ..binding(&positions)
            },
            Binding {
                workload: "photo-notebook",
                ..binding(&positions)
            },
            Binding {
                instance: "notebook-2",
                ..binding(&positions)
            },
            Binding {
                principal: "actor-2",
                ..binding(&positions)
            },
            Binding {
                template: [5; 32],
                ..binding(&positions)
            },
            Binding {
                plan: [6; 32],
                ..binding(&positions)
            },
            Binding {
                action: "reviewed-delete",
                ..binding(&positions)
            },
            Binding {
                positions: &moved,
                ..binding(&positions)
            },
        ] {
            assert!(matches!(
                consume(&tx, FIRST, &substituted, digest),
                Err(Error::Refused)
            ));
        }
        assert!(matches!(
            consume(&tx, FIRST, &row, [0; 32]),
            Err(Error::Refused)
        ));
        assert_eq!(
            consume(&tx, FIRST, &row, digest).unwrap(),
            RecordedReview {
                workload: row.workload.into(),
                instance: row.instance.into(),
                row: row.row.map(str::to_owned),
                snapshot: SNAPSHOT.to_vec(),
            }
        );
        let stored = consume(&tx, SECOND, &other, digest).unwrap();
        assert_eq!(stored.workload, other.workload);
        assert_eq!(stored.row.as_deref(), other.row);
    }

    #[test]
    fn rollback_keeps_claim_available_and_commit_prevents_replay_after_reopen() {
        let path =
            std::env::temp_dir().join(format!("core-reviews-{}.sqlite", uuid::Uuid::new_v4()));
        let positions = BTreeMap::from([("local".into(), 19)]);
        let row = binding(&positions);
        let mut db = Connection::open(&path).unwrap();
        install(&db).unwrap();
        db.execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE edits (target TEXT)")
            .unwrap();
        let tx = db.transaction().unwrap();
        let digest = record(&tx, FIRST, &row, SNAPSHOT).unwrap();
        tx.commit().unwrap();

        for should_commit in [false, true] {
            let tx = db.transaction().unwrap();
            let stored = consume(&tx, FIRST, &row, digest).unwrap();
            tx.execute("INSERT INTO edits VALUES (?1)", [stored.row])
                .unwrap();
            if should_commit {
                tx.commit().unwrap();
            } else {
                tx.rollback().unwrap();
            }
        }
        drop(db);

        let mut db = Connection::open(&path).unwrap();
        let tx = db.transaction().unwrap();
        assert!(matches!(
            consume(&tx, FIRST, &row, digest),
            Err(Error::Refused)
        ));
        assert!(matches!(
            record(&tx, FIRST, &row, SNAPSHOT),
            Err(Error::Refused)
        ));
        let count: i64 = tx
            .query_row(
                "SELECT count(*) FROM edits WHERE target = 'item-1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
        tx.rollback().unwrap();
        drop(db);
        std::fs::remove_file(path).unwrap();
    }
}
