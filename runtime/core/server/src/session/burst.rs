//! CLIENT-113 session-local chain admission and seal verification.
//! The host supplies a checked provisional execution before each step advances.
use commonfabric_core_identity::{PublicKey, sha256};
use commonfabric_core_kernel::trusted::interaction::Verifier;
use commonfabric_core_protocol::interaction::{Body, Micro, Opening, Session, Signed, step_head};
use std::{collections::BTreeMap, time::Duration};
use tokio::time::Instant;

#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    Invalid,
    Protocol,
    Expired,
    Budget,
    Busy,
}

struct Chain {
    anchor: [u8; 32],
    session_slot: u16,
    opening: Opening,
    head: [u8; 32],
    steps: Vec<Vec<u8>>,
    bytes: usize,
    deadline: Instant,
}

#[derive(Default)]
pub struct Bursts(BTreeMap<u16, Chain>);

impl Bursts {
    pub(crate) fn opening(&self, slot: u16) -> Option<&Opening> {
        self.0.get(&slot).map(|c| &c.opening)
    }

    pub(crate) fn committed(&mut self, slot: u16) {
        self.0.remove(&slot);
    }

    /// Returns false for an authenticated duplicate. Rejection leaves the head unchanged.
    pub fn micro(
        &mut self,
        session: &Session,
        bytes: &[u8],
        now: Instant,
        apply: impl FnOnce(&Opening, &[u8]) -> Result<(), Error>,
    ) -> Result<bool, Error> {
        let limits = session.welcome.as_ref().ok_or(Error::Invalid)?;
        let frame = Micro::verified(bytes, session.session_slot, &limits.micro_mac_key)
            .map_err(|_| Error::Invalid)?;
        let slot = frame.burst_slot;
        let seq = u32::from(frame.burst_seq);
        let current = self.0.get(&slot);
        if let Some(c) = current {
            if c.anchor != session.session_anchor || c.session_slot != session.session_slot {
                return Err(Error::Invalid);
            }
            if now >= c.deadline {
                return Err(Error::Expired);
            }
            if let Some(step) = c.steps.get(seq as usize - 1) {
                if *step == frame.step_bytes
                    && frame.opening.as_ref().is_none_or(|o| o == &c.opening)
                {
                    return Ok(false);
                }
                self.0.remove(&slot);
                return Err(Error::Protocol);
            }
        }
        if seq as usize != current.map_or(1, |c| c.steps.len() + 1) {
            return Err(Error::Invalid);
        }
        let size = frame.step_bytes.len() + current.map_or(0, |c| c.bytes);
        if seq > limits.max_unsealed_frames || size > limits.max_unsealed_bytes as usize {
            return Err(Error::Budget);
        }
        if let Some(opening) = frame.opening {
            if self.0.values().any(|c| {
                c.opening.space_digest == opening.space_digest
                    && c.opening.target == opening.target
                    && c.opening.burst_id == opening.burst_id
            }) {
                return Err(Error::Invalid);
            }
            let head = opening
                .initial_head(session.session_anchor, sha256)
                .map_err(|_| Error::Invalid)?;
            apply(&opening, &frame.step_bytes)?;
            self.0.insert(
                slot,
                Chain {
                    anchor: session.session_anchor,
                    session_slot: session.session_slot,
                    opening,
                    head,
                    steps: vec![],
                    bytes: 0,
                    deadline: now + Duration::from_millis(limits.seal_deadline_ms.into()),
                },
            );
        } else {
            apply(&current.ok_or(Error::Invalid)?.opening, &frame.step_bytes)?;
        }
        let chain = self.0.get_mut(&slot).ok_or(Error::Invalid)?;
        chain.head = step_head(chain.head, seq, &frame.step_bytes, sha256);
        chain.steps.push(frame.step_bytes);
        chain.bytes = size;
        Ok(true)
    }

    /// Retains the burst until its durable admission succeeds.
    pub fn seal(
        &mut self,
        session: &Session,
        key: &PublicKey,
        signed: &Signed,
        now: Instant,
        admit: impl FnOnce(&Opening, &[Vec<u8>]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.check_seal(session, key, signed, now, admit)?;
        let Body::Seal { burst, .. } = &signed.body else {
            return Err(Error::Invalid);
        };
        self.committed(burst.burst_slot);
        Ok(())
    }

    pub(crate) fn check_seal(
        &self,
        session: &Session,
        key: &PublicKey,
        signed: &Signed,
        now: Instant,
        admit: impl FnOnce(&Opening, &[Vec<u8>]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let Body::Seal { burst: b, .. } = &signed.body else {
            return Err(Error::Invalid);
        };
        self.check_chain(session, b, &signed.space, now, |o, steps| {
            let verifier = Verifier {
                slot: session.session_slot,
                anchor: session.session_anchor,
                space_digest: o.space_digest,
            };
            signed
                .verify(&verifier, key, [0; 32], [0; 32], Some(&o.target))
                .map_err(|_| Error::Invalid)?;
            admit(o, steps)
        })
    }

    /// Match a signed descriptor to the exact chain authenticated on this socket.
    pub(crate) fn check_chain(
        &self,
        session: &Session,
        b: &commonfabric_core_protocol::interaction::LiveBurst,
        space: &[u8],
        now: Instant,
        admit: impl FnOnce(&Opening, &[Vec<u8>]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        let chain = self.0.get(&b.burst_slot).ok_or(Error::Expired)?;
        let o = &chain.opening;
        if now >= chain.deadline || o.burst_id != b.burst_id {
            return Err(Error::Expired);
        }
        if chain.anchor != session.session_anchor
            || chain.session_slot != session.session_slot
            || space != o.space_digest
            || o.after_burst_id != b.after_burst_id
            || o.created_at_ms != b.created_at_ms
            || o.plan_hash != b.plan_hash
            || chain.head != b.chain_head
            || b.to_seq as usize != chain.steps.len()
        {
            return Err(Error::Invalid);
        }
        if self.0.values().any(|p| {
            p.opening.space_digest == o.space_digest
                && p.opening.target == o.target
                && Some(p.opening.burst_id) == o.after_burst_id
        }) {
            return Err(Error::Busy);
        }
        admit(o, &chain.steps)
    }

    /// Waits for the earliest deadline. Cancellation before the deadline preserves every slot.
    pub async fn expired(&mut self) -> Vec<Opening> {
        self.expired_except(None)
            .await
            .into_iter()
            .map(|(_, open)| open)
            .collect()
    }

    /// A verified seal received on time keeps its own slot while the
    /// sequencer checks ordering and confirms the durable outcome.
    pub(crate) async fn expired_except(&mut self, sealing: Option<u16>) -> Vec<(u16, Opening)> {
        let Some(deadline) = self
            .0
            .iter()
            .filter(|(slot, _)| Some(**slot) != sealing)
            .map(|(_, c)| c.deadline)
            .min()
        else {
            return std::future::pending().await;
        };
        tokio::time::sleep_until(deadline).await;
        let now = Instant::now();
        self.0
            .extract_if(.., |slot, c| Some(*slot) != sealing && now >= c.deadline)
            .map(|(slot, c)| (slot, c.opening))
            .collect()
    }

    /// Passing no clock drains the session on disconnect.
    pub fn drop_due(&mut self, now: Option<Instant>) -> Vec<Opening> {
        self.0
            .extract_if(.., |_, c| now.is_none_or(|t| t >= c.deadline))
            .map(|(_, c)| c.opening)
            .collect()
    }
}
