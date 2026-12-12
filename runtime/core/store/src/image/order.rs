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

/// Position in the full order, independent of visibility class.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cursor {
    pub values: Vec<Option<Value>>,
    pub id: RowId,
}

impl Cursor {
    pub(crate) fn encode(
        &self,
        fields: impl Iterator<Item = (key::Kind, bool)>,
    ) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        let mut values = self.values.iter();
        for (kind, descending) in fields {
            bytes.extend(key::encode(
                kind,
                values
                    .next()
                    .ok_or(Error::Format("Short index cursor"))?
                    .as_ref(),
                descending,
            )?);
        }
        if values.next().is_some() {
            return Err(Error::Format("Long index cursor"));
        }
        bytes.extend(self.id);
        Ok(bytes)
    }
}

impl OrderedIndex {
    pub(super) fn page(
        &self,
        prefix: &[u8],
        after: Option<&[u8]>,
        reverse: bool,
        limit: u32,
    ) -> Vec<(Vec<u8>, Slot)> {
        let start = after.map(|key| [&prefix[..4], key].concat());
        let low = start.as_deref().map_or(prefix, |s| s.max(prefix));
        self.directions[usize::from(reverse)]
            .range_from(low)
            .take_while(|(key, _)| key.0.starts_with(prefix))
            .filter(|(key, _)| {
                start
                    .as_ref()
                    .is_none_or(|s| key.0.as_slice() > s.as_slice())
            })
            .take(limit as usize)
            .map(|(key, slot)| (key.0[4..].to_vec(), *slot))
            .collect()
    }
}

impl OrderedIndex {
    pub(super) fn live_classes(&self, mut live: impl FnMut(Slot) -> bool) -> Vec<u32> {
        let mut classes = vec![];
        let mut low = 0u32;
        loop {
            let mut entries = self.directions[0].range_from(&low.to_be_bytes()[..]);
            let Some((key, slot)) = entries.next() else {
                break;
            };
            let class = u32::from_be_bytes(key.0[..4].try_into().expect("index class"));
            if live(*slot)
                || entries
                    .take_while(|(other, _)| other.0[..4] == key.0[..4])
                    .any(|(_, s)| live(*s))
            {
                classes.push(class);
            }
            let Some(next) = class.checked_add(1) else {
                break;
            };
            low = next;
        }
        classes
    }
}
