//! STORE-86 key interning in the caller's batch transaction.

use crate::binding::{Database, Error, Result, Snapshot, Writer};
use commonfabric_core_identity::PublicKey;

/// Authenticated session proof carried through admission to the batch writer.
#[derive(Clone)]
pub struct SignedBy {
    pub key: PublicKey,
    pub signature: Vec<u8>,
}

fn exists(db: &Database) -> Result<bool> {
    Ok(!db
        .query(
            "SELECT 1 FROM sqlite_schema WHERE type='table' AND name='signers'",
            [],
            |_| Ok(()),
        )?
        .is_empty())
}

fn find(db: &Database, key: &PublicKey) -> Result<Option<u64>> {
    Ok(db
        .query(
            "SELECT signer_id FROM signers WHERE public_key=?",
            [key.as_slice()],
            |r| r.get(0),
        )?
        .pop())
}

/// Returns the same identifier for every acting principal using this key.
pub fn intern(writer: &Writer<'_>, key: &PublicKey) -> Result<u64> {
    const CREATE: &str = "CREATE TABLE IF NOT EXISTS signers(
            signer_id INTEGER PRIMARY KEY AUTOINCREMENT,
            public_key BLOB NOT NULL UNIQUE
                CHECK(typeof(public_key)='blob' AND length(public_key)=1952))";
    writer.write_op(|db| {
        db.batch(CREATE)?;
        if let Some(id) = find(db, key)? {
            return Ok(id);
        }
        db.execute(
            "INSERT INTO signers(public_key) VALUES (?)",
            [key.as_slice()],
        )?;
        find(db, key)?.ok_or(Error::Format("Missing interned signer"))
    })
}

pub fn by_key(snapshot: &Snapshot<'_>, key: &PublicKey) -> Result<Option<u64>> {
    let db = snapshot.db();
    if !exists(db)? {
        return Ok(None);
    }
    find(db, key)
}

pub fn by_id(snapshot: &Snapshot<'_>, id: u64) -> Result<Option<PublicKey>> {
    let db = snapshot.db();
    if !exists(db)? {
        return Ok(None);
    }
    Ok(db
        .query(
            "SELECT public_key FROM signers WHERE signer_id=?",
            [id],
            |r| r.get(0),
        )?
        .pop())
}

/// Resolves a logged invocation proof, including the original signing key.
pub fn for_event(
    snapshot: &Snapshot<'_>,
    event: &crate::log::LoggedEvent,
) -> Result<Option<SignedBy>> {
    match (event.signer_id, &event.signature) {
        (Some(id), Some(signature))
            if signature.len() == commonfabric_core_identity::SIGNATURE_LEN =>
        {
            Ok(Some(SignedBy {
                key: by_id(snapshot, id)?.ok_or(Error::Format("Missing event signer"))?,
                signature: signature.clone(),
            }))
        }
        (None, None) => Ok(None),
        _ => Err(Error::Format("Invalid invocation proof")),
    }
}
