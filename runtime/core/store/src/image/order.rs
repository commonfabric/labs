//! Maintains class-led indexes with the same value order as durable windows.

use std::{borrow::Borrow, cmp::Ordering, sync::Arc};

use crate::{
    LabelClassId,
    schema::{Value, key},
};

use super::{
    Error, Result, RowId, Slot, Window,
    storage::{Allocation, Map, MemoryAccounting},
};

/// A field or header column in an ordered key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrderColumn {
    Field(u32),
    Owner,
    Occurrence,
    Id,
}

/// One component of an ordered key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OrderKey {
    pub column: OrderColumn,
    pub descending: bool,
}

#[derive(Clone, Copy)]
pub(super) struct KeyColumn {
    pub(super) key: OrderKey,
    pub(super) kind: key::Kind,
}

/// Canonical ordered key bytes. Path copies share bytes, including long keys.
#[derive(Clone)]
struct Bytes(Arc<Allocation<Vec<u8>>>);

impl Borrow<[u8]> for Bytes {
    fn borrow(&self) -> &[u8] {
        &self.0
    }
}

impl PartialEq for Bytes {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for Bytes {}

impl PartialOrd for Bytes {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Bytes {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.as_slice().cmp(other.0.as_slice())
    }
}

/// Stores both directions because the position of an absent value is fixed
/// when the direction changes.
#[derive(Clone, Default)]
pub struct OrderedIndex {
    directions: [Map<Bytes, Slot>; 2],
}

impl OrderedIndex {
    pub(super) fn replace(
        &mut self,
        arena: &MemoryAccounting,
        slot: Slot,
        before: Option<[Vec<u8>; 2]>,
        after: Option<[Vec<u8>; 2]>,
    ) {
        if before == after {
            return;
        }
        for (index, entries) in self.directions.iter_mut().enumerate() {
            if let Some(keys) = &before {
                entries.remove(keys[index].as_slice());
            }
        }
        if let Some(keys) = after {
            for (entries, key) in self.directions.iter_mut().zip(keys) {
                let capacity = key.capacity();
                entries.insert(arena, Bytes(arena.allocate(key, capacity)), slot);
            }
        }
    }

    pub(super) fn seek(&self, prefix: &[u8], reverse: bool, limit: u32) -> Vec<Slot> {
        self.directions[usize::from(reverse)]
            .range_from(prefix)
            .take_while(|(key, _)| key.0.starts_with(prefix))
            .take(limit as usize)
            .map(|(_, slot)| *slot)
            .collect()
    }

    pub(super) fn bytes(&self) -> usize {
        self.directions
            .iter()
            .flat_map(Map::iter)
            .map(|(key, _)| Map::<Bytes, Slot>::node_bytes() + key.0.bytes())
            .sum()
    }
}

pub(super) fn prefix(columns: &[KeyColumn], window: &Window<'_>) -> Result<Vec<u8>> {
    if window.prefix.len() > columns.len() {
        return Err(Error::Format("Seek prefix exceeds its index key"));
    }
    encode(
        window.class,
        columns,
        window.prefix.iter().map(Option::as_ref),
        window.reverse,
    )
}

pub(super) fn keys(
    class: LabelClassId,
    columns: &[KeyColumn],
    values: &[Option<Value>],
    id: RowId,
) -> Result<[Vec<u8>; 2]> {
    let mut forward = encode(class, columns, values.iter().map(Option::as_ref), false)?;
    let mut reverse = encode(class, columns, values.iter().map(Option::as_ref), true)?;
    // The implicit tie breaker is ascending in either direction.
    forward.extend(id);
    reverse.extend(id);
    Ok([forward, reverse])
}

fn encode<'a>(
    class: LabelClassId,
    columns: &[KeyColumn],
    values: impl Iterator<Item = Option<&'a Value>>,
    reverse: bool,
) -> Result<Vec<u8>> {
    let mut bytes = class.to_be_bytes().to_vec();
    for (column, value) in columns.iter().zip(values) {
        bytes.extend(key::encode(
            column.kind,
            value,
            column.key.descending ^ reverse,
        )?);
    }
    Ok(bytes)
}
