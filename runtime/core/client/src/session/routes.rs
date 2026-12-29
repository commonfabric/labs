//! A delivery advances its lease once, even when one frame settles several
//! calls and changes several subscriptions. Waiters never own the socket.

use super::*;
use commonfabric_core_protocol::{
    describe::{DESCRIBED, Described},
    outcome_query::{SETTLED, Settled},
    protocol::{ClientMessage, FrameMessage, SUBSCRIBE, UnsubscribeMessage},
    resolve::{RESOLVED, ResolvedMessage},
    space::{CREATED, Created, NONCE, Nonce},
    wire::Reader,
};
use std::sync::{
    Mutex,
    atomic::{AtomicU32, Ordering},
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// How many requests of one session may wait for their first reply. A server
/// ends a session whose mailbox is full, and that holds 32 messages. The rest
/// is left for messages without a reply, such as renewals and unsubscribes.
pub(super) const MAX_UNANSWERED: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum Key {
    Request(u32),
    Event(Id),
    Burst([u8; 16]),
}

impl Key {
    fn event(id: &[u8]) -> Option<Self> {
        match id.len() {
            16 => Some(Self::Burst(id.try_into().ok()?)),
            32 => Some(Self::Event(id.try_into().ok()?)),
            _ => None,
        }
    }
}

type Packet = Result<Bytes>;

pub(super) struct Routes {
    next: AtomicU32,
    state: Mutex<State>,
    unanswered: Arc<Semaphore>,
}

impl Default for Routes {
    fn default() -> Self {
        Self {
            next: AtomicU32::default(),
            state: Mutex::default(),
            unanswered: Arc::new(Semaphore::new(MAX_UNANSWERED)),
        }
    }
}

#[derive(Default)]
struct State {
    closed: bool,
    failure: Option<Failure>,
    pending: BTreeMap<Key, mpsc::Sender<Packet>>,
}

impl Routes {
    pub(super) fn close(&self, failure: Option<&Failure>) {
        let mut state = self.state.lock().unwrap();
        if state.closed {
            return;
        }
        state.closed = true;
        state.failure = failure.cloned();
        self.unanswered.close();
        for (_, tx) in std::mem::take(&mut state.pending) {
            if let Some(f) = failure {
                let _ = tx.try_send(Err(f.clone().into()));
            }
        }
    }

    fn deliver(&self, key: Key, packet: Packet) {
        let mut state = self.state.lock().unwrap();
        // A canceled or timed-out request can still receive a late reply.
        if let Some(tx) = state.pending.get(&key)
            && tx.try_send(packet).is_err()
        {
            state.pending.remove(&key);
        }
    }

    fn refuse(&self, m: commonfabric_core_protocol::protocol::RefusalMessage) {
        let detail = match m.reason {
            Refusal::Busy { retry_after_ms } => {
                json!({"status":"busy","retry_after_ms":retry_after_ms})
            }
            Refusal::NotSupported => json!({"status":"refused","class":"not-supported"}),
            Refusal::NoView => json!({"status":"refused","class":"no-view"}),
            Refusal::NotFound => json!({"status":"refused","class":"not-found"}),
            Refusal::Unavailable => json!({"status":"refused","class":"unavailable"}),
            Refusal::Limit { limit, value } => json!({
                "status":"refused", "class":"budget",
                "detail":commonfabric_core_protocol::outcome::Detail::Limit { limit, value },
            }),
            Refusal::Refused => json!({"status":"refused"}),
            Refusal::Unknown => json!({"status":"refused","class":"unknown"}),
        };
        self.deliver(Key::Request(m.request_id), Err(Failure(detail).into()));
    }

    pub(super) fn dispatch(&self, bytes: Bytes, sequence: &mut u64) -> Result<()> {
        let (kind, mut reader) = Reader::message(&bytes).map_err(|_| "Invalid delivery")?;
        let seq = reader.u64().map_err(|_| "Missing sequence")?;
        if sequence.checked_add(1) != Some(seq) {
            return Err("Out-of-order session delivery".into());
        }
        *sequence = seq;
        let request = match kind {
            43 => {
                let failure = commonfabric_core_protocol::interaction::Failure::decode(&bytes)
                    .map_err(|_| "Invalid interaction failure")?;
                if let Some(key) = Key::event(&failure.client_event_id) {
                    use commonfabric_core_protocol::interaction::Reason;
                    let error = match failure.reason {
                        Reason::Unknown => {
                            Failure(json!({"status":"refused","class":"unknown"})).into()
                        }
                        reason => crate::ClientError::Protocol(format!("{reason:?}")).into(),
                    };
                    self.deliver(key, Err(error));
                }
                return Ok(());
            }
            5 => {
                let (frame, ended) = FrameMessage::decode_batch(&bytes)?;
                for item in frame.replies {
                    if let Some(key) = Key::event(&item.client_event_id) {
                        self.deliver(key, Ok(bytes.clone()));
                    }
                }
                for delta in frame.deltas {
                    self.deliver(Key::Request(delta.sub_id), Ok(bytes.clone()));
                }
                for m in ended {
                    self.refuse(m);
                }
                return Ok(());
            }
            4 | 6 | 7 => match ServerMessage::decode(&bytes)? {
                ServerMessage::First(m) => Some(m.request_id),
                ServerMessage::Refusal(m) => {
                    self.refuse(m);
                    return Ok(());
                }
                ServerMessage::Stream(_) => return Ok(()),
                _ => None,
            },
            10 | 11 => reader.u32().ok(),
            RESOLVED => ResolvedMessage::decode(&bytes).map(|m| m.request_id),
            DESCRIBED => Described::decode(&bytes).map(|m| m.request_id),
            SETTLED => Settled::decode(&bytes).map(|m| m.request_id),
            CREATED => Created::decode(&bytes).map(|m| m.request_id),
            NONCE => Nonce::decode(&bytes).map(|m| m.request_id),
            _ => None,
        }
        .ok_or("Invalid response")?;
        self.deliver(Key::Request(request), Ok(bytes));
        Ok(())
    }
}

/// Registration is removed on cancellation, including during the first read.
pub(crate) struct Inbox {
    routes: Arc<Routes>,
    key: Key,
    rx: mpsc::Receiver<Packet>,
    /// Sent when this is dropped. A read of one answer has it until then, so
    /// that the deployment does not evaluate a view for nobody.
    unsubscribe: Option<(mpsc::Sender<Command>, Command, tokio::runtime::Handle)>,
    follow: bool,
    /// Held until the first reply.
    unanswered: Option<OwnedSemaphorePermit>,
}

impl Inbox {
    pub(crate) async fn receive(&mut self) -> Packet {
        let packet = self.rx.recv().await;
        if !self.follow {
            self.unsubscribe = None;
        }
        self.unanswered = None;
        packet.ok_or_else(|| {
            if self.routes.state.lock().unwrap().closed {
                crate::ClientError::Unreachable("Session ended".into())
            } else {
                crate::ClientError::SubscriptionOverflow
            }
        })?
    }

    pub(crate) async fn unsubscribe(&mut self) -> Result<()> {
        if let Some((tx, _, _)) = &self.unsubscribe {
            let permit = tx
                .clone()
                .reserve_owned()
                .await
                .map_err(|_| disconnected())?;
            let (_, mut command, _) = self.unsubscribe.take().unwrap();
            let (sent, done) = oneshot::channel();
            if let Command::Send(_, _, ack) = &mut command {
                *ack = Some(sent);
            }
            permit.send(command);
            done.await.map_err(|_| disconnected())?;
        }
        Ok(())
    }
}

impl Drop for Inbox {
    fn drop(&mut self) {
        self.routes.state.lock().unwrap().pending.remove(&self.key);
        if let Some((tx, command, runtime)) = self.unsubscribe.take()
            && let Err(mpsc::error::TrySendError::Full(command)) = tx.try_send(command)
        {
            runtime.spawn(async move {
                let _ = tx.send(command).await;
            });
        }
    }
}

impl Client {
    /// Reports the observed state of both the socket task and this lease.
    pub fn is_connected(&self) -> bool {
        !self.commands.is_closed() && !self.routes.state.lock().unwrap().closed
    }

    /// How this session ended, or `None` while it is open.
    pub fn ended(&self) -> Option<Ended> {
        if self.is_connected() {
            return None;
        }
        let state = self.routes.state.lock().unwrap();
        Some(state.failure.as_ref().map_or(Ended::LOST, |f| Ended::of(f)))
    }

    pub(crate) fn request_id(&self) -> Result<u32> {
        // Exhaustion requires a fresh session. A late reply must never match a new request.
        self.routes
            .next
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map(|n| n + 1)
            .map_err(|_| "Session request IDs exhausted".into())
    }

    fn command(&self, bytes: Vec<u8>) -> Result<Command> {
        let bytes = if matches!(bytes.get(5), Some(39..=42)) {
            bytes
        } else {
            Routing {
                session: self.session,
                ..Default::default()
            }
            .attach(bytes)
            .ok_or("Invalid request route")?
        };
        if bytes.len() > self.limits.message as usize {
            return Err(usage("Request exceeds deployment limit").into());
        }
        Ok(Command::Send(self.session, bytes, None))
    }

    pub(crate) async fn start_request(
        &self,
        key: Key,
        bytes: Vec<u8>,
        follow: bool,
    ) -> Result<Inbox> {
        let opens_view = session::kind(&bytes) == Some(SUBSCRIBE);
        let command = self.command(bytes)?;
        // This fails once the session has closed, which is reported below.
        let unanswered = self.routes.unanswered.clone().acquire_owned().await.ok();
        let permit = self.commands.reserve().await.map_err(|_| disconnected())?;
        let unsubscribe = match key {
            Key::Request(sub_id) if opens_view => Some((
                self.commands.clone(),
                self.command(ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id }).encode()?)?,
                tokio::runtime::Handle::current(),
            )),
            _ => None,
        };
        let (tx, rx) = mpsc::channel(if follow { 32 } else { 1 });
        let mut state = self.routes.state.lock().unwrap();
        if let Some(failure) = &state.failure {
            return Err(failure.clone().into());
        }
        if state.closed {
            return Err(disconnected().into());
        }
        if state.pending.contains_key(&key) {
            return Err(usage("Request already in flight").into());
        }
        state.pending.insert(key, tx);
        permit.send(command);
        Ok(Inbox {
            routes: self.routes.clone(),
            key,
            rx,
            unsubscribe,
            follow,
            unanswered,
        })
    }

    pub(crate) async fn exchange(&self, key: Key, bytes: Vec<u8>) -> Packet {
        timeout(self.config.request_timeout, async {
            self.start_request(key, bytes, false).await?.receive().await
        })
        .await
        .map_err(|_| ClientError::Timeout)?
    }
}

