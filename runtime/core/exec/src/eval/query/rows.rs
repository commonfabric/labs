//! Runs the steps of a query for one row of its list at a time.
use super::*;
use crate::issues::RowSteps;
use commonfabric_core_kernel::{FactoredLabel, LabelId};
use std::collections::HashMap;

/// A step with its arguments, which are the same for every row.
struct Step<'q> {
    operator: &'q Operator,
    arguments: Vec<Datum>,
    guarded: Vec<usize>,
}

/// Divides the fuel of a list among its rows.
///
/// What one row may use must not show anything that its own label does not
/// cover. So its share depends on how many rows there are and not on what they
/// cost, and it counts only two groups: the common rows, whose existence every
/// reader of the list may know, and the rows with the same readers as the row.
struct Shares {
    /// What every row depends on. It includes the list's own label.
    shared: TimedLabel,
    /// The number of rows of each group. The first group is the common rows.
    rows: Vec<u64>,
    /// The place in `rows` of each confidentiality.
    readers: HashMap<FactoredLabel, usize>,
    /// The place in `rows` of each label of a row's existence.
    labels: BTreeMap<LabelId, usize>,
}

impl Shares {
    fn new(shared: &TimedLabel, labels: &LabelDictionary) -> Result<Self, Refusal> {
        let readers = labels.readers(shared.class_id());
        Ok(Self {
            shared: shared.clone(),
            rows: vec![0],
            readers: [(
                readers.map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?,
                0,
            )]
            .into(),
            labels: BTreeMap::new(),
        })
    }

    /// Counts a row whose existence has the label `existence`, and returns the
    /// place of its group.
    fn add(
        &mut self,
        existence: &TimedLabel,
        labels: &mut LabelDictionary,
    ) -> Result<usize, Refusal> {
        let group = match self.labels.get(&existence.class_id()) {
            Some(group) => *group,
            None => {
                let label = cfc::observe(labels, &self.shared, existence)?;
                let next = self.readers.len();
                let readers = labels.readers(label.class_id());
                let group = self.readers.entry(readers.map_err(|_| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::Refused
                })?);
                let group = *group.or_insert(next);
                self.labels.insert(existence.class_id(), group);
                self.rows.resize(self.readers.len(), 0);
                group
            }
        };
        self.rows[group] += 1;
        Ok(group)
    }

    /// The number of rows that divide the fuel with a row of `group`.
    fn count(&self, group: usize) -> u64 {
        self.rows[0] + if group == 0 { 0 } else { self.rows[group] }
    }
}

impl Evaluator<'_> {
    /// Takes each row of a list through `steps`. `budget` is the fuel of one
    /// row, and all rows together have the fuel of `rows` rows. `Shares` divides
    /// it in a longer list. The common rows come first, and their shares never add
    /// up to more than there is. So only the rows after them can find that other
    /// rows have used up the fuel. `done` gets the row and the label of what was
    /// read for it, or the refusal with its counters. An error refuses what every
    /// row depends on.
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
        let list = self.world.rows.range(RowKey::start(steps.relation)..);
        let list = list.take_while(|(key, _)| key.relation == steps.relation);
        let list = list.filter(|(key, _)| self.in_scope(key));
        let mut shares = Shares::new(&shared, read.labels)?;
        let mut list = list
            .map(|(key, row)| Ok((shares.add(&row.existence, read.labels)?, key, row)))
            .collect::<Result<Vec<_>, _>>()?;
        list.sort_by_key(|(group, ..)| *group != 0);
        let all = budget.saturating_mul(rows);
        let mut left = all;
        for (group, key, row) in list {
            read.observation.clone_from(&shared);
            read.shared.clone_from(&shared);
            read.row_bytes = 0;
            *read.counts = EvalCounters::default();
            let share = budget.min(all / shares.count(group)).min(left);
            read.budget = share;
            read.fuel = Fuel::new(share);
            let result = read.scan_row(key, row, true).and_then(|row| {
                read.charge(1)?;
                read.steps(row, &prepared)
            });
            left -= share - read.fuel.remaining();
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
