//! The event reply payload shared by frames, installations and retry records.

pub use commonfabric_core_store::schema::{Value, outcome::*};

use super::{
    blob, blob_out, boolean, count, entries, identifier, optional, positions, server, stored,
};
use crate::{
    Error, Result,
    wire::{self, Reader, Writer},
};

/// Only a settled event owns a durable receipt. Busy and rejected responses
/// leave the retry key available.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Response {
    Settled(Outcome),
    Busy { retry_after_ms: u32 },
    Rejected { reason: Reason },
}

impl Response {
    /// Encodes one bounded reply. The enclosing frame carries the retry key.
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut w = Writer::payload();
        self.write(&mut w).ok()?;
        Some(w.finish())
    }

    /// Decodes a frame reply with its retry key or an installation without one.
    pub fn decode(event: Option<Vec<u8>>, bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::payload(bytes);
        let response = Self::read(event, &mut r).ok()?;
        r.finish_message().ok()?;
        Some(response)
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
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
            Self::Rejected { reason } => {
                w.byte(6)?;
                write_reason(w, reason)?;
            }
        }
        w.u32(0)
    }

    fn read(event: Option<Vec<u8>>, r: &mut Reader) -> Result<Self> {
        let tag = r.byte()?;
        match tag {
            3 => {
                return Ok(Self::Busy {
                    retry_after_ms: r.u32()?,
                });
            }
            6 => {
                return Ok(Self::Rejected {
                    reason: read_reason(r)?,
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
                        id: r.fixed()?,
                    })
                })?;
                Disposition::Committed {
                    positions: Positions { space, user },
                    result,
                    minted,
                }
            }
            1 => Disposition::Refused {
                reason: read_reason(r)?,
            },
            2 => Disposition::Fault,
            4 => Disposition::PlanChanged,
            5 => Disposition::Undisclosed,
            _ => return Err(Error::Encoding),
        };
        Ok(Self::Settled(Outcome {
            event,
            request,
            generation,
            disposition,
        }))
    }
}

fn write_reason(w: &mut Writer, reason: &Reason) -> Result<()> {
    w.byte(reason.class() as u8)?;
    let mut d = Writer::payload();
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

fn read_reason(r: &mut Reader) -> Result<Reason> {
    use ReasonClass::*;
    let code = r.byte()?;
    let bytes = blob(r)?;
    let Some(class) = [
        Invalid,
        NotFound,
        Expired,
        Dependency,
        Handler,
        Policy,
        Guard,
        Evidence,
        Budget,
        Unavailable,
    ]
    .get(code as usize)
    .copied() else {
        // A future class has no interpretable detail in this client.
        return Ok(Reason::new(Unavailable));
    };
    if bytes.is_empty() {
        return Ok(Reason::new(class));
    }
    let mut d = Reader::payload(bytes);
    let detail = match class {
        Invalid => Detail::Position(d.u32()?),
        Expired => Detail::Window(d.u64()?),
        Dependency => Detail::Dependency(identifier(&mut d)?.to_vec()),
        Handler => Detail::Handler(wire::text(d.text_bytes()?)),
        Policy => Detail::Policy(PolicyDetail {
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
            return Ok(match Limit::ALL.get(code as usize) {
                Some(&limit) => Reason::detailed(Detail::Limit { limit, value }),
                None => Reason::new(Budget),
            });
        }
        NotFound | Unavailable => return Err(Error::Encoding),
    };
    d.finish()?;
    Ok(Reason::detailed(detail))
}
