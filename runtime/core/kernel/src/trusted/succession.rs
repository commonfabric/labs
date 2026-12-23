//! RULING-PENDING(LABEL-97). Plan trust under the space's current policy.

#[cfg(not(target_arch = "wasm32"))]
use crate::succession::OwnerStatement;
#[cfg(not(target_arch = "wasm32"))]
use crate::succession::{
    PlanStatement, PublicationPath, SuccessionSettings, plan_matches_evidence,
};

use super::SessionCrypto;

/// An authenticated plan statement and its current revocation status.
/// The issuer binds the delegate list to this particular statement.
#[cfg_attr(not(target_arch = "wasm32"), derive(Clone, Copy))]
pub struct Endorsement<'a> {
    pub plan_hash: [u8; 32],
    pub issuer: [u8; 32],
    pub succession_signers: &'a [[u8; 32]],
    pub revoked: bool,
}

impl Endorsement<'_> {
    /// RULING-PENDING(LABEL-97). Delegation belongs to this statement alone.
    pub(crate) fn authorizes_successor(&self, signer: [u8; 32]) -> bool {
        signer == self.issuer || self.succession_signers.contains(&signer)
    }

    /// RULING-PENDING(LABEL-97). Only an installation in the owner's
    /// space can extend the signer set of an owner-issued statement.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn authorizes_publication(
        &self,
        signer: [u8; 32],
        owner: Option<OwnerStatement>,
    ) -> bool {
        self.authorizes_successor(signer) || owner.is_some_and(|o| o.issuer == self.issuer)
    }
}

/// RULING-PENDING(LABEL-97). A key authenticated over one canonical
/// succession payload. The verifier binds that payload to a recorded hop.
#[derive(Debug, Eq, PartialEq)]
pub struct VerifiedSigner([u8; 32]);

impl VerifiedSigner {
    /// Checks the principal signature with the same strict host service as a gesture.
    pub fn verify(
        crypto: &dyn SessionCrypto,
        signer: [u8; 32],
        public_key: &[u8],
        payload: &[u8],
        signature: &[u8],
    ) -> Option<Self> {
        crypto
            .verify_principal(&signer, public_key, payload, signature)
            .then_some(Self(signer))
    }

    /// Returns the principal's DID digest.
    pub fn key(&self) -> [u8; 32] {
        self.0
    }
}

/// RULING-PENDING(LABEL-97). The verifier adapter checks the signed IR against
/// the space's independent LIFE-62 records. Only a complete, authenticated
/// path between the requested endpoints may return signer keys.
pub trait SuccessionEvidence {
    fn verified_signers(
        &self,
        crypto: &dyn SessionCrypto,
        from: [u8; 32],
        to: [u8; 32],
    ) -> Option<Vec<VerifiedSigner>>;

    /// RULING-PENDING(LABEL-97). The native host verifies publication
    /// signatures and the follow at the installation recorded by LIFE-62.
    #[cfg(not(target_arch = "wasm32"))]
    fn verified_publication(
        &self,
        _crypto: &dyn SessionCrypto,
        _root: &Endorsement<'_>,
        _to: [u8; 32],
    ) -> Option<PublicationPath> {
        None
    }
}

/// RULING-PENDING(LABEL-97). Current transaction inputs for one space.
/// The default requires an exact hash even when evidence is available.
#[derive(Default)]
pub struct PlanTrust<'a> {
    pub successor_trust: bool,
    pub endorsements: &'a [Endorsement<'a>],
    pub succession: Option<&'a dyn SuccessionEvidence>,
}

impl PlanTrust<'_> {
    /// RULING-PENDING(LABEL-97). Checks each chain under a single live
    /// statement. Two endorsements cannot pool their delegations.
    pub fn endorses(&self, crypto: &dyn SessionCrypto, plan_hash: [u8; 32]) -> bool {
        let mut live = self.endorsements.iter().filter(|e| !e.revoked);
        if live.clone().any(|e| e.plan_hash == plan_hash) {
            return true;
        }
        let Some(chain) = self.succession.filter(|_| self.successor_trust) else {
            return false;
        };
        live.any(|e| {
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(path) = chain.verified_publication(crypto, e, plan_hash)
                && plan_matches_evidence(
                    &PlanStatement {
                        lineage: path.lineage,
                        endorsement: *e,
                    },
                    path.owner,
                    path.candidate_lineage,
                    plan_hash,
                    path.links,
                    SuccessionSettings {
                        successor_trust: self.successor_trust,
                    },
                )
            {
                return true;
            }
            let Some(signers) = chain.verified_signers(crypto, e.plan_hash, plan_hash) else {
                return false;
            };
            !signers.is_empty()
                && signers
                    .iter()
                    .all(|signer| e.authorizes_successor(signer.key()))
        })
    }
}

/// RULING-PENDING(LABEL-97). Decodes a canonical lowercase SHA-256 hash from a trusted review.
pub(super) fn review_hash(text: &str) -> Option<[u8; 32]> {
    let mut hash = [0; 32];
    if text.len() != 64
        || text
            .bytes()
            .any(|b| !matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    for (byte, pair) in hash.iter_mut().zip(text.as_bytes().as_chunks::<2>().0) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(hash)
}
