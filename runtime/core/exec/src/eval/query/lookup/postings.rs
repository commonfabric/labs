//! Row positions by the hash of a key, in eight bytes for each.

use std::hash::{DefaultHasher, Hash, Hasher};

/// Finds the rows that can have a key. Keys with one hash give each other's
/// rows too, so a caller tests every row that it is given.
#[derive(Default)]
pub(super) struct Postings {
    /// The hash of a key and the scan position of its row, in this order.
    entries: Vec<(u32, u32)>,
}

impl Postings {
    fn hash(key: &impl Hash) -> u32 {
        let mut state = DefaultHasher::new();
        key.hash(&mut state);
        state.finish() as u32
    }

    /// Adds a row. The postings are complete after `sort`.
    pub(super) fn push(&mut self, key: &impl Hash, position: usize) {
        self.entries.push((Self::hash(key), position as u32));
    }

    /// Puts added rows in their place and drops a key's second mention.
    pub(super) fn sort(&mut self) {
        // The stable sort takes what is sorted already as one run.
        self.entries.sort();
        self.entries.dedup();
        if self.entries.capacity() > self.entries.len() + self.entries.len() / 4 {
            self.entries.shrink_to_fit();
        }
    }

    /// Removes the rows at `positions`, which are sorted.
    pub(super) fn retire(&mut self, positions: &[usize]) {
        self.entries
            .retain(|entry| positions.binary_search(&(entry.1 as usize)).is_err());
    }

    /// The positions of the rows that can have `key`, in scan order.
    pub(super) fn positions(&self, key: &impl Hash) -> impl Iterator<Item = usize> {
        let hash = Self::hash(key);
        let start = self.entries.partition_point(|entry| entry.0 < hash);
        self.entries[start..]
            .iter()
            .take_while(move |entry| entry.0 == hash)
            .map(|entry| entry.1 as usize)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn heap_bytes(&self) -> usize {
        self.entries.capacity() * size_of::<(u32, u32)>()
    }
}

#[test]
fn rows_leave_their_old_key_and_a_repeated_key_counts_once() {
    let mut postings = Postings::default();
    for (key, position) in [("a", 3), ("b", 1), ("a", 0), ("a", 3)] {
        postings.push(&key, position);
    }
    postings.sort();
    let found = |postings: &Postings, key: &str| postings.positions(&key).collect::<Vec<_>>();
    assert_eq!(found(&postings, "a"), [0, 3]);
    assert_eq!(found(&postings, "b"), [1]);
    assert_eq!(found(&postings, "c"), [0; 0]);
    postings.retire(&[0, 1]);
    postings.push(&"c", 0);
    postings.sort();
    assert_eq!(found(&postings, "a"), [3]);
    assert_eq!(found(&postings, "b"), [0; 0]);
    assert_eq!(found(&postings, "c"), [0]);
}
