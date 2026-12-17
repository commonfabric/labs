//! One deployment socket multiplexes space workers in a single delivery order.

use super::*;
use crate::directory::{DeliveryQueue, Peer};
use crate::lifecycle::chain::Verified;
use crate::protocol::{Outcome, ReadOptions};
use crate::{
    lifecycle::{Lease, refuse},
    protocol::{EventOutcome, FrameMessage, ReasonClass, Refusal, RefusalMessage, ServerMessage},
};
use commonfabric_core_abi::administration::{self, Options};
use commonfabric_core_abi::describe::{DESCRIBE, DESCRIBED, Describe};
use commonfabric_core_abi::outcome_query::{OUTCOME, OutcomeQuery, SETTLED};
use commonfabric_core_abi::resolve::{RESOLVE, RESOLVED, Resolve, Resolved, ResolvedMessage};
use commonfabric_core_abi::session::{self, Closing, Control, Further, Refused, Routing as Route};
use commonfabric_core_abi::space::{
    CREATE, CREATED, Create, CreateResult, Created, NONCE, REVIEW, Review,
};
use commonfabric_core_address::{Address, parse_strict};
use commonfabric_core_exec::space_instance::Session as SpaceSession;
use futures_util::SinkExt;
use tokio::sync::mpsc;
pub(super) async fn alive() -> Response {
    Json(serde_json::json!({"status":"ready"})).into_response()
}

/// The authority a session from these headers binds, for the session socket
/// and the description: the server's own, a development origin's, or the
/// server's own for a page on a listed host origin.
pub(super) fn authority(state: &HttpState, headers: &HeaderMap) -> Option<String> {
    admitted(state, headers, true)
}

/// As `authority`, for a socket no page of a host origin opens.
pub(super) fn own_authority(state: &HttpState, headers: &HeaderMap) -> Option<String> {
    admitted(state, headers, false)
}

fn admitted(state: &HttpState, headers: &HeaderMap, hosts: bool) -> Option<String> {
    let deployment = &state.auth.deployment;
    let expected = deployment
        .config
        .authority
        .clone()
        .unwrap_or_else(|| state.address.to_string());
    let host = headers.get(header::HOST)?.to_str().ok()?;
    let local = host == expected
        || state.address.ip().is_loopback()
            && host == format!("localhost:{}", state.address.port());
    if headers.get_all(header::HOST).iter().count() != 1
        || headers.get_all(header::ORIGIN).iter().count() > 1
    {
        return None;
    }
    if let Some(value) = headers.get(header::ORIGIN) {
        let origin = value.to_str().ok()?;
        if let Some(alias) = state.auth.dev_origins.get(origin) {
            return (local || host == alias.as_str()).then(|| alias.to_string());
        }
        // A listed host's page reaches this server at its own authority, so
        // the exchange binds that authority and not the page's.
        if hosts && state.auth.host_origins.contains(origin) {
            return local.then(|| host.to_owned());
        }
        if !local || (origin != format!("http://{host}") && origin != format!("https://{host}")) {
            return None;
        }
    }
    (local || state.auth.dev_origins.values().any(|a| a.as_str() == host)).then(|| host.to_owned())
}

