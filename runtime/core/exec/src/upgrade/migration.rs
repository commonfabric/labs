//! Bounded scans of every owner visibility class. Live commit reports
//! invalidate destination IDs even when a write moves behind the cursor.

use std::{collections::VecDeque, time::Instant};

use commonfabric_core_store::{
    binding::{Reader, Window},
    image::Cursor,
    log::{EventOutcome, LoggedArgument},
    sequencer::EventOverlay,
};

use super::*;
use cutover::{Stage, Version};
use function::Runner;

struct Scan {
    source: RelationId,
    layer: usize,
    class: u32,
    after: Option<Cursor>,
}

#[derive(Default)]
struct Work {
    sources: BTreeSet<RelationId>,
    indexes: Vec<Index>,
    rewrite: bool,
}

/// A single admission holds the space writer across turns. The host may
/// interleave ordinary batches through submit. Dropping it aborts the build.
pub struct UpgradeEngine<'a, 's> {
    space: &'a mut UpgradeSpace<'s>,
    input: UpgradeCheckInput<'a>,
    event: UpgradeEvent<'a>,
    budget: MigrationTurnBudget,
    plan: UpgradePlan,
    stage: cutover::Background,
    classes: labels::Classes,
    runner: Runner<'a>,
    work: BTreeMap<RelationId, Work>,
    readers: BTreeMap<RelationId, Vec<Reader>>,
    scans: VecDeque<Scan>,
    page: VecDeque<(RelationId, Row)>,
    dirty: BTreeSet<(RelationId, RowId)>,
    written: BTreeSet<(RelationId, RowId)>,
    turns: usize,
    repeated: usize,
    rewritten: usize,
    aborted: bool,
}

impl<'a, 's> UpgradeEngine<'a, 's> {
    pub fn begin(
        space: &'a mut UpgradeSpace<'s>,
        input: UpgradeCheckInput<'a>,
        event: UpgradeEvent<'a>,
        budget: MigrationTurnBudget,
    ) -> Result<Self> {
        let lineage = input.current.header.lineage;
        if !can_upgrade_plan(
            space.home.members(),
            event.actor,
            space.space_id,
            lineage,
            input.candidate,
        ) {
            return Err(Error::Unauthorized);
        }
        if space.hash() != input.current.hash() {
            return Err(Error::StalePlan);
        }
        if space.history().iter().any(|hop| {
            hop.predecessor == input.candidate.hash() && hop.predecessor != hop.successor
        }) {
            return Err(Error::Downgrade);
        }
        let plan = verify_upgrade(&input).map_err(Error::Rejected)?;
        space.require_bindings(&input)?;
        // A single-lineage input cannot simultaneously replace a consumer.
        for contract in input.consumers {
            if input.upgraded_consumers.contains(&contract.consumer)
                && !contract.accepts(input.candidate)
            {
                return Err(Error::Rejected(UpgradeRejection::ConsumerContractBroken(
                    contract.consumer,
                )));
            }
        }
        let runner = Runner::new(&input, space.home)?;
        let mut classes = space.classes.clone();
        classes.defaults(input.candidate)?;
        let mut work = BTreeMap::<RelationId, Work>::new();
        for change in &plan.changes {
            let r = match change.target {
                Target::Relation(r) | Target::Existence(r) | Target::Field(r, _) => r,
                Target::Index(r, id) => {
                    if change.change == Change::BuildIndexInBackground
                        && !matches!(
                            input.candidate.relations[&r].indexes[&id],
                            IndexDef::Ordered { .. } | IndexDef::Owner | IndexDef::Inverse { .. }
                        )
                    {
                        return Err(Error::UnsupportedIndex(change.target));
                    }
                    r
                }
            };
            if change.row_work() != RowWork::NoRowRewrite {
                work.entry(r).or_default().rewrite = true;
            } else if matches!(
                change.change,
                Change::BuildIndexInBackground | Change::AddedRelation
            ) {
                work.entry(r).or_default();
            }
        }
        let stage = Stage::create(space.home, &event, input.candidate)?;
        let mut scans = VecDeque::new();
        let mut readers = BTreeMap::new();
        for (&r, job) in &mut work {
            job.indexes = stage.store.indexes(space.key(r))?;
            if input.current.relations.contains_key(&r) {
                job.sources.insert(r);
            }
            for (dest, mapping) in &input.migrations {
                if dest.relation == r {
                    job.sources
                        .extend(mapping.inputs.iter().map(|f| f.relation));
                }
            }
            for &source in &job.sources {
                if let std::collections::btree_map::Entry::Vacant(entry) = readers.entry(source) {
                    let mut group = vec![];
                    let base = space.storage(source)?;
                    for store in space.layers(source).chain([base]) {
                        let mut reader = store.reader()?;
                        for class in reader
                            .read(|s| s.live_classes(space.key(source), Index::Owner, i64::MIN))?
                        {
                            scans.push_back(Scan {
                                source,
                                layer: group.len(),
                                class,
                                after: None,
                            });
                        }
                        group.push(reader);
                    }
                    entry.insert(group);
                }
            }
        }
        Ok(Self {
            space,
            input,
            event,
            budget,
            plan,
            stage: cutover::Background::start(stage)?,
            classes,
            runner,
            work,
            readers,
            scans,
            page: VecDeque::new(),
            dirty: BTreeSet::new(),
            written: BTreeSet::new(),
            turns: 0,
            repeated: 0,
            rewritten: 0,
            aborted: false,
        })
    }

