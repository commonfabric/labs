//! Bounded public equijoins with keys derived from both input rows.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Context, FieldType, Read, Result, Row, Tables, invalid, table};

const MAX_OUTPUT: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    pub(super) table: String,
    key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Side {
    Left,
    Right,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Column {
    side: Side,
    field: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Join {
    #[serde(rename = "$")]
    _operator: String,
    pub(super) left: Input,
    pub(super) right: Input,
    columns: BTreeMap<String, Column>,
    limit: usize,
}

impl Join {
    pub(super) fn compile(tables: &Tables, expr: &Value) -> Result<Self> {
        let join: Self =
            serde_json::from_value(expr.clone()).map_err(|_| invalid("Invalid join descriptor"))?;
        let left = table(tables, &join.left.table)?;
        let right = table(tables, &join.right.table)?;
        let key_type = |schema: &super::Table, field: &str| match schema.fields.get(field) {
            _ if field == "$key" => Some("string"),
            Some(FieldType::String) => Some("string"),
            Some(FieldType::Integer) => Some("integer"),
            _ => None,
        };
        let key = key_type(left, &join.left.key);
        if !matches!(left.read, Read::All)
            || !matches!(right.read, Read::All)
            || key.is_none()
            || key != key_type(right, &join.right.key)
            || !(1..=MAX_OUTPUT).contains(&join.limit)
            || !(1..=32).contains(&join.columns.len())
            || join.columns.iter().any(|(name, column)| {
                let schema = match column.side {
                    Side::Left => left,
                    Side::Right => right,
                };
                name.starts_with('$')
                    || !schema.has_field(&column.field)
                    || matches!(schema.fields.get(&column.field), Some(FieldType::Json))
            })
        {
            return Err(invalid(
                "Join needs public rows, matching scalar keys and bounded scalar output",
            ));
        }
        Ok(join)
    }

    pub(super) fn evaluate(&self, context: &Context) -> Result<Value> {
        // Retain references into the two snapshots. A right key may match
        // several rows, which remain ordered by their own row keys.
        let left = context.relation(&self.left.table)?;
        let right = context.relation(&self.right.table)?;
        let mut grouped = BTreeMap::<Key<'_>, Vec<(&str, &Row)>>::new();
        for (id, row) in right.as_deref().into_iter().flatten() {
            grouped
                .entry(key(id, row, &self.right.key)?)
                .or_default()
                .push((id, row));
        }
        let mut pairs = Vec::new();
        for (left_id, left_row) in left.as_deref().into_iter().flatten() {
            let Some(matches) = grouped.get(&key(left_id, left_row, &self.left.key)?) else {
                continue;
            };
            for &(right_id, right_row) in matches {
                let mut row = Row::new();
                for (output, column) in &self.columns {
                    let (id, source) = match column.side {
                        Side::Left => (left_id.as_str(), left_row),
                        Side::Right => (right_id, right_row),
                    };
                    let value = if column.field == "$key" {
                        json!(id)
                    } else {
                        source
                            .get(&column.field)
                            .ok_or_else(invalid_snapshot)?
                            .clone()
                    };
                    row.insert(output.clone(), value);
                }
                let pair =
                    serde_json::to_string(&(left_id, right_id)).map_err(|_| invalid_snapshot())?;
                row.insert("$key".into(), Value::String(pair));
                pairs.push(Value::Object(row));
                if pairs.len() == self.limit {
                    return Ok(Value::Array(pairs));
                }
            }
        }
        Ok(Value::Array(pairs))
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Key<'a> {
    Text(&'a str),
    Integer(i64),
}

fn key<'a>(id: &'a str, row: &'a Row, field: &str) -> Result<Key<'a>> {
    if field == "$key" {
        return Ok(Key::Text(id));
    }
    let value = row.get(field).ok_or_else(invalid_snapshot)?;
    if let Some(value) = value.as_str() {
        Ok(Key::Text(value))
    } else if let Some(value) = value.as_i64() {
        Ok(Key::Integer(value))
    } else {
        Err(invalid_snapshot())
    }
}

fn invalid_snapshot() -> super::Failure {
    super::failure(
        "invalid_snapshot",
        "A stored row does not match the join schema",
    )
}
