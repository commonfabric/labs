//! Loads member code on demand and authenticates reviewed installation actions.

#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_exec::{label_test::Authenticate, members::Plans};
use commonfabric_core_identity::{
    MlDsa65Did, verify_hybrid_signature, verify_principal_signature, warn_old_style,
};
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_kernel::trusted::{Evidence, SessionCrypto, Values};
use commonfabric_core_store::binding::{Result, Store};
use sha2::{Digest, Sha256};

/// A reader-backed member cache that travels with the exclusive writer.
pub type ReaderPlans = Plans<Box<dyn FnMut(PlanHash) -> Result<Option<Vec<u8>>> + Send>>;

/// Opens a space-local plan cache without enumerating any installed code.
pub fn open(store: &Store, capacity: usize) -> Result<ReaderPlans> {
    let mut reader = store.reader()?;
    Ok(Plans::new(
        capacity,
        Box::new(move |hash| reader.read(|snapshot| snapshot.plan_bytes(hash))),
    ))
}

/// The purposes of the signed statements that the host keeps in storage.
const STORED: [&[u8]; 3] = [
    b"cf-succession\n",
    b"cf-plan-endorsement\n",
    b"cf-revoke-endorsement\n",
];

/// Native services for the portable gesture and succession checks.
pub struct ReviewCrypto;

impl SessionCrypto for ReviewCrypto {
    fn verify_principal(&self, digest: &[u8; 32], payload: &[u8], proof: &[u8]) -> bool {
        let signer = MlDsa65Did::from_digest(*digest);
        let verified = ReviewedSurface(signer.clone()).verify(payload, proof);
        // A succession statement or an endorsement is read from storage,
        // where an earlier build may have signed it in the old style.
        if !verified
            && STORED.iter().any(|purpose| payload.starts_with(purpose))
            && verify_hybrid_signature(signer.as_str(), payload, proof).is_ok()
        {
            warn_old_style("a stored succession statement or endorsement");
        }
        verified
    }

    fn decode(&self, payload: &str) -> Option<Evidence> {
        serde_json::from_str(payload).ok()
    }

    fn disclosure_digest(&self, values: &Values) -> String {
        let pairs = values.iter().collect::<Vec<_>>();
        let bytes = serde_json::to_vec(&pairs).expect("string pairs serialize");
        crate::auth::hex(&Sha256::digest(bytes))
    }
}

/// The key is pinned by the host to an independent reviewed surface.
pub struct ReviewedSurface(pub MlDsa65Did);

impl Authenticate for ReviewedSurface {
    fn verify(&self, message: &[u8], evidence: &[u8]) -> bool {
        verify_principal_signature(self.0.as_str(), message, evidence).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_identity::SigningKey;

    #[test]
    fn verifies_only_the_reviewed_payload_and_pinned_signer() {
        let key = SigningKey::from_seed(&[7; 32]);
        let verifier = ReviewedSurface(key.did().clone());
        let evidence = key.try_sign(b"reviewed").unwrap();
        assert!(verifier.verify(b"reviewed", &evidence));
        assert!(!verifier.verify(b"other", &evidence));
        assert!(!verifier.verify(b"reviewed", &[]));
        assert!(
            !ReviewedSurface(SigningKey::from_seed(&[8; 32]).did().clone())
                .verify(b"reviewed", &evidence)
        );
    }

    #[test]
    fn loading_one_plan_verifies_its_hash_and_reuses_the_hit() {
        use commonfabric_core_ir::plan::*;
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path().join("space")).unwrap();
        let mut plan = ExecutablePlan {
            header: Header {
                lineage: LineageId([1; 32]),
                format_version: 1,
                language_version: 1,
                execution_profile: commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE,
            },
            types: vec![TypeDef::Unit],
            relations: Default::default(),
            inputs: Default::default(),
            queries: Default::default(),
            views: Default::default(),
            constants: vec![],
            functions: vec![],
            handlers: Default::default(),
            rules: Default::default(),
            effects: Default::default(),
            templates: Default::default(),
            sub_plans: Default::default(),
            policies: Default::default(),
            labels: Default::default(),
            interface: Default::default(),
        };
        store.install_plan(&plan).unwrap();
        let first = executable_hash(&plan).unwrap();
        plan.header.lineage = LineageId([2; 32]);
        store.install_plan(&plan).unwrap();
        let mut plans = open(&store, 4).unwrap();
        assert_eq!(plans.work.plans_loaded, 0);
        for _ in 0..2 {
            assert_eq!(plans.load(first).unwrap().verified().hash(), first);
        }
        assert_eq!(plans.work.plans_loaded, 1);
        let mut mismatch =
            commonfabric_core_exec::members::Plans::new(1, |_| Ok(Some(encode_executable(&plan)?)));
        assert!(mismatch.load(first).is_err());
    }
}
