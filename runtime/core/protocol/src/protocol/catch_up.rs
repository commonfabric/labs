//! Transfer a fresh row baseline using updates the reader already holds.
//! Only bytes from the newly released view can select a dictionary entry.
//! Ordering, label definitions and references have their normal wire meaning
//! only after the complete projection has been reconstructed and verified.

use super::{CodecError, FirstMessage, Positions, wire::Result};
use crate::{
    describe::row_binding,
    payload::{self, Field},
    wire::{Reader, Writer},
};
use commonfabric_core_identity::sha256;
use commonfabric_core_ir::plan::PlanHash;
use std::collections::BTreeMap;

const MAX_UPDATES: usize = 1024;
const COMPRESSED: [u8; 4] = 2u32.to_le_bytes();

type Digest = [u8; 32];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RowOffer {
    plan: PlanHash,
    hashes: Vec<Digest>,
}

fn updates(rows: &[u8]) -> crate::Result<Vec<std::ops::Range<usize>>> {
    let mut input = Reader::payload(rows);
    if input.u32()? != 0 {
        return Err(crate::Error::Encoding);
    }
    let mut ranges = Vec::new();
    payload::read_edits_with::<Field>(&mut input, |range| {
        if ranges.len() == MAX_UPDATES {
            return Err(crate::Error::Limit);
        }
        ranges.push(range.start + 4..range.end + 4);
        Ok(())
    })?;
    input.finish()?;
    Ok(ranges)
}

fn eligible(page: &FirstMessage, plan: PlanHash, held: Positions) -> bool {
    page.positions.space >= held.space
        && match (page.positions.user, held.user) {
            (Some(now), Some(before)) => now >= before,
            (None, None) => true,
            _ => false,
        }
        && page.positions != held
        && page.support_rows.is_empty()
        && page.changes.is_none()
        && row_binding(
            &page.dictionaries.identifiers,
            std::iter::once(page.sub_id),
            page.sub_id,
        )
        .is_ok_and(|binding| binding.is_some_and(|b| b.plan_hash == plan))
}

impl RowOffer {
    pub fn new(plan: PlanHash, rows: &[u8]) -> Option<Self> {
        let ranges = updates(rows).ok()?;
        if ranges.is_empty() || rows.len() <= 32 * ranges.len() + 80 {
            return None;
        }
        let hashes = ranges
            .into_iter()
            .map(|range| sha256(&rows[range]))
            .collect::<Vec<_>>();
        super::distinct(hashes.iter()).ok()?;
        Some(Self { plan, hashes })
    }

    pub(super) fn encode(&self) -> Vec<u8> {
        let mut value = self.plan.0.to_vec();
        value.extend_from_slice(self.hashes.as_flattened());
        value
    }

    pub(super) fn decode(value: &[u8]) -> Result<Self> {
        if !(64..=32 * (1 + MAX_UPDATES)).contains(&value.len()) || !value.len().is_multiple_of(32)
        {
            return Err(CodecError("Invalid row offer"));
        }
        let plan = PlanHash(value[..32].try_into().unwrap());
        let hashes = value[32..]
            .chunks_exact(32)
            .map(|h| h.try_into().unwrap())
            .collect::<Vec<Digest>>();
        super::distinct(hashes.iter())?;
        Ok(Self { plan, hashes })
    }

    /// Send a compressed response only when it also pays for the offer.
    /// A miss still costs the offer in addition to the ordinary baseline.
    pub fn compress(&self, page: &FirstMessage, held: Positions) -> Option<Vec<u8>> {
        let rows = &page.rows;
        let budget = rows.len().checked_sub(5 + 32 + 32 * self.hashes.len())?;
        if !eligible(page, self.plan, held) {
            return None;
        }
        let mut available: BTreeMap<_, _> = self
            .hashes
            .iter()
            .enumerate()
            .map(|(i, h)| (*h, i))
            .collect();
        let mut matches = Vec::new();
        for range in updates(rows).ok()? {
            if let Some(index) = available.remove(&sha256(&rows[range.clone()])) {
                matches.push((range, index));
            }
        }
        if matches.is_empty() {
            return None;
        }
        let mut out = Writer::payload();
        out.bytes(&COMPRESSED).ok()?;
        out.bytes(&sha256(rows)).ok()?;
        out.len(matches.len()).ok()?;
        let mut start = 0;
        for (range, index) in matches {
            payload::blob_out(&mut out, &rows[start..range.start]).ok()?;
            out.len(index).ok()?;
            start = range.end;
        }
        out.bytes(&rows[start..]).ok()?;
        let bytes = out.finish();
        (bytes.len() < budget).then_some(bytes)
    }
}

pub fn compressed(page: &FirstMessage) -> bool {
    page.rows.starts_with(&COMPRESSED)
}

/// Apply each offered update at most once. The output writer also bounds
/// the sum of copied and literal bytes by the frame limit.
pub fn expand(
    page: &FirstMessage,
    plan: PlanHash,
    held: Positions,
    rows: &[u8],
) -> crate::Result<Vec<u8>> {
    if !compressed(page) || !eligible(page, plan, held) {
        return Err(crate::Error::Encoding);
    }
    let mut input = Reader::payload(&page.rows[4..]);
    let digest = input.fixed::<32>()?;
    let mut ranges: Vec<_> = updates(rows)?.into_iter().map(Some).collect();
    let count = input.count(ranges.len(), 8)?;
    if count == 0 {
        return Err(crate::Error::Encoding);
    }
    let mut out = Writer::payload();
    for _ in 0..count {
        out.bytes(payload::blob(&mut input)?)?;
        let range = ranges
            .get_mut(input.u32()? as usize)
            .and_then(Option::take)
            .ok_or(crate::Error::Encoding)?;
        out.bytes(&rows[range])?;
    }
    out.bytes(input.rest())?;
    let bytes = out.finish();
    if sha256(&bytes) != digest || !bytes.starts_with(&0u32.to_le_bytes()) {
        return Err(crate::Error::Digest);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_have_one_plan_and_a_bounded_list_of_distinct_updates() {
        for size in [0, 32, 63, 65, 96, 32 * (MAX_UPDATES + 2)] {
            assert!(RowOffer::decode(&vec![0; size]).is_err());
        }
        let mut bytes = vec![0; 32];
        for i in 0..MAX_UPDATES {
            bytes.extend_from_slice(&sha256(&i.to_le_bytes()));
        }
        assert_eq!(RowOffer::decode(&bytes).unwrap().encode(), bytes);
    }
}