#[cfg(test)]
impl Routes {
    pub(super) fn listen_for_close(&self) -> mpsc::Receiver<Packet> {
        let (tx, rx) = mpsc::channel(1);
        self.state
            .lock()
            .unwrap()
            .pending
            .insert(Key::Request(1), tx);
        rx
    }
}

#[test]
fn routes_burst_failures_and_receipts_without_padding() {
    use commonfabric_core_protocol::interaction::{Failure, Reason};
    let routes = Routes::default();
    let mut sequence = 0;
    let id = [9; 16];
    let (tx, mut rx) = mpsc::channel(2);
    routes
        .state
        .lock()
        .unwrap()
        .pending
        .insert(Key::event(&id).unwrap(), tx);
    let expired = Failure {
        session: 0,
        seq: 1,
        request_id: 1,
        client_event_id: id.to_vec(),
        reason: Reason::ExpiredBurst(id),
    };
    routes
        .dispatch(expired.encode().unwrap().into(), &mut sequence)
        .unwrap();
    let frame = FrameMessage {
        seq: 2,
        outcomes: vec![commonfabric_core_protocol::protocol::EventOutcome {
            client_event_id: id.to_vec(),
            kind: commonfabric_core_protocol::protocol::Outcome::Busy { retry_after_ms: 1 },
        }],
        ..Default::default()
    };
    routes
        .dispatch(
            ServerMessage::Frame(frame).encode().unwrap().into(),
            &mut sequence,
        )
        .unwrap();
    assert!(rx.try_recv().unwrap().is_err());
    assert!(rx.try_recv().unwrap().is_ok());
}

#[test]
fn a_refused_request_says_why() {
    use commonfabric_core_protocol::protocol::RefusalMessage;
    for (reason, expected) in [
        (Refusal::Refused, json!({"status":"refused"})),
        (
            Refusal::NotFound,
            json!({"status":"refused","class":"not-found"}),
        ),
        (
            Refusal::Unavailable,
            json!({"status":"refused","class":"unavailable"}),
        ),
    ] {
        let routes = Routes::default();
        let mut reply = routes.listen_for_close();
        let refusal = RefusalMessage {
            seq: 1,
            sub_id: 0,
            request_id: 1,
            reason,
        };
        let message = ServerMessage::Refusal(refusal).encode().unwrap();
        routes.dispatch(message.into(), &mut 0).unwrap();
        let error = reply.try_recv().unwrap().unwrap_err();
        assert_eq!(error.downcast_ref::<Failure>().unwrap().0, expected);
    }
}
