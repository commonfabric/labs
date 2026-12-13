//! One deployment socket multiplexes space workers in a single delivery order.

use super::*;
use crate::resolve::SessionIds;
use crate::{
    describe::{Delivery, describe_plan},
    protocol::{ReadOptions, UnsubscribeMessage},
};
use crate::{
    lifecycle::{Lease, refuse},
    protocol::{
        EventOutcome, FrameMessage, ReasonClass, Refusal, RefusalMessage, ServerMessage,
        with_generation,
    },
};
use commonfabric_core_abi::describe::{DESCRIBE, DESCRIBED, Describe};
use commonfabric_core_abi::resolve::{RESOLVE, RESOLVED, Resolve, Resolved, ResolvedMessage};
use commonfabric_core_abi::session::{Closing, Control, Refused};
use commonfabric_core_address::{Address, Entity, parse_strict};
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
                if matches!(ClientMessage::decode(&bytes), Err(DecodeError::Unknown { kind }) if kind > DESCRIBED)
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
    assets: Arc<PlanAssets>,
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
            Some((connection, output, endpoint.plans.clone()))
        };
        let (connection, output, plans) = match &state.routes {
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
            assets: plans,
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
    Resolve(Resolve, Option<Address>),
    Describe(Describe),
    View(ClientMessage, ReadOptions),
    Source(SourceMessage),
}

