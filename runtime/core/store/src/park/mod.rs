//! Owns the resources of an active space and opens them only on demand.

pub(crate) mod lock;
pub(crate) mod synced;
pub(crate) mod wal;

#[cfg(all(test, unix))]
pub(crate) mod fault;

use std::{path::PathBuf, time::SystemTime};

use commonfabric_core_ir::plan::ExecutablePlan;

use crate::{
    binding::{self, ReadConnection, Snapshot, Store, Work},
    events::{
        Admission, AdmissionConfig, EventAdmission, EventTarget, IngressId, InternalEvent,
        PrincipalId,
    },
    image::{self, MemoryImage, RelationColumnSpec},
    labels::{self, LabelStore},
    schema::RelationKey,
    sequencer::{
        BatchHandler, BatchLimits, BatchOptions, BatchReport, QueuedEvent, RowId, Sequencer,
        SequencerState, SpacePositions, image_error,
    },
};

/// Information the server directory needs to wake a space without opening it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ParkSchedule {
    /// Earliest time the host must wake the space.
    pub next_due: Option<SystemTime>,

    /// Spaces whose commits can wake a rule in this space.
    pub watched_spaces: Vec<[u8; 32]>,
}

/// The filename and limits needed to open a parked space.
#[derive(Clone, Debug)]
pub struct ParkedSpace {
    /// Path to the space's SQLite database.
    pub path: PathBuf,

    /// Expected restore generation, when the host has one.
    pub generation: Option<u64>,

    /// Ingress reservation and retry limits for the next wake.
    pub admission: AdmissionConfig,

    /// Submission bounds for the next wake.
    pub batch: BatchLimits,

    /// Limit on the space's resident image and large-value cache.
    pub memory_budget: usize,
}

impl ParkedSpace {
    /// Describes a space using the default admission and sequencing limits.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            generation: None,
            admission: AdmissionConfig::default(),
            batch: BatchLimits::default(),
            memory_budget: image::DEFAULT_MEMORY_BUDGET,
        }
    }
}

/// A pass refused by the space budget or a failed durable read.
#[derive(Debug)]
pub enum LoadError {
    BudgetExceeded {
        relation: RelationKey,
        budget: usize,
        resident: usize,
    },
    Store(binding::Error),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BudgetExceeded { .. } => image::Error::BUDGET_EXCEEDED.fmt(f),
            Self::Store(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {}

/// A wake can fail in either the durable binding or the label dictionary.
#[derive(Debug)]
pub enum WakeError {
    Store(binding::Error),
    Labels(labels::Error),
}

impl From<binding::Error> for WakeError {
    fn from(error: binding::Error) -> Self {
        Self::Store(error)
    }
}

impl From<labels::Error> for WakeError {
    fn from(error: labels::Error) -> Self {
        Self::Labels(error)
    }
}

impl std::fmt::Display for WakeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Store(error) => error.fmt(f),
            Self::Labels(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for WakeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match self {
            Self::Store(error) => error,
            Self::Labels(error) => error,
        })
    }
}

/// A space's sole lifecycle owner. The parked state keeps only its descriptor.
pub struct SpaceLifecycle<'journal> {
    descriptor: ParkedSpace,
    open: Option<Box<OpenSpace<'journal>>>,
}

impl<'journal> SpaceLifecycle<'journal> {
    /// Registers a parked space without opening its file.
    pub fn new(descriptor: ParkedSpace) -> Self {
        Self {
            descriptor,
            open: None,
        }
    }

    /// Reports whether the space is available to serve requests.
    pub fn is_parked(&self) -> bool {
        self.open.is_none()
    }

