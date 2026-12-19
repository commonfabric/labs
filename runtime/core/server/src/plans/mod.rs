//! Loads member code on demand and authenticates reviewed installation actions.

#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_exec::{label_test::Authenticate, members::Plans};
use commonfabric_core_identity::{MlDsa65Did, cose, verify_signature};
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

/// Native services for the portable gesture and succession checks.
pub struct ReviewCrypto;

impl SessionCrypto for ReviewCrypto {
    fn verify_principal(
        &self,
        digest: &[u8; 32],
        public_key: &[u8],
        payload: &[u8],
        signature: &[u8],
    ) -> bool {
        public_key.try_into().is_ok_and(|key| {
            verify_signature(key, payload, signature).is_ok_and(|signer| signer.digest() == *digest)
        })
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
    /// `evidence` is a `COSE_Sign1` over `message`, which it does not carry,
    /// and then the signer's public key.
    fn verify(&self, message: &[u8], evidence: &[u8]) -> bool {
        cose::read_evidence(evidence).is_some_and(|(signature, key)| {
            verify_signature(key, &cose::to_be_signed(message), signature)
                .is_ok_and(|signer| signer == self.0)
        })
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
        let evidence = cose::evidence(
            &key.try_sign(&cose::to_be_signed(b"reviewed")).unwrap(),
            key.public_key(),
        );
        // The signature and the key with no `COSE_Sign1` around them.
        assert!(!verifier.verify(
            b"reviewed",
            &[&key.try_sign(b"reviewed").unwrap()[..], key.public_key()].concat()
        ));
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
