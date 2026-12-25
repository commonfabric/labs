//! Encodes compound column values in the compact MessagePack representation
//! of `Value`. Unit variants are strings and other variants are one-entry maps.

use std::collections::BTreeMap;

use rmp::{
    Marker,
    encode::{
        ByteBuf, write_array_len, write_bin, write_bool, write_map_len, write_sint, write_str,
        write_uint,
    },
};

use super::{Kind, Value};

const MAX_DEPTH: usize = 32;

/// Validates nested values while writing the canonical payload.
pub(super) fn encode(value: &Value) -> Option<Vec<u8>> {
    let mut out = ByteBuf::new();
    write_value(&mut out, value, 0)?;
    Some(out.into_vec())
}

/// Writes the envelope for a variant with a payload.
fn variant(out: &mut ByteBuf, name: &str) -> Option<()> {
    write_map_len(out, 1).ok()?;
    write_str(out, name).ok()
}

/// Preserves the distinction between a missing payload and a present unit.
fn write_presence(out: &mut ByteBuf, value: Option<&Value>, depth: usize) -> Option<()> {
    if let Some(value) = value {
        variant(out, "Present")?;
        write_value(out, value, depth)
    } else {
        write_str(out, "Absent").ok()
    }
}

/// Checks the MessagePack length before narrowing the byte count to 32 bits.
fn write_binary(out: &mut ByteBuf, bytes: &[u8]) -> Option<()> {
    u32::try_from(bytes.len()).ok()?;
    write_bin(out, bytes).ok()
}

/// Writes one node and checks the depth before visiting any children.
fn write_value(out: &mut ByteBuf, value: &Value, depth: usize) -> Option<()> {
    if depth >= MAX_DEPTH {
        return None;
    }
    match value {
        Value::Unit => write_str(out, "Unit").ok()?,
        Value::Bool(flag) => {
            variant(out, "Bool")?;
            write_bool(out, *flag).ok()?;
        }
        Value::Number(bits) => {
            Kind::Number.store(value).ok()?;
            variant(out, "Number")?;
            write_uint(out, *bits).ok()?;
        }
        Value::Int(int) => {
            variant(out, "Int")?;
            write_sint(out, *int).ok()?;
        }
        Value::Decimal { coefficient, scale } => {
            variant(out, "Decimal")?;
            write_array_len(out, 2).ok()?;
            write_sint(out, *coefficient).ok()?;
            write_uint(out, u64::from(*scale)).ok()?;
        }
        Value::Text(bytes) => {
            Kind::Text.store(value).ok()?;
            variant(out, "Text")?;
            write_binary(out, bytes)?;
        }
        Value::Bytes(bytes) => {
            variant(out, "Bytes")?;
            write_binary(out, bytes)?;
        }
        Value::Opaque(bytes) => {
            variant(out, "Opaque")?;
            write_binary(out, bytes)?;
        }
        Value::Blob(file) => {
            variant(out, "Blob")?;
            write_array_len(out, 5).ok()?;
            for id in [&file.space, &file.hash] {
                write_array_len(out, 32).ok()?;
                for &byte in id {
                    write_uint(out, u64::from(byte)).ok()?;
                }
            }
            u8::try_from(file.media_type.len()).ok()?;
            write_str(out, &file.media_type).ok()?;
            write_uint(out, file.size).ok()?;
            if let Some(upload) = &file.upload {
                write_array_len(out, 2 + u32::from(upload.from_address)).ok()?;
                write_array_len(out, 32).ok()?;
                for &byte in &upload.id {
                    write_uint(out, u64::from(byte)).ok()?;
                }
                write_uint(out, upload.received_at).ok()?;
                if upload.from_address {
                    rmp::encode::write_bool(out, true).ok()?;
                }
            } else {
                rmp::encode::write_nil(out).ok()?;
            }
        }
        Value::Ref(id) => {
            // The fixed array uses integer elements, including for bytes above 127.
            variant(out, "Ref")?;
            write_array_len(out, 32).ok()?;
            for &byte in id {
                write_uint(out, u64::from(byte)).ok()?;
            }
        }
        Value::Enum(tag) => {
            variant(out, "Enum")?;
            write_uint(out, u64::from(*tag)).ok()?;
        }
        Value::Record(fields) => {
            variant(out, "Record")?;
            write_map_len(out, fields.len().try_into().ok()?).ok()?;
            for (&field, value) in fields {
                write_uint(out, u64::from(field)).ok()?;
                write_value(out, value, depth + 1)?;
            }
        }
        Value::Union(tag, payload) => {
            variant(out, "Union")?;
            write_array_len(out, 2).ok()?;
            write_uint(out, u64::from(*tag)).ok()?;
            write_presence(out, payload.as_deref(), depth + 1)?;
        }
        Value::Array(values) => {
            variant(out, "Array")?;
            write_array_len(out, values.len().try_into().ok()?).ok()?;
            for value in values {
                write_presence(out, value.as_ref(), depth + 1)?;
            }
        }
        Value::Vector(components) => {
            variant(out, "Vector")?;
            write_array_len(out, components.len().try_into().ok()?).ok()?;
            for &bits in components {
                if !f32::from_bits(bits).is_finite() {
                    return None;
                }
                write_uint(out, u64::from(bits)).ok()?;
            }
        }
    }
    Some(())
}

