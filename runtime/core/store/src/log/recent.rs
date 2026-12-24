//! Finds the few changes that a reader missed in the batch log, which is
//! ordered by time. The change index is ordered by key, so a read of it visits
//! every retained entry of its range, however old.

use std::{collections::BTreeMap, ops::RangeInclusive};

use rusqlite::params;

use crate::{
    binding::{Error, Result, Snapshot},
    schema::{RelationKey, index_name},
    sequencer::{ChangeWindow, IndexedChange},
};

use super::{
    Header, PriorRowState,
    history::{decode_at, head_batch, meta, read_sized_header, sql_position},
};

/// The most batches that a reader takes from the log.
pub(crate) const BATCHES: u64 = 64;
/// Decoding this many bytes of a batch, with a look at each row that they
/// name, costs about as much as reading the header of one.
const BYTES_PER_STEP: u64 = 4096;

/// The batches after a position, and what reading them costs.
pub(crate) struct Missed {
    batches: RangeInclusive<u64>,
    pub(crate) steps: u64,
}

fn position(header: &Header, partition: u32) -> Option<u64> {
    match partition {
        0 => Some(header.space_position),
        part => header.partition_positions.get(&part).copied(),
    }
}

/// Finds the batches after `window.after` by their headers. Returns `None` if
/// they are too many, or if the log no longer holds them all.
pub(crate) fn missed_batches(
    snapshot: &Snapshot<'_>,
    window: &ChangeWindow<'_>,
) -> Result<Option<Missed>> {
    let db = snapshot.db();
    let (floor, head) = (meta(db, "history_floor")?, head_batch(db)?);
    let (mut first, mut steps) = (head + 1, 0);
    while first > floor.max(1) {
        let (header, bytes) = read_sized_header(db, first - 1)?;
        // Batches of other partitions leave the position as it is.
        if position(&header, window.partition).is_some_and(|at| at <= window.after) {
            let batches = first..=head;
            return Ok(Some(Missed { batches, steps }));
        }
        if head + 1 - first == BATCHES {
            return Ok(None);
        }
        first -= 1;
        steps += 1 + bytes / BYTES_PER_STEP;
    }
    // Nothing comes before the first batch of a space.
    let batches = first..=head;
    Ok((floor <= 1).then_some(Missed { batches, steps }))
}

/// Returns the changes of these batches in a window without key bounds. A row
/// that moves inside the window is one change here and two in the index.
pub(crate) fn recent_changes(
    snapshot: &Snapshot<'_>,
    relation: RelationKey,
    window: &ChangeWindow<'_>,
    missed: Missed,
) -> Result<Vec<IndexedChange>> {
    let db = snapshot.db();
    let current = format!(
        "SELECT part, v_{} FROM {} WHERE id = ?",
        index_name(window.index),
        snapshot.change_schema(relation)?.table(relation),
    );
    let within = |partition, class| partition == window.partition && class == window.visibility;
    // Whether each row is in the window after the batch that the scan is at.
    let mut inside = BTreeMap::new();
    let mut changes = Vec::new();
    let mut expected = *missed.batches.end();
    db.scan(
        "SELECT batch, record FROM batch_log WHERE batch BETWEEN ? AND ? ORDER BY batch DESC",
        params![
            sql_position(*missed.batches.start())?,
            sql_position(*missed.batches.end())?,
        ],
        |stored| {
            let batch = stored.get::<_, u64>(0)?;
            if batch != expected {
                return Err(Error::Format("Batch log has a gap in retained history"));
            }
            expected -= 1;
            let bytes = stored
                .get_ref(1)?
                .as_blob()
                .map_err(rusqlite::Error::from)?;
            let record = decode_at(batch, bytes)?.0;
            let position = position(&record.header, window.partition);
            for change in record.prior_rows {
                if change.relation != relation {
                    continue;
                }
                let id = change.id;
                let present = match inside.get(&id) {
                    Some(&present) => present,
                    None => db
                        .query(&current, [id], |row| Ok(within(row.get(0)?, row.get(1)?)))?
                        .contains(&true),
                };
                let before = match &change.prior {
                    PriorRowState::Absent => false,
                    PriorRowState::Existed(prior) => prior
                        .prior_visibility
                        .get(&window.index)
                        .is_some_and(|&class| within(prior.prior_header.partition, class)),
                };
                inside.insert(id, before);
                if let (true, Some(position)) = (present || before, position) {
                    changes.push(IndexedChange {
                        id,
                        position,
                        present,
                    });
                }
            }
            Ok(true)
        },
    )?;
    if expected + 1 != *missed.batches.start() {
        return Err(Error::Format("Batch log has a gap in retained history"));
    }
    Ok(changes)
}
