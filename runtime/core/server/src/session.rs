//! Connection identity, sequence numbering, and bounded outbound delivery.

use std::{
    collections::{BTreeMap, HashSet, VecDeque},
    sync::{Arc, Mutex},
};

use commonfabric_core_exec::label_test::Authenticate;
use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_store::events::PrincipalId;
use tokio::sync::{OwnedSemaphorePermit, mpsc};
use tokio_util::sync::CancellationToken;

use crate::protocol::{
    FirstMessage, FrameMessage, Identifier, Positions, ServerMessage, SubscribeMessage,
    WindowMessage,
};

/// A connection identifier unique within the space worker.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SessionId(pub u64);

/// The authenticated identity passed into the core with each request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ActingSession {
    pub id: SessionId,
    pub principal: PrincipalId,
}

pub(crate) struct Session {
    pub delivery: std::sync::OnceLock<(
        crate::lifecycle::chain::Verified,
        crate::exec_core::ReceiptHandle,
    )>,
    pub acting: ActingSession,
    /// IDENT-4. The challenge authenticates the signing key for this connection.
    signing_key: PrincipalId,
    pub finished: CancellationToken,
    pub closed: CancellationToken,
    busy: Mutex<HashSet<Identifier>>,
    output: Mutex<Output>,
    _slot: OwnedSemaphorePermit,
}

struct Subscription {
    request: SubscribeMessage,

    /// The request that opened the view, which later windows and
    /// replacements do not change.
    opened: u32,
    needs_resync: bool,
    sent: Option<Positions>,
}

struct Output {
    seq: u64,
    messages: mpsc::Sender<Outbound>,
    handoff: Option<mpsc::OwnedPermit<Outbound>>,
    pending: VecDeque<Packet>,
    clearing: usize,
    /// Pending updates of editors. One change can reach every editor of a page,
    /// so only their bytes are limited.
    editing: usize,
    bytes: usize,
    max_bytes: usize,
    max_messages: usize,
    replies_due: usize,
    subscriptions: BTreeMap<u32, Subscription>,
}

impl Output {
    fn sent(&mut self, positions: impl IntoIterator<Item = (u32, Positions)>) {
        for (id, position) in positions {
            if let Some(sub) = self.subscriptions.get_mut(&id) {
                sub.sent = Some(position);
            }
        }
    }

    /// Whether the session has room for one more packet. Only the bytes of an
    /// editor's packet count.
    fn fits(&self, kind: PacketKind, size: usize) -> bool {
        let counted = self.pending.len() - self.clearing - self.editing;
        (kind == PacketKind::Editor || counted < self.max_messages)
            && size <= self.max_bytes - self.bytes
    }

    /// Keeps replies and the history required by checked removals. A removal
    /// can name a row introduced by an earlier packet in the same queue.
    fn invalidate(&mut self, ending: &[u32]) {
        let mut keep = self
            .pending
            .iter()
            .rposition(|packet| {
                packet.kind == PacketKind::Terminal
                    || packet.positions.iter().any(|(id, _)| ending.contains(id))
            })
            .map_or(0, |index| index + 1);
        self.pending.retain_mut(|packet| {
            if keep != 0 {
                keep -= 1;
                return true;
            }
            if packet.kind == PacketKind::Delta {
                return false;
            }
            // A settlement can follow an earlier, discarded delta. Advancing
            // its cursor would skip that hole when computing the catch-up.
            if !packet.positions.is_empty()
                && let Ok(ServerMessage::Frame(frame)) = ServerMessage::decode(&packet.bytes)
                && !frame.replies.is_empty()
            {
                packet.bytes = outcomes_only(frame).encode().expect("Valid outcomes");
                packet.positions.clear();
            }
            true
        });
        self.bytes = self.pending.iter().map(Packet::queued_bytes).sum();
        for sub in self.subscriptions.values_mut() {
            sub.needs_resync = true;
        }
        self.notify();
    }

    fn push(&mut self, packet: Packet) {
        self.bytes += packet.queued_bytes();
        if packet.kind == PacketKind::Terminal {
            self.clearing += 1;
        }
        if packet.kind == PacketKind::Editor {
            self.editing += 1;
        }
        self.pending.push_back(packet);
        self.notify();
    }

    fn hand_off(&mut self, packet: Packet) {
        let writer = self.handoff.take().expect("Waiting socket writer");
        writer.send(Outbound(Some(packet)));
    }

