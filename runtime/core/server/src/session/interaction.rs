//! Checks the session transcript before an invocation reaches directory admission.
use crate::session::DeliveryOrigin;
use commonfabric_core_identity::{did_from_public_key, sha256, space_digest};
use commonfabric_core_kernel::trusted::interaction::Verifier;
use commonfabric_core_protocol::{
    admin::SpaceVerbId,
    administration::Options,
    interaction::{Action, Authority, Body, Save, Signed},
    protocol::EventMessage,
    source::{SaveResult, SourceMessage},
    wire::Writer,
};
use std::collections::{BTreeMap, BTreeSet};

use super::Lease;

/// A socket dispatches one invocation at a time. Ordinary calls retain the
/// parsed event and detached signature. Reviewed and space gestures also
/// carry the signed envelope in the event's evidence.
pub(crate) enum Evidence {
    Event(Box<EventMessage>, InvocationProof),
    Save(Vec<u8>, Vec<u8>),
}

pub(crate) struct InvocationProof {
    // Set only after routing selects a mainline UI action or refresh.
    pub ui_dispatch: bool,
    pub export: bool,
    pub signature: Vec<u8>,
    pub seal: bool,
    pub paired: Option<Box<EventMessage>>,
    pub render_deadline: Option<u64>,
}

impl super::chain::Verified {
    /// The socket verified the entire CLIENT-65 envelope before dispatch.
    /// Argument resolution may rewrite a call, but never its evidence.
    pub(crate) fn reviewed_signature(&self, event: &EventMessage) -> Option<Vec<u8>> {
        let guard = self.invocation.lock().ok()?;
        let Evidence::Event(original, proof) = guard.as_ref()? else {
            return None;
        };
        (original.evidence.is_some()
            && original.evidence == event.evidence
            && original.instance == event.instance
            && original.handler == event.handler
            && original.plan == event.plan
            && original.owning_row == event.owning_row
            && original.space == event.space
            && original.created_at_ms == event.created_at_ms
            && original.client_event_id == event.client_event_id)
            .then(|| proof.signature.clone())
    }

    /// The caller signed the export namespace for this exact invocation.
    pub(crate) fn calls_export(&self, event: &EventMessage) -> bool {
        self.signed(event, |proof| proof.export).unwrap_or(false)
    }

    pub(crate) fn mark_ui_dispatch(&self, event: &EventMessage) {
        self.signed(event, |proof| proof.ui_dispatch = true);
    }

    /// Checks the origin before fan-out, while the submitting socket still
    /// holds the signed event. The other viewers never receive its receipt.
    fn ui_submission(&self, space: &[u8], id: &[u8]) -> bool {
        let Ok(guard) = self.invocation.lock() else {
            return false;
        };
        let Some(Evidence::Event(event, proof)) = guard.as_ref() else {
            return false;
        };
        proof.ui_dispatch
            && !proof.export
            && !proof.seal
            && proof.paired.is_none()
            && event.space == space
            && event.client_event_id == id
            && (event.evidence.is_none() || proof.render_deadline.is_some())
    }

    pub(crate) fn delivery_origin(&self, event: &EventMessage, committed: bool) -> DeliveryOrigin {
        if committed && self.ui_submission(&event.space, &event.client_event_id) {
            DeliveryOrigin::Gesture
        } else {
            DeliveryOrigin::Other
        }
    }

    pub(crate) fn paired_bytes(&self, event: &EventMessage) -> Option<usize> {
        self.signed(event, |proof| {
            proof.paired.as_ref().map(|edit| edit.arguments.len())
        })
        .flatten()
    }

    pub(crate) fn paired(&self, event: &EventMessage) -> Option<EventMessage> {
        self.signed(event, |proof| proof.paired.as_deref().cloned())
            .flatten()
    }

    pub(crate) fn sealing(&self, id: &[u8]) -> bool {
        let guard = self.invocation.lock().expect("socket invocation");
        matches!(guard.as_ref(),Some(Evidence::Event(event,proof)) if event.client_event_id==id && proof.seal || proof.paired.as_ref().is_some_and(|m|m.client_event_id==id))
    }

    pub(crate) fn render_deadline(&self, event: &EventMessage) -> Option<u64> {
        self.signed(event, |proof| proof.render_deadline).flatten()
    }

    pub(crate) fn signature_len(&self, event: &EventMessage) -> usize {
        self.signed(event, |proof| proof.signature.len())
            .unwrap_or_default()
    }

