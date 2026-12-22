//! Transfer a fresh row baseline using updates the reader already holds.
//! Only bytes from the newly released view can select a dictionary entry.
//! Ordering, label definitions and references have their normal wire meaning
//! only after the complete projection has been reconstructed and verified.

use super::{CodecError, FirstMessage, Positions, wire::Result};
use crate::{
    describe::row_binding,
    payload::{self, Field, evidence},
    wire::{Reader, Writer},
};
use commonfabric_core_identity::sha256;
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_kernel::Label;
use std::{collections::BTreeMap, ops::Range};

const MAX_UPDATES: usize = 1024;
const COMPRESSED: [u8; 4] = 2u32.to_le_bytes();

type Digest = [u8; 32];

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RowOffer {
    plan: PlanHash,
    hashes: Vec<Digest>,
}

/// One label class index and any definition after it.
struct Slot {
    range: Range<usize>,
    class: usize,
}

/// Part of an edit list and the indexes of its label slots.
struct Span {
    range: Range<usize>,
    slots: Range<usize>,
}

/// Locates the updates and labels in an edit list. Classes are numbered by
/// first use, so inserting a row can renumber the labels of later rows.
/// Comparing and copying updates therefore goes through the labels.
struct Layout<'a> {
    edits: &'a [u8],
    slots: Vec<Slot>,
    updates: Vec<Span>,

    /// The encoded label of each class the edit list defines.
    classes: Vec<&'a [u8]>,
}

impl<'a> Layout<'a> {
    /// Reads a complete projection, which is a zero word and an edit list.
    fn new(rows: &'a [u8]) -> crate::Result<Self> {
        let edits = rows
            .strip_prefix(&0u32.to_le_bytes())
            .ok_or(crate::Error::Encoding)?;
        Self::edits(edits, None)
    }

    /// With `defined` every slot holds only an index into that list.
    fn edits(edits: &'a [u8], defined: Option<&[Label]>) -> crate::Result<Self> {
        let mut layout = Self {
            edits,
            slots: Vec::new(),
            updates: Vec::new(),
            classes: Vec::new(),
        };
        let mut input = Reader::payload(edits);
        payload::read_edits_with::<Field>(&mut input, defined, |range, class| {
            match class {
                Some(class) => {
                    if defined.is_none() && class == layout.classes.len() {
                        layout.classes.push(&edits[range.start + 4..range.end]);
                    }
                    layout.slots.push(Slot { range, class });
                }
                None => {
                    if layout.updates.len() == MAX_UPDATES {
                        return Err(crate::Error::Limit);
                    }
                    let first = layout
                        .slots
                        .partition_point(|slot| slot.range.start < range.start);
                    let slots = first..layout.slots.len();
                    layout.updates.push(Span { range, slots });
                }
            }
            Ok(())
        })?;
        input.finish()?;
        Ok(layout)
    }

    /// Digests every update with its labels in place of their indexes.
    fn digests(&self) -> Vec<Digest> {
        let labels: Vec<_> = self.classes.iter().map(|label| sha256(label)).collect();
        self.updates
            .iter()
            .map(|update| {
                let mut bytes = Vec::new();
                self.copy(&mut bytes, update, |out, class| {
                    out.extend_from_slice(&labels[class]);
                });
                sha256(&bytes)
            })
            .collect()
    }

    /// Appends a span of the edit list, writing each label slot with `label`.
    fn copy(&self, out: &mut Vec<u8>, span: &Span, mut label: impl FnMut(&mut Vec<u8>, usize)) {
        let mut start = span.range.start;
        for slot in &self.slots[span.slots.clone()] {
            out.extend_from_slice(&self.edits[start..slot.range.start]);
            label(out, slot.class);
            start = slot.range.end;
        }
        out.extend_from_slice(&self.edits[start..span.range.end]);
    }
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
        let layout = Layout::new(rows).ok()?;
        let count = layout.updates.len();
        if count == 0 || rows.len() <= 32 * count + 80 {
            return None;
        }
        let hashes = layout.digests();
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
        let layout = Layout::new(rows).ok()?;
        // Literals number their labels in a list of their own. The reader
        // already has the labels of every update it copies.
        let mut classes = Vec::new();
        let mut numbers = BTreeMap::new();
        let mut literal = |range, slots| {
            let mut bytes = Vec::new();
            layout.copy(&mut bytes, &Span { range, slots }, |out, class| {
                let number = *numbers.entry(class).or_insert_with(|| {
                    classes.push(layout.classes[class]);
                    classes.len() as u32 - 1
                });
                out.extend_from_slice(&number.to_le_bytes());
            });
            bytes
        };
        let mut matches = Vec::new();
        let (mut start, mut slot) = (0, 0);
        for (update, hash) in layout.updates.iter().zip(layout.digests()) {
            if let Some(index) = available.remove(&hash) {
                let before = literal(start..update.range.start, slot..update.slots.start);
                matches.push((before, index));
                (start, slot) = (update.range.end, update.slots.end);
            }
        }
        if matches.is_empty() {
            return None;
        }
        let last = literal(start..layout.edits.len(), slot..layout.slots.len());