    fn notify(&self) {
        // A single wake covers all queued writes and any pending resync.
        let _ = self.messages.try_send(Outbound(None));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum PacketKind {
    Delta,
    Reply,
    Terminal,
    Editor,
}

/// Carried with a single checked batch, never inferred from the viewer.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum DeliveryOrigin {
    #[default]
    Other,
    Gesture,
}

pub(crate) struct Packet {
    /// Local scheduling metadata for a contiguous delta from a UI commit.
    pub(crate) origin: DeliveryOrigin,
    pub bytes: Vec<u8>,

    /// Checked head for a subscribe reply encoded as a catch-up frame.
    pub baseline: Option<Box<crate::resolve::MountIdentity>>,

    kind: PacketKind,
    positions: Vec<(u32, Positions)>,
}

impl Packet {
    // A terminal frame occupies a retiring subscription's slot until the
    // writer takes it. Like a resync, it can exceed the normal byte budget.
    fn queued_bytes(&self) -> usize {
        if self.kind == PacketKind::Terminal {
            0
        } else {
            self.bytes.len() + self.baseline.as_ref().map_or(0, |head| head.queued_bytes())
        }
    }
}

fn positions(message: &ServerMessage) -> Vec<(u32, Positions)> {
    match message {
        ServerMessage::First(first) => vec![(first.sub_id, first.positions)],
        ServerMessage::Frame(frame) => frame
            .deltas
            .iter()
            .map(|d| (d.sub_id, d.positions))
            .collect(),
        _ => vec![],
    }
}

fn outcomes_only(frame: FrameMessage) -> ServerMessage {
    ServerMessage::Frame(FrameMessage {
        seq: 1,
        outcomes: frame.outcomes,
        replies: frame.replies,
        ..Default::default()
    })
}

/// A queue wake or a replacement handed directly to the waiting socket.
pub(crate) struct Outbound(Option<Packet>);

/// CLIENT-65. A representative signs the review as its own key. The
/// installation payload still names the acting principal.
impl Authenticate for Session {
    fn verify(&self, message: &[u8], evidence: &[u8]) -> bool {
        crate::plans::ReviewedSurface(MlDsa65Did::from_digest(self.signing_key.0))
            .verify(message, evidence)
    }
}

impl Session {
    pub(crate) fn authenticated(
        acting: ActingSession,
        signing_key: PrincipalId,
        max_messages: usize,
        max_bytes: usize,
        slot: OwnedSemaphorePermit,
    ) -> (Arc<Self>, mpsc::Receiver<Outbound>) {
        let (messages, receiver) = mpsc::channel(1);
        let session = Arc::new(Self {
            delivery: Default::default(),
            acting,
            signing_key,
            finished: CancellationToken::new(),
            closed: CancellationToken::new(),
            busy: Mutex::default(),
            output: Mutex::new(Output {
                seq: 0,
                messages,
                bytes: 0,
                max_bytes,
                max_messages,
                handoff: None,
                pending: VecDeque::new(),
                clearing: 0,
                editing: 0,
                replies_due: 0,
                subscriptions: BTreeMap::new(),
            }),
            _slot: slot,
        });
        (session, receiver)
    }

    pub fn depends_on_busy(&self, dependencies: &[Identifier]) -> bool {
        let busy = self.busy.lock().expect("busy event lock");
        dependencies.iter().any(|id| busy.contains(id))
    }

    pub fn clear_busy(&self, id: &[u8]) {
        self.busy.lock().expect("busy event lock").remove(id);
    }

    /// Records a busy outcome and reports when the session must reconnect.
    pub fn mark_busy(&self, id: &[u8], limit: usize) -> bool {
        let mut busy = self.busy.lock().expect("busy event lock");
        if busy.len() >= limit {
            return !busy.contains(id);
        }
        busy.insert(id.to_vec());
        false
    }

    pub fn expect_reply(&self) {
        self.output.lock().expect("session output lock").replies_due += 1;
    }

    pub fn subscribed(&self, mut request: SubscribeMessage) {
        request.positions = None;
        self.output
            .lock()
            .expect("session output lock")
            .subscriptions
            .insert(
                request.sub_id,
                Subscription {
                    opened: request.request_id,
                    request,
                    needs_resync: false,
                    sent: None,
                },
            );
    }

