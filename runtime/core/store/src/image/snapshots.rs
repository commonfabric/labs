//! Registers exact roots for SQLite transactions and publishes durable heads.

use std::{
    mem,
    ops::Deref,
    sync::{Arc, Mutex, MutexGuard},
};

use super::{
    Positions, Root, Stamp,
    storage::{Allocation, Charge, Map, MemoryAccounting},
};

type RootKey = (Stamp, usize);

#[derive(Default)]
struct Registry {
    admitting: Map<Stamp, usize>,
    history: Map<Stamp, Arc<Root>>,
    retained: Map<RootKey, (Arc<Root>, usize)>,
}

/// The handoff holds only pointer swaps and the flag that requests old roots.
struct Published {
    root: Arc<Root>,
    capture: bool,
    pending: Pending,
}

#[derive(Default)]
struct Pending(Option<Box<PendingRoot>>);

struct PendingRoot {
    root: Arc<Root>,
    next: Option<Box<PendingRoot>>,
    _charge: Charge,
}

impl Pending {
    fn push(&mut self, arena: &MemoryAccounting, root: Arc<Root>) {
        self.0 = Some(Box::new(PendingRoot {
            root,
            next: self.0.take(),
            _charge: Charge::new(arena, size_of::<PendingRoot>()),
        }));
    }

    fn pop(&mut self) -> Option<Arc<Root>> {
        let mut entry = self.0.take()?;
        self.0 = entry.next.take();
        Some(entry.root)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        while self.pop().is_some() {}
    }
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
        if positions.stamp() < self.basis {
            return None;
        }
        self.reader.retain_for_snapshot(positions)
    }
}

impl Drop for SnapshotAdmission {
    fn drop(&mut self) {
        let mut registry = self
            .reader
            .registry
            .lock()
            .expect("Snapshot registry is available");
        let count = registry
            .admitting
            .get_mut(&self.basis)
            .expect("Registered admission");
        *count -= 1;
        if *count > 0 {
            return;
        }
        registry.admitting.remove(&self.basis);
        let keep = registry.admitting.first().map(|(&stamp, _)| stamp);
        let pending = {
            let mut published = self.reader.published();
            published.capture = keep.is_some();
            mem::take(&mut published.pending)
        };
        if let Some(keep) = keep {
            self.reader.record_history(&mut registry, pending, keep);
            while registry
                .history
                .first()
                .is_some_and(|(&stamp, _)| stamp < keep)
            {
                registry.history.pop_first();
            }
        } else {
            registry.history = Map::default();
            drop(pending);
        }
    }
}

/// A pinned root matched to a SQLite read transaction's full positions.
/// Each root instance remains registered until its last guard drops.
pub struct SnapshotGuard {
    registry: Arc<Allocation<Mutex<Registry>>>,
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
        let mut registry = self
            .registry
            .lock()
            .expect("Snapshot registry is available");
        let key = root_key(&self.root);
        let (_, count) = registry
            .retained
            .get_mut(&key)
            .expect("Registered snapshot");
        *count -= 1;
        if *count == 0 {
            registry.retained.remove(&key);
        }
    }
}

fn root_key(root: &Arc<Root>) -> RootKey {
    (root.positions().stamp(), Arc::as_ptr(root) as usize)
}

/// Gives readers access to durable roots independently of the sequencer.
#[derive(Clone)]
pub struct ImageReader {
    published: Arc<Allocation<Mutex<Published>>>,
    registry: Arc<Allocation<Mutex<Registry>>>,
    arena: MemoryAccounting,
}

impl ImageReader {
    pub(super) fn new(arena: &MemoryAccounting, root: Arc<Root>) -> Self {
        Self {
            published: arena.allocate(
                Mutex::new(Published {
                    root,
                    capture: false,
                    pending: Pending::default(),
                }),
                0,
            ),
            registry: arena.allocate(Mutex::new(Registry::default()), 0),
            arena: arena.clone(),
        }
    }

