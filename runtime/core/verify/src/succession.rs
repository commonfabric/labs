//! Checks a signed path against the ordered plans installed by LIFE-62.

use commonfabric_core_ir::plan::{LineageId, PlanHash, PlanKeys, Succession, SuccessionStatement};
use commonfabric_core_kernel::trusted::{SessionCrypto, SuccessionEvidence, VerifiedSigner};

use crate::VerifiedPlan;

/// A plan's identity and bundle from the space's retained source records.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlanSource {
    pub lineage: LineageId,
    pub plan_hash: PlanHash,
    pub bundle_hash: [u8; 32],
}

impl PlanSource {
    /// Takes lineage and executable identity from the checked plan.
    pub fn new(plan: &VerifiedPlan<'_>, bundle_hash: [u8; 32]) -> Self {
        Self {
            lineage: plan.header.lineage,
            plan_hash: plan.hash(),
            bundle_hash,
        }
    }

    /// RULING-PENDING(LABEL-97). Builds a claim for the principal to sign
    /// from two consecutive source records in the space.
    pub fn succession_to(
        &self,
        next: &Self,
        signer: [u8; 32],
    ) -> Result<Succession, SuccessionError> {
        if self.lineage != next.lineage {
            return Err(SuccessionError::Lineage);
        }
        if self.plan_hash == next.plan_hash {
            return Err(SuccessionError::RepeatedPlan);
        }
        Ok(Succession {
            lineage: self.lineage,
            predecessor_plan_hash: self.plan_hash,
            successor_plan_hash: next.plan_hash,
            bundle_hash: (self.bundle_hash == next.bundle_hash).then_some(self.bundle_hash),
            signer,
        })
    }
}

/// RULING-PENDING(LABEL-97). One contiguous segment of the space's
/// independently recorded upgrades and the principal statements offered for it.
pub struct SuccessionChain<'a> {
    pub history: &'a [PlanSource],
    pub statements: &'a [SuccessionStatement],
}

/// Reason a claimed path cannot be used as evidence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SuccessionError {
    MissingLink,
    Lineage,
    RepeatedPlan,
    Bundle,
    Signature,
}

impl SuccessionChain<'_> {
    /// RULING-PENDING(LABEL-97). Returns the signers only for a complete
    /// path from `from` to `to`. The kernel checks their authority.
    pub fn verify(
        &self,
        crypto: &dyn SessionCrypto,
        from: PlanHash,
        to: PlanHash,
    ) -> Result<Vec<VerifiedSigner>, SuccessionError> {
        use SuccessionError::*;

        let first = self.history.first().ok_or(MissingLink)?;
        if self.statements.is_empty()
            || self.statements.len() != self.history.len() - 1
            || first.plan_hash != from
            || self.history.last().map(|p| p.plan_hash) != Some(to)
        {
            return Err(MissingLink);
        }

        let mut seen = PlanKeys::new();
        seen.insert(from);
        for (pair, statement) in self.history.windows(2).zip(self.statements) {
            let (previous, next) = (&pair[0], &pair[1]);
            let claim = &statement.claim;
            if next.lineage != first.lineage || claim.lineage != first.lineage {
                return Err(Lineage);
            }
            if !seen.insert(next.plan_hash) {
                return Err(RepeatedPlan);
            }
            if claim.predecessor_plan_hash != previous.plan_hash
                || claim.successor_plan_hash != next.plan_hash
            {
                return Err(MissingLink);
            }
            if claim
                .bundle_hash
                .is_some_and(|hash| hash != previous.bundle_hash || hash != next.bundle_hash)
            {
                return Err(Bundle);
            }
        }

        // Reject an inconsistent history before spending work on signatures.
        let mut signers = Vec::with_capacity(self.statements.len());
        for statement in self.statements {
            let claim = &statement.claim;
            let bytes = claim.signing_bytes().map_err(|_| Signature)?;
            signers.push(
                VerifiedSigner::verify(
                    crypto,
                    claim.signer,
                    &statement.key,
                    &bytes,
                    &statement.signature,
                )
                .ok_or(Signature)?,
            );
        }
        Ok(signers)
    }
}

// RULING-PENDING(LABEL-97).
impl SuccessionEvidence for SuccessionChain<'_> {
    fn verified_signers(
        &self,
        crypto: &dyn SessionCrypto,
        from: [u8; 32],
        to: [u8; 32],
    ) -> Option<Vec<VerifiedSigner>> {
        self.verify(crypto, PlanHash(from), PlanHash(to)).ok()
    }
}
