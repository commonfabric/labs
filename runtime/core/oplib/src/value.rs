//! Bit-preserving comparison of stored JSON-compatible rows.

#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
use serde_json::{Map, Value};

#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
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

#[cfg(any(feature = "server", not(target_arch = "wasm32")))]
/// Compares the stored field values of two materialized rows.
pub fn same_record(left: &Map<String, Value>, right: &Map<String, Value>) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .all(|(key, value)| right.get(key).is_some_and(|other| same_json(value, other)))
}

/// Static types supported by these function bodies.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScalarType {
    Bool,
    Int,
    Number,
    String,
    Unit,
}

/// Immutable scalar values. Binary64 holds its bits; strings hold UTF-16 units.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ScalarValue {
    Bool(bool),
    Int(i64),
    Number(u64),
    String(Vec<u16>),
    Unit,
}

impl ScalarValue {
    /// Returns the value's static type.
    pub fn ty(&self) -> ScalarType {
        match self {
            Self::Bool(_) => ScalarType::Bool,
            Self::Int(_) => ScalarType::Int,
            Self::Number(_) => ScalarType::Number,
            Self::String(_) => ScalarType::String,
            Self::Unit => ScalarType::Unit,
        }
    }
}
