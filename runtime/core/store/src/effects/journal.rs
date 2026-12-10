//! Append-only recovery records for reservations and connector outcomes.

use std::collections::BTreeMap;

use rusqlite::{Connection, params, types::ValueRef};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Error, Result};

/// Installs the effect record ledger on the already-synced directory connection.
pub fn install_schema(db: &Connection) -> Result<()> {
    db.execute_batch(
        "
        CREATE TABLE IF NOT EXISTS effect_journal (
            store_id TEXT NOT NULL, id TEXT NOT NULL,
            stage INTEGER NOT NULL CHECK(stage IN (1,2)),
            record BLOB NOT NULL, digest BLOB NOT NULL CHECK(length(digest)=32),
            PRIMARY KEY(store_id,id,stage)
        ) STRICT, WITHOUT ROWID;
    ",
    )?;
    Ok(())
}

/// Syncs missing committed records before the writer moves on from a durable step.
pub fn checkpoint(primary: &Connection, journal: &mut Connection, store: &str) -> Result<()> {
    let read = primary.unchecked_transaction()?;
    let mut records = capture(&read)?;
    read.commit()?;
    let sync = journal.transaction()?;
    {
        let mut query =
            sync.prepare("SELECT id,stage,record,digest FROM effect_journal WHERE store_id=?")?;
        let mut cursor = query.query([store])?;
        while let Some(row) = cursor.next()? {
            let id: String = row.get(0)?;
            let stage: i64 = row.get(1)?;
            let record: Vec<u8> = row.get(2)?;
            let digest: [u8; 32] = row.get(3)?;
            if records.remove(&(id, stage)) != Some(record.clone()) || hash(&record) != digest {
                return Err(Error::Conflict);
            }
        }
    }
    for ((id, stage), record) in records {
        sync.execute(
            "INSERT INTO effect_journal VALUES(?,?,?,?,?)",
            params![store, id, stage, record, hash(&record)],
        )?;
    }
    sync.commit()?;
    Ok(())
}

type Records = BTreeMap<(String, i64), Vec<u8>>;

fn capture(read: &Connection) -> Result<Records> {
    let mut records = Records::new();
    for (stage, sql) in [
        (1, "SELECT o.id,o.actor,o.retry,o.sink,o.payload,o.digest,o.label,o.expires,a.endpoint,a.idempotent
              FROM crr_effect_attempt a JOIN crr_outbox o USING(id)"),
        (2, "SELECT id,kind,body,label FROM crr_effect_egress"),
    ] {
        let mut statement = read.prepare(sql)?;
        let columns = statement.column_count();
        let mut cursor = statement.query([])?;
        while let Some(row) = cursor.next()? {
            let id: String = row.get(0)?;
            let mut fields = vec![];
            for index in 0..columns {
                fields.push(match row.get_ref(index)? {
                    ValueRef::Integer(value) => json!(value),
                    ValueRef::Text(_) => json!(row.get::<_, String>(index)?),
                    ValueRef::Blob(bytes) => json!(bytes),
                    ValueRef::Null => Value::Null,
                    ValueRef::Real(_) => return Err(Error::Conflict),
                });
            }
            records.insert((id, stage), serde_json::to_vec(&fields)?);
        }
    }
    Ok(records)
}

fn hash(record: &[u8]) -> [u8; 32] {
    Sha256::digest(record).into()
}
