//! Recomputes group membership and aggregate contributions in snapshot order.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::*;

use super::{Datum, Machine, QueryRow, RunFault, Step, Value, keys::DeriveKey, numeric};

impl Machine<'_, '_, '_> {
    /// Groups by canonical identity, preserving the input order of first occurrences.
    pub(super) fn group_rows(
        &mut self,
        rows: &[QueryRow],
        key: FunctionId,
        aggregates: &BTreeMap<FieldId, Aggregate>,
        (site, row_type): (SiteId, TypeId),
        calls: usize,
    ) -> Step<Vec<QueryRow>> {
        let columns = self.query_fields(row_type)?;
        let key_field = columns
            .keys()
            .find(|field| !aggregates.contains_key(field))
            .ok_or(RunFault::InvalidPlan)?;
        let mut groups: Vec<(_, Datum, Vec<&QueryRow>)> = Vec::new();
        let mut positions = BTreeMap::new();
        for row in rows {
            let key = self.query_function(key, vec![row.record.clone()], calls)?;
            let id = self.query_key_id(site, &key, DeriveKey::Group)?;
            self.reserve_query_values(1, 128)?;
            let position = *positions.entry(id).or_insert(groups.len());
            if position == groups.len() {
                groups.push((id, key, Vec::new()));
            } else {
                self.equal_key(&mut groups[position].1, &key)?;
            }
            groups
                .get_mut(position)
                .ok_or(RunFault::InvalidPlan)?
                .2
                .push(row);
        }

        let mut output = Vec::new();
        for (id, key, mut members) in groups {
            let order = members.first().ok_or(RunFault::InvalidPlan)?.order.clone();
            // Scalar aggregates use identifier order (VIEW-25). Collected rows
            // retain the input order, including duplicate occurrences.
            let collects = aggregates
                .values()
                .any(|a| a.kind == AggregateKind::Collect);
            let scalar = aggregates
                .values()
                .any(|a| a.kind != AggregateKind::Collect);
            let source_order = if collects && scalar {
                self.reserve_query_values(members.len(), 8)?;
                Some(members.clone())
            } else {
                None
            };
            if scalar {
                self.charge_sort(members.len())?;
                members.sort_by_key(|row| row.id);
            }
            self.reserve_query_values(aggregates.len() + 1, 64)?;
            let mut fields = BTreeMap::from([(key_field.0, self.with_branch(key)?)]);
            for (field, aggregate) in aggregates {
                let ty = columns.get(field).ok_or(RunFault::InvalidPlan)?.ty;
                let rows = if aggregate.kind == AggregateKind::Collect {
                    source_order.as_deref().unwrap_or(&members)
                } else {
                    &members
                };
                let value = self.aggregate(aggregate, ty, rows, calls)?;
                fields.insert(field.0, value);
            }
            let label = self.operation_label()?;
            self.push_query_row(
                &mut output,
                QueryRow {
                    id,
                    record: Datum::new(Value::Record(fields), label),
                    order,
                },
            )?;
        }
        Ok(output)
    }

    fn aggregate(
        &mut self,
        aggregate: &Aggregate,
        ty: TypeId,
        rows: &[&QueryRow],
        calls: usize,
    ) -> Step<Datum> {
        let mut count = 0;
        let mut values = Vec::new();
        for row in rows {
            self.charge(1)?;
            if let Some(predicate) = aggregate.predicate
                && !self.query_predicate(predicate, row, calls)?
            {
                continue;
            }
            if aggregate.kind == AggregateKind::Collect {
                self.reserve_query_values(1, 32)?;
                values.push(row.record.clone());
            } else if let Some(function) = aggregate.value {
                let value = self.query_function(function, vec![row.record.clone()], calls)?;
                self.query_key(&value)?;
                if *value.value == Value::Undefined {
                    continue;
                }
                self.reserve_query_values(1, 32)?;
                values.push(value);
            }
            count += 1;
        }

        let result = match aggregate.kind {
            AggregateKind::Count => match self.plan.types.get(ty.0 as usize) {
                Some(TypeDef::Int) => Value::Int(count),
                Some(TypeDef::Number) => numeric::number(count as f64),
                _ => return Err(RunFault::InvalidPlan.into()),
            },
            AggregateKind::Exists => Value::Bool(count != 0),
            AggregateKind::Collect => Value::Array(values),
            _ if values.is_empty() => match aggregate.empty {
                Some(constant) => return self.constant(constant),
                None => Value::Undefined,
            },
            AggregateKind::Min | AggregateKind::Max
                if matches!(self.plan.types.get(ty.0 as usize), Some(TypeDef::Number)) =>
            {
                let mut numbers = values.iter().map(|value| numeric::as_number(&value.value));
                let mut best = numbers.next().ok_or(RunFault::InvalidValue)??;
                for number in numbers {
                    self.charge(1)?;
                    let number = number?;
                    if best.is_nan() || number.is_nan() {
                        best = f64::NAN;
                    } else if (aggregate.kind == AggregateKind::Min
                        && number.total_cmp(&best).is_lt())
                        || (aggregate.kind == AggregateKind::Max && number.total_cmp(&best).is_gt())
                    {
                        best = number;
                    }
                }
                let result = numeric::number(best);
                let mut sources = values.iter().filter(|item| *item.value == result);
                if let Some(source) = sources.next() {
                    let mut selected = source.clone();
                    for other in sources {
                        self.equal_key(&mut selected, other)?;
                    }
                    return self.with_branch(selected);
                }
                result
            }
            AggregateKind::Min | AggregateKind::Max => {
                let (first, rest) = values.split_first().ok_or(RunFault::InvalidPlan)?;
                let mut best = first.clone();
                for value in rest {
                    let order = self.compare_query_values(&best.value, &value.value)?;
                    if (aggregate.kind == AggregateKind::Min && order.is_gt())
                        || (aggregate.kind == AggregateKind::Max && order.is_lt())
                    {
                        best = value.clone();
                    } else if order.is_eq() {
                        self.equal_key(&mut best, value)?;
                    }
                }
                return self.with_branch(best);
            }
            AggregateKind::Sum | AggregateKind::Average => {
                self.aggregate_sum(ty, &values, aggregate.kind == AggregateKind::Average)?
            }
        };
        Ok(Datum::new(result, self.operation_label()?))
    }

    /// Accumulates integer and decimal terms exactly before narrowing the final result.
    fn aggregate_sum(&mut self, ty: TypeId, values: &[Datum], average: bool) -> Step<Value> {
        let count = values.len();
        match self.plan.types.get(ty.0 as usize) {
            Some(TypeDef::Number) => {
                let (first, rest) = values.split_first().ok_or(RunFault::InvalidPlan)?;
                let mut sum = numeric::as_number(&first.value)?;
                for value in rest {
                    self.charge(1)?;
                    sum += numeric::as_number(&value.value)?;
                }
                Ok(numeric::number(if average {
                    sum / count as f64
                } else {
                    sum
                }))
            }
            Some(ty @ (TypeDef::Int | TypeDef::Decimal { .. })) => {
                let mut sum = 0_i128;
                for value in values {
                    self.charge(1)?;
                    let coefficient = match (&*value.value, ty) {
                        (Value::Int(n), TypeDef::Int) => *n,
                        (
                            Value::Decimal { coefficient, scale },
                            TypeDef::Decimal { scale: required },
                        ) if scale == required => *coefficient,
                        _ => return Err(RunFault::InvalidValue.into()),
                    };
                    sum += i128::from(coefficient);
                }
                if average {
                    let rounding = match ty {
                        TypeDef::Int => Rounding::TowardZero,
                        _ => Rounding::HalfEven,
                    };
                    sum = numeric::round_ratio(sum, count as i128, Some(&rounding))?;
                }
                let sum = i64::try_from(sum).map_err(|_| RunFault::IntegerOverflow)?;
                Ok(match ty {
                    TypeDef::Decimal { scale } => Value::Decimal {
                        coefficient: sum,
                        scale: *scale,
                    },
                    _ => Value::Int(sum),
                })
            }
            _ => Err(RunFault::InvalidPlan.into()),
        }
    }
}
