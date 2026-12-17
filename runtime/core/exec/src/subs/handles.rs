//! Demand leases shared by loaded rows and mounted subscriptions (VIEW-92).

use std::collections::{BTreeMap, BTreeSet};

/// Each owner contributes one hold per distinct target. Changes within
/// one turn cancel before the directory takes the lease transitions.
pub struct Handles<K, T> {
    owners: BTreeMap<K, BTreeSet<T>>,
    counts: BTreeMap<T, usize>,
    transitions: BTreeMap<T, bool>,
}

impl<K, T> Default for Handles<K, T> {
    fn default() -> Self {
        Self {
            owners: BTreeMap::new(),
            counts: BTreeMap::new(),
            transitions: BTreeMap::new(),
        }
    }
}

impl<K: Ord, T: Ord + Clone> Handles<K, T> {
    /// Replaces one row or binding. An empty replacement unloads it.
    pub fn replace(&mut self, owner: K, next: BTreeSet<T>) {
        let old = self.owners.remove(&owner).unwrap_or_default();
        for target in old.difference(&next) {
            let count = self.counts.get_mut(target).expect("owned target");
            *count -= 1;
            if *count == 0 {
                self.counts.remove(target);
                self.transition(target, false);
            }
        }
        for target in next.difference(&old) {
            let count = self.counts.entry(target.clone()).or_default();
            *count += 1;
            if *count == 1 {
                self.transition(target, true);
            }
        }
        if !next.is_empty() {
            self.owners.insert(owner, next);
        }
    }

    fn transition(&mut self, target: &T, acquire: bool) {
        if self.transitions.remove(target).is_none() {
            self.transitions.insert(target.clone(), acquire);
        }
    }

    /// Returns first holds and last releases since the previous drain.
    pub fn take_changes(&mut self) -> BTreeMap<T, bool> {
        std::mem::take(&mut self.transitions)
    }

    /// Counts live owners of an upstream target.
    pub fn count(&self, target: &T) -> usize {
        self.counts.get(target).copied().unwrap_or_default()
    }
}
