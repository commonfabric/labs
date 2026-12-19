//! Serializes stored values and position records.
use super::{Error, MAX_IDENTIFIER_BYTES, Result, Writer, blob_out, count};
use commonfabric_core_store::schema::Value;

pub fn identifier(write: &mut Writer, value: &[u8]) -> Result<()> {
    if value.is_empty() || value.len() > MAX_IDENTIFIER_BYTES {
        return Err(Error::Arguments);
    }
    blob_out(write, value)
}

pub fn positions(write: &mut Writer, space: u64, user: Option<u64>) -> Result<()> {
    write.u64(space)?;
    write.byte(u8::from(user.is_some()))?;
    if let Some(user) = user {
        write.u64(user)?;
    }
    Ok(())
}

pub fn values(write: &mut Writer, value: &Value, depth: usize) -> Result<()> {
    if depth >= 32 {
        return Err(Error::Limit);
    }
    match value {
        Value::Unit => write.byte(0),
        Value::Bool(value) => write.bytes(&[1, u8::from(*value)]),
        Value::Int(value) => {
            write.byte(2)?;
            write.bytes(&value.to_le_bytes())
        }
        Value::Number(value) => {
            if super::Number::new(f64::from_bits(*value)).bits() != *value {
                return Err(Error::Encoding);
            }
            write.byte(3)?;
            write.u64(*value)
        }
        Value::Text(value) => {
            write.byte(4)?;
            let text = commonfabric_core_oplib::text::Text::from_index_key(value)
                .map_err(|_| Error::Encoding)?;
            write.text(&text.to_utf16())
        }
        Value::Bytes(bytes) | Value::Opaque(bytes) => {
            write.byte(if matches!(value, Value::Bytes(_)) {
                5
            } else {
                13
            })?;
            blob_out(write, bytes)
        }
        Value::Blob(file) => {
            write.byte(14)?;
            super::write_file(write, file)
        }
        Value::Ref(value) => {
            write.byte(6)?;
            write.bytes(value)
        }
        Value::Enum(value) => {
            write.byte(7)?;
            write.u32(*value)
        }
        Value::Decimal { coefficient, scale } => {
            write.byte(8)?;
            write.bytes(&coefficient.to_le_bytes())?;
            write.u32(*scale)
        }
        Value::Record(fields) => {
            write.byte(9)?;
            count(write, fields.len())?;
            for (id, value) in fields {
                write.u32(*id)?;
                values(write, value, depth + 1)?;
            }
            Ok(())
        }
        Value::Array(items) => {
            write.byte(10)?;
            count(write, items.len())?;
            for item in items {
                optional_value(write, item.as_ref(), depth + 1)?;
            }
            Ok(())
        }
        Value::Union(tag, value) => {
            write.byte(11)?;
            write.u32(*tag)?;
            optional_value(write, value.as_deref(), depth + 1)
        }
        Value::Vector(components) => {
            write.byte(12)?;
            count(write, components.len())?;
            for bits in components {
                write.u32(*bits)?;
            }
            Ok(())
        }
    }
}

pub fn optional_value(write: &mut Writer, value: Option<&Value>, depth: usize) -> Result<()> {
    write.byte(u8::from(value.is_some()))?;
    if let Some(value) = value {
        values(write, value, depth)?;
    }
    Ok(())
}
