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

    /// An empty directory beside the record marks an open space. The
    /// schedule can change independently while this mark remains durable.
    fn marker(&self) -> PathBuf {
        self.file().with_extension("directory.open")
    }

    fn marked(&self) -> HostResult<bool> {
        match self.marker().symlink_metadata() {
            Ok(metadata) if metadata.is_dir() => Ok(true),
            Ok(_) => Err("Invalid space wake mark".into()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    fn parent(&self) -> &Path {
        self.path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
    }

    /// Returns the parent whose sync can cover a group of parked stores.
    pub(crate) fn wake_directory(&self) -> Option<&Path> {
        (!self.open_mark && self.generation.is_some() && self.pending.is_none())
            .then(|| self.parent())
    }

    /// Installs an open mark. The caller must sync the directory before
    /// opening any store in the group.
    pub(crate) fn mark_open(&mut self) -> HostResult<()> {
        let file = self.file();
        if fs::read(&file)? != serde_json::to_vec(self)? {
            self.open_mark = true;
            return self.save();
        }
        // A retry can encounter its own mark after a failed sync or wake.
        match fs::create_dir(self.marker()) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && self.marked()? => {}
            Err(error) => return Err(error.into()),
        }
        self.open_mark = true;
        Ok(())
    }

    pub fn save(&self) -> HostResult<()> {
        let file = self.file();
        let bytes = serde_json::to_vec(self)?;
        if !self.open_mark && self.marked()? {
            // Keep the mark through the durable publication of any changes.
            if fs::read(&file)? != bytes {
                create::replace(&file, &bytes)?;
            }
            fs::remove_dir(self.marker())?;
            File::open(self.parent())?.sync_all()?;
            return Ok(());
        }
        create::replace(&file, &bytes)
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
                    let mut record: Record = serde_json::from_slice(&bytes)?;
                    if record.space_id != id
                        || record.path != configured.path
                        || (!record.open_mark && record.pending.is_some())
                    {
                        return Err("Invalid space directory record".into());
                    }
                    record.open_mark |= record.marked()?;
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

pub(crate) mod application;
pub use crate::exec_core::columns::{
    default as column_default, encode as encode_column, fits_personal, flag_key, flags,
    place as place_column, share as share_column,
};
#[doc(hidden)]
#[cfg(feature = "measure")]
pub use application::COMPOSITIONS;
pub use application::{Child, attach, label_absent, wish_columns};
mod calls;
pub mod catalog;
pub mod catchup;
mod clock;
#[path = "../config.rs"]
pub mod config;
mod create;
pub(crate) mod files;
#[path = "../follow/mod.rs"]
pub(crate) mod follow;
mod layout;
#[path = "../files/access.rs"]
mod plan_files;
pub mod wave;
pub use catalog::Follow;
pub use layout::sharded_path;
mod engine;
pub(crate) use engine::EngineWorlds;
mod fence;
mod gesture;
mod left;
pub(crate) mod outside;
mod receipts;
pub mod remote;
mod requests;
mod review;
pub mod system;
pub use gesture::{Surface, SurfaceKind};
mod routing;
mod views;
mod waking;
mod work;

/// Optional observation points for isolated end-to-end work measurements.
#[doc(hidden)]
#[cfg(feature = "measure")]
pub mod measurement {
    pub enum Observation {
        Rows(usize),
        /// The rows that one evaluation of a rule took from its list.
        RuleRows(usize),
        /// A publication of one or several commits to the pages of an instance.
        Published,
        DisclosureChanged,
        PlanVerification,
        Message(u8),
        Arena(
            super::SpaceId,
            commonfabric_core_store::image::MemoryAccounting,
        ),
        Wake(super::SpaceId),
        Refresh(super::SpaceId),
        /// A page computed by the queue for this principal after a change.
        QueuedProjection([u8; 32]),
        Checkpoint(usize),
        JournalAppend(bool),
        JournalMaintenance(bool),
        JournalFrames(u64),
        IngressReplenished,
    }
    pub static INGRESS_BLOCK: std::sync::OnceLock<std::num::NonZeroU64> =
        std::sync::OnceLock::new();
    pub static OBSERVER: std::sync::OnceLock<fn(Observation)> = std::sync::OnceLock::new();

    pub(crate) fn record(event: Observation) {
        if let Some(f) = OBSERVER.get() {
            f(event)
        }
    }
}

pub(crate) mod restore;
mod revocations;
pub use create::{CompositionPolicy, CreationPolicy, Directory};
pub(crate) use create::{Shared, Turn, retry_ms, rewind_files};
pub(crate) use left::Left;
pub(crate) use routing::{
    Admission, DeliveryQueue, Peer, SessionEnded, next_place, retryable_wake,
};
pub(crate) use source::Compilations;
mod admin;
mod branch;
mod source;

/// A test that evaluates a deeply nested query itself needs the stack of a
/// directory worker.
#[cfg(test)]
fn on_directory_stack(test: impl AsyncFnOnce() -> HostResult<()> + Send) {
    const STACK: usize = crate::launch::EVALUATION_STACK_BYTES;
    let mut runtime = tokio::runtime::Builder::new_current_thread();
    let runtime = runtime.enable_all().thread_stack_size(STACK).build();
    std::thread::scope(|scope| {
        let thread = std::thread::Builder::new().stack_size(STACK);
        let run = || runtime.unwrap().block_on(test()).unwrap();
        let run = thread.spawn_scoped(scope, run).unwrap();
        run.join().unwrap();
    });
}
