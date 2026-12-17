//! XSPACE-60 read-only cold waves. The engine supplies bound index ranges,
//! dictionary translation and clearance at the consumer's pinned cut.

use super::{
    SpaceId,
    config::BackgroundCatchup,
    wave::{MAX_DERIVATION_HOPS, parallel},
};
use crate::HostResult;
use commonfabric_core_store::{
    binding::{self, ParkedRead, Row, Snapshot, Window, Work, Writer},
    log::history_floor,
    schema::{Index, RelationKey, Value},
    sequencer::ChangeWindow,
    watermarks::{Authority, ExportKey, Watermark},
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

pub type Export = (SpaceId, ExportKey);
pub type Rows = BTreeMap<[u8; 32], Option<Row>>;

#[derive(Default)]
pub struct TransientExportDelta {
    pub full: bool,
    pub rows: Rows,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Invalidation {
    pub reset_labels: bool,
    pub full: bool,
    pub changes_after: Option<u64>,
    pub expiry_from: Option<u64>,
    pub auth_changed: bool,
    pub transient: bool,
    pub floor_miss: bool,
}

impl Invalidation {
    pub fn between(
        old: Option<&Watermark>,
        new: &Watermark,
        floor: u64,
        now: u64,
        bucket: Option<u64>,
        delta: Option<&TransientExportDelta>,
    ) -> Self {
        let Some(old) =
            old.filter(|w| w.source_gen == new.source_gen && w.source_space == new.source_space)
        else {
            return Self {
                reset_labels: true,
                full: true,
                auth_changed: true,
                transient: delta.is_some(),
                ..Self::default()
            };
        };
        let durable =
            old.source_space_pos != new.source_space_pos || old.export_rev != new.export_rev;
        let expiry = old.next_clock_ms.filter(|&t| t <= now);
        let floor_miss = durable && old.source_batch < floor;
        let full = floor_miss
            || delta.is_some_and(|d| d.full)
            || (expiry.is_some() && bucket.is_some_and(|t| t <= now));
        Self {
            reset_labels: false,
            full,
            changes_after: (durable && !full).then_some(old.source_space_pos),
            expiry_from: expiry.filter(|_| !full),
            auth_changed: old.authority_deps != new.authority_deps,
            transient: delta.is_some(),
            floor_miss,
        }
    }
}

pub struct BoundRange {
    pub relation: RelationKey,
    pub index: Index,
    pub visibility: u32,
    pub prefix: Vec<Option<Value>>,
    pub lower: Vec<Option<Value>>,
    pub upper: Vec<Option<Value>>,
}

pub struct Input {
    pub source: Export,
    pub ranges: Vec<BoundRange>,
    pub bucket_ms: Option<u64>,
}

pub struct Refresh {
    pub input: Export,
    pub invalidation: Invalidation,
    pub rows: Rows,
    pub watermark: Watermark,
}

impl Refresh {
    fn seek(
        &mut self,
        s: &Snapshot<'_>,
        ranges: &[BoundRange],
        derived: &BTreeMap<[u8; 32], bool>,
        delta: Option<&TransientExportDelta>,
        now: u64,
        turns: Option<&Turns>,
    ) -> HostResult<()> {
        let plan = self.invalidation;
        for range in ranges {
            let relation = range.relation;
            if plan.full {
                let mut cursor = None;
                loop {
                    let page = s.ordered_page(
                        relation,
                        Window {
                            index: range.index,
                            class: range.visibility,
                            prefix: &range.prefix,
                            limit: CHUNK as u32,
                            reverse: false,
                        },
                        cursor.as_ref(),
                    )?;
                    let done = page.len() < CHUNK;
                    for (_, next, row) in page {
                        cursor = Some(next);
                        self.rows.insert(row.id, Some(row));
                    }
                    checkpoint(turns)?;
                    if done {
                        break;
                    }
                }
            } else if let Some(after) = plan.changes_after {
                let mut cursor = None;
                let mut latest = BTreeMap::new();
                loop {
                    let changes = s.change_page(
                        relation,
                        ChangeWindow {
                            index: range.index,
                            partition: 0,
                            visibility: range.visibility,
                            lower: &range.lower,
                            upper: &range.upper,
                            after,
                        },
                        &range.prefix,
                        &mut cursor,
                    )?;
                    for change in changes {
                        let stamp = latest.entry(change.id).or_insert((0, false));
                        *stamp = (*stamp).max((change.position, change.present));
                    }
                    checkpoint(turns)?;
                    if cursor.is_none() {
                        break;
                    }
                }
                for (i, (id, (_, present))) in latest.into_iter().enumerate() {
                    if i % CHUNK == 0 {
                        checkpoint(turns)?;
                    }
                    if present {
                        self.rows.insert(id, s.get(relation, &id)?);
                    } else {
                        self.rows.entry(id).or_insert(None);
                    }
                }
            }
        }
        for (i, (&id, &present)) in derived.iter().enumerate() {
            if i % CHUNK == 0 {
                checkpoint(turns)?;
            }
            let mut value = None;
            if present {
                for range in ranges {
                    value = s.get(range.relation, &id)?;
                    if value.is_some() {
                        break;
                    }
                }
            }
            self.rows.insert(id, value);
        }
        if let Some(d) = delta {
            if d.full {
                self.rows.clear();
            }
            self.rows.extend(d.rows.clone());
        }
        if let Some(start) = plan.expiry_from {
            for range in ranges {
                for id in s.expired_between(range.relation, start, now)? {
                    self.rows.entry(id).or_insert(None);
                }
            }
        }
        for (i, row) in self.rows.values_mut().enumerate() {
            if i % CHUNK == 0 {
                checkpoint(turns)?;
            }
            if let Some(current) = row {
                let mut visible = false;
                for r in ranges {
                    if s.in_change_window(
                        r.relation,
                        current,
                        &r.prefix,
                        ChangeWindow {
                            index: r.index,
                            visibility: r.visibility,
                            partition: 0,
                            lower: &r.lower,
                            upper: &r.upper,
                            after: 0,
                        },
                    )? {
                        visible = true;
                        break;
                    }
                }
                if !visible {
                    *row = None;
                }
            }
            if row
                .as_ref()
                .and_then(|r| r.expiry)
                .is_some_and(|t| t.millis() <= now)
            {
                *row = None;
            }
        }
        if plan.full {
            self.rows.retain(|_, r| r.is_some());
        }
        Ok(())
    }
}

pub struct Node {
    pub id: SpaceId,
    pub path: PathBuf,
    pub inputs: Vec<Input>,
}

/// The engine resolves authority positions including any changes staged by
/// earlier ranks. Reevaluation covers carried labels even for an empty delta.
pub trait ColdEngine {
    fn authority(&self, input: Export) -> HostResult<Vec<Authority>>;
    fn next_clock(&self, input: Export) -> HostResult<Option<u64>>;
    fn reset_translations(&mut self, source: SpaceId);
    fn reevaluate(
        &mut self,
        consumer: SpaceId,
        baseline: &Snapshot<'_>,
        inputs: &[Refresh],
    ) -> HostResult<BTreeMap<ExportKey, TransientExportDelta>>;
    /// A skip read that withheld contributors queues a durable event in
    /// the engine. Only its owner needs to leave read mode.
    fn owes_skip_audit(&self, _consumer: SpaceId) -> bool {
        false
    }
    fn commit_skip_audit(
        &mut self,
        _consumer: SpaceId,
        _writer: &mut commonfabric_core_store::sequencer::Sequencer<'_>,
    ) -> HostResult<()> {
        Err("Missing durable skip audit handler".into())
    }
    /// Apply the supplied rows idempotently. Background refreshes arrive
    /// one input at a time, with full and reset flags on the first page.
    fn persist(
        &self,
        consumer: SpaceId,
        writer: &Writer<'_>,
        inputs: &[Refresh],
    ) -> binding::Result<()>;
}

#[derive(Default)]
pub struct ExportMetrics {
    pub hot: usize,
    pub parked: usize,
    pub revisions: u64,
    pub wakes: u64,
    pub span: u64,
    pub misses: u64,
    pub hub_time: Duration,
}

impl ExportMetrics {
    pub fn changes_per_second(&self, interval: Duration) -> f64 {
        if interval.is_zero() {
            0.0
        } else {
            self.revisions as f64 / interval.as_secs_f64()
        }
    }
}

#[derive(Default)]
pub struct ColdCatchup {
    pub metrics: BTreeMap<Export, ExportMetrics>,
    pub depths: [u64; MAX_DERIVATION_HOPS],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Demand {
    Once,
    Sustained,
}

const CHUNK: usize = 16;
type CatchupWork = BTreeMap<SpaceId, Work>;

/// One permit advances the worker to its next page or transaction boundary.
/// The worker owns the pinned snapshots and cursors. A slow SQLite operation
/// can finish outside the scheduling turn, but cannot start another unit.
pub struct CatchupStep<'scope> {
    _worker: thread::ScopedJoinHandle<'scope, ()>,
    permit: mpsc::Sender<Instant>,
    result: mpsc::Receiver<HostResult<Option<CatchupWork>>>,
    running: bool,
}

impl CatchupStep<'_> {
    /// A timeout can leave one unit in flight until the next resume.
    pub fn running(&self) -> bool {
        self.running
    }

    pub fn resume(
        &mut self,
        deadline: Instant,
        idle: impl Fn() -> bool,
    ) -> HostResult<Option<CatchupWork>> {
        let deadline = deadline.min(Instant::now() + IDLE_BUDGET);
        if !idle() || Instant::now() >= deadline {
            return Ok(None);
        }
        if !self.running {
            self.permit.send(deadline)?;
            self.running = true;
        }
        match self
            .result
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            Ok(result) => {
                self.running = false;
                result
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("Catch-up worker stopped".into()),
        }
    }
}

struct Turns {
    permits: mpsc::Receiver<Instant>,
    results: mpsc::Sender<HostResult<Option<CatchupWork>>>,
}

impl Turns {
    fn wait(&self) -> HostResult<()> {
        while self.permits.recv()? <= Instant::now() {
            self.results.send(Ok(None))?;
        }
        Ok(())
    }
}

fn checkpoint(turns: Option<&Turns>) -> HostResult<()> {
    if let Some(t) = turns {
        t.results.send(Ok(None))?;
        t.wait()?;
    }
    Ok(())
}

impl ColdCatchup {
    pub fn measure_consumers(
        &mut self,
        export: Export,
        catalog: &super::catalog::Catalog,
        graph: &super::wave::WaveCoordinator,
    ) -> HostResult<()> {
        let m = self.metrics.entry(export).or_default();
        m.parked = catalog.parked_consumers(export.0, export.1)?;
        m.hot = graph.hot_consumers(export.0, export.1);
        Ok(())
    }

    /// Supply just the upstream closure, in topological order. The result
    /// accounts for all binding work, including the parallel opens.
    pub fn run(
        &mut self,
        nodes: &[Node],
        demand: Demand,
        now: u64,
        engine: &mut impl ColdEngine,
    ) -> HostResult<BTreeMap<SpaceId, Work>> {
        self.execute(nodes, demand, now, engine, None)
    }

    /// Start on an idle worker. Dropping the continuation stops the worker at
    /// its next boundary and releases all request-local state.
    pub fn background<'scope>(
        &'scope mut self,
        scope: &'scope thread::Scope<'scope, '_>,
        nodes: &'scope [Node],
        now: u64,
        engine: &'scope mut (impl ColdEngine + Send),
    ) -> HostResult<CatchupStep<'scope>> {
        let (permit, permits) = mpsc::channel();
        let (results, result) = mpsc::channel();
        let turns = Turns { permits, results };
        let worker = thread::Builder::new().spawn_scoped(scope, move || {
            if turns.wait().is_ok() {
                let work = self.execute(nodes, Demand::Sustained, now, engine, Some(&turns));
                let _ = turns.results.send(work.map(Some));
            }
        })?;
        Ok(CatchupStep {
            _worker: worker,
            permit,
            result,
            running: false,
        })
    }

    fn execute(
        &mut self,
        nodes: &[Node],
        demand: Demand,
        now: u64,
        engine: &mut impl ColdEngine,
        turns: Option<&Turns>,
    ) -> HostResult<CatchupWork> {
        let mut depth = BTreeMap::new();
        for n in nodes {
            let mut rank = 0;
            for i in &n.inputs {
                rank = rank.max(
                    1 + depth
                        .get(&i.source.0)
                        .ok_or("Missing or cyclic cold input")?,
                );
            }
            if rank > MAX_DERIVATION_HOPS || depth.insert(n.id, rank).is_some() {
                return Err("Invalid cold chain".into());
            }
        }
        if let Some(&d) = depth.values().max().filter(|&&d| d > 0) {
            self.depths[d - 1] += 1;
        }
        let mut reads: BTreeMap<_, _> = if turns.is_some() {
            let mut reads = BTreeMap::new();
            for n in nodes {
                reads.insert(n.id, ParkedRead::open(&n.path)?);
                checkpoint(turns)?;
            }
            reads
        } else {
            parallel(nodes, |n| Ok((n.id, ParkedRead::open(&n.path)?)))?
                .into_iter()
                .collect()
        };
        let mut transient = BTreeMap::new();
        let mut work = BTreeMap::new();
        let mut pending = nodes.iter().peekable();
        while let Some(&node) = pending.peek() {
            let mut updates = vec![];
            let start = Instant::now();
            for input in &node.inputs {
                checkpoint(turns)?;
                let (source, key) = input.source;
                let read = &reads[&source];
                let snapshot = read.snapshot();
                let head = read.head();
                let old = reads[&node.id].snapshot().watermark(source, key)?;
                let mark = Watermark {
                    source_space: source,
                    source_gen: head.generation,
                    source_batch: head.batch,
                    source_space_pos: head.space_position,
                    export_rev: snapshot.export_rev(key)?,
                    next_clock_ms: engine.next_clock(input.source)?,
                    authority_deps: engine.authority(input.source)?,
                };
                let delta = transient.get(&input.source);
                let mut plan = Invalidation::between(
                    old.as_ref(),
                    &mark,
                    history_floor(&snapshot)?,
                    now,
                    input.bucket_ms,
                    delta,
                );
                let mut derived = BTreeMap::new();
                if plan.changes_after.is_some()
                    && let Some(old) = &old
                    && old.export_rev != mark.export_rev
                {
                    if let Some(changes) = snapshot.derived_changes(key, old.export_rev)? {
                        derived = changes;
                    } else {
                        plan.full = true;
                        plan.changes_after = None;
                        plan.expiry_from = None;
                    }
                }
                let metrics = self.metrics.entry(input.source).or_default();
                metrics.wakes += 1;
                metrics.misses += u64::from(plan.floor_miss);
                if plan == Invalidation::default() {
                    continue;
                }
                if let Some(p) = plan.changes_after {
                    metrics.span += head.space_position.saturating_sub(p);
                }
                if plan.reset_labels {
                    engine.reset_translations(source);
                }
                let mut update = Refresh {
                    input: input.source,
                    invalidation: plan,
                    rows: Rows::new(),
                    watermark: mark,
                };
                checkpoint(turns)?;
                update.seek(&snapshot, &input.ranges, &derived, delta, now, turns)?;
                updates.push(update);
            }
            if updates.is_empty() {
                pending.next();
                continue;
            }
            checkpoint(turns)?;
            let outputs = engine.reevaluate(node.id, &reads[&node.id].snapshot(), &updates)?;
            match demand {
                Demand::Once => {
                    for (key, d) in outputs {
                        transient.insert((node.id, key), d);
                    }
                }
                Demand::Sustained => {
                    checkpoint(turns)?;
                    let read = reads.remove(&node.id).unwrap();
                    let total = work.entry(node.id).or_default();
                    if let Some(turns) = turns {
                        let (next, complete) =
                            persist_background(node, engine, read, updates, outputs, turns, total)?;
                        reads.insert(node.id, next);
                        if !complete {
                            // A live turn changed the hub. Reevaluate from its
                            // current watermark before writing another page.
                            continue;
                        }
                    } else {
                        *total += read.take_work();
                        *total += read.catch_up(|writer| {
                            engine.persist(node.id, writer, &updates)?;
                            writer.trim_export_changes()?;
                            for u in &updates {
                                writer.absorb(u.input.1, &u.watermark)?;
                            }
                            for (&key, delta) in &outputs {
                                publish(writer, key, delta)?;
                            }
                            Ok(())
                        })?;
                        reads.insert(node.id, ParkedRead::open(&node.path)?);
                    }
                }
            }
            pending.next();
            for (export, m) in &mut self.metrics {
                if export.0 == node.id && m.hot + m.parked > 1 {
                    m.hub_time += start.elapsed();
                }
            }
        }
        for (id, read) in reads {
            checkpoint(turns)?;
            let total = work.entry(id).or_default();
            *total += read.take_work();
            if engine.owes_skip_audit(id) {
                use commonfabric_core_store::sequencer::Sequencer;
                let (mut store, mut state) = read.promote(Default::default())?;
                let mut writer = Sequencer::resume(&mut store, &mut state);
                let batch = writer.durable().batch;
                engine.commit_skip_audit(id, &mut writer)?;
                if writer.durable().batch == batch {
                    return Err("Skip audit did not commit".into());
                }
                *total += store.take_work();
            }
        }
        Ok(work)
    }
}