    /// Returns a live space, waking it on the first request. The host supplies
    /// the current restore-journal bound and a callback that durably records a
    /// new bound. A cold wake defers the epoch until the first mutation or
    /// subsequent mutable lease, so a host can serve a read without a sync.
    pub fn open_space(
        &mut self,
        journal_bound: IngressId,
        journal: impl FnMut(IngressId) -> binding::Result<()> + Send + 'journal,
    ) -> Result<&mut OpenSpace<'journal>, WakeError> {
        self.wake(journal_bound, journal, Lease::Read(ReadConnection::Lease))
    }

    /// Claims the durable writer epoch before returning, even on a cold wake.
    pub fn open_writer(
        &mut self,
        journal_bound: IngressId,
        journal: impl FnMut(IngressId) -> binding::Result<()> + Send + 'journal,
    ) -> Result<&mut OpenSpace<'journal>, WakeError> {
        self.wake(journal_bound, journal, Lease::Writer)
    }

    /// Opens a read lease with an independent connection and page cache per
    /// request, under the same lock and restore checks as a writer.
    /// The first mutable lease backfills the WAL and claims the writer epoch.
    pub fn open_for_read(
        &mut self,
        journal_bound: IngressId,
        journal: impl FnMut(IngressId) -> binding::Result<()> + Send + 'journal,
    ) -> Result<&OpenSpace<'journal>, WakeError> {
        Ok(self.wake(
            journal_bound,
            journal,
            Lease::Read(ReadConnection::Independent),
        )?)
    }

    fn wake(
        &mut self,
        journal_bound: IngressId,
        journal: impl FnMut(IngressId) -> binding::Result<()> + Send + 'journal,
        lease: Lease,
    ) -> Result<&mut OpenSpace<'journal>, WakeError> {
        if let Some(open) = &mut self.open {
            match lease {
                Lease::Read(ReadConnection::Independent) => {
                    if let Head::Reading { read, .. } = &mut open.head {
                        *read = ReadConnection::Independent;
                    }
                }
                Lease::Read(ReadConnection::Lease) | Lease::Writer => open.ensure_writer()?,
            }
        } else {
            let path = &self.descriptor.path;
            let generation = self.descriptor.generation;
            let (store, head) = match lease {
                Lease::Writer => {
                    let mut store = Store::open_locked(path, generation, true)?;
                    let writer = start_writer(&mut store, self.descriptor.batch)?;
                    (store, Head::Writing(writer))
                }
                Lease::Read(read) => {
                    let (store, head) = Store::open_lease(path, generation, read)?;
                    (store, Head::Reading { head, read })
                }
            };
            let image = image_at_head(head.durable(), self.descriptor.memory_budget)?;
            let admission =
                EventAdmission::open(store, self.descriptor.admission, journal_bound, journal)?;
            admission.store().finish_wake_accounting()?;
            #[cfg(all(test, unix))]
            fault::wake("admission")?;
            self.open = Some(Box::new(OpenSpace {
                admission,
                limits: self.descriptor.batch,
                head,
                labels: None,
                image,
            }));
        }
        Ok(self.open.as_deref_mut().expect("open space"))
    }

    /// Parks an idle space. After checkpointing, the host persists its next
    /// due time and watched spaces in the server directory. An error leaves
    /// the live space available for retry.
    pub fn park(
        &mut self,
        schedule: &ParkSchedule,
        record_schedule: impl FnOnce(&ParkSchedule) -> binding::Result<()>,
    ) -> binding::Result<()> {
        if let Some(open) = &mut self.open {
            open.image.accounting().close_blob_reader();
            open.admission.store_mut().park_lease()?;
            record_schedule(schedule)?;
            #[cfg(all(test, unix))]
            fault::crash("after park directory write");
            self.open = None;
            #[cfg(all(test, unix))]
            fault::crash("after park close");
        }
        Ok(())
    }
}

enum Lease {
    Read(ReadConnection),
    Writer,
}

fn start_writer(store: &mut Store, limits: BatchLimits) -> binding::Result<SequencerState> {
    #[cfg(all(test, unix))]
    fault::wake("sequencer")?;
    store.backfill_wal()?;
    SequencerState::open(store, limits)
}

enum Head {
    Reading {
        head: SpacePositions,
        read: ReadConnection,
    },
    Writing(SequencerState),
}

impl Head {
    fn durable(&self) -> &SpacePositions {
        match self {
            Self::Reading { head, .. } => head,
            Self::Writing(state) => state.durable(),
        }
    }
}

/// A lease on a space's live components. Request snapshots and image roots
/// are scoped to the lease so all connections and caches can close on park.
pub struct OpenSpace<'journal> {
    // The writer lock lives in admission's store and outlasts the caches.
    image: MemoryImage,
    labels: Option<LabelStore>,
    head: Head,
    limits: BatchLimits,
    admission: EventAdmission<'journal>,
}

