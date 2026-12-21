//! Records of the earlier version of a format, which a server reads from a
//! store and takes from no client (IDENT-1).
#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_identity::{
    Delegation, IdentityError, Kind, PUBLIC_KEY_LEN, Revocation, Scope, SigningKey, Target,
    releases::{SignedStatement, Statement, verify_statement},
};

/// Returns the statement `current`, which opens with `purpose`, as the
/// earlier version stored it: under `earlier`, then the signer's key and a
/// signature made in the ML-DSA context of the signer's identifier.
fn stored_earlier(key: &SigningKey, current: &[u8], purpose: &[u8], earlier: &[u8]) -> Vec<u8> {
    let statement = [earlier, current.strip_prefix(purpose).unwrap()].concat();
    let proof = key.try_sign_hybrid(&statement).unwrap();
    [&statement[..], &proof[..]].concat()
}

#[test]
fn a_stored_delegation_of_the_earlier_version_verifies_and_keeps_its_bytes() {
    let issuer = SigningKey::from_seed(&[1; 32]);
    let device = SigningKey::from_seed(&[2; 32]);
    let link = Delegation::issue(
        &issuer,
        device.did().clone(),
        Kind::Represents,
        Scope::ALL,
        10,
        Some(20),
    )
    .unwrap();
    let statement = link.signing_bytes().unwrap();
    let bytes = stored_earlier(
        &issuer,
        &statement,
        b"cf-row/delegation-v2\0",
        b"cf-row/delegation\0",
    );
    // A reader of what a client presents takes the current form alone.
    assert!(Delegation::decode(&bytes).is_err());

    let read = Delegation::decode_stored(&bytes).unwrap();
    assert!(read.is_earlier());
    assert_eq!(
        (read.id, &read.issuer, &read.delegate, read.expires),
        (link.id, &link.issuer, &link.delegate, Some(20))
    );
    read.verify(15).unwrap();
    assert!(read.verify(20).is_err());
    assert_eq!(read.encode().unwrap(), bytes);
    // It has no encoding for an `open`, which carries the current form.
    assert!(read.encode_detached().is_err());

    // A changed signature, and the same statement signed by another key.
    let mut changed = bytes.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert_eq!(
        Delegation::decode_stored(&changed).unwrap().verify(15),
        Err(IdentityError::InvalidSignature)
    );
    let other = stored_earlier(
        &device,
        &statement,
        b"cf-row/delegation-v2\0",
        b"cf-row/delegation\0",
    );
    assert_eq!(
        Delegation::decode_stored(&other).unwrap().verify(15),
        Err(IdentityError::KeyMismatch)
    );
    // A signature made the current way does not verify in the earlier layout.
    let mixed = [
        &bytes[..bytes.len() - link.signature.len()],
        &link.signature[..],
    ]
    .concat();
    assert_eq!(
        Delegation::decode_stored(&mixed).unwrap().verify(15),
        Err(IdentityError::InvalidSignature)
    );
    // A record cut short is no record.
    assert!(Delegation::decode_stored(&bytes[..bytes.len() - 1]).is_err());
    assert!(Delegation::decode_stored(&bytes[..PUBLIC_KEY_LEN]).is_err());

    // The same reader takes the current form, and writes it back as it is.
    let current = link.encode().unwrap();
    let again = Delegation::decode_stored(&current).unwrap();
    assert!(!again.is_earlier());
    again.verify(15).unwrap();
    assert_eq!(again.encode().unwrap(), current);
}

#[test]
fn a_stored_revocation_of_the_earlier_version_verifies_and_keeps_its_bytes() {
    let issuer = SigningKey::from_seed(&[1; 32]);
    let device = SigningKey::from_seed(&[2; 32]);
    let record = Revocation::sign(
        &issuer,
        issuer.did().clone(),
        Target::Delegate(device.did().clone()),
    )
    .unwrap();
    let bytes = stored_earlier(
        &issuer,
        &record.signing_bytes(),
        b"cf-row/revocation-v2\0",
        b"cf-row/revocation\0",
    );
    assert!(Revocation::decode(&bytes).is_err());

    let read = Revocation::decode_stored(&bytes).unwrap();
    assert_eq!(
        (&read.issuer, &read.target),
        (&record.issuer, &record.target)
    );
    read.verify(&[], 0, |_| false).unwrap();
    assert_eq!(read.encode().unwrap(), bytes);

    let mut changed = bytes.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(
        Revocation::decode_stored(&changed)
            .unwrap()
            .verify(&[], 0, |_| false)
            .is_err()
    );
    let current = record.encode().unwrap();
    let again = Revocation::decode_stored(&current).unwrap();
    again.verify(&[], 0, |_| false).unwrap();
    assert_eq!(again.encode().unwrap(), current);
}

#[test]
fn a_stored_release_statement_of_the_earlier_version_verifies_and_keeps_its_bytes() {
    #[derive(serde::Deserialize)]
    struct Corpus {
        records: std::collections::BTreeMap<String, Record>,
    }
    #[derive(serde::Deserialize)]
    struct Record {
        bytes: String,
        seed: u8,
    }
    let corpus: Corpus = serde_json::from_str(include_str!("vectors/releases.json")).unwrap();
    for id in ["first", "upgrade"] {
        let record = &corpus.records[id];
        let current = SignedStatement::decode(&hex::decode(&record.bytes).unwrap()).unwrap();
        let expected = match &current.statement {
            Statement::Upgrade(u) => u.server.clone(),
            Statement::Publication(p) => p.publisher.clone(),
        };
        let key = SigningKey::from_seed(&[record.seed; 32]);
        let bytes = stored_earlier(
            &key,
            &current.statement.signing_bytes().unwrap(),
            b"cf-row/follow-v2\0",
            b"cf-row/follow\0",
        );
        assert!(SignedStatement::decode(&bytes).is_err(), "{id}");

        let read = SignedStatement::decode_stored(&bytes).unwrap();
        assert!(read.is_earlier(), "{id}");
        assert!(read.statement == current.statement, "{id}");
        verify_statement(&read, None, &expected, 10).unwrap();
        assert_eq!(read.encode().unwrap(), bytes, "{id}");
        // The digest that names the record is the digest of its own bytes.
        assert_ne!(read.digest().unwrap(), current.digest().unwrap(), "{id}");

        let mut changed = bytes.clone();
        *changed.last_mut().unwrap() ^= 1;
        let changed = SignedStatement::decode_stored(&changed).unwrap();
        assert!(
            verify_statement(&changed, None, &expected, 10).is_err(),
            "{id}"
        );
    }
}
