//! Ordered tables for verified plans and browser state.

use std::{borrow::Borrow, mem, ops::Index, slice};

// Public constructors in tooling accept standard collections. The startup
// module only exchanges bytes, so it can use flat tables throughout.
// Lookup and Visited are only for probes. In particular, no iteration of
// their keys can decide the order of validation, execution or fuel charges.
commonfabric_core_oplib::select_build! {
    browser {
        pub(super) use std::collections::{HashMap as Lookup, HashSet as Visited};
        pub use PlanMap as PlanTable;
        pub use PlanSet as PlanKeys;
    }
    full {
        pub(super) use std::collections::{BTreeMap as Lookup, BTreeSet as Visited};
        pub use std::collections::{BTreeMap as PlanTable, BTreeSet as PlanKeys};
    }
}

pub use commonfabric_core_oplib::collections::stable_sort_by;

/// Sorts wire keys and decoded tables by their respective orderings.
pub(super) fn sort_entries<K: Ord, V>(entries: &mut [(K, V)]) {
    stable_sort_by(entries, |a, b| a.0.cmp(&b.0));
}

/// Returns the first repeated ID's position in input order.
///
/// Validation visits entries in wire order, even when different checks fail
/// at different positions. Stable sorting keeps the first occurrence of
/// each ID ahead of all its duplicates.
pub fn first_duplicate(ids: impl Iterator<Item = u32>) -> Option<usize> {
    let mut indexed: Vec<_> = ids.enumerate().map(|(index, id)| (id, index)).collect();
    first_repeat(&mut indexed)
}

fn first_repeat(indexed: &mut [(u32, usize)]) -> Option<usize> {
    sort_entries(indexed);
    indexed
        .windows(2)
        .filter(|pair| pair[0].0 == pair[1].0)
        .map(|pair| pair[1].1)
        .min()
}

/// A plan table stored contiguously in key order.
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
pub struct PlanMap<K, V>(Vec<(K, V)>);

impl<K, V> PlanMap<K, V> {
    /// Constructs an empty table.
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Returns the number of entries.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns whether the table has no entries.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Iterates over keys and values in key order.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&K, &V)> + ExactSizeIterator {
        self.into_iter()
    }

    /// Visits mutable values with their immutable keys.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut V)> {
        self.0.iter_mut().map(|(key, value)| (&*key, value))
    }

    /// Visits mutable values in key order.
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.0.iter_mut().map(|(_, value)| value)
    }

    /// Iterates over keys in key order.
    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &K> + ExactSizeIterator {
        self.0.iter().map(|(key, _)| key)
    }

    /// Iterates over values in key order.
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> + ExactSizeIterator {
        self.0.iter().map(|(_, value)| value)
    }

    /// Consumes the values in key order.
    pub fn into_values(self) -> impl Iterator<Item = V> {
        self.0.into_iter().map(|(_, value)| value)
    }

    /// Consumes the keys in order.
    pub fn into_keys(self) -> impl Iterator<Item = K> {
        self.0.into_iter().map(|(key, _)| key)
    }

    /// Removes all entries.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Retains only entries matching the predicate.
    pub fn retain<F: FnMut(&K, &mut V) -> bool>(&mut self, mut keep: F) {
        self.0.retain_mut(|(key, value)| keep(&*key, value));
    }

    /// Returns the entry with the smallest key.
    pub fn first_key_value(&self) -> Option<(&K, &V)> {
        self.0.first().map(entry_ref)
    }

    /// Returns the entry with the largest key.
    pub fn last_key_value(&self) -> Option<(&K, &V)> {
        self.0.last().map(entry_ref)
    }
}

/// Exclusive access to one key in a plan table.
pub struct PlanEntry<'a, K, V>(&'a mut PlanMap<K, V>, K);

impl<'a, K: Ord, V> PlanEntry<'a, K, V> {
    /// Returns the value, creating a default on the first lookup.
    pub fn or_default(self) -> &'a mut V
    where
        V: Default,
    {
        self.or_insert_with(V::default)
    }

    /// Keeps the first value recorded for the key.
    pub fn or_insert(self, value: V) -> &'a mut V {
        self.or_insert_with(|| value)
    }

    /// Inserts the value that `create` returns if the key is absent.
    pub fn or_insert_with(self, create: impl FnOnce() -> V) -> &'a mut V {
        let Self(map, key) = self;
        let index = map.position(&key).unwrap_or_else(|index| {
            map.0.insert(index, (key, create()));
            index
        });
        &mut map.0[index].1
    }
}

impl<K: Ord, V> PlanMap<K, V> {
    fn position<Q: Ord + ?Sized>(&self, key: &Q) -> Result<usize, usize>
    where
        K: Borrow<Q>,
    {
        self.0
            .binary_search_by(|(entry, _)| entry.borrow().cmp(key))
    }

    /// Visits entries in an inclusive key range.
    pub fn range(&self, range: std::ops::RangeInclusive<K>) -> impl Iterator<Item = (&K, &V)> {
        let start = self.0.partition_point(|(key, _)| key < range.start());
        self.0[start..]
            .iter()
            .take_while(move |(key, _)| key <= range.end())
            .map(entry_ref)
    }