fn publish(
    writer: &Writer<'_>,
    key: ExportKey,
    delta: &TransientExportDelta,
) -> binding::Result<()> {
    let changes = (!delta.full).then(|| {
        delta
            .rows
            .iter()
            .map(|(&id, row)| (id, row.is_some()))
            .collect::<Vec<_>>()
    });
    writer.advance_derived_export(key, changes.as_deref())?;
    Ok(())
}

/// Each permit covers one bounded transaction. Until every row is durable,
/// the old watermarks keep interrupted work eligible for replay.
fn persist_background(
    node: &Node,
    engine: &impl ColdEngine,
    read: ParkedRead,
    mut updates: Vec<Refresh>,
    mut outputs: BTreeMap<ExportKey, TransientExportDelta>,
    turns: &Turns,
    total: &mut Work,
) -> HostResult<(ParkedRead, bool)> {
    let head = read.head().clone();
    let (file, mut epoch) = read.writer_version()?;
    *total += read.take_work();
    drop(read);
    let mut input = 0;
    let mut absorbed = 0;
    loop {
        let page = updates.get_mut(input).map(|update| {
            let part = Refresh {
                input: update.input,
                invalidation: update.invalidation,
                watermark: update.watermark.clone(),
                rows: std::iter::from_fn(|| update.rows.pop_first())
                    .take(CHUNK)
                    .collect(),
            };
            if update.rows.is_empty() {
                input += 1;
            } else {
                update.invalidation.full = false;
                update.invalidation.reset_labels = false;
            }
            part
        });

        // Publish one export per transaction after all interface rows are
        // durable. The last page can also cover a bounded set of watermarks.
        let export = if input == updates.len() {
            outputs.pop_first()
        } else {
            None
        };
        let end = if input == updates.len() && outputs.is_empty() {
            (absorbed + CHUNK).min(updates.len())
        } else {
            absorbed
        };
        let done = end == updates.len();
        // Reopen only after the permit so a paused worker holds neither
        // the hub writer nor a WAL read mark across a live turn.
        checkpoint(Some(turns))?;
        let read = ParkedRead::open(&node.path)?;
        if read.head() != &head || read.writer_version()? != (file, epoch) {
            return Ok((read, false));
        }
        *total += read.take_work();
        *total += read.catch_up(|writer| {
            if let Some(part) = &page {
                engine.persist(node.id, writer, std::slice::from_ref(part))?;
            }
            if let Some((key, delta)) = &export {
                if delta.full || delta.rows.len() > CHUNK {
                    // A missing revision forces a full downstream refresh
                    // without serializing a large change list under the lock.
                    writer.advance_export(*key)?;
                } else {
                    publish(writer, *key, delta)?;
                }
            }
            for u in &updates[absorbed..end] {
                writer.absorb(u.input.1, &u.watermark)?;
            }
            if done {
                writer.trim_export_changes()?;
            }
            Ok(())
        })?;
        absorbed = end;
        epoch += 1;
        if done {
            checkpoint(Some(turns))?;
            return Ok((ParkedRead::open(&node.path)?, true));
        }
    }
}

