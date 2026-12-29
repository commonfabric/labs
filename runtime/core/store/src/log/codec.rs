//! Encodes the batch log and event outcomes with versioned canonical frames.

use std::{
    collections::BTreeMap,
    fmt,
    io::{Cursor, Read, Seek},
};

use serde::{
    Deserialize, Serialize,
    de::{DeserializeOwned, IgnoredAny},
};

use crate::{LabelClassId, binding::ReferenceLabels, schema::Index};

use super::{BatchRecord, EventOutcome, Header, PriorFieldValue, PriorRowState, Value};

const BATCH_PREFIX: &[u8] = b"CFBL\x01";
pub(super) const EVIDENCE_PREFIX: &[u8] = b"CFBL\x03";
const EXTERNAL_PREFIX: &[u8] = b"CFBL\x02";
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

/// Decodes just the positions at the front of a batch record.
pub(super) fn decode_header(input: &mut (impl Read + Seek)) -> Result<Header, CodecError> {
    let mut prefix = [0; BATCH_PREFIX.len()];
    if input.read_exact(&mut prefix).is_err()
        || (prefix != BATCH_PREFIX && prefix != EXTERNAL_PREFIX && prefix != EVIDENCE_PREFIX)
    {
        return Err(CodecError {
            offset: 0,
            check: "Invalid batch record prefix".into(),
        });
    }
    if rmp::decode::read_array_len(input).ok() != Some(5) {
        return Err(CodecError {
            offset: BATCH_PREFIX.len(),
            check: "Invalid batch record array".into(),
        });
    }
    Header::deserialize(&mut rmp_serde::Deserializer::new(&mut *input)).map_err(|source| {
        CodecError {
            offset: input.stream_position().unwrap_or_default() as usize,
            check: source.to_string(),
        }
    })
}

pub(super) fn encode_external(record: &BatchRecord, evidence: bool) -> Result<Vec<u8>, CodecError> {
    let bytes = encode(
        if evidence {
            EVIDENCE_PREFIX
        } else {
            EXTERNAL_PREFIX
        },
        record,
    )?;
    record.validate(&bytes)?;
    Ok(bytes)
}

pub(super) fn decode_stored(bytes: &[u8]) -> Result<(BatchRecord, bool), CodecError> {
    if let Some(prefix) = [EXTERNAL_PREFIX, EVIDENCE_PREFIX]
        .into_iter()
        .find(|p| bytes.starts_with(p))
    {
        let record: BatchRecord = decode(prefix, bytes)?;
        record.validate(bytes)?;
        Ok((record, true))
    } else {
        Ok((BatchRecord::decode(bytes)?, false))
    }
}

impl BatchRecord {
    /// Writes a version byte followed by deterministic MessagePack.
    pub fn encode(&self) -> Result<Vec<u8>, CodecError> {
        let bytes = encode(BATCH_PREFIX, self)?;
        self.validate(&bytes)?;
        Ok(bytes)
    }

    /// Reads a complete canonical record, reporting the failed check and offset.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let record: Self = decode(BATCH_PREFIX, bytes)?;
        record.validate(bytes)?;
        Ok(record)
    }

    fn validate(&self, bytes: &[u8]) -> Result<(), CodecError> {
        if let Some(index) = self
            .events
            .windows(2)
            .position(|w| w[0].ingress >= w[1].ingress)
        {
            return Err(entry_error(
                bytes,
                2,
                index + 1,
                None,
                "batch events must have strictly increasing ingress",
            ));
        }
        if let Some(index) = self
            .remote_basis
            .windows(2)
            .position(|w| w[0].space_id >= w[1].space_id)
        {
            return Err(entry_error(
                bytes,
                1,
                index + 1,
                None,
                "remote basis must have strictly increasing space identifiers",
            ));
        }
        if let Some(index) = self
            .prior_rows
            .windows(2)
            .position(|w| (w[0].relation, w[0].id) >= (w[1].relation, w[1].id))
        {
            return Err(entry_error(
                bytes,
                3,
                index + 1,
                None,
                "prior rows must have strictly increasing relation and row identifiers",
            ));
        }
        for (index, row) in self.prior_rows.iter().enumerate() {
            let PriorRowState::Existed(prior) = &row.prior else {
                continue;
            };
            if let Some(field) = prior.changed_fields.values().position(|field| {
                matches!(field, PriorFieldValue::Inline(Value::Text(bytes) | Value::Bytes(bytes))
                    if bytes.len() > crate::binding::BLOB_THRESHOLD)
            }) {
                return Err(entry_error(
                    bytes,
                    3,
                    index,
                    Some(field),
                    "large prior values must use a blob hash",
                ));
            }
        }
        Ok(())
    }
}

