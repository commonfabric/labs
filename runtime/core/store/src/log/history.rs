//! Captures durable prior values and applies them in reverse batch order.

use std::collections::BTreeMap;

use crate::{
    binding::{
        BLOB_THRESHOLD, Database, Error, Result, Row, Snapshot, Writer, external_hash, fetch_blob,
        retain_blob,
    },
    schema::{RelationKey, Value},
};
use rusqlite::params;

use super::{
    BatchRecord, BlobKind, Header, PriorFieldValue, PriorRow, PriorRowChange, PriorRowState,
    RowHeader, restore_row,
};

/// A materialized historical snapshot of the requested relations.
pub type RebuiltState = BTreeMap<RelationKey, BTreeMap<[u8; 32], Row>>;

/// Reads and checks the retained record for one batch in the snapshot.
pub fn read_batch(
    snapshot: &Snapshot<'_>,
    generation: u64,
    batch: u64,
) -> Result<Option<BatchRecord>> {
    check_generation(snapshot.db(), generation)?;
    read_batch_from(snapshot.db(), batch)
}

/// Reads the record at the specified primary key and checks its identity.
fn read_batch_from(db: &Database, batch: u64) -> Result<Option<BatchRecord>> {
    let records = db.query(
        "SELECT record FROM batch_log WHERE batch = ?",
        [sql_position(batch)?],
        |row| row.get::<_, Vec<u8>>(0),
    )?;
    records
        .into_iter()
        .next()
        .map(|bytes| decode_at(batch, &bytes))
        .transpose()
}

/// Reads the header in place and checks the batch number against the table key.
pub(crate) fn read_batch_header(db: &Database, batch: u64) -> Result<Option<Header>> {
    let mut header = None;
    db.scan(
        "SELECT record FROM batch_log WHERE batch = ?",
        [sql_position(batch)?],
        |row| {
            let bytes = row.get_ref(0)?.as_blob().map_err(rusqlite::Error::from)?;
            let decoded = BatchRecord::decode_header(bytes)?;
            if decoded.batch != batch {
                return Err(Error::Format(
                    "Batch record number differs from its table key",
                ));
            }
            header = Some(decoded);
            Ok(false)
        },
    )?;
    Ok(header)
}

/// Rewinds the named relations from the snapshot's head to a retained batch.
pub fn rebuild_at_batch(
    snapshot: &Snapshot<'_>,
    generation: u64,
    target_batch: u64,
    relations: &[RelationKey],
) -> Result<RebuiltState> {
    let db = snapshot.db();
    check_generation(db, generation)?;
    let head = head_batch(db)?;
    let floor = meta(db, "history_floor")?;
    if !(floor..=head).contains(&target_batch) {
        return Err(Error::Format("Target batch is outside retained history"));
    }

    let mut state = RebuiltState::new();
    for &relation in relations {
        state.insert(
            relation,
            snapshot
                .scan_relation(relation)?
                .into_iter()
                .map(|row| (row.id, row))
                .collect(),
        );
    }
    let mut expected = head;
    db.scan(
        "SELECT batch, record FROM batch_log
         WHERE batch > ? AND batch <= ? ORDER BY batch DESC",
        params![sql_position(target_batch)?, sql_position(head)?],
        |row| {
            let batch = row.get::<_, u64>(0)?;
            if batch != expected {
                return Err(Error::Format("Batch log has a gap in retained history"));
            }
            let bytes = row.get_ref(1)?.as_blob().map_err(rusqlite::Error::from)?;
            for change in decode_at(batch, bytes)?.prior_rows {
                if let Some(rows) = state.get_mut(&change.relation) {
                    apply(db, rows, change)?;
                }
            }
            expected -= 1;
            Ok(true)
        },
    )?;
    if expected != target_batch {
        return Err(Error::Format("Batch log has a gap in retained history"));
    }
    Ok(state)
}