    pub(crate) fn invocation_proof(
        &self,
        event: &EventMessage,
    ) -> Option<commonfabric_core_store::signers::SignedBy> {
        self.signed(event, |proof| self.proof(&proof.signature))
            .flatten()
    }

    /// Pairs the session's key with a signature the session has verified,
    /// in the form a space's log holds one.
    fn proof(&self, signature: &[u8]) -> Option<commonfabric_core_store::signers::SignedBy> {
        Some(commonfabric_core_store::signers::SignedBy {
            key: **self.public_key.as_ref()?,
            signature: commonfabric_core_store::log::LoggedSignature::new(signature)?,
        })
    }

    pub(crate) fn save_signer(
        &self,
        id: &[u8],
    ) -> Option<commonfabric_core_store::signers::SignedBy> {
        let guard = self.invocation.lock().expect("socket invocation");
        let Evidence::Save(key, signature) = guard.as_ref()? else {
            return None;
        };
        (key == id).then(|| self.proof(signature)).flatten()
    }

    fn signed<T>(
        &self,
        event: &EventMessage,
        select: impl FnOnce(&mut InvocationProof) -> T,
    ) -> Option<T> {
        let mut guard = self.invocation.lock().expect("socket invocation");
        let Evidence::Event(original, bytes) = guard.as_mut()? else {
            return None;
        };
        (original.space == event.space
            && original.instance == event.instance
            && original.client_event_id == event.client_event_id
            && original.owning_row == event.owning_row
            && original.created_at_ms == event.created_at_ms)
            .then(|| select(bytes))
    }
}

#[derive(Default)]
pub(crate) struct Sequences {
    pending: BTreeMap<ReplyKey, Ticket>,
    spaces: BTreeMap<[u8; 32], Window>,
}

#[derive(Default)]
struct Window {
    high: u64,
    seen: BTreeMap<u64, [u8; 32]>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum ReplyKey {
    Event(Vec<u8>),
    Save(u32),
}
pub(crate) struct Ticket {
    pair_request: Option<u32>,
    space: [u8; 32],
    seq: u64,
    digest: [u8; 32],
}
pub(crate) enum Invocation {
    Event(EventMessage, Option<[u8; 16]>),
    Save(SourceMessage),
}
pub(crate) struct VerifiedEvent {
    pub export: bool,
    pub signature: Vec<u8>,
    pub review: Option<Box<commonfabric_core_kernel::trusted::interaction::Review>>,
    pub request_id: u32,
    pub message: Invocation,
    pub options: Options,
    pub ticket: Ticket,
    pub burst: Option<commonfabric_core_protocol::interaction::SealedBurst>,
    pub digest: [u8; 32],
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
        let key = lease.verified()?.public_key?;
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
        if i.client_event_id.len() > commonfabric_core_protocol::MAX_IDENTIFIER_BYTES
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
        let mut ticket = Ticket {
            pair_request: None,
            space,
            seq: i.event_seq,
            digest: sha256(&payload),
        };
        if let Action::Save(save) = &i.action {
            let (msg, mut options) = decode_save(save, signed.request_id, space)?;
            options.branch = i.branch;
            options.client_event_id = Some(i.client_event_id.clone());
            return Some(VerifiedEvent {
                export: false,
                signature: signed.signature,
                request_id: signed.request_id,
                review: None,
                burst: None,
                digest: verifier.space_digest,
                message: Invocation::Save(msg),
                options,
                ticket,
            });
        }
        let Action::Event(event) = &i.action else {
            return None;
        };
        let burst = event.sealed_burst.clone();
        if burst.is_some() {
            ticket.pair_request = Some(signed.request_id);
        }
        if matches!(event.authority, Authority::Guest(_)) {
            return None;
        }
        let handler = event.target.handler;
        let reserved = || directory.reserved_target(space, event.target.instance, event.plan_hash);
        match event.authority {
            Authority::SpaceConfirmation(_)
                if handler != SpaceVerbId::Recover as u32 || !reserved() =>
            {
                return None;
            }
            Authority::Space(_)
                if commonfabric_core_protocol::space::reviewed_verb(handler).is_none()
                    || !reserved() =>
            {
                return None;
            }
            _ => {}
        }
        Some(VerifiedEvent {
            export: matches!(event.authority, Authority::Export),
            signature: signed.signature,
            request_id: signed.request_id,
            burst,
            digest: verifier.space_digest,
            review: match &event.authority {
                Authority::Reviewed(r) => Some(r.clone()),
                _ => None,
            },
            message: Invocation::Event(
                EventMessage {
                    client_event_id: i.client_event_id.clone(),
                    space: space.to_vec(),
                    instance: event.target.instance.to_vec(),
                    plan: Some(event.plan_hash),
                    handler: event.target.handler,
                    created_at_ms: i.created_at_ms as f64,
                    owning_row: event.target.owning_row.map(|r| r.to_vec()),
                    arguments: event.arguments.clone(),
                    session_values: event.session_scope_values.clone(),
                    evidence: matches!(
                        event.authority,
                        Authority::Reviewed(_) | Authority::Space(_)
                    )
                    .then(|| bytes.to_vec()),
                    dependencies: dependencies(&event.dependencies)?,
                    statement: event.statement.clone(),
                },
                event.after_burst_id,
            ),
            options: Options {
                branch: i.branch,
                ..Default::default()
            },
            ticket,
        })
    }
}

