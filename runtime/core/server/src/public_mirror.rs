//! Signed leases and commit confirmations for explicitly authorized public projections.

use std::collections::BTreeMap;

use commonfabric_core_kernel::Label;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const MAX_LIFETIME: u64 = 30;

pub type Rows = BTreeMap<String, Value>;

/// Trusted binding configuration. Private projections require a separate policy path.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PublicBinding {
    pub mirror: [u8; 32],
    pub source: String,
    pub space: String,
    pub generation: u64,
    pub resource: String,
    pub grantee: String,
    pub viewer: String,
    pub parameters: [u8; 32],
}

/// A position and the authority term during which it was observed.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Basis {
    pub term: u64,
    pub position: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Update {
    Snapshot(Rows),
    Delta {
        base: u64,
        edits: BTreeMap<String, Option<Value>>,
    },
    Heartbeat,
    Revoke,
    Confirm {
        relied_on: Basis,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Claims {
    pub binding: PublicBinding,
    pub basis: Basis,
    pub until: u64,
    pub update: Update,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    pub claims: Claims,
    signature: Vec<u8>,
}

impl Claims {
    fn encode(&self) -> Result<Vec<u8>, Refusal> {
        serde_json::to_vec(&("cf-row-public-mirror", 1, self)).map_err(|_| Refusal::Invalid)
    }

    /// Signs only claims constructed from a pre-authorized public source projection.
    pub fn sign(self, source: &SigningKey, label: &Label) -> Result<Message, Refusal> {
        if label != &Label::default() {
            return Err(Refusal::Invalid);
        }
        let signature = source.sign(&self.encode()?).to_vec();
        Ok(Message {
            claims: self,
            signature,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    Invalid,
    Unavailable,
    Gap,
}

/// Holds one authorized projection in memory while it has a consumer.
pub struct Mirror {
    binding: PublicBinding,
    source_key: VerifyingKey,
    skew: u64,
    revoked_through: u64,
    seen: Option<Basis>,
    current: Option<(u64, Rows)>,
}

impl Mirror {
    pub fn new(binding: PublicBinding, source_key: VerifyingKey, skew: u64) -> Self {
        Self {
            binding,
            source_key,
            skew,
            revoked_through: 0,
            seen: None,
            current: None,
        }
    }

    fn verify(&self, message: &Message) -> Result<(), Refusal> {
        let claims = &message.claims;
        if self.binding != claims.binding || claims.basis.term == 0 {
            return Err(Refusal::Invalid);
        }
        let signature = Signature::from_slice(&message.signature).map_err(|_| Refusal::Invalid)?;
        self.source_key
            .verify_strict(&claims.encode()?, &signature)
            .map_err(|_| Refusal::Invalid)
    }

    fn fresh(&self, until: u64, now: u64) -> bool {
        now.saturating_add(self.skew) < until
            && until <= now.saturating_add(MAX_LIFETIME).saturating_add(self.skew)
    }

    pub fn receive(&mut self, message: Message, now: u64) -> Result<(), Refusal> {
        self.verify(&message)?;
        self.expire(now);
        let Claims {
            basis,
            until,
            update,
            ..
        } = message.claims;
        if matches!(update, Update::Revoke) {
            self.revoked_through = self.revoked_through.max(basis.term);
            if self
                .seen
                .is_some_and(|seen| seen.term <= self.revoked_through)
            {
                self.current = None;
            }
            return Ok(());
        }
        if !self.fresh(until, now) || basis.term <= self.revoked_through {
            return Err(Refusal::Unavailable);
        }
        if self
            .seen
            .is_some_and(|seen| basis.term < seen.term || basis.position < seen.position)
        {
            return Err(Refusal::Unavailable);
        }
        match update {
            Update::Snapshot(rows) => {
                self.seen = Some(basis);
                self.current = Some((until, rows));
            }
            Update::Delta { base, edits } => {
                let Some((expiry, rows)) = &mut self.current else {
                    return Err(Refusal::Gap);
                };
                if self.seen
                    != Some(Basis {
                        term: basis.term,
                        position: base,
                    })
                    || base >= basis.position
                {
                    self.current = None;
                    return Err(Refusal::Gap);
                }
                for (key, value) in edits {
                    if let Some(value) = value {
                        rows.insert(key, value);
                    } else {
                        rows.remove(&key);
                    }
                }
                self.seen = Some(basis);
                *expiry = until;
            }
            Update::Heartbeat => {
                let Some((expiry, _)) = &mut self.current else {
                    return Err(Refusal::Unavailable);
                };
                if self.seen != Some(basis) {
                    self.current = None;
                    return Err(Refusal::Gap);
                }
                *expiry = (*expiry).max(until);
            }
            Update::Confirm { .. } | Update::Revoke => return Err(Refusal::Invalid),
        }
        Ok(())
    }

    pub fn expire(&mut self, now: u64) -> bool {
        if self
            .current
            .as_ref()
            .is_some_and(|(until, _)| !self.fresh(*until, now))
        {
            self.current = None;
            return true;
        }
        false
    }

    pub fn read(&mut self, now: u64) -> Result<(Basis, &Rows), Refusal> {
        self.expire(now);
        let (_, rows) = self.current.as_ref().ok_or(Refusal::Unavailable)?;
        Ok((self.seen.ok_or(Refusal::Unavailable)?, rows))
    }

    /// The local host calls this on removal of the last consumer.
    pub fn release(&mut self) {
        if let Some(seen) = self.seen {
            self.revoked_through = self.revoked_through.max(seen.term);
        }
        self.current = None;
    }

    /// Checks a fresh source confirmation at commit, with both the relied-on
    /// position and the returned position bound to this exact public binding.
    pub fn confirm(
        &mut self,
        proof: &Message,
        relied_on: Basis,
        now: u64,
    ) -> Result<Basis, Refusal> {
        self.verify(proof)?;
        self.expire(now);
        let claims = &proof.claims;
        if !matches!(claims.update, Update::Confirm { relied_on: basis } if basis == relied_on)
            || relied_on.term != claims.basis.term
            || relied_on.position > claims.basis.position
            || claims.basis.term <= self.revoked_through
            || self.current.is_none()
            || self.seen != Some(relied_on)
            || !self.fresh(claims.until, now)
        {
            return Err(Refusal::Unavailable);
        }
        Ok(claims.basis)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn fixture() -> (PublicBinding, SigningKey, Mirror) {
        let key = SigningKey::from_bytes(&[12; 32]);
        let binding = PublicBinding {
            mirror: [1; 32],
            source: "source".into(),
            space: "board".into(),
            generation: 1,
            resource: "public-notes".into(),
            grantee: "reader".into(),
            viewer: "guest".into(),
            parameters: [3; 32],
        };
        let mirror = Mirror::new(binding.clone(), key.verifying_key(), 2);
        (binding, key, mirror)
    }

    fn signed(binding: &PublicBinding, key: &SigningKey, position: u64, update: Update) -> Message {
        Claims {
            binding: binding.clone(),
            basis: Basis { term: 1, position },
            until: 120,
            update,
        }
        .sign(key, &Label::default())
        .unwrap()
    }

    #[test]
    fn verifies_binding_signature_and_early_expiry_and_drops_rows() {
        let (binding, key, mut mirror) = fixture();
        let row = ("example".into(), json!("public"));
        let snapshot = signed(&binding, &key, 7, Update::Snapshot([row.clone()].into()));
        let invalid = signed(
            &binding,
            &SigningKey::from_bytes(&[17; 32]),
            7,
            Update::Snapshot(Rows::new()),
        );
        assert_eq!(mirror.receive(invalid, 100), Err(Refusal::Invalid));
        let mut other = binding.clone();
        other.grantee = "another-peer".into();
        let mut wrong_grantee = Mirror::new(other, key.verifying_key(), 2);
        assert_eq!(
            wrong_grantee.receive(snapshot.clone(), 100),
            Err(Refusal::Invalid)
        );
        let mut tampered = snapshot.clone();
        tampered.claims.until += 1;
        assert_eq!(mirror.receive(tampered, 100), Err(Refusal::Invalid));
        assert!(
            snapshot
                .claims
                .clone()
                .sign(
                    &key,
                    &Label {
                        confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(
                            "owner".into()
                        )]],
                        integrity: vec![],
                    }
                )
                .is_err()
        );
        mirror.receive(snapshot, 100).unwrap();
        assert_eq!(mirror.read(117).unwrap().1, &[row].into());
        assert_eq!(mirror.read(118), Err(Refusal::Unavailable));
        assert!(mirror.current.is_none());
    }

    #[test]
    fn gap_discards_projection_until_repaired_and_revocation_invalidates_inflight_delta() {
        let (binding, key, mut mirror) = fixture();
        let create = |position| signed(&binding, &key, position, Update::Snapshot(Rows::new()));
        let edit = |base, position| {
            signed(
                &binding,
                &key,
                position,
                Update::Delta {
                    base,
                    edits: [("row".into(), Some(json!(position)))].into(),
                },
            )
        };
        mirror.receive(create(1), 100).unwrap();
        let orphan = edit(2, 3);
        assert_eq!(mirror.receive(orphan, 101), Err(Refusal::Gap));
        assert!(mirror.read(101).is_err());
        mirror.receive(create(2), 102).unwrap();
        mirror.receive(edit(2, 3), 102).unwrap();
        assert_eq!(mirror.read(102).unwrap().1["row"], json!(3));
        let inflight = edit(3, 4);
        mirror
            .receive(signed(&binding, &key, 4, Update::Revoke), 103)
            .unwrap();
        assert!(mirror.current.is_none());
        assert_eq!(mirror.receive(inflight, 104), Err(Refusal::Unavailable));
        assert_eq!(mirror.receive(create(4), 104), Err(Refusal::Unavailable));
    }

    #[test]
    fn commit_confirmation_covers_exact_observation_and_fails_after_revoke_or_expiry() {
        let (binding, key, mut mirror) = fixture();
        mirror
            .receive(
                signed(&binding, &key, 5, Update::Snapshot(Rows::new())),
                100,
            )
            .unwrap();
        let (basis, _) = mirror.read(100).unwrap();
        let confirmation = signed(&binding, &key, 6, Update::Confirm { relied_on: basis });
        assert_eq!(
            mirror.confirm(&confirmation, basis, 100).unwrap().position,
            6
        );
        assert_eq!(
            mirror.confirm(
                &confirmation,
                Basis {
                    position: 4,
                    ..basis
                },
                100
            ),
            Err(Refusal::Unavailable)
        );
        mirror
            .receive(signed(&binding, &key, 7, Update::Revoke), 101)
            .unwrap();
        assert!(mirror.confirm(&confirmation, basis, 101).is_err());
        let (_, _, mut restarted) = fixture();
        restarted
            .receive(
                signed(&binding, &key, 5, Update::Snapshot(Rows::new())),
                100,
            )
            .unwrap();
        assert!(restarted.confirm(&confirmation, basis, 118).is_err());
    }
}
