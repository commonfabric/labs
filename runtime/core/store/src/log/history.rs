//! Captures durable prior values and applies them in reverse batch order.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::BufReader,
};

use crate::{
    binding::{
        BLOB_THRESHOLD, Database, Error, Result, Row, Snapshot, Store, Writer, external_hash,
        fetch_blob, release_blob, retain_blob,
    },
    schema::{RelationKey, Value},
};
use rusqlite::{DatabaseName, params};

use super::{
    BatchRecord, BlobKind, Header, PlaneRecord, PriorFieldValue, PriorRow, PriorRowChange,
    PriorRowState, RowHeader, restore_row,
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
    read_batch_from(snapshot.db(), batch, |_| true).map(|r| r.map(|(record, _)| record))
}

/// Row and plane changes in a retained batch, without its replay inputs.
pub struct BatchChanges {
    pub prior_rows: Vec<PriorRowChange>,
    pub plane_records: Vec<PlaneRecord>,
}

/// Reads the changes only if the stored record fits the caller's byte budget.
/// A missing or larger record gives no shortcut over a full evaluation.
pub fn batch_changes(
    snapshot: &Snapshot<'_>,
    generation: u64,
    batch: u64,
    max_bytes: usize,
) -> Result<Option<BatchChanges>> {
    let db = snapshot.db();
    check_generation(db, generation)?;
    let records = db.query(
        "SELECT record FROM batch_log WHERE batch = ? AND length(record) <= ?",
        params![sql_position(batch)?, max_bytes],
        |row| row.get::<_, Vec<u8>>(0),
    )?;
    let Some(bytes) = records.first() else {
        return Ok(None);
    };
    let (record, _) = decode_at(batch, bytes)?;
    Ok(Some(BatchChanges {
        prior_rows: record.prior_rows,
        plane_records: record.plane_records,
    }))
}

/// Checks catalog references and embedded plans before upgrading a store (STORE-71).
/// Only source installs need their external evidence to recover plan bytes.
pub(crate) fn check_replay_plans(
    db: &Database,
    mut check: impl FnMut([u8; 32]) -> Result<()>,
) -> Result<()> {
    let floor = meta(db, "history_floor")?;
    let head = head_batch(db)?;
    if floor > head {
        return Err(Error::Format("History floor cannot pass the head"));
    }
    for batch in floor.max(1)..=head {
        let (record, _) = read_batch_from(db, batch, BatchRecord::is_source_install)?
            .ok_or(Error::Format("Batch log has a gap in retained history"))?;
        if record.is_source_install() {
            record.decode_source_install()?.check_profiles()?;
            continue;
        }
        // Direct history operations and space verbs do not call a handler.
        if crate::history::is_builtin_history(&record)
            || (matches!(record.events.as_slice(), [event] if event.plan_hash == [0; 32])
                && record
                    .plane_records
                    .iter()
                    .any(|r| matches!(r, PlaneRecord::Space { .. })))
        {
            continue;
        }
        let mut checked = BTreeSet::new();
        for event in record.events {
            if event.outcome.applied() && checked.insert(event.plan_hash) {
                check(event.plan_hash)?;
            }
        }
    }
    Ok(())
}

/// Returns the oldest retained history position in this snapshot.
pub fn history_floor(snapshot: &Snapshot<'_>) -> Result<u64> {
    meta(snapshot.db(), "history_floor")
}

/// Advances the history floor toward `keep_from` by dropping at most one
/// batch and releasing its prior-value blobs in the same transaction.
/// Returns the new floor for the caller to continue in a later transaction.
pub fn trim_batch_log(store: &mut Store, keep_from: u64) -> Result<u64> {
    let floor = store.write_batch(|writer| {
        writer.write_op(|db| trim_one(db, keep_from, None).map(|(floor, _)| floor))
    })?;
    #[cfg(all(test, unix))]
    crate::park::fault::crash("after history trim sync");
    Ok(floor)
}

