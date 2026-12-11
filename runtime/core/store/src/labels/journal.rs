//! Appends committed label-plane checkpoints to the host's restore journal.

use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Transaction, params, types::ValueRef};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Error, Result};

const TABLES: [(&str, &str, usize); 5] = [
    ("crr_confidentiality", "space,id,meaning", 2),
    ("crr_integrity", "space,id,meaning", 2),
    (
        "crr_declared_policy",
        "space,name,confidentiality,integrity",
        2,
    ),
    ("crr_view_grant", "space,id,actor,subject,revoked", 2),
    ("crr_label_position", "space,policy,grant", 1),
];

/// Installs the append-only checkpoint schema in the separate journal.
pub fn install_schema(journal: &Connection) -> Result<()> {
    journal.execute_batch(
        "
        PRAGMA synchronous=FULL;
        PRAGMA fullfsync=ON;
        CREATE TABLE IF NOT EXISTS label_journal (
            store_id TEXT NOT NULL,
            sequence INTEGER NOT NULL CHECK(sequence >= 0),
            checkpoint BLOB NOT NULL,
            digest BLOB NOT NULL CHECK(length(digest)=32),
            PRIMARY KEY(store_id,sequence)
        ) STRICT, WITHOUT ROWID;
    ",
    )?;
    Ok(())
}

