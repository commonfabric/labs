//! Native access path for a single-consumer scan and its filtering projection.

use super::*;
use commonfabric_core_store::image::SecondaryIndex;
use std::collections::{BTreeSet, btree_map};

mod miss;
use miss::{Absent, Input, Scalar, Trace};

/// One use of a predicate over a collection. The rows that it can keep
/// depend on which of its optional arguments are absent.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct Site {
    plan: PlanHash,
    relation: RelationId,
    function: FunctionId,
    /// The predicate takes a reference to a row, and not a copy of its fields.
    references: bool,
    absent: Absent,
}

#[derive(Default)]
pub(crate) struct LookupCache(BTreeMap<Site, Index>);

impl LookupCache {
    pub(crate) fn estimated_bytes(&self) -> usize {
        self.0
            .values()
            .map(|index| {
                index.ids.capacity() * size_of::<Id>()
                    + index.positions.capacity() * size_of::<usize>()
                    + index.entries.capacity() * size_of::<Entry>()
                    + index.entry_bytes
                    + index.members.estimated_bytes()
                    + index.postings.estimated_bytes()
                    + index.dependents.estimated_bytes()
                    + index.widths.capacity() * size_of::<u32>()
                    + index.inputs.len() * size_of::<(Input, usize)>()
                    + index.groups.capacity() * size_of::<Trace>()
                    + index.groups.iter().map(Trace::heap_bytes).sum::<usize>()
                    + 64 * index.dirty.len()
            })
            .sum()
    }

    pub(crate) fn changed(&mut self, key: &RowKey) {
        for (site, index) in &mut self.0 {
            if site.relation == key.relation || !index.dependents.positions(key).is_empty() {
                index.dirty.insert(key.clone());
            }
        }
    }
}

struct Entry {
    keys: Box<[(Input, Scalar)]>,
    targets: Box<[RowKey]>,
    group: Option<usize>,
}

impl Entry {
    fn heap_bytes(&self) -> usize {
        size_of_val(&*self.keys) + size_of_val(&*self.targets)
    }
}

/// Charges each operand pair and its two Rc counters. Shared subtrees
/// are conservatively charged once per occurrence in the bounded tree.
fn input_heap_bytes(input: &Input) -> usize {
    match input {
        Input::Argument(_) | Input::Literal(_) => 0,
        Input::Arithmetic(_, operands) => {
            size_of::<(Input, Input)>()
                + 2 * size_of::<usize>()
                + input_heap_bytes(&operands.0)
                + input_heap_bytes(&operands.1)
        }
    }
}

fn versions(world: &crate::World) -> [Rc<()>; 8] {
    [
        world.positions.version(),
        world.tombstones.version(),
        world.omitted.version(),
        world.field_labels.version(),
        world.existence.version(),
        world.policies.version(),
        world.integrity.version(),
        world.scoped_fields.version(),
    ]
}

/// A position identifies a source row in the exact order of the scan.
/// Reverse postings also cover missing targets of optional resolutions.
struct Index {
    metadata: [Rc<()>; 8],
    version: Rc<()>,
    sort_cost: u64,
    ids: Vec<Id>,
    // Scan positions in ascending ID order, the inverse of the sort.
    positions: Vec<usize>,
    existence: TimedLabel,
    order: Option<TimedLabel>,
    groups: Vec<Trace>,
    // The rows that miss with each trace. Those without a trace are always
    // tested.
    members: SecondaryIndex<Option<usize>>,
    // Each input owns one operand tree shared by all its row keys and
    // posting buckets. Count row keys, including duplicates within a row.
    inputs: BTreeMap<Input, usize>,
    postings: SecondaryIndex<(Input, Scalar)>,
    dependents: SecondaryIndex<RowKey>,
    entries: Vec<Entry>,
    // What each row's miss charges for the length of its texts.
    widths: Vec<u32>,
    // Maintain the total on refresh so cache admission stays independent of row count.
    entry_bytes: usize,
    dirty: BTreeSet<RowKey>,
}