/// Reads one value for the caller's canonical encoding check.
pub(super) fn decode(mut input: &[u8]) -> Option<Value> {
    let value = read_value(&mut input, 0)?;
    input.is_empty().then_some(value)
}

fn take<const N: usize>(input: &mut &[u8]) -> Option<[u8; N]> {
    let (bytes, tail) = input.split_first_chunk()?;
    *input = tail;
    Some(*bytes)
}

fn marker(input: &mut &[u8]) -> Option<Marker> {
    Some(Marker::from_u8(*input.split_off_first()?))
}

/// Keeps both the signed coefficient range and the unsigned binary64 bit range
/// in one reader. Each field checks its own width before construction.
fn integer(input: &mut &[u8]) -> Option<i128> {
    Some(match marker(input)? {
        Marker::FixPos(n) => n.into(),
        Marker::FixNeg(n) => n.into(),
        Marker::U8 => (*input.split_off_first()?).into(),
        Marker::U16 => u16::from_be_bytes(take(input)?).into(),
        Marker::U32 => u32::from_be_bytes(take(input)?).into(),
        Marker::U64 => u64::from_be_bytes(take(input)?).into(),
        Marker::I8 => (*input.split_off_first()? as i8).into(),
        Marker::I16 => i16::from_be_bytes(take(input)?).into(),
        Marker::I32 => i32::from_be_bytes(take(input)?).into(),
        Marker::I64 => i64::from_be_bytes(take(input)?).into(),
        _ => return None,
    })
}

/// Reads a MessagePack array count without reserving space for unverified elements.
fn array_len(input: &mut &[u8]) -> Option<u32> {
    Some(match marker(input)? {
        Marker::FixArray(n) => n.into(),
        Marker::Array16 => u16::from_be_bytes(take(input)?).into(),
        Marker::Array32 => u32::from_be_bytes(take(input)?),
        _ => return None,
    })
}

/// Reads the number of field and value pairs in a record.
fn map_len(input: &mut &[u8]) -> Option<u32> {
    Some(match marker(input)? {
        Marker::FixMap(n) => n.into(),
        Marker::Map16 => u16::from_be_bytes(take(input)?).into(),
        Marker::Map32 => u32::from_be_bytes(take(input)?),
        _ => return None,
    })
}

/// Checks the payload extent before copying any binary data.
fn binary(input: &mut &[u8]) -> Option<Vec<u8>> {
    let len = match marker(input)? {
        Marker::Bin8 => u32::from(*input.split_off_first()?),
        Marker::Bin16 => u16::from_be_bytes(take(input)?).into(),
        Marker::Bin32 => u32::from_be_bytes(take(input)?),
        _ => return None,
    };
    Some(input.split_off(..len as usize)?.to_vec())
}

