//! One deployment socket multiplexes space workers in a single delivery order.

use super::*;
use crate::{
    lifecycle::{Lease, refuse},
    protocol::{
        EventOutcome, FrameMessage, ReasonClass, Refusal, RefusalMessage, ServerMessage,
        with_generation,
    },
};
use commonfabric_core_abi::session::{Closing, Control, Refused};
use std::{future::poll_fn, task::Poll};

pub(super) fn token(headers: &HeaderMap) -> Option<[u8; 32]> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let raw = values.next()?.to_str().ok()?.strip_prefix("Bearer ")?;
    if values.next().is_some() {
        return None;
    }
    crate::auth::decode_hex(raw)
}

pub(super) async fn alive() -> Response {
    Json(serde_json::json!({"status":"ready"})).into_response()
}

fn authority(state: &HttpState, headers: &HeaderMap) -> Option<String> {
    let deployment = state.auth.deployment.as_ref()?;
    let expected = deployment
        .config
        .authority
        .clone()
        .unwrap_or_else(|| state.address.to_string());
    let host = headers.get(header::HOST)?.to_str().ok()?;
    expected.eq_ignore_ascii_case(host).then_some(expected)
}

pub(super) async fn description(
    State(state): State<Arc<HttpState>>,
    headers: HeaderMap,
) -> Response {
    let Some(authority) = authority(&state, &headers) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let deployment = state.auth.deployment.as_ref().unwrap();
    match deployment.description(&authority) {
        Some(body) => ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response(),
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

pub(super) fn upgrade(
    state: Arc<HttpState>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    let Some(authority) = authority(&state, &headers) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let tracked = state.connections.token();
    upgrade
        .protocols([PROTOCOL])
        .max_message_size(MAX_FRAME_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .on_upgrade(move |mut socket| async move {
            let _tracked = tracked;
            let result = tokio::select! {
                _ = state.stopping.cancelled() => return,
                result = handshake(&state.auth, &authority, &mut socket) => result,
            };
            let terminal = match result {
                Ok(mut lease) => {
                    let reason = serve_session(&state, &mut socket, &mut lease).await;
                    drop(lease);
                    reason.map(|reason| Control::Closing {
                        reason,
                        retry_after_ms: (reason == Closing::Restart).then_some(1000),
                    })
                }
                Err(reason) => Some(*reason),
            };
            if let Some(control) = terminal {
                let _ = timeout(WRITE_DEADLINE, async {
                    send(&mut socket, control).await?;
                    socket.send(Message::Close(None)).await.ok()
                })
                .await;
            }
        })
}

async fn send(socket: &mut WebSocket, m: Control) -> Option<()> {
    socket.send(Message::Binary(m.encode()?.into())).await.ok()
}

async fn handshake(
    auth: &Auth,
    authority: &str,
    socket: &mut WebSocket,
) -> Result<Lease, Box<Control>> {
    let unavailable = || Box::new(refuse(Refused::Unavailable, vec![]));
    let invalid = || Box::new(refuse(Refused::Authentication, vec![]));
    let deployment = auth.deployment.as_ref().ok_or_else(unavailable)?;
    let challenge = auth.challenge().ok_or_else(unavailable)?;
    let deadline = challenge.expires.into();
    let nonce = crate::auth::decode_hex::<32>(&challenge.message.nonce).ok_or_else(unavailable)?;
    let nonce = nonce[..16].try_into().unwrap();
    timeout_at(deadline, send(socket, deployment.challenge(nonce)))
        .await
        .ok()
        .flatten()
        .ok_or_else(invalid)?;
    let open = loop {
        match timeout_at(deadline, socket.recv()).await {
            Ok(Some(Ok(Message::Binary(bytes)))) => {
                if let Some(Control::Open(open)) = Control::decode(&bytes) {
                    break open;
                }
                if matches!(ClientMessage::decode(&bytes), Err(DecodeError::Unknown { kind }) if kind > 19)
                {
                    continue;
                }
                return Err(invalid());
            }
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
            _ => return Err(invalid()),
        }
    };
    if std::time::Instant::now() >= challenge.expires {
        return Err(invalid());
    }
    let (lease, welcome) = deployment.open(auth, &nonce, authority, open)?;
    timeout(WRITE_DEADLINE, send(socket, welcome))
        .await
        .ok()
        .flatten()
        .ok_or_else(unavailable)?;
    Ok(lease)
}

struct Lane {
    connection: Connection,
    output: mpsc::Receiver<Outbound>,
    generation: u64,
    resync: bool,
    closed: std::pin::Pin<Box<dyn Future<Output = ()> + Send + Sync>>,
}

impl Lane {
    /// The queue pins the store generation for the life of this attachment.
    async fn attach(state: &Arc<HttpState>, lease: &Lease, id: &[u8]) -> Option<Self> {
        let principal = lease.principal;
        let server = state.clone();
        let token = lease.token;
        let connect = move |endpoint: &Endpoint| {
            let (session, output) = endpoint.connect(principal)?;
            let connection = Connection {
                state: server,
                queue: endpoint.queue.clone(),
                roles: endpoint.roles.clone(),
                session,
                target: None,
                source_token: Some(token),
            };
            Some((connection, output))
        };
        let (connection, output) = match &state.routes {
            Routes::Single(e) if e.queue.id == id => connect(e)?,
            Routes::Multi { pool, .. } => {
                let space = id.try_into().ok()?;
                if !pool.has_sessions(space) {
                    return None;
                }
                pool.ensure_home(space, principal).await.ok()?;
                pool.access(space, move |root| connect(root.endpoint()?))
                    .await
                    .ok()??
            }
            _ => return None,
        };
        let (reply, receive) = tokio::sync::oneshot::channel();
        let assets = Arc::new(PlanAssets {
            generation_only: true,
            ..Default::default()
        });
        connection
            .queue
            .pattern(PatternCommand::Instances { assets, reply }, 0)
            .ok()?;
        connection.notify();
        let generation = receive.await.ok()?.ok()?.first()?.as_u64()?;
        state.sources.lock().expect("source sessions").insert(
            (lease.token, id.to_vec()),
            SourceSession {
                queue: connection.queue.clone(),
                session: connection.session.clone(),
            },
        );
        let closed = connection.session.closed.clone();
        let finished = connection.session.finished.clone();
        Some(Self {
            closed: Box::pin(async move {
                tokio::select! {
                    _ = closed.cancelled() => {},
                    _ = finished.cancelled() => {},
                }
            }),
            connection,
            output,
            generation,
            resync: false,
        })
    }

    fn drain(&mut self, wake: Outbound) -> Option<Vec<u8>> {
        let c = &self.connection;
        let mut packet = c.session.next_write(Some(wake));
        // The worker can hand off a history delta before its replacement.
        // A full baseline supersedes that delta. Preserve every outcome.
        if self.resync
            && let Some(bytes) = &packet
        {
            if matches!(
                ServerMessage::decode(bytes),
                Ok(ServerMessage::Frame(f)) if f.outcomes.is_empty()
                    && f.deltas.iter().all(|d| d.request_id.is_none())
            ) {
                packet = None;
            }
            self.resync = false;
        }
        if c.session.begin_resync() {
            self.resync = true;
            c.queue.resync(c.session.acting.id);
            c.notify();
        }
        packet
    }
}

enum Request {
    View(ClientMessage, Option<u64>),
    Source(SourceMessage),
}

impl Request {
    fn space(&self, subs: &BTreeMap<u32, Vec<u8>>) -> Option<Vec<u8>> {
        Some(match self {
            Self::View(view, _) => match view {
                ClientMessage::Subscribe(m) => m.space.clone(),
                ClientMessage::Event(m) => m.space.clone(),
                ClientMessage::DesignateRoot { space, .. } => space.clone(),
                ClientMessage::Window(m) => subs.get(&m.sub_id)?.clone(),
                ClientMessage::Unsubscribe(m) => subs.get(&m.sub_id)?.clone(),
            },
            Self::Source(
                SourceMessage::FetchSource { space, .. } | SourceMessage::SavePattern { space, .. },
            ) => space.clone(),
            _ => return None,
        })
    }

    fn refused(&self) -> Option<Vec<u8>> {
        let view = match self {
            Self::View(view, _) => view,
            Self::Source(SourceMessage::FetchSource {
                request_id,
                plan_hash,
                ..
            }) => {
                return SourceMessage::SourceReply {
                    seq: 1,
                    request_id: *request_id,
                    plan_hash: *plan_hash,
                    result: SourceResult::Refused,
                }
                .encode();
            }
            Self::Source(SourceMessage::SavePattern { request_id, .. }) => {
                return SourceMessage::SavePatternResult {
                    seq: 1,
                    request_id: *request_id,
                    result: SaveResult::Refused,
                    outcome: None,
                }
                .encode();
            }
            _ => return None,
        };
        let outcome = |id: &Vec<u8>| {
            ServerMessage::Frame(FrameMessage {
                seq: 1,
                outcomes: vec![EventOutcome {
                    client_event_id: id.clone(),
                    kind: crate::queue::rejected(ReasonClass::Policy),
                }],
                ..Default::default()
            })
        };
        let refusal = |sub_id, request_id| {
            ServerMessage::Refusal(RefusalMessage {
                seq: 1,
                sub_id,
                request_id,
                reason: Refusal::Refused,
            })
        };
        match view {
            ClientMessage::Subscribe(m) => refusal(m.sub_id, m.request_id),
            ClientMessage::Window(m) => refusal(m.sub_id, m.request_id),
            ClientMessage::Unsubscribe(_) => return None,
            ClientMessage::Event(m) => outcome(&m.client_event_id),
            ClientMessage::DesignateRoot {
                client_event_id, ..
            } => outcome(client_event_id),
        }
        .encode()
        .ok()
    }
}

#[derive(Default)]
struct Routing {
    lanes: Vec<Lane>,
    subs: BTreeMap<u32, Vec<u8>>,
    saves: JoinSet<()>,
    next: usize,
}

impl Routing {
    async fn dispatch(
        &mut self,
        state: &Arc<HttpState>,
        lease: &Lease,
        mut request: Request,
        size: usize,
    ) -> Result<Option<Vec<u8>>, Closing> {
        let Some(id) = request.space(&self.subs) else {
            return Ok(request.refused());
        };
        let index = match self
            .lanes
            .iter()
            .position(|lane| lane.connection.queue.id == id)
        {
            Some(index) => index,
            None => {
                let Some(lane) = Lane::attach(state, lease, &id).await else {
                    return Ok(request.refused());
                };
                self.lanes.push(lane);
                self.lanes.len() - 1
            }
        };
        lease.live()?;
        let lane = &self.lanes[index];
        let c = &lane.connection;
        let actor = lease.principal;
        let Some(access) = role(actor, &c.roles).filter(|r| *r >= Role::Reader) else {
            return Ok(request.refused());
        };
        match &mut request {
            Request::Source(_) => {
                let Request::Source(source) = request else {
                    unreachable!()
                };
                c.session.expect_reply();
                if !c.source_request(source, &mut self.saves).await {
                    return Err(Closing::Restart);
                }
            }
            Request::View(view, generation) => {
                match view {
                    ClientMessage::Subscribe(m) => {
                        if m.window.count > 65536
                            || (self.subs.len() >= 65536 && !self.subs.contains_key(&m.sub_id))
                            || self.subs.get(&m.sub_id).is_some_and(|v| *v != id)
                        {
                            return Ok(request.refused());
                        }
                        if *generation != Some(lane.generation) {
                            m.positions = None;
                        }
                        self.subs.insert(m.sub_id, id);
                    }
                    ClientMessage::Window(m) if m.window.count > 65536 => {
                        return Ok(request.refused());
                    }
                    ClientMessage::Unsubscribe(m) => {
                        self.subs.remove(&m.sub_id);
                    }
                    ClientMessage::Event(m)
                        if !crate::exec_core::is_refresh(m) && !access.can_write() =>
                    {
                        return Ok(request.refused());
                    }
                    _ => {}
                }
                let Request::View(message, _) = request else {
                    unreachable!()
                };
                if !matches!(message, ClientMessage::Unsubscribe(_)) {
                    c.session.expect_reply();
                }
                let queue = c.queue.clone();
                let session = c.session.clone();
                state
                    .lookup(move || queue.request(session, message, size))
                    .await
                    .map_err(|_| Closing::Restart)?
                    .map_err(|_| Closing::Restart)?;
                c.notify();
            }
        }
        Ok(None)
    }

    async fn next_packet(&mut self, lease: &Lease) -> Result<Vec<u8>, Closing> {
        loop {
            let (index, wake) = poll_fn(|cx| {
                while let Poll::Ready(Some(result)) = self.saves.poll_join_next(cx) {
                    if result.is_err() {
                        return Poll::Ready((0, None));
                    }
                }
                for offset in 0..self.lanes.len() {
                    let i = (self.next + offset) % self.lanes.len();
                    if let Poll::Ready(wake) = self.lanes[i].output.poll_recv(cx) {
                        return Poll::Ready((i, wake));
                    }
                    if self.lanes[i].closed.as_mut().poll(cx).is_ready() {
                        return Poll::Ready((i, None));
                    }
                }
                Poll::Pending
            })
            .await;
            self.next = index + 1;
            let wake = wake.ok_or(Closing::Restart)?;
            let lane = &mut self.lanes[index];
            if let Some(bytes) = lane.drain(wake) {
                return if matches!(bytes[5], 4 | 5) {
                    let bytes = if bytes[5] == 5 && lease.engine {
                        bytes
                    } else {
                        let mut view =
                            ServerMessage::decode(&bytes).map_err(|_| Closing::Restart)?;
                        let tables = match &mut view {
                            ServerMessage::First(first) => {
                                commonfabric_core_abi::session::bind_first_session(
                                    &mut first.dictionaries.identifiers,
                                    &lease.public_id,
                                )
                                .ok_or(Closing::Restart)?;
                                &mut first.dictionaries
                            }
                            ServerMessage::Frame(frame) => &mut frame.dictionaries,
                            _ => unreachable!(),
                        };
                        if !lease.engine {
                            tables.plans = 0u32.to_le_bytes().to_vec();
                        }
                        view.encode().map_err(|_| Closing::Restart)?
                    };
                    with_generation(bytes, lane.generation).map_err(|_| Closing::Restart)
                } else {
                    if bytes[5] == 6
                        && let Ok(ServerMessage::Refusal(m)) = ServerMessage::decode(&bytes)
                        && matches!(m.reason, Refusal::Refused)
                    {
                        self.subs.remove(&m.sub_id);
                    }
                    Ok(bytes)
                };
            }
        }
    }
}

/// Dispatch one incoming request or write one queued delivery. Renewal never
/// consumes a delivery ordinal or replaces the attached space workers.
async fn exchange(
    state: &Arc<HttpState>,
    socket: &mut WebSocket,
    lease: &mut Lease,
    routing: &mut Routing,
    seq: &mut u64,
) -> Result<bool, Closing> {
    let capacity = routing
        .lanes
        .iter()
        .all(|l| l.connection.session.has_reply_capacity());
    let incoming = tokio::select! {
        packet = routing.next_packet(lease) => Ok(packet?),
        msg = socket.recv(), if capacity => Err(msg),
    };
    let mut bytes = match incoming {
        Ok(packet) => packet,
        Err(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => return Ok(true),
        Err(Some(Ok(Message::Binary(bytes)))) => {
            lease.live()?;
            match bytes.get(5) {
                Some(17) => {
                    let Some(Control::Renew { signature }) = Control::decode(&bytes) else {
                        return Err(Closing::Authority);
                    };
                    let config = &state.auth.deployment.as_ref().unwrap().config;
                    let renewed = lease.renew(&signature, config.lifetime_ms)?;
                    return Ok(send(socket, renewed).await.is_some());
                }
                Some(14) => {
                    let _ = send(socket, refuse(Refused::Authentication, vec![])).await;
                    return Ok(false);
                }
                _ => {}
            }
            let request = match ClientMessage::decode_positioned(&bytes) {
                Ok((m, generation)) => Request::View(m, generation),
                Err(DecodeError::Unknown { kind }) if kind > 19 => return Ok(true),
                Err(_) => Request::Source(SourceMessage::decode(&bytes).ok_or(Closing::Authority)?),
            };
            let Some(reply) = routing.dispatch(state, lease, request, bytes.len()).await? else {
                return Ok(true);
            };
            reply
        }
        _ => return Ok(false),
    };
    *seq = seq.checked_add(1).ok_or(Closing::Restart)?;
    bytes[10..18].copy_from_slice(&seq.to_le_bytes());
    Ok(socket.send(Message::Binary(bytes.into())).await.is_ok())
}

async fn serve_session(
    state: &Arc<HttpState>,
    socket: &mut WebSocket,
    lease: &mut Lease,
) -> Option<Closing> {
    let mut routing = Routing::default();
    let mut seq = 0;
    let mut ended = lease.ended.clone();
    loop {
        let result = tokio::select! {
            biased;
            _ = state.stopping.cancelled() => return Some(Closing::Restart),
            _ = tokio::time::sleep(lease.remaining()) => return Some(Closing::Expired),
            _ = ended.changed() => return *ended.borrow(),
            result = exchange(state, socket, lease, &mut routing, &mut seq) => result,
        };
        match result {
            Ok(true) => {}
            Ok(false) => return None,
            Err(reason) => return Some(reason),
        }
    }
}