impl Index {
    fn build(
        e: &Evaluator<'_>,
        site: Site,
        counts: &mut EvalCounters,
        budget: u64,
    ) -> Option<Self> {
        let relation = site.relation;
        let world = e.world;
        let mut rows = Vec::new();
        let mut data = world
            .rows
            .range(RowKey::start(relation)..)
            .take_while(|(k, _)| k.relation == relation)
            .peekable();
        let (first, row) = *data.peek()?;

        let function = &e.plan().functions[site.function.0 as usize];
        // Bound cold construction by the scan and the minimum predicate work.
        if !function.calls.is_empty()
            || !function.effects.reads.queries.is_empty()
            || !function.effects.reads.inputs.is_empty()
            || !function.effects.context.is_empty()
        {
            return None;
        }
        let mut scratch = miss::Scratch::default();
        miss::classify(e, function, first, row, site, &mut scratch)?;
        if scratch.miss.hopeless {
            return None;
        }
        let minimum = function.body.instructions.len() as u64 + 1;
        let mut orders = world.row_order.range(RowKey::start(relation)..).peekable();
        let order = world.row_order.get(first).map(|o| o.1.clone());
        for (key, source) in data {
            if rows.len() as u64 >= budget / minimum || rows.len() >= MAX_VALUE_BYTES / 256 {
                return None;
            }
            // Merge the two ID-ordered ranges once, including sparse orders.
            if orders.peek().is_some_and(|(k, _)| *k < key) {
                orders = world.row_order.range(key.clone()..).peekable();
            }
            let position = orders.next_if(|(k, _)| *k == key).map(|(_, p)| p);
            if source.existence != row.existence || position.map(|p| &p.1) != order.as_ref() {
                return None;
            }
            rows.push((
                QueryOrder::Scan {
                    occurrence: position.map(|p| p.0),
                    id: key.id,
                },
                key,
                source,
            ));
        }
        let mut fuel = Fuel::new(u64::MAX);
        let sorted = sorted_positions(&rows, &mut fuel, |r| &r.0).ok()?;
        let mut index = Self {
            metadata: versions(world),
            version: world.row_order.order_version(relation),
            sort_cost: u64::MAX - fuel.remaining(),
            positions: vec![0; rows.len()],
            ids: Vec::with_capacity(rows.len()),
            existence: row.existence.clone(),
            order,
            groups: vec![],
            members: Default::default(),
            inputs: Default::default(),
            postings: Default::default(),
            dependents: Default::default(),
            entries: Vec::with_capacity(rows.len()),
            widths: Vec::with_capacity(rows.len()),
            entry_bytes: 0,
            dirty: Default::default(),
        };
        for (i, original) in sorted.into_iter().enumerate() {
            let (_, key, source) = rows[original];
            index.positions[original] = i;
            index.ids.push(key.id);
            counts.index_rows += 1;
            miss::classify(e, function, key, source, site, &mut scratch)?;
            index.record(i, &scratch.miss, &mut scratch.trace, site.references)?;
        }
        Some(index)
    }