/// Locates a semantic error in the canonical MessagePack frame. The second
/// entry of an out-of-order pair is the first entry that breaks the order.
fn entry_error(
    bytes: &[u8],
    section: usize,
    index: usize,
    field: Option<usize>,
    check: &'static str,
) -> CodecError {
    let mut cursor = Cursor::new(bytes);
    cursor.set_position(BATCH_PREFIX.len() as u64);
    let offset = (|| {
        rmp::decode::read_array_len(&mut cursor).ok()?;
        skip_values(&mut cursor, section)?;
        rmp::decode::read_array_len(&mut cursor).ok()?;
        skip_values(&mut cursor, index)?;
        if let Some(field) = field {
            rmp::decode::read_array_len(&mut cursor).ok()?;
            skip_values(&mut cursor, 2)?; // Relation and row ID.
            rmp::decode::read_map_len(&mut cursor).ok()?;
            skip_values(&mut cursor, 1)?; // Prior state tag.
            rmp::decode::read_array_len(&mut cursor).ok()?;
            skip_values(&mut cursor, 1)?; // Prior header.
            rmp::decode::read_map_len(&mut cursor).ok()?;
            skip_values(&mut cursor, 2 * field + 1)?; // Earlier fields and this field's ID.
        }
        Some(cursor.position())
    })();
    invalid(offset.unwrap_or_else(|| cursor.position()) as usize, check)
}

fn skip_values(cursor: &mut Cursor<&[u8]>, count: usize) -> Option<()> {
    let mut decoder = rmp_serde::Deserializer::new(cursor);
    decoder.set_max_depth(128);
    for _ in 0..count {
        IgnoredAny::deserialize(&mut decoder).ok()?;
    }
    Some(())
}

impl EventOutcome {
    /// Encodes the same verdict format for accepted and refused events. A
    /// refusal states the class of
    /// [`ReasonClass::recorded`](crate::schema::outcome::ReasonClass::recorded).
    pub fn encode(&self) -> Result<Vec<u8>, CodecError> {
        encode(OUTCOME_PREFIX, self.recorded().as_ref().unwrap_or(self))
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
        let end = reader.position() as usize;
        let offset = match &error {
            rmp_serde::decode::Error::Syntax(message)
                if message.starts_with("unknown variant ")
                    || message.contains(", expected variant index ") =>
            {
                tag_start(body, end).unwrap_or(end)
            }
            _ => end,
        };
        invalid(
            prefix.len() + offset,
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

/// Finds the scalar ending at the decoder's cursor, including its marker.
fn tag_start(body: &[u8], end: usize) -> Option<usize> {
    use rmp::Marker;

    let mut cursor = Cursor::new(body.get(..end)?);
    while (cursor.position() as usize) < end {
        let start = cursor.position() as usize;
        // Descend through container headers without requiring their remaining
        // entries. The valid prefix ends immediately after the offending tag.
        match Marker::from_u8(body[start]) {
            Marker::FixArray(_) | Marker::Array16 | Marker::Array32 => {
                rmp::decode::read_array_len(&mut cursor).ok()?;
            }
            Marker::FixMap(_) | Marker::Map16 | Marker::Map32 => {
                rmp::decode::read_map_len(&mut cursor).ok()?;
            }
            _ => {
                skip_values(&mut cursor, 1)?;
                if cursor.position() as usize == end {
                    return Some(start);
                }
            }
        }
    }
    None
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

#[cfg(test)]
mod recorded_class_tests {
    use super::*;
    use crate::{
        log::RefusalReason,
        schema::{
            Role,
            outcome::{Detail, Limit, Reason, ReasonClass, Unsupported},
        },
    };

    #[test]
    fn a_label_class_alone_cannot_create_a_refusal() {
        assert_eq!(Reason::from_class(ReasonClass::Label), None);
        assert_eq!(
            RefusalReason::from(ReasonClass::Label),
            RefusalReason::Fault
        );
        let private = commonfabric_core_kernel::Label {
            confidentiality: vec![vec![]],
            ..Default::default()
        };
        let denied = Reason::check_bound(Some(&private), &Default::default())
            .unwrap()
            .unwrap();
        assert_eq!(denied.class(), ReasonClass::Label);
        assert_eq!(Reason::check_bound(Some(&private), &private), Ok(None));
    }

    #[test]
    fn a_daily_limit_keeps_its_value_in_the_log() {
        let detail = Detail::Limit {
            limit: Limit::DailyCalls,
            value: 1000,
        };
        let outcome = EventOutcome::Refused(RefusalReason::Denied(Reason::detailed(detail)));
        assert_eq!(
            EventOutcome::decode(&outcome.encode().unwrap()).unwrap(),
            outcome
        );
    }

    #[test]
    fn a_verdict_states_a_class_that_earlier_servers_read_and_reads_every_class() {
        let policy =
            EventOutcome::Refused(RefusalReason::Denied(Reason::restored(ReasonClass::Label)));
        for class in [
            ReasonClass::Role(Role::Owner),
            ReasonClass::ENDED,
            ReasonClass::Unsupported(Unsupported::File),
        ] {
            let told = EventOutcome::Refused(RefusalReason::from(class));
            assert_eq!(told.encode().unwrap(), policy.encode().unwrap());
            let stated = encode(OUTCOME_PREFIX, &told).unwrap();
            assert_eq!(EventOutcome::decode(&stated).unwrap(), told);
        }
        let guard = EventOutcome::Refused(RefusalReason::from(ReasonClass::Guard));
        let kept = guard.encode().unwrap();
        assert_eq!(EventOutcome::decode(&kept).unwrap(), guard);
    }
}