    pub fn window(&self, message: WindowMessage) {
        let mut output = self.output.lock().expect("session output lock");
        if let Some(sub) = output.subscriptions.get_mut(&message.sub_id) {
            sub.request.window = message.window;
            sub.request.request_id = sub.request.request_id.max(message.request_id);
        }
    }

    /// Ends an open view, if `sub_id` is one, and tells the client to subscribe
    /// again after `wait` (CLIENT-25). `request_id` names the request of a view
    /// that is not open. The message counts as a reply, so a caller that answers
    /// no request calls `expect_reply` first.
    pub fn reopen(&self, sub_id: u32, request_id: u32, wait: std::time::Duration) {
        let ended = self
            .output
            .lock()
            .expect("session output lock")
            .subscriptions
            .remove(&sub_id);
        self.send(ServerMessage::Refusal(crate::protocol::RefusalMessage {
            seq: 0,
            sub_id,
            request_id: ended.map_or(request_id, |view| view.opened),
            reason: crate::exec_core::refused::busy(wait),
        }));
    }

    pub fn unsubscribed(&self, id: u32) {
        self.output
            .lock()
            .expect("session output lock")
            .subscriptions
            .remove(&id);
    }

    /// Takes one replacement at a time so a one-message queue can recover
    /// any number of subscriptions. Only the space worker calls this.
    pub fn resync_request(&self) -> Option<SubscribeMessage> {
        let mut output = self.output.lock().expect("session output lock");
        if output.handoff.is_none() || output.replies_due != 0 || self.closed.is_cancelled() {
            return None;
        }
        let Some(sub) = output.subscriptions.values_mut().find(|s| s.needs_resync) else {
            // An unsubscribe already in the worker queue won the race.
            output.handoff.take()?.send(Outbound(None));
            return None;
        };
        sub.needs_resync = false;
        let mut request = sub.request.clone();
        request.positions = sub.sent;
        request.request_id = request.request_id.saturating_add(1);
        output.replies_due += 1;
        Some(request)
    }

    /// Reserve the idle writer for one response. A full window can exceed
    /// the queue byte budget, so it goes straight to the socket as the
    /// single in-flight write, still subject to the protocol frame limit.
    pub fn begin_resync(&self) -> bool {
        let mut output = self.output.lock().expect("session output lock");
        if !output.pending.is_empty()
            || output.replies_due != 0
            || !output.subscriptions.values().any(|s| s.needs_resync)
        {
            return false;
        }
        let Ok(writer) = output.messages.clone().try_reserve_owned() else {
            // Another wake is already pending. Recheck after consuming it.
            return false;
        };
        output.handoff = Some(writer);
        true
    }

    /// Sends a checked catch-up to live hosts that correlate every `First`
    /// to a pending subscribe. The replacement follows on the next drain.
    pub fn catch_up(&self, frame: FrameMessage) -> bool {
        let sub = frame.deltas[0].sub_id;
        let message = ServerMessage::Frame(frame);
        let Ok(bytes) = message.encode() else {
            return false;
        };
        let mut output = self.output.lock().expect("session output lock");
        output.replies_due -= 1;
        output.subscriptions.get_mut(&sub).unwrap().needs_resync = true;
        output.hand_off(Packet {
            origin: DeliveryOrigin::Other,
            bytes,
            kind: PacketKind::Reply,
            positions: positions(&message),
            baseline: None,
        });
        true
    }

    /// Queues updates, each with the editors that get it.
    pub(crate) fn editors(
        &self,
        updates: &[(
            commonfabric_core_abi::collaborative::Update,
            Vec<commonfabric_core_abi::collaborative::Editor>,
        )],
    ) {
        let messages = match commonfabric_core_abi::collaborative::pack(updates) {
            Ok(messages) => messages.into_iter().map(Some).collect(),
            Err(_) => vec![None],
        };
        let mut output = self.output.lock().expect("session output lock");
        for message in messages {
            self.deliver(&mut output, message, PacketKind::Editor, vec![], None);
        }
    }

