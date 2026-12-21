//! XSPACE-65 signed point facts. Only a proof for this viewer, source,
//! consumer and space can obtain a statement.

use super::{Peer, federation::encode, invalid};
use commonfabric_core_exec::remote::{Failure::Refusal, Key, Outcome};
use commonfabric_core_identity::{SigningKey, verify_signature};
use commonfabric_core_store::{binding::Store, events::PrincipalId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Point {
    pub source: Key,
    pub space: Key,
    pub principal: Key,
}

/// Returns what the signature of a role check covers: its purpose, and then
/// the proof.
fn check_statement(proof: &Proof) -> Outcome<Vec<u8>> {
    encode(&("cf-row-peer/RoleCheck/v2", proof))
}

/// Returns what the signature of a role lease covers: its purpose, and then
/// the fact.
fn lease_statement(fact: &Fact) -> Outcome<Vec<u8>> {
    encode(&("cf-row-peer/RoleLease/v2", fact))
}

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
struct Proof {
    point: Point,
    consumer: Key,
    expiry: u64,
    nonce: Key,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct RoleCheck {
    proof: Proof,
    /// The viewer's public key, which the principal of the proof is the
    /// digest of.
    key: Vec<u8>,
    /// The signature alone.
    signature: Vec<u8>,
}

impl RoleCheck {
    pub fn sign(peer: &Peer, space: Key, viewer: &SigningKey, expiry: u64) -> Outcome<Self> {
        let proof = Proof {
            point: Point {
                source: peer.remote().digest(),
                space,
                principal: viewer.did().digest(),
            },
            consumer: peer.local().digest(),
            expiry,
            nonce: crate::auth::random_key().map_err(invalid)?.to_bytes(),
        };
        let signature = viewer
            .try_sign(&check_statement(&proof)?)
            .map_err(invalid)?
            .to_vec();
        Ok(Self {
            proof,
            key: viewer.public_key().to_vec(),
            signature,
        })
    }
    pub fn point(&self) -> Point {
        self.proof.point
    }

    pub fn issue(
        &self,
        peer: &Peer,
        space: Key,
        store: &Store,
        now: u64,
        ttl: u64,
    ) -> Outcome<RoleLease> {
        let p = self.point();
        let until = self.proof.expiry.min(now.saturating_add(ttl));
        if p.space != space
            || p.source != peer.local().digest()
            || self.proof.consumer != peer.remote().digest()
            || now >= until
        {
            return Err(Refusal);
        }
        let key = self.key.as_slice().try_into().map_err(invalid)?;
        let signer = verify_signature(key, &check_statement(&self.proof)?, &self.signature)
            .map_err(invalid)?;
        if signer.digest() != p.principal {
            return Err(Refusal);
        }
        let fact = store
            .read(|s| {
                let head = s.image_positions()?;
                let (policy_pos, grant_pos) = s.authority_positions()?;
                let reader_or_higher = s
                    .me(PrincipalId(p.principal))?
                    .is_some_and(|m| m.role.can_read());
                Ok(Fact {
                    proof: self.proof,
                    generation: head.generation,
                    confirmed_batch: head.batch,
                    role_rev: s.role_revision(p.principal)?,
                    policy_pos,
                    grant_pos,
                    reader_or_higher,
                    valid_until: until,
                })
            })
            .map_err(invalid)?;
        let signature = peer
            .key()
            .try_sign(&lease_statement(&fact)?)
            .map_err(invalid)?
            .to_vec();
        Ok(RoleLease { fact, signature })
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Fact {
    proof: Proof,
    generation: u64,
    confirmed_batch: u64,
    role_rev: u64,
    policy_pos: u64,
    grant_pos: u64,
    reader_or_higher: bool,
    valid_until: u64,
}

#[derive(Serialize, Deserialize)]
pub struct RoleLease {
    fact: Fact,
    signature: Vec<u8>,
}

impl RoleLease {
    pub(super) fn verify(&self, peer: &Peer, q: &RoleCheck) -> Outcome<()> {
        let f = self.fact;
        if f.proof != q.proof
            || f.proof.point.source != peer.remote().digest()
            || f.proof.consumer != peer.local().digest()
            || f.valid_until > f.proof.expiry
        {
            return Err(Refusal);
        }
        verify_signature(peer.remote_key(), &lease_statement(&f)?, &self.signature)
            .map_err(invalid)?;
        Ok(())
    }
}

impl Fact {
    fn positions(&self) -> (u64, u64, u64, u64) {
        (
            self.generation,
            self.policy_pos,
            self.grant_pos,
            self.role_rev,
        )
    }
}

/// Signed authority confirmation tied to the display lease used at admission.
#[derive(Serialize)]
pub struct MembershipBasis {
    confirmation: RoleLease,
    admission_nonce: Key,
}

impl MembershipBasis {
    pub fn point(&self) -> Point {
        self.confirmation.fact.proof.point
    }
    pub fn positions(&self) -> (u64, u64, u64, u64) {
        self.confirmation.fact.positions()
    }
    pub fn valid_until(&self) -> u64 {
        self.confirmation.fact.valid_until
    }

    /// Recheck under the sequencer's commit guard and record the confirmed
    /// durable batch in the log. Revocation invalidates outstanding bases.
    pub fn recheck(
        &self,
        cache: &RoleCache,
        now: u64,
    ) -> Outcome<commonfabric_core_store::log::RemoteBasisEntry> {
        let current = cache.current(self.point(), now).ok_or(Refusal)?;
        if !current.reader_or_higher
            || current.proof.nonce != self.admission_nonce
            || current.positions() != self.positions()
            || now.saturating_add(cache.skew_ms) >= self.valid_until()
        {
            return Err(Refusal);
        }
        Ok(commonfabric_core_store::log::RemoteBasisEntry {
            space_id: self.point().space,
            generation: current.generation,
            position: self.confirmation.fact.confirmed_batch,
        })
    }
}

#[derive(Default)]
pub struct RoleCache {
    live: HashMap<Point, Fact>,
    pending: HashMap<Point, Key>,
    dirty: BTreeSet<Point>,
    pub skew_ms: u64,
}

/// The display path starts the request. A peer worker completes it outside
/// the display turn, then installs the result on the next host turn.
pub struct PendingRole {
    call: super::Pending,
    check: RoleCheck,
}

impl PendingRole {
    pub fn receive(self) -> (RoleCheck, Outcome<RoleLease>) {
        let result = self
            .call
            .wait()
            .and_then(|bytes| super::federation::decode(&bytes));
        (self.check, result)
    }
}

impl RoleCache {
    pub fn request(
        &mut self,
        peer: &Peer,
        p: Point,
        now: u64,
        proof: impl FnOnce() -> Outcome<RoleCheck>,
    ) -> Outcome<(bool, Option<PendingRole>)> {
        let mut pending = None;
        let allowed = self.display(p, now, || {
            let check = proof()?;
            if check.point() != p
                || p.source != peer.remote().digest()
                || check.proof.consumer != peer.local().digest()
            {
                return Err(Refusal);
            }
            let call = peer.send(super::Kind::RoleCheck, encode(&check)?)?;
            pending = Some(PendingRole {
                call,
                check: check.clone(),
            });
            Ok(check)
        })?;
        Ok((allowed, pending))
    }

    pub fn complete(
        &mut self,
        peer: &Peer,
        (q, response): (RoleCheck, Outcome<RoleLease>),
        now: u64,
    ) -> Outcome<()> {
        let result = response.and_then(|l| self.install(peer, &q, l, now));
        if result.is_err() && self.pending.get(&q.point()) == Some(&q.proof.nonce) {
            self.pending.remove(&q.point());
        }
        result
    }

    pub fn notice(&mut self, peer: &Peer, notice: &super::Notice) {
        if let super::Notice::Revoke {
            space,
            target: super::Revoked::Member(principal),
            ..
        } = notice
        {
            self.revoke(Point {
                space: *space,
                principal: *principal,
                source: peer.remote().digest(),
            });
        }
    }

    fn current(&self, p: Point, now: u64) -> Option<&Fact> {
        self.live
            .get(&p)
            .filter(|f| now.saturating_add(self.skew_ms) < f.valid_until)
    }

    /// Queue a fetch on a miss. Display never waits for the peer.
    pub fn display(
        &mut self,
        p: Point,
        now: u64,
        fetch: impl FnOnce() -> Outcome<RoleCheck>,
    ) -> Outcome<bool> {
        if let Some(f) = self.current(p, now) {
            return Ok(f.reader_or_higher);
        }
        if self.live.remove(&p).is_some() {
            self.dirty.insert(p);
        }
        if let std::collections::hash_map::Entry::Vacant(entry) = self.pending.entry(p) {
            let q = fetch()?;
            if q.point() != p {
                return Err(Refusal);
            }
            entry.insert(q.proof.nonce);
        }
        Ok(false)
    }

    pub fn install(&mut self, peer: &Peer, q: &RoleCheck, l: RoleLease, now: u64) -> Outcome<()> {
        l.verify(peer, q)?;
        let p = q.point();
        if self.pending.get(&p) != Some(&q.proof.nonce) {
            return Err(Refusal);
        }
        self.pending.remove(&p);
        if now.saturating_add(self.skew_ms) >= l.fact.valid_until {
            return Err(Refusal);
        }
        self.live.insert(p, l.fact);
        self.dirty.insert(p);
        Ok(())
    }

    pub fn revoke(&mut self, p: Point) {
        self.pending.remove(&p);
        self.live.remove(&p);
        self.dirty.insert(p);
    }

    pub fn tick(&mut self, now: u64) -> BTreeSet<Point> {
        self.live.retain(|&p, f| {
            if now.saturating_add(self.skew_ms) >= f.valid_until {
                self.dirty.insert(p);
                false
            } else {
                true
            }
        });
        std::mem::take(&mut self.dirty)
    }

    /// Obtain a fresh signed confirmation for the exact acting principal
    /// immediately before admission, including on grant-only changes.
    pub fn fence(
        &mut self,
        peer: &Peer,
        q: &RoleCheck,
        now: impl Fn() -> u64,
    ) -> Outcome<MembershipBasis> {
        self.current(q.point(), now())
            .filter(|f| f.reader_or_higher)
            .ok_or(Refusal)?;
        self.confirm(q, peer.role_check(q)?, now())
    }

    /// Join an authenticated reply to the still-live display lease. The
    /// directory releases its cache lock during the network round trip.
    pub(crate) fn confirm(
        &mut self,
        q: &RoleCheck,
        confirmation: RoleLease,
        now: u64,
    ) -> Outcome<MembershipBasis> {
        let old = self
            .current(q.point(), now)
            .filter(|f| f.reader_or_higher)
            .ok_or(Refusal)?;
        if !confirmation.fact.reader_or_higher
            || confirmation.fact.positions() != old.positions()
            || confirmation.fact.confirmed_batch < old.confirmed_batch
        {
            self.revoke(q.point());
            return Err(Refusal);
        }
        let basis = MembershipBasis {
            confirmation,
            admission_nonce: old.proof.nonce,
        };
        basis.recheck(self, now)?;
        Ok(basis)
    }
}
