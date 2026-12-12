//! Encodes field keys with language ordering and explicit absence.

use std::{fmt, io::Cursor};

use commonfabric_core_oplib::text::Text;
use serde::{Deserialize, Serialize};

use super::Value;

/// Physical encoding of a column's present values.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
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

    pub(crate) fn order_bytes(self, bytes: &[u8]) -> &[u8] {
        if self == Self::Number && bytes.len() == 9 {
            &bytes[..8]
        } else {
            bytes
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
                Value::Record(_) | Value::Union(..) | Value::Array(_) | Value::Vector(_),
            ) => {
                validate_nested(value, 0)?;
                rmp_serde::to_vec(value).map_err(|_| InvalidKey)?
            }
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
            Self::Text => Value::text(&Text::from_index_key(bytes).map_err(|_| InvalidKey)?),
            Self::Bytes => Value::Bytes(bytes.to_vec()),
            Self::Opaque => Value::Opaque(bytes.to_vec()),
            Self::Ref => Value::Ref(bytes.try_into().map_err(|_| InvalidKey)?),
            Self::Enum => Value::Enum(u32::from_be_bytes(
                bytes.try_into().map_err(|_| InvalidKey)?,
            )),
            Self::Compound => {
                let mut decoder = rmp_serde::Deserializer::new(Cursor::new(bytes));
                decoder.set_max_depth(128);
                let value = Value::deserialize(&mut decoder).map_err(|_| InvalidKey)?;
                if decoder.position() != bytes.len() as u64 {
                    return Err(InvalidKey);
                }
                // Serde accepts alternate representations, including nil for
                // unit variant payloads. Only the canonical tagged form is stored.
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

fn validate_nested(value: &Value, depth: usize) -> Result<(), InvalidKey> {
    if depth >= 32 {
        return Err(InvalidKey);
    }
    match value {
        Value::Record(fields) => {
            for value in fields.values() {
                validate_nested(value, depth + 1)?;
            }
        }
        Value::Array(elements) => {
            for value in elements.iter().flatten() {
                validate_nested(value, depth + 1)?;
            }
        }
        Value::Union(_, Some(value)) => validate_nested(value, depth + 1)?,
        Value::Text(_) => {
            Kind::Text.store(value)?;
        }
        Value::Number(_) => {
            Kind::Number.store(value)?;
        }
        Value::Vector(components)
            if components
                .iter()
                .any(|bits| !f32::from_bits(*bits).is_finite()) =>
        {
            return Err(InvalidKey);
        }
        _ => {}
    }
    Ok(())
}
