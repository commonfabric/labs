//! A delivery advances its lease once, even when one frame settles several
//! calls and changes several subscriptions. Waiters never own the socket.

use super::*;

mod engine;
use commonfabric_core_protocol::{
    describe::{DESCRIBED, Described},
    outcome_query::{SETTLED, Settled},
    protocol::{ClientMessage, FrameMessage, ReadOptions, SubscribeMessage, UnsubscribeMessage},
    resolve::{RESOLVED, ResolvedMessage},
    space::{CREATED, Created, NONCE, Nonce},
    wire::Reader,
};
pub use engine::{EngineDelivery, EngineMount, EngineStream};
use std::sync::{
    Mutex,
    atomic::{AtomicU32, Ordering},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum Key {
    Request(u32),
    Event(Id),
    Gesture([u8; 40]),
    Burst([u8; 16]),
}

impl Key {
    fn event(id: &[u8]) -> Option<Self> {
        match id.len() {
            16 => Some(Self::Burst(id.try_into().ok()?)),
            32 => Some(Self::Event(id.try_into().ok()?)),
            40 => Some(Self::Gesture(id.try_into().ok()?)),
            _ => None,
        }
    }
}

type Packet = Result<Bytes>;

enum Route {
    Reply,
    Mount(engine::Mount),
    #[cfg(feature = "replica")]
    Output(crate::replica::Subscription),
}

#[derive(Default)]
pub(super) struct Routes {
    next: AtomicU32,
    state: Mutex<State>,
}

#[cfg(feature = "replica")]
struct ReplicaBinding {
    store: crate::Replica,
    // Both modes must observe withdrawal. Only the row attachment has
    // checked and enabled a retention lifetime for output subscriptions.
    outputs_ms: Option<u64>,
}

#[derive(Default)]
struct State {
    closed: bool,
    engine: Option<engine::Queue>,
    #[cfg(feature = "replica")]
    replica: Option<ReplicaBinding>,
    #[cfg(feature = "replica")]
    outputs: BTreeMap<u32, crate::replica::Subscription>,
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
        state.engine = None;
        #[cfg(feature = "replica")]
        state.outputs.clear();
        #[cfg(feature = "replica")]
        if failure.is_some_and(|f| matches!(f.0["reason"].as_str(), Some("authority" | "features")))
            && let Some(replica) = state.replica.take()
        {
            replica.store.revoke();
        }
        state.failure = failure.cloned();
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
            // The host inbox may be full while the server is still
            // following. Keep processing withdrawals until the inbox drops.
            state.pending.remove(&key);
        }
    }

    // Take the membership once, before fan-out. Cancellation may retire a
    // route but cannot split an already accepted delivery.
    #[cfg(feature = "replica")]
    fn retain(
        &self,
        bytes: &Bytes,
        changed: impl IntoIterator<Item = u32>,
        ended: &[commonfabric_core_protocol::protocol::RefusalMessage],
    ) {
        let mut state = self.state.lock().unwrap();
        if state.outputs.is_empty() {
            return;
        }
        let mut updates = Vec::new();
        for id in changed {
            if let Some(output) = state.outputs.get(&id) {
                updates.push((id, output.clone()));
            }
        }
        let mut removed = Vec::new();
        for refusal in ended {
            if let Some(output) = state.outputs.remove(&refusal.request_id)
                && !matches!(refusal.reason, Refusal::Busy { .. })
            {
                removed.push(output);
            }
        }
        if let Some(ReplicaBinding {
            store: replica,
            outputs_ms: Some(_),
        }) = &state.replica
            && (!updates.is_empty() || !removed.is_empty())
        {
            replica.frame(bytes.clone(), updates, removed);
        }
    }

    fn refuse(&self, m: commonfabric_core_protocol::protocol::RefusalMessage) {
        let detail = match m.reason {
            Refusal::Busy { retry_after_ms } => {
                json!({"status":"busy","retry_after_ms":retry_after_ms})
            }
            Refusal::NotFound => json!({"status":"refused","class":"not-found"}),
            Refusal::Limit { limit, value } => json!({
                "status":"refused", "class":"budget",
                "detail":commonfabric_core_protocol::outcome::Detail::Limit { limit, value },
            }),
            Refusal::Refused => json!({"status":"refused"}),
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
                if let Some(queue) = self.state.lock().unwrap().engine.as_mut() {
                    queue.failed(seq, &failure.client_event_id);
                }
                if let Some(key) = Key::event(&failure.client_event_id) {
                    self.deliver(
                        key,
                        Err(crate::ClientError::Protocol(format!("{:?}", failure.reason)).into()),
                    );
                }
                return Ok(());
            }
            5 => {
                let (frame, ended) = FrameMessage::decode_batch(&bytes)?;
                #[cfg(feature = "replica")]
                self.retain(&bytes, frame.deltas.iter().map(|d| d.sub_id), &ended);
                if let Some(queue) = self.state.lock().unwrap().engine.as_mut() {
                    queue.frame(&frame);
                    for m in &ended {
                        queue.deliver(&ServerMessage::Refusal(m.clone()));
                    }
                }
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
            4 | 6 | 7 => {
                let m = ServerMessage::decode(&bytes)?;
                if let Some(queue) = self.state.lock().unwrap().engine.as_mut()
                    && queue.deliver(&m)
                {
                    return Ok(());
                }
                match m {
                    ServerMessage::First(m) => {
                        #[cfg(feature = "replica")]
                        self.retain(&bytes, [m.request_id], &[]);
                        Some(m.request_id)
                    }
                    ServerMessage::Refusal(m) => {
                        #[cfg(feature = "replica")]
                        self.retain(&bytes, [], std::slice::from_ref(&m));
                        self.refuse(m);
                        return Ok(());
                    }
                    ServerMessage::Stream(_) => return Ok(()),
                    _ => None,
                }
            }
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
    unsubscribe: Option<(mpsc::Sender<Command>, Command, tokio::runtime::Handle)>,
}

impl Inbox {
    pub(crate) async fn receive(&mut self) -> Packet {
        self.rx.recv().await.ok_or_else(|| {
            if self.routes.state.lock().unwrap().closed {
                crate::ClientError::Unreachable("Session ended".into())
            } else {
                crate::ClientError::Protocol("Subscription queue overflow".into())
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
        {
            let mut state = self.routes.state.lock().unwrap();
            state.pending.remove(&self.key);
            #[cfg(feature = "replica")]
            if let Key::Request(id) = self.key {
                state.outputs.remove(&id);
            }
            if let Key::Request(id) = self.key
                && let Some(queue) = state.engine.as_mut()
            {
                queue.remove(id);
            }
        }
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

    pub(crate) fn request_id(&self) -> Result<u32> {
        // Exhaustion requires a fresh session. A late reply must never match a new request.
        self.routes
            .next
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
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

    // Optional offers must fit after the session routing suffix is added.
    pub(in crate::session) fn fits_routed(&self, bytes: &[u8]) -> bool {
        self.command(bytes.to_vec()).is_ok()
    }

    pub(crate) fn encode_rows(
        &self,
        mut request: SubscribeMessage,
        options: &mut ReadOptions,
    ) -> Result<Vec<u8>> {
        if options.row_offer.is_some() {
            if let Ok(bytes) = request.encode_scoped(options, self.branch)
                && self.fits_routed(&bytes)
            {
                return Ok(bytes);
            }
            options.row_offer = None;
        }
        if options.row_image.is_some() {
            if let Ok(bytes) = request.encode_scoped(options, self.branch)
                && self.fits_routed(&bytes)
            {
                return Ok(bytes);
            }
            options.row_image = None;
            options.generation = None;
            request.positions = None;
        }
        Ok(request.encode_scoped(options, self.branch)?)
    }

    pub(crate) async fn start_request(
        &self,
        key: Key,
        bytes: Vec<u8>,
        follow: bool,
    ) -> Result<Inbox> {
        self.start_routed(key, bytes, follow, Route::Reply).await
    }

    #[cfg(feature = "replica")]
    pub(crate) async fn start_output(
        &self,
        id: u32,
        bytes: Vec<u8>,
        output: crate::replica::Subscription,
    ) -> Result<Inbox> {
        self.start_routed(Key::Request(id), bytes, true, Route::Output(output))
            .await
    }

    async fn start_routed(
        &self,
        key: Key,
        bytes: Vec<u8>,
        follow: bool,
        route: Route,
    ) -> Result<Inbox> {
        let command = self.command(bytes)?;
        let permit = self.commands.reserve().await.map_err(|_| disconnected())?;
        let unsubscribe = match key {
            Key::Request(sub_id) if follow => Some((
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
        match (key, route) {
            (Key::Request(id), Route::Mount(mount)) => {
                let queue = state
                    .engine
                    .as_mut()
                    .ok_or("Take the engine inbox before mounting")?;
                queue.register(id, mount)?;
            }
            (key, route) => {
                #[cfg(feature = "replica")]
                if let (Key::Request(id), Route::Output(output)) = (key, route) {
                    state.outputs.insert(id, output);
                }
                #[cfg(not(feature = "replica"))]
                let _ = route;
                state.pending.insert(key, tx);
            }
        }
        permit.send(command);
        Ok(Inbox {
            routes: self.routes.clone(),
            key,
            rx,
            unsubscribe,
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

#[cfg(feature = "replica")]
impl Client {
    /// Registers this reader for public discovery metadata and revocation
    /// only (REPLICA-38, REPLICA-40). Choose this or an output attachment.
    pub fn cache_server_description(&self, replica: &crate::Replica) -> Result<()> {
        self.check_reader(replica)?;
        if replica.is_invalid() || self.discovery.is_none() {
            return Err(usage("Expected an active replica and signed discovery").into());
        }
        // An earlier lease may have stored rows under a broader offer.
        if replica
            .database()?
            .accepted_lifetime(self.retention_ms.unwrap_or(0))?
            .is_none()
        {
            replica.withdraw()?;
            return Err(usage("Reopen the replica after the retention policy change").into());
        }
        self.register_replica(replica.clone(), None)?;
        Ok(())
    }

    /// Enables output retention only when the signed deployment description
    /// and the engine welcome agree. A deployment can withdraw its offer.
    pub fn attach_replica(&self, replica: crate::Replica) -> Result<bool> {
        self.check_reader(&replica)?;
        if replica.is_invalid() {
            return Err(usage("Expected an active replica").into());
        }
        if !replica.permit_lifetime(self.retention_ms)? {
            replica.withdraw()?;
            return Ok(false);
        }
        self.register_replica(replica, self.retention_ms)
    }

    /// A live host can continue without storage when another writer is
    /// busy. Only validation runs on the worker. It cannot attach a store
    /// after the host has started accepting subscriptions without one.
    pub async fn attach_replica_with_timeout(
        &self,
        replica: crate::Replica,
        limit: std::time::Duration,
    ) -> Result<bool> {
        self.check_reader(&replica)?;
        let candidate = replica.clone();
        let lifetime = self.retention_ms;
        let validation = tokio::task::spawn_blocking(move || -> Result<bool> {
            if candidate.is_invalid() {
                return Ok(false);
            }
            if !candidate.permit_lifetime(lifetime)? {
                candidate.withdraw()?;
                return Ok(false);
            }
            Ok(true)
        });
        if let Ok(result) = tokio::time::timeout(limit, validation).await
            && result??
        {
            return self.register_replica(replica, self.retention_ms);
        }
        // A live-only session cannot track withdrawals on disk. Stop
        // every local display before publishing the lease.
        replica.revoke();
        Ok(false)
    }

    fn check_reader(&self, replica: &crate::Replica) -> Result<()> {
        if !self.config.engine
            || self.branch.is_some()
            || !replica.matches(&self.credentials, self.reads_for.as_ref())?
        {
            return Err(usage("Expected the same engine reader and deployment").into());
        }
        // Reject stale callers before policy validation can retire a store.
        Self::check_registration(&self.routes.state.lock().unwrap(), replica)
    }

    fn check_registration(state: &State, replica: &crate::Replica) -> Result<()> {
        if state.closed {
            if state
                .failure
                .as_ref()
                .is_some_and(|f| matches!(f.0["reason"].as_str(), Some("authority" | "features")))
            {
                replica.revoke();
            }
            return Err(disconnected().into());
        }
        if state.replica.is_some() {
            return Err(usage("A replica is already attached").into());
        }
        Ok(())
    }

    fn register_replica(&self, replica: crate::Replica, outputs_ms: Option<u64>) -> Result<bool> {
        let mut state = self.routes.state.lock().unwrap();
        // A disconnect or another registration can race the database check.
        Self::check_registration(&state, &replica)?;
        state.replica = Some(ReplicaBinding {
            store: replica.clone(),
            outputs_ms,
        });
        drop(state);
        if let Some(discovery) = &self.discovery {
            replica.remember_description(discovery.clone());
        }
        Ok(true)
    }

    pub(crate) fn output_replica(&self) -> Option<(crate::Replica, u64)> {
        let state = self.routes.state.lock().unwrap();
        if state.closed {
            return None;
        }
        let binding = state.replica.as_ref()?;
        Some((binding.store.clone(), binding.outputs_ms?))
    }
}
