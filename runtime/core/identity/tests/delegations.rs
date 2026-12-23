//! T-IDENT-1, 2, 6, 7, 8, 11, 13, 14. Each case selects signed canonical bytes.
//! Key n is derived from the repeated byte n + 1 in both implementations.

use commonfabric_core_identity::*;
use serde::Deserialize;
use std::collections::BTreeMap;

/// The server that the delegations of these tests name.
#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
fn server() -> MlDsa65Did {
    SigningKey::from_seed(&[99; 32]).did().clone()
}

#[derive(Deserialize)]
struct Vectors {
    keys: Vec<String>,
    links: BTreeMap<String, String>,
    records: BTreeMap<String, String>,
    proof: BTreeMap<String, String>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
struct ReadVectors {
    links: BTreeMap<String, Statement>,
    records: BTreeMap<String, String>,
    cases: Vec<Case>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Statement {
    bytes: String,
    signed_by: u8,
}

#[derive(Deserialize)]
struct ExpectedRead {
    principal: usize,
    expires: u64,
    scope: String,
}

#[derive(Deserialize)]
struct Case {
    name: String,
    chain: Vec<String>,
    signer: usize,
    actor: Option<usize>,
    time: Option<u64>,
    scope: Option<String>,
    profile: Option<usize>,
    record: Option<String>,
    revoked: Option<String>,
    change: Option<String>,
    grant: Option<String>,
    read: Option<ExpectedRead>,
    request: Option<String>,
    allowed: Option<bool>,
}

impl Vectors {
    fn bytes(&self, hex: &str, change: Option<&str>) -> Vec<u8> {
        let mut bytes = hex::decode(hex).unwrap();
        match change {
            None => (),
            Some("tampered") => {
                // The last byte of the signature, which the key's byte
                // string follows.
                let at = bytes.len() - cose::KEY_ITEM_BYTES - 1;
                bytes[at] ^= 1;
            }
            Some("trailing") => bytes.push(0),
            Some("truncated") => {
                bytes.pop();
            }
            Some(name) if name.starts_with("legacy") => {
                return hex::decode(&self.proof[&name[6..]]).unwrap();
            }
            Some(name) => {
                let proof = hex::decode(&self.proof[name]).unwrap();
                let payload = cose::SignedRecord::read(&bytes).unwrap().statement;
                if proof.len() == SIGNATURE_LEN + PUBLIC_KEY_LEN {
                    // Another signature and key take the record's places.
                    let (signature, key) = proof.split_at(SIGNATURE_LEN);
                    return cose::SignedRecord {
                        statement: payload,
                        signature: signature.try_into().unwrap(),
                        key: key.try_into().unwrap(),
                    }
                    .encode();
                }
                // A proof of another form follows the payload as it is.
                let end = cose::sign1_with_len(payload.len()) - 3 - SIGNATURE_LEN;
                bytes.truncate(end);
                bytes.extend(proof);
            }
        }
        bytes
    }

