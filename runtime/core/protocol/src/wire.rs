//! Bounded primitives for the canonical ABI frame.

#[cfg(feature = "tooling")]
use commonfabric_core_ir::function::Value;
#[cfg(feature = "tooling")]
use commonfabric_core_oplib::collections::{Data, MAX_DEPTH, MAX_ELEMENTS};
#[cfg(feature = "tooling")]
use commonfabric_core_verify::verify_value;
#[cfg(feature = "tooling")]
use serde::{Serialize, de::DeserializeOwned};

use super::{Error, MAX_FRAME_BYTES, Result};

#[cfg(feature = "tooling")]
pub const OUTCOME: u8 = 24;
#[cfg(feature = "tooling")]
pub const SETTLED: u8 = 25;

pub const HEADER: &[u8] = b"CRAB\x01";
pub const MAX_POLICY_BYTES: usize = 65_536;
const BODY_START: usize = HEADER.len() + 1 + 4;
#[cfg(feature = "tooling")]
const DATA_SLOT_BYTES: usize = 64;
#[cfg(feature = "tooling")]
const RECORD_KEY_BYTES: usize = 64;

/// Platform-independent allocation budget for one decoded operation payload.
#[cfg(feature = "tooling")]
pub struct DataBudget(usize);

#[cfg(feature = "tooling")]
impl DataBudget {
    pub fn with_arguments(count: usize) -> Self {
        Self(8 * 1024 * 1024 - count * DATA_SLOT_BYTES)
    }

    fn spend(&mut self, bytes: usize) -> Result<()> {
        self.0 = self.0.checked_sub(bytes).ok_or(Error::Limit)?;
        Ok(())
    }
}

pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() > MAX_FRAME_BYTES {
            return Err(Error::Limit);
        }
        Ok(Self(bytes.strip_prefix(HEADER).ok_or(Error::Version)?))
    }

    /// Opens one complete session envelope, including for an opaque kind.
    pub fn message(bytes: &'a [u8]) -> Result<(u8, Self)> {
        let mut frame = Self::new(bytes)?;
        let kind = frame.byte()?;
        let len = frame.u32()? as usize;
        if len != frame.0.len() {
            return Err(Error::Encoding);
        }
        Ok((kind, frame))
    }

    /// Checks the entire extension list before a delivery can affect the core.
    pub fn finish_message(mut self) -> Result<()> {
        for _ in 0..self.count(65_536, 5)? {
            let _tag = self.byte()?;
            let len = self.u32()? as usize;
            self.take(len)?;
        }
        self.finish()
    }

    /// Checks the entire extension list and returns the field `wanted`.
    pub fn finish_message_with(mut self, wanted: u8) -> Result<Option<&'a [u8]>> {
        let mut found = None;
        for _ in 0..self.count(65_536, 5)? {
            let tag = self.byte()?;
            let len = self.u32()? as usize;
            let field = self.take(len)?;
            if tag == wanted && found.replace(field).is_some() {
                return Err(Error::Encoding);
            }
        }
        self.finish()?;
        Ok(found)
    }

    /// Accepts required tags from 1 through N once each in any order.
    #[cfg(feature = "tooling")]
    pub fn fields<const N: usize>(self) -> Result<[&'a [u8]; N]> {
        let values = self.optional_fields()?;
        if values.contains(&None) {
            return Err(Error::Encoding);
        }
        Ok(values.map(Option::unwrap))
    }

    #[cfg(feature = "tooling")]
    pub fn optional_fields<const N: usize>(mut self) -> Result<[Option<&'a [u8]>; N]> {
        let mut values = [None; N];
        for _ in 0..self.count(65_536, 5)? {
            let index = usize::from(self.byte()?).wrapping_sub(1);
            let size = self.u32()? as usize;
            let value = self.take(size)?;
            if index < N && values[index].replace(value).is_some() {
                return Err(Error::Encoding);
            }
        }
        self.finish()?;
        Ok(values)
    }

    pub fn payload(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    pub fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        let (bytes, rest) = self.0.split_at_checked(len).ok_or(Error::Encoding)?;
        self.0 = rest;
        Ok(bytes)
    }

    pub fn remaining(&self) -> &'a [u8] {
        self.0
    }

    pub fn rest(self) -> &'a [u8] {
        self.0
    }

    pub fn finish(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Error::Encoding)
        }
    }

    pub fn fixed<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| Error::Encoding)
    }

    // A widened sentinel keeps the value and the short-read signal
    // in one Wasm register. Conversion at the caller rejects only EOF.
    #[cfg(target_arch = "wasm32")]
    #[inline(never)]
    fn next_byte(&mut self) -> u32 {
        let Some((&byte, tail)) = self.0.split_first() else {
            return u32::MAX;
        };
        self.0 = tail;
        u32::from(byte)
    }

    #[cfg_attr(target_arch = "wasm32", inline(always))]
    pub fn byte(&mut self) -> Result<u8> {
        #[cfg(target_arch = "wasm32")]
        return self.next_byte().try_into().map_err(|_| Error::Encoding);
        #[cfg(not(target_arch = "wasm32"))]
        Ok(self.fixed::<1>()?[0])
    }

    #[cfg(target_arch = "wasm32")]
    #[inline(never)]
    fn word(&mut self) -> u64 {
        let Some((word, tail)) = self.0.split_first_chunk() else {
            return u64::MAX;
        };
        self.0 = tail;
        u64::from(u32::from_le_bytes(*word))
    }

    #[cfg_attr(target_arch = "wasm32", inline(always))]
    pub fn u32(&mut self) -> Result<u32> {
        #[cfg(target_arch = "wasm32")]
        return self.word().try_into().map_err(|_| Error::Encoding);
        #[cfg(not(target_arch = "wasm32"))]
        Ok(u32::from_le_bytes(self.fixed()?))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.fixed()?))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn count(&mut self, max: usize, min_item_bytes: usize) -> Result<usize> {
        let count = self.u32()? as usize;
        if count > max {
            return Err(Error::Limit);
        }
        if count.saturating_mul(min_item_bytes) > self.0.len() {
            return Err(Error::Encoding);
        }
        Ok(count)
    }

    pub fn text_bytes(&mut self) -> Result<&'a [u8]> {
        let count = self.count(crate::MAX_STRING_UNITS, 2)?;
        self.take(count * 2)
    }

    #[cfg(feature = "tooling")]
    pub fn name(&mut self) -> Result<&'a str> {
        let len = self.count(64, 1)?;
        std::str::from_utf8(self.take(len)?).map_err(|_| Error::Encoding)
    }

    #[cfg(feature = "tooling")]
    pub fn policy<T: DeserializeOwned + Serialize>(&mut self) -> Result<(T, usize)> {
        let len = self.count(MAX_POLICY_BYTES, 1)?;
        let bytes = self.take(len)?;
        let value = serde_json::from_slice(bytes).map_err(|_| Error::Encoding)?;
        if serde_json::to_vec(&value).map_err(|_| Error::Encoding)? != bytes {
            return Err(Error::Encoding);
        }
        Ok((value, len))
    }

    #[cfg(feature = "tooling")]
    pub fn scalar(&mut self) -> Result<Value> {
        let tag = self.byte()?;
        self.scalar_with_tag(tag)
    }

    #[cfg(feature = "tooling")]
    fn scalar_with_tag(&mut self, tag: u8) -> Result<Value> {
        let value = match tag {
            0 => Value::Unit,
            1 => match self.byte()? {
                0 => Value::Bool(false),
                1 => Value::Bool(true),
                _ => return Err(Error::Encoding),
            },
            2 => Value::Int(i64::from_le_bytes(self.fixed()?)),
            3 => Value::Number(self.u64()?),
            4 => Value::String(text(self.text_bytes()?)),
            _ => return Err(Error::Encoding),
        };
        verify_value(&value).map_err(|_| Error::Encoding)?;
        Ok(value)
    }

    #[cfg(feature = "tooling")]
    pub fn data(&mut self, depth: usize, budget: &mut DataBudget) -> Result<Data> {
        if depth > MAX_DEPTH {
            return Err(Error::Limit);
        }
        Ok(match self.byte()? {
            4 => {
                let bytes = self.text_bytes()?;
                budget.spend(bytes.len())?;
                Data::Scalar(Value::String(text(bytes)))
            }
            5 => Data::Null,
            6 => {
                let count = self.count(MAX_ELEMENTS, 1)?;
                budget.spend(count * DATA_SLOT_BYTES)?;
                Data::Array(
                    (0..count)
                        .map(|_| self.data(depth + 1, budget))
                        .collect::<Result<_>>()?,
                )
            }
            7 => {
                let count = self.count(MAX_ELEMENTS, 5)?;
                budget.spend(count * (DATA_SLOT_BYTES + RECORD_KEY_BYTES))?;
                let mut seen = commonfabric_core_ir::plan::PlanSet::new();
                let mut fields = Vec::with_capacity(count);
                for _ in 0..count {
                    let bytes = self.text_bytes()?;
                    budget.spend(bytes.len() * 2)?;
                    let key = text(bytes);
                    if !seen.insert(key.clone()) {
                        return Err(Error::Encoding);
                    }
                    fields.push((key, self.data(depth + 1, budget)?));
                }
                Data::Record(fields)
            }
            tag => Data::Scalar(self.scalar_with_tag(tag)?),
        })
    }
}

