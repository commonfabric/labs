//! Maps executable relation identifiers to durable columns, indexes, and layouts.

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
pub mod admin;
pub mod key;
pub mod outcome;
pub mod packed;
pub mod projection;

#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod plan;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod semantic;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub(crate) use plan::*;

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::{LineageId, RelationId};
use commonfabric_core_oplib::text::Text;
#[cfg(any(feature = "server", test))]
use serde::{Deserialize, Serialize};

/// Durable codes in increasing order of authority (SPACE-10).
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
#[repr(u8)]
pub enum Role {
    Sender = 0,
    Reader = 1,
    Writer = 2,
    Owner = 3,
}

impl Role {
    pub const ALL: [Self; 4] = [Self::Sender, Self::Reader, Self::Writer, Self::Owner];

    /// The static identifier used by text presentation surfaces.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sender => "sender",
            Self::Reader => "reader",
            Self::Writer => "writer",
            Self::Owner => "owner",
        }
    }
}

/// A relation identifier within its plan lineage.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct RelationKey {
    pub lineage: LineageId,
    pub relation: RelationId,
}

/// An ordered access path. Expiry has a separate engine-only entry point.
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Index {
    Declared(u32),
    Inverse(u32),
    Owner,
}

/// Server evidence retained with the reference through copies and recovery.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(any(feature = "server", test), derive(Serialize, Deserialize))]
pub struct Upload {
    pub id: [u8; 32],
    pub received_at: u64,
    /// Whether a server downloaded the file from an address that a person or
    /// their agent gave. A row leaves it out when it is false.
    #[cfg_attr(
        any(feature = "server", test),
        serde(default, skip_serializing_if = "std::ops::Not::not")
    )]
    pub from_address: bool,
}

/// A file's opaque content identity, scoped to its originating store.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(any(feature = "server", test), derive(Serialize, Deserialize))]
pub struct BlobRef {
    pub space: [u8; 32],
    pub hash: [u8; 32],
    pub media_type: String,
    pub size: u64,
    /// Omitted from client projections and from language equality.
    pub upload: Option<Box<Upload>>,
}

/// A present row value. Missing fields are omitted from records and rows.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(any(feature = "server", test), derive(Serialize, Deserialize))]
pub enum Value {
    Unit,
    Bool(bool),
    Number(u64),
    Int(i64),
    /// An exact coefficient with its type's base-ten scale.
    Decimal {
        coefficient: i64,
        scale: u32,
    },
    Text(#[cfg_attr(any(feature = "server", test), serde(with = "serde_bytes"))] Vec<u8>),
    Bytes(#[cfg_attr(any(feature = "server", test), serde(with = "serde_bytes"))] Vec<u8>),
    Ref([u8; 32]),
    Enum(u32),
    Record(BTreeMap<u32, Value>),
    Union(
        u32,
        #[cfg_attr(any(feature = "server", test), serde(with = "presence"))] Option<Box<Value>>,
    ),
    Array(
        #[cfg_attr(any(feature = "server", test), serde(with = "presence::array"))]
        Vec<Option<Value>>,
    ),
    Vector(Vec<u32>),
    Blob(Box<BlobRef>),
    /// A reference or scalar whose canonical bytes are supplied by its type.
    Opaque(#[cfg_attr(any(feature = "server", test), serde(with = "serde_bytes"))] Vec<u8>),
}

impl Value {
    /// Estimates decoded payload including nested slots and external values.
    pub fn decoded_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + match self {
                Self::Text(v) | Self::Bytes(v) | Self::Opaque(v) => v.len(),
                Self::Record(fields) => fields.values().map(Self::decoded_bytes).sum(),
                Self::Array(items) => items
                    .iter()
                    .map(|v| {
                        v.as_ref()
                            .map_or(std::mem::size_of::<Self>(), Self::decoded_bytes)
                    })
                    .sum(),
                Self::Union(_, Some(v)) => v.decoded_bytes(),
                Self::Vector(v) => v.len() * std::mem::size_of::<u32>(),
                Self::Blob(v) => std::mem::size_of::<BlobRef>() + v.media_type.len(),
                _ => 0,
            }
    }

    /// Estimates the memory a clone retains, including upload evidence and
    /// a tree node per nonempty record, even inside arrays.
    pub fn retained_bytes(&self) -> usize {
        match self {
            Self::Record(fields) => {
                size_of::<Self>()
                    + if fields.is_empty() {
                        0
                    } else {
                        1024 + 128 * fields.len()
                    }
                    + fields.values().map(Self::retained_bytes).sum::<usize>()
            }
            Self::Array(items) => {
                size_of::<Self>()
                    + items
                        .iter()
                        .map(|v| {
                            v.as_ref()
                                .map_or(size_of::<Option<Self>>(), Self::retained_bytes)
                        })
                        .sum::<usize>()
            }
            Self::Union(_, Some(v)) => size_of::<Self>() + Self::retained_bytes(v),
            Self::Blob(blob) => {
                self.decoded_bytes() + blob.upload.as_deref().map_or(0, std::mem::size_of_val)
            }
            _ => self.decoded_bytes(),
        }
    }

    /// Uses the operator library's code-point text representation.
    pub fn text(text: &Text) -> Self {
        Self::Text(text.index_key().to_vec())
    }

    /// Uses the IR's canonical representation of binary64 values.
    pub fn number(value: f64) -> Self {
        Self::Number(commonfabric_core_ir::plan::Number::new(value).bits())
    }
}

// Each optional position has an explicit tag in the compound wire format.
#[cfg(any(feature = "server", test))]
mod presence {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    enum Presence<T> {
        Absent,
        Present(T),
    }

    impl<T> From<Option<T>> for Presence<T> {
        fn from(value: Option<T>) -> Self {
            match value {
                None => Self::Absent,
                Some(value) => Self::Present(value),
            }
        }
    }

    impl<T> From<Presence<T>> for Option<T> {
        fn from(value: Presence<T>) -> Self {
            match value {
                Presence::Absent => None,
                Presence::Present(value) => Some(value),
            }
        }
    }

    pub(super) fn serialize<T: Serialize, S: Serializer>(
        value: &Option<T>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        Presence::from(value.as_ref()).serialize(serializer)
    }

    pub(super) fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
        decoder: D,
    ) -> Result<Option<T>, D::Error> {
        Presence::deserialize(decoder).map(Option::from)
    }

    pub(super) mod array {
        use super::*;

        pub(in crate::schema) fn serialize<T: Serialize, S: Serializer>(
            values: &[Option<T>],
            serializer: S,
        ) -> Result<S::Ok, S::Error> {
            serializer.collect_seq(values.iter().map(|value| Presence::from(value.as_ref())))
        }

        pub(in crate::schema) fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
            decoder: D,
        ) -> Result<Vec<Option<T>>, D::Error> {
            Vec::<Presence<T>>::deserialize(decoder)
                .map(|values| values.into_iter().map(Option::from).collect())
        }
    }
}

#[cfg(test)]
mod tests;
