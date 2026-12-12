//! Records the old and new visibility-led keys reached by a row write.

use std::collections::BTreeSet;

use rusqlite::params;

use crate::{
    LabelClassId,
    binding::{Error, Result, Row, Writer, column_key, external_hash},
    log::{encode_index, sql_position},
    schema::{Column, RelationKey, Schema, index_id, key},
};

use super::{RowId, SpacePositions};

#[derive(Eq, Ord, PartialEq, PartialOrd)]
pub(super) struct Entry {
    index: i64,
    partition: u32,
    visibility: LabelClassId,
    key: Vec<u8>,
}

/// Builds bounded keys for change tracking. A lineage prefix distinguishes
/// independently allocated relation IDs in the same space.
pub(super) fn keys(
    relation: RelationKey,
    schema: &Schema,
    row: Option<&Row>,
) -> Result<BTreeSet<Entry>> {
    let Some(row) = row else {
        return Ok(BTreeSet::new());
    };
    schema
        .indexes
        .iter()
        .map(|(name, access)| {
            let index = index_id(name);
            let visibility = row
                .visibility
                .get(&index)
                .copied()
                .ok_or(Error::Format("A row is missing an index visibility class"))?;
            let mut encoded = relation.lineage.0.to_vec();
            for &(column, descending) in &access.keys {
                let (_, _, kind) = schema.column(column);
                let stored = match column {
                    Column::Field(field) => row
                        .fields
                        .get(&field)
                        .map(|value| kind.store(value))
                        .transpose()?,
                    Column::Owner => Some(row.owner.to_vec()),
                    Column::Id => Some(row.id.to_vec()),
                    Column::Occurrence => row.occurrence.clone(),
                };
                let ordered = stored.as_deref().map(|bytes| kind.order_bytes(bytes));
                if let Some(bytes) = ordered
                    && let Some(hash) = external_hash(bytes)
                {
                    let bounded = column_key(bytes, Some(hash));
                    // Component framing supplies the column's presence tag.
                    key::append_ordered(&mut encoded, Some(&bounded[1..]), descending);
                } else {
                    key::append_ordered(&mut encoded, ordered, descending);
                }
            }
            Ok(Entry {
                index: encode_index(index) as i64,
                partition: row.partition,
                visibility,
                key: encoded,
            })
        })
        .collect()
}

/// Records departures and arrivals. A row that retains its key still updates
/// the registered range, since a projected field can have changed.
pub(super) fn write(
    writer: &Writer<'_>,
    relation: RelationKey,
    id: &RowId,
    before: &BTreeSet<Entry>,
    after: &BTreeSet<Entry>,
    positions: &SpacePositions,
) -> Result<usize> {
    writer.write_op(|db| {
        let mut count = 0;
        for (entry, op) in before
            .difference(after)
            .map(|entry| (entry, -1))
            .chain(after.iter().map(|entry| (entry, 1)))
        {
            let position = if entry.partition == 0 {
                positions.space_position
            } else {
                positions
                    .partition_positions
                    .get(&entry.partition)
                    .copied()
                    .ok_or(Error::Format("No position for change-index partition"))?
            };
            count += db.execute(
                "INSERT INTO change_index (relation, idx, part, vis, key, position, id, op)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    relation.relation.0,
                    entry.index,
                    entry.partition,
                    entry.visibility,
                    entry.key,
                    sql_position(position)?,
                    id,
                    op,
                ],
            )?;
        }
        Ok(count)
    })
}
