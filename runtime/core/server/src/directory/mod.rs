//! Keeps the host's wake index independent of open SQLite stores.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use commonfabric_core_store::park::ParkSchedule;

use crate::HostResult;

/// The identity used in the store's cross-space watch list.
pub type SpaceId = [u8; 32];

/// Metadata retained across park and wake.
struct Entry {
    id: SpaceId,
    path: Box<Path>,
    schedule: ParkSchedule,
    open: bool,
}

/// The in-process directory. Both arrays are sorted so a timer visits only
/// the due suffix and a lookup needs no per-space allocation.
#[derive(Default)]
pub struct SpaceDirectory {
    entries: Vec<Entry>,
    deadlines: Vec<(SystemTime, SpaceId)>,
}

impl SpaceDirectory {
    /// Preallocates exactly the operator's registration count.
    pub(crate) fn with_capacity(count: usize) -> Self {
        Self {
            entries: Vec::with_capacity(count),
            deadlines: Vec::new(),
        }
    }

    /// Registers a space without opening its file.
    pub fn register(
        &mut self,
        id: SpaceId,
        path: PathBuf,
        mut schedule: ParkSchedule,
    ) -> HostResult<()> {
        let Err(index) = self.index(id) else {
            return Err("Duplicate space identifier".into());
        };
        compact(&mut schedule);
        if let Some(time) = schedule.next_due {
            self.insert_deadline(time, id);
        }
        self.entries.insert(
            index,
            Entry {
                id,
                path: path.into_boxed_path(),
                schedule,
                open: false,
            },
        );
        Ok(())
    }

    /// Returns the database path for a known space.
    pub fn path(&self, id: SpaceId) -> Option<&Path> {
        Some(&self.entries[self.index(id).ok()?].path)
    }

    /// Returns the parked or live space's rule triggers.
    pub fn schedule(&self, id: SpaceId) -> Option<&ParkSchedule> {
        Some(&self.entries[self.index(id).ok()?].schedule)
    }

    /// Returns whether a wake has published a durable root.
    pub fn is_open(&self, id: SpaceId) -> bool {
        self.index(id).is_ok_and(|i| self.entries[i].open)
    }

    /// Returns registered spaces in deadline order, including ties.
    pub fn due(&self, now: SystemTime) -> impl Iterator<Item = SpaceId> + '_ {
        self.deadlines
            .iter()
            .rev()
            .take_while(move |(at, _)| *at <= now)
            .map(|&(_, id)| id)
    }

    /// Replaces a deadline, including cancellation.
    pub fn reschedule(&mut self, id: SpaceId, next: Option<SystemTime>) -> HostResult<()> {
        let i = self.index(id).map_err(|_| "Unknown space")?;
        if let Some(old) = self.entries[i].schedule.next_due {
            let index = self
                .deadlines
                .binary_search_by(|entry| (old, id).cmp(entry))
                .expect("indexed deadline");
            self.deadlines.remove(index);
        }
        self.entries[i].schedule.next_due = next;
        if let Some(time) = next {
            self.insert_deadline(time, id);
        }
        Ok(())
    }

    /// Counts the directory object and all owned allocation capacities,
    /// excluding allocator overhead and temporary request storage.
    pub fn allocated_bytes(&self) -> usize {
        size_of::<Self>()
            + self.entries.capacity() * size_of::<Entry>()
            + self.deadlines.capacity() * size_of::<(SystemTime, SpaceId)>()
            + self
                .entries
                .iter()
                .map(|entry| {
                    entry.path.as_os_str().len()
                        + entry.schedule.watched_spaces.capacity() * size_of::<SpaceId>()
                })
                .sum::<usize>()
    }

    pub(crate) fn replace_schedule(
        &mut self,
        id: SpaceId,
        mut schedule: ParkSchedule,
    ) -> HostResult<()> {
        compact(&mut schedule);
        self.reschedule(id, schedule.next_due)?;
        let i = self.index(id).expect("registered space");
        self.entries[i].schedule = schedule;
        Ok(())
    }

    pub(crate) fn mark_open(&mut self, id: SpaceId, open: bool) {
        let index = self.index(id).expect("registered space");
        self.entries[index].open = open;
    }

    pub(crate) fn first_deadline(&self) -> Option<(SystemTime, SpaceId)> {
        self.deadlines.last().copied()
    }

    fn index(&self, id: SpaceId) -> Result<usize, usize> {
        self.entries.binary_search_by_key(&id, |e| e.id)
    }

    fn insert_deadline(&mut self, time: SystemTime, id: SpaceId) {
        let key = (time, id);
        let i = self.deadlines.partition_point(|entry| *entry > key);
        self.deadlines.insert(i, key);
    }
}

fn compact(schedule: &mut ParkSchedule) {
    schedule.watched_spaces.sort_unstable();
    schedule.watched_spaces.dedup();
    schedule.watched_spaces.shrink_to_fit();
}