    /// Returns the value associated with a key.
    pub fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.position(key).ok().map(|index| &self.0[index].1)
    }

    /// Returns a mutable value without exposing its key for mutation.
    pub fn get_mut<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
    {
        let index = self.position(key).ok()?;
        Some(&mut self.0[index].1)
    }

    /// Removes the entry matching the borrowed key.
    pub fn remove<Q: Ord + ?Sized>(&mut self, key: &Q) -> Option<V>
    where
        K: Borrow<Q>,
    {
        let index = self.position(key).ok()?;
        Some(self.0.remove(index).1)
    }

    /// Opens an entry for an in-place update.
    pub fn entry(&mut self, key: K) -> PlanEntry<'_, K, V> {
        PlanEntry(self, key)
    }

    /// Returns whether the table contains the key.
    pub fn contains_key<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.position(key).is_ok()
    }

    /// Inserts a value and returns any previous value for the key.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        match self.position(&key) {
            Ok(index) => Some(mem::replace(&mut self.0[index].1, value)),
            Err(index) => {
                self.0.insert(index, (key, value));
                None
            }
        }
    }

    /// Takes ownership of a batch, retaining the last value for each key.
    pub fn from_entries(mut entries: Vec<(K, V)>) -> Self {
        sort_entries(&mut entries);
        entries.dedup_by(|later, earlier| {
            if later.0 == earlier.0 {
                mem::swap(&mut later.1, &mut earlier.1);
                true
            } else {
                false
            }
        });
        Self(entries)
    }

    /// Sorts decoded entries by key and rejects duplicate keys.
    #[cfg_attr(target_arch = "wasm32", inline(always))]
    pub fn from_unique(mut entries: Vec<(K, V)>) -> Option<Self> {
        commonfabric_core_oplib::collections::sort_unique_by(&mut entries, |a, b| a.0.cmp(&b.0))
            .then_some(Self(entries))
    }
}

impl<K, V> Default for PlanMap<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: std::fmt::Debug, V: std::fmt::Debug> std::fmt::Debug for PlanMap<K, V> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_map().entries(self).finish()
    }
}

impl<K: Ord, V> FromIterator<(K, V)> for PlanMap<K, V> {
    fn from_iter<T: IntoIterator<Item = (K, V)>>(entries: T) -> Self {
        Self::from_entries(entries.into_iter().collect())
    }
}

impl<K: Ord, V> Extend<(K, V)> for PlanMap<K, V> {
    fn extend<T: IntoIterator<Item = (K, V)>>(&mut self, pairs: T) {
        for (key, value) in pairs {
            self.insert(key, value);
        }
    }
}

impl<K: Ord, V, const N: usize> From<[(K, V); N]> for PlanMap<K, V> {
    fn from(entries: [(K, V); N]) -> Self {
        entries.into_iter().collect()
    }
}

impl<K, V> IntoIterator for PlanMap<K, V> {
    type Item = (K, V);
    type IntoIter = std::vec::IntoIter<Self::Item>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

fn entry_ref<K, V>((key, value): &(K, V)) -> (&K, &V) {
    (key, value)
}

/// Borrows table entries directly so traversals share the slice cursor.
#[derive(Debug)]
pub struct Entries<'a, K, V>(slice::Iter<'a, (K, V)>);

impl<K, V> Clone for Entries<'_, K, V> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<K, V> std::iter::FusedIterator for Entries<'_, K, V> {}

impl<'a, K, V> Iterator for Entries<'a, K, V> {
    type Item = (&'a K, &'a V);

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(entry_ref)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl<K, V> DoubleEndedIterator for Entries<'_, K, V> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(entry_ref)
    }
}

impl<K, V> ExactSizeIterator for Entries<'_, K, V> {}

impl<'a, K, V> IntoIterator for &'a PlanMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = Entries<'a, K, V>;

    fn into_iter(self) -> Self::IntoIter {
        Entries(self.0.iter())
    }
}

impl<K: Ord + Borrow<Q>, Q: Ord + ?Sized, V> Index<&Q> for PlanMap<K, V> {
    type Output = V;

    fn index(&self, key: &Q) -> &Self::Output {
        self.get(key).expect("key exists in plan table")
    }
}

/// An ordered set with one copy of each key.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PlanSet<K> {
    entries: PlanMap<K, ()>,
}

impl<K> Default for PlanSet<K> {
    fn default() -> Self {
        Self {
            entries: PlanMap::new(),
        }
    }
}

impl<K: Ord> PlanSet<K> {
    /// Constructs an empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Admits a set only when every decoded key is distinct.
    pub(super) fn from_unique(keys: Vec<(K, ())>) -> Option<Self> {
        PlanMap::from_unique(keys).map(|entries| Self { entries })
    }

    /// Removes all keys.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Returns the number of distinct keys.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the set has no keys.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Visits the keys in order.
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &K> + ExactSizeIterator {
        self.into_iter()
    }

