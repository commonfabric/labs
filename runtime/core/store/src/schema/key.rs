//! Encodes field keys with language ordering and explicit absence.

mod compound;

use std::fmt;

use commonfabric_core_oplib::text::Text;
#[cfg(any(feature = "server", test))]
use serde::{Deserialize, Serialize};

use super::Value;

/// Physical encoding of a column's present values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(any(feature = "server", test), derive(Serialize, Deserialize))]
pub enum Kind {
    Unit,
    Bool,
    Number,
    Int,
    Decimal(u32),
    Text,
    Bytes,
    Ref,
    Enum,
    Opaque,
    Compound,
}

/// The stored bytes of `-0` and of `0` in a field of type `number | null`. Such
/// a value is the second case of a union.
const NULLABLE_NEGATIVE_ZERO: &[u8] =
    b"\x81\xa5Union\x92\x01\x81\xa7Present\x81\xa6Number\xcf\x80\0\0\0\0\0\0\0";
const NULLABLE_ZERO: &[u8] = b"\x81\xa5Union\x92\x01\x81\xa7Present\x81\xa6Number\0";

/// A value or byte sequence that does not match its column's encoding.
#[derive(Debug)]
pub struct InvalidKey;

impl fmt::Display for InvalidKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Invalid value or bytes for stored column")
    }
}

impl std::error::Error for InvalidKey {}

/// The leading part of every index key, compared ascending in both directions.
pub fn presence(value: Option<&Value>) -> u8 {
    u8::from(value.is_none())
}

/// Encodes a key with absent values last in each direction.
pub fn encode(kind: Kind, value: Option<&Value>, descending: bool) -> Result<Vec<u8>, InvalidKey> {
    let stored = value.map(|value| kind.store(value)).transpose()?;
    let mut key = Vec::new();
    append_ordered(
        &mut key,
        stored.as_deref().map(|bytes| kind.order_bytes(bytes)),
        descending,
    );
    Ok(key)
}

/// Appends a self-delimiting component in the requested direction.
pub(crate) fn append_ordered(key: &mut Vec<u8>, bytes: Option<&[u8]>, descending: bool) {
    key.push(u8::from(bytes.is_none()));
    if let Some(bytes) = bytes {
        for &byte in bytes {
            key.extend(if descending { [0, !byte] } else { [1, byte] });
        }
        key.push(if descending { 1 } else { 0 });
    }
}

/// Consumes one self-delimiting component and restores its ordered bytes.
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub(crate) fn take_ordered(
    key: &mut &[u8],
    descending: bool,
) -> Result<Option<Vec<u8>>, InvalidKey> {
    let (presence, tail) = key.split_first().ok_or(InvalidKey)?;
    *key = tail;
    match presence {
        1 => return Ok(None),
        0 => {}
        _ => return Err(InvalidKey),
    }
    let end = u8::from(descending);
    let mut bytes = Vec::new();
    loop {
        match *key {
            [marker, tail @ ..] if *marker == end => {
                *key = tail;
                return Ok(Some(bytes));
            }
            [marker, byte, tail @ ..] if *marker == 1 - end => {
                bytes.push(if descending { !byte } else { *byte });
                *key = tail;
            }
            _ => return Err(InvalidKey),
        }
    }
}

impl Kind {
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(crate) fn external_column(self) -> bool {
        matches!(self, Self::Text | Self::Bytes)
    }

    pub(crate) fn fixed_width(self) -> Option<usize> {
        match self {
            Self::Unit => Some(0),
            Self::Bool => Some(1),
            Self::Int | Self::Decimal(_) => Some(8),
            Self::Ref => Some(32),
            Self::Enum => Some(4),
            _ => None,
        }
    }

    /// Returns the bytes that a key compares. The two zeros have equal keys.
    pub(crate) fn order_bytes(self, bytes: &[u8]) -> &[u8] {
        match self {
            Self::Number if bytes.len() == 9 => &bytes[..8],
            Self::Compound if bytes == NULLABLE_NEGATIVE_ZERO => NULLABLE_ZERO,
            _ => bytes,
        }
    }

    /// Returns the SQL expression that computes `order_bytes` for a column.
    #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
    pub(crate) fn order_expression(self, column: &str) -> String {
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        match self {
            Self::Number => format!("substr({column}, 1, 8)"),
            Self::Compound => format!(
                "CASE {column} WHEN x'{}' THEN x'{}' ELSE {column} END",
                hex(NULLABLE_NEGATIVE_ZERO),
                hex(NULLABLE_ZERO)
            ),
            _ => column.to_owned(),
        }
    }

