//! Stores large admitted values under the same hashes as row fields.
//! A log reference lives until trim, independently of the row's lifetime.

use std::{collections::BTreeMap, ops::Range};

use commonfabric_core_oplib::text::Text;
use serde::{Deserialize, Serialize};

use super::{BatchRecord, LoggedEvent, codec};
use crate::binding::{
    BLOB_THRESHOLD, Database, Error, Result, external_hash, fetch_blob, retain_blob,
};

#[derive(Serialize, Deserialize)]
enum Piece {
    Inline(#[serde(with = "serde_bytes")] Vec<u8>),
    Bytes(#[serde(with = "serde_bytes")] [u8; 32]),
    Utf16(#[serde(with = "serde_bytes")] [u8; 32]),
    JsonText(#[serde(with = "serde_bytes")] [u8; 32]),
    EscapedJson(
        #[serde(with = "serde_bytes")] [u8; 32],
        Vec<(usize, String)>,
    ),
}

// A UTF-16 code unit can occupy up to three bytes in a row.
const INLINE_UNITS: usize = BLOB_THRESHOLD / 3;

struct Payload {
    range: Range<usize>,
    utf16: bool,
}

/// A bounded walk of the typed event record encoded by the browser ABI.
/// The protocol depends on the store, so the log only locates payloads.
/// It preserves field IDs, tags, lengths and all other bytes verbatim.
struct Packed<'a> {
    bytes: &'a [u8],
    pos: usize,
    payloads: Vec<Payload>,
}

impl Packed<'_> {
    /// Collects candidate ranges before retaining anything. A partial match
    /// leaves the entire argument available for opaque storage.
    fn payloads(bytes: &[u8]) -> Option<Vec<Payload>> {
        let mut input = Packed {
            bytes,
            pos: 0,
            payloads: Vec::new(),
        };
        input.record(0)?;
        (input.pos == bytes.len()).then_some(input.payloads)
    }

    fn take(&mut self, size: usize) -> Option<&[u8]> {
        let end = self.pos.checked_add(size)?;
        let bytes = self.bytes.get(self.pos..end)?;
        self.pos = end;
        Some(bytes)
    }

    fn word(&mut self) -> Option<usize> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?) as usize)
    }

    fn count(&mut self) -> Option<usize> {
        let n = self.word()?;
        (n <= 65_536).then_some(n)
    }

    fn record(&mut self, depth: usize) -> Option<()> {
        for _ in 0..self.count()? {
            self.take(4)?; // Field ID
            self.value(depth)?;
        }
        Some(())
    }

    fn skip(&mut self, size: usize) -> Option<()> {
        self.take(size).map(|_| ())
    }

    fn blob(&mut self) -> Option<()> {
        let len = self.word()?;
        self.skip(len)
    }

    fn payload(&mut self, utf16: bool) -> Option<()> {
        let len = self.word()?;
        let start = self.pos;
        let limit = if utf16 { INLINE_UNITS } else { BLOB_THRESHOLD };
        self.skip(if utf16 { len.checked_mul(2)? } else { len })?;
        if len > limit {
            self.payloads.push(Payload {
                range: start..self.pos,
                utf16,
            });
        }
        Some(())
    }

    /// Advances over exactly one value, including any nested fields.
    fn value(&mut self, depth: usize) -> Option<()> {
        if depth >= 32 {
            return None;
        }
        match self.take(1)?[0] {
            0 | 6 | 27 => Some(()),
            1 => self.skip(1),
            2 | 3 | 14 | 15 => self.skip(8),
            4 | 23 => self.payload(true),
            5 | 24 => self.payload(false),
            7 => self.skip(4),
            tag @ (8 | 16 | 25) => {
                // Each map entry has a key and a value.
                let width = if tag == 16 { 2 } else { 1 };
                for _ in 0..self.count()? * width {
                    self.value(depth + 1)?;
                }
                Some(())
            }
            9 => self.record(depth + 1),
            tag @ (10 | 20) => self.row(tag),
            12 => {
                self.take(4)?;
                self.value(depth + 1)
            }
            13 => self.skip(12),
            21 => {
                let tag = self.take(1)?[0];
                self.row(tag)?;
                self.skip(5)
            }
            22 => self.skip(32),
            26 => self.value(depth + 1),
            28 => {
                self.take(32 + 32 + 8)?; // Space, content hash and size
                self.blob()?; // Media type
                self.blob() // Upload receipt
            }
            29 => self.skip(64),
            _ => None,
        }
    }

    fn row(&mut self, tag: u8) -> Option<()> {
        self.take(4)?; // Relation ID
        match tag {
            10 => self.skip(32),
            20 => {
                self.blob()?; // Allocating event
                self.skip(32 + 8) // Site and ordinal
            }
            _ => None,
        }
    }
}

