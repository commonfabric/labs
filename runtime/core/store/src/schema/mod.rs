//! Maps executable relation identifiers to durable columns, indexes, and layouts.

#![forbid(unsafe_code)]

pub mod key;
pub mod packed;

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod plan;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub(crate) use plan::*;

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::{LineageId, RelationId};
use commonfabric_core_oplib::text::Text;
use serde::{Deserialize, Serialize};

/// A relation identifier within its plan lineage.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct RelationKey {
    pub lineage: LineageId,
    pub relation: RelationId,
}

/// An ordered access path. Expiry has a separate engine-only entry point.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Index {
    Declared(u32),
    Inverse(u32),
    Owner,
}

/// A present row value. Missing fields are omitted from records and rows.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Unit,
    Bool(bool),
    Number(u64),
    Int(i64),
    Decimal(i64),
    Text(#[serde(with = "serde_bytes")] Vec<u8>),
    Bytes(#[serde(with = "serde_bytes")] Vec<u8>),
    Ref([u8; 32]),
    Enum(u32),
    Record(BTreeMap<u32, Value>),
    Union(u32, Option<Box<Value>>),
    Array(Vec<Option<Value>>),
    Vector(Vec<u32>),
    /// A reference or scalar whose canonical bytes are supplied by its type.
    Opaque(#[serde(with = "serde_bytes")] Vec<u8>),
}

impl Value {
    /// Uses the operator library's code-point text representation.
    pub fn text(text: &Text) -> Self {
        Self::Text(text.index_key().to_vec())
    }

    /// Uses the IR's canonical representation of binary64 values.
    pub fn number(value: f64) -> Self {
        Self::Number(commonfabric_core_ir::plan::Number::new(value).bits())
    }
}

#[cfg(test)]
mod tests;
