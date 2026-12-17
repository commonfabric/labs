//! Looks up a retry key without submitting an invocation (CALL-18).

pub use crate::wire::{OUTCOME, SETTLED};
use crate::{
    outcome::{Outcome, Response},
    wire::{Reader, Writer},
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutcomeQuery {
    pub request_id: u32,
    pub space_id: [u8; 32],
    /// SHA-256 of the store's canonical event target, including handler and owner.
    pub target: [u8; 32],
    pub client_event_id: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Settled {
    pub seq: u64,
    pub request_id: u32,
    pub state: SettledState,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SettledState {
    Found(Outcome),
    Admitted,
    NotRecorded { trimmed_before_ms: i64 },
}

fn request(bytes: &[u8]) -> Option<u32> {
    let id = u32::from_le_bytes(bytes.try_into().ok()?);
    (id != 0).then_some(id)
}

impl OutcomeQuery {
    pub fn encode(&self) -> Option<Vec<u8>> {
        if self.request_id == 0 {
            return None;
        }
        Writer::message(OUTCOME).tagged(&[
            &self.request_id.to_le_bytes(),
            &self.space_id,
            &self.target,
            &self.client_event_id,
        ])
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (OUTCOME, r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let [id, space, target, event] = r.fields().ok()?;
        Some(Self {
            request_id: request(id)?,
            space_id: space.try_into().ok()?,
            target: target.try_into().ok()?,
            client_event_id: event.try_into().ok()?,
        })
    }
}

/// CALL-18 restore evidence on an unrecorded retry key.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RestoreGeneration {
    pub generation: u64,
    pub journal_gap_gen: Option<u64>,
}

impl Settled {
    pub fn encode(&self) -> Option<Vec<u8>> {
        self.encode_with_restore(None)
    }

    pub fn encode_with_restore(&self, restore: Option<RestoreGeneration>) -> Option<Vec<u8>> {
        if self.seq == 0 || self.request_id == 0 {
            return None;
        }
        let mut w = Writer::message(SETTLED);
        w.u64(self.seq).ok()?;
        let mut state = Writer::payload();
        match &self.state {
            SettledState::Found(receipt) => {
                let event: &[u8; 32] = receipt.event.as_deref()?.try_into().ok()?;
                state.byte(0).ok()?;
                state.bytes(event).ok()?;
                let reply = Response::Settled(receipt.clone()).encode()?;
                state.len(reply.len()).ok()?;
                state.bytes(&reply).ok()?;
            }
            SettledState::Admitted => state.byte(1).ok()?,
            SettledState::NotRecorded { trimmed_before_ms } => {
                state.byte(2).ok()?;
                state.bytes(&trimmed_before_ms.to_le_bytes()).ok()?;
            }
        }
        let id = self.request_id.to_le_bytes();
        let state = state.finish();
        let Some(restore) = restore else {
            return w.tagged(&[&id, &state]);
        };
        if !matches!(self.state, SettledState::NotRecorded { .. }) {
            return None;
        }
        let mut metadata = Writer::payload();
        metadata.u64(restore.generation).ok()?;
        if let Some(gap) = restore.journal_gap_gen {
            if gap > restore.generation {
                return None;
            }
            metadata.u64(gap).ok()?;
        }
        w.tagged(&[&id, &state, &metadata.finish()])
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        Some(Self::decode_with_restore(bytes)?.0)
    }

    pub fn decode_with_restore(bytes: &[u8]) -> Option<(Self, Option<RestoreGeneration>)> {
        let (SETTLED, mut r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let seq = r.u64().ok()?;
        let [Some(id), Some(payload), metadata] = r.optional_fields().ok()? else {
            return None;
        };
        let mut r = Reader::payload(payload);
        let state = match r.byte().ok()? {
            0 => {
                let event = r.take(32).ok()?.to_vec();
                let len = r.u32().ok()? as usize;
                let Response::Settled(receipt) = Response::decode(Some(event), r.take(len).ok()?)?
                else {
                    return None;
                };
                SettledState::Found(receipt)
            }
            1 => SettledState::Admitted,
            2 => SettledState::NotRecorded {
                trimmed_before_ms: i64::from_le_bytes(r.fixed().ok()?),
            },
            _ => return None,
        };
        r.finish().ok()?;
        let restore = if let Some(bytes) = metadata {
            if !matches!(state, SettledState::NotRecorded { .. }) {
                return None;
            }
            let mut m = Reader::payload(bytes);
            let generation = m.u64().ok()?;
            let journal_gap_gen = if m.remaining().is_empty() {
                None
            } else {
                Some(m.u64().ok()?)
            };
            m.finish().ok()?;
            if journal_gap_gen.is_some_and(|gap| gap > generation) {
                return None;
            }
            Some(RestoreGeneration {
                generation,
                journal_gap_gen,
            })
        } else {
            None
        };
        (seq != 0).then_some((
            Self {
                seq,
                request_id: request(id)?,
                state,
            },
            restore,
        ))
    }
}
