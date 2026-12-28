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
                            _ => return Err(Error::Encoding),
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
                    _ => return Err(Error::Encoding),
                };
                return Ok(Self::Found {
                    kind,
                    space,
                    entity,
                    canonical: address(r.rest())?.into(),
                });
            }
            _ => return Err(Error::Encoding),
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
            tag @ (4 | 5) => ids.0.extend(session_rows(tag, &mut r).ok()?),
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
/// values the tab does not get.
pub fn session_rows(tag: u8, frame: &mut Reader<'_>) -> Result<Vec<[u8; 32]>> {
    let len = frame.u32()? as usize;
    let mut r = Reader::payload(frame.take(len)?);
    let mut ids = Identifiers::default();
    crate::payload::identifier(&mut r)?;
    r.take(32)?;
    if tag == 5 {
        if r.byte()? != 0 {
            ids.lists(&mut r)?;
        }
        for _ in 0..r.count(65536, 8)? {
            r.take(8)?;
        }
    } else {
        for _ in 0..r.count(65536, 9)? {
            r.take(8)?;
            ids.tab_value(&mut r)?;
        }
    }
    r.finish()?;
    Ok(ids.0)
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
        for _ in 0..r.count(65536, 13)? {
            r.take(4)?;
            skip_blob(r)?;
            r.byte()?;
            for _ in 0..r.count(65536, 33)? {
                let place = r.byte()?;
                self.0.push(r.fixed()?);
                match place {
                    0 => continue,
                    1 => {}
                    2 => _ = r.take(40)?,
                    3 => self.0.push(r.fixed()?),
                    _ => return Err(Error::Encoding),
                }
                for _ in 0..r.count(65536, 5)? {
                    r.take(4)?;
                    match r.byte()? {
                        0 => {}
                        1 => self.tab_value(r)?,
                        _ => return Err(Error::Encoding),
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
        for _ in 0..r.count(65536, 36)? {
            self.0.push(r.fixed()?);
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
            for _ in 0..r.count(65536, 1)? {
                let tag = r.byte()?;
                if tag == 3 {
                    label(r)?;
                    continue;
                }
                let id = r.fixed()?;
                match tag {
                    0 => continue,
                    1 => {
                        r.u32()?;
                        self.0.push(id);
                        continue;
                    }
                    2 | 4 => self.0.push(id),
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
                    if r.byte()? == 0 {
                        continue;
                    }
                    self.field(r)?;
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
