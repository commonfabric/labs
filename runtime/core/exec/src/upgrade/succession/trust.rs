//! RULING-PENDING(LABEL-97). Signed evidence belongs to the home store.
//! The native host supplies the same ML-DSA-65 SessionCrypto as trusted
//! review. Every decision reloads the root and its revocation together.

use commonfabric_core_identity::cose;
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::{
    succession::{PlanStatement, SuccessionLink, SuccessionSettings, plan_matches_statement},
    trusted::{Endorsement, SessionCrypto, VerifiedSigner},
};
use commonfabric_core_store::binding::Snapshot;

use super::*;

/// The IR's canonical succession payload, its ML-DSA-65 signature and the
/// signer's key.
pub use commonfabric_core_ir::plan::SuccessionStatement as SignedSuccessionStatement;

type Digest = [u8; 32];
const ROOT: &[u8] = b"cf-plan-endorsement-v2\n";
const REVOKE: &[u8] = b"cf-revoke-endorsement-v2\n";
/// The purpose of the earlier version of an endorsement, whose record opened
/// with it and held no `COSE_Sign1`.
const EARLIER_ROOT: &[u8] = b"cf-plan-endorsement\n";
const LINK: &[u8] = b"cf-succession-evidence\n";

/// A requirement pins the digest of these signed fields, independently of
/// the randomized signature. Delegates are ordered by principal digest.
#[derive(Debug, Clone)]
pub struct PlanEndorsement {
    pub lineage: LineageId,
    pub plan_hash: PlanHash,
    pub issuer: Digest,
    pub succession_delegates: BTreeSet<Digest>,
}

impl PlanEndorsement {
    pub fn signing_bytes(&self) -> Vec<u8> {
        self.bytes_under(ROOT)
    }

    fn bytes_under(&self, purpose: &[u8]) -> Vec<u8> {
        let mut bytes = purpose.to_vec();
        bytes.extend(self.lineage.0);
        bytes.extend(self.plan_hash.0);
        bytes.extend(self.issuer);
        for delegate in &self.succession_delegates {
            bytes.extend(delegate);
        }
        bytes
    }

    pub fn revocation_bytes(&self) -> Vec<u8> {
        [REVOKE, &content_hash(&self.signing_bytes())].concat()
    }
}

fn key(lineage: LineageId, partition: &'static [u8], digest: Digest) -> StateKey<'static> {
    StateKey {
        lineage,
        site: SiteId(digest),
        partition,
    }
}

fn read(snapshot: &Snapshot<'_>, owner: Id, key: StateKey<'_>) -> binding::Result<Option<Vec<u8>>> {
    match snapshot.owned_state(key, &[owner])?.remove(&owner) {
        Some(Labeled {
            value: Stored::Bytes(bytes),
            label: 0,
        }) => Ok(Some(bytes)),
        None => Ok(None),
        _ => Err(binding::Error::Format("Invalid signed plan evidence")),
    }
}

fn link_key(lineage: LineageId, to: PlanHash, signer: Digest) -> StateKey<'static> {
    key(lineage, LINK, content_hash(&[to.0, signer].concat()))
}

