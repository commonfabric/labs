//! Groups matching contributors before projecting each row of a public window.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{
    Context, FieldType, Result, Row, Tables,
    expression::{record, string, verify_keys},
    failure, invalid,
    join::{Input, Key, checked_inputs, checked_limit, key},
    safe_integer,
};

enum Aggregate {
    Count,
    Sum { field: String },
    Min { field: String },
    Max { field: String },
}

impl Aggregate {
    fn field(&self) -> Option<&str> {
        match self {
            Self::Count => None,
            Self::Sum { field } | Self::Min { field } | Self::Max { field } => Some(field),
        }
    }

    fn add(&self, accumulator: Option<i64>, row: &Row) -> Result<Option<i64>> {
        let n = if let Some(field) = self.field() {
            row.get(field)
                .and_then(safe_integer)
                .ok_or_else(|| failure("invalid_snapshot", "Invalid grouped Integer"))?
        } else {
            1
        };
        let total = match self {
            Self::Count | Self::Sum { .. } => accumulator
                .unwrap_or(0)
                .checked_add(n)
                .filter(|value| value.unsigned_abs() <= 9_007_199_254_740_991)
                .ok_or_else(|| failure("range_error", "Grouped sum exceeds safe Integer"))?,
            Self::Min { .. } => accumulator.map_or(n, |previous| previous.min(n)),
            Self::Max { .. } => accumulator.map_or(n, |previous| previous.max(n)),
        };
        Ok(Some(total))
    }

    fn result(&self, total: Option<i64>) -> Value {
        match self {
            Self::Count | Self::Sum { .. } => json!(total.unwrap_or(0)),
            Self::Min { .. } | Self::Max { .. } => json!(total),
        }
    }
}

pub(super) struct Grouped {
    pub(super) left: Input,
    pub(super) right: Input,
    columns: Vec<(String, String)>,
    aggregates: Vec<(String, Aggregate)>,
    limit: usize,
}

impl Grouped {
    pub(super) fn compile(tables: &Tables, expr: &Value) -> Result<Self> {
        let object = record(expr)?;
        verify_keys(
            object,
            &["$", "left", "right", "columns", "aggregates", "limit"],
        )?;
        let columns = record(&expr["columns"])?
            .iter()
            .map(|(name, value)| {
                let field = value
                    .as_str()
                    .ok_or_else(|| invalid("Expected a stored field name"))?;
                Ok((name.clone(), field.to_owned()))
            })
            .collect::<Result<_>>()?;
        let aggregates = record(&expr["aggregates"])?
            .iter()
            .map(|(name, value)| {
                let spec = record(value)?;
                let op = string(spec, "op")?;
                let aggregate = if op == "count" {
                    verify_keys(spec, &["op"])?;
                    Aggregate::Count
                } else {
                    verify_keys(spec, &["op", "field"])?;
                    let field = string(spec, "field")?.into();
                    match op {
                        "sum" => Aggregate::Sum { field },
                        "min" => Aggregate::Min { field },
                        "max" => Aggregate::Max { field },
                        _ => return Err(invalid("Unknown grouped aggregate")),
                    }
                };
                Ok((name.clone(), aggregate))
            })
            .collect::<Result<_>>()?;
        let grouped = Self {
            left: Input::parse(&expr["left"])?,
            right: Input::parse(&expr["right"])?,
            columns,
            aggregates,
            limit: checked_limit(&expr["limit"])?,
        };
        let (left, right) = checked_inputs(tables, &grouped.left, &grouped.right)?;
        if !(1..=16).contains(&grouped.aggregates.len())
            || grouped.columns.len() > 16
            || grouped.columns.iter().any(|(name, field)| {
                name.starts_with('$')
                    || grouped.aggregates.iter().any(|(output, _)| output == name)
                    || !left
                        .fields
                        .get(field)
                        .is_some_and(|kind| !matches!(kind, FieldType::Json))
            })
            || grouped.aggregates.iter().any(|(name, aggregate)| {
                name.starts_with('$')
                    || aggregate.field().is_some_and(|field| {
                        !matches!(right.fields.get(field), Some(FieldType::Integer))
                    })
            })
        {
            return Err(invalid("Grouped summary requires bounded scalar columns"));
        }
        Ok(grouped)
    }

    pub(super) fn evaluate(&self, context: &Context) -> Result<Value> {
        let left = context.relation(&self.left.table)?;
        let right = context.relation(&self.right.table)?;
        let outer = left.as_deref().into_iter().flatten().take(self.limit);
        let mut groups = BTreeMap::<Key<'_>, Vec<Option<i64>>>::new();
        for (id, row) in outer.clone() {
            groups
                .entry(key(id, row, &self.left.key)?)
                .or_insert_with(|| vec![None; self.aggregates.len()]);
        }
        if !groups.is_empty() {
            for (id, row) in right.as_deref().into_iter().flatten() {
                if let Some(totals) = groups.get_mut(&key(id, row, &self.right.key)?) {
                    for (total, (_, aggregate)) in totals.iter_mut().zip(&self.aggregates) {
                        *total = aggregate.add(*total, row)?;
                    }
                }
            }
        }
        Ok(Value::Array(
            outer
                .map(|(id, row)| {
                    let totals = &groups[&key(id, row, &self.left.key)?];
                    let mut result = Row::new();
                    for (output, field) in &self.columns {
                        result.insert(
                            output.clone(),
                            row.get(field).cloned().ok_or_else(|| {
                                failure("invalid_snapshot", "Missing grouped output column")
                            })?,
                        );
                    }
                    for ((output, aggregate), total) in self.aggregates.iter().zip(totals) {
                        result.insert(output.clone(), aggregate.result(*total));
                    }
                    result.insert("$key".into(), json!(id));
                    Ok(Value::Object(result))
                })
                .collect::<Result<_>>()?,
        ))
    }
}
