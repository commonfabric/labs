//! One deployment socket multiplexes space workers in a single delivery order.

#[path = "first_view.rs"]
mod first_view;
#[path = "held_plans.rs"]
mod held_plans;

use super::*;
use crate::directory::{
    Admission, Compilations, DeliveryQueue, Left, Peer, SessionEnded, Turn,
    outside::{Handoff, Outside},
};
use crate::interconnect::{
    ConnectedRouter, GateRefusal, HostMsg, InterconnectGate, REFUSED, StreamOpenHeader,
    WritePermit, read_frame, write_frame,
};
use crate::lifecycle::chain::{Keys, Verified};
use crate::protocol::{Outcome, ReadOptions};
use crate::{
    lifecycle::{D52_COMPACT, Lease, SIGNED_ACTS, refuse},
    protocol::{EventOutcome, FrameMessage, ReasonClass, Refusal, RefusalMessage, ServerMessage},
    resolve::RoutedSession,
};
use commonfabric_core_abi::administration::{self, Options};
use commonfabric_core_abi::describe::{DESCRIBE, DESCRIBED, Describe, Described};
use commonfabric_core_abi::outcome_query::{OUTCOME, OutcomeQuery, SETTLED};
use commonfabric_core_abi::resolve::{RESOLVE, RESOLVED, Resolve, Resolved, ResolvedMessage};
use commonfabric_core_abi::session::{self, Closing, Control, Further, Refused, Routing as Route};
use commonfabric_core_abi::space::{
    CREATE, CREATED, Create, CreateResult, Created, NONCE, REVIEW, Review,
};
use commonfabric_core_address::{Address, parse_strict};
use commonfabric_core_exec::space_instance::Session as SpaceSession;
use commonfabric_core_identity::MlDsa65Did;
use futures_util::{
    SinkExt,
    future::{BoxFuture, MaybeDone, maybe_done},
};
use tokio::sync::{mpsc, watch};

pub(crate) use held_plans::HeldPlans;

