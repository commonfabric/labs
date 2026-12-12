//! Native access path for a single-consumer scan and its filtering projection.

use super::*;
use commonfabric_core_store::image::SecondaryIndex;
use std::collections::BTreeSet;

mod miss;
use miss::{Input, Scalar, Trace};

type Site = (PlanHash, RelationId, FunctionId, bool);

#[derive(Default)]
pub(crate) struct LookupCache(BTreeMap<Site, Index>);

impl LookupCache {
    pub(crate) fn changed(&mut self, key: &RowKey) {
        for ((_, relation, _, _), index) in &mut self.0 {
            if *relation == key.relation || !index.dependents.positions(key).is_empty() {
                index.dirty.insert(key.clone());
            }
        }
    }
}

struct Entry {
    keys: Vec<(Input, Scalar)>,
    targets: Vec<RowKey>,
    group: usize,
}

/// A position identifies a source row in the exact order of the scan.
/// Reverse postings also cover missing targets of optional resolutions.
struct Index {
    version: Rc<()>,
    sort_cost: u64,
    ids: Vec<Id>,
    positions: BTreeMap<Id, usize>,
    existence: TimedLabel,
    order: Option<TimedLabel>,
    groups: Vec<Trace>,
    members: SecondaryIndex<usize>,
    inputs: BTreeSet<Input>,
    postings: SecondaryIndex<(Input, Scalar)>,
    dependents: SecondaryIndex<RowKey>,
    entries: Vec<Entry>,
    dirty: BTreeSet<RowKey>,
}

impl Index {
    fn build(
        e: &Evaluator<'_>,
        site: Site,
        counts: &mut EvalCounters,
        budget: u64,
    ) -> Option<Self> {
        let (_, relation, function, _) = site;
        let world = e.world;
        let mut rows = Vec::new();
        let mut data = world
            .rows
            .range(RowKey::start(relation)..)
            .take_while(|(k, _)| k.relation == relation)
            .peekable();
        let (first, row) = *data.peek()?;

        let function = &e.plan().functions[function.0 as usize];
        // Bound cold construction by the scan and the minimum predicate work.
        if !function.calls.is_empty()
            || !function.effects.reads.queries.is_empty()
            || !function.effects.reads.inputs.is_empty()
            || !function.effects.context.is_empty()
            || !function.body.instructions.iter().any(|step| {
                matches!(
                    step.operation,
                    Operation::NumberCompare {
                        op: Comparison::Equal,
                        ..
                    } | Operation::IntCompare {
                        op: Comparison::Equal,
                        ..
                    } | Operation::RefEq { .. }
                        | Operation::EnumEq { .. }
                        | Operation::BoolEq { .. }
                        | Operation::If { .. }
                        | Operation::Block { .. }
                )
            })
        {
            return None;
        }
        let minimum = function.body.instructions.len() as u64 + 1;
        for (key, _) in data {
            if rows.len() as u64 >= budget / minimum || rows.len() >= MAX_VALUE_BYTES / 256 {
                return None;
            }
            rows.push(QueryOrder::Scan {
                occurrence: world.row_order.get(key).map(|o| o.0),
                id: key.id,
            });
        }
        let mut fuel = Fuel::new(u64::MAX);
        let sorted = sorted_positions(&rows, &mut fuel, |key| key).ok()?;
        let ids: Vec<_> = sorted
            .into_iter()
            .map(|i| match rows[i] {
                QueryOrder::Scan { id, .. } => id,
                _ => unreachable!(),
            })
            .collect();
        let mut index = Self {
            version: world.row_order.order_version(relation),
            sort_cost: u64::MAX - fuel.remaining(),
            positions: ids.iter().enumerate().map(|(i, &id)| (id, i)).collect(),
            ids,
            existence: row.existence.clone(),
            order: world.row_order.get(first).map(|o| o.1.clone()),
            groups: vec![],
            members: Default::default(),
            inputs: Default::default(),
            postings: Default::default(),
            dependents: Default::default(),
            entries: Vec::with_capacity(rows.len()),
            dirty: Default::default(),
        };
        for i in 0..rows.len() {
            index.update(e, site, i, counts)?;
        }
        (!index.inputs.is_empty()).then_some(index)
    }