/// A retry remains admissible at exactly the configured age. Keep its
/// entire batch until both admission and the durable batch time have aged.
pub(crate) fn trim_one(
    db: &Database,
    keep_from: u64,
    expiry: Option<(i64, i128)>,
) -> Result<(u64, bool)> {
    if keep_from > head_batch(db)? {
        return Err(Error::Format("History floor cannot pass the head"));
    }
    let floor = meta(db, "history_floor")?;
    if keep_from <= floor {
        return Ok((floor, false));
    }
    if floor != 0 {
        let (removed, arguments) = read_batch_from(db, floor, |_| false)?
            .ok_or(Error::Format("Batch log has a gap in retained history"))?;
        let latest = removed
            .events
            .iter()
            .map(|event| event.admitted_at_ms)
            .fold(removed.header.coarse_time_ms, i64::max);
        if let Some((now, cutoff)) = expiry {
            if i128::from(latest) >= cutoff
                || !db
                    .query(
                        "SELECT 1 FROM retry_limits WHERE batch = ? AND through_ms >= ?",
                        params![floor, now],
                        |_| Ok(()),
                    )?
                    .is_empty()
            {
                return Ok((floor, true));
            }
            purge_batch(db, floor)?;
        } else {
            db.execute(
                "INSERT INTO retry_limits (batch, retired_ms) VALUES (?, ?)
                 ON CONFLICT(batch) DO UPDATE SET retired_ms = excluded.retired_ms",
                params![floor, latest],
            )?;
        }
        crate::sequencer::advance_floors(db, removed.header)?;
        for hash in arguments {
            if expiry.is_some() {
                crate::binding::retire_blob(db, &hash)?;
            } else {
                release_blob(db, &hash)?;
            }
        }
        for change in removed.prior_rows {
            if let PriorRowState::Existed(prior) = change.prior {
                for field in prior.changed_fields.into_values() {
                    if let PriorFieldValue::BlobHash { hash, .. } = field {
                        if expiry.is_some() {
                            crate::binding::retire_blob(db, &hash)?;
                        } else {
                            release_blob(db, &hash)?;
                        }
                    }
                }
            }
        }
        if removed
            .plane_records
            .iter()
            .any(|op| matches!(op, super::PlaneRecord::Text { .. }))
        {
            db.execute(
                "DELETE FROM text_ops WHERE batch = ?",
                [sql_position(floor)?],
            )?;
        }
        db.execute(
            "DELETE FROM batch_log WHERE batch = ?",
            [sql_position(floor)?],
        )?;
    }
    let next = floor + 1;
    for (table, batch) in [
        ("retired_instances", "removed_batch"),
        ("moved_instances", "moved_batch"),
    ] {
        let present = "SELECT 1 FROM sqlite_schema WHERE name=?";
        if !db.query(present, [table], |_| Ok(()))?.is_empty() {
            let delete = format!("DELETE FROM {table} WHERE {batch} <= ?");
            db.execute(&delete, [next])?;
        }
    }
    db.execute(
        "INSERT INTO meta VALUES ('history_floor', ?)
         ON CONFLICT(k) DO UPDATE SET v = excluded.v",
        [next.to_le_bytes()],
    )?;
    #[cfg(all(test, unix))]
    crate::park::fault::crash("during history trim");
    Ok((next, false))
}

fn purge_batch(db: &Database, batch: u64) -> Result<()> {
    use crate::two_commit::Ticket;
    // Acknowledgment clears a handoff's retry key. A remaining ticket
    // still needs its destination receipt even after the retry window.
    db.execute(
        "DELETE FROM events WHERE batch = ? AND outcome IS NOT NULL
         AND (retry_key IS NULL OR length(retry_key) <> ? OR substr(retry_key, 1, ?) <> ?)",
        params![
            batch,
            Ticket::KEY_LENGTH,
            Ticket::PREFIX.len(),
            Ticket::PREFIX
        ],
    )?;
    db.execute("DELETE FROM retry_limits WHERE batch = ?", [batch])?;
    Ok(())
}

/// Drains one batch of receipts left by log-only trims.
pub(crate) fn purge_deferred(
    db: &Database,
    floor: u64,
    now: i64,
    cutoff: i128,
) -> Result<(bool, bool)> {
    let Some((batch, through, retired)) = db
        .query(
            "SELECT batch, through_ms, retired_ms FROM retry_limits
         WHERE batch > 0 AND batch < ? ORDER BY batch LIMIT 1",
            [floor],
            |row| {
                Ok((
                    row.get::<_, u64>(0)?,
                    row.get::<_, Option<i64>>(1)?,
                    row.get::<_, Option<i64>>(2)?,
                ))
            },
        )?
        .pop()
    else {
        return Ok((false, false));
    };
    let retired = match retired {
        Some(time) => time,
        None => {
            db.execute(
                "INSERT OR IGNORE INTO meta VALUES ('legacy_retry_start', ?)",
                [now.to_le_bytes()],
            )?;
            i64::from_le_bytes(meta(db, "legacy_retry_start")?.to_le_bytes())
        }
    };
    if i128::from(retired) >= cutoff || through.is_some_and(|through| now <= through) {
        return Ok((false, true));
    }
    purge_batch(db, batch)?;
    Ok((true, false))
}

