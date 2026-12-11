//! Canonical wire primitives and the executable and debug frames.

use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fmt,
};

use sha2::{Digest, Sha256};

use super::{DebugInfo, ExecutablePlan, Plan, PlanHash, Text};

const MAGIC: &[u8] = b"CRPL\x01";
const DEBUG_DOMAIN: &[u8] = b"CRDB\x01";
const MAX_BYTES: usize = 16 * 1024 * 1024;
const MAX_COUNT: usize = 65_536;
const MAX_ENTRIES: usize = 262_144;
const MAX_DEPTH: usize = 64;
const FORMAT_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CodecError {
    UnexpectedEnd,
    InvalidMagic,
    UnsupportedFormat,
    UnknownTag(u8),
    InvalidInteger,
    InvalidFloat,
    InvalidText,
    UnorderedKey,
    LimitExceeded,
    TrailingBytes,
    InvalidDebugHash,
}

impl fmt::Display for CodecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Invalid compiled-row plan encoding ({self:?})")
    }
}

impl Error for CodecError {}

type Result<T> = std::result::Result<T, CodecError>;

/// Encodes the sections that determine plan identity.
pub fn encode_executable(plan: &ExecutablePlan) -> Result<Vec<u8>> {
    Ok(executable_writer(plan)?.bytes)
}

/// Encodes the executable sections followed by the optional debug frame.
pub fn encode_plan(plan: &Plan) -> Result<Vec<u8>> {
    let mut writer = executable_writer(&plan.executable)?;
    writer.tag(u8::from(plan.debug.is_some()))?;
    if let Some(debug) = &plan.debug {
        let executable_hash = digest(&writer.bytes[..writer.bytes.len() - 1]);
        let start = writer.bytes.len();
        debug.write(&mut writer)?;
        let hash = debug_digest(executable_hash, &writer.bytes[start..]);
        hash.write(&mut writer)?;
    }
    Ok(writer.bytes)
}

/// Reads an executable payload, checking canonical syntax and the frame version.
pub fn decode_executable(bytes: &[u8]) -> Result<ExecutablePlan> {
    let mut reader = executable_reader(bytes)?;
    let executable = ExecutablePlan::read(&mut reader)?;
    reader.finish()?;
    Ok(executable)
}

/// Reads a complete plan and checks its canonical syntax and debug hash.
pub fn decode_plan(bytes: &[u8]) -> Result<Plan> {
    let mut reader = executable_reader(bytes)?;
    let executable = ExecutablePlan::read(&mut reader)?;
    let executable_end = reader.position();
    let debug = match reader.tag()? {
        0 => None,
        1 => {
            let start = reader.position();
            let debug = DebugInfo::read(&mut reader)?;
            let end = reader.position();
            let declared_hash = PlanHash::read(&mut reader)?;
            let expected_hash = debug_digest(digest(&bytes[..executable_end]), &bytes[start..end]);
            if declared_hash != expected_hash {
                return Err(CodecError::InvalidDebugHash);
            }
            Some(debug)
        }
        tag => return Err(CodecError::UnknownTag(tag)),
    };
    reader.finish()?;
    Ok(Plan { executable, debug })
}

/// Returns the SHA-256 of the executable sections.
pub fn plan_hash(plan: &Plan) -> Result<PlanHash> {
    executable_hash(&plan.executable)
}

/// Returns the SHA-256 of the canonical executable payload.
pub fn executable_hash(plan: &ExecutablePlan) -> Result<PlanHash> {
    Ok(digest(&encode_executable(plan)?))
}

fn digest(bytes: &[u8]) -> PlanHash {
    PlanHash(Sha256::digest(bytes).into())
}

fn debug_digest(plan: PlanHash, debug: &[u8]) -> PlanHash {
    let mut digest = Sha256::new();
    digest.update(DEBUG_DOMAIN);
    digest.update(plan.0);
    digest.update(debug);
    PlanHash(digest.finalize().into())
}

fn executable_writer(plan: &ExecutablePlan) -> Result<Writer> {
    check_format(plan.header.format_version)?;
    let mut writer = Writer {
        bytes: MAGIC.to_vec(),
        budget: Budget::default(),
    };
    plan.write(&mut writer)?;
    Ok(writer)
}

fn executable_reader(bytes: &[u8]) -> Result<Reader<'_>> {
    if bytes.len() > MAX_BYTES {
        return Err(CodecError::LimitExceeded);
    }
    if !bytes.starts_with(MAGIC) {
        return Err(CodecError::InvalidMagic);
    }
    let mut reader = Reader {
        bytes,
        offset: MAGIC.len(),
        budget: Budget::default(),
    };
    check_format(u32::read(&mut reader)?)?;
    reader.offset = MAGIC.len();
    Ok(reader)
}