impl UpgradeSpace<'_> {
    fn persist(&mut self, key: StateKey<'_>, bytes: Vec<u8>) -> Result<()> {
        let owner = self.home.configured_instance(key.lineage)?;
        let value = Labeled {
            value: Stored::Bytes(bytes),
            label: 0,
        };
        self.home
            .write(|w| w.handle_state(key, owner, &value, |_, _| Ok(value.clone())))?;
        Ok(())
    }

    fn holds(&self, root: &PlanEndorsement) -> bool {
        root.lineage == self.plan().header.lineage
            && (root.plan_hash == self.hash()
                || self
                    .history()
                    .iter()
                    .any(|hop| hop.predecessor == root.plan_hash))
    }

    /// Persists a signed endorsement. A replay leaves a prior revocation intact.
    pub fn endorse(
        &mut self,
        crypto: &dyn SessionCrypto,
        root: &PlanEndorsement,
        signed: &(SuccessionSignature, SuccessionKey),
    ) -> Result<()> {
        self.record(crypto, root, ROOT, &root.signing_bytes(), signed)
    }

    /// Only the original issuer can end the statement, including before delivery.
    pub fn revoke_endorsement(
        &mut self,
        crypto: &dyn SessionCrypto,
        root: &PlanEndorsement,
        signed: &(SuccessionSignature, SuccessionKey),
    ) -> Result<()> {
        self.record(crypto, root, REVOKE, &root.revocation_bytes(), signed)
    }

    /// Verifies `statement` about `root` as its issuer's, and persists the
    /// signed record under `kind` and the digest of the endorsement.
    fn record(
        &mut self,
        crypto: &dyn SessionCrypto,
        root: &PlanEndorsement,
        kind: &'static [u8],
        statement: &[u8],
        (signature, signer): &(SuccessionSignature, SuccessionKey),
    ) -> Result<()> {
        let record = cose::SignedRecord {
            statement,
            signature,
            key: signer,
        };
        if !self.holds(root) || !by_principal(crypto, &root.issuer, &record) {
            return Err(Error::InvalidSignature);
        }
        self.persist(
            key(root.lineage, kind, content_hash(&root.signing_bytes())),
            record.encode(),
        )
    }

    /// RULING-PENDING(LABEL-97). A signature can witness only the named
    /// installed hop. Its authority depends on the particular endorsement.
    pub fn record_succession(
        &mut self,
        crypto: &dyn SessionCrypto,
        statement: &SignedSuccessionStatement,
    ) -> Result<()> {
        let claim = &statement.claim;
        let hop = self
            .history()
            .iter()
            .find(|hop| {
                hop.predecessor == claim.predecessor_plan_hash
                    && hop.successor == claim.successor_plan_hash
            })
            .ok_or(Error::InvalidGeneration)?;
        if claim.lineage != self.plan().header.lineage || hop.predecessor == hop.successor {
            return Err(Error::InvalidGeneration);
        }
        if let Some(bundle) = claim.bundle_hash
            && (!hop.same_bundle
                || self
                    .succession_chain()?
                    .iter()
                    .find(|i| i.plan == hop.successor)
                    .and_then(|i| i.bundle_hash)
                    != Some(bundle))
        {
            return Err(Error::InvalidSource);
        }
        verify_link(crypto, statement)?;
        self.persist(
            link_key(claim.lineage, hop.successor, claim.signer),
            statement.encode().map_err(binding::Error::from)?,
        )
    }

    /// RULING-PENDING(LABEL-97). Checks the current plan against the exact
    /// statement required by the action under the space writer's lock.
    pub fn require_endorsement(
        &self,
        crypto: &dyn SessionCrypto,
        root: &PlanEndorsement,
        settings: SuccessionSettings,
    ) -> Result<()> {
        self.endorsement_holds(crypto, root, self.hash(), settings)?
            .then_some(())
            .ok_or(Error::Unauthorized)
    }

    /// RULING-PENDING(LABEL-97). Inspects the same requirement for a retained plan.
    pub fn endorsement_holds(
        &self,
        crypto: &dyn SessionCrypto,
        root: &PlanEndorsement,
        candidate: PlanHash,
        settings: SuccessionSettings,
    ) -> Result<bool> {
        if !self.holds(root) {
            return Ok(false);
        }
        let owner = self.home.configured_instance(root.lineage)?;
        let payload = root.signing_bytes();
        let id = content_hash(&payload);
        let mut reader = self.home.reader()?;
        let (signed, revoked, records) = reader.read(|s| {
            let signed = read(s, owner, key(root.lineage, ROOT, id))?;
            if signed.is_none() {
                // An endorsement in the earlier version does not hold.
                let earlier = content_hash(&root.bytes_under(EARLIER_ROOT));
                if read(s, owner, key(root.lineage, EARLIER_ROOT, earlier))?.is_some() {
                    commonfabric_core_identity::warn_old_style("a stored plan endorsement");
                }
            }
            let revoked = read(s, owner, key(root.lineage, REVOKE, id))?;
            let mut records = Vec::new();
            // RULING-PENDING(LABEL-97). History indexes the evidence only.
            if settings.successor_trust
                && signed.is_some()
                && revoked.is_none()
                && root.plan_hash != candidate
            {
                for hop in self
                    .history()
                    .iter()
                    .skip_while(|hop| hop.predecessor != root.plan_hash)
                {
                    for signer in std::iter::once(&root.issuer).chain(&root.succession_delegates) {
                        if let Some(bytes) =
                            read(s, owner, link_key(root.lineage, hop.successor, *signer))?
                        {
                            records.push((*hop, *signer, bytes));
                            break;
                        }
                    }
                    if hop.successor == candidate {
                        break;
                    }
                }
            }
            Ok((signed, revoked, records))
        })?;
        let Some(signed) = signed else {
            return Ok(false);
        };
        verify_record(crypto, &root.issuer, &payload, &signed)?;
        if let Some(bytes) = &revoked {
            verify_record(crypto, &root.issuer, &root.revocation_bytes(), bytes)?;
        }
        let mut links = Vec::new();
        for (hop, signer, bytes) in records {
            if SignedSuccessionStatement::is_earlier_version(&bytes) {
                commonfabric_core_identity::warn_old_style("stored succession evidence");
            }
            let signed = SignedSuccessionStatement::decode(&bytes).map_err(binding::Error::from)?;
            let claim = &signed.claim;
            if claim.signer != signer
                || claim.lineage != root.lineage
                || claim.predecessor_plan_hash != hop.predecessor
                || claim.successor_plan_hash != hop.successor
            {
                return Err(Error::InvalidGeneration);
            }
            links.push(verify_link(crypto, &signed)?);
        }
        let delegates: Vec<_> = root.succession_delegates.iter().copied().collect();
        let statement = PlanStatement {
            lineage: root.lineage.0,
            endorsement: Endorsement {
                plan_hash: root.plan_hash.0,
                issuer: root.issuer,
                succession_signers: &delegates,
                revoked: revoked.is_some(),
            },
        };
        // RULING-PENDING(LABEL-97). The kernel alone extends a live statement.
        Ok(plan_matches_statement(
            &statement,
            candidate.0,
            &links,
            settings,
        ))
    }
}

