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
use commonfabric_core_abi::session::{Closing, Control, Refused};
use commonfabric_core_abi::space::{
    CREATE, CREATED, Create, CreateResult, Created, NONCE, REVIEW, Review,
};
use commonfabric_core_address::{Address, parse_strict};
use commonfabric_core_exec::space_instance::Session as SpaceSession;
pub(super) async fn alive() -> Response {
    Json(serde_json::json!({"status":"ready"})).into_response()
}

pub(super) fn authority(state: &HttpState, headers: &HeaderMap) -> Option<String> {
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
            let mut socket = WebSocket {
                inner: socket,
                kind: None,
            };
            let _tracked = tracked;
            let result = tokio::select! {
                _ = state.stopping.cancelled() => return,
                result = handshake(&state.auth, &authority, &mut socket) => result,
            };
            let terminal = match result {
                Ok((mut lease, session, welcome)) => {
                    let reason =
                        serve_session(&state, &mut socket, &mut lease, session, welcome).await;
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

pub(super) async fn send(socket: &mut WebSocket, m: Control) -> Option<()> {
    socket.send(Message::Binary(m.encode()?.into())).await.ok()
}

pub(super) async fn handshake(
    auth: &Auth,
    authority: &str,
    socket: &mut WebSocket,
) -> Result<(Lease, (SpaceSession, Verified), Control), Box<Control>> {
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
    let (lease, welcome) = deployment.open(&nonce, authority, open)?;
    let verified = lease.verified().ok_or_else(invalid)?;
    let acts_for = verified.acts_for();
    let session = SpaceSession {
        principal: verified.access_principal(),
        session_signing_key,
        acts_for,
    };
    Ok((lease, (session, verified), welcome))
}

pub(crate) enum Request {
    Create(Create),
    Review(Review),
    PatternReview(Review, [u8; 32]),
    Outcome(OutcomeQuery),
    Resolve(Resolve, Option<Address>),
    Describe(Describe),
    View(ClientMessage, ReadOptions),
    Source(SourceMessage),
}

impl Request {
    pub(crate) fn space(&self, subs: &BTreeMap<u32, Vec<u8>>) -> Option<Vec<u8>> {
        Some(match self {
            Self::Review(m) | Self::PatternReview(m, _) => m.space_id.to_vec(),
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
            | Self::PatternReview(Review { request_id, .. }, _)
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
    peer: Arc<Peer>,
    output: DeliveryQueue,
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
        let Some(admission) = directory.admit(&peer, &mut request) else {
            return Ok(());
        };
        let turn = directory.route(&peer, &request).await;
        let sessions = state.auth.sessions();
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
                    .dispatch(turn, admission, &peer, request, extensions, &compiler)
                    .map_err(|_| Closing::Restart)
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

// A pattern review has a fourth field naming the instance. Require the
// canonical tagged layout so it cannot be confused with a space review.
fn pattern_review(bytes: &[u8]) -> Option<Request> {
    if bytes.len() != 106
        || &bytes[..5] != b"CRAB\x01"
        || bytes[5] != REVIEW
        || bytes[6..10] != 96u32.to_le_bytes()
        || bytes[10..14] != 4u32.to_le_bytes()
        || bytes[14..19] != [1, 4, 0, 0, 0]
        || bytes[23..28] != [2, 32, 0, 0, 0]
        || bytes[60..65] != [3, 4, 0, 0, 0]
        || bytes[69..74] != [4, 32, 0, 0, 0]
    {
        return None;
    }
    let request_id = u32::from_le_bytes(bytes[19..23].try_into().ok()?);
    let verb_id = u32::from_le_bytes(bytes[65..69].try_into().ok()?);
    let space_id = bytes[28..60].try_into().ok()?;
    let instance = bytes[74..].try_into().ok()?;
    (request_id != 0).then_some(Request::PatternReview(
        Review {
            request_id,
            verb_id,
            space_id,
        },
        instance,
    ))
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
async fn exchange(
    state: &Arc<HttpState>,
    socket: &mut WebSocket,
    lease: &mut Lease,
    routing: &mut Routing,
    seq: &mut u64,
) -> Result<bool, End> {
    let incoming = tokio::select! {
        packet=routing.next_packet()=>Ok(packet?),
        msg=socket.recv()=>Err(msg),
    };
    let mut bytes = match incoming {
        Ok(bytes) => {
            lease.live()?;
            bytes
        }
        Err(Some(Ok(Message::Ping(_) | Message::Pong(_)))) => return Ok(true),
        Err(Some(Ok(Message::Binary(bytes)))) => {
            lease.live()?;
            match bytes.get(5) {
                Some(17) => {
                    let Some(Control::Renew { signature }) = Control::decode(&bytes) else {
                        return Err(End::Protocol);
                    };
                    let config = &state.auth.deployment.config;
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
                    Request::Create(Create::decode(&bytes).ok_or(End::Protocol)?)
                }
                Err(DecodeError::Unknown { kind: REVIEW }) => pattern_review(&bytes)
                    .or_else(|| Review::decode(&bytes).map(Request::Review))
                    .ok_or(End::Protocol)?,
                Err(DecodeError::Unknown { kind: OUTCOME }) => {
                    Request::Outcome(OutcomeQuery::decode(&bytes).ok_or(End::Protocol)?)
                }
                Err(DecodeError::Unknown { kind: DESCRIBE }) => {
                    extensions.branch = administration::branch(&bytes).ok_or(End::Protocol)?;
                    Request::Describe(Describe::decode(&bytes).ok_or(End::Protocol)?)
                }
                Err(DecodeError::Unknown { kind: RESOLVE }) => {
                    extensions.branch = administration::branch(&bytes).ok_or(End::Protocol)?;
                    let m = Resolve::decode(&bytes).ok_or(End::Protocol)?;
                    let expected = &lease.authority;
                    let address = parse_strict(&m.address)
                        .ok()
                        .filter(|a| a.authority().to_string() == *expected);
                    Request::Resolve(m, address)
                }
                Err(DecodeError::Unknown {
                    kind: RESOLVED | DESCRIBED | SETTLED | CREATED | NONCE,
                }) => return Err(End::Protocol),
                Err(DecodeError::Unknown { kind }) if kind > NONCE => return Ok(true),
                Err(_) => {
                    let (message, o) = SourceMessage::decode_with(&bytes).ok_or(End::Protocol)?;
                    extensions = o;
                    Request::Source(message)
                }
            };
            drop(bytes);
            routing.dispatch(state, lease, request, extensions).await?;
            return Ok(true);
        }
        Err(Some(Ok(Message::Text(_)))) => return Err(End::Protocol),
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
    welcome: Control,
) -> Option<Closing> {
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
        session.0,
        session.1,
        state.auth.sessions(),
        lease.token,
    );
    {
        let mut peers = state.peers.lock().expect("sessions");
        peers.retain(|_, v| v.strong_count() > 0);
        peers.insert(lease.token, Arc::downgrade(&peer));
    }
    timeout(WRITE_DEADLINE, send(socket, welcome))
        .await
        .ok()??;
    let mut routing = Routing { peer, output };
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
            Err(End::Session(reason)) => return Some(reason),
            Err(End::Protocol) => {
                // CONN-17 assigns the next closing reason after features.
                // The shared session enum currently ends at features.
                let mut bytes = Control::Closing {
                    reason: Closing::Features,
                    retry_after_ms: None,
                }
                .encode()?;
                *bytes.last_mut()? = 4;
                let _ = timeout(WRITE_DEADLINE, socket.send(Message::Binary(bytes.into()))).await;
                return None;
            }
        }
    }
}
