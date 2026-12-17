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
    sequencer::{ChangeWindow, read_change_range},
    watermarks::{Authority, ExportKey, Watermark},
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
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
    ) -> binding::Result<()> {
        let plan = self.invalidation;
        for range in ranges {
            let relation = range.relation;
            if plan.full {
                for row in s.window(
                    relation,
                    Window {
                        index: range.index,
                        class: range.visibility,
                        prefix: &range.prefix,
                        limit: u32::MAX,
                        reverse: false,
                    },
                )? {
                    self.rows.insert(row.id, Some(row));
                }
            } else if let Some(after) = plan.changes_after {
                let changes = read_change_range(
                    s,
                    relation,
                    ChangeWindow {
                        index: range.index,
                        partition: 0,
                        visibility: range.visibility,
                        lower: &range.lower,
                        upper: &range.upper,
                        after,
                    },
                )?;
                let mut latest = BTreeMap::new();
                for change in changes {
                    let stamp = latest.entry(change.id).or_insert((0, false));
                    *stamp = (*stamp).max((change.position, change.present));
                }
                for (id, (_, present)) in latest {
                    if present {
                        self.rows.insert(id, s.get(relation, &id)?);
                    } else {
                        self.rows.entry(id).or_insert(None);
                    }
                }
            }
        }
        for (&id, &present) in derived {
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
        for row in self.rows.values_mut() {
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
        let mut reads: BTreeMap<_, _> =
            parallel(nodes, |n| Ok((n.id, ParkedRead::open(&n.path)?)))?
                .into_iter()
                .collect();
        let mut transient = BTreeMap::new();
        let mut work = BTreeMap::new();
        for node in nodes {
            let mut updates = vec![];
            let start = Instant::now();
            for input in &node.inputs {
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
                update.seek(&snapshot, &input.ranges, &derived, delta, now)?;
                updates.push(update);
            }
            if updates.is_empty() {
                continue;
            }
            let outputs = engine.reevaluate(node.id, &reads[&node.id].snapshot(), &updates)?;
            match demand {
                Demand::Once => {
                    for (key, d) in outputs {
                        transient.insert((node.id, key), d);
                    }
                }
                Demand::Sustained => {
                    let read = reads.remove(&node.id).unwrap();
                    let mut total = read.take_work();
                    let writes = read.catch_up(|writer| {
                        engine.persist(node.id, writer, &updates)?;
                        for u in &updates {
                            writer.absorb(u.input.1, &u.watermark)?;
                        }
                        for (&key, delta) in &outputs {
                            let ids: Vec<_> = delta
                                .rows
                                .iter()
                                .map(|(&id, row)| (id, row.is_some()))
                                .collect();
                            writer.advance_derived_export(
                                key,
                                (!delta.full).then_some(ids.as_slice()),
                            )?;
                        }
                        Ok(())
                    })?;
                    total += writes;
                    work.insert(node.id, total);
                    reads.insert(node.id, ParkedRead::open(&node.path)?);
                }
            }
            for (export, m) in &mut self.metrics {
                if export.0 == node.id && m.hot + m.parked > 1 {
                    m.hub_time += start.elapsed();
                }
            }
        }
        for (id, read) in reads {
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

pub const IDLE_BUDGET: Duration = Duration::from_millis(1);

pub struct IdleSweep {
    pub mode: BackgroundCatchup,
    pub min_wakes: u64,
    pub min_lag: u64,
    queue: VecDeque<SpaceId>,
    queued: BTreeSet<SpaceId>,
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
        }
    }

    pub fn advanced(&mut self, hub: SpaceId, metrics: &mut ExportMetrics, lag: u64) {
        metrics.revisions += 1;
        if self.mode == BackgroundCatchup::Budgeted
            && metrics.hot == 0
            && metrics.parked > 1
            && metrics.wakes >= self.min_wakes
            && lag >= self.min_lag
            && self.queued.insert(hub)
        {
            self.queue.push_back(hub);
        }
    }

    /// Each step runs a bounded unit and releases its space before returning.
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
                self.queued.remove(&hub);
            } else {
                self.queue.push_back(hub);
            }
        }
        Ok(())
    }
}
