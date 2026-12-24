//! Finds the few changes that a reader missed in the batch log, which is
//! ordered by time. The change index is ordered by key, so a read of it visits
//! every retained entry of its range, however old.

use std::collections::{BTreeMap, BTreeSet};

use crate::{
    binding::{Result, Row, Snapshot},
    schema::{RelationKey, Value},
    sequencer::{ChangeWindow, IndexedChange},
};

use super::{
    Header,
    history::{apply, decode_at, head_batch, sql_position},
};

/// The most batches, and changed rows in them, that a reader takes from the log.
pub(crate) const BATCHES: u64 = 64;
const ROWS: usize = 1024;

/// Returns the changes after `window.after` that the change index holds for
/// the window. Returns `None` if the log no longer holds them all, or if they
/// are too many.
pub(crate) fn recent_changes(
    snapshot: &Snapshot<'_>,
    relation: RelationKey,
    window: ChangeWindow<'_>,
    prefix: &[Option<Value>],
) -> Result<Option<Vec<IndexedChange>>> {
    let position = |header: &Header| match window.partition {
        0 => Some(header.space_position),
        part => header.partition_positions.get(&part).copied(),
    };
    let mut changes = Vec::new();
    // The relation's changed rows, at the batch that the scan has reached.
    let mut rows = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let head = head_batch(snapshot.db())?;
    let (mut expected, mut left, mut complete) = (head, ROWS, false);
    snapshot.db().scan(
        "SELECT batch, record FROM batch_log WHERE batch <= ? ORDER BY batch DESC",
        [sql_position(head)?],
        |stored| {
            let batch = stored.get::<_, u64>(0)?;
            if batch != expected || head - batch == BATCHES {
                return Ok(false);
            }
            expected -= 1;
            let bytes = stored
                .get_ref(1)?
                .as_blob()
                .map_err(rusqlite::Error::from)?;
            let record = decode_at(batch, bytes)?.0;
            let position = position(&record.header);
            if position.is_some_and(|p| p <= window.after) {
                complete = true;
                return Ok(false);
            }
            for change in record.prior_rows {
                if change.relation != relation {
                    continue;
                }
                if left == 0 {
                    return Ok(false);
                }
                left -= 1;
                let id = change.id;
                // The first change that names a row is its latest one.
                if seen.insert(id)
                    && let Some(row) = snapshot.get(relation, &id)?
                {
                    rows.insert(id, row);
                }
                let within = |row: Option<&Row>| match row {
                    Some(row) => snapshot.in_change_window(relation, row, prefix, window),
                    None => Ok(false),
                };
                let present = within(rows.get(&id))?;
                apply(snapshot.db(), &mut rows, change)?;
                if (present || within(rows.get(&id))?)
                    && let Some(position) = position
                {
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
    // The first batch has no batch before it to stop at.
    complete |= expected == 0;
    Ok(complete.then_some(changes))
}
