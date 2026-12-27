//! Establishes who a peer stream reads for.

use crate::{
    http::{
        HttpState,
        socket::{Routing, register},
    },
    interconnect::{
        EXTENSION_BINDING_PROOF, EXTENSION_DELEGATION, SessionBinding, StreamOpenHeader,
    },
    lifecycle::Lease,
};
use commonfabric_core_abi::{
    peer::{ForwardedSession, Open, ViewerEvidence},
    session::ClientKind,
};
use commonfabric_core_exec::space_instance::{PrincipalId, Session};
use commonfabric_core_identity::MlDsa65Did;
use std::{collections::BTreeMap, sync::Arc};

/// A viewer whose evidence this server verified, reading as at most a reader.
pub(super) struct Viewer {
    pub lease: Lease,
    pub routing: Routing,
}

/// Verifies the evidence in `open`, or returns nothing for any failure. It
/// checks signatures and asks for revocations, so it runs off the async
/// threads.
pub(super) fn admit(
    state: &Arc<HttpState>,
    server: &MlDsa65Did,
    epoch: u64,
    open: &Open,
) -> Option<Viewer> {
    match &open.viewer_evidence {
        ViewerEvidence::ForwardedSession(session) => {
            let space = crate::auth::did(&open.space).parse().ok()?;
            forwarded(state, server, space, epoch, session)
        }
        // No rule says which server the delegations behind such a proof have to
        // name, so it proves nothing.
        ViewerEvidence::SignedReadProof(_) => None,
    }
}

/// Repeats the checks a router's stream gets. The proof must also name
/// `server`, because a delegation counts only on the server it names
/// (IDENT-30), and an unproved binding would let the peer name any viewer.
fn forwarded(
    state: &Arc<HttpState>,
    server: &MlDsa65Did,
    space: MlDsa65Did,
    epoch: u64,
    session: &ForwardedSession,
) -> Option<Viewer> {
    let authority = state.authority();
    if !crate::interconnect::authorities_match(&session.authority, &authority) {
        return None;
    }
    let mut extensions = BTreeMap::from([(EXTENSION_BINDING_PROOF, session.binding_proof.clone())]);
    if let Some(delegation) = &session.delegation {
        extensions.insert(EXTENSION_DELEGATION, delegation.clone());
    }
    let header = StreamOpenHeader {
        session_id: [0; 16],
        principal: PrincipalId(session.principal),
        space,
        target_epoch: epoch,
        binding: Some(SessionBinding {
            slot: session.binding.slot,
            anchor: session.binding.anchor,
            render_validity_ms: session.binding.render_validity_ms,
            public_key: Box::new(session.binding.public_key.as_slice().try_into().ok()?),
        }),
        extensions,
    };
    header.check_binding_proof_for_authority(&authority).ok()?;
    let opened_on = header.opened_on().filter(|named| named == server)?;
    let delegation = header.delegation().ok()?;
    let lease = state
        .auth
        .deployment
        .admit_routed(
            header.principal,
            header.binding.as_ref(),
            true,
            delegation.as_ref(),
            &ClientKind::Row,
            &authority,
            None,
            Some(&opened_on),
            true,
        )
        .ok()?;
    let verified = lease.verified()?.capped_at_reader();
    let session = Session {
        principal: verified.access_principal(),
        session_signing_key: verified.signer().digest(),
        acts_for: verified.acts_for(),
    };
    let routing = register(state, &lease, session, verified)?;
    Some(Viewer { lease, routing })
}
