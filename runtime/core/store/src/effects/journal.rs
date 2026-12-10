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
        CREATE TABLE IF NOT EXISTS effect_stops (
            store_id TEXT NOT NULL, id TEXT NOT NULL,
            stage INTEGER NOT NULL CHECK(stage IN (3,4)),
            record BLOB NOT NULL, digest BLOB NOT NULL CHECK(length(digest)=32),
            PRIMARY KEY(store_id,id,stage)
        ) STRICT, WITHOUT ROWID;
    ",
    )?;
    Ok(())
}

/// Syncs missing committed records before the writer moves on from a durable step.
pub fn checkpoint(
    primary: &Connection,
    journal: &mut Connection,
    store: &str,
    request: Option<&str>,
) -> Result<()> {
    let read = primary.unchecked_transaction()?;
    let mut records = capture(&read, request)?;
    let sync = journal.transaction()?;
    for table in ["effect_journal", "effect_stops"] {
        let mut sql = format!("SELECT id,stage,record,digest FROM {table} WHERE store_id=?1");
        if request.is_some() {
            sql.push_str(" AND id=?2");
        }
        let mut query = sync.prepare(&sql)?;
        let mut cursor = if let Some(id) = request {
            query.query([store, id])?
        } else {
            query.query([store])?
        };
        while let Some(row) = cursor.next()? {
            let id: String = row.get(0)?;
            let stage: i64 = row.get(1)?;
            let record: Vec<u8> = row.get(2)?;
            let digest: [u8; 32] = row.get(3)?;
            let current = records
                .remove(&(id.clone(), stage))
                .ok_or(Error::Conflict)?;
            if hash(&record) != digest
                || (current != record && !matches_cleared(&read, &id, stage, &current, &record)?)
            {
                return Err(Error::Conflict);
            }
        }
    }
    for ((id, stage), record) in records {
        let table = if stage <= 2 {
            "effect_journal"
        } else {
            "effect_stops"
        };
        sync.execute(
            &format!("INSERT INTO {table} VALUES(?,?,?,?,?)"),
            params![store, id, stage, record, hash(&record)],
        )?;
    }
    read.commit()?;
    sync.commit()?;
    Ok(())
}

// A terminal response releases the primary request body. The immutable reservation
// can still hold it for replay of an older snapshot taken before completion.
fn matches_cleared(
    db: &Connection,
    id: &str,
    stage: i64,
    current: &[u8],
    record: &[u8],
) -> Result<bool> {
    if stage == 2
        || !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM crr_effect_response WHERE id=?)",
            [id],
            |row| row.get::<_, bool>(0),
        )?
    {
        return Ok(false);
    }
    let mut saved: Vec<Value> = serde_json::from_slice(record)?;
    if let Some(body) = saved.get(4).and_then(Value::as_str)
        && saved.get(5) == Some(&json!(hash(body.as_bytes())))
    {
        saved[4] = Value::Null;
        return Ok(serde_json::to_vec(&saved)? == current);
    }
    Ok(false)
}

type Records = BTreeMap<(String, i64), Vec<u8>>;

fn capture(read: &Connection, request: Option<&str>) -> Result<Records> {
    let mut records = Records::new();
    for (stage, sql) in [
        (1, "SELECT o.id,o.actor,o.retry,o.sink,o.payload,o.digest,o.label,o.expires,a.endpoint,a.idempotent
              FROM crr_effect_attempt a JOIN crr_outbox o USING(id)"),
        (2, "SELECT id,kind,body,label FROM crr_effect_egress"),
        (3, "SELECT id,actor,retry,sink,payload,digest,label,expires FROM crr_outbox WHERE cancelled=1"),
        (4, "SELECT o.id,o.actor,o.retry,o.sink,o.payload,o.digest,o.label,o.expires,r.kind,r.body,r.label
             FROM crr_effect_response r JOIN crr_outbox o USING(id)
             WHERE NOT EXISTS(SELECT 1 FROM crr_effect_egress e WHERE e.id=o.id)"),
    ] {
        let scoped;
        let sql = if request.is_some() {
            scoped = format!("SELECT * FROM ({sql}) WHERE id=?1");
            &scoped
        } else { sql };
        let mut statement = read.prepare(sql)?;
        let columns = statement.column_count();
        let mut cursor = if let Some(id) = request {
            statement.query([id])?
        } else {
            statement.query([])?
        };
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
