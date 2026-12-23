//! Runs the steps of a query for one row of its list at a time.
use super::*;
use crate::issues::RowSteps;

/// A step with its arguments, which are the same for every row.
struct Step<'q> {
    operator: &'q Operator,
    arguments: Vec<Datum>,
    guarded: Vec<usize>,
}

impl Evaluator<'_> {
    /// Takes each row of a list through `steps`, with a fuel budget of its own.
    /// `done` gets the row and the label of what was read for it, or the
    /// refusal with its counters. An error refuses what every row depends on.
    pub(crate) fn each_row(
        &self,
        query: QueryId,
        steps: &RowSteps,
        labels: &mut LabelDictionary,
        budget: u64,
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
        let skip = read.may_omit(steps.scan);
        let prepared = read.prepare(query, steps, skip);
        let prepared = prepared.map_err(|refusal| read.refused(refusal))?;
        let shared = read.observation.clone();
        let rows = self.world.rows.range(RowKey::start(steps.relation)..);
        for (key, row) in rows.take_while(|(key, _)| key.relation == steps.relation) {
            let omitted = &self.world.listing_omissions;
            if !self.in_scope(key) || omitted.contains_key(&(query, key.clone())) {
                continue;
            }
            read.observation.clone_from(&shared);
            read.shared.clone_from(&shared);
            read.fuel = Fuel::new(budget);
            read.row_bytes = 0;
            *read.counts = EvalCounters::default();
            let scanned = read.charge(1).and_then(|()| read.scan_row(key, row, true));
            if skip && scanned.is_err() && read.counts.clearance_denied {
                continue;
            }
            let result = scanned.and_then(|row| read.steps(row, &prepared));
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
    fn prepare(
        &mut self,
        id: QueryId,
        steps: &RowSteps,
        skip: bool,
    ) -> Result<Vec<Step<'a>>, Refusal> {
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
        self.membership(steps.relation, skip)?;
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