/// Records a successful authority mutation before the caller may release it.
pub fn update<T>(
    primary: &mut Connection,
    journal: &mut Connection,
    store_id: &str,
    apply: impl FnOnce(&Transaction<'_>) -> Result<T>,
) -> Result<T> {
    checkpoint(primary, journal, store_id)?;
    let tx = primary.transaction()?;
    let result = apply(&tx)?;
    tx.commit()?;
    checkpoint(primary, journal, store_id)?;
    Ok(result)
}

/// Appends a new checkpoint for a committed primary under the host writer lock.
pub fn checkpoint(primary: &Connection, journal: &mut Connection, store_id: &str) -> Result<()> {
    let read = primary.unchecked_transaction()?;
    let checkpoint = capture(&read)?;
    read.commit()?;
    let journal_tx = journal.transaction()?;
    let previous: Option<(i64, Vec<u8>, Vec<u8>)> = journal_tx.query_row(
        "SELECT sequence,checkpoint,digest FROM label_journal WHERE store_id=? ORDER BY sequence DESC LIMIT 1",
        [store_id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))
    ).optional()?;
    let sequence = if let Some((sequence, bytes, recorded_digest)) = previous {
        if digest(&bytes).as_slice() != recorded_digest {
            return Err(Error::JournalMismatch);
        }
        let old: Value = serde_json::from_slice(&bytes)?;
        if !extends(&old, &checkpoint) {
            return Err(Error::JournalMismatch);
        }
        if checkpoint == old {
            return Ok(());
        }
        sequence.checked_add(1).ok_or(Error::JournalMismatch)?
    } else {
        if TABLES.iter().any(|(name, _, _)| {
            checkpoint[name]
                .as_array()
                .is_none_or(|rows| !rows.is_empty())
        }) {
            return Err(Error::JournalMismatch);
        }
        0
    };
    let bytes = serde_json::to_vec(&checkpoint)?;
    journal_tx.execute(
        "INSERT INTO label_journal(store_id,sequence,checkpoint,digest) VALUES(?,?,?,?)",
        params![store_id, sequence, bytes, digest(&bytes)],
    )?;
    journal_tx.commit()?;
    Ok(())
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn capture(primary: &Connection) -> Result<Value> {
    let mut material = json!({"format":1});
    for (table, columns, keys) in TABLES {
        let order = if keys == 2 {
            "ORDER BY 1,2"
        } else {
            "ORDER BY 1"
        };
        let mut statement = primary.prepare(&format!("SELECT {columns} FROM {table} {order}"))?;
        let count = statement.column_count();
        let mut cursor = statement.query([])?;
        let mut rows = Vec::new();
        while let Some(row) = cursor.next()? {
            let mut fields = Vec::new();
            for index in 0..count {
                let field = match row.get_ref(index)? {
                    ValueRef::Integer(n) => json!(n),
                    ValueRef::Text(_) => json!(row.get::<_, String>(index)?),
                    ValueRef::Blob(bytes) => json!(bytes),
                    _ => return Err(Error::JournalMismatch),
                };
                fields.push(field);
            }
            rows.push(Value::Array(fields));
        }
        material[table] = Value::Array(rows);
    }
    Ok(material)
}

fn extends(older: &Value, newer: &Value) -> bool {
    older["format"] == 1
        && newer["format"] == 1
        && TABLES.iter().all(|(name, _, keys)| {
            let Some(older_rows) = older[name].as_array() else {
                return false;
            };
            let Some(newer_rows) = newer[name].as_array() else {
                return false;
            };
            let index = |rows: &[Value]| -> Option<BTreeMap<String, Vec<Value>>> {
                let mut indexed = BTreeMap::new();
                for row in rows {
                    let fields = row.as_array()?;
                    let key = fields.get(..*keys)?;
                    if indexed
                        .insert(json!(key).to_string(), fields.clone())
                        .is_some()
                    {
                        return None;
                    }
                }
                Some(indexed)
            };
            let (Some(before_table), Some(after_table)) = (index(older_rows), index(newer_rows))
            else {
                return false;
            };
            let changed_position = match *name {
                "crr_declared_policy" => Some(1),
                "crr_view_grant" => Some(2),
                _ => None,
            };
            if let Some(column) = changed_position {
                let old_positions = positions(older, column);
                let new_positions = positions(newer, column);
                if after_table.iter().any(|(key, row)| {
                    before_table.get(key) != Some(row)
                        && row.first().and_then(Value::as_str).is_none_or(|space| {
                            new_positions.get(space).copied().unwrap_or_default()
                                <= old_positions.get(space).copied().unwrap_or_default()
                        })
                }) {
                    return false;
                }
            }
            before_table.iter().all(|(key, before)| {
                after_table.get(key).is_some_and(|after| match *name {
                    "crr_view_grant" => {
                        before.get(..4) == after.get(..4)
                            && monotone_integer(before.get(4), after.get(4))
                    }
                    "crr_label_position" => {
                        monotone_integer(before.get(1), after.get(1))
                            && monotone_integer(before.get(2), after.get(2))
                    }
                    _ => before == after,
                })
            })
        })
}

fn positions(checkpoint: &Value, column: usize) -> BTreeMap<&str, i64> {
    checkpoint["crr_label_position"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| Some((row[0].as_str()?, row[column].as_i64()?)))
        .collect()
}

fn monotone_integer(before: Option<&Value>, after: Option<&Value>) -> bool {
    matches!((before.and_then(Value::as_i64), after.and_then(Value::as_i64)),
        (Some(before), Some(after)) if before <= after)
}

#[cfg(test)]
mod tests {
    use super::super::{Dictionary, grant_display, intern, revoke_display};
    use super::*;
    use commonfabric_core_kernel::{Atom, Label};

    #[test]
    fn rejects_older_primary_without_overwriting_revocation_checkpoint() {
        fn primary() -> Connection {
            let database = Connection::open_in_memory().unwrap();
            super::super::install_schema(&database).unwrap();
            database
        }
        let mut current = primary();
        let mut old = primary();
        let mut sidecar = Connection::open_in_memory().unwrap();
        install_schema(&sidecar).unwrap();
        for db in [&mut current, &mut old] {
            let tx = db.transaction().unwrap();
            intern(
                &tx,
                "space",
                &Label {
                    confidentiality: vec![vec![Atom::DisplayableToUser("target".into())]],
                    integrity: vec![],
                },
            )
            .unwrap();
            grant_display(&tx, "space", "grant", "viewer", "target").unwrap();
            tx.commit().unwrap();
        }
        assert!(matches!(
            checkpoint(&current, &mut sidecar, "host1"),
            Err(Error::JournalMismatch)
        ));
        let empty = primary();
        checkpoint(&empty, &mut sidecar, "host1").unwrap();
        checkpoint(&current, &mut sidecar, "host1").unwrap();
        update(&mut current, &mut sidecar, "host1", |tx| {
            revoke_display(tx, "space", "grant")
        })
        .unwrap();
        let old_read = old.transaction().unwrap();
        assert!(
            Dictionary::load(&old_read, "space")
                .unwrap()
                .can_display(
                    &super::super::LabelId::from_stored("space", 1, 1),
                    "viewer",
                    0,
                    None,
                )
                .unwrap()
        );
        old_read.commit().unwrap();
        assert!(matches!(
            checkpoint(&old, &mut sidecar, "host1"),
            Err(Error::JournalMismatch)
        ));
        let count: i64 = sidecar
            .query_row(
                "SELECT COUNT(*) FROM label_journal WHERE store_id='host1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 3);
        let latest: Vec<u8> = sidecar
            .query_row(
                "SELECT checkpoint FROM label_journal WHERE store_id='host1' AND sequence=2",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&latest).unwrap()["crr_view_grant"][0][4],
            1
        );
    }

    #[test]
    fn primary_ahead_after_an_exit_can_be_checkpointed_once() {
        let mut db = Connection::open_in_memory().unwrap();
        super::super::install_schema(&db).unwrap();
        let mut sidecar = Connection::open_in_memory().unwrap();
        install_schema(&sidecar).unwrap();
        checkpoint(&db, &mut sidecar, "one").unwrap();
        let tx = db.transaction().unwrap();
        grant_display(&tx, "main", "fixture", "viewer", "allowed").unwrap();
        tx.commit().unwrap();
        checkpoint(&db, &mut sidecar, "one").unwrap();
        checkpoint(&db, &mut sidecar, "one").unwrap();
        let count: i64 = sidecar
            .query_row("SELECT COUNT(*) FROM label_journal", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 2);
        sidecar
            .execute(
                "UPDATE label_journal SET digest=zeroblob(32) WHERE sequence=1",
                [],
            )
            .unwrap();
        assert!(matches!(
            checkpoint(&db, &mut sidecar, "one"),
            Err(Error::JournalMismatch)
        ));
    }
}
