//! The event reply payload shared by frames, installations and retry records.

pub use commonfabric_core_store::schema::{Value, outcome::*};

use commonfabric_core_store::schema::Role;

use super::{
    blob, blob_out, boolean, count, entries, identifier, optional, positions, server, stored,
};
use crate::{
    Error, Result,
    wire::{self, Reader, Writer},
};

/// Writes each name once. Without a name there is no content. Otherwise the
/// names follow a flag that says whether the event lost a value of another
/// field too, which has no name here or one past the limits.
fn write_not_kept(lost: &[NotKept]) -> Result<Vec<u8>> {
    let mut names = Vec::<&str>::new();
    let mut others = false;
    for value in lost {
        match value {
            NotKept::Named(name) if names.contains(&name.as_str()) => {}
            NotKept::Named(name)
                if (1..=MAX_LOST_NAME_BYTES).contains(&name.len())
                    && names.len() < MAX_LOST_NAMES =>
            {
                names.push(name)
            }
            _ => others = true,
        }
    }
    let mut w = Writer::payload();
    if !names.is_empty() {
        w.byte(u8::from(others))?;
        count(&mut w, names.len())?;
        for name in names {
            blob_out(&mut w, name.as_bytes())?;
        }
    }
    Ok(w.finish())
}

fn read_not_kept(data: &[u8]) -> Option<Vec<NotKept>> {
    if data.is_empty() {
        return Some(vec![NotKept::Unnamed]);
    }
    let mut r = Reader::payload(data);
    let others = boolean(&mut r).ok()?;
    let mut lost = vec![];
    for _ in 0..r.count(MAX_LOST_NAMES, 5).ok()? {
        let name = std::str::from_utf8(blob(&mut r).ok()?).ok()?;
        if !(1..=MAX_LOST_NAME_BYTES).contains(&name.len()) {
            return None;
        }
        lost.push(NotKept::Named(name.into()));
    }
    r.finish().ok()?;
    if lost.is_empty() {
        return None;
    }
    lost.extend(others.then_some(NotKept::Unnamed));
    Some(lost)
}

/// Only a settled event owns a durable receipt. Busy and rejected responses
/// leave the retry key available.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Response {
    Settled(ReceivedOutcome),
    Busy {
        retry_after_ms: u32,
    },
    Rejected {
        reason: ReceivedReason,
    },
    /// The number of a kind that this build does not know. It is only read.
    Unknown(u8),
}

/// The highest number of a kind that [`Response`] has.
const LAST_KIND: u8 = 6;

impl Response {
    /// Encodes one bounded reply. The enclosing frame carries the retry key.
    pub fn encode(&self) -> Option<Vec<u8>> {
        self.encode_opened(None)
    }

    pub(crate) fn encode_opened(&self, opened: Option<&str>) -> Option<Vec<u8>> {
        let mut w = Writer::payload();
        self.write(&mut w, opened).ok()?;
        Some(w.finish())
    }

    /// Decodes a frame reply with its retry key or an installation without one.
    pub fn decode(event: Option<Vec<u8>>, bytes: &[u8]) -> Option<Self> {
        // Only the build that defines a kind can tell what follows it.
        let kind = *bytes.first()?;
        if kind > LAST_KIND {
            return Some(Self::Unknown(kind));
        }
        let mut r = Reader::payload(bytes);
        let mut skipped_detail = false;
        let mut response = Self::read(event, &mut r, &mut skipped_detail).ok()?;
        let had_unknown_detail = skipped_detail;
        for _ in 0..r.count(65536, 5).ok()? {
            let tag = r.byte().ok()?;
            let data = blob(&mut r).ok()?;
            if matches!(tag, 1 | 2 | 5) {
                let Self::Settled(receipt) = &mut response else {
                    return None;
                };
                // A skipped detail still owns the observation slot.
                if tag == 5 && had_unknown_detail {
                    return None;
                }
                if tag == 2 && std::mem::take(&mut skipped_detail) {
                    decode_label(data)?;
                    continue;
                }
                if receipt.observation.is_some() || observation_tag(receipt) != Some(tag) {
                    return None;
                }
                receipt.observation = Some(Box::new(decode_label(data)?));
            } else if tag == 4 {
                let Self::Settled(Outcome {
                    disposition: Disposition::Committed { .. },
                    not_kept,
                    ..
                }) = &mut response
                else {
                    return None;
                };
                if !not_kept.is_empty() {
                    return None;
                }
                *not_kept = read_not_kept(data)?;
            }
        }
        r.finish().ok()?;
        Some(response)
    }

