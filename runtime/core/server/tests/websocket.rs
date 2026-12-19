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
        // A vector holds a key and then a signature, where one holds both.
        let proof = hex::decode(cases[index]["signature"].as_str().unwrap()).unwrap();
        let (held, signature) = proof.split_at(proof.len().min(1952));
        assert_eq!(
            surface.verify(&payload, &[signature, held].concat()),
            index == 15
        );
        assert_eq!(
            VerifiedSigner::verify(&ReviewCrypto, key.did().digest(), held, &payload, signature)
                .is_some(),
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
fn t_ident_13_succession_signer_requires_its_own_key_and_signature() {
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
    let signature = key.try_sign_bare(&bytes).unwrap();
    let verify = |public: &[u8], signature: &[u8]| {
        VerifiedSigner::verify(&ReviewCrypto, signer, public, &bytes, signature)
    };
    assert_eq!(verify(key.public_key(), &signature).unwrap().key(), signer);
    assert!(verify(key.public_key(), &signature[..64]).is_none());
    assert!(verify(&[], &signature).is_none());
    let other = SigningKey::from_seed(&[23; 32]);
    let foreign = other.try_sign_bare(&bytes).unwrap();
    assert!(verify(other.public_key(), &foreign).is_none());
    assert!(verify(key.public_key(), &foreign).is_none());
    assert!(verify(other.public_key(), &signature).is_none());
}