pub const IDLE_BUDGET: Duration = Duration::from_millis(1);

pub struct IdleSweep {
    pub mode: BackgroundCatchup,
    pub min_wakes: u64,
    pub min_lag: u64,
    queue: VecDeque<SpaceId>,
    queued: BTreeSet<SpaceId>,
    paused: BTreeSet<SpaceId>,
    rerun: BTreeSet<SpaceId>,
}

impl IdleSweep {
    pub fn configured(min_wakes: u64, min_lag: u64) -> HostResult<Self> {
        Ok(Self::new(
            BackgroundCatchup::from_env()?,
            min_wakes,
            min_lag,
        ))
    }

    pub fn new(mode: BackgroundCatchup, min_wakes: u64, min_lag: u64) -> Self {
        Self {
            mode,
            min_wakes,
            min_lag,
            queue: VecDeque::new(),
            queued: BTreeSet::new(),
            paused: BTreeSet::new(),
            rerun: BTreeSet::new(),
        }
    }

    pub fn advanced(&mut self, hub: SpaceId, metrics: &mut ExportMetrics, lag: u64) {
        metrics.revisions += 1;
        if self.mode == BackgroundCatchup::Budgeted
            && metrics.hot == 0
            && metrics.parked > 1
            && metrics.wakes >= self.min_wakes
            && lag >= self.min_lag
        {
            if self.queued.insert(hub) {
                self.queue.push_back(hub);
            } else if self.paused.contains(&hub) {
                self.rerun.insert(hub);
            }
        }
    }

    /// Poll the saved continuation once per unit, checking live demand between polls.
    /// An incomplete hub goes to the back of the idle queue.
    pub fn turn(
        &mut self,
        idle: impl Fn() -> bool,
        mut step: impl FnMut(SpaceId, Instant) -> HostResult<bool>,
    ) -> HostResult<()> {
        let deadline = Instant::now() + IDLE_BUDGET;
        while idle() && Instant::now() < deadline {
            let Some(&hub) = self.queue.front() else {
                break;
            };
            let done = step(hub, deadline)?;
            self.queue.pop_front();
            if done {
                self.paused.remove(&hub);
                if !self.rerun.remove(&hub) {
                    self.queued.remove(&hub);
                    continue;
                }
            } else {
                self.paused.insert(hub);
            }
            self.queue.push_back(hub);
        }
        Ok(())
    }
}
