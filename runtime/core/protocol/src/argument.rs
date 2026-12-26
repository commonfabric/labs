//! Typed, template-free event inputs. Nested values use the handler's
//! declared types, including distinctions erased by JSON.
use crate::{
    Error, Result,
    payload::{blob_out, count},
    wire::Writer,
};
use commonfabric_core_ir::plan::{Bytes, Number, Text};
use std::collections::BTreeMap;

pub use commonfabric_core_store::schema::BlobRef;

pub enum Argument {
    Unit,
    Undefined,
    Null,
    Bool(bool),
    Int(i64),
    Number(Number),
    Text(Text),
    Principal(Text),
    Bytes(Bytes),
    Opaque(Bytes),
    Blob(Box<commonfabric_core_store::schema::BlobRef>, Vec<u8>),
    Enum(u32),
    Array(Vec<Self>),
    Record(BTreeMap<u32, Self>),
    Row(u32, [u8; 32]),
    Handle([u8; 32]),
    ExternalInstance { space: [u8; 32], instance: [u8; 32] },
    Union { tag: u32, payload: Box<Self> },
    Decimal { coefficient: i64, scale: u32 },
    Time(i64),
    Date(i64),
    Some(Box<Self>),
}

pub fn encode_arguments(fields: &BTreeMap<u32, Argument>) -> Option<Vec<u8>> {
    let mut w = Writer::payload();
    record(&mut w, fields, 0).ok()?;
    Some(w.finish())
}

/// Encodes a query's positional parameters with the protocol literal writer.
pub fn encode_parameters(values: &[Argument]) -> Option<Vec<u8>> {
    let mut w = Writer::payload();
    count(&mut w, values.len()).ok()?;
    for value in values {
        value.literal(&mut w, 0).ok()?;
    }
    Some(w.finish())
}

/// Encodes the session fields that an event carries: each one's row, its
/// field and its value.
pub fn encode_session_values(values: &[(Argument, u32, Argument)]) -> Option<Vec<u8>> {
    let mut w = Writer::payload();
    count(&mut w, values.len()).ok()?;
    for (row, field, value) in values {
        row.write(&mut w, 0).ok()?;
        w.u32(*field).ok()?;
        value.write(&mut w, 0).ok()?;
    }
    Some(w.finish())
}

fn record(w: &mut Writer, fields: &BTreeMap<u32, Argument>, depth: usize) -> Result<()> {
    count(w, fields.len())?;
    for (id, value) in fields {
        w.u32(*id)?;
        value.write(w, depth)?;
    }
    Ok(())
}

impl Argument {
    // A view takes literals. Only primitive tags through bytes are
    // identical to the corresponding event input tags.
    fn literal(&self, w: &mut Writer, depth: usize) -> Result<()> {
        if depth >= 32 {
            return Err(Error::Limit);
        }
        match self {
            Self::Unit => w.byte(27),
            Self::Undefined
            | Self::Bool(_)
            | Self::Int(_)
            | Self::Number(_)
            | Self::Text(_)
            | Self::Bytes(_) => self.write(w, depth),
            Self::Some(v) => v.literal(w, depth + 1),
            Self::Array(values) => {
                w.byte(8)?;
                count(w, values.len())?;
                for value in values {
                    value.literal(w, depth + 1)?;
                }
                Ok(())
            }
            Self::Record(fields) => {
                w.byte(9)?;
                count(w, fields.len())?;
                for (id, value) in fields {
                    w.u32(*id)?;
                    value.literal(w, depth + 1)?;
                }
                Ok(())
            }
            _ => Err(Error::Arguments),
        }
    }

    fn write(&self, w: &mut Writer, depth: usize) -> Result<()> {
        use Argument::*;
        if depth >= 32 {
            return Err(Error::Limit);
        }
        match self {
            Unit | Undefined => w.byte(0),
            Null => w.byte(6),
            Bool(v) => w.bytes(&[1, u8::from(*v)]),
            Int(v) | Time(v) | Date(v) => {
                w.byte(match self {
                    Int(_) => 2,
                    Time(_) => 14,
                    _ => 15,
                })?;
                w.bytes(&v.to_le_bytes())
            }
            Number(v) => {
                w.byte(3)?;
                w.u64(v.bits())
            }
            Text(v) | Principal(v) => {
                w.byte(if matches!(self, Text(_)) { 4 } else { 23 })?;
                w.text(&v.to_utf16())
            }
            Bytes(v) | Opaque(v) => {
                w.byte(if matches!(self, Bytes(_)) { 5 } else { 24 })?;
                blob_out(w, &v.0)
            }
            Blob(file, receipt) => {
                w.byte(28)?;
                crate::payload::write_file(w, file)?;
                blob_out(w, receipt)
            }
            Enum(v) => {
                w.byte(7)?;
                w.u32(*v)
            }
            Array(items) => {
                w.byte(8)?;
                count(w, items.len())?;
                for v in items {
                    v.write(w, depth + 1)?;
                }
                Ok(())
            }
            Record(fields) => {
                w.byte(9)?;
                record(w, fields, depth + 1)
            }
            Handle(id) => {
                w.byte(22)?;
                w.bytes(id)
            }
            ExternalInstance { space, instance } => {
                w.byte(29)?;
                w.bytes(space)?;
                w.bytes(instance)
            }
            Row(rel, id) => {
                w.byte(10)?;
                w.u32(*rel)?;
                w.bytes(id)
            }
            Union { tag, payload } => {
                w.byte(12)?;
                w.u32(*tag)?;
                payload.write(w, depth + 1)
            }
            Decimal { coefficient, scale } => {
                w.byte(13)?;
                w.bytes(&coefficient.to_le_bytes())?;
                w.u32(*scale)
            }
            Some(v) => {
                w.byte(26)?;
                v.write(w, depth + 1)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::Reader;

    #[test]
    fn query_literals_distinguish_unit_and_absence_and_reject_event_only_values() {
        let values = [
            Argument::Unit,
            Argument::Undefined,
            Argument::Array(vec![Argument::Bool(true)]),
        ];
        assert_eq!(
            encode_parameters(&values).unwrap(),
            [3, 0, 0, 0, 27, 0, 8, 1, 0, 0, 0, 1, 1]
        );
        assert!(encode_parameters(&[Argument::Array(vec![Argument::Row(3, [1; 32])])]).is_none());
    }

    #[test]
    fn instance_addresses_retain_their_scope() {
        let args = BTreeMap::from([
            (1, Argument::Handle([1; 32])),
            (
                2,
                Argument::ExternalInstance {
                    space: [2; 32],
                    instance: [3; 32],
                },
            ),
        ]);
        let bytes = encode_arguments(&args).unwrap();
        let mut r = Reader::payload(&bytes);
        assert_eq!(r.u32().unwrap(), 2);
        assert_eq!(r.u32().unwrap(), 1);
        assert_eq!(r.byte().unwrap(), 22);
        assert_eq!(r.fixed().unwrap(), [1; 32]);
        assert_eq!(r.u32().unwrap(), 2);
        assert_eq!(r.byte().unwrap(), 29);
        assert_eq!(r.fixed().unwrap(), [2; 32]);
        assert_eq!(r.fixed().unwrap(), [3; 32]);
        r.finish().unwrap();
    }
}
