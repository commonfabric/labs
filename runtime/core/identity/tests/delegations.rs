//! T-IDENT-1, 2, 6, 7, 8, 11, 13. Each case selects signed canonical bytes.
//! Key n is derived from the repeated byte n + 1 in both implementations.

use commonfabric_core_identity::*;
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Vectors {
    keys: Vec<String>,
    links: BTreeMap<String, String>,
    records: BTreeMap<String, String>,
    proof: BTreeMap<String, String>,
    cases: Vec<Case>,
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
}

impl Vectors {
    fn bytes(&self, hex: &str, change: Option<&str>) -> Vec<u8> {
        let mut bytes = hex::decode(hex).unwrap();
        match change {
            None => (),
            Some("tampered") => *bytes.last_mut().unwrap() ^= 1,
            Some("trailing") => bytes.push(0),
            Some("truncated") => {
                bytes.pop();
            }
            Some(name) if name.starts_with("legacy") => {
                return hex::decode(&self.proof[&name[6..]]).unwrap();
            }
            Some(name) => {
                bytes.truncate(bytes.len() - PRINCIPAL_SIGNATURE_LEN);
                bytes.extend(hex::decode(&self.proof[name]).unwrap());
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
        assert_eq!(
            authority.acts_for,
            chain.iter().any(|l| l.kind == Kind::ActsFor)
        );
        assert_eq!(authority.issuer.as_str(), self.keys[0]);
        assert_eq!(
            authority.scope,
            scope
                .or_else(|| chain.last().map(|l| l.scope.clone()))
                .unwrap_or(Scope::ALL)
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
        assert_eq!(
            key.try_sign_deterministic(&link.signing_bytes().unwrap())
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
    let all = Revocation::sign(
        &delegate,
        key.did().clone(),
        Target::Delegate(delegate.did().clone()),
    )
    .unwrap();
    all.verify(std::slice::from_ref(&link), 1, |_| false)
        .unwrap();
    assert!(all.verify(&[link], 1, |_| true).is_err());
    assert!(all.revokes(&another));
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
