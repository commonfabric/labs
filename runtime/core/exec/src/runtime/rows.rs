//! Browser row tables share one ordered index specialization. Row arrivals
//! can be arbitrarily ordered, so only the payloads live in pages of slots.

use commonfabric_core_store::image::{IndexEntries, SlotIndex};
use std::{
    ops::{Bound, RangeBounds},
    sync::Arc,
};

use super::RowKey;

// Overlay writes copy one page of payloads. The ordered index already shares
// its unchanged paths, so a fork needs no copy of the other rows.
const PAGE: usize = 32;

#[derive(Clone)]
struct Pages<V> {
    data: Arc<Vec<Arc<Vec<Option<V>>>>>,
    len: usize,
}

impl<V> Pages<V> {
    fn at(&self, slot: usize) -> &Option<V> {
        &self.data[slot / PAGE][slot % PAGE]
    }
}

impl<V: Clone> Pages<V> {
    fn push(&mut self) -> usize {
        let slot = self.len;
        let pages = Arc::make_mut(&mut self.data);
        if slot.is_multiple_of(PAGE) {
            pages.push(Arc::new(Vec::new()));
        }
        Arc::make_mut(&mut pages[slot / PAGE]).push(None);
        self.len += 1;
        slot
    }

    fn at_mut(&mut self, slot: usize) -> &mut Option<V> {
        let pages = Arc::make_mut(&mut self.data);
        &mut Arc::make_mut(&mut pages[slot / PAGE])[slot % PAGE]
    }
}

/// Row positions are private to one table. A removal returns its slot to
/// the free list so repeated edits stay within the peak live row count.
#[derive(Clone)]
pub struct RowTable<V> {
    index: SlotIndex<RowKey>,
    values: Pages<V>,
    free: Arc<Vec<usize>>,
}

// Vacant slots and the order of arrival are not part of a row image.
impl<V: PartialEq> PartialEq for RowTable<V> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.into_iter().eq(other)
    }
}

impl<V: Eq> Eq for RowTable<V> {}

impl<V: std::fmt::Debug> std::fmt::Debug for RowTable<V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self).finish()
    }
}

impl<V> Default for RowTable<V> {
    fn default() -> Self {
        Self {
            index: SlotIndex::default(),
            values: Pages {
                data: Arc::default(),
                len: 0,
            },
            free: Arc::default(),
        }
    }
}

impl<V> RowTable<V> {
    pub fn len(&self) -> usize {
        self.values.len - self.free.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn insert(&mut self, key: RowKey, value: V) -> Option<V>
    where
        V: Clone,
    {
        let slot = self.index.get(&key).unwrap_or_else(|| {
            let slot = Arc::make_mut(&mut self.free)
                .pop()
                .unwrap_or_else(|| self.values.push());
            self.index.insert(key, slot);
            slot
        });
        self.values.at_mut(slot).replace(value)
    }

    pub fn remove(&mut self, key: &RowKey) -> Option<V>
    where
        V: Clone,
    {
        let slot = self.index.get(key)?;
        self.index.remove(key);
        Arc::make_mut(&mut self.free).push(slot);
        self.values.at_mut(slot).take()
    }

    pub fn get(&self, key: &RowKey) -> Option<&V> {
        self.values.at(self.index.get(key)?).as_ref()
    }

    pub fn get_mut(&mut self, key: &RowKey) -> Option<&mut V>
    where
        V: Clone,
    {
        self.values.at_mut(self.index.get(key)?).as_mut()
    }

    pub fn contains_key(&self, key: &RowKey) -> bool {
        self.index.get(key).is_some()
    }

    pub fn keys(&self) -> impl Iterator<Item = &RowKey> {
        self.index.iter().map(|(key, _)| key)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.into_iter().map(|(_, value)| value)
    }

    pub fn range(&self, range: impl RangeBounds<RowKey>) -> impl Iterator<Item = (&RowKey, &V)> {
        let mut entries = match range.start_bound() {
            Bound::Included(key) | Bound::Excluded(key) => self.index.range_from(key),
            Bound::Unbounded => self.index.iter(),
        }
        .peekable();
        if let Bound::Excluded(start) = range.start_bound() {
            entries.next_if(|(key, _)| *key == start);
        }
        entries
            .take_while(move |(key, _)| range.contains(*key))
            .map(|(key, &slot)| (key, self.values.at(slot).as_ref().expect("live row")))
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&RowKey, &mut V) -> bool)
    where
        V: Clone,
    {
        for (key, &slot) in self.index.clone().iter() {
            if !keep(key, self.values.at_mut(slot).as_mut().expect("live row")) {
                self.index.remove(key);
                *self.values.at_mut(slot) = None;
                Arc::make_mut(&mut self.free).push(slot);
            }
        }
    }
}