    fn verify(&self, case: &Case) -> Result<MlDsa65Did, IdentityError> {
        let time = case.time.unwrap_or(200);
        let change = case.change.as_deref();
        let chain = case
            .chain
            .iter()
            .map(|n| {
                let bytes = self.bytes(&self.links[n], change);
                let link = Delegation::decode(&bytes)?;
                assert_eq!(link.encode()?, bytes);
                Ok(link)
            })
            .collect::<Result<Vec<_>, IdentityError>>()?;
        let signer = self.keys[case.signer].parse()?;
        let scope = case
            .scope
            .as_ref()
            .map(|s| Scope::decode(&hex::decode(s).unwrap()))
            .transpose()?;
        if let Some(name) = &case.record {
            let bytes = self.bytes(&self.records[name], change);
            let record = Revocation::decode(&bytes)?;
            assert_eq!(record.encode()?, bytes);
            record.verify(&chain, time, |_| false)?;
            return Ok(record.issuer);
        }
        let revoked = case
            .revoked
            .as_ref()
            .map(|n| {
                let record = Revocation::decode(&self.bytes(&self.records[n], None))?;
                record.verify(&[], time, |_| false)?;
                Ok::<_, IdentityError>(record)
            })
            .transpose()?;
        if let Some(profile) = case.profile {
            chain[0].verify_control(&self.keys[profile].parse()?, time)?;
        }
        let authority = verify_chain(&chain, &signer, scope.as_ref(), time, |link| {
            revoked.as_ref().is_some_and(|r| r.revokes(link))
        })?;
        if let Some(name) = &case.grant {
            let grant = ReadDelegation::decode(&self.bytes(&self.links[name], None))?;
            let read = authority.verify_reads_for(&grant, time, |link| {
                revoked.as_ref().is_some_and(|r| r.revokes(link))
            })?;
            let expected = case.read.as_ref().expect("unexpected read grant");
            assert_eq!(
                read.reads_for_principal.as_str(),
                self.keys[expected.principal]
            );
            assert_eq!(read.expires, expected.expires);
            assert_eq!(hex::encode(read.scope.encode().unwrap()), expected.scope);
            if let Some(request) = &case.request {
                let requested = Scope::decode(&hex::decode(request).unwrap()).unwrap();
                assert_eq!(scope_within(&requested, &read.scope), case.allowed.unwrap());
            }
        }
        assert_eq!(
            authority.acts_for,
            chain.iter().any(|l| l.kind == Kind::ActsFor)
        );
        assert_eq!(authority.issuer.as_str(), self.keys[0]);
        assert_eq!(
            authority.scope,
            scope
                .or_else(|| chain.last().map(|l| if l.is_control() {
                    Scope::EVERYTHING
                } else {
                    l.scope.clone()
                }))
                .unwrap_or(Scope::EVERYTHING)
        );
        assert_eq!(authority.expires, chain.last().and_then(|l| l.expires));
        Ok(authority.principal)
    }
}

#[test]
fn shared_vectors() {
    let v: Vectors = serde_json::from_str(include_str!("vectors/delegations.json")).unwrap();
    for case in &v.cases {
        let actual = v.verify(case).ok().map(|id| id.to_string());
        assert_eq!(
            actual.as_ref(),
            case.actor.map(|n| &v.keys[n]),
            "{}",
            case.name
        );
    }
    for (name, hex) in &v.links {
        if name.starts_with("perpetual") {
            continue;
        }
        let link = Delegation::decode(&v.bytes(hex, None)).unwrap();
        let index = v
            .keys
            .iter()
            .position(|s| s == link.issuer.as_str())
            .unwrap();
        let key = SigningKey::from_seed(&[index as u8 + 1; 32]);
        assert_eq!(key.public_key(), &*link.issuer_key);
        assert_eq!(
            key.try_sign_deterministic(&link.to_be_signed().unwrap())
                .unwrap()
                .as_slice(),
            link.signature
        );
    }
}

#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
#[test]
fn issued_ids_are_fresh_and_revocations_are_issuer_local() {
    let key = SigningKey::from_seed(&[3; 32]);
    let delegate = SigningKey::from_seed(&[4; 32]);
    let issue = || {
        Delegation::issue(
            &key,
            delegate.did().clone(),
            Some(server()),
            Kind::Represents,
            Scope::ALL,
            0,
            Some(u64::MAX),
        )
        .unwrap()
    };
    let link = issue();
    let another = issue();
    assert_ne!(link.id, another.id);
    link.verify(u64::MAX - 1).unwrap();
    let record = Revocation::sign(&key, key.did().clone(), Target::Id(link.id)).unwrap();
    record.verify(&[], 1, |_| false).unwrap();
    assert!(record.revokes(&link));
    assert!(!record.revokes(&another));
    assert!(Revocation::sign(&delegate, key.did().clone(), Target::Id(link.id)).is_err());
    let all = Revocation::sign(
        &key,
        key.did().clone(),
        Target::Delegate(delegate.did().clone()),
    )
    .unwrap();
    all.verify(&[], 1, |_| false).unwrap();
    assert!(all.verify(&[link], 1, |_| false).is_err());
    assert!(all.revokes(&another));
}

#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
#[test]
fn only_the_live_representative_can_sign_a_delegated_revocation() {
    let root = SigningKey::from_seed(&[1; 32]);
    let device = SigningKey::from_seed(&[2; 32]);
    let stranger = SigningKey::from_seed(&[3; 32]);
    let issue = |kind| {
        Delegation::issue(
            &root,
            device.did().clone(),
            Some(server()),
            kind,
            Scope::ALL,
            1,
            Some(10),
        )
        .unwrap()
    };
    let chain = [issue(Kind::Represents)];
    let agent = [issue(Kind::ActsFor)];
    let sign = |key, links: &[Delegation]| {
        Revocation::sign_with_chain(
            key,
            root.did().clone(),
            Target::Id([1; 16]),
            links,
            2,
            |_| false,
        )
    };
    let mut proof = sign(&device, &chain).unwrap();
    proof.verify(&chain, 2, |_| false).unwrap();
    assert!(proof.verify(&[], 2, |_| false).is_err());
    assert!(proof.verify(&agent, 2, |_| false).is_err());
    assert!(proof.verify(&chain, 10, |_| false).is_err());
    assert!(proof.verify(&chain, 2, |_| true).is_err());
    assert!(sign(&stranger, &chain).is_err());
    assert!(sign(&root, &chain).is_err());
    assert!(sign(&device, &agent).is_err());
    proof.signature[0] ^= 1;
    assert!(proof.verify(&chain, 2, |_| false).is_err());
}

#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
#[test]
fn a_delegation_names_one_server_and_a_control_statement_names_none() {
    let issuer = SigningKey::from_seed(&[1; 32]);
    let device = SigningKey::from_seed(&[2; 32]);
    let issue = |on, end| {
        Delegation::issue(
            &issuer,
            device.did().clone(),
            on,
            Kind::Represents,
            Scope::ALL,
            0,
            end,
        )
    };
    assert!(issue(None, Some(500)).is_err());
    assert!(issue(Some(server()), None).is_err());

    let link = issue(Some(server()), Some(500)).unwrap();
    assert!(link.holds_on(&server()));
    assert!(!link.holds_on(issuer.did()));
    let read = Delegation::decode(&link.encode().unwrap()).unwrap();
    assert_eq!(read.server, Some(server()));
    read.verify(200).unwrap();

    // The signature covers the server's name.
    let mut renamed = link;
    renamed.server = Some(device.did().clone());
    assert_eq!(renamed.verify(200), Err(IdentityError::InvalidSignature));
    renamed.server = None;
    assert_eq!(renamed.verify(200), Err(IdentityError::InvalidSignature));

    let control = issue(None, None).unwrap();
    assert!(control.is_control());
    assert!(control.holds_on(&server()) && control.holds_on(issuer.did()));
}

#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
#[test]
fn a_delegation_names_the_issuer_whose_key_signs_it() {
    let issuer = SigningKey::from_seed(&[1; 32]);
    let device = SigningKey::from_seed(&[2; 32]);
    let link = Delegation::issue(
        &issuer,
        device.did().clone(),
        Some(server()),
        Kind::Represents,
        Scope::ALL,
        0,
        Some(500),
    )
    .unwrap();
    link.verify(200).unwrap();

    // Another key signs the same statement and travels beside it.
    let mut substituted = link.clone();
    *substituted.issuer_key = *device.public_key();
    substituted.signature = device
        .try_sign(&substituted.to_be_signed().unwrap())
        .unwrap()
        .to_vec();
    assert_eq!(substituted.verify(200), Err(IdentityError::KeyMismatch));

    // The issuer's signature in the ML-DSA context of its identifier.
    let mut contextual = link.clone();
    contextual.signature = issuer
        .try_sign_hybrid(&link.to_be_signed().unwrap())
        .unwrap()[PUBLIC_KEY_LEN..]
        .to_vec();
    assert_eq!(contextual.verify(200), Err(IdentityError::InvalidSignature));
}

/// A revocation that an earlier build wrote carries the earlier purpose, its
/// key ahead of its signature, and a signature made in the ML-DSA context of
/// the signer's DID. It is refused when it is read.
#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
#[test]
fn a_revocation_of_the_earlier_version_is_refused() {
    let key = SigningKey::from_seed(&[3; 32]);
    let record = Revocation::sign(&key, key.did().clone(), Target::Id([7; 16])).unwrap();
    record.verify(&[], 200, |_| false).unwrap();
    let bytes = record.encode().unwrap();
    assert!(Revocation::decode(&bytes) == Ok(record));

    let statement = [
        b"cf-row/revocation\0".as_slice(),
        key.did().as_str().as_bytes(),
        &[0],
        &[7; 16],
    ]
    .concat();
    let earlier = [
        &statement[..],
        &key.try_sign_hybrid_deterministic(&statement).unwrap(),
    ]
    .concat();
    // The purpose is three bytes longer, and the `COSE_Sign1` and the head
    // of the key's byte string add sixteen.
    assert_eq!(earlier.len() + 3 + 16, bytes.len());
    assert!(Revocation::decode(&earlier).is_err());
}

#[test]
fn rejects_noncanonical_sets_and_flags() {
    let did = MlDsa65Did::from_digest([4; 32]);
    let scope = Scope {
        spaces: Covered::Only(vec![did.clone(), did]),
        ..Scope::ALL
    };
    assert!(scope.encode().is_err());
    let mut bytes = Scope::ALL.encode().unwrap();
    *bytes.last_mut().unwrap() = 2;
    assert!(Scope::decode(&bytes).is_err());
}

/// T-IDENT-1, T-IDENT-18. Which server takes a chain, and a release statement
/// that a delegate signed, which verifies on every server.
#[test]
fn shared_server_vectors() {
    use commonfabric_core_identity::releases::{SignedStatement, verify_statement};
    #[derive(Deserialize)]
    struct ServerCase {
        name: String,
        chain: Vec<String>,
        server: usize,
        accepted: bool,
    }
    #[derive(Deserialize)]
    struct ServerVectors {
        keys: Vec<String>,
        links: BTreeMap<String, String>,
        refused: String,
        releases: BTreeMap<String, String>,
        cases: Vec<ServerCase>,
    }
    let v: ServerVectors =
        serde_json::from_str(include_str!("vectors/server-delegations.json")).unwrap();
    let did = |n: usize| v.keys[n].parse::<MlDsa65Did>().unwrap();
    let read = |hex: &str| {
        let bytes = hex::decode(hex).unwrap();
        let link = Delegation::decode(&bytes).unwrap();
        assert_eq!(link.encode().unwrap(), bytes);
        link
    };
    for case in &v.cases {
        let chain: Vec<_> = case.chain.iter().map(|name| read(&v.links[name])).collect();
        // The chain itself verifies for any reader.
        let signer = &chain.last().unwrap().delegate;
        verify_chain(&chain, signer, None, 200, |_| false).unwrap();
        assert_eq!(
            chain.iter().all(|link| link.holds_on(&did(case.server))),
            case.accepted,
            "{}",
            case.name
        );
    }
    assert!(Delegation::decode(&hex::decode(&v.refused).unwrap()).is_err());
    for (name, hex) in &v.releases {
        let signed = SignedStatement::decode(&hex::decode(hex).unwrap()).unwrap();
        verify_statement(&signed, None, &did(0), 200).unwrap();
        // The delegation had expired at the time the source recorded.
        assert!(
            verify_statement(&signed, None, &did(0), 500).is_err(),
            "{name}"
        );
    }
}

#[test]
fn shared_read_and_chain_vectors() {
    let mut v: Vectors = serde_json::from_str(include_str!("vectors/delegations.json")).unwrap();
    let extra: ReadVectors = serde_json::from_str(include_str!("vectors/reads-for.json")).unwrap();
    for (name, statement) in extra.links {
        let bytes = hex::decode(&statement.bytes).unwrap();
        let key = SigningKey::from_seed(&[statement.signed_by + 1; 32]);
        let cose::SignedRecord {
            statement: payload,
            signature,
            key: signer,
        } = cose::SignedRecord::read(&bytes).unwrap();
        assert_eq!(signer, key.public_key());
        assert_eq!(
            signature,
            &key.try_sign_deterministic(&cose::to_be_signed(payload))
                .unwrap()
        );
        if let Ok(grant) = ReadDelegation::decode(&bytes) {
            assert!(Delegation::decode(&bytes).is_err());
            assert_eq!(grant.signing_bytes().unwrap(), payload);
            assert_eq!(grant.encode().unwrap(), bytes);
        } else {
            let link = Delegation::decode(&bytes).unwrap();
            assert_eq!(link.signing_bytes().unwrap(), payload);
            assert_eq!(link.encode().unwrap(), bytes);
        }
        v.links.insert(name, statement.bytes);
    }
    for (name, hex) in extra.records {
        let bytes = hex::decode(&hex).unwrap();
        let record = Revocation::decode(&bytes).unwrap();
        record.verify(&[], 200, |_| false).unwrap();
        assert_eq!(record.encode().unwrap(), bytes);
        v.records.insert(name, hex);
    }
    for case in &extra.cases {
        let actual = v.verify(case).ok().map(|id| id.to_string());
        assert_eq!(
            actual.as_ref(),
            case.actor.map(|n| &v.keys[n]),
            "{}",
            case.name
        );
    }
}

#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
#[test]
fn reads_for_requires_a_reader_scope_and_expiry() {
    let key = SigningKey::from_seed(&[1; 32]);
    let profile = SigningKey::from_seed(&[2; 32]);
    let issue = |role, expires| {
        ReadDelegation::issue(
            &key,
            profile.did().clone(),
            Some(server()),
            ReadsFor,
            Scope { role, ..Scope::ALL },
            0,
            expires,
        )
    };
    for role in [Role::Owner, Role::Writer, Role::Sender] {
        assert!(issue(role, Some(100)).is_err());
    }
    assert!(issue(Role::Reader, None).is_err());
    let grant = issue(Role::Reader, Some(100)).unwrap();
    let session = verify_chain(&[], profile.did(), None, 0, |_| false).unwrap();
    let read = session.verify_reads_for(&grant, 0, |_| false).unwrap();
    assert_eq!(read.reads_for_principal, *key.did());

    let mut bytes = grant.encode().unwrap();
    let payload = cose::SignedRecord::read(&bytes).unwrap().statement;
    let start = cose::sign1_with_len(payload.len()) - 3 - SIGNATURE_LEN - payload.len();
    let kind = start + b"cf-row/delegation-v3\0".len() + grant.id.len() + 3 * DID_LEN;
    assert_eq!(bytes[kind], 2);
    bytes[kind] = 3;
    assert!(ReadDelegation::decode(&bytes).is_err());
    assert!(Delegation::decode(&bytes).is_err());
    bytes[kind] = Kind::Represents as u8;
    let relabeled = Delegation::decode(&bytes).unwrap();
    assert!(relabeled.verify(0).is_err());

    bytes[kind] = 2;
    let scope = kind + 1 + size_of::<u32>();
    let owner = Scope::ALL.encode().unwrap();
    bytes[scope..scope + owner.len()].copy_from_slice(&owner);
    assert!(ReadDelegation::decode(&bytes).is_err());
}

#[test]
fn a_scope_that_grants_browsing_adds_one_byte_and_nothing_else_decodes() {
    let plain = Scope::ALL.encode().unwrap();
    let browsing = Scope::EVERYTHING.encode().unwrap();
    assert_eq!(browsing[..plain.len()], plain[..]);
    assert_eq!(browsing[plain.len()..], [1]);
    assert_eq!(Scope::decode(&browsing).unwrap(), Scope::EVERYTHING);
    assert_eq!(Scope::decode(&plain).unwrap(), Scope::ALL);
    for trailing in [0, 2] {
        let mut bytes = plain.clone();
        bytes.push(trailing);
        assert!(Scope::decode(&bytes).is_err(), "trailing {trailing}");
    }
}

#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
#[test]
fn browsing_is_conveyed_only_by_links_that_each_grant_it() {
    let person = SigningKey::from_seed(&[1; 32]);
    let device = SigningKey::from_seed(&[2; 32]);
    let agent = SigningKey::from_seed(&[3; 32]);
    let link = |key: &SigningKey, to: &SigningKey, kind, scope| {
        Delegation::issue(
            key,
            to.did().clone(),
            Some(server()),
            kind,
            scope,
            0,
            Some(10),
        )
        .unwrap()
    };
    let direct = [link(&person, &agent, Kind::ActsFor, Scope::EVERYTHING)];
    let authority = verify_chain(&direct, agent.did(), None, 1, |_| false).unwrap();
    assert!(authority.acts_for && authority.scope.browse);

    let ungranted = [link(&person, &agent, Kind::ActsFor, Scope::ALL)];
    let authority = verify_chain(&ungranted, agent.did(), None, 1, |_| false).unwrap();
    assert!(!authority.scope.browse);

    let through_device = [
        link(&person, &device, Kind::Represents, Scope::ALL),
        link(&device, &agent, Kind::ActsFor, Scope::EVERYTHING),
    ];
    assert!(verify_chain(&through_device, agent.did(), None, 1, |_| false).is_err());

    let through_browsing_device = [
        link(&person, &device, Kind::Represents, Scope::EVERYTHING),
        link(&device, &agent, Kind::ActsFor, Scope::EVERYTHING),
    ];
    let authority =
        verify_chain(&through_browsing_device, agent.did(), None, 1, |_| false).unwrap();
    assert!(authority.scope.browse);

    let profile = SigningKey::from_seed(&[4; 32]);
    let control = Delegation::issue(
        &profile,
        person.did().clone(),
        None,
        Kind::Represents,
        Scope::ALL,
        0,
        None,
    )
    .unwrap();
    assert!(control.is_control());
    let through_profile = [
        control,
        link(&person, &agent, Kind::ActsFor, Scope::EVERYTHING),
    ];
    let authority = verify_chain(&through_profile, agent.did(), None, 1, |_| false).unwrap();
    assert!(authority.scope.browse && authority.issuer == *profile.did());
}
