//! Connection metadata lives in the trailing field list. Keeping it outside
//! the payload types lets the same event be retried on a different session.

use super::FURTHER;
use crate::{
    Error, MAX_FRAME_BYTES, Result, source::SourceMessage, space::Positions, wire::Reader,
};

const SESSION: u8 = 13;
const READS_FOR: u8 = 11;
const MAX_SESSIONS: u8 = 8;
const HOPS: u8 = 18;

/// CONN-24 metadata on a single envelope. Zero denotes the first session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Routing<'a> {
    pub session: u32,
    /// Separate read grant on an open, outside the acting chain.
    pub reads_for: Option<&'a [u8]>,
    /// Positive connection limit advertised by a welcome.
    pub max_sessions: Option<u32>,
    /// On an open, how many firings of rules lead from an act of a person to
    /// the request that the session works on (VIEW-70). Zero for a session that
    /// works on none.
    pub hops: u32,
}

impl<'a> Routing<'a> {
    /// Reads the route before dispatch. The payload decoder still checks
    /// the message itself. Unknown kinds have no interpretable field list.
    pub fn decode(bytes: &'a [u8]) -> Option<Self> {
        inspect(bytes).ok().map(|(_, _, route)| route)
    }

    /// Appends to a canonical, unaddressed message after all other extensions.
    pub fn attach(self, mut bytes: Vec<u8>) -> Option<Vec<u8>> {
        let (offset, count, route) = inspect(&bytes).ok()?;
        if route != Routing::default() {
            return None;
        }
        let kind = bytes[5];
        let mut fields = count;
        let mut append = |tag, value: &[u8]| {
            fields += 1;
            if fields > 65536 || value.len() + 5 > MAX_FRAME_BYTES - bytes.len() {
                return None;
            }
            bytes.push(tag);
            bytes.extend((value.len() as u32).to_le_bytes());
            bytes.extend(value);
            Some(())
        };
        if let Some(grant) = self.reads_for {
            if kind != 14 || grant.is_empty() {
                return None;
            }
            append(READS_FOR, grant)?;
        }
        if self.hops != 0 {
            if kind != 14 {
                return None;
            }
            append(HOPS, &self.hops.to_le_bytes())?;
        }
        if let Some(limit) = self.max_sessions {
            if kind != 15 || limit == 0 {
                return None;
            }
            append(MAX_SESSIONS, &limit.to_le_bytes())?;
        }
        if self.session != 0 {
            if kind == FURTHER {
                return None;
            }
            append(SESSION, &self.session.to_le_bytes())?;
        }
        let len = (bytes.len() - 10) as u32;
        bytes[6..10].copy_from_slice(&len.to_le_bytes());
        bytes[offset..offset + 4].copy_from_slice(&fields.to_le_bytes());
        Some(bytes)
    }
}

/// Replaces every position in a `first` or a `frame` by [`Positions::TOLD`]
/// (CLIENT-15). The fields and the length of the message stay the same. Other
/// messages carry no position.
pub fn hide_positions(bytes: &mut [u8]) -> Result<()> {
    const LIVE_CHANGES: u8 = 8;

    let (kind, mut r) = Reader::message(bytes)?;
    if !matches!(kind, 4 | 5) {
        return Ok(());
    }
    let mut starts = Vec::new();
    let mut found = |r: &Reader| starts.push(bytes.len() - r.remaining().len());
    skip_payload(kind, &mut r, &mut found)?;
    if kind == 5 {
        for _ in 0..r.count(65536, 5)? {
            if r.byte()? != LIVE_CHANGES {
                blob(&mut r)?;
                continue;
            }
            r.u32()?;
            for _ in 0..r.count(65536, 26)? {
                r.take(13)?;
                found(&r);
                positions(&mut r)?;
                blob(&mut r)?;
            }
        }
    }
    for start in starts {
        let told = Positions::TOLD.to_le_bytes();
        bytes[start..start + 8].copy_from_slice(&told);
        if bytes[start + 8] == 1 {
            bytes[start + 9..start + 17].copy_from_slice(&told);
        }
    }
    Ok(())
}

fn inspect(bytes: &[u8]) -> Result<(usize, u32, Routing<'_>)> {
    let (kind, mut r) = Reader::message(bytes)?;
    skip_payload(kind, &mut r, &mut |_| {})?;
    let offset = bytes.len() - r.remaining().len();
    let count = r.count(65536, 5)?;
    let mut route = Routing::default();
    for _ in 0..count {
        let tag = r.byte()?;
        let n = r.u32()?;
        let value = r.take(n as usize)?;
        let number = || match value.try_into().map(u32::from_le_bytes) {
            Ok(v) if v != 0 => Ok(v),
            _ => Err(Error::Encoding),
        };
        match (kind, tag) {
            (FURTHER, SESSION) => return Err(Error::Encoding),
            (_, SESSION) if route.session == 0 => route.session = number()?,
            (14, READS_FOR) if route.reads_for.is_none() && n > 0 => route.reads_for = Some(value),
            (15, MAX_SESSIONS) if route.max_sessions.is_none() => {
                route.max_sessions = Some(number()?)
            }
            (14, HOPS) if route.hops == 0 => route.hops = number()?,
            (_, SESSION) | (14, READS_FOR | HOPS) | (15, MAX_SESSIONS) => {
                return Err(Error::Encoding);
            }
            _ => {}
        }
    }
    r.finish()?;
    Ok((offset, count as u32, route))
}