fn check_format(version: u32) -> Result<()> {
    if version == FORMAT_VERSION {
        Ok(())
    } else {
        Err(CodecError::UnsupportedFormat)
    }
}

#[derive(Default)]
struct Budget {
    depth: usize,
    entries: usize,
}

impl Budget {
    fn enter(&mut self) -> Result<()> {
        if self.depth == MAX_DEPTH {
            return Err(CodecError::LimitExceeded);
        }
        self.depth += 1;
        Ok(())
    }

    fn count(&mut self, count: usize) -> Result<()> {
        if count > MAX_COUNT || count > MAX_ENTRIES - self.entries {
            return Err(CodecError::LimitExceeded);
        }
        self.entries += count;
        Ok(())
    }
}

pub(super) struct Writer {
    bytes: Vec<u8>,
    budget: Budget,
}

impl Writer {
    fn bytes(&mut self, bytes: &[u8]) -> Result<()> {
        if bytes.len() > MAX_BYTES - self.bytes.len() {
            return Err(CodecError::LimitExceeded);
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    pub(super) fn tag(&mut self, tag: u8) -> Result<()> {
        self.bytes(&[tag])
    }

    fn unsigned(&mut self, mut value: u64) -> Result<()> {
        while value >= 128 {
            self.tag((value as u8 & 127) | 128)?;
            value >>= 7;
        }
        self.tag(value as u8)
    }

    fn blob(&mut self, bytes: &[u8]) -> Result<()> {
        self.unsigned(bytes.len() as u64)?;
        self.bytes(bytes)
    }

    fn count(&mut self, count: usize) -> Result<()> {
        self.budget.count(count)?;
        self.unsigned(count as u64)
    }

    pub(super) fn nested<T>(&mut self, write: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.budget.enter()?;
        let result = write(self);
        self.budget.depth -= 1;
        result
    }

    fn ordered<'a, K: Wire + 'a, V>(
        &mut self,
        count: usize,
        entries: impl Iterator<Item = (&'a K, V)>,
        write_value: impl Fn(&mut Self, V) -> Result<()>,
    ) -> Result<()> {
        self.count(count)?;
        let mut sorted = Vec::with_capacity(count);
        let mut remaining = MAX_BYTES - self.bytes.len();
        for (key, value) in entries {
            let start = self.bytes.len();
            key.write(self)?;
            let size = self.bytes.len() - start;
            remaining = remaining
                .checked_sub(size)
                .ok_or(CodecError::LimitExceeded)?;
            sorted.push((self.bytes.split_off(start), value));
        }
        sorted.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
        let mut previous = None;
        for (key, value) in sorted {
            if previous.as_ref().is_some_and(|prior| prior >= &key) {
                return Err(CodecError::UnorderedKey);
            }
            self.bytes(&key)?;
            write_value(self, value)?;
            previous = Some(key);
        }
        Ok(())
    }
}

pub(super) struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
    budget: Budget,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, count: usize) -> Result<&'a [u8]> {
        let tail = &self.bytes[self.offset..];
        let bytes = tail.get(..count).ok_or(CodecError::UnexpectedEnd)?;
        self.offset += count;
        Ok(bytes)
    }

    pub(super) fn tag(&mut self) -> Result<u8> {
        Ok(self.bytes(1)?[0])
    }

    fn unsigned(&mut self) -> Result<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let byte = self.tag()?;
            if shift == 63 && byte > 1 {
                return Err(CodecError::InvalidInteger);
            }
            value |= u64::from(byte & 127) << shift;
            if byte < 128 {
                return if shift > 0 && byte == 0 {
                    Err(CodecError::InvalidInteger)
                } else {
                    Ok(value)
                };
            }
        }
        Err(CodecError::InvalidInteger)
    }

    fn size(&mut self, max: usize) -> Result<usize> {
        let value = self.unsigned()?;
        if value > max as u64 {
            return Err(CodecError::LimitExceeded);
        }
        Ok(value as usize)
    }

    fn blob(&mut self) -> Result<&'a [u8]> {
        let size = self.size(MAX_BYTES)?;
        self.bytes(size)
    }

    fn count(&mut self) -> Result<usize> {
        let count = self.size(MAX_COUNT)?;
        self.budget.count(count)?;
        Ok(count)
    }

    pub(super) fn nested<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.budget.enter()?;
        let result = read(self);
        self.budget.depth -= 1;
        result
    }

    fn key<K: Wire>(&mut self, previous: &mut Option<&'a [u8]>) -> Result<K> {
        let start = self.position();
        let key = K::read(self)?;
        check_key(previous, &self.bytes[start..self.position()])?;
        Ok(key)
    }

    fn position(&self) -> usize {
        self.offset
    }

    fn finish(&self) -> Result<()> {
        if self.position() == self.bytes.len() {
            Ok(())
        } else {
            Err(CodecError::TrailingBytes)
        }
    }
}

