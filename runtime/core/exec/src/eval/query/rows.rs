//! Runs the steps of a query for one row of its list at a time.
use super::*;
use crate::issues::{PendingRows, RowSteps, Turn};
use commonfabric_core_kernel::{FactoredLabel, LabelId};
use std::collections::BTreeSet;

/// A step with its arguments, which are the same for every row.
struct Step<'q> {
    operator: &'q Operator,
    arguments: Vec<Datum>,
    guarded: Vec<usize>,
    inputs: QueryInputs,
}

/// Tells the common rows, whose existence every reader of the list may know,
/// from the others.
struct Common {
    /// What every row depends on. It includes the list's own label.
    shared: TimedLabel,
    readers: FactoredLabel,
    /// The answer for each label of a row's existence.
    known: BTreeMap<LabelId, bool>,
}

impl Common {
    fn new(shared: &TimedLabel, labels: &LabelDictionary) -> Result<Self, Refusal> {
        let readers = labels.readers(shared.class_id());
        Ok(Self {
            shared: shared.clone(),
            readers: readers.map_err(|_| Refusal::Refused)?,
            known: BTreeMap::new(),
        })
    }

    fn has(
        &mut self,
        existence: &TimedLabel,
        labels: &mut LabelDictionary,
    ) -> Result<bool, Refusal> {
        if let Some(&common) = self.known.get(&existence.class_id()) {
            return Ok(common);
        }
        let label = cfc::observe(labels, &self.shared, existence)?;
        let readers = labels.readers(label.class_id());
        let common = readers.map_err(|_| Refusal::Refused)? == self.readers;
        self.known.insert(existence.class_id(), common);
        Ok(common)
    }
}

impl Evaluator<'_> {
    /// Takes the rows of `turn` through `steps`, and returns the turn that is
    /// left. Every row has the fuel `budget`, so what it gives does not depend on
    /// another row. The common rows and the others take turns apart from each
    /// other: each of the two circles goes on after the row where it stopped, takes
    /// at least one row, and stops once its rows used the fuel `limit`. So only the
    /// time at which a row has its turn can depend on what other rows cost.
    /// `done` gets the row and the label of what was read for it, or the refusal
    /// with its counters. An error refuses what every row depends on.
    pub(crate) fn each_row(
        &self,
        (query, steps): (QueryId, &RowSteps),
        turn: Turn,
        labels: &mut LabelDictionary,
        (budget, limit): (u64, u64),
        counts: &mut EvalCounters,
        mut done: impl FnMut(Id, Result<TimedLabel, (Refusal, &EvalCounters)>, &mut LabelDictionary),
    ) -> Result<(Turn, BTreeSet<Id>), Refusal> {
        let public = labels.observed_public();
        let mut read = Read {
            evaluator: self,
            observation: public.clone(),
            shared: public,
            labels,
            counts,
            fuel: Fuel::new(budget),
            budget,
            queries: vec![query],
            grouped_counts: None,
            display: None,
            omitted_fuel: 0,
            row_bytes: 0,
            unavailable: Vec::new(),
            positions: Default::default(),
            writes: Default::default(),
        };
        let list = self.world.rows.range(RowKey::start(steps.relation)..);
        let list = list.take_while(|(key, _)| key.relation == steps.relation);
        let list = list.filter(|(key, _)| self.in_scope(key));
        let prepared = read.prepare(query, steps, list.clone().next().is_none());
        let mut prepared = prepared.map_err(|refusal| read.refused(refusal))?;
        let shared = read.observation.clone();
        let mut common = Common::new(&read.computed(), read.labels)?;
        let responses = self
            .world
            .issues
            .as_ref()
            .map(|issues| issues.responses.take())
            .unwrap_or_default();
        let mut pending = match turn.rows {
            None => {
                let mut pending = PendingRows::default();
                for (key, row) in list {
                    let circle = !common.has(&row.existence, read.labels)?;
                    pending.circles[usize::from(circle)].insert(key.id);
                }
                pending
            }
            Some(mut pending) => {
                for id in std::mem::take(&mut pending.changed) {
                    let key = RowKey {
                        relation: steps.relation,
                        id,
                    };
                    if self.in_scope(&key)
                        && let Some(row) = self.world.rows.get(&key)
                    {
                        let circle = !common.has(&row.existence, read.labels)?;
                        pending.circles[usize::from(circle)].insert(id);
                    }
                }
                pending
            }
        };
        let mut last = turn.after;
        for (circle, after) in pending.circles.iter_mut().zip(&mut last) {
            let mut used = 0;
            while !circle.is_empty() {
                use std::ops::Bound::{Excluded, Unbounded};
                let next = after.and_then(|id| circle.range((Excluded(id), Unbounded)).next());
                let id = *next.or_else(|| circle.first()).expect("nonempty circle");
                circle.remove(&id);
                let key = RowKey {
                    relation: steps.relation,
                    id,
                };
                let Some(row) = self.world.rows.get(&key).filter(|_| self.in_scope(&key)) else {
                    continue;
                };
                read.observation.clone_from(&shared);
                read.shared.clone_from(&shared);
                read.row_bytes = 0;
                *read.counts = EvalCounters::default();
                read.fuel = Fuel::new(budget);
                let result = read
                    .charge(1)
                    .and_then(|()| read.scan_row(&key, row, true))
                    .and_then(|row| read.steps(row, &mut prepared));
                match result.map_err(|refusal| read.refused(refusal)) {
                    Ok(()) => done(key.id, Ok(read.computed()), read.labels),
                    Err(refusal) => done(key.id, Err((refusal, &*read.counts)), read.labels),
                }
                *after = Some(key.id);
                used += budget - read.fuel.remaining();
                if used >= limit {
                    break;
                }
            }
        }
        Ok((
            Turn {
                rows: Some(pending),
                after: last,
            },
            responses,
        ))
    }
}