/// Reports that the server runs, how many spaces it cannot open now, and each
/// system pattern whose installed version stays in use because this server's
/// update of it was refused.
pub(super) async fn alive(State(state): State<Arc<HttpState>>) -> Response {
    let shared = &state.directory.shared;
    let (waiting, damaged) = shared.fenced_counts();
    let mut body = serde_json::json!({
        "status": "ready",
        "spaces": {"waiting": waiting, "damaged": damaged},
    });
    if let Some(refused) = shared.policy.supplied.refused() {
        body["refused_updates"] = serde_json::json!(refused);
    }
    Json(body).into_response()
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
    let expected = state.authority();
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
        if hosts && state.auth.admits_host_origin(origin) {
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

const DEFLATE_PROTOCOL: &str = "cf-row-v1.deflate";

pub(super) fn upgrade(state: Arc<HttpState>, headers: HeaderMap, upgrade: RawUpgrade) -> Response {
    let Some(authority) = authority(&state, &headers) else {
        return StatusCode::FORBIDDEN.into_response();
    };
    let tracked = state.connections.token();
    upgrade
        .protocols([DEFLATE_PROTOCOL, PROTOCOL])
        .max_message_size(MAX_FRAME_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .on_upgrade(move |socket| async move {
            let _tracked = tracked;
            let state = state;
            let mut socket = socket;
            let mut keys = Keys::default();
            let first = tokio::select! {
                _ = state.stopping.cancelled() => return,
                result = handshake(&state.auth, &authority, &mut socket, &mut keys) => result,
            };
            match first {
                Ok(first) => {
                    multiplex(&state, &authority, &mut socket, first, keys).await;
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

type Opened = (
    Lease,
    (SpaceSession, Verified, ClientKind),
    Control,
    Option<Bytes>,
);

pub(super) async fn send(socket: &mut WebSocket, m: Control) -> Option<()> {
    socket.send(Message::Binary(m.encode()?.into())).await.ok()
}

pub(super) async fn handshake(
    auth: &Auth,
    authority: &str,
    socket: &mut WebSocket,
    keys: &mut Keys,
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
        .ok_or_else(unavailable)?;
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
            Ok(_) => return Err(invalid()),
            Err(_) => return Err(unavailable()),
        }
    };
    authenticate(auth, authority, &challenge, &bytes, keys)
}

fn authenticate(
    auth: &Auth,
    authority: &str,
    challenge: &crate::auth::PendingChallenge<'_>,
    bytes: &[u8],
    keys: &mut Keys,
) -> Result<Opened, Box<Control>> {
    let invalid = || Box::new(refuse(Refused::Authentication, vec![]));
    let route = Route::decode(bytes)
        .filter(|r| r.session == 0)
        .ok_or_else(invalid)?;
    let Some(Control::Open(open)) = Control::decode(bytes) else {
        return Err(invalid());
    };
    let kind = open.kind.clone();
    // A late answer says nothing about its credentials (CONN-10).
    if std::time::Instant::now() >= challenge.expires {
        return Err(Box::new(refuse(Refused::Unavailable, vec![])));
    }
    // The connection keeps what this `open` presented only once every check
    // below has passed: the keys it carried, and that it has had a
    // `welcome`. A refused `open` leaves `keys` as it was (CONN-8).
    let mut presented = keys.clone();
    let (_, fields) =
        commonfabric_core_protocol::wire::Reader::message(bytes).map_err(|_| invalid())?;
    let fields = fields.optional_fields::<17>().map_err(|_| invalid())?;
    let mut first_view = match fields[14] {
        Some(address)
            if matches!(kind, ClientKind::Engine(_))
                && open
                    .understands
                    .iter()
                    .any(|name| name == session::FIRST_VIEW) =>
        {
            Some(Bytes::from(
                Resolve::first_view(address).ok_or_else(invalid)?,
            ))
        }
        Some(_) => return Err(invalid()),
        None => None,
    };
    let held_plans = match fields[16] {
        Some(hashes)
            if matches!(kind, ClientKind::Engine(_))
                && open
                    .understands
                    .iter()
                    .any(|name| name == session::HELD_PLANS) =>
        {
            HeldPlans::decode(hashes).ok_or_else(invalid)?
        }
        Some(_) => return Err(invalid()),
        None => HeldPlans::default(),
    };
    let home = fields[11]
        .map(|bytes| Create::decode(bytes).ok_or_else(invalid))
        .transpose()?;
    let (mut lease, mut welcome) = auth.deployment.open_with_home(
        &challenge.nonce,
        authority,
        open,
        route.reads_for,
        home.as_ref().map(|create| &create.genesis),
        &mut presented,
    )?;
    if fields[13].is_some() {
        let binding = commonfabric_core_protocol::interaction::Session::decode(bytes)
            .map_err(|_| invalid())?;
        if binding.session_anchor != lease.interaction.session_anchor {
            return Err(invalid());
        }
        if !lease.signed {
            return Err(Box::new(refuse(
                Refused::UpdateRequired,
                vec![D52_COMPACT.into()],
            )));
        }
    }
    if let Control::Welcome { offers, .. } = &mut welcome {
        // The deployment may have withdrawn the offer since the challenge.
        // Only the session socket can acknowledge and serve the request.
        if !offers.iter().any(|name| name == session::FIRST_VIEW) {
            first_view = None;
        }
        offers.retain(|name| name != session::FIRST_VIEW);
        if offers.iter().any(|name| name == session::HELD_PLANS) {
            lease.held_plans = held_plans;
        }
        for (enabled, name) in [
            (lease.signed, "d52"),
            // Every signed session needs the membership format, even with
            // a custom deployment offer list.
            (lease.signed, SIGNED_ACTS),
            (lease.live_edits, "live-edits"),
            (lease.restore_gap, "restore-gap"),
            (lease.mount_reuse, "mount-reuse"),
            (lease.mount_moves, "mount-moves"),
            (lease.compact_views, session::COMPACT_VIEWS),
            (lease.failed_parts, "failed-parts"),
            (lease.called_values, "called-values"),
            (lease.first_drawing, session::FIRST_DRAWING),
            (lease.list_reason, "list-reason"),
            (lease.tab_list_changes, session::TAB_LIST_CHANGES),
            (lease.release_session, session::RELEASE_SESSION),
            (lease.parts, session::PARTS),
        ] {
            if enabled && !offers.iter().any(|s| s == name) {
                offers.push(name.into());
            }
        }
    }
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
    *keys = presented;
    Ok((lease, (session, verified, kind), welcome, first_view))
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
            Self::Editor(m) => {
                use commonfabric_core_abi::collaborative::End;
                return m.refusal(End::Withheld).encode();
            }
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

fn description_suffix_bytes(signed: bool) -> usize {
    if signed {
        // Field 16 carries the space key with a tag and a length.
        1 + size_of::<u32>() + size_of::<commonfabric_core_identity::PublicKey>()
    } else {
        0
    }
}

fn append_field(bytes: &mut Vec<u8>, tag: u8, field: &[u8]) {
    let count = u32::from_le_bytes(bytes[18..22].try_into().unwrap());
    bytes[18..22].copy_from_slice(&(count + 1).to_le_bytes());
    bytes.push(tag);
    bytes.extend((field.len() as u32).to_le_bytes());
    bytes.extend(field);
    let size = (bytes.len() - 10) as u32;
    bytes[6..10].copy_from_slice(&size.to_le_bytes());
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

/// The event of a reply that a session still gets when its authority has ended,
/// and why it was refused. The log has `policy` for an event that the end of a
/// session refused. No other reply leaves then.
fn refused_at_end(reply: EventOutcome) -> Option<(Vec<u8>, ReasonClass)> {
    let Outcome::Refused { reason } = reply.kind else {
        return None;
    };
    let class = reason.class();
    matches!(class, ReasonClass::ENDED | ReasonClass::Policy)
        .then_some((reply.client_event_id, class))
}

/// A session's place in the directory, which it leaves when dropped.
pub(crate) struct Routing {
    state: Arc<HttpState>,
    pub(crate) peer: Arc<Peer>,
    output: DeliveryQueue,
    /// What an interconnect stream's session may act on, and the gate's
    /// changes since it opened.
    scope: Option<(Arc<Scope>, watch::Receiver<()>)>,
}
impl Drop for Routing {
    fn drop(&mut self) {
        self.peer.depart(&self.state.directory.shared, &self.state);
    }
}

struct SignedLookup {
    verified: crate::lifecycle::interaction::VerifiedEvent,
    recorded: bool,
    ready: bool,
    /// The delay in milliseconds before a fenced space can answer. Until
    /// then nothing shows whether the event committed.
    fenced: Option<u32>,
}

async fn signed_lookup(
    state: &HttpState,
    peer: &Arc<Peer>,
    verified: crate::lifecycle::interaction::VerifiedEvent,
) -> Result<SignedLookup, End> {
    use crate::lifecycle::interaction::Invocation;
    let directory = &state.directory;
    let options = &verified.options;
    let pool = &state.lookups;
    let actor = peer.session.principal;
    let space = match &verified.message {
        Invocation::Save(SourceMessage::SavePattern { space, .. }) => space,
        Invocation::Save(_) => return Err(End::Protocol),
        Invocation::Event(event, _) => &event.space,
    };
    let space = space.as_slice().try_into().map_err(|_| End::Protocol)?;
    let fenced = || {
        let wait = directory.shared.fenced_for_ms(space)?;
        peer.verified.covers(&space).then_some(wait)
    };
    if let Some(wait) = fenced() {
        return Ok(SignedLookup {
            verified,
            recorded: false,
            ready: false,
            fenced: Some(wait),
        });
    }
    let recorded = match &verified.message {
        Invocation::Save(_) => {
            directory
                .save_recorded(
                    pool,
                    peer,
                    options.branch,
                    space,
                    options.client_event_id.as_deref().ok_or(End::Protocol)?,
                )
                .await
        }
        Invocation::Event(event, _) => match options.branch {
            Some(branch) => directory.branch_recorded(pool, peer, branch, event).await,
            None => {
                directory
                    .predecessor_settled(pool, actor, event, &event.client_event_id)
                    .await
            }
        },
    }
    .map_err(|_| Closing::Restart)?;
    let ready = if !recorded && let Invocation::Event(event, Some(after)) = &verified.message {
        directory
            .predecessor_settled(pool, actor, event, after)
            .await
            .map_err(|_| Closing::Restart)?
    } else {
        true
    };
    Ok(SignedLookup {
        verified,
        recorded,
        ready,
        // The space can also be fenced during these lookups.
        fenced: fenced().filter(|_| !recorded),
    })
}

impl Routing {
    /// The gate's admission of `request`. Serving even a read can open the
    /// space's database and recover it, so every request needs one.
    fn admit(
        state: &HttpState,
        peer: &Peer,
        scope: Option<&Scope>,
        request: &Request,
    ) -> Result<Option<WritePermit>, GateRefusal> {
        if let Some(scope) = scope {
            return scope
                .gate
                .admit_write(scope.space.as_str(), scope.epoch)
                .map(Some);
        }
        match peer.target(request) {
            Some(space) => state.directory.shared.admit_local(space),
            None => Ok(None),
        }
    }

    /// Answers a request the gate refused: a routed stream ends with the
    /// refusal, while a session on the socket can reach other spaces.
    fn refuse(
        state: &HttpState,
        peer: &Peer,
        scope: Option<&Scope>,
        request: &Request,
        refusal: GateRefusal,
    ) -> Result<(), End> {
        if scope.is_some() {
            return Err(refusal.into());
        }
        // A page can move to another server while a one-time read is
        // outside its turn. The socket cannot open it there on either try.
        if matches!(refusal, GateRefusal::GateClosed { current: None })
            && matches!(request, Request::View(ClientMessage::Subscribe(_), options) if options.page.is_some())
            && peer
                .target(request)
                .is_some_and(|space| state.directory.shared.elsewhere(space))
        {
            peer.refuse_with(request, Refusal::NotSupported);
        } else {
            peer.defer(request);
        }
        Ok(())
    }

    /// Sends a reply to a signed request that did not reach its space.
    async fn answer(
        number: u32,
        seq: &mut u64,
        outgoing: &mpsc::Sender<Packet>,
        mut bytes: Vec<u8>,
    ) -> Result<(), End> {
        *seq = seq.checked_add(1).ok_or(Closing::Restart)?;
        bytes[10..18].copy_from_slice(&seq.to_le_bytes());
        outgoing
            .send(Packet {
                number,
                bytes,
                end: None,
            })
            .await
            .map_err(|_| Closing::Restart.into())
    }

    /// Check retry identity before spending a sequence number. An unsettled
    /// predecessor or an expired render leaves the sequence available.
    async fn signed_request(
        &self,
        lookup: SignedLookup,
        live: (&Edits, &Lease),
        sequences: &mut crate::lifecycle::interaction::Sequences,
        number: u32,
        seq: &mut u64,
        outgoing: &mpsc::Sender<Packet>,
    ) -> Result<Option<(Request, Options)>, End> {
        use crate::lifecycle::interaction::{Evidence, Invocation, InvocationProof};
        let SignedLookup {
            verified,
            recorded,
            ready,
            fenced,
        } = lookup;
        if let Some(retry_after_ms) = fenced {
            let reply = match verified.message {
                Invocation::Event(event, _) => {
                    event_reply(&event.client_event_id, Outcome::Busy { retry_after_ms })
                        .encode()
                        .ok()
                }
                Invocation::Save(_) => SourceMessage::SavePatternResult {
                    seq: 1,
                    request_id: verified.request_id,
                    result: SaveResult::Busy { retry_after_ms },
                    outcome: None,
                }
                .encode(),
            };
            let bytes = reply.ok_or(End::Protocol)?;
            Self::answer(number, seq, outgoing, bytes).await?;
            return Ok(None);
        }
        let options = verified.options;
        Ok(match verified.message {
            Invocation::Save(save) => {
                let request_id = verified.request_id;
                if !recorded && !sequences.reserve(verified.ticket, None, request_id) {
                    return Err(End::Protocol);
                }
                *self
                    .peer
                    .verified
                    .invocation
                    .lock()
                    .map_err(|_| Closing::Restart)? = Some(Evidence::Save(
                    options.client_event_id.clone().ok_or(End::Protocol)?,
                    verified.signature,
                ));
                Some((Request::Source(save), options))
            }
            Invocation::Event(event, _) => {
                let (paired, error) = match verified.burst.as_ref().filter(|_| !recorded) {
                    Some(b) => match live
                        .0
                        .paired(live.1, self, b, &event, &verified.digest, options.branch)
                        .await
                    {
                        Ok(edit) => (Some(Box::new(edit)), None),
                        Err(error) => (None, Some(error)),
                    },
                    None => (None, None),
                };
                let auth = &self.peer.verified;
                let now = crate::lifecycle::now();
                let render = verified.review.as_ref().and_then(|r| {
                    auth.renders
                        .lock()
                        .ok()?
                        .resolve(&event, r, now, auth.validity)
                });
                // A review is judged by the delivery it names. An act on a space
                // names none, so the time that the device signed bounds it.
                // Admission refuses a time too far ahead (CALL-6).
                let stale = !recorded
                    && if verified.review.is_some() {
                        render.is_none()
                    } else {
                        event.evidence.is_some()
                            && now.saturating_sub(event.created_at_ms as u64)
                                > commonfabric_core_protocol::interaction::ACT_LIFETIME_MS
                    };
                if stale || error == Some(BurstError::Expired) {
                    use commonfabric_core_protocol::interaction::{Failure, Reason};
                    *seq = seq.checked_add(1).ok_or(Closing::Restart)?;
                    let bytes = Failure {
                        session: number,
                        seq: *seq,
                        request_id: verified.request_id,
                        client_event_id: event.client_event_id,
                        reason: if error == Some(BurstError::Expired) {
                            let Some(SealedBurst::Live(b)) = &verified.burst else {
                                return Err(End::Protocol);
                            };
                            Reason::ExpiredBurst(b.burst_id)
                        } else {
                            Reason::StaleRender
                        },
                    }
                    .encode()
                    .map_err(|_| End::Protocol)?;
                    outgoing
                        .send(Packet {
                            number,
                            bytes,
                            end: None,
                        })
                        .await
                        .map_err(|_| Closing::Restart)?;
                    return Ok(None);
                }
                if !ready || error.is_some() {
                    let kind = if !ready || error == Some(BurstError::Busy) {
                        Outcome::Busy { retry_after_ms: 50 }
                    } else {
                        crate::queue::rejected(ReasonClass::Invalid)
                    };
                    let bytes = event_reply(&event.client_event_id, kind)
                        .encode()
                        .map_err(|_| End::Protocol)?;
                    Self::answer(number, seq, outgoing, bytes).await?;
                    return Ok(None);
                }
                if !recorded && !sequences.reserve(verified.ticket, Some(&event.client_event_id), 0)
                {
                    return Err(End::Protocol);
                }
                *auth.invocation.lock().map_err(|_| Closing::Restart)? = Some(Evidence::Event(
                    Box::new(event.clone()),
                    InvocationProof {
                        ui_dispatch: false,
                        export: verified.export,
                        signature: verified.signature,
                        seal: false,
                        paired,
                        render_deadline: render.map(|r| r.until),
                    },
                ));
                Some((
                    Request::View(ClientMessage::Event(event), ReadOptions::default()),
                    options,
                ))
            }
        })
    }

    async fn dispatch(
        peer: &Arc<Peer>,
        scope: Option<&Scope>,
        state: &Arc<HttpState>,
        token: [u8; 32],
        request: Request,
        extensions: Options,
        left: Option<Left>,
    ) -> Result<(), End> {
        let directory = state.directory.shared.clone();
        let peer = peer.clone();
        let mut request = request;
        let mut permit = match Self::admit(state, &peer, scope, &request) {
            Ok(permit) => permit,
            Err(refusal) => return Self::refuse(state, &peer, scope, &request, refusal),
        };
        let place = queued(&request, &extensions).then(crate::directory::next_place);
        let Some(mut admission) = directory.admit(&peer, &mut request, true, place) else {
            return Ok(());
        };
        admission.left = left;
        let next = Handoff::default();
        if extensions.branch.is_none()
            && matches!(&request, Request::View(ClientMessage::Subscribe(_), options) if options.once)
        {
            admission.outside = Some(Outside::new(next.clone()));
        }
        let prepare = matches!(
            &request,
            Request::Source(commonfabric_core_abi::source::SourceMessage::SavePattern { .. })
        ) || matches!(&request, Request::View(crate::protocol::ClientMessage::Event(m), _)
                if m.handler == commonfabric_core_exec::space_instance::SpaceVerbId::Merge as u32);
        let (request, extensions, compiled) =
            if prepare && let Some(turn) = directory.route(&peer, &request, permit.take()).await {
                let host = directory.clone();
                let sender = peer.clone();
                let (request, extensions, work) = state
                    .lookup(move || {
                        let work = host.prepare_source(turn, &sender, &request, &extensions);
                        (request, extensions, work)
                    })
                    .await
                    .map_err(|_| Closing::Restart)?;
                let compiled = match work.map_err(|_| Closing::Restart)? {
                    Some(work) => work.finish(&state.compiler, &peer).await,
                    None => Default::default(),
                };
                // The snapshot's permit settled with its turn, so that a slow
                // compilation does not hold up a seal.
                permit = match Self::admit(state, &peer, scope, &request) {
                    Ok(permit) => permit,
                    Err(refusal) => return Self::refuse(state, &peer, scope, &request, refusal),
                };
                (request, extensions, compiled)
            } else {
                (request, extensions, Default::default())
            };
        if queued(&request, &extensions) {
            return match directory
                .enqueue(
                    &state.lookups,
                    peer,
                    (admission, permit),
                    request,
                    extensions,
                )
                .await
            {
                Ok(()) => Ok(()),
                Err(error) if error.is::<SessionEnded>() => Err(End::NotRun),
                Err(error) => match error.downcast_ref::<GateRefusal>() {
                    Some(&refusal) => Err(refusal.into()),
                    None => Err(Closing::Restart.into()),
                },
            };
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
        let turn = if let Request::Outcome(query) = &request {
            Some(
                state
                    .directory
                    .outcome_turn(&state.lookups, &peer, query, &mut admission, permit)
                    .await
                    .map_err(|_| Closing::Restart)?,
            )
        } else {
            directory.route(&peer, &request, permit).await
        };
        let work = (request, extensions, compiled);
        Self::run(state, &peer, token, turn, admission, work).await?;
        // A slow view that is read once goes on without the turn of its space.
        while let Some(mut step) = next.take() {
            let resumed = match step.wait(&directory).await {
                Some(resumed) => resumed,
                None => {
                    let (host, reader) = (directory.clone(), peer.clone());
                    let evaluated = state.lookup(move || step.evaluate(&host, &reader)).await;
                    match evaluated.map_err(|_| Closing::Restart)? {
                        Some(resumed) => resumed,
                        None => return Ok(()),
                    }
                }
            };
            let (request, admission) = resumed.admission(next.clone());
            let permit = match Self::admit(state, &peer, scope, &request) {
                Ok(permit) => permit,
                Err(refusal) => return Self::refuse(state, &peer, scope, &request, refusal),
            };
            let turn = directory.route(&peer, &request, permit).await;
            let work = (request, Options::default(), Default::default());
            Self::run(state, &peer, token, turn, admission, work).await?;
        }
        Ok(())
    }

    /// Runs a request in the turn of its space, on a thread that can wait.
    async fn run(
        state: &Arc<HttpState>,
        peer: &Arc<Peer>,
        token: [u8; 32],
        turn: Option<Turn>,
        admission: Admission,
        (request, extensions, compiled): (Request, Options, Compilations),
    ) -> Result<(), End> {
        let directory = state.directory.shared.clone();
        let peer = peer.clone();
        let sessions = state.auth.sessions();
        state
            .lookup(move || {
                if sessions.principal(&token)
                    != Some(commonfabric_core_store::events::PrincipalId(
                        peer.verified.principal().digest(),
                    ))
                {
                    return Err(End::Session(Closing::Authority));
                }
                directory
                    .dispatch(turn, admission, &peer, request, extensions, compiled)
                    .map_err(|error| {
                        if let Some(&refusal) = error.downcast_ref::<GateRefusal>() {
                            return End::Refused(refusal);
                        }
                        // The session learns only that it ended. The cause
                        // goes to the operator's log.
                        if let Some(router) = peer.router_identity() {
                            eprintln!(
                                "Request failed (router={}): {}",
                                crate::auth::scrub_log_text(router),
                                crate::auth::scrub_log_text(&error.to_string())
                            );
                        } else {
                            eprintln!(
                                "Request failed: {}",
                                crate::auth::scrub_log_text(&error.to_string())
                            );
                        }
                        End::Session(Closing::Restart)
                    })
            })
            .await
            .map_err(|_| Closing::Restart)?
    }
    async fn next_packet(&mut self) -> Result<Vec<u8>, Closing> {
        tokio::select! {
            biased;
            _=self.peer.closed.cancelled()=>Err(Closing::Restart),
            reply=self.output.recv()=>Ok(reply.ok_or(Closing::Restart)?.0),
        }
    }
}

/// Whether [`Routing::dispatch`] puts `request` in the event queue of its
/// space, which runs it even if the session no longer waits.
fn queued(request: &Request, extensions: &Options) -> bool {
    use commonfabric_core_exec::space_instance::SpaceVerbId;
    extensions.branch.is_none()
        && matches!(request, Request::View(ClientMessage::Event(m), _)
            if m.handler != SpaceVerbId::Merge as u32)
}

fn pattern_review(bytes: &[u8]) -> Option<Request> {
    let (review, instance, action) = Review::decode_pattern(bytes)?;
    Some(Request::PatternReview(review, instance, action))
}

#[derive(Clone, Copy)]
enum End {
    Released,
    Session(Closing),
    Protocol,
    /// The gate refused a routed session's space.
    Refused(GateRefusal),
    /// An admitted event did not run, because the session had ended already.
    NotRun,
}

impl From<Closing> for End {
    fn from(reason: Closing) -> Self {
        Self::Session(reason)
    }
}

impl From<GateRefusal> for End {
    fn from(refusal: GateRefusal) -> Self {
        Self::Refused(refusal)
    }
}

/// What a session on an interconnect stream may act on: the one space its
/// header names, at the header's epoch, while the host's gate admits it.
struct Scope {
    space: MlDsa65Did,
    epoch: u64,
    gate: Arc<dyn InterconnectGate>,
    /// Why the gate ended the session, for the stream's last frame.
    refused: std::sync::OnceLock<GateRefusal>,
}

impl Scope {
    fn check(&self) -> Result<(), GateRefusal> {
        self.gate.check(self.space.as_str(), self.epoch)
    }

    /// Whether `request` acts on this space and no other. A creation names
    /// the space it creates; every other request names its space or a
    /// subscription of this session's.
    fn covers(&self, request: &Request, peer: &Peer) -> bool {
        let space = match request {
            Request::Create(m) => Some(m.genesis.space_id.to_vec()),
            _ => peer.space_of(request),
        };
        space.is_some_and(|space| space == self.space.digest())
    }
}

/// Resolves when `changes` reports a change, or never when there is nothing
/// to watch. A gate that drops its sender ends the session.
async fn gate_changed(changes: &mut Option<watch::Receiver<()>>) -> Result<(), End> {
    match changes {
        Some(changes) => changes
            .changed()
            .await
            .map_err(|_| End::Session(Closing::Restart)),
        None => std::future::pending().await,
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
            let address = parse_strict(&m.address).ok().filter(|a| {
                crate::interconnect::authorities_match(&a.authority().to_string(), expected)
            });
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
    end: Option<End>,
}

// Publish the authenticated peer before the welcome makes its token
// usable by the HTTP bootstrap route.
pub(crate) fn register(
    state: &Arc<HttpState>,
    lease: &Lease,
    session: SpaceSession,
    mut verified: Verified,
) -> Option<Routing> {
    verified.live_edits = lease.live_edits;
    verified.restore_gap = lease.restore_gap;
    verified.mount_reuse = lease.mount_reuse;
    verified.mount_moves = lease.mount_moves;
    verified.views = if lease.compact_views {
        commonfabric_core_abi::ViewEncoding::Compact
    } else {
        commonfabric_core_abi::ViewEncoding::Base
    };
    verified.failed_parts = lease.failed_parts;
    verified.called_values = lease.called_values;
    verified.list_reason = lease.list_reason;
    verified.parts = lease.parts;
    verified.tab_list_changes = lease.tab_list_changes;
    verified.description_suffix_bytes = description_suffix_bytes(lease.signed);
    // A session with no welcome, as a routed one, has no interaction
    // binding, so nothing it signs verifies.
    if let Some(welcome) = &lease.interaction.welcome {
        verified.validity = welcome.render_validity_ms;
        verified.interaction = Some((
            lease.interaction.session_slot,
            lease.interaction.session_anchor,
        ));
    }
    let (peer, output) = Peer::channel(
        (
            lease.public_id,
            commonfabric_core_address::parse_lenient(&format!("cf://{}", lease.authority), None)
                .ok()
                .filter(|address| {
                    !lease.authority.contains('/')
                        && address.space().is_none()
                        && address.entity().is_none()
                        && address.tokens().is_empty()
                })?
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
    if lease.routed {
        peer.mark_routed(lease.router_identity.clone());
    }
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
        scope: None,
    })
}

// The interaction codecs deliberately reject branch extensions. Recognize the
// branch on a structurally valid burst so the writer can refuse just that edit.
fn branch_burst(bytes: &[u8], slots: &mut BTreeMap<u16, [u8; 16]>) -> Option<Vec<u8>> {
    use commonfabric_core_protocol::interaction::{Body, Micro, Signed};
    let mut body = bytes
        .strip_suffix(bytes.last_chunk::<8>()?)?
        .strip_suffix(&[administration::BRANCH, 8, 0, 0, 0])?
        .to_vec();
    let len = u32::try_from(body.len().checked_sub(10)?).ok()?;
    body[6..10].copy_from_slice(&len.to_le_bytes());
    if body[5] == 39 {
        let n = body.last_mut()?;
        *n = n.checked_sub(1)?;
        let frame = Micro::decode(&body).ok()?;
        if let Some(open) = frame.opening {
            slots.insert(frame.burst_slot, open.burst_id);
        }
        // A continuation carries only the session and burst slots. If the
        // opening never arrived, use that pair to identify the rejection.
        Some(match slots.get(&frame.burst_slot) {
            Some(id) => id.to_vec(),
            None => [
                frame.session_slot.to_le_bytes(),
                frame.burst_slot.to_le_bytes(),
            ]
            .concat(),
        })
    } else {
        let count = body.last_chunk_mut::<4>()?;
        *count = u32::from_le_bytes(*count).checked_sub(1)?.to_le_bytes();
        let Body::Seal { burst, .. } = Signed::decode(&body).ok()?.body else {
            return None;
        };
        Some(burst.burst_id.to_vec())
    }
}

use crate::lifecycle::burst::{Bursts, Error as BurstError};
use crate::protocol::EventMessage;
use commonfabric_core_protocol::interaction::{
    Body, Failure, Micro, Opening, Reason, SealedBurst, Signed,
};

#[derive(Default)]
struct Edits {
    chains: Bursts,
    sealing: Option<u16>,
    events: BTreeMap<u16, EventMessage>,
}

impl Edits {
    async fn step(
        &mut self,
        routing: &Routing,
        lease: &Lease,
        bytes: Bytes,
    ) -> Result<Option<Vec<u8>>, End> {
        let session = &lease.interaction;
        let limits = session.welcome.as_ref().ok_or(End::Protocol)?;
        let frame = Micro::verified(&bytes, session.session_slot, &limits.micro_mac_key)
            .map_err(|_| End::Protocol)?;
        let slot = frame.burst_slot;
        let opening = frame
            .opening
            .as_ref()
            .or_else(|| self.chains.opening(slot))
            .ok_or(End::Protocol)?;
        let digest = opening.space_digest;
        let id = opening.burst_id;
        let state = routing.state.clone();
        let space = if let Some(event) = self.events.get(&slot) {
            event.space.as_slice().try_into().ok()
        } else {
            let mounted = routing.peer.mounted_spaces();
            let host = state.clone();
            state
                .lookup(move || {
                    mounted.into_iter().find(|&s| {
                        host.directory
                            .public_key(s)
                            .ok()
                            .flatten()
                            .is_some_and(|key| {
                                commonfabric_core_identity::space_digest(&key) == digest
                            })
                    })
                })
                .await
                .map_err(|_| Closing::Restart)?
        };
        let Some(space) = space else {
            return Ok(Some(id.to_vec()));
        };
        let directory = state.directory.shared.clone();
        let Ok(turn) = directory.turn(space).await else {
            return Ok(Some(id.to_vec()));
        };
        let peer = routing.peer.clone();
        let binding = session.clone();
        let mut chains = std::mem::take(&mut self.chains);
        let (chains, outcome, event) = state
            .lookup(move || {
                let mut event = None;
                let result = chains.micro(
                    &binding,
                    &bytes,
                    tokio::time::Instant::now(),
                    |open, step| {
                        event = directory.micro(turn, &peer, open, step);
                        event.as_ref().map(|_| ()).ok_or(BurstError::Invalid)
                    },
                );
                (chains, result, event)
            })
            .await
            .map_err(|_| Closing::Restart)?;
        self.chains = chains;
        match outcome {
            Ok(_) => {
                if let Some(event) = event {
                    self.events.insert(slot, event);
                }
                Ok(None)
            }
            Err(BurstError::Protocol) => Err(End::Protocol),
            Err(_) => Ok(Some(id.to_vec())),
        }
    }

    async fn clear(routing: &Routing, event: &EventMessage) {
        if let (Ok(space), Ok(burst)) = (
            event.space.as_slice().try_into(),
            event.client_event_id.as_slice().try_into(),
        ) {
            routing
                .state
                .directory
                .shared
                .clear_micro(space, &routing.peer, burst)
                .await;
        }
    }

    async fn expired(&mut self) -> Vec<(Opening, EventMessage)> {
        self.chains
            .expired_except(self.sealing)
            .await
            .into_iter()
            .filter_map(|(slot, open)| Some((open, self.events.remove(&slot)?)))
            .collect()
    }

    async fn paired(
        &self,
        lease: &Lease,
        routing: &Routing,
        burst: &SealedBurst,
        send: &EventMessage,
        digest: &[u8; 32],
        branch: Option<u64>,
    ) -> Result<EventMessage, BurstError> {
        if branch.is_some()
            || crate::exec_core::is_refresh(send)
            || send.plan == Some(routing.state.directory.reserved_plan())
        {
            return Err(BurstError::Invalid);
        }
        let b = match burst {
            SealedBurst::Live(b)
                if Some(b.plan_hash) == send.plan
                    && b.burst_id.as_slice() != send.client_event_id =>
            {
                b
            }
            SealedBurst::Replay(b)
                if send.evidence.is_none()
                    && b.burst_id.as_slice() != send.client_event_id
                    && b.target.instance.as_slice() == send.instance
                    && b.target.owning_row.is_none()
                    && Some(b.plan_hash) == send.plan
                    && b.created_at_ms < 1 << 53 =>
            {
                let edit = EventMessage {
                    space: send.space.clone(),
                    instance: send.instance.clone(),
                    plan: send.plan,
                    handler: b.target.handler,
                    owning_row: None,
                    created_at_ms: b.created_at_ms as f64,
                    client_event_id: b.burst_id.to_vec(),
                    arguments: b.coalesced_argument.clone(),
                    session_values: vec![],
                    dependencies: vec![],
                    evidence: None,
                    statement: vec![],
                };
                if let Some(prior) = b.after_burst_id
                    && !routing
                        .state
                        .directory
                        .predecessor_settled(
                            &routing.state.lookups,
                            routing.peer.session.principal,
                            &edit,
                            &prior,
                        )
                        .await
                        .map_err(|_| BurstError::Invalid)?
                {
                    return Err(BurstError::Busy);
                }
                return Ok(edit);
            }
            _ => return Err(BurstError::Invalid),
        };
        let event = self
            .events
            .get(&b.burst_slot)
            .filter(|event| event.client_event_id == b.burst_id)
            .ok_or(BurstError::Expired)?;
        if event.instance != send.instance || event.space != send.space {
            return Err(BurstError::Invalid);
        }
        let mut prior = None;
        self.chains.check_chain(
            &lease.interaction,
            b,
            digest,
            tokio::time::Instant::now(),
            |open, steps| {
                if steps.last() != Some(&event.arguments)
                    || open.target.instance.as_slice() != event.instance
                    || open.target.handler != event.handler
                    || open.target.owning_row.is_some()
                {
                    return Err(BurstError::Invalid);
                }
                prior = open.after_burst_id;
                Ok(())
            },
        )?;
        if let Some(prior) = prior
            && !routing
                .state
                .directory
                .predecessor_settled(
                    &routing.state.lookups,
                    routing.peer.session.principal,
                    event,
                    &prior,
                )
                .await
                .map_err(|_| BurstError::Invalid)?
        {
            return Err(BurstError::Busy);
        }
        Ok(event.clone())
    }

    fn check_seal(
        &self,
        peer: &Peer,
        lease: &Lease,
        seal: &Signed,
    ) -> Result<EventMessage, BurstError> {
        let Body::Seal { burst, .. } = &seal.body else {
            return Err(BurstError::Invalid);
        };
        let slot = burst.burst_slot;
        let event = self.events.get(&slot).ok_or(BurstError::Expired)?.clone();
        self.chains.check_seal(
            &lease.interaction,
            peer.verified
                .public_key
                .as_deref()
                .ok_or(BurstError::Invalid)?,
            seal,
            tokio::time::Instant::now(),
            |open, steps| {
                if steps.last() != Some(&event.arguments)
                    || open.burst_id != event.client_event_id.as_slice()
                {
                    return Err(BurstError::Invalid);
                }
                Ok(())
            },
        )?;
        Ok(event)
    }

    async fn seal(
        state: &Arc<HttpState>,
        peer: &Arc<Peer>,
        token: [u8; 32],
        seal: Signed,
        event: EventMessage,
    ) -> Result<bool, BurstError> {
        let Body::Seal { burst, .. } = seal.body else {
            return Err(BurstError::Invalid);
        };
        let actor = peer.session.principal;
        let auth = &peer.verified;
        if let Some(prior) = burst.after_burst_id
            && !state
                .directory
                .predecessor_settled(&state.lookups, actor, &event, &prior)
                .await
                .map_err(|_| BurstError::Invalid)?
        {
            return Err(BurstError::Busy);
        }
        *auth.invocation.lock().unwrap() = Some(crate::lifecycle::interaction::Evidence::Event(
            Box::new(event.clone()),
            crate::lifecycle::interaction::InvocationProof {
                ui_dispatch: false,
                export: false,
                signature: seal.signature,
                seal: true,
                paired: None,
                render_deadline: None,
            },
        ));
        // Signed sessions are local: no routed stream carries one.
        let result = Routing::dispatch(
            peer,
            None,
            state,
            token,
            Request::View(ClientMessage::Event(event.clone()), Default::default()),
            Default::default(),
            None,
        )
        .await;
        auth.invocation.lock().unwrap().take();
        result.map_err(|_| BurstError::Protocol)?;
        state
            .directory
            .predecessor_settled(&state.lookups, actor, &event, &burst.burst_id)
            .await
            .map_err(|_| BurstError::Protocol)
    }

    /// Clears what a request that has run no longer needs: its evidence, and
    /// the burst whose edit it committed.
    async fn dispatched(
        &mut self,
        routing: &Routing,
        paired: Option<(u16, [u8; 16])>,
    ) -> Result<(), End> {
        let invocation = &routing.peer.verified.invocation;
        invocation.lock().map_err(|_| Closing::Restart)?.take();
        let Some((slot, id)) = paired else {
            return Ok(());
        };
        let Some(event) = self.events.get(&slot).filter(|e| e.client_event_id == id) else {
            return Ok(());
        };
        let state = &routing.state;
        let actor = routing.peer.session.principal;
        if state
            .directory
            .predecessor_settled(&state.lookups, actor, event, &id)
            .await
            .map_err(|_| Closing::Restart)?
        {
            self.chains.committed(slot);
            let event = self.events.remove(&slot).unwrap();
            Self::clear(routing, &event).await;
        }
        Ok(())
    }
}

enum Lookup {
    Outcome(Result<(), End>),
    /// An event has run, and its changes are sent. With the slot and the
    /// identifier of the burst that was paired with it.
    Event(Result<(), End>, Option<(u16, [u8; 16])>),
    Invocation(Result<Box<SignedLookup>, End>),
    Seal(Result<bool, BurstError>),
}

// The lookup may already be ahead of cleanup in the space mutex FIFO.
// Keep polling it and save its result for ordered request handling.
pub(crate) async fn during_lookup<F: Future + Unpin>(
    pending: &mut Option<MaybeDone<F>>,
    cleanup: impl Future<Output = ()>,
) {
    tokio::pin!(cleanup);
    if let Some(lookup) = pending {
        tokio::select! {
            _ = &mut cleanup => return,
            _ = lookup => {}
        }
    }
    cleanup.await;
}

async fn run(
    state: Arc<HttpState>,
    number: u32,
    mut lease: Lease,
    kind: ClientKind,
    mut routing: Routing,
    mut incoming: first_view::Inbox,
    outgoing: mpsc::Sender<Packet>,
) -> Option<()> {
    let (scope, mut changes) = routing.scope.clone().unzip();
    let mut seq = 0u64;
    let mut descriptions = BTreeMap::new();
    let mut resolutions = BTreeMap::<u32, (_, Option<[u8; 32]>)>::new();
    let mut burst_slots = BTreeMap::new();
    let mut edits = Edits::default();
    // Keep one request in flight. Delivery and burst deadlines stay live
    // while maintenance holds the snapshot needed for its receipt, and while
    // an event waits for its turn or its changes go to other sessions.
    let peer = routing.peer.clone();
    let mut pending: Option<MaybeDone<BoxFuture<'_, (Bytes, Lookup)>>> = None;
    let mut sequences = crate::lifecycle::interaction::Sequences::default();
    let mut ended = lease.ended.clone();
    let mut waiting = None;
    // The identifier of the event that `pending` runs.
    let mut admitted = None;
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
                changed = gate_changed(&mut changes) => {
                    changed?;
                    if let Some(scope) = &scope {
                        scope.check()?;
                    }
                    continue;
                }
                expired=edits.expired()=> {
                    for (open,event) in expired {
                        during_lookup(&mut pending, Edits::clear(&routing,&event)).await;
                        seq=seq.checked_add(1).ok_or(Closing::Restart)?;
                        let bytes=Failure{session:number,seq,request_id:0,client_event_id:event.client_event_id,reason:Reason::ExpiredBurst(open.burst_id)}.encode().map_err(|_|End::Protocol)?;
                        outgoing.send(Packet{number,bytes,end:None}).await.map_err(|_|Closing::Restart)?;
                    }
                    continue;
                }
                packet=routing.next_packet()=> {
                    let mut bytes = packet.map_err(|reason| lease.live().err().unwrap_or(reason))?;
                    if let Some(failure) = sequences.delivered(&bytes,number) {
                        bytes=failure.encode().map_err(|_|End::Protocol)?;
                    }
                    if bytes[5]==DESCRIBED && let Some(reply)=Described::decode(&bytes) {
                        incoming.described(&reply)?;
                        if let Some(space)=descriptions.remove(&reply.request_id)
                            && let Some(key)=state.directory.public_key(space).map_err(|_|Closing::Restart)?{
                            append_field(&mut bytes,16,&key);
                        }
                    }else if bytes[5]==RESOLVED && let Some(reply)=ResolvedMessage::decode(&bytes) {
                        incoming.resolved(&reply)?;
                        if let Some((space,instance))=resolutions.remove(&reply.request_id) {
                            // An invitee already knows the opaque reserved instance. Release
                            // only the signing coordinates, without granting interface access.
                            let plan = state.directory.reserved_plan();
                            if (matches!(reply.result, Resolved::Found{space:found,..} if found==space)
                                || instance.is_some_and(|id|state.directory.invite_target(&routing.peer,space,id)))
                                && let Some(key)=state.directory.public_key(space).map_err(|_|Closing::Restart)? {
                                append_field(&mut bytes,16,&key);
                                append_field(&mut bytes,17,&plan);
                            }
                        }
                    }else if bytes[5]==6 && let Ok(ServerMessage::Refusal(m))=ServerMessage::decode(&bytes){
                        incoming.refused();
                        descriptions.remove(&m.request_id);
                        resolutions.remove(&m.request_id);
                    }
                    if let Err(reason) = lease.live() {
                        if let Ok((frame, _)) = FrameMessage::decode_batch(&bytes) {
                            waiting = frame.outcomes.into_iter().find_map(refused_at_end);
                        }
                        return Err(reason.into());
                    }
                    if let ClientKind::Engine(core)=&kind
                        && matches!(bytes.get(5),Some(4|5)) && !supports_delivery(core,&bytes) {
                        return Err(Closing::Features.into());
                    }
                    seq=seq.checked_add(1).ok_or(Closing::Restart)?;
                    bytes[10..18].copy_from_slice(&seq.to_le_bytes());
                    if lease.signed {
                        let auth=&routing.peer.verified;
                        auth.renders.lock().map_err(|_|Closing::Restart)?.delivered(&bytes,seq,crate::lifecycle::now(),auth.validity);
                    }
                    lease.held_plans.leave_out(&bytes).unwrap_or(bytes)
                }
                msg=async {
                    if let Some(lookup) = &mut pending {
                        let mut lookup = std::pin::Pin::new(lookup);
                        lookup.as_mut().await;
                        let (bytes, result) = lookup.take_output().expect("completed lookup");
                        Some((bytes, Some(result)))
                    } else {
                        incoming.recv().await.map(|bytes| (bytes, None))
                    }
                }=> {
                    let Some((bytes, lookup)) = msg else {return Ok(())};
                    pending = None;
                    if let Some(Lookup::Outcome(result)) = lookup {
                        result?;
                        continue;
                    }
                    if let Some(Lookup::Event(result, paired)) = lookup {
                        let event = admitted.take();
                        edits.sealing = None;
                        if matches!(result, Err(End::NotRun)) {
                            waiting = event;
                            return Err(lease.live().err().unwrap_or(Closing::Restart).into());
                        }
                        result?;
                        edits.dispatched(&routing, paired).await?;
                        continue;
                    }
                    #[cfg(feature = "measure")]
                    if lookup.is_none() {
                        crate::directory::measurement::record(
                            crate::directory::measurement::Observation::Message(bytes[5]),
                        );
                    }
                    // This mailbox orders release behind the session's earlier work.
                    if bytes[5] == session::RELEASE {
                        if lease.release_session {
                            return Err(End::Released);
                        }
                        continue;
                    }
                    if bytes[5] == commonfabric_core_protocol::presence::PRESENT {
                        lease.live()?;
                        if let Some(relay) = &relay {
                            relay.publish(lease.public_id, &bytes);
                        }
                        continue;
                    }
                    if matches!(bytes[5],39|40) {
                        if !lease.signed || !lease.live_edits {return Err(End::Protocol)}
                        lease.live()?;
                        // A MAC authenticates a step, but only a checked coalescing
                        // handler can release a projection. Never echo caller rows.
                        if let Some(id)=branch_burst(&bytes,&mut burst_slots) {
                            let mut reply=event_reply(&id,crate::queue::rejected(ReasonClass::Invalid)).encode().map_err(|_|End::Protocol)?;
                            seq=seq.checked_add(1).ok_or(Closing::Restart)?;
                            reply[10..18].copy_from_slice(&seq.to_le_bytes());
                            reply
                        }else if bytes[5]==39 {
                            let Some(id)=edits.step(&routing,&lease,bytes).await? else {continue};
                            let mut reply=event_reply(&id,crate::queue::rejected(ReasonClass::Invalid)).encode().map_err(|_|End::Protocol)?;
                            seq=seq.checked_add(1).ok_or(Closing::Restart)?;
                            reply[10..18].copy_from_slice(&seq.to_le_bytes());
                            reply
                        } else {
                            let seal=Signed::decode(&bytes).map_err(|_|End::Protocol)?;
                            let Body::Seal{burst,..}=&seal.body else {return Err(End::Protocol)};
                            let slot = burst.burst_slot;
                            let result = match lookup {
                                Some(Lookup::Invocation(_) | Lookup::Outcome(_) | Lookup::Event(..)) => return Err(End::Protocol),
                                Some(Lookup::Seal(result)) => {
                                    edits.sealing = None;
                                    if matches!(result, Ok(true)) {
                                        edits.chains.committed(slot);
                                        if let Some(event) = edits.events.remove(&slot) {
                                            Edits::clear(&routing, &event).await;
                                        }
                                    }
                                    result
                                }
                                None => match edits.check_seal(&peer, &lease, &seal) {
                                    Err(error) => Err(error),
                                    Ok(event) => {
                                        edits.sealing = Some(slot);
                                        let work = Edits::seal(&state, &peer, lease.token, seal, event);
                                        pending = Some(maybe_done(Box::pin(async move {
                                            (bytes, Lookup::Seal(work.await))
                                        }) as BoxFuture<'_, _>));
                                        continue;
                                    }
                                }
                            };
                            if result.is_ok() {continue}
                            seq=seq.checked_add(1).ok_or(Closing::Restart)?;
                            if result==Err(BurstError::Expired) {
                                Failure{session:number,seq,request_id:seal.request_id,client_event_id:burst.burst_id.to_vec(),reason:Reason::ExpiredBurst(burst.burst_id)}
                                    .encode().map_err(|_|End::Protocol)?
                            } else if result==Err(BurstError::Protocol) {return Err(End::Protocol)}
                            else {
                                let kind=if result==Err(BurstError::Busy){Outcome::Busy{retry_after_ms:50}}else{crate::queue::rejected(ReasonClass::Invalid)};
                                let mut reply=event_reply(&burst.burst_id,kind).encode().map_err(|_|End::Protocol)?;
                                reply[10..18].copy_from_slice(&seq.to_le_bytes());
                                reply
                            }
                        }

                    } else if bytes[5] == 17 {
                        // A routed session's router renews it.
                        if scope.is_some() {
                            return Err(End::Protocol);
                        }
                        lease.live()?;
                        let Some(Control::Renew{signature})=Control::decode(&bytes) else {return Err(End::Protocol)};
                        lease.renew(&signature,state.auth.deployment.config.lifetime_ms)?.encode().ok_or(Closing::Restart)?
                    } else {
                        let mut paired_slot=None;
                        let decoded = if matches!(bytes[5],41|42) {
                            if !lease.signed {return Err(End::Protocol)}
                            lease.live()?;
                            let Some(Lookup::Invocation(result)) = lookup else {
                                let verified=sequences.event(&lease,&state.directory,&bytes).ok_or(End::Protocol)?;
                                let lookup = signed_lookup(&state, &peer, verified);
                                pending = Some(maybe_done(Box::pin(async move {
                                    (bytes, Lookup::Invocation(lookup.await.map(Box::new)))
                                }) as BoxFuture<'_, _>));
                                continue;
                            };
                            let lookup = *result?;
                            if let Some(SealedBurst::Live(b)) = &lookup.verified.burst {
                                paired_slot=Some((b.burst_slot,b.burst_id));
                            }
                            routing.signed_request(lookup, (&edits, &lease), &mut sequences, number, &mut seq, &outgoing).await?
                        } else {
                            let decoded=request(&bytes,&lease.authority)?;
                            if lease.signed && matches!(&decoded,
                                Some((Request::View(ClientMessage::Event(_),_),_))
                                | Some((Request::Source(SourceMessage::SavePattern{..}),Options{check:false,..}))
                            ) {
                                return Err(End::Protocol);
                            }
                            if let Some((Request::View(ClientMessage::Event(event),_),_))=&decoded
                                && event.evidence.as_deref().is_some_and(|b|commonfabric_core_protocol::interaction::Signed::decode(b).is_ok()) {
                                return Err(End::Protocol)
                            }
                            decoded
                        };
                        let Some((request,extensions))=decoded else {continue};
                        if let Some(scope) = &scope && !scope.covers(&request, &routing.peer) {
                            let Some(mut bytes) = request.refused() else {continue};
                            seq=seq.checked_add(1).ok_or(Closing::Restart)?;
                            bytes[10..18].copy_from_slice(&seq.to_le_bytes());
                            bytes
                        } else {
                            if let Request::View(ClientMessage::Event(event), _) = &request {
                                waiting = Some((event.client_event_id.clone(), ReasonClass::ENDED));
                            }
                            lease.live()?;
                            if let Request::View(m,_) = &request {
                                routing.peer.verified.renders.lock().map_err(|_|Closing::Restart)?.request(m, extensions.branch.is_none());
                            }
                            match &request{
                                Request::Resolve(m,Some(address)) if lease.signed && address.tokens().is_empty() && Resolve::requests_coordinates(&bytes) => {
                                    if resolutions.len() >= 1024 { return Err(End::Protocol) }
                                    if let Some(space)=address.space().and_then(crate::auth::parse_did) {
                                        let instance=match address.entity() {
                                            Some(commonfabric_core_address::Entity::Row(id))=>Some(*id),
                                            _=>None
                                        };
                                        resolutions.insert(m.request_id,(space.digest(),instance));
                                    }
                                }
                                Request::Describe(m) if lease.signed => {
                                    if descriptions.len() >= 1024 { return Err(End::Protocol) }
                                    descriptions.insert(m.request_id, m.space);
                                }
                                _=>()
                            };
                            let in_queue = queued(&request, &extensions);
                            // Saves and calls run to their end, whether or not
                            // somebody still waits for the outcome.
                            let read = match &request {
                                Request::View(ClientMessage::Subscribe(m), _) => Some((m.sub_id, Left::default())),
                                Request::View(ClientMessage::Window(m), _) => Some((m.sub_id, Left::default())),
                                _ => None,
                            };
                            let left = read.as_ref().map(|(_, left)| left.clone());
                            let dispatch = Routing::dispatch(&peer, scope.as_deref(), &state, lease.token, request, extensions, left);
                            if bytes[5] == OUTCOME {
                                pending = Some(maybe_done(Box::pin(async move {
                                    (bytes, Lookup::Outcome(dispatch.await))
                                }) as BoxFuture<'_, _>));
                                continue;
                            }
                            if in_queue {
                                // The event can commit this burst, which must not expire meanwhile.
                                edits.sealing = paired_slot.map(|(slot, _)| slot);
                                let mut event = maybe_done(Box::pin(async move {
                                    (bytes, Lookup::Event(dispatch.await, paired_slot))
                                }) as BoxFuture<'_, _>);
                                // One poll admits the event, before anything else can end the
                                // session. Its answer then comes through the peer's queue.
                                let _ = futures_util::poll!(&mut event);
                                pending = Some(event);
                                admitted = waiting.take();
                                continue;
                            }
                            match &read {
                                Some((sub, left)) => incoming.during(dispatch, (*sub, left), lease.release_session).await?,
                                None => dispatch.await?,
                            }
                            edits.dispatched(&routing, paired_slot).await?;
                            waiting = None;
                            continue;
                        }
                    }
                }
                _ = flush.tick(), if relay.is_some() => {
                    lease.live()?;
                    if let Some(relay) = &relay {
                        relay.flush(lease.public_id, |bytes| {
                            outgoing.capacity() > 0 &&
                                outgoing.try_send(Packet { number, bytes, end: None }).is_ok()
                        });
                    }
                    continue;
                }
            };
            outgoing
                .send(Packet {
                    number,
                    bytes,
                    end: None,
                })
                .await
                .map_err(|_| Closing::Restart)?;
        }
    };
    let result = exchange.await;
    // The server runs an admitted event only while its session is registered.
    if admitted.is_some()
        && let Some(event) = &mut pending
    {
        (&mut *event).await;
        let ran = std::pin::Pin::new(event).take_output();
        if matches!(ran, Some((_, Lookup::Event(Err(End::NotRun), _)))) {
            waiting = admitted;
        }
    }
    drop(pending);
    for event in edits.events.values() {
        Edits::clear(&routing, event).await
    }
    let reason = match result {
        Ok(()) => return Some(()),
        Err(reason) => reason,
    };
    if matches!(reason, End::Session(Closing::Authority)) {
        // Refuse events still waiting for a writer without releasing any
        // queued view from the former authority.
        let mut ids = waiting.into_iter().collect::<Vec<_>>();
        for bytes in incoming.close() {
            if let Ok((ClientMessage::Event(event), _, _)) = ClientMessage::decode_scoped(&bytes) {
                ids.push((event.client_event_id, ReasonClass::ENDED));
            }
        }
        while let Ok((bytes, _)) = routing.output.try_recv() {
            if let Ok((frame, _)) = FrameMessage::decode_batch(&bytes) {
                ids.extend(frame.outcomes.into_iter().filter_map(refused_at_end));
            }
        }
        for (id, class) in ids {
            let mut bytes = event_reply(&id, crate::queue::rejected(class))
                .encode()
                .ok()?;
            seq = seq.checked_add(1)?;
            bytes[10..18].copy_from_slice(&seq.to_le_bytes());
            outgoing
                .send(Packet {
                    number,
                    bytes,
                    end: None,
                })
                .await
                .ok()?;
        }
    }
    if let (End::Refused(refusal), Some(scope)) = (&reason, &scope) {
        let _ = scope.refused.set(*refusal);
    }
    let bytes = end_message(reason)?;
    drop(routing);
    drop(lease);
    outgoing
        .send(Packet {
            number,
            bytes,
            end: Some(reason),
        })
        .await
        .ok()
}

fn end_message(reason: End) -> Option<Vec<u8>> {
    closing(match reason {
        End::Released => {
            return Control::Closing {
                reason: Closing::Restart,
                retry_after_ms: None,
            }
            .encode();
        }
        End::Session(c) => c,
        End::NotRun => Closing::Restart,
        End::Protocol => Closing::Protocol,
        End::Refused(_) => Closing::Authority,
    })
    .encode()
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
    // Routing, size checks and the session queue all use the original frame.
    let bytes = if socket.protocol().is_some_and(|p| p == DEFLATE_PROTOCOL)
        && bytes.len() >= 4096
        && matches!(bytes[5], 4 | 5)
    {
        tokio::task::spawn_blocking(move || compress_delivery(bytes))
            .await
            .ok()?
    } else {
        bytes
    };
    timeout(WRITE_DEADLINE, socket.send(Message::Binary(bytes.into())))
        .await
        .ok()?
        .ok()
}

/// Uses a fresh zlib stream for one routed delivery. A zero byte
/// distinguishes the length and stream from a plain CRAB frame.
fn compress_delivery(bytes: Vec<u8>) -> Vec<u8> {
    let stream = miniz_oxide::deflate::compress_to_vec_zlib(&bytes, 1);
    if stream.len() + 5 >= bytes.len() {
        return bytes;
    }
    let mut packet = Vec::with_capacity(stream.len() + 5);
    packet.push(0);
    packet.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    packet.extend_from_slice(&stream);
    packet
}

/// How many requests of any size can wait for a session's worker.
const MAILBOX: usize = 32;
/// How many can wait if each one past `MAILBOX` has at most `SMALL_REQUEST`
/// bytes. A page opens all of its editors at once with two requests for each,
/// and at the same time it can leave as many others.
const SMALL_MAILBOX: usize = MAILBOX + 4 * commonfabric_core_abi::collaborative::MAX_STREAMS;
/// Holds a request for an editor with the longest address.
const SMALL_REQUEST: usize = 2048;

/// Requests that wait for the worker behind a mailbox of `SMALL_MAILBOX`.
fn waiting(mailbox: &first_view::Sender) -> usize {
    SMALL_MAILBOX - mailbox.capacity()
}

/// Leaves a request for the worker. Returns whether the mailbox had room.
fn post(mailbox: &first_view::Sender, request: Bytes) -> bool {
    (waiting(mailbox) < MAILBOX || request.len() <= SMALL_REQUEST)
        && !matches!(
            mailbox.try_send(request),
            Err(mpsc::error::TrySendError::Full(_))
        )
}

async fn multiplex(
    state: &Arc<HttpState>,
    authority: &str,
    socket: &mut WebSocket,
    first: Opened,
    mut keys: Keys,
) -> Option<()> {
    let auth = &state.auth;
    let limit = auth.deployment.config.max_sessions;
    let (outgoing, mut packets) = mpsc::channel::<Packet>(1);
    let mut workers = JoinSet::new();
    let mut sessions = BTreeMap::new();
    let mut next = 0u32;
    let mut pending: Option<crate::auth::PendingChallenge<'_>> = None;
    // Whether the last challenge expired before its `open` came. Its nonce is
    // gone, so the flag only chooses the reason of the refusal.
    let mut late = false;
    let mut opened = Some(first);
    let mut idle_until = None;
    let result = async {
        loop {
            if let Some((mut lease,(session,verified,kind),mut welcome,first)) = opened.take() {
                idle_until = None;
                let number = next;
                next = next.checked_add(1)?;
                lease.interaction.session_slot = number.try_into().ok()?;
                let routing = register(state,&lease,session,verified)?;
                if first.is_some() && let Control::Welcome {offers,..} = &mut welcome {
                    offers.push(session::FIRST_VIEW.into());
                }
                let bytes = welcome.encode_with_presence(lease.presence)?;
                let bytes = if lease.signed {lease.interaction.attach(&bytes).ok()?} else {bytes};
                write(socket, number, Some(limit), bytes).await?;
                let (tx, inbox) = first_view::Inbox::channel(SMALL_MAILBOX, first, lease.first_drawing);
                let worker = workers.spawn(run(state.clone(), number, lease, kind, routing, inbox, outgoing.clone()));
                sessions.insert(number, (tx, worker));
            }
            let deadline = pending.as_ref().map(|p| p.expires).or(idle_until);
            let bytes = tokio::select! {
                _=state.stopping.cancelled()=>{
                    for &id in sessions.keys(){write(socket,id,None,closing(Closing::Restart).encode()?).await?;}
                    return Some(());
                }
                _=async {if let Some(at)=deadline { tokio::time::sleep_until(at.into()).await }}, if deadline.is_some()=> {
                    if pending.take().is_none() {return Some(())}
                    if sessions.is_empty() {
                        return write(socket,0,None,refuse(Refused::Unavailable,vec![]).encode()?).await;
                    }
                    // A refusal that answers no `open` can look like one for
                    // the first session, so it waits for the late `open`.
                    late=true;
                    continue;
                }
                result=workers.join_next(),if !workers.is_empty()=>{if let Err(e)=result? && !e.is_cancelled(){return None} continue;}
                packet=packets.recv()=>{
                    let packet=packet?;
                    if !sessions.contains_key(&packet.number){continue;}
                    write(socket,packet.number,None,packet.bytes).await?;
                    if let Some(end) = packet.end {
                        sessions.remove(&packet.number);
                        if sessions.is_empty() && pending.is_none() {
                            if !matches!(end, End::Released) {
                                return Some(());
                            }
                            // A sign-in can drop its principal before proving the device.
                            idle_until = Some(std::time::Instant::now() + Duration::from_secs(5));
                        }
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
                && kind != session::RELEASE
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
                        late = false;
                        response
                    } else {
                        refuse(Refused::Unavailable, vec![])
                    }
                }
                14 => {
                    match pending
                        .take()
                        .ok_or_else(|| {
                            Box::new(if std::mem::take(&mut late) {
                                refuse(Refused::Unavailable, vec![])
                            } else {
                                invalid()
                            })
                        })
                        .and_then(|c| authenticate(auth, authority, &c, &bytes, &mut keys))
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
                        if kind == commonfabric_core_protocol::presence::PRESENT && waiting(tx) + 1 >= MAILBOX {
                            continue;
                        }
                        // Waiting on a full mailbox here would also block the
                        // writer that drains it and every sibling on the socket.
                        if !post(tx, bytes) {
                            worker.abort();
                            sessions.remove(&number);
                            write(socket, number, None, closing(Closing::Restart).encode()?).await?;
                            if sessions.is_empty() && pending.is_none() {
                                return Some(());
                            }
                        }
                    } else if number >= next {
                        write(socket, number, None, invalid().encode()?).await?;
                    }
                    // Closing is final for a retired slot. A second refusal for
                    // slot zero would look like a failed further handshake.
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

/// Resolves when the client resets `recv` or its connection fails, or never
/// once everything the client sent has been read.
async fn abandoned(recv: &mut quinn::RecvStream) -> std::io::Error {
    match recv.received_reset().await {
        Ok(Some(_)) => std::io::ErrorKind::ConnectionReset.into(),
        Ok(None) => std::future::pending().await,
        Err(error) => std::io::Error::other(error),
    }
}

/// Serves one interconnect stream under a lease of its own: the header's
/// principal acting as itself, confined to the header's space, while `gate`
/// admits that space at the header's epoch. The stream shares the identifiers
/// sent to its client with the other streams of the same routed session. A
/// refusal is the stream's last frame. The router renews and ends the
/// client's session, so a session that ends here for any other reason ends
/// the stream without a CRAB `closing`. The exception is a session with a
/// delegation whose revocation is on record, whether it is open or refused
/// here: the router knows no revocations, so the stream's last frame is
/// `closing(authority)`, on which the router ends the client's session for
/// good.
pub(super) async fn routed(
    state: Arc<HttpState>,
    gate: Arc<dyn InterconnectGate>,
    require_session_binding: bool,
    router: Option<ConnectedRouter>,
    header: StreamOpenHeader,
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
) {
    let refused = quinn::VarInt::from_u32(REFUSED);
    let routed_session = router
        .as_ref()
        .and_then(|router| RoutedSession::new(router, &header));
    let router_identity = router.map(|router| router.name);
    let authority = state.authority();
    let client_kind = match header.client_kind() {
        Ok(kind) => kind,
        Err(reason) => {
            let router = router_identity.as_deref().unwrap_or("unknown");
            let space = crate::auth::redacted_space(&header.space.digest());
            crate::auth::log_error(
                "Refused routed interconnect stream",
                format!("router={router} space={space} reason=invalid client kind ({reason})"),
            );
            let _ = send.reset(refused);
            let _ = recv.stop(refused);
            return;
        }
    };
    let delegation = match header.delegation() {
        Ok(delegation) => delegation,
        Err(reason) => {
            let router = router_identity.as_deref().unwrap_or("unknown");
            let space = crate::auth::redacted_space(&header.space.digest());
            crate::auth::log_error(
                "Refused routed interconnect stream",
                format!("router={router} space={space} reason=invalid delegation ({reason})"),
            );
            let _ = send.reset(refused);
            let _ = recv.stop(refused);
            return;
        }
    };
    let opened_on = header.opened_on();
    let proof_check = header.check_binding_proof_for_authority(&authority);
    let binding_proof_verified = proof_check.is_ok();
    let has_proof = header
        .extensions
        .contains_key(&crate::interconnect::EXTENSION_BINDING_PROOF);
    if ((require_session_binding || delegation.is_some())
        && (header.binding.is_none() || !binding_proof_verified))
        || (has_proof && !binding_proof_verified)
    {
        let router = router_identity.as_deref().unwrap_or("unknown");
        let space = crate::auth::redacted_space(&header.space.digest());
        let reason = match proof_check {
            Err(reason) => reason.to_string(),
            Ok(()) => "missing session binding".to_owned(),
        };
        crate::auth::log_error(
            "Refused routed interconnect stream",
            format!("router={router} space={space} reason={reason}"),
        );
        let _ = send.reset(refused);
        let _ = recv.stop(refused);
        return;
    }
    // Only a proof that names the server its session opened on is evidence
    // that another server accepts.
    let evidence = opened_on
        .as_ref()
        .filter(|_| binding_proof_verified)
        .and_then(|_| header.forwarded(&authority));
    let scope = Arc::new(Scope {
        space: header.space,
        epoch: header.target_epoch,
        gate,
        refused: Default::default(),
    });
    // The last frame of a stream whose session has a revoked delegation. It
    // is asked for again when the session is refused or ends, because either
    // also happens while the records are unavailable or the gate is closed,
    // and the client must then be free to try again.
    let revocation = || {
        let session = delegation.as_ref()?;
        let policy = state.auth.deployment.config.delegations.as_ref()?;
        let last = policy
            .on_record(session)
            .then(|| closing(Closing::Authority));
        last?.encode().map(HostMsg::Crab)
    };
    let log_refused = |reason: &str| {
        let router = router_identity.as_deref().unwrap_or("unknown");
        let space = crate::auth::redacted_space(&scope.space.digest());
        crate::auth::log_error(
            "Refused routed interconnect stream",
            format!("router={router} space={space} reason={reason} (authority={authority:?})"),
        );
    };
    // Subscribe between two checks, so that a refusal on either side of the
    // subscription is seen, and an unknown space gains no subscription.
    let admitted = scope.check().and_then(|()| {
        let changes = scope.gate.changes(scope.space.as_str());
        scope.check().map(|()| changes)
    });
    let changes = match admitted {
        Ok(changes) => changes,
        Err(refusal) => {
            let last = match revocation() {
                Some(last) => {
                    log_refused("delegation revoked");
                    last
                }
                None => HostMsg::Refused(refusal),
            };
            let _ = write_frame(&mut send, &last.encode()).await;
            let _ = send.finish();
            let _ = recv.stop(refused);
            return;
        }
    };
    let opened = state
        .auth
        .deployment
        .admit_routed(
            header.principal,
            header.binding.as_ref(),
            binding_proof_verified,
            delegation.as_ref(),
            &client_kind,
            &authority,
            router_identity.clone(),
            opened_on.as_ref(),
            require_session_binding,
        )
        .ok()
        .and_then(|lease| {
            let verified = lease.verified()?;
            let session = SpaceSession {
                principal: verified.access_principal(),
                session_signing_key: verified.signer().digest(),
                acts_for: verified.acts_for(),
            };
            let mut routing = register(&state, &lease, session, verified)?;
            routing.scope = Some((scope.clone(), changes));
            if let Some(evidence) = evidence {
                let remote = state.directory.shared.remote.as_ref();
                routing.peer.lend(remote, evidence);
            }
            let open_session = routed_session.map(|session| {
                let (open, ids) = state.routed_sessions.join(session);
                routing.peer.share_ids(ids);
                open
            });
            Some((lease, routing, open_session))
        });
    let Some((lease, routing, open_session)) = opened else {
        let last = revocation();
        log_refused(match last {
            Some(_) => "delegation revoked",
            None => "failed to open or register routed session",
        });
        let told = match last {
            Some(last) => write_frame(&mut send, &last.encode()).await.is_ok(),
            None => false,
        };
        let _ = if told {
            send.finish()
        } else {
            send.reset(refused)
        };
        let _ = recv.stop(refused);
        return;
    };
    let (incoming, inbox) = first_view::Inbox::channel(MAILBOX, None, false);
    let (outgoing, mut packets) = mpsc::channel::<Packet>(1);
    let worker = tokio::spawn(run(
        state.clone(),
        0,
        lease,
        client_kind,
        routing,
        inbox,
        outgoing,
    ));
    let served = {
        // QUIC flow control applies backpressure to this stream alone, so
        // the reader waits on a full mailbox.
        let reader = {
            let recv = &mut recv;
            async move {
                while let Some(frame) = read_frame(recv, MAX_FRAME_BYTES).await? {
                    let sent = tokio::select! {
                        biased;
                        sent = incoming.send(frame.into()) => sent,
                        error = abandoned(recv) => return Err(error),
                    };
                    if sent.is_err() {
                        break;
                    }
                }
                std::io::Result::Ok(())
            }
        };
        let writer = {
            let mut stopped = Box::pin(send.stopped());
            let (send, packets, scope, revocation) = (&mut send, &mut packets, &scope, &revocation);
            // The stream leaves its session once its client stops reading, and
            // before the router can see that the server ended it. Events that
            // the server accepted can still be waiting then.
            let mut open_session = open_session;
            let mut reading = true;
            async move {
                loop {
                    let packet = tokio::select! {
                        packet = packets.recv() => packet,
                        _ = &mut stopped, if reading => {
                            reading = false;
                            open_session = None;
                            let _ = send.reset(refused);
                            continue;
                        }
                    };
                    let Some(packet) = packet else {
                        break;
                    };
                    let last = packet.end.is_some();
                    if last {
                        open_session = None;
                    }
                    let lost = matches!(packet.end, Some(End::Session(Closing::Authority)));
                    if !last || lost && revocation().is_some() {
                        write_frame(send, &HostMsg::Crab(packet.bytes).encode()).await?;
                    }
                    if last {
                        break;
                    }
                }
                drop(open_session);
                if let Some(refusal) = scope.refused.get() {
                    let last = revocation().unwrap_or(HostMsg::Refused(*refusal));
                    write_frame(send, &last.encode()).await?;
                }
                std::io::Result::Ok(())
            }
        };
        let (mut reader, mut writer) = (pin!(reader), pin!(writer));
        tokio::select! {
            read = &mut reader => match read {
                Ok(()) => writer.await,
                Err(error) => Err(error),
            },
            written = &mut writer => written,
        }
    };
    if served.is_ok() {
        let _ = send.finish();
        if scope.refused.get().is_some() {
            let _ = recv.stop(refused);
        }
    } else {
        let _ = send.reset(refused);
        let _ = recv.stop(refused);
    }
    // The worker finishes dispatching what it accepted. Nobody reads its
    // replies now.
    while packets.recv().await.is_some() {}
    let _ = worker.await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_identity::SigningKey;

    #[tokio::test]
    async fn many_small_requests_and_few_large_ones_can_wait_for_a_worker() {
        let (tx, mut rx) = first_view::Inbox::channel(SMALL_MAILBOX, None, false);
        let small = || Bytes::from(vec![0; SMALL_REQUEST]);
        let large = || Bytes::from(vec![0; SMALL_REQUEST + 1]);
        assert!((0..MAILBOX).all(|_| post(&tx, large())));
        assert!(!post(&tx, large()));
        assert!((MAILBOX..SMALL_MAILBOX).all(|_| post(&tx, small())));
        assert!(!post(&tx, small()));
        rx.recv().await.unwrap();
        assert!(!post(&tx, large()));
        assert!(post(&tx, small()));
        // A worker that has ended reports its own reason.
        drop(rx);
        assert!(post(&tx, small()));
    }

    #[test]
    fn repeated_rows_shrink_and_each_delivery_decodes_on_its_own() {
        let mut first = crate::protocol::FirstMessage {
            seq: 1,
            sub_id: 1,
            request_id: 1,
            positions: Default::default(),
            dictionaries: Default::default(),
            rows: vec![],
            support_rows: vec![],
            changes: None,
        };
        for i in 0..500u32 {
            first.rows.extend_from_slice(&i.to_le_bytes());
            first.rows.extend_from_slice(&[37; 128]);
        }
        let bytes = ServerMessage::First(first).encode().unwrap();
        let packet = compress_delivery(bytes.clone());
        assert!(packet.len() < bytes.len() / 10);
        assert_eq!(packet[0], 0);
        assert_eq!(packet[1..5], (bytes.len() as u32).to_le_bytes());
        assert_eq!(
            miniz_oxide::inflate::decompress_to_vec_zlib(&packet[5..]).unwrap(),
            bytes
        );
        assert_eq!(compress_delivery(vec![1, 2, 3]), [1, 2, 3]);
    }

    #[test]
    fn a_proof_is_refused_as_unavailable_only_when_it_is_late() {
        let signer = SigningKey::from_seed(&[2; 32]);
        let reason = |lifetime, forged: bool| {
            let auth = Auth::new(SigningKey::from_seed(&[1; 32]), Default::default())
                .unwrap()
                .with_challenge_limits(lifetime, 1);
            let challenge = auth.challenge().unwrap();
            let nonce = if forged { [0; 16] } else { challenge.nonce };
            let open = Control::Open(session::Open {
                kind: ClientKind::Row,
                understands: vec!["base".into()],
                requires: vec![],
                client_nonce: [3; 16],
                keys: vec![],
                signing_key: signer.public_key().to_vec(),
                signature: crate::lifecycle::open_proof(
                    &signer,
                    &nonce,
                    auth.identity(),
                    "localhost",
                )
                .unwrap(),
                chain: vec![],
                scope: None,
                client: None,
            });
            let bytes = open.encode().unwrap();
            let mut keys = Keys::default();
            match authenticate(&auth, "localhost", &challenge, &bytes, &mut keys) {
                Ok(_) => None,
                Err(refusal) => Some(*refusal),
            }
        };
        let minute = Duration::from_secs(60);
        assert_eq!(reason(minute, false), None);
        assert_eq!(
            reason(minute, true),
            Some(refuse(Refused::Authentication, vec![]))
        );
        assert_eq!(
            reason(Duration::ZERO, false),
            Some(refuse(Refused::Unavailable, vec![]))
        );
    }

    #[test]
    fn an_editor_with_the_longest_address_can_open_in_a_small_request() {
        use commonfabric_core_abi::collaborative::{Action, Editor, Occurrence, Request, Step};
        let step = Step {
            template: 1,
            row: [2; 32],
            slot: 3,
        };
        let at = |steps| Occurrence {
            space: [4; 32],
            instance: [5; 32],
            path: vec![step; steps],
            plan: [6; 32],
            template: 7,
            row: Some([8; 32]),
            mount: 9,
        };
        let open = |steps| {
            let editor = Editor {
                sub_id: 1,
                view: 2,
                hole: 3,
                at: Some(at(steps)),
            };
            let event = Some(vec![1; 32]);
            let action = Action::Resume { base: 1, event };
            Request { editor, action }.encode()
        };
        let longest = open(32).unwrap();
        assert!(Request::decode(&longest).is_some());
        assert!(open(33).is_none());
        let route = Route {
            session: u16::MAX.into(),
            ..Default::default()
        };
        assert!(route.attach(longest).unwrap().len() <= SMALL_REQUEST);
    }

    #[test]
    fn only_signed_descriptions_need_room_for_the_space_key() {
        let key = SigningKey::from_seed(&[7; 32]);
        let mut bytes = vec![0; 22];
        let start = bytes.len();
        append_field(&mut bytes, 16, key.public_key());
        assert_eq!(description_suffix_bytes(true), bytes.len() - start);
        assert_eq!(description_suffix_bytes(false), 0);
    }

    #[test]
    fn resolve_matches_normalized_authorities() {
        let space = crate::auth::did(&SigningKey::from_seed(&[7; 32]).did().digest());
        let decode_resolve = |addr: &str, host_authority: &str| {
            let bytes = Resolve {
                request_id: 1,
                address: addr.to_owned(),
            }
            .encode()
            .unwrap();
            match request(&bytes, host_authority)
                .ok()
                .flatten()
                .expect("decoded Resolve")
                .0
            {
                Request::Resolve(_, parsed) => parsed,
                _ => panic!("expected Request::Resolve"),
            }
        };

        // Portless canonical address resolves on `:443` and portless hosts, and
        // configured authority case is normalized.
        assert!(
            decode_resolve(&format!("cf://example.com/{space}"), "example.com:443").is_some(),
            "portless address must resolve against a :443 configured authority"
        );
        assert!(
            decode_resolve(&format!("cf://example.com/{space}"), "EXAMPLE.COM:443").is_some(),
            "canonical address must resolve against case-variant :443 authority"
        );
        assert!(
            decode_resolve(&format!("cf://example.com/{space}"), "example.com").is_some(),
            "portless address must resolve against a portless configured authority"
        );
        assert!(
            decode_resolve(
                &format!("cf://example.com:8443/{space}"),
                "EXAMPLE.COM:8443"
            )
            .is_some(),
            "non-443 address must resolve against matching host:port authority"
        );
        // Non-443 ports and different hosts must still be rejected.
        assert!(
            decode_resolve(&format!("cf://example.com:8443/{space}"), "example.com:443").is_none(),
            "different port must not resolve"
        );
        assert!(
            decode_resolve(&format!("cf://other.example/{space}"), "example.com:443").is_none(),
            "different host must not resolve"
        );
    }
}
