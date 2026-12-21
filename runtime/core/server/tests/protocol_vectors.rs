//! Cross-language vectors for the optional observation and feature fields.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_protocol::{protocol::*, session::Control};
use serde_json::Value;

fn corpus() -> Value {
    serde_json::from_str(include_str!("../../abi/vectors/messages.json")).unwrap()
}

fn bytes(vector: &Value) -> Vec<u8> {
    hex::decode(vector["hex"].as_str().unwrap()).unwrap()
}

#[test]
fn t_call_15_tagged_results_and_details() {
    let cases = corpus();
    let mut seen = [false; 2];
    for case in cases["outcomes"]["accepted"].as_array().unwrap() {
        let raw = bytes(case);
        let Some(reply) = Settled::decode(&raw) else {
            continue;
        };
        assert_eq!(reply.encode().unwrap(), raw);
        let SettledState::Found(receipt) = reply.state else {
            continue;
        };
        let Some(entry) = &receipt.observation else {
            continue;
        };
        let (index, field) = match receipt.disposition {
            Disposition::Committed { .. } => (0, "resultLabel"),
            Disposition::Refused { .. } => (1, "detailLabel"),
            _ => panic!(),
        };
        seen[index] = true;
        let expected = &case["value"]["state"]["outcome"][field];
        assert_eq!(expected["id"], entry.id);
        assert_eq!(
            expected["label"],
            hex::encode(&call::encode_label(entry).unwrap()[8..])
        );
    }
    assert_eq!(seen, [true, true]);
    for case in cases["outcomes"]["refused"].as_array().unwrap() {
        assert!(Settled::decode(&bytes(case)).is_none());
    }
}

#[test]
fn t_label_35_tagged_existence() {
    let cases = corpus();
    let case = cases["reads"]["accepted"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["value"]["existence"].is_object())
        .unwrap();
    let raw = bytes(case);
    let reply = Described::decode(&raw).unwrap();
    assert_eq!(reply.encode().unwrap(), raw);
    let entry = reply.existence.unwrap();
    assert_eq!(entry.id, 7);
    assert_eq!(
        entry.label,
        Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        }
    );
}

#[test]
fn t_ident_16_welcome_feature() {
    let cases = corpus();
    let case = cases["accepted"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["value"]["kind"] == "welcome" && v["value"]["offers"].is_array())
        .unwrap();
    let raw = bytes(case);
    let welcome = Control::decode(&raw).unwrap();
    assert_eq!(welcome.encode().unwrap(), raw);
    assert!(
        matches!(welcome, Control::Welcome{offers,..} if offers==["base","acts-for-write-bound"])
    );
}

#[test]
fn t_read_9_person_evidence() {
    let mut seen = [false; 2];
    for case in corpus()["reads"]["accepted"].as_array().unwrap() {
        if case["value"]["kind"] != "described" {
            continue;
        }
        let mut raw = bytes(case);
        let d = Described::decode(&raw).unwrap();
        assert_eq!(d.encode().unwrap(), raw);
        for (e, v) in d
            .exports
            .iter()
            .zip(case["value"]["exports"].as_array().unwrap())
        {
            if e.callable.is_some() {
                assert_eq!(v["needsPerson"], e.needs_person);
                seen[usize::from(e.needs_person)] = true;
            }
        }
        *raw.last_mut().unwrap() = 2;
        assert!(Described::decode(&raw).is_none());
    }
    assert_eq!(seen, [true, true]);
}

#[test]
fn t_client_24_template_review_vector() {
    let raw = bytes(&corpus()["templateReview"]);
    let (request, instance, Some(action)) = Review::decode_pattern(&raw).unwrap() else {
        panic!()
    };
    assert_eq!(instance, [2; 32]);
    assert_eq!(action.owning_row, [3; 32]);
    assert_eq!(action.template_hash, [4; 32]);
    assert_eq!(action.action_node, 7);
    assert_eq!(
        action.positions,
        Positions {
            space: 31,
            user: Some(42)
        }
    );
    assert_eq!(request.encode_template(instance, action).unwrap(), raw);
    assert!(Review::decode(&raw).is_none());
    assert!(Review::decode_pattern(&raw[..raw.len() - 1]).is_none());
}

#[test]
fn t_space_12_native_grant_signing_bytes() {
    use commonfabric_core_protocol::{
        admin::{
            PrincipalId, Review, Role, SpaceVerb, Subject, Surface, space_review_signing_bytes,
        },
        space::decode_evidence,
    };

    let grant = SpaceVerb::Grant(Subject::Principal(PrincipalId([2; 32])), Role::Reader);
    let review = Review {
        space_id: [9; 32],
        verb_id: grant.id(),
        args_digest: grant.args_digest(),
        nonce: [8; 32],
        gesture_time_ms: 101,
        surface: Surface::Native,
    };
    let mut bytes = space_review_signing_bytes(&review);
    assert_eq!(hex::encode(&bytes), corpus()["spaces"]["nativeGrant"]);
    let evidence = |bytes: &[u8]| {
        commonfabric_core_identity::cose::SignedRecord {
            statement: bytes,
            signature: &[0; 3309],
            key: &[0; 1952],
        }
        .encode()
    };
    assert_eq!(decode_evidence(&evidence(&bytes)).unwrap().review, review);
    *bytes.last_mut().unwrap() = 4;
    assert!(decode_evidence(&evidence(&bytes)).is_none());
    // The statement and the proof with no `COSE_Sign1` around them.
    assert!(decode_evidence(&[&bytes[..], &[0; 3309 + 1952]].concat()).is_none());
}
