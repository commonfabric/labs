//! Calls this space made into another space and has not settled.
//!
//! The commit that makes a call writes its row, and the batch that records the
//! call's outcome removes it (XSPACE-10). A row that is still here when the
//! space opens is delivered again.

use crate::{
    binding::{Database, Error, Result, Snapshot, Writer},
    events::PrincipalId,
};

/// The event that made a call, as its client resends or queries it.
#[derive(Clone, Copy)]
pub struct Cause<'a> {
    pub principal: PrincipalId,
    /// The hash of the event's target.
    pub target: &'a [u8; 32],
    pub event: &'a [u8],
}

/// A call without a recorded outcome.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PendingCall {
    /// Never reused in one generation of the space.
    pub sequence: u64,
    pub destination: [u8; 32],
    /// The host's encoding of everything delivery needs.
    pub record: Vec<u8>,
}

const TABLE: &str = "CREATE TABLE IF NOT EXISTS outgoing_calls(
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, principal BLOB NOT NULL,
    target BLOB NOT NULL, event BLOB NOT NULL, destination BLOB NOT NULL,
    record BLOB NOT NULL, UNIQUE(principal, target, event))";

fn exists(db: &Database) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='outgoing_calls'",
            [],
            |_| Ok(()),
        )?
        .is_empty())
}

/// Records a call and returns its sequence, or `None` if `limit` calls of the
/// same principal already wait for an outcome from `destination`.
pub fn insert(
    writer: &Writer<'_>,
    cause: Cause<'_>,
    destination: &[u8; 32],
    record: &[u8],
    limit: usize,
) -> Result<Option<u64>> {
    writer.write_op(|db| {
        db.batch(TABLE)?;
        let waiting: usize = db
            .query(
                "SELECT count(*) FROM outgoing_calls WHERE principal=? AND destination=?",
                [cause.principal.0.as_slice(), destination.as_slice()],
                |r| r.get(0),
            )?
            .pop()
            .ok_or(Error::Format("Missing call count"))?;
        if waiting >= limit {
            return Ok(None);
        }
        db.execute(
            "INSERT INTO outgoing_calls(principal, target, event, destination, record)
             VALUES (?, ?, ?, ?, ?)",
            rusqlite::params![
                cause.principal.0.as_slice(),
                cause.target.as_slice(),
                cause.event,
                destination.as_slice(),
                record
            ],
        )?;
        find(db, cause)
    })
}

/// Removes a call whose outcome the same transaction records.
pub fn remove(writer: &Writer<'_>, sequence: u64) -> Result<()> {
    writer.write_op(|db| {
        if exists(db)? {
            db.execute("DELETE FROM outgoing_calls WHERE sequence=?", [sequence])?;
        }
        Ok(())
    })
}

fn find(db: &Database, cause: Cause<'_>) -> Result<Option<u64>> {
    Ok(db
        .query(
            "SELECT sequence FROM outgoing_calls WHERE principal=? AND target=? AND event=?",
            rusqlite::params![
                cause.principal.0.as_slice(),
                cause.target.as_slice(),
                cause.event
            ],
            |r| r.get(0),
        )?
        .pop())
}

/// The sequence of the call that `cause` made, while it waits for an outcome.
pub fn waiting(snapshot: &Snapshot<'_>, cause: Cause<'_>) -> Result<Option<u64>> {
    let db = snapshot.db();
    if !exists(db)? {
        return Ok(None);
    }
    find(db, cause)
}

/// An owned [`Cause`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Waiting {
    pub principal: PrincipalId,
    pub target: [u8; 32],
    pub event: Vec<u8>,
}

/// The event behind every call that waits.
pub fn causes(snapshot: &Snapshot<'_>) -> Result<Vec<Waiting>> {
    let db = snapshot.db();
    if !exists(db)? {
        return Ok(vec![]);
    }
    db.query(
        "SELECT principal, target, event FROM outgoing_calls ORDER BY sequence",
        [],
        |r| {
            Ok(Waiting {
                principal: PrincipalId(r.get(0)?),
                target: r.get(1)?,
                event: r.get(2)?,
            })
        },
    )
}

/// The spaces that calls wait for, each with who made the calls.
pub fn routes(snapshot: &Snapshot<'_>) -> Result<Vec<([u8; 32], PrincipalId)>> {
    let db = snapshot.db();
    if !exists(db)? {
        return Ok(vec![]);
    }
    db.query(
        "SELECT DISTINCT destination, principal FROM outgoing_calls
         ORDER BY destination, principal",
        [],
        |r| Ok((r.get(0)?, PrincipalId(r.get(1)?))),
    )
}

/// The oldest call by `principal` that waits for `destination`.
pub fn next(
    snapshot: &Snapshot<'_>,
    destination: &[u8; 32],
    principal: PrincipalId,
) -> Result<Option<PendingCall>> {
    let db = snapshot.db();
    if !exists(db)? {
        return Ok(None);
    }
    Ok(db
        .query(
            "SELECT sequence, destination, record FROM outgoing_calls
             WHERE destination=? AND principal=? ORDER BY sequence LIMIT 1",
            [destination.as_slice(), principal.0.as_slice()],
            |r| {
                Ok(PendingCall {
                    sequence: r.get(0)?,
                    destination: r.get(1)?,
                    record: r.get(2)?,
                })
            },
        )?
        .pop())
}
