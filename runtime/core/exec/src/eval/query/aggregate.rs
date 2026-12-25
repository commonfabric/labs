//! Recomputes aggregation and distinct output from current contributors.

use super::*;

impl Read<'_, '_> {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn group(
        &mut self,
        rows: &[OutputRow],
        key: FunctionId,
        aggregates: &PlanTable<FieldId, Aggregate>,
        (site, row_type): (SiteId, TypeId),
    ) -> Result<Rows, Refusal> {
        let columns = columns(self.evaluator.plan(), row_type)?;
        let key_field = *columns
            .keys()
            .find(|field| !aggregates.contains_key(&FieldId(**field)))
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            })?;
        let mut positions = crate::Positions::default();
        let mut groups = Vec::<(_, Datum, Vec<&OutputRow>)>::new();
        for row in rows {
            self.charge(1)?;
            let key = self.unary(key, &row.record)?;
            let id = self.derive(site, &key, DerivedKey::Group)?;
            let position = crate::position(&mut positions, id, groups.len());
            if position == groups.len() {
                groups.push((id, key, Vec::new()));
            }
            groups[position].2.push(row);
        }
        let mut output = Vec::with_capacity(groups.len());
        let collect = aggregates
            .values()
            .any(|a| a.kind == AggregateKind::Collect);
        let scalar = aggregates
            .values()
            .any(|a| a.kind != AggregateKind::Collect);
        for (id, key, mut members) in groups {
            let order = members[0].order.clone();
            // Scalar reductions use identifier order. Collect keeps source occurrences.
            let source_order = if collect && scalar {
                self.charge(members.len())?;
                Some(members.clone())
            } else {
                None
            };
            if scalar {
                self.charge(
                    members
                        .len()
                        .saturating_mul(members.len().ilog2() as usize + 1),
                )?;
                stable_sort_by(&mut members, |a, b| a.id.cmp(&b.id));
            }
            let mut fields = PlanTable::from([(key_field, key)]);
            for (field, aggregate) in aggregates {
                let ty = columns.get(&field.0).ok_or_else(|| {
                    eprintln!("REF {}:{}", file!(), line!());
                    Refusal::InvalidInput
                })?;
                let rows = if aggregate.kind == AggregateKind::Collect {
                    source_order.as_deref().unwrap_or(&members)
                } else {
                    &members
                };
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(counts) = &self.grouped_counts {
                    let [first] = rows else {
                        return Err({
                            eprintln!("REF {}:{}", file!(), line!());
                            Refusal::InvalidInput
                        });
                    };
                    let n = counts.get(&first.id).ok_or_else(|| {
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::Missing
                    })?;
                    fields.insert(
                        field.0,
                        Datum::new(Value::Int(*n), self.observation.clone()),
                    );
                    continue;
                }
                let value = self.aggregate(aggregate, *ty, rows)?;
                fields.insert(field.0, value);
            }
            let record = Datum::new(Value::Record(fields), self.observation.clone());
            output.push(OutputRow { id, record, order });
        }
        Ok(output)
    }

    fn aggregate(
        &mut self,
        aggregate: &Aggregate,
        ty: TypeId,
        rows: &[&OutputRow],
    ) -> Result<Datum, Refusal> {
        let ty = self
            .evaluator
            .plan()
            .types
            .get(ty.0 as usize)
            .ok_or_else(|| {
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            })?;
        let mut count = 0;
        let mut values = Vec::new();
        for row in rows {
            self.charge(1)?;
            if let Some(predicate) = aggregate.predicate
                && !self.predicate(predicate, row)?
            {
                continue;
            }
            if aggregate.kind == AggregateKind::Collect {
                values.push(row.record.clone());
            } else if let Some(function) = aggregate.value {
                let value = self.unary(function, &row.record)?;
                self.value(&value)?;
                if *value.value == Value::Undefined {
                    continue;
                }
                values.push(value);
            }
            count += 1;
        }
        let value = match aggregate.kind {
            AggregateKind::Count => match ty {
                TypeDef::Int => Value::Int(count),
                TypeDef::Number => Value::Number(Number::new(count as f64)),
                _ => {
                    return Err({
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::InvalidInput
                    });
                }
            },
            AggregateKind::Exists => Value::Bool(count != 0),
            AggregateKind::Collect => Value::Array(values),
            _ if values.is_empty() => {
                if let Some(id) = aggregate.empty {
                    return self.evaluator.constant_with_label(id, &self.observation);
                }
                Value::Undefined
            }
            AggregateKind::Min | AggregateKind::Max => {
                let mut best = &values[0];
                for value in &values[1..] {
                    let cmp = order::values(&best.value, &value.value, &mut self.fuel)?;
                    if (aggregate.kind == AggregateKind::Min && cmp.is_gt())
                        || (aggregate.kind == AggregateKind::Max && cmp.is_lt())
                    {
                        best = value;
                    }
                }
                let label = cfc::join(self.labels, &self.observation, &best.label)?;
                return Ok(Datum::new((*best.value).clone(), label));
            }
            AggregateKind::Sum | AggregateKind::Average => {
                self.charge(values.len())?;
                sum(ty, &values, aggregate.kind == AggregateKind::Average)?
            }
        };
        Ok(Datum::new(value, self.observation.clone()))
    }

    pub(super) fn distinct(
        &mut self,
        rows: &[OutputRow],
        function: FunctionId,
        site: SiteId,
        row_type: TypeId,
    ) -> Result<Rows, Refusal> {
        let columns = columns(self.evaluator.plan(), row_type)?;
        let mut seen = crate::Positions::default();
        let mut keys = Vec::new();
        for row in rows {
            self.charge(1)?;
            let value = self.unary(function, &row.record)?;
            let id = self.derive(site, &value, DerivedKey::Distinct)?;
            if crate::position(&mut seen, id, keys.len()) == keys.len() {
                keys.push((id, value));
            }
        }
        // Keep the first source occurrence of each identity in identity order.
        stable_sort_by(&mut keys, |a, b| a.0.cmp(&b.0));
        let mut output = Vec::with_capacity(keys.len());
        for (id, value) in keys {
            let value = self.canonical_distinct(value)?;
            let record = match &*value.value {
                Value::Record(fields) if fields.keys().eq(columns.keys()) => value,
                _ if columns.len() == 1 => Datum::new(
                    Value::Record(PlanTable::from([(
                        *columns.keys().next().expect("one column"),
                        value,
                    )])),
                    self.observation.clone(),
                ),
                _ => {
                    return Err({
                        eprintln!("REF {}:{}", file!(), line!());
                        Refusal::InvalidInput
                    });
                }
            };
            output.push(OutputRow {
                id,
                record,
                order: Rc::new(QueryOrder::Identity(id)),
            });
        }
        Ok(output)
    }

    pub(super) fn canonical_distinct(&mut self, value: Datum) -> Result<Datum, Refusal> {
        self.charge(1)?;
        let label = cfc::join(self.labels, &self.observation, &value.label)?;
        let value = match &*value.value {
            Value::Number(number) if number.bits() == (-0.0_f64).to_bits() => {
                Value::Number(Number::new(0.0))
            }
            Value::Record(fields) => {
                let mut canonical = PlanTable::new();
                for (&id, field) in fields {
                    canonical.insert(id, self.canonical_distinct(field.clone())?);
                }
                Value::Record(canonical)
            }
            value => value.clone(),
        };
        Ok(Datum::new(value, label))
    }
}

