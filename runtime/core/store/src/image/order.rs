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

/// The rows of a relation in the declared order of one index.
#[derive(Clone, Default)]
pub struct OrderedIndex {
    entries: Map<Bytes, Slot>,
}

impl OrderedIndex {
    pub(super) fn replace(
        &mut self,
        arena: &MemoryAccounting,
        slot: Slot,
        before: Option<Vec<u8>>,
        after: Option<Vec<u8>>,
    ) {
        if before == after {
            return;
        }
        if let Some(key) = &before {
            self.entries.remove(key.as_slice());
        }
        if let Some(key) = after {
            let capacity = key.capacity();
            self.entries
                .insert(arena, Bytes(arena.allocate(key, capacity)), slot);
        }
    }

    pub(super) fn seek(&self, prefix: &[u8], limit: u32) -> Vec<Slot> {
        self.entries
            .range_from(prefix)
            .take_while(|(key, _)| key.0.starts_with(prefix))
            .take(limit as usize)
            .map(|(_, slot)| *slot)
            .collect()
    }

    pub(super) fn bytes(&self) -> usize {
        self.entries
            .iter()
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
    )
}

pub(super) fn key(
    class: LabelClassId,
    columns: &[KeyColumn],
    values: &[Option<Value>],
    id: RowId,
) -> Result<Vec<u8>> {
    let mut key = encode(class, columns, values.iter().map(Option::as_ref))?;
    // The implicit tie breaker is ascending.
    key.extend(id);
    Ok(key)
}

fn encode<'a>(
    class: LabelClassId,
    columns: &[KeyColumn],
    values: impl Iterator<Item = Option<&'a Value>>,
) -> Result<Vec<u8>> {
    let mut bytes = class.to_be_bytes().to_vec();
    for (column, value) in columns.iter().zip(values) {
        bytes.extend(key::encode(column.kind, value, column.key.descending)?);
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
        limit: u32,
    ) -> Vec<(Vec<u8>, Slot)> {
        let start = after.map(|key| [&prefix[..4], key].concat());
        let low = start.as_deref().map_or(prefix, |s| s.max(prefix));
        self.entries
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
            let mut entries = self.entries.range_from(&low.to_be_bytes()[..]);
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
