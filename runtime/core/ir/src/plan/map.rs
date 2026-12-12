//! Ordered tables for verified plans and browser state.

use std::{borrow::Borrow, cmp::Ordering, mem, ops::Index, slice};

// Public constructors in tooling accept standard collections. The startup
// module only exchanges bytes, so it can use flat tables throughout.
commonfabric_core_oplib::select_build! {
    browser {
        pub use PlanMap as PlanTable;
        pub use PlanSet as PlanKeys;
    }
    full {
        pub use std::collections::{BTreeMap as PlanTable, BTreeSet as PlanKeys};
    }
}

// The sort and search loops are shared across all key and payload layouts.
// The typed operations on each slice stay in safe Rust.
trait Entries {
    fn compare(&self, a: usize, b: usize) -> Ordering;
    fn swap(&mut self, a: usize, b: usize);
}

impl<T, F: Fn(&T, &T) -> Ordering> Entries for (&mut [T], F) {
    fn compare(&self, a: usize, b: usize) -> Ordering {
        (self.1)(&self.0[a], &self.0[b])
    }

    fn swap(&mut self, a: usize, b: usize) {
        self.0.swap(a, b);
    }
}

/// Applies a stable ordering by sorting indices and permuting the slice.
#[inline(never)]
fn order_entries(len: usize, entries: &mut dyn Entries) {
    if (1..len).all(|i| !entries.compare(i - 1, i).is_gt()) {
        return;
    }
    let mut order: Vec<_> = (0..len).collect();
    order.sort_unstable_by(|&a, &b| entries.compare(a, b).then(a.cmp(&b)));
    // Each permutation cycle ends at its first displaced entry.
    for start in 0..len {
        let mut dest = start;
        loop {
            let src = mem::replace(&mut order[dest], dest);
            if src == start {
                break;
            }
            entries.swap(dest, src);
            dest = src;
        }
    }
}

/// Sorts wire keys and decoded tables by their respective orderings.
pub(super) fn sort_entries<K: Ord, V>(entries: &mut [(K, V)]) {
    order_entries(
        entries.len(),
        &mut (entries, |a: &(K, V), b: &(K, V)| a.0.cmp(&b.0)),
    );
}

commonfabric_core_oplib::select_build! {
    browser {
        /// Shares one stable sort across plan tables and executor values.
        pub fn stable_sort_by<T>(values: &mut [T], compare: impl Fn(&T, &T) -> Ordering) {
            order_entries(values.len(), &mut (values, compare));
        }
    }
    full {
        /// Retains the input order of values that compare equal.
        pub fn stable_sort_by<T>(values: &mut [T], compare: impl Fn(&T, &T) -> Ordering) {
            values.sort_by(compare);
        }
    }
}

/// Finds a matching key or the insertion point in a sorted table.
#[inline(never)]
fn search(mut end: usize, compare: &dyn Fn(usize) -> Ordering) -> Result<usize, usize> {
    let mut start = 0;
    while start < end {
        let mid = start + (end - start) / 2;
        match compare(mid) {
            Ordering::Less => start = mid + 1,
            Ordering::Greater => end = mid,
            Ordering::Equal => return Ok(mid),
        }
    }
    Err(start)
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
        self.iter().map(|(key, _)| key)
    }

    /// Iterates over values in key order.
    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> + ExactSizeIterator {
        self.iter().map(|(_, value)| value)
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

impl<'a, K: Ord, V: Default> PlanEntry<'a, K, V> {
    /// Returns the value, creating a default on the first lookup.
    pub fn or_default(self) -> &'a mut V {
        let Self(map, key) = self;
        let index = map.position(&key).unwrap_or_else(|index| {
            map.0.insert(index, (key, V::default()));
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
        search(self.len(), &|index| self.0[index].0.borrow().cmp(key))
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

    /// Sorts decoded entries by key and rejects duplicate keys.
    pub(super) fn from_unique(mut entries: Vec<(K, V)>) -> Option<Self> {
        sort_entries(&mut entries);
        if entries.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return None;
        }
        Some(Self(entries))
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
        let mut entries: Vec<_> = entries.into_iter().collect();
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

impl<'a, K, V> IntoIterator for &'a PlanMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = std::iter::Map<slice::Iter<'a, (K, V)>, fn(&'a (K, V)) -> Self::Item>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(entry_ref)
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
        self.entries.keys()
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

impl<K: Ord> Extend<K> for PlanSet<K> {
    fn extend<T: IntoIterator<Item = K>>(&mut self, keys: T) {
        for key in keys {
            self.insert(key);
        }
    }
}

impl<'a, K> IntoIterator for &'a PlanSet<K> {
    type Item = &'a K;
    type IntoIter = std::iter::Map<slice::Iter<'a, (K, ())>, fn(&'a (K, ())) -> &'a K>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.0.iter().map(|(key, ())| key)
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
    assert_eq!(table.insert(u32::MAX, 3), None);
    assert_eq!(table[&u32::MAX], 3);
    let mut keys = PlanSet::from([u32::MAX, 1, 128, 1]);
    assert_eq!(keys.iter().copied().collect::<Vec<_>>(), [1, 128, u32::MAX]);
    assert!(!keys.insert(1));
    assert!(keys.remove(&128));
    assert!(keys.is_subset(&PlanSet::from([1, 2, u32::MAX])));
    assert!(!keys.is_subset(&PlanSet::from([1, 2])));
}
