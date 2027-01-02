//! Shares one in-place heapsort across label component types in WebAssembly.
//! The functions are generic, so that the proofs can translate them, and `sort`
//! uses only the instance for `dyn Entries`.

trait Entries {
    fn less(&self, i: usize, j: usize) -> bool;
    fn swap(&mut self, i: usize, j: usize);
}

impl<T: Ord> Entries for &mut [T] {
    fn less(&self, i: usize, j: usize) -> bool {
        self[i].cmp(&self[j]).is_lt()
    }

    fn swap(&mut self, i: usize, j: usize) {
        <[T]>::swap(self, i, j);
    }
}

/// Orders the components before deduplication without allocating scratch space.
pub(super) fn sort<T: Ord>(mut values: &mut [T]) {
    heapsort::<dyn Entries>(values.len(), &mut values);
}

#[inline(never)]
fn heapsort<E: Entries + ?Sized>(len: usize, entries: &mut E) {
    for root in (0..len / 2).rev() {
        sift(entries, root, len);
    }
    for end in (1..len).rev() {
        entries.swap(0, end);
        sift(entries, 0, end);
    }
}

/// Restores the max heap below a root whose children are already heaps.
fn sift<E: Entries + ?Sized>(entries: &mut E, mut root: usize, end: usize) {
    while root < end / 2 {
        let left = 2 * root + 1;
        let child = left + usize::from(left + 1 < end && entries.less(left, left + 1));
        if !entries.less(root, child) {
            break;
        }
        entries.swap(root, child);
        root = child;
    }
}

#[test]
fn orders_empty_sparse_reversed_and_repeated_keys_like_slice_sort() {
    for len in 0..130 {
        let mut values: Vec<_> = (0..len).rev().map(|i| (i * 17) % 43).collect();
        let mut expected = values.clone();
        expected.sort_unstable();
        sort(&mut values);
        assert_eq!(values, expected);
    }
}