    fn update(
        &mut self,
        e: &Evaluator<'_>,
        site: Site,
        i: usize,
        counts: &mut EvalCounters,
    ) -> Option<()> {
        let (_, relation, function, references) = site;
        let key = RowKey {
            relation,
            id: self.ids[i],
        };
        counts.index_rows += 1;
        if e.world.rows.get(&key)?.existence != self.existence
            || e.world.row_order.get(&key).map(|o| &o.1) != self.order.as_ref()
        {
            return None;
        }
        let miss = miss::classify(
            e,
            &e.plan().functions[function.0 as usize],
            &key,
            references,
        )?;
        let group = self
            .groups
            .iter()
            .position(|t| *t == miss.trace)
            .unwrap_or_else(|| {
                self.groups.push(miss.trace);
                self.groups.len() - 1
            });
        // Keep label diversity and the number of probes bounded. Record
        // scans also require identical projection checks for every row.
        if group >= 16 || (!references && group != 0) || miss.keys.len() > 16 {
            return None;
        }
        let entry = Entry {
            keys: miss.keys,
            targets: miss.targets,
            group,
        };
        if i < self.entries.len() {
            let old = std::mem::replace(&mut self.entries[i], entry);
            for key in old.keys {
                self.postings.remove(&key, i);
            }
            for target in old.targets {
                self.dependents.remove(&target, i);
            }
            self.members.remove(&old.group, i);
        } else {
            self.entries.push(entry);
        }
        for key in &self.entries[i].keys {
            self.inputs.insert(key.0.clone());
            self.postings.insert(key.clone(), i);
        }
        for target in &self.entries[i].targets {
            self.dependents.insert(target.clone(), i);
        }
        self.members.insert(group, i);
        Some(())
    }

    fn refresh(&mut self, e: &Evaluator<'_>, site: Site, counts: &mut EvalCounters) -> Option<()> {
        if !Rc::ptr_eq(&self.version, &e.world.row_order.order_version(site.1)) {
            return None;
        }
        let mut updates = BTreeSet::new();
        for key in std::mem::take(&mut self.dirty) {
            if key.relation == site.1 {
                updates.insert(*self.positions.get(&key.id)?);
            }
            updates.extend(self.dependents.positions(&key));
        }
        for i in updates {
            self.update(e, site, i, counts)?;
        }
        Some(())
    }

    fn candidates(
        &self,
        e: &Evaluator<'_>,
        function: FunctionId,
        args: &[Datum],
        labels: &mut LabelDictionary,
    ) -> Option<Vec<usize>> {
        for trace in &self.groups {
            trace.check(e, labels)?;
        }
        let mut hits = Vec::new();
        for input in &self.inputs {
            let value = input.value(e, function, args, labels)?;
            hits.extend_from_slice(
                self.postings
                    .positions(&(input.clone(), Scalar::new(&value)?)),
            );
        }
        hits.sort_unstable();
        hits.dedup();
        Some(hits)
    }
}

impl Read<'_, '_> {
    /// A failed proof or partial budget replays the ordinary nodes in order,
    /// including the exact first fault, its observation and remaining fuel.
    pub(super) fn indexed_filter(
        &mut self,
        query: &QueryDef,
        i: usize,
        relation: RelationId,
        windowed: bool,
        params: &Params<'_>,
    ) -> Option<Rows> {
        let e = self.evaluator;
        if query.row_set_mode != RowSetMode::Strict
            || e.plan().relations[&relation].scope != Scope::PerSpace
            || self.counts.observations.is_some()
            || e.derivations.is_some()
            || !self.unavailable.is_empty()
            || !e.world.reasons.is_empty()
        {
            return None;
        }
        let node = query.nodes.get(i + 1)?;
        let (from, function, arguments, first, project) = match &node.operator {
            Operator::Filter { from, predicate } => (from, *predicate, &[][..], false, false),
            Operator::Project {
                from,
                function,
                filter: true,
                sources,
                arguments,
                first,
            } if sources.is_empty()
                && arguments.iter().all(|a| match a {
                    QueryArgument::Parameter { .. } | QueryArgument::Constant { .. } => true,
                    QueryArgument::Compute { function }
                    | QueryArgument::ComputeWithParameter { function, .. } => {
                        e.plan().functions[function.0 as usize].effects == EffectSummary::default()
                    }
                    _ => false,
                }) =>
            {
                (from, *function, arguments.as_slice(), *first, true)
            }
            _ => return None,
        };
        if from.node.0 as usize != i
            || e.plan().functions[function.0 as usize].kind != FunctionKind::Pure
        {
            return None;
        }
        let references = matches!(
            e.plan().types[from.row_type.0 as usize],
            TypeDef::Reference {
                kind: RefKind::RowRef { .. }
            }
        );
        // A refused relation must reveal no cardinality, even in the cold
        // build counters. The scan still observes membership in program order.
        let membership = cfc::membership(e.world, relation, self.labels).ok()?;
        if !self
            .labels
            .can_access_id(e.session.clearance(), &membership)
            .ok()?
        {
            return None;
        }
        let site = (e.plan.hash(), relation, function, references);
        let mut cache = e.world.rows.cache.try_borrow_mut().ok()?;
        if cache
            .0
            .get_mut(&site)
            .is_none_or(|index| index.refresh(e, site, self.counts).is_none())
        {
            cache.0.remove(&site);
            if cache.0.len() >= 32 {
                cache.0.pop_first();
            }
            cache.0.insert(
                site,
                Index::build(e, site, self.counts, self.fuel.remaining())?,
            );
        }
        let index = &cache.0[&site];
        let n = index.ids.len();
        if !windowed && n > MAX_ELEMENTS {
            return None;
        }
        let before = (
            self.observation.clone(),
            self.counts.clone(),
            self.fuel.remaining(),
            self.row_bytes,
        );
        let result = self.probe(index, site, params, arguments, first, project);
        if result.is_none() {
            self.observation = before.0;
            *self.counts = before.1;
            self.fuel = Fuel::new(before.2);
            self.row_bytes = before.3;
        }
        result
    }

