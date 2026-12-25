//! FOLLOW-8 verifies a publication against its previously verified head.
//! FOLLOW-29 authenticates an audit record separately from event admission.

mod wire;

use crate::{Delegation, IdentityError, LineageId, MlDsa65Did, verify_chain};
use IdentityError::InvalidStatement as Invalid;
use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, IdentityError>;
pub type Hash = [u8; 32];

#[derive(Clone, Eq, PartialEq)]
pub struct SignedStatement {
    pub statement: Statement,
    /// The signer's public key. The signature does not cover it.
    pub key: Box<crate::PublicKey>,
    /// The signature alone.
    pub signature: Vec<u8>,
    /// How the record is laid out and signed.
    pub(crate) form: crate::Form,
}

#[derive(Clone, Eq, PartialEq)]
pub enum Statement {
    Publication(PublicationStatement),
    Upgrade(UpgradeRecord),
}

/// Controls repeat the current release number, so the immediately preceding
/// statement suffices to verify the next number even after a hand-over.
#[derive(Clone, Eq, PartialEq)]
pub struct PublicationStatement {
    pub publisher: MlDsa65Did,
    pub source_space: MlDsa65Did,
    pub lineage: LineageId,
    pub number: u64,
    pub previous: Option<Hash>,
    pub chain: Vec<Delegation>,
    pub action: Action,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    Release {
        plan: Hash,
        subplans: Vec<Hash>,
        lock: Hash,
        bundle: Option<Hash>,
        revision: u64,
        base: u64,
        /// Publisher metadata. Only the source batch time governs holds.
        issued_at_ms: u64,
    },
    Retract {
        target: u64,
        reason: String,
        issued_at_ms: u64,
    },
    Deprecate {
        note: String,
        replacement: Option<Replacement>,
    },
    HandOver {
        successor: MlDsa65Did,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Replacement {
    pub source_space: MlDsa65Did,
    pub lineage: LineageId,
    pub map: Option<ReplacementMap>,
}

/// Each sorted pair maps one permanent identifier to the same kind of
/// declaration. The host supplies the two plans at publication (FOLLOW-56).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReplacementMap {
    pub publisher: MlDsa65Did,
    pub number: u64,
    /// A publication may name only effects that the two plans have. The pairs do
    /// not decide where a request goes, because a service is found by its name.
    pub sinks: Vec<(u32, u32)>,
    pub verbs: Vec<(u32, u32)>,
}

impl ReplacementMap {
    pub fn paired_verb(&self, id: u32) -> Option<u32> {
        let pairs = &self.verbs;
        let found = pairs.binary_search_by_key(&id, |p| p.0).ok()?;
        Some(pairs[found].1)
    }
}

/// The core supplies the canonical reach summary and difference (FOLLOW-33).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpgradeRecord {
    pub server: MlDsa65Did,
    pub space: MlDsa65Did,
    pub lineage: LineageId,
    pub number: u64,
    pub follow_id: Hash,
    pub owner: MlDsa65Did,
    pub publisher: MlDsa65Did,
    pub release_digest: Hash,
    pub prior_plan: Hash,
    pub new_plan: Hash,
    pub reach: Vec<u8>,
    pub difference: Vec<u8>,
    pub position: u64,
}

impl PublicationStatement {
    pub fn next_publisher(&self) -> &MlDsa65Did {
        match &self.action {
            Action::HandOver { successor } => successor,
            _ => &self.publisher,
        }
    }
}

impl Statement {
    /// Signs the envelope with a session key or the server key.
    #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
    pub fn sign(self, key: &crate::SigningKey) -> Result<SignedStatement> {
        let signature = key.try_sign(&self.to_be_signed()?)?.to_vec();
        Ok(SignedStatement {
            statement: self,
            key: Box::new(*key.public_key()),
            signature,
            form: crate::Form::Current,
        })
    }
}

impl SignedStatement {
    /// Commits to the signature and the key as well as the signed payload.
    pub fn digest(&self) -> Result<Hash> {
        Ok(Sha256::digest(self.encode()?).into())
    }
}

/// Checks the expected publisher or server. The source checks revocation
/// at session admission. Historical links use the source's recorded time.
pub fn verify_statement(
    signed: &SignedStatement,
    previous: Option<&SignedStatement>,
    expected: &MlDsa65Did,
    recorded_at_ms: u64,
) -> Result<()> {
    let bytes = signed.to_be_signed()?;
    let signer = match &signed.statement {
        Statement::Upgrade(u) => {
            if previous.is_some() || &u.server != expected || u.number == 0 {
                return Err(Invalid);
            }
            expected
        }
        Statement::Publication(p) => {
            if &p.publisher != expected {
                return Err(Invalid);
            }
            let last = match previous {
                None if p.previous.is_none() => 0,
                Some(prior) => {
                    let Statement::Publication(head) = &prior.statement else {
                        return Err(Invalid);
                    };
                    if head.lineage != p.lineage
                        || head.source_space != p.source_space
                        || head.next_publisher() != expected
                        || p.previous != Some(prior.digest()?)
                    {
                        return Err(Invalid);
                    }
                    head.number
                }
                _ => return Err(Invalid),
            };
            let valid = match &p.action {
                Action::Release { base, .. } => {
                    last.checked_add(1) == Some(p.number) && *base <= last
                }
                action if last != 0 && last == p.number => match action {
                    Action::Retract { target, .. } => (1..=last).contains(target),
                    Action::HandOver { successor } => successor != expected,
                    Action::Deprecate { replacement, .. } => replacement.as_ref().is_none_or(|r| {
                        r.lineage != p.lineage && r.map.as_ref().is_none_or(|m| m.number > 0)
                    }),
                    _ => false,
                },
                _ => false,
            };
            if !valid {
                return Err(Invalid);
            }
            let key = p.chain.last().map_or(expected, |l| &l.delegate);
            let authority = verify_chain(&p.chain, key, None, recorded_at_ms, |_| false)?;
            if authority.acts_for || &authority.issuer != expected {
                return Err(Invalid);
            }
            key
        }
    };
    crate::verify_record(signed.form, signer, &signed.key, &bytes, &signed.signature)
}