type StoredBatch = (BatchRecord, Vec<[u8; 32]>);

/// Reads the record at the specified primary key and checks its identity.
fn read_batch_from(
    db: &Database,
    batch: u64,
    materialize: impl FnOnce(&BatchRecord) -> bool,
) -> Result<Option<StoredBatch>> {
    let records = db.query(
        "SELECT record FROM batch_log WHERE batch = ?",
        [sql_position(batch)?],
        |row| row.get::<_, Vec<u8>>(0),
    )?;
    records
        .into_iter()
        .next()
        .map(|bytes| {
            let (mut record, external) = decode_at(batch, &bytes)?;
            let references = if external {
                super::arguments::restore_batch(
                    materialize(&record).then_some(db),
                    &mut record,
                    bytes.starts_with(super::codec::EVIDENCE_PREFIX),
                )?
            } else {
                vec![]
            };
            Ok((record, references))
        })
        .transpose()
}

/// Reads the retention clock without materializing the replay payload.
/// Trimming still decodes and validates the full batch before deleting it.
pub fn batch_time(snapshot: &Snapshot<'_>, batch: u64) -> Result<i64> {
    Ok(batch_header(snapshot, batch)?.coarse_time_ms)
}

/// Reads the positions and time of a batch without its changes or inputs.
pub fn batch_header(snapshot: &Snapshot<'_>, batch: u64) -> Result<Header> {
    read_batch_header(snapshot.db(), batch)
}

/// Returns the time of the last batch, or zero for a log without one.
pub fn last_time(snapshot: &Snapshot<'_>) -> Result<i64> {
    match snapshot.image_positions()?.batch {
        0 => Ok(0),
        batch => batch_time(snapshot, batch),
    }
}

/// Reads only a batch header, without decoding its changes or inputs.
pub(crate) fn read_batch_header(db: &Database, batch: u64) -> Result<Header> {
    Ok(read_sized_header(db, batch)?.0)
}

/// Reads a batch header and the size of the whole record in bytes.
pub(super) fn read_sized_header(db: &Database, batch: u64) -> Result<(Header, u64)> {
    let (header, size) = db.run(|connection| {
        let mut record = connection.blob_open(
            DatabaseName::Main,
            "batch_log",
            "record",
            sql_position(batch)?,
            true,
        )?;
        // A header has an entry for every partition. Without the buffer, each
        // number of it would be a read of its own.
        let header = super::codec::decode_header(&mut BufReader::new(&mut record))?;
        let size = record.len() as u64;
        record.close()?;
        Ok((header, size))
    })?;
    if header.batch != batch {
        return Err(Error::Format(
            "Batch record number differs from its table key",
        ));
    }
    Ok((header, size))
}

/// Reconstructs the latest state within both clocks of a delivered render.
/// The first retained batch still holds the rows from just before it.
pub fn rebuild_at_positions(
    snapshot: &Snapshot<'_>,
    generation: u64,
    space: u64,
    user: Option<(u32, u64)>,
    relations: &[RelationKey],
) -> Result<RebuiltState> {
    Ok(rebuild_render(snapshot, generation, space, user, relations)?.rows)
}

/// Keeps the batch used to select interface versions together with its source rows.
pub struct RenderState {
    pub batch: u64,
    pub rows: RebuiltState,
    /// Display only. Absent when membership has not changed since the render.
    pub prior_members: Option<crate::members::Members>,
    generation: u64,
}

impl RenderState {
    /// A configured member can refer to a relation outside the host plan.
    /// Rewind each such relation once, including when the target precedes the floor.
    pub fn source(
        &mut self,
        snapshot: &Snapshot<'_>,
        key: RelationKey,
        id: &[u8; 32],
    ) -> Result<Option<Row>> {
        if !self.rows.contains_key(&key) {
            let db = snapshot.db();
            check_generation(db, self.generation)?;
            self.rows.extend(rewind(
                snapshot,
                head_batch(db)?,
                self.batch,
                &[key],
                None,
                |_| Ok(()),
            )?);
        }
        Ok(self.rows[&key].get(id).cloned())
    }
}

