//! Checks the session transcript before an invocation reaches directory admission.
use commonfabric_core_identity::{did_from_public_key, sha256, space_digest};
use commonfabric_core_kernel::trusted::interaction::Verifier;
use commonfabric_core_protocol::{
    interaction::{Action, Authority, Body, Signed},
    protocol::EventMessage,
};
use std::collections::BTreeMap;

use super::Lease;

#[derive(Default)]
pub(crate) struct Sequences {
    // The digest allows a byte-identical busy retry without retaining arguments.
    spaces: BTreeMap<[u8; 32], Window>,
}

#[derive(Default)]
struct Window {
    high: u64,
    seen: BTreeMap<u64, [u8; 32]>,
}

pub(crate) struct VerifiedEvent {
    pub message: EventMessage,
    pub branch: Option<u64>,
    pub after: Option<[u8; 16]>,
}

fn dependencies(bytes: &[u8]) -> Option<Vec<Vec<u8>>> {
    if bytes.is_empty() {
        return Some(vec![]);
    }
    let mut reader = commonfabric_core_protocol::wire::Reader::payload(bytes);
    let count = reader.count(65_536, 5).ok()?;
    let mut seen = std::collections::BTreeSet::new();
    let mut ids = Vec::with_capacity(count);
    for _ in 0..count {
        let n = reader.u32().ok()? as usize;
        if !(1..=commonfabric_core_protocol::MAX_IDENTIFIER_BYTES).contains(&n) {
            return None;
        }
        let id = reader.take(n).ok()?;
        if !seen.insert(id) {
            return None;
        }
        ids.push(id.to_vec());
    }
    reader.finish().ok()?;
    Some(ids)
}

impl Sequences {
    pub(crate) fn event(
        &mut self,
        lease: &Lease,
        directory: &crate::directory::Directory,
        bytes: &[u8],
    ) -> Option<VerifiedEvent> {
        let signed = Signed::decode(bytes).ok()?;
        let key = lease.verified()?.public_key;
        let binding = &lease.interaction;
        let verifier = Verifier {
            slot: binding.session_slot,
            anchor: binding.session_anchor,
            space_digest: space_digest(&signed.space),
        };
        // Paired invocations require one atomic admission for both keys.
        let Body::Invoke(i) = &signed.body else {
            return None;
        };
        let Action::Event(event) = &i.action else {
            return None;
        };
        if !matches!(event.authority, Authority::Ordinary | Authority::Space(_))
            || event
                .after_burst_id
                .is_some_and(|id| id == i.client_event_id.as_slice())
            || event.sealed_burst.is_some()
            || i.created_at_ms > (1 << 53) - 1
            || i.event_seq == 0
        {
            return None;
        }
        let payload = signed.payload(verifier.anchor, None, sha256).ok()?;
        if !verifier.verify(
            signed.session_slot,
            &payload,
            &signed.signature,
            |message, sig| {
                commonfabric_core_identity::verify_indexed(
                    &key,
                    verifier.slot,
                    signed.session_slot,
                    message,
                    sig,
                )
                .is_ok()
            },
        ) {
            return None;
        }
        let space = did_from_public_key(signed.space.as_slice().try_into().ok()?).digest();
        if matches!(event.authority, Authority::Space(_))
            && (!matches!(event.target.handler, 1..=5 | 7)
                || !directory.reserved_target(space, event.target.instance, event.plan_hash))
        {
            return None;
        }
        if self.spaces.len() >= 1024 && !self.spaces.contains_key(&space) {
            return None;
        }
        let window = self.spaces.entry(space).or_default();
        let digest = sha256(&payload);
        let seq = i.event_seq;
        if seq <= window.high.saturating_sub(256)
            || window.seen.get(&seq).is_some_and(|known| *known != digest)
        {
            return None;
        }
        window.high = window.high.max(seq);
        window.seen.insert(seq, digest);
        while window
            .seen
            .first_key_value()
            .is_some_and(|(n, _)| *n <= window.high.saturating_sub(256))
        {
            window.seen.pop_first();
        }
        Some(VerifiedEvent {
            message: EventMessage {
                client_event_id: i.client_event_id.clone(),
                space: space.to_vec(),
                instance: event.target.instance.to_vec(),
                plan: Some(event.plan_hash),
                handler: event.target.handler,
                created_at_ms: i.created_at_ms as f64,
                owning_row: event.target.owning_row.map(|r| r.to_vec()),
                arguments: event.arguments.clone(),
                session_values: event.session_scope_values.clone(),
                evidence: matches!(event.authority, Authority::Space(_)).then(|| bytes.to_vec()),
                dependencies: dependencies(&event.dependencies)?,
            },
            branch: i.branch,
            after: event.after_burst_id,
        })
    }
}