    fn write(&self, w: &mut Writer, opened: Option<&str>) -> Result<()> {
        match self {
            Self::Settled(receipt) => {
                w.byte(match receipt.disposition {
                    Disposition::Committed { .. } => 0,
                    Disposition::Refused { .. } => 1,
                    Disposition::Fault => 2,
                    Disposition::PlanChanged => 4,
                    Disposition::Undisclosed => 5,
                })?;
                w.u64(receipt.generation)?;
                w.byte(u8::from(receipt.request.is_some()))?;
                if let Some(request) = receipt.request {
                    w.u32(request)?;
                }
                match &receipt.disposition {
                    Disposition::Committed {
                        positions,
                        result,
                        minted,
                    } => {
                        server::positions(w, positions.space, positions.user)?;
                        w.byte(u8::from(matches!(result, Shown::Value(_))))?;
                        if let Shown::Value(value) = result {
                            server::values(w, value, 0)?;
                        }
                        count(w, minted.len())?;
                        for row in minted {
                            w.bytes(&row.site)?;
                            w.u64(row.ordinal)?;
                            w.bytes(&row.id)?;
                        }
                    }
                    Disposition::Refused { reason } => write_reason(w, reason)?,
                    _ => {}
                }
            }
            Self::Busy { retry_after_ms } => {
                w.byte(3)?;
                w.u32(*retry_after_ms)?;
            }
            Self::Unknown(_) => return Err(Error::Encoding),
            Self::Rejected { reason } => {
                w.byte(LAST_KIND)?;
                write_reason(w, reason)?;
            }
        }
        let observed = matches!(self,Self::Settled(receipt) if receipt.observation.is_some());
        // A receipt can lose its result to the delivery check, and the notice
        // belongs to a commit that the caller sees.
        let not_kept: &[_] = match self {
            Self::Settled(Outcome {
                disposition: Disposition::Committed { .. },
                not_kept,
                ..
            }) => not_kept,
            _ => &[],
        };
        let lost = !not_kept.is_empty();
        w.u32(u32::from(observed) + u32::from(opened.is_some()) + u32::from(lost))?;
        if lost {
            w.byte(4)?;
            blob_out(w, &write_not_kept(not_kept)?)?;
        }
        if let Some(address) = opened {
            w.byte(3)?;
            blob_out(w, address.as_bytes())?;
        }
        if let Self::Settled(receipt) = self
            && let Some(label) = &receipt.observation
        {
            w.byte(observation_tag(receipt).ok_or(Error::Encoding)?)?;
            blob_out(w, &encode_label(label)?)
        } else {
            Ok(())
        }
    }

    fn read(event: Option<Vec<u8>>, r: &mut Reader, skipped_detail: &mut bool) -> Result<Self> {
        let tag = r.byte()?;
        match tag {
            3 => {
                return Ok(Self::Busy {
                    retry_after_ms: r.u32()?,
                });
            }
            LAST_KIND => {
                return Ok(Self::Rejected {
                    reason: read_reason(r)?.0,
                });
            }
            _ => {}
        }
        let generation = r.u64()?;
        let request = optional(r, |r| r.u32())?;
        let disposition = match tag {
            0 => {
                let (space, user) = positions(r)?;
                let result = if boolean(r)? {
                    Shown::Value(stored(r, 0)?)
                } else {
                    Shown::Withheld
                };
                let minted = entries(r, 72, |r| {
                    Ok(Minted {
                        site: r.fixed()?,
                        ordinal: r.u64()?,
                        place: None,
                        id: r.fixed()?,
                    })
                })?;
                Disposition::Committed {
                    positions: Positions { space, user },
                    result,
                    minted,
                }
            }
            1 => {
                let (reason, present) = read_reason(r)?;
                *skipped_detail = present && reason.detail().is_none();
                Disposition::Refused { reason }
            }
            2 => Disposition::Fault,
            4 => Disposition::PlanChanged,
            5 => Disposition::Undisclosed,
            _ => return Err(Error::Encoding),
        };
        Ok(Self::Settled(Outcome {
            not_kept: vec![],
            observation: None,
            event,
            request,
            generation,
            disposition,
        }))
    }
}

/// Writes the reason carried by a reply or a browser render command.
pub fn write_reason(w: &mut Writer, reason: &ReceivedReason) -> Result<()> {
    w.byte(reason.class().code())?;
    let mut d = Writer::payload();
    match reason.class() {
        ReasonClass::Role(role) => d.byte(role as u8)?,
        ReasonClass::Session(case) => d.byte(case as u8)?,
        ReasonClass::Unsupported(act) => d.byte(act as u8)?,
        _ => {}
    }
    if let Some(detail) = reason.detail() {
        match detail {
            Detail::Position(id) | Detail::Field(id) => d.u32(*id)?,
            Detail::Window(ms) => d.u64(*ms)?,
            Detail::Dependency(event) => server::identifier(&mut d, event)?,
            Detail::Handler(text) => d.text(text)?,
            Detail::Policy(site) => {
                d.u32(site.function)?;
                d.u32(site.instruction)?;
                d.u32(site.source)?;
                d.u32(site.destination)?;
            }
            Detail::Row(id) => d.bytes(id)?,
            Detail::Limit { limit, value } => {
                d.byte(*limit as u8)?;
                d.u64(*value)?;
            }
        }
    }
    blob_out(w, &d.finish())
}

