//! Bit-preserving comparison of stored JSON-compatible rows.

use serde_json::{Map, Value};

/// Compares storage values, preserving numeric representation under objects
/// and arrays. Language numeric equality uses the operation's own semantics.
pub fn same_json(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) if left.is_f64() && right.is_f64() => {
            left.as_f64().map(f64::to_bits) == right.as_f64().map(f64::to_bits)
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| same_json(left, right))
        }
        (Value::Object(left), Value::Object(right)) => same_record(left, right),
        _ => left == right,
    }
}

/// Compares the stored field values of two materialized rows.
pub fn same_record(left: &Map<String, Value>, right: &Map<String, Value>) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .all(|(key, value)| right.get(key).is_some_and(|other| same_json(value, other)))
}