/// Retains each prior hash before the corresponding row reference is released.
pub(crate) fn capture(
    writer: &Writer<'_>,
    relation: RelationKey,
    id: [u8; 32],
    before: Option<Row>,
    after: Option<&Row>,
) -> Result<PriorRowChange> {
    let prior = match before {
        None => PriorRowState::Absent,
        Some(before) => {
            let mut changed_fields = BTreeMap::new();
            if let Some(after) = after {
                for &field in after.fields.keys() {
                    if !before.fields.contains_key(&field) {
                        changed_fields.insert(field, PriorFieldValue::Absent);
                    }
                }
            }
            for (field, value) in before.fields {
                if after.and_then(|row| row.fields.get(&field)) != Some(&value) {
                    changed_fields.insert(field, retain(writer, value)?);
                }
            }
            PriorRowState::Existed(Box::new(PriorRow {
                prior_header: RowHeader {
                    partition: before.partition,
                    owner: before.owner,
                    issuer: before.issuer,
                    labels: before.labels,
                    expiry: before.expiry,
                    version: before.version,
                    occurrence: before.occurrence,
                },
                changed_fields,
                prior_field_labels: before.field_labels,
                prior_reference_labels: before.reference_labels,
                prior_visibility: before.visibility,
            }))
        }
    };
    Ok(PriorRowChange {
        relation,
        id,
        prior,
    })
}

fn retain(writer: &Writer<'_>, value: Value) -> Result<PriorFieldValue> {
    let Some(kind) = BlobKind::of(&value) else {
        return Ok(PriorFieldValue::Inline(value));
    };
    let bytes = kind.encoding().store(&value)?;
    let Some(hash) = external_hash(&bytes) else {
        return Ok(PriorFieldValue::Inline(value));
    };
    writer.write_op(|db| retain_blob(db, &hash, &bytes))?;
    Ok(PriorFieldValue::BlobHash { kind, hash })
}

fn apply(db: &Database, rows: &mut BTreeMap<[u8; 32], Row>, change: PriorRowChange) -> Result<()> {
    let current = rows.remove(&change.id);
    if let PriorRowState::Existed(mut prior) = change.prior {
        let mut fields = current.map_or_else(BTreeMap::new, |row| row.fields);
        for (id, value) in std::mem::take(&mut prior.changed_fields) {
            let value = match value {
                PriorFieldValue::Absent => {
                    fields.remove(&id);
                    continue;
                }
                PriorFieldValue::Inline(value) => value,
                PriorFieldValue::BlobHash { kind, hash } => fetch(db, kind, &hash)?,
            };
            fields.insert(id, value);
        }
        rows.insert(change.id, restore_row(change.id, *prior, fields));
    }
    Ok(())
}

fn fetch(db: &Database, kind: BlobKind, hash: &[u8; 32]) -> Result<Value> {
    let bytes = fetch_blob(db, hash)?
        .filter(|bytes| bytes.len() > BLOB_THRESHOLD)
        .ok_or(Error::Format("Missing or invalid prior value blob"))?;
    Ok(kind.encoding().load(&bytes)?)
}

fn check_generation(db: &Database, expected: u64) -> Result<()> {
    if meta(db, "generation")? != expected {
        return Err(Error::Format(
            "Requested generation differs from the store generation",
        ));
    }
    Ok(())
}

fn decode_at(batch: u64, bytes: &[u8]) -> Result<BatchRecord> {
    let record = BatchRecord::decode(bytes)?;
    if record.header.batch != batch {
        return Err(Error::Format(
            "Batch record number differs from its table key",
        ));
    }
    Ok(record)
}

/// Checks that the metadata and the ordered log name the same head.
pub(crate) fn head_batch(db: &Database) -> Result<u64> {
    let head = meta(db, "batch")?;
    let tail = db.query("SELECT max(batch) FROM batch_log", [], |row| {
        row.get::<_, Option<u64>>(0)
    })?;
    if tail.as_slice() != [Some(head).filter(|&batch| batch != 0)] {
        return Err(Error::Format(
            "Batch log head differs from durable metadata",
        ));
    }
    Ok(head)
}

/// Reads the shared little-endian u64 metadata format.
pub(crate) fn meta(db: &Database, key: &str) -> Result<u64> {
    let mut values = db.query("SELECT v FROM meta WHERE k = ?", [key], |row| {
        row.get::<_, [u8; 8]>(0)
    })?;
    Ok(values.pop().map_or(0, u64::from_le_bytes))
}

/// Checks the signed range of SQLite batch and version columns.
pub(crate) fn sql_position(position: u64) -> Result<i64> {
    i64::try_from(position).map_err(|_| Error::Format("Position exceeds the SQLite integer range"))
}