fn read_reason(r: &mut Reader) -> Result<(ReceivedReason, bool)> {
    use ReasonClass::*;
    let code = r.byte()?;
    let bytes = blob(r)?;
    if let Some(class) = stated(code, bytes) {
        return Ok((ReceivedReason::plain(class), false));
    }
    let Some(class) = [
        Invalid,
        NotFound,
        Expired,
        Dependency,
        Handler,
        Label,
        Guard,
        Evidence,
        Budget,
        Unavailable,
        StaleRender,
    ]
    .get(code as usize)
    .copied() else {
        // A future class has no interpretable detail in this client.
        return Ok((ReceivedReason::plain(Unknown(code)), !bytes.is_empty()));
    };
    if bytes.is_empty() {
        return Ok((ReceivedReason::plain(class), false));
    }
    let mut d = Reader::payload(bytes);
    let detail = match class {
        Invalid => Detail::Position(d.u32()?),
        Expired => Detail::Window(d.u64()?),
        Dependency => Detail::Dependency(identifier(&mut d)?.to_vec()),
        Handler => Detail::Handler(wire::text(d.text_bytes()?)),
        Label => Detail::Policy(LabelDetail {
            function: d.u32()?,
            instruction: d.u32()?,
            source: d.u32()?,
            destination: d.u32()?,
        }),
        Guard => Detail::Row(d.fixed()?),
        Evidence => Detail::Field(d.u32()?),
        Budget => {
            let code = d.byte()?;
            let value = d.u64()?;
            d.finish()?;
            // A later limit has no name in this client.
            return Ok((
                match Limit::ALL.get(code as usize) {
                    Some(&limit) => ReceivedReason::detailed(Detail::Limit { limit, value }),
                    None => ReceivedReason::plain(Budget),
                },
                true,
            ));
        }
        NotFound | Unavailable | StaleRender | Role(_) | Session(_) | Unsupported(_)
        | Unknown(_) => {
            return Err(Error::Encoding);
        }
    };
    d.finish()?;
    Ok((ReceivedReason::detailed(detail), true))
}

/// Reads a class that states a case beside its name. A class with a case that
/// this client does not know stays the class that it is. A later role is an
/// unknown class without a detail.
fn stated(code: u8, bytes: &[u8]) -> Option<ReasonClass> {
    let &[case] = bytes else {
        return None;
    };
    let case = usize::from(case);
    match code {
        11 => {
            let role = Role::ALL.get(case).copied();
            Some(role.map_or(ReasonClass::Unknown(code), ReasonClass::Role))
        }
        12 => {
            let reason = SessionReason::ALL.get(case).copied();
            Some(ReasonClass::Session(reason.unwrap_or(SessionReason::Other)))
        }
        13 => {
            let act = Unsupported::ALL.get(case).copied();
            Some(ReasonClass::Unsupported(act.unwrap_or(Unsupported::Other)))
        }
        _ => None,
    }
}

fn observation_tag(receipt: &ReceivedOutcome) -> Option<u8> {
    match &receipt.disposition {
        Disposition::Committed {
            result: Shown::Value(_),
            ..
        } => Some(1),
        Disposition::Refused { reason } if reason.detail().is_some() => Some(2),
        Disposition::Refused { reason } => match reason.class() {
            ReasonClass::Invalid
            | ReasonClass::NotFound
            | ReasonClass::Expired
            | ReasonClass::Dependency
            | ReasonClass::Handler
            | ReasonClass::Label
            | ReasonClass::Guard
            | ReasonClass::Evidence
            | ReasonClass::Budget
            | ReasonClass::Unavailable
            | ReasonClass::StaleRender
            | ReasonClass::Role(_)
            | ReasonClass::Session(_)
            | ReasonClass::Unsupported(_)
            // A class added later that states a case has the tag 2 (CONN-6, CALL-28).
            | ReasonClass::Unknown(_) => Some(5),
        },
        Disposition::Undisclosed => None,
        // A reader that only understands result and detail labels skips
        // this extension and applies its fallback to the class.
        _ => Some(5),
    }
}

/// Each observation carries its own CLIENT-20 entry so a lookup can be
/// decoded without a preceding subscription or another session's dictionary.
pub fn encode_label(entry: &ObservationLabel) -> Result<Vec<u8>> {
    if entry.id == 0 {
        return Err(Error::Encoding);
    }
    let mut w = Writer::payload();
    w.u32(entry.id)?;
    super::evidence::encode(&mut w, &entry.label)?;
    Ok(w.finish())
}

pub fn decode_label(bytes: &[u8]) -> Option<ObservationLabel> {
    let mut r = Reader::payload(bytes);
    let id = r.u32().ok()?;
    let label = super::evidence::decode(&mut r).ok()?;
    r.finish().ok()?;
    (id != 0).then_some(ObservationLabel { id, label })
}