/// Retains a log reference in the batch transaction. SQLite stores 1 in
/// the record header, so updating it to 2 grows the record by a byte and
/// allocates a second set of overflow pages. Free the matching record first
/// so SQLite can reuse its pages before the batch writes the WAL.
fn retain(db: &Database, hash: &[u8; 32], bytes: &[u8]) -> Result<()> {
    if db.execute(
        "DELETE FROM blobs WHERE hash = ? AND refs = 1 AND bytes = ?",
        rusqlite::params![hash, bytes],
    )? == 0
    {
        return retain_blob(db, hash, bytes);
    }
    db.execute(
        "INSERT INTO blobs (hash, refs, bytes) VALUES (?, 2, ?)",
        rusqlite::params![hash, bytes],
    )?;
    Ok(())
}

/// Shares large values with row fields under their canonical hashes.
fn pieces(
    db: &Database,
    bytes: &[u8],
    mut strings: Option<&mut BTreeMap<Vec<u8>, [u8; 32]>>,
) -> Result<Vec<Piece>> {
    let payloads = Packed::payloads(bytes).unwrap_or_default();
    // An opaque value can itself be a complete wire record. Prefer an
    // exact whole-value match with a row written in this transaction.
    if !payloads.is_empty()
        && let Some(hash) = external_hash(bytes)
        && !db
            .query("SELECT 1 FROM blobs WHERE hash = ?", [hash], |_| Ok(()))?
            .is_empty()
    {
        retain(db, &hash, bytes)?;
        return Ok(vec![Piece::Bytes(hash)]);
    }
    let mut output = Vec::new();
    let mut start = 0;
    for Payload { range, utf16 } in payloads {
        let payload = &bytes[range.clone()];
        let decoded;
        let stored = if utf16 {
            let units = payload
                .as_chunks::<2>()
                .0
                .iter()
                .map(|x| u16::from_le_bytes(*x))
                .collect::<Vec<_>>();
            decoded = Text::from_utf16(&units);
            decoded.index_key()
        } else {
            payload
        };
        if let Some(hash) = external_hash(stored) {
            retain(db, &hash, stored)?;
            append(db, &mut output, &bytes[start..range.start])?;
            if utf16
                && let Some(strings) = strings.as_deref_mut()
                && let Ok(value) = std::str::from_utf8(stored)
            {
                strings.insert(value.as_bytes().to_vec(), hash);
            }
            output.push(if utf16 {
                Piece::Utf16(hash)
            } else {
                Piece::Bytes(hash)
            });
            start = range.end;
        }
    }
    append(db, &mut output, &bytes[start..])?;
    Ok(output)
}

// Keep only noncanonical spellings at their decoded UTF-8 offsets. The
// signed text has already decoded to exactly the referenced argument.
fn json_piece(hash: [u8; 32], raw: &[u8], text: &str) -> Result<Piece> {
    if serde_json::to_vec(text).map_err(|_| INVALID)? == raw {
        return Ok(Piece::JsonText(hash));
    }
    let mut escapes = Vec::new();
    let mut pos = 1;
    for (offset, ch) in text.char_indices() {
        if raw[pos] != b'\\' {
            pos += ch.len_utf8();
            continue;
        }
        let end = pos
            + if raw[pos + 1] == b'u' {
                6 * ch.len_utf16()
            } else {
                2
            };
        let spelling = std::str::from_utf8(&raw[pos..end]).map_err(|_| INVALID)?;
        let canonical = serde_json::to_string(&ch).map_err(|_| INVALID)?;
        if spelling != &canonical[1..canonical.len() - 1] {
            escapes.push((offset, spelling.to_owned()));
        }
        pos = end;
    }
    Ok(Piece::EscapedJson(hash, escapes))
}

