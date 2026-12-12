//! Owns the resources of an active space and opens them only on demand.

pub(crate) mod lock;
pub(crate) mod wal;

#[cfg(all(test, unix))]
pub(crate) mod fault;

use std::{path::PathBuf, time::SystemTime};

use commonfabric_core_ir::plan::ExecutablePlan;

use crate::{
    binding::{self, Snapshot, Store, Work},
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
}

impl ParkedSpace {
    /// Describes a space using the default admission and sequencing limits.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            generation: None,
            admission: AdmissionConfig::default(),
            batch: BatchLimits::default(),
        }
    }
}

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
    /// new bound. The callback is owned by the open space.
    pub fn open_space(
        &mut self,
        journal_bound: IngressId,
        journal: impl FnMut(IngressId) -> binding::Result<()> + Send + 'journal,
    ) -> Result<&mut OpenSpace<'journal>, WakeError> {
        if self.open.is_none() {
            let mut store =
                Store::open_locked(&self.descriptor.path, self.descriptor.generation, true)?;
            #[cfg(all(test, unix))]
            fault::wake("sequencer")?;
            store.restart_wal_for_wake()?;
            let sequencer = SequencerState::open(&mut store, self.descriptor.batch)?;
            let image = image_at_head(sequencer.durable());
            let admission =
                EventAdmission::open(store, self.descriptor.admission, journal_bound, journal)?;
            admission.store().finish_wake_accounting()?;
            #[cfg(all(test, unix))]
            fault::wake("admission")?;
            self.open = Some(Box::new(OpenSpace {
                admission,
                sequencer,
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
        if let Some(open) = &self.open {
            open.admission.store().checkpoint_for_park()?;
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

/// A lease on a space's live components. Request snapshots and image roots
/// are scoped to the lease so all connections and caches can close on park.
pub struct OpenSpace<'journal> {
    // The writer lock lives in admission's store and outlasts the caches.
    image: MemoryImage,
    labels: Option<LabelStore>,
    sequencer: SequencerState,
    admission: EventAdmission<'journal>,
}

impl OpenSpace<'_> {
    /// Returns positions visible to requests and acknowledgments.
    pub fn durable(&self) -> &SpacePositions {
        self.sequencer.durable()
    }

    /// Takes observed work, including WAL validation and checkpoint work on wake.
    pub fn take_work(&self) -> Work {
        self.admission.store().take_work()
    }

    /// Returns bytes charged to the active memory image.
    pub fn image_bytes(&self) -> usize {
        self.image.total_bytes()
    }

    /// Reads through a request-scoped SQLite connection and snapshot.
    pub fn read<T>(
        &self,
        query: impl FnOnce(&Snapshot<'_>) -> binding::Result<T>,
    ) -> binding::Result<(T, Work)> {
        let mut reader = self.admission.store().reader()?;
        let value = reader.read(query)?;
        Ok((value, reader.take_work()))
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
        self.admission.store_mut().install_plan(plan)?;
        self.image = image_at_head(self.sequencer.durable());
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
        self.admission
            .admit(principal, target, retry_key, client_created_at_ms, now_ms)
    }

    /// Reserves a fresh ingress identifier for an internal event.
    pub fn reserve_internal(
        &mut self,
        principal: PrincipalId,
        target: EventTarget,
    ) -> binding::Result<InternalEvent> {
        self.admission.reserve_internal(principal, target)
    }

    /// Sequences a batch and makes its image and outcomes visible after sync.
    pub fn submit(
        &mut self,
        events: Vec<QueuedEvent>,
        handler: &mut (impl BatchHandler + ?Sized),
        options: BatchOptions<'_>,
    ) -> binding::Result<BatchReport> {
        self.admission.commit_queued(events, |store, events| {
            Sequencer::resume(store, &mut self.sequencer).submit_with_image(
                events,
                handler,
                options,
                &mut self.image,
            )
        })
    }

    /// Materializes a relation on explicit request at the current head.
    pub fn load_relation(
        &mut self,
        key: RelationKey,
        columns: &RelationColumnSpec,
    ) -> binding::Result<()> {
        if self.image.sequenced().relation(key).is_none() {
            let arena = self.image.accounting();
            let (loaded, _) =
                self.read(|snapshot| arena.load_relation_from_snapshot(snapshot, key, columns))?;
            self.image
                .install_loaded_relation(loaded, &[])
                .map_err(image_error)?;
        }
        Ok(())
    }

    /// Returns a row from a materialized relation, when present.
    pub fn image_row(&self, key: RelationKey, id: &RowId) -> Option<image::Row> {
        let image = self.image.sequenced().relation(key)?;
        image.row(image.slot(id)?)
    }
}

fn image_at_head(head: &SpacePositions) -> MemoryImage {
    MemoryImage::new(image::Positions {
        generation: head.generation,
        batch: head.batch,
        space_position: head.space_position,
        partitions: head
            .partition_positions
            .iter()
            .map(|(&key, &value)| (key, value))
            .collect(),
    })
}

impl OpenSpace<'_> {
    /// Borrows the loaded relation only for the lifetime of this lease.
    pub fn loaded_relation(&self, key: RelationKey) -> Option<&image::RelationImage> {
        self.image.sequenced().relation(key)
    }

    /// Allows the host to measure the arena after the lease has ended.
    pub fn image_accounting(&self) -> image::MemoryAccounting {
        self.image.accounting()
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
