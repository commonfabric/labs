//! Verifies signed records from standard input, with no key and no connection.
//!
//! Each command says what was signed and by whom. Whether to accept it is for
//! the caller to decide: which build to load, for example, or which
//! delegations may publish.

use std::io::{BufReader, Read};

use commonfabric_core_client::{Failure, Result, now, verify_description};
use commonfabric_core_identity::{
    Covered, Delegation, Kind, MlDsa65Did, Role, Scope,
    releases::{Action, PublicationStatement, SignedStatement, Statement, verify_statement},
};
use serde_json::{Value, json};

use crate::args::Verify;

/// The client reads at most this much of a deployment's description.
const MAX_DESCRIPTION_BYTES: u64 = 1024 * 1024;

pub fn run(command: &Verify, input: impl Read) -> Result<Value> {
    match command {
        Verify::Description {
            authority,
            deployment,
        } => description(authority, deployment, input),
        Verify::Releases => releases(input, now()),
    }
}

fn invalid(message: &str) -> Failure {
    Failure(json!({"status":"refused","class":"invalid","message":message}))
}

fn description(authority: &str, deployment: &str, input: impl Read) -> Result<Value> {
    let mut bytes = Vec::new();
    input
        .take(MAX_DESCRIPTION_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_DESCRIPTION_BYTES {
        return Err(invalid("The description is longer than 1 MiB").into());
    }
    let mut body: Value =
        serde_json::from_slice(&bytes).map_err(|_| invalid("Expected a JSON description"))?;
    verify_description(authority, &mut body)
        .map_err(|_| invalid("The description is not signed for this authority"))?;
    if body["identity"] != deployment {
        return Err(invalid("The description is of another deployment").into());
    }
    Ok(json!({"status":"verified","description":body}))
}

/// Verifies a stream of JSON listings, or none of them.
fn releases(input: impl Read, now: u64) -> Result<Value> {
    let mut listings = Vec::new();
    for listing in serde_json::Deserializer::from_reader(BufReader::new(input)).into_iter() {
        let listing: Value = match listing {
            Err(error) if error.is_io() => return Err(error.into()),
            Err(_) => return Err(invalid("Expected JSON listings").into()),
            Ok(listing) => listing,
        };
        let at = listings.len() + 1;
        let verified = history(&listing, now)
            .ok_or_else(|| invalid(&format!("Listing {at} does not verify")))?;
        listings.push(verified);
    }
    Ok(json!({"status":"verified","listings":listings}))
}

/// The statements of one listing, from the first release to the last statement,
/// each checked against the one before it.
fn history(listing: &Value, now: u64) -> Option<Value> {
    let earlier = match listing.get("history") {
        None => &[][..],
        Some(earlier) => earlier.as_array()?,
    };
    let mut previous: Option<SignedStatement> = None;
    let mut statements = Vec::new();
    for encoded in earlier.iter().chain([&listing["release"]]) {
        let signed = SignedStatement::decode(&hex::decode(encoded.as_str()?).ok()?).ok()?;
        let Statement::Publication(statement) = &signed.statement else {
            return None;
        };
        if listing["space"] != statement.source_space.as_str()
            || listing["lineage"] != hex::encode(statement.lineage)
        {
            return None;
        }
        // Nothing here says when the source recorded a statement. Its
        // delegations have to hold now.
        verify_statement(&signed, previous.as_ref(), &statement.publisher, now).ok()?;
        statements.push(described(statement));
        previous = Some(signed);
    }
    let Statement::Publication(last) = &previous?.statement else {
        return None;
    };
    (listing["publisher"] == last.publisher.as_str()).then(|| {
        json!({
            "publisher":listing["publisher"],"space":listing["space"],
            "lineage":listing["lineage"],"statements":statements
        })
    })
}

fn described(statement: &PublicationStatement) -> Value {
    let mut value = match &statement.action {
        Action::Release {
            plan,
            subplans,
            lock,
            bundle,
            revision,
            base,
            issued_at_ms,
        } => json!({
            "action":"release","plan_hash":hex::encode(plan),
            "subplans":subplans.iter().map(hex::encode).collect::<Vec<_>>(),
            "lock":hex::encode(lock),"bundle":bundle.map(hex::encode),
            "revision":revision,"base":base,"issued_at_ms":issued_at_ms
        }),
        Action::Retract {
            target,
            reason,
            issued_at_ms,
        } => json!({
            "action":"retract","target":target,"reason":reason,"issued_at_ms":issued_at_ms
        }),
        Action::Deprecate { note, replacement } => json!({
            "action":"deprecate","note":note,
            "replacement":replacement.as_ref().map(|replacement| json!({
                "space":replacement.source_space.as_str(),
                "lineage":hex::encode(replacement.lineage),
                "map":replacement.map.as_ref().map(|map| json!({
                    "publisher":map.publisher.as_str(),"number":map.number,
                    "sinks":map.sinks,"verbs":map.verbs
                }))
            }))
        }),
        Action::HandOver { successor } => {
            json!({"action":"hand-over","successor":successor.as_str()})
        }
    };
    value["number"] = statement.number.into();
    value["previous"] = json!(statement.previous.map(hex::encode));
    value["publisher"] = statement.publisher.as_str().into();
    value["delegations"] = statement.chain.iter().map(delegation).collect();
    value
}

fn delegation(link: &Delegation) -> Value {
    json!({
        "kind":match link.kind {
            Kind::Represents => "represents",
            Kind::ActsFor => "acts-for",
        },
        "issuer":link.issuer.as_str(),"delegate":link.delegate.as_str(),
        "server":link.server.as_ref().map(MlDsa65Did::as_str),
        "scope":scope(&link.scope),"not_before_ms":link.not_before,"expires_ms":link.expires
    })
}

/// A scope as `--grant-scope` takes it. A key is absent where nothing is
/// limited, except `role` and `further`, which are always present.
fn scope(scope: &Scope) -> Value {
    let Scope {
        spaces,
        role,
        verbs,
        reads,
        further,
    } = scope;
    let dids = |dids: &[MlDsa65Did]| dids.iter().map(MlDsa65Did::as_str).collect::<Value>();
    let mut value = json!({
        "role":match role {
            Role::Sender => "sender",
            Role::Reader => "reader",
            Role::Writer => "writer",
            Role::Owner => "owner",
        },
        "further":further
    });
    if let Covered::Only(spaces) = spaces {
        value["spaces"] = dids(spaces);
    }
    if let Covered::Only(verbs) = verbs {
        value["verbs"] = verbs
            .iter()
            .map(|(lineage, verb)| json!([hex::encode(lineage), verb]))
            .collect();
    }
    if let Some(reads) = reads {
        value["reads"] = dids(reads);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_client::ClientError;
    use commonfabric_core_identity::{
        SigningKey,
        releases::{Replacement, ReplacementMap},
    };

    const HOST: &str = "row.example:8443";

    fn key(byte: u8) -> SigningKey {
        SigningKey::from_seed(&[byte; 32])
    }

    fn refused(result: Result<Value>) -> bool {
        matches!(
            ClientError::classify(result.unwrap_err()),
            ClientError::Refused { class: Some(class), .. } if class == "invalid"
        )
    }

    #[test]
    fn a_description_verifies_for_its_own_authority_and_deployment_only() {
        let (server, other) = (key(7), key(9));
        let mut body = json!({"identity":server.did().as_str(),"builds":[{"manifest":"/a"}]});
        commonfabric_core_protocol::lifecycle::sign_description(&server, HOST, &mut body).unwrap();
        let bytes = serde_json::to_vec(&body).unwrap();
        let verified = description(HOST, server.did().as_str(), &*bytes).unwrap();
        assert_eq!(verified["description"]["builds"][0]["manifest"], "/a");
        assert!(refused(description(
            "other.example",
            server.did().as_str(),
            &*bytes
        )));
        assert!(refused(description(HOST, other.did().as_str(), &*bytes)));
        body["builds"][0]["manifest"] = json!("/b");
        let changed = serde_json::to_vec(&body).unwrap();
        assert!(refused(description(HOST, server.did().as_str(), &*changed)));
        let mut long = bytes;
        long.resize(MAX_DESCRIPTION_BYTES as usize, b' ');
        assert!(description(HOST, server.did().as_str(), &*long).is_ok());
        long.push(b' ');
        assert!(refused(description(HOST, server.did().as_str(), &*long)));
    }

    fn signed(
        signer: &SigningKey,
        publisher: &SigningKey,
        chain: Vec<Delegation>,
        prior: Option<&SignedStatement>,
        action: Action,
    ) -> SignedStatement {
        let last = prior.map_or(0, |prior| match &prior.statement {
            Statement::Publication(prior) => prior.number,
            Statement::Upgrade(_) => unreachable!(),
        });
        Statement::Publication(PublicationStatement {
            publisher: publisher.did().clone(),
            source_space: key(2).did().clone(),
            lineage: [0xab; 32],
            number: last + u64::from(matches!(action, Action::Release { .. })),
            previous: prior.map(|prior| prior.digest().unwrap()),
            chain,
            action,
        })
        .sign(signer)
        .unwrap()
    }

    fn release() -> Action {
        Action::Release {
            plan: [0xcc; 32],
            subplans: vec![],
            lock: [0; 32],
            bundle: None,
            revision: 1,
            base: 0,
            issued_at_ms: 100,
        }
    }

    fn listing(publisher: &SigningKey, statements: &[&SignedStatement]) -> Value {
        let mut encoded: Vec<_> = statements
            .iter()
            .map(|statement| hex::encode(statement.encode().unwrap()))
            .collect();
        let last = encoded.pop();
        json!({
            "publisher":publisher.did().as_str(),"space":key(2).did().as_str(),
            "lineage":"ab".repeat(32),"release":last,"history":encoded
        })
    }

    fn verify(listing: &Value, now: u64) -> Result<Value> {
        releases(listing.to_string().as_bytes(), now)
    }

    #[test]
    fn every_statement_is_returned_with_the_delegations_it_was_signed_under() {
        let (owner, device) = (key(1), key(3));
        let scope = Scope {
            further: false,
            ..Scope::ALL
        };
        let server = key(8);
        let link = Delegation::issue(
            &owner,
            device.did().clone(),
            Some(server.did().clone()),
            Kind::Represents,
            scope,
            100,
            Some(200),
        )
        .unwrap();
        let first = signed(&device, &owner, vec![link], None, release());
        let second = signed(&owner, &owner, vec![], Some(&first), release());
        let row = listing(&owner, &[&first, &second]);
        let verified = verify(&row, 150).unwrap();
        let statements = &verified["listings"][0]["statements"];
        assert_eq!(statements[0]["plan_hash"], "cc".repeat(32));
        assert_eq!(statements[0]["issued_at_ms"], 100);
        assert_eq!(
            statements[0]["delegations"],
            json!([{
                "kind":"represents","issuer":owner.did().as_str(),
                "delegate":device.did().as_str(),"server":server.did().as_str(),
                "scope":{"role":"owner","further":false},"not_before_ms":100,"expires_ms":200
            }])
        );
        assert_eq!(statements[1]["number"], 2);
        assert_eq!(statements[1]["delegations"], json!([]));
        for outside in [99, 200] {
            assert!(refused(verify(&row, outside)));
        }
        // A statement needs the one before it.
        assert!(refused(verify(&listing(&owner, &[&second]), 150)));
    }

    #[test]
    fn a_statement_is_described_with_every_field_that_was_signed() {
        let (owner, successor) = (key(1), key(4));
        let first = signed(
            &owner,
            &owner,
            vec![],
            None,
            Action::Release {
                plan: [0xcc; 32],
                subplans: vec![[0xdd; 32]],
                lock: [0xee; 32],
                bundle: Some([0xff; 32]),
                revision: 1,
                base: 0,
                issued_at_ms: 100,
            },
        );
        let replacement = Replacement {
            source_space: key(5).did().clone(),
            lineage: [0xaa; 32],
            map: Some(ReplacementMap {
                publisher: successor.did().clone(),
                number: 3,
                sinks: vec![(1, 2)],
                verbs: vec![(4, 5)],
            }),
        };
        let second = signed(
            &owner,
            &owner,
            vec![],
            Some(&first),
            Action::Deprecate {
                note: "moved".into(),
                replacement: Some(replacement),
            },
        );
        let verified = verify(&listing(&owner, &[&first, &second]), 150).unwrap();
        assert_eq!(
            verified["listings"][0]["statements"],
            json!([{
                "action":"release","plan_hash":"cc".repeat(32),"subplans":["dd".repeat(32)],
                "lock":"ee".repeat(32),"bundle":"ff".repeat(32),"revision":1,"base":0,
                "issued_at_ms":100,"number":1,"previous":null,"publisher":owner.did().as_str(),
                "delegations":[]
            },{
                "action":"deprecate","note":"moved","replacement":{
                    "space":key(5).did().as_str(),"lineage":"aa".repeat(32),
                    "map":{
                        "publisher":successor.did().as_str(),"number":3,
                        "sinks":[[1,2]],"verbs":[[4,5]]
                    }
                },
                "number":1,"previous":hex::encode(first.digest().unwrap()),
                "publisher":owner.did().as_str(),"delegations":[]
            }])
        );
    }

    #[test]
    fn the_publisher_of_a_listing_is_the_one_who_signed_its_last_statement() {
        let (owner, successor) = (key(1), key(4));
        let first = signed(&owner, &owner, vec![], None, release());
        let passed = signed(
            &owner,
            &owner,
            vec![],
            Some(&first),
            Action::HandOver {
                successor: successor.did().clone(),
            },
        );
        let second = signed(&successor, &successor, vec![], Some(&passed), release());
        let statements = [&first, &passed, &second];
        let verified = verify(&listing(&successor, &statements), 150).unwrap();
        assert_eq!(
            verified["listings"][0]["statements"][1]["action"],
            "hand-over"
        );
        assert!(refused(verify(&listing(&owner, &statements), 150)));
    }

    #[test]
    fn one_listing_that_does_not_verify_refuses_them_all() {
        let owner = key(1);
        let first = signed(&owner, &owner, vec![], None, release());
        let row = listing(&owner, &[&first]);
        assert!(verify(&row, 150).is_ok());
        for (name, value) in [
            ("publisher", row["space"].clone()),
            ("space", row["publisher"].clone()),
            ("lineage", json!("AB".repeat(32))),
            (
                "release",
                json!(row["release"].as_str().unwrap().to_owned() + "00"),
            ),
            ("history", Value::Null),
        ] {
            let mut changed = row.clone();
            changed[name] = value;
            let page = format!("{row}\n{changed}\n");
            assert!(refused(releases(page.as_bytes(), 150)), "{name}");
        }
        assert!(refused(releases(&b"{"[..], 150)));
    }

    #[test]
    fn a_described_scope_is_one_that_can_be_granted() {
        let dids = |bytes: [u8; 2]| {
            let mut dids = bytes.map(|byte| key(byte).did().clone()).to_vec();
            dids.sort();
            dids
        };
        let limited = Scope {
            spaces: Covered::Only(dids([1, 2])),
            role: Role::Writer,
            verbs: Covered::Only(vec![([1; 32], "add".into())]),
            reads: Some(dids([3, 4])),
            further: false,
        };
        for granted in [Scope::ALL, limited] {
            assert!(crate::keys::scope(&scope(&granted)).unwrap() == granted);
        }
    }
}