impl Request {
    fn space(&self, subs: &BTreeMap<u32, Vec<u8>>) -> Option<Vec<u8>> {
        Some(match self {
            Self::Describe(m) => m.space.to_vec(),
            Self::Resolve(_, address) => crate::auth::parse_did(address.as_ref()?.space()?)?
                .digest()
                .to_vec(),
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
            Self::Describe(m) => {
                return ServerMessage::Refusal(RefusalMessage {
                    seq: 1,
                    sub_id: 0,
                    request_id: m.request_id,
                    reason: Refusal::Refused,
                })
                .encode()
                .ok();
            }
            Self::Resolve(m, _) => return resolved(m.request_id, Resolved::NotFound),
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
    ids: SessionIds,
    reads: BTreeMap<u32, Delivery>,
    // A successful first or resume passed the writer's existence check.
    released: BTreeMap<u32, SpaceId>,
    targets: BTreeMap<u32, (u32, SpaceId)>,
    lanes: Vec<Lane>,
    subs: BTreeMap<u32, Vec<u8>>,
    saves: JoinSet<()>,
    next: usize,
}

fn resolved(request_id: u32, result: Resolved) -> Option<Vec<u8>> {
    ResolvedMessage {
        seq: 1,
        request_id,
        result,
    }
    .encode()
}

impl Lane {
    async fn instances(&self) -> Option<Vec<serde_json::Value>> {
        let c = &self.connection;
        let (reply, receive) = tokio::sync::oneshot::channel();
        c.queue
            .pattern(
                PatternCommand::Instances {
                    assets: self.assets.clone(),
                    reply,
                },
                0,
            )
            .ok()?;
        c.notify();
        receive.await.ok()?.ok()
    }

    async fn instance(&self, instance: &[u8]) -> Option<(SpaceId, PlanHash)> {
        let rows = self.instances().await?;
        let row = if instance.is_empty() {
            let [only] = rows.as_slice() else { return None };
            only
        } else {
            let id = hex(instance);
            rows.iter().find(|r| r["instanceId"] == id)?
        };
        Some((
            crate::auth::decode_hex(row["instanceId"].as_str()?)?,
            PlanHash(crate::auth::decode_hex(row["planHash"].as_str()?)?),
        ))
    }

    /// Fetch the configured instances from the writer, including any plan
    /// change since this lane attached.
    async fn resolve(&self, address: &Address) -> Resolved {
        let unavailable = Resolved::Unavailable {
            retry_after_ms: 1000,
        };
        let c = &self.connection;
        let Some(space) = address.space().and_then(crate::auth::parse_did) else {
            return Resolved::NotFound;
        };
        let Some(rows) = self.instances().await else {
            return unavailable;
        };
        if !role(c.session.acting.principal, &c.roles).is_some_and(Role::can_read) {
            return Resolved::NotFound;
        }
        let entity = match address.entity() {
            Some(Entity::Row(id)) => *id,
            _ => return Resolved::NotFound,
        };
        let Some(row) = rows.iter().find(|row| row["instanceId"] == hex(&entity)) else {
            return Resolved::NotFound;
        };
        let Some(plan) = row["planHash"]
            .as_str()
            .and_then(crate::auth::decode_hex)
            .map(PlanHash)
        else {
            return unavailable;
        };
        let Some(asset) = self.assets.root(plan) else {
            return unavailable;
        };
        let verified = asset.installed.verified();
        let Some((kind, tokens)) =
            crate::resolve::instance_kind(verified.executable(), plan, address.tokens())
        else {
            return Resolved::NotFound;
        };
        let Ok(canonical) = Address::new(
            address.authority().clone(),
            Some(space.to_string()),
            Some(Entity::Row(entity)),
            tokens,
        ) else {
            return Resolved::NotFound;
        };
        Resolved::Found {
            kind,
            space: space.digest(),
            entity,
            canonical: canonical.to_string(),
        }
    }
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
            Request::Describe(m) => {
                if !self.ids.contains(m.space, m.instance) {
                    return Ok(request.refused());
                }
                let released = self.released.iter().any(|(sub, instance)| {
                    *instance == m.instance && self.subs.get(sub) == Some(&id)
                });
                if !released {
                    return Ok(request.refused());
                }
                let Some((_, hash)) = lane.instance(&m.instance).await else {
                    return Ok(request.refused());
                };
                lease.live()?;
                let Some(asset) = lane.assets.root(hash) else {
                    return Ok(request.refused());
                };
                // Fetch checks live demand and the principal on the writer.
                // A plan-only installation has the same permission check.
                let (reply, receive) = tokio::sync::oneshot::channel();
                if c.queue
                    .pattern(
                        PatternCommand::Fetch {
                            session: c.session.clone(),
                            hash,
                            reply,
                        },
                        0,
                    )
                    .is_err()
                {
                    return Ok(request.refused());
                }
                c.notify();
                let files = match receive.await {
                    Ok(Ok(bundle)) => bundle.record.files,
                    Ok(Err(SaveError::NoSource)) => None,
                    _ => return Ok(request.refused()),
                };
                lease.live()?;
                let Some(current) = role(actor, &c.roles) else {
                    return Ok(request.refused());
                };
                let reply = describe_plan(
                    m,
                    current,
                    hash,
                    asset.installed.verified().executable(),
                    files.as_ref().map(|files| files.lock.as_slice()),
                )
                .and_then(|r| r.encode());
                return Ok(reply.or_else(|| request.refused()));
            }
            Request::Resolve(m, Some(address)) => {
                let result = lane.resolve(address).await;
                lease.live()?;
                self.ids.resolved(&result);
                return Ok(resolved(m.request_id, result));
            }
            Request::Resolve(_, None) => return Ok(request.refused()),
            Request::Source(_) => {
                let Request::Source(source) = request else {
                    unreachable!()
                };
                c.session.expect_reply();
                if !c.source_request(source, &mut self.saves).await {
                    return Err(Closing::Restart);
                }
            }
            Request::View(view, options) => {
                let mut release = None;
                match view {
                    ClientMessage::Subscribe(m) => {
                        if m.window.count > 65536
                            || (self.subs.len() >= 65536 && !self.subs.contains_key(&m.sub_id))
                            || self.subs.get(&m.sub_id).is_some_and(|v| *v != id)
                        {
                            return Ok(request.refused());
                        }
                        if options.generation != Some(lane.generation) || options.once {
                            m.positions = None;
                        }
                        if self.targets.contains_key(&m.sub_id) {
                            return Ok(request.refused());
                        }
                        if self.subs.contains_key(&m.sub_id)
                            && (options.once || self.reads.contains_key(&m.sub_id))
                        {
                            return Ok(request.refused());
                        }
                        if !lease.engine || options.projection.is_some() {
                            let Some((instance, hash)) = lane.instance(&m.instance).await else {
                                return Ok(request.refused());
                            };
                            lease.live()?;
                            let Some(asset) = lane.assets.root(hash) else {
                                return Ok(request.refused());
                            };
                            let root = m.instance.is_empty();
                            m.instance = instance.to_vec();
                            let Some(read) = Delivery::new(
                                hash,
                                asset.installed.verified().executable(),
                                m,
                                options,
                            ) else {
                                return Ok(request.refused());
                            };
                            if root {
                                m.instance.clear();
                                m.positions = None;
                            }
                            m.held_plan_hashes = lane.assets.entries.keys().map(|h| h.0).collect();
                            self.reads.insert(m.sub_id, read);
                        }
                        if options.once {
                            release = Some(m.sub_id);
                        }
                        if let Ok(target) = SpaceId::try_from(m.instance.as_slice()) {
                            self.targets.insert(m.sub_id, (m.request_id, target));
                        }
                        self.subs.insert(m.sub_id, id);
                    }
                    ClientMessage::Window(m) if m.window.count > 65536 => {
                        return Ok(request.refused());
                    }
                    ClientMessage::Window(m) => {
                        if let Some(read) = self.reads.get_mut(&m.sub_id) {
                            read.count = m.window.count;
                        }
                    }
                    ClientMessage::Unsubscribe(m) => {
                        self.released.remove(&m.sub_id);
                        self.reads.remove(&m.sub_id);
                        self.subs.remove(&m.sub_id);
                        self.targets.remove(&m.sub_id);
                    }
                    ClientMessage::Event(m) if !self.ids.permits(m) => {
                        return Ok(ServerMessage::Frame(FrameMessage {
                            seq: 1,
                            outcomes: vec![EventOutcome {
                                client_event_id: m.client_event_id.clone(),
                                kind: crate::queue::rejected(ReasonClass::NotFound),
                            }],
                            ..Default::default()
                        })
                        .encode()
                        .ok());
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
                    .lookup(move || {
                        queue.request(session.clone(), message, size)?;
                        if let Some(sub_id) = release {
                            queue.request(
                                session,
                                ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id }),
                                0,
                            )?;
                        }
                        HostResult::Ok(())
                    })
                    .await
                    .map_err(|_| Closing::Restart)?
                    .map_err(|_| Closing::Restart)?;
                c.notify();
                if let Some(sub) = release {
                    // The writer processes this barrier after the unsubscribe.
                    // No later request can inherit the temporary demand.
                    let (reply, receive) = tokio::sync::oneshot::channel();
                    c.queue
                        .pattern(PatternCommand::Membership(reply), 0)
                        .map_err(|_| Closing::Restart)?;
                    c.notify();
                    receive.await.map_err(|_| Closing::Restart)?;
                    self.subs.remove(&sub);
                }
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
                    let mut view = ServerMessage::decode(&bytes).map_err(|_| Closing::Restart)?;
                    let projected = match &view {
                        ServerMessage::First(first) => self.reads.contains_key(&first.sub_id),
                        ServerMessage::Frame(frame) => frame
                            .deltas
                            .iter()
                            .any(|d| self.reads.contains_key(&d.sub_id)),
                        _ => false,
                    };
                    if let Ok(space) = SpaceId::try_from(lane.connection.queue.id.as_slice()) {
                        let empty = || crate::protocol::Dictionaries {
                            plans: vec![0; 4],
                            ..Default::default()
                        };
                        match &mut view {
                            ServerMessage::First(first)
                                if self.reads.contains_key(&first.sub_id) =>
                            {
                                let read = &self.reads[&first.sub_id];
                                if !commonfabric_core_abi::describe::matches_first(
                                    &first.dictionaries.identifiers,
                                    &space,
                                    &read.instance,
                                    read.hash,
                                    read.slot,
                                ) {
                                    return Err(Closing::Restart);
                                }
                                first.dictionaries = empty();
                                read.release(
                                    first.sub_id,
                                    &mut first.positions,
                                    &mut first.rows,
                                    false,
                                    &mut first.dictionaries,
                                )
                                .ok_or(Closing::Restart)?;
                                first.support_rows.clear();
                                first.changes = None;
                                self.ids.sent(space, read.instance);
                                if read.once {
                                    self.reads.remove(&first.sub_id);
                                } else {
                                    self.released.insert(first.sub_id, read.instance);
                                }
                            }
                            ServerMessage::Frame(frame) if !lease.engine || projected => {
                                frame.dictionaries = empty();
                                frame.deltas.retain(|d| {
                                    self.subs.get(&d.sub_id).is_some_and(|s| s == &space)
                                });
                                for d in &mut frame.deltas {
                                    let read = self.reads.get(&d.sub_id).ok_or(Closing::Restart)?;
                                    read.release(
                                        d.sub_id,
                                        &mut d.positions,
                                        &mut d.delta,
                                        true,
                                        &mut frame.dictionaries,
                                    )
                                    .ok_or(Closing::Restart)?;
                                }
                                if frame.deltas.is_empty()
                                    && frame.outcomes.is_empty()
                                    && frame.replies.is_empty()
                                {
                                    continue;
                                }
                            }
                            ServerMessage::First(_) if !lease.engine => continue,
                            ServerMessage::First(first) => {
                                if let Some((actual, instance)) =
                                    commonfabric_core_abi::resolve::first_target(
                                        &first.dictionaries.identifiers,
                                    )
                                    && actual == space
                                    && self.subs.contains_key(&first.sub_id)
                                {
                                    self.released.insert(first.sub_id, instance);
                                }
                            }
                            _ => {}
                        }
                        self.ids.delivery(space, &view);
                        if let ServerMessage::Frame(frame) = &view {
                            for delta in &frame.deltas {
                                if let Some(&(request, target)) = self.targets.get(&delta.sub_id)
                                    && delta.request_id == Some(request)
                                    && self.subs.get(&delta.sub_id).is_some_and(|id| id == &space)
                                {
                                    self.targets.remove(&delta.sub_id);
                                    self.released.insert(delta.sub_id, target);
                                    self.ids.sent(space, target);
                                }
                            }
                        } else if let ServerMessage::First(first) = &view {
                            self.targets.remove(&first.sub_id);
                        }
                    }
                    let bytes = if bytes[5] == 5 && lease.engine && !projected {
                        bytes
                    } else {
                        let tables = match &mut view {
                            ServerMessage::First(first) => {
                                if lease.engine && !projected {
                                    commonfabric_core_abi::session::bind_first_session(
                                        &mut first.dictionaries.identifiers,
                                        &lease.public_id,
                                    )
                                    .ok_or(Closing::Restart)?;
                                }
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
                    {
                        if self
                            .targets
                            .get(&m.sub_id)
                            .is_some_and(|(id, _)| *id == m.request_id)
                        {
                            self.targets.remove(&m.sub_id);
                        }
                        if matches!(m.reason, Refusal::Refused) {
                            self.subs.remove(&m.sub_id);
                            self.released.remove(&m.sub_id);
                            self.reads.remove(&m.sub_id);
                        }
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
            let request = match ClientMessage::decode_read(&bytes) {
                Ok((m, options)) => Request::View(m, options),
                Err(DecodeError::Unknown { kind: DESCRIBE }) => {
                    Request::Describe(Describe::decode(&bytes).ok_or(Closing::Authority)?)
                }
                Err(DecodeError::Unknown { kind: RESOLVE }) => {
                    let m = Resolve::decode(&bytes).ok_or(Closing::Authority)?;
                    let config = &state.auth.deployment.as_ref().unwrap().config;
                    let expected = config
                        .authority
                        .clone()
                        .unwrap_or_else(|| state.address.to_string());
                    let address = parse_strict(&m.address)
                        .ok()
                        .filter(|a| a.authority().to_string() == expected);
                    Request::Resolve(m, address)
                }
                Err(DecodeError::Unknown {
                    kind: RESOLVED | DESCRIBED,
                }) => return Err(Closing::Authority),
                Err(DecodeError::Unknown { kind }) if kind > DESCRIBED => return Ok(true),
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
