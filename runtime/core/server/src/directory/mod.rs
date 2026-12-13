//! Keeps the host's wake index independent of open SQLite stores.

#![cfg(not(target_arch = "wasm32"))]

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use commonfabric_core_store::park::ParkSchedule;

use crate::HostResult;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};

/// A pending activation publishes its successor only if the store committed
/// the indicated batch. A crash before that commit leaves the old timer due.
#[derive(Clone, Serialize, Deserialize)]
pub struct Record {
    pub space_id: SpaceId,
    pub path: PathBuf,
    pub generation: Option<u64>,
    pub open_mark: bool,
    pub next_due: Option<SystemTime>,
    watched_spaces: Vec<SpaceId>,
    pub pending: Option<(u64, Option<SystemTime>)>,
}

impl Record {
    pub fn check_generation(&mut self, generation: u64) -> HostResult<()> {
        if self.generation.is_some_and(|g| g != generation) {
            return Err("Space restore generation mismatch".into());
        }
        self.generation = Some(generation);
        Ok(())
    }

    fn file(&self) -> PathBuf {
        let mut name = self.path.as_os_str().to_owned();
        name.push(".directory");
        name.into()
    }

    pub fn save(&self) -> HostResult<()> {
        let path = self.file();
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut temp, self)?;
        temp.as_file().sync_all()?;
        temp.persist(&path).map_err(|e| e.error)?;
        File::open(parent)?.sync_all()?;
        Ok(())
    }
}

/// The identity used in the store's cross-space watch list.
pub type SpaceId = [u8; 32];

/// Metadata retained across park and wake.
#[derive(Clone)]
struct Entry {
    generation: Option<u64>,
    pending: Option<(u64, Option<SystemTime>)>,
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
                generation: None,
                pending: None,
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
                .binary_search_by(|entry| (old, id).cmp(entry));
            if let Ok(index) = index {
                self.deadlines.remove(index);
            }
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

    pub(crate) fn record(&self, id: SpaceId) -> Record {
        let e = &self.entries[self.index(id).expect("registered space")];
        Record {
            space_id: id,
            path: e.path.to_path_buf(),
            generation: e.generation,
            next_due: e.schedule.next_due,
            open_mark: e.open,
            watched_spaces: e.schedule.watched_spaces.clone(),
            pending: e.pending,
        }
    }

    pub(crate) fn restore(&mut self) -> HostResult<Vec<SpaceId>> {
        let mut recovery = Vec::new();
        for index in 0..self.entries.len() {
            let id = self.entries[index].id;
            let configured = self.record(id);
            match fs::read(configured.file()) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => configured.save()?,
                Err(e) => return Err(e.into()),
                Ok(bytes) => {
                    let record: Record = serde_json::from_slice(&bytes)?;
                    if record.space_id != id
                        || record.path != configured.path
                        || (!record.open_mark && record.pending.is_some())
                    {
                        return Err("Invalid space directory record".into());
                    }
                    if record.open_mark {
                        recovery.push(id);
                    }
                    self.publish(record);
                }
            }
        }
        Ok(recovery)
    }

    pub(crate) fn opened_flag(&mut self, id: SpaceId, open: bool) {
        let i = self.index(id).unwrap();
        self.entries[i].open = open;
    }

    pub(crate) fn opened(&mut self, record: &Record) {
        let i = self.index(record.space_id).unwrap();
        self.entries[i].open = true;
        self.entries[i].generation = record.generation;
    }

    pub(crate) fn publish(&mut self, record: Record) {
        let id = record.space_id;
        self.reschedule(id, record.next_due)
            .expect("registered space");
        let i = self.index(id).unwrap();
        let entry = &mut self.entries[i];
        entry.open = record.open_mark;
        entry.generation = record.generation;
        entry.pending = record.pending;
        entry.schedule.watched_spaces = record.watched_spaces;
    }

    pub(crate) fn replace_schedule(
        &mut self,
        id: SpaceId,
        mut schedule: ParkSchedule,
    ) -> HostResult<()> {
        self.index(id).map_err(|_| "Unknown space")?;
        compact(&mut schedule);
        let mut record = self.record(id);
        record.next_due = schedule.next_due;
        record.watched_spaces = schedule.watched_spaces;
        record.save()?;
        self.publish(record);
        Ok(())
    }

    /// Removes the timer while its activation is in flight. The durable
    /// deadline remains armed until the activation has committed.
    pub(crate) fn dispatch(&mut self) {
        self.deadlines.pop();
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

mod application;
mod create;
mod receipts;
mod review;
mod routing;
mod views;

pub use create::{CreationPolicy, Directory};
pub(crate) use routing::{DeliveryQueue, Peer};
mod admin;
mod branch;
mod source;