fn check_key<'a>(previous: &mut Option<&'a [u8]>, key: &'a [u8]) -> Result<()> {
    if previous.replace(key).is_some_and(|prior| prior >= key) {
        return Err(CodecError::UnorderedKey);
    }
    Ok(())
}

pub(super) trait Wire: Sized {
    fn write(&self, writer: &mut Writer) -> Result<()>;
    fn read(reader: &mut Reader<'_>) -> Result<Self>;
}

impl Wire for u64 {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.unsigned(*self)
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        reader.unsigned()
    }
}

impl Wire for u32 {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        u64::from(*self).write(writer)
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        Self::try_from(u64::read(reader)?).map_err(|_| CodecError::InvalidInteger)
    }
}

impl Wire for i64 {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        let zigzag = ((*self as u64) << 1) ^ ((*self >> 63) as u64);
        zigzag.write(writer)
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        let bits = u64::read(reader)?;
        Ok((bits >> 1) as Self ^ -(bits as Self & 1))
    }
}

impl Wire for bool {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.tag(u8::from(*self))
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.tag()? {
            0 => Ok(false),
            1 => Ok(true),
            tag => Err(CodecError::UnknownTag(tag)),
        }
    }
}

impl<const N: usize> Wire for [u8; N] {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.bytes(self)
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(reader.bytes(N)?.try_into().expect("read the array width"))
    }
}

impl Wire for Text {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.blob(self.index_key())
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        Self::from_index_key(reader.blob()?).map_err(|_| CodecError::InvalidText)
    }
}

impl Wire for String {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.blob(self.as_bytes())
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        let text = std::str::from_utf8(reader.blob()?).map_err(|_| CodecError::InvalidText)?;
        Ok(text.to_owned())
    }
}

impl<T: Wire> Wire for Option<T> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.tag(u8::from(self.is_some()))?;
        if let Some(value) = self {
            value.write(writer)?;
        }
        Ok(())
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        match reader.tag()? {
            0 => Ok(None),
            1 => Ok(Some(T::read(reader)?)),
            tag => Err(CodecError::UnknownTag(tag)),
        }
    }
}

impl<T: Wire> Wire for Box<T> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        (**self).write(writer)
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Box::new(T::read(reader)?))
    }
}

impl<T: Wire> Wire for Vec<T> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.count(self.len())?;
        for value in self {
            value.write(writer)?;
        }
        Ok(())
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        let count = reader.count()?;
        (0..count).map(|_| T::read(reader)).collect()
    }
}

impl<T: Wire + Ord> Wire for BTreeSet<T> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.ordered(self.len(), self.iter().map(|key| (key, ())), |_, ()| Ok(()))
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        let mut previous = None;
        let mut set = Self::new();
        for _ in 0..reader.count()? {
            if !set.insert(reader.key(&mut previous)?) {
                return Err(CodecError::UnorderedKey);
            }
        }
        Ok(set)
    }
}

impl<K: Wire + Ord, V: Wire> Wire for BTreeMap<K, V> {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.ordered(self.len(), self.iter(), |writer, value| value.write(writer))
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        let mut previous = None;
        let mut map = Self::new();
        for _ in 0..reader.count()? {
            let key = reader.key(&mut previous)?;
            if map.insert(key, V::read(reader)?).is_some() {
                return Err(CodecError::UnorderedKey);
            }
        }
        Ok(map)
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Bytes(pub Vec<u8>);

impl Wire for Bytes {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        writer.blob(&self.0)
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        Ok(Self(reader.blob()?.to_vec()))
    }
}

/// Binary64 bits with one NaN and distinct encodings for the two zeros.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Number(u64);

impl Number {
    /// Constructs a plan number, using the canonical representative of NaN.
    pub fn new(value: f64) -> Self {
        Self(crate::canonical_number_bits(value))
    }

    pub fn bits(self) -> u64 {
        self.0
    }
}

impl Wire for Number {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        self.0.to_be_bytes().write(writer)
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        let bits = u64::from_be_bytes(Wire::read(reader)?);
        let number = Self::new(f64::from_bits(bits));
        if number.bits() != bits {
            return Err(CodecError::InvalidFloat);
        }
        Ok(number)
    }
}

/// Finite binary32 vector component.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Component(u32);

impl Component {
    pub fn new(value: f32) -> Result<Self> {
        if value.is_finite() {
            Ok(Self(value.to_bits()))
        } else {
            Err(CodecError::InvalidFloat)
        }
    }

    pub fn bits(self) -> u32 {
        self.0
    }
}

impl Wire for Component {
    fn write(&self, writer: &mut Writer) -> Result<()> {
        self.0.to_be_bytes().write(writer)
    }

    fn read(reader: &mut Reader<'_>) -> Result<Self> {
        Self::new(f32::from_be_bytes(Wire::read(reader)?))
    }
}
