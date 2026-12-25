//! Checks the session transcript before an invocation reaches directory admission.
use crate::session::DeliveryOrigin;
use commonfabric_core_identity::{did_from_public_key, sha256, space_digest};
use commonfabric_core_kernel::trusted::interaction::Verifier;
use commonfabric_core_protocol::{
    administration::Options,
    interaction::{Action, Authority, Body, Save, Signed},
    protocol::EventMessage,
    source::{SaveResult, SourceMessage},
    wire::Writer,
};
use std::collections::{BTreeMap, VecDeque};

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
        if matches!(event.authority, Authority::Space(_))
            && (commonfabric_core_protocol::space::reviewed_verb(event.target.handler).is_none()
                || !directory.reserved_target(space, event.target.instance, event.plan_hash))
        {
            return None;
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
                    evidence: (!matches!(event.authority, Authority::Ordinary | Authority::Export))
                        .then(|| bytes.to_vec()),
                    dependencies: dependencies(&event.dependencies)?,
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

use crate::protocol::{ClientMessage, FrameMessage, Positions, ServerMessage};
use commonfabric_core_kernel::trusted::interaction::Review;

/// What the pages of a session show. A press names one of these deliveries.
#[derive(Default)]
pub(crate) struct Renders {
    subscriptions: BTreeMap<u32, Shown>,

    /// Number of kept deliveries.
    kept: usize,
}

/// One open subscription.
struct Shown {
    space: Vec<u8>,
    instance: Vec<u8>,
    view: u32,

    /// How far the server's clock was ahead of the device's when the view was
    /// requested, if the page stated its time.
    ahead_ms: Option<i64>,

    /// Its deliveries in the order of their sequence numbers. The last one is
    /// what the page shows once it has arrived.
    deliveries: VecDeque<Delivery>,
}

struct Delivery {
    seq: u64,
    positions: Positions,
    at: u64,
}

/// The delivery that a press names.
pub(crate) struct Render {
    pub view: u32,
    pub positions: Positions,
    pub at: u64,

    /// Until when the press can commit.
    pub until: u64,
}

impl Render {
    /// Whether history certainly reaches back to the delivery. The space keeps
    /// what an open session got in the last `validity` milliseconds (STORE-64).
    pub fn is_recent(&self, now: u64, validity: u64) -> bool {
        now.saturating_sub(self.at) <= validity
    }
}

/// Bounds the memory that the deliveries of a session take. Each subscription
/// keeps its latest one besides.
const MAX_DELIVERIES: usize = 65536;

impl Renders {
    /// Follows the subscriptions of the session. `sent_at_ms` is the device's
    /// time of the request, and `now` the server's.
    pub(crate) fn request(
        &mut self,
        request: &ClientMessage,
        main: bool,
        sent_at_ms: Option<u64>,
        now: u64,
    ) {
        let (id, opened) = match request {
            ClientMessage::Subscribe(m) => (m.sub_id, Some(m)),
            ClientMessage::Unsubscribe(m) => (m.sub_id, None),
            _ => return,
        };
        if let Some(closed) = self.subscriptions.remove(&id) {
            self.kept -= closed.deliveries.len();
        }
        if let Some(m) = opened.filter(|_| main && self.subscriptions.len() < 65536) {
            self.subscriptions.insert(
                id,
                Shown {
                    space: m.space.clone(),
                    instance: m.instance.clone(),
                    view: m.view,
                    ahead_ms: sent_at_ms.map(|sent| now as i64 - sent as i64),
                    deliveries: VecDeque::new(),
                },
            );
        }
    }

    pub(crate) fn delivered(&mut self, bytes: &[u8], seq: u64, at: u64, validity: u64) {
        if self.subscriptions.is_empty() || !matches!(bytes[5], 4 | 5) {
            return;
        }
        let kept = &mut self.kept;
        let mut add = |sub, positions| {
            let Some(Shown { deliveries, .. }) = self.subscriptions.get_mut(&sub) else {
                return;
            };
            // One message can hold two parts for a subscription.
            if let Some(last) = deliveries.back_mut().filter(|d| d.seq == seq) {
                last.positions = positions;
                return;
            }
            // The next delivery replaced the first one at the time it was sent.
            while deliveries.get(1).is_some_and(|next| {
                at.saturating_sub(next.at) > validity || *kept >= MAX_DELIVERIES
            }) {
                deliveries.pop_front();
                *kept -= 1;
            }
            deliveries.push_back(Delivery { seq, positions, at });
            *kept += 1;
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

    /// Returns the delivery that a review names, if the press can still commit.
    /// It can while the delivery is the latest one of its subscription, and for
    /// `validity` after the next one replaced it, because that one can still be
    /// on its way to the page. It can also be `validity` on its own way, and not
    /// longer (CLIENT-68).
    pub(crate) fn resolve(
        &self,
        event: &EventMessage,
        r: &Review,
        now: u64,
        validity: u64,
    ) -> Option<Render> {
        let sub = u32::from_le_bytes(r.path.get(..4)?.try_into().ok()?);
        let Shown {
            space,
            instance,
            view,
            ahead_ms,
            deliveries,
        } = self.subscriptions.get(&sub)?;
        let i = deliveries
            .binary_search_by_key(&r.render_seq, |d| d.seq)
            .ok()?;
        let Delivery { positions, at, .. } = &deliveries[i];
        // The error of the device's clock is in both of its times.
        let pressed = ahead_ms.map_or(*at, |ahead| {
            (event.created_at_ms as i64).saturating_add(ahead).max(0) as u64
        });
        let until = deliveries
            .get(i + 1)
            .map_or(pressed, |next| next.at.min(pressed))
            .saturating_add(validity);
        let mut pos = positions.space.to_le_bytes().to_vec();
        if let Some(user) = positions.user {
            pos.extend(user.to_le_bytes());
        }
        (validity != 0
            && r.render_seq != 0
            && *space == event.space
            && *instance == event.instance
            && *instance == r.instance_handle
            && r.row_handle == event.owning_row.as_ref().unwrap_or(instance).as_slice()
            && r.path.get(4..8)? == view.to_le_bytes()
            && pos == r.rendered_positions
            && (*at..=until).contains(&now))
        .then_some(Render {
            view: *view,
            positions: *positions,
            at: *at,
            until,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{FirstMessage, SubscribeMessage, ViewWindow};

    const SUB: u32 = 1;
    const VIEW: u32 = 4;
    const VALIDITY: u64 = 60_000;

    /// When a page whose clock is right subscribes.
    const OPENED: u64 = 1_000_000;

    /// Much later than `OPENED`.
    const LATER: u64 = 5_000_000;
    const POSITIONS: Positions = Positions {
        space: 7,
        user: None,
    };

    /// Subscribes at `OPENED`. The device states `sent_at_ms`, if it does.
    fn subscribe(renders: &mut Renders, sent_at_ms: Option<u64>) {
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
        renders.request(&subscribe, true, sent_at_ms, OPENED);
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
        };
        let review = Review {
            template_hash: [0; 32],
            action_node: 0,
            path: [SUB.to_le_bytes(), VIEW.to_le_bytes()].concat(),
            instance_handle: event.instance.clone(),
            row_handle: event.instance.clone(),
            rendered_positions: POSITIONS.space.to_le_bytes().to_vec(),
            render_seq,
            snapshot_digest: [0; 32],
            discloses_digest: [0; 32],
            inputs_digest: [0; 32],
        };
        (event, review)
    }

    /// Until when a press at `pressed` on the message `render_seq` can commit,
    /// if it can when it arrives at `now`.
    fn until(renders: &Renders, render_seq: u64, pressed: u64, now: u64) -> Option<u64> {
        let (event, review) = press(render_seq, pressed as f64);
        let render = renders.resolve(&event, &review, now, VALIDITY)?;
        Some(render.until)
    }

    #[test]
    fn a_press_can_name_what_a_page_shows_for_as_long_as_it_shows_it() {
        let mut renders = Renders::default();
        subscribe(&mut renders, Some(OPENED));
        deliver(&mut renders, 5, OPENED);
        let at_once = |renders: &Renders, seq, now| until(renders, seq, now, now);
        assert_eq!(at_once(&renders, 5, OPENED - 1), None);
        assert_eq!(at_once(&renders, 5, OPENED), Some(OPENED + VALIDITY));
        assert_eq!(at_once(&renders, 5, LATER), Some(LATER + VALIDITY));
        assert_eq!(at_once(&renders, 6, LATER), None);

        // The page can still show a view that a newer one is to replace.
        deliver(&mut renders, 8, LATER);
        let end = LATER + VALIDITY;
        assert_eq!(at_once(&renders, 5, end), Some(end));
        assert_eq!(at_once(&renders, 5, end + 1), None);
        assert_eq!(at_once(&renders, 8, end + 1), Some(end + 1 + VALIDITY));
    }

    #[test]
    fn a_press_that_was_late_on_its_way_is_refused_by_the_clock_of_the_device_alone() {
        // The connection stays open, and nothing is sent between the view and
        // the press. The device's clock is wrong by minutes, or is right.
        for wrong_by in [-300_000, 0, 300_000] {
            let device = |time: u64| time.checked_add_signed(wrong_by).unwrap();
            let mut renders = Renders::default();
            subscribe(&mut renders, Some(device(OPENED)));
            deliver(&mut renders, 5, OPENED);
            let arrives = |after| until(&renders, 5, device(LATER), LATER + after);
            let end = Some(LATER + 60_000);
            assert_eq!(arrives(0), end, "{wrong_by}");
            assert_eq!(arrives(59_000), end, "{wrong_by}");
            assert_eq!(arrives(61_000), None, "{wrong_by}");
        }
    }

    #[test]
    fn a_device_whose_clock_is_set_back_can_press_again_after_it_subscribes_again() {
        let mut renders = Renders::default();
        subscribe(&mut renders, Some(OPENED));
        deliver(&mut renders, 5, OPENED);
        let device = OPENED - 300_000;
        assert_eq!(until(&renders, 5, device, OPENED), None);
        subscribe(&mut renders, Some(device));
        deliver(&mut renders, 6, OPENED);
        assert!(until(&renders, 6, device, OPENED).is_some());
    }

    #[test]
    fn a_page_that_does_not_state_its_time_can_press_until_its_view_is_too_old() {
        let mut renders = Renders::default();
        subscribe(&mut renders, None);
        deliver(&mut renders, 5, OPENED);
        for pressed in [0, OPENED, LATER] {
            let arrives = |now| until(&renders, 5, pressed, now);
            assert_eq!(arrives(OPENED + 59_000), Some(OPENED + 60_000), "{pressed}");
            assert_eq!(arrives(OPENED + 61_000), None, "{pressed}");
        }
    }

    #[test]
    fn a_page_that_stood_longer_than_the_validity_is_not_rebuilt() {
        let mut renders = Renders::default();
        subscribe(&mut renders, Some(OPENED));
        deliver(&mut renders, 5, OPENED);
        let end = OPENED + VALIDITY;
        for (now, recent) in [(OPENED, true), (end, true), (end + 1, false)] {
            let (event, review) = press(5, now as f64);
            let render = renders.resolve(&event, &review, now, VALIDITY).unwrap();
            assert_eq!(render.is_recent(now, VALIDITY), recent, "{now}");
        }
    }

    #[test]
    fn a_session_keeps_only_the_deliveries_that_a_press_can_name() {
        let mut renders = Renders::default();
        subscribe(&mut renders, Some(OPENED));
        let second = OPENED + 10_000;
        let third = second + VALIDITY;
        for (seq, at) in [(5, OPENED), (6, second), (7, third), (8, third + 1)] {
            deliver(&mut renders, seq, at);
        }
        // The second one replaced the first, and more than the validity passed.
        assert_eq!(until(&renders, 5, third, third), None);
        assert_eq!(until(&renders, 6, third, third + 1), Some(third + VALIDITY));
        assert_eq!(renders.kept, 3);

        subscribe(&mut renders, Some(OPENED));
        assert_eq!(until(&renders, 8, third, third + 1), None);
        assert_eq!(renders.kept, 0);
    }
}
