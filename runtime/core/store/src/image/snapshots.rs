//! Registers exact roots for SQLite transactions and publishes durable heads.

use std::{
    collections::BTreeMap,
    ops::Deref,
    sync::{Arc, Mutex},
};

use super::{Positions, Root, Stamp};

#[derive(Default)]
struct Retained(BTreeMap<Stamp, (Arc<Root>, usize)>);

struct Published {
    root: Arc<Root>,
    admitting: BTreeMap<Stamp, usize>,
    history: BTreeMap<Stamp, Arc<Root>>,
}

/// Protects every durable position a transaction can establish while opening.
/// Once SQLite's positions are known, a snapshot guard pins just that root.
pub struct SnapshotAdmission {
    reader: ImageReader,
    basis: Stamp,
}

impl SnapshotAdmission {
    /// Pins the transaction's exact root once its batch has been published.
    pub fn retain_for_snapshot(&self, positions: &Positions) -> Option<SnapshotGuard> {
        (positions.stamp() >= self.basis)
            .then(|| self.reader.retain_for_snapshot(positions))
            .flatten()
    }
}

impl Drop for SnapshotAdmission {
    fn drop(&mut self) {
        let retired = {
            let mut published = self
                .reader
                .durable
                .lock()
                .expect("Durable root is available");
            let count = published
                .admitting
                .get_mut(&self.basis)
                .expect("Registered admission");
            *count -= 1;
            if *count > 0 {
                return;
            }
            published.admitting.remove(&self.basis);
            let keep = published
                .admitting
                .first_key_value()
                .map(|(&stamp, _)| stamp);
            let history =
                keep.map_or_else(BTreeMap::new, |stamp| published.history.split_off(&stamp));
            std::mem::replace(&mut published.history, history)
        };
        drop(retired);
    }
}

/// A pinned root matched to a SQLite read transaction's full positions.
/// Dropping the last guard for a position releases the registry's root.
pub struct SnapshotGuard {
    retained: Arc<Mutex<Retained>>,
    root: Arc<Root>,
}

impl Deref for SnapshotGuard {
    type Target = Root;

    fn deref(&self) -> &Root {
        &self.root
    }
}

impl Drop for SnapshotGuard {
    fn drop(&mut self) {
        let mut retained = self
            .retained
            .lock()
            .expect("Snapshot registry is available");
        let stamp = self.root.positions().stamp();
        let count = &mut retained.0.get_mut(&stamp).expect("Registered snapshot").1;
        *count -= 1;
        if *count == 0 {
            retained.0.remove(&stamp);
        }
    }
}

/// Gives readers access to durable roots independently of the sequencer.
#[derive(Clone)]
pub struct ImageReader {
    durable: Arc<Mutex<Published>>,
    retained: Arc<Mutex<Retained>>,
}

impl ImageReader {
    pub(super) fn new(root: Arc<Root>) -> Self {
        Self {
            durable: Arc::new(Mutex::new(Published {
                root,
                admitting: BTreeMap::new(),
                history: BTreeMap::new(),
            })),
            retained: Arc::new(Mutex::new(Retained::default())),
        }
    }

    /// Clones the published pointer in a short critical section. All reads
    /// through the returned root are independent of publication.
    pub fn durable(&self) -> Arc<Root> {
        self.durable
            .lock()
            .expect("Durable root is available")
            .root
            .clone()
    }

    /// Registers before starting a SQLite transaction that may race publication.
    pub fn admit_snapshot(&self) -> SnapshotAdmission {
        let mut published = self.durable.lock().expect("Durable root is available");
        let basis = published.root.positions().stamp();
        *published.admitting.entry(basis).or_default() += 1;
        SnapshotAdmission {
            reader: self.clone(),
            basis,
        }
    }

    /// Pins the current durable position for an image read.
    pub fn pin_durable(&self) -> SnapshotGuard {
        self.retain(None).expect("Current root exists")
    }

    /// Pins exact positions if they are current or already registered.
    /// Start with `admit_snapshot` when a SQLite transaction races publication.
    pub fn retain_for_snapshot(&self, positions: &Positions) -> Option<SnapshotGuard> {
        self.retain(Some(positions))
    }

    /// Releases a snapshot registration. Dropping its guard has the same effect.
    pub fn release_snapshot(&self, token: SnapshotGuard) {
        drop(token);
    }

    fn retain(&self, positions: Option<&Positions>) -> Option<SnapshotGuard> {
        let mut retained = self
            .retained
            .lock()
            .expect("Snapshot registry is available");
        let candidate = {
            let published = self.durable.lock().expect("Durable root is available");
            match positions {
                None => Some(published.root.clone()),
                Some(positions) if positions == published.root.positions() => {
                    Some(published.root.clone())
                }
                Some(positions) => published.history.get(&positions.stamp()).cloned(),
            }
        };
        let stamp = positions.map_or_else(
            || {
                candidate
                    .as_ref()
                    .expect("Current root")
                    .positions()
                    .stamp()
            },
            Positions::stamp,
        );
        let (root, count) = match retained.0.entry(stamp) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let root = candidate
                    .filter(|root| positions.is_none_or(|position| position == root.positions()))?;
                entry.insert((root, 0))
            }
        };
        if positions.is_some_and(|positions| positions != root.positions()) {
            return None;
        }
        *count += 1;
        Some(SnapshotGuard {
            retained: self.retained.clone(),
            root: root.clone(),
        })
    }

    pub(super) fn publish(&self, root: Arc<Root>) {
        let (old, displaced) = {
            let mut published = self.durable.lock().expect("Durable root is available");
            let old = std::mem::replace(&mut published.root, root);
            let stamp = old.positions().stamp();
            let displaced =
                if !published.admitting.is_empty() && stamp != published.root.positions().stamp() {
                    published.history.insert(stamp, old.clone())
                } else {
                    None
                };
            (old, displaced)
        };
        drop((old, displaced));
    }
}