fn decode_save(save: &Save, request_id: u32, space: [u8; 32]) -> Option<(SourceMessage, Options)> {
    // Reuse the source decoder for the ABI bundle, lock edits and condition.
    let (&mode, edits) = save.compile_options.split_first()?;
    let mut w = Writer::message(8);
    w.u32(request_id).ok()?;
    w.u32(32).ok()?;
    w.bytes(&space).ok()?;
    w.bytes(&save.bundle).ok()?;
    w.byte(mode).ok()?;
    w.byte(save.expected_plan_hash.is_some().into()).ok()?;
    if let Some(hash) = save.expected_plan_hash {
        w.bytes(&hash).ok()?;
    }
    w.u32(u32::from(!edits.is_empty()) + u32::from(!save.condition.is_empty()))
        .ok()?;
    for (tag, value) in [(7, save.condition.as_slice()), (14, edits)] {
        if !value.is_empty() {
            w.byte(tag).ok()?;
            w.u32(value.len().try_into().ok()?).ok()?;
            w.bytes(value).ok()?;
        }
    }
    let raw = w.finish_fields();
    let (message, options) = SourceMessage::decode_with(&raw)?;
    if message.encode_with(&options)? != raw {
        return None;
    }
    Some((message, options))
}

impl Sequences {
    pub(crate) fn reserve(&mut self, ticket: Ticket, event: Option<&[u8]>, request: u32) -> bool {
        let key = event.map_or(ReplyKey::Save(request), |id| ReplyKey::Event(id.to_vec()));
        if let Some(p) = self.pending.get(&key) {
            return p.digest == ticket.digest;
        }
        if self.pending.len() >= 65536
            || self.spaces.len() >= 1024 && !self.spaces.contains_key(&ticket.space)
        {
            return false;
        }
        let w = self.spaces.entry(ticket.space).or_default();
        if ticket.seq <= w.high.saturating_sub(256)
            || w.seen
                .get(&ticket.seq)
                .is_some_and(|digest| *digest != ticket.digest)
            || self
                .pending
                .values()
                .any(|p| p.space == ticket.space && p.seq == ticket.seq)
        {
            return false;
        }
        if !w.seen.contains_key(&ticket.seq) {
            self.pending.insert(key, ticket);
        }
        true
    }

    // Only a durable decision advances the window. Reservations prevent two
    // concurrent, distinct invocations from claiming the same sequence.
    fn finish(&mut self, key: ReplyKey, admitted: bool) {
        let Some(t) = self.pending.remove(&key) else {
            return;
        };
        if !admitted {
            return;
        }
        let w = self.spaces.entry(t.space).or_default();
        w.high = w.high.max(t.seq);
        w.seen.insert(t.seq, t.digest);
        w.seen.retain(|seq, _| *seq > w.high.saturating_sub(256));
    }
    pub(crate) fn delivered(
        &mut self,
        bytes: &[u8],
        session: u32,
    ) -> Option<commonfabric_core_protocol::interaction::Failure> {
        use crate::protocol::call::{Detail, Limit};
        use crate::protocol::{FrameMessage, Outcome};
        use commonfabric_core_protocol::interaction::{Failure, Reason};
        if self.pending.is_empty() {
            return None;
        }
        if bytes[5] == 5
            && let Ok((frame, _)) = FrameMessage::decode_batch(bytes)
        {
            for r in frame.replies {
                if let Outcome::Rejected { reason } = &r.kind
                    && let Some(Detail::Limit {
                        limit: Limit::EventBytes,
                        value,
                    }) = reason.detail()
                    && let Some(request_id) = self
                        .pending
                        .get(&ReplyKey::Event(r.client_event_id.clone()))
                        .and_then(|t| t.pair_request)
                {
                    self.finish(ReplyKey::Event(r.client_event_id.clone()), false);
                    return Some(Failure {
                        session,
                        seq: 1,
                        request_id,
                        client_event_id: r.client_event_id,
                        reason: Reason::BudgetBatchPair(*value),
                    });
                }
                self.finish(
                    ReplyKey::Event(r.client_event_id),
                    matches!(
                        r.kind,
                        Outcome::Receipt(_) | Outcome::Committed { .. } | Outcome::Refused { .. }
                    ),
                );
            }
        } else if bytes[5] == 10
            && let Some(SourceMessage::SavePatternResult {
                request_id, result, ..
            }) = SourceMessage::decode(bytes)
        {
            self.finish(
                ReplyKey::Save(request_id),
                matches!(result, SaveResult::Accepted { .. } | SaveResult::Refused),
            );
        }
        None
    }
}

