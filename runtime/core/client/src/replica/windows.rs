//! Native windows share a claim until the final subscriber or stored
//! screen closes. Only the writer publishes the set of claims to SQLite.

use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Windows {
    counts: BTreeMap<Id, usize>,
    dirty: bool,
    queued: bool,
}

impl Windows {
    fn changed(&mut self, writer: &SyncSender<Work>) {
        self.dirty = true;
        // A full queue already wakes the writer. Never wait for it in
        // subscription setup or Drop, or discard a delivery for this hint.
        if !self.queued {
            self.queued = writer.try_send(Work::Windows).is_ok();
        }
    }

    pub(super) fn publish(shared: &Mutex<Self>, db: &Mutex<Database>, wake: bool) -> Result<()> {
        {
            let mut state = shared.lock().unwrap();
            if wake {
                state.queued = false;
            }
            if !state.dirty {
                return Ok(());
            }
        }
        // A concurrent offline load registers its window in the read
        // transaction. Snapshot the counts after acquiring the database
        // to avoid overwriting that claim with an older list.
        let mut db = db.lock().map_err(|_| "Replica unavailable")?;
        let ids = {
            let mut state = shared.lock().unwrap();
            state.dirty = false;
            state.counts.keys().copied().collect::<Vec<_>>()
        };
        db.set_live_outputs(&ids)
    }
}

pub(crate) struct LiveOutput {
    windows: Arc<Mutex<Windows>>,
    writer: SyncSender<Work>,
    id: Id,
}

impl LiveOutput {
    pub(super) fn new(replica: &Replica, id: Id) -> Self {
        Self::acquire(replica, id, false)
    }

    // load_mounted already registered this window under the database lock.
    pub(super) fn mounted(replica: &Replica, id: Id) -> Self {
        Self::acquire(replica, id, true)
    }

    fn acquire(replica: &Replica, id: Id, registered: bool) -> Self {
        let mut state = replica.windows.lock().unwrap();
        let count = state.counts.entry(id).or_default();
        *count += 1;
        if *count == 1 && !registered {
            state.changed(&replica.writer);
        }
        Self {
            windows: replica.windows.clone(),
            writer: replica.writer.clone(),
            id,
        }
    }
}

impl Drop for LiveOutput {
    fn drop(&mut self) {
        let mut state = self.windows.lock().unwrap();
        let count = state.counts.get_mut(&self.id).unwrap();
        *count -= 1;
        if *count == 0 {
            state.counts.remove(&self.id);
            state.changed(&self.writer);
        }
    }
}