fn restore_json(bytes: &mut Vec<u8>, data: &[u8], escapes: &[(usize, String)]) -> Result<()> {
    let text = std::str::from_utf8(data).map_err(|_| INVALID)?;
    bytes.push(b'"');
    let mut start = 0;
    for (offset, spelling) in escapes {
        let prefix = text.get(start..*offset).ok_or(INVALID)?;
        let ch = text[*offset..].chars().next().ok_or(INVALID)?;
        if !spelling.starts_with('\\')
            || spelling.len() > 12
            || serde_json::from_str::<char>(&format!("\"{spelling}\"")).ok() != Some(ch)
        {
            return Err(INVALID);
        }
        let part = serde_json::to_vec(prefix).map_err(|_| INVALID)?;
        bytes.extend(&part[1..part.len() - 1]);
        bytes.extend(spelling.as_bytes());
        start = offset + ch.len_utf8();
    }
    let tail = serde_json::to_vec(&text[start..]).map_err(|_| INVALID)?;
    bytes.extend(&tail[1..]);
    Ok(())
}

#[test]
fn signed_json_preserves_escape_case_and_surrogate_pairs() -> Result<()> {
    let raw = br#""\u006c\t\/\\\u00eF\uD83d\uDE00\"""#;
    let text = serde_json::from_slice::<String>(raw).unwrap();
    let Piece::EscapedJson(_, escapes) = json_piece([0; 32], raw, &text)? else {
        panic!()
    };
    let mut recovered = Vec::new();
    restore_json(&mut recovered, text.as_bytes(), &escapes)?;
    assert_eq!(recovered, raw);
    Ok(())
}

fn evidence_pieces(
    db: &Database,
    bytes: &[u8],
    strings: &BTreeMap<Vec<u8>, [u8; 32]>,
) -> Result<Vec<Piece>> {
    let mut output = Vec::new();
    let mut start = 0;
    let mut quote = None;
    let mut escaped = false;
    for (i, &byte) in bytes.iter().enumerate() {
        if byte == b'"'
            && !escaped
            && !strings.is_empty()
            && let Some(begin) = quote.replace(i)
            && i - begin > BLOB_THRESHOLD
            && let Ok(value) = serde_json::from_slice::<String>(&bytes[begin..=i])
            && let Some(hash) = strings.get(value.as_bytes())
        {
            append(db, &mut output, &bytes[start..begin])?;
            retain(db, hash, value.as_bytes())?;
            output.push(json_piece(*hash, &bytes[begin..=i], &value)?);
            start = i + 1;
            quote = None;
        }
        escaped = byte == b'\\' && !escaped;
    }
    append(db, &mut output, &bytes[start..])?;
    Ok(output)
}

fn append(db: &Database, output: &mut Vec<Piece>, bytes: &[u8]) -> Result<()> {
    if let Some(hash) = external_hash(bytes) {
        retain(db, &hash, bytes)?;
        output.push(Piece::Bytes(hash));
    } else if !bytes.is_empty() {
        output.push(Piece::Inline(bytes.to_vec()));
    }
    Ok(())
}

const INVALID: Error = Error::Format("Invalid logged argument reference");

fn values(record: &mut BatchRecord, evidence: bool) -> impl Iterator<Item = &mut Vec<u8>> {
    record.events.iter_mut().flat_map(move |event| {
        event
            .arguments
            .iter_mut()
            .map(|arg| &mut arg.value)
            .chain(event.evidence.iter_mut().filter(move |_| evidence))
    })
}