use crate::protocol::{Choice, ClientMessage, FrameMessage, Positions, ServerMessage};
use commonfabric_core_kernel::trusted::interaction::Review;

#[derive(Default)]
pub(crate) struct Renders {
    subscriptions: BTreeMap<u32, (Vec<u8>, Vec<u8>, u32)>,

    /// Deliveries by subscription and sequence number.
    history: BTreeMap<(u32, u64), Render>,

    /// The subscriptions to an instance that a private value chose.
    private: BTreeSet<u32>,
}

#[derive(Clone)]
pub(crate) struct Render {
    pub view: u32,
    /// The positions of this delivery. The client gets [`Positions::TOLD`] for
    /// each (CLIENT-15).
    pub positions: Positions,
    pub at: u64,

    /// Until when a press can name this delivery. There is no end while it is
    /// the latest one of its subscription.
    pub until: u64,
}

impl Render {
    /// Whether history certainly reaches back to the delivery. The space keeps
    /// what an open session got in the last `validity` milliseconds (STORE-64).
    pub fn is_recent(&self, now: u64, validity: u64) -> bool {
        now.saturating_sub(self.at) <= validity
    }
}

/// The signed path starts with the subscription and view. A nested control
/// also names its application steps before the JSON gesture.
pub(crate) fn gesture_payload<'a>(event: &EventMessage, review: &'a Review) -> Option<&'a [u8]> {
    use commonfabric_core_protocol::wire::Reader;
    let mut path = Reader::payload(&review.path);
    let sub = path.u32().ok()?;
    path.u32().ok()?;
    if let Some(control) = crate::lifecycle::statement::read(&event.statement)
        .ok()?
        .and_then(|s| s.control)
    {
        let at = control.at;
        if sub != control.sub_id
            || at.space != event.space.as_slice()
            || at.instance != event.instance.as_slice()
        {
            return None;
        }
        if !at.path.is_empty() {
            if Some(at.plan) != event.plan || path.u32().ok()? as usize != at.path.len() {
                return None;
            }
            for step in at.path {
                if step.template != path.u32().ok()?
                    || step.row != path.fixed::<32>().ok()?
                    || step.slot != path.u32().ok()?
                {
                    return None;
                }
            }
        }
    }
    Some(path.remaining())
}

impl Render {
    /// The position field of the delivery as the client signs it.
    fn delivered_positions(&self) -> Vec<u8> {
        let fields = 1 + usize::from(self.positions.user.is_some());
        Positions::TOLD.to_le_bytes().repeat(fields)
    }
}

impl Renders {
    pub(crate) fn request(&mut self, request: &ClientMessage, main: bool) {
        let id = match request {
            ClientMessage::Subscribe(m) => {
                self.subscriptions.remove(&m.sub_id);
                self.private.remove(&m.sub_id);
                if main && self.subscriptions.len() < 65536 {
                    self.subscriptions
                        .insert(m.sub_id, (m.space.clone(), m.instance.clone(), m.view));
                }
                m.sub_id
            }
            ClientMessage::Unsubscribe(m) => {
                self.subscriptions.remove(&m.sub_id);
                self.private.remove(&m.sub_id);
                m.sub_id
            }
            _ => return,
        };
        self.history.retain(|(sub, _), _| *sub != id);
    }

    /// Records the view that the server chose for a subscription to the page of
    /// an instance, and what the subscription says of the choice.
    pub(crate) fn page(&mut self, sub: u32, view: u32, choice: Choice) {
        if let Some(subscription) = self.subscriptions.get_mut(&sub) {
            subscription.2 = view;
        }
        if choice == Choice::Private && self.private.len() < 65536 {
            self.private.insert(sub);
        }
    }

