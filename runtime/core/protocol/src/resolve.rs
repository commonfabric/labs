//! Tagged CRAB requests and sequenced replies for address resolution (ADDR-14).

use commonfabric_core_ir::plan::{FieldId, LineageId, PlanHash};

use crate::{
    Error, Result,
    wire::{Reader, Writer},
};

pub const RESOLVE: u8 = 20;
pub const RESOLVED: u8 = 21;
const MAX_ADDRESS: usize = 2048;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Resolve {
    pub request_id: u32,
    pub address: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolvedMessage {
    pub seq: u64,
    pub request_id: u32,
    pub result: Resolved,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Resolved {
    Found {
        kind: Kind,
        space: [u8; 32],
        entity: [u8; 32],
        canonical: String,
    },
    NotFound,
    Unavailable {
        retry_after_ms: u32,
    },
    /// The number of an answer, or of the kind of target in one, that this build
    /// does not know. It is only read.
    Unknown(u8),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Kind {
    Space,
    Instance { lineage: LineageId, plan: PlanHash },
    Export { export: u32, what: ExportKind },
    Row,
    OwnedRow { instance: [u8; 32] },
    Field { path: Vec<FieldId> },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum ExportKind {
    View,
    Query,
    Verb,
    Output,
    Title,
}

// Replies share the socket's sequence prefix. Tags 1 and 2 are required once
// each, in either order. The payload is bounded independently of extensions.
fn envelope(kind: u8, seq: Option<u64>, id: u32, payload: &[u8]) -> Option<Vec<u8>> {
    if id == 0 || seq == Some(0) {
        return None;
    }
    let mut w = Writer::message(kind);
    if let Some(seq) = seq {
        w.u64(seq).ok()?;
    }
    w.u32(2).ok()?;
    for (tag, bytes) in [(1, id.to_le_bytes().as_slice()), (2, payload)] {
        w.byte(tag).ok()?;
        w.len(bytes.len()).ok()?;
        w.bytes(bytes).ok()?;
    }
    Some(w.finish_fields())
}

fn fields(mut r: Reader<'_>) -> Result<(u32, &[u8])> {
    let mut fields = [None; 2];
    for _ in 0..r.count(65536, 5)? {
        let tag = r.byte()?;
        let len = r.u32()? as usize;
        let bytes = r.take(len)?;
        if (1..=2).contains(&tag) && fields[usize::from(tag - 1)].replace(bytes).is_some() {
            return Err(Error::Encoding);
        }
    }
    r.finish()?;
    let [Some(id), Some(payload)] = fields else {
        return Err(Error::Encoding);
    };
    let id = u32::from_le_bytes(id.try_into().map_err(|_| Error::Encoding)?);
    if id == 0 {
        return Err(Error::Encoding);
    }
    Ok((id, payload))
}

fn address(bytes: &[u8]) -> Result<&str> {
    if !(1..=MAX_ADDRESS).contains(&bytes.len()) {
        return Err(Error::Encoding);
    }
    std::str::from_utf8(bytes).map_err(|_| Error::Encoding)
}

impl Resolve {
    /// Builds the first request for an address carried in an engine open.
    pub fn first_view(bytes: &[u8]) -> Option<Vec<u8>> {
        Self {
            request_id: 1,
            address: address(bytes).ok()?.into(),
        }
        .signing_coordinates()
    }

    /// Requests the signing key and reserved plan with the resolution.
    pub fn signing_coordinates(&self) -> Option<Vec<u8>> {
        if self.request_id == 0 {
            return None;
        }
        Writer::message(RESOLVE).tagged(&[
            &self.request_id.to_le_bytes(),
            address(self.address.as_bytes()).ok()?.as_bytes(),
            &[1],
        ])
    }

    pub fn requests_coordinates(bytes: &[u8]) -> bool {
        let Ok((RESOLVE, r)) = Reader::message(bytes) else {
            return false;
        };
        r.optional_fields::<3>()
            .is_ok_and(|fields| fields[2] == Some(&[1]))
    }

    pub fn encode(&self) -> Option<Vec<u8>> {
        envelope(
            RESOLVE,
            None,
            self.request_id,
            address(self.address.as_bytes()).ok()?.as_bytes(),
        )
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (RESOLVE, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let (request_id, body) = fields(r).ok()?;
        Some(Self {
            request_id,
            address: address(body).ok()?.into(),
        })
    }
}

impl ResolvedMessage {
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut w = Writer::payload();
        self.result.write(&mut w).ok()?;
        envelope(RESOLVED, Some(self.seq), self.request_id, &w.finish())
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (RESOLVED, mut r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let seq = r.u64().ok()?;
        let (request_id, body) = fields(r).ok()?;
        let result = Resolved::read(Reader::payload(body)).ok()?;
        (seq != 0).then_some(Self {
            seq,
            request_id,
            result,
        })
    }
}

impl Resolved {
    fn write(&self, w: &mut Writer) -> Result<()> {
        match self {
            Self::Unknown(_) => Err(Error::Encoding),
            Self::NotFound => w.byte(0),
            Self::Unavailable { retry_after_ms } => {
                w.byte(1)?;
                w.u32(*retry_after_ms)
            }
            Self::Found {
                kind,
                space,
                entity,
                canonical,
            } => {
                w.byte(2)?;
                w.bytes(space)?;
                w.bytes(entity)?;
                match kind {
                    Kind::Space => w.byte(0)?,
                    Kind::Instance { lineage, plan } => {
                        w.byte(1)?;
                        w.bytes(&lineage.0)?;
                        w.bytes(&plan.0)?;
                    }
                    Kind::Export { export, what } => {
                        w.byte(2)?;
                        w.u32(*export)?;
                        w.byte(*what as u8)?;
                    }
                    Kind::Row => w.byte(3)?,
                    Kind::OwnedRow { instance } => {
                        w.byte(5)?;
                        w.bytes(instance)?;
                    }
                    Kind::Field { path } => {
                        if !(1..=MAX_ADDRESS / 2).contains(&path.len()) {
                            return Err(Error::Limit);
                        }
                        w.byte(4)?;
                        w.len(path.len())?;
                        for field in path {
                            w.u32(field.0)?;
                        }
                    }
                }
                w.bytes(address(canonical.as_bytes())?.as_bytes())
            }
        }
    }

    fn read(mut r: Reader<'_>) -> Result<Self> {
        let result = match r.byte()? {
            0 => Self::NotFound,
            1 => Self::Unavailable {
                retry_after_ms: r.u32()?,
            },
            2 => {
                let space = r.fixed()?;
                let entity = r.fixed()?;
                let kind = match r.byte()? {
                    0 => Kind::Space,
                    1 => Kind::Instance {
                        lineage: LineageId(r.fixed()?),
                        plan: PlanHash(r.fixed()?),
                    },
                    2 => Kind::Export {
                        export: r.u32()?,
                        what: match r.byte()? {
                            0 => ExportKind::View,
                            1 => ExportKind::Query,
                            2 => ExportKind::Verb,
                            3 => ExportKind::Output,
                            4 => ExportKind::Title,
                            number => return Ok(Self::Unknown(number)),
                        },
                    },
                    3 => Kind::Row,
                    5 => Kind::OwnedRow {
                        instance: r.fixed()?,
                    },
                    4 => {
                        let count = r.count(MAX_ADDRESS / 2, 4)?;
                        if count == 0 {
                            return Err(Error::Encoding);
                        }
                        Kind::Field {
                            path: (0..count)
                                .map(|_| r.u32().map(FieldId))
                                .collect::<Result<_>>()?,
                        }
                    }
                    number => return Ok(Self::Unknown(number)),
                };
                return Ok(Self::Found {
                    kind,
                    space,
                    entity,
                    canonical: address(r.rest())?.into(),
                });
            }
            number => return Ok(Self::Unknown(number)),
        };
        r.finish()?;
        Ok(result)
    }
}

/// Reads the released space and instance after the session ID and principal
/// in a First dictionary. The rest belongs to the view renderer.
pub fn first_target(metadata: &[u8]) -> Option<([u8; 32], [u8; 32])> {
    let mut r = Reader::payload(metadata);
    let size = r.u32().ok()? as usize;
    r.take(size).ok()?;
    r.text_bytes().ok()?;
    let mut id = || {
        if r.u32().ok()? != 32 {
            return None;
        }
        r.fixed().ok()
    };
    Some((id()?, id()?))
}

/// Visits only typed identifiers in a server-produced row table or delta.
/// Text, arbitrary bytes and scalar values are skipped without allocating.
pub fn released_rows(bytes: &[u8], delta: bool) -> Option<Vec<[u8; 32]>> {
    if bytes.is_empty() {
        return Some(vec![]);
    }
    let mut ids = Identifiers::default();
    let mut r = Reader::payload(bytes);
    for _ in 0..r.count(65536, 1).ok()? {
        match if delta { r.byte().ok()? } else { 0 } {
            0 | 2 => ids.row(&mut r).ok()?,
            1 => {
                r.take(36).ok()?;
            }
            3 => ids.views(&mut r).ok()?,
            tag @ (4..=6) => ids.0.extend(session_rows(tag, &mut r).ok()?),
            _ => return None,
        }
    }
    let rest = r.rest();
    if !delta && !rest.is_empty() {
        let mut tail = Reader::payload(rest);
        ids.views(&mut tail).ok()?;
        tail.finish().ok()?;
    }
    Some(ids.0)
}

/// Reads what an event left in its tab, and returns the rows that it names. The
/// `tag` of the edit is 4 for fields and 5 for lists and for the fields whose
/// values the tab does not get. With tag 6, an instance precedes such an edit, and
/// names of fields follow it.
pub fn session_rows(tag: u8, frame: &mut Reader<'_>) -> Result<Vec<[u8; 32]>> {
    if tag == 6 {
        let len = frame.u32()? as usize;
        let mut called = Reader::payload(frame.take(len)?);
        called.take(32)?;
        let tag = called.byte()?;
        if !matches!(tag, 4 | 5) {
            return Err(Error::Encoding);
        }
        let rows = session_rows(tag, &mut called)?;
        // The fields that called verbs wrote name no rows.
        let mut last = None;
        for _ in 0..called.count(65536, 8)? {
            ascending(&mut last, (called.u32()?, called.u32()?))?;
        }
        called.finish()?;
        return Ok(rows);
    }
    let len = frame.u32()? as usize;
    let mut r = Reader::payload(frame.take(len)?);
    let mut ids = Identifiers::default();
    crate::payload::identifier(&mut r)?;
    r.take(32)?;
    let lists = match tag {
        4 => false,
        5 => flag(&mut r)?,
        _ => return Err(Error::Encoding),
    };
    if lists {
        ids.lists(&mut r)?;
    }
    let fields = r.count(65536, if tag == 5 { 8 } else { 9 })?;
    if tag == 5 && !lists && fields == 0 {
        return Err(Error::Encoding);
    }
    let mut last = None;
    for _ in 0..fields {
        ascending(&mut last, (r.u32()?, r.u32()?))?;
        if tag == 4 {
            ids.tab_value(&mut r)?;
        }
    }
    r.finish()?;
    Ok(ids.0)
}

fn flag(r: &mut Reader<'_>) -> Result<bool> {
    match r.byte()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::Encoding),
    }
}

/// The scanner and the browser accept the same order for each session table.
fn ascending<K: Ord>(last: &mut Option<K>, key: K) -> Result<()> {
    if last.as_ref().is_some_and(|previous| previous >= &key) {
        return Err(Error::Encoding);
    }
    *last = Some(key);
    Ok(())
}

#[derive(Default)]
struct Identifiers(Vec<[u8; 32]>);

fn skip_blob(r: &mut Reader<'_>) -> Result<()> {
    let len = r.u32()? as usize;
    r.take(len)?;
    Ok(())
}

impl Identifiers {
    /// Reads the changes of the lists of a tab.
    fn lists(&mut self, r: &mut Reader<'_>) -> Result<()> {
        let mut relation = None;
        for _ in 0..r.count(65536, 13)? {
            ascending(&mut relation, r.u32()?)?;
            skip_blob(r)?;
            let withheld = flag(r)?;
            let steps = r.count(65536, 33)?;
            if withheld && steps != 0 {
                return Err(Error::Encoding);
            }
            for _ in 0..steps {
                let place = r.byte()?;
                self.0.push(r.fixed()?);
                match place {
                    0 => continue,
                    1 => {}
                    2 => _ = r.take(40)?,
                    3 => self.0.push(r.fixed()?),
                    _ => return Err(Error::Encoding),
                }
                let mut field = None;
                for _ in 0..r.count(65536, 5)? {
                    ascending(&mut field, r.u32()?)?;
                    if flag(r)? {
                        self.tab_value(r)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Reads a value of the tab with its labels and the rows that it names.
    fn tab_value(&mut self, r: &mut Reader<'_>) -> Result<()> {
        self.field(r)?;
        for _ in 0..r.count(65536, 4)? {
            skip_blob(r)?;
        }
        let mut last = None;
        for _ in 0..r.count(65536, 36)? {
            let id = r.fixed()?;
            ascending(&mut last, id)?;
            self.0.push(id);
            r.u32()?;
        }
        Ok(())
    }

    fn row(&mut self, r: &mut Reader<'_>) -> Result<()> {
        r.u32()?;
        self.0.push(r.fixed()?);
        r.take(12)?;
        for _ in 0..2 {
            if r.byte()? != 0 {
                r.take(8)?;
            }
        }
        for _ in 0..r.count(65536, 9)? {
            r.take(8)?;
            self.optional(r, 0)?;
        }
        Ok(())
    }

    /// Reads what a field of a view has: a value, or the reason that it has none.
    fn field(&mut self, r: &mut Reader<'_>) -> Result<()> {
        if r.byte()? == 2 {
            r.byte()?;
            return Ok(());
        }
        self.optional(r, 0)
    }

    fn optional(&mut self, r: &mut Reader<'_>, depth: usize) -> Result<()> {
        if r.byte()? != 0 {
            self.stored(r, depth)?;
        }
        Ok(())
    }

    fn stored(&mut self, r: &mut Reader<'_>, depth: usize) -> Result<()> {
        if depth >= 32 {
            return Err(Error::Limit);
        }
        match r.byte()? {
            0 => {}
            1 => {
                r.byte()?;
            }
            2 | 3 => {
                r.take(8)?;
            }
            4 => {
                r.text_bytes()?;
            }
            5 | 13 => skip_blob(r)?,
            14 => {
                r.take(72)?;
                skip_blob(r)?;
            }
            6 => self.0.push(r.fixed()?),
            7 => {
                r.u32()?;
            }
            8 => {
                r.take(12)?;
            }
            9 => {
                for _ in 0..r.count(65536, 5)? {
                    r.u32()?;
                    self.stored(r, depth + 1)?;
                }
            }
            10 => {
                for _ in 0..r.count(65536, 1)? {
                    self.optional(r, depth + 1)?;
                }
            }
            11 => {
                r.u32()?;
                self.optional(r, depth + 1)?;
            }
            12 => {
                let n = r.count(65536, 4)?;
                r.take(4 * n)?;
            }
            _ => return Err(Error::Encoding),
        }
        Ok(())
    }

    fn views(&mut self, r: &mut Reader<'_>) -> Result<()> {
        use crate::payload::{PLACED_UPDATE, SINGLE_LABEL, TEXT, WRAPPED_TEXT};
        let mut classes = 0;
        let mut label = |r: &mut Reader<'_>| -> Result<()> {
            let i = r.u32()?;
            if i > classes {
                return Err(Error::Encoding);
            }
            if i == classes {
                classes += 1;
                skip_blob(r)?;
            }
            Ok(())
        };
        for _ in 0..r.count(65536, 12)? {
            r.take(8)?;
            let mut placed = None;
            for _ in 0..r.count(65536, 1)? {
                let tag = r.byte()?;
                let previous = placed.take();
                if tag == 3 {
                    label(r)?;
                    continue;
                }
                if tag == 5 {
                    crate::payload::optional(r, crate::payload::reason)?;
                    continue;
                }
                let id = if tag == PLACED_UPDATE {
                    previous.ok_or(Error::Encoding)?
                } else {
                    r.fixed()?
                };
                match tag {
                    0 => continue,
                    1 => {
                        r.u32()?;
                        self.0.push(id);
                        placed = Some(id);
                        continue;
                    }
                    2 | 4 | PLACED_UPDATE => self.0.push(id),
                    _ => return Err(Error::Encoding),
                }
                if tag == 4 {
                    r.u32()?;
                }
                if r.byte()? != 0 {
                    label(r)?;
                }
                for _ in 0..r.count(65536, 5)? {
                    r.u32()?;
                    match r.byte()? {
                        0 => continue,
                        1 => self.field(r)?,
                        SINGLE_LABEL => {
                            self.field(r)?;
                            label(r)?;
                            continue;
                        }
                        TEXT | WRAPPED_TEXT => {
                            skip_blob(r)?;
                            label(r)?;
                            continue;
                        }
                        _ => return Err(Error::Encoding),
                    }
                    for _ in 0..r.count(65536, 4)? {
                        label(r)?;
                    }
                    for _ in 0..r.count(65536, 36)? {
                        self.0.push(r.fixed()?);
                        r.u32()?;
                    }
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// One tab result in a delta, with an event identifier and a plan hash.
    fn tab(tag: u8, payload: &[u8]) -> Option<Vec<[u8; 32]>> {
        let mut result = 1u32.to_le_bytes().to_vec();
        result.push(8);
        result.extend([3; 32]);
        result.extend(payload);
        let mut delta = 1u32.to_le_bytes().to_vec();
        delta.push(tag);
        delta.extend((result.len() as u32).to_le_bytes());
        delta.extend(result);
        released_rows(&delta, true)
    }

    #[test]
    fn only_the_placed_row_is_named_by_a_compact_text_update() {
        use crate::payload::{self, Edit, Field, decode_projection_as};
        use commonfabric_core_ir::plan::ViewId;
        use commonfabric_core_kernel::Label;
        use commonfabric_core_store::schema::Value as Stored;

        let encode = |form, text: &[u8]| {
            let mut out = Writer::payload();
            // A delta containing a single window, placement and update.
            out.u32(1).unwrap();
            out.byte(3).unwrap();
            for word in [1, 7, 0, 2] {
                out.u32(word).unwrap();
            }
            out.byte(1).unwrap();
            out.bytes(&[9; 32]).unwrap();
            out.u32(0).unwrap();
            out.byte(payload::PLACED_UPDATE).unwrap();
            out.byte(0).unwrap();
            out.u32(3).unwrap();
            out.u32(1).unwrap();
            out.byte(0).unwrap();
            out.u32(2).unwrap();
            out.byte(payload::SINGLE_LABEL).unwrap();
            out.bytes(&[0, 1, 1, 1]).unwrap();
            out.u32(0).unwrap();
            payload::evidence::encode(&mut out, &Label::default()).unwrap();
            out.u32(3).unwrap();
            out.byte(form).unwrap();
            payload::blob_out(&mut out, text).unwrap();
            out.u32(0).unwrap();
            out.finish()
        };
        let text = b"12345678901234567890123456789012";
        for form in [payload::TEXT, payload::WRAPPED_TEXT] {
            let bytes = encode(form, text);
            assert_eq!(released_rows(&bytes, true).unwrap(), [[9; 32]; 2]);
            let changes = decode_projection_as::<Field>(&bytes, true).unwrap();
            let Edit::Update { id, fields, .. } = &changes[&(ViewId(7), 0)][1] else {
                panic!("Expected an update")
            };
            assert_eq!(id.as_bytes(), &[9; 32]);
            assert!(fields[&1].is_none());
            assert_eq!(fields[&2].as_ref().unwrap().value, Some(Stored::Bool(true)));
            let value = fields[&3].as_ref().unwrap();
            assert_eq!(value.value, Some(Stored::Text(text.to_vec())));
            assert_eq!(value.wrapped, form == payload::WRAPPED_TEXT);
            assert_eq!(value.labels, [Label::default()]);
        }
        let unknown = encode(99, text);
        assert!(released_rows(&unknown, true).is_none());
        assert!(decode_projection_as::<Field>(&unknown, true).is_none());
        for text in [vec![0xff], vec![b'x'; crate::MAX_STRING_UNITS + 1]] {
            assert!(decode_projection_as::<Field>(&encode(payload::TEXT, &text), true).is_none());
        }
    }

    #[test]
    fn a_session_table_names_rows_only_when_its_keys_ascend() {
        let mut fields = 2u32.to_le_bytes().to_vec();
        let mut kept = vec![0];
        kept.extend(2u32.to_le_bytes());
        for field in [4u32, 5] {
            for table in [&mut fields, &mut kept] {
                table.extend(2u32.to_le_bytes());
                table.extend(field.to_le_bytes());
            }
            fields.extend([0, 1, 6]);
            fields.extend([7; 32]);
            fields.extend(0u32.to_le_bytes());
            fields.extend(2u32.to_le_bytes());
            for name in [8, 9] {
                fields.extend([name; 32]);
                fields.extend(1u32.to_le_bytes());
            }
        }
        assert_eq!(
            tab(4, &fields).unwrap(),
            [7, 8, 9, 7, 8, 9].map(|n| [n; 32])
        );
        assert_eq!(tab(5, &kept).unwrap(), Vec::<[u8; 32]>::new());
        for name in [8, 6] {
            let mut repeated = fields.clone();
            let second = repeated.len() - 36;
            repeated[second..second + 32].fill(name);
            assert!(tab(4, &repeated).is_none());
        }
        let second = 4 + (fields.len() - 4) / 2;
        fields[second + 4] = 4;
        assert!(tab(4, &fields).is_none());
        kept[17] = 3;
        assert!(tab(5, &kept).is_none());
        assert!(tab(5, &[0; 5]).is_none());
        assert!(tab(5, &[2; 5]).is_none());
    }

    #[test]
    fn a_list_step_names_its_row_and_the_rows_of_its_values_in_order() {
        let mut lists = vec![1];
        lists.extend(2u32.to_le_bytes());
        lists.extend(4u32.to_le_bytes());
        lists.extend(0u32.to_le_bytes());
        let withheld = lists.len();
        lists.push(0);
        lists.extend(4u32.to_le_bytes());
        let start = lists.len();
        lists.push(2);
        lists.extend([7; 32]);
        lists.extend([3; 40]);
        lists.extend(2u32.to_le_bytes());
        lists.extend(3u32.to_le_bytes());
        lists.push(0);
        let second_field = lists.len();
        lists.extend(4u32.to_le_bytes());
        lists.extend([1, 0, 1, 6]);
        lists.extend([9; 32]);
        lists.extend(1u32.to_le_bytes());
        lists.extend(1u32.to_le_bytes());
        lists.push(0);
        lists.extend(0u32.to_le_bytes());
        for step in [1, 3, 0] {
            lists.push(step);
            lists.extend([8; 32]);
            if step == 3 {
                lists.extend([7; 32]);
            }
            if step != 0 {
                lists.extend(0u32.to_le_bytes());
            }
        }
        let second_list = lists.len();
        lists.extend(5u32.to_le_bytes());
        lists.extend(0u32.to_le_bytes());
        lists.push(1);
        lists.extend(0u32.to_le_bytes());
        lists.extend(0u32.to_le_bytes());
        assert_eq!(tab(5, &lists).unwrap(), [7, 9, 8, 8, 7, 8].map(|n| [n; 32]));
        for (index, byte) in [
            (withheld, 1),
            (withheld, 2),
            (start, 4),
            (second_field, 3),
            (second_field + 4, 2),
            (second_list, 4),
        ] {
            let mut invalid = lists.clone();
            invalid[index] = byte;
            assert!(tab(5, &invalid).is_none(), "byte {index}");
        }
        for end in 0..lists.len() {
            assert!(tab(5, &lists[..end]).is_none(), "length {end}");
        }
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn decode(v: &Value) -> Option<(Value, String)> {
        let s = v["hex"].as_str().unwrap();
        let bytes = (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect::<Vec<_>>();
        if v["direction"] == "client" {
            let m = Resolve::decode(&bytes)?;
            return Some((
                json!({"kind":"resolve","address":m.address,"requestId":m.request_id}),
                hex(&m.encode()?),
            ));
        }
        let m = ResolvedMessage::decode(&bytes)?;
        let result = match &m.result {
            Resolved::NotFound => json!({"kind":"notFound"}),
            Resolved::Unknown(_) => return None,
            Resolved::Unavailable { retry_after_ms } => {
                json!({"kind":"unavailable","retryAfterMs":retry_after_ms})
            }
            Resolved::Found {
                space,
                entity,
                kind,
                canonical,
            } => {
                let target = match kind {
                    Kind::Space => json!({"kind":"space"}),
                    Kind::Instance { lineage, plan } => {
                        json!({"kind":"instance","lineage":hex(&lineage.0),"plan":hex(&plan.0)})
                    }
                    Kind::Export { export, what } => {
                        json!({"kind":"export","export":export,"what":format!("{what:?}").to_lowercase()})
                    }
                    Kind::Row | Kind::OwnedRow { .. } => json!({"kind":"row"}),
                    Kind::Field { path } => {
                        json!({"kind":"field","path":path.iter().map(|f|f.0).collect::<Vec<_>>()})
                    }
                };
                json!({"kind":"found","space":hex(space),"entity":hex(entity),"target":target,"canonical":canonical})
            }
        };
        Some((
            json!({"kind":"resolved","requestId":m.request_id,"seq":m.seq.to_string(),"result":result}),
            hex(&m.encode()?),
        ))
    }

    #[test]
    fn address_resolution_vectors() {
        let file: Value =
            serde_json::from_str(include_str!("../../abi/vectors/messages.json")).unwrap();
        let cases = &file["resolution"];
        for group in ["accepted", "skipped", "refused"] {
            let entries = cases[group].as_array().unwrap();
            assert!(!entries.is_empty());
            for v in entries {
                if group == "refused" {
                    assert!(decode(v).is_none(), "{v}");
                    continue;
                }
                let (value, canonical) = decode(v).unwrap();
                assert_eq!(value, v["value"]);
                assert_eq!(&canonical, v.get("canonical").unwrap_or(&v["hex"]));
            }
        }
    }
}
