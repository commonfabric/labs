//! Review challenges and their consumption share the core's durable journal.

use crate::{HostResult, lifecycle::now};
use commonfabric_core_abi::space::{Nonce, Review, reviewed_verb};
use commonfabric_core_exec::space_instance::{ReviewError, Session, SpaceInstance};

pub(super) fn issue(
    core: &mut SpaceInstance,
    session: Session,
    m: &Review,
) -> HostResult<Option<Vec<u8>>> {
    let Some(verb) = reviewed_verb(m.verb_id) else {
        return Ok(None);
    };
    // RULING-PENDING(SPACE-25) Q22. The surface is signed at confirmation,
    // so a native control requests the same owner challenge as a terminal.
    match core.reviews().issue_nonce(
        m.space_id,
        verb,
        session.principal,
        session.acts_for,
        now() as i64,
        60_000,
    ) {
        Ok(n) => Ok(Nonce {
            seq: 1,
            request_id: m.request_id,
            nonce: n.nonce,
            expires_at_ms: n.expires_at_ms as u64,
        }
        .encode()),
        Err(ReviewError::Refused(_)) => Ok(None),
        Err(ReviewError::Store(e)) => Err(e.into()),
    }
}