impl OpenSpace<'_> {
    /// Finish promotion under the original lock before issuing a write.
    fn ensure_writer(&mut self) -> binding::Result<()> {
        if let Head::Reading { head, .. } = &self.head {
            self.image.accounting().close_blob_reader();
            let writer = start_writer(self.admission.store_mut(), self.limits)?;
            self.admission.store().finish_wake_accounting()?;
            if writer.durable() != head {
                return Err(binding::Error::Format("Space moved during the read lease"));
            }
            self.head = Head::Writing(writer);
        }
        Ok(())
    }

    /// Returns positions visible to requests and acknowledgments.
    pub fn durable(&self) -> &SpacePositions {
        self.head.durable()
    }

    /// Takes observed work, including WAL validation and checkpoint work on wake.
    pub fn take_work(&self) -> Work {
        self.admission.store().take_work()
    }

    /// Returns bytes charged to the active memory image.
    pub fn image_bytes(&self) -> usize {
        self.image.total_bytes()
    }

    /// Reads through a request-scoped SQLite snapshot.
    pub fn read<T>(
        &self,
        query: impl FnOnce(&Snapshot<'_>) -> binding::Result<T>,
    ) -> binding::Result<(T, Work)> {
        self.admission
            .store()
            .read_request(self.connection(), query)
    }

    fn connection(&self) -> ReadConnection {
        match self.head {
            Head::Reading { read, .. } => read,
            Head::Writing(_) => ReadConnection::Independent,
        }
    }

    /// Loads label metadata on first use and keeps it until the space parks.
    pub fn labels(&mut self) -> labels::Result<&LabelStore> {
        if self.labels.is_none() {
            self.labels = Some(LabelStore::load_for_writer(self.admission.store())?);
        }
        Ok(self.labels.as_ref().expect("loaded label dictionary"))
    }

    /// Installs a plan through the store that holds this space's writer lock.
    pub fn install_plan(&mut self, plan: &ExecutablePlan) -> binding::Result<()> {
        self.ensure_writer()?;
        self.admission.store_mut().install_plan(plan)?;
        self.image = image_at_head(self.head.durable(), self.image.accounting().budget_bytes())?;
        Ok(())
    }

    /// Installs the executables and source of one save under the writer epoch.
    pub fn install_plans_with_source(
        &mut self,
        plans: &[binding::SourcePlan<'_>],
        record: &binding::SourceBundleRecord,
        files: Option<&binding::SourceFiles>,
    ) -> binding::Result<()> {
        self.ensure_writer()?;
        self.admission
            .store_mut()
            .install_plans_with_source(plans, record, files)?;
        self.image = image_at_head(self.head.durable(), self.image.accounting().budget_bytes())?;
        Ok(())
    }

    /// Admits an action or returns the outcome of a committed retry.
    pub fn admit(
        &mut self,
        principal: PrincipalId,
        target: EventTarget,
        retry_key: Option<Vec<u8>>,
        client_created_at_ms: i64,
        now_ms: i64,
    ) -> binding::Result<Admission> {
        self.ensure_writer()?;
        self.admission
            .admit(principal, target, retry_key, client_created_at_ms, now_ms)
    }

    /// Reserves a fresh ingress identifier for an internal event.
    pub fn reserve_internal(
        &mut self,
        principal: PrincipalId,
        target: EventTarget,
    ) -> binding::Result<InternalEvent> {
        self.ensure_writer()?;
        self.admission.reserve_internal(principal, target)
    }

    /// Sequences a batch and makes its image and outcomes visible after sync.
    pub fn submit(
        &mut self,
        events: Vec<QueuedEvent>,
        handler: &mut (impl BatchHandler + ?Sized),
        options: BatchOptions<'_>,
    ) -> binding::Result<BatchReport> {
        self.ensure_writer()?;
        let Head::Writing(sequencer) = &mut self.head else {
            return Err(binding::Error::Format("Submission needs a writer lease"));
        };
        self.admission.commit_queued(events, |store, events| {
            Sequencer::resume(store, sequencer).submit_with_image(
                events,
                handler,
                options,
                &mut self.image,
            )
        })
    }

    /// Loads a relation for a pass. Indexed reads use `read` independently.
    pub fn load_relation(
        &mut self,
        key: RelationKey,
        columns: &RelationColumnSpec,
    ) -> Result<(), LoadError> {
        if self.image.sequenced().relation(key).is_some() {
            return Ok(());
        }
        let connection = self.connection();
        let image = &mut self.image;
        self.admission
            .store()
            .read_request(connection, |snapshot| {
                image.load_relation(snapshot, key, columns)
            })
            .map_err(|error| match error {
                binding::Error::Format("budget") => LoadError::BudgetExceeded {
                    relation: key,
                    budget: image.accounting().budget_bytes(),
                    resident: image.total_bytes(),
                },
                other => LoadError::Store(other),
            })?;
        Ok(())
    }

    /// Retires idle relations before the host considers parking this space.
    pub fn drop_unused_relations(
        &mut self,
        now: u64,
        grace: u64,
    ) -> image::Result<Vec<RelationKey>> {
        self.image.drop_unused_relations(now, grace)
    }

    /// Returns a row from a materialized relation, when present.
    pub fn image_row(&self, key: RelationKey, id: &RowId) -> Option<image::Row> {
        let image = self.image.sequenced().relation(key)?;
        image.row(image.slot(id)?)
    }
}

fn image_at_head(head: &SpacePositions, budget: usize) -> binding::Result<MemoryImage> {
    MemoryImage::with_budget(
        image::Positions {
            generation: head.generation,
            batch: head.batch,
            space_position: head.space_position,
            partitions: head
                .partition_positions
                .iter()
                .map(|(&key, &value)| (key, value))
                .collect(),
        },
        budget,
    )
    .map_err(image_error)
}

impl OpenSpace<'_> {
    /// Borrows the loaded relation only for the lifetime of this lease.
    pub fn loaded_relation(&self, key: RelationKey) -> Option<&image::RelationImage> {
        self.image.sequenced().relation(key)
    }

    /// Allows the host to measure the arena after the lease has ended.
    pub fn image_accounting(&self) -> image::MemoryAccounting {
        self.image.accounting().meter()
    }
}