fn verify_record(
    crypto: &dyn SessionCrypto,
    issuer: &Digest,
    payload: &[u8],
    signed: &[u8],
) -> Result<()> {
    // A `COSE_Sign1` that carries the payload, then the signer's key.
    cose::SignedRecord::read(signed)
        .filter(|record| record.statement == payload && by_principal(crypto, issuer, record))
        .map(|_| ())
        .ok_or(Error::InvalidSignature)
}

/// Whether `issuer` signed `record`: the key is the one its identifier is
/// derived from, and the signature verifies.
fn by_principal(crypto: &dyn SessionCrypto, issuer: &Digest, record: &cose::SignedRecord) -> bool {
    record
        .verify(|key, covered, signature| crypto.verify_principal(issuer, key, covered, signature))
}

// RULING-PENDING(LABEL-97). Use the canonical IR domain and the native
// identity service that verifies the principal DID, key and signature.
fn verify_link(
    crypto: &dyn SessionCrypto,
    statement: &SignedSuccessionStatement,
) -> Result<SuccessionLink> {
    let claim = &statement.claim;
    let bytes = claim.to_be_signed().map_err(binding::Error::from)?;
    let signer = VerifiedSigner::verify(
        crypto,
        claim.signer,
        &statement.key,
        &bytes,
        &statement.signature,
    )
    .ok_or(Error::InvalidSignature)?;
    Ok(SuccessionLink {
        issuer: signer.key(),
        lineage: claim.lineage.0,
        from_plan: claim.predecessor_plan_hash.0,
        to_plan: claim.successor_plan_hash.0,
    })
}