    fn record(
        &mut self,
        i: usize,
        miss: &miss::Miss,
        trace: &mut Trace,
        references: bool,
    ) -> Option<()> {
        // Record scans require identical projection checks for every row.
        if !references && (miss.kept || self.groups.first().is_some_and(|t| t != trace)) {
            return None;
        }
        // Keep label diversity and the number of probes bounded.
        let group = if miss.kept || miss.keys.len() > 16 {
            None
        } else if let Some(group) = self.groups.iter().position(|t| t == trace) {
            Some(group)
        } else if self.groups.len() < 16 {
            self.groups.push(std::mem::take(trace));
            Some(self.groups.len() - 1)
        } else {
            None
        };
        // A linked equality retains one key and one target per row. Keep
        // spare capacity in the shared scan buffers alone.
        let entry = Entry {
            keys: Box::from(group.map_or(&[][..], |_| miss.keys.as_slice())),
            targets: Box::from(miss.targets.as_slice()),
            group,
        };
        self.entry_bytes += entry.heap_bytes();
        if i < self.entries.len() {
            let old = std::mem::replace(&mut self.entries[i], entry);
            self.entry_bytes -= old.heap_bytes();
            for key in old.keys {
                self.postings.remove(&key, i);
                let count = self.inputs.get_mut(&key.0).unwrap();
                *count -= 1;
                if *count == 0 {
                    self.inputs.remove(&key.0);
                    self.entry_bytes -= input_heap_bytes(&key.0);
                }
            }
            for target in old.targets {
                self.dependents.remove(&target, i);
            }
            self.members.remove(&old.group, i);
            self.widths[i] = miss.width;
        } else {
            self.entries.push(entry);
            self.widths.push(miss.width);
        }
        for key in &mut self.entries[i].keys {
            match self.inputs.entry(key.0.clone()) {
                btree_map::Entry::Vacant(bucket) => {
                    self.entry_bytes += input_heap_bytes(bucket.key());
                    bucket.insert(1);
                }
                btree_map::Entry::Occupied(mut bucket) => {
                    key.0 = bucket.key().clone();
                    *bucket.get_mut() += 1;
                }
            }
            self.postings.insert(key.clone(), i);
        }
        for target in &self.entries[i].targets {
            self.dependents.insert(target.clone(), i);
        }
        self.members.insert(group, i);
        Some(())
    }

