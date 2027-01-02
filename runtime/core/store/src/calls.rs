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
    /// Position in the event's consecutive sequence of calls.
    pub ordinal: u64,
    pub destination: [u8; 32],
    /// The host's encoding of everything delivery needs.
    pub record: Vec<u8>,
    /// The limits that the session which made the call had, with their name.
    pub limits: Option<([u8; 32], Vec<u8>)>,
}

const TABLE: &str = "CREATE TABLE IF NOT EXISTS outgoing_calls(
    sequence INTEGER PRIMARY KEY AUTOINCREMENT, principal BLOB NOT NULL,
    target BLOB NOT NULL, event BLOB NOT NULL, destination BLOB NOT NULL,
    record BLOB NOT NULL, ordinal INTEGER NOT NULL DEFAULT 0,
    UNIQUE(principal, target, event, ordinal))";

/// The reviewed presses whose events made a call. An older backup of the space
/// does not have the row, and nobody can use such a review there: its evidence
/// counts only in the session that asked for it, which a restore ends.
const REVIEWS: &str = "CREATE TABLE IF NOT EXISTS outgoing_reviews(
    review BLOB PRIMARY KEY, sequence INTEGER NOT NULL) WITHOUT ROWID";

/// The limits with which calls run. An older server does not know the
/// table. It can leave a row behind, which no other call can take for its own.
const LIMITS: &str = "CREATE TABLE IF NOT EXISTS outgoing_limits(
    sequence INTEGER PRIMARY KEY, name BLOB NOT NULL, limits BLOB NOT NULL)";

fn exists(db: &Database, table: &str) -> Result<bool> {
    let found = "SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?";
    Ok(!db.query(found, [table], |_| Ok(()))?.is_empty())
}

fn numbered(db: &Database) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM pragma_table_info('outgoing_calls') WHERE name='ordinal'",
            [],
            |_| Ok(()),
        )?
        .is_empty())
}

/// Rebuilds the unique key in the caller's transaction. A deleted sequence
/// can still identify a delivered call, a review or a session's limits.
fn prepare(db: &Database) -> Result<()> {
    db.batch(TABLE)?;
    // CREATE has checked the schema in this write transaction. Inspect the
    // column names SQLite gives a fresh statement without scanning the table.
    let numbered = db.run(|connection| {
        let columns = connection.prepare("SELECT * FROM outgoing_calls")?;
        Ok(columns.column_names().any(|name| name == "ordinal"))
    })?;
    if !numbered {
        db.batch("ALTER TABLE outgoing_calls RENAME TO unnumbered_calls")?;
        db.batch(TABLE)?;
        db.batch(
            "INSERT INTO outgoing_calls(sequence, principal, target, event, destination, record)
            SELECT sequence, principal, target, event, destination, record FROM unnumbered_calls;
            UPDATE sqlite_sequence SET seq=max(seq,coalesce(
                (SELECT seq FROM sqlite_sequence WHERE name='unnumbered_calls'),0))
                WHERE name='outgoing_calls';
            DROP TABLE unnumbered_calls;",
        )?;
    }
    Ok(())
}

/// Records a call and returns its sequence. `review` identifies the reviewed
/// press that its event used, which can cause one call only. `limits` is what
/// the session that made it may do, with a name, if its person may do more.
pub fn insert(
    writer: &Writer<'_>,
    cause: Cause<'_>,
    ordinal: u64,
    destination: &[u8; 32],
    record: &[u8],
    review: Option<&[u8; 32]>,
    limits: Option<(&[u8; 32], &[u8])>,
) -> Result<u64> {
    writer.write_op(|db| {
        if ordinal == 0 {
            prepare(db)?;
        }
        let sequence = db.insert(
            "INSERT INTO outgoing_calls(principal, target, event, destination, record, ordinal)
             VALUES (?, ?, ?, ?, ?, ?)",
            rusqlite::params![
                cause.principal.0.as_slice(),
                cause.target.as_slice(),
                cause.event,
                destination.as_slice(),
                record,
                ordinal
            ],
        )?;
        let sequence =
            u64::try_from(sequence).map_err(|_| Error::Format("Invalid call sequence"))?;
        if let Some((name, limits)) = limits {
            db.batch(LIMITS)?;
            db.execute(
                "INSERT INTO outgoing_limits(sequence, name, limits) VALUES (?, ?, ?)",
                rusqlite::params![sequence, name.as_slice(), limits],
            )?;
        }
        if let Some(review) = review {
            db.batch(REVIEWS)?;
            db.execute(
                "INSERT INTO outgoing_reviews(review, sequence) VALUES (?, ?)",
                rusqlite::params![review.as_slice(), sequence],
            )?;
        }
        Ok(sequence)
    })
}

/// Removes a call whose outcome the same transaction records. Its review stays
/// used if `unknown` says that the outcome does not tell whether the verb ran.
pub fn remove(writer: &Writer<'_>, sequence: u64, unknown: bool) -> Result<()> {
    writer.write_op(|db| {
        if exists(db, "outgoing_calls")? {
            db.execute("DELETE FROM outgoing_calls WHERE sequence=?", [sequence])?;
        }
        if exists(db, "outgoing_limits")? {
            db.execute("DELETE FROM outgoing_limits WHERE sequence=?", [sequence])?;
        }
        if !unknown && exists(db, "outgoing_reviews")? {
            db.execute("DELETE FROM outgoing_reviews WHERE sequence=?", [sequence])?;
        }
        Ok(())
    })
}

