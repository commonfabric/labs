//! Shares the stable permutation loop across browser tables and values.

use std::{cmp::Ordering, mem};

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
    let mut scratch = vec![0; len];
    super::callback::sort_indices(&mut order, &mut scratch, &mut |a, b| {
        Ok(entries.compare(a, b).is_gt())
    })
    .unwrap_or_else(|_| unreachable!("matching index and scratch lengths"));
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

/// Sorts a table and checks for adjacent duplicates with the same comparator.
pub fn sort_unique_by<T>(values: &mut [T], compare: impl Fn(&T, &T) -> Ordering) -> bool {
    let len = values.len();
    sort_unique(len, &mut (values, compare))
}

#[inline(never)]
fn sort_unique(len: usize, entries: &mut dyn Entries) -> bool {
    order_entries(len, entries);
    (1..len).all(|i| !entries.compare(i - 1, i).is_eq())
}

/// Keeps equal values in their input order across all payload layouts.
pub fn stable_sort_by<T>(values: &mut [T], compare: impl Fn(&T, &T) -> Ordering) {
    order_entries(values.len(), &mut (values, compare));
}

/// Local collection operations index at most MAX_ELEMENTS keys. Store the
/// insertion position separately so updates retain enumeration order.
pub(super) struct Positions<K>(Vec<(K, usize)>);

impl<K: Ord> Positions<K> {
    pub(super) fn new() -> Self {
        Self(Vec::new())
    }

    pub(super) fn len(&self) -> usize {
        self.0.len()
    }

    pub(super) fn get<Q: Ord + ?Sized>(&self, key: &Q) -> Option<&usize>
    where
        K: std::borrow::Borrow<Q>,
    {
        let i = self.0.binary_search_by(|(k, _)| k.borrow().cmp(key)).ok()?;
        Some(&self.0[i].1)
    }

    pub(super) fn contains_key<Q: Ord + ?Sized>(&self, key: &Q) -> bool
    where
        K: std::borrow::Borrow<Q>,
    {
        self.get(key).is_some()
    }

    pub(super) fn insert(&mut self, key: K, value: usize) -> Option<usize> {
        match self.0.binary_search_by(|(k, _)| k.cmp(&key)) {
            Ok(i) => Some(mem::replace(&mut self.0[i].1, value)),
            Err(i) => {
                self.0.insert(i, (key, value));
                None
            }
        }
    }
}
