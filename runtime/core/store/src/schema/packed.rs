//! Encodes field slots with presence bits and offsets into a packed row.

use std::{collections::BTreeMap, fmt};

use commonfabric_core_ir::plan::PlanTable;
#[cfg(feature = "server")]
use serde::{Deserialize, Serialize};

use super::{Value, key::Kind};

const EXTERNAL: u32 = 1 << 31;

/// The fields in a durable packed layout, in ascending identifier order.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "server", derive(Serialize, Deserialize))]
pub struct Layout {
    id: u32,
    fields: BTreeMap<u32, Kind>,
}

/// The format check and byte offset of an invalid packed row.
#[derive(Debug, Eq, PartialEq)]
pub struct InvalidPacked {
    pub offset: usize,
    pub check: &'static str,
}

impl fmt::Display for InvalidPacked {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "Packed row failed {} at byte {}",
            self.check, self.offset
        )
    }
}

impl std::error::Error for InvalidPacked {}

/// A slot containing either value bytes or the digest of external value bytes.
pub enum Slot<'a> {
    Inline(&'a [u8]),
    External(&'a [u8; 32]),
}

impl Layout {
    /// Constructs the layout matched by this identifier in the space.
    pub fn new(id: u32, fields: BTreeMap<u32, Kind>) -> Self {
        Self { id, fields }
    }

    /// Identifies the layout named in the packed payload.
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Returns the field encodings in physical slot order.
    pub fn fields(&self) -> &BTreeMap<u32, Kind> {
        &self.fields
    }

    /// Reads the layout number from the payload header.
    pub fn payload_layout(bytes: &[u8]) -> Result<u32, InvalidPacked> {
        read_u32(bytes, 0)
    }

    /// Packs present fields, allowing the server to externalize large values.
    pub fn encode(
        &self,
        values: &PlanTable<u32, Value>,
        mut externalize: impl FnMut(&[u8]) -> Option<[u8; 32]>,
    ) -> Result<Vec<u8>, InvalidPacked> {
        let bitmap = self.fields.len().div_ceil(8);
        let fixed = 4 + bitmap;
        let (mut offset, data) = self.offsets(fixed);
        let mut fixed_slot = fixed;
        let mut bytes = vec![0; data];
        bytes[..4].copy_from_slice(&self.id.to_le_bytes());
        if values.keys().any(|field| !self.fields.contains_key(field)) {
            return Err(invalid(0, "field identifier"));
        }
        for (slot, (field, kind)) in self.fields.iter().enumerate() {
            let value = values.get(field);
            if value.is_some() {
                bytes[4 + slot / 8] |= 1 << (slot % 8);
            }
            if let Some(width) = kind.fixed_width() {
                if let Some(value) = value {
                    let stored = kind
                        .store(value)
                        .map_err(|_| invalid(fixed_slot, "value type"))?;
                    bytes[fixed_slot..fixed_slot + width].copy_from_slice(&stored);
                }
                fixed_slot += width;
                continue;
            }
            let mut flag = 0;
            if let Some(value) = value {
                let stored = kind
                    .store(value)
                    .map_err(|_| invalid(bytes.len(), "value type"))?;
                if let Some(hash) = externalize(&stored) {
                    flag = EXTERNAL;
                    bytes.extend(hash);
                } else {
                    bytes.extend(stored);
                }
            }
            let end = u32::try_from(bytes.len() - data)
                .ok()
                .filter(|end| *end < EXTERNAL)
                .ok_or_else(|| invalid(offset, "offset range"))?;
            bytes[offset..offset + 4].copy_from_slice(&(flag | end).to_le_bytes());
            offset += 4;
        }
        Ok(bytes)
    }

    /// Visits present fields in slot order, validating the payload structure.
    pub fn slots<'a>(
        &self,
        bytes: &'a [u8],
        mut visit: impl FnMut(u32, Kind, usize, Slot<'a>),
    ) -> Result<(), InvalidPacked> {
        if Self::payload_layout(bytes)? != self.id {
            return Err(invalid(0, "layout identifier"));
        }
        let bitmap = self.fields.len().div_ceil(8);
        let mut fixed_slot = 4 + bitmap;
        let (mut offset, data) = self.offsets(fixed_slot);
        if bytes.len() < data {
            return Err(invalid(bytes.len(), "layout header length"));
        }
        let extra = self.fields.len() % 8;
        if extra != 0 && bytes[3 + bitmap] >> extra != 0 {
            return Err(invalid(3 + bitmap, "presence bitmap padding"));
        }
        let mut start = data;
        for (slot, (&field, &kind)) in self.fields.iter().enumerate() {
            let present = bytes[4 + slot / 8] & (1 << (slot % 8)) != 0;
            if let Some(width) = kind.fixed_width() {
                let value = &bytes[fixed_slot..fixed_slot + width];
                if present {
                    visit(field, kind, fixed_slot, Slot::Inline(value));
                } else if value.iter().any(|byte| *byte != 0) {
                    return Err(invalid(fixed_slot, "absent fixed field bytes"));
                }
                fixed_slot += width;
                continue;
            }
            let word = read_u32(bytes, offset)?;
            let end = data
                .checked_add((word & !EXTERNAL) as usize)
                .ok_or_else(|| invalid(offset, "field end"))?;
            let value = bytes
                .get(start..end)
                .ok_or_else(|| invalid(offset, "field end"))?;
            if present {
                let slot = if word & EXTERNAL == 0 {
                    Slot::Inline(value)
                } else {
                    Slot::External(
                        value
                            .try_into()
                            .map_err(|_| invalid(start, "digest length"))?,
                    )
                };
                visit(field, kind, start, slot);
            } else if !value.is_empty() || word & EXTERNAL != 0 {
                return Err(invalid(offset, "absent field extent"));
            }
            start = end;
            offset += 4;
        }
        if start != bytes.len() {
            return Err(invalid(start, "trailing data"));
        }
        Ok(())
    }

    fn offsets(&self, fixed: usize) -> (usize, usize) {
        let variable = fixed
            + self
                .fields
                .values()
                .filter_map(|kind| kind.fixed_width())
                .sum::<usize>();
        let data = variable
            + self
                .fields
                .values()
                .filter(|kind| kind.fixed_width().is_none())
                .count()
                * 4;
        (variable, data)
    }

    /// Unpacks the payload and resolves any referenced large values.
    pub fn decode(
        &self,
        bytes: &[u8],
        mut resolve: impl FnMut(&[u8; 32]) -> Option<Vec<u8>>,
    ) -> Result<PlanTable<u32, Value>, InvalidPacked> {
        self.decode_with(bytes, |hash, kind| {
            resolve(hash).map(|value| kind.load(&value))
        })
    }

    pub(crate) fn decode_with(
        &self,
        bytes: &[u8],
        mut resolve: impl FnMut(&[u8; 32], Kind) -> Option<Result<Value, super::key::InvalidKey>>,
    ) -> Result<PlanTable<u32, Value>, InvalidPacked> {
        let mut values = Ok(PlanTable::new());
        self.slots(bytes, |field, kind, offset, slot| {
            if let Ok(fields) = &mut values {
                let decoded = match slot {
                    Slot::Inline(bytes) => {
                        kind.load(bytes).map_err(|_| invalid(offset, "value bytes"))
                    }
                    Slot::External(hash) => resolve(hash, kind)
                        .ok_or_else(|| invalid(offset, "external value"))
                        .and_then(|value| value.map_err(|_| invalid(offset, "value bytes"))),
                };
                match decoded {
                    Ok(value) => {
                        fields.insert(field, value);
                    }
                    Err(error) => values = Err(error),
                }
            }
        })?;
        values
    }
}

fn invalid(offset: usize, check: &'static str) -> InvalidPacked {
    InvalidPacked { offset, check }
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, InvalidPacked> {
    bytes
        .get(offset..offset + 4)
        .and_then(|slice| slice.try_into().ok())
        .map(u32::from_le_bytes)
        .ok_or_else(|| invalid(offset, "length"))
}
