//! Invite and recover have review IDs but no SpaceVerb settlement yet.
//! The core's standalone verifier consumes a successful claim. Keep a
//! read-only index of unexpired challenges for these two IDs so rejecting
//! an unavailable handler never spends the nonce. Only the core can commit.

use super::create::replace;
use crate::{
    HostResult,
    lifecycle::now,
    plans::ReviewCrypto,
    protocol::{EventMessage, Outcome, ReasonClass},
    queue::rejected,
};
use commonfabric_core_abi::space::reviewed_verb;
use commonfabric_core_exec::space_instance::{
    PrincipalId, ReviewEvidence, ReviewNonce, Session, SpaceInstance, SpaceVerbId,
    space_review_signing_bytes,
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_kernel::trusted::VerifiedSigner;
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Serialize, Deserialize)]
struct Challenge {
    principal: [u8; 32],
    verb: u32,
    issued: i64,
    expires: i64,
    nonce: [u8; 32],
}

fn challenges(path: &Path) -> HostResult<Vec<Challenge>> {
    match fs::read(path.join("reviews")) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn record(
    path: &Path,
    actor: PrincipalId,
    verb: SpaceVerbId,
    issued: i64,
    n: ReviewNonce,
) -> HostResult<()> {
    if !matches!(verb, SpaceVerbId::Invite | SpaceVerbId::Recover) {
        return Ok(());
    }
    let mut live = challenges(path)?;
    live.retain(|c| c.expires >= issued);
    live.push(Challenge {
        principal: actor.0,
        verb: verb as u32,
        issued,
        expires: n.expires_at_ms,
        nonce: n.nonce,
    });
    replace(&path.join("reviews"), &serde_json::to_vec(&live)?)
}

pub(super) fn unavailable(
    path: &Path,
    core: &SpaceInstance,
    session: Session,
    m: &EventMessage,
    proof: Option<&ReviewEvidence>,
) -> HostResult<Outcome> {
    let Some(verb @ (SpaceVerbId::Invite | SpaceVerbId::Recover)) = reviewed_verb(m.handler) else {
        return Ok(rejected(ReasonClass::Invalid));
    };
    if !core.role(session.principal).is_some_and(|r| r.is_owner()) {
        return Ok(rejected(ReasonClass::Policy));
    }
    let Some(proof) = proof else {
        return Ok(rejected(ReasonClass::Evidence));
    };
    let r = proof.review;
    let time = now() as i64;
    let valid = !session.acts_for
        && r.space_id == core.space_id()
        && r.verb_id == verb
        && r.args_digest == content_hash(&m.arguments)
        && VerifiedSigner::verify(
            &ReviewCrypto,
            session.session_signing_key,
            &space_review_signing_bytes(&r),
            &proof.signature,
        )
        .is_some()
        && challenges(path)?.iter().any(|c| {
            c.nonce == r.nonce
                && c.principal == session.principal.0
                && c.verb == m.handler
                && time <= c.expires
                && (c.issued..=time).contains(&r.gesture_time_ms)
        });
    Ok(rejected(if valid {
        ReasonClass::Handler
    } else {
        ReasonClass::Evidence
    }))
}
