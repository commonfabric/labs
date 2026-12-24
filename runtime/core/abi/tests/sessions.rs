//! T-CONN-1 compares the session envelopes consumed by the two row clients.
#![cfg(feature = "tooling")]

use commonfabric_core_abi::{
    Core,
    session::{Control, FURTHER, Further, RELEASE, Routing, release},
};
use serde_json::Value;

fn bytes(v: &Value) -> Vec<u8> {
    let s = v.as_str().unwrap();
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn shared_session_vectors() {
    let corpus: Value = serde_json::from_str(include_str!("../vectors/messages.json")).unwrap();
    let cases = &corpus["sessions"];
    for case in cases["accepted"].as_array().unwrap() {
        let frame = bytes(&case["hex"]);
        let route = Routing::decode(&frame).unwrap();
        assert_eq!(case["session"], route.session);
        assert_eq!(
            case["maxSessions"].as_u64(),
            route.max_sessions.map(u64::from)
        );
        if frame[5] == RELEASE {
            assert_eq!(case["kind"], "release");
            assert_eq!(release(route.session).unwrap(), frame);
            continue;
        }
        let base = match frame[5] {
            FURTHER => Further::decode(&frame).unwrap().encode(),
            13..=19 => Control::decode(&frame).unwrap().encode().unwrap(),
            _ => bytes(
                &corpus["accepted"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|v| v["value"]["kind"] == case["kind"])
                    .unwrap()["hex"],
            ),
        };
        let canonical = bytes(case.get("canonical").unwrap_or(&case["hex"]));
        assert_eq!(route.attach(base).unwrap(), canonical);
    }
    for bad in cases["refused"].as_array().unwrap() {
        assert!(Routing::decode(&bytes(bad)).is_none());
    }
}

#[test]
fn all_positional_and_tagged_payloads_keep_their_bytes_for_session_zero() {
    let corpus: Value = serde_json::from_str(include_str!("../vectors/messages.json")).unwrap();
    let mut seen = [false; 30];
    for section in [
        &corpus,
        &corpus["reads"],
        &corpus["resolution"],
        &corpus["outcomes"],
        &corpus["spaces"],
    ] {
        for case in section["accepted"].as_array().unwrap() {
            let base = bytes(&case["hex"]);
            seen[base[5] as usize] = true;
            assert_eq!(Routing::default().attach(base.clone()).unwrap(), base);
            let route = Routing {
                session: u32::MAX,
                ..Default::default()
            };
            let tagged = route.attach(base).unwrap();
            assert_eq!(Routing::decode(&tagged), Some(route));
            assert!(route.attach(tagged).is_none());
        }
    }
    assert!(seen.into_iter().all(|v| v));
}

/// An `open` can state how far the request that its session works on is from an
/// act of a person (VIEW-70). No other message can.
#[test]
fn only_an_open_states_the_count_of_a_request() {
    let corpus: Value = serde_json::from_str(include_str!("../vectors/messages.json")).unwrap();
    let route = Routing {
        hops: 5,
        ..Default::default()
    };
    let mut opens = 0;
    for case in corpus["accepted"].as_array().unwrap() {
        let base = bytes(&case["hex"]);
        let tagged = route.attach(base.clone());
        if base[5] != 14 {
            assert!(tagged.is_none());
            continue;
        }
        opens += 1;
        assert_eq!(Routing::decode(&base).unwrap().hops, 0);
        let mut tagged = tagged.unwrap();
        assert_eq!(Routing::decode(&tagged), Some(route));
        // The count is the last field. A session without one leaves it out.
        let count = tagged.len() - 4;
        tagged[count..].fill(0);
        assert!(Routing::decode(&tagged).is_none());
    }
    assert!(opens > 0);
}

#[test]
fn engine_accepts_not_found_only_for_the_matching_request_scope() {
    let mut bytes = b"CRAB\x01\x06".to_vec();
    bytes.extend(21u32.to_le_bytes());
    bytes.extend(1u64.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes.push(0);
    bytes.extend(0u32.to_le_bytes());
    for (sub, reason, status) in [
        (0, 2, 0),
        (7, 3, 0),
        (7, 2, 1),
        (0, 3, 1),
        (7, 4, 1),
        (7, 1, 1),
    ] {
        bytes[18] = sub;
        bytes[26] = reason;
        assert_eq!(Core::default().deliver(&bytes)[5], status);
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn material_exchange() {
    use commonfabric_core_abi::material::{MaterialRequest, MaterialResponse};
    let corpus: Value = serde_json::from_str(include_str!("../vectors/messages.json")).unwrap();
    let vectors = &corpus["material"];
    let frames: Vec<_> = vectors["accepted"]
        .as_array()
        .unwrap()
        .iter()
        .map(bytes)
        .collect();
    for frame in &frames {
        let canonical = MaterialRequest::decode(frame)
            .and_then(|r| r.encode())
            .or_else(|| MaterialResponse::decode(frame).and_then(|r| r.encode()));
        assert_eq!(canonical.as_ref(), Some(frame));
    }
    let skipped = &vectors["skipped"];
    let mut request = MaterialRequest::decode(&bytes(&skipped[0])).unwrap();
    assert_eq!(request.encode().unwrap(), frames[0]);
    assert_eq!(request.source_space, [b'a'; 32]);
    assert_eq!(request.lineage, [b'b'; 32]);
    assert_eq!(request.generation, (1 << 63) + 1);
    let reply = request.decode_response(&bytes(&skipped[1])).unwrap();
    assert_eq!(reply.encode().unwrap(), frames[2]);
    assert_eq!(reply.material, Some(vec![1, 255, 0]));
    assert_eq!(request.decode_response(&frames[3]).unwrap().material, None);
    assert!(request.decode_response(&frames[4]).is_none());
    request.generation += 1;
    assert!(request.decode_response(&frames[2]).is_none());
    for bad in vectors["invalid"].as_array().unwrap().iter().map(bytes) {
        assert!(MaterialRequest::decode(&bad).is_none());
        assert!(MaterialResponse::decode(&bad).is_none());
    }
}
