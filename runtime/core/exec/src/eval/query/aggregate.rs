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
            .ok_or(Refusal::InvalidInput)?;
        let mut positions = crate::Positions::default();
        let mut groups = Vec::<(_, Datum, Vec<&OutputRow>)>::new();
        for row in rows {
            self.charge(1)?;
            let key = self.unary(key, &row.record)?;
            let id = self.derive(site, &key, DerivedKey::Group)?;
            let position = crate::position(&mut positions, id, groups.len());
            if position == groups.len() {
                groups.push((id, key, Vec::new()));
            } else {
                self.equal_key(&mut groups[position].1, &key)?;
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
        for (id, mut key, mut members) in groups {
            self.pass_choice(&mut key)?;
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
                let ty = columns.get(&field.0).ok_or(Refusal::InvalidInput)?;
                let rows = if aggregate.kind == AggregateKind::Collect {
                    source_order.as_deref().unwrap_or(&members)
                } else {
                    &members
                };
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(counts) = &self.grouped_counts {
                    let [first] = rows else {
                        return Err(Refusal::InvalidInput);
                    };
                    let n = counts.get(&first.id).ok_or(Refusal::Missing)?;
                    fields.insert(field.0, Datum::new(Value::Int(*n), self.computed()));
                    continue;
                }
                let value = self.aggregate(aggregate, *ty, rows)?;
                fields.insert(field.0, value);
            }
            let record = Datum::new(Value::Record(fields), self.computed());
            output.push(OutputRow {
                existence: None,
                id,
                record,
                order,
            });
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
            .ok_or(Refusal::InvalidInput)?;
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
                _ => return Err(Refusal::InvalidInput),
            },
            AggregateKind::Exists => Value::Bool(count != 0),
            AggregateKind::Collect => Value::Array(values),
            _ if values.is_empty() => {
                if let Some(id) = aggregate.empty {
                    return self.evaluator.constant_with_label(id, &self.computed());
                }
                Value::Undefined
            }
            AggregateKind::Min | AggregateKind::Max => {
                let mut values = values.into_iter();
                let mut best = values.next().ok_or(Refusal::InvalidInput)?;
                for value in values {
                    let cmp = match (&*best.value, &*value.value) {
                        // Numeric extrema propagate NaN and distinguish the two zeros.
                        (Value::Number(left), Value::Number(right)) => {
                            self.charge(1)?;
                            let a = f64::from_bits(left.bits());
                            let b = f64::from_bits(right.bits());
                            if a.is_nan() != b.is_nan() {
                                if b.is_nan() {
                                    best = value;
                                }
                                continue;
                            }
                            a.total_cmp(&b)
                        }
                        _ => order::values(&best.value, &value.value, &mut self.fuel)?,
                    };
                    if (aggregate.kind == AggregateKind::Min && cmp.is_gt())
                        || (aggregate.kind == AggregateKind::Max && cmp.is_lt())
                    {
                        best = value;
                    } else if cmp.is_eq() {
                        self.equal_key(&mut best, &value)?;
                    }
                }
                self.pass_choice(&mut best)?;
                return Ok(best);
            }
            AggregateKind::Sum | AggregateKind::Average => {
                self.charge(values.len())?;
                sum(ty, &values, aggregate.kind == AggregateKind::Average)?
            }
        };
        Ok(Datum::new(value, self.computed()))
    }

    pub(super) fn distinct(
        &mut self,
        rows: &[OutputRow],
        function: FunctionId,
        site: SiteId,
        row_type: TypeId,
    ) -> Result<Rows, Refusal> {
        let plan = self.evaluator.plan();
        let columns = matches!(plan.types[row_type.0 as usize], TypeDef::Row { .. })
            .then(|| columns(plan, row_type))
            .transpose()?;
        let mut seen = crate::Positions::default();
        let mut keys = Vec::new();
        for row in rows {
            self.charge(1)?;
            let value = self.unary(function, &row.record)?;
            let id = self.derive(site, &value, DerivedKey::Distinct)?;
            let position = crate::position(&mut seen, id, keys.len());
            if position == keys.len() {
                keys.push((id, value, Rc::clone(&row.order)));
            } else {
                self.equal_key(&mut keys[position].1, &value)?;
            }
        }
        // Scalar keys stay in first occurrence order. Rows use identity order.
        if columns.is_some() {
            stable_sort_by(&mut keys, |a, b| a.0.cmp(&b.0));
        }
        let mut output = Vec::with_capacity(keys.len());
        for (id, value, order) in keys {
            let value = self.canonical_distinct(value)?;
            let record = match (&columns, &*value.value) {
                (None, _) => value,
                (Some(columns), Value::Record(fields)) if fields.keys().eq(columns.keys()) => value,
                (Some(columns), _) if columns.len() == 1 => Datum::new(
                    Value::Record(PlanTable::from([(
                        *columns.keys().next().expect("one column"),
                        value,
                    )])),
                    self.computed(),
                ),
                _ => return Err(Refusal::InvalidInput),
            };
            output.push(OutputRow {
                existence: None,
                id,
                record,
                order: if columns.is_some() {
                    Rc::new(QueryOrder::Identity(id))
                } else {
                    order
                },
            });
        }
        Ok(output)
    }

    /// Equal keys can come from different people. Each part keeps only
    /// evidence shared by all occurrences with the same encoding (LABEL-116).
    pub(super) fn equal_key(&mut self, key: &mut Datum, other: &Datum) -> Result<(), Refusal> {
        self.charge(1)?;
        let same = match (&*key.value, &*other.value) {
            (Value::Record(_), Value::Record(more)) => {
                let Value::Record(fields) = Rc::make_mut(&mut key.value) else {
                    unreachable!()
                };
                for (id, field) in fields.iter_mut() {
                    self.equal_key(field, more.get(id).ok_or(Refusal::InvalidInput)?)?;
                }
                false
            }
            (Value::Some(_), Value::Some(more)) => {
                let Value::Some(inner) = Rc::make_mut(&mut key.value) else {
                    unreachable!()
                };
                self.equal_key(inner, more)?;
                false
            }
            (left, right) => left == right,
        };
        if same && key.label == other.label {
            return Ok(());
        }
        key.label = if same {
            self.labels
                .passed_on(
                    &[&key.label, &other.label],
                    LedBy::Data(&Observed::default()),
                )
                .map_err(|_| Refusal::Refused)?
        } else {
            cfc::join(self.labels, &key.label, &other.label)?
        };
        Ok(())
    }

    fn pass_choice(&mut self, value: &mut Datum) -> Result<(), Refusal> {
        value.label = self
            .labels
            .passed_on(&[&value.label], LedBy::Data(&self.observation))
            .map_err(|_| Refusal::Refused)?;
        Ok(())
    }

    pub(super) fn canonical_distinct(&mut self, mut value: Datum) -> Result<Datum, Refusal> {
        self.charge(1)?;
        let rebuilt = match &*value.value {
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
            _ => {
                self.pass_choice(&mut value)?;
                return Ok(value);
            }
        };
        cfc::include(self.labels, &self.observation, &mut value.label)?;
        Ok(Datum::new(rebuilt, value.label))
    }
}

fn sum(ty: &TypeDef, values: &[Datum], average: bool) -> Result<Value, Refusal> {
    if *ty == TypeDef::Number {
        let mut numbers = values.iter().map(|value| match *value.value {
            Value::Number(number) => Ok(f64::from_bits(number.bits())),
            _ => Err(Refusal::InvalidInput),
        });
        let first = numbers.next().ok_or(Refusal::InvalidInput)??;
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
            _ => Err(Refusal::InvalidInput),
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
    let coefficient = i64::try_from(sum).map_err(|_| Refusal::InvalidInput)?;
    Ok(match ty {
        TypeDef::Int => Value::Int(coefficient),
        TypeDef::Decimal { scale } => Value::Decimal {
            coefficient,
            scale: *scale,
        },
        _ => return Err(Refusal::InvalidInput),
    })
}
