//! Loads LIFE-62 records on demand and checks principal signatures separately
//! from the installation history. RULING-PENDING(LABEL-97).

use commonfabric_core_ir::plan::{LineageId, PlanHash, SuccessionStatement};
use commonfabric_core_kernel::trusted::{Endorsement, PlanTrust, SessionCrypto, VerifiedSigner};
use commonfabric_core_store::binding::{self, Store};
use commonfabric_core_verify::succession::{PlanSource, SuccessionChain, SuccessionError};

/// Checks the principal's signature before attaching it to a recorded upgrade.
pub fn record(
    store: &mut Store,
    crypto: &dyn SessionCrypto,
    statement: &SuccessionStatement,
) -> binding::Result<()> {
    let claim = &statement.claim;
    VerifiedSigner::verify(
        crypto,
        claim.signer,
        &statement.key,
        &claim.signing_bytes()?,
        &statement.signature,
    )
    .ok_or(binding::Error::Format("Invalid succession signature"))?;
    store.record_succession(statement)
}

/// Evidence for one lineage at a single writer position.
pub struct History {
    plans: Vec<PlanSource>,
    statements: Vec<SuccessionStatement>,
}

impl History {
    /// Loads identities only. Source text and executable bytes stay in the store.
    pub fn load(store: &Store, lineage: LineageId) -> binding::Result<Self> {
        let plans = store
            .succession_history(lineage)?
            .into_iter()
            .map(|(plan_hash, bundle_hash)| PlanSource {
                lineage,
                plan_hash,
                bundle_hash,
            })
            .collect();
        Ok(Self {
            plans,
            statements: store.successions(lineage)?,
        })
    }

    /// Checks every hop between the requested endpoints against the installed path.
    pub fn verify(
        &self,
        crypto: &dyn SessionCrypto,
        from: PlanHash,
        to: PlanHash,
    ) -> Result<Vec<VerifiedSigner>, SuccessionError> {
        // An endorsement may start at an intermediate plan. Select the two
        // ranges independently so a missing statement cannot shorten history.
        let start = self.plans.iter().position(|p| p.plan_hash == from);
        let end = self.plans.iter().rposition(|p| p.plan_hash == to);
        let first = self
            .statements
            .iter()
            .position(|s| s.claim.predecessor_plan_hash == from);
        let last = self
            .statements
            .iter()
            .rposition(|s| s.claim.successor_plan_hash == to);
        let (Some(start), Some(end), Some(first), Some(last)) = (start, end, first, last) else {
            return Err(SuccessionError::MissingLink);
        };
        if start >= end || first > last {
            return Err(SuccessionError::MissingLink);
        }
        SuccessionChain {
            history: &self.plans[start..=end],
            statements: &self.statements[first..=last],
        }
        .verify(crypto, from, to)
    }

    /// Supplies evidence under the kernel's exact-hash default. A host policy
    /// must explicitly enable successor trust for any endorsement to carry.
    pub fn trust<'a>(&'a self, endorsements: &'a [Endorsement<'a>]) -> PlanTrust<'a> {
        PlanTrust {
            endorsements,
            succession: Some(self),
            ..Default::default()
        }
    }
}

impl commonfabric_core_kernel::trusted::SuccessionEvidence for History {
    fn verified_signers(
        &self,
        crypto: &dyn SessionCrypto,
        from: [u8; 32],
        to: [u8; 32],
    ) -> Option<Vec<VerifiedSigner>> {
        self.verify(crypto, PlanHash(from), PlanHash(to)).ok()
    }
}
