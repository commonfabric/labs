//! Checks the shared hybrid identity corpus under the core's D30 policy.

use commonfabric_core_identity::{
    IdentityError, MlDsa65Did, PRINCIPAL_SIGNATURE_LEN, PUBLIC_KEY_LEN, PublicKey, SIGNATURE_LEN,
    SigningKey, derive_child_seed, derive_secret, derive_xi, did_from_public_key, did_peer2,
    parse_mldsa65_did, verify_cose, verify_hybrid_signature, verify_sign1, verify_signature,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};

const FIXTURE: &[u8] = include_bytes!("vectors/hybrid-identity.json");

/// Verifies a vector's proof, a key and then a signature, as this runtime
/// verifies its own statements: under the empty context, with the key taken
/// apart from the signature and checked against the signer's identifier.
fn verify_apart(did: &str, payload: &[u8], proof: &[u8]) -> Result<PublicKey, IdentityError> {
    parse_mldsa65_did(did)?;
    let proof: &[u8; PRINCIPAL_SIGNATURE_LEN] =
        proof.try_into().map_err(|_| IdentityError::InvalidLength)?;
    let (key, signature) = proof.split_at(PUBLIC_KEY_LEN);
    let key: PublicKey = key.try_into().unwrap();
    if did_from_public_key(&key).as_str() != did {
        return Err(IdentityError::KeyMismatch);
    }
    verify_signature(&key, payload, signature)?;
    Ok(key)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Vectors {
    seeds: [Seed; 2],
    signatures: [Signature; 16],
    binding_statements: [Statement; 1],
    replacement_statements: [Statement; 1],
    ucan_varsig_header: String,
    cf1_proof_kind: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Seed {
    seed: String,
    mldsa65_xi: String,
    public_key: String,
    did_peer2: String,
    mldsa65_did: String,
    ed25519_did: String,
    child: Child,
    secret: Secret,
}

#[derive(Deserialize)]
struct Child {
    name: String,
    seed: String,
}

#[derive(Deserialize)]
struct Secret {
    label: String,
    value: String,
}

#[derive(Deserialize)]
struct Signature {
    comment: String,
    principal: String,
    proof: Option<String>,
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
struct Statement {
    legacy: String,
    bytes: String,
    signature: String,
}

fn vectors() -> Vectors {
    serde_json::from_slice(FIXTURE).unwrap()
}

fn signer(seed: &Seed) -> SigningKey {
    SigningKey::from_seed(&hex::decode(&seed.seed).unwrap().try_into().unwrap())
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn matches_the_typescript_fixture_when_present() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../base/identity/test/vectors/hybrid-identity.json");
    if path.try_exists().unwrap() {
        assert_eq!(std::fs::read(path).unwrap(), FIXTURE);
    }
}

#[test]
fn derives_both_keys_identifiers_children_and_secrets() {
    let corpus = vectors();
    let header = hex::decode(corpus.ucan_varsig_header).unwrap();
    for case in corpus.seeds {
        let seed = hex::decode(&case.seed).unwrap().try_into().unwrap();
        assert_eq!(hex::encode(derive_xi(&seed)), case.mldsa65_xi);
        assert_eq!(
            hex::encode(derive_child_seed(&seed, &case.child.name)),
            case.child.seed
        );
        assert_eq!(
            hex::encode(derive_secret(&seed, &case.secret.label)),
            case.secret.value
        );

        let key = SigningKey::from_seed(&seed);
        assert_eq!(hex::encode(key.public_key()), case.public_key);
        assert_eq!(did_peer2(key.public_key()), case.did_peer2);
        let tagged = bs58::decode(case.did_peer2.strip_prefix("did:peer:2.Vz").unwrap())
            .into_vec()
            .unwrap();
        assert_eq!(&tagged[..2], &header[2..4]);
        assert_eq!(&tagged[2..], key.public_key());
        assert_eq!(key.did().as_str(), case.mldsa65_did);
        let digest = Sha256::digest(case.did_peer2.strip_prefix("did:peer:2").unwrap());
        assert_eq!(
            parse_mldsa65_did(&case.mldsa65_did).unwrap(),
            <[u8; 32]>::from(digest)
        );
        assert_eq!(case.mldsa65_did.parse::<MlDsa65Did>().unwrap(), *key.did());

        // Both space and principal inputs use the same canonical parser.
        for refused in [&case.ed25519_did, &case.did_peer2] {
            assert_eq!(parse_mldsa65_did(refused), Err(IdentityError::InvalidDid));
            assert_eq!(
                refused.parse::<MlDsa65Did>(),
                Err(IdentityError::InvalidDid)
            );
        }
    }
}

#[test]
fn accepts_only_the_mldsa65_proof_and_reproduces_it_byte_for_byte() {
    let corpus = vectors();
    let key = signer(&corpus.seeds[0]);
    assert_eq!(corpus.cf1_proof_kind, "mldsa65");
    let mut accepted = 0;
    let mut accepted_empty = 0;
    for case in corpus.signatures {
        let payload = hex::decode(case.payload).unwrap();
        let proof = hex::decode(case.signature).unwrap();
        // The specification signs in the context of the signer's DID. This
        // runtime signs its own statements under the empty context, so it
        // accepts the one proof the specification lists as made that way.
        let result = verify_hybrid_signature(&case.principal, &payload, &proof);
        let own = key
            .try_sign_deterministic(&payload)
            .is_ok_and(|signature| proof == [key.public_key().as_slice(), &signature].concat());
        assert_eq!(
            verify_apart(&case.principal, &payload, &proof).is_ok(),
            own,
            "{}",
            case.comment
        );
        accepted_empty += usize::from(own);
        if case.proof.as_deref() == Some(&corpus.cf1_proof_kind) {
            assert_eq!(result, Ok(*key.public_key()), "{}", case.comment);
            assert_eq!(
                key.try_sign_hybrid_deterministic(&payload)
                    .unwrap()
                    .as_slice(),
                proof
            );
            accepted += 1;
        } else {
            assert!(result.is_err(), "{}", case.comment);
            // Exercise the length and context checks even when a legacy DID
            // would already have stopped verification.
            if case.principal.starts_with("did:key:") {
                let err = if proof.len() == PRINCIPAL_SIGNATURE_LEN {
                    IdentityError::InvalidSignature
                } else {
                    IdentityError::InvalidLength
                };
                assert_eq!(
                    verify_apart(key.did().as_str(), &payload, &proof),
                    Err(err),
                    "{}",
                    case.comment
                );
                if case.proof.as_deref() == Some("bound") {
                    assert_eq!(proof.len(), 5325);
                    assert_eq!(&proof[..PUBLIC_KEY_LEN], key.public_key());
                    assert_eq!(
                        verify_apart(
                            key.did().as_str(),
                            &payload,
                            &proof[..PRINCIPAL_SIGNATURE_LEN]
                        ),
                        Err(IdentityError::InvalidSignature)
                    );
                }
            }
        }
    }
    assert_eq!((accepted, accepted_empty), (1, 1));
}

#[test]
fn refuses_binding_and_replacement_statements() {
    let corpus = vectors();
    let key = signer(&corpus.seeds[0]);
    for case in corpus
        .binding_statements
        .into_iter()
        .chain(corpus.replacement_statements)
    {
        let payload = hex::decode(case.bytes).unwrap();
        let proof = hex::decode(case.signature).unwrap();
        assert_eq!(
            verify_hybrid_signature(&case.legacy, &payload, &proof),
            Err(IdentityError::InvalidDid)
        );
        assert_eq!(
            verify_hybrid_signature(key.did().as_str(), &payload, &proof),
            Err(IdentityError::InvalidLength)
        );
        assert_eq!(
            verify_signature(key.public_key(), &payload, &proof),
            Err(IdentityError::UnsupportedStatement)
        );
        assert_eq!(
            key.try_sign_deterministic(&payload),
            Err(IdentityError::UnsupportedStatement)
        );
        assert_eq!(
            verify_hybrid_signature(key.did().as_str(), &payload, &[0; PRINCIPAL_SIGNATURE_LEN]),
            Err(IdentityError::UnsupportedStatement)
        );
        assert_eq!(
            verify_signature(key.public_key(), &payload, &[0; SIGNATURE_LEN]),
            Err(IdentityError::UnsupportedStatement)
        );
        // The `Sig_structure` around a statement does not take it out of
        // the reserved namespace.
        #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
        {
            assert_eq!(
                key.try_sign_cose(&payload),
                Err(IdentityError::UnsupportedStatement)
            );
            assert_eq!(
                key.try_sign1(&payload),
                Err(IdentityError::UnsupportedStatement)
            );
        }
        assert_eq!(
            verify_cose(key.public_key(), &payload, &[0; SIGNATURE_LEN]),
            Err(IdentityError::UnsupportedStatement)
        );
        assert_eq!(
            verify_sign1(
                key.public_key(),
                &payload,
                &commonfabric_core_identity::cose::sign1(&[0; SIGNATURE_LEN]),
            ),
            Err(IdentityError::UnsupportedStatement)
        );
    }
}
