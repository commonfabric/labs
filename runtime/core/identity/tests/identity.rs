//! Exercises the public signing and identifier boundaries independently of
//! the shared vectors, including the core's size limits and DID cost.

use commonfabric_core_identity::{
    DID_LEN, IdentityError, MAX_DELEGATION_CHAIN_LEN, MIN_FOUR_DELEGATION_OPEN_BYTES, MlDsaDid,
    PRINCIPAL_SIGNATURE_LEN, PUBLIC_KEY_LEN, SIGNATURE_LEN, SigningKey, derive_child_seed,
    derive_secret, did_from_public_key, did_peer2, parse_mldsa65_did,
    sign_as_principal_deterministic, verify_principal_signature,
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
    use commonfabric_core_identity::sign_as_principal;

    let key = SigningKey::generate().unwrap();
    let payload = b"open\0\xff";
    let first = sign_as_principal(&key, payload);
    let second = key.try_sign(payload).unwrap();
    assert_ne!(first, second);
    for proof in [first, second] {
        let verified = verify_principal_signature(key.did().as_str(), payload, &proof).unwrap();
        assert_eq!(&verified, key.principal_key().public_key());
    }
}

#[test]
fn deterministic_proofs_bind_the_key_payload_and_exact_length() {
    let key = SigningKey::from_seed(&[1; 32]);
    let did = key.did().as_str();
    let proof = sign_as_principal_deterministic(&key, b"");
    assert_eq!(proof, sign_as_principal_deterministic(&key, b""));
    assert_eq!(
        verify_principal_signature(did, b"", &proof),
        Ok(*key.public_key())
    );
    assert_eq!(
        verify_principal_signature(did, b"x", &proof),
        Err(IdentityError::InvalidSignature)
    );
    let mut changed = proof;
    changed[0] ^= 1;
    assert_eq!(
        verify_principal_signature(did, b"", &changed),
        Err(IdentityError::KeyMismatch)
    );
    for len in [0, 64, PUBLIC_KEY_LEN, SIGNATURE_LEN, 5260, 5262, 5325] {
        let mut resized = proof.to_vec();
        resized.resize(len, 0);
        assert_eq!(
            verify_principal_signature(did, b"", &resized),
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
    let proof = [key.public_key().as_slice(), &signature].concat();
    assert_eq!(
        verify_principal_signature(key.did().as_str(), b"open", &proof),
        Err(IdentityError::InvalidSignature)
    );
    assert_eq!(
        verify_principal_signature(other.did().as_str(), b"open", &proof),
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
    let proof = key.try_sign_with_rng(b"open", &mut rng).unwrap();
    assert_ne!(proof, key.try_sign_deterministic(b"open").unwrap());
    assert_eq!(
        verify_principal_signature(key.did().as_str(), b"open", &proof),
        Ok(*key.public_key())
    );
    assert_eq!(
        key.try_sign_with_rng(b"open", &mut rng),
        Err(IdentityError::RandomnessUnavailable)
    );
}
