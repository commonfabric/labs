//! Bounded CRAB wire primitives, matching the browser frame codec.

use super::{CodecError, MAX_FRAME_BYTES, MAX_IDENTIFIER_BYTES};

const HEADER: &[u8] = b"CRAB\x01";
const MAX_COLLECTION: usize = 65_536;

pub(super) type Result<T> = std::result::Result<T, CodecError>;

pub(super) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub fn payload(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    pub fn new(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() > MAX_FRAME_BYTES {
            return Err(CodecError("Oversized frame"));
        }
        Ok(Self(
            bytes
                .strip_prefix(HEADER)
                .ok_or(CodecError("Invalid CRAB header"))?,
        ))
    }

    pub fn end(self) -> Result<()> {
        if self.0.is_empty() {
            return Ok(());
        }
        Err(CodecError("Trailing frame bytes"))
    }

    fn bytes(&mut self, len: usize) -> Result<&'a [u8]> {
        let (field, rest) = self
            .0
            .split_at_checked(len)
            .ok_or(CodecError("Truncated frame"))?;
        self.0 = rest;
        Ok(field)
    }

    pub fn fixed<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.bytes(N)?.try_into().expect("fixed field width"))
    }

    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.fixed::<1>()?[0])
    }

    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.fixed()?))
    }

    pub fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.fixed()?))
    }

    pub fn bool(&mut self) -> Result<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(CodecError("Invalid boolean")),
        }
    }

    pub fn remaining(&self) -> &'a [u8] {
        self.0
    }

    pub fn borrowed_blob(&mut self) -> Result<&'a [u8]> {
        let len = self.u32()? as usize;
        self.bytes(len)
    }

    pub fn blob(&mut self) -> Result<Vec<u8>> {
        Ok(self.borrowed_blob()?.to_vec())
    }

    pub fn identifier(&mut self) -> Result<Vec<u8>> {
        self.instance(false)
    }

    pub fn instance(&mut self, allow_root: bool) -> Result<Vec<u8>> {
        let len = self.u32()? as usize;
        if allow_root && len == 0 {
            return Ok(Vec::new());
        }
        check_identifier(len)?;
        Ok(self.bytes(len)?.to_vec())
    }

    pub fn text(&mut self) -> Result<Vec<u16>> {
        let len = self.u32()? as usize;
        if len > crate::MAX_STRING_UNITS {
            return Err(CodecError("Oversized text field"));
        }
        Ok(self
            .bytes(len * 2)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect())
    }

    pub fn optional<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<Option<T>> {
        self.bool()?.then(|| read(self)).transpose()
    }

    pub fn list<T>(&mut self, read: impl Fn(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let count = self.u32()? as usize;
        if count > MAX_COLLECTION || count > self.0.len() {
            return Err(CodecError("Invalid collection length"));
        }
        (0..count).map(|_| read(self)).collect()
    }
}

pub(super) struct Writer(Vec<u8>);

impl Writer {
    pub fn payload() -> Self {
        Self(Vec::new())
    }

    pub fn new() -> Self {
        Self(HEADER.to_vec())
    }

    pub fn finish(self) -> Vec<u8> {
        self.0
    }

    pub fn bytes(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() > MAX_FRAME_BYTES - self.0.len() {
            return Err(CodecError("Oversized frame"));
        }
        self.0.extend_from_slice(bytes);
        Ok(())
    }

    pub fn u8(&mut self, value: u8) -> Result<()> {
        self.bytes(&[value])
    }

    pub fn u32(&mut self, value: u32) -> Result<()> {
        self.bytes(&value.to_le_bytes())
    }

    pub fn u64(&mut self, value: u64) -> Result<()> {
        self.bytes(&value.to_le_bytes())
    }

    pub fn bool(&mut self, value: bool) -> Result<()> {
        self.u8(u8::from(value))
    }

    pub fn blob(&mut self, value: &[u8]) -> Result<()> {
        self.u32(
            value
                .len()
                .try_into()
                .map_err(|_| CodecError("Oversized byte field"))?,
        )?;
        self.bytes(value)
    }

    pub fn identifier(&mut self, value: &[u8]) -> Result<()> {
        check_identifier(value.len())?;
        self.blob(value)
    }

    pub fn text(&mut self, value: &[u16]) -> Result<()> {
        if value.len() > crate::MAX_STRING_UNITS {
            return Err(CodecError("Oversized text field"));
        }
        self.u32(value.len() as u32)?;
        for unit in value {
            self.bytes(&unit.to_le_bytes())?;
        }
        Ok(())
    }

    pub fn optional<T>(
        &mut self,
        value: Option<T>,
        write: impl FnOnce(&mut Self, T) -> Result<()>,
    ) -> Result<()> {
        self.bool(value.is_some())?;
        if let Some(value) = value {
            write(self, value)?;
        }
        Ok(())
    }

    pub fn list<T>(
        &mut self,
        values: &[T],
        write: impl Fn(&mut Self, &T) -> Result<()>,
    ) -> Result<()> {
        if values.len() > MAX_COLLECTION {
            return Err(CodecError("Oversized collection"));
        }
        self.u32(values.len() as u32)?;
        for value in values {
            write(self, value)?;
        }
        Ok(())
    }
}

fn check_identifier(len: usize) -> Result<()> {
    if (1..=MAX_IDENTIFIER_BYTES).contains(&len) {
        Ok(())
    } else {
        Err(CodecError("Invalid identifier length"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_text_matches_the_abi_at_the_limit() {
        let mut units = vec![0xd800; crate::MAX_STRING_UNITS];
        let mut writer = Writer::new();
        writer.text(&units).unwrap();
        let mut bytes = writer.finish();
        let mut abi = crate::wire::Writer::payload();
        abi.text(&units).unwrap();
        assert_eq!(&bytes[HEADER.len()..], abi.finish());
        let mut reader = Reader::new(&bytes).unwrap();
        assert_eq!(reader.text().unwrap(), units);
        reader.end().unwrap();

        units.push(1);
        let oversized = CodecError("Oversized text field");
        assert_eq!(Writer::new().text(&units), Err(oversized));
        bytes[HEADER.len()..][..4].copy_from_slice(&(units.len() as u32).to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        assert_eq!(Reader::new(&bytes).unwrap().text(), Err(oversized));
    }
}