pub fn text(bytes: &[u8]) -> Vec<u16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect()
}

pub struct Writer(Vec<u8>);

impl Writer {
    pub fn payload() -> Self {
        Self(Vec::new())
    }

    /// Reserves the body length so it counts against the frame limit.
    pub fn message(kind: u8) -> Self {
        let mut bytes = HEADER.to_vec();
        bytes.push(kind);
        bytes.resize(BODY_START, 0);
        Self(bytes)
    }

    /// Writes required fields numbered consecutively from one.
    #[cfg(feature = "tooling")]
    pub fn tagged(mut self, fields: &[&[u8]]) -> Option<Vec<u8>> {
        self.len(fields.len()).ok()?;
        for (index, bytes) in fields.iter().enumerate() {
            self.byte((index + 1).try_into().ok()?).ok()?;
            self.len(bytes.len()).ok()?;
            self.bytes(bytes).ok()?;
        }
        Some(self.finish_fields())
    }

    /// Ends a session message with the empty extension list.
    pub fn finish_message(mut self) -> Result<Vec<u8>> {
        self.u32(0)?;
        Ok(self.finish_fields())
    }

    /// Ends a session message with one extension field.
    pub fn finish_message_with(mut self, tag: u8, field: &[u8]) -> Result<Vec<u8>> {
        self.u32(1)?;
        self.byte(tag)?;
        self.len(field.len())?;
        self.bytes(field)?;
        Ok(self.finish_fields())
    }

    pub fn finish_fields(mut self) -> Vec<u8> {
        let len = (self.0.len() - BODY_START) as u32;
        self.0[BODY_START - 4..BODY_START].copy_from_slice(&len.to_le_bytes());
        self.0
    }

    pub fn success() -> Self {
        let mut bytes = HEADER.to_vec();
        bytes.push(0);
        Self(bytes)
    }

    pub fn installed(handle: u32, digest: [u8; 32]) -> Self {
        let mut output = Self::success();
        output.0.extend_from_slice(&handle.to_le_bytes());
        output.0.extend_from_slice(&digest);
        output
    }

    pub fn error(code: &str, detail: &str) -> Vec<u8> {
        let mut bytes = HEADER.to_vec();
        bytes.push(1);
        for text in [code, detail] {
            bytes.extend_from_slice(&(text.len() as u32).to_le_bytes());
            bytes.extend_from_slice(text.as_bytes());
        }
        bytes
    }

    pub fn finish(self) -> Vec<u8> {
        self.0
    }

    pub fn bytes(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() > MAX_FRAME_BYTES - self.0.len() {
            return Err(Error::Limit);
        }
        self.0.extend_from_slice(bytes);
        Ok(())
    }