/// Whether this review was used by a call that waits, or by one whose outcome is
/// not known. The policy plane records the review of a call that committed.
pub fn reviewed(snapshot: &Snapshot<'_>, review: &[u8; 32]) -> Result<bool> {
    let db = snapshot.db();
    if !exists(db, "outgoing_reviews")? {
        return Ok(false);
    }
    let found = "SELECT 1 FROM outgoing_reviews WHERE review=?";
    Ok(!db.query(found, [review.as_slice()], |_| Ok(()))?.is_empty())
}

fn find(db: &Database, cause: Cause<'_>) -> Result<Option<u64>> {
    let first = if numbered(db)? {
        "sequence-ordinal"
    } else {
        "sequence"
    };
    Ok(db
        .query(
            &format!("SELECT {first} FROM outgoing_calls WHERE principal=? AND target=? AND event=? LIMIT 1"),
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
    if !exists(db, "outgoing_calls")? {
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
    if !exists(db, "outgoing_calls")? {
        return Ok(vec![]);
    }
    db.query(
        "SELECT principal, target, event FROM outgoing_calls GROUP BY principal, target, event ORDER BY min(sequence)",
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
    if !exists(db, "outgoing_calls")? {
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
    if !exists(db, "outgoing_calls")? {
        return Ok(None);
    }
    let ordinal = if numbered(db)? { "ordinal" } else { "0" };
    let mut call = db
        .query(
            &format!(
                "SELECT sequence, destination, record, {ordinal} FROM outgoing_calls
             WHERE destination=? AND principal=? ORDER BY sequence LIMIT 1"
            ),
            [destination.as_slice(), principal.0.as_slice()],
            |r| {
                Ok(PendingCall {
                    sequence: r.get(0)?,
                    ordinal: r.get(3)?,
                    destination: r.get(1)?,
                    record: r.get(2)?,
                    limits: None,
                })
            },
        )?
        .pop();
    if let Some(call) = &mut call
        && exists(db, "outgoing_limits")?
    {
        let limits = "SELECT name, limits FROM outgoing_limits WHERE sequence=?";
        let row = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?));
        call.limits = db.query(limits, [call.sequence], row)?.pop();
    }
    Ok(call)
}

/// A call can arrive for one day. The second day covers clock differences.
pub const RECEIPT_MS: u64 = 2 * 24 * 60 * 60 * 1000;

/// Records one answer in the transaction that removes its pending call.
pub fn answer(writer: &Writer<'_>, first: u64, sequence: u64, bytes: &[u8], at: i64) -> Result<()> {
    writer.write_op(|db| {
        prepare(db)?;
        db.batch(
            "CREATE TABLE IF NOT EXISTS outgoing_receipts(
            sequence INTEGER PRIMARY KEY, first_call INTEGER NOT NULL,
            answer BLOB NOT NULL, through_ms INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS receipts_by_event ON outgoing_receipts(first_call,sequence);
            CREATE INDEX IF NOT EXISTS receipts_by_time ON outgoing_receipts(through_ms)",
        )?;
        db.execute(
            "DELETE FROM outgoing_receipts WHERE sequence IN (
                SELECT sequence FROM outgoing_receipts WHERE through_ms < ? AND first_call NOT IN
                    (SELECT sequence-ordinal FROM outgoing_calls)
                ORDER BY through_ms LIMIT 32)",
            [at],
        )?;
        db.execute(
            "INSERT INTO outgoing_receipts VALUES (?,?,?,?)",
            rusqlite::params![
                sequence,
                first,
                bytes,
                at.saturating_add_unsigned(RECEIPT_MS)
            ],
        )?;
        Ok(())
    })
}

/// The sequence of a call and its encoded answer.
pub type RecordedAnswer = (u64, Vec<u8>);

/// Returns earlier answers in program order when only this call remains.
pub fn previous(
    snapshot: &Snapshot<'_>,
    cause: Cause<'_>,
    first: u64,
) -> Result<Option<Vec<RecordedAnswer>>> {
    let db = snapshot.db();
    if !numbered(db)? {
        return Ok(Some(Vec::new()));
    }
    let others = db.query(
        "SELECT 1 FROM outgoing_calls WHERE principal=? AND target=? AND event=? LIMIT 1 OFFSET 1",
        rusqlite::params![
            cause.principal.0.as_slice(),
            cause.target.as_slice(),
            cause.event
        ],
        |_| Ok(()),
    )?;
    if !others.is_empty() {
        return Ok(None);
    }
    if !exists(db, "outgoing_receipts")? {
        return Ok(Some(Vec::new()));
    }
    db.query(
        "SELECT sequence, answer FROM outgoing_receipts WHERE first_call=? ORDER BY sequence",
        [first],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .map(Some)
}