    // A waiter or retry can have different clearance from the session
    // that caused the commit. Check its own release before encoding.
    pub fn checked_outcome(
        &self,
        target: commonfabric_core_store::events::EventTarget,
        mut kind: crate::protocol::Outcome,
    ) -> crate::protocol::Outcome {
        if let crate::protocol::Outcome::Receipt(receipt) = &mut kind {
            if let Some((authority, handle)) = self.delivery.get() {
                let released =
                    handle
                        .lock()
                        .expect("receipt reader")
                        .as_mut()
                        .is_some_and(|reader| {
                            reader.deliver(authority, target.instance, receipt).is_ok()
                        });
                if !released {
                    receipt.withhold();
                }
            } else {
                // Non-directory test adapters have no session dictionary.
                receipt.observation = None;
            }
        }
        kind
    }

    /// Check the writer state as well as the receiver. A single wake can
    /// stand for several queued packets or a response still being prepared.
    pub(crate) fn output_drained(&self) -> bool {
        let output = self.output.lock().expect("session output lock");
        output.replies_due == 0 && output.pending.is_empty() && output.handoff.is_none()
    }

    /// Counts subscription slots held until the writer takes a terminal frame.
    pub fn clearing(&self) -> usize {
        self.output.lock().expect("session output lock").clearing
    }

    pub fn send(&self, message: ServerMessage) {
        self.enqueue(message, &[], None);
    }

    /// Whether changes of this many bytes can go into one frame with the
    /// outcome of an event. A quarter of the frame stays free for the outcome.
    pub(crate) fn joins(&self, bytes: usize) -> bool {
        const MAX: usize = crate::protocol::MAX_FRAME_BYTES / 4 * 3;
        let output = self.output.lock().expect("session output lock");
        bytes <= output.max_bytes.min(MAX)
    }

    /// Keeps the checked removals for subscriptions the core has retired.
    pub fn enqueue(
        &self,
        message: ServerMessage,
        replacements: &[&FirstMessage],
        baseline: Option<Box<crate::resolve::MountIdentity>>,
    ) {
        self.enqueue_with_origin(message, replacements, baseline, DeliveryOrigin::Other);
    }

    pub(crate) fn enqueue_with_origin(
        &self,
        mut message: ServerMessage,
        replacements: &[&FirstMessage],
        baseline: Option<Box<crate::resolve::MountIdentity>>,
        origin: DeliveryOrigin,
    ) {
        let mut output = self.output.lock().expect("session output lock");
        let replies = match &message {
            ServerMessage::Frame(frame) => {
                let Ok(events) = frame.wire_events() else {
                    self.closed.cancel();
                    return;
                };
                events.len()
                    + frame
                        .deltas
                        .iter()
                        .filter(|delta| delta.request_id.is_some())
                        .count()
            }
            ServerMessage::Stream(_) => 0,
            ServerMessage::First(first) => {
                if let Some(sub) = output.subscriptions.get_mut(&first.sub_id) {
                    sub.request.request_id = first.request_id;
                }
                1
            }
            ServerMessage::Refusal(_) => 1,
        };
        output.replies_due = output.replies_due.saturating_sub(replies);
        let mut kind = if replies == 0 {
            PacketKind::Delta
        } else {
            PacketKind::Reply
        };
        message.set_sequence(1);
        if let ServerMessage::Frame(frame) = &message
            && !frame.deltas.is_empty()
            && frame.deltas.iter().all(|delta| delta.request_id.is_none())
        {
            let invalidated = frame.deltas.iter().any(|delta| {
                output
                    .subscriptions
                    .get(&delta.sub_id)
                    .is_some_and(|sub| sub.needs_resync)
            });
            if !invalidated {
                if !replacements.is_empty() {
                    kind = PacketKind::Terminal;
                }
                if let Ok(bytes) = message.encode()
                    && output.fits(kind, bytes.len())
                {
                    output.push(Packet {
                        origin,
                        bytes,
                        kind,
                        positions: positions(&message),
                        baseline: None,
                    });
                    return;
                }
                let ended = replacements
                    .iter()
                    .map(|first| first.sub_id)
                    .collect::<Vec<_>>();
                output.invalidate(&ended);
            }
            // A frame can advance several subscriptions atomically. If one
            // needs a replacement, all of its sibling deltas need one too.
            for delta in &frame.deltas {
                if let Some(sub) = output.subscriptions.get_mut(&delta.sub_id) {
                    sub.needs_resync = true;
                }
            }
            let ServerMessage::Frame(mut frame) = message else {
                unreachable!()
            };
            // Only a contiguous queue has the history for an incremental
            // removal. After a gap each retiring slot carries its own reset.
            if invalidated {
                for &first in replacements {
                    let mut first = first.clone();
                    first.request_id = first.request_id.saturating_add(1);
                    let message = ServerMessage::First(first);
                    self.deliver(
                        &mut output,
                        message.encode().ok(),
                        PacketKind::Terminal,
                        positions(&message),
                        None,
                    );
                }
            }
            if kind == PacketKind::Terminal {
                frame.deltas.retain(|delta| {
                    replacements
                        .iter()
                        .any(|first| first.sub_id == delta.sub_id)
                });
                message = ServerMessage::Frame(frame);
            } else if replies == 0 {
                return;
            } else {
                message = outcomes_only(frame);
            }
        }
        self.deliver(
            &mut output,
            message.encode().ok(),
            kind,
            positions(&message),
            baseline,
        );
    }

