//! Gives handlers a durable snapshot with accepted predecessors layered over it.

use std::{
    borrow::Cow,
    collections::{BTreeMap, btree_map::Entry},
};

use crate::{
    binding::{Error, Result, Row, Snapshot},
    log::sql_position,
    schema::{RelationKey, Schema},
};

use super::{DeriveHook, RowId, RowWrites, SpacePositions, commit::load_schema};

/// Identifies a row across all installed plan lineages.
pub type RowKey = (RelationKey, RowId);

/// One row's durable value and the latest value accepted in this batch.
#[derive(Debug)]
pub struct RowChange {
    pub before: Option<Row>,
    pub after: Option<Row>,
}

/// Read access for derivation over the combined changes from accepted events.
pub struct BatchView<'a> {
    pub(super) snapshot: &'a Snapshot<'a>,
    pub(super) changes: &'a BTreeMap<RowKey, RowChange>,
}

impl BatchView<'_> {
    /// Reads the most recent accepted row, falling through to durable state.
    pub fn get(&self, relation: RelationKey, id: &RowId) -> Result<Option<Row>> {
        match self.changes.get(&(relation, *id)) {
            Some(change) => Ok(change.after.clone()),
            None => self.snapshot.get(relation, id),
        }
    }

    /// Reads all rows in the relation, with accepted writes applied in ID order.
    pub fn scan(&self, relation: RelationKey) -> Result<Vec<Row>> {
        let mut rows = self
            .snapshot
            .scan_relation(relation)?
            .into_iter()
            .map(|row| (row.id, row))
            .collect::<BTreeMap<_, _>>();
        for ((_, id), change) in self
            .changes
            .range((relation, [0; 32])..=(relation, [255; 32]))
        {
            apply(&mut rows, *id, change.after.as_ref());
        }
        Ok(rows.into_values().collect())
    }

    /// Returns the net row changes, with one entry per relation and row ID.
    pub fn changes(&self) -> &BTreeMap<RowKey, RowChange> {
        self.changes
    }
}

/// The handler's view of preceding accepted writes and on-demand derivation.
pub struct OverlayView<'a> {
    pub(super) base: BatchView<'a>,
    pub(super) positions: &'a SpacePositions,
    pub(super) derive: Option<&'a mut dyn DeriveHook>,
    pub(super) derived: BTreeMap<RelationKey, BTreeMap<RowId, Option<Row>>>,
}

impl OverlayView<'_> {
    /// Checks an observed version against durable state and preceding writes.
    pub(super) fn matches_guard(
        &self,
        relation: RelationKey,
        id: &RowId,
        expected: Option<i64>,
    ) -> Result<bool> {
        let pending = self
            .derived
            .get(&relation)
            .and_then(|rows| rows.get(id))
            .or_else(|| {
                self.base
                    .changes
                    .get(&(relation, *id))
                    .map(|change| &change.after)
            });
        if let Some(pending) = pending {
            // A provisional version has never been visible to a client.
            return Ok(pending.is_none() && expected.is_none());
        }
        Ok(self.base.snapshot.get(relation, id)?.map(|row| row.version) == expected)
    }

    /// Reads through any derived updates flushed for this event.
    pub fn get(&self, relation: RelationKey, id: &RowId) -> Result<Option<Row>> {
        if let Some(row) = self.derived.get(&relation).and_then(|rows| rows.get(id)) {
            return Ok(row.clone());
        }
        self.base.get(relation, id)
    }

    /// Flushes pending changes for a derived relation before reading its rows.
    /// The preview is local to the event. Final derivation uses the batch diff.
    pub fn read_derived(&mut self, relation: RelationKey) -> Result<Vec<Row>> {
        if let Entry::Vacant(entry) = self.derived.entry(relation)
            && let Some(derive) = self.derive.as_deref_mut()
        {
            let writes = derive.flush(relation, &self.base)?;
            let mut updates = BTreeMap::new();
            for mut row in writes.upserts {
                row.version = next_version(self.positions, row.partition)?;
                updates.insert(row.id, Some(row));
            }
            for id in writes.deletes {
                updates.insert(id, None);
            }
            entry.insert(updates);
        }
        let rows = self.base.scan(relation)?;
        let Some(updates) = self.derived.get(&relation) else {
            return Ok(rows);
        };
        let mut rows = rows.into_iter().map(|row| (row.id, row)).collect();
        for (id, row) in updates {
            apply(&mut rows, *id, row.as_ref());
        }
        Ok(rows.into_values().collect())
    }
}

fn apply(rows: &mut BTreeMap<RowId, Row>, id: RowId, row: Option<&Row>) {
    match row {
        Some(row) => {
            rows.insert(id, row.clone());
        }
        None => {
            rows.remove(&id);
        }
    }
}

/// Assigns the pending batch version, shared by all writes to one partition.
pub(super) fn next_version(base: &SpacePositions, partition: u32) -> Result<i64> {
    let position = if partition == 0 {
        base.space_position
    } else {
        base.partition_positions
            .get(&partition)
            .copied()
            .unwrap_or(0)
    };
    sql_position(position + 1)
}

/// Holds coalesced writes and the first event principal to touch each partition.
#[derive(Default)]
pub(super) struct BatchRows {
    pub(super) changes: BTreeMap<RowKey, RowChange>,
    pub(super) touched: BTreeMap<u32, Option<[u8; 32]>>,
    pub(super) schemas: BTreeMap<RelationKey, Schema>,
}

impl BatchRows {
    /// Merges one accepted event or final derive pass in upsert-then-delete order.
    pub(super) fn merge(
        &mut self,
        snapshot: &Snapshot<'_>,
        base: &SpacePositions,
        principal: Option<[u8; 32]>,
        writes: RowWrites,
    ) -> Result<()> {
        for (relation, mut row) in writes.upserts {
            let schema = match self.schemas.entry(relation) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(load_schema(snapshot.db(), relation)?),
            };
            let mut fields = Cow::Owned(std::mem::take(&mut row.fields));
            schema
                .normalize_values(&mut fields)
                .map_err(Error::Format)?;
            row.fields = fields.into_owned();
            row.version = next_version(base, row.partition)?;
            let (change, prior) = change_entry(&mut self.changes, snapshot, (relation, row.id))?;
            if let Some(partition) = prior {
                self.touched.entry(partition).or_insert(principal);
            }
            self.touched.entry(row.partition).or_insert(principal);
            change.after = Some(row);
        }
        for (relation, id) in writes.deletes {
            let key = (relation, id);
            let (change, prior) = change_entry(&mut self.changes, snapshot, key)?;
            change.after = None;
            if let Some(partition) = prior {
                self.touched.entry(partition).or_insert(principal);
            }
            if change.before.is_none() {
                self.changes.remove(&key);
            }
        }
        Ok(())
    }
}

/// Returns the mutation slot and the partition of the row currently in view.
fn change_entry<'a>(
    changes: &'a mut BTreeMap<RowKey, RowChange>,
    snapshot: &Snapshot<'_>,
    (relation, id): RowKey,
) -> Result<(&'a mut RowChange, Option<u32>)> {
    Ok(match changes.entry((relation, id)) {
        Entry::Occupied(entry) => {
            let partition = entry.get().after.as_ref().map(|row| row.partition);
            (entry.into_mut(), partition)
        }
        Entry::Vacant(entry) => {
            let before = snapshot.get(relation, &id)?;
            let partition = before.as_ref().map(|row| row.partition);
            (
                entry.insert(RowChange {
                    before,
                    after: None,
                }),
                partition,
            )
        }
    })
}