impl<'a> Read<'a, '_> {
    /// Reads what every row depends on. An empty list computes no value that rows
    /// would share.
    fn prepare(
        &mut self,
        id: QueryId,
        steps: &RowSteps,
        is_empty: bool,
    ) -> Result<Vec<Step<'a>>, Refusal> {
        let query = &self.evaluator.plan().queries[&id];
        let (params, _) = self.parameters(id, query, &[])?;
        let demand = node_uses(self.evaluator.plan(), query);
        self.scope_legacy_guards(query, &demand)?;
        let mut lists = vec![Vec::new(); query.nodes.len()];
        if !is_empty {
            for node in &steps.shared {
                let at = node.0 as usize;
                self.charge(1)?;
                let rows = self.node(id, query, &query.nodes[at], &lists, &params, None)?;
                let references = matches!(
                    self.evaluator.plan.types[query.nodes[at].row_type.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::RowRef { .. }
                    }
                );
                if rows.len() > MAX_ELEMENTS && !demand[at].windowed && !references {
                    return Err(self.bound(Limit::Elements, MAX_ELEMENTS as u64));
                }
                self.charge(rows.len())?;
                lists[at] = rows;
            }
        }
        let prepared = try_map(&steps.nodes, |node| {
            let operator = &query.nodes[node.0 as usize].operator;
            let mut values = Vec::new();
            let mut guarded = Vec::new();
            let mut inputs = QueryInputs::default();
            if let Operator::Project {
                function,
                sources,
                arguments,
                ..
            } = operator
            {
                (values, inputs) = self.query_arrays(*function, sources, &lists, false)?;
                let (fixed, shared) = QueryArgument::split_shared(arguments);
                guarded = self.append_arguments(&mut values, fixed, &params)?;
                if !is_empty {
                    self.append_shared(&mut values, shared, &mut guarded, &mut inputs)?;
                }
            }
            Ok(Step {
                operator,
                arguments: values,
                guarded,
                inputs,
            })
        })?;
        self.existence(steps.relation)?;
        Ok(prepared)
    }

    /// Runs the steps for `row` until a filter leaves it out.
    fn steps(&mut self, mut row: OutputRow, steps: &mut [Step<'_>]) -> Result<(), Refusal> {
        for step in steps {
            let mut output = Vec::new();
            let arguments = (&step.arguments[..], &step.guarded[..], &step.inputs);
            self.charge(1)?;
            self.transform_row(step.operator, &row, arguments, &mut output)?;
            // Only the row changes after the first call. Checking a large array
            // again would cost its length for every row.
            if step.guarded.len() != step.arguments.len() {
                step.guarded = (0..step.arguments.len()).collect();
            }
            // Only the last step can return several rows.
            let Some(next) = output.pop() else {
                return Ok(());
            };
            row = next;
        }
        Ok(())
    }

    /// Names the bound where a step used up the fuel itself.
    fn refused(&mut self, refusal: Refusal) -> Refusal {
        if matches!(refusal, Refusal::Limit) && self.fuel.exhausted() {
            return self.out_of_fuel();
        }
        refusal
    }
}