    fn deliver(
        &self,
        output: &mut Output,
        bytes: Option<Vec<u8>>,
        kind: PacketKind,
        positions: Vec<(u32, Positions)>,
        baseline: Option<Box<crate::resolve::MountIdentity>>,
    ) {
        if self.closed.is_cancelled() {
            return;
        }
        let Some(bytes) = bytes else {
            eprintln!(
                "Invalid delivery from the space core for session {}",
                self.acting.id.0
            );
            self.closed.cancel();
            return;
        };
        let packet = Packet {
            origin: DeliveryOrigin::Other,
            bytes,
            kind,
            positions,
            baseline,
        };
        if output.handoff.is_some() && kind == PacketKind::Reply {
            output.hand_off(packet);
            return;
        }
        if kind != PacketKind::Terminal && !output.fits(kind, packet.queued_bytes()) {
            output.invalidate(&[]);
            if kind == PacketKind::Delta {
                return;
            }
            if !output.fits(kind, packet.queued_bytes()) {
                self.closed.cancel();
                return;
            }
        }
        output.push(packet);
    }

    /// A directory publication advances the same resync cursors as a
    /// packet handed to the socket by this session.
    pub(crate) fn published(&self, frame: &FrameMessage) {
        self.output
            .lock()
            .expect("session output lock")
            .sent(frame.deltas.iter().map(|d| (d.sub_id, d.positions)));
    }