/// Reads a short variant name, optionally wrapped in a single-entry map.
fn tag<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
    let name = match marker(input)? {
        Marker::FixMap(1) => marker(input)?,
        other => other,
    };
    let Marker::FixStr(len) = name else {
        return None;
    };
    input.split_off(..usize::from(len))
}

/// Returns an outer `None` for malformed input and an inner `None` for absence.
fn read_presence(input: &mut &[u8], depth: usize) -> Option<Option<Value>> {
    match tag(input)? {
        b"Absent" => Some(None),
        b"Present" => Some(Some(read_value(input, depth)?)),
        _ => None,
    }
}

/// Bounds recursion before descending and grows collections only as entries arrive.
fn read_value(input: &mut &[u8], depth: usize) -> Option<Value> {
    if depth >= MAX_DEPTH {
        return None;
    }
    Some(match tag(input)? {
        b"Unit" => Value::Unit,
        b"Bool" => Value::Bool(match marker(input)? {
            Marker::True => true,
            Marker::False => false,
            _ => return None,
        }),
        b"Number" => Value::Number(integer(input)?.try_into().ok()?),
        b"Int" => Value::Int(integer(input)?.try_into().ok()?),
        b"Decimal" if array_len(input)? == 2 => Value::Decimal {
            coefficient: integer(input)?.try_into().ok()?,
            scale: integer(input)?.try_into().ok()?,
        },
        b"Text" => Value::Text(binary(input)?),
        b"Bytes" => Value::Bytes(binary(input)?),
        b"Opaque" => Value::Opaque(binary(input)?),
        b"Blob" if array_len(input)? == 5 => {
            fn id(input: &mut &[u8]) -> Option<[u8; 32]> {
                (array_len(input)? == 32).then_some(())?;
                let mut bytes = [0; 32];
                for byte in &mut bytes {
                    *byte = integer(input)?.try_into().ok()?;
                }
                Some(bytes)
            }
            let space = id(input)?;
            let hash = id(input)?;
            let len = match marker(input)? {
                Marker::FixStr(n) => usize::from(n),
                Marker::Str8 => usize::from(*input.split_off_first()?),
                _ => return None,
            };
            let media_type = std::str::from_utf8(input.split_off(..len)?)
                .ok()?
                .to_owned();
            Value::Blob(Box::new(crate::schema::BlobRef {
                space,
                hash,
                media_type,
                size: integer(input)?.try_into().ok()?,
                upload: match marker(input)? {
                    Marker::Null => None,
                    Marker::FixArray(len @ 2..=3) => Some(Box::new(crate::schema::Upload {
                        id: id(input)?,
                        received_at: integer(input)?.try_into().ok()?,
                        from_address: len == 3
                            && match marker(input)? {
                                Marker::True => true,
                                _ => return None,
                            },
                    })),
                    _ => return None,
                },
            }))
        }
        b"Ref" if array_len(input)? == 32 => {
            let mut id = [0; 32];
            for byte in &mut id {
                *byte = integer(input)?.try_into().ok()?;
            }
            Value::Ref(id)
        }
        b"Enum" => Value::Enum(integer(input)?.try_into().ok()?),
        b"Record" => {
            let mut fields = BTreeMap::new();
            for _ in 0..map_len(input)? {
                let field = integer(input)?.try_into().ok()?;
                fields.insert(field, read_value(input, depth + 1)?);
            }
            Value::Record(fields)
        }
        b"Union" if array_len(input)? == 2 => Value::Union(
            integer(input)?.try_into().ok()?,
            read_presence(input, depth + 1)?.map(Box::new),
        ),
        b"Array" => {
            let mut values = Vec::new();
            for _ in 0..array_len(input)? {
                values.push(read_presence(input, depth + 1)?);
            }
            Value::Array(values)
        }
        b"Vector" => {
            let mut components = Vec::new();
            for _ in 0..array_len(input)? {
                components.push(integer(input)?.try_into().ok()?);
            }
            Value::Vector(components)
        }
        _ => return None,
    })
}
