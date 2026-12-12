//! Browser row tables share one ordered index specialization. Row arrivals
//! can be arbitrarily ordered, so only the payloads live in flat storage.

use std::{
    collections::{BTreeMap, btree_map},
    ops::RangeBounds,
};

use super::RowKey;

/// Row positions are private to one table. A removal returns its slot to
/// the free list so repeated edits stay within the peak live row count.
#[derive(Clone)]
pub struct RowTable<V> {
    index: BTreeMap<RowKey, usize>,
    values: Vec<Option<V>>,
    free: Vec<usize>,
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
            index: BTreeMap::new(),
            values: Vec::new(),
            free: Vec::new(),
        }
    }
}

impl<V> RowTable<V> {
    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn insert(&mut self, key: RowKey, value: V) -> Option<V> {
        let slot = *self.index.entry(key).or_insert_with(|| {
            self.free.pop().unwrap_or_else(|| {
                self.values.push(None);
                self.values.len() - 1
            })
        });
        self.values[slot].replace(value)
    }

    pub fn remove(&mut self, key: &RowKey) -> Option<V> {
        let slot = self.index.remove(key)?;
        self.free.push(slot);
        self.values[slot].take()
    }

    pub fn get(&self, key: &RowKey) -> Option<&V> {
        self.values[*self.index.get(key)?].as_ref()
    }

    pub fn get_mut(&mut self, key: &RowKey) -> Option<&mut V> {
        self.values[*self.index.get(key)?].as_mut()
    }

    pub fn contains_key(&self, key: &RowKey) -> bool {
        self.index.contains_key(key)
    }

    pub fn keys(&self) -> impl Iterator<Item = &RowKey> {
        self.index.keys()
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.into_iter().map(|(_, value)| value)
    }

    pub fn range(&self, range: impl RangeBounds<RowKey>) -> impl Iterator<Item = (&RowKey, &V)> {
        self.index
            .range(range)
            .map(|(key, &slot)| (key, self.values[slot].as_ref().expect("live row")))
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&RowKey, &mut V) -> bool) {
        self.index.retain(|key, &mut slot| {
            if keep(key, self.values[slot].as_mut().expect("live row")) {
                return true;
            }
            self.values[slot] = None;
            self.free.push(slot);
            false
        });
    }
}

/// Iterates live rows in key order, independent of storage position.
pub struct Entries<'a, V> {
    positions: btree_map::Iter<'a, RowKey, usize>,
    values: &'a [Option<V>],
}

impl<'a, V> Iterator for Entries<'a, V> {
    type Item = (&'a RowKey, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        let (key, &slot) = self.positions.next()?;
        Some((key, self.values[slot].as_ref().expect("live row")))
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
    let mut expected = BTreeMap::new();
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
    assert!(rows.into_iter().eq(&expected));
    let mut reordered = RowTable::default();
    for (key, value) in expected.iter().rev() {
        reordered.insert(key.clone(), *value);
    }
    assert_eq!(rows, reordered);
}