    pub fn byte(&mut self, byte: u8) -> Result<()> {
        self.bytes(&[byte])
    }

    pub fn u32(&mut self, value: u32) -> Result<()> {
        self.bytes(&value.to_le_bytes())
    }

    pub fn u64(&mut self, value: u64) -> Result<()> {
        self.bytes(&value.to_le_bytes())
    }

    pub fn len(&mut self, len: usize) -> Result<()> {
        self.u32(len.try_into().map_err(|_| Error::Limit)?)
    }

    pub fn text(&mut self, units: &[u16]) -> Result<()> {
        if units.len() > crate::MAX_STRING_UNITS {
            return Err(Error::Limit);
        }
        self.len(units.len())?;
        for unit in units {
            self.bytes(&unit.to_le_bytes())?;
        }
        Ok(())
    }

    #[cfg(feature = "tooling")]
    pub fn policy<T: Serialize>(&mut self, value: &T) -> Result<()> {
        let bytes = serde_json::to_vec(value).map_err(|_| Error::Encoding)?;
        if bytes.len() > MAX_POLICY_BYTES {
            return Err(Error::Limit);
        }
        self.len(bytes.len())?;
        self.bytes(&bytes)
    }

    #[cfg(feature = "tooling")]
    pub fn scalar(&mut self, value: &Value) -> Result<()> {
        match value {
            Value::Unit => self.byte(0),
            Value::Bool(value) => self.bytes(&[1, u8::from(*value)]),
            Value::Int(value) => {
                self.byte(2)?;
                self.bytes(&value.to_le_bytes())
            }
            Value::Number(bits) => {
                self.byte(3)?;
                let bits = if f64::from_bits(*bits).is_nan() {
                    0x7ff8_0000_0000_0000
                } else {
                    *bits
                };
                self.u64(bits)
            }
            Value::String(units) => {
                self.byte(4)?;
                self.text(units)
            }
        }
    }

    #[cfg(feature = "tooling")]
    pub fn data(&mut self, value: &Data) -> Result<()> {
        match value {
            Data::Scalar(value) => self.scalar(value),
            Data::Null => self.byte(5),
            // No operation of the test interface takes or returns bytes.
            Data::Bytes(_) => Err(Error::Encoding),
            Data::Array(values) => {
                self.byte(6)?;
                self.len(values.len())?;
                for value in values {
                    self.data(value)?;
                }
                Ok(())
            }
            Data::Record(fields) => {
                self.byte(7)?;
                self.len(fields.len())?;
                for (key, value) in fields {
                    self.text(key)?;
                    self.data(value)?;
                }
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_limit_counts_utf16_units_before_encoding() {
        let mut units =
            [0xfeff, 0xd800, 0, 0xdc00, 0xd83d, 0xde00, 65, 0xffff].repeat(1_048_576 / 8);
        assert_eq!(units.len(), crate::MAX_STRING_UNITS);
        let mut writer = Writer::payload();
        writer.text(&units).unwrap();
        let mut bytes = writer.finish();
        assert_eq!(bytes.len(), 4 + 2 * units.len());
        let mut reader = Reader::payload(&bytes);
        assert_eq!(text(reader.text_bytes().unwrap()), units);
        reader.finish().unwrap();

        units.push(1);
        assert!(matches!(Writer::payload().text(&units), Err(Error::Limit)));
        bytes[..4].copy_from_slice(&(units.len() as u32).to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        assert!(matches!(
            Reader::payload(&bytes).text_bytes(),
            Err(Error::Limit)
        ));
    }

    #[test]
    fn maximum_values_are_distinct_from_short_reads() {
        let mut input = Reader::payload(&[255; 5]);
        assert_eq!(input.byte().unwrap(), u8::MAX);
        assert_eq!(input.u32().unwrap(), u32::MAX);
        assert!(matches!(input.byte(), Err(Error::Encoding)));

        let mut short = Reader::payload(&[1, 2, 3]);
        assert!(matches!(short.u32(), Err(Error::Encoding)));
        assert_eq!(short.rest(), &[1, 2, 3]);
    }
}