    fn published(&self) -> MutexGuard<'_, Published> {
        self.published.lock().expect("Durable root is available")
    }

    /// Clones the published pointer in a short critical section. All reads
    /// through the returned root are independent of publication.
    pub fn durable(&self) -> Arc<Root> {
        self.published().root.clone()
    }

    /// Registers before starting a SQLite transaction that may race publication.
    pub fn admit_snapshot(&self) -> SnapshotAdmission {
        let mut registry = self
            .registry
            .lock()
            .expect("Snapshot registry is available");
        let basis = {
            let mut published = self.published();
            published.capture = true;
            published.root.positions().stamp()
        };
        if let Some(count) = registry.admitting.get_mut(&basis) {
            *count += 1;
        } else {
            registry.admitting.insert(&self.arena, basis, 1);
        }
        SnapshotAdmission {
            reader: self.clone(),
            basis,
        }
    }

    /// Pins the current durable root for an image read.
    pub fn pin_durable(&self) -> SnapshotGuard {
        let mut registry = self
            .registry
            .lock()
            .expect("Snapshot registry is available");
        self.pin(&mut registry, self.durable())
    }

    /// Pins exact positions from the current root or snapshot history.
    /// Start with `admit_snapshot` when a SQLite transaction races publication.
    pub fn retain_for_snapshot(&self, positions: &Positions) -> Option<SnapshotGuard> {
        let mut registry = self
            .registry
            .lock()
            .expect("Snapshot registry is available");
        let (current, pending) = {
            let mut published = self.published();
            (published.root.clone(), mem::take(&mut published.pending))
        };
        if let Some((&keep, _)) = registry.admitting.first() {
            self.record_history(&mut registry, pending, keep);
        }
        let stamp = positions.stamp();
        let root = if positions == current.positions() {
            current
        } else if let Some(root) = registry
            .history
            .get(&stamp)
            .filter(|root| positions == root.positions())
        {
            root.clone()
        } else {
            let (_, (root, _)) = registry
                .retained
                .range_from(&(stamp, 0))
                .take_while(|((candidate, _), _)| *candidate == stamp)
                .find(|(_, (root, _))| positions == root.positions())?;
            root.clone()
        };
        Some(self.pin(&mut registry, root))
    }

    /// Releases a snapshot registration. Dropping its guard has the same effect.
    pub fn release_snapshot(&self, token: SnapshotGuard) {
        drop(token);
    }

    fn pin(&self, registry: &mut Registry, root: Arc<Root>) -> SnapshotGuard {
        let key = root_key(&root);
        if let Some((_, count)) = registry.retained.get_mut(&key) {
            *count += 1;
        } else {
            registry
                .retained
                .insert(&self.arena, key, (root.clone(), 1));
        }
        SnapshotGuard {
            registry: self.registry.clone(),
            root,
        }
    }

    fn record_history(&self, registry: &mut Registry, mut pending: Pending, keep: Stamp) {
        while let Some(root) = pending.pop() {
            let stamp = root.positions().stamp();
            if stamp >= keep {
                registry.history.insert(&self.arena, stamp, root);
            }
        }
    }

    pub(super) fn publish(&self, root: Arc<Root>) {
        let stamp = root.positions().stamp();
        let mut published = self.published();
        let old = mem::replace(&mut published.root, root);
        if published.capture && old.positions().stamp() != stamp {
            published.pending.push(&self.arena, old);
        } else {
            drop(published);
            drop(old);
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn t_store_10_publication_completes_while_snapshot_bookkeeping_is_paused() {
    use std::{sync::mpsc, thread, time::Duration};

    use super::{DeltaBatch, MemoryImage, PositionDelta};

    let mut image = MemoryImage::new(Positions::default());
    let reader = image.reader();
    let admission = reader.admit_snapshot();
    image
        .sequence(DeltaBatch {
            positions: PositionDelta {
                batch: 1,
                ..PositionDelta::default()
            },
            changes: Vec::new(),
        })
        .unwrap();
    thread::scope(|scope| {
        let bookkeeping = reader.registry.lock().unwrap();
        let (published, observed) = mpsc::channel();
        scope.spawn(move || {
            image.publish_durable();
            published.send(()).unwrap();
        });
        let result = observed.recv_timeout(Duration::from_secs(5));
        drop(bookkeeping);
        result.unwrap();
        assert_eq!(reader.durable().positions().batch, 1);
        assert_eq!(
            admission
                .retain_for_snapshot(&Positions::default())
                .unwrap()
                .positions()
                .batch,
            0
        );
    });
}
