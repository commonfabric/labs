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
    log::{history_floor, read_batch},
    schema::{Index, RelationKey, Value},
    sequencer::{ChangeWindow, index_change_floor},
    watermarks::{Authority, ExportKey, Watermark},
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

mod mounted;
pub(super) use mounted::Mounted;

pub(super) fn projection_busy(error: &(dyn std::error::Error + 'static)) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .is_some_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
}

#[derive(Default)]
struct Execution<'a> {
    turns: Option<&'a Turns>,
    live: Option<(SpaceId, &'a mut binding::Store)>,
    reservation: Option<mounted::Reservation>,
}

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

#[derive(Clone)]
pub struct BoundRange {
    pub relation: RelationKey,
    pub index: Index,
    pub visibility: u32,
    pub prefix: Vec<Option<Value>>,
    pub lower: Vec<Option<Value>>,
    pub upper: Vec<Option<Value>>,
}

#[derive(Clone)]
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

/// First and last indexed change for each identity in the pinned snapshot.
type ChangeSpans = BTreeMap<[u8; 32], (u64, u64)>;

impl Refresh {
    fn seek(
        &mut self,
        s: &Snapshot<'_>,
        ranges: &[&BoundRange],
        derived: &BTreeMap<[u8; 32], bool>,
        delta: Option<&TransientExportDelta>,
        now: u64,
        turns: Option<&Turns>,
    ) -> HostResult<ChangeSpans> {
        let mut spans = ChangeSpans::new();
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
                        if turns.is_some() {
                            let p = change.position;
                            let span = spans.entry(change.id).or_insert((p, p));
                            span.0 = span.0.min(p);
                            span.1 = span.1.max(p);
                        }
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
        Ok(spans)
    }

    /// Splits off complete source cuts. Only the final value of a row is
    /// available, so a cut must include every change to each row it touches.
    fn split_prefixes(
        &mut self,
        snapshot: &Snapshot<'_>,
        old: &Watermark,
        spans: ChangeSpans,
        turns: &Turns,
    ) -> HostResult<Vec<Refresh>> {
        let mut prefixes = Vec::new();
        // Revisions, clock invalidations and authority changes are known
        // only at the head. Publish them with the complete projection.
        if spans.len() < 2
            || self.invalidation.auth_changed
            || self.invalidation.expiry_from.is_some()
            || self.watermark.export_rev != old.export_rev
            || self.watermark.next_clock_ms != old.next_clock_ms
        {
            return Ok(prefixes);
        }

        let mut ordered = BTreeMap::new();
        for (i, (id, (first, last))) in spans.into_iter().enumerate() {
            if i % CHUNK == 0 {
                checkpoint(Some(turns))?;
            }
            ordered.insert((first, id), last);
        }
        let mut through = old.source_space_pos;
        let mut batch = old.source_batch;
        let mut rows = Rows::new();
        for (i, ((first, id), last)) in ordered.into_iter().enumerate() {
            if i % CHUNK == 0 {
                checkpoint(Some(turns))?;
            }
            if first > through && !rows.is_empty() {
                batch = source_batch(
                    snapshot,
                    old.source_gen,
                    batch,
                    self.watermark.source_batch,
                    through,
                    turns,
                )?;
                prefixes.push(Refresh {
                    input: self.input,
                    invalidation: self.invalidation,
                    rows: std::mem::take(&mut rows),
                    watermark: Watermark {
                        source_batch: batch,
                        source_space_pos: through,
                        ..old.clone()
                    },
                });
                self.invalidation.changes_after = Some(through);
            }
            through = through.max(last);
            rows.insert(
                id,
                self.rows.remove(&id).ok_or("Missing indexed row change")?,
            );
        }
        self.rows = rows;
        Ok(prefixes)
    }
}

/// Finds the first retained batch at a space position. User-partition
/// batches can leave the space position unchanged for an arbitrary span.
fn source_batch(
    snapshot: &Snapshot<'_>,
    generation: u64,
    after: u64,
    mut end: u64,
    position: u64,
    turns: &Turns,
) -> HostResult<u64> {
    let mut start = after + 1;
    while start < end {
        checkpoint(Some(turns))?;
        let batch = start.midpoint(end);
        let record = read_batch(snapshot, generation, batch)?
            .ok_or("Missing source batch for background catch-up")?;
        if record.header.space_position < position {
            start = batch + 1;
        } else {
            end = batch;
        }
    }
    Ok(start)
}

#[derive(Clone)]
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
    /// one export at a time, with full and reset flags on the first page.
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
    /// Whether a worker slice is currently in flight. `resume` waits for each
    /// slice to reach its checkpoint before returning, so this is `false` once
    /// `resume` returns.
    pub fn running(&self) -> bool {
        self.running
    }

    pub fn resume(
        &mut self,
        deadline: Instant,
        idle: impl Fn() -> bool,
    ) -> HostResult<Option<CatchupWork>> {
        resume(
            &self.permit,
            &self.result,
            &mut self.running,
            deadline,
            idle,
        )
    }
}

