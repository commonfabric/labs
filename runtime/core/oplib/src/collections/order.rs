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
    .expect("matching index and scratch lengths");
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

/// Keeps equal values in their input order across all payload layouts.
pub fn stable_sort_by<T>(values: &mut [T], compare: impl Fn(&T, &T) -> Ordering) {
    order_entries(values.len(), &mut (values, compare));
}