        let mut out = Writer::payload();
        out.bytes(&COMPRESSED).ok()?;
        out.bytes(&sha256(rows)).ok()?;
        out.len(classes.len()).ok()?;
        for label in classes {
            out.bytes(label).ok()?;
        }
        out.len(matches.len()).ok()?;
        for (before, index) in matches {
            payload::blob_out(&mut out, &before).ok()?;
            out.len(index).ok()?;
        }
        out.bytes(&last).ok()?;
        let bytes = out.finish();
        (bytes.len() < budget).then_some(bytes)
    }
}

pub fn compressed(page: &FirstMessage) -> bool {
    page.rows.starts_with(&COMPRESSED)
}

/// Rebuilds the released projection from the message and the held rows.
/// Each offered update applies at most once. The output writer also bounds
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
    let held = Layout::new(rows)?;
    let mut classes = payload::list(&mut input, evidence::decode::<Label>)?;
    let literals = classes.len();
    for label in &held.classes {
        classes.push(evidence::decode(&mut Reader::payload(label))?);
    }
    let mut updates: Vec<_> = held.updates.iter().map(Some).collect();
    let count = input.count(updates.len(), 8)?;
    if count == 0 {
        return Err(crate::Error::Encoding);
    }
    // Labels are indexes into `classes` here. Their final numbers depend on
    // the order of first use across literals and copied updates.
    let mut edits = Vec::new();
    for _ in 0..count {
        edits.extend_from_slice(payload::blob(&mut input)?);
        let update = updates
            .get_mut(input.u32()? as usize)
            .and_then(Option::take)
            .ok_or(crate::Error::Encoding)?;
        held.copy(&mut edits, update, |out, class| {
            out.extend_from_slice(&((literals + class) as u32).to_le_bytes());
        });
    }
    edits.extend_from_slice(input.rest());

    let mut out = Writer::payload();
    out.u32(0)?;
    let mut numbers = BTreeMap::new();
    let mut start = 0;
    for Slot { range, class } in Layout::edits(&edits, Some(&classes))?.slots {
        out.bytes(&edits[start..range.start])?;
        let label = &classes[class];
        if let Some(number) = numbers.get(label) {
            out.u32(*number)?;
        } else {
            let number = numbers.len() as u32;
            out.u32(number)?;
            evidence::encode(&mut out, label)?;
            numbers.insert(label, number);
        }
        start = range.end;
    }
    out.bytes(&edits[start..])?;
    let bytes = out.finish();
    if sha256(&bytes) != digest {
        return Err(crate::Error::Digest);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::Dictionaries;
    use commonfabric_core_kernel::Atom;

    const PLAN: PlanHash = PlanHash([5; 32]);
    const HELD: Positions = Positions {
        space: 1,
        user: None,
    };

    /// A row's identifier, its text value and the time its label expires.
    type Row = (u8, &'static str, Option<u64>);

    /// Encodes an existence label, then a placement and update for each row.
    fn projection(rows: &[Row]) -> Vec<u8> {
        let mut classes = Vec::new();
        let mut label = |out: &mut Writer, expires: Option<u64>| {
            let label = Label {
                confidentiality: expires
                    .map(|at| vec![Atom::Expires(at)])
                    .into_iter()
                    .collect(),
                ..Default::default()
            };
            let known = classes.iter().position(|c| *c == label);
            out.len(known.unwrap_or(classes.len())).unwrap();
            if known.is_none() {
                evidence::encode(out, &label).unwrap();
                classes.push(label);
            }
        };
        let mut out = Writer::payload();
        for word in [0, 1, 17, 0, 1 + 2 * rows.len() as u32] {
            out.u32(word).unwrap();
        }
        out.byte(3).unwrap();
        label(&mut out, None);
        for (at, (id, text, expires)) in rows.iter().enumerate() {
            out.byte(1).unwrap();
            out.bytes(&[*id; 32]).unwrap();
            out.len(at).unwrap();
            out.byte(2).unwrap();
            out.bytes(&[*id; 32]).unwrap();
            out.byte(1).unwrap();
            label(&mut out, *expires);
            out.u32(1).unwrap();
            out.u32(1).unwrap();
            // A present field, unwrapped, holding opaque bytes.
            out.bytes(&[1, 0, 1, 13]).unwrap();
            payload::blob_out(&mut out, text.as_bytes()).unwrap();
            out.u32(1).unwrap();
            label(&mut out, *expires);
            out.u32(0).unwrap();
        }
        let bytes = out.finish();
        assert!(Layout::new(&bytes).is_ok());
        bytes
    }

    fn page(rows: Vec<u8>) -> FirstMessage {
        let mut binding = Writer::payload();
        binding.u32(1).unwrap();
        binding.bytes(&[6; 32]).unwrap();
        binding.bytes(&PLAN.0).unwrap();
        binding.u32(17).unwrap();
        binding.byte(0).unwrap();
        FirstMessage {
            seq: 1,
            sub_id: 1,
            request_id: 1,
            positions: Positions { space: 2, ..HELD },
            dictionaries: Dictionaries {
                identifiers: binding.finish(),
                ..Default::default()
            },
            rows,
            support_rows: Vec::new(),
            changes: None,
        }
    }

    const TEXT: &str = "Enough text in each row for a reused update to pay for its digest";

    fn rows(expires: impl Fn(u8) -> Option<u64>) -> Vec<Row> {
        (1..=12).map(|id| (id, TEXT, expires(id))).collect()
    }

    /// Sends `after` to a reader of `before`, returning the updates it reused.
    fn reused(before: &[Row], after: &[Row]) -> usize {
        let (before, after) = (projection(before), projection(after));
        let offer = RowOffer::new(PLAN, &before).unwrap();
        let hashes = Layout::new(&after).unwrap().digests();
        let Some(rows) = offer.compress(&page(after.clone()), HELD) else {
            return 0;
        };
        assert!(rows.len() + 32 * offer.hashes.len() < after.len());
        assert_eq!(expand(&page(rows), PLAN, HELD, &before).unwrap(), after);
        hashes.iter().filter(|h| offer.hashes.contains(h)).count()
    }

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

    #[test]
    fn a_change_in_label_order_keeps_every_unchanged_update() {
        let public = |_| None;
        let own = |id| Some(u64::from(id));
        let shared = |id| Some(u64::from(id % 3));
        for before in [rows(public), rows(own), rows(shared)] {
            for new in [(90, TEXT, None), (90, TEXT, Some(2)), (90, TEXT, Some(90))] {
                for at in [0, 5, 12] {
                    let mut after = before.clone();
                    after.insert(at, new);
                    assert_eq!(reused(&before, &after), 12);
                    after.remove(if at == 0 { 1 } else { 0 });
                    assert_eq!(reused(&before, &after), 11);
                }
            }
            let mut after = before.clone();
            after.reverse();
            assert_eq!(reused(&before, &after), 12);
        }
    }

    #[test]
    fn an_update_is_sent_again_when_its_value_or_label_changes() {
        let before = rows(|id| Some(u64::from(id % 3)));
        for changed in [
            (4, "Another text", before[3].2),
            (4, TEXT, None),
            (4, TEXT, Some(2)),
            (4, TEXT, Some(90)),
        ] {
            let mut after = before.clone();
            after[3] = changed;
            assert_eq!(reused(&before, &after), 11);
        }
        // Every label differs, so the indexes match and no update does.
        let after = rows(|id| Some(100 + u64::from(id % 3)));
        assert_eq!(reused(&before, &after), 0);
    }

    #[test]
    fn a_damaged_message_or_another_held_copy_is_refused() {
        let before = rows(|id| Some(u64::from(id % 3)));
        let mut after = before.clone();
        after.insert(0, (90, TEXT, Some(2)));
        let (held, after) = (projection(&before), projection(&after));
        let offer = RowOffer::new(PLAN, &held).unwrap();
        let sent = offer.compress(&page(after), HELD).unwrap();
        assert!(expand(&page(sent.clone()), PLAN, HELD, &held).is_ok());
        for at in 0..sent.len() {
            assert!(expand(&page(sent[..at].to_vec()), PLAN, HELD, &held).is_err());
            for bits in [1, 128, 255] {
                let mut damaged = sent.clone();
                damaged[at] ^= bits;
                assert!(expand(&page(damaged), PLAN, HELD, &held).is_err());
            }
        }
        let other = projection(&rows(|id| Some(u64::from(id % 4))));
        assert!(expand(&page(sent), PLAN, HELD, &other).is_err());
    }
}