impl SpaceLifecycle<'_> {
    /// Releases host view state only after the durable space parks successfully.
    pub fn park_with_views(
        &mut self,
        schedule: &ParkSchedule,
        record: impl FnOnce(&ParkSchedule) -> binding::Result<()>,
        release: impl FnOnce(),
    ) -> binding::Result<()> {
        self.park(schedule, record)?;
        release();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn epoch(space: &OpenSpace<'_>) -> u64 {
        space
            .read(|snapshot| crate::log::meta(snapshot.db(), "writer_epoch"))
            .unwrap()
            .0
    }

    #[test]
    fn managed_writers_append_while_a_parked_reader_pins_the_previous_epoch() {
        for promote in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("pinned");
            let mut life = SpaceLifecycle::new(ParkedSpace::new(&path));
            let before = epoch(life.open_writer(0, |_| Ok(())).unwrap());
            let pinned = binding::ParkedRead::open(&path).unwrap();
            drop(life);

            let mut life = SpaceLifecycle::new(ParkedSpace::new(&path));
            if promote {
                assert_eq!(epoch(life.open_for_read(0, |_| Ok(())).unwrap()), before);
            }
            let writer = life.open_writer(0, |_| Ok(())).unwrap();
            assert_eq!(epoch(writer), before + 1);
            assert_eq!(
                crate::log::meta(pinned.snapshot().db(), "writer_epoch").unwrap(),
                before
            );
            drop(pinned);
            life.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
            assert!(life.is_parked());
        }
    }

    #[test]
    fn read_leases_keep_the_durable_epoch_until_the_first_writer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("read-lease");
        let mut life = SpaceLifecycle::new(ParkedSpace::new(&path));
        let initial = life.open_space(0, |_| Ok(())).unwrap();
        let head = initial.durable().clone();
        let before = epoch(initial);
        life.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
        for _ in 0..2 {
            let read = life.open_for_read(0, |_| Ok(())).unwrap();
            assert_eq!(read.durable(), &head);
            assert_eq!(epoch(read), before);
            let work = read.take_work();
            assert_eq!(
                (work.transactions, work.bytes_written, work.syncs),
                (0, 0, 0)
            );
            assert!(matches!(
                Store::open(&path),
                Err(binding::Error::SpaceLocked)
            ));
        }
        #[cfg(unix)]
        {
            fault::fail_wake("sequencer");
            assert!(life.open_space(0, |_| Ok(())).is_err());
            let read = life.open_for_read(0, |_| Ok(())).unwrap();
            assert_eq!(epoch(read), before);
        }
        for _ in 0..2 {
            let write = life.open_space(0, |_| Ok(())).unwrap();
            assert_eq!(write.durable(), &head);
            assert_eq!(epoch(write), before + 1);
        }
        life.park(&ParkSchedule::default(), |_| Ok(())).unwrap();
        let read = life.open_for_read(0, |_| Ok(())).unwrap();
        assert_eq!(epoch(read), before + 1);
    }
}
