//! One deployment socket multiplexes space workers in a single delivery order.

use super::*;
use crate::directory::{DeliveryQueue, Peer};
use crate::exec_core::{ReceiptHandle, Retry};
use crate::lifecycle::chain::Verified;
use crate::protocol::{Disposition, Outcome, Shown, call};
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
use commonfabric_core_abi::administration::{self, Options};
use commonfabric_core_abi::describe::{DESCRIBE, DESCRIBED, Describe};
use commonfabric_core_abi::outcome_query::{OUTCOME, OutcomeQuery, SETTLED, Settled, SettledState};
use commonfabric_core_abi::resolve::{RESOLVE, RESOLVED, Resolve, Resolved, ResolvedMessage};
use commonfabric_core_abi::session::{Closing, Control, Refused};
use commonfabric_core_abi::space::{
    CREATE, CREATED, Create, CreateResult, Created, NONCE, REVIEW, Review,
};
use commonfabric_core_address::{Address, Entity, parse_strict};
use commonfabric_core_exec::space_instance::Session as SpaceSession;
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
                result = handshake(&state.auth, &authority, &mut socket,matches!(state.routes,Routes::Directory(_))) => result,
            };
            let terminal = match result {
                Ok((mut lease, session)) => {
                    let reason = serve_session(&state, &mut socket, &mut lease, session).await;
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
    directory: bool,
) -> Result<(Lease, (SpaceSession, Verified)), Box<Control>> {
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
                if matches!(ClientMessage::decode(&bytes), Err(DecodeError::Unknown { kind }) if kind > NONCE)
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
    // Capture the exact key and chain that deployment.open authenticates.
    // A represented device can sign with a key distinct from the principal.
    let session_signing_key = crate::auth::parse_did(&open.signing_key)
        .ok_or_else(invalid)?
        .digest();
    let (lease, welcome) = deployment.open(auth, &nonce, authority, open)?;
    let verified = lease.verified().ok_or_else(invalid)?;
    if !directory && !verified.unrestricted() {
        return Err(invalid());
    }
    let acts_for = verified.acts_for();
    timeout(WRITE_DEADLINE, send(socket, welcome))
        .await
        .ok()
        .flatten()
        .ok_or_else(unavailable)?;
    let session = SpaceSession {
        principal: verified.access_principal(),
        session_signing_key,
        acts_for,
    };
    Ok((lease, (session, verified)))
}

struct SentEvent {
    instance: [u8; 32],
    target: [u8; 32],
    key: Retry,
    outstanding: usize,
}

struct Lane {
    connection: Connection,
    assets: Arc<PlanAssets>,
    output: mpsc::Receiver<Outbound>,
    generation: u64,
    receipts: ReceiptHandle,
    events: BTreeMap<Vec<u8>, SentEvent>,
    designations: BTreeSet<Vec<u8>>,
    resync: bool,
    closed: std::pin::Pin<Box<dyn Future<Output = ()> + Send + Sync>>,
}

impl Lane {
    async fn connect(
        state: &Arc<HttpState>,
        lease: &Lease,
        id: &[u8],
    ) -> Option<(Connection, mpsc::Receiver<Outbound>, Arc<PlanAssets>)> {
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
        Some(match &state.routes {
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
        })
    }

    /// The queue pins the store generation for the life of this attachment.
    async fn attach(
        state: &Arc<HttpState>,
        lease: &Lease,
        id: &[u8],
    ) -> Result<Option<Self>, Closing> {
        let Some((connection, output, plans)) = Self::connect(state, lease, id).await else {
            return Ok(None);
        };
        if !role(lease.principal, &connection.roles).is_some_and(Role::can_read) {
            return Ok(None);
        }
        let (reply, receive) = tokio::sync::oneshot::channel();
        connection
            .queue
            .pattern(PatternCommand::Receipts(reply), 0)
            .map_err(|_| Closing::Restart)?;
        connection.notify();
        let (generation, receipts) = receive
            .await
            .map_err(|_| Closing::Restart)?
            .map_err(|_| Closing::Restart)?;
        state.sources.lock().expect("source sessions").insert(
            (lease.token, id.to_vec()),
            SourceSession {
                queue: connection.queue.clone(),
                session: connection.session.clone(),
            },
        );
        let closed = connection.session.closed.clone();
        let finished = connection.session.finished.clone();
        Ok(Some(Self {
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
            receipts,
            events: BTreeMap::new(),
            designations: BTreeSet::new(),
            resync: false,
        }))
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

pub(crate) enum Request {
    Create(Create),
    Review(Review),
    Outcome(OutcomeQuery),
    Resolve(Resolve, Option<Address>),
    Describe(Describe),
    View(ClientMessage, ReadOptions),
    Source(SourceMessage),
}

impl Request {
    pub(crate) fn space(&self, subs: &BTreeMap<u32, Vec<u8>>) -> Option<Vec<u8>> {
        Some(match self {
            Self::Review(m) => m.space_id.to_vec(),
            Self::Outcome(m) => m.space_id.to_vec(),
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

    pub(crate) fn refused(&self) -> Option<Vec<u8>> {
        let view = match self {
            Self::Create(m) => {
                return Created {
                    seq: 1,
                    request_id: m.request_id,
                    result: CreateResult::Refused,
                }
                .encode();
            }
            Self::Review(Review { request_id, .. })
            | Self::Outcome(OutcomeQuery { request_id, .. })
            | Self::Describe(Describe { request_id, .. }) => {
                return ServerMessage::Refusal(RefusalMessage {
                    seq: 1,
                    sub_id: 0,
                    request_id: *request_id,
                    reason: Refusal::NotFound,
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
        let outcome = |id: &[u8]| event_reply(id, crate::queue::rejected(ReasonClass::NotFound));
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
    directory: Option<(Arc<Peer>, DeliveryQueue)>,
    ids: SessionIds,
    reads: BTreeMap<u32, Delivery>,
    // A client detecting a generation change may repeat the baseline once.
    resets: std::collections::BTreeSet<u32>,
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

fn event_reply(id: &[u8], kind: Outcome) -> ServerMessage {
    ServerMessage::Frame(FrameMessage {
        seq: 1,
        outcomes: vec![EventOutcome {
            client_event_id: id.to_vec(),
            kind,
        }],
        ..Default::default()
    })
}

fn grant_names(ids: &mut SessionIds, space: SpaceId, receipt: &call::Outcome) {
    if let Disposition::Committed { minted, result, .. } = &receipt.disposition {
        for row in minted {
            ids.sent(space, row.id);
        }
        if let Shown::Value(call::Value::Ref(id)) = result {
            ids.sent(space, *id);
        }
    }
}

impl Lane {
    async fn lookup(&self, key: Retry) -> Result<SettledState, Closing> {
        let receipts = self.receipts.clone();
        self.connection
            .state
            .lookup(move || {
                receipts
                    .lock()
                    .expect("receipt reader")
                    .as_mut()
                    .ok_or(Closing::Restart)?
                    .query(key)
                    .map_err(|_| Closing::Restart)
            })
            .await
            .map_err(|_| Closing::Restart)?
    }

    /// The socket owns this packet before awaiting the reader. No incoming
    /// message can cancel a partially checked delivery.
    async fn filter_frame(&mut self, frame: &mut FrameMessage) -> Result<(), Closing> {
        let receipts = self.receipts.clone();
        let session = self.connection.session.acting;
        let actor = session.principal;
        let roles = self.connection.roles.clone();
        let events = frame
            .replies
            .iter()
            .map(|r| {
                if self.designations.remove(&r.client_event_id) {
                    return Ok(None);
                }
                let event = self
                    .events
                    .get_mut(&r.client_event_id)
                    .ok_or(Closing::Restart)?;
                let target = (event.instance, event.target, event.key);
                event.outstanding -= 1;
                if event.outstanding == 0 {
                    self.events.remove(&r.client_event_id);
                }
                Ok(Some(target))
            })
            .collect::<Result<Vec<_>, Closing>>()?;
        let mut replies = std::mem::take(&mut frame.replies);
        frame.replies = self
            .connection
            .state
            .lookup(move || {
                let mut reader = receipts.lock().expect("receipt reader");
                for (reply, event) in replies.iter_mut().zip(events) {
                    let Some((instance, target, key)) = event else {
                        continue;
                    };
                    match &mut reply.kind {
                        Outcome::Receipt(receipt) => reader
                            .as_mut()
                            .ok_or("Closed receipt reader")?
                            .deliver(actor, instance, target, receipt)?,
                        Outcome::Rejected { reason } if reason.class() == ReasonClass::Budget => {
                            if let Some(reader) = reader.as_ref() {
                                reader.reject(key, session.id);
                            }
                        }
                        _ => {}
                    }
                    if !role(actor, &roles).is_some_and(Role::can_read) {
                        reply.kind = crate::queue::rejected(ReasonClass::NotFound);
                    }
                }
                HostResult::Ok(replies)
            })
            .await
            .map_err(|_| Closing::Restart)?
            .map_err(|_| Closing::Restart)?;
        Ok(())
    }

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
        extensions: Options,
        size: usize,
    ) -> Result<Option<Vec<u8>>, Closing> {
        if let Routes::Directory(directory) = &state.routes {
            let directory = directory
                .lock()
                .map_err(|_| Closing::Restart)?
                .shared
                .clone();
            let peer = self.directory.as_ref().ok_or(Closing::Restart)?.0.clone();
            let turn = directory.route(&peer, &request).await;
            let sessions = state.auth.sessions().ok_or(Closing::Restart)?;
            let token = lease.token;
            let compiler = state.compiler.clone();
            state
                .lookup(move || {
                    if sessions.principal(&token)
                        != Some(commonfabric_core_store::events::PrincipalId(
                            peer.verified.principal().digest(),
                        ))
                    {
                        return Err(Closing::Authority);
                    }
                    directory
                        .dispatch(turn, &peer, request, extensions, &compiler)
                        .map_err(|_| Closing::Restart)
                })
                .await
                .map_err(|_| Closing::Restart)??;
            return Ok(None);
        }
        if extensions != Options::default() {
            return Ok(request.refused());
        }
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
                let Some(lane) = Lane::attach(state, lease, &id).await? else {
                    return Ok(request.refused());
                };
                self.lanes.push(lane);
                self.lanes.len() - 1
            }
        };
        lease.live()?;
        let lane = &mut self.lanes[index];
        let c = &lane.connection;
        let actor = lease.principal;
        let Some(access) = role(actor, &c.roles).filter(|r| *r >= Role::Reader) else {
            return Ok(request.refused());
        };
        match &mut request {
            Request::Create(_) | Request::Review(_) => return Ok(request.refused()),
            Request::Outcome(m) => {
                let key = Retry {
                    principal: actor.0,
                    target: m.target,
                    event: m.client_event_id,
                };
                let state = lane.lookup(key).await?;
                lease.live()?;
                if !role(actor, &c.roles).is_some_and(Role::can_read) {
                    return Ok(request.refused());
                }
                if let SettledState::Found(receipt) = &state {
                    grant_names(&mut self.ids, m.space_id, receipt);
                }
                return Ok(Some(
                    Settled {
                        seq: 1,
                        request_id: m.request_id,
                        state,
                    }
                    .encode()
                    .ok_or(Closing::Restart)?,
                ));
            }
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
                let mut replace = None;
                match view {
                    ClientMessage::Subscribe(m) => {
                        if m.window.count > 65536
                            || (self.subs.len() >= 65536 && !self.subs.contains_key(&m.sub_id))
                            || self.subs.get(&m.sub_id).is_some_and(|v| *v != id)
                        {
                            return Ok(request.refused());
                        }
                        let stale = !options.once
                            && m.positions.is_some()
                            && options.generation.is_some_and(|g| g != lane.generation);
                        let restart = !options.once
                            && m.positions.is_none()
                            && self.resets.contains(&m.sub_id);
                        if options.generation != Some(lane.generation) || options.once {
                            m.positions = None;
                        }
                        if self.targets.contains_key(&m.sub_id) {
                            return Ok(request.refused());
                        }
                        if self.subs.contains_key(&m.sub_id)
                            && !restart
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
                        self.resets.remove(&m.sub_id);
                        if stale {
                            self.resets.insert(m.sub_id);
                        } else if restart {
                            self.released.remove(&m.sub_id);
                            replace = Some(m.sub_id);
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
                        self.resets.remove(&m.sub_id);
                        self.released.remove(&m.sub_id);
                        self.reads.remove(&m.sub_id);
                        self.subs.remove(&m.sub_id);
                        self.targets.remove(&m.sub_id);
                    }
                    ClientMessage::DesignateRoot {
                        client_event_id, ..
                    } => {
                        if lane.events.contains_key(client_event_id)
                            || !lane.designations.insert(client_event_id.clone())
                        {
                            return Err(Closing::Authority);
                        }
                    }
                    ClientMessage::Event(m) => {
                        if lane.designations.contains(&m.client_event_id) {
                            return Err(Closing::Authority);
                        }
                        let Some(target) = m.outcome_target() else {
                            return Ok(event_reply(
                                &m.client_event_id,
                                crate::queue::rejected(ReasonClass::Invalid),
                            )
                            .encode()
                            .ok());
                        };
                        let key = Retry::new(actor.0, target, &m.client_event_id);
                        if !self.ids.permits(m)
                            || (!crate::exec_core::is_refresh(m) && !access.can_write())
                        {
                            // Only a fixed-width CALL-18 key can recover a receipt
                            // without prior name delivery. Other IDs must first
                            // resolve the target on this session or use a query.
                            if m.client_event_id.len() != 32 {
                                return Ok(request.refused());
                            }
                            let cutoff = crate::lifecycle::now() / 1000 * 1000;
                            let kind = if m.created_at_ms
                                < cutoff.saturating_sub(
                                    commonfabric_core_store::events::AdmissionConfig::default()
                                        .retry_window_ms,
                                ) as f64
                            {
                                crate::queue::rejected(ReasonClass::Expired)
                            } else {
                                let SettledState::Found(receipt) = lane.lookup(key).await? else {
                                    return Ok(request.refused());
                                };
                                lease.live()?;
                                if !role(actor, &c.roles).is_some_and(Role::can_read) {
                                    return Ok(request.refused());
                                }
                                grant_names(
                                    &mut self.ids,
                                    id.as_slice().try_into().map_err(|_| Closing::Restart)?,
                                    &receipt,
                                );
                                Outcome::Receipt(Box::new(receipt))
                            };
                            return Ok(event_reply(&m.client_event_id, kind).encode().ok());
                        }
                        let instance = m
                            .instance
                            .as_slice()
                            .try_into()
                            .map_err(|_| Closing::Authority)?;
                        let sent =
                            lane.events
                                .entry(m.client_event_id.clone())
                                .or_insert(SentEvent {
                                    instance,
                                    target,
                                    key,
                                    outstanding: 0,
                                });
                        // A frame correlates by identifier only. Never check a
                        // receipt against another outstanding event's target.
                        if sent.target != target {
                            return Err(Closing::Authority);
                        }
                        sent.outstanding += 1;
                    }
                }
                let Request::View(message, _) = request else {
                    unreachable!()
                };
                if !matches!(message, ClientMessage::Unsubscribe(_)) {
                    c.session.expect_reply();
                }
                let queue = c.queue.clone();
                let session = c.session.clone();
                let attempt = match &message {
                    ClientMessage::Event(m) => lane
                        .events
                        .get(&m.client_event_id)
                        .filter(|sent| sent.outstanding == 1)
                        .map(|sent| (sent.key, m.client_event_id.clone(), lane.receipts.clone())),
                    _ => None,
                };
                state
                    .lookup(move || {
                        if let Some(sub_id) = replace {
                            queue.request(
                                session.clone(),
                                ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id }),
                                0,
                            )?;
                        }
                        queue.request(session.clone(), message, size)?;
                        // A rate or capacity refusal follows argument preparation.
                        // Clear it even if this socket closes before draining Busy.
                        if let Some((key, id, receipts)) = attempt
                            && session.depends_on_busy(&[id])
                            && let Some(reader) = receipts.lock().expect("receipt reader").as_ref()
                        {
                            reader.reject(key, session.acting.id);
                        }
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

    async fn next_packet(&mut self) -> Result<(usize, Vec<u8>), Closing> {
        if let Some((peer, output)) = &mut self.directory {
            return tokio::select! {
                biased;
                _ = peer.closed.cancelled() => Err(Closing::Restart),
                reply = output.recv() => Ok((0, reply.ok_or(Closing::Restart)?.0)),
            };
        }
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
                return Ok((index, bytes));
            }
        }
    }

    async fn deliver_packet(
        &mut self,
        lease: &Lease,
        index: usize,
        bytes: Vec<u8>,
    ) -> Result<Option<Vec<u8>>, Closing> {
        let lane = &mut self.lanes[index];
        if matches!(bytes[5], 4 | 5) {
            let mut view = ServerMessage::decode(&bytes).map_err(|_| Closing::Restart)?;
            let filtered = matches!(&view,ServerMessage::Frame(frame) if !frame.replies.is_empty());
            if let ServerMessage::Frame(frame) = &mut view
                && filtered
            {
                lane.filter_frame(frame).await?;
                lease.live()?;
            }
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
                    ServerMessage::First(first) if self.reads.contains_key(&first.sub_id) => {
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
                        frame
                            .deltas
                            .retain(|d| self.subs.get(&d.sub_id).is_some_and(|s| s == &space));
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
                            return Ok(None);
                        }
                    }
                    ServerMessage::First(_) if !lease.engine => return Ok(None),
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
            let bytes = if bytes[5] == 5 && lease.engine && !projected && !filtered {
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
        }
        .map(Some)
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
        packet = routing.next_packet() => Ok(packet?),
        msg = socket.recv(), if capacity => Err(msg),
    };
    let mut bytes = match incoming {
        Ok((_, bytes)) if routing.directory.is_some() => {
            lease.live()?;
            bytes
        }
        Ok((index, bytes)) => match routing.deliver_packet(lease, index, bytes).await? {
            Some(bytes) => bytes,
            None => return Ok(true),
        },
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
            let mut extensions = Options::default();
            let request = match ClientMessage::decode_scoped(&bytes) {
                Ok((m, options, branch)) => {
                    extensions.branch = branch;
                    Request::View(m, options)
                }
                Err(DecodeError::Unknown { kind: CREATE }) => {
                    Request::Create(Create::decode(&bytes).ok_or(Closing::Authority)?)
                }
                Err(DecodeError::Unknown { kind: REVIEW }) => {
                    Request::Review(Review::decode(&bytes).ok_or(Closing::Authority)?)
                }
                Err(DecodeError::Unknown { kind: OUTCOME }) => {
                    Request::Outcome(OutcomeQuery::decode(&bytes).ok_or(Closing::Authority)?)
                }
                Err(DecodeError::Unknown { kind: DESCRIBE }) => {
                    extensions.branch = administration::branch(&bytes).ok_or(Closing::Authority)?;
                    Request::Describe(Describe::decode(&bytes).ok_or(Closing::Authority)?)
                }
                Err(DecodeError::Unknown { kind: RESOLVE }) => {
                    extensions.branch = administration::branch(&bytes).ok_or(Closing::Authority)?;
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
                    kind: RESOLVED | DESCRIBED | SETTLED | CREATED | NONCE,
                }) => return Err(Closing::Authority),
                Err(DecodeError::Unknown { kind }) if kind > NONCE => return Ok(true),
                Err(_) => {
                    let (message, o) =
                        SourceMessage::decode_with(&bytes).ok_or(Closing::Authority)?;
                    extensions = o;
                    Request::Source(message)
                }
            };
            let Some(reply) = routing
                .dispatch(state, lease, request, extensions, bytes.len())
                .await?
            else {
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
    session: (SpaceSession, Verified),
) -> Option<Closing> {
    let mut routing = Routing::default();
    if matches!(state.routes, Routes::Directory(_)) {
        routing.directory = Some(Peer::channel(
            lease.public_id,
            session.0,
            session.1,
            state.auth.sessions()?,
            lease.token,
        ));
    }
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