    pub(crate) fn changes(&self) -> &[SchemaChange] {
        &self.plan.changes
    }

    pub fn space(&self) -> &UpgradeSpace<'s> {
        self.space
    }

    pub fn submit(
        &mut self,
        relation: RelationId,
        events: Vec<QueuedEvent>,
        handler: &mut impl BatchHandler,
        options: BatchOptions<'_>,
    ) -> Result<BatchReport> {
        let report = self.space.submit(relation, events, handler, options)?;
        for (key, id) in &report.changed {
            for (&dest, job) in &self.work {
                if job.sources.contains(&key.relation) {
                    self.dirty.insert((dest, *id));
                }
            }
        }
        Ok(report)
    }

    pub fn turns_run(&self) -> usize {
        self.turns
    }

    pub fn dirty_rows(&self) -> usize {
        self.dirty.len()
    }

    pub fn ready(&self) -> bool {
        !self.aborted
            && self.scans.is_empty()
            && self.page.is_empty()
            && self.dirty.len() <= self.budget.cutover_bound
    }

    /// Waits for the last private sync when the host has no live event to run.
    pub fn wait_for_batch(&mut self) -> Result<()> {
        self.stage.available(true).map(|_| ())
    }

    /// Yields on an outstanding sync or after the time or row budget.
    /// One verified invocation is indivisible.
    pub fn turn(&mut self) -> Result<()> {
        if self.aborted {
            return Err(Error::Aborted);
        }
        if self.ready() || !self.stage.available(false)? {
            return Ok(());
        }
        self.aborted = true;
        self.batch(false)?;
        self.aborted = false;
        Ok(())
    }

    fn batch(&mut self, final_turn: bool) -> Result<()> {
        let start = Instant::now();
        let limit = self.budget.max_rows.max(1);
        let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
        let mut ids = Vec::new();
        for _ in 0..limit {
            if self.page.is_empty()
                && let Some(scan) = self.scans.front_mut()
            {
                let key = self.space.key(scan.source);
                let rows = self.readers.get_mut(&scan.source).unwrap()[scan.layer].read(|s| {
                    s.ordered_page(
                        key,
                        Window {
                            index: Index::Owner,
                            class: scan.class,
                            prefix: &[],
                            reverse: false,
                            limit,
                        },
                        scan.after.as_ref(),
                    )
                })?;
                let last = rows.len() < limit as usize;
                for (_, cursor, row) in rows {
                    scan.after = Some(cursor);
                    self.page.push_back((scan.source, row));
                }
                if last {
                    self.scans.pop_front();
                }
                if self.page.is_empty() {
                    break;
                }
            }
            if let Some((source, row)) = self.page.pop_front() {
                let jobs: Vec<_> = self
                    .work
                    .iter()
                    .filter_map(|(&dest, job)| job.sources.contains(&source).then_some(dest))
                    .collect();
                for dest in jobs {
                    if self.written.contains(&(dest, row.id)) {
                        continue;
                    }
                    self.migrate(dest, row.id, Some((source, &row)), &mut overlay)?;
                    ids.push((dest, row.id));
                }
            } else if (final_turn || self.dirty.len() > self.budget.cutover_bound)
                && let Some((dest, id)) = self.dirty.pop_first()
            {
                if self.written.contains(&(dest, id)) {
                    self.repeated += 1;
                }
                self.migrate(dest, id, None, &mut overlay)?;
                ids.push((dest, id));
            } else {
                break;
            }
            if !final_turn && start.elapsed() >= self.budget.duration {
                break;
            }
        }
        if ids.is_empty() {
            return Ok(());
        }

        let event = QueuedEvent {
            ingress: self.turns as u64 + 1,
            principal: self.event.actor.0,
            target: b"CF/migration/1".to_vec(),
            retry_key: None,
            plan_hash: self.input.candidate.hash().0,
            arguments: ids
                .into_iter()
                .map(|(r, id)| {
                    let mut value = r.0.to_be_bytes().to_vec();
                    value.extend(id);
                    LoggedArgument { value, label: 0 }
                })
                .collect(),
            evidence: Some(self.input.current.hash().0.to_vec()),
            admitted_at_ms: self.event.now_ms,
            random_seed: [0; 32],
        };
        self.stage.enqueue(event, overlay)?;
        self.turns += 1;
        Ok(())
    }

    // Split maps one identity into multiple destinations. Merge joins the
    // same identity across sources, rejecting missing or conflicting owners.
    fn migrate(
        &mut self,
        dest: RelationId,
        id: RowId,
        scanned: Option<(RelationId, &Row)>,
        overlay: &mut EventOverlay,
    ) -> Result<()> {
        let job = &self.work[&dest];
        let mut sources = BTreeMap::new();
        for &source in &job.sources {
            let key = self.space.key(source);
            let readers = self.readers.get_mut(&source).unwrap();
            let row = if readers.len() > 1 {
                self.space.row(source, id)?
            } else {
                match scanned {
                    Some((r, row)) if r == source => Some(row.clone()),
                    _ => readers[0].read(|s| s.get(key, &id))?,
                }
            };
            if let Some(mut row) = row {
                self.classes.project(self.input.current, source, &mut row)?;
                sources.insert(source, row);
            }
        }
        let key = self.space.key(dest);
        if sources.is_empty() {
            if self.written.remove(&(dest, id)) {
                if job.rewrite {
                    self.rewritten -= 1;
                }
                overlay.deletes.push((key, id));
            }
            return Ok(());
        }
        if sources.len() != job.sources.len() {
            return Err(Error::IncompatibleRows(id));
        }
        let mut row = sources
            .get(&dest)
            .unwrap_or(sources.first_key_value().unwrap().1)
            .clone();
        if !sources.contains_key(&dest) {
            row.fields.clear();
            row.field_labels.clear();
            row.reference_labels.clear();
            row.visibility.clear();
            row.labels.derived = self.classes.restrict(0, row.labels.derived)?;
            row.labels.existence = self.classes.restrict(0, row.labels.existence)?;
            row.labels.link = self.classes.restrict(0, row.labels.link)?;
        }
        for (&source, other) in &sources {
            if (
                row.owner,
                row.partition,
                row.issuer,
                row.occurrence.as_ref(),
            ) != (
                other.owner,
                other.partition,
                other.issuer,
                other.occurrence.as_ref(),
            ) {
                return Err(Error::IncompatibleRows(id));
            }
            row.expiry = row.expiry.into_iter().chain(other.expiry).min();
            row.labels.existence = self
                .classes
                .restrict(row.labels.existence, other.labels.existence)?;
            row.labels.declared = self
                .classes
                .restrict(row.labels.declared, other.labels.declared)?;
            if source != dest {
                self.classes
                    .keep_existence(self.input.current, source, &mut row)?;
            }
        }
        for field in self.input.migrations.keys().filter(|f| f.relation == dest) {
            // An attestation to the original bytes cannot certify the new row.
            row.labels.integrity = self.classes.restrict(0, row.labels.integrity)?;
            self.runner
                .transform(&self.input, field, &sources, &mut row, &mut self.classes)?;
        }
        self.classes
            .apply(self.input.candidate, dest, &mut row, &job.indexes)?;
        if self.written.insert((dest, id)) && job.rewrite {
            self.rewritten += 1;
        }
        overlay.upserts.push((key, row));
        Ok(())
    }

    pub fn cutover(mut self) -> Result<UpgradeReport> {
        if self.aborted {
            return Err(Error::Aborted);
        }
        if !self.ready() {
            return Err(Error::Pending);
        }
        let candidate = self.input.candidate;
        if !can_upgrade_plan(
            self.space.home.members(),
            self.event.actor,
            self.space.space_id,
            candidate.header.lineage,
            candidate,
        ) {
            return Err(Error::Unauthorized);
        }
        while !self.dirty.is_empty() {
            self.batch(true)?;
        }
        let old = self.space.installed().source_bundle(self.space.hash())?;
        let same_bundle = old
            .zip(self.event.source)
            .is_some_and(|(a, b)| a.bundle_hash == b.bundle_hash);
        let succession = Succession {
            predecessor: self.space.hash(),
            successor: candidate.hash(),
            same_bundle,
        };
        let maintenance: Vec<_> = self
            .plan
            .changes
            .iter()
            .filter_map(|c| (c.change == Change::RetiredForMaintenance).then_some(c.target))
            .collect();
        let inherited = self
            .plan
            .changes
            .iter()
            .filter_map(|change| match change.target {
                Target::Field(r, _)
                    if !self.work.contains_key(&r)
                        && matches!(
                            change.change,
                            Change::AddedField { .. } | Change::RetiredForMaintenance
                        ) =>
                {
                    Some(r)
                }
                _ => None,
            })
            .collect();
        let version = Version {
            inherited,
            maintenance: maintenance.clone(),
            previous: self.space.generation(),
            link: succession,
            relations: self.work.keys().copied().collect(),
            sites: self
                .plan
                .added_sites
                .union(&self.plan.kept_sites)
                .copied()
                .collect(),
        };
        // An interleaved writer hook can change bindings without touching a row.
        self.space.require_bindings(&self.input)?;
        let cutover_batch = self.space.publish(
            self.stage.finish()?,
            &self.event,
            version,
            candidate,
            self.classes,
        )?;
        Ok(UpgradeReport {
            succession,
            cutover_batch,
            rows_rewritten: self.rewritten,
            turns_run: self.turns,
            re_migrated_rows: self.repeated,
            kept_sites: self.plan.kept_sites,
            added_sites: self.plan.added_sites,
            retired_sites_count: self.plan.retired_sites.len(),
            maintenance,
        })
    }
}