fn blob(r: &mut Reader) -> Result<()> {
    let n = r.u32()?;
    r.take(n as usize)?;
    Ok(())
}

fn optional(r: &mut Reader, read: fn(&mut Reader) -> Result<()>) -> Result<()> {
    match r.byte()? {
        0 => Ok(()),
        1 => read(r),
        _ => Err(Error::Encoding),
    }
}

fn positions(r: &mut Reader) -> Result<()> {
    r.u64()?;
    optional(r, |r| r.u64().map(drop))
}

// Walk the positional prefixes without allocating row data. Looking for a
// tag from the end would mistake arbitrary bytes inside a blob for a route.
// `found` gets the reader before each set of positions that the server sends.
fn skip_payload(kind: u8, r: &mut Reader, found: &mut impl FnMut(&Reader)) -> Result<()> {
    match kind {
        0 => {
            r.take(8)?;
            blob(r)?; // Space
            blob(r)?; // Instance
            r.u32()?;
            blob(r)?; // Parameters
            blob(r)?; // Window cursor
            r.u32()?;
            let hashes = r.count(65536, 32)?;
            r.take(hashes * 32)?;
            optional(r, positions)?;
            r.byte()?;
        }
        1 => {
            r.take(8)?;
            blob(r)?;
            r.u32()?;
        }
        2 => {
            r.u32()?;
        }
        3 => {
            for _ in 0..3 {
                blob(r)?;
            }
            r.take(12)?; // Handler and creation time
            optional(r, blob)?;
            blob(r)?;
            blob(r)?;
            for _ in 0..r.count(65536, 4)? {
                blob(r)?;
            }
            optional(r, blob)?;
        }
        4 => {
            r.take(16)?;
            found(r);
            positions(r)?;
            for _ in 0..5 {
                blob(r)?;
            }
            optional(r, blob)?;
        }
        5 => {
            r.u64()?;
            for _ in 0..3 {
                blob(r)?;
            }
            for _ in 0..r.count(65536, 21)? {
                r.take(8)?;
                found(r);
                positions(r)?;
                blob(r)?;
            }
            for _ in 0..r.count(65536, 8)? {
                blob(r)?;
                blob(r)?;
            }
        }
        6 => {
            r.take(16)?;
            match r.byte()? {
                1 => {
                    r.u32()?;
                }
                // A bound and its value.
                4 => {
                    r.take(9)?;
                }
                _ => {}
            }
        }
        7 => {
            r.take(12)?;
            blob(r)?;
            r.text_bytes()?;
        }
        8..=11 => {
            SourceMessage::read(kind, r)?;
        }
        12 => {
            blob(r)?;
            blob(r)?;
            optional(r, blob)?;
        }
        crate::collaborative::ROOM => {
            r.take(12)?;
            match r.byte()? {
                0 | 2 | 3 => {}
                1 => {
                    r.take(16)?;
                    r.text_bytes()?;
                }
                4 => {
                    r.u64()?;
                    optional(r, blob)?;
                }
                _ => return Err(Error::Encoding),
            }
        }
        crate::collaborative::TEXT => {
            r.take(20)?;
            match r.byte()? {
                0 => {
                    r.u64()?;
                    r.text_bytes()?;
                }
                1 => {
                    r.u64()?;
                    optional(r, blob)?;
                    for _ in 0..r.count(65536, 12)? {
                        r.take(8)?;
                        r.text_bytes()?;
                    }
                }
                2 => {}
                3 => {
                    r.byte()?;
                }
                _ => return Err(Error::Encoding),
            }
        }
        crate::collaborative::PRESENCE => {
            r.take(21)?;
            for _ in 0..r.count(65536, 60)? {
                r.take(56)?;
                r.text_bytes()?;
            }
        }
        crate::collaborative::PLACED => {
            r.u64()?;
            blob(r)?;
        }
        43 => {
            r.take(12)?;
            blob(r)?;
            match r.byte()? {
                1 => {
                    r.take(16)?;
                }
                2 => {}
                3 => {
                    r.u64()?;
                }
                _ => return Err(Error::Encoding),
            }
        }
        21 | 23 | 25 | 27 | 29 => {
            r.u64()?;
        }
        crate::presence::PRESENT
        | crate::presence::PRESENCE
        | 13..=20
        | 22
        | 24
        | 26
        | 28
        | FURTHER
        | super::RELEASE => {}
        _ => return Err(Error::Encoding),
    }
    Ok(())
}
