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
