//! Registers exact roots for SQLite transactions and publishes durable heads.

use std::{
    ops::Deref,
    sync::{Arc, Mutex},
};

use arc_swap::{ArcSwap, Guard};

use super::{
    Positions, Root, Stamp,
    storage::{Allocation, Map, MemoryAccounting},
};

type RootKey = (Stamp, usize);

#[derive(Default)]
struct Registry {
    admitting: Map<Stamp, usize>,
    history: Map<Stamp, Arc<Root>>,
    retained: Map<RootKey, (Arc<Root>, usize)>,
}

/// The durable head and the history captured during snapshot admission.
struct Published {
    root: Arc<Root>,
    capture: bool,
    pending: Pending,
}

#[derive(Clone, Default)]
struct Pending(Option<Arc<Allocation<PendingRoot>>>);

struct PendingRoot {
    root: Arc<Root>,
    next: Pending,
}

impl Pending {
    fn prepend(&self, arena: &MemoryAccounting, root: Arc<Root>) -> Self {
        Self(Some(arena.allocate(
            PendingRoot {
                root,
                next: self.clone(),
            },
            0,
        )))
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        // Release an unshared suffix without recursing through the history.
        let mut next = self.0.take();
        while let Some(mut entry) = next.and_then(Arc::into_inner) {
            next = entry.next.0.take();
        }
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
        let published = self.reader.take_pending(keep.is_some(), || {});
        if let Some(keep) = keep {
            self.reader
                .record_history(&mut registry, &published.pending, keep);
            while registry
                .history
                .first()
                .is_some_and(|(&stamp, _)| stamp < keep)
            {
                registry.history.pop_first();
            }
        } else {
            registry.history = Map::default();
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
    published: Arc<Allocation<ArcSwap<Allocation<Published>>>>,
    registry: Arc<Allocation<Mutex<Registry>>>,
    arena: MemoryAccounting,
}

impl ImageReader {
    pub(super) fn new(arena: &MemoryAccounting, root: Arc<Root>) -> Self {
        Self {
            published: arena.allocate(
                ArcSwap::new(arena.allocate(
                    Published {
                        root,
                        capture: false,
                        pending: Pending::default(),
                    },
                    0,
                )),
                0,
            ),
            registry: arena.allocate(Mutex::new(Registry::default()), 0),
            arena: arena.clone(),
        }
    }

    /// Clones the published root without entering the snapshot registry.
    pub fn durable(&self) -> Arc<Root> {
        self.published.load().root.clone()
    }

    /// Registers before starting a SQLite transaction that may race publication.
    pub fn admit_snapshot(&self) -> SnapshotAdmission {
        let mut registry = self
            .registry
            .lock()
            .expect("Snapshot registry is available");
        let basis = if registry.admitting.first().is_none() {
            // Enable capture and observe the basis at the same atomic handoff.
            self.take_pending(true, || {}).root.positions().stamp()
        } else {
            self.durable().positions().stamp()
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
        self.retain(positions, || {})
    }

    fn retain(&self, positions: &Positions, on_handoff: impl FnMut()) -> Option<SnapshotGuard> {
        let mut registry = self
            .registry
            .lock()
            .expect("Snapshot registry is available");
        let keep = registry.admitting.first().map(|(&stamp, _)| stamp);
        let published = self.take_pending(keep.is_some(), on_handoff);
        if let Some(keep) = keep {
            self.record_history(&mut registry, &published.pending, keep);
        }
        let stamp = positions.stamp();
        let root = if positions == published.root.positions() {
            published.root.clone()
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

    /// Detaches the pending roots and observes the matching durable head.
    fn take_pending(
        &self,
        capture: bool,
        mut on_handoff: impl FnMut(),
    ) -> Arc<Allocation<Published>> {
        let mut published = self.published.load();
        loop {
            on_handoff();
            if published.capture == capture && published.pending.0.is_none() {
                return Guard::into_inner(published);
            }
            let updated = self.arena.allocate(
                Published {
                    root: published.root.clone(),
                    capture,
                    pending: Pending::default(),
                },
                0,
            );
            let observed = self.published.compare_and_swap(&*published, updated);
            if Arc::ptr_eq(&published, &observed) {
                return Guard::into_inner(published);
            }
            published = observed;
        }
    }

    fn record_history(&self, registry: &mut Registry, mut pending: &Pending, keep: Stamp) {
        while let Some(entry) = &pending.0 {
            let stamp = entry.root.positions().stamp();
            if stamp < keep {
                break;
            }
            registry
                .history
                .insert(&self.arena, stamp, entry.root.clone());
            pending = &entry.next;
        }
    }

    pub(super) fn publish(&self, root: Arc<Root>) {
        let stamp = root.positions().stamp();
        self.published.rcu(|published| {
            let pending = if published.capture && published.root.positions().stamp() != stamp {
                published
                    .pending
                    .prepend(&self.arena, published.root.clone())
            } else {
                published.pending.clone()
            };
            self.arena.allocate(
                Published {
                    root: root.clone(),
                    capture: published.capture,
                    pending,
                },
                0,
            )
        });
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn t_store_10_publication_completes_while_snapshot_handoff_is_paused() {
    use std::{sync::mpsc, thread, time::Duration};

    use super::{DeltaBatch, MemoryImage, PositionDelta};

    let mut image = MemoryImage::new(Positions::default());
    let reader = image.reader();
    let admission = reader.admit_snapshot();
    let batch = |batch| DeltaBatch {
        positions: PositionDelta {
            batch,
            ..PositionDelta::default()
        },
        changes: Vec::new(),
    };
    image.sequence(batch(1)).unwrap();
    image.publish_durable();
    let positions = reader.durable().positions().clone();
    image.sequence(batch(2)).unwrap();
    thread::scope(|scope| {
        let (paused, entered) = mpsc::channel();
        let (resume, released) = mpsc::channel();
        let (published, observed) = mpsc::channel();
        let snapshot_reader = &reader;
        let retention = scope.spawn(move || {
            let mut released = Some(released);
            snapshot_reader
                .retain(&positions, || {
                    if let Some(released) = released.take() {
                        paused.send(()).unwrap();
                        released.recv().unwrap();
                    }
                })
                .unwrap()
        });
        entered.recv().unwrap();
        scope.spawn(move || {
            image.publish_durable();
            published.send(()).unwrap();
        });
        let result = observed.recv_timeout(Duration::from_secs(5));
        resume.send(()).unwrap();
        result.unwrap();
        let retained = retention.join().unwrap();
        assert_eq!(reader.durable().positions().batch, 2);
        drop(admission);
        assert_eq!(retained.positions().batch, 1);
        let retained_positions = retained.positions().clone();
        drop(retained);
        assert!(reader.retain_for_snapshot(&retained_positions).is_none());
    });
}
