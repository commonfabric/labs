//! Native access path for a single-consumer scan and its filtering projection.

use super::*;
use std::collections::BTreeSet;

mod miss;
mod postings;
use miss::{Absent, Input, Scalar, Target, Trace};
use postings::Postings;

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
        let mut orders = Vec::new();
        self.0
            .values()
            .map(|index| {
                let order = Rc::as_ptr(&index.order);
                let shared = orders.contains(&order);
                orders.push(order);
                index.heap_bytes() + if shared { 0 } else { index.order.heap_bytes() }
            })
            .sum()
    }

    pub(crate) fn changed(&mut self, key: &RowKey) {
        for (site, index) in &mut self.0 {
            if site.relation == key.relation
                || index.dependents.positions(&Target(key)).next().is_some()
            {
                index.dirty.insert(key.clone());
            }
        }
    }

    /// The order of a relation's rows, if an index that is up to date has it.
    fn order(&self, world: &crate::World, relation: RelationId) -> Option<Rc<Order>> {
        let version = world.row_order.order_version(relation);
        self.0
            .iter()
            .find(|(site, index)| {
                site.relation == relation
                    && index.dirty.is_empty()
                    && index.is_current(world)
                    && Rc::ptr_eq(&index.order.version, &version)
            })
            .map(|(_, index)| index.order.clone())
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

/// The rows of a relation in the exact order of the scan. A position in it
/// identifies a row. All filters of the relation share it.
struct Order {
    version: Rc<()>,
    sort_cost: u64,
    ids: Vec<Id>,
    // Scan positions in ascending ID order, the inverse of the sort.
    positions: Vec<u32>,
    existence: TimedLabel,
    label: Option<TimedLabel>,
}

impl Order {
    /// Returns `None` for no rows, for `limit` rows and more, and if the
    /// labels of the rows differ.
    fn build(world: &crate::World, relation: RelationId, limit: usize) -> Option<Self> {
        let mut rows = Vec::new();
        let data = world
            .rows
            .range(RowKey::start(relation)..)
            .take_while(|(k, _)| k.relation == relation);
        let mut orders = world.row_order.range(RowKey::start(relation)..).peekable();
        let mut labels = None;
        for (key, source) in data {
            if rows.len() >= limit {
                return None;
            }
            // Merge the two ID-ordered ranges once, including sparse orders.
            if orders.peek().is_some_and(|(k, _)| *k < key) {
                orders = world.row_order.range(key.clone()..).peekable();
            }
            let position = orders.next_if(|(k, _)| *k == key).map(|(_, p)| p);
            let label = (&source.existence, position.map(|p| &p.1));
            if *labels.get_or_insert(label) != label {
                return None;
            }
            rows.push(QueryOrder::Scan {
                occurrence: position.map(|p| p.0),
                id: key.id,
            });
        }
        let (existence, label) = labels?;
        let mut fuel = Fuel::new(u64::MAX);
        let sorted = sorted_positions(&rows, &mut fuel, |r| r).ok()?;
        let mut positions = vec![0; rows.len()];
        let mut ids = Vec::with_capacity(rows.len());
        for (i, original) in sorted.into_iter().enumerate() {
            positions[original] = i as u32;
            let QueryOrder::Scan { id, .. } = &rows[original] else {
                unreachable!("only the order of the scan was collected");
            };
            ids.push(*id);
        }
        Some(Self {
            version: world.row_order.order_version(relation),
            sort_cost: u64::MAX - fuel.remaining(),
            ids,
            positions,
            existence: existence.clone(),
            label: label.cloned(),
        })
    }

    fn position(&self, id: &Id) -> Option<usize> {
        let at = self
            .positions
            .binary_search_by_key(id, |&i| self.ids[i as usize])
            .ok()?;
        Some(self.positions[at] as usize)
    }

    fn heap_bytes(&self) -> usize {
        size_of::<Self>()
            + self.ids.capacity() * size_of::<Id>()
            + self.positions.capacity() * size_of::<u32>()
    }
}

/// The class of a row that is tested at every read.
const TESTED: u8 = u8::MAX;
/// The most classes of rows that miss alike.
const CLASSES: usize = 16;

/// Finds the rows that a predicate can keep, and what the others cost.
struct Index {
    metadata: [Rc<()>; 8],
    order: Rc<Order>,
    // The rows of a class execute the same operations on a miss.
    classes: Vec<Trace>,
    // A slot can be reused as soon as its last row leaves the class.
    members: [u32; CLASSES],
    // The class of each row, or `TESTED`.
    class: Vec<u8>,
    // What each row's miss charges for the length of its texts.
    widths: Vec<u32>,
    // The rows by the value that an input has to equal.
    postings: BTreeMap<Input, Postings>,
    // The rows by each other row that they read, also by a missing one.
    dependents: Postings,
    dirty: BTreeSet<RowKey>,
}

impl Index {
    fn new(world: &crate::World, order: Rc<Order>) -> Self {
        Self {
            metadata: versions(world),
            classes: vec![],
            members: [0; CLASSES],
            class: vec![TESTED; order.ids.len()],
            widths: vec![0; order.ids.len()],
            order,
            postings: Default::default(),
            dependents: Default::default(),
            dirty: Default::default(),
        }
    }

    fn heap_bytes(&self) -> usize {
        self.class.capacity()
            + self.widths.capacity() * size_of::<u32>()
            + self.classes.capacity() * size_of::<Trace>()
            + self.classes.iter().map(Trace::heap_bytes).sum::<usize>()
            + self
                .postings
                .iter()
                .map(|(input, rows)| {
                    size_of::<(Input, Postings)>() + input_heap_bytes(input) + rows.heap_bytes()
                })
                .sum::<usize>()
            + self.dependents.heap_bytes()
            + 64 * self.dirty.len()
    }

    fn is_current(&self, world: &crate::World) -> bool {
        self.metadata
            .iter()
            .zip(versions(world))
            .all(|(a, b)| Rc::ptr_eq(a, &b))
    }

    fn build(
        e: &Evaluator<'_>,
        site: Site,
        order: Option<Rc<Order>>,
        counts: &mut EvalCounters,
        budget: u64,
    ) -> Option<Self> {
        let function = &e.plan().functions[site.function.0 as usize];
        if !function.calls.is_empty()
            || !function.effects.reads.queries.is_empty()
            || !function.effects.reads.inputs.is_empty()
            || !function.effects.context.is_empty()
        {
            return None;
        }
        let mut scratch = miss::Scratch::default();
        let (first, row) = e
            .world
            .rows
            .range(RowKey::start(site.relation)..)
            .next()
            .filter(|(key, _)| key.relation == site.relation)?;
        miss::classify(e, function, first, row, site, &mut scratch)?;
        if scratch.miss.hopeless {
            return None;
        }
        // Bound cold construction by the scan and the minimum predicate work.
        let minimum = function.body.instructions.len() as u64 + 1;
        let limit = usize::try_from(budget / minimum).unwrap_or(usize::MAX);
        let limit = limit.min(MAX_VALUE_BYTES / 256);
        let order = match order {
            Some(order) => (order.ids.len() <= limit).then_some(order)?,
            None => Rc::new(Order::build(e.world, site.relation, limit)?),
        };
        let mut index = Self::new(e.world, order);
        index.classify(e, site, 0..index.class.len(), counts)?;
        Some(index)
    }

    /// Reads the rows at `positions` and files them.
    fn classify(
        &mut self,
        e: &Evaluator<'_>,
        site: Site,
        positions: impl Iterator<Item = usize>,
        counts: &mut EvalCounters,
    ) -> Option<()> {
        let function = &e.plan().functions[site.function.0 as usize];
        let mut scratch = miss::Scratch::default();
        for i in positions {
            let key = RowKey {
                relation: site.relation,
                id: self.order.ids[i],
            };
            counts.index_rows += 1;
            let source = e.world.rows.get(&key)?;
            if source.existence != self.order.existence
                || e.world.row_order.get(&key).map(|o| &o.1) != self.order.label.as_ref()
            {
                return None;
            }
            miss::classify(e, function, &key, source, site, &mut scratch)?;
            self.record(i, &scratch.miss, &mut scratch.trace, site.references)?;
        }
        self.sort();
        Some(())
    }

    /// Files a row that is in none of the postings.
    fn record(
        &mut self,
        i: usize,
        miss: &miss::Miss,
        trace: &mut Trace,
        references: bool,
    ) -> Option<()> {
        // Record scans require identical projection checks for every row.
        if !references && (miss.kept || (self.members[0] != 0 && self.classes[0] != *trace)) {
            return None;
        }
        // Keep label diversity and the number of probes bounded.
        let class = if miss.kept || miss.keys.len() > 16 {
            None
        } else if let Some(class) = self
            .classes
            .iter()
            .enumerate()
            .position(|(i, t)| self.members[i] != 0 && t == trace)
        {
            Some(class)
        } else if let Some(class) = self.members.iter().position(|&count| count == 0) {
            if class == self.classes.len() {
                self.classes.push(std::mem::take(trace));
            } else {
                self.classes[class] = std::mem::take(trace);
            }
            Some(class)
        } else {
            None
        };
        self.class[i] = class.map_or(TESTED, |class| class as u8);
        self.widths[i] = miss.width;
        if let Some(class) = class {
            self.members[class] += 1;
            for (input, value) in &miss.keys {
                if !self.postings.contains_key(input) {
                    self.postings.insert(input.clone(), Default::default());
                }
                self.postings.get_mut(input)?.push(value, i);
            }
        }
        for target in &miss.targets {
            self.dependents.push(&Target(target), i);
        }
        Some(())
    }

    fn sort(&mut self) {
        self.postings.retain(|_, rows| {
            rows.sort();
            !rows.is_empty()
        });
        self.dependents.sort();
    }

    fn refresh(&mut self, e: &Evaluator<'_>, site: Site, counts: &mut EvalCounters) -> Option<()> {
        if !self.is_current(e.world)
            || !Rc::ptr_eq(
                &self.order.version,
                &e.world.row_order.order_version(site.relation),
            )
        {
            return None;
        }
        if self.dirty.is_empty() {
            return Some(());
        }
        let mut updates = BTreeSet::new();
        for key in std::mem::take(&mut self.dirty) {
            if key.relation == site.relation {
                updates.insert(self.order.position(&key.id)?);
            }
            updates.extend(self.dependents.positions(&Target(&key)));
        }
        let updates: Vec<_> = updates.into_iter().collect();
        self.retire(&updates);
        self.classify(e, site, updates.into_iter(), counts)
    }

    /// Retires the full batch before any row takes a new class. A trace
    /// with no rows has no labels to check on the next read.
    fn retire(&mut self, updates: &[usize]) {
        for &i in updates {
            let class = std::mem::replace(&mut self.class[i], TESTED);
            if class != TESTED {
                let slot = usize::from(class);
                self.members[slot] -= 1;
                if self.members[slot] == 0 {
                    self.classes[slot] = Trace::default();
                }
            }
        }
        for rows in self.postings.values_mut() {
            rows.retire(updates);
        }
        self.dependents.retire(updates);
    }

    /// The rows that can hit, in scan order, beside those that are tested at
    /// every read.
    fn candidates(
        &self,
        e: &Evaluator<'_>,
        function: FunctionId,
        args: &[Datum],
        labels: &mut LabelDictionary,
    ) -> Option<Vec<usize>> {
        for trace in &self.classes {
            trace.check(e, labels)?;
        }
        let mut hits = Vec::new();
        for (input, rows) in &self.postings {
            let value = input.value(e, function, args, labels)?;
            hits.extend(rows.positions(&Scalar::new(&value)?));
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
                self.computed(),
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
            || !(e.plan().relations[&relation].scope == Scope::PerSpace
                || e.mounted.is_some_and(|m| {
                    m.supports(e.plan().relations[&relation].scope)
                        && m.access.source.relation().relation == relation
                }))
            || self.counts.observations.is_some()
            || e.derivations.is_some()
            || !self.unavailable.is_empty()
            || !e.world.reasons.is_empty()
            // The classes of rows know nothing about rows of other spaces.
            || !e.world.references.is_empty()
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
            let order = cache.order(e.world, relation);
            cache.0.insert(
                site,
                Index::build(e, site, order, self.counts, self.fuel.remaining())?,
            );
        }
        let index = &cache.0[&site];
        let n = index.order.ids.len();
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
        let n = index.order.ids.len();
        self.existence(site.relation).ok()?;
        let fuel = self.fuel.remaining();
        let sample = self.for_row(|read| read.index_row(index, site, 0)).ok()?;
        let cost = fuel - self.fuel.remaining();
        self.fuel
            .charge(
                cost.checked_mul(n as u64 - 1)?
                    .checked_add(index.order.sort_cost)?,
            )
            .ok()?;
        self.reserve_rows(&sample, n).ok()?;
        self.charge(n + 1).ok()?;
        if first {
            // A first match depends on earlier observations across rows.
            self.share();
        }
        let mut args = Vec::new();
        self.append_arguments(&mut args, arguments, params).ok()?;
        let mut hits = index.candidates(self.evaluator, site.function, &args, self.labels)?;
        // The end of the scan ends the last run of misses.
        hits.push(n);
        let scan_label = sample.record.label.clone();
        let mut output = vec![];
        let mut cursor = 0;
        // What one row of each class charges, once one has run to its end
        // without a new observation.
        let mut costs = [None::<(u64, u64)>; CLASSES];
        for hit in hits {
            while cursor <= hit {
                let (mut fuel, mut steps) = (0_u64, 0_u64);
                while cursor < hit
                    && let Some(Some(cost)) = costs.get(usize::from(index.class[cursor]))
                {
                    let width = u64::from(index.widths[cursor]);
                    fuel = fuel.checked_add(cost.0 + width)?;
                    steps = steps.checked_add(cost.1 + width)?;
                    cursor += 1;
                }
                self.fuel.charge(fuel).ok()?;
                self.counts.function_steps += steps;
                if cursor == n {
                    return Some(output);
                }
                // The row can hit, or is the first of its class to miss.
                let class = index.class[cursor];
                let misses = cursor < hit && class != TESTED;
                let branch = (self.observation.clone(), self.shared.clone());
                let fuel = self.fuel.remaining();
                let steps = self.counts.function_steps;
                let mut row = self.materialize(index, site, cursor, &scan_label, &sample)?;
                let kept = self
                    .filter_row(site.function, &args, project, first, &mut row)
                    .ok()?;
                if kept && misses {
                    return None;
                }
                if kept {
                    self.push_row(&mut output, row).ok()?;
                    if first {
                        return Some(output);
                    }
                }
                if (&self.observation, &self.shared) != (&branch.0, &branch.1) {
                    costs.fill(None);
                } else if misses {
                    let width = u64::from(index.widths[cursor]);
                    costs[usize::from(class)] = Some((
                        fuel - self.fuel.remaining() - width,
                        self.counts.function_steps - steps - width,
                    ));
                }
                cursor += 1;
            }
        }
        Some(output)
    }

    fn index_row(&mut self, index: &Index, site: Site, i: usize) -> Result<OutputRow, Refusal> {
        self.counts.rows_scanned += 1;
        self.charge(1)?;
        let key = RowKey {
            relation: site.relation,
            id: index.order.ids[i],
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
            read.shared = Observed::default();
            cfc::depend(read.labels, &mut read.shared, scan_label)?;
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
        if kept {
            row.record.label = self
                .labels
                .passed_on(&[&row.record.label], LedBy::Data(&self.shared))
                .map_err(|_| Refusal::Refused)?;
        }
        if !first {
            self.shared = shared;
        }
        Ok(kept)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site(function: u32) -> Site {
        Site {
            plan: PlanHash([0; 32]),
            relation: RelationId(0),
            function: FunctionId(function),
            references: true,
            absent: Absent::new(&[], &Default::default()),
        }
    }

    pub(super) fn order(world: &crate::World, rows: usize) -> Rc<Order> {
        Rc::new(Order {
            version: world.row_order.order_version(RelationId(0)),
            sort_cost: 0,
            ids: vec![Id::from_bytes([0; 32]); rows],
            positions: (0..rows as u32).collect(),
            existence: LabelDictionary::new().public(),
            label: None,
        })
    }

    /// Files rows again, as an update does.
    fn replace(index: &mut Index, rows: &[usize], miss: &miss::Miss) {
        index.retire(rows);
        for &i in rows {
            index.record(i, miss, &mut Trace::default(), true).unwrap();
        }
        index.sort();
    }

    fn equal(input: Input, value: i64) -> miss::Miss {
        miss::Miss {
            keys: vec![(input, Scalar::Int(value))],
            ..Default::default()
        }
    }

    #[test]
    fn a_row_costs_thirteen_bytes_for_each_filter_and_36_for_all_of_them() {
        const ROWS: usize = 10_000;
        let mut world = crate::World::default();
        let empty = world.projection_bytes();
        let order = order(&world, ROWS);
        let all: Vec<_> = (0..ROWS).collect();
        for filter in 0..3 {
            let mut index = Index::new(&world, order.clone());
            replace(&mut index, &all, &equal(Input::Argument(0), 1));
            world.rows.cache.borrow_mut().0.insert(site(filter), index);
        }
        let bytes = world.projection_bytes() - empty;
        let expected = ROWS * (36 + 3 * 13);
        assert!((expected..expected + 4096).contains(&bytes), "{bytes}");
    }

    #[test]
    fn projection_bytes_charge_arithmetic_operands_until_the_last_row_leaves() {
        let mut world = crate::World::default();
        let empty = world.projection_bytes();
        let mut index = Index::new(&world, order(&world, 3));
        let argument = equal(Input::Argument(0), 1);
        replace(&mut index, &[0, 1, 2], &argument);
        let baseline = index.heap_bytes();
        let arithmetic = |value| {
            let literal = Input::Literal(ConstantId(0));
            let left = Input::Arithmetic(0, Rc::new((Input::Argument(0), literal)));
            let operands = Rc::new((left, Input::Argument(1)));
            let tree = Rc::downgrade(&operands);
            (equal(Input::Arithmetic(1, operands), value), tree)
        };
        let (miss, original) = arithmetic(1);
        replace(&mut index, &[0], &miss);
        drop(miss);
        let charged = index.heap_bytes();
        // Every row with the same operands shares the first tree.
        for value in [1, 2] {
            let (miss, duplicate) = arithmetic(value);
            replace(&mut index, &[2], &miss);
            drop(miss);
            assert!(duplicate.upgrade().is_none());
        }
        replace(&mut index, &[2], &argument);
        assert!(original.upgrade().is_some());
        assert_eq!(index.heap_bytes(), charged);
        replace(&mut index, &[0], &argument);
        assert!(original.upgrade().is_none());
        assert_eq!(index.heap_bytes(), baseline);

        // An argument has the same postings without an operand tree.
        replace(&mut index, &[0], &equal(Input::Argument(1), 1));
        let node = size_of::<(Input, Input)>() + 2 * size_of::<usize>();
        assert_eq!(charged, index.heap_bytes() + 2 * node);
        world.rows.cache.borrow_mut().0.insert(site(0), index);
        assert!(world.projection_bytes() > empty);
        world.rows.cache.borrow_mut().0.clear();
        assert_eq!(world.projection_bytes(), empty);
    }

    #[test]
    fn a_row_is_found_by_the_other_rows_that_its_filter_reads() {
        const ROWS: usize = 2048;
        let world = crate::World::default();
        let mut index = Index::new(&world, order(&world, ROWS));
        let target = RowKey {
            relation: RelationId(1),
            id: Id::from_bytes([1; 32]),
        };
        let all: Vec<_> = (0..ROWS).collect();
        let mut miss = equal(Input::Argument(0), 1);
        replace(&mut index, &all, &miss);
        let baseline = index.heap_bytes();
        miss.targets.push(target.clone());
        replace(&mut index, &all, &miss);
        assert!(index.dependents.positions(&Target(&target)).eq(0..ROWS));
        assert_eq!(index.heap_bytes(), baseline + ROWS * 8);
        replace(&mut index, &all[1..], &equal(Input::Argument(0), 1));
        assert!(index.dependents.positions(&Target(&target)).eq([0]));
    }
}