pub(super) async fn description(
    State(state): State<Arc<HttpState>>,
    headers: HeaderMap,
) -> Response {
    let Some(authority) = authority(&state, &headers) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let deployment = &state.auth.deployment;
    match deployment.description(&authority) {
        Some(body) => ([(header::CACHE_CONTROL, "no-store")], Json(body)).into_response(),
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

pub(super) fn upgrade(state: Arc<HttpState>, headers: HeaderMap, upgrade: RawUpgrade) -> Response {
    let Some(authority) = authority(&state, &headers) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let tracked = state.connections.token();
    upgrade
        .protocols([PROTOCOL])
        .max_message_size(MAX_FRAME_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .on_upgrade(move |socket| async move {
            let _tracked = tracked;
            let state = state;
            let mut socket = socket;
            let first = tokio::select! {
                _ = state.stopping.cancelled() => return,
                result = handshake(&state.auth, &authority, &mut socket) => result,
            };
            match first {
                Ok(first) => {
                    multiplex(&state, &authority, &mut socket, first).await;
                }
                Err(reason) => {
                    let _ = timeout(WRITE_DEADLINE, send(&mut socket, *reason)).await;
                }
            }
            // A peer close already queued its reply. Closing the sink flushes
            // it, while sending a second close fails before the flush.
            let _ = timeout(WRITE_DEADLINE, socket.close()).await;
        })
}

type Opened = (Lease, (SpaceSession, Verified, ClientKind), Control);

pub(super) async fn send(socket: &mut WebSocket, m: Control) -> Option<()> {
    socket.send(Message::Binary(m.encode()?.into())).await.ok()
}

pub(super) async fn handshake(
    auth: &Auth,
    authority: &str,
    socket: &mut WebSocket,
) -> Result<Opened, Box<Control>> {
    let unavailable = || Box::new(refuse(Refused::Unavailable, vec![]));
    let invalid = || Box::new(refuse(Refused::Authentication, vec![]));
    let deployment = &auth.deployment;
    let challenge = auth.challenge().ok_or_else(unavailable)?;
    let deadline = challenge.expires.into();
    let nonce = challenge.nonce;
    timeout_at(deadline, send(socket, deployment.challenge(nonce)))
        .await
        .ok()
        .flatten()
        .ok_or_else(invalid)?;
    let bytes = loop {
        match timeout_at(deadline, socket.recv()).await {
            Ok(Some(Ok(Message::Binary(bytes)))) => {
                if bytes.get(5) == Some(&14) {
                    break bytes;
                }
                if matches!(ClientMessage::decode(&bytes), Err(DecodeError::Unknown { kind }) if kind > session::FURTHER)
                {
                    continue;
                }
                return Err(invalid());
            }
            Ok(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => continue,
            _ => return Err(invalid()),
        }
    };
    authenticate(auth, authority, &challenge, &bytes)
}

fn authenticate(
    auth: &Auth,
    authority: &str,
    challenge: &crate::auth::PendingChallenge<'_>,
    bytes: &[u8],
) -> Result<Opened, Box<Control>> {
    let invalid = || Box::new(refuse(Refused::Authentication, vec![]));
    let route = Route::decode(bytes)
        .filter(|r| r.session == 0)
        .ok_or_else(invalid)?;
    let Some(Control::Open(open)) = Control::decode(bytes) else {
        return Err(invalid());
    };
    let kind = open.kind.clone();
    if std::time::Instant::now() >= challenge.expires {
        return Err(invalid());
    }
    let (lease, mut welcome) =
        auth.deployment
            .open(&challenge.nonce, authority, open, route.reads_for)?;
    if lease.presence.is_some()
        && let Control::Welcome { offers, .. } = &mut welcome
    {
        offers.push(commonfabric_core_protocol::presence::FEATURE.into());
    }
    let verified = lease.verified().ok_or_else(invalid)?;
    let acts_for = verified.acts_for();
    let session = SpaceSession {
        principal: verified.access_principal(),
        session_signing_key: verified.signer().digest(),
        acts_for,
    };
    Ok((lease, (session, verified, kind), welcome))
}

pub(crate) enum Request {
    Editor(commonfabric_core_abi::collaborative::Request),
    Create(Create),
    CreationReview(Create),
    Review(Review),
    PatternReview(
        Review,
        [u8; 32],
        Option<commonfabric_core_abi::space::TemplateReview>,
    ),
    Outcome(OutcomeQuery),
    Resolve(Resolve, Option<Address>),
    Describe(Describe),
    View(ClientMessage, ReadOptions),
    Source(SourceMessage),
}

impl Request {
    pub(crate) fn space(&self, subs: &BTreeMap<u32, Vec<u8>>) -> Option<Vec<u8>> {
        Some(match self {
            Self::Editor(m) => subs.get(&m.editor.sub_id)?.clone(),
            Self::CreationReview(m) => m.genesis.space_id.to_vec(),
            Self::Review(m) | Self::PatternReview(m, ..) => m.space_id.to_vec(),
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
            Self::Editor(m) => return m.refusal().encode(),
            Self::Create(m) => {
                return Created {
                    seq: 1,
                    request_id: m.request_id,
                    result: CreateResult::Refused,
                }
                .encode();
            }
            Self::CreationReview(Create { request_id, .. })
            | Self::Review(Review { request_id, .. })
            | Self::PatternReview(Review { request_id, .. }, ..)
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

struct Routing {
    state: Arc<HttpState>,
    peer: Arc<Peer>,
    output: DeliveryQueue,
}
impl Drop for Routing {
    fn drop(&mut self) {
        self.peer.depart(&self.state.directory.shared, &self.state);
    }
}

impl Routing {
    async fn dispatch(
        &self,
        state: &Arc<HttpState>,
        lease: &Lease,
        request: Request,
        extensions: Options,
    ) -> Result<(), Closing> {
        let directory = state.directory.shared.clone();
        let peer = self.peer.clone();
        let mut request = request;
        let Some(admission) = directory.admit(&peer, &mut request, true) else {
            return Ok(());
        };
        let prepare = matches!(
            &request,
            Request::Source(commonfabric_core_abi::source::SourceMessage::SavePattern { .. })
        ) || matches!(&request, Request::View(crate::protocol::ClientMessage::Event(m), _)
                if m.handler == commonfabric_core_exec::space_instance::SpaceVerbId::Merge as u32);
        let (request, extensions, compiled) = if prepare
            && let Some(turn) = directory.route(&peer, &request).await
        {
            let host = directory.clone();
            let sender = peer.clone();
            let compiler = state.compiler.clone();
            let (request, extensions, work) = state
                .lookup(move || {
                    let work = host.prepare_source(turn, &sender, &request, &extensions, &compiler);
                    (request, extensions, work)
                })
                .await
                .map_err(|_| Closing::Restart)?;
            let compiled = match work.map_err(|_| Closing::Restart)? {
                Some(work) => work.finish(&state.compiler, &peer).await,
                None => Default::default(),
            };
            (request, extensions, compiled)
        } else {
            (request, extensions, Default::default())
        };
        if !prepare
            && extensions.branch.is_none()
            && matches!(&request, Request::View(ClientMessage::Event(_), _))
        {
            return directory
                .enqueue(state, peer, admission, request, extensions)
                .await
                .map_err(|_| Closing::Restart);
        }
        let request = if extensions.branch.is_none()
            && (matches!(request, Request::Describe(_) | Request::Resolve(..))
                || matches!(&request,Request::View(ClientMessage::Subscribe(m),options) if options.once && m.view==1))
        {
            let shared = directory.clone();
            let reader = peer.clone();
            let Some(request) = state
                .lookup(move || {
                    shared
                        .read_metadata(&reader, &request)
                        .is_none()
                        .then_some(request)
                })
                .await
                .map_err(|_| Closing::Restart)?
            else {
                return Ok(());
            };
            request
        } else {
            request
        };
        let turn = directory.route(&peer, &request).await;
        let sessions = state.auth.sessions();
        let token = lease.token;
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
                    .dispatch(turn, admission, &peer, request, extensions, compiled)
                    .map_err(|error| {
                        // The session learns only that it ended. The cause
                        // goes to the operator's log.
                        eprintln!("Request failed: {error}");
                        Closing::Restart
                    })
            })
            .await
            .map_err(|_| Closing::Restart)??;
        Ok(())
    }
    async fn next_packet(&mut self) -> Result<Vec<u8>, Closing> {
        tokio::select! {
            biased;
            _=self.peer.closed.cancelled()=>Err(Closing::Restart),
            reply=self.output.recv()=>Ok(reply.ok_or(Closing::Restart)?.0),
        }
    }
}

fn pattern_review(bytes: &[u8]) -> Option<Request> {
    let (review, instance, action) = Review::decode_pattern(bytes)?;
    Some(Request::PatternReview(review, instance, action))
}

enum End {
    Session(Closing),
    Protocol,
}
impl From<Closing> for End {
    fn from(reason: Closing) -> Self {
        Self::Session(reason)
    }
}

fn request(bytes: &[u8], authority: &str) -> Result<Option<(Request, Options)>, End> {
    let mut extensions = Options::default();
    let request = match ClientMessage::decode_scoped(bytes) {
        Ok((m, options, branch)) => {
            extensions.branch = branch;
            Request::View(m, options)
        }
        Err(DecodeError::Unknown {
            kind: commonfabric_core_abi::collaborative::ROOM,
        }) => Request::Editor(
            commonfabric_core_abi::collaborative::Request::decode(bytes).ok_or(End::Protocol)?,
        ),
        Err(DecodeError::Unknown { kind: CREATE }) => {
            Request::Create(Create::decode(bytes).ok_or(End::Protocol)?)
        }
        Err(DecodeError::Unknown { kind: REVIEW }) => pattern_review(bytes)
            .or_else(|| Review::decode_creation(bytes).map(Request::CreationReview))
            .or_else(|| Review::decode(bytes).map(Request::Review))
            .ok_or(End::Protocol)?,
        Err(DecodeError::Unknown { kind: OUTCOME }) => {
            Request::Outcome(OutcomeQuery::decode(bytes).ok_or(End::Protocol)?)
        }
        Err(DecodeError::Unknown { kind: DESCRIBE }) => {
            extensions.branch = administration::branch(bytes).ok_or(End::Protocol)?;
            Request::Describe(Describe::decode(bytes).ok_or(End::Protocol)?)
        }
        Err(DecodeError::Unknown { kind: RESOLVE }) => {
            extensions.branch = administration::branch(bytes).ok_or(End::Protocol)?;
            let m = Resolve::decode(bytes).ok_or(End::Protocol)?;
            let expected = authority;
            let address = parse_strict(&m.address)
                .ok()
                .filter(|a| a.authority().to_string() == expected);
            Request::Resolve(m, address)
        }
        Err(DecodeError::Unknown {
            kind: RESOLVED | DESCRIBED | SETTLED | CREATED | NONCE,
        }) => return Err(End::Protocol),
        Err(DecodeError::Unknown { kind }) if kind > NONCE => return Ok(None),
        Err(_) => {
            let (message, o) = SourceMessage::decode_with(bytes).ok_or(End::Protocol)?;
            extensions = o;
            Request::Source(message)
        }
    };

    Ok(Some((request, extensions)))
}

struct Packet {
    number: u32,
    bytes: Vec<u8>,
    closing: bool,
}

// Publish the authenticated peer before the welcome makes its token
// usable by the HTTP bootstrap route.
fn register(
    state: &Arc<HttpState>,
    lease: &Lease,
    session: SpaceSession,
    mut verified: Verified,
) -> Option<Routing> {
    verified.interaction = Some((
        lease.interaction.session_slot,
        lease.interaction.session_anchor,
    ));
    let (peer, output) = Peer::channel(
        (
            lease.public_id,
            parse_strict(&format!("cf://{}", lease.authority))
                .ok()?
                .authority()
                .clone(),
        ),
        lease.engine,
        state.auth.deployment.config.limits.clone(),
        session,
        verified,
        state.auth.sessions(),
        lease.token,
    );
    if lease.presence.is_some() {
        peer.presence
            .set(state.auth.sessions().relay()?.clone())
            .ok()?;
    }
    {
        let mut peers = state.peers.lock().expect("sessions");
        peers.retain(|_, v| v.strong_count() > 0);
        peers.insert(lease.token, Arc::downgrade(&peer));
    }

    Some(Routing {
        state: state.clone(),
        peer,
        output,
    })
}

async fn run(
    state: Arc<HttpState>,
    number: u32,
    mut lease: Lease,
    kind: ClientKind,
    mut routing: Routing,
    mut incoming: mpsc::Receiver<Bytes>,
    outgoing: mpsc::Sender<Packet>,
) -> Option<()> {
    let mut seq = 0u64;
    let mut sequences = crate::lifecycle::interaction::Sequences::default();
    let mut ended = lease.ended.clone();
    let mut waiting = None;
    let relay = routing.peer.presence.get().cloned();
    let mut flush = tokio::time::interval(std::time::Duration::from_millis(
        lease
            .presence
            .map_or(1000, |p| p.presence_flush_interval_ms.into()),
    ));
    flush.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let exchange = async {
        loop {
            let bytes = tokio::select! {
                biased;
                _ = tokio::time::sleep(lease.remaining()) => return Err(End::Session(Closing::Expired)),
                _ = ended.changed() => return Err(ended.borrow().unwrap_or(Closing::Authority).into()),
                packet=routing.next_packet()=> {
                    let mut bytes = packet.map_err(|reason| lease.live().err().unwrap_or(reason))?;
                    if let Err(reason) = lease.live() {
                        if let Ok((frame, _)) = FrameMessage::decode_batch(&bytes) {
                            waiting = frame.outcomes.into_iter().find_map(|reply| {
                                matches!(reply.kind, Outcome::Refused { reason } if reason.class() == ReasonClass::Policy)
                                    .then_some(reply.client_event_id)
                            });
                        }
                        return Err(reason.into());
                    }
                    if let ClientKind::Engine(core)=&kind
                        && matches!(bytes.get(5),Some(4|5)) && !supports_delivery(core,&bytes) {
                        return Err(Closing::Features.into());
                    }
                    seq=seq.checked_add(1).ok_or(Closing::Restart)?;
                    bytes[10..18].copy_from_slice(&seq.to_le_bytes());
                    bytes
                }
                msg=incoming.recv()=> {
                    let Some(bytes) = msg else {return Ok(())};
                    if bytes[5] == commonfabric_core_protocol::presence::PRESENT {
                        lease.live()?;
                        if let Some(relay) = &relay {
                            relay.publish(lease.public_id, &bytes);
                        }
                        continue;
                    }
                    if matches!(bytes[5],39|40) {
                        use commonfabric_core_protocol::interaction::{Micro,Signed,Body,Failure,Reason};
                        lease.live()?;
                        let binding=&lease.interaction;
                        // A MAC authenticates a step, but only a checked coalescing
                        // handler can release a projection. Never echo caller rows.
                        if bytes[5]==39 {
                            let limits=binding.welcome.as_ref().ok_or(End::Protocol)?;
                            let frame=Micro::verified(&bytes,binding.session_slot,&limits.micro_mac_key).map_err(|_|End::Protocol)?;
                            let Some(open)=frame.opening else {continue};
                            let mut reply=event_reply(&open.burst_id,crate::queue::rejected(ReasonClass::Invalid)).encode().map_err(|_|End::Protocol)?;
                            seq=seq.checked_add(1).ok_or(Closing::Restart)?;
                            reply[10..18].copy_from_slice(&seq.to_le_bytes());
                            reply
                        } else {
                            let seal=Signed::decode(&bytes).map_err(|_|End::Protocol)?;
                            let Body::Seal{burst,..}=seal.body else {return Err(End::Protocol)};
                            seq=seq.checked_add(1).ok_or(Closing::Restart)?;
                            Failure{session:number,seq,request_id:seal.request_id,client_event_id:burst.burst_id.to_vec(),reason:Reason::ExpiredBurst(burst.burst_id)}
                                .encode().map_err(|_|End::Protocol)?
                        }
                    } else if bytes[5]==42 {
                        return Err(End::Protocol);
                    } else if bytes[5] == 17 {
                        lease.live()?;
                        let Some(Control::Renew{signature})=Control::decode(&bytes) else {return Err(End::Protocol)};
                        lease.renew(&signature,state.auth.deployment.config.lifetime_ms)?.encode().ok_or(Closing::Restart)?
                    } else {
                        let decoded = if bytes[5]==41 {
                            lease.live()?;
                            let verified=sequences.event(&lease,&state.directory,&bytes).ok_or(End::Protocol)?;
                            let event=verified.message;
                            if let Some(after)=verified.after
                                && !state.directory.predecessor_settled(routing.peer.session.principal,&event,after).map_err(|_|Closing::Restart)? {
                                seq=seq.checked_add(1).ok_or(Closing::Restart)?;
                                let mut bytes=event_reply(&event.client_event_id,Outcome::Busy{retry_after_ms:50}).encode().map_err(|_|End::Protocol)?;
                                bytes[10..18].copy_from_slice(&seq.to_le_bytes());
                                outgoing.send(Packet{number,bytes,closing:false}).await.map_err(|_|Closing::Restart)?;
                                continue;
                            }
                            Some((Request::View(ClientMessage::Event(event),ReadOptions::default()),Options{branch:verified.branch,..Default::default()}))
                        } else {
                            let decoded=request(&bytes,&lease.authority)?;
                            if let Some((Request::View(ClientMessage::Event(event),_),_))=&decoded
                                && event.evidence.as_deref().is_some_and(|b|commonfabric_core_protocol::interaction::Signed::decode(b).is_ok()) {
                                return Err(End::Protocol)
                            }
                            decoded
                        };
                        if let Some((request,extensions))=decoded {
                            if let Request::View(ClientMessage::Event(event), _) = &request {
                                waiting = Some(event.client_event_id.clone());
                            }
                            lease.live()?;
                            routing.dispatch(&state, &lease, request, extensions).await?;
                            waiting = None;
                        }
                        continue;
                    }
                }
                _ = flush.tick(), if relay.is_some() => {
                    lease.live()?;
                    if let Some(relay) = &relay {
                        relay.flush(lease.public_id, |bytes| {
                            outgoing.capacity() > 0 &&
                                outgoing.try_send(Packet { number, bytes, closing: false }).is_ok()
                        });
                    }
                    continue;
                }
            };
            outgoing
                .send(Packet {
                    number,
                    bytes,
                    closing: false,
                })
                .await
                .map_err(|_| Closing::Restart)?;
        }
    };
    let reason = match exchange.await {
        Ok(()) => return Some(()),
        Err(reason) => reason,
    };
    if matches!(reason, End::Session(Closing::Authority)) {
        // Refuse events still waiting for a writer without releasing any
        // queued view from the former authority.
        incoming.close();
        let mut ids = waiting.into_iter().collect::<Vec<_>>();
        while let Ok(bytes) = incoming.try_recv() {
            if let Ok((ClientMessage::Event(event), _, _)) = ClientMessage::decode_scoped(&bytes) {
                ids.push(event.client_event_id);
            }
        }
        while let Ok((bytes, _)) = routing.output.try_recv() {
            if let Ok((frame, _)) = FrameMessage::decode_batch(&bytes) {
                for reply in frame.outcomes {
                    if matches!(reply.kind,Outcome::Refused{reason} if reason.class()==ReasonClass::Policy)
                    {
                        ids.push(reply.client_event_id);
                    }
                }
            }
        }
        for id in ids {
            let mut bytes = event_reply(&id, crate::queue::rejected(ReasonClass::Policy))
                .encode()
                .ok()?;
            seq = seq.checked_add(1)?;
            bytes[10..18].copy_from_slice(&seq.to_le_bytes());
            outgoing
                .send(Packet {
                    number,
                    bytes,
                    closing: false,
                })
                .await
                .ok()?;
        }
    }
    let bytes = end_message(reason)?;
    drop(lease);
    outgoing
        .send(Packet {
            number,
            bytes,
            closing: true,
        })
        .await
        .ok()
}

fn end_message(reason: End) -> Option<Vec<u8>> {
    let mut bytes = closing(match reason {
        End::Session(c) => c,
        End::Protocol => Closing::Features,
    })
    .encode()?;
    if matches!(reason, End::Protocol) {
        // The ABI reserves wire reason 4 for protocol errors.
        *bytes.last_mut()? = 4;
    }
    Some(bytes)
}

fn closing(reason: Closing) -> Control {
    Control::Closing {
        reason,
        retry_after_ms: (reason == Closing::Restart).then_some(1000),
    }
}

async fn write(
    socket: &mut WebSocket,
    number: u32,
    limit: Option<u32>,
    bytes: Vec<u8>,
) -> Option<()> {
    let bytes = if bytes.get(5) == Some(&43) {
        let failure = commonfabric_core_protocol::interaction::Failure::decode(&bytes).ok()?;
        if failure.session != number {
            return None;
        }
        bytes
    } else {
        Route {
            session: number,
            max_sessions: limit,
            ..Default::default()
        }
        .attach(bytes)?
    };
    timeout(WRITE_DEADLINE, socket.send(Message::Binary(bytes.into())))
        .await
        .ok()?
        .ok()
}

async fn multiplex(
    state: &Arc<HttpState>,
    authority: &str,
    socket: &mut WebSocket,
    first: Opened,
) -> Option<()> {
    let auth = &state.auth;
    let limit = auth.deployment.config.max_sessions;
    let (outgoing, mut packets) = mpsc::channel::<Packet>(1);
    let mut workers = JoinSet::new();
    let mut sessions = BTreeMap::new();
    let mut next = 0u32;
    let mut pending: Option<crate::auth::PendingChallenge<'_>> = None;
    let mut opened = Some(first);
    let result = async {
        loop {
            if let Some((mut lease,(session,verified,kind),welcome)) = opened.take() {
                let number = next;
                next = next.checked_add(1)?;
                lease.interaction.session_slot = number.try_into().ok()?;
                let routing = register(state,&lease,session,verified)?;
                let bytes = lease.interaction.attach(&welcome.encode_with_presence(lease.presence)?).ok()?;
                write(socket, number, Some(limit), bytes).await?;
                let (tx, rx) = mpsc::channel(32);
                let worker = workers.spawn(run(state.clone(), number, lease, kind, routing, rx, outgoing.clone()));
                sessions.insert(number, (tx, worker));
            }
            let deadline = pending.as_ref().map(|p| p.expires);
            let bytes = tokio::select! {
                _=state.stopping.cancelled()=>{
                    for &id in sessions.keys(){write(socket,id,None,closing(Closing::Restart).encode()?).await?;}
                    return Some(());
                }
                _=async {if let Some(at)=deadline { tokio::time::sleep_until(at.into()).await }}, if deadline.is_some()=> {
                    pending=None;
                    if sessions.is_empty(){return Some(())}
                    continue;
                }
                result=workers.join_next(),if !workers.is_empty()=>{if let Err(e)=result? && !e.is_cancelled(){return None} continue;}
                packet=packets.recv()=>{
                    let packet=packet?;
                    if !sessions.contains_key(&packet.number){continue;}
                    write(socket,packet.number,None,packet.bytes).await?;
                    if packet.closing {
                        sessions.remove(&packet.number);
                        if sessions.is_empty() && pending.is_none(){return Some(())}
                    }
                    continue;
                }
                msg=socket.recv()=>match msg? .ok()?{
                    Message::Ping(_)|Message::Pong(_)=>continue,
                    Message::Binary(bytes)=>bytes,
                    _=>return None,
                }
            };
            let Some(kind) = session::kind(&bytes) else {
                return write(socket, 0, None, end_message(End::Protocol)?).await;
            };
            if kind > session::FURTHER
                && !matches!(kind,39..=42)
                && kind != commonfabric_core_abi::collaborative::ROOM
                && kind != commonfabric_core_protocol::presence::PRESENT
            {
                continue;
            }
            let invalid = || refuse(Refused::Authentication, vec![]);
            let response = match kind {
                session::FURTHER => {
                    if Further::decode(&bytes).is_none() || pending.is_some() {
                        invalid()
                    } else if sessions.len() >= limit as usize || next > u16::MAX.into() {
                        refuse(Refused::Unavailable, vec![])
                    } else if let Some(challenge) = auth.challenge() {
                        let response = auth.deployment.challenge(challenge.nonce);
                        pending = Some(challenge);
                        response
                    } else {
                        refuse(Refused::Unavailable, vec![])
                    }
                }
                14 => {
                    match pending
                        .take()
                        .ok_or_else(|| Box::new(invalid()))
                        .and_then(|c| authenticate(auth, authority, &c, &bytes))
                    {
                        Ok(session) => {
                            opened = Some(session);
                            continue;
                        }
                        Err(response) => *response,
                    }
                }
                _ => {
                    // Interaction envelopes carry a key slot in the fixed prefix.
                    // Appending another session route would change the micro MAC.
                    let route = match kind {
                        39..=42 => {
                            let offset=if kind==39 {10} else {14};
                            bytes.get(offset..offset+2).map(|v| u32::from(u16::from_le_bytes([v[0],v[1]])))
                        }
                        _ => Route::decode(&bytes).map(|route|route.session)
                    };
                    let Some(number) = route
                    else {
                        return write(socket, 0, None, end_message(End::Protocol)?).await;
                    };
                    if let Some((tx, worker)) = sessions.get(&number) {
                        if kind == commonfabric_core_protocol::presence::PRESENT && tx.capacity() <= 1 {
                            continue;
                        }
                        // Waiting on a full mailbox here would also block the
                        // writer that drains it and every sibling on the socket.
                        if let Err(mpsc::error::TrySendError::Full(_)) = tx.try_send(bytes) {
                            worker.abort();
                            sessions.remove(&number);
                            write(socket, number, None, closing(Closing::Restart).encode()?).await?;
                            if sessions.is_empty() && pending.is_none() {
                                return Some(());
                            }
                        }
                    } else {
                        write(socket, number, None, invalid().encode()?).await?;
                    }
                    continue;
                }
            };
            write(socket, 0, None, response.encode()?).await?;
            if sessions.is_empty() && pending.is_none() {
                return Some(());
            }
        }
    }.await;
    // A sender can disconnect immediately after submitting an event and
    // recover the outcome later. Finish dispatching every accepted mailbox
    // entry, draining replies so no worker waits on a disconnected writer.
    drop(sessions);
    drop(outgoing);
    while packets.recv().await.is_some() {}
    while workers.join_next().await.is_some() {}
    result
}
