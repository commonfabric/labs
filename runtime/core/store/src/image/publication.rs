//! Publishes a committed root without retaining SQLite transaction history.

use std::sync::{Arc, Mutex};

use super::{Allocation, MemoryAccounting, Root};

/// Shares the last committed root independently of a staged batch.
#[derive(Clone)]
pub struct ImageReader(Arc<Allocation<Mutex<Arc<Root>>>>);

impl ImageReader {
    pub(super) fn new(arena: &MemoryAccounting, root: Arc<Root>) -> Self {
        Self(arena.allocate(Mutex::new(root), 0))
    }

    /// Pins the current committed root.
    pub fn durable(&self) -> Arc<Root> {
        self.0.lock().expect("Image root").clone()
    }

    pub(super) fn publish(&self, root: Arc<Root>) {
        *self.0.lock().expect("Image root") = root;
    }
}
