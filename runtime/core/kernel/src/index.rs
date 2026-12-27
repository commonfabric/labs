//! Grow-only indexes for WebAssembly interning and verification.

use std::{borrow::Borrow, mem};

/// Each set bit in the length denotes a sorted run, largest first. Inserting
/// a new key merges the trailing runs by sorting just the affected suffix.
/// Each entry participates in at most one sort per level, even for reversed
/// keys. Lookups and amortized insertions take O(log² n) comparisons.
pub struct Index<K, V>(Vec<(K, V)>);

impl<K: Ord, V: Ord> Index<K, V> {
    /// Constructs an empty index.
    pub fn new() -> Self {
        Self(Vec::new())
    }

    fn position<Q: Ord + ?Sized>(&self, key: &Q) -> Option<usize>
    where
        K: Borrow<Q>,
    {
        let mut end = self.0.len();
        while end != 0 {
            let start = end & (end - 1);
            if let Ok(i) = self.0[start..end].binary_search_by(|(k, _)| k.borrow().cmp(key)) {
                return Some(start + i);
            }
            end = start;
        }
        None
    }

    /// Returns the current value of a borrowed key.
    pub fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
    {
        self.position(key).map(|i| &self.0[i].1)
    }

    /// Replaces a value in place or starts a new run.
    pub fn insert(&mut self, key: K, value: V) -> Option<V> {
        if let Some(i) = self.position(&key) {
            return Some(mem::replace(&mut self.0[i].1, value));
        }
        self.append(key, value);
        None
    }

    fn append(&mut self, key: K, value: V) {
        self.0.push((key, value));
        let end = self.0.len();
        super::order::sort(&mut self.0[end & (end - 1)..]);
    }

    /// Discards all entries while retaining storage.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Returns the number of distinct keys.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns whether the index contains no keys.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl<K, V> From<[(K, V); 1]> for Index<K, V> {
    fn from(pair: [(K, V); 1]) -> Self {
        Self(Vec::from(pair))
    }
}

impl<K: Ord, V: Ord> Default for Index<K, V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<K: Ord> Index<K, ()> {
    /// Reuses the canonical key when interning equal values.
    pub fn intern(&mut self, key: &mut K)
    where
        K: Clone,
    {
        if let Some(i) = self.position(key) {
            *key = self.0[i].0.clone();
        } else {
            self.append(key.clone(), ());
        }
    }
}

/// Tracks membership without exposing the run order to callers.
pub struct Seen<K>(Index<K, ()>);

impl<K: Ord> Default for Seen<K> {
    fn default() -> Self {
        Self(Index::new())
    }
}

impl<K: Ord> Seen<K> {
    /// Reports whether this is the first visit to a key.
    pub fn insert(&mut self, key: K) -> bool {
        self.0.insert(key, ()).is_none()
    }

    /// Reports whether the key has already been visited.
    pub fn contains(&self, key: &K) -> bool {
        self.0.get(key).is_some()
    }

    /// Reports whether no key has been visited.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, sync::Arc};

    #[test]
    fn membership_survives_runs_in_descending_order() {
        let mut seen = super::Seen::default();
        assert!(seen.is_empty());
        for key in (0..257).rev() {
            assert!(seen.insert(key));
            assert!(!seen.insert(key));
        }
        assert!(!seen.is_empty());
        assert!((0..257).all(|key| seen.contains(&key)));
        assert!(!seen.contains(&257));
    }

    #[test]
    fn descending_and_repeated_keys_survive_every_run_boundary() {
        let mut index = Index::new();
        let mut expected = BTreeMap::new();
        for n in 0..1025 {
            let key = (1024 - n) % 513;
            assert_eq!(index.insert(key, n), expected.insert(key, n));
            assert_eq!(index.len(), expected.len());
            for (key, value) in &expected {
                assert_eq!(index.get(key), Some(value));
            }
            assert_eq!(index.get(&513), None);
        }
        index.clear();
        assert!(index.is_empty());
        assert_eq!(index.get(&0), None);
        assert_eq!(index.insert(0, 1), None);
    }

    #[test]
    fn equal_keys_share_the_first_allocation_across_runs() {
        let mut index = Index::new();
        let mut first = Arc::new(7);
        index.intern(&mut first);
        for i in 0..7 {
            index.intern(&mut Arc::new(i));
        }
        let mut again = Arc::new(7);
        index.intern(&mut again);
        assert!(Arc::ptr_eq(&first, &again));
        assert_eq!(index.len(), 8);
    }
}
