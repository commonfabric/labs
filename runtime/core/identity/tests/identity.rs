//! Exercises the public signing and identifier boundaries independently of
//! the shared vectors, including the core's size limits and DID cost.

use commonfabric_core_identity::{
    DID_LEN, IdentityError, MAX_DELEGATION_CHAIN_LEN, MIN_FOUR_DELEGATION_OPEN_BYTES, MlDsaDid,
    PRINCIPAL_SIGNATURE_LEN, PUBLIC_KEY_LEN, SIGNATURE_LEN, SigningKey, derive_child_seed,
    derive_secret, did_from_public_key, did_peer2, parse_mldsa65_did, verify_hybrid_signature,
    verify_signature,
};

#[test]
fn four_delegations_and_open_fit_the_wire_budget() {
    assert_eq!(
        (PUBLIC_KEY_LEN, SIGNATURE_LEN, PRINCIPAL_SIGNATURE_LEN),
        (1952, 3309, 5261)
    );
    assert_eq!((DID_LEN, MAX_DELEGATION_CHAIN_LEN), (57, 4));
    assert_eq!(MIN_FOUR_DELEGATION_OPEN_BYTES, 65_536);
}

#[test]
fn names_and_labels_keep_their_exact_utf8_bytes_and_separate_domains() {
    let seed = [42; 32];
    let name = "café🧵";
    assert_ne!(derive_child_seed(&seed, name), derive_secret(&seed, name));
    assert_ne!(
        derive_child_seed(&seed, name),
        derive_child_seed(&seed, "cafe\u{301}🧵")
    );
    assert_ne!(
        derive_secret(&seed, name),
        derive_secret(&seed, "cafe\u{301}🧵")
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn default_signatures_use_fresh_randomness_and_verify() {
    let key = SigningKey::generate().unwrap();
    let payload = b"open\0\xff";
    let first = key.try_sign(payload).unwrap();
    let second = key.try_sign(payload).unwrap();
    assert_ne!(first, second);
    for signature in [first, second] {
        assert_eq!(
            verify_signature(key.public_key(), payload, &signature).as_ref(),
            Ok(key.did())
        );
    }
}

#[test]
fn deterministic_signatures_bind_the_key_payload_and_exact_length() {
    let key = SigningKey::from_seed(&[1; 32]);
    let public = key.public_key();
    let signature = key.try_sign_deterministic(b"").unwrap();
    assert_eq!(signature, key.try_sign_deterministic(b"").unwrap());
    assert_eq!(
        verify_signature(public, b"", &signature).as_ref(),
        Ok(key.did())
    );
    assert_eq!(
        verify_signature(public, b"x", &signature),
        Err(IdentityError::InvalidSignature)
    );
    let mut changed = signature;
    changed[0] ^= 1;
    assert_eq!(
        verify_signature(public, b"", &changed),
        Err(IdentityError::InvalidSignature)
    );
    // The signature verifies with the key that made it and no other.
    let other = SigningKey::from_seed(&[2; 32]);
    assert_eq!(
        verify_signature(other.public_key(), b"", &signature),
        Err(IdentityError::InvalidSignature)
    );
    // A key ahead of the signature is not a signature.
    for len in [
        0,
        64,
        PUBLIC_KEY_LEN,
        SIGNATURE_LEN - 1,
        SIGNATURE_LEN + 1,
        PRINCIPAL_SIGNATURE_LEN,
        5325,
    ] {
        let mut resized = signature.to_vec();
        resized.resize(len, 0);
        assert_eq!(
            verify_signature(public, b"", &resized),
            Err(IdentityError::InvalidLength)
        );
    }
}

#[test]
fn refuses_noncanonical_text_and_wrong_multihashes() {
    let did = did_from_public_key(&[0; PUBLIC_KEY_LEN]);
    let text = did.as_str();
    let suffix = text.strip_prefix("did:peer:3z").unwrap();
    let bad_hash = |header: [u8; 2]| {
        let bytes = [&header[..], &did.digest()].concat();
        format!("did:peer:3z{}", bs58::encode(bytes).into_string())
    };
    for bad in [
        format!("did:peer:3z1{suffix}"),
        format!("did:peer:3zQm{}", "1".repeat(44)),
        format!("did:peer:3zQm{}", "z".repeat(44)),
        format!("{}0", &text[..56]),
        format!("{}é", &text[..55]),
        format!("{text}\n"),
        text[..56].to_owned(),
        text.replace("3z", "3Z"),
        bad_hash([0x13, 0x20]),
        bad_hash([0x12, 0x21]),
    ] {
        assert_eq!(
            bad.parse::<MlDsaDid>(),
            Err(IdentityError::InvalidDid),
            "{bad}"
        );
        assert_eq!(parse_mldsa65_did(&bad), Err(IdentityError::InvalidDid));
    }
}

#[test]
fn base58_blocks_preserve_internal_and_trailing_zero_digits() {
    use num_bigint::BigUint;

    // A multiple of 58^36 ends in four all-zero leaf blocks.
    let lower = BigUint::from(0x9124_u16) << (8 * PUBLIC_KEY_LEN);
    let block = BigUint::from(58_u8).pow(36);
    let padded = ((&lower / &block + 1_u32) * block).to_bytes_be();
    let trailing_zeros = padded[2..].try_into().unwrap();
    for key in [[0; PUBLIC_KEY_LEN], [255; PUBLIC_KEY_LEN], trailing_zeros] {
        let tagged = [&[0x91, 0x24][..], &key].concat();
        let expected = format!("did:peer:2.Vz{}", bs58::encode(tagged).into_string());
        assert_eq!(did_peer2(&key), expected);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn did_from_public_key_stays_below_one_millisecond_in_release() {
    use std::{
        hint::black_box,
        time::{Duration, Instant},
    };

    let mut key = [73; PUBLIC_KEY_LEN];
    let count = 100;
    let start = Instant::now();
    for i in 0..count {
        key[..4].copy_from_slice(&u32::to_be_bytes(i));
        black_box(did_from_public_key(black_box(&key)));
    }
    let mean = start.elapsed() / count;
    eprintln!("Mean time per DID over {count} keys was {mean:?}");
    if !cfg!(debug_assertions) {
        assert!(mean < Duration::from_millis(1), "{mean:?}");
    }
}

#[test]
fn same_key_signing_as_another_peer_is_refused() {
    use commonfabric_core_identity::derive_xi;
    use fips204::{
        ml_dsa_65,
        traits::{KeyGen, Signer},
    };

    let seed = [21; 32];
    let key = SigningKey::from_seed(&seed);
    let other = SigningKey::from_seed(&[22; 32]);
    let (_, private) = ml_dsa_65::KG::keygen_from_seed(&derive_xi(&seed));
    let signature = private
        .try_sign_with_seed(&[0; 32], b"open", other.did().as_str().as_bytes())
        .unwrap();
    assert_eq!(
        verify_signature(key.public_key(), b"open", &signature),
        Err(IdentityError::InvalidSignature)
    );
    // The old style signs in the context of the signer's own identifier.
    let proof = [key.public_key().as_slice(), &signature].concat();
    assert_eq!(
        verify_hybrid_signature(key.did().as_str(), b"open", &proof),
        Err(IdentityError::InvalidSignature)
    );
    assert_eq!(
        verify_hybrid_signature(other.did().as_str(), b"open", &proof),
        Err(IdentityError::KeyMismatch)
    );
}

#[test]
fn host_randomness_is_used_and_failure_never_falls_back_to_deterministic() {
    // One fixed draw followed by a host failure exercises both outcomes
    // in the import-free Wasm runner.
    struct OneDraw(bool);

    impl fips204::CryptoRng for OneDraw {}

    impl fips204::RngCore for OneDraw {
        fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), fips204::RngError> {
            if self.0 {
                return Err(std::num::NonZeroU32::MAX.into());
            }
            self.0 = true;
            dest.fill(17);
            Ok(())
        }

        fn next_u32(&mut self) -> u32 {
            unreachable!()
        }
        fn next_u64(&mut self) -> u64 {
            unreachable!()
        }
        fn fill_bytes(&mut self, _: &mut [u8]) {
            unreachable!()
        }
    }

    let mut rng = OneDraw(false);
    let key = SigningKey::from_seed(&[13; 32]);
    let signature = key.try_sign_with_rng(b"open", &mut rng).unwrap();
    assert_ne!(signature, key.try_sign_deterministic(b"open").unwrap());
    assert_eq!(
        verify_signature(key.public_key(), b"open", &signature).as_ref(),
        Ok(key.did())
    );
    assert_eq!(
        key.try_sign_with_rng(b"open", &mut rng),
        Err(IdentityError::RandomnessUnavailable)
    );
}

#[test]
fn a_key_thumbprint_is_the_digest_of_the_cose_key_that_the_shared_vector_names() {
    use sha2::{Digest, Sha256};
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("../../abi/vectors/open.json")).unwrap();
    let seed: [u8; 32] = hex::decode(vectors["seed"].as_str().unwrap())
        .unwrap()
        .try_into()
        .unwrap();
    let key = SigningKey::from_seed(&seed);
    let thumbprint = commonfabric_core_identity::key_thumbprint(key.public_key());
    assert_eq!(hex::encode(thumbprint), vectors["thumbprint"]);
    // The key type `AKP`, the algorithm ML-DSA-65 and the public key, in the
    // order the deterministic encoding gives them.
    let cose_key = [
        &hex::decode("a30107033830205907a0").unwrap()[..],
        key.public_key(),
    ]
    .concat();
    assert_eq!(thumbprint[..], Sha256::digest(cose_key)[..]);
    // The principal's identifier is a different digest of the same key.
    assert_ne!(thumbprint, key.did().digest());
}

/// RFC 9964 gives a key, its thumbprint as the key's `kid`, and a signature
/// that key made for a `COSE_Sign1`.
#[test]
fn a_key_thumbprint_and_a_signature_match_the_example_of_rfc_9964() {
    let example: serde_json::Value =
        serde_json::from_str(include_str!("vectors/rfc9964.json")).unwrap();
    let bytes = |name: &str| hex::decode(example[name].as_str().unwrap()).unwrap();
    let key: [u8; PUBLIC_KEY_LEN] = bytes("rawPublicKey").try_into().unwrap();
    let thumbprint = commonfabric_core_identity::key_thumbprint(&key);
    assert_eq!(thumbprint[..], bytes("thumbprint"));
    // The example's `COSE_Key` is a map of five members: the `kid`, the three
    // that the thumbprint covers, and the seed.
    let cose_key = bytes("key");
    assert_eq!(cose_key[..4], [0xa5, 0x02, 0x58, 0x20]);
    assert_eq!(cose_key[4..36], thumbprint);
    let covered = commonfabric_core_identity::cose::cose_key(&key);
    assert_eq!(covered[0], 0xa3);
    assert_eq!(covered[1..], cose_key[36..][..covered.len() - 1]);
    // The signature covers a `Sig_structure`, under the empty context.
    let signer = verify_signature(&key, &bytes("rawToBeSigned"), &bytes("rawSignature")).unwrap();
    assert_eq!(signer, did_from_public_key(&key));
    assert!(verify_signature(&key, &bytes("rawToBeSigned")[1..], &bytes("rawSignature")).is_err());
}

/// RFC 9964 gives the same key as a JSON Web Key whose `kid` is its JWK
/// Thumbprint, and a JSON Web Signature that key made.
#[test]
fn a_json_web_key_and_signature_match_the_example_of_rfc_9964() {
    use commonfabric_core_identity::jose;
    use sha2::{Digest, Sha256};
    let example: serde_json::Value =
        serde_json::from_str(include_str!("vectors/rfc9964-jose.json")).unwrap();
    let cose: serde_json::Value =
        serde_json::from_str(include_str!("vectors/rfc9964.json")).unwrap();
    let member = |name: &str| example["jwk"][name].as_str().unwrap();
    assert_eq!(
        (member("kty"), member("alg")),
        (jose::KEY_TYPE, jose::ALGORITHM)
    );
    let key: [u8; PUBLIC_KEY_LEN] = jose::read_base64url(member("pub"))
        .unwrap()
        .try_into()
        .unwrap();
    assert_eq!(hex::encode(key), cose["rawPublicKey"].as_str().unwrap());
    assert_eq!(jose::base64url(&key), member("pub"));
    // The thumbprint covers the required members, in the order of their
    // names (RFC 7638).
    let required = format!(
        r#"{{"alg":"{}","kty":"{}","pub":"{}"}}"#,
        jose::ALGORITHM,
        jose::KEY_TYPE,
        jose::base64url(&key)
    );
    assert_eq!(jose::base64url(&Sha256::digest(required)), member("kid"));
    // The signature covers the first two parts of the compact serialization,
    // under the empty context.
    let (signed, signature) = example["jws"].as_str().unwrap().rsplit_once('.').unwrap();
    let (header, payload) = signed.split_once('.').unwrap();
    assert_eq!(
        jose::read_base64url(header).unwrap(),
        format!(r#"{{"alg":"ML-DSA-65","kid":"{}"}}"#, member("kid")).into_bytes()
    );
    let raw = jose::read_base64url(signature).unwrap();
    assert_eq!(
        verify_signature(&key, signed.as_bytes(), &raw),
        Ok(did_from_public_key(&key))
    );
    assert!(verify_signature(&key, &signed.as_bytes()[1..], &raw).is_err());
    // A document of the runtime signs the same input under a header that
    // holds the algorithm alone, so it reads no header that names a `kid`.
    let payload_bytes = jose::read_base64url(payload).unwrap();
    assert_eq!(
        jose::to_be_signed(&payload_bytes),
        format!("{}.{payload}", jose::PROTECTED).into_bytes()
    );
    let read = jose::Jws {
        protected: header,
        key_type: member("kty"),
        algorithm: member("alg"),
        public_key: member("pub"),
        signature,
    };
    assert_eq!(
        read.verify(&payload_bytes),
        Err(IdentityError::UnsupportedAlgorithm)
    );
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_json_web_signature_verifies_only_as_it_was_written() {
    use commonfabric_core_identity::jose::{self, Jws};
    let key = SigningKey::from_seed(&[7; 32]);
    let public_key = jose::base64url(key.public_key());
    let signature = jose::sign(&key, b"statement").unwrap();
    assert_eq!((public_key.len(), signature.len()), (2603, 4412));
    let jws = Jws {
        protected: jose::PROTECTED,
        key_type: jose::KEY_TYPE,
        algorithm: jose::ALGORITHM,
        public_key: &public_key,
        signature: &signature,
    };
    assert_eq!(jws.verify(b"statement"), Ok(key.did().clone()));
    assert_eq!(jws.verify(b"another"), Err(IdentityError::InvalidSignature));
    // The signature covers the signing input, and not the payload alone.
    let raw = jose::read_base64url(&signature).unwrap();
    assert!(verify_signature(key.public_key(), b"statement", &raw).is_err());
    let other = jose::base64url(SigningKey::from_seed(&[8; 32]).public_key());
    assert_eq!(
        Jws {
            public_key: &other,
            ..jws
        }
        .verify(b"statement"),
        Err(IdentityError::InvalidSignature)
    );
    // A header or a key that names another algorithm.
    for changed in [
        Jws {
            protected: "eyJhbGciOiJNTC1EU0EtODcifQ",
            ..jws
        },
        Jws {
            protected: "",
            ..jws
        },
        Jws {
            algorithm: "ML-DSA-87",
            ..jws
        },
        Jws {
            key_type: "OKP",
            ..jws
        },
    ] {
        assert_eq!(
            changed.verify(b"statement"),
            Err(IdentityError::UnsupportedAlgorithm)
        );
    }
    // Padding, hexadecimal, and a value of another length.
    let padded = format!("{signature}=");
    let short = &public_key[..public_key.len() - 4];
    let hex = hex::encode(key.public_key());
    for changed in [
        Jws {
            signature: &padded,
            ..jws
        },
        Jws {
            signature: &public_key,
            ..jws
        },
        Jws {
            public_key: short,
            ..jws
        },
        Jws {
            public_key: &hex,
            ..jws
        },
    ] {
        assert_eq!(
            changed.verify(b"statement"),
            Err(IdentityError::InvalidLength)
        );
    }
}
