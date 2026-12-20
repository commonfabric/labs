//! Negotiation and session binding for the scripted row peers.

use commonfabric_core_identity::{SigningKey, session_anchor};
use commonfabric_core_protocol::{
    interaction::{Body, Invocation, Limits, Session, Signed},
    lifecycle::{D52_COMPACT, WRITE_BOUND},
    wire::{Reader, Writer},
};

pub const OFFERS: [&str; 3] = ["base", WRITE_BOUND, D52_COMPACT];
pub const CHALLENGE: [u8; 16] = [1; 16];

/// Binds the first session to the challenge and the client's signing key.
pub fn binding(server: &SigningKey, client: &SigningKey, nonce: &[u8; 16]) -> Session {
    Session {
        session_slot: 0,
        session_anchor: session_anchor(
            server.did().as_str(),
            &CHALLENGE,
            nonce,
            client.public_key(),
        ),
        welcome: Some(Limits {
            micro_mac_key: [7; 32],
            seal_age_ms: 500,
            max_unsealed_frames: 2,
            max_unsealed_bytes: 1024,
            seal_deadline_ms: 1000,
            render_validity_ms: 60000,
        }),
    }
}

/// Adds the space key to a sequenced description or signing resolution.
/// A signing resolution also supplies the reserved plan hash.
pub fn with_key(reply: &[u8], owner: &SigningKey, plan: Option<&[u8; 32]>) -> Vec<u8> {
    let (kind, mut r) = Reader::message(reply).unwrap();
    let mut w = Writer::message(kind);
    w.u64(r.u64().unwrap()).unwrap();
    w.u32(r.u32().unwrap() + 1 + u32::from(plan.is_some()))
        .unwrap();
    w.bytes(r.rest()).unwrap();
    w.byte(16).unwrap();
    w.len(owner.public_key().len()).unwrap();
    w.bytes(owner.public_key()).unwrap();
    if let Some(hash) = plan {
        w.byte(17).unwrap();
        w.len(hash.len()).unwrap();
        w.bytes(hash).unwrap();
    }
    w.finish_fields()
}

/// Checks the invocation against the session and the expected space.
pub fn verify(
    signed: Signed,
    anchor: [u8; 32],
    client: &SigningKey,
    owner: &SigningKey,
) -> Invocation {
    let payload = signed
        .payload(anchor, None, commonfabric_core_identity::sha256)
        .unwrap();
    commonfabric_core_identity::verify_indexed(
        client.public_key(),
        0,
        signed.session_slot,
        &payload,
        &signed.signature,
    )
    .unwrap();
    assert_eq!(signed.space, owner.public_key().as_slice());
    let Body::Invoke(invocation) = signed.body else {
        panic!("Expected invocation")
    };
    invocation
}
