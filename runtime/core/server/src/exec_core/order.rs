//! The order in which an open page holds its stored rows.
//!
//! A stored position counts every row of its list, also those that the reader
//! may not see (LABEL-81). So a page gets keys that depend only on the rows
//! which it was sent.

use super::*;

/// The distance between the keys of two rows that follow each other. It leaves
/// room for 32 rows that are each put directly after the same row.
const GAP: u64 = 1 << 32;

/// The stored positions of the rows that a page holds. The page's recipient has
/// the keys that stand for them.
#[derive(Clone, Default)]
pub(crate) struct Order(BTreeMap<RelationId, Arc<BTreeMap<[u8; 32], u64>>>);

impl Order {
    /// Numbers the rows of a first message.
    pub fn first<'a>(rows: impl Iterator<Item = &'a mut ConfirmedRow>) -> Self {
        let mut lists = BTreeMap::<RelationId, Vec<_>>::new();
        for entry in rows {
            entry.row.version = 0;
            if let Some(stored) = position(&entry.row) {
                let list = lists.entry(entry.relation).or_default();
                list.push((stored, &mut entry.row));
            }
        }
        let number = |(relation, mut list): (RelationId, Vec<(u64, &mut image::Row)>)| {
            list.sort_unstable_by_key(|(stored, row)| (*stored, row.id));
            let positions = (1..)
                .zip(list)
                .map(|(n, (stored, row))| {
                    row.occurrence = Some(bytes(n * GAP));
                    (row.id, stored)
                })
                .collect();
            (relation, Arc::new(positions))
        };
        Self(lists.into_iter().map(number).collect())
    }

    /// Replaces the stored positions in `edits` by the page's own keys. An edit
    /// that then changes nothing is left out. A row that the edits do not name
    /// gets an edit only if its list has no free key left where a row was put.
    pub fn edit(&mut self, recipient: &Recipient, sub: u32, edits: &mut Vec<client::RowEdit>) {
        use client::RowEdit::{Put, PutSupport, Remove};
        let held = |id: &[u8; 32]| recipient.confirmed(sub, id);
        let mut placed = BTreeSet::new();
        let mut named = BTreeMap::new();
        for (index, edit) in edits.iter_mut().enumerate() {
            match edit {
                Put(entry) | PutSupport(entry) => {
                    let ConfirmedRow { relation, row } = &mut **entry;
                    let stored = position(row);
                    if self.place(*relation, row.id, stored) {
                        placed.insert(*relation);
                    }
                    row.version = 0;
                    row.occurrence = stored
                        .and_then(|_| held(&row.id).and_then(|old| old.row.occurrence.clone()));
                    named.insert(row.id, index);
                }
                Remove { relation, id } => {
                    self.place(*relation, *id, None);
                }
            }
        }
        for relation in placed {
            let Some(positions) = self.0.get(&relation) else {
                continue;
            };
            let mut list: Vec<_> = positions
                .iter()
                .map(|(id, stored)| (*stored, *id))
                .collect();
            list.sort_unstable();
            let old: Vec<_> = list
                .iter()
                .map(|(_, id)| held(id).and_then(|entry| position(&entry.row)))
                .collect();
            for (((_, id), old), new) in list.iter().zip(&old).zip(keys(&old)) {
                if *old == Some(new) {
                    continue;
                }
                if !named.contains_key(id)
                    && let Some(row) = held(id)
                {
                    let supports = recipient.supports(sub, id);
                    named.insert(*id, edits.len());
                    edits.push(if supports { PutSupport } else { Put }(Box::new(
                        row.clone(),
                    )));
                }
                if let Some(&index) = named.get(id)
                    && let Put(entry) | PutSupport(entry) = &mut edits[index]
                {
                    entry.row.occurrence = Some(bytes(new));
                }
            }
        }
        edits.retain(|edit| match edit {
            Put(entry) | PutSupport(entry) => {
                held(&entry.row.id).is_none_or(|old| old.row != entry.row)
            }
            Remove { .. } => true,
        });
    }

    /// Notes the stored position of a row, and says whether it is another one.
    fn place(&mut self, relation: RelationId, id: [u8; 32], stored: Option<u64>) -> bool {
        let old = self.0.get(&relation).and_then(|list| list.get(&id));
        if old.copied() == stored {
            return false;
        }
        let list = Arc::make_mut(self.0.entry(relation).or_default());
        match stored {
            Some(stored) => list.insert(id, stored),
            None => list.remove(&id),
        };
        true
    }
}