/// Iterates live rows in key order, independent of storage position.
pub struct Entries<'a, V> {
    positions: IndexEntries<'a, RowKey, usize>,
    values: &'a Pages<V>,
}

impl<'a, V> Iterator for Entries<'a, V> {
    type Item = (&'a RowKey, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        let (key, &slot) = self.positions.next()?;
        Some((key, self.values.at(slot).as_ref().expect("live row")))
    }
}

impl<'a, V> IntoIterator for &'a RowTable<V> {
    type Item = (&'a RowKey, &'a V);
    type IntoIter = Entries<'a, V>;

    fn into_iter(self) -> Self::IntoIter {
        Entries {
            positions: self.index.iter(),
            values: &self.values,
        }
    }
}

#[test]
fn browser_rows_preserve_key_order_and_tombstones_across_slot_reuse() {
    use commonfabric_core_ir::{identity::Id, plan::RelationId};
    let key = |id| RowKey {
        relation: RelationId(0),
        id: Id::from_bytes([id; 32]),
    };
    let mut rows = RowTable::default();
    let mut expected = std::collections::BTreeMap::new();
    for id in (0..=64).rev() {
        let value = (id % 3 != 0).then_some(id);
        assert_eq!(rows.insert(key(id), value), expected.insert(key(id), value));
    }
    assert!(!rows.is_empty());
    let snapshot = rows.clone();
    rows.retain(|_, value| value.is_some());
    expected.retain(|_, value| value.is_some());
    for id in (0..=64).step_by(5) {
        assert_eq!(rows.remove(&key(id)), expected.remove(&key(id)));
    }
    for id in 54..=75 {
        assert_eq!(rows.insert(key(id), None), expected.insert(key(id), None));
    }
    *rows.get_mut(&key(75)).unwrap() = Some(1);
    expected.insert(key(75), Some(1));
    assert_eq!(snapshot.get(&key(0)), Some(&None));
    assert!(!rows.contains_key(&key(0)));
    assert_eq!(rows.len(), expected.len());
    assert!(rows.keys().eq(expected.keys()));
    assert!(rows.values().eq(expected.values()));
    assert!(rows.range(key(7)..).eq(expected.range(key(7)..)));
    for start in [0, 7, 60, 75] {
        let bounds = (Bound::Excluded(key(start)), Bound::Included(key(75)));
        assert!(rows.range(bounds.clone()).eq(expected.range(bounds)));
    }
    assert!(rows.range(..key(60)).eq(expected.range(..key(60))));
    assert!(rows.into_iter().eq(&expected));
    let mut reordered = RowTable::default();
    for (key, value) in expected.iter().rev() {
        reordered.insert(key.clone(), *value);
    }
    assert_eq!(rows, reordered);
}

#[test]
fn a_working_copy_detaches_only_the_written_page() {
    use commonfabric_core_ir::{identity::Id, plan::RelationId};
    let key = |id| RowKey {
        relation: RelationId(0),
        id: Id::from_bytes([id; 32]),
    };
    let mut base = RowTable::default();
    for id in 0..96 {
        base.insert(key(id), id);
    }
    let mut copy = base.clone();
    assert!(Arc::ptr_eq(&base.values.data, &copy.values.data));
    *copy.get_mut(&key(45)).unwrap() = 99;
    assert_eq!(base.get(&key(45)), Some(&45));
    for (i, page) in base.values.data.iter().enumerate() {
        assert_eq!(Arc::ptr_eq(page, &copy.values.data[i]), i != 45 / PAGE);
    }
}