    /// Assigns the ordinal only when the socket owns the packet. A dropped
    /// delta therefore consumes no ordinal, even before a queued source reply.
    pub fn next_write(&self, wake: Option<Outbound>) -> Option<Packet> {
        let mut output = self.output.lock().expect("session output lock");
        let mut packet = if let Some(Outbound(Some(packet))) = wake {
            packet
        } else {
            let packet = output.pending.pop_front()?;
            output.bytes -= packet.queued_bytes();
            if packet.kind == PacketKind::Terminal {
                output.clearing -= 1;
            }
            if packet.kind == PacketKind::Editor {
                output.editing -= 1;
            }
            packet
        };
        output.sent(std::mem::take(&mut packet.positions));
        if !output.pending.is_empty() {
            output.notify();
        }
        output.seq = output.seq.checked_add(1)?;
        // All outbound CRAB envelopes start their body with the sequence.
        const START: usize = b"CRAB\x01".len() + 1 + 4;
        packet.bytes[START..START + 8].copy_from_slice(&output.seq.to_le_bytes());
        Some(packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_identity::SigningKey;
    use tokio::sync::Semaphore;

    #[test]
    fn reconnect_keeps_row_identities_within_the_reply_budget() {
        use crate::{
            protocol::SubscriptionDelta,
            resolve::{MountIdentity, SessionIds},
        };
        use commonfabric_core_protocol::{payload::server::values, wire::Writer};
        let principal = PrincipalId([1; 32]);
        let (session, mut rx) = Session::authenticated(
            ActingSession {
                id: SessionId(1),
                principal,
            },
            principal,
            1,
            96 * 1024,
            Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap(),
        );
        let mut rows = 1u32.to_le_bytes().to_vec();
        rows.extend(1u32.to_le_bytes());
        rows.extend([2; 32]);
        rows.extend([0; 14]);
        rows.extend(1u32.to_le_bytes());
        rows.extend(1u32.to_le_bytes());
        rows.extend(0u32.to_le_bytes());
        rows.push(1);
        let mut field = Writer::payload();
        values(
            &mut field,
            &commonfabric_core_store::schema::Value::Bytes(vec![8; 64 * 1024]),
            0,
        )
        .unwrap();
        rows.extend(field.finish());
        let first = FirstMessage {
            seq: 1,
            sub_id: 7,
            request_id: 4,
            positions: Default::default(),
            dictionaries: Default::default(),
            rows,
            support_rows: vec![],
            changes: None,
        };
        let mut delta = first.rows.clone();
        delta.insert(4, 0);
        session.enqueue(
            ServerMessage::Frame(FrameMessage {
                deltas: vec![SubscriptionDelta {
                    sub_id: 7,
                    request_id: Some(4),
                    positions: first.positions,
                    delta,
                }],
                ..Default::default()
            }),
            &[],
            Some(Box::new(MountIdentity::new(&first))),
        );
        assert!(!session.closed.is_cancelled());
        let packet = session.next_write(Some(rx.try_recv().unwrap())).unwrap();
        assert!(packet.bytes.len() > 64 * 1024 && packet.queued_bytes() <= 96 * 1024);
        let mut ids = SessionIds::default();
        let head = *packet.baseline.unwrap();
        assert_eq!(head.sub_id, 7);
        ids.mount([1; 32], head);
        assert!(ids.contains([1; 32], [2; 32]));
        assert!(!ids.contains([1; 32], [8; 32]));
    }

    #[test]
    fn a_full_session_still_gets_the_packets_of_an_editor() {
        use crate::protocol::{EventOutcome, Outcome, ReasonClass};
        use commonfabric_core_abi::collaborative::{Editor, End, Update};
        let principal = PrincipalId([1; 32]);
        let (session, _rx) = Session::authenticated(
            ActingSession {
                id: SessionId(1),
                principal,
            },
            principal,
            1,
            4096,
            Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap(),
        );
        let reply = || {
            ServerMessage::Frame(FrameMessage {
                outcomes: vec![EventOutcome {
                    client_event_id: vec![1],
                    kind: Outcome::Rejected {
                        reason: crate::protocol::ReceivedReason::plain(ReasonClass::Label),
                    },
                }],
                ..Default::default()
            })
        };
        session.send(reply());
        for hole in 0..2 {
            let editor = Editor {
                sub_id: 1,
                view: 1,
                hole,
                at: None,
            };
            session.editors(&[(Update::Closed(End::Changed), vec![editor])]);
        }
        assert!(!session.closed.is_cancelled());
        assert_eq!(session.output.lock().unwrap().pending.len(), 3);
        session.send(reply());
        assert!(session.closed.is_cancelled());
    }

    #[test]
    fn protocol_resync_preserves_the_complete_reply() {
        use crate::protocol::{EventOutcome, Outcome, ReasonClass};

        let frame = FrameMessage {
            seq: 1,
            outcomes: vec![EventOutcome {
                client_event_id: vec![1],
                kind: Outcome::Rejected {
                    reason: crate::protocol::ReceivedReason::plain(ReasonClass::Label),
                },
            }],
            ..Default::default()
        };
        let bytes = ServerMessage::Frame(frame).encode().unwrap();
        let (decoded, _) = FrameMessage::decode_batch(&bytes).unwrap();
        assert_eq!(outcomes_only(decoded).encode().unwrap(), bytes);
    }

    #[test]
    fn ident_4_client_65_only_the_authenticated_device_signs_a_represented_gesture() {
        let person = SigningKey::from_seed(&[1; 32]);
        let device = SigningKey::from_seed(&[2; 32]);
        let acting = ActingSession {
            id: SessionId(1),
            principal: PrincipalId(person.did().digest()),
        };
        let (session, _rx) = Session::authenticated(
            acting,
            PrincipalId(device.did().digest()),
            1,
            65536,
            Arc::new(Semaphore::new(1)).try_acquire_owned().unwrap(),
        );
        assert_ne!(session.acting.principal, session.signing_key);
        let payload = b"cf-gesture\nreview";
        let evidence = |key: &SigningKey| {
            commonfabric_core_identity::cose::evidence(
                &key.try_sign_cose(payload).unwrap(),
                key.public_key(),
            )
        };
        assert!(session.verify(payload, &evidence(&device)));
        assert!(!session.verify(payload, &evidence(&person)));
        // The width of a bare Ed25519 signature, which no verifier accepts.
        assert!(!session.verify(payload, &evidence(&device)[..64]));
    }
}