fn position(row: &image::Row) -> Option<u64> {
    let bytes = row.occurrence.as_deref()?.try_into().ok()?;
    Some(u64::from_be_bytes(bytes))
}

fn bytes(key: u64) -> Vec<u8> {
    key.to_be_bytes().to_vec()
}

/// Gives each row of a list a key, in rising order. `old` has the keys that the
/// rows have now, in the order of the list. As many as possible stay.
fn keys(old: &[Option<u64>]) -> Vec<u64> {
    let mut keys = Vec::with_capacity(old.len());
    let mut low = 0u64;
    for end in rising(old).into_iter().chain([old.len()]) {
        let count = (end - keys.len()) as u64;
        let high = old.get(end).copied().flatten();
        let step = high.map_or(GAP, |high| (high - low) / (count + 1));
        let last = step.checked_mul(count).and_then(|n| low.checked_add(n));
        if count > 0 && (step == 0 || last.is_none()) {
            return (1..=old.len() as u64).map(|n| n * GAP).collect();
        }
        keys.extend((1..=count).map(|n| low + n * step));
        if let Some(high) = high {
            keys.push(high);
            low = high;
        }
    }
    keys
}

/// The indexes of a longest rising sequence of the keys.
fn rising(keys: &[Option<u64>]) -> Vec<usize> {
    // For each length, the index at which the lowest sequence of it ends.
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![None; keys.len()];
    for (index, key) in keys.iter().enumerate() {
        let Some(key) = key else { continue };
        let length = ends.partition_point(|&end| keys[end] < Some(*key));
        before[index] = length.checked_sub(1).map(|shorter| ends[shorter]);
        if length == ends.len() {
            ends.push(index);
        } else {
            ends[length] = index;
        }
    }
    let mut next = ends.last().copied();
    let mut found = Vec::with_capacity(ends.len());
    while let Some(index) = next {
        found.push(index);
        next = before[index];
    }
    found.reverse();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn number(keys: &[u64]) -> Vec<Option<u64>> {
        keys.iter().copied().map(Some).collect()
    }

    #[test]
    fn a_row_gets_a_key_between_its_neighbors() {
        assert_eq!(keys(&[None, None]), [GAP, 2 * GAP]);
        assert_eq!(keys(&[Some(5), None]), [5, 5 + GAP]);
        assert_eq!(keys(&[None, Some(GAP)]), [GAP / 2, GAP]);
        assert_eq!(keys(&[Some(10), None, None, Some(40)]), [10, 20, 30, 40]);
    }

    #[test]
    fn a_moved_row_is_the_only_one_with_a_new_key() {
        assert_eq!(keys(&number(&[20, 30, 40, 10])), [20, 30, 40, 40 + GAP]);
        assert_eq!(keys(&number(&[40, 10, 20, 30])), [5, 10, 20, 30]);
        assert_eq!(keys(&number(&[10, 40, 20, 50])), [10, 15, 20, 50]);
    }

    #[test]
    fn a_list_without_a_free_key_is_numbered_again() {
        assert_eq!(keys(&[Some(7), None, Some(8)]), [GAP, 2 * GAP, 3 * GAP]);
        assert_eq!(keys(&[Some(u64::MAX), None]), [GAP, 2 * GAP]);
    }

    /// The keys follow the order of the list, and each change gives a new key to
    /// one row at most, unless it numbers the whole list again.
    #[test]
    fn keys_follow_random_changes_of_a_list() {
        let mut state = 7u64;
        let mut random = |limit: usize| {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as usize % limit
        };
        let mut list: Vec<Option<u64>> = vec![];
        let mut again = 0;
        for _ in 0..1000 {
            let mut row = None;
            match random(4) {
                0 if list.len() > 40 => {
                    list.remove(random(list.len()));
                    continue;
                }
                1 if !list.is_empty() => row = list.remove(random(list.len())),
                _ => {}
            }
            // Half of the changes put a row directly after the first one.
            let at = if random(2) == 0 {
                1.min(list.len())
            } else {
                random(list.len() + 1)
            };
            list.insert(at, row);
            let new = keys(&list);
            assert!(new.is_sorted_by(|a, b| a < b) && new[0] > 0, "{new:?}");
            if new.iter().zip(1..).all(|(key, n)| *key == n * GAP) {
                again += 1;
            } else {
                let changed = list
                    .iter()
                    .zip(&new)
                    .filter(|(old, new)| **old != Some(**new));
                assert!(changed.count() <= 1, "{list:?} {new:?}");
            }
            list = number(&new);
        }
        assert!(again < 100, "{again}");
    }
}
