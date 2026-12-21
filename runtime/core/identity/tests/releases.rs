//! T-FOLLOW-1 checks the row client's exact envelopes, signatures and verdicts.

use commonfabric_core_identity::{
    PUBLIC_KEY_LEN, SigningKey, cose,
    releases::{Action, SignedStatement, Statement, verify_statement},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Corpus {
    records: BTreeMap<String, Record>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct Record {
    bytes: String,
    seed: u8,
    digest: String,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    id: String,
    previous: String,
    expected: String,
    time: u64,
    change: String,
    ok: bool,
}

/// A statement whose key is not its signer's, and one whose signature was
/// made in the ML-DSA context of the signer's DID, are each refused.
#[test]
fn a_statement_is_refused_beside_another_key_or_under_the_did_context() {
    let corpus: Corpus = serde_json::from_str(include_str!("vectors/releases.json")).unwrap();
    for id in ["first", "upgrade"] {
        let record = &corpus.records[id];
        let signed = SignedStatement::decode(&hex::decode(&record.bytes).unwrap()).unwrap();
        let expected = match &signed.statement {
            Statement::Upgrade(u) => u.server.clone(),
            Statement::Publication(p) => p.publisher.clone(),
        };
        verify_statement(&signed, None, &expected, 10).unwrap();

        let mut other = signed.clone();
        *other.key = *SigningKey::from_seed(&[40; 32]).public_key();
        assert!(
            verify_statement(&other, None, &expected, 10).is_err(),
            "{id}"
        );

        let key = SigningKey::from_seed(&[record.seed; 32]);
        let mut contextual = signed.clone();
        contextual.signature = key
            .try_sign_hybrid_deterministic(&signed.statement.to_be_signed().unwrap())
            .unwrap()[PUBLIC_KEY_LEN..]
            .to_vec();
        assert!(
            verify_statement(&contextual, None, &expected, 10).is_err(),
            "{id}"
        );
    }
}

#[test]
fn t_follow_1_shared_statements() {
    let corpus: Corpus = serde_json::from_str(include_str!("vectors/releases.json")).unwrap();
    assert_eq!((corpus.records.len(), corpus.cases.len()), (24, 52));
    let mut records = BTreeMap::new();
    for (id, record) in corpus.records {
        let bytes = hex::decode(record.bytes).unwrap();
        let cose::SignedRecord {
            statement: payload,
            signature,
            key: signer,
        } = cose::SignedRecord::read(&bytes).unwrap();
        let key = SigningKey::from_seed(&[record.seed; 32]);
        assert_eq!(
            (signature, signer),
            (
                &key.try_sign_deterministic(&cose::to_be_signed(payload))
                    .unwrap(),
                key.public_key()
            ),
            "{id}"
        );
        assert_eq!(hex::encode(Sha256::digest(&bytes)), record.digest);
        if matches!(id.as_str(), "duplicate pair" | "unordered") {
            assert!(SignedStatement::decode(&bytes).is_err());
        } else {
            let s = SignedStatement::decode(&bytes).unwrap();
            assert_eq!(s.statement.signing_bytes().unwrap(), payload);
            assert_eq!(s.encode().unwrap(), bytes);
            assert_eq!(hex::encode(s.digest().unwrap()), record.digest);
        }
        records.insert(id, bytes);
    }
    let Statement::Publication(p) = SignedStatement::decode(&records["replacement"])
        .unwrap()
        .statement
    else {
        panic!("Expected publication")
    };
    let Action::Deprecate {
        replacement: Some(r),
        ..
    } = p.action
    else {
        panic!("Expected replacement")
    };
    let map = r.map.unwrap();
    assert_eq!(map.sinks, [(1, 2), (3, 4)]);
    assert_eq!(map.verbs, [(5, 8)]);
    let Statement::Upgrade(u) = SignedStatement::decode(&records["upgrade"])
        .unwrap()
        .statement
    else {
        panic!("Expected upgrade")
    };
    assert_eq!(&u.publisher, SigningKey::from_seed(&[1; 32]).did());
    assert_eq!(&u.owner, SigningKey::from_seed(&[6; 32]).did());
    assert_eq!(u.release_digest[..], Sha256::digest(&records["first"])[..]);
    assert_eq!(u.prior_plan, [16; 32]);
    assert_eq!(u.new_plan, [17; 32]);
    assert_eq!(u.reach, b"sink:1");
    assert_eq!(u.difference, b"+sink:1");
    assert_eq!(u.position, u64::MAX);
    for c in corpus.cases {
        let mut bytes = records[&c.id].clone();
        // The payload sits between the head of its byte string and the
        // head of the signature's.
        let payload = cose::SignedRecord::read(&bytes).unwrap().statement;
        let end = cose::sign1_with_len(payload.len()) - 3 - cose::SIGNATURE_BYTES;
        let start = end - payload.len();
        match c.change.as_str() {
            "" => {}
            "signature" => bytes[end + 3] ^= 1,
            "payload" => bytes[end - 1] ^= 1,
            "truncated" => {
                bytes.pop();
            }
            "trailing" => bytes.push(0),
            "tag" => bytes[start + b"cf-row/follow-v2\0".len()] = 255,
            "flag" => bytes[start + b"cf-row/follow-v2\0".len() + 1 + 114 + 32 + 8] = 2,
            _ => panic!("unknown mutation"),
        }
        let prior = (!c.previous.is_empty())
            .then(|| SignedStatement::decode(&records[&c.previous]).unwrap());
        let expected = c.expected.parse().unwrap();
        let result = SignedStatement::decode(&bytes)
            .and_then(|s| verify_statement(&s, prior.as_ref(), &expected, c.time));
        assert_eq!(result.is_ok(), c.ok, "{}", c.name);
    }
}
