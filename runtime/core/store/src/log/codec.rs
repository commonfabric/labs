//! Encodes the batch log and event outcomes with versioned canonical frames.

use std::{collections::BTreeMap, fmt, io::Cursor};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{LabelClassId, binding::ReferenceLabels, schema::Index};

use super::{BatchRecord, EventOutcome, PriorFieldValue, PriorRowState, Value};

const BATCH_PREFIX: &[u8] = b"CFBL\x01";
const OUTCOME_PREFIX: &[u8] = b"CFEO\x01";

/// A failed format check at a zero-based byte offset in the record.
#[derive(Debug, Eq, PartialEq)]
pub struct CodecError {
    pub offset: usize,
    pub check: String,
}

impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at byte {}", self.check, self.offset)
    }
}

impl std::error::Error for CodecError {}

impl From<CodecError> for crate::binding::Error {
    fn from(error: CodecError) -> Self {
        std::io::Error::new(std::io::ErrorKind::InvalidData, error).into()
    }
}

impl BatchRecord {
    /// Writes a version byte followed by deterministic MessagePack.
    pub fn encode(&self) -> Result<Vec<u8>, CodecError> {
        self.validate()?;
        encode(BATCH_PREFIX, self)
    }

    /// Reads a complete canonical record, reporting the failed check and offset.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let record: Self = decode(BATCH_PREFIX, bytes)?;
        record.validate()?;
        Ok(record)
    }

    fn validate(&self) -> Result<(), CodecError> {
        let check = if !self.events.windows(2).all(|w| w[0].ingress < w[1].ingress) {
            "batch events must have strictly increasing ingress"
        } else if !self
            .remote_basis
            .windows(2)
            .all(|w| w[0].space_id < w[1].space_id)
        {
            "remote basis must have strictly increasing space identifiers"
        } else if !self
            .prior_rows
            .windows(2)
            .all(|w| (w[0].relation, w[0].id) < (w[1].relation, w[1].id))
        {
            "prior rows must have strictly increasing relation and row identifiers"
        } else if self.prior_rows.iter().any(|row| {
            let PriorRowState::Existed(prior) = &row.prior else {
                return false;
            };
            prior.changed_fields.values().any(|field| {
                matches!(field, PriorFieldValue::Inline(Value::Text(bytes) | Value::Bytes(bytes))
                    if bytes.len() > super::history::BLOB_THRESHOLD)
            })
        }) {
            "large prior values must use a blob hash"
        } else {
            return Ok(());
        };
        Err(invalid(BATCH_PREFIX.len(), check))
    }
}

impl EventOutcome {
    /// Encodes the same verdict format for accepted and refused events.
    pub fn encode(&self) -> Result<Vec<u8>, CodecError> {
        encode(OUTCOME_PREFIX, self)
    }

    /// Decodes a complete durable verdict from the events table.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        decode(OUTCOME_PREFIX, bytes)
    }
}

fn encode(prefix: &[u8], value: &impl Serialize) -> Result<Vec<u8>, CodecError> {
    let mut frame = prefix.to_vec();
    let result = value.serialize(&mut rmp_serde::Serializer::new(&mut frame));
    result.map_err(|error| invalid(frame.len(), format!("record encoding failed: {error}")))?;
    Ok(frame)
}

fn decode<T: DeserializeOwned + Serialize>(prefix: &[u8], bytes: &[u8]) -> Result<T, CodecError> {
    for (offset, expected) in prefix.iter().enumerate() {
        match bytes.get(offset) {
            None => return Err(invalid(offset, "truncated record prefix")),
            Some(actual) if actual == expected => {}
            Some(_) if offset + 1 == prefix.len() => {
                return Err(invalid(offset, "unsupported record version"));
            }
            Some(_) => return Err(invalid(offset, "invalid record magic")),
        }
    }
    let body = &bytes[prefix.len()..];
    let mut reader = rmp_serde::Deserializer::new(Cursor::new(body));
    reader.set_max_depth(128);
    let value = T::deserialize(&mut reader).map_err(|error| {
        invalid(
            prefix.len() + reader.position() as usize,
            format!("record decoding failed: {error}"),
        )
    })?;
    if reader.position() != body.len() as u64 {
        return Err(invalid(
            prefix.len() + reader.position() as usize,
            "trailing record bytes",
        ));
    }
    let canonical = encode(prefix, &value)?;
    if canonical != bytes {
        let offset = canonical
            .iter()
            .zip(bytes)
            .position(|(a, b)| a != b)
            .unwrap_or(canonical.len().min(bytes.len()));
        return Err(invalid(offset, "noncanonical record encoding"));
    }
    Ok(value)
}

fn invalid(offset: usize, check: impl Into<String>) -> CodecError {
    CodecError {
        offset,
        check: check.into(),
    }
}

/// Encodes dictionary classes in link, supplier, requirement order.
pub(super) mod reference_labels {
    use super::*;
    use serde::{Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        labels: &BTreeMap<u32, ReferenceLabels>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_map(
            labels
                .iter()
                .map(|(field, labels)| (field, [labels.link, labels.supplier, labels.requirement])),
        )
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<u32, ReferenceLabels>, D::Error> {
        Ok(
            BTreeMap::<u32, [LabelClassId; 3]>::deserialize(deserializer)?
                .into_iter()
                .map(|(field, [link, supplier, requirement])| {
                    (
                        field,
                        ReferenceLabels {
                            link,
                            supplier,
                            requirement,
                        },
                    )
                })
                .collect(),
        )
    }
}

/// Encodes ordered index identifiers as tagged numeric values.
pub(super) mod visibility {
    use super::*;
    use serde::{Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(
        labels: &BTreeMap<Index, LabelClassId>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_map(
            labels
                .iter()
                .map(|(&index, label)| (encode_index(index), label)),
        )
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<Index, LabelClassId>, D::Error> {
        BTreeMap::<u64, LabelClassId>::deserialize(deserializer)?
            .into_iter()
            .map(|(key, label)| {
                let id = (key & u64::from(u32::MAX)) as u32;
                let index = match key >> 32 {
                    0 => Index::Declared(id),
                    1 => Index::Inverse(id),
                    2 if id == 0 => Index::Owner,
                    _ => return Err(D::Error::custom("unknown index tag or payload")),
                };
                Ok((index, label))
            })
            .collect()
    }

    /// Keeps declared, inverse and owner identifiers in separate ranges.
    pub(crate) fn encode_index(index: Index) -> u64 {
        match index {
            Index::Declared(id) => u64::from(id),
            Index::Inverse(id) => (1 << 32) | u64::from(id),
            Index::Owner => 2 << 32,
        }
    }
}