    pub(crate) fn store(self, value: &Value) -> Result<Vec<u8>, InvalidKey> {
        let bytes = match (self, value) {
            (Self::Unit, Value::Unit) => vec![],
            (Self::Bool, Value::Bool(value)) => vec![u8::from(*value)],
            (Self::Number, Value::Number(bits)) => {
                let number = f64::from_bits(*bits);
                if commonfabric_core_ir::plan::Number::new(number).bits() != *bits {
                    return Err(InvalidKey);
                }
                let ordered = if number == 0.0 { 0 } else { *bits };
                let ordered = if ordered & (1 << 63) == 0 {
                    ordered ^ (1 << 63)
                } else {
                    !ordered
                };
                let mut bytes = ordered.to_be_bytes().to_vec();
                // The order key ties the two zeros. The stored value keeps the sign.
                if *bits == 1 << 63 {
                    bytes.push(1);
                }
                bytes
            }
            (Self::Int, Value::Int(value)) => signed_bytes(*value),
            (Self::Decimal(expected), Value::Decimal { coefficient, scale })
                if expected == *scale =>
            {
                signed_bytes(*coefficient)
            }
            (Self::Text, Value::Text(bytes)) => {
                Text::from_index_key(bytes).map_err(|_| InvalidKey)?;
                bytes.clone()
            }
            (Self::Bytes, Value::Bytes(bytes)) | (Self::Opaque, Value::Opaque(bytes)) => {
                bytes.clone()
            }
            (Self::Ref, Value::Ref(bytes)) => bytes.to_vec(),
            (Self::Enum, Value::Enum(tag)) => tag.to_be_bytes().to_vec(),
            (
                Self::Compound,
                Value::Record(_)
                | Value::Union(..)
                | Value::Array(_)
                | Value::Vector(_)
                | Value::Blob(_),
            ) => compound::encode(value).ok_or(InvalidKey)?,
            _ => return Err(InvalidKey),
        };
        Ok(bytes)
    }

    pub(crate) fn load(self, bytes: &[u8]) -> Result<Value, InvalidKey> {
        let value = match self {
            Self::Unit if bytes.is_empty() => Value::Unit,
            Self::Bool if bytes == [0] => Value::Bool(false),
            Self::Bool if bytes == [1] => Value::Bool(true),
            Self::Number => {
                let ordered =
                    u64::from_be_bytes(self.order_bytes(bytes).try_into().map_err(|_| InvalidKey)?);
                let bits = if ordered & (1 << 63) == 0 {
                    !ordered
                } else {
                    ordered ^ (1 << 63)
                };
                if bytes.len() == 9 {
                    if bits != 0 || bytes[8] != 1 {
                        return Err(InvalidKey);
                    }
                    Value::Number(1 << 63)
                } else {
                    Value::Number(bits)
                }
            }
            Self::Int => Value::Int(load_signed(bytes)?),
            Self::Decimal(scale) => Value::Decimal {
                coefficient: load_signed(bytes)?,
                scale,
            },
            #[cfg(all(feature = "server", not(target_arch = "wasm32")))]
            Self::Text if str::from_utf8(bytes).is_ok() => Value::Text(bytes.to_vec()),
            Self::Text => Value::text(&Text::from_index_key(bytes).map_err(|_| InvalidKey)?),
            Self::Bytes => Value::Bytes(bytes.to_vec()),
            Self::Opaque => Value::Opaque(bytes.to_vec()),
            Self::Ref => Value::Ref(bytes.try_into().map_err(|_| InvalidKey)?),
            Self::Enum => Value::Enum(u32::from_be_bytes(
                bytes.try_into().map_err(|_| InvalidKey)?,
            )),
            Self::Compound => {
                let value = compound::decode(bytes).ok_or(InvalidKey)?;
                // Re-encoding checks the root kind, nested values, field order
                // and shortest MessagePack representation in one place.
                if self.store(&value)? != bytes {
                    return Err(InvalidKey);
                }
                value
            }
            _ => return Err(InvalidKey),
        };
        if self == Self::Number && self.store(&value)? != bytes {
            return Err(InvalidKey);
        }
        Ok(value)
    }
}

fn signed_bytes(value: i64) -> Vec<u8> {
    ((value as u64) ^ (1 << 63)).to_be_bytes().to_vec()
}

fn load_signed(bytes: &[u8]) -> Result<i64, InvalidKey> {
    let ordered = u64::from_be_bytes(bytes.try_into().map_err(|_| InvalidKey)?);
    Ok((ordered ^ (1 << 63)) as i64)
}