    fn refresh(&mut self, e: &Evaluator<'_>, site: Site, counts: &mut EvalCounters) -> Option<()> {
        if self
            .metadata
            .iter()
            .zip(versions(e.world))
            .any(|(a, b)| !Rc::ptr_eq(a, &b))
            || !Rc::ptr_eq(
                &self.version,
                &e.world.row_order.order_version(site.relation),
            )
        {
            return None;
        }
        let mut updates = BTreeSet::new();
        for key in std::mem::take(&mut self.dirty) {
            if key.relation == site.relation {
                let at = self
                    .positions
                    .binary_search_by_key(&key.id, |&i| self.ids[i])
                    .ok()?;
                updates.insert(self.positions[at]);
            }
            updates.extend(self.dependents.positions(&key));
        }
        let mut scratch = miss::Scratch::default();
        for i in updates {
            let key = RowKey {
                relation: site.relation,
                id: self.ids[i],
            };
            counts.index_rows += 1;
            let source = e.world.rows.get(&key)?;
            if source.existence != self.existence
                || e.world.row_order.get(&key).map(|o| &o.1) != self.order.as_ref()
            {
                return None;
            }
            let function = &e.plan().functions[site.function.0 as usize];
            miss::classify(e, function, &key, source, site, &mut scratch)?;
            self.record(i, &scratch.miss, &mut scratch.trace, site.references)?;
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
        let mut hits = self.members.positions(&None).to_vec();
        for input in self.inputs.keys() {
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
    /// A scalar predicate over captures has the same outcome on every
    /// reference. A public class stream proves that skipping the rest cannot
    /// hide a membership or occurrence label.
    fn rejects_all(
        &mut self,
        site: Site,
        params: &Params<'_>,
        arguments: &[QueryArgument],
    ) -> Option<()> {
        let e = self.evaluator;
        let mount = e.mounted?;
        let id = mount.query;
        let access = mount.access;
        let source = access.source;
        let Site {
            relation, function, ..
        } = site;
        if !site.references
            || !e.world.positions.is_empty()
            || !e.world.references.is_empty()
            || e.plan.interface.listing_reads.contains_key(&id)
            || access.classes.get(&0) != Some(&self.labels.public())
            || self.queries.as_slice() != [id]
            || source.relation().lineage != e.plan.header.lineage
            || source.relation().relation != relation
        {
            return None;
        }
        let body = &e.plan.functions[function.0 as usize].body;
        let row = ValueId(arguments.len() as u32);
        if !crate::client::views::unused_outside_copy(body, row, None)
            || e.plan.functions[function.0 as usize].effects != EffectSummary::default()
        {
            return None;
        }
        let index = commonfabric_core_store::schema::Index::Owner;
        let now = e.session.event_time();
        let classes = mount.classes(index, now)?;
        if classes != [0] {
            return None;
        }
        self.existence(relation).ok()?;
        self.observe(&self.labels.public()).ok()?;
        let mut args = Vec::new();
        let guarded = self.append_arguments(&mut args, arguments, params).ok()?;
        // The last formal cannot be read, including through a nested arm.
        let row = OutputRow {
            id: Id::from_bytes([0; 32]),
            record: Datum::new(
                Value::Reference(Reference::Row(RowKey::start(relation))),
                self.observation.clone(),
            ),
            order: ordinal(0),
        };
        let rejects = |read: &mut Self| {
            let row = read.for_row(|read| {
                read.project_row(function, &args, &guarded, true, &row, Default::default())
            });
            row.ok()?.is_none().then_some(())
        };
        rejects(self)?;
        // Repeat under the joined observation to measure the steady cost.
        let observed = self.observation.clone();
        let fuel = self.fuel.remaining();
        rejects(self)?;
        if observed != self.observation {
            return None;
        }
        let cost = fuel - self.fuel.remaining();
        self.cover_scan(relation, 1, cost + 2, 1).ok()
    }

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
        let site = Site {
            plan: e.plan.hash(),
            relation,
            function,
            references,
            absent: Absent::new(arguments, params),
        };
        if i == 0 && project && e.mounted.is_some() {
            let start = self.mark();
            // A nested collection read shares its caller's scan allowance.
            let saved_omitted_fuel = self.omitted_fuel;
            if self.rejects_all(site, params, arguments).is_some() {
                return Some(vec![]);
            }
            self.omitted_fuel = saved_omitted_fuel;
            self.rewind(start);
        }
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
        // References travel as a scan, which has no array bound.
        if !windowed && !references && n > MAX_ELEMENTS {
            return None;
        }
        let start = self.mark();
        let result = self.probe(index, site, params, arguments, first, project);
        if result.is_none() {
            self.rewind(start);
        }
        result
    }

    /// Charges the whole logical scan. Within an eligible index every row has
    /// identical existence and order labels. Materialized records additionally
    /// have fixed-width scalar slots with identical projection labels. A
    /// skipped row costs what a row of its class cost, with the length of its
    /// own texts in place of that row's.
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
        self.existence(site.relation).ok()?;
        let fuel = self.fuel.remaining();
        let sample = self.for_row(|read| read.index_row(index, site, 0)).ok()?;
        let cost = fuel - self.fuel.remaining();
        self.fuel
            .charge(
                cost.checked_mul(n as u64 - 1)?
                    .checked_add(index.sort_cost)?,
            )
            .ok()?;
        self.reserve_rows(&sample, n).ok()?;
        self.charge(n + 1).ok()?;
        let mut args = Vec::new();
        self.append_arguments(&mut args, arguments, params).ok()?;
        let hits = index.candidates(self.evaluator, site.function, &args, self.labels)?;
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
                        let members = index.members.positions(&Some(group));
                        if let Some(&at) = members.get(members.partition_point(|p| *p < cursor)) {
                            next = next.min(at);
                        }
                    }
                }
                if next > cursor {
                    for (group, cost) in costs.iter().enumerate() {
                        if let Some((cost, steps)) = cost {
                            let members = index.members.positions(&Some(group));
                            let count = members.partition_point(|p| *p < next)
                                - members.partition_point(|p| *p < cursor);
                            let total = cost.checked_mul(count as u64)?;
                            self.fuel.charge(total).ok()?;
                            self.counts.function_steps += steps.checked_mul(count as u64)?;
                        }
                    }
                    let widths = index.widths[cursor..next].iter();
                    let widths = widths.map(|&w| u64::from(w)).sum();
                    self.fuel.charge(widths).ok()?;
                    self.counts.function_steps += widths;
                    cursor = next;
                    continue;
                }
                let branch = (self.observation.clone(), self.shared.clone());
                let fuel = self.fuel.remaining();
                let steps = self.counts.function_steps;
                let mut row = self.materialize(index, site, cursor, &scan_label, &sample)?;
                if self
                    .filter_row(site.function, &args, project, first, &mut row)
                    .ok()?
                {
                    return None;
                }
                if (&self.observation, &self.shared) == (&branch.0, &branch.1) {
                    let width = u64::from(index.widths[cursor]);
                    costs[index.entries[cursor].group?] = Some((
                        fuel - self.fuel.remaining() - width,
                        self.counts.function_steps - steps - width,
                    ));
                } else {
                    costs.fill(None);
                }
                cursor += 1;
            }
            if hit == n {
                break;
            }
            let branch = (self.observation.clone(), self.shared.clone());
            let mut row = self.materialize(index, site, hit, &scan_label, &sample)?;
            if self
                .filter_row(site.function, &args, project, first, &mut row)
                .ok()?
            {
                self.push_row(&mut output, row).ok()?;
                if first {
                    break;
                }
            }
            if (&self.observation, &self.shared) != (&branch.0, &branch.1) {
                costs.fill(None);
            }
            cursor = hit + 1;
        }
        Some(output)
    }

    fn index_row(&mut self, index: &Index, site: Site, i: usize) -> Result<OutputRow, Refusal> {
        self.counts.rows_scanned += 1;
        self.charge(1)?;
        let key = RowKey {
            relation: site.relation,
            id: index.ids[i],
        };
        self.scan_row(&key, &self.evaluator.world.rows[&key], site.references)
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
        let observation = self.observation.clone();
        let fuel = std::mem::replace(&mut self.fuel, Fuel::new(u64::MAX));
        let row = self.for_row(|read| {
            read.shared.clone_from(scan_label);
            read.index_row(index, site, i)
        });
        let row = row.ok()?;
        self.observation = observation;
        self.fuel = fuel;
        Some(row)
    }

    /// Tests one row and labels it as `transform` does.
    fn filter_row(
        &mut self,
        function: FunctionId,
        args: &[Datum],
        project: bool,
        first: bool,
        row: &mut OutputRow,
    ) -> Result<bool, Refusal> {
        let shared = self.shared.clone();
        self.depend(&row.record.label)?;
        let kept = if project {
            self.project_row(function, args, &[], true, row, Default::default())?
                .is_some()
        } else {
            self.predicate(function, row)?
        };
        row.record.label = cfc::join(self.labels, &self.shared, &row.record.label)?;
        if !first {
            self.shared = shared;
        }
        Ok(kept)
    }
}