/// Encodes the durable record, keeping standalone batch encodings self-contained.
pub(crate) fn store(db: &Database, record: &mut BatchRecord) -> Result<Vec<u8>> {
    let evidence = record.events.iter().any(|e| {
        e.evidence
            .as_ref()
            .is_some_and(|v| v.len() > 2 * INLINE_UNITS)
    });
    if !evidence
        && !record
            .events
            .iter()
            .flat_map(|event| &event.arguments)
            .any(|arg| arg.value.len() > 2 * INLINE_UNITS)
    {
        return Ok(record.encode()?);
    }
    let mut inputs = Vec::new();
    for event in &mut record.events {
        let mut strings = BTreeMap::new();
        let reviewed = event
            .evidence
            .as_ref()
            .is_some_and(|v| v.starts_with(b"CFRE\x01"));
        for arg in &mut event.arguments {
            let value = &mut arg.value;
            let parts = pieces(db, value, reviewed.then_some(&mut strings))?;
            let stored = rmp_serde::to_vec(&(value.len(), parts)).map_err(|_| INVALID)?;
            inputs.push(std::mem::replace(value, stored));
        }
        if evidence && let Some(value) = &mut event.evidence {
            let parts = evidence_pieces(db, value, &strings)?;
            let stored = rmp_serde::to_vec(&(value.len(), parts)).map_err(|_| INVALID)?;
            inputs.push(std::mem::replace(value, stored));
        }
    }
    let encoded = codec::encode_external(record, evidence)?;
    for (arg, input) in values(record, evidence).zip(inputs) {
        *arg = input;
    }
    Ok(encoded)
}

/// Replaces large inputs with shared blob references for the durable
/// encoding and returns the original values for the live batch.
pub(crate) fn externalize(
    db: &Database,
    events: &mut [LoggedEvent],
) -> Result<Option<Vec<Vec<u8>>>> {
    if !events
        .iter()
        .flat_map(|event| &event.arguments)
        .any(|arg| arg.value.len() > 2 * INLINE_UNITS)
    {
        return Ok(None);
    }
    let mut inputs = Vec::new();
    for arg in events.iter_mut().flat_map(|event| &mut event.arguments) {
        let stored = rmp_serde::to_vec(&(arg.value.len(), pieces(db, &arg.value, None)?))
            .map_err(|_| INVALID)?;
        inputs.push(std::mem::replace(&mut arg.value, stored));
    }
    Ok(Some(inputs))
}

/// Rehydrates argument bytes for branch step replay and identifies each reference for trim.
pub(crate) fn restore(db: Option<&Database>, events: &mut [LoggedEvent]) -> Result<Vec<[u8; 32]>> {
    restore_values(
        db,
        events
            .iter_mut()
            .flat_map(|event| event.arguments.iter_mut().map(|arg| &mut arg.value)),
    )
}

/// Rehydrates argument and evidence bytes for batch replay and identifies each reference for trim.
pub(super) fn restore_batch(
    db: Option<&Database>,
    record: &mut BatchRecord,
    evidence: bool,
) -> Result<Vec<[u8; 32]>> {
    restore_values(db, values(record, evidence))
}

fn restore_values<'a>(
    db: Option<&Database>,
    items: impl Iterator<Item = &'a mut Vec<u8>>,
) -> Result<Vec<[u8; 32]>> {
    let mut hashes = Vec::new();
    for arg in items {
        let (len, pieces): (usize, Vec<Piece>) = rmp_serde::from_slice(arg).map_err(|_| INVALID)?;
        if rmp_serde::to_vec(&(len, &pieces)).map_err(|_| INVALID)? != *arg {
            return Err(INVALID);
        }
        let mut bytes = Vec::new();
        for piece in pieces {
            match piece {
                Piece::Inline(data) => bytes.extend(data),
                Piece::Bytes(hash)
                | Piece::Utf16(hash)
                | Piece::JsonText(hash)
                | Piece::EscapedJson(hash, _) => {
                    hashes.push(hash);
                    // Trimming needs only the references, even for a large batch.
                    let Some(db) = db else { continue };
                    let data = fetch_blob(db, &hash)?.ok_or(INVALID)?;
                    if let Piece::EscapedJson(_, escapes) = piece {
                        restore_json(&mut bytes, &data, &escapes)?;
                    } else if matches!(piece, Piece::JsonText(_)) {
                        let text = std::str::from_utf8(&data).map_err(|_| INVALID)?;
                        serde_json::to_writer(&mut bytes, text).map_err(|_| INVALID)?;
                    } else if matches!(piece, Piece::Utf16(_)) {
                        let text = Text::from_index_key(&data).map_err(|_| INVALID)?;
                        bytes.extend(text.to_utf16().into_iter().flat_map(u16::to_le_bytes));
                    } else {
                        bytes.extend(data);
                    }
                }
            }
            if bytes.len() > len {
                return Err(INVALID);
            }
        }
        if db.is_some() {
            if bytes.len() != len {
                return Err(INVALID);
            }
            *arg = bytes;
        }
    }
    Ok(hashes)
}
