//! Runs the steps of a query for one row of its list at a time.
use super::*;
use crate::issues::RowSteps;
use commonfabric_core_kernel::LabelId;

/// A step with its arguments, which are the same for every row.
struct Step<'q> {
    operator: &'q Operator,
    arguments: Vec<Datum>,
    guarded: Vec<usize>,
}

/// Divides the fuel of `rows` rows among the rows of a longer list.
///
/// What one row may use must not show anything that its own label does not
/// cover. So the share depends on how many rows there are and not on what they
/// cost, and it counts only rows whose existence the label covers. Labels that
/// differ only in a deadline count as one, as they do for the rate (VIEW-69).
struct Shares {
    budget: u64,
    rows: u64,
    classes: BTreeMap<LabelId, (TimedLabel, u64)>,
    shares: BTreeMap<LabelId, u64>,
}

impl Shares {
    fn add(&mut self, existence: &TimedLabel) {
        let class = self.classes.entry(existence.class_id());
        class.or_insert_with(|| (existence.clone(), 0)).1 += 1;
    }

    /// The fuel of a row whose existence has the label `row`.
    fn of(&mut self, row: &TimedLabel, labels: &mut LabelDictionary) -> Result<u64, Refusal> {
        if let Some(share) = self.shares.get(&row.class_id()) {
            return Ok(*share);
        }
        let mut count = 0;
        for (existence, rows) in self.classes.values() {
            let covered = labels.can_write_ids(existence, row);
            if covered.map_err(|_| Refusal::Refused)? {
                count += rows;
            }
        }
        let all = self.budget.saturating_mul(self.rows.max(1));
        let share = self.budget.min(all / count.max(1));
        self.shares.insert(row.class_id(), share);
        Ok(share)
    }
}

impl Evaluator<'_> {
    /// Takes each row of a list through `steps`. `budget` is the fuel of one
    /// row, and the rows of a list that is longer than `rows` share the fuel of
    /// that many (see `Shares`). `done` gets the row and the label of what was
    /// read for it, or the refusal with its counters. An error refuses what
    /// every row depends on.
    pub(crate) fn each_row(
        &self,
        query: QueryId,
        steps: &RowSteps,
        labels: &mut LabelDictionary,
        (budget, rows): (u64, u64),
        counts: &mut EvalCounters,
        mut done: impl FnMut(Id, Result<TimedLabel, (Refusal, &EvalCounters)>, &mut LabelDictionary),
    ) -> Result<(), Refusal> {
        let public = labels.public();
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
        };
        let prepared = read.prepare(query, steps);
        let prepared = prepared.map_err(|refusal| read.refused(refusal))?;
        let shared = read.observation.clone();
        let list = || {
            let list = self.world.rows.range(RowKey::start(steps.relation)..);
            let list = list.take_while(|(key, _)| key.relation == steps.relation);
            list.filter(|(key, _)| self.in_scope(key))
        };
        let mut shares = Shares {
            budget,
            rows,
            classes: BTreeMap::new(),
            shares: BTreeMap::new(),
        };
        for (_, row) in list() {
            shares.add(&row.existence);
        }
        for (key, row) in list() {
            read.observation.clone_from(&shared);
            read.shared.clone_from(&shared);
            read.row_bytes = 0;
            *read.counts = EvalCounters::default();
            let result = read.scan_row(key, row, true).and_then(|row| {
                read.budget = shares.of(&read.observation, read.labels)?;
                read.fuel = Fuel::new(read.budget);
                read.charge(1)?;
                read.steps(row, &prepared)
            });
            match result.map_err(|refusal| read.refused(refusal)) {
                Ok(()) => done(key.id, Ok(read.observation.clone()), read.labels),
                Err(refusal) => done(key.id, Err((refusal, &*read.counts)), read.labels),
            }
        }
        Ok(())
    }
}

impl<'a> Read<'a, '_> {
    /// Reads what every row depends on.
    fn prepare(&mut self, id: QueryId, steps: &RowSteps) -> Result<Vec<Step<'a>>, Refusal> {
        let query = &self.evaluator.plan().queries[&id];
        let (params, _) = self.parameters(id, query, &[])?;
        self.scope_legacy_guards(query, &node_uses(query))?;
        let prepared = try_map(&steps.nodes, |node| {
            let operator = &query.nodes[node.0 as usize].operator;
            let mut values = Vec::new();
            let mut guarded = Vec::new();
            if let Operator::Project { arguments, .. } = operator {
                guarded = self.append_arguments(&mut values, arguments, &params)?;
            }
            Ok(Step {
                operator,
                arguments: values,
                guarded,
            })
        })?;
        self.existence(steps.relation)?;
        Ok(prepared)
    }

    /// Runs the steps for `row` until a filter leaves it out.
    fn steps(&mut self, mut row: OutputRow, steps: &[Step<'_>]) -> Result<(), Refusal> {
        for step in steps {
            let mut output = Vec::new();
            let inputs = QueryInputs::default();
            let arguments = (&step.arguments[..], &step.guarded[..], &inputs);
            self.charge(1)?;
            self.transform_row(step.operator, &row, arguments, &mut output)?;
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