#[cfg(test)]
fn empty_index(world: &crate::World, relation: RelationId) -> Index {
    Index {
        metadata: versions(world),
        version: world.row_order.order_version(relation),
        sort_cost: 0,
        ids: vec![],
        positions: vec![],
        existence: LabelDictionary::new().public(),
        order: None,
        groups: vec![],
        members: Default::default(),
        inputs: Default::default(),
        postings: Default::default(),
        dependents: Default::default(),
        entries: vec![],
        widths: vec![],
        entry_bytes: 0,
        dirty: Default::default(),
    }
}

#[test]
fn projection_bytes_charge_arithmetic_operands_until_the_last_posting_is_removed() {
    let mut world = crate::World::default();
    let relation = RelationId(0);
    let site = Site {
        plan: PlanHash([0; 32]),
        relation,
        function: FunctionId(0),
        references: true,
        absent: Absent::new(&[], &Default::default()),
    };
    let empty = world.projection_bytes();
    let index = empty_index(&world, relation);
    world.rows.cache.borrow_mut().0.insert(site, index);
    let record = |world: &crate::World, i, input, value| {
        let miss = miss::Miss {
            keys: vec![(input, Scalar::Int(value))],
            targets: vec![],
            ..Default::default()
        };
        let mut cache = world.rows.cache.borrow_mut();
        let index = cache.0.get_mut(&site).unwrap();
        index.record(i, &miss, &mut Trace::default(), true).unwrap();
    };
    let record_arithmetic = |world: &crate::World, i, value| {
        let left = Input::Arithmetic(
            0,
            Rc::new((Input::Argument(0), Input::Literal(ConstantId(0)))),
        );
        let operands = Rc::new((left, Input::Argument(1)));
        let tree = Rc::downgrade(&operands);
        record(world, i, Input::Arithmetic(1, operands), value);
        tree
    };
    for i in 0..3 {
        record(&world, i, Input::Argument(0), 1);
    }
    let baseline = world.projection_bytes();
    let original = record_arithmetic(&world, 0, 1);
    let charged = world.projection_bytes();

    // Replace the original owner while another row keeps the posting live.
    let duplicate = record_arithmetic(&world, 2, 1);
    assert!(duplicate.upgrade().is_none());
    assert_eq!(world.projection_bytes(), charged);
    record(&world, 0, Input::Argument(0), 1);
    assert!(original.upgrade().is_some());
    assert_eq!(world.projection_bytes(), charged);

    // A second scalar keeps the input live after the first bucket empties.
    let duplicate = record_arithmetic(&world, 0, 2);
    assert!(duplicate.upgrade().is_none());
    record(&world, 2, Input::Argument(0), 1);
    assert!(original.upgrade().is_some());
    assert_eq!(world.projection_bytes(), charged);
    record(&world, 0, Input::Argument(0), 1);
    assert!(original.upgrade().is_none());
    assert_eq!(world.projection_bytes(), baseline);

    // An argument creates the same buckets without an operand tree.
    record(&world, 0, Input::Argument(1), 1);
    let node = size_of::<(Input, Input)>() + 2 * size_of::<usize>();
    assert_eq!(charged, world.projection_bytes() + 2 * node);
    let retained = record_arithmetic(&world, 0, 1);
    world.rows.cache.borrow_mut().0.remove(&site);
    assert!(retained.upgrade().is_none());
    assert_eq!(world.projection_bytes(), empty);
}