    /// Charges the whole logical scan. Within an eligible index every row has
    /// identical existence and order labels. Materialized records additionally
    /// have fixed-width scalar slots with identical projection labels.
    fn probe(
        &mut self,
        index: &Index,
        site: Site,
        params: &Params<'_>,
        arguments: &[QueryArgument],
        first: bool,
        project: bool,
    ) -> Option<Rows> {
        let n = index.ids.len();
        self.existence(site.1).ok()?;
        let fuel = self.fuel.remaining();
        let sample = self.index_row(index, site.1, site.3, 0).ok()?;
        let cost = fuel - self.fuel.remaining();
        self.fuel
            .charge(
                cost.checked_mul(n as u64 - 1)?
                    .checked_add(index.sort_cost)?,
            )
            .ok()?;
        self.reserve_rows(&sample, n).ok()?;
        self.charge(n + 1).ok()?;
        let (args, _) = self.query_arguments(&[], &[], arguments, params).ok()?;
        let hits = index.candidates(self.evaluator, site.2, &args, self.labels)?;
        let scan_label = sample.record.label.clone();
        let mut output = vec![];
        let mut cursor = 0;
        let mut costs: Vec<Option<(u64, u64)>> = vec![None; index.groups.len()];
        for hit in hits.into_iter().chain([n]) {
            // Each gap consists entirely of misses. Run the first of each
            // class in encounter order until observations stabilize.
            while cursor < hit {
                let mut next = hit;
                for (group, cost) in costs.iter().enumerate() {
                    if cost.is_none() {
                        let members = index.members.positions(&group);
                        if let Some(&at) = members.get(members.partition_point(|p| *p < cursor)) {
                            next = next.min(at);
                        }
                    }
                }
                if next > cursor {
                    for (group, cost) in costs.iter().enumerate() {
                        if let Some((cost, steps)) = cost {
                            let members = index.members.positions(&group);
                            let count = members.partition_point(|p| *p < next)
                                - members.partition_point(|p| *p < cursor);
                            let total = cost.checked_mul(count as u64)?;
                            self.fuel.charge(total).ok()?;
                            self.counts.function_steps += steps.checked_mul(count as u64)?;
                        }
                    }
                    cursor = next;
                    continue;
                }
                let branch = self.observation.clone();
                let fuel = self.fuel.remaining();
                let steps = self.counts.function_steps;
                let row = self.materialize(index, site, cursor, &scan_label, &sample)?;
                if self.filter_row(site.2, &args, project, &row).ok()? {
                    return None;
                }
                if self.observation == branch {
                    costs[index.entries[cursor].group] = Some((
                        fuel - self.fuel.remaining(),
                        self.counts.function_steps - steps,
                    ));
                } else {
                    costs.fill(None);
                }
                cursor += 1;
            }
            if hit == n {
                break;
            }
            let branch = self.observation.clone();
            let row = self.materialize(index, site, hit, &scan_label, &sample)?;
            if self.filter_row(site.2, &args, project, &row).ok()? {
                self.push_row(&mut output, row).ok()?;
                if first {
                    break;
                }
            }
            if self.observation != branch {
                costs.fill(None);
            }
            cursor = hit + 1;
        }
        Some(output)
    }

    fn index_row(
        &mut self,
        index: &Index,
        relation: RelationId,
        references: bool,
        i: usize,
    ) -> Result<OutputRow, Refusal> {
        self.counts.rows_scanned += 1;
        self.charge(1)?;
        let key = RowKey {
            relation,
            id: index.ids[i],
        };
        self.scan_row(&key, &self.evaluator.world.rows[&key], references)
    }

    fn materialize(
        &mut self,
        index: &Index,
        site: Site,
        i: usize,
        scan_label: &TimedLabel,
        sample: &OutputRow,
    ) -> Option<OutputRow> {
        if i == 0 {
            return Some(sample.clone());
        }
        let branch = std::mem::replace(&mut self.observation, scan_label.clone());
        let fuel = std::mem::replace(&mut self.fuel, Fuel::new(u64::MAX));
        let row = self.index_row(index, site.1, site.3, i).ok()?;
        self.observation = branch;
        self.fuel = fuel;
        Some(row)
    }

    fn filter_row(
        &mut self,
        function: FunctionId,
        args: &[Datum],
        project: bool,
        row: &OutputRow,
    ) -> Result<bool, Refusal> {
        if !project {
            return self.predicate(function, row);
        }
        Ok(self.project_row(function, args, &[], true, row)?.is_some())
    }
}