/// Reconstructs the rows and interface version boundary for one signed render.
pub fn rebuild_render(
    snapshot: &Snapshot<'_>,
    generation: u64,
    space: u64,
    user: Option<(u32, u64)>,
    relations: &[RelationKey],
) -> Result<RenderState> {
    let db = snapshot.db();
    check_generation(db, generation)?;
    let head = head_batch(db)?;
    let mut batch = head;
    let floor = history_floor(snapshot)?;
    while batch > 0 && batch >= floor {
        let header = read_batch_header(db, batch)?;
        if header.space_position <= space
            && user.is_none_or(|(part, position)| {
                header.partition_positions.get(&part).copied().unwrap_or(0) <= position
            })
        {
            break;
        }
        batch -= 1;
    }
    if batch < floor {
        use crate::sequencer::change_floor;
        if batch + 1 != floor
            || space < change_floor(snapshot, 0)?
            || matches!(user, Some((part, position)) if position < change_floor(snapshot, part)?)
        {
            return Err(Error::Format(
                "Render positions are outside retained history",
            ));
        }
    }
    // Membership positions run independently of batch numbers. The reverse
    // walk ends with the first transition after the signed render.
    let mut boundary = None;
    let rows = rewind(snapshot, head, batch, relations, None, |record| {
        for plane in &record.plane_records {
            if let super::PlaneRecord::Membership { previous } = plane {
                boundary = Some(previous.saturating_add(1));
            }
            if let super::PlaneRecord::Space { record, .. } = plane
                && let Some(position) = crate::space::replay::Changes::first_member_change(record)?
            {
                boundary = Some(position);
            }
        }
        Ok(())
    })?;
    Ok(RenderState {
        batch,
        generation,
        rows,
        prior_members: boundary
            .map(|p| crate::members::Members::before(db, p))
            .transpose()?,
    })
}

/// Rewinds the named relations from the snapshot's head to a retained batch.
pub fn rebuild_at_batch(
    snapshot: &Snapshot<'_>,
    generation: u64,
    target_batch: u64,
    relations: &[RelationKey],
) -> Result<RebuiltState> {
    rebuild_with_senders(snapshot, generation, target_batch, relations, None)
}

pub(crate) fn rebuild_with_senders(
    snapshot: &Snapshot<'_>,
    generation: u64,
    target_batch: u64,
    relations: &[RelationKey],
    origins: Option<&mut crate::binding::sender::Origins>,
) -> Result<RebuiltState> {
    let db = snapshot.db();
    check_generation(db, generation)?;
    let head = head_batch(db)?;
    let floor = meta(db, "history_floor")?;
    if !(floor..=head).contains(&target_batch) {
        return Err(Error::Format("Target batch is outside retained history"));
    }

    rewind(snapshot, head, target_batch, relations, origins, |_| Ok(()))
}

fn rewind(
    snapshot: &Snapshot<'_>,
    head: u64,
    target_batch: u64,
    relations: &[RelationKey],
    mut origins: Option<&mut crate::binding::sender::Origins>,
    mut visit: impl FnMut(&BatchRecord) -> Result<()>,
) -> Result<RebuiltState> {
    let db = snapshot.db();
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
            let record = decode_at(batch, bytes)?.0;
            visit(&record)?;
            for change in record.prior_rows {
                if let Some(rows) = state.get_mut(&change.relation) {
                    if let (Some(origins), Some(sender)) = (origins.as_deref_mut(), change.sender) {
                        origins.insert((change.relation, change.id), sender.before);
                    }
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
    if target_batch < head {
        for (&relation, rows) in &mut state {
            snapshot.later_columns(relation, target_batch)?.omit(rows);
        }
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
        sender: None,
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

pub(crate) fn apply(
    db: &Database,
    rows: &mut BTreeMap<[u8; 32], Row>,
    change: PriorRowChange,
) -> Result<()> {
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

pub(super) fn decode_at(batch: u64, bytes: &[u8]) -> Result<(BatchRecord, bool)> {
    let (record, external) = super::codec::decode_stored(bytes)?;
    if record.header.batch != batch {
        return Err(Error::Format(
            "Batch record number differs from its table key",
        ));
    }
    Ok((record, external))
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

/// Decodes an optional little-endian u64 metadata counter. An absent key
/// starts at zero.
pub(crate) fn decode_meta(value: Option<[u8; 8]>) -> u64 {
    value.map_or(0, u64::from_le_bytes)
}

/// Reads the shared little-endian u64 metadata format.
pub(crate) fn meta(db: &Database, key: &str) -> Result<u64> {
    let mut values = db.query("SELECT v FROM meta WHERE k = ?", [key], |row| {
        row.get::<_, [u8; 8]>(0)
    })?;
    Ok(decode_meta(values.pop()))
}

/// Checks the signed range of SQLite batch and version columns.
pub(crate) fn sql_position(position: u64) -> Result<i64> {
    i64::try_from(position).map_err(|_| Error::Format("Position exceeds the SQLite integer range"))
}
