#![cfg(not(target_arch = "wasm32"))]
use commonfabric_core_identity::SigningKey;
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
fn t_ident_13_review_takes_the_empty_context_and_refuses_the_reserved_namespace() {
    use commonfabric_core_exec::label_test::Authenticate;
    use commonfabric_core_kernel::trusted::SessionCrypto;
    use commonfabric_core_server::plans::ReviewCrypto;
    use commonfabric_core_server::{
        auth::{parse_did, space_digest},
        plans::ReviewedSurface,
    };

    let corpus = vectors();
    let key = vector_key();
    let surface = ReviewedSurface(key.did().clone());
    // The identifier of an Ed25519 key, which names no principal (D30).
    let legacy = "did:key:z6MkgwKKVdGMXumSZmYtVmW65DwSoTNs8wRyMp87b9KaLskx";
    assert!(parse_did(legacy).is_none());
    assert!(space_digest(legacy).is_none());
    assert_eq!(space_digest(key.did().as_str()), Some(key.did().digest()));
    let cases = &corpus["signatures"];
    let payload = hex::decode(cases[0]["payload"].as_str().unwrap()).unwrap();
    use commonfabric_core_identity::cose;
    // A review's evidence is a `COSE_Sign1` over the payload and then the
    // key, where the two have their lengths.
    let evidence = |signature: &[u8], held: &[u8]| match (signature.try_into(), held.try_into()) {
        (Ok(signature), Ok(held)) => cose::evidence(signature, held),
        _ => [signature, held].concat(),
    };
    // Of the specification's proofs over this payload, the one made under
    // the empty ML-DSA context is the only one that verifies. A review
    // accepts none of them, because each covers the payload itself and a
    // review's signature covers the `Sig_structure`.
    for index in [0, 6, 7] {
        assert_eq!(cases[index]["payload"], cases[0]["payload"]);
        // A vector holds a key and then a signature, where one holds both.
        let proof = hex::decode(cases[index]["signature"].as_str().unwrap()).unwrap();
        let (held, signature) = proof.split_at(proof.len().min(1952));
        assert!(!surface.verify(&payload, &evidence(signature, held)));
        assert!(!surface.verify(&payload, &[signature, held].concat()));
        assert_eq!(
            ReviewCrypto.verify_principal(&key.did().digest(), held, &payload, signature),
            index == 7
        );
    }
    let signed = cose::to_be_signed(&payload);
    assert!(surface.verify(
        &payload,
        &evidence(&key.try_sign(&signed).unwrap(), key.public_key())
    ));
    // The same statement signed in the context of the signer's identifier.
    assert!(!surface.verify(
        &payload,
        &evidence(
            &key.try_sign_hybrid(&signed).unwrap()[1952..],
            key.public_key()
        )
    ));
    let reserved = cases
        .as_array()
        .unwrap()
        .iter()
        .find(|case| {
            case["payload"]
                .as_str()
                .unwrap()
                .starts_with(&hex::encode("commonfabric/identity/"))
        })
        .unwrap();
    let bytes = hex::decode(reserved["payload"].as_str().unwrap()).unwrap();
    let proof = hex::decode(reserved["signature"].as_str().unwrap()).unwrap();
    assert!(bytes.starts_with(b"commonfabric/identity/"));
    assert!(!surface.verify(&bytes, &evidence(&proof[1952..], &proof[..1952])));
    assert!(key.try_sign(&bytes).is_err());
}
