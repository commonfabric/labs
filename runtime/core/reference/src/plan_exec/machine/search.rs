//! Exact search over the keys of the authorized query rows.

use commonfabric_core_ir::plan::{Metric, Number, SearchSpec};
use commonfabric_core_oplib::{search, vector};

use super::{Datum, Machine, RunFault, Slot, Step, Value};
use crate::plan_exec::numeric;

impl Machine<'_, '_, '_> {
    pub(super) fn search_ranks(
        &mut self,
        keys: &Datum,
        target: &Datum,
        spec: &SearchSpec,
    ) -> Step<Slot> {
        self.inspect(keys, true)?;
        self.inspect(target, true)?;
        self.branch_on()?;
        let Value::Array(keys) = &*keys.value else {
            return Err(RunFault::InvalidValue.into());
        };
        let label = self.operation_label()?;
        let record = |position: usize, rank, spans| {
            let mut fields = std::collections::BTreeMap::from([
                (0, Datum::new(Value::Int(position as i64), label.clone())),
                (
                    1,
                    Datum::new(Value::Number(Number::new(rank)), label.clone()),
                ),
            ]);
            if let Some(spans) = spans {
                fields.insert(2, Datum::new(Value::Array(spans), label.clone()));
            }
            Datum::new(Value::Record(fields), label.clone())
        };
        let mut ranks = Vec::new();
        match spec {
            SearchSpec::Text {
                weights,
                any,
                prefix,
            } => {
                let Value::Text(query) = &*target.value else {
                    return Err(RunFault::InvalidValue.into());
                };
                self.allocate(keys.len().saturating_mul(32))?;
                let documents = keys
                    .iter()
                    .map(|key| {
                        let Value::Array(fields) = &*key.value else {
                            return Err(RunFault::InvalidValue.into());
                        };
                        self.charge(fields.len() as u64)?;
                        self.allocate(fields.len().saturating_mul(32))?;
                        fields
                            .iter()
                            .map(|field| match &*field.value {
                                Value::Text(text) => Ok(text.clone()),
                                _ => Err(RunFault::InvalidValue.into()),
                            })
                            .collect::<Step<Vec<_>>>()
                    })
                    .collect::<Step<Vec<_>>>()?;
                let options = search::Options {
                    weights: weights.as_ref().map(|weights| {
                        weights
                            .iter()
                            .map(|weight| f64::from_bits(weight.bits()))
                            .collect()
                    }),
                    any: *any,
                    prefix: *prefix,
                };
                let hits = search::search_text(&documents, query, &options, &mut self.fuel)
                    .map_err(numeric::fault)?;
                for hit in hits {
                    self.allocate(512usize.saturating_mul(1 + hit.spans.len()))?;
                    let spans = hit
                        .spans
                        .into_iter()
                        .map(|span| {
                            let fields = [span.field, span.start, span.end]
                                .into_iter()
                                .enumerate()
                                .map(|(id, value)| {
                                    (
                                        id as u32,
                                        Datum::new(
                                            Value::Number(Number::new(value as f64)),
                                            label.clone(),
                                        ),
                                    )
                                })
                                .collect();
                            Datum::new(Value::Record(fields), label.clone())
                        })
                        .collect();
                    ranks.push(record(hit.position, hit.score, Some(spans)));
                }
            }
            SearchSpec::Vector { metric } => {
                let target = available_vector(target);
                if let Some(target) = target {
                    let target = self.vector(target)?;
                    let metric = match metric {
                        Metric::Cosine => vector::Metric::Cosine,
                        Metric::Euclidean => vector::Metric::Euclidean,
                    };
                    let target = vector::Prepared::new(&target, metric, &mut self.fuel)
                        .map_err(numeric::fault)?;
                    let mut matches = Vec::new();
                    for (position, key) in keys.iter().enumerate() {
                        let Some(key) = available_vector(key) else {
                            continue;
                        };
                        let row = self.vector(key)?;
                        if let Some(distance) = target
                            .distance(
                                row.source(),
                                row.components().iter().copied(),
                                &mut self.fuel,
                            )
                            .map_err(numeric::fault)?
                        {
                            self.allocate(32)?;
                            matches.push((position, distance));
                        }
                    }
                    let comparisons =
                        matches.len() as u64 * u64::from(matches.len().next_power_of_two().ilog2());
                    self.charge(comparisons)?;
                    matches.sort_by(|(_, left), (_, right)| left.total_cmp(right));
                    for (position, distance) in matches {
                        self.allocate(512)?;
                        ranks.push(record(position, distance, None));
                    }
                }
            }
        }
        self.result(Value::Array(ranks), false)
    }
}

/// Views a direct or optional vector as a search key.
fn available_vector(value: &Datum) -> Option<&Value> {
    match &*value.value {
        Value::Undefined => None,
        Value::Some(value) => Some(&value.value),
        value => Some(value),
    }
}
