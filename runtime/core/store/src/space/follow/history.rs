//! FOLLOW-46 replays a trusted directory history over an older database
//! of the same space. Row recovery never writes these relations.

use super::*;
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct FollowHistory {
    origin: Hash,
    changes: Vec<Change>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) enum Change {
    Follow {
        id: Hash,
        origin: Origin,
        target: Target,
        settings: Settings,
    },
    Withdraw(LineageId),
    Standing {
        origin: Origin,
        scope: StandingScope,
        settings: Settings,
    },
    WithdrawStanding,
    Replacement(Hash),
    Upgrade(#[serde(with = "serde_bytes")] Vec<u8>),
}

impl Store {
    /// Exports the committed follow log for trusted backup coordination.
    pub fn follow_history(&self) -> Result<FollowHistory> {
        let db = self.db();
        let mut changes = vec![];
        db.scan(
            "SELECT l.sequence,l.change,u.statement FROM follow_log l
          LEFT JOIN upgrade_records u USING(sequence) ORDER BY l.sequence",
            [],
            |row| {
                if row.get::<_, usize>(0)? != changes.len() + 1 {
                    return Err(Error::Format("Incomplete follow history"));
                }
                changes.push(
                    match (
                        row.get::<_, Option<Vec<u8>>>(1)?,
                        row.get::<_, Option<Vec<u8>>>(2)?,
                    ) {
                        (Some(bytes), None) => decode(&bytes)?,
                        (None, Some(bytes)) => Change::Upgrade(bytes),
                        _ => return Err(Error::Format("Invalid follow history")),
                    },
                );
                Ok(true)
            },
        )?;
        Ok(FollowHistory {
            origin: Sha256::digest(db.identity()?.instance_id).into(),
            changes,
        })
    }

    /// Rejects foreign, divergent and shorter histories before any writes.
    pub fn restore_follows(&mut self, history: &FollowHistory) -> Result<()> {
        let current = self.follow_history()?;
        if history.origin != current.origin || !history.changes.starts_with(&current.changes) {
            return Err(Error::Format("Conflicting follow history"));
        }
        self.write(|writer| {
            writer.write_op(|db| {
                for change in &history.changes[current.changes.len()..] {
                    if let Change::Upgrade(bytes) = change {
                        let signed = SignedStatement::decode(bytes)
                            .map_err(|_| Error::Format("Invalid restored record"))?;
                        let Statement::Upgrade(record) = &signed.statement else {
                            return Err(Error::Format("Expected restored upgrade"));
                        };
                        verify_statement(&signed, None, &record.server, 0).map_err(|_| {
                            if commonfabric_core_identity::releases::signed_old_style(&signed) {
                                commonfabric_core_identity::warn_old_style(
                                    "a restored upgrade record",
                                );
                            }
                            Error::Format("Invalid restored signature")
                        })?;
                        // Replaying an older backup consumes this once, in
                        // the same transaction as the restored schema.
                        db.batch(
                            "CREATE TABLE IF NOT EXISTS pending_release_restore(
                            digest BLOB PRIMARY KEY) WITHOUT ROWID",
                        )?;
                        db.execute(
                            "INSERT INTO pending_release_restore VALUES(?)",
                            [signed
                                .digest()
                                .map_err(|_| Error::Format("Invalid restored digest"))?],
                        )?;
                    }
                    append(db, change.clone())?;
                }
                Ok(())
            })
        })
    }
}

pub(super) fn next(db: &Database) -> Result<u64> {
    db.query(
        "SELECT COALESCE(MAX(sequence),0)+1 FROM follow_log",
        [],
        |r| r.get(0),
    )?
    .pop()
    .ok_or(Error::Format("Missing follow sequence"))
}

pub(super) fn append(db: &Database, change: Change) -> Result<()> {
    apply(db, next(db)?, change)
}

pub(super) fn apply(db: &Database, seq: u64, change: Change) -> Result<()> {
    let detail = if matches!(change, Change::Upgrade(_)) {
        None
    } else {
        Some(encode(&change)?)
    };
    db.execute("INSERT INTO follow_log VALUES (?,?)", params![seq, detail])?;
    let written = match change {
        Change::Follow {
            id,
            origin,
            target,
            settings,
        } => {
            db.execute(
                "UPDATE follows SET active=0 WHERE lineage=? AND active=1",
                [target.lineage],
            )?;
            db.execute(
                "INSERT INTO follows VALUES (?,?,?,?,?,?,?,?,NULL,1,0,?)",
                params![
                    id,
                    target.lineage,
                    target.source_space,
                    target.publisher.0,
                    origin.owner.0,
                    origin.recorded_at_ms,
                    encode(&(origin.delegate, origin.position, settings))?,
                    0u64.to_be_bytes(),
                    seq
                ],
            )?
        }
        Change::Standing {
            origin,
            scope,
            settings,
        } => {
            db.execute("UPDATE standing_follows SET active=0 WHERE active=1", [])?;
            db.execute(
                "INSERT INTO standing_follows VALUES (?,?,?,?,?,?,1)",
                params![
                    seq,
                    scope.publisher.map(|p| p.0),
                    scope.source_space,
                    origin.owner.0,
                    origin.recorded_at_ms,
                    encode(&(origin.delegate, origin.position, settings))?
                ],
            )?
        }
        Change::Withdraw(lineage) => db.execute(
            "UPDATE follows SET active=0 WHERE lineage=? AND active=1",
            [lineage],
        )?,
        Change::WithdrawStanding => {
            db.execute("UPDATE standing_follows SET active=0 WHERE active=1", [])?
        }
        Change::Replacement(id) => db.execute(
            "UPDATE follows SET replacement_applied=1
            WHERE follow_id=? AND active=1 AND replacement_applied=0",
            [id],
        )?,
        Change::Upgrade(bytes) => {
            let record = SignedStatement::decode(&bytes)
                .map_err(|_| Error::Format("Invalid upgrade record"))?;
            let Statement::Upgrade(u) = record.statement else {
                return Err(Error::Format("Expected upgrade record"));
            };
            genesis::check_space(db, u.space.digest())?;
            // Big-endian BLOB order covers the complete unsigned range.
            let n = u.number.to_be_bytes();
            db.execute(
                "INSERT INTO upgrade_records VALUES (?,?,?,?)",
                params![seq, u.follow_id, n, bytes],
            )?;
            db.execute(
                "UPDATE follows SET installed_number=?1,installed_digest=?2
                WHERE follow_id=?3 AND lineage=?4 AND owner=?5 AND publisher=?6
                AND active=1 AND installed_number < ?1",
                params![
                    n,
                    u.release_digest,
                    u.follow_id,
                    u.lineage,
                    u.owner.digest(),
                    u.publisher.digest()
                ],
            )?
        }
    };
    if written != 1 {
        return Err(Error::Format("Invalid follow transition"));
    }
    Ok(())
}
