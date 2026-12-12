//! Crosses the store boundary for wake, admission and one durable batch.

use std::{
    fs::{self, File},
    io::{self, Write},
    num::NonZeroU64,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_store::{
    binding,
    events::{Admission, EventTarget, PrincipalId},
    log::{EventOutcome, RefusalReason},
    park::{OpenSpace, ParkedSpace, SpaceLifecycle},
    sequencer::{BatchLimits, BatchOptions, EventOverlay, OverlayView, QueuedEvent},
};

use crate::{
    HostResult,
    directory::SpaceId,
    queue::{EventInput, Limits},
};

/// A trusted adapter supplies immutable durable read state and runs the
/// verified handler within the assigned fuel. Effects stay in the overlay.
pub trait Core: Send + Sync + 'static {
    type Root: Send + Sync + 'static;

    /// Supplies the wall clock sampled when an event enters the FIFO.
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    /// Materializes the read root at the current durable position.
    fn root(&self, id: SpaceId, space: &OpenSpace<'_>) -> HostResult<Self::Root>;

    /// Resolves the next rule event and its following deadline.
    fn scheduled(
        &self,
        id: SpaceId,
        at: SystemTime,
        root: &Self::Root,
    ) -> HostResult<(Event, Option<SystemTime>)>;

    /// Evaluates one event against the accepted prefix of its batch.
    fn run(
        &self,
        id: SpaceId,
        event: &QueuedEvent,
        view: &mut OverlayView<'_>,
        fuel: u64,
    ) -> binding::Result<EventOverlay>;
}

/// Prepared, unkeyed input from a trusted producer. Admission allocates
/// ingress from the space's journal in FIFO order.
pub struct Event {
    input: QueuedEvent,
    target: EventTarget,
    pub(super) fuel: NonZeroU64,
}

impl Event {
    /// Constructs an event with a fresh replay seed.
    pub fn new(
        principal: PrincipalId,
        target: EventTarget,
        input: EventInput,
        evidence: Option<Vec<u8>>,
    ) -> HostResult<Self> {
        let mut random_seed = [0; 32];
        getrandom::fill(&mut random_seed)?;
        Ok(Self {
            target,
            fuel: input.fuel,
            input: QueuedEvent {
                ingress: 0,
                principal: principal.0,
                target: target.encode(),
                retry_key: None,
                plan_hash: input.plan_hash,
                arguments: input.arguments,
                evidence,
                admitted_at_ms: 0,
                random_seed,
            },
        })
    }

    pub(super) fn stamp(&mut self, time: SystemTime) -> HostResult<()> {
        self.input.admitted_at_ms = i64::try_from(
            time.duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
        )?
        .saturating_mul(1000);
        Ok(())
    }

    pub(super) fn bytes(&self) -> usize {
        self.input.byte_len()
    }
}

/// A sequencer outcome available only after the store has synced.
#[derive(Debug)]
pub struct Receipt {
    pub batch: u64,
    pub ingress: u64,
    pub outcome: EventOutcome,
    pub completed: Instant,
}

pub struct Live {
    pub lifecycle: SpaceLifecycle<'static>,
    journal: PathBuf,
    pub(super) clock: i64,
}

impl Live {
    pub fn new(path: PathBuf, limits: &Limits, generation: Option<u64>) -> Self {
        let mut journal = path.as_os_str().to_owned();
        journal.push(".ingress");
        let mut descriptor = ParkedSpace::new(path);
        descriptor.generation = generation;
        descriptor.batch = BatchLimits {
            max_events: limits.max_batch_events,
            max_bytes: limits.max_batch_bytes.min(limits.max_sequencer_bytes),
        };
        Self {
            lifecycle: SpaceLifecycle::new(descriptor),
            journal: journal.into(),
            clock: 0,
        }
    }

    /// Uses the same durable ingress sidecar as the single-space worker.
    pub fn wake(&mut self) -> HostResult<&OpenSpace<'static>> {
        let bound = if self.lifecycle.is_parked() {
            match fs::read(&self.journal) {
                Ok(bytes) => {
                    u64::from_le_bytes(bytes.try_into().map_err(|_| "Invalid ingress journal")?)
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => 0,
                Err(error) => return Err(error.into()),
            }
        } else {
            0
        };
        let journal = self.journal.clone();
        let space = self.lifecycle.open_for_read(bound, move |high| {
            let parent = journal
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or_else(|| std::path::Path::new("."));
            let mut file = tempfile::NamedTempFile::new_in(parent)?;
            file.write_all(&high.to_le_bytes())?;
            file.as_file().sync_all()?;
            file.persist(&journal).map_err(|error| error.error)?;
            File::open(parent)?.sync_all()?;
            Ok(())
        })?;
        let head = space.durable();
        if head.batch > 0 {
            self.clock = space
                .read(|s| commonfabric_core_store::log::read_batch(s, head.generation, head.batch))?
                .0
                .ok_or("Missing durable head")?
                .header
                .coarse_time_ms;
        }
        Ok(space)
    }
}

/// Keeps handler panics inside the provisional overlay. The sequencer logs
/// the fault in the same durable transaction as the other event outcomes.
pub(super) fn commit<C: Core>(
    core: &C,
    id: SpaceId,
    space: &mut OpenSpace<'_>,
    events: Vec<Event>,
    clock: &mut i64,
) -> HostResult<Vec<Receipt>> {
    let mut queued = Vec::with_capacity(events.len());
    let mut budgets = Vec::with_capacity(events.len());

    for event in events {
        let mut input = event.input;
        *clock = (*clock).max(input.admitted_at_ms);
        let now = *clock;
        let Admission::New(entry) =
            space.admit(PrincipalId(input.principal), event.target, None, now, now)?
        else {
            return Err("Expected fresh unkeyed admission".into());
        };
        input.ingress = entry.ingress();
        input.admitted_at_ms = now;
        queued.push(input);
        budgets.push(event.fuel.get());
    }
    let mut budgets = budgets.into_iter();
    let mut handler = |event: &QueuedEvent, view: &mut OverlayView<'_>| {
        let fuel = budgets.next().expect("one budget per event");
        catch_unwind(AssertUnwindSafe(|| core.run(id, event, view, fuel))).unwrap_or_else(|_| {
            Ok(EventOverlay::new(EventOutcome::Refused(
                RefusalReason::Fault("Handler panicked".into()),
            )))
        })
    };
    let report = space.submit(
        queued,
        &mut handler,
        BatchOptions {
            coarse_time_ms: *clock,
            ..Default::default()
        },
    )?;
    let completed = Instant::now();
    Ok(report
        .outcomes
        .into_iter()
        .map(|(ingress, outcome)| Receipt {
            batch: report.durable.batch,
            ingress,
            outcome,
            completed,
        })
        .collect())
}
