//! Unsequenced, subscription-scoped presence messages. A room has the same
//! identity across subscriptions. Only a publication names its reading view.

use crate::{
    Error, MAX_FRAME_BYTES, Result,
    session::Routing,
    wire::{MAX_POLICY_BYTES, Reader, Writer},
};
use std::collections::BTreeSet;

pub const FEATURE: &str = "presence";
pub const PRESENT: u8 = 37;
pub const PRESENCE: u8 = 38;

/// Deployment bounds advertised together in welcome field 12.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresenceLimits {
    pub max_presence_bytes: u32,
    pub max_presence_rate_per_sec: u32,
    pub max_room_entries: u32,
    pub max_principal_room_entries: u32,
    pub presence_flush_interval_ms: u32,
}

impl PresenceLimits {
    /// One flush must fit even when every visible entry has been replaced.
    pub fn valid(self) -> bool {
        let entries = self.max_room_entries;
        // Reserve 128 bytes for framing, address and route. Each replaced
        // entry costs 44 bytes plus its value and an 8-byte removal.
        self.max_presence_bytes > 0
            && self.max_presence_bytes as usize <= MAX_FRAME_BYTES - 128 - MAX_POLICY_BYTES
            && self.max_presence_rate_per_sec > 0
            && self.presence_flush_interval_ms > 0
            && self.max_principal_room_entries > 0
            && (1..=65536).contains(&entries)
            && 128 + u64::from(entries) * (52 + u64::from(self.max_presence_bytes))
                <= MAX_FRAME_BYTES as u64
    }

    pub(crate) fn read(r: &mut Reader) -> Result<Self> {
        let limits = Self {
            max_presence_bytes: r.u32()?,
            max_presence_rate_per_sec: r.u32()?,
            max_room_entries: r.u32()?,
            max_principal_room_entries: r.u32()?,
            presence_flush_interval_ms: r.u32()?,
        };
        limits.valid().then_some(limits).ok_or(Error::Limit)
    }
    pub(crate) fn encode(self) -> Result<Vec<u8>> {
        let mut w = Writer::payload();
        for n in [
            self.max_presence_bytes,
            self.max_presence_rate_per_sec,
            self.max_room_entries,
            self.max_principal_room_entries,
            self.presence_flush_interval_ms,
        ] {
            w.u32(n)?;
        }
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Owner {
    Instance([u8; 32]),
    Row([u8; 32]),
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Channel {
    Field,
    Caret,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Room {
    pub space: [u8; 32],
    pub owner: Owner,
    pub field: u32,
    pub channel: Channel,
}

impl Room {
    fn encode(self) -> Result<Vec<u8>> {
        let mut w = Writer::payload();
        w.bytes(&self.space)?;
        w.byte(u8::from(matches!(self.owner, Owner::Row(_))))?;
        let (Owner::Instance(id) | Owner::Row(id)) = self.owner;
        w.bytes(&id)?;
        w.u32(self.field)?;
        w.byte(u8::from(self.channel == Channel::Caret))?;
        Ok(w.finish())
    }
    fn read(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::payload(bytes);
        let space = r.fixed()?;
        let owner = match r.byte()? {
            0 => Owner::Instance(r.fixed()?),
            1 => Owner::Row(r.fixed()?),
            _ => return Err(Error::Encoding),
        };
        let field = r.u32()?;
        let channel = match r.byte()? {
            0 => Channel::Field,
            1 => Channel::Caret,
            _ => return Err(Error::Encoding),
        };
        r.finish()?;
        Ok(Self {
            space,
            owner,
            field,
            channel,
        })
    }
}

/// A missing fourth field clears the entry. The label covers clears too.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Present {
    pub room: Room,
    pub sub_id: u32,
    pub label: Vec<u8>,
    pub value: Option<Vec<u8>>,
}

impl Present {
    pub fn encode(&self) -> Option<Vec<u8>> {
        if self.label.len() > MAX_POLICY_BYTES {
            return None;
        }
        let room = self.room.encode().ok()?;
        let sub = self.sub_id.to_le_bytes();
        let mut fields = vec![room.as_slice(), &sub, &self.label];
        if let Some(value) = &self.value {
            fields.push(value);
        }
        Writer::message(PRESENT).tagged(&fields)
    }
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        Routing::decode(bytes)?;
        let (PRESENT, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let [room, sub, label, value] = r.optional_fields().ok()?;
        Some(Self {
            room: Room::read(room?).ok()?,
            sub_id: u32::from_le_bytes(sub?.try_into().ok()?),
            label: label.filter(|b| b.len() <= MAX_POLICY_BYTES)?.to_vec(),
            value: value.map(<[u8]>::to_vec),
        })
    }
}

/// The principal is the digest of the authenticated acting DID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub number: u64,
    pub principal: [u8; 32],
    pub value: Vec<u8>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Update {
    Delta {
        changed: Vec<Entry>,
        removed: Vec<u64>,
    },
    Refused,
    NotRelayed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Presence {
    pub room: Room,
    pub update: Update,
}

impl Presence {
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut w = Writer::payload();
        match &self.update {
            Update::Refused => w.byte(1).ok()?,
            Update::NotRelayed => w.byte(2).ok()?,
            Update::Delta { changed, removed } => {
                if changed.len() > 65536 || removed.len() > 65536 {
                    return None;
                }
                let mut seen = BTreeSet::new();
                w.byte(0).ok()?;
                w.len(changed.len()).ok()?;
                for e in changed {
                    check_number(&mut seen, e.number)?;
                    w.u64(e.number).ok()?;
                    w.bytes(&e.principal).ok()?;
                    w.len(e.value.len()).ok()?;
                    w.bytes(&e.value).ok()?;
                }
                w.len(removed.len()).ok()?;
                for &n in removed {
                    check_number(&mut seen, n)?;
                    w.u64(n).ok()?;
                }
            }
        }
        Writer::message(PRESENCE).tagged(&[&self.room.encode().ok()?, &w.finish()])
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        Routing::decode(bytes)?;
        let (PRESENCE, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let [room, body] = r.fields().ok()?;
        let mut r = Reader::payload(body);
        let update = match r.byte().ok()? {
            1 => Update::Refused,
            2 => Update::NotRelayed,
            0 => {
                let mut seen = BTreeSet::new();
                let mut changed = vec![];
                for _ in 0..r.count(65536, 44).ok()? {
                    let number = check_number(&mut seen, r.u64().ok()?)?;
                    let principal = r.fixed().ok()?;
                    let len = r.u32().ok()? as usize;
                    changed.push(Entry {
                        number,
                        principal,
                        value: r.take(len).ok()?.to_vec(),
                    });
                }
                let mut removed = vec![];
                for _ in 0..r.count(65536, 8).ok()? {
                    removed.push(check_number(&mut seen, r.u64().ok()?)?);
                }
                Update::Delta { changed, removed }
            }
            _ => return None,
        };
        r.finish().ok()?;
        Some(Self {
            room: Room::read(room).ok()?,
            update,
        })
    }
}

fn check_number(seen: &mut BTreeSet<u64>, number: u64) -> Option<u64> {
    (number != 0 && seen.insert(number)).then_some(number)
}
