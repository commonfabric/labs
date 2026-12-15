//! Stores large admitted values under the same hashes as row fields.
//! A log reference lives until trim, independently of the row's lifetime.

use commonfabric_core_oplib::text::Text;
use serde::{Deserialize, Serialize};

use super::{BatchRecord, codec};
use crate::binding::{
    BLOB_THRESHOLD, Database, Error, Result, external_hash, fetch_blob, retain_blob,
};

#[derive(Serialize, Deserialize)]
enum Piece {
    Inline(#[serde(with = "serde_bytes")] Vec<u8>),
    Bytes(#[serde(with = "serde_bytes")] [u8; 32]),
    Utf16(#[serde(with = "serde_bytes")] [u8; 32]),
}

/// Identifies length-delimited text and binary payloads inside a packed
/// argument. This is a lossless storage transform over opaque bytes. The
/// original tags, lengths, and all intervening bytes are preserved verbatim.
fn pieces(db: &Database, bytes: &[u8]) -> Result<Vec<Piece>> {
    // An opaque value can itself contain bytes that look like tags. Prefer
    // a whole-value match with a row written earlier in this transaction.
    if let Some(hash) = external_hash(bytes)
        && db.execute(
            "UPDATE blobs SET refs = refs + 1 WHERE hash = ? AND bytes = ? AND refs < 9223372036854775807",
            rusqlite::params![hash, bytes],
        )? == 1
    {
        return Ok(vec![Piece::Bytes(hash)]);
    }
    let mut output = Vec::new();
    let mut start = 0;
    let mut pos = 0;
    while pos + 5 <= bytes.len() {
        let tag = bytes[pos];
        pos += 1;
        let text = matches!(tag, 4 | 23);
        if !text && !matches!(tag, 5 | 24) {
            continue;
        }
        let len = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let begin = pos + 4;
        let size = if text { len.saturating_mul(2) } else { len };
        if size <= BLOB_THRESHOLD || size > bytes.len() - begin {
            continue;
        }
        let end = begin + size;
        let payload = &bytes[begin..end];
        let decoded;
        let stored = if text {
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
        pos = end;
        if let Some(hash) = external_hash(stored) {
            retain_blob(db, &hash, stored)?;
            append(db, &mut output, &bytes[start..begin])?;
            output.push(if text {
                Piece::Utf16(hash)
            } else {
                Piece::Bytes(hash)
            });
            start = end;
        }
    }
    append(db, &mut output, &bytes[start..])?;
    Ok(output)
}

fn append(db: &Database, output: &mut Vec<Piece>, bytes: &[u8]) -> Result<()> {
    if let Some(hash) = external_hash(bytes) {
        retain_blob(db, &hash, bytes)?;
        output.push(Piece::Bytes(hash));
    } else if !bytes.is_empty() {
        output.push(Piece::Inline(bytes.to_vec()));
    }
    Ok(())
}

const INVALID: Error = Error::Format("Invalid logged argument reference");

/// Encodes the durable record, keeping standalone batch encodings self-contained.
pub(crate) fn store(db: &Database, record: &mut BatchRecord) -> Result<Vec<u8>> {
    if !record
        .events
        .iter()
        .flat_map(|event| &event.arguments)
        .any(|arg| arg.value.len() > BLOB_THRESHOLD)
    {
        return Ok(record.encode()?);
    }
    let mut inputs = Vec::new();
    for arg in record
        .events
        .iter_mut()
        .flat_map(|event| &mut event.arguments)
    {
        let stored =
            rmp_serde::to_vec(&(arg.value.len(), pieces(db, &arg.value)?)).map_err(|_| INVALID)?;
        inputs.push(std::mem::replace(&mut arg.value, stored));
    }
    let encoded = codec::encode_external(record)?;
    for (arg, input) in record
        .events
        .iter_mut()
        .flat_map(|event| &mut event.arguments)
        .zip(inputs)
    {
        arg.value = input;
    }
    Ok(encoded)
}

/// Rehydrates argument bytes for replay and identifies each reference for trim.
pub(super) fn restore(db: Option<&Database>, record: &mut BatchRecord) -> Result<Vec<[u8; 32]>> {
    let mut hashes = Vec::new();
    for arg in record
        .events
        .iter_mut()
        .flat_map(|event| &mut event.arguments)
    {
        let (len, pieces): (usize, Vec<Piece>) =
            rmp_serde::from_slice(&arg.value).map_err(|_| INVALID)?;
        if rmp_serde::to_vec(&(len, &pieces)).map_err(|_| INVALID)? != arg.value {
            return Err(INVALID);
        }
        let mut bytes = Vec::new();
        for piece in pieces {
            match piece {
                Piece::Inline(data) => bytes.extend(data),
                Piece::Bytes(hash) | Piece::Utf16(hash) => {
                    hashes.push(hash);
                    // Trimming needs only the references, even for a large batch.
                    let Some(db) = db else { continue };
                    let data = fetch_blob(db, &hash)?.ok_or(INVALID)?;
                    if matches!(piece, Piece::Utf16(_)) {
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
            arg.value = bytes;
        }
    }
    Ok(hashes)
}