    /// Returns the smallest key.
    pub fn first(&self) -> Option<&K> {
        self.iter().next()
    }

    /// Returns whether the key was absent.
    pub fn insert(&mut self, key: K) -> bool {
        self.entries.insert(key, ()).is_none()
    }

    /// Returns whether the set includes the key.
    pub fn contains<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: Borrow<Q>,
    {
        self.entries.contains_key(key)
    }

    /// Removes a key and returns whether it was present.
    pub fn remove(&mut self, key: &K) -> bool {
        self.entries.remove(key).is_some()
    }

    /// Returns whether every key occurs in the other set.
    pub fn is_subset(&self, other: &Self) -> bool {
        self.len() <= other.len() && self.iter().all(|key| other.contains(key))
    }

    /// Retains the keys selected by the predicate.
    pub fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        self.entries.0.retain(|(key, ())| keep(key));
    }
}

impl<K: Ord> FromIterator<K> for PlanSet<K> {
    fn from_iter<T: IntoIterator<Item = K>>(keys: T) -> Self {
        Self {
            entries: keys.into_iter().map(|key| (key, ())).collect(),
        }
    }
}

impl<K: Ord, const N: usize> From<[K; N]> for PlanSet<K> {
    fn from(keys: [K; N]) -> Self {
        keys.into_iter().collect()
    }
}

impl<'a, K: Copy + Ord> Extend<&'a K> for PlanSet<K> {
    fn extend<T: IntoIterator<Item = &'a K>>(&mut self, keys: T) {
        self.extend(keys.into_iter().copied());
    }
}

impl<K: Ord> Extend<K> for PlanSet<K> {
    fn extend<T: IntoIterator<Item = K>>(&mut self, keys: T) {
        for key in keys {
            self.insert(key);
        }
    }
}

/// Iterates over set keys without carrying a mapping function.
#[derive(Debug)]
pub struct Keys<'a, K>(slice::Iter<'a, (K, ())>);

impl<K> Clone for Keys<'_, K> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<K> std::iter::FusedIterator for Keys<'_, K> {}

impl<'a, K> Iterator for Keys<'a, K> {
    type Item = &'a K;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next().map(|(key, ())| key)
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}

impl<K> DoubleEndedIterator for Keys<'_, K> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.0.next_back().map(|(key, ())| key)
    }
}

impl<K> ExactSizeIterator for Keys<'_, K> {}

impl<'a, K> IntoIterator for &'a PlanSet<K> {
    type Item = &'a K;
    type IntoIter = Keys<'a, K>;

    fn into_iter(self) -> Self::IntoIter {
        Keys(self.entries.0.iter())
    }
}

impl<K> IntoIterator for PlanSet<K> {
    type Item = K;
    type IntoIter = std::iter::Map<std::vec::IntoIter<(K, ())>, fn((K, ())) -> K>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.0.into_iter().map(|(key, ())| key)
    }
}

#[test]
fn sorting_keeps_the_input_order_of_tied_scores() {
    let mut scores: Vec<_> = (0..1024).map(|id| (id * 53 % 29, id)).collect();
    let mut expected = scores.clone();
    expected.sort_by_key(|&(score, _)| score);
    sort_entries(&mut scores);
    assert_eq!(scores, expected);
}

#[test]
fn flat_tables_match_ordered_collections_for_repeated_and_sparse_keys() {
    let pairs = (0..1024).map(|i| (i * 103 % 257, i));
    let expected = pairs.clone().collect::<std::collections::BTreeMap<_, _>>();
    let mut table: PlanMap<_, _> = pairs.collect();
    assert!(table.iter().eq(expected.iter()));
    assert!(table.range(128..=256).eq(expected.range(128..=256)));
    assert_eq!(table.insert(1, 7), Some(expected[&1]));
    assert_eq!(table.remove(&1), Some(7));
    assert_eq!(table.get(&1), None);
    assert_eq!(table.get(&257), None);
    assert_eq!(*table.entry(257).or_insert(8), 8);
    assert_eq!(*table.entry(257).or_insert(9), 8);
    assert_eq!(table.insert(u32::MAX, 3), None);
    assert_eq!(table[&u32::MAX], 3);
    let mut keys = PlanSet::from([u32::MAX, 1, 128, 1]);
    assert_eq!(keys.iter().copied().collect::<Vec<_>>(), [1, 128, u32::MAX]);
    assert!(!keys.insert(1));
    assert!(keys.remove(&128));
    assert!(keys.is_subset(&PlanSet::from([1, 2, u32::MAX])));
    assert!(!keys.is_subset(&PlanSet::from([1, 2])));
    keys.extend(&[3, 1, 3]);
    assert!(keys.iter().copied().eq([1, 3, u32::MAX]));
}

#[test]
fn duplicate_detection_reports_the_earliest_repeat_in_wire_order() {
    for ids in [vec![], vec![0], vec![u32::MAX, 1, 0]] {
        assert_eq!(first_duplicate(ids.into_iter()), None);
    }
    assert_eq!(first_duplicate([9, 1, 9, 1, 9].into_iter()), Some(2));
}