#[test]
fn projection_bytes_charge_repeated_link_buffers_and_reverse_postings() {
    let mut world = crate::World::default();
    let relation = RelationId(0);
    let site = Site {
        plan: PlanHash([0; 32]),
        relation,
        function: FunctionId(0),
        references: true,
        absent: Absent::new(&[], &Default::default()),
    };
    let mut index = empty_index(&world, relation);
    let target = RowKey {
        relation: RelationId(1),
        id: Id::from_bytes([1; 32]),
    };
    const ROWS: usize = 2048;
    let mut miss = miss::Miss {
        keys: Vec::with_capacity(16),
        targets: Vec::with_capacity(256),
        ..Default::default()
    };
    miss.keys.push((Input::Argument(0), Scalar::Int(1)));
    let record = |index: &mut Index, miss: &miss::Miss| {
        for i in 0..ROWS {
            index.record(i, miss, &mut Trace::default(), true).unwrap();
        }
    };
    record(&mut index, &miss);
    let keys = ROWS * size_of::<(Input, Scalar)>();
    assert_eq!(index.entry_bytes, keys);
    world.rows.cache.borrow_mut().0.insert(site, index);
    let baseline = world.projection_bytes();
    let mut index = world.rows.cache.borrow_mut().0.remove(&site).unwrap();
    miss.targets.resize(256, target.clone());
    miss.targets.dedup();
    record(&mut index, &miss);
    let buffers = ROWS * size_of::<RowKey>();
    assert_eq!(index.entry_bytes, keys + buffers);
    assert_eq!(index.dependents.positions(&target).len(), ROWS);
    world.rows.cache.borrow_mut().0.insert(site, index);
    assert!(world.projection_bytes() >= baseline + buffers + ROWS * size_of::<usize>());
    let mut index = world.rows.cache.borrow_mut().0.remove(&site).unwrap();
    miss.targets.clear();
    record(&mut index, &miss);
    assert!(index.dependents.positions(&target).is_empty());
    world.rows.cache.borrow_mut().0.insert(site, index);
    assert_eq!(world.projection_bytes(), baseline);
}