fn resume(
    permit: &mpsc::Sender<Instant>,
    result: &mpsc::Receiver<HostResult<Option<CatchupWork>>>,
    running: &mut bool,
    deadline: Instant,
    idle: impl Fn() -> bool,
) -> HostResult<Option<CatchupWork>> {
    let deadline = deadline.min(Instant::now() + IDLE_BUDGET);
    if !idle() || Instant::now() >= deadline {
        return Ok(None);
    }
    if !*running {
        permit.send(deadline)?;
        *running = true;
    }
    // A slice runs under the turn that admitted it, and the caller's turn
    // and pins end when this returns: wait for the slice to reach its
    // checkpoint, however long past the deadline, so that nothing it
    // writes or reads outlives them. The deadline bounds only whether a
    // slice starts.
    let result = result.recv().map_err(|_| "Catch-up worker stopped")?;
    *running = false;
    result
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
        self.execute(nodes, demand, now, engine, Execution::default())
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
                let work = self.execute(
                    nodes,
                    Demand::Sustained,
                    now,
                    engine,
                    Execution {
                        turns: Some(&turns),
                        ..Default::default()
                    },
                );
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
        Execution {
            turns,
            mut live,
            reservation,
        }: Execution<'_>,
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
        'nodes: while let Some(&node) = pending.peek() {
            let mut incremental = vec![];
            let mut grouped = vec![];
            let start = Instant::now();
            // One watermark covers every range of an export. Plan its cuts
            // over their union, keeping exports in first-input order.
            let mut by_export = BTreeMap::<_, Vec<_>>::new();
            for input in &node.inputs {
                by_export.entry(input.source).or_default().push(input);
            }
            for input in &node.inputs {
                let Some(inputs) = by_export.remove(&input.source) else {
                    continue;
                };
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
                // A live turn can absorb a newer cut while the background
                // worker still holds this source's pinned snapshot.
                if turns.is_some()
                    && old.as_ref().is_some_and(|w| {
                        w.source_gen > mark.source_gen
                            || (w.source_gen == mark.source_gen
                                && (w.source_space_pos > mark.source_space_pos
                                    || w.source_batch > mark.source_batch
                                    || w.export_rev > mark.export_rev))
                    })
                {
                    continue;
                }
                let delta = transient.get(&input.source);
                let mut plan = Invalidation::between(
                    old.as_ref(),
                    &mark,
                    history_floor(&snapshot)?,
                    now,
                    inputs.iter().filter_map(|i| i.bucket_ms).min(),
                    delta,
                );
                let mut derived = BTreeMap::new();
                // The source records the keys of an index only after a reader
                // has named it.
                if let Some(after) = plan.changes_after {
                    for range in inputs.iter().flat_map(|i| &i.ranges) {
                        let (relation, index) = (range.relation, range.index);
                        plan.full |= index_change_floor(&snapshot, relation, index, 0)? > after;
                    }
                    if plan.full {
                        plan.changes_after = None;
                        plan.expiry_from = None;
                    }
                }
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
                let ranges: Vec<_> = inputs.iter().flat_map(|i| &i.ranges).collect();
                let spans = update.seek(&snapshot, &ranges, &derived, delta, now, turns)?;
                if let (Some(turns), Some(old)) = (turns, &old)
                    && plan.changes_after.is_some()
                {
                    // Each source cut, including the final one, needs its own
                    // transaction budget and matching watermark.
                    incremental.extend(update.split_prefixes(&snapshot, old, spans, turns)?);
                    incremental.push(update);
                } else {
                    grouped.push(update);
                }
            }
            if incremental.is_empty() && grouped.is_empty() {
                pending.next();
                continue;
            }
            let grouped = (!grouped.is_empty()).then_some(grouped);
            for updates in incremental.into_iter().map(|u| vec![u]).chain(grouped) {
                checkpoint(turns)?;
                let outputs = engine.reevaluate(node.id, &reads[&node.id].snapshot(), &updates)?;
                match demand {
                    Demand::Once => {
                        for (key, d) in outputs {
                            transient.insert((node.id, key), d);
                        }
                    }
                    Demand::Sustained => {
                        let read = reads.remove(&node.id).unwrap();
                        let total = work.entry(node.id).or_default();
                        if let Some(turns) = turns {
                            let (next, complete) = persist_background(
                                node,
                                engine,
                                read,
                                (updates, outputs),
                                turns,
                                reservation.as_ref(),
                                total,
                            )?;
                            reads.insert(node.id, next);
                            if !complete {
                                // Replan against the live turn's hub and upstream
                                // cuts, including any generation changes.
                                for source in nodes
                                    .iter()
                                    .filter(|n| node.inputs.iter().any(|i| i.source.0 == n.id))
                                {
                                    checkpoint(Some(turns))?;
                                    let upstream = reads.get_mut(&source.id).unwrap();
                                    *work.entry(source.id).or_default() += upstream.take_work();
                                    *upstream = ParkedRead::open(&source.path)?;
                                }
                                continue 'nodes;
                            }
                        } else {
                            // A later wave can reserve this ancestor without taking
                            // its writer. Serialize the final check and commit.
                            let _waves = reservation.as_ref().map(|r| r.validate()).transpose()?;
                            *total += read.take_work();
                            let persist = |writer: &Writer<'_>| {
                                engine.persist(node.id, writer, &updates)?;
                                writer.trim_export_changes()?;
                                for u in &updates {
                                    writer.absorb(u.input.1, &u.watermark)?;
                                }
                                for (&key, delta) in &outputs {
                                    publish(writer, key, delta)?;
                                }
                                Ok(())
                            };
                            if let Some((_, store)) = live.as_mut().filter(|(id, _)| *id == node.id)
                            {
                                drop(read);
                                store.write(persist)?;
                            } else {
                                *total += read.catch_up(persist)?;
                            }
                            reads.insert(node.id, ParkedRead::open(&node.path)?);
                        }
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
                let _waves = reservation.as_ref().map(|r| r.validate()).transpose()?;
                use commonfabric_core_store::sequencer::Sequencer;
                let (mut parked, mut state);
                let mut writer =
                    if let Some((_, store)) = live.as_mut().filter(|(space, _)| *space == id) {
                        drop(read);
                        Sequencer::open(store, Default::default())?
                    } else {
                        (parked, state) = read.promote(Default::default())?;
                        Sequencer::resume(&mut parked, &mut state)
                    };
                let batch = writer.durable().batch;
                engine.commit_skip_audit(id, &mut writer)?;
                if writer.durable().batch == batch {
                    return Err("Skip audit did not commit".into());
                }
                *total += writer.store().take_work();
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

/// Publishes a complete source cut with its watermarks and downstream
/// revisions (STORE-87). An indivisible cut that exceeds the maintenance
/// WAL budget rolls back and returns an error to the scheduler.
fn persist_background(
    node: &Node,
    engine: &impl ColdEngine,
    read: ParkedRead,
    (updates, outputs): (Vec<Refresh>, BTreeMap<ExportKey, TransientExportDelta>),
    turns: &Turns,
    reservation: Option<&mounted::Reservation>,
    total: &mut Work,
) -> HostResult<(ParkedRead, bool)> {
    let head = read.head().clone();
    let (file, epoch) = read.writer_version()?;
    *total += read.take_work();
    drop(read);

    // Stage between permits with neither a hub reader nor a writer held.
    // Cap both the number of calls under the lock and their input payload.
    // Indexes, overflow pages and engine writes determine actual WAL use,
    // which the store enforces independently inside catch_up.
    const MAX_ATOMIC_PAGES: usize = 64;
    let mut pages_left = MAX_ATOMIC_PAGES;
    let mut bytes_left = binding::WAL_BATCH_FRAMES as usize * 4096;
    let mut staged = Vec::with_capacity(updates.len());
    for mut update in updates {
        let mut pages = Vec::new();
        loop {
            checkpoint(Some(turns))?;
            pages_left = pages_left
                .checked_sub(1)
                .ok_or("Background refresh exceeds the atomic page budget")?;
            let page: Rows = std::iter::from_fn(|| update.rows.pop_first())
                .take(CHUNK)
                .collect();
            for row in page.values().flatten() {
                let bytes = row.occurrence.as_ref().map_or(0, Vec::len)
                    + rmp_serde::to_vec(&row.fields)?.len();
                bytes_left = bytes_left
                    .checked_sub(bytes)
                    .ok_or("Background refresh exceeds the atomic payload budget")?;
            }
            pages.push(page);
            if update.rows.is_empty() {
                break;
            }
        }
        staged.push((update, pages));
    }
    checkpoint(Some(turns))?;
    let read = ParkedRead::open(&node.path)?;
    if read.head() != &head || read.writer_version()? != (file, epoch) {
        return Ok((read, false));
    }
    *total += read.take_work();
    // Serialize validation and commit, releasing the wave mutex before
    // yielding to the next idle permit.
    let waves = reservation.map(|r| r.validate()).transpose()?;
    *total += read.catch_up(|writer| {
        for (mut update, pages) in staged {
            for rows in pages {
                update.rows = rows;
                engine.persist(node.id, writer, std::slice::from_ref(&update))?;
                update.invalidation.full = false;
                update.invalidation.reset_labels = false;
            }
            writer.absorb(update.input.1, &update.watermark)?;
        }
        for (&key, delta) in &outputs {
            if delta.full || delta.rows.len() > CHUNK {
                // A missing revision forces a full downstream refresh
                // without serializing a large change list under the lock.
                writer.advance_export(key)?;
            } else {
                publish(writer, key, delta)?;
            }
        }
        writer.trim_export_changes()?;
        Ok(())
    })?;
    drop(waves);
    checkpoint(Some(turns))?;
    let read = ParkedRead::open(&node.path)?;
    let complete = read.head() == &head && read.writer_version()? == (file, epoch + 1);
    Ok((read, complete))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exec_core::{empty, fixture};
    use binding::Store;

    const SOURCE: SpaceId = [1; 32];
    const HUB: SpaceId = [2; 32];
    const KEY: ExportKey = ExportKey {
        instance: [3; 32],
        export: 1,
        params_digest: [0; 32],
    };

    #[derive(Clone)]
    struct Projection {
        relation: RelationKey,
        live: Option<[PathBuf; 2]>,
        interrupt: bool,
        reserve: Option<std::sync::Weak<crate::directory::create::Shared>>,
        publishes: bool,
        /// Pause the first persist, inside its transaction: say so, then
        /// wait to be let go.
        pause: Pause,
    }

    type Pause = std::sync::Arc<std::sync::Mutex<Option<(mpsc::Sender<()>, mpsc::Receiver<()>)>>>;

    impl Projection {
        fn row(&self, id: u8, value: i64) -> Row {
            let mut row = empty([id; 32], SOURCE, 0, &[Index::Owner]);
            row.fields.insert(fixture::KEY.0, Value::Int(value));
            row
        }
    }

    impl ColdEngine for Projection {
        fn authority(&self, _: Export) -> HostResult<Vec<Authority>> {
            Ok(vec![])
        }

        fn next_clock(&self, _: Export) -> HostResult<Option<u64>> {
            Ok(None)
        }

        fn reset_translations(&mut self, _: SpaceId) {}

        fn reevaluate(
            &mut self,
            _: SpaceId,
            _: &Snapshot<'_>,
            inputs: &[Refresh],
        ) -> HostResult<BTreeMap<ExportKey, TransientExportDelta>> {
            if let Some(host) = self.reserve.take() {
                let host = host.upgrade().unwrap();
                let mut waves = host.waves.lock().unwrap();
                waves.reserve(&[HUB].into(), &Default::default());
                // Even a reservation released before persist invalidates the read.
                waves.reserved.remove(&HUB);
            }
            if let Some([source, hub]) = self.live.take() {
                let mut mark = inputs[0].watermark.clone();
                let row = self.row(0, 2);
                ParkedRead::open(source)?.catch_up(|w| {
                    w.upsert(self.relation, &row)?;
                    mark.export_rev = w.advance_export(KEY)?;
                    Ok(())
                })?;
                ParkedRead::open(hub)?.catch_up(|w| {
                    for r in inputs[0].rows.values().flatten() {
                        w.upsert(self.relation, r)?;
                    }
                    w.upsert(self.relation, &row)?;
                    w.absorb(KEY, &mark)
                })?;
            }
            if self.publishes {
                return Ok([(
                    KEY,
                    TransientExportDelta {
                        full: true,
                        rows: Default::default(),
                    },
                )]
                .into());
            }
            Ok(BTreeMap::new())
        }

        fn persist(&self, _: SpaceId, w: &Writer<'_>, inputs: &[Refresh]) -> binding::Result<()> {
            if let Some((entered, go)) = self.pause.lock().unwrap().take() {
                entered.send(()).unwrap();
                go.recv().unwrap();
            }
            for row in inputs[0].rows.values().flatten() {
                if self.interrupt && row.id == [CHUNK as u8; 32] {
                    return Err(binding::Error::Format("Interrupted on second page"));
                }
                w.upsert(self.relation, row)?;
            }
            Ok(())
        }
    }

    impl crate::directory::Directory {
        pub(in crate::directory) fn bind_test_input(&self, id: SpaceId) -> HostResult<SpaceId> {
            let temp = tempfile::tempdir()?;
            let ([source, hub], engine) = setup(temp.path());
            let path = crate::directory::sharded_path(&self.shared.root.join("data"), SOURCE);
            std::fs::create_dir_all(&path)?;
            std::fs::rename(source.path, path.join("space.sqlite"))?;
            let mut inputs = hub.inputs;
            inputs[0].ranges.clear();
            self.bind_cold_projection(id, inputs, engine)?;
            Ok(SOURCE)
        }

        /// Binds `id` as a cold projection of the space `source` that takes no
        /// rows from it.
        pub(in crate::directory) fn bind_test_projection(
            &self,
            id: SpaceId,
            source: SpaceId,
        ) -> HostResult<()> {
            let temp = tempfile::tempdir()?;
            let ([_, hub], engine) = setup(temp.path());
            let mut inputs = hub.inputs;
            inputs[0].source.0 = source;
            inputs[0].ranges.clear();
            self.bind_cold_projection(id, inputs, engine)
        }
    }

    fn setup(root: &std::path::Path) -> ([Node; 2], Projection) {
        setup_nodes(root, [SOURCE, HUB])
    }

    fn setup_nodes<const N: usize>(
        root: &std::path::Path,
        ids: [SpaceId; N],
    ) -> ([Node; N], Projection) {
        let plan = fixture::fixture();
        let relation = RelationKey {
            lineage: plan.header.lineage,
            relation: fixture::REL,
        };
        let engine = Projection {
            relation,
            live: None,
            interrupt: false,
            reserve: None,
            publishes: false,
            pause: Default::default(),
        };
        let mut nodes = ids.map(|id| {
            let path = root.join(id[0].to_string());
            let mut store = Store::open(&path).unwrap();
            store.install_plan(&plan).unwrap();
            if id == SOURCE {
                store
                    .write(|w| {
                        for n in 0..=CHUNK {
                            w.upsert(relation, &engine.row(n as u8, 1))?;
                        }
                        w.advance_export(KEY)?;
                        Ok(())
                    })
                    .unwrap();
            }
            store.park().unwrap();
            Node {
                id,
                path,
                inputs: vec![],
            }
        });
        let (hub, sources) = nodes.split_last_mut().unwrap();
        hub.inputs.extend(sources.iter().map(|source| Input {
            source: (source.id, KEY),
            bucket_ms: None,
            ranges: vec![BoundRange {
                relation,
                index: Index::Owner,
                visibility: 0,
                prefix: vec![],
                lower: vec![],
                upper: vec![],
            }],
        }));
        (nodes, engine)
    }

    fn run(nodes: &[Node], engine: &mut Projection) -> HostResult<()> {
        let mut cold = ColdCatchup::default();
        thread::scope(|scope| {
            let mut job = cold.background(scope, nodes, 100, engine)?;
            while job.resume(Instant::now() + IDLE_BUDGET, || true)?.is_none() {}
            Ok(())
        })
    }

    #[test]
    fn a_wave_during_budgeted_reevaluation_defers_the_background_commit() -> HostResult<()> {
        let root = tempfile::tempdir()?;
        let directory = crate::directory::Directory::open(root.path(), Default::default())?;
        let host = &directory.shared;
        let ([source, hub], mut engine) = setup(root.path());
        let path =
            |id| crate::directory::sharded_path(&root.path().join("data"), id).join("space.sqlite");
        for node in [&source, &hub] {
            std::fs::create_dir_all(path(node.id).parent().unwrap())?;
            std::fs::rename(&node.path, path(node.id))?;
        }
        engine.reserve = Some(std::sync::Arc::downgrade(host));
        directory.bind_cold_projection(HUB, hub.inputs, engine.clone())?;
        let mut cold = host.cold.lock().unwrap();
        cold.sweep.mode = BackgroundCatchup::Budgeted;
        cold.sweep.advanced(
            HUB,
            &mut ExportMetrics {
                parked: 2,
                wakes: 1,
                ..Default::default()
            },
            1,
        );
        let mut drain = || -> HostResult<()> {
            while !cold.sweep.queue.is_empty() {
                cold.idle(host)?;
            }
            Ok(())
        };
        assert!(projection_busy(&*drain().unwrap_err()));
        let read = ParkedRead::open(path(HUB))?;
        assert!(read.snapshot().watermark(SOURCE, KEY)?.is_none());
        assert!(read.snapshot().get(engine.relation, &[0; 32])?.is_none());
        drop(read);
        drain()?;
        let read = ParkedRead::open(path(HUB))?;
        assert!(read.snapshot().watermark(SOURCE, KEY)?.is_some());
        assert_eq!(
            read.snapshot().get(engine.relation, &[0; 32])?,
            Some(engine.row(0, 1))
        );
        Ok(())
    }

    /// A gated directory holding `SOURCE` and `HUB`, which projects it, both
    /// admitted, swept in the budgeted background mode with `HUB` queued.
    struct Gated {
        directory: crate::directory::Directory,
        gate: std::sync::Arc<crate::interconnect::GateTable>,
        /// Says when the background worker's first persist has paused.
        paused: mpsc::Receiver<()>,
        /// Lets it go on.
        go: mpsc::Sender<()>,
    }

    fn gated_projection(root: &std::path::Path) -> HostResult<Gated> {
        let gate = std::sync::Arc::new(crate::interconnect::GateTable::default());
        for id in [SOURCE, HUB] {
            gate.open(&crate::auth::did(&id), 1);
        }
        let directory =
            crate::directory::Directory::gated(root, Default::default(), Some(gate.clone()))?;
        let ([source, hub], mut engine) = setup(root);
        let path = |id| crate::directory::sharded_path(&root.join("data"), id).join("space.sqlite");
        for node in [&source, &hub] {
            std::fs::create_dir_all(path(node.id).parent().unwrap())?;
            std::fs::rename(&node.path, path(node.id))?;
        }
        let (entered, paused) = mpsc::channel();
        let (go, wait) = mpsc::channel();
        engine.pause = std::sync::Arc::new(std::sync::Mutex::new(Some((entered, wait))));
        directory.bind_cold_projection(HUB, hub.inputs, engine)?;
        let mut cold = directory.shared.cold.lock().unwrap();
        cold.sweep.mode = BackgroundCatchup::Budgeted;
        cold.sweep.advanced(
            HUB,
            &mut ExportMetrics {
                parked: 2,
                wakes: 1,
                ..Default::default()
            },
            1,
        );
        drop(cold);
        Ok(Gated {
            directory,
            gate,
            paused,
            go,
        })
    }

    /// Sweeps the background queue on a thread of its own until it empties
    /// or the returned flag is set; a hub the gate refuses stays queued.
    fn sweep(
        host: &std::sync::Arc<crate::directory::create::Shared>,
    ) -> (
        std::sync::Arc<std::sync::atomic::AtomicBool>,
        thread::JoinHandle<()>,
    ) {
        let host = host.clone();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let stopped = stop.clone();
        let sweeper = thread::spawn(move || {
            while !stopped.load(std::sync::atomic::Ordering::Relaxed)
                && !host.cold.lock().unwrap().sweep.queue.is_empty()
            {
                let _ = host.cold.lock().unwrap().idle(&host);
            }
        });
        (stop, sweeper)
    }

    /// A background slice can run past its budget. The projection's writes
    /// do not drain while it does, so nothing it commits follows the drain:
    /// once drained, the projection holds the slice's commit.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_background_slice_holds_its_projection_from_draining() -> HostResult<()> {
        let root = tempfile::tempdir()?;
        let Gated {
            directory,
            gate,
            paused,
            go,
        } = gated_projection(root.path())?;
        let (stop, sweeper) = sweep(&directory.shared);
        paused.recv()?;
        // A mover seals the projection while its slice is in a transaction.
        let hub = crate::auth::did(&HUB);
        gate.seal(&hub);
        let mut drained = crate::interconnect::InterconnectGate::drained(&*gate, &hub);
        assert!(
            futures_util::poll!(&mut drained).is_pending(),
            "the slice's turn holds the projection's writes open"
        );
        go.send(())?;
        drained.await;
        let path = crate::directory::sharded_path(&root.path().join("data"), HUB);
        let read = ParkedRead::open(path.join("space.sqlite"))?;
        let committed = read.snapshot().watermark(SOURCE, KEY)?;
        drop(read);
        // The sweep stops at the sealed projection; what it had committed is
        // all there is.
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        sweeper.join().unwrap();
        assert!(committed.is_some(), "the slice committed before the drain");
        Ok(())
    }

    /// The open files under `dir`, as this process holds them.
    #[cfg(target_os = "linux")]
    fn open_under(dir: &std::path::Path) -> usize {
        std::fs::read_dir("/proc/self/fd")
            .unwrap()
            .filter_map(|fd| std::fs::read_link(fd.ok()?.path()).ok())
            .filter(|target| target.starts_with(dir))
            .count()
    }

    /// Evicting a source a background job reads, even one paused inside a
    /// slice of its projection, ends that job first: once eviction returns
    /// the process holds no file of the source. Only Linux lists the files
    /// that a process holds in `/proc`.
    #[cfg(target_os = "linux")]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn evicting_a_source_ends_the_background_jobs_that_read_it() -> HostResult<()> {
        let root = tempfile::tempdir()?;
        let Gated {
            directory,
            gate,
            paused,
            go,
        } = gated_projection(root.path())?;
        let source = crate::directory::sharded_path(&root.path().join("data"), SOURCE);
        let (stop, sweeper) = sweep(&directory.shared);
        paused.recv()?;
        assert!(open_under(&source) > 0, "the job reads the source");
        // The sweep makes no more passes once this slice ends, so only
        // eviction can end the job, paused at its next checkpoint.
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        gate.seal(&crate::auth::did(&SOURCE));
        let shared = directory.shared.clone();
        let evicting = tokio::spawn(async move { shared.evict(SOURCE).await });
        go.send(())?;
        evicting.await??;
        assert_eq!(
            open_under(&source),
            0,
            "no file of the evicted source is open"
        );
        sweeper.join().unwrap();
        assert_eq!(open_under(&source), 0);
        Ok(())
    }

    #[test]
    fn a_wave_reserving_an_ancestor_during_reevaluation_aborts_the_refresh() -> HostResult<()> {
        const END: SpaceId = [4; 32];
        let root = tempfile::tempdir()?;
        let directory = crate::directory::Directory::open(root.path(), Default::default())?;
        let ([source, hub, mut end], engine) = setup_nodes(root.path(), [SOURCE, HUB, END]);
        let path =
            |id| crate::directory::sharded_path(&root.path().join("data"), id).join("space.sqlite");
        for node in [&source, &hub, &end] {
            std::fs::create_dir_all(path(node.id).parent().unwrap())?;
            std::fs::rename(&node.path, path(node.id))?;
        }
        let first = end.inputs.remove(0);
        directory.bind_cold_projection(END, end.inputs, engine.clone())?;
        directory.bind_cold_projection(
            HUB,
            vec![first],
            Projection {
                reserve: Some(std::sync::Arc::downgrade(&directory.shared)),
                ..engine.clone()
            },
        )?;
        let error = directory.shared.catch_up(END).unwrap_err();
        assert!(projection_busy(&*error));
        let read = ParkedRead::open(path(HUB))?;
        assert!(read.snapshot().watermark(SOURCE, KEY)?.is_none());
        assert!(read.snapshot().get(engine.relation, &[0; 32])?.is_none());
        drop(read);
        directory.shared.catch_up(END)?;
        assert!(
            ParkedRead::open(path(HUB))?
                .snapshot()
                .watermark(SOURCE, KEY)?
                .is_some()
        );
        Ok(())
    }

    #[test]
    fn parked_chain_refreshes_the_intermediate_export_before_the_leaf_reads() -> HostResult<()> {
        const END: SpaceId = [4; 32];
        let root = tempfile::tempdir()?;
        let directory = crate::directory::Directory::open(root.path(), Default::default())?;
        let ([source, hub, mut end], engine) = setup_nodes(root.path(), [SOURCE, HUB, END]);
        let path =
            |id| crate::directory::sharded_path(&root.path().join("data"), id).join("space.sqlite");
        for node in [&source, &hub, &end] {
            std::fs::create_dir_all(path(node.id).parent().unwrap())?;
            std::fs::rename(&node.path, path(node.id))?;
        }
        let first = end.inputs.remove(0);
        directory.bind_cold_projection(END, end.inputs, engine.clone())?;
        directory.bind_cold_projection(
            HUB,
            vec![first],
            Projection {
                publishes: true,
                ..engine.clone()
            },
        )?;
        directory.shared.catch_up(END)?;
        assert_eq!(
            ParkedRead::open(path(END))?
                .snapshot()
                .get(engine.relation, &[0; 32])?,
            Some(engine.row(0, 1))
        );
        ParkedRead::open(path(SOURCE))?.catch_up(|w| {
            w.upsert(engine.relation, &engine.row(0, 2))?;
            w.advance_export(KEY)?;
            Ok(())
        })?;
        directory.shared.catch_up(END)?;
        assert_eq!(
            ParkedRead::open(path(END))?
                .snapshot()
                .get(engine.relation, &[0; 32])?,
            Some(engine.row(0, 2))
        );
        assert_eq!(directory.open_spaces(), 0);
        Ok(())
    }

    #[test]
    fn cold_leaf_reads_updated_rows_through_an_open_hub() -> HostResult<()> {
        use commonfabric_core_identity::SigningKey;
        use commonfabric_core_store::events::PrincipalId;
        let root = tempfile::tempdir()?;
        let directory = crate::directory::Directory::open(
            root.path(),
            crate::directory::CreationPolicy {
                default: Some(3),
                ..Default::default()
            },
        )?;
        let create = |n| -> HostResult<SpaceId> {
            let key = SigningKey::from_seed(&[n; 32]);
            let id = key.did().digest();
            let mut g = commonfabric_core_abi::space::Genesis {
                space_id: id,
                first_owner: id,
                root: None,
                created_at_ms: 0,
                space_key: vec![],
                signature: vec![],
            };
            g.sign(&key)?;
            directory.create(PrincipalId(id), &g)?;
            Ok(id)
        };
        let (source, hub, leaf) = (create(1)?, create(2)?, create(3)?);
        directory.park_idle(Duration::ZERO)?;
        let path =
            |id| crate::directory::sharded_path(&root.path().join("data"), id).join("space.sqlite");
        let plan = fixture::fixture();
        let engine = Projection {
            relation: RelationKey {
                lineage: plan.header.lineage,
                relation: fixture::REL,
            },
            live: None,
            interrupt: false,
            reserve: None,
            publishes: true,
            pause: Default::default(),
        };
        for id in [source, hub, leaf] {
            let mut store = Store::open(path(id))?;
            store.install_plan(&plan)?;
            store.park()?;
        }
        for (input, output) in [(source, hub), (hub, leaf)] {
            directory.bind_cold_projection(
                output,
                vec![Input {
                    source: (input, KEY),
                    bucket_ms: None,
                    ranges: vec![BoundRange {
                        relation: engine.relation,
                        index: Index::Owner,
                        visibility: 0,
                        prefix: vec![],
                        lower: vec![],
                        upper: vec![],
                    }],
                }],
                engine.clone(),
            )?;
        }
        let write = |value| {
            ParkedRead::open(path(source))?.catch_up(|w| {
                w.upsert(engine.relation, &engine.row(0, value))?;
                w.advance_export(KEY)?;
                Ok(())
            })
        };
        let open = |id| -> HostResult<Row> {
            let mut turn = directory.shared.available(id).unwrap();
            turn.slot.wake(&directory.shared, id)?;
            let live = turn.slot.live.as_ref().unwrap();
            Ok(live
                .core
                .store()
                .read(|s| s.get(engine.relation, &[0; 32]))?
                .unwrap())
        };
        write(1)?;
        assert_eq!(open(hub)?, engine.row(0, 1));
        assert_eq!(directory.open_spaces(), 1);
        write(2)?;
        let stale = directory.shared.discover_chain(leaf)?;
        directory.bind_cold_projection(
            hub,
            vec![Input {
                source: (source, KEY),
                bucket_ms: None,
                ranges: vec![BoundRange {
                    relation: engine.relation,
                    index: Index::Owner,
                    visibility: 0,
                    prefix: vec![],
                    lower: vec![],
                    upper: vec![],
                }],
            }],
            engine.clone(),
        )?;
        assert!(directory.shared.refresh_chain(leaf, stale).is_err());
        assert_eq!(open(hub)?, engine.row(0, 1));
        assert_eq!(open(leaf)?, engine.row(0, 2));
        assert_eq!(open(hub)?, engine.row(0, 2));
        assert_eq!(directory.open_spaces(), 2);
        Ok(())
    }

    #[test]
    fn directory_catches_up_a_bound_export_before_opening_its_writer() -> HostResult<()> {
        let root = tempfile::tempdir()?;
        let directory = crate::directory::Directory::open(root.path(), Default::default())?;
        let ([source, hub], engine) = setup(root.path());
        for node in [&source, &hub] {
            let dir = crate::directory::sharded_path(&root.path().join("data"), node.id);
            std::fs::create_dir_all(&dir)?;
            std::fs::rename(&node.path, dir.join("space.sqlite"))?;
        }
        directory.bind_cold_projection(HUB, hub.inputs, engine)?;
        let db =
            crate::directory::sharded_path(&root.path().join("data"), HUB).join("space.sqlite");
        assert!(
            ParkedRead::open(&db)?
                .snapshot()
                .watermark(SOURCE, KEY)?
                .is_none()
        );
        assert!(
            directory
                .dependency_catalog()
                .parked_wakes(SOURCE)?
                .is_empty()
        );
        directory.shared.catch_up(HUB)?;
        let read = ParkedRead::open(db)?;
        assert_eq!(
            read.snapshot().watermark(SOURCE, KEY)?.unwrap().export_rev,
            1
        );
        assert_eq!(directory.open_spaces(), 0);
        Ok(())
    }

    #[test]
    fn background_preserves_a_restore_between_source_and_hub_snapshots() {
        let root = tempfile::tempdir().unwrap();
        let (nodes, mut engine) = setup(root.path());
        let relation = engine.relation;
        let restored = engine.row(0, 2);
        let mut cold = ColdCatchup::default();
        thread::scope(|scope| {
            let mut job = cold.background(scope, &nodes, 100, &mut engine).unwrap();
            // The first permit pins just the source.
            job.permit
                .send(Instant::now() + Duration::from_secs(60))
                .unwrap();
            assert!(job.result.recv().unwrap().unwrap().is_none());
            ParkedRead::open(&nodes[0].path)
                .unwrap()
                .catch_up(|w| {
                    w.fork_generation(1)?;
                    w.upsert(relation, &restored)
                })
                .unwrap();
            ParkedRead::open(&nodes[1].path)
                .unwrap()
                .catch_up(|w| {
                    w.upsert(relation, &restored)?;
                    w.absorb(
                        KEY,
                        &Watermark {
                            source_space: SOURCE,
                            source_gen: 1,
                            export_rev: 1,
                            ..Default::default()
                        },
                    )
                })
                .unwrap();
            while job
                .resume(Instant::now() + IDLE_BUDGET, || true)
                .unwrap()
                .is_none()
            {}
        });
        let hub = ParkedRead::open(&nodes[1].path).unwrap();
        assert_eq!(
            hub.snapshot()
                .watermark(SOURCE, KEY)
                .unwrap()
                .unwrap()
                .source_gen,
            1
        );
        assert_eq!(
            hub.snapshot().get(relation, &restored.id).unwrap(),
            Some(restored)
        );
    }

    #[test]
    fn background_yields_between_complete_source_positions_within_the_wal_budget() {
        use commonfabric_core_store::{
            events::{Admission, EventTarget, PrincipalId},
            log::EventOutcome,
            sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent},
            two_commit::Space,
        };

        let root = tempfile::tempdir().unwrap();
        let (nodes, mut engine) = setup(root.path());
        run(&nodes, &mut engine).unwrap();
        let relation = engine.relation;
        let live = engine.row(250, 99);
        let store = Store::open(&nodes[0].path).unwrap();
        let mut source = Space::open(SOURCE, store, 0, |_| Ok(())).unwrap();
        // An empty batch separates batch numbers from space positions.
        // Reverse identity order so a key page cannot stand in for a cut.
        for batch in 0..=4u8 {
            let target = EventTarget {
                instance: KEY.instance,
                handler: 1,
                owning_row: None,
            };
            let Admission::New(event) = source
                .admit(PrincipalId(SOURCE), target, None, 100)
                .unwrap()
            else {
                panic!("Expected new event")
            };
            let report = source
                .submit(
                    vec![event.queue([9; 32], vec![], None, 100, [batch; 32])],
                    &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                        let mut edit = EventOverlay::new(EventOutcome::Accepted(vec![]));
                        // The snapshot has only the final value for this row.
                        if matches!(batch, 2 | 3) {
                            edit.upserts.push((relation, engine.row(42, batch.into())));
                        }
                        if batch > 0 {
                            for i in 0..CHUNK as u8 {
                                let mut row =
                                    engine.row(128 - batch * CHUNK as u8 + i, batch.into());
                                row.occurrence = Some(vec![i; 48 * 1024]);
                                edit.upserts.push((relation, row));
                            }
                        }
                        Ok(edit)
                    },
                    BatchOptions {
                        coarse_time_ms: 100,
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(report.accepted, 1);
        }
        source.park().unwrap();

        let mut cold = ColdCatchup::default();
        let mut observed = vec![];
        let mut version = None;
        thread::scope(|scope| {
            let mut job = cold.background(scope, &nodes, 100, &mut engine).unwrap();
            loop {
                let result = job.resume(Instant::now() + IDLE_BUDGET, || true).unwrap();
                if job.running() {
                    continue;
                }
                let hub = ParkedRead::open(&nodes[1].path).unwrap();
                let current = hub.writer_version().unwrap();
                if version.replace(current) != Some(current) {
                    let mark = hub.snapshot().watermark(SOURCE, KEY).unwrap().unwrap();
                    let pos = mark.source_space_pos;
                    let repeated = hub.snapshot().get(relation, &[42; 32]).unwrap();
                    assert_eq!(
                        repeated.map(|r| r.fields[&fixture::KEY.0].clone()),
                        (pos >= 3).then_some(Value::Int(3))
                    );
                    assert_eq!(mark.source_batch, if pos == 0 { 0 } else { pos + 1 });
                    for id in 64..128u8 {
                        let row = hub.snapshot().get(relation, &[id; 32]).unwrap();
                        assert_eq!(row.is_some(), u64::from(127 - id) < pos * CHUNK as u64);
                    }
                    if observed.last() != Some(&pos) {
                        observed.push(pos);
                        if pos == 1 {
                            hub.catch_up(|w| w.upsert(relation, &live)).unwrap();
                        }
                    }
                }
                if let Some(work) = result {
                    assert!(work[&HUB].transactions >= 3);
                    break;
                }
            }
        });
        assert_eq!(observed, [0, 1, 3, 4]);
        let hub = ParkedRead::open(&nodes[1].path).unwrap();
        assert_eq!(hub.snapshot().get(relation, &live.id).unwrap(), Some(live));
    }

    #[test]
    fn background_retries_all_ranges_sharing_an_incremental_watermark() {
        let root = tempfile::tempdir().unwrap();
        let (mut nodes, mut engine) = setup(root.path());
        let other_owner = [4; 32];
        nodes[1].inputs = [SOURCE, other_owner]
            .into_iter()
            .map(|owner| Input {
                source: (SOURCE, KEY),
                bucket_ms: None,
                ranges: vec![BoundRange {
                    relation: engine.relation,
                    index: Index::Owner,
                    visibility: 0,
                    prefix: vec![Some(Value::Ref(owner))],
                    lower: vec![],
                    upper: vec![],
                }],
            })
            .collect();
        let [source, hub] = &nodes;
        let hub_path = &hub.path;
        run(&nodes, &mut engine).unwrap();
        let baseline = ParkedRead::open(hub_path).unwrap();
        let mark = baseline.snapshot().watermark(SOURCE, KEY).unwrap().unwrap();
        drop(baseline);

        // The first range fills a page. The second fails in the same revision.
        let mut rows: Vec<_> = (0..=CHUNK as u8).map(|id| engine.row(id, 2)).collect();
        rows[CHUNK].owner = other_owner;
        ParkedRead::open(&source.path)
            .unwrap()
            .catch_up(|w| {
                let mut changes = vec![];
                for row in &rows {
                    w.upsert(engine.relation, row)?;
                    changes.push((row.id, true));
                }
                w.advance_derived_export(KEY, Some(&changes))?;
                Ok(())
            })
            .unwrap();

        engine.interrupt = true;
        let error = run(&nodes, &mut engine).unwrap_err();
        assert!(
            error.to_string().contains("Interrupted on second page"),
            "{error}"
        );
        let hub = ParkedRead::open(hub_path).unwrap();
        assert_eq!(
            hub.snapshot().watermark(SOURCE, KEY).unwrap(),
            Some(mark.clone())
        );
        for row in &rows {
            assert_eq!(
                hub.snapshot().get(engine.relation, &row.id).unwrap(),
                Some(engine.row(row.id[0], 1))
            );
        }
        drop(hub);

        engine.interrupt = false;
        run(&nodes, &mut engine).unwrap();
        let hub = ParkedRead::open(hub_path).unwrap();
        let snapshot = hub.snapshot();
        assert_eq!(
            snapshot.watermark(SOURCE, KEY).unwrap().unwrap().export_rev,
            mark.export_rev + 1
        );
        for row in rows {
            assert_eq!(snapshot.get(engine.relation, &row.id).unwrap(), Some(row));
        }
    }

    #[test]
    fn background_commits_independent_incremental_inputs_within_the_payload_budget() {
        let root = tempfile::tempdir().unwrap();
        let (nodes, mut engine) = setup_nodes(root.path(), [[3; 32], [4; 32], [5; 32], HUB]);
        run(&nodes, &mut engine).unwrap();
        let (hub, sources) = nodes.split_last().unwrap();
        let baseline = ParkedRead::open(&hub.path).unwrap();
        let snapshot = baseline.snapshot();
        // Each incremental revision carries 768 KiB. Together they exceed 2 MiB.
        for source in sources {
            let mark = snapshot.watermark(source.id, KEY).unwrap().unwrap();
            assert_eq!(mark.export_rev, 0);
            ParkedRead::open(&source.path)
                .unwrap()
                .catch_up(|w| {
                    let mut changes = vec![];
                    for i in 0..CHUNK as u8 {
                        let id = source.id[0] * CHUNK as u8 + i;
                        let mut row = engine.row(id, 1);
                        row.occurrence = Some(vec![id; 48 * 1024]);
                        w.upsert(engine.relation, &row)?;
                        changes.push((row.id, true));
                    }
                    w.advance_derived_export(KEY, Some(&changes))?;
                    Ok(())
                })
                .unwrap();
        }
        drop(baseline);

        run(&nodes, &mut engine).unwrap();
        let read = ParkedRead::open(&hub.path).unwrap();
        let snapshot = read.snapshot();
        for source in sources {
            let mark = snapshot.watermark(source.id, KEY).unwrap().unwrap();
            assert_eq!(mark.export_rev, 1);
            for i in 0..CHUNK as u8 {
                let id = source.id[0] * CHUNK as u8 + i;
                let row = snapshot.get(engine.relation, &[id; 32]).unwrap().unwrap();
                assert_eq!(row.occurrence, Some(vec![id; 48 * 1024]));
            }
        }
    }

    #[test]
    fn oversized_restore_defers_before_writing_any_hub_rows() {
        let root = tempfile::tempdir().unwrap();
        let (nodes, mut engine) = setup(root.path());
        run(&nodes, &mut engine).unwrap();
        let hub = ParkedRead::open(&nodes[1].path).unwrap();
        let version = hub.writer_version().unwrap();
        let mark = hub.snapshot().watermark(SOURCE, KEY).unwrap();
        drop(hub);
        for page in 0..4 {
            ParkedRead::open(&nodes[0].path)
                .unwrap()
                .catch_up(|w| {
                    if page == 0 {
                        w.fork_generation(1)?;
                    }
                    for i in 0..CHUNK {
                        let mut row = engine.row((page * CHUNK + i) as u8, 2);
                        row.occurrence = Some(vec![1; 48 * 1024]);
                        w.upsert(engine.relation, &row)?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        let error = run(&nodes, &mut engine).unwrap_err();
        assert!(
            error.to_string().contains("atomic payload budget"),
            "{error}"
        );
        let hub = ParkedRead::open(&nodes[1].path).unwrap();
        assert_eq!(hub.writer_version().unwrap(), version);
        assert_eq!(hub.snapshot().watermark(SOURCE, KEY).unwrap(), mark);
        assert_eq!(
            hub.snapshot().get(engine.relation, &[0; 32]).unwrap(),
            Some(engine.row(0, 1))
        );
    }

    #[test]
    fn background_retry_preserves_the_revision_absorbed_by_a_live_turn() {
        let root = tempfile::tempdir().unwrap();
        let (nodes, mut engine) = setup(root.path());
        engine.live = Some(nodes.each_ref().map(|node| node.path.clone()));
        run(&nodes, &mut engine).unwrap();
        let hub = ParkedRead::open(&nodes[1].path).unwrap();
        let snapshot = hub.snapshot();
        let mark = snapshot.watermark(SOURCE, KEY).unwrap().unwrap();
        assert_eq!(mark.export_rev, 2);
        assert_eq!(
            snapshot.get(engine.relation, &[0; 32]).unwrap(),
            Some(engine.row(0, 2))
        );
    }

    #[test]
    fn interrupted_background_refresh_keeps_rows_and_watermark_together() {
        let root = tempfile::tempdir().unwrap();
        let (nodes, mut engine) = setup(root.path());
        engine.interrupt = true;
        let error = run(&nodes, &mut engine).unwrap_err();
        assert!(
            error.to_string().contains("Interrupted on second page"),
            "{error}"
        );
        let hub = ParkedRead::open(&nodes[1].path).unwrap();
        assert_eq!(hub.snapshot().watermark(SOURCE, KEY).unwrap(), None);
        assert_eq!(hub.snapshot().get(engine.relation, &[0; 32]).unwrap(), None);
        drop(hub);
        engine.interrupt = false;
        run(&nodes, &mut engine).unwrap();
        let hub = ParkedRead::open(&nodes[1].path).unwrap();
        assert_eq!(
            hub.snapshot()
                .watermark(SOURCE, KEY)
                .unwrap()
                .unwrap()
                .export_rev,
            1
        );
        for n in 0..=CHUNK {
            assert_eq!(
                hub.snapshot().get(engine.relation, &[n as u8; 32]).unwrap(),
                Some(engine.row(n as u8, 1))
            );
        }
    }
}