fn sum(ty: &TypeDef, values: &[Datum], average: bool) -> Result<Value, Refusal> {
    if *ty == TypeDef::Number {
        let mut numbers = values.iter().map(|value| match *value.value {
            Value::Number(number) => Ok(f64::from_bits(number.bits())),
            _ => Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            }),
        });
        let first = numbers.next().ok_or_else(|| {
            eprintln!("REF {}:{}", file!(), line!());
            Refusal::InvalidInput
        })??;
        let sum = numbers.try_fold(first, |sum, value| Ok(sum + value?))?;
        let result = if average {
            sum / values.len() as f64
        } else {
            sum
        };
        return Ok(Value::Number(Number::new(result)));
    }
    let mut sum = values
        .iter()
        .try_fold(0_i128, |sum, value| match (ty, &*value.value) {
            (TypeDef::Int, Value::Int(value)) => Ok(sum + i128::from(*value)),
            (TypeDef::Decimal { scale: required }, Value::Decimal { coefficient, scale })
                if required == scale =>
            {
                Ok(sum + i128::from(*coefficient))
            }
            _ => Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            }),
        })?;
    if average {
        let count = values.len() as i128;
        let half = (sum % count).abs() * 2;
        let sign = sum.signum();
        sum /= count;
        if matches!(ty, TypeDef::Decimal { .. })
            && (half > count || (half == count && sum % 2 != 0))
        {
            sum += sign;
        }
    }
    let coefficient = i64::try_from(sum).map_err(|_| {
        eprintln!("REF {}:{}", file!(), line!());
        Refusal::InvalidInput
    })?;
    Ok(match ty {
        TypeDef::Int => Value::Int(coefficient),
        TypeDef::Decimal { scale } => Value::Decimal {
            coefficient,
            scale: *scale,
        },
        _ => {
            return Err({
                eprintln!("REF {}:{}", file!(), line!());
                Refusal::InvalidInput
            });
        }
    })
}
