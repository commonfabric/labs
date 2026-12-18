#![cfg(not(target_arch = "wasm32"))]
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::LineageId;
fn vectors() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../identity/tests/vectors/hybrid-identity.json"
    ))
    .unwrap()
}

fn vector_key() -> SigningKey {
    let seed = hex::decode(vectors()["seeds"][0]["seed"].as_str().unwrap()).unwrap();
    SigningKey::from_seed(&seed.try_into().unwrap())
}

#[test]
fn t_ident_13_review_takes_the_empty_context_and_refuses_transition_statements() {
    use commonfabric_core_exec::label_test::Authenticate;
    use commonfabric_core_kernel::trusted::VerifiedSigner;
    use commonfabric_core_server::plans::ReviewCrypto;
    use commonfabric_core_server::{
        auth::{parse_did, space_digest},
        plans::ReviewedSurface,
    };

    let corpus = vectors();
    let key = vector_key();
    let surface = ReviewedSurface(key.did().clone());
    let legacy = corpus["seeds"][0]["ed25519Did"].as_str().unwrap();
    assert!(parse_did(legacy).is_none());
    assert!(space_digest(legacy).is_none());
    assert_eq!(space_digest(key.did().as_str()), Some(key.did().digest()));
    let cases = &corpus["signatures"];
    let payload = hex::decode(cases[0]["payload"].as_str().unwrap()).unwrap();
    // Of the specification's proofs over this payload, the one made under
    // the empty ML-DSA context is the only one a review accepts.
    for index in [0, 6, 7, 11, 15] {
        assert_eq!(cases[index]["payload"], cases[0]["payload"]);
        let proof = hex::decode(cases[index]["signature"].as_str().unwrap()).unwrap();
        assert_eq!(surface.verify(&payload, &proof), index == 15);
        assert_eq!(
            VerifiedSigner::verify(&ReviewCrypto, key.did().digest(), &payload, &proof).is_some(),
            index == 15
        );
    }
    for kind in ["bindingStatements", "replacementStatements"] {
        let statement = &corpus[kind][0];
        let bytes = hex::decode(statement["bytes"].as_str().unwrap()).unwrap();
        let proof = hex::decode(statement["signature"].as_str().unwrap()).unwrap();
        assert!(!surface.verify(&bytes, &proof));
        assert!(key.try_sign(&bytes).is_err());
    }
}

#[test]
fn t_ident_13_succession_signer_requires_the_entire_principal_proof() {
    use commonfabric_core_ir::plan::{PlanHash, Succession};
    use commonfabric_core_kernel::trusted::VerifiedSigner;
    use commonfabric_core_server::plans::ReviewCrypto;
    let key = vector_key();
    let signer = key.did().digest();
    let claim = Succession {
        lineage: LineageId([1; 32]),
        predecessor_plan_hash: PlanHash([2; 32]),
        successor_plan_hash: PlanHash([3; 32]),
        bundle_hash: None,
        signer,
    };
    let bytes = claim.signing_bytes().unwrap();
    let proof = key.try_sign(&bytes).unwrap();
    let verify = |proof: &[u8]| VerifiedSigner::verify(&ReviewCrypto, signer, &bytes, proof);
    assert_eq!(verify(&proof).unwrap().key(), signer);
    assert!(verify(&proof[..64]).is_none());
    let binding = hex::decode(
        vectors()["bindingStatements"][0]["signature"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(verify(&[proof.as_slice(), &binding].concat()).is_none());
    let other = SigningKey::from_seed(&[23; 32]);
    assert!(verify(&other.try_sign(&bytes).unwrap()).is_none());
}