    pub(crate) fn choice(&self, sub: u32) -> Choice {
        if self.private.contains(&sub) || self.private.len() >= 65536 {
            Choice::Private
        } else {
            Choice::Public
        }
    }

    pub(crate) fn delivered(&mut self, bytes: &[u8], seq: u64, at: u64, validity: u64) {
        if self.subscriptions.is_empty() || !matches!(bytes[5], 4 | 5) {
            return;
        }
        let mut add = |sub: u32, positions| {
            let Some((_, _, view)) = self.subscriptions.get(&sub) else {
                return;
            };
            let earlier = (sub, 0)..(sub, seq);
            if let Some((_, replaced)) = self.history.range_mut(earlier.clone()).next_back() {
                replaced.until = at.saturating_add(validity);
            }
            while let Some((&oldest, render)) = self.history.range(earlier.clone()).next()
                && (render.until < at || self.history.len() >= 65536)
            {
                self.history.remove(&oldest);
            }
            self.history.insert(
                (sub, seq),
                Render {
                    view: *view,
                    positions,
                    at,
                    until: u64::MAX,
                },
            );
        };
        if bytes[5] == 4
            && let Ok(ServerMessage::First(m)) = ServerMessage::decode(bytes)
        {
            add(m.sub_id, m.positions);
        } else if bytes[5] == 5
            && let Ok((frame, _)) = FrameMessage::decode_batch(bytes)
        {
            for d in frame.deltas {
                add(d.sub_id, d.positions);
            }
        }
    }

    /// Returns the delivery that a review names, if a press can still name it.
    /// It can while the delivery is the latest one of its subscription, and for
    /// `validity` after the next one was sent, which can still be on its way to
    /// the page (CLIENT-68).
    pub(crate) fn resolve(
        &self,
        event: &EventMessage,
        r: &Review,
        now: u64,
        validity: u64,
    ) -> Option<Render> {
        gesture_payload(event, r)?;
        let sub = u32::from_le_bytes(r.path.get(..4)?.try_into().ok()?);
        let (space, instance, view) = self.subscriptions.get(&sub)?;
        let render = self.history.get(&(sub, r.render_seq))?;
        (validity != 0
            && r.render_seq != 0
            && *space == event.space
            && *instance == event.instance
            && *instance == r.instance_handle
            && r.row_handle == event.owning_row.as_ref().unwrap_or(instance).as_slice()
            && r.path.get(4..8)? == view.to_le_bytes()
            && render.delivered_positions() == r.rendered_positions
            && (render.at..=render.until).contains(&now))
        .then(|| render.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{FirstMessage, SubscribeMessage, ViewWindow};

    const SUB: u32 = 1;
    const VIEW: u32 = 4;
    const VALIDITY: u64 = 60;
    const POSITIONS: Positions = Positions {
        space: 7,
        user: None,
    };

    fn subscribe(renders: &mut Renders) {
        let subscribe = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: SUB,
            request_id: 1,
            space: vec![2; 32],
            instance: vec![3; 32],
            view: VIEW,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 64,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        });
        renders.request(&subscribe, true);
    }

    /// Sends the subscription a view as the message `seq`.
    fn deliver(renders: &mut Renders, seq: u64, at: u64) {
        let view = ServerMessage::First(FirstMessage {
            seq,
            sub_id: SUB,
            request_id: 1,
            positions: POSITIONS,
            dictionaries: Default::default(),
            rows: vec![],
            support_rows: vec![],
            changes: None,
        });
        renders.delivered(&view.encode().unwrap(), seq, at, VALIDITY);
    }

    /// A press on the view that the message `render_seq` delivered.
    fn press(render_seq: u64, created_at_ms: f64) -> (EventMessage, Review) {
        let event = EventMessage {
            client_event_id: vec![1; 32],
            space: vec![2; 32],
            instance: vec![3; 32],
            plan: None,
            handler: 0,
            created_at_ms,
            owning_row: None,
            arguments: vec![],
            session_values: vec![],
            dependencies: vec![],
            evidence: None,
            statement: vec![],
        };
        let review = Review {
            template_hash: [0; 32],
            action_node: 0,
            path: [SUB.to_le_bytes(), VIEW.to_le_bytes()].concat(),
            instance_handle: event.instance.clone(),
            row_handle: event.instance.clone(),
            rendered_positions: Positions::TOLD.to_le_bytes().to_vec(),
            render_seq,
            snapshot_digest: [0; 32],
            discloses_digest: [0; 32],
            inputs_digest: [0; 32],
            acts: vec![],
        };
        (event, review)
    }

