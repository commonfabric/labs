#![cfg(all(feature = "tooling", not(target_arch = "wasm32")))]

//! One encoding of each message of the `browser-host` link, and of the
//! controls a host hears while it opens a session, which a host written in
//! another language reads and writes (agent browsing, "The link"). Each line
//! of `browser-host.txt` is a message in hex, a tab, and what it is. The
//! deployment's key is the seed of 99s, the host's the seed of 5s, and the
//! welcome answers the client nonce of 7s, signed deterministically as a
//! `COSE_Sign1` with the deployment's key beside it.

use commonfabric_core_identity::SigningKey;
use commonfabric_core_protocol::{
    browser::{Message, Unreached},
    lifecycle::{verify_welcome, welcome_bytes},
    protocol::{ClientMessage, EventMessage},
    resolve::Resolve,
    session::{Closing, Control, Limits, Refused},
    space::arguments,
};
use commonfabric_core_store::schema::Value;

fn controls() -> Vec<(Control, &'static str)> {
    let deployment = SigningKey::from_seed(&[99; 32]);
    let host = SigningKey::from_seed(&[5; 32]).did().to_string();
    let features = vec!["base".to_string(), "browser-host".to_string()];
    let statement = commonfabric_core_identity::cose::to_be_signed(&welcome_bytes(&[7; 16], &host));
    let signature = commonfabric_core_identity::cose::sign1(
        &deployment.try_sign_deterministic(&statement).unwrap(),
    );
    verify_welcome(
        deployment.did().as_str(),
        &[7; 16],
        &host,
        deployment.public_key(),
        &signature,
    )
    .unwrap();
    vec![
        (
            Control::Challenge {
                nonce: [1; 16],
                identity: deployment.did().to_string(),
                time: 1_000,
                offers: features.clone(),
                requires: vec![],
            },
            "challenge",
        ),
        (
            Control::Welcome {
                offers: features,
                principal: host,
                expires: 61_000,
                renewal_nonce: [4; 16],
                retry_window_ms: 0,
                limits: Limits {
                    message: 1 << 20,
                    max_event_bytes: None,
                    max_value_bytes: None,
                    window: 8,
                    events_per_second: 100,
                },
                token: [6; 32],
                server_key: Some(deployment.public_key().to_vec()),
                server_signature: signature,
            },
            "welcome",
        ),
        (
            Control::Renewed {
                expires: 121_000,
                renewal_nonce: [8; 16],
            },
            "renewed",
        ),
        (
            Control::Closing {
                reason: Closing::Expired,
                retry_after_ms: None,
            },
            "closing expired",
        ),
        (
            Control::Refused {
                reason: Refused::Authentication,
                features: vec![],
                retry_after_ms: None,
            },
            "refused authentication",
        ),
    ]
}

fn messages() -> Vec<(Message, &'static str)> {
    vec![
        (Message::Host, "host"),
        (Message::Hosting { host: [3; 16] }, "hosting"),
        (
            Message::Reach {
                request: 1,
                host: None,
            },
            "reach",
        ),
        (
            Message::Reached {
                request: 1,
                channel: 9,
                host: [3; 16],
            },
            "reached",
        ),
        (
            Message::Unreached {
                request: 1,
                why: Unreached::Authority,
            },
            "unreached authority",
        ),
        (Message::Channel { channel: 9 }, "channel"),
        (
            Message::Relay {
                channel: 9,
                bytes: vec![0, 1, 255],
            },
            "relay",
        ),
        (Message::Unrelay { channel: 9 }, "unrelay"),
    ]
}

/// The messages a host records its own delegation with, in the person's
/// home space (IDENT-19): the resolve of the space's address, and the call
/// of `record-delegation` (verb 19) with a delegation of the bytes 1, 2 and
/// 3 as its one argument, made at 1,000 ms by the event 16 bytes of 14s.
fn recording() -> Vec<(Vec<u8>, &'static str)> {
    let resolve = Resolve {
        request_id: 1,
        address:
            "cf://127.0.0.1:8090/did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL/~space"
                .into(),
    };
    let call = ClientMessage::Event(EventMessage {
        client_event_id: vec![14; 16],
        space: vec![0x11; 32],
        instance: vec![0x22; 32],
        plan: Some([0x33; 32]),
        handler: 19,
        created_at_ms: 1_000.0,
        owning_row: None,
        arguments: arguments(&[(1, Value::Bytes(vec![1, 2, 3]))].into_iter().collect()).unwrap(),
        session_values: vec![],
        dependencies: vec![],
        evidence: None,
    });
    vec![
        (resolve.encode().unwrap(), "record: resolve the home space"),
        (call.encode().unwrap(), "record: call record-delegation"),
    ]
}

#[test]
fn browser_host_vectors() {
    let mut lines = Vec::new();
    for (control, what) in controls() {
        let bytes = control.encode().unwrap();
        assert_eq!(Control::decode(&bytes), Some(control), "{what}");
        lines.push(format!("{}\t{what}", hex(&bytes)));
    }
    for (message, what) in messages() {
        let bytes = message.encode().unwrap();
        assert_eq!(Message::decode(&bytes), Some(message), "{what}");
        lines.push(format!("{}\t{what}", hex(&bytes)));
    }
    for (bytes, what) in recording() {
        lines.push(format!("{}\t{what}", hex(&bytes)));
    }
    let expected = lines.join("\n") + "\n";
    assert!(
        include_str!("browser-host.txt") == expected,
        "browser-host.txt should read:\n{expected}"
    );
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
