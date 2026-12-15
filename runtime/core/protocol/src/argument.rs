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

fn record(w: &mut Writer, fields: &BTreeMap<u32, Argument>, depth: usize) -> Result<()> {
    count(w, fields.len())?;
    for (id, value) in fields {
        w.u32(*id)?;
        value.write(w, depth)?;
    }
    Ok(())
}

impl Argument {
    fn write(&self, w: &mut Writer, depth: usize) -> Result<()> {
        use Argument::*;
        if depth >= 32 {
            return Err(Error::Limit);
        }
        match self {
            Undefined => w.byte(0),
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