    /// Whether a press on the message `render_seq` can commit at `now`.
    fn valid(renders: &Renders, render_seq: u64, now: u64) -> bool {
        // The clock of the device takes no part in it.
        let [slow, right, fast] = [0., now as f64, 1e12].map(|created_at_ms| {
            let (event, review) = press(render_seq, created_at_ms);
            renders.resolve(&event, &review, now, VALIDITY).is_some()
        });
        assert_eq!((slow, fast), (right, right), "{render_seq} {now}");
        right
    }

    #[test]
    fn a_press_cannot_move_between_rows_subscriptions_or_instances() {
        use commonfabric_core_protocol::{
            place::{Occurrence, Step},
            statement::{Control, Statement},
        };
        let mut renders = Renders::default();
        subscribe(&mut renders);
        deliver(&mut renders, 5, 1000);
        let (mut event, mut review) = press(5, 1000.);
        let step = Step {
            template: 23,
            row: [6; 32],
            slot: 2,
        };
        let at = Occurrence {
            space: [2; 32],
            instance: [3; 32],
            plan: [8; 32],
            template: 9,
            row: None,
            path: vec![step],
            mount: 10,
        };
        event.plan = Some(at.plan);
        event.statement = Statement {
            control: Some(Control {
                sub_id: SUB,
                node: 0,
                at,
            }),
            ..Default::default()
        }
        .encode()
        .unwrap();
        review.row_handle = step.row.to_vec();
        event.owning_row = Some(review.row_handle.clone());
        review.path.extend(1u32.to_le_bytes());
        review.path.extend(step.template.to_le_bytes());
        review.path.extend(step.row);
        review.path.extend(step.slot.to_le_bytes());
        review.path.extend(b"{}");
        let accepts = |event: &EventMessage, review: &Review| {
            renders.resolve(event, review, 1000, VALIDITY).is_some()
        };
        assert!(accepts(&event, &review));
        assert_eq!(gesture_payload(&event, &review), Some(&b"{}"[..]));
        for offset in [0, 8, 12, 16, 48] {
            review.path[offset] ^= 1;
            assert!(!accepts(&event, &review));
            review.path[offset] ^= 1;
        }
        event.instance[0] ^= 1;
        assert!(!accepts(&event, &review));
    }

    #[test]
    fn a_press_can_name_what_a_page_shows_for_as_long_as_it_shows_it() {
        let mut renders = Renders::default();
        subscribe(&mut renders);
        deliver(&mut renders, 5, 1000);
        assert!(!valid(&renders, 5, 999));
        assert!(valid(&renders, 5, 1000));
        assert!(valid(&renders, 5, 900_000));
        assert!(!valid(&renders, 6, 900_000));

        // The page can still show a view while the next one is on its way.
        deliver(&mut renders, 8, 900_000);
        assert!(valid(&renders, 5, 900_060));
        assert!(!valid(&renders, 5, 900_061));
        assert!(valid(&renders, 8, 900_061));
    }

    #[test]
    fn a_page_that_stood_longer_than_the_validity_is_not_rebuilt() {
        let mut renders = Renders::default();
        subscribe(&mut renders);
        deliver(&mut renders, 5, 1000);
        for (now, recent) in [(1000, true), (1060, true), (1061, false)] {
            let (event, review) = press(5, now as f64);
            let render = renders.resolve(&event, &review, now, VALIDITY).unwrap();
            assert_eq!(render.is_recent(now, VALIDITY), recent, "{now}");
        }
    }

    #[test]
    fn a_new_delivery_removes_those_that_a_press_can_no_longer_name() {
        let mut renders = Renders::default();
        subscribe(&mut renders);
        for (seq, at) in [(5, 1000), (6, 1010), (7, 1070), (8, 1071)] {
            deliver(&mut renders, seq, at);
        }
        // The second one replaced the first at 1010, and 60 passed since then.
        let kept: Vec<_> = renders.history.keys().map(|(_, seq)| *seq).collect();
        assert_eq!(kept, [6, 7, 8]);
        assert!(valid(&renders, 6, 1130));
        assert!(!valid(&renders, 6, 1131));

        // The view of an earlier subscription is not one of the present one.
        subscribe(&mut renders);
        assert!(!valid(&renders, 8, 1071));
        assert!(renders.history.is_empty());
    }
}
