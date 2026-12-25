//! Each space writer serializes admission, commit and publication. Outbound
//! queues preserve that order across sockets, including a principal's own event.

use crate::session::DeliveryOrigin;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

use crate::{lifecycle::chain::Verified, protocol::call};
use commonfabric_core_abi::{
    administration::Options,
    outcome_query::{OutcomeQuery, Settled},
    resolve::ResolvedMessage,
    space::{CreateResult, Created, reviewed_verb},
};
use commonfabric_core_exec::space_instance::{BranchView, Role, SPACE_VERBS, Session, SpaceVerbId};
use futures_util::future::BoxFuture;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

use super::{
    SpaceId,
    application::RuleRetry,
    catalog::{PendingRule, RuleCut},
    create::{Live, Shared, SpaceSlot, Turn},
    left::Left,
    outside::{self, Found, Outside, Step},
    views::{self, Demand, target_of},
};
use crate::{
    HostResult,
    exec_core::Retry,
    http::socket::Request,
    interconnect::{GateRefusal, WritePermit},
    protocol::{
        ClientMessage, Dictionaries, EventMessage, EventOutcome, FirstMessage, FrameMessage,
        ReasonClass, Refusal, ServerMessage, SubscriptionDelta, Unsupported, with_generation,
    },
    queue::{FrameDelivery, Limits},
};

mod runs;
use runs::{Attempt, Place, Runs};

type Packet = (Vec<u8>, OwnedSemaphorePermit);
type Scheduled = (Option<tokio::time::Instant>, Packet);
type StagedFrame = (Vec<u8>, bool);

struct ActiveStage {
    id: u64,
    frames: Vec<StagedFrame>,
}

#[derive(Default)]
struct PeerStages {
    next_id: u64,
    spaces: BTreeMap<SpaceId, Vec<ActiveStage>>,
}

/// The socket selects against other work. Retain a pending packet across
/// canceled receives so a later reply cannot overtake a tick-shaped delta.
pub(crate) struct DeliveryQueue {
    receiver: mpsc::Receiver<Scheduled>,
    pending: Option<Scheduled>,
}

impl DeliveryQueue {
    pub(crate) async fn recv(&mut self) -> Option<Packet> {
        if self.pending.is_none() {
            self.pending = self.receiver.recv().await;
        }
        if let Some((Some(at), _)) = &self.pending {
            tokio::time::sleep_until(*at).await;
        }
        self.pending.take().map(|(_, packet)| packet)
    }

    #[cfg(test)]
    pub(super) fn scheduled_frame(&mut self) -> HostResult<(bool, FrameMessage)> {
        let (deadline, (bytes, _permit)) = self.receiver.try_recv()?;
        Ok((deadline.is_some(), FrameMessage::decode_batch(&bytes)?.0))
    }

    // Shutdown drains policy refusals and discards all queued views.
    pub(crate) fn try_recv(&mut self) -> Result<Packet, mpsc::error::TryRecvError> {
        self.pending
            .take()
            .map(Ok)
            .unwrap_or_else(|| self.receiver.try_recv())
            .map(|(_, packet)| packet)
    }
}

fn next_frame(now: tokio::time::Instant) -> tokio::time::Instant {
    static START: std::sync::OnceLock<tokio::time::Instant> = std::sync::OnceLock::new();
    let start = *START.get_or_init(|| now);
    let ticks = now.saturating_duration_since(start).as_millis() as u64 / 16;
    start + std::time::Duration::from_millis((ticks + 1) * 16)
}

/// How a wave's refresh of one space ended.
enum Refreshed {
    Done,
    /// Why the refresh failed.
    Failed(String),
    /// A space that the refresh needs is fenced, or was while it ran.
    Fenced,
    /// The gate reports `GateClosed { current: None }` for a space that is
    /// neither locally held nor opening/recovering on this host (already
    /// departed); settle its queued cut instead of waiting forever.
    Departed,
    /// The gate refused a space the refresh needs; carries the refused space,
    /// whether it was still locally known/moving when refused, and the
    /// notification for the gate's next change on that space.
    Refused {
        space: SpaceId,
        was_known: bool,
        changed: BoxFuture<'static, ()>,
    },
}

struct Description {
    space: SpaceId,
    instance: SpaceId,
    role: Role,
    head: (u64, u64),
    value: commonfabric_core_abi::describe::Described,
}

/// The relay replaces all subscriptions for a session and space together.
#[derive(Default)]
pub(super) struct PresenceReads {
    pub engine: crate::presence::dispatch::Reads,
    directory: crate::presence::dispatch::Reads,
}

pub(crate) struct Peer {
    parking: std::sync::OnceLock<std::sync::mpsc::SyncSender<()>>,
    description: Mutex<Option<Description>>,
    creation_reviews: Mutex<Vec<commonfabric_core_store::space::ReviewNonce>>,
    pub(super) id: SpaceId,
    pub engine: bool,
    router_identity: std::sync::OnceLock<Option<String>>,
    /// What proves this session's viewer to other servers. It is dropped with
    /// the session, after which nothing here may use it.
    evidence: std::sync::OnceLock<Arc<commonfabric_core_abi::peer::ForwardedSession>>,
    pub(super) authority: commonfabric_core_address::Authority,
    pub limits: Limits,
    pub session: Session,
    /// Whether the server holds this session itself ([`Self::detached`]).
    pub(super) detached: bool,
    pub(super) columns: Arc<Mutex<super::application::SessionColumns>>,
    pub(super) reviews: Mutex<BTreeMap<String, super::gesture::ReviewNonce>>,
    resolved: Mutex<crate::resolve::SessionIds>,
    retries: Mutex<std::collections::BTreeSet<Retry>>,
    repeats: Mutex<BTreeMap<SpaceId, Repeat>>,
    pub(super) ids: Mutex<crate::resolve::SessionIds>,
    pub verified: Verified,
    pub(super) registry: crate::lifecycle::Sessions,
    /// Set by the transport when it dispatches negotiated presence messages.
    pub(crate) presence: std::sync::OnceLock<crate::presence::dispatch::Relay>,
    presence_reads: Mutex<BTreeMap<SpaceId, PresenceReads>>,
    token: [u8; 32],
    pub closed: CancellationToken,
    output: mpsc::Sender<Scheduled>,
    staged: Mutex<PeerStages>,
    capacity: Arc<Semaphore>,
    pub(super) subs: Mutex<BTreeMap<u32, Vec<u8>>>,
    /// The instances and views with a timer for events that a read caused.
    held_reads: Mutex<std::collections::BTreeSet<(SpaceId, u32)>>,
    pub(super) rooms:
        Mutex<std::collections::BTreeSet<commonfabric_core_abi::collaborative::Editor>>,
    /// How many refused events the session has logged. The streams of a
    /// routed session share one count.
    refusals_logged: std::sync::OnceLock<Arc<AtomicUsize>>,
}

pub(super) fn needs_person(verb: SpaceVerbId) -> bool {
    reviewed_verb(verb as u32).is_some()
        || matches!(
            verb,
            SpaceVerbId::Grant
                | SpaceVerbId::Revoke
                | SpaceVerbId::Delete
                | SpaceVerbId::Leave
                | SpaceVerbId::Recover
                | SpaceVerbId::Invite
                | SpaceVerbId::Withdraw
                | SpaceVerbId::RecordDelegation
                | SpaceVerbId::RevokeDelegation
                | SpaceVerbId::Redeem
        )
}

impl Drop for Peer {
    fn drop(&mut self) {
        if let Some(signal) = self.parking.get() {
            let _ = signal.try_send(());
        }
    }
}

/// A queued event that its session has to send again, because it was answered
/// `busy`.
struct Repeat {
    event: Vec<u8>,
    /// The event's place among those of the space's queue. Earlier ones that
    /// still wait there go on. Zero if none can.
    order: u64,
    /// When the session's later events stop waiting for it.
    until: std::time::Instant,
}

impl Repeat {
    /// Bounds the wait for a client that does not send the event again.
    /// A test sends the event again at its own pace.
    const WAIT: std::time::Duration =
        std::time::Duration::from_secs(if cfg!(test) { 60 } else { 5 });
}

#[derive(Default)]
struct Release {
    origin: DeliveryOrigin,
    seals: BTreeSet<BurstKey>,
}

impl Peer {
    /// The space `request` acts on, finding a subscription's in this
    /// session's own subscriptions, or `None` if it names none.
    pub(crate) fn space_of(&self, request: &Request) -> Option<Vec<u8>> {
        request.space(&self.subs.lock().expect("session subscriptions"))
    }

    /// The space whose writer serves `request`: the one it creates, or the
    /// one it acts on.
    pub(crate) fn target(&self, request: &Request) -> Option<SpaceId> {
        match request {
            Request::Create(m) => Some(m.genesis.space_id),
            _ => self.space_of(request)?.try_into().ok(),
        }
    }

    pub fn channel(
        identity: (SpaceId, commonfabric_core_address::Authority),
        engine: bool,
        limits: Limits,
        session: Session,
        verified: Verified,
        registry: crate::lifecycle::Sessions,
        token: [u8; 32],
    ) -> (Arc<Self>, DeliveryQueue) {
        let (output, receiver) = mpsc::channel(Limits::default().max_outbound_messages);
        (
            Arc::new(Self {
                parking: Default::default(),
                description: Default::default(),
                id: identity.0,
                authority: identity.1,
                engine,
                router_identity: std::sync::OnceLock::new(),
                evidence: std::sync::OnceLock::new(),
                limits,
                columns: Default::default(),
                detached: false,
                reviews: Mutex::default(),
                creation_reviews: Mutex::default(),
                resolved: Mutex::default(),
                retries: Mutex::default(),
                repeats: Mutex::default(),
                ids: Mutex::default(),
                session,
                verified,
                registry,
                presence: Default::default(),
                presence_reads: Default::default(),
                token,
                output,
                staged: Mutex::default(),
                capacity: Arc::new(Semaphore::new(Limits::default().max_outbound_bytes)),
                closed: CancellationToken::new(),
                subs: Mutex::default(),
                held_reads: Mutex::default(),
                rooms: Mutex::default(),
                refusals_logged: Default::default(),
            }),
            DeliveryQueue {
                receiver,
                pending: None,
            },
        )
    }

    /// The server's own session for `principal`. A rule uses it to load what it
    /// reads as the instance's creator (VIEW-90). A call from another space uses
    /// it to act as its person (XSPACE-70). Nothing is sent to it.
    pub(super) fn detached(principal: PrincipalId) -> HostResult<Arc<Self>> {
        let (registry, verified, token) = crate::lifecycle::Sessions::detached(principal)?;
        let authority = commonfabric_core_address::Authority::new("localhost", None)
            .map_err(|_| "Invalid authority of a detached session")?;
        let session = Session {
            principal,
            session_signing_key: principal.0,
            acts_for: false,
        };
        let identity = (token, authority);
        let limits = Limits::default();
        let (mut peer, _) =
            Self::channel(identity, false, limits, session, verified, registry, token);
        Arc::get_mut(&mut peer).ok_or("Shared session")?.detached = true;
        Ok(peer)
    }

    /// Keeps the other delivery path's grants when one subscription set changes.
    pub(super) fn update_presence(&self, space: SpaceId, update: impl FnOnce(&mut PresenceReads)) {
        let Some(relay) = self.presence.get() else {
            return;
        };
        let mut spaces = self.presence_reads.lock().unwrap();
        let reads = spaces.entry(space).or_default();
        let was_empty = reads.engine.is_empty() && reads.directory.is_empty();
        update(reads);
        if reads.engine.is_empty() && reads.directory.is_empty() {
            spaces.remove(&space);
            if !was_empty {
                relay.replace(self.id, space, Default::default());
            }
            return;
        }
        let mut combined = reads.engine.clone();
        combined.extend(reads.directory.clone());
        relay.replace(self.id, space, combined);
    }

    pub(super) fn uses_home(&self, id: SpaceId) -> bool {
        self.session.principal.0 == id || self.verified.read_home().is_some_and(|p| p.0 == id)
    }

    pub(super) fn reader(
        &self,
        live: &Live,
    ) -> Option<commonfabric_core_store::events::PrincipalId> {
        if !self.active() {
            return None;
        }
        let person = self.verified.reader(&live.core.space_id())?;
        (live.core.role(person)?.can_read()
            && self
                .verified
                .admits_read_space(&commonfabric_core_exec::roles::SpaceRoles::new(
                    live.core.store().members(),
                )))
        .then_some(person)
    }

    /// The role under which the session itself is sent data of the space.
    /// A bound below the space's readers leaves none (IDENT-17). It does not
    /// limit [`Self::access`], since a write only moves data upward.
    pub(super) fn direct_read(&self, live: &Live) -> Option<Role> {
        self.access(live).filter(|_| {
            self.verified
                .admits_space(&commonfabric_core_exec::roles::SpaceRoles::new(
                    live.core.store().members(),
                ))
        })
    }

    pub(super) fn read_access(&self, live: &Live) -> Option<Role> {
        self.direct_read(live)
            .max(self.reader(live).map(|_| Role::Reader))
    }

    pub(super) fn authenticated(&self) -> bool {
        self.registry.principal(&self.token)
            == Some(PrincipalId(self.verified.principal().digest()))
    }

    pub(super) fn direct(&self) -> bool {
        self.authenticated()
            && !self.session.acts_for
            && self.verified.unrestricted()
            && self.verified.chain().is_empty()
            && !self.verified.has_read_grant()
            && self.verified.write_bound().is_none()
            && self.verified.live(crate::lifecycle::now()).is_ok()
    }

    /// Registry lookup rechecks session expiry and the liveness of every
    /// grant and delegation, including revocations while staging an update.
    pub(super) fn active(&self) -> bool {
        self.registry.principal(&self.token).is_some()
    }

    pub(super) fn accepts_demand(&self) -> bool {
        !self.closed.is_cancelled() && !self.output.is_closed() && self.active()
    }

    pub(super) fn access(&self, live: &Live) -> Option<Role> {
        self.registry.principal(&self.token)?;
        if !self.verified.covers(&live.core.space_id()) {
            return None;
        }
        Some(
            live.core
                .role(self.session.principal)?
                .min(self.verified.cap()),
        )
    }

    /// Why this session may not do an act that needs the role `required`. A
    /// session that is sent nothing of the space learns nothing (DATA-61).
    pub(super) fn missing_role(&self, live: &Live, required: Role) -> ReasonClass {
        if self.registry.principal(&self.token).is_none() {
            return ReasonClass::ENDED;
        }
        match live.core.role(self.session.principal) {
            Some(role) if self.direct_read(live).is_some_and(Role::can_read) => {
                if role < required {
                    ReasonClass::Role(required)
                } else {
                    ReasonClass::SCOPE
                }
            }
            _ => ReasonClass::NotFound,
        }
    }

    pub(super) fn permits_save(&self) -> bool {
        !self.verified.bounded() && self.verified.permits(views::LINEAGE.0, "save")
    }

    pub(super) fn permits_follow(
        &self,
        name: &str,
        verb: commonfabric_core_exec::space_instance::following::Verb,
    ) -> bool {
        self.verified.permits(views::LINEAGE.0, name)
            && (!self.session.acts_for || verb as u32 >= 25)
    }

    pub(super) fn permits(&self, verb: SpaceVerbId) -> bool {
        let Some((name, _)) = SPACE_VERBS.iter().find(|(_, v)| *v == verb) else {
            return false;
        };
        self.verified.permits(views::LINEAGE.0, name)
            && (self.verified.owner_metadata() || matches!(verb, SpaceVerbId::Leave))
            && !(self.session.acts_for && needs_person(verb))
    }

    /// LABEL-54. A UI can receive the changes from a UI commit as soon
    /// as they are ready. Service subscribers retain the periodic schedule.
    pub(super) fn wait_for_tick(&self, frame: &FrameMessage, origin: DeliveryOrigin) -> bool {
        if frame.deltas.is_empty() {
            return false;
        }
        origin != DeliveryOrigin::Gesture
            || !self.engine
            || self.session.acts_for
            || !self.verified.unrestricted()
    }

    pub(super) fn send(&self, bytes: Vec<u8>) {
        self.enqueue(bytes, false)
    }

    pub(super) fn send_for(&self, space: SpaceId, bytes: Vec<u8>) {
        self.enqueue_for(Some(space), bytes, false)
    }

    pub(super) fn enqueue(&self, bytes: Vec<u8>, wait_for_tick: bool) {
        self.enqueue_for(None, bytes, wait_for_tick)
    }

    pub(super) fn enqueue_for(&self, space: Option<SpaceId>, bytes: Vec<u8>, wait_for_tick: bool) {
        if let Some(space) = space {
            let mut stages = self.staged.lock().unwrap();
            if let Some(active) = stages
                .spaces
                .get_mut(&space)
                .and_then(|stack| stack.last_mut())
            {
                active.frames.push((bytes, wait_for_tick));
                return;
            }
        }
        self.enqueue_now(bytes, wait_for_tick);
    }

    fn enqueue_now(&self, bytes: Vec<u8>, wait_for_tick: bool) {
        let at = wait_for_tick.then(|| next_frame(tokio::time::Instant::now()));
        let Ok(permit) = self
            .capacity
            .clone()
            .try_acquire_many_owned(bytes.len() as u32)
        else {
            self.closed.cancel();
            return;
        };
        if self.output.try_send((at, (bytes, permit))).is_err() {
            self.closed.cancel();
        }
    }

    pub(super) fn refuse(&self, request: &Request) {
        self.refuse_with(request, Refusal::NotFound);
    }

    pub(crate) fn mark_routed(&self, router_identity: Option<String>) {
        let _ = self.router_identity.set(router_identity);
    }

    /// Keeps `evidence` for as long as this session, and lends it to `remote`
    /// for this viewer's reads. Called before the session dispatches anything.
    pub(crate) fn lend(
        &self,
        remote: &dyn super::remote::RemoteView,
        evidence: commonfabric_core_abi::peer::ForwardedSession,
    ) {
        if let Ok(authority) = self.verified.read_authority() {
            let evidence = self.evidence.get_or_init(|| Arc::new(evidence));
            remote.admit(self.session.principal, authority, evidence);
        }
    }

    /// Replaces this session's identifiers with those of the routed session
    /// it belongs to. Called before the session dispatches anything.
    pub(crate) fn share_ids(&self, ids: crate::resolve::SessionIds) {
        let _ = self.refusals_logged.set(ids.refusals_logged());
        *self.ids.lock().unwrap() = ids;
    }

    /// Logs the reason class of each refused event in `frame`.
    pub(super) fn log_refusals(&self, space: &SpaceId, frame: &FrameMessage) {
        use crate::protocol::Outcome;
        for reply in &frame.replies {
            let reason = match &reply.kind {
                Outcome::Refused { reason } | Outcome::Rejected { reason } => reason,
                Outcome::Receipt(receipt) => match &receipt.disposition {
                    call::Disposition::Refused { reason } => reason,
                    _ => continue,
                },
                _ => continue,
            };
            self.log_refusal(space, reason.class());
        }
    }

    /// Logs that `space` refused an event, giving the reason class alone:
    /// neither the event, its target nor its sender. The client controls how
    /// often this happens, so each session logs a bounded number.
    fn log_refusal(&self, space: &SpaceId, reason: ReasonClass) {
        const MAX_LOGGED: usize = 32;
        let logged = self
            .refusals_logged
            .get_or_init(Default::default)
            .fetch_add(1, Ordering::Relaxed);
        if logged >= MAX_LOGGED {
            return;
        }
        let router = match self.router_identity.get() {
            Some(router) => format!("router={} ", router.as_deref().unwrap_or("unknown")),
            None => String::new(),
        };
        let last = if logged + 1 == MAX_LOGGED {
            " (the session's later refusals are not logged)"
        } else {
            ""
        };
        crate::auth::log_error(
            "Refused event",
            format!(
                "{router}space={} reason={}{last}",
                crate::auth::redacted_space(space),
                reason.name()
            ),
        );
    }

    pub(super) fn is_routed(&self) -> bool {
        self.router_identity.get().is_some()
    }

    /// The authenticated router identity (e.g. mTLS certificate CN) for a
    /// routed session, if any.
    pub(crate) fn router_identity(&self) -> Option<&str> {
        self.router_identity.get().and_then(Option::as_deref)
    }

    /// Makes the later events of this session in `space` wait until it sends
    /// `event` again, so that they keep their order (SERVER-21). An event that
    /// did not come from the queue does not return through it.
    pub(super) fn await_repeat(&self, admission: &Admission, space: SpaceId, event: &[u8]) {
        if admission.aside.is_some() {
            self.await_repeat_at(space, event, 0);
        }
    }

    /// Makes the events after place `order` wait until `event` comes again. If
    /// they wait for an earlier event already, it stays that one. An event that
    /// came again and has to wait once more keeps its first place.
    fn await_repeat_at(&self, space: SpaceId, event: &[u8], mut order: u64) {
        let now = std::time::Instant::now();
        let mut repeats = self.repeats.lock().unwrap();
        repeats.retain(|_, repeat| now < repeat.until);
        if let Some(repeat) = repeats.get(&space) {
            if repeat.event == event {
                order = order.min(repeat.order);
            } else if repeat.order < order {
                return;
            }
        }
        let repeat = Repeat {
            event: event.to_vec(),
            order,
            until: now + Repeat::WAIT,
        };
        repeats.insert(space, repeat);
    }

    /// Whether `event` at place `order` has to wait for an earlier event of
    /// this session.
    fn awaits_repeat(&self, space: SpaceId, event: &[u8], order: u64) -> bool {
        let mut repeats = self.repeats.lock().unwrap();
        let Some(repeat) = repeats.get(&space) else {
            return false;
        };
        if repeat.event == event || std::time::Instant::now() >= repeat.until {
            repeats.remove(&space);
            return false;
        }
        repeat.order < order
    }

    /// Answers a post-commit gate refusal without acknowledging `Committed`:
    /// a routed stream ends with the refusal, while a direct session receives
    /// a retryable `Busy` reply.
    pub(super) fn refuse_permit(
        &self,
        request: &Request,
        refusal: crate::interconnect::GateRefusal,
    ) -> HostResult<()> {
        if self.is_routed() {
            Err(refusal.into())
        } else {
            self.defer(request);
            Ok(())
        }
    }

    /// Answers a request the gate refused, which ran nothing: its sender may
    /// retry it here or find the space's other host. An outcome query learns
    /// nothing about the event, rather than that the event is absent.
    pub(crate) fn defer(&self, request: &Request) {
        self.defer_for(request, self.limits.retry_after_ms);
    }

    /// Answers a request that ran nothing because its space is unavailable,
    /// and says when to repeat it.
    fn defer_for(&self, request: &Request, retry_after_ms: u32) {
        let refusal = |request_id| {
            self.send(
                ServerMessage::Refusal(crate::protocol::RefusalMessage {
                    seq: 1,
                    sub_id: 0,
                    request_id,
                    reason: Refusal::Busy { retry_after_ms },
                })
                .encode()
                .expect("bounded busy refusal"),
            )
        };
        match request {
            Request::View(
                ClientMessage::Event(EventMessage {
                    client_event_id, ..
                })
                | ClientMessage::DesignateRoot {
                    client_event_id, ..
                },
                _,
            ) => {
                let mut f = frame();
                f.outcomes.push(EventOutcome {
                    client_event_id: client_event_id.clone(),
                    kind: crate::protocol::Outcome::Busy { retry_after_ms },
                });
                self.send(
                    ServerMessage::Frame(f)
                        .encode()
                        .expect("bounded busy outcome"),
                );
            }
            Request::Create(m) => self.send(
                Created {
                    seq: 1,
                    request_id: m.request_id,
                    result: CreateResult::Busy { retry_after_ms },
                }
                .encode()
                .expect("bounded busy creation"),
            ),
            Request::Source(commonfabric_core_abi::source::SourceMessage::SavePattern {
                request_id,
                ..
            }) => self.send(
                commonfabric_core_abi::source::SourceMessage::SavePatternResult {
                    seq: 1,
                    request_id: *request_id,
                    result: commonfabric_core_abi::source::SaveResult::Busy { retry_after_ms },
                    outcome: None,
                }
                .encode()
                .expect("bounded busy save"),
            ),
            Request::Outcome(OutcomeQuery { request_id, .. })
            | Request::Describe(crate::protocol::Describe { request_id, .. })
            | Request::Source(commonfabric_core_abi::source::SourceMessage::FetchSource {
                request_id,
                ..
            }) => refusal(*request_id),
            Request::Review(m) | Request::PatternReview(m, ..) => refusal(m.request_id),
            Request::CreationReview(m) => refusal(m.request_id),
            Request::Resolve(m, _) => self.send(
                commonfabric_core_abi::resolve::ResolvedMessage {
                    seq: 1,
                    request_id: m.request_id,
                    result: commonfabric_core_abi::resolve::Resolved::Unavailable {
                        retry_after_ms,
                    },
                }
                .encode()
                .expect("bounded unavailable resolution"),
            ),
            _ => self.busy_for(request, retry_after_ms),
        }
    }

    fn busy(&self, request: &Request) {
        self.busy_for(request, self.limits.retry_after_ms);
    }

    fn busy_for(&self, request: &Request, retry_after_ms: u32) {
        self.refuse_with(request, Refusal::Busy { retry_after_ms });
    }

    /// Answers a request to an instance whose plan the server cannot run.
    pub(super) fn refuse_unavailable(&self, request: &Request) {
        let Request::View(ClientMessage::Event(m), _) = request else {
            return self.refuse_with(request, Refusal::Unavailable);
        };
        let mut f = frame();
        f.outcomes.push(EventOutcome {
            client_event_id: m.client_event_id.clone(),
            kind: crate::queue::rejected(crate::protocol::ReasonClass::Unavailable),
        });
        if let Ok(space) = m.space.as_slice().try_into() {
            self.log_refusal(&space, crate::protocol::ReasonClass::Unavailable);
        }
        self.send(
            ServerMessage::Frame(f)
                .encode()
                .expect("bounded unavailable outcome"),
        );
    }

    /// Refuses a read, naming the bound it reached where one is given.
    pub(super) fn refuse_bound(
        &self,
        request: &Request,
        bound: Option<(crate::protocol::call::Limit, u64)>,
    ) {
        self.refuse_with(
            request,
            match bound {
                Some((limit, value)) => Refusal::Limit { limit, value },
                None => Refusal::NotFound,
            },
        );
    }

    fn refuse_with(&self, request: &Request, reason: Refusal) {
        let denial = match request {
            Request::View(ClientMessage::Subscribe(m), _) => Some((m.sub_id, m.request_id)),
            Request::View(ClientMessage::Window(m), _) => Some((m.sub_id, m.request_id)),
            Request::Describe(m) if reason == Refusal::Unavailable => Some((0, m.request_id)),
            _ => None,
        };
        if let Some((sub_id, request_id)) = denial {
            self.send(
                ServerMessage::Refusal(crate::protocol::RefusalMessage {
                    seq: 1,
                    sub_id,
                    request_id,
                    reason,
                })
                .encode()
                .expect("bounded subscription refusal"),
            );
        } else if let Some(bytes) = request.refused() {
            // The refusal of an event always says it was not found.
            if let Request::View(ClientMessage::Event(m), _) = request
                && let Ok(space) = m.space.as_slice().try_into()
            {
                self.log_refusal(&space, ReasonClass::NotFound);
            }
            self.send(bytes);
        }
    }
}

/// A queued event did not run, because its session ended first. The session
/// knows why it ended and what its client may still learn.
#[derive(Debug)]
pub(crate) struct SessionEnded;

impl std::fmt::Display for SessionEnded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Session ended")
    }
}

impl std::error::Error for SessionEnded {}

pub(super) type Watchers = BTreeMap<SpaceId, BTreeMap<(SpaceId, SpaceId), Weak<Peer>>>;

pub(super) struct Subscriber {
    pub(super) peer: Weak<Peer>,
    pub(super) demands: BTreeMap<u32, Demand>,
}

impl Subscriber {
    /// Rebuilds room grants from the browser images admitted for this peer.
    fn refresh_presence(&self, space: SpaceId, peer: &Peer) {
        if peer.presence.get().is_none() {
            return;
        }
        let mut directory = crate::presence::dispatch::Reads::new();
        for (&sub, demand) in &self.demands {
            if let Some(read) = &demand.application
                && !read.deferred
                && let Some(rooms) = &read.presence
                && !rooms.is_empty()
            {
                directory.insert(sub, rooms.clone());
            }
        }
        peer.update_presence(space, |reads| reads.directory = directory);
    }
}

impl Drop for Subscriber {
    fn drop(&mut self) {
        // Losing a live demand requires the socket to subscribe again.
        if !self.demands.is_empty()
            && let Some(peer) = self.peer.upgrade()
        {
            peer.closed.cancel();
        }
    }
}

pub(super) fn frame() -> FrameMessage {
    FrameMessage {
        seq: 1,
        dictionaries: Dictionaries {
            plans: vec![0; 4],
            ..Default::default()
        },
        ..Default::default()
    }
}

use crate::lifecycle::live_root::{Change, Projection, Window};
use crate::protocol::{LiveChange, LiveKind};
use commonfabric_core_protocol::interaction::Opening;

type BurstKey = (SpaceId, [u8; 16]);

struct ActiveEdit {
    key: BurstKey,
    writer: Weak<Peer>,
    role: Option<Role>,
    setter: Option<(super::application::Setter, OwnedSemaphorePermit)>,
    _message_bytes: OwnedSemaphorePermit,
    message: crate::protocol::EventMessage,
}

impl ActiveEdit {
    fn new(
        shared: &Shared,
        peer: &Arc<Peer>,
        key: BurstKey,
        message: &crate::protocol::EventMessage,
    ) -> Option<Self> {
        // Micro events have no owner, evidence, dependencies or session
        // values. Reserve their fixed storage and every cloned byte first.
        let bytes = size_of::<Self>()
            + message.space.len()
            + message.instance.len()
            + message.client_event_id.len()
            + message.arguments.len();
        let reservation = shared
            .preview_bytes
            .clone()
            .try_acquire_many_owned(bytes.try_into().ok()?)
            .ok()?;
        Some(Self {
            key,
            setter: None,
            role: None,
            writer: Arc::downgrade(peer),
            message: message.clone(),
            _message_bytes: reservation,
        })
    }
}

pub(super) struct Provisional {
    edits: Vec<ActiveEdit>,
    base: Option<Box<super::application::Preview>>,
    viewer_role: Option<Role>,
    window: Window,
}

impl super::application::Subscription {
    // Releasing the preview budget leaves the subscription's revision intact.
    fn keep_overlay(&mut self, mut overlay: Provisional) {
        self.provisional_rev = overlay.window.revision();
        if overlay.base.is_some() && !overlay.edits.is_empty() {
            overlay.edits.shrink_to_fit();
            self.overlay = Some(overlay);
        }
    }
}

impl Demand {
    fn suppress_unchanged(&mut self, live: &Live, peer: &Peer, sub: u32) -> bool {
        if self.application.is_none() {
            return self.unchanged;
        }
        let Some(read) = self.application.as_mut().filter(|read| read.unchanged) else {
            return false;
        };
        // A preview can expose a field that the confirmed output hides.
        // Keep the recipient's last announced positions while reprojecting.
        if let Some(mut overlay) = read.overlay.take() {
            let preview = overlay.project(live, peer, self, sub);
            if let Some(change) = overlay
                .update(preview)
                .and_then(|c| Provisional::change(sub, c))
            {
                peer.enqueue_live(live.core.space_id(), live, &[change]);
            }
            self.application.as_mut().unwrap().keep_overlay(overlay);
        }
        true
    }
}

impl Provisional {
    // Refresh the checked base and independent replacements together on
    // each edit and durable rebase. Expiration can remove any subset.
    fn refresh(
        &mut self,
        live: &Live,
        viewer: &Peer,
        read: &super::application::Subscription,
    ) -> Option<()> {
        // Return the old snapshot and replacements before competing for space.
        self.base = None;
        for edit in &mut self.edits {
            edit.setter = None;
        }
        let base = read.preview(live, viewer)?;
        self.viewer_role = viewer.read_access(live);
        let directory = live.application.directory.upgrade()?;
        for edit in &mut self.edits {
            let Some(writer) = edit.writer.upgrade() else {
                continue;
            };
            edit.role = writer.access(live);
            if let Some(setter) = live.speculative_setter(&writer, &edit.message, &directory.policy)
            {
                let reservation = directory
                    .preview_bytes
                    .clone()
                    .try_acquire_many_owned(setter.payload_bytes().try_into().ok()?)
                    .ok()?;
                edit.setter = Some((setter, reservation));
            }
        }
        self.edits.retain(|edit| edit.setter.is_some());
        if self.edits.is_empty() {
            return None;
        }
        self.base = Some(Box::new(base));
        Some(())
    }

    fn project(
        &mut self,
        live: &Live,
        viewer: &Peer,
        demand: &Demand,
        sub: u32,
    ) -> Option<Projection> {
        self.refresh(live, viewer, demand.application.as_ref()?)?;
        self.cached(live, viewer, demand, sub)
    }

    fn cached(&self, live: &Live, viewer: &Peer, demand: &Demand, sub: u32) -> Option<Projection> {
        let now = crate::lifecycle::now();
        if !self.viewer_role?.can_read()
            || viewer.read_access(live) != self.viewer_role
            || viewer.verified.live(now).is_err()
        {
            return None;
        }
        let mut setters = Vec::new();
        for edit in &self.edits {
            if let Some((setter, _)) = &edit.setter
                && let Some(writer) = edit.writer.upgrade()
                && writer.direct()
                && writer.access(live) == edit.role
                && edit.role.is_some_and(Role::can_write)
                && writer.ids.lock().unwrap().permits(&edit.message)
            {
                setters.push(setter);
            }
        }
        if setters.is_empty() {
            return None;
        }
        let rows = self
            .base
            .as_ref()?
            .render(live, viewer, demand, sub, &setters, now / 1000)?;
        Some(Projection {
            rows,
            spans: vec![],
        })
    }

    fn update(&mut self, preview: Option<Projection>) -> Option<Change> {
        match preview {
            Some(p) => self.window.apply_provisional(Some(p)),
            None => self.window.revert(None),
        }
    }

    fn change(sub_id: u32, change: Change) -> Option<LiveChange> {
        let (kind, positions, revision, delta) = match change {
            Change::Provisional(o) => (
                LiveKind::Provisional,
                o.base_positions,
                o.provisional_rev,
                o.projection.rows,
            ),
            Change::Sealed {
                positions,
                promoted_provisional_rev,
            } => (
                LiveKind::Sealed,
                positions,
                promoted_provisional_rev,
                vec![],
            ),
            Change::Reverted {
                base_positions,
                provisional_rev,
                ..
            } => (LiveKind::Reverted, base_positions, provisional_rev, vec![]),
            Change::Confirmed { .. } => return None,
        };
        Some(LiveChange {
            sub_id,
            kind,
            positions,
            revision,
            delta,
        })
    }
}

impl Peer {
    fn enqueue_live(&self, space: SpaceId, live: &Live, changes: &[LiveChange]) {
        if !changes.is_empty() {
            match frame().encode_live(live.generation, &[], changes) {
                Ok(bytes) => self.enqueue_for(Some(space), bytes, true),
                Err(_) => self.closed.cancel(),
            }
        }
    }

    pub(crate) fn mounted_spaces(&self) -> BTreeSet<SpaceId> {
        self.subs
            .lock()
            .unwrap()
            .values()
            .filter_map(|s| s.as_slice().try_into().ok())
            .collect()
    }
}

impl Shared {
    /// Holds the same space turn as a durable invocation. The staged row
    /// enters only a subscriber's private projection, never the store.
    pub(crate) fn micro(
        &self,
        mut turn: Turn,
        peer: &Arc<Peer>,
        o: &Opening,
        step: &[u8],
    ) -> Option<crate::protocol::EventMessage> {
        let space = turn.id;
        let live = turn.slot.live.as_mut()?;
        if o.target.instance == live.instance
            || o.created_at_ms > (1 << 53) - 1
            || !peer.active()
            || peer.closed.is_cancelled()
            || !live.subscribers.contains_key(&peer.id)
        {
            return None;
        }
        let message = crate::protocol::EventMessage {
            space: space.to_vec(),
            instance: o.target.instance.to_vec(),
            handler: o.target.handler,
            owning_row: o.target.owning_row.map(|r| r.to_vec()),
            arguments: step.to_vec(),
            plan: Some(o.plan_hash),
            client_event_id: o.burst_id.to_vec(),
            created_at_ms: o.created_at_ms as f64,
            evidence: None,
            dependencies: vec![],
            session_values: vec![],
        };
        live.speculative_setter(peer, &message, &self.policy)?;
        let mut subscribers = std::mem::take(&mut live.subscribers);
        for subscriber in subscribers.values_mut() {
            let Some(viewer) = subscriber.peer.upgrade() else {
                continue;
            };
            if !viewer.active() || !viewer.verified.live_edits {
                continue;
            }
            let mut changes = vec![];
            for (&sub, demand) in &mut subscriber.demands {
                let Some(read) = demand.application.as_mut() else {
                    continue;
                };
                if read.instance() != o.target.instance || demand.branch.is_some() {
                    continue;
                }
                let mut overlay = read.overlay.take().unwrap_or_else(|| Provisional {
                    edits: vec![],
                    base: None,
                    viewer_role: None,
                    window: Window::resume(
                        read.positions,
                        Projection {
                            rows: vec![],
                            spans: vec![],
                        },
                        read.provisional_rev,
                    ),
                });
                let key = (peer.id, o.burst_id);
                overlay.edits.retain(|edit| edit.key != key);
                overlay.base = None;
                let preview = ActiveEdit::new(self, peer, key, &message).and_then(|edit| {
                    overlay.edits.push(edit);
                    overlay.project(live, &viewer, demand, sub)
                });
                let change = overlay.update(preview);
                demand.application.as_mut().unwrap().keep_overlay(overlay);
                changes.extend(change.and_then(|c| Provisional::change(sub, c)));
            }
            viewer.enqueue_live(space, live, &changes);
        }
        live.subscribers = subscribers;
        Some(message)
    }

    pub(crate) async fn clear_micro(&self, space: SpaceId, peer: &Peer, burst: [u8; 16]) {
        let Ok(mut turn) = self.turn(space).await else {
            return;
        };
        let Some(live) = turn.slot.live.as_mut() else {
            return;
        };
        live.clear_edits(|key| key == (peer.id, burst));
    }
}

impl Live {
    pub(super) fn remove_subscriber(&mut self, id: SpaceId) {
        self.subscribers.remove(&id);
        self.clear_edits(|(writer, _)| writer == id);
    }

    fn prune_subscribers(&mut self) {
        let before = self.subscribers.len();
        self.subscribers.retain(|_, s| s.peer.strong_count() != 0);
        self.clear_departed(before);
    }

    fn clear_departed(&mut self, before: usize) {
        if self.subscribers.len() < before {
            let active: BTreeSet<_> = self.subscribers.keys().copied().collect();
            self.clear_edits(|(writer, _)| !active.contains(&writer));
        }
    }

    fn clear_edits(&mut self, remove: impl Fn(BurstKey) -> bool) {
        let mut subscribers = std::mem::take(&mut self.subscribers);
        for subscriber in subscribers.values_mut() {
            let Some(viewer) = subscriber.peer.upgrade() else {
                continue;
            };
            let mut changes = vec![];
            for (&sub, demand) in &mut subscriber.demands {
                let Some(mut p) = demand.application.as_mut().and_then(|r| r.overlay.take()) else {
                    continue;
                };
                let n = p.edits.len();
                p.edits.retain(|e| !remove(e.key));
                if p.edits.len() != n {
                    let preview = p.cached(self, &viewer, demand, sub);
                    changes.extend(p.update(preview).and_then(|c| Provisional::change(sub, c)));
                }
                demand.application.as_mut().unwrap().keep_overlay(p);
            }
            viewer.enqueue_live(self.core.space_id(), self, &changes);
        }
        self.subscribers = subscribers;
    }
}

/// Stands for the person who began a chain where no session can lend the chain
/// its authority. No key has this digest.
pub(super) const NOBODY: PrincipalId = PrincipalId([0; 32]);

// Only a live verified session can supply narrowed authority. Persist
// its identity and attribution, never a reusable credential.
#[derive(Clone, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub(super) struct RuleWriter {
    pub actor: PrincipalId,
    pub session: Option<SpaceId>,
    pub proof: Option<commonfabric_core_store::space::Provenance>,
}

impl RuleWriter {
    pub(super) fn new(actor: PrincipalId, peer: Option<&Peer>) -> Self {
        Self {
            actor,
            session: peer
                .filter(|p| {
                    !p.verified.unrestricted()
                        || !p.verified.chain().is_empty()
                        || p.verified.has_read_grant()
                })
                .map(|p| p.id),
            proof: peer.and_then(Peer::provenance),
        }
    }

    /// The writer of an act whose limited session has ended. No session has
    /// this ID, so none can lend its authority to the act.
    pub(super) fn ended(actor: PrincipalId) -> Self {
        Self {
            actor,
            session: Some(Self::ENDED),
            proof: None,
        }
    }

    const ENDED: SpaceId = [0; 32];

    /// The person for whom the answer to a request can continue the chain of this
    /// act: nobody, if the act has the limits of a session other than `peer`,
    /// which is then no longer open.
    pub(super) fn began(&self, peer: Option<&Peer>) -> PrincipalId {
        let open = |session| peer.is_some_and(|peer| peer.id == session && peer.active());
        match self.session.is_none_or(open) {
            true => self.actor,
            false => NOBODY,
        }
    }
}

/// How many rule firings lie between the act that started a chain and the state
/// of a space (VIEW-70).
#[derive(Default)]
pub(super) struct Chain {
    /// Up to the change whose rules the space evaluates now.
    cause: u32,
    /// Up to the last commit since the space was published.
    last: u32,
}

impl Chain {
    /// Records the commit of a rule's event.
    pub(super) fn fired(&mut self, depth: u32) {
        self.last = self.last.max(depth);
    }

    /// Records that other spaces continue the chain of the commits here, or that
    /// none does.
    fn published(&mut self) {
        self.last = self.cause;
    }
}

/// Keeps the chain of a space while the space evaluates its rules. The next act
/// there starts a chain of its own.
struct RunningChain<'a> {
    shared: &'a Shared,
    space: SpaceId,
}

impl<'a> RunningChain<'a> {
    fn start(shared: &'a Shared, space: SpaceId, cause: u32) -> Self {
        let chain = Chain { cause, last: cause };
        shared.chains.lock().unwrap().insert(space, chain);
        Self { shared, space }
    }
}

impl Drop for RunningChain<'_> {
    fn drop(&mut self) {
        self.shared.chains.lock().unwrap().remove(&self.space);
    }
}

#[derive(Clone)]
pub(super) struct RuleCause {
    writer: RuleWriter,
    peer: Option<Arc<Peer>>,
}

impl RuleCause {
    /// A cause whose writer has no session in the changed space.
    pub(super) fn detached(writer: RuleWriter) -> Self {
        Self { writer, peer: None }
    }

    pub(super) fn session(peer: &Arc<Peer>) -> Self {
        Self {
            writer: RuleWriter::new(peer.session.principal, Some(peer)),
            peer: Some(peer.clone()),
        }
    }
}

/// What caused the events that wait for their rule's allowance.
#[derive(Clone, Copy)]
pub(super) enum HeldBy {
    /// The commit whose scan has this ingress. The scan is stored.
    Commit(u64),
    /// A session's read of a call in the user scope.
    Read {
        instance: SpaceId,
        view: commonfabric_core_ir::plan::ViewId,
    },
}

impl HeldBy {
    /// Lets the next read of the view start a timer.
    fn release(self, session: &Weak<Peer>) {
        if let (Self::Read { instance, view }, Some(peer)) = (self, session.upgrade()) {
            peer.held_reads.lock().unwrap().remove(&(instance, view.0));
        }
    }
}

enum HeldRetry {
    Done,
    /// The space is in use elsewhere.
    Busy,
    At(u64),
}

fn retryable_wake(error: &(dyn std::error::Error + 'static)) -> bool {
    use commonfabric_core_store::binding::Error;
    use rusqlite::ErrorCode::{DatabaseBusy, DatabaseLocked};
    let sqlite = match error.downcast_ref::<Error>() {
        Some(Error::SpaceLocked | Error::CheckpointBusy) => return true,
        Some(Error::Sqlite(e)) => Some(e),
        _ => error.downcast_ref::<rusqlite::Error>(),
    };
    super::catchup::projection_busy(error)
        || matches!(
            sqlite.and_then(rusqlite::Error::sqlite_error_code),
            Some(DatabaseBusy | DatabaseLocked)
        )
}

#[derive(Default)]
pub(super) struct Waves {
    pub epoch: u64,
    pub reserved: BTreeMap<SpaceId, Arc<CancellationToken>>,
    /// The queued rules that a wave runs, retries later, or failed to run.
    owned: BTreeSet<i64>,
    /// The writer's session for each rule that a fenced space or a refused plan
    /// kept from running, to resume it while that session lasts.
    stalled: BTreeMap<i64, Weak<Peer>>,
    runs: Runs,
}

impl Waves {
    pub(super) fn reserve(
        &mut self,
        participants: &BTreeSet<SpaceId>,
        token: &Arc<CancellationToken>,
    ) -> Vec<Arc<CancellationToken>> {
        if !participants.is_empty() {
            self.epoch += 1;
        }
        participants
            .iter()
            .filter_map(|id| self.reserved.insert(*id, token.clone()))
            .collect()
    }

    /// Leaves `rule` in the durable queue for when its spaces reopen.
    fn stall(&mut self, rule: i64, peer: Option<&Arc<Peer>>) {
        self.owned.remove(&rule);
        self.stalled
            .insert(rule, peer.map(Arc::downgrade).unwrap_or_default());
    }
}

type Ranks = Vec<BTreeMap<SpaceId, BTreeSet<SpaceId>>>;

pub(super) struct EnginePublication {
    directory: Arc<Shared>,
    peer: Arc<Peer>,
}

impl EnginePublication {
    pub(super) fn publish(
        self,
        store: &commonfabric_core_store::binding::Store,
        id: SpaceId,
    ) -> HostResult<()> {
        let directory = self.directory;
        // A rule can have read this space for the first time after the intent
        // was stored and before the commit.
        let (ranks, targets) = directory.delivery_graph(id, true)?;
        let mounted = directory.rule_consumers(&ranks)?;
        let consumers = &mounted | &directory.catalog.watching_rules(id)?;
        // Queue order and reservation order must agree across overlapping waves.
        let mut waves = directory.waves.lock().unwrap();
        if let Some(cut) = super::restore::transfer_engine_intent(store, id, &directory.catalog)? {
            let writer = RuleWriter::new(self.peer.session.principal, Some(&self.peer));
            let position = (cut.generation, cut.position);
            directory
                .catalog
                .queue_rules(id, position, &writer, &consumers)?;
            let pending = directory.catalog.pending_rules(Some(cut))?;
            let peer = Some(self.peer);
            let pending = directory.start_runs(&mut waves, pending, &mounted, &peer);
            directory.start_wave(&mut waves, id, ranks, targets, pending, peer);
            directory
                .published
                .lock()
                .unwrap()
                .insert(id, (cut.generation, cut.position));
            directory.chains.lock().unwrap().remove(&id);
            drop(waves);
            directory.commits.committed(id);
            directory.push_watches(id);
            directory
                .cold
                .lock()
                .unwrap()
                .advanced(id, &directory.catalog)?;
        }
        Ok(())
    }
}

#[derive(Clone)]
struct RuleTurn {
    cause: PendingRule,
    peer: Option<Arc<Peer>>,
    current: bool,
    /// Whether the wave that evaluates the rules also refreshes the spaces that
    /// show this one.
    followed: bool,
    deferred: Arc<Mutex<BTreeMap<i64, RuleRetry>>>,
    #[cfg(test)]
    executed: Arc<Mutex<BTreeSet<i64>>>,
}

/// The rules that the refresh of a space evaluates.
#[derive(Clone)]
enum Rules {
    /// Those that wait for one change, which a wave brings.
    Wave(RuleTurn),
    Run(Attempt),
}

impl Rules {
    /// The space that has changed.
    fn source(&self) -> SpaceId {
        match self {
            Self::Wave(turn) => turn.cause.cut.source,
            Self::Run(attempt) => attempt.source(),
        }
    }
}

struct Waiting {
    /// The gate's admission of this event, which its commit still needs when
    /// the space is sealed in the meantime.
    permit: Option<WritePermit>,
    admission: Admission,
    peer: Arc<Peer>,
    request: Request,
    extensions: Options,
    done: tokio::sync::oneshot::Sender<HostResult<()>>,
    bytes: usize,
    /// Rises with each event that joins a queue.
    order: u64,
    fetches: Fetches,
    /// Whether this event has waited for the reads that keep the log full.
    waited_for_reads: bool,
    /// How often this event has waited for a copy of the space's log.
    log_waits: usize,
}

/// What an event waits for without holding its space's turn.
enum Aside {
    /// Images of instances on other servers.
    Images(super::remote::Missing),
    /// The end of the reads that keep the log from being emptied. They drop the
    /// sender.
    Reads(tokio::sync::oneshot::Receiver<()>),
    /// The end of a copy of the log, and whether it left almost nothing. A copy
    /// that panics drops the sender.
    Log(tokio::sync::oneshot::Receiver<bool>),
}

/// How the wait of an event outside its space's turn ended.
enum Resume {
    Again,
    /// Almost nothing of the log is left, so the event copies it in its turn.
    LogCopied,
    /// Its images did not arrive in time. It ends unsettled.
    Late,
}

/// What a turn does with a space's queue.
enum Next {
    Batch(Vec<Waiting>),
    /// The event waits outside the turn until the log is copied.
    Aside(Box<Waiting>),
    /// The first event has waited often enough. The turn copies the rest.
    EmptyLog,
}

#[derive(Default)]
pub(super) struct Pending {
    queue: std::collections::VecDeque<Waiting>,
    bytes: usize,
    in_flight: usize,
    /// Whether a task drains the queue.
    running: bool,
    /// The sessions whose first event waits for a remote image or for a copy of
    /// the log. The rest of each queue waits behind that event, so the session's
    /// order holds.
    aside: BTreeMap<SpaceId, std::collections::VecDeque<Waiting>>,
    aside_bytes: usize,
}

/// How long and how often one event has waited for remote images.
#[derive(Clone, Copy, Default)]
struct Fetches {
    rounds: usize,
    deadline: Option<tokio::time::Instant>,
}

impl Fetches {
    const MAX_ROUNDS: usize = 3;
    /// Covers all the rounds of one event together.
    const DEADLINE: std::time::Duration = std::time::Duration::from_secs(5);

    /// Starts another round and returns the event's deadline, or `None` once
    /// the event has had all its rounds.
    fn next(&mut self) -> Option<tokio::time::Instant> {
        self.rounds += 1;
        (self.rounds <= Self::MAX_ROUNDS).then(|| {
            *self
                .deadline
                .get_or_insert_with(|| tokio::time::Instant::now() + Self::DEADLINE)
        })
    }
}

/// An event that settled nothing because it lacks remote images.
pub(super) struct SetAside {
    request: Request,
    extensions: Options,
    /// Counts the event against its sender's share of the queue.
    slot: Option<QueueSlot>,
    missing: super::remote::Missing,
}

impl Pending {
    /// The batches of an import are larger than this and what people cause by
    /// hand is mostly smaller. How much an event writes is known only after it
    /// ran.
    const LARGE: usize = 32 * 1024;
    /// The copy that is running can leave out the last large commit, and the
    /// next one leaves out what others save meanwhile. A third leaves so
    /// little that the event copies the rest in its turn.
    const MAX_LOG_WAITS: usize = 3;
    /// A read keeps what is written after its start in the log. A large event
    /// leaves it this long before it fills the room of the small ones.
    const READS_WAIT: std::time::Duration =
        std::time::Duration::from_secs(if cfg!(test) { 3600 } else { 30 });
    const MAX_ASIDE_PER_SESSION: usize = 8;
    const MAX_ASIDE: usize = 64;

    /// Holds `item` behind the event its session waits for, without its
    /// permit, so that the space can be sealed. Returns it to be answered
    /// `busy` if no room is left. The session's later events are then returned
    /// too, until it sends this one again (SERVER-21).
    fn hold(&mut self, space: SpaceId, mut item: Waiting) -> Option<Waiting> {
        let session = self.aside.get(&item.peer.id).map_or(0, |held| held.len());
        if session >= Self::MAX_ASIDE_PER_SESSION
            || self.aside.values().map(|held| held.len()).sum::<usize>() >= Self::MAX_ASIDE
            || item.bytes
                > item
                    .peer
                    .limits
                    .max_queue_bytes
                    .saturating_sub(self.aside_bytes)
        {
            let event = &item.event().client_event_id;
            item.peer.await_repeat_at(space, event, item.order);
            return Some(item);
        }
        let event = &item.event().client_event_id;
        if item.peer.awaits_repeat(space, event, item.order) {
            return Some(item);
        }
        item.permit = None;
        self.aside_bytes += item.bytes;
        self.aside.entry(item.peer.id).or_default().push_back(item);
        None
    }

    /// Returns the events held for a session, in order.
    fn unhold(&mut self, session: SpaceId) -> std::collections::VecDeque<Waiting> {
        let held = self.aside.remove(&session).unwrap_or_default();
        self.aside_bytes -= held.iter().map(|item| item.bytes).sum::<usize>();
        held
    }

    fn idle(&self) -> bool {
        !self.running && self.aside.is_empty()
    }

    /// Includes requests already in flight until their replies are released.
    fn charge(&self, peer: &Peer, m: &crate::protocol::EventMessage) -> Option<usize> {
        let bytes = m.arguments.len()
            + peer.verified.paired_bytes(m).unwrap_or(0)
            + m.session_values.len()
            + m.evidence.as_ref().map_or(0, Vec::len)
            + m.dependencies.iter().map(Vec::len).sum::<usize>()
            + m.client_event_id.len()
            + peer.verified.signature_len(m)
            + 512;
        (self.queue.len() + self.in_flight < peer.limits.max_queued_requests
            && bytes <= peer.limits.max_queue_bytes.saturating_sub(self.bytes))
        .then_some(bytes)
    }
}

impl Waiting {
    fn event(&self) -> &EventMessage {
        let Request::View(ClientMessage::Event(m), _) = &self.request else {
            unreachable!()
        };
        m
    }

    /// Asks the sender to repeat the event.
    fn defer(self) {
        self.peer.defer(&self.request);
        let _ = self.done.send(Ok(()));
    }

    /// Ends the event without settling it, so its sender can repeat it.
    fn unavailable(self) {
        let m = self.event();
        let mut batch = frame();
        batch.outcomes.push(EventOutcome {
            client_event_id: m.client_event_id.clone(),
            kind: crate::queue::rejected(ReasonClass::Unavailable),
        });
        let sent = ServerMessage::Frame(batch).encode();
        let _ = self.done.send(match sent {
            Ok(bytes) => {
                self.peer.send(bytes);
                Ok(())
            }
            Err(error) => Err(error.into()),
        });
    }
}

fn finish_permit(permit: &mut Option<WritePermit>) -> Result<(), crate::interconnect::GateRefusal> {
    match permit.take() {
        Some(permit) => permit.finish(),
        None => Ok(()),
    }
}

/// Buffers outbound frames emitted for one `SpaceId` across a multi-step commit
/// until `WritePermit::finish` confirms the host still owns the space, then
/// releases them in exact order. Keyed per `(Peer, SpaceId)` as a stack of
/// uniquely identified stages so:
/// - frames emitted for this space from background engine threads during the
///   turn stay ordered behind the author's receipt, and
/// - concurrent or overlapping turns on other spaces (or nested turns on the
///   same space) sharing a peer never overwrite or drop each other's frames.
pub(super) struct StageGuard {
    space: SpaceId,
    peers: Vec<(Arc<Peer>, u64)>,
}

impl StageGuard {
    pub(super) fn for_peers(space: SpaceId, peers: impl IntoIterator<Item = Arc<Peer>>) -> Self {
        let mut seen = BTreeSet::new();
        let mut registered = Vec::new();
        for peer in peers {
            if !seen.insert(peer.id) {
                continue;
            }
            let id = {
                let mut stages = peer.staged.lock().unwrap();
                stages.next_id += 1;
                let id = stages.next_id;
                stages.spaces.entry(space).or_default().push(ActiveStage {
                    id,
                    frames: Vec::new(),
                });
                id
            };
            registered.push((peer, id));
        }
        Self {
            space,
            peers: registered,
        }
    }

    fn begin(space: SpaceId, peer: &Arc<Peer>, live: &Live) -> Self {
        let peers = std::iter::once(peer.clone())
            .chain(
                live.subscribers
                    .values()
                    .filter_map(|subscriber| subscriber.peer.upgrade()),
            )
            .chain(live.engine.iter().flat_map(|engine| engine.peers()));
        Self::for_peers(space, peers)
    }

    fn take_stage(peer: &Peer, space: SpaceId, id: u64) -> Vec<StagedFrame> {
        let mut stages = peer.staged.lock().unwrap();
        let Some(stack) = stages.spaces.get_mut(&space) else {
            return Vec::new();
        };
        let frames = stack
            .iter()
            .rposition(|s| s.id == id)
            .map(|idx| stack.remove(idx).frames)
            .unwrap_or_default();
        if stack.is_empty() {
            stages.spaces.remove(&space);
        }
        frames
    }

    pub(super) fn flush(mut self) {
        for (peer, id) in self.peers.drain(..) {
            for (bytes, wait_for_tick) in Self::take_stage(&peer, self.space, id) {
                peer.enqueue_now(bytes, wait_for_tick);
            }
        }
    }
}

impl Drop for StageGuard {
    fn drop(&mut self) {
        for (peer, id) in self.peers.drain(..) {
            let _ = Self::take_stage(&peer, self.space, id);
        }
    }
}

fn undo_subscribe(live: &mut Live, peer: &Peer, id: SpaceId, sub_id: u32) {
    peer.subs
        .lock()
        .expect("session subscriptions")
        .remove(&sub_id);
    if let Some(s) = live.subscribers.get_mut(&peer.id) {
        s.demands.remove(&sub_id);
        peer.update_presence(id, |reads| {
            reads.directory.remove(&sub_id);
        });
        peer.rooms.lock().unwrap().retain(|e| e.sub_id != sub_id);
        if s.demands.is_empty() {
            live.remove_subscriber(peer.id);
        }
    }
}

impl Shared {
    /// Advances the image past an accepted administrative commit, then
    /// finishes its permit. An attached engine can claim the writer epoch
    /// again as it advances, and the gate allows no write after the permit.
    /// Frames for open views wait until the gate confirms the commit.
    fn finish_administrative(
        &self,
        slot: &mut SpaceSlot,
        peer: &Arc<Peer>,
        permit: &mut Option<WritePermit>,
    ) -> HostResult<Result<(), crate::interconnect::GateRefusal>> {
        let live = slot.live.as_ref().expect("live directory entry");
        let stage = StageGuard::begin(live.core.space_id(), peer, live);
        slot.update(|live| live.advance_image(&self.policy))?;
        Ok(finish_permit(permit).map(|()| stage.flush()))
    }

    /// A single task drains each FIFO. Dropping a socket's receiver cannot
    /// abandon a request already admitted on another socket.
    pub(crate) async fn enqueue(
        self: &Arc<Self>,
        lookups: &Arc<crate::http::LookupPool>,
        peer: Arc<Peer>,
        (admission, permit): (Admission, Option<WritePermit>),
        request: Request,
        extensions: Options,
    ) -> HostResult<()> {
        let Request::View(ClientMessage::Event(m), _) = &request else {
            unreachable!()
        };
        // Zero is before every place.
        static ORDER: AtomicU64 = AtomicU64::new(1);
        let id: SpaceId = m.space.as_slice().try_into()?;
        let (done, wait) = tokio::sync::oneshot::channel();
        {
            let mut pending = self.pending.lock().unwrap();
            let lane = pending.entry(id).or_default();
            let order = ORDER.fetch_add(1, Ordering::Relaxed);
            let Some(bytes) = lane.charge(&peer, m) else {
                if lane.idle() {
                    pending.remove(&id);
                }
                peer.await_repeat_at(id, &m.client_event_id, order);
                peer.defer(&request);
                return Ok(());
            };
            let item = Waiting {
                permit,
                admission,
                peer,
                request,
                extensions,
                done,
                bytes,
                order,
                fetches: Fetches::default(),
                waited_for_reads: false,
                log_waits: 0,
            };
            if lane.aside.contains_key(&item.peer.id) {
                if let Some(item) = lane.hold(id, item) {
                    item.defer();
                }
            } else {
                lane.bytes += bytes;
                lane.queue.push_back(item);
                self.start_pending(id, lane, lookups);
            }
        }
        wait.await?
    }

    fn start_pending(
        self: &Arc<Self>,
        id: SpaceId,
        lane: &mut Pending,
        lookups: &Arc<crate::http::LookupPool>,
    ) {
        if !std::mem::replace(&mut lane.running, true) {
            let shared = self.clone();
            let lookups = lookups.clone();
            self.tasks.spawn(async move {
                shared.run_pending(id, lookups).await;
            });
        }
    }

    /// Waits for what `item` lacks without holding the space's turn or a
    /// permit. Later events of its session wait behind it.
    fn set_aside(
        self: &Arc<Self>,
        id: SpaceId,
        mut item: Waiting,
        lacks: Aside,
        lookups: &Arc<crate::http::LookupPool>,
    ) {
        let deadline = match lacks {
            Aside::Images(_) => {
                let Some(deadline) = item.fetches.next() else {
                    item.unavailable();
                    return;
                };
                Some(deadline)
            }
            // The images that it has can lapse meanwhile, so it may fetch again.
            Aside::Reads(_) | Aside::Log(_) => {
                item.fetches = Fetches::default();
                None
            }
        };
        let session = item.peer.id;
        let mut deferred = Vec::new();
        {
            let mut pending = self.pending.lock().unwrap();
            let lane = pending.get_mut(&id).unwrap();
            if let Some(item) = lane.hold(id, item) {
                deferred.push(item);
            } else {
                for item in std::mem::take(&mut lane.queue) {
                    if item.peer.id != session {
                        lane.queue.push_back(item);
                        continue;
                    }
                    lane.bytes -= item.bytes;
                    deferred.extend(lane.hold(id, item));
                }
                let shared = self.clone();
                let lookups = lookups.clone();
                self.tasks.spawn(async move {
                    let wait = async {
                        match lacks {
                            Aside::Images(missing) => {
                                shared.images(missing).await;
                                Resume::Again
                            }
                            Aside::Reads(ended) => {
                                let _ = tokio::time::timeout(Pending::READS_WAIT, ended).await;
                                Resume::Again
                            }
                            Aside::Log(copied) => match copied.await {
                                Ok(true) => Resume::LogCopied,
                                _ => Resume::Again,
                            },
                        }
                    };
                    let late = async {
                        match deadline {
                            Some(deadline) => tokio::time::sleep_until(deadline).await,
                            None => std::future::pending().await,
                        }
                    };
                    let resume = tokio::select! {
                        biased;
                        _ = shared.stop.cancelled() => {
                            let mut pending = shared.pending.lock().unwrap();
                            pending.get_mut(&id).map(|lane| lane.unhold(session));
                            return;
                        }
                        resume = wait => resume,
                        () = late => Resume::Late,
                    };
                    shared.resume_aside(id, session, resume, &lookups);
                });
            }
        }
        for item in deferred {
            item.defer();
        }
    }

    /// Requests every missing image and resolves once each has an answer.
    async fn images(&self, missing: super::remote::Missing) {
        let mut arrivals = self.arrivals.subscribe();
        for key in missing.keys() {
            self.remote.need(key.clone());
        }
        while !missing
            .iter()
            .all(|(key, stale)| super::remote::settled(self.remote.as_ref(), key, *stale))
        {
            arrivals.changed().await.expect("directory arrivals");
        }
    }

    /// Queues a session's events again, ahead of the others and each under a
    /// fresh permit.
    fn resume_aside(
        self: &Arc<Self>,
        id: SpaceId,
        session: SpaceId,
        resume: Resume,
        lookups: &Arc<crate::http::LookupPool>,
    ) {
        let mut pending = self.pending.lock().unwrap();
        let Some(lane) = pending.get_mut(&id) else {
            return;
        };
        let mut held = lane.unhold(session);
        let mut expired = None;
        match resume {
            Resume::Again => {}
            Resume::LogCopied => {
                if let Some(first) = held.front_mut() {
                    first.log_waits = Pending::MAX_LOG_WAITS;
                }
            }
            Resume::Late => expired = held.pop_front(),
        }
        let mut admitted = Vec::new();
        let mut refused = Vec::new();
        for mut item in held {
            // No event runs after an earlier one of its session was refused.
            let permit = match refused.last() {
                Some(&(_, refusal)) => Err(refusal),
                None => self.admit_local(id),
            };
            match permit {
                Ok(permit) => {
                    item.permit = permit;
                    admitted.push(item);
                }
                Err(refusal) => refused.push((item, refusal)),
            }
        }
        for item in admitted.into_iter().rev() {
            lane.bytes += item.bytes;
            lane.queue.push_front(item);
        }
        if !lane.queue.is_empty() {
            self.start_pending(id, lane, lookups);
        } else if lane.idle() {
            pending.remove(&id);
        }
        drop(pending);
        if let Some(item) = expired {
            item.unavailable();
        }
        for (item, refusal) in refused {
            let _ = item
                .done
                .send(item.peer.refuse_permit(&item.request, refusal));
        }
    }

    async fn run_pending(self: Arc<Self>, id: SpaceId, lookups: Arc<crate::http::LookupPool>) {
        loop {
            // Every queued event brings its own permit.
            let turn = self.turn_holding(id, None).await;
            let shared = self.clone();
            let result = lookups.lookup(move || shared.drain_pending(turn)).await;
            let ended = result.is_err();
            if let Ok(Some((item, lacks))) = result {
                self.set_aside(id, item, lacks, &lookups);
            }
            let mut pending = self.pending.lock().unwrap();
            let lane = pending.get_mut(&id).expect("running lane");
            if ended || lane.queue.is_empty() {
                lane.running = false;
                if ended || lane.idle() {
                    pending.remove(&id);
                }
                break;
            }
        }
    }

    fn publish_group<'a>(
        self: &Arc<Self>,
        live: &mut Live,
        writer: &Arc<Peer>,
        replies: impl IntoIterator<Item = (&'a Peer, EventOutcome)>,
        changed: bool,
        instance: SpaceId,
    ) -> HostResult<()> {
        self.invalidate_from(live.core.space_id(), Some(RuleCause::session(writer)))?;
        let release = live.release(
            replies,
            changed,
            None,
            Publication::Application(instance, None, DeliveryOrigin::Other),
        );
        let sources = self.finish_sources(live);
        release.and(sources)
    }

    /// Takes the next events of a space out of its queue. A large event does not
    /// start while the log is `full`, because copying it can take seconds and small
    /// commits of others can go on meanwhile.
    fn next_batch(&self, id: SpaceId, full: bool) -> Next {
        let mut next = Next::Batch(Vec::new());
        let mut deferred = Vec::new();
        let mut pending = self.pending.lock().unwrap();
        let lane = pending.get_mut(&id).unwrap();
        let limits = commonfabric_core_store::sequencer::BatchLimits::default();
        let mut remaining = limits.max_bytes;
        while let Next::Batch(batch) = &mut next
            && let Some(item) = lane.queue.front()
        {
            let event = &item.event().client_event_id;
            if item.peer.awaits_repeat(id, event, item.order) {
                lane.bytes -= item.bytes;
                deferred.extend(lane.queue.pop_front());
                continue;
            }
            let large = item.bytes > Pending::LARGE;
            if let Some(first) = batch.first() {
                // A large event is the first of its batch or follows another.
                if item.bytes > remaining
                    || batch.len() >= limits.max_events
                    || (first.bytes <= Pending::LARGE && large)
                {
                    break;
                }
            } else if full && large {
                if item.log_waits >= Pending::MAX_LOG_WAITS {
                    next = Next::EmptyLog;
                    break;
                }
                let item = lane.queue.pop_front().unwrap();
                lane.bytes -= item.bytes;
                next = Next::Aside(Box::new(item));
                break;
            }
            remaining = remaining.saturating_sub(item.bytes);
            lane.in_flight += 1;
            batch.push(lane.queue.pop_front().unwrap());
        }
        drop(pending);
        for item in deferred {
            item.defer();
        }
        next
    }

    // Returns the event that has to wait outside the turn, if any.
    fn drain_pending(self: &Arc<Self>, mut turn: Turn) -> Option<(Waiting, Aside)> {
        let id = turn.id;
        let store = turn.slot.live.as_ref().map(|live| live.core.store());
        // An error of the log shows in the commit, which reports it.
        let mut full = store.is_some_and(|store| store.log_is_full().unwrap_or_default());
        let mut batch = loop {
            match self.next_batch(id, full) {
                Next::Batch(batch) => break batch,
                Next::Aside(mut item) => {
                    if !std::mem::replace(&mut item.waited_for_reads, true)
                        && let Some(live) = &turn.slot.live
                    {
                        let (reading, ended) = tokio::sync::oneshot::channel::<()>();
                        if live.core.store().after_long_reads(reading) {
                            return Some((*item, Aside::Reads(ended)));
                        }
                    }
                    item.log_waits += 1;
                    let (done, copied) = tokio::sync::oneshot::channel();
                    if let Some(live) = &turn.slot.live {
                        // Without a copy, the wait ends because `done` drops.
                        let _ = live.core.store().copy_log(move |copied| {
                            let _ = done.send(copied);
                        });
                    }
                    return Some((*item, Aside::Log(copied)));
                }
                Next::EmptyLog => {
                    use commonfabric_core_store::binding::Error;
                    let reset = turn.slot.live.as_ref()?.core.store().reset_wal();
                    match reset {
                        // If a reader is in the way, the commit still has room,
                        // unless small ones have filled the log meanwhile.
                        Ok(()) | Err(Error::CheckpointBusy) => full = false,
                        Err(error) => {
                            turn.slot.fence(&error);
                            return None;
                        }
                    }
                }
            }
        };
        // The first event settles in this turn whichever way the batch goes,
        // and delivery of its effects can go on past it.
        turn.permit = batch.first_mut()?.permit.take();
        let mut committed = 0;
        let mut verdicts = Vec::new();
        if batch.len() > 1
            && batch.iter().all(|w| !w.admission.deferred)
            && turn.slot.live.is_some()
            && !turn.slot.home(id)
        {
            // A rule-backed cut must have a single causing authority.
            let independent = self.catalog.causes_rules(id).is_ok_and(|causes| !causes);
            let call_count = batch
                .iter()
                .take_while(|w| independent || Arc::ptr_eq(&w.peer, &batch[0].peer))
                .count();
            let recorded = super::work::kind(&batch[0].request);
            let start = std::time::Instant::now();
            let mut batch_permits: Vec<Option<WritePermit>> = Vec::with_capacity(call_count);
            batch_permits.push(turn.permit.take());
            for item in &mut batch[1..call_count] {
                batch_permits.push(item.permit.take());
            }
            let result = {
                let calls = batch[..call_count]
                    .iter()
                    .map(|w| (&*w.peer, w.event()))
                    .collect::<Vec<_>>();
                turn.slot.update(|live| {
                    if recorded.is_some() {
                        super::work::begin(&live);
                    }
                    let (mut live, replies, changed) =
                        live.application_group(&calls, &self.policy)?;
                    committed = replies.len();
                    if committed > 0 {
                        verdicts = batch_permits
                            .iter_mut()
                            .take(committed)
                            .map(finish_permit)
                            .collect();
                        let ok_replies: Vec<_> = calls
                            .iter()
                            .zip(replies)
                            .zip(&verdicts)
                            .filter_map(|(((peer, m), kind), verdict)| {
                                verdict.is_ok().then(|| {
                                    (
                                        *peer,
                                        EventOutcome {
                                            client_event_id: m.client_event_id.clone(),
                                            kind,
                                        },
                                    )
                                })
                            })
                            .collect();
                        if !ok_replies.is_empty() {
                            let instance = calls[0].1.instance.as_slice().try_into()?;
                            self.publish_group(
                                &mut live,
                                &batch[0].peer,
                                ok_replies,
                                changed,
                                instance,
                            )?;
                        }
                    }
                    if committed > 0
                        && let Some(kind) = recorded
                    {
                        super::work::record(kind, start.elapsed(), &live);
                    }
                    Ok(live)
                })
            };
            // Return unused permits to their owners when the group fell back
            // or committed fewer items than were offered.
            if committed == 0 {
                turn.permit = batch_permits[0].take();
            }
            for (i, permit) in batch_permits.into_iter().enumerate().skip(committed.max(1)) {
                batch[i].permit = permit;
            }
            if let Err(error) = result {
                eprintln!(
                    "Directory batch failed: {}",
                    crate::auth::scrub_log_text(&error.to_string())
                );
                return None;
            }
        }
        let rest = batch.split_off(committed.max(1));
        {
            let mut pending = self.pending.lock().unwrap();
            let lane = pending.get_mut(&id).unwrap();
            lane.in_flight = 0;
            lane.bytes -= batch.iter().map(|w| w.bytes).sum::<usize>();
            for item in rest.into_iter().rev() {
                lane.queue.push_front(item);
            }
        }
        if committed == 0 {
            let Waiting {
                mut admission,
                peer,
                request,
                extensions,
                done,
                bytes,
                order,
                fetches,
                waited_for_reads,
                log_waits,
                ..
            } = batch.pop().unwrap();
            let aside = Arc::new(Mutex::new(None));
            admission.aside = Some(aside.clone());
            let result = if peer.authenticated() {
                self.dispatch(
                    Some(turn),
                    admission,
                    &peer,
                    request,
                    extensions,
                    Default::default(),
                )
            } else {
                Err(SessionEnded.into())
            };
            let held = aside.lock().unwrap().take();
            match held {
                Some(SetAside {
                    request,
                    extensions,
                    slot,
                    missing,
                }) if result.is_ok() => {
                    let item = Waiting {
                        permit: None,
                        admission: Admission {
                            _slot: slot,
                            ..Default::default()
                        },
                        peer,
                        request,
                        extensions,
                        done,
                        bytes,
                        order,
                        fetches,
                        waited_for_reads,
                        log_waits,
                    };
                    return Some((item, Aside::Images(missing)));
                }
                _ => {
                    let _ = done.send(result);
                }
            }
        } else {
            turn.slot.last_activity = std::time::Instant::now();
            for (item, verdict) in batch.into_iter().zip(verdicts) {
                let outcome = match verdict {
                    Ok(()) => Ok(()),
                    Err(refusal) => item.peer.refuse_permit(&item.request, refusal),
                };
                let _ = item.done.send(outcome);
            }
        }
        None
    }

    // Only reuse an interface for the same socket and committed head.
    // A change to membership, existence or the installed plan falls back to
    // the writer. The reader mutex also fences parking and deletion.
    pub(crate) fn read_metadata(&self, peer: &Peer, request: &Request) -> Option<()> {
        use commonfabric_core_abi::resolve::{Kind, Resolved};
        use commonfabric_core_address::{Address, Entity};
        let id = request.space(&*peer.subs.lock().ok()?)?.try_into().ok()?;
        if !peer.direct() || !peer.verified.covers(&id) {
            return None;
        }
        let readers = self.readers(id)?;
        let mut guard = readers.lock().ok()?;
        let lane = guard.as_mut()?;
        let (head, position, me) = lane
            .reader
            .read(|s| {
                let p = s.image_positions()?;
                if let Request::Describe(m) = request
                    && m.instance != lane.instance
                {
                    let id = commonfabric_core_ir::identity::Id::from_bytes(m.instance);
                    if s.instance_label(id)?.is_some() || s.instance(id)?.is_none() {
                        return Ok(None);
                    }
                }
                Ok(Some((
                    (p.generation, p.batch),
                    p.space_position,
                    s.me(peer.session.principal)?,
                )))
            })
            .ok()??;
        let me = me?;
        let role = me.role;
        if (role == Role::Sender && !self.policy.sender_role) || !peer.direct() {
            return None;
        }
        match request {
            Request::View(ClientMessage::Subscribe(m), options)
                if options.once
                    && !peer.engine
                    && m.instance == lane.instance
                    && m.view == 1
                    && matches!(m.parameters.as_slice(), [] | [0, 0, 0, 0])
                    && options.projection.is_none()
                    && m.window.cursor.is_empty()
                    && (1..=65536).contains(&m.window.count) =>
            {
                use commonfabric_core_exec::client::views::{
                    self as rows, Field, Image, Output, Row,
                };
                use commonfabric_core_ir::{identity::Id, plan::ViewId};
                use commonfabric_core_store::schema::Value;
                let subs = peer.subs.lock().ok()?;
                if subs.contains_key(&m.sub_id)
                    || subs.len() >= peer.limits.max_subscriptions_per_session
                {
                    return None;
                }
                drop(subs);
                let values = [
                    Some(Value::Enum(role as u32)),
                    Some(Value::Bool(me.from_own_entry)),
                    me.personal.map(|entry| Value::Bytes(entry.id.to_vec())),
                ];
                let mut output = Output::default();
                output.rows.push(Row {
                    id: Id::from_bytes(lane.instance),
                    label: Default::default(),
                    fields: values
                        .into_iter()
                        .enumerate()
                        .filter_map(|(i, v)| {
                            Some((
                                i as u32 + 1,
                                Field {
                                    value: Some(v?),
                                    wrapped: false,
                                    reason: None,
                                    labels: vec![Default::default()],
                                    references: Default::default(),
                                },
                            ))
                        })
                        .collect(),
                });
                let slot = (ViewId(m.view), 0);
                let edits = rows::diff(&Image::new(), &Image::from([(slot, output)]));
                let rows =
                    commonfabric_core_abi::space::projection(m.view, edits.get(&slot)?, false)?;
                let mut dictionaries = frame().dictionaries;
                dictionaries.identifiers.extend(m.sub_id.to_le_bytes());
                dictionaries.identifiers.extend(lane.instance);
                dictionaries.identifiers.extend(views::plan().0);
                dictionaries.identifiers.extend(m.view.to_le_bytes());
                dictionaries.identifiers.push(0);
                let first = ServerMessage::First(FirstMessage {
                    seq: 1,
                    sub_id: m.sub_id,
                    request_id: m.request_id,
                    positions: crate::protocol::Positions {
                        space: position.checked_add(1)?,
                        user: None,
                    },
                    dictionaries,
                    rows,
                    support_rows: vec![],
                    changes: None,
                });
                let bytes = crate::protocol::with_restore(
                    first.encode().ok()?,
                    lane.generation,
                    if peer.verified.restore_gap {
                        lane.journal_gap_gen
                    } else {
                        0
                    },
                )
                .ok()?;
                if let ServerMessage::First(m) = &first {
                    peer.ids.lock().ok()?.once(id, m);
                }
                peer.send(bytes);
            }
            Request::Describe(m) => {
                let cache = peer.description.lock().ok()?;
                let d = cache.as_ref()?;
                if (d.space, d.instance, d.role, d.head) != (id, m.instance, role, head) {
                    return None;
                }
                let mut value = d.value.clone();
                value.request_id = m.request_id;
                let bytes = value.encode()?;
                peer.ids.lock().ok()?.sent(id, m.instance);
                peer.send(bytes);
            }
            Request::Resolve(m, Some(address)) if address.tokens().is_empty() => {
                let entity = lane.instance;
                let (kind, canonical) = match address.entity() {
                    None => (Kind::Space, address.to_string()),
                    Some(target)
                        if *target == Entity::SpaceInstance || *target == Entity::Row(entity) =>
                    {
                        (
                            Kind::Instance {
                                lineage: views::LINEAGE,
                                plan: views::plan(),
                            },
                            Address::new(
                                address.authority().clone(),
                                Some(address.space()?.into()),
                                Some(Entity::Row(entity)),
                                vec![],
                            )
                            .ok()?
                            .to_string(),
                        )
                    }
                    _ => return None,
                };
                let result = Resolved::Found {
                    kind,
                    space: id,
                    entity,
                    canonical,
                };
                peer.resolved.lock().ok()?.resolved(&result);
                peer.ids.lock().ok()?.resolved(&result);
                peer.send(
                    ResolvedMessage {
                        seq: 1,
                        request_id: m.request_id,
                        result,
                    }
                    .encode()?,
                );
            }
            _ => return None,
        }
        Some(())
    }

    /// Queue on the destination before consuming a blocking worker permit.
    /// The gate has admitted the request, and the turn holds its `permit`.
    pub(crate) async fn route(
        &self,
        peer: &Peer,
        request: &Request,
        permit: Option<WritePermit>,
    ) -> Option<Turn> {
        Some(self.turn_holding(peer.target(request)?, permit).await)
    }

    // Snapshot the compiler inputs under the writer. The socket waits only
    // after this turn ends and dispatch rechecks access, receipts and guards.
    pub(crate) fn prepare_source(
        &self,
        mut turn: Turn,
        peer: &Peer,
        request: &Request,
        options: &Options,
    ) -> HostResult<Option<super::source::Work>> {
        use super::source::Work;
        if turn.slot.fenced() {
            return Ok(None);
        }
        if let Request::View(ClientMessage::Event(m), _) = request {
            let id = turn.id;
            if options.branch.is_some()
                || !peer.verified.covers(&id)
                || !peer.permits(SpaceVerbId::Merge)
                || peer.verified.write_bound().is_some()
                || peer.registry.principal(&peer.token).is_none()
            {
                return Ok(None);
            }
            let Some(branch) = super::admin::merge_id(m) else {
                return Ok(None);
            };
            turn.slot.wake(self, id)?;
            let Some(live) = turn.slot.live.as_ref().filter(|l| m.instance == l.instance) else {
                return Ok(None);
            };
            let Some(view) = live.branch(peer, branch) else {
                return Ok(None);
            };
            let Ok((_, events)) = live.core.branch_image(view.created_by, branch) else {
                return Ok(None);
            };
            let mut bundles = Vec::new();
            let mut replaced = BTreeSet::new();
            for event in events {
                if event.target == b"CF/branch/save/1"
                    && let Some(input) = event.arguments.get(1)
                    && let Ok(bundle) =
                        commonfabric_core_ir::bundle::SourceBundle::decode(&input.value)
                {
                    // A later save of the same lineage replaces a version that
                    // the merge itself compiles, so it needs no other basis.
                    let installed = live
                        .replaced(bundle.lock.as_deref(), u64::MAX)?
                        .filter(|version| replaced.insert(version.lineage));
                    bundles.push((bundle, installed));
                }
            }
            drop(turn);
            return Ok(Some(Work::Merge(view.event_count, bundles)));
        }
        let Request::Source(commonfabric_core_abi::source::SourceMessage::SavePattern {
            request_id,
            bundle,
            lock_mode,
            expected_plan_hash,
            ..
        }) = request
        else {
            return Ok(None);
        };
        let id = turn.id;
        if !peer.verified.covers(&id)
            || !peer.permits_save()
            || peer.registry.principal(&peer.token).is_none()
        {
            return Ok(None);
        }
        turn.slot.wake(self, id)?;
        let Some(live) = turn.slot.live.as_mut() else {
            return Ok(None);
        };
        if !peer.access(live).is_some_and(|role| role.is_owner())
            || options
                .branch
                .is_some_and(|b| live.branch(peer, b).is_none())
        {
            return Ok(None);
        }
        if !options.check {
            let key = commonfabric_core_ir::bundle::content_hash(
                &[peer.id.as_slice(), &request_id.to_le_bytes()].concat(),
            );
            let event = options.client_event_id.as_deref().unwrap_or(&key);
            if let Some(branch) = options.branch {
                if live.branch_install(peer, branch, event)?.is_some() {
                    return Ok(None);
                }
            } else if !matches!(
                live.core.saved_receipt(peer.session.principal, event),
                Ok(None)
            ) {
                return Ok(None);
            }
        }
        let branch = options.branch.and_then(|id| live.branch(peer, id));
        let base = branch.as_ref().map_or(u64::MAX, |view| view.base_batch);
        let mut installed = live.replaced(bundle.lock.as_deref(), base)?;
        // A version that the branch saved itself is replaced without a basis.
        if let (Some(version), Some(view)) = (&installed, branch)
            && super::branch::Image::load(live, view)
                .ok()
                .and_then(|image| image.version(version.lineage)?.executable.clone())
                .is_some()
        {
            installed = None;
        }
        let claim = expected_plan_hash.is_some();
        let save =
            super::source::Save::new(live, peer, bundle, *lock_mode, claim, options, installed);
        drop(turn);
        Ok(Some(Work::Save(Box::new(save))))
    }

    pub(crate) fn dispatch(
        self: &Arc<Self>,
        turn: Option<Turn>,
        admission: Admission,
        peer: &Arc<Peer>,
        mut request: Request,
        extensions: Options,
        compiled: super::source::Compilations,
    ) -> HostResult<()> {
        #[cfg(any(test, debug_assertions))]
        let _turn = turn.is_some().then(super::remote::Active::enter);
        // The work log's time for a request includes waking its space.
        let entered = std::time::Instant::now();
        let actor = peer.session.principal;
        if let Request::CreationReview(m) = &request {
            let g = &m.genesis;
            let now = crate::lifecycle::now() as i64;
            let mut pending = peer.creation_reviews.lock().unwrap();
            pending.retain(|n| n.expires_at_ms > now);
            if peer.session.acts_for
                || !peer.verified.unrestricted()
                || !peer.permits(SpaceVerbId::Grant)
                || g.first_owner != actor.0
                || pending.len() >= self.policy.max_unspent_reviews.unwrap_or(128)
                || g.verify().is_err()
            {
                peer.refuse(&request);
                return Ok(());
            }
            let mut nonce = [0; 32];
            getrandom::fill(&mut nonce).map_err(|_| "Review nonce unavailable")?;
            let expires_at_ms = now + 60_000;
            pending.push(commonfabric_core_store::space::ReviewNonce {
                nonce,
                space: g.space_id,
                principal: actor,
                verb: SpaceVerbId::Grant as u32,
                expires_at_ms,
            });
            peer.send(
                commonfabric_core_abi::space::Nonce {
                    seq: 1,
                    request_id: m.request_id,
                    nonce,
                    expires_at_ms: expires_at_ms as u64,
                }
                .encode()
                .ok_or("Invalid creation nonce")?,
            );
            return Ok(());
        }
        if let Request::Create(m) = &request {
            let result = if !peer.verified.unrestricted() {
                CreateResult::Refused
            } else {
                let reviews = peer
                    .creation_reviews
                    .lock()
                    .unwrap()
                    .extract_if(.., |n| n.space == m.genesis.space_id)
                    .collect();
                let mut turn = turn.ok_or("Missing reservation")?;
                let result = self
                    .create_in_turn(actor, &m.genesis, &mut turn, reviews)
                    .unwrap_or(CreateResult::Busy {
                        retry_after_ms: 1000,
                    });
                if matches!(result, CreateResult::Created { .. })
                    && let Err(refusal) = turn.finish_permit()
                {
                    return peer.refuse_permit(&request, refusal);
                }
                result
            };
            if let CreateResult::Created {
                space_id,
                space_instance,
                ..
            } = &result
            {
                peer.ids.lock().unwrap().sent(*space_id, *space_instance);
            }
            peer.send(
                Created {
                    seq: 1,
                    request_id: m.request_id,
                    result,
                }
                .encode()
                .ok_or("Invalid creation reply")?,
            );
            return Ok(());
        }
        let Some(mut turn) = turn else {
            peer.refuse(&request);
            return Ok(());
        };
        // The session can leave while its read waits for the turn.
        if admission.left.as_ref().is_some_and(Left::is_set) {
            return Ok(());
        }
        let id = turn.id;
        let slot = &mut turn.slot;
        if !peer.verified.covers(&id) {
            peer.refuse(&request);
            return Ok(());
        }
        if slot.fenced() {
            // An event that failed may have committed, and only the reopened
            // space can tell. Its client repeats the event until then.
            let wait = self.fenced_for_ms(id);
            peer.defer_for(&request, wait.unwrap_or(peer.limits.retry_after_ms));
            return Ok(());
        }
        if let Err(error) = slot.wake(self, id) {
            eprintln!(
                "Directory wake failed for {}: {}",
                crate::auth::redacted_space(&id),
                crate::auth::scrub_log_text(&error.to_string())
            );
            return Err(error);
        }
        let mut admission = if admission.deferred {
            let Some(admitted) = self.admit(peer, &mut request, false) else {
                return Ok(());
            };
            Admission {
                aside: admission.aside,
                left: admission.left,
                outside: admission.outside,
                ..admitted
            }
        } else {
            admission
        };
        let home = slot.home(id);
        let mut write = match &request {
            Request::View(ClientMessage::Event(event), _) => {
                !crate::exec_core::is_refresh(event)
                    && !slot.live.as_ref().is_some_and(|l| {
                        event.instance == l.instance && matches!(event.handler, 19 | 20)
                    })
            }
            Request::View(ClientMessage::DesignateRoot { .. }, _) => true,
            Request::Source(commonfabric_core_abi::source::SourceMessage::SavePattern {
                ..
            }) => true,
            _ => false,
        };
        let revoke = matches!(&request,Request::View(ClientMessage::Event(m),_) if m.handler==SpaceVerbId::RevokeDelegation as u32 && slot.live.as_ref().is_some_and(|l|m.instance==l.instance));
        // Order cross-space uses with the commit and publication of a revocation.
        let _exclusive = revoke.then(|| self.authority.write().expect("revocation turn"));
        let _use = (!revoke
            && (!peer.verified.chain().is_empty() || peer.verified.has_read_grant()))
        .then(|| self.authority.read().expect("authority turn"));
        let instance = match &request {
            Request::View(ClientMessage::Subscribe(m), options) => {
                if !options.once
                    && peer.parking.get().is_none()
                    && let Some(signal) = self.parking_signal()
                {
                    let _ = peer.parking.set(signal);
                }
                Some(&m.instance)
            }
            Request::View(ClientMessage::Event(m), _) => Some(&m.instance),
            _ => None,
        };
        if let Some(instance) = instance.and_then(|v| v.as_slice().try_into().ok())
            && let Some(live) = slot.live.as_ref()
            && instance != live.instance
            && live.inspect_plan(peer, instance, |_, plan| {
                let reads_home = crate::plans::verified::PlanAsset::reads_home;
                reads_home(plan)
                    || super::engine::any_provider(live, peer, instance, plan, reads_home)
            }) == Some(true)
        {
            // A copy of the space has no homes.
            admission.outside = None;
            for source in [Some(peer.session.principal), peer.verified.read_home()]
                .into_iter()
                .flatten()
            {
                if source.0 != id {
                    if let Err(error) = self.load_home(source.0) {
                        if error.is::<crate::interconnect::GateRefusal>()
                            || error.is::<super::create::Unavailable>()
                        {
                            // `source.0` is the principal's Home space, not the
                            // space this routed stream serves: answer this
                            // request with a retryable Busy refusal without
                            // tearing down the consumer's routed stream.
                            if let Request::View(ClientMessage::Event(m), _) = &request {
                                peer.await_repeat(&admission, id, &m.client_event_id);
                            }
                            peer.defer(&request);
                            return Ok(());
                        }
                        return Err(error);
                    }
                    if let Some(live) = slot.live.as_mut() {
                        live.application.watching.insert(source.0);
                    }
                    let mut watchers = self.watchers.lock().unwrap();
                    let entry = ((id, peer.id), Arc::downgrade(peer));
                    self.watch(&mut watchers, source.0, [entry].into());
                }
            }
        }
        let recorded = super::work::kind(&request);
        if recorded.is_some()
            && let Some(live) = slot.live.as_ref()
        {
            super::work::begin(live);
        }
        let unsubscribe = match &request {
            Request::View(ClientMessage::Unsubscribe(m), _) => Some(m.sub_id),
            _ => None,
        };
        let administrative = match &request {
            Request::View(ClientMessage::Event(m), _) => {
                slot.live.as_ref().is_some_and(|l| m.instance == l.instance)
            }
            _ => write,
        };
        if write && let Some(live) = slot.live.as_mut() {
            live.application.writer = Arc::downgrade(peer);
        }
        let result = self.serve_with_permit(
            slot,
            &mut turn.permit,
            peer,
            request,
            extensions,
            compiled,
            admission,
            &mut write,
        );
        if let Some(live) = slot.live.as_mut() {
            live.application.writer = Weak::new();
        }
        // The next row write extends the image, so the image must hold an
        // administrative commit even if nothing reads the space in between.
        // `finish_administrative` has advanced it past an accepted request.
        // A recorded refusal takes a batch too, and keeps its permit. The
        // commit is durable if this fails, so its consumers still wake.
        let advanced = if administrative && slot.live.is_some() {
            slot.update(|live| live.advance_image(&self.policy))
        } else {
            Ok(())
        };
        let result = result.and(advanced);
        if let Some(sub) = unsubscribe
            && !peer.subs.lock().unwrap().contains_key(&sub)
        {
            peer.ids.lock().unwrap().end(id, sub);
        }
        if let Some(live) = slot.live.as_mut() {
            self.finish_sources(live)?;
        }
        if let Some(kind) = recorded
            && let Some(live) = slot.live.as_ref()
        {
            super::work::record(kind, entered.elapsed(), live);
        }
        if home && write {
            self.publish_home(id, slot)?;
        }
        if write && (result.is_ok() || slot.live.is_some()) {
            self.invalidate_from(id, Some(RuleCause::session(peer)))?;
        }
        slot.last_activity = std::time::Instant::now();
        if let Some(live) = slot.live.as_ref() {
            self.deliver_calls(id, &live.application.calls.routes);
        }
        if slot.live.as_ref().is_some_and(|l| l.application.pending) {
            if self.gate.is_some() && turn.permit.is_none() {
                drop(turn);
                self.deliver_once_admitted(id);
            } else {
                self.deliver(turn);
            }
        }
        result
    }

    /// Shows other spaces what a write left in the Home space `id`.
    pub(super) fn publish_home(&self, id: SpaceId, slot: &mut SpaceSlot) -> HostResult<()> {
        let Some(live) = slot.live.as_deref_mut() else {
            self.homes.remove(id);
            return Ok(());
        };
        if let Some(engine) = &live.engine {
            engine.mount_home(id);
            return Ok(());
        }
        let engine = live.application.space.get_mut();
        let engine = engine.as_mut().ok_or("Missing space engine")?;
        engine.directory_home(&mut live.core, &self.homes, &live.application.plans)
    }

    // Resolve each target on its first acquire. A peer can release its
    // last demand while another peer still owns the same engine target.
    pub(super) fn finish_sources(self: &Arc<Self>, live: &mut Live) -> HostResult<()> {
        use crate::exec_core::Target;
        live.finish_links();
        live.application.sources.get_mut().clear();
        live.application.cuts.get_mut().clear();
        let observed = std::mem::take(live.application.observed.get_mut());
        let dependencies = std::mem::take(live.application.remote_dependencies.get_mut());
        let mut busy = std::mem::take(live.application.busy_sources.get_mut());
        let blocked = std::mem::take(live.application.blocked.get_mut());
        let id = live.core.space_id();
        // An image's arrival refreshes its views. A retry before then would
        // meet the same answer.
        busy.retain(|&source| !self.elsewhere(source));
        let images = live.application.remote.take();
        let changes = live.with_space_engine(|core| Ok(core.take_dependency_changes()))?;
        let candidates: Vec<_> = changes
            .iter()
            .filter_map(|(target, acquired)| match target {
                Target::Handle(handle) if *acquired => {
                    Some(commonfabric_core_ir::identity::Id::from_bytes(*handle))
                }
                _ => None,
            })
            .collect();
        let external = if candidates.is_empty() {
            BTreeMap::new()
        } else {
            live.reader
                .get_mut()
                .read(|s| s.external_instances(&candidates))?
        };
        let leases = &mut live.application.leases;
        for (target, acquired) in changes {
            if !acquired {
                leases.remove(&target);
                continue;
            }
            let source = match &target {
                Target::Wish { space, .. } => Some(*space),
                Target::Handle(handle) => external
                    .get(&commonfabric_core_ir::identity::Id::from_bytes(*handle))
                    .map(|a| a.space),
            };
            if let Some(source) = source.filter(|source| *source != id) {
                leases.insert(target, source);
            }
        }
        let mut next = Watchers::new();
        if let Some(engine) = &live.engine {
            engine.watches(leases, id, &mut next);
        }
        // A view that waits for a provider keeps watching it, and the spaces
        // behind it, until it has read them. Later turns do not read the view
        // again, so they would not know what it waits for.
        for read in live
            .subscribers
            .values_mut()
            .flat_map(|sub| sub.demands.values_mut())
            .filter_map(|demand| demand.application.as_mut())
        {
            let waits = blocked
                .iter()
                .filter(|(provider, _)| read.dependencies.contains(*provider));
            read.upstream.extend(waits.flat_map(|(_, b)| &b.asked));
            read.upstream.extend(read.dependencies.intersection(&busy));
        }
        use super::catalog::EdgeKind;
        let mut edges: BTreeMap<_, _> = next
            .keys()
            .map(|&id| (id, EdgeKind::DerivedExport))
            .collect();
        for (&peer, sub) in &live.subscribers {
            for demand in sub.demands.values() {
                let Some(read) = demand.application.as_ref() else {
                    continue;
                };
                let trigger = demand.branch.is_none() && read.change_trigger();
                for &source in read
                    .window
                    .lease
                    .targets()
                    .iter()
                    .filter_map(|t| leases.get(t))
                    .chain(&read.upstream)
                {
                    if trigger {
                        edges.insert(source, EdgeKind::WatchingRule);
                    } else if demand.branch.is_none() {
                        edges.entry(source).or_insert(EdgeKind::DerivedExport);
                    }
                    next.entry(source)
                        .or_default()
                        .insert((id, peer), sub.peer.clone());
                }
            }
        }
        // The catalog orders deliveries between the spaces of this host.
        edges.retain(|&source, _| !self.elsewhere(source));
        // An idle mount keeps its last verified inputs until remount.
        // Do not replace that cut with a partial result on a busy retry.
        if busy.is_empty() && !edges.is_empty() && edges != live.application.catalog_edges {
            self.catalog.replace_views(id, &edges)?;
            live.application.catalog_edges = edges;
        }
        let mut retry = BTreeSet::new();
        let mut waits = vec![];
        live.application
            .foreign
            .get_mut()
            .retain(|&(peer, source, instance, ..), entry| {
                let handle = commonfabric_core_store::instances::ExternalInstance {
                    space: source,
                    instance,
                }
                .handle();
                let retained = live.subscribers.get(&peer).is_some_and(|sub| {
                    sub.demands.values().any(|d| {
                        d.application
                            .as_ref()
                            .is_some_and(|r| r.dependencies.contains(handle.as_bytes()))
                    })
                });
                retained && entry.current(self.heads.get(source).as_ref())
            });
        let mut watchers = self.watchers.lock().unwrap();
        for source in std::mem::take(&mut live.application.watching) {
            if let Some(entries) = watchers.get_mut(&source) {
                entries.retain(|(space, _), _| *space != id);
                if entries.is_empty() && !next.contains_key(&source) {
                    watchers.remove(&source);
                    self.followed.lock().unwrap().remove(&source);
                }
            }
        }
        for (source, entries) in next {
            live.application.watching.insert(source);
            self.watch(&mut watchers, source, entries);
            // Close the gap between pinning a cut and installing its watcher.
            let elsewhere = self.elsewhere(source);
            let changed = images.changed(self.remote.as_ref(), source)
                || images.consulted(source) && !elsewhere
                || observed.get(&source).is_some_and(|old| {
                    old.cut.image().is_none()
                        && (elsewhere
                            || self
                                .heads
                                .get(source)
                                .is_none_or(|head| !old.cut.is_head(&head)))
                });
            if changed {
                retry.insert(source);
            } else if busy.contains(&source) {
                waits.push(source);
            }
        }
        drop(watchers);
        // While the gate refuses a space, another attempt would meet the same
        // answer. `watch` has started to follow the gate before this check, so
        // the views are refreshed when it admits the space. A space on another
        // server is no obstacle, because a view reads its image.
        let readable = |&space: &SpaceId| self.elsewhere(space) || self.admit_local(space).is_ok();
        let behind: BTreeSet<_> = blocked.values().flat_map(|b| &b.asked).collect();
        retry.extend(
            waits
                .into_iter()
                .filter(|source| match blocked.get(source) {
                    // Nothing but `id` itself can have blocked it.
                    Some(provider) if provider.obstacles.is_empty() => true,
                    Some(provider) => provider.obstacles.iter().any(readable),
                    // The retry of the provider reads the spaces behind it.
                    None => {
                        (dependencies.contains(source) || !behind.contains(source))
                            && readable(source)
                    }
                }),
        );
        // A retry reserves every space that the turn read or tried to read. One
        // that held only some of them while it waited for the rest could block
        // another retry, also one of a later turn, again and again.
        let mut spaces = dependencies;
        spaces.extend(behind);
        spaces.extend(observed.keys());
        for source in retry {
            self.retry_source(id, source, spaces.clone());
        }
        self.schedule_views(id, live.view_expiry());
        Ok(())
    }

    /// Refreshes the views of `id` that read `source`, and reserves `spaces`
    /// for them. If the gate refuses `id` itself, waits until it admits the
    /// space or the space departs.
    fn retry_source(self: &Arc<Self>, id: SpaceId, source: SpaceId, spaces: BTreeSet<SpaceId>) {
        let shared = self.clone();
        let departed = self.departed_token(id);
        self.tasks.spawn(async move {
            while let Ok(Refreshed::Refused { changed, .. }) = shared
                .refresh_sources(id, [source].into(), None, spaces.clone(), false, None)
                .await
            {
                // A refresh that already waits will read the same state.
                if !shared.awaiting_gate.lock().unwrap().insert((id, source)) {
                    return;
                }
                let admitted = tokio::select! {
                    _ = shared.stop.cancelled() => false,
                    _ = departed.cancelled() => false,
                    () = changed => true,
                };
                shared.awaiting_gate.lock().unwrap().remove(&(id, source));
                if !admitted {
                    return;
                }
            }
        });
    }

    /// Has the readers in `entries` refreshed when `source` changes or moves.
    fn watch(
        &self,
        watchers: &mut Watchers,
        source: SpaceId,
        entries: BTreeMap<(SpaceId, SpaceId), Weak<Peer>>,
    ) {
        watchers.entry(source).or_default().extend(entries);
        let mut followed = self.followed.lock().unwrap();
        if let std::collections::btree_map::Entry::Vacant(slot) = followed.entry(source)
            && let Some(guard) = self.follow_gate(source)
        {
            slot.insert(guard);
        }
    }

    pub(super) fn invalidate_home(self: &Arc<Self>, home: SpaceId) {
        if let Err(error) = self.invalidate_from(home, None) {
            crate::auth::log_error("Cannot invalidate home", error);
        }
    }

    fn unpublished_cut(&self, home: SpaceId) -> Option<(u64, u64)> {
        self.heads.get(home).and_then(|head| {
            let p = head.root.positions();
            let cut = (p.generation, p.space_position);
            (self.published.lock().unwrap().get(&home) != Some(&cut)).then_some(cut)
        })
    }

    /// The spaces in `ranks` with a rule that reads a mounted copy. Its rules run
    /// in the wave that updates the copy. Only tests record such an edge
    /// (`EdgeKind::RuleTrigger`).
    fn rule_consumers(&self, ranks: &Ranks) -> HostResult<BTreeSet<SpaceId>> {
        let mut targets = BTreeSet::new();
        for group in ranks {
            for (&id, inputs) in group {
                for &input in inputs {
                    if self.catalog.triggers_rule(input, id)? {
                        targets.insert(id);
                        break;
                    }
                }
            }
        }
        Ok(targets)
    }

    pub(super) fn stage_engine_rules(
        self: &Arc<Self>,
        store: &commonfabric_core_store::binding::Store,
        id: SpaceId,
        peer: &Arc<Peer>,
    ) -> HostResult<Option<EnginePublication>> {
        if !self.catalog.causes_rules(id)? {
            return Ok(None);
        }
        let (ranks, _) = self.delivery_graph(id, true)?;
        let consumers = &self.rule_consumers(&ranks)? | &self.catalog.watching_rules(id)?;
        if consumers.is_empty() {
            return Ok(None);
        }
        super::restore::stage_engine_intent(
            store,
            &RuleWriter::new(peer.session.principal, Some(peer)),
            &consumers,
        )?;
        Ok(Some(EnginePublication {
            directory: self.clone(),
            peer: peer.clone(),
        }))
    }

    pub(super) fn invalidate_from(
        self: &Arc<Self>,
        home: SpaceId,
        writer: Option<RuleCause>,
    ) -> HostResult<()> {
        let cut = self.unpublished_cut(home);
        let (ranks, rule_targets) = self.delivery_graph(home, cut.is_some())?;
        let (mut mounted, mut targets) = Default::default();
        if writer.is_some() && cut.is_some() {
            mounted = self.rule_consumers(&ranks)?;
            targets = &mounted | &self.catalog.watching_rules(home)?;
        }
        // Publication and admission to overlapping waves follow queue order.
        let mut waves = self.waves.lock().unwrap();
        let mut pending = Vec::new();
        if let Some(cut) = cut {
            if let Some(cause) = &writer
                && !targets.is_empty()
            {
                let chains = self.chains.lock().unwrap();
                let depth = chains.get(&home).map_or(0, |chain| chain.last);
                drop(chains);
                let chain = (&cause.writer, depth);
                self.catalog.queue_chain(home, cut, chain, &targets)?;
                pending = self.catalog.pending_rules(Some(RuleCut {
                    source: home,
                    generation: cut.0,
                    position: cut.1,
                }))?;
            }
            self.published.lock().unwrap().insert(home, cut);
            self.end_chain(home);
        }
        let peer = writer.and_then(|cause| cause.peer);
        let pending = self.start_runs(&mut waves, pending, &mounted, &peer);
        if !ranks.is_empty() {
            self.start_wave(&mut waves, home, ranks, rule_targets, pending, peer);
        }
        drop(waves);
        // A deletion publishes no cut, and peer streams have to see it.
        self.commits.committed(home);
        if cut.is_some() {
            self.push_watches(home);
            self.cold.lock().unwrap().advanced(home, &self.catalog)?;
        }
        Ok(())
    }

    fn end_chain(&self, space: SpaceId) {
        let mut chains = self.chains.lock().unwrap();
        if let Some(chain) = chains.get_mut(&space) {
            chain.published();
        }
    }

    fn delivery_graph(
        &self,
        home: SpaceId,
        advanced: bool,
    ) -> HostResult<(Ranks, BTreeSet<SpaceId>)> {
        let mut rule_targets = BTreeSet::new();
        if advanced {
            rule_targets.extend(self.catalog.rule_wakes(home, true)?);
        }
        let ranks = {
            let mut watchers = self.watchers.lock().unwrap();

            let mut failure = None;
            let groups = super::wave::WaveCoordinator::delivery_ranks(home, |source| {
                let mut targets = if source == home {
                    rule_targets.clone()
                } else {
                    match self.catalog.rule_wakes(source, true) {
                        Ok(ids) => {
                            rule_targets.extend(&ids);
                            ids.into_iter().collect()
                        }
                        Err(e) => {
                            failure = Some(e);
                            BTreeSet::new()
                        }
                    }
                };
                let Some(entries) = watchers.get_mut(&source) else {
                    return targets;
                };
                entries.retain(|(space, _), weak| {
                    weak.upgrade().is_some_and(|p| {
                        // Only schedules a delivery, which checks authority
                        // itself. The provider can block, and runtime workers
                        // can wait for this lock through the registry's.
                        p.registry.registered(&p.token)
                            && p.subs.lock().unwrap().values().any(|v| v == space)
                    })
                });
                targets.extend(entries.keys().map(|(space, _)| *space));
                targets
            });
            if let Some(error) = failure {
                return Err(error);
            }
            groups
        };
        Ok((ranks, rule_targets))
    }

    pub(super) fn recover_rules(self: &Arc<Self>) -> HostResult<()> {
        self.catalog.recover_intents()?;
        let mut seen = BTreeSet::new();
        for cause in self.catalog.pending_rules(None)? {
            if seen.insert(cause.cut) {
                self.resume_cut(cause.cut, None)?;
            }
        }
        Ok(())
    }

    /// Resumes the rules that wait for a plan which runs, after a change that
    /// can have installed one.
    fn resume_replaced(self: &Arc<Self>) -> HostResult<()> {
        if self.waves.lock().unwrap().stalled.is_empty() {
            return Ok(());
        }
        self.resume_stalled()
    }

    /// Resumes the queued rules that no wave owns, after a space reopened.
    /// Rules that still wait for another fenced space stay in the queue.
    pub(super) fn resume_stalled(self: &Arc<Self>) -> HostResult<()> {
        let mut cuts = Vec::new();
        {
            // A cut is queued and its wave started under this lock.
            let mut waves = self.waves.lock().unwrap();
            self.catalog.recover_intents()?;
            let pending = self.catalog.pending_rules(None)?;
            // An unmount removes queued rules without a wave.
            let queued: BTreeSet<_> = pending.iter().map(|item| item.id).collect();
            waves.owned.retain(|id| queued.contains(id));
            waves.stalled.retain(|id, _| queued.contains(id));
            for item in pending {
                if !waves.owned.contains(&item.id) && !cuts.iter().any(|(c, _)| *c == item.cut) {
                    let peer = waves.stalled.get(&item.id).and_then(Weak::upgrade);
                    cuts.push((item.cut, peer));
                }
            }
        }
        for (cut, peer) in cuts {
            self.resume(cut, peer, true)?;
        }
        Ok(())
    }

    pub(super) fn resume_cut(
        self: &Arc<Self>,
        cut: RuleCut,
        peer: Option<Arc<Peer>>,
    ) -> HostResult<()> {
        self.resume(cut, peer, false)
    }

    fn resume(
        self: &Arc<Self>,
        cut: RuleCut,
        peer: Option<Arc<Peer>>,
        stalled: bool,
    ) -> HostResult<()> {
        let (ranks, targets) = self.delivery_graph(cut.source, true)?;
        let mounted = self.rule_consumers(&ranks)?;
        let mut waves = self.waves.lock().unwrap();
        let mut pending = self.catalog.pending_rules(Some(cut))?;
        if stalled {
            pending.retain(|item| !waves.owned.contains(&item.id));
        }
        let pending = self.start_runs(&mut waves, pending, &mounted, &peer);
        if !pending.is_empty() {
            self.start_wave(&mut waves, cut.source, ranks, targets, pending, peer);
        }
        Ok(())
    }

    fn start_wave(
        self: &Arc<Self>,
        waves: &mut Waves,
        home: SpaceId,
        mut ranks: Ranks,
        rule_targets: BTreeSet<SpaceId>,
        mut pending: Vec<PendingRule>,
        peer: Option<Arc<Peer>>,
    ) {
        if self.fenced(home) {
            for item in &pending {
                waves.stall(item.id, peer.as_ref());
            }
            return;
        }
        // Leave damaged branches and their descendants in the durable queue.
        // Independent branches of the same cut can still settle.
        let mut blocked = BTreeSet::new();
        for group in &mut ranks {
            group.retain(|&id, inputs| {
                if self.fenced(id) || !inputs.is_disjoint(&blocked) {
                    blocked.insert(id);
                    return false;
                }
                true
            });
        }
        pending.retain(|item| {
            let runs = !blocked.contains(&item.consumer);
            if !runs {
                waves.stall(item.id, peer.as_ref());
            }
            runs
        });
        if ranks.iter().all(BTreeMap::is_empty) {
            return;
        }
        let mut participants = BTreeSet::new();
        if !rule_targets.is_empty() {
            if !self.elsewhere(home) {
                participants.insert(home);
            }
            participants.extend(ranks.iter().flat_map(|g| g.keys().copied()));
        }
        // Reserve the whole wave before its first rank. A later overlapping
        // wave inherits the fence and waits without owning a writer turn.
        let token = Arc::new(CancellationToken::new());
        let prior = waves.reserve(&participants, &token);
        let owned: Vec<_> = pending.iter().map(|item| item.id).collect();
        for id in &owned {
            waves.owned.insert(*id);
            waves.stalled.remove(id);
        }
        let directory = self.clone();
        self.tasks.spawn(async move {
            for predecessor in prior {
                predecessor.cancelled().await;
            }
            let cut = pending.first().map(|item| item.cut);
            // A space the gate refuses defers the wave rather than failing
            // it: its rules stay queued until the gate's answer changes, and
            // `current_cut` never opens a space's database outside the gate.
            let mut refused = None;
            let (mut failed, current) = match cut {
                None => (false, true),
                Some(cut) => {
                    let changed = directory.gate_changed(cut.source);
                    match directory.admit_local(cut.source) {
                        Ok(_cut_permit) => {
                            let status = directory.current_cut(cut);
                            let failed = status.is_err();
                            let current = match status {
                                Ok(Some(current)) => current,
                                Ok(None) => {
                                    // The source was fenced while waiting for a prior wave.
                                    ranks.clear();
                                    pending.clear();
                                    false
                                }
                                Err(error) => {
                                    eprintln!(
                                        "Cannot verify queued rule cut: {}",
                                        crate::auth::scrub_log_text(&error.to_string())
                                    );
                                    false
                                }
                            };
                            (failed, current)
                        }
                        Err(refusal) => {
                            let was_known = !matches!(
                                refusal,
                                crate::interconnect::GateRefusal::GateClosed { current: None }
                            );
                            refused = Some((cut.source, was_known, changed));
                            (false, false)
                        }
                    }
                }
            };
            let deferred = Arc::new(Mutex::new(BTreeMap::new()));
            #[cfg(test)]
            let executed = Arc::new(Mutex::new(BTreeSet::new()));
            // Ranks visit every input before its consumers. Keep the full path
            // for fence checks even after an upstream writer has finished.
            let mut ancestors = BTreeMap::<SpaceId, Arc<BTreeSet<SpaceId>>>::new();
            let mut departed = BTreeSet::new();
            for group in ranks {
                if failed || refused.is_some() {
                    break;
                }
                let turns = group
                    .into_iter()
                    .filter_map(|(id, inputs)| {
                        let mut upstream = inputs.clone();
                        for input in &inputs {
                            if let Some(inherited) = ancestors.get(input) {
                                upstream.extend(inherited.iter().copied());
                            }
                        }
                        let upstream = Arc::new(upstream);
                        ancestors.insert(id, upstream.clone());
                        if !upstream.is_disjoint(&blocked)
                            || directory.projection_fenced(id, &upstream)
                        {
                            blocked.insert(id);
                            return None;
                        }
                        let wake = rule_targets.contains(&id);
                        let cause = pending.iter().find(|c| c.consumer == id);
                        let rules = cause.map(|cause| {
                            Rules::Wave(RuleTurn {
                                cause: cause.clone(),
                                peer: peer.clone(),
                                current,
                                followed: true,
                                deferred: deferred.clone(),
                                #[cfg(test)]
                                executed: executed.clone(),
                            })
                        });
                        // Refuse a superseded cut without consuming newer rows.
                        if !current && rules.is_none() {
                            return None;
                        }
                        let inputs = if current { inputs } else { BTreeSet::new() };
                        // A join can race a sibling's retry on their common
                        // source. Reserve the input turns in space order before
                        // evaluating it so both branches use one stable cut.
                        let reservations = if inputs.len() > 1 && !wake {
                            inputs.clone()
                        } else {
                            BTreeSet::new()
                        };
                        Some((
                            id,
                            inputs.clone(),
                            directory.refresh_sources(
                                id,
                                inputs,
                                Some(upstream),
                                reservations,
                                wake,
                                rules,
                            ),
                        ))
                    })
                    .collect::<Vec<_>>();
                for (id, inputs, turn) in turns {
                    let result = turn.await;
                    // A maintenance turn can fence a participant after reservation.
                    // Keep its cause and dependent causes for recovery.
                    if directory.projection_fenced(id, &ancestors[&id]) {
                        blocked.insert(id);
                    } else {
                        match result {
                            Ok(Refreshed::Done) => (),
                            Ok(Refreshed::Departed) => {
                                departed.insert(id);
                            }
                            Ok(Refreshed::Refused {
                                space,
                                was_known,
                                changed,
                            }) => {
                                // Only a queued rule holds the wave back. A
                                // view can wait for the gate on its own, and
                                // the readers in later ranks go on. A wave has
                                // rules only for the edges that tests record
                                // (`EdgeKind::RuleTrigger`).
                                if cut.is_some() {
                                    refused.get_or_insert((space, was_known, changed));
                                } else {
                                    for &input in &inputs {
                                        directory.retry_source(id, input, inputs.clone());
                                    }
                                }
                            }
                            Ok(Refreshed::Failed(_) | Refreshed::Fenced) | Err(_) => failed = true,
                        }
                    }
                }
            }
            let blocked = directory.settlement_blocked(blocked, ancestors);
            let mut finished = Vec::new();
            let deadline = {
                let deferred = deferred.lock().unwrap();
                let complete = pending
                    .iter()
                    .filter(|c| !blocked.contains(&c.consumer) && !deferred.contains_key(&c.id))
                    .map(|c| c.id)
                    .collect::<Vec<_>>();
                if !failed && refused.is_none() {
                    match directory.catalog.finish_rules(&complete) {
                        Ok(()) => {
                            #[cfg(test)]
                            {
                                let executed = executed.lock().unwrap();
                                let mut completed = directory.completed_rules.lock().unwrap();
                                for c in &pending {
                                    if executed.contains(&c.id)
                                        && !blocked.contains(&c.consumer)
                                        && !deferred.contains_key(&c.id)
                                        && !departed.contains(&c.consumer)
                                    {
                                        *completed.entry((c.cut, c.consumer)).or_default() += 1;
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            crate::auth::log_error("Cannot settle rule wave", e);
                            failed = true;
                        }
                    }
                    finished = complete;
                }
                pending
                    .iter()
                    .filter(|c| !blocked.contains(&c.consumer))
                    .filter_map(|c| match deferred.get(&c.id) {
                        Some(&RuleRetry::At(at)) => Some(at),
                        _ => None,
                    })
                    .min()
            };
            if failed {
                // Recovery replays the intact queue before resuming the outbox.
                directory
                    .failed_effects
                    .lock()
                    .unwrap()
                    .extend(&participants);
            }
            {
                let mut waves = directory.waves.lock().unwrap();
                for id in &participants {
                    if waves
                        .reserved
                        .get(id)
                        .is_some_and(|t| Arc::ptr_eq(t, &token))
                    {
                        waves.reserved.remove(id);
                    }
                }
                // A failed wave keeps its rules until a restart. A refused or
                // deferred one keeps those that no fence and no refused plan
                // blocks.
                let deferred = deferred.lock().unwrap();
                for id in owned.into_iter().filter(|_| !failed) {
                    let blocks = matches!(deferred.get(&id), Some(RuleRetry::Reopened))
                        || pending
                            .iter()
                            .find(|item| item.id == id)
                            .is_none_or(|item| blocked.contains(&item.consumer));
                    if finished.contains(&id) {
                        waves.owned.remove(&id);
                    } else if blocks {
                        waves.stall(id, peer.as_ref());
                    }
                }
                token.cancel();
            }
            if failed {
                return;
            }
            if let Some((refused_space, was_known, changed)) = refused
                && let Some(cut) = cut
            {
                let refused = (refused_space, was_known, changed);
                if directory.await_gate(cut.source, refused).await
                    && let Err(e) = directory.resume_cut(cut, peer)
                {
                    crate::auth::log_error("Cannot resume refused rule wave", e);
                }
                return;
            }
            for id in participants.difference(&blocked).copied() {
                if departed.contains(&id) {
                    continue;
                }
                let Ok(turn) = directory.turn(id).await else {
                    directory.deliver_once_admitted(id);
                    continue;
                };
                if turn
                    .slot
                    .live
                    .as_ref()
                    .is_some_and(|l| l.application.pending)
                {
                    directory.deliver(turn);
                }
            }
            if let (Some(at), Some(cut)) = (deadline, cut) {
                let delay =
                    std::time::Duration::from_millis(at.saturating_sub(crate::lifecycle::now()));
                tokio::select! {
                    _ = directory.stop.cancelled() => (),
                    _ = tokio::time::sleep(delay) => {
                        if let Err(e) = directory.resume_cut(cut, peer) {
                            crate::auth::log_error("Cannot resume deferred rule", e);
                        }
                    }
                }
            }
        });
    }

    /// Waits until the gate can admit the space that it `refused`: which space,
    /// whether that was still known here then, and the next change of the gate.
    /// Returns whether the rules that `source` causes can go on.
    async fn await_gate(
        self: &Arc<Self>,
        source: SpaceId,
        (space, was_known, changed): (SpaceId, bool, BoxFuture<'static, ()>),
    ) -> bool {
        let source_departed = self.departed_token(source);
        let refused_departed = self.departed_token(space);
        // Must match the departure predicate of `refresh_once` identically, so
        // that a marked consumer whose gate still knows it (`Some(_)`) cannot
        // make its rules resume in a loop.
        let forgotten = |space: SpaceId| {
            let refusal = self.admit_local(space).err();
            matches!(refusal, Some(GateRefusal::GateClosed { current: None }))
        };
        let departed_now = |space: SpaceId| forgotten(space) && self.has_departed(space);
        if departed_now(source) {
            return false;
        }
        if space != source && departed_now(space) {
            return true;
        }
        // Fires immediately after the `departed_now` pre-check, so that any
        // guard evaluated before `tokio::select!` observes departures between.
        #[cfg(test)]
        run_pre_select_refused_hook(self, space);
        tokio::select! {
            _ = self.stop.cancelled() => false,
            _ = source_departed.cancelled() => false,
            _ = refused_departed.cancelled(), if space != source => !departed_now(source),
            // Never mark a consumer departed on bare `gate.forget()` alone: if
            // `on_close` failed or the space reopens here, keeping the pending
            // rule lets it run on reopen, while an unmount, a close or
            // `SpaceLocation::Elsewhere` resumes and settles it cleanly.
            () = changed => {
                !departed_now(source)
                    && !(space == source
                        && forgotten(space)
                        && (was_known || self.has_departed(space)))
            }
        }
    }

    fn current_cut(&self, cut: RuleCut) -> HostResult<Option<bool>> {
        if self.fenced(cut.source) {
            return Ok(None);
        }
        let last = self.last_cut(cut.source)?;
        Ok(Some(last == (cut.generation, cut.position)))
    }

    /// The generation and the position of the last commit of `source`, which
    /// this server has.
    pub(super) fn last_cut(&self, source: SpaceId) -> HostResult<(u64, u64)> {
        if let Some(head) = self.heads.get(source) {
            let p = head.root.positions();
            return Ok((p.generation, p.space_position));
        }
        let path = super::layout::locate(&self.space_root(source).join("data"), source)?;
        let read = commonfabric_core_store::binding::ParkedRead::open(path.join("space.sqlite"))?;
        let p = read.head();
        Ok((p.generation, p.space_position))
    }

    /// Runs the rules that wait for this cause, with the turns of `held`. The
    /// result names the other spaces whose turns the rules need to run.
    fn fire_queued(
        self: &Arc<Self>,
        mut live: Live,
        turn: RuleTurn,
        held: &BTreeSet<SpaceId>,
    ) -> HostResult<(Live, BTreeSet<SpaceId>)> {
        let space = live.core.space_id();
        let writer = &turn.cause.writer;
        let peer = turn
            .peer
            .as_ref()
            .filter(|p| RuleWriter::new(p.session.principal, Some(p)) == *writer);
        let before = self.last_cut(space)?;
        // The source can change while the rules wait for a turn.
        let current = turn.current && !self.catalog.superseded(&turn.cause)?;
        let _use = self.authority.read().expect("authority turn");
        live.application.writer = peer.map(Arc::downgrade).unwrap_or_default();
        let mut cause = turn.cause.clone();
        cause.depth = self.catalog.chain_depth(&cause)?;
        // The requests that the rules send are part of the chain too, and can be
        // published before the first event.
        let _chain = RunningChain::start(self, space, cause.depth);
        let (mut live, retry, busy) = live.fire_space_issues(
            &cause,
            peer.map(|peer| &**peer),
            current,
            held,
            &self.policy,
        )?;
        // The events can change what further spaces show, and what their rules
        // read. A later event or refusal can commit too, so those rules run for
        // the last commit.
        if self.unpublished_cut(space).is_some_and(|cut| cut != before)
            && (!turn.followed || self.catalog.causes_rules(space)?)
        {
            let (writer, peer) = (writer.clone(), peer.cloned());
            self.invalidate_from(space, Some(RuleCause { writer, peer }))?;
        }
        live.application.writer = Weak::new();
        if let Some(at) = retry
            && busy.is_empty()
        {
            turn.deferred.lock().unwrap().insert(turn.cause.id, at);
        }
        Ok((live, busy))
    }

    // Home projections pin the published cut. A deferred instance projection
    // supplies additional source reservations for a retry, and a rule adds
    // those of the spaces that it has to wait for (VIEW-95).
    fn refresh_sources(
        self: &Arc<Self>,
        id: SpaceId,
        mut homes: BTreeSet<SpaceId>,
        ancestors: Option<Arc<BTreeSet<SpaceId>>>,
        mut spaces: BTreeSet<SpaceId>,
        wake: bool,
        rules: Option<Rules>,
    ) -> tokio::task::JoinHandle<Refreshed> {
        let directory = self.clone();
        spaces.retain(|&space| space == id || !self.elsewhere(space));
        self.tasks.spawn(async move {
            loop {
                let inputs = std::mem::take(&mut homes);
                let ancestors = ancestors.clone();
                let turn =
                    directory.refresh_once(id, inputs, ancestors, &spaces, wake, rules.clone());
                match turn.await {
                    Ok(refreshed) => {
                        if let Refreshed::Failed(error) = &refreshed {
                            crate::auth::log_error("Cannot refresh a space", error);
                        }
                        return refreshed;
                    }
                    // The space has its inputs now. Its rules run again with
                    // these turns too.
                    Err(busy) => spaces.extend(busy),
                }
                #[cfg(test)]
                directory.awaited_sources.send_replace(spaces.clone());
            }
        })
    }

    /// Refreshes a space once, with the turns of `spaces`. The error names other
    /// spaces that a rule has to read and that had no turn to give.
    async fn refresh_once(
        self: &Arc<Self>,
        id: SpaceId,
        homes: BTreeSet<SpaceId>,
        ancestors: Option<Arc<BTreeSet<SpaceId>>>,
        spaces: &BTreeSet<SpaceId>,
        wake: bool,
        rules: Option<Rules>,
    ) -> Result<Refreshed, BTreeSet<SpaceId>> {
        use Refreshed::{Departed, Done, Failed, Fenced, Refused};
        #[cfg(test)]
        {
            *self.refreshes.lock().unwrap().entry(id).or_default() += 1;
        }
        let directory = self.clone();
        let mut held = spaces.clone();
        held.insert(id);
        let source = rules.as_ref().map(Rules::source);
        // The turns of a wave are reserved for it. A run waits for the wave.
        let run = match &rules {
            Some(Rules::Run(attempt)) => Some(attempt.clone()),
            _ => None,
        };
        let runs = run.is_some();
        let upstream = ancestors.as_deref().unwrap_or(&homes);
        let acquire = async {
            let (turns, place) = loop {
                let mut turns = BTreeMap::new();
                let (mut ready, place) = match runs {
                    true => directory.run_place(&held).await,
                    false => Default::default(),
                };
                for &space in &held {
                    let mut turn = match ready.remove(&space) {
                        Some(turn) => turn,
                        None => directory.projection_turn(space).await,
                    };
                    // Waiting here for a space the gate refuses could hold up a
                    // mover draining it, behind a wave that holds its writers,
                    // so the refresh gives its turns up and says when to retry.
                    let changed = directory.gate_changed(space);
                    match directory.admit_local(space) {
                        Ok(permit) => turn.permit = permit,
                        // A rule needs its own space and the one that has changed. It
                        // runs without any other space that the gate refuses.
                        Err(_) if source.is_some() && space != id && source != Some(space) => {
                            continue;
                        }
                        // Outside a wave a view can do without the space, or finds
                        // that it is busy.
                        Err(_) if ancestors.is_none() && space != id => continue,
                        Err(refusal) => {
                            let closed_unknown = matches!(
                                refusal,
                                crate::interconnect::GateRefusal::GateClosed { current: None }
                            );
                            // The wave itself handles a changed space that has
                            // left.
                            if closed_unknown
                                && source != Some(space)
                                && directory.has_departed(space)
                            {
                                return Err(Departed);
                            }
                            let was_known = !closed_unknown;
                            return Err(Refused {
                                space,
                                was_known,
                                changed,
                            });
                        }
                    }
                    turns.insert(space, turn);
                }
                let wave = {
                    let waves = directory.waves.lock().unwrap();
                    let mut reserved = held.iter().filter_map(|id| waves.reserved.get(id));
                    reserved.next().filter(|_| runs).cloned()
                };
                let Some(wave) = wave else {
                    break (turns, place);
                };
                drop((turns, place));
                wave.cancelled().await;
            };
            if runs {
                return Ok((turns, place));
            }
            let permit = directory.deliveries.clone().acquire_owned().await;
            Ok((turns, Place::worker(permit.expect("delivery pool"))))
        };
        let (mut turns, place) = match directory
            .wait_projection(id, wake.then_some(&homes), upstream, acquire)
            .await
        {
            Ok(Some(Ok(ready))) => ready,
            Ok(Some(Err(outcome))) => return Ok(outcome),
            Ok(None) => return Ok(Fenced),
            Err(error) => return Ok(Failed(format!("Cannot recover projection: {error}"))),
        };
        held.retain(|space| turns.contains_key(space));
        let mut turn = turns.remove(&id).expect("target turn");
        tokio::task::spawn_blocking(move || {
            let _place = place;
            #[cfg(any(test, debug_assertions))]
            let _turn = super::remote::Active::enter();
            if turn.slot.fenced()
                || directory.projection_fenced(id, ancestors.as_deref().unwrap_or(&homes))
            {
                return Ok(Fenced);
            }
            let failed = |turn: &Turn, error: String| {
                if turn.slot.fenced() {
                    crate::auth::log_error("Cannot refresh a space", error);
                    return Fenced;
                }
                Failed(error)
            };
            if wake
                && let Err(e) = if turn.slot.live.is_some() {
                    directory.refresh_open(id, &mut turn.slot, Some(&homes))
                } else {
                    turn.slot.wake_for(&directory, id, Some(&homes))
                }
            {
                return Ok(failed(&turn, format!("Cannot wake dependent space: {e}")));
            }
            if rules.is_some() && turn.slot.live.is_none() {
                return Ok(Failed("The space has no active record".into()));
            }
            #[cfg(test)]
            let executed_rule = match &rules {
                Some(Rules::Wave(turn)) => Some((turn.executed.clone(), turn.cause.id)),
                _ => None,
            };
            let mut busy = BTreeSet::new();
            let mut refreshed = Done;
            if turn.slot.live.is_some()
                && let Err(e) = turn.slot.update(|mut live| {
                    *live.application.sources.get_mut() = turns;
                    let mut live = live.refresh_home(homes, &directory.policy)?;
                    match rules {
                        Some(Rules::Wave(turn)) => {
                            (live, busy) = directory.fire_queued(live, turn, &held)?;
                        }
                        Some(Rules::Run(attempt)) => {
                            (live, busy, refreshed) = attempt.fire(&directory, live, &held)?;
                        }
                        None => (),
                    }
                    directory.finish_sources(&mut live)?;
                    Ok(live)
                })
            {
                return Ok(failed(&turn, format!("Home refresh failed: {e}")));
            }
            if !busy.is_empty() {
                return Err(busy);
            }
            #[cfg(test)]
            if let Some((executed, cause_id)) = executed_rule {
                executed.lock().unwrap().insert(cause_id);
            }
            if let Some(attempt) = run
                && matches!(refreshed, Done)
            {
                // The next writer here can need another evaluation for the same
                // change, so this one ends before that writer gets the turn.
                directory.settle_attempt(&attempt);
            }
            // A wave delivers these once all its rules have run.
            if (!wake || runs)
                && turn
                    .slot
                    .live
                    .as_ref()
                    .is_some_and(|l| l.application.pending)
            {
                directory.deliver(turn);
            }
            Ok(refreshed)
        })
        .await
        .unwrap_or_else(|error| Ok(Failed(format!("The refresh did not end: {error}"))))
    }

    /// Delivers a space's pending effects once the gate admits the space.
    pub(super) fn deliver_once_admitted(self: &Arc<Self>, id: SpaceId) {
        let shared = self.clone();
        self.tasks.spawn(async move {
            if let Some(turn) = shared.turn_once_admitted(id).await {
                shared.deliver(turn);
            }
        });
    }

    // One dispatcher owns the live reservations even between writer turns.
    pub(super) fn deliver(self: &Arc<Self>, mut turn: Turn) {
        if self.failed_effects.lock().unwrap().contains(&turn.id) {
            return;
        }
        if let Some(wait) = &turn.slot.delivering {
            wait.notify_one();
            return;
        }
        if self.waves.lock().unwrap().reserved.contains_key(&turn.id) {
            let shared = self.clone();
            let id = turn.id;
            drop(turn);
            self.tasks.spawn(async move {
                if let Some(turn) = shared.turn_once_admitted(id).await {
                    shared.deliver(turn);
                }
            });
            return;
        }
        turn.slot.delivering = Some(Arc::default());
        let (abort, registration) = futures_util::future::AbortHandle::new_pair();
        turn.slot.delivery = Some(abort);
        let shared = self.clone();
        let delivery = async move {
            let permit = tokio::select! {
                biased;
                _ = shared.stop.cancelled() => return,
                permit = shared.deliveries.clone().acquire_owned() => permit.expect("delivery pool"),
            };
            if let Err(error) = shared.drain(turn, permit).await
                && !shared.stop.is_cancelled()
            {
                crate::auth::log_error("Directory effect delivery failed", error);
            }
        };
        self.tasks
            .spawn(futures_util::future::Abortable::new(delivery, registration));
    }

    // Refresh and delivery acquire the space turns before the worker.
    // A sleeping connector owns neither resource.
    async fn wait_delivery(
        &self,
        id: SpaceId,
        signal: &tokio::sync::Notify,
        at: i64,
    ) -> HostResult<(Turn, OwnedSemaphorePermit)> {
        let delay = at.saturating_sub(crate::lifecycle::now() as i64).max(0) as u64;
        tokio::select! {
            biased;
            _ = self.stop.cancelled() => return Err("Directory stopped".into()),
            _ = signal.notified() => (),
            _ = tokio::time::sleep(std::time::Duration::from_millis(delay)) => (),
        }
        tokio::select! {
            _ = self.stop.cancelled() => Err("Directory stopped".into()),
            pair = async {
                let turn = self.turn_once_admitted(id).await?;
                let permit = self.deliveries.clone().acquire_owned().await.expect("delivery pool");
                Some((turn, permit))
            } => pair.ok_or_else(|| "Directory stopped".into()),
        }
    }

    async fn drain(
        self: &Arc<Self>,
        mut turn: Turn,
        mut permit: OwnedSemaphorePermit,
    ) -> HostResult<()> {
        struct Wake(Arc<tokio::sync::Notify>);
        impl std::task::Wake for Wake {
            fn wake(self: Arc<Self>) {
                self.0.notify_one();
            }
        }
        let id = turn.id;
        let signal = turn.slot.delivering.clone().expect("delivery owner");
        let waker = std::task::Waker::from(Arc::new(Wake(signal.clone())));
        let mut suspended = None;
        let mut deadline = None;
        let notices = loop {
            use std::ops::ControlFlow::{Break, Continue};
            let shared = self.clone();
            let waker = waker.clone();
            // Return the dispatcher to the async task before waiting on its
            // channels. A refresh holding this turn may need the last thread.
            let step = tokio::task::spawn_blocking(move || -> HostResult<_> {
                let _permit = permit;
                if shared.failed_effects.lock().unwrap().contains(&id) {
                    turn.slot.delivering = None;
                    return Ok(Break(vec![]));
                }
                turn.slot.wake(&shared, id)?;
                if let Some(live) = turn.slot.live.as_ref() {
                    shared.deliver_calls(id, &live.application.calls.routes);
                }
                while turn
                    .slot
                    .live
                    .as_ref()
                    .is_some_and(|live| live.application.pending || suspended.is_some())
                {
                    if shared.stop.is_cancelled() {
                        return Err("Directory stopped".into());
                    }
                    let mut next = None;
                    turn.slot.update(|live| {
                        let before = live.application.changed.as_ref().map(|c| c.0);
                        let mut live = live.drive_connectors(
                            &shared.policy,
                            &mut suspended,
                            &waker,
                            &mut next,
                            &mut deadline,
                        )?;
                        shared.finish_sources(&mut live)?;
                        let writer = live.application.response_writer.take();
                        if before != live.application.changed.as_ref().map(|c| c.0) {
                            let cause = writer.map(|writer| RuleCause { writer, peer: None });
                            shared.invalidate_from(id, cause)?;
                        }
                        Ok(live)
                    })?;
                    // A wave that reserved the space, or an event, can wait
                    // for this turn. The delivery then goes on after it.
                    if turn.slot.live.as_ref().unwrap().application.pending {
                        return Ok(Continue((0, suspended, deadline)));
                    }
                    if let Some(at) = next {
                        let held = turn.slot.live.as_ref().and_then(|live| live.held_demand());
                        let at = held.map_or(at, |held| at.min(held));
                        return Ok(Continue((at, suspended, deadline)));
                    }
                }
                turn.slot.delivering = None;
                turn.slot.delivery = None;
                let notices = match turn.slot.live.as_ref() {
                    Some(live) => live.notices()?,
                    None => vec![],
                };
                let held = turn.slot.live.as_ref().and_then(|live| live.held_demand());
                shared.schedule_worker(id, deadline.into_iter().chain(held).min());
                Ok(Break(notices))
            })
            .await??;
            match step {
                Break(notices) => break notices,
                Continue((at, dispatcher, worker_deadline)) => {
                    suspended = dispatcher;
                    deadline = worker_deadline;
                    (turn, permit) = self.wait_delivery(id, &signal, at).await?;
                }
            }
        };
        for notice in notices {
            let home = notice.requester;
            // A notice that cannot be written stays in its outbox, and the
            // space's next delivery finds it there.
            let Ok(mut destination) = self.turn(home).await else {
                continue;
            };
            let shared = self.clone();
            let (notice, delivered) = tokio::task::spawn_blocking(move || -> HostResult<_> {
                destination.slot.wake(&shared, home)?;
                let mut delivered = true;
                if destination.slot.home(home) && destination.slot.live.is_some() {
                    destination.slot.update(|live| {
                        let mut live = live.announce(&notice, &mut delivered, &shared.policy)?;
                        shared.finish_sources(&mut live)?;
                        Ok(live)
                    })?;
                    let live = destination.slot.live.as_ref();
                    if live.is_some_and(|live| live.application.pending) {
                        shared.deliver(destination);
                    }
                }
                Ok((notice, delivered))
            })
            .await??;
            if delivered {
                let Ok(mut origin) = self.turn(id).await else {
                    break;
                };
                let shared = self.clone();
                tokio::task::spawn_blocking(move || -> HostResult<()> {
                    origin.slot.wake(&shared, id)?;
                    if origin.slot.live.is_some() {
                        origin
                            .slot
                            .update(|live| live.acknowledge_notice(&notice, &shared.policy))?;
                    }
                    Ok(())
                })
                .await??;
            }
        }
        Ok(())
    }

    /// Runs the calls that `view` reads, for a session that read it before.
    fn fire_read(
        self: &Arc<Self>,
        slot: &mut SpaceSlot,
        peer: &Arc<Peer>,
        instance: SpaceId,
        view: commonfabric_core_ir::plan::ViewId,
    ) -> HostResult<Option<u64>> {
        let installed = slot
            .live
            .as_ref()
            .filter(|live| peer.active() && peer.access(live).is_some())
            .and_then(|live| live.instance_plan(peer, instance, None));
        let Some(installed) = installed.filter(|i| i.plan.views.contains_key(&view)) else {
            return Ok(None);
        };
        let _use = self.authority.read().expect("authority turn");
        let mut held = None;
        slot.update(|mut live| {
            live.application.writer = Arc::downgrade(peer);
            let (mut live, changed, at) =
                live.fire_read_issues(peer, (instance, &installed, view), &self.policy)?;
            held = at;
            live.application.writer = Weak::new();
            self.finish_sources(&mut live)?;
            if changed {
                // Another space can show the rows that these events changed.
                let space = live.core.space_id();
                self.invalidate_from(space, Some(RuleCause::session(peer)))?;
            }
            Ok(live)
        })?;
        Ok(held)
    }

    /// Sends the events of a read when their allowance renews. A session has
    /// one timer for a view, which goes on until nothing is held.
    fn schedule_read(
        self: &Arc<Self>,
        id: SpaceId,
        peer: &Arc<Peer>,
        (instance, view): (SpaceId, commonfabric_core_ir::plan::ViewId),
        at: u64,
    ) {
        if peer.held_reads.lock().unwrap().insert((instance, view.0)) {
            let held = HeldBy::Read { instance, view };
            self.schedule_issue(id, held, at, Arc::downgrade(peer));
        }
    }

    /// Sends the events over their allowance at `at`, when it renews.
    pub(super) fn schedule_issue(
        self: &Arc<Self>,
        id: SpaceId,
        held: HeldBy,
        mut at: u64,
        writer: Weak<Peer>,
    ) {
        let shared = self.clone();
        self.tasks.spawn(async move {
            let mut delay = at.saturating_sub(crate::lifecycle::now());
            loop {
                let turn = tokio::select! {
                    _ = shared.stop.cancelled() => return,
                    turn = async {
                        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                        shared.turn_once_admitted(id).await
                    } => turn,
                };
                let Some(mut turn) = turn else {
                    return held.release(&writer);
                };
                let host = shared.clone();
                let session = writer.clone();
                let retry = tokio::task::spawn_blocking(move || {
                    let retry = host.send_held(&mut turn, id, held, &session, at);
                    // A read that follows this turn starts a timer of its own.
                    if !matches!(retry, Ok(HeldRetry::Busy | HeldRetry::At(_))) {
                        held.release(&session);
                    }
                    let live = turn.slot.live.as_ref();
                    if live.is_some_and(|l| l.application.pending) {
                        host.deliver(turn);
                    }
                    retry
                })
                .await;
                match retry {
                    Ok(Ok(HeldRetry::Done)) => return,
                    Ok(Ok(HeldRetry::At(next))) => {
                        at = next;
                        delay = at.saturating_sub(crate::lifecycle::now());
                    }
                    Ok(Ok(HeldRetry::Busy)) => {
                        // Keep the original deadline as the scan identity.
                        delay = 50;
                        #[cfg(test)]
                        shared.issue_busy.notify_one();
                    }
                    Ok(Err(error)) => {
                        return crate::auth::log_error("Cannot retry deferred issue", error);
                    }
                    Err(error) => {
                        held.release(&writer);
                        return crate::auth::log_error("Deferred issue task failed", error);
                    }
                }
            }
        });
    }

    fn send_held(
        self: &Arc<Self>,
        turn: &mut Turn,
        id: SpaceId,
        held: HeldBy,
        session: &Weak<Peer>,
        at: u64,
    ) -> HostResult<HeldRetry> {
        // A person who left sends the event with their next read, unless the
        // event is bound to the session that ended.
        let peer = session.upgrade();
        let reader = peer.as_ref().filter(|p| p.active());
        if matches!(held, HeldBy::Read { .. }) && reader.is_none() {
            return Ok(HeldRetry::Done);
        }
        if let Err(error) = turn.slot.wake(self, id) {
            if retryable_wake(&*error) {
                return Ok(HeldRetry::Busy);
            }
            return Err(error);
        }
        let ingress = match (held, reader) {
            (HeldBy::Commit(ingress), _) => ingress,
            (HeldBy::Read { instance, view }, Some(peer)) => {
                let next = self.fire_read(&mut turn.slot, peer, instance, view)?;
                return Ok(next.map_or(HeldRetry::Done, HeldRetry::At));
            }
            (HeldBy::Read { .. }, None) => return Ok(HeldRetry::Done),
        };
        let live = turn.slot.live.as_ref();
        if live.is_none_or(|l| l.application.issue_deadlines.get(&ingress) != Some(&at)) {
            return Ok(HeldRetry::Done);
        }
        let _use = self.authority.read().expect("authority turn");
        turn.slot.update(|mut live| {
            live.application.writer = session.clone();
            let (mut live, _) =
                live.drain_issue_scan(Some(ingress), peer.as_deref(), &self.policy)?;
            live.application.writer = Weak::new();
            self.finish_sources(&mut live)?;
            Ok(live)
        })?;
        Ok(HeldRetry::Done)
    }

    fn schedule_worker(self: &Arc<Self>, id: SpaceId, deadline: Option<i64>) {
        // Keep one wake-up per space, including while its writer is parked.
        // A completed request must not keep either a timer or the writer alive.
        let mut timers = self.worker_timers.lock().expect("worker timers");
        if let Some(previous) = timers.remove(&id) {
            previous.abort();
        }
        if let Some(at) = deadline {
            let shared = self.clone();
            let timer = self.tasks.spawn(async move {
                let delay = at.saturating_sub(crate::lifecycle::now() as i64).max(0) as u64;
                let turn = tokio::select! {
                    _ = shared.stop.cancelled() => return,
                    turn = async {
                        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                        shared.turn_once_admitted(id).await
                    } => turn,
                };
                let Some(mut turn) = turn else {
                    return;
                };
                if let Some(live) = &mut turn.slot.live {
                    live.application.pending = true;
                }
                shared.deliver(turn);
            });
            timers.insert(id, timer.abort_handle());
        }
    }

    #[cfg(test)]
    pub(super) fn completed_rule_count(&self, cut: RuleCut, consumer: SpaceId) -> usize {
        self.completed_rules
            .lock()
            .unwrap()
            .get(&(cut, consumer))
            .copied()
            .unwrap_or(0)
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn serve(
        &self,
        slot: &mut SpaceSlot,
        peer: &Arc<Peer>,
        request: Request,
        extensions: Options,
        compiled: super::source::Compilations,
        admission: Admission,
        write: &mut bool,
    ) -> HostResult<()> {
        self.serve_with_permit(
            slot, &mut None, peer, request, extensions, compiled, admission, write,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn serve_with_permit(
        &self,
        slot: &mut SpaceSlot,
        permit: &mut Option<WritePermit>,
        peer: &Arc<Peer>,
        mut request: Request,
        extensions: Options,
        compiled: super::source::Compilations,
        mut admission: Admission,
        write: &mut bool,
    ) -> HostResult<()> {
        let presented = admission.presented;
        let Some(live) = slot.live.as_mut() else {
            peer.refuse(&request);
            return Ok(());
        };
        let actor = peer.session.principal;
        let id = live.core.space_id();

        let branch = extensions.branch;
        let membership = match &request {
            Request::Describe(_)
            | Request::Resolve(..)
            | Request::View(
                ClientMessage::Subscribe(_)
                | ClientMessage::Window(_)
                | ClientMessage::Unsubscribe(_),
                _,
            ) if branch.is_none() => peer.read_access(live),
            Request::Describe(_)
            | Request::Resolve(..)
            | Request::View(ClientMessage::Subscribe(_) | ClientMessage::Window(_), _) => {
                peer.direct_read(live)
            }
            _ => peer.access(live),
        };
        let invitation = matches!(&request,Request::View(ClientMessage::Subscribe(m),o) if m.instance == live.instance && m.view==5 && o.once)
            || matches!(&request,Request::View(ClientMessage::Event(m),_) if m.instance == live.instance && m.handler==SpaceVerbId::Redeem as u32);
        let publication = branch.is_none()
            && peer.verified.covers(&id)
            && match &request {
                Request::View(ClientMessage::Subscribe(m), _) => {
                    m.instance == live.instance && m.view == 16
                }
                Request::Resolve(_, Some(a)) => {
                    a.entity() == Some(&commonfabric_core_address::Entity::SpaceInstance)
                        && a.tokens() == ["releases"]
                        && live.core.store().list_publications()?.iter().any(|p| {
                            p.audience
                        == commonfabric_core_exec::space_instance::following::Audience::Everyone
                        })
                }
                _ => false,
            };
        if peer.registry.principal(&peer.token).is_none()
            || membership.is_none() && !invitation && !publication
            || invitation
                && (branch.is_some() || peer.session.acts_for || !peer.verified.owner_metadata())
            || branch.is_some_and(|id| live.branch(peer, id).is_none())
        {
            peer.refuse(&request);
            return Ok(());
        }
        let access = membership.unwrap_or(Role::Sender);
        if let Request::View(ClientMessage::Event(m), _) = &request {
            let now = crate::lifecycle::now() as f64;
            // Control refreshes and branch-targeted application events have no
            // labeled argument channel here. Reserved ~space verbs check
            // write_bound after reviewed-verb evidence admission below.
            let refused = if peer.verified.live(now as u64).is_err() {
                Some(ReasonClass::ENDED)
            } else if peer.verified.write_bound().is_none() {
                None
            } else if branch.is_some() {
                Some(ReasonClass::Unsupported(Unsupported::Branch))
            } else {
                crate::exec_core::is_refresh(m).then_some(ReasonClass::SCOPE)
            };
            if let Some(class) = refused {
                let mut batch = frame();
                batch.outcomes.push(EventOutcome {
                    client_event_id: m.client_event_id.clone(),
                    kind: crate::queue::rejected(class),
                });
                peer.send(batch.encode_batch(live.generation, &[])?);
                return Ok(());
            }
            if !m.created_at_ms.is_finite()
                || m.created_at_ms
                    < now
                        - commonfabric_core_store::events::AdmissionConfig::default()
                            .retry_window_ms as f64
                || m.created_at_ms > now + self.policy.clock_lead_ms.unwrap_or(60_000) as f64
            {
                if invitation {
                    peer.refuse(&request);
                    return Ok(());
                }
                let mut f = frame();
                f.outcomes.push(EventOutcome {
                    client_event_id: m.client_event_id.clone(),
                    kind: crate::queue::rejected(ReasonClass::Expired),
                });
                peer.send(ServerMessage::Frame(f).encode()?);
                return Ok(());
            }
        }
        if let Request::View(
            ClientMessage::DesignateRoot {
                client_event_id,
                instance,
                ..
            },
            _,
        ) = &request
        {
            let target = instance
                .as_deref()
                .and_then(|bytes| SpaceId::try_from(bytes).ok());
            if branch.is_none()
                && access.is_owner()
                && peer.verified.unrestricted()
                && !peer.session.acts_for
                && peer.verified.live(crate::lifecycle::now()).is_ok()
                && let Some(target) = target
                && live.inspect_plan(peer, target, |_, _| ()).is_some()
                && live.core.designate_root(
                    actor,
                    client_event_id,
                    commonfabric_core_ir::identity::Id::from_bytes(target),
                )?
            {
                if let Err(refusal) = self.finish_administrative(slot, peer, permit)? {
                    return peer.refuse_permit(&request, refusal);
                }
                let live = slot.live.as_mut().expect("live directory entry");
                let reply = EventOutcome {
                    client_event_id: client_event_id.clone(),
                    kind: crate::protocol::Outcome::Committed {
                        allocations: vec![],
                    },
                };
                live.publish(peer, Some(reply), true, None, Publication::Merge)?;
            } else {
                peer.refuse(&request);
            }
            return Ok(());
        }
        if let Request::Editor(control) = &request {
            if peer.engine
                && branch.is_none()
                && access.can_read()
                && peer.verified.unrestricted()
                && !peer.session.acts_for
            {
                let mut refused = None;
                slot.update(|live| {
                    live.editor_turn(peer, control.clone(), &self.policy, permit, &mut refused)
                })?;
                if let Some(refusal) = refused {
                    return peer.refuse_permit(&request, refusal);
                }
                return Ok(());
            }
            peer.refuse(&request);
            return Ok(());
        }
        let mut invocation = None;
        let mut upgraded = None;
        if branch.is_none()
            && let Request::View(message, options) = &request
        {
            // Only browser sessions use the queue wire format. A checked row
            // export keeps its RowBinding even on a browser connection.
            let queued = |sub| {
                !live
                    .subscribers
                    .get(&peer.id)
                    .is_some_and(|s| s.demands.contains_key(&sub))
                    && live.engine.as_ref().is_some_and(|e| e.has_client(peer))
            };
            let session = match message {
                ClientMessage::Event(event) if event.instance != live.instance => {
                    invocation = super::engine::invocation(
                        live,
                        peer,
                        event,
                        &self.policy,
                        access == Role::Sender,
                    );
                    // A handler number may resolve to an exported verb even
                    // when the signed request did not explicitly name one.
                    if !matches!(invocation, Some(super::engine::Invocation::Export(_)))
                        && let Some(plan) = event.plan
                        && let Ok(instance) = event.instance.as_slice().try_into()
                    {
                        let hash = commonfabric_core_ir::plan::PlanHash(plan);
                        if live.application.directory_mount(peer, instance, hash)
                            || live
                                .engine
                                .as_ref()
                                .is_some_and(|e| e.mounted(peer, instance, hash))
                        {
                            peer.verified.mark_ui_dispatch(event);
                        }
                    }
                    if !matches!(invocation, Some(super::engine::Invocation::Export(_))) {
                        upgraded = super::engine::upgraded_plan(
                            live,
                            peer,
                            event,
                            &self.policy,
                            invocation.is_some(),
                        )?;
                    }
                    invocation.is_none()
                }
                ClientMessage::Subscribe(m)
                    if peer.engine && !options.rows && m.instance != live.instance =>
                {
                    m.instance
                        .as_slice()
                        .try_into()
                        .ok()
                        .and_then(|instance| live.instance_plan(peer, instance, None))
                        .is_none_or(|installed| {
                            use crate::exec_core::{install, window::DeliveryKind};
                            let store = live.core.store();
                            let lineage = installed.plan.header.lineage;
                            install::primary(&live.core, lineage, installed.hash)
                                && match live.application.delivery_kind(store, &installed, m) {
                                    DeliveryKind::Session => true,
                                    // A configured root gets its member inputs and
                                    // editor state from the installed descriptor.
                                    DeliveryKind::Directory => {
                                        install::configured(live.core.store(), lineage).is_ok_and(
                                            |owner| {
                                                owner.is_some_and(|row| {
                                                    row.id.as_bytes().as_slice() == m.instance
                                                })
                                            },
                                        )
                                    }
                                    DeliveryKind::Indexed
                                    | DeliveryKind::Rows
                                    | DeliveryKind::Demand => false,
                                }
                        })
                }
                ClientMessage::Window(m) => peer.engine && queued(m.sub_id),
                ClientMessage::Unsubscribe(m) => peer.engine && queued(m.sub_id),
                _ => false,
            };
            if session {
                if !access.can_read() || !peer.verified.unrestricted() || peer.session.acts_for {
                    peer.refuse(&request);
                    return Ok(());
                }
                let mut message = message.clone();
                if let ClientMessage::Event(event) = &mut message
                    && let Some((hash, arguments)) = upgraded
                {
                    event.plan = Some(hash.0);
                    event.arguments = arguments;
                }
                if let ClientMessage::Subscribe(m) = &mut message
                    && (options.generation.is_some_and(|g| g != live.generation)
                        || m.positions.is_some_and(|p| {
                            p.space
                                > live
                                    .reader
                                    .borrow_mut()
                                    .read(|s| Ok(s.image_positions()?.space_position))
                                    .unwrap_or_default()
                        }))
                {
                    m.positions = None;
                }
                // The queue delivers the view. The directory sends the events
                // of the calls that the view reads for this person. The queue
                // refuses a single read that finds no place in the session.
                let admitted = |sub_id: &u32| {
                    let subs = peer.subs.lock().expect("session subscriptions");
                    !options.once
                        || !subs.contains_key(sub_id)
                            && subs.len() < peer.limits.max_subscriptions_per_session
                };
                let read = match &message {
                    ClientMessage::Subscribe(m) if admitted(&m.sub_id) => {
                        let view = commonfabric_core_ir::plan::ViewId(m.view);
                        let instance = m.instance.as_slice().try_into().ok();
                        instance
                            .and_then(|i| Some((i, live.instance_plan(peer, i, None)?)))
                            .filter(|(_, installed)| installed.sends_on_read(view))
                            .map(|(instance, installed)| (m.sub_id, instance, installed, view))
                    }
                    _ => None,
                };
                let stage = read.as_ref().map(|_| StageGuard::begin(id, peer, live));
                let mut refused = None;
                let mut turn = |slot: &mut SpaceSlot, message, permit: &mut Option<WritePermit>| {
                    slot.update(|live| {
                        live.engine_turn(
                            peer,
                            message,
                            options.once,
                            &self.policy,
                            permit,
                            &mut refused,
                        )
                    })
                };
                turn(slot, message, permit)?;
                if let Some((sub_id, instance, installed, view)) = read {
                    let subscribed = peer
                        .subs
                        .lock()
                        .expect("session subscriptions")
                        .get(&sub_id)
                        == Some(&id.to_vec());
                    let mut held = None;
                    // The queue can have no session left for this browser.
                    let connected = slot
                        .live
                        .as_ref()
                        .and_then(|live| live.engine.as_ref())
                        .is_some_and(|engine| engine.has_client(peer));
                    if subscribed || options.once && connected {
                        slot.update(|mut live| {
                            live.application.writer = Arc::downgrade(peer);
                            let (live, changed, at) = live.fire_read_issues(
                                peer,
                                (instance, &installed, view),
                                &self.policy,
                            )?;
                            held = at;
                            *write |= changed;
                            Ok(live)
                        })?;
                    }
                    if let Err(refusal) = finish_permit(permit) {
                        drop(stage);
                        if subscribed {
                            let end = crate::protocol::UnsubscribeMessage { sub_id };
                            turn(slot, ClientMessage::Unsubscribe(end), permit)?;
                        }
                        return peer.refuse_permit(&request, refusal);
                    }
                    if let Some(stage) = stage {
                        stage.flush();
                    }
                    let directory = slot
                        .live
                        .as_ref()
                        .and_then(|live| live.application.directory.upgrade());
                    if let (Some(at), Some(directory)) = (held, directory) {
                        directory.schedule_read(id, peer, (instance, view), at);
                    }
                    return Ok(());
                }
                if let Some(refusal) = refused {
                    return peer.refuse_permit(&request, refusal);
                }
                return Ok(());
            }
        }
        let mut stated = None;
        if let Some((hash, arguments)) = upgraded
            && let Request::View(ClientMessage::Event(event), _) = &mut request
        {
            let arguments = std::mem::replace(&mut event.arguments, arguments);
            stated = Some((event.plan.replace(hash.0), arguments));
        }
        // Row clients and browser mounts resolve the same viewer-dependent
        // classes, including on the first one-shot read by a new member.
        if branch.is_none()
            && access.can_read()
            && !peer.session.acts_for
            && let Request::View(ClientMessage::Subscribe(m), _) = &request
            && m.instance != live.instance
            && let Ok(instance) = m.instance.as_slice().try_into()
        {
            slot.update(|live| live.prepare_view(peer, instance, &self.policy))?;
        }
        let live = slot.live.as_mut().expect("live directory entry");
        let response = match &request {
            Request::PatternReview(m, instance, action) if branch.is_none() => {
                live.review_pattern(peer, m, *instance, *action, &self.policy)
            }
            Request::Review(m)
                if access.is_owner()
                    && reviewed_verb(m.verb_id).is_some_and(|v| peer.permits(v)) =>
            {
                super::review::issue(&mut live.core, peer.session, m)?
            }
            Request::Source(commonfabric_core_abi::source::SourceMessage::FetchSource {
                request_id,
                plan_hash,
                ..
            }) if peer.engine
                && !access.is_owner()
                && access.can_read()
                && peer.verified.unrestricted()
                && !peer.session.acts_for =>
            {
                if !access.is_owner()
                    && !live
                        .engine
                        .as_ref()
                        .is_some_and(|engine| engine.delivered(peer, *plan_hash))
                    && !super::plan_files::current_delivery(
                        live,
                        peer,
                        commonfabric_core_ir::plan::PlanHash(*plan_hash),
                    )
                {
                    peer.refuse(&request);
                    return Ok(());
                }
                return slot.update(|mut live| {
                    use crate::source::{
                        SaveError,
                        wire::{Fetched, fetched},
                    };
                    use commonfabric_core_abi::source::{SourceMessage, SourceResult};
                    let store = live.core.into_store()?;
                    let result = match Fetched::read(
                        &store,
                        commonfabric_core_ir::plan::PlanHash(*plan_hash),
                    )
                    .and_then(fetched)
                    {
                        Ok(found) => found,
                        Err(SaveError::NoSource) => SourceResult::NoSource,
                        Err(_) => SourceResult::Refused,
                    };
                    live.core = commonfabric_core_exec::space_instance::SpaceInstance::open(
                        store,
                        self.policy.sender_role,
                    )?;
                    self.policy.configure(&mut live.core);
                    if let Some(bytes) = (SourceMessage::SourceReply {
                        seq: 1,
                        request_id: *request_id,
                        plan_hash: *plan_hash,
                        result,
                    })
                    .encode()
                    {
                        peer.send(bytes);
                    } else {
                        peer.refuse(&request);
                    }
                    Ok(live)
                });
            }
            Request::Source(m) if access.is_owner() => {
                let (reply, changed) = live.source_request(peer, m, &extensions, compiled)?;
                if changed && let Err(refusal) = self.finish_administrative(slot, peer, permit)? {
                    return peer.refuse_permit(&request, refusal);
                }
                if let Some(bytes) = reply {
                    peer.send(bytes);
                } else {
                    peer.refuse(&request);
                }
                if changed {
                    let live = slot.live.as_mut().expect("live directory entry");
                    live.publish(peer, None, true, branch, Publication::Private)?;
                }
                return Ok(());
            }
            Request::Resolve(m, Some(address)) => live
                .resolve(access, address, peer, branch)
                .and_then(|result| {
                    peer.resolved.lock().unwrap().resolved(&result);
                    peer.ids.lock().unwrap().resolved(&result);
                    ResolvedMessage {
                        seq: 1,
                        request_id: m.request_id,
                        result,
                    }
                    .encode()
                }),
            Request::Describe(m) if m.instance == live.instance => {
                let mut description = views::describe(m.request_id, access, peer, live);
                description.existence = peer.verified.entry(views::space_label(live, peer));
                if let Some(merge) = description.exports.iter_mut().find(|e| e.name == "merge") {
                    merge.result = Some(super::admin::merge_result());
                }
                description
                    .encode()
                    .inspect(|_| peer.ids.lock().unwrap().sent(id, m.instance))
            }
            Request::Describe(m) => crate::describe::describe_path(
                live.core.store(),
                m,
                &live.path_reader(peer, branch),
                |m, names| {
                    let p = live.instance_plan(peer, m.instance, branch)?;
                    let mut d = p.describe(m, access, peer, &live.core, names)?;
                    d.system = self.policy.supplied.contains(p.hash);
                    for e in &mut d.exports {
                        if e.callable.is_some() {
                            e.needs_person |= self
                                .policy
                                .reviews(p.hash, commonfabric_core_ir::plan::VerbId(e.id));
                        }
                    }
                    // RULING-PENDING(LABEL-100) Use the very existence check
                    // that admitted this description, including child instances.
                    d.existence = Some(peer.verified.entry(p.existence)?);
                    if branch.is_none()
                        && let Some(files) = live
                            .core
                            .store()
                            .source_bundle(p.hash)
                            .ok()?
                            .and_then(|v| v.files)
                        && let Some(text) = files
                            .modules
                            .get(&files.entry)
                            .and_then(|b| std::str::from_utf8(b).ok())
                    {
                        crate::describe::descriptions(&mut d, text);
                    }
                    Some((crate::plans::verified::Declared::Verified(p.plan), d))
                },
                |d| {
                    let bytes = d.encode()?;
                    if bytes.len()
                        > commonfabric_core_protocol::MAX_FRAME_BYTES
                            - peer.verified.description_suffix_bytes
                    {
                        return None;
                    }
                    let mut ids = peer.ids.lock().unwrap();
                    ids.sent(id, m.instance);
                    for origin in d.origins.iter().flat_map(|o| o.values()) {
                        ids.sent(id, origin.instance);
                    }
                    Some(bytes)
                },
            ),
            Request::View(ClientMessage::Subscribe(m), options)
                if access.can_read()
                    || options.once
                    || m.instance == live.instance && matches!(m.view, 1 | 16) =>
            {
                // A socket dispatches one request at a time. Other writers can
                // only remove subscriptions while this projection runs.
                let available = {
                    let subs = peer.subs.lock().expect("session subscriptions");
                    match subs.get(&m.sub_id) {
                        None => subs.len() < peer.limits.max_subscriptions_per_session,
                        // A discontinuity prompts one replacement baseline on the same ID.
                        Some(space) => {
                            space == &id
                                && !options.once
                                && m.positions.is_none()
                                && live
                                    .subscribers
                                    .get(&peer.id)
                                    .and_then(|s| s.demands.get(&m.sub_id))
                                    .is_some_and(|d| d.resumed)
                        }
                    }
                };
                let left = admission.left.as_ref();
                let once =
                    available && options.once && branch.is_none() && m.instance != live.instance;
                let evaluate = || Found::evaluate(live, peer, m, options, branch, presented);
                let step = if !available {
                    None
                } else if let Some(outside) = admission.outside.take().filter(|_| once) {
                    Some(outside.step(live, &self.policy, peer, (m, options), left))
                } else {
                    Some(Outside::to_the_end(left, evaluate))
                };
                let found = match step {
                    None => None,
                    Some(Step::Answer(found)) => {
                        if once && crate::exec_core::cursor::check_loads() {
                            outside::check_copy(live, &self.policy, peer, m, options, &found);
                        }
                        let Found {
                            demand,
                            dictionaries,
                        } = *found;
                        demand.map(|(demand, rows)| (demand, rows, dictionaries))
                    }
                    Some(Step::Outside) => return Ok(()),
                    Some(Step::Left) => {
                        // A statement that ended early can leave a gap in what the
                        // read has gathered, so that all of it is dropped.
                        live.application.forget_reads();
                        return Ok(());
                    }
                    Some(Step::Busy) => {
                        peer.busy(&request);
                        return Ok(());
                    }
                };
                if let Some((mut demand, rows, dictionaries)) = found {
                    let Some(rows) = rows else {
                        if live.application.busy_sources.borrow().is_empty() {
                            peer.refuse_bound(&request, demand.limit());
                        } else {
                            peer.busy(&request);
                            live.application.forget_reads();
                        }
                        return Ok(());
                    };
                    if let Some(app) = &demand.application {
                        // Only a live subscription can replace a fallback on refresh.
                        if options.once
                            && !app
                                .dependencies
                                .is_disjoint(&live.application.busy_sources.borrow())
                        {
                            peer.busy(&request);
                            live.application.forget_reads();
                            return Ok(());
                        }
                    }
                    let first = ServerMessage::First(FirstMessage {
                        seq: 1,
                        sub_id: m.sub_id,
                        request_id: m.request_id,
                        positions: demand.positions(live.positions_for(peer, branch)),
                        dictionaries,
                        rows,
                        support_rows: vec![],
                        changes: demand.application.as_mut().and_then(|app| app.paint()),
                    });
                    let bytes = crate::protocol::with_restore(
                        first.encode()?,
                        live.generation,
                        if peer.verified.restore_gap {
                            live.journal_gap_gen
                        } else {
                            0
                        },
                    )?;
                    {
                        let mut ids = peer.ids.lock().unwrap();
                        if options.once {
                            if let ServerMessage::First(m) = &first {
                                ids.once(id, m);
                            }
                            if let Some(app) = &demand.application {
                                ids.sent(id, app.instance());
                            }
                        } else {
                            ids.delivery(id, &first);
                            if let Some(app) = &mut demand.application {
                                ids.target(id, m.sub_id, app.instance());
                                if let Some(inputs) = app.take_session_inputs() {
                                    ids.session_inputs(id, m.sub_id, inputs);
                                }
                            }
                        }
                    }
                    let issues = demand
                        .application
                        .as_ref()
                        .filter(|_| branch.is_none())
                        .and_then(|read| read.user_issues(live, peer));
                    let mut activation = None;
                    if !options.once {
                        activation = demand
                            .application
                            .as_ref()
                            .filter(|_| {
                                branch.is_none() && !live.application.effects.specs().is_empty()
                            })
                            .and_then(|read| read.activation(live, peer, &demand.parameters));
                        peer.subs
                            .lock()
                            .expect("session subscriptions")
                            .insert(m.sub_id, id.to_vec());
                        live.prune_subscribers();
                        let subscriber =
                            live.subscribers
                                .entry(peer.id)
                                .or_insert_with(|| Subscriber {
                                    peer: Arc::downgrade(peer),
                                    demands: BTreeMap::new(),
                                });
                        subscriber.demands.insert(m.sub_id, demand);
                        subscriber.refresh_presence(id, peer);
                    }
                    if let Some((instance, installed, view)) = issues {
                        let mut held = None;
                        let stage = StageGuard::begin(id, peer, live);
                        peer.send_for(id, bytes);
                        slot.update(|mut live| {
                            live.application.writer = Arc::downgrade(peer);
                            let (live, changed, at) = live.fire_read_issues(
                                peer,
                                (instance, &installed, view),
                                &self.policy,
                            )?;
                            held = at;
                            *write |= changed;
                            if let Some(calls) = activation {
                                live.activate(peer, m.sub_id, calls, &self.policy)
                            } else {
                                Ok(live)
                            }
                        })?;
                        if let Err(refusal) = finish_permit(permit) {
                            drop(stage);
                            if !options.once
                                && let Some(live) = slot.live.as_mut()
                            {
                                undo_subscribe(live, peer, id, m.sub_id);
                            }
                            return peer.refuse_permit(&request, refusal);
                        }
                        stage.flush();
                        let directory = slot
                            .live
                            .as_ref()
                            .and_then(|live| live.application.directory.upgrade());
                        if let (Some(at), Some(directory)) = (held, directory) {
                            directory.schedule_read(id, peer, (instance, view), at);
                        }
                        return Ok(());
                    }
                    if let Some(activation) = activation {
                        let stage = StageGuard::begin(id, peer, live);
                        peer.send_for(id, bytes);
                        slot.update(|live| {
                            live.activate(peer, m.sub_id, activation, &self.policy)
                        })?;
                        if let Err(refusal) = finish_permit(permit) {
                            drop(stage);
                            if !options.once
                                && let Some(live) = slot.live.as_mut()
                            {
                                undo_subscribe(live, peer, id, m.sub_id);
                            }
                            return peer.refuse_permit(&request, refusal);
                        }
                        stage.flush();
                        return Ok(());
                    }
                    Some(bytes)
                } else {
                    None
                }
            }
            Request::View(ClientMessage::Window(m), _) => {
                let Some(mut subscriber) = live.subscribers.remove(&peer.id) else {
                    peer.refuse(&request);
                    return Ok(());
                };
                let mut batch = frame();
                let branch = subscriber.demands.get(&m.sub_id).and_then(|d| d.branch);
                let mut deferred = false;
                let left = admission.left.as_ref();
                let mut ended = false;
                let delta = subscriber.demands.get_mut(&m.sub_id).and_then(|d| {
                    let old = std::mem::replace(&mut d.window, m.window.clone());
                    let was_deferred = d.application.as_ref().is_some_and(|read| read.deferred);
                    let bytes = Left::during(left, || {
                        d.release(live, peer, m.sub_id, &mut batch.dictionaries, true)
                    });
                    ended = left.is_some_and(Left::is_set);
                    if ended {
                        return None;
                    }
                    if bytes.is_none() {
                        // The view keeps its earlier window and state.
                        d.window = old;
                        if let Some(read) = &mut d.application {
                            deferred = std::mem::replace(&mut read.deferred, was_deferred);
                        }
                    } else if let Some(read) = &d.application {
                        live.queue_missing_requests(peer, m.sub_id, read);
                    }
                    bytes.map(|bytes| (bytes, d.positions(live.positions_for(peer, branch))))
                });
                let bound = subscriber.demands.get(&m.sub_id).and_then(Demand::limit);
                if ended {
                    // The view has taken over a part of the new window, and its
                    // session is about to end the subscription.
                    live.subscribers.insert(peer.id, subscriber);
                    undo_subscribe(live, peer, id, m.sub_id);
                    live.application.forget_reads();
                    return Ok(());
                }
                if deferred {
                    live.subscribers.insert(peer.id, subscriber);
                    peer.busy(&request);
                    live.application.forget_reads();
                    return Ok(());
                }
                if let Some((delta, positions)) = delta {
                    subscriber.refresh_presence(id, peer);
                    batch.deltas.push(SubscriptionDelta {
                        sub_id: m.sub_id,
                        request_id: Some(m.request_id),
                        positions,
                        delta,
                    });
                    let result = live.send_batch(
                        peer,
                        batch,
                        &[],
                        &[],
                        Some(&mut subscriber),
                        &Release::default(),
                    );
                    live.subscribers.insert(peer.id, subscriber);
                    result?;
                    return Ok(());
                } else {
                    live.subscribers.insert(peer.id, subscriber);
                    peer.refuse_bound(&request, bound);
                    return Ok(());
                }
            }
            Request::View(ClientMessage::Unsubscribe(m), _) => {
                peer.subs
                    .lock()
                    .expect("session subscriptions")
                    .remove(&m.sub_id);
                if let Some(s) = live.subscribers.get_mut(&peer.id) {
                    s.demands.remove(&m.sub_id);
                    peer.update_presence(id, |reads| {
                        reads.directory.remove(&m.sub_id);
                    });
                    peer.rooms.lock().unwrap().retain(|e| e.sub_id != m.sub_id);
                    if s.demands.is_empty() {
                        live.remove_subscriber(peer.id);
                    }
                }
                return Ok(());
            }
            Request::View(ClientMessage::Event(m), _)
                if m.instance == live.instance && super::requests::is_verb(m.handler) =>
            {
                let mut result = if branch.is_some() {
                    crate::queue::rejected(crate::protocol::ReasonClass::Invalid)
                } else {
                    match super::requests::settle(live, peer, m) {
                        Ok(result) => result,
                        Err(error) => {
                            slot.fence(&*error);
                            return Err(error);
                        }
                    }
                };
                let committed = matches!(
                    &result,
                    crate::protocol::Outcome::Receipt(receipt)
                        if matches!(receipt.disposition, crate::protocol::Disposition::Committed { .. })
                );
                if committed && let Err(refusal) = self.finish_administrative(slot, peer, permit)? {
                    return peer.refuse_permit(&request, refusal);
                }
                let live = slot.live.as_mut().expect("live directory entry");
                // The sender may not be allowed to know that it committed.
                if let crate::protocol::Outcome::Receipt(receipt) = &mut result {
                    live.space_observation(peer, m.handler, receipt)?;
                }
                return live.publish(
                    peer,
                    Some(EventOutcome {
                        client_event_id: m.client_event_id.clone(),
                        kind: result,
                    }),
                    committed,
                    branch,
                    Publication::Requests,
                );
            }
            Request::View(ClientMessage::Event(m), _) if m.instance == live.instance => {
                if (21..=27).contains(&m.handler) {
                    if peer.verified.write_bound().is_some() {
                        return live.publish(
                            peer,
                            Some(EventOutcome {
                                client_event_id: m.client_event_id.clone(),
                                kind: crate::queue::rejected(ReasonClass::Policy),
                            }),
                            false,
                            branch,
                            Publication::Private,
                        );
                    }
                    let mut result = match self.follow_event(live, peer, m, branch) {
                        Ok(out) => out,
                        Err(error) => {
                            slot.fence(&*error);
                            return Err(error);
                        }
                    };
                    // Reads the disposition before the session's bound can hide it.
                    let committed = matches!(&result,crate::protocol::Outcome::Receipt(r) if matches!(r.disposition,crate::protocol::Disposition::Committed{..}));
                    if let crate::protocol::Outcome::Receipt(r) = &mut result {
                        live.space_observation(peer, m.handler, r)?;
                    }
                    if committed && branch.is_none() {
                        if let Err(error) = self.refresh_following(live) {
                            slot.fence(&*error);
                            return Err(error);
                        }
                        if m.handler == 27 {
                            live.retire_engine()?;
                        }
                        if m.handler <= 24 {
                            self.following.changed(id);
                        }
                    }
                    if committed
                        && let Err(refusal) = self.finish_administrative(slot, peer, permit)?
                    {
                        return peer.refuse_permit(&request, refusal);
                    }
                    let live = slot.live.as_mut().expect("live directory entry");
                    return live.publish(
                        peer,
                        Some(EventOutcome {
                            client_event_id: m.client_event_id.clone(),
                            kind: result,
                        }),
                        committed,
                        branch,
                        match m.handler {
                            21..=24 => Publication::Releases,
                            27 => Publication::Space,
                            _ => Publication::Private,
                        },
                    );
                }
                let Some(&(_, verb)) = SPACE_VERBS.iter().find(|(_, v)| *v as u32 == m.handler)
                else {
                    peer.refuse(&request);
                    return Ok(());
                };
                let elsewhere = matches!(
                    verb,
                    SpaceVerbId::RecordDelegation | SpaceVerbId::RevokeDelegation
                ) && (actor.0 != id || branch.is_some());
                let required = views::required_role(verb);
                if elsewhere
                    || !peer.permits(verb)
                    || access < required
                    || (peer.session.acts_for && m.evidence.is_some())
                {
                    if invitation {
                        peer.refuse(&request);
                    } else {
                        let reason = if peer.session.acts_for
                            && (m.evidence.is_some() || reviewed_verb(m.handler).is_some())
                        {
                            ReasonClass::Evidence
                        } else if elsewhere {
                            ReasonClass::NotFound
                        } else {
                            peer.missing_role(live, required)
                        };
                        live.publish(
                            peer,
                            Some(EventOutcome {
                                client_event_id: m.client_event_id.clone(),
                                kind: crate::queue::rejected(reason),
                            }),
                            false,
                            branch,
                            Publication::Space,
                        )?;
                    }
                    return Ok(());
                }
                // RULING-PENDING(IDENT-26) Only issuer-private destinations
                // can absorb a floor. Mutations also check the stored target.
                if peer.verified.write_bound().is_some_and(|floor| {
                    if branch.is_none()
                        && matches!(
                            verb,
                            SpaceVerbId::Branch
                                | SpaceVerbId::Discard
                                | SpaceVerbId::Instantiate
                                | SpaceVerbId::Bind
                                | SpaceVerbId::Remove
                                | SpaceVerbId::Name
                                | SpaceVerbId::Unname
                        )
                    {
                        let private_store = commonfabric_core_kernel::Label {
                            confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(
                                peer.verified.issuer().to_string(),
                            )]],
                            ..Default::default()
                        };
                        !commonfabric_core_kernel::decisions::can_write(&floor, &private_store)
                    } else {
                        true
                    }
                }) {
                    return live.publish(
                        peer,
                        Some(EventOutcome {
                            client_event_id: m.client_event_id.clone(),
                            kind: crate::queue::rejected(ReasonClass::Policy),
                        }),
                        false,
                        branch,
                        Publication::Space,
                    );
                }
                let previous = live.position;
                let membership_position = live.core.membership_position();
                let (mut result, guard) =
                    match live.settle(peer, m, branch, &compiled, verb, presented) {
                        Ok(result) => result,
                        Err(error) => {
                            for subscriber in live.subscribers.values() {
                                if let Some(peer) = subscriber.peer.upgrade() {
                                    peer.closed.cancel();
                                }
                            }
                            slot.fence(&*error);
                            return Err(error);
                        }
                    };
                // Reads the disposition before the session's bound can hide it.
                let committed = matches!(&result,crate::protocol::Outcome::Receipt(r) if matches!(r.disposition,crate::protocol::Disposition::Committed{..}));
                match &mut result {
                    crate::protocol::Outcome::Receipt(r) => {
                        live.space_observation(peer, m.handler, r)?;
                    }
                    crate::protocol::Outcome::Busy { .. } => {
                        peer.await_repeat(&admission, id, &m.client_event_id);
                        live.application.forget_reads();
                    }
                    _ => {}
                }
                if committed && verb == SpaceVerbId::RevokeDelegation {
                    let publish = || {
                        for record in live.core.store().revocations(actor)? {
                            peer.verified.publish(&record)?;
                        }
                        peer.registry.refresh_authority();
                        HostResult::Ok(())
                    };
                    if let Err(error) = publish() {
                        slot.fence(&*error);
                        return Err(error);
                    }
                }
                if committed
                    && live.position > previous
                    && verb != SpaceVerbId::Leave
                    && matches!(m.handler, 1..=3 | 5 | 7 | 8 | 20)
                    && let Err(error) =
                        super::create::checkpoint(&self.space_root(id), id, live.core.store())
                {
                    slot.fence(&*error);
                    return Err(error);
                }
                if let Some(previous) = guard {
                    super::restore::Journal::complete(&mut live.application.journal, previous);
                }
                if invitation && !committed {
                    peer.refuse(&request);
                    return Ok(());
                }
                if committed
                    && matches!(m.handler, 1..=4 | 8)
                    && let Some(q) = self.ingress.lock().unwrap().get_mut(&id)
                {
                    q.refresh(live);
                }
                let changed = live.position > previous
                    || committed && (branch.is_some() || m.handler >= 9 || m.handler == 6);
                if m.handler == SpaceVerbId::Instantiate as u32
                    && let crate::protocol::Outcome::Receipt(r) = &result
                    && let crate::protocol::Disposition::Committed {
                        result: crate::protocol::Shown::Value(call::Value::Bytes(instance)),
                        ..
                    } = &r.disposition
                    && let Ok(instance) = instance.as_slice().try_into()
                {
                    peer.ids.lock().unwrap().sent(id, instance);
                }
                let mut frames = BTreeMap::new();
                let mut ended = Vec::new();
                if matches!(
                    verb,
                    SpaceVerbId::RecordDelegation | SpaceVerbId::RevokeDelegation
                ) {
                    slot.update(|live| live.sync_external(&self.policy))?;
                } else if changed
                    && branch.is_none()
                    && matches!(
                        verb,
                        SpaceVerbId::Grant
                            | SpaceVerbId::Revoke
                            | SpaceVerbId::Leave
                            | SpaceVerbId::Redeem
                    )
                {
                    slot.update(|live| {
                        live.withdraw_reader(peer, &self.policy, &mut ended)?
                            .membership_changed(&self.policy, peer.id, &mut frames)
                    })?;
                } else if committed
                    && changed
                    && branch.is_none()
                    && matches!(verb, SpaceVerbId::Bind | SpaceVerbId::Remove)
                {
                    slot.update(|live| live.bindings_changed(&self.policy))?;
                } else if committed && live.core.deleted() {
                    live.detach_browsers(peer, &mut ended);
                } else if changed && branch.is_none() {
                    if matches!(
                        verb,
                        SpaceVerbId::Branch
                            | SpaceVerbId::Discard
                            | SpaceVerbId::Merge
                            | SpaceVerbId::Recover
                    ) {
                        live.detach_idle_history_caller(peer);
                    }
                    live.retire_engine()?;
                }
                let live = slot.live.as_mut().expect("live directory entry");
                let inserted_member = if committed
                    && changed
                    && matches!(verb, SpaceVerbId::Grant | SpaceVerbId::Redeem)
                {
                    live.core.inserted_member(membership_position).map(|m| m.id)
                } else {
                    None
                };
                let deleted = live.core.deleted();
                let needs_followup = inserted_member.is_some() || deleted;
                let stage = if committed && needs_followup {
                    Some(StageGuard::begin(id, peer, live))
                } else {
                    if committed && let Err(refusal) = finish_permit(permit) {
                        return peer.refuse_permit(&request, refusal);
                    }
                    None
                };
                let event = EventOutcome {
                    client_event_id: m.client_event_id.clone(),
                    kind: result,
                };
                live.release_frames(
                    Some((peer.as_ref(), event)),
                    frames,
                    changed || deleted,
                    branch,
                    if matches!(verb, SpaceVerbId::Bind | SpaceVerbId::Remove)
                        && committed
                        && (live.position > previous || branch.is_some())
                    {
                        let Some(call::Value::Bytes(id)) =
                            commonfabric_core_abi::space::read_arguments(&m.arguments)
                                .and_then(|mut args| args.remove(&1))
                        else {
                            return Err("Missing instance for bind or remove".into());
                        };
                        let instance = id.as_slice().try_into()?;
                        if verb == SpaceVerbId::Remove {
                            if branch.is_none() {
                                self.columns.remove_instance(live.core.space_id(), instance);
                            }
                            Publication::Removed(instance)
                        } else {
                            Publication::Rebind(instance)
                        }
                    } else if !ended.is_empty() {
                        Publication::Departed(peer.id, ended)
                    } else if m.handler == SpaceVerbId::Merge as u32 && live.position > previous {
                        Publication::Merge
                    } else if matches!(m.handler, 5 | 7 | 19 | 20) {
                        Publication::Private
                    } else {
                        Publication::Space
                    },
                )?;
                // An insertion handler can commit and publish its own delta.
                // Queue the membership receipt and its roster first.
                if let Some(member_id) = inserted_member {
                    slot.update(|live| live.member_inserted(member_id, &self.policy))?;
                } else if deleted {
                    self.delete(id, slot)?;
                }
                if let Some(stage) = stage {
                    if let Err(refusal) = finish_permit(permit) {
                        drop(stage);
                        return peer.refuse_permit(&request, refusal);
                    }
                    stage.flush();
                }
                return Ok(());
            }
            Request::View(ClientMessage::Event(m), _) => {
                if branch.is_none()
                    && let Some(target) = m.outcome_target()
                    && let Ok(event) = m.client_event_id.as_slice().try_into()
                {
                    let key = Retry {
                        principal: actor.0,
                        target,
                        event,
                    };
                    if peer.retries.lock().unwrap().contains(&key)
                        && let crate::protocol::SettledState::Found(receipt) = live
                            .application
                            .receipts
                            .query_in(live.core.store(), key, &peer.verified)?
                    {
                        let outcome = EventOutcome {
                            client_event_id: m.client_event_id.clone(),
                            kind: crate::protocol::Outcome::Receipt(Box::new(receipt)),
                        };
                        live.publish(peer, Some(outcome), false, None, Publication::Private)?;
                        return Ok(());
                    }
                }
                // A session whose bound hides the space is never sent its
                // root, yet may write there (IDENT-17). The root is then
                // tested as any other instance it was not sent. Admission
                // still refuses each reference it was not sent.
                let hidden = || peer.access(live).is_some() && peer.direct_read(live).is_none();
                if branch.is_none()
                    && m.plan.is_some()
                    && !peer.ids.lock().unwrap().permits(m)
                    && (!hidden()
                        && live
                            .reader
                            .borrow_mut()
                            .read(|s| s.root_instance())?
                            .is_some_and(|r| r.id.as_bytes() == m.instance.as_slice())
                        || m.instance
                            .as_slice()
                            .try_into()
                            .ok()
                            .is_none_or(|id| live.instance_plan(peer, id, None).is_none()))
                    && target_of(&request).is_none_or(|id| live.withheld(peer, id, None).is_none())
                {
                    peer.refuse(&request);
                    return Ok(());
                }
                if m.instance.len() != 32 {
                    peer.refuse(&request);
                    return Ok(());
                }
                let mut refused = None;
                let mut held = None;
                slot.update(|live| {
                    let effects = live.application.effects.clone();
                    let (mut live, kind, publication) = match invocation {
                        Some(target) => crate::exec_core::SpaceEngine::dispatch_invocation(
                            live,
                            peer,
                            m,
                            target,
                            &self.policy,
                            &effects,
                        )?,
                        None => live.application_event(peer, m, &self.policy, &effects, branch)?,
                    };
                    let missing = std::mem::take(&mut live.application.remote.get_mut().missing);
                    if !missing.is_empty() {
                        if admission.aside.is_some() {
                            held = Some(missing);
                            return Ok(live);
                        }
                        missing.into_keys().for_each(|key| self.remote.need(key));
                    }
                    let committed_write =
                        matches!(&kind, Some(crate::protocol::Outcome::Committed { .. }))
                            || matches!(
                                &kind,
                                Some(crate::protocol::Outcome::Receipt(r))
                                    if matches!(r.disposition, call::Disposition::Committed { .. })
                            );
                    if matches!(&kind, Some(crate::protocol::Outcome::Busy { .. })) {
                        peer.await_repeat(&admission, id, &m.client_event_id);
                        live.application.forget_reads();
                    }
                    let event = kind.map(|kind| EventOutcome {
                        client_event_id: m.client_event_id.clone(),
                        kind,
                    });
                    if matches!(publication, Some(Publication::Session(..))) {
                        *write = false;
                    } else if (*write && (committed_write || publication.is_some()))
                        && let Err(r) = finish_permit(permit)
                    {
                        refused = Some(r);
                        return Ok(live);
                    }
                    let mut replies = vec![];
                    if event.is_some()
                        && let Some(reply) = live.paired_reply(peer, m)?
                    {
                        replies.push((peer.as_ref(), reply));
                    }
                    if let Some(event) = event {
                        replies.push((peer.as_ref(), event));
                    }
                    if !replies.is_empty() || publication.is_some() {
                        live.release(
                            replies,
                            publication.is_some(),
                            branch,
                            publication.unwrap_or(Publication::Private),
                        )?;
                    }
                    Ok(live)
                })?;
                if let Some((missing, aside)) = held.zip(admission.aside) {
                    *write = false;
                    *permit = None;
                    // The event will run from the start, as it was sent.
                    if let Some((plan, arguments)) = stated
                        && let Request::View(ClientMessage::Event(event), _) = &mut request
                    {
                        event.plan = plan;
                        event.arguments = arguments;
                    }
                    *aside.lock().unwrap() = Some(SetAside {
                        request,
                        extensions,
                        slot: admission._slot,
                        missing,
                    });
                    return Ok(());
                }
                if let Some(refusal) = refused {
                    return peer.refuse_permit(&request, refusal);
                }
                return Ok(());
            }
            Request::Outcome(m) => {
                let key = Retry {
                    principal: actor.0,
                    target: m.target,
                    event: m.client_event_id,
                };
                let state =
                    live.lookup(key, peer, admission.branch_outcome.map(|result| *result))?;
                if let Err(refusal) = finish_permit(permit) {
                    return peer.refuse_permit(&request, refusal);
                }
                if matches!(state, crate::protocol::SettledState::Found(_)) {
                    let mut retries = peer.retries.lock().unwrap();
                    retries.insert(key);
                    if retries.len() > peer.limits.max_busy_ids_per_session {
                        retries.pop_first();
                    }
                }
                Settled {
                    seq: 1,
                    request_id: m.request_id,
                    state,
                }
                .encode()
            }
            _ => None,
        };
        if let Some(bytes) = response {
            if let Err(refusal) = finish_permit(permit) {
                if let Request::View(ClientMessage::Subscribe(m), options) = &request
                    && !options.once
                {
                    undo_subscribe(live, peer, id, m.sub_id);
                }
                return peer.refuse_permit(&request, refusal);
            }
            if let Request::Describe(m) = &request
                && branch.is_none()
                && peer.direct()
                && let Some(value) = commonfabric_core_abi::describe::Described::decode(&bytes)
                && value.origins.is_none()
                && let Ok(p) = live.reader.borrow_mut().read(|s| s.image_positions())
            {
                *peer.description.lock().unwrap() = Some(Description {
                    space: id,
                    instance: m.instance,
                    role: access,
                    head: (p.generation, p.batch),
                    value,
                });
            }
            peer.send(bytes);
        } else {
            live.refuse(peer, &request, branch);
        }
        Ok(())
    }
}

pub(super) enum Publication {
    Releases,
    /// A person or their harness changed something about a request.
    Requests,
    Home(BTreeSet<SpaceId>),
    Merge,
    /// The time in seconds. No row, right or plan changed.
    Clock(i64),
    Space,
    Departed(SpaceId, Vec<(u32, u32)>),
    Private,
    Rebind(SpaceId),
    Removed(SpaceId),
    Application(SpaceId, Option<SpaceId>, DeliveryOrigin),
    Session(SpaceId, DeliveryOrigin),
}

impl Live {
    pub(super) fn active_subscriptions(&mut self) -> usize {
        self.prune_subscribers();
        self.subscribers
            .values()
            .map(|s| s.demands.len())
            .sum::<usize>()
            + self
                .engine
                .as_ref()
                .map_or(0, super::engine::Engine::active)
    }

    /// The version that a save with this lock replaces, as of batch `base`,
    /// where its plan is known to come from its stored source. A save without a
    /// lock starts a lineage and replaces nothing.
    fn replaced(
        &self,
        lock: Option<&[u8]>,
        base: u64,
    ) -> HostResult<Option<super::source::Installed>> {
        let Some(lineage) = lock
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|json| commonfabric_core_compiler::PlanLock::parse(json).ok())
            .and_then(|lock| crate::auth::decode_hex(&lock.lineage))
            .map(commonfabric_core_ir::plan::LineageId)
        else {
            return Ok(None);
        };
        let (plan, source) = match self.core.compiled_version(lineage, base) {
            Ok(Some(version)) => version,
            Ok(None) => return Ok(None),
            // Without a readable source the save is judged by the installed plan
            // alone, and is not refused for the damage.
            Err(error) => {
                let space = crate::auth::redacted_space(&self.core.space_id());
                let event = format!("Cannot read the source of an installed plan in {space}");
                crate::auth::log_error(&event, error);
                return Ok(None);
            }
        };
        // Only a plan of another compiler is worth decoding here.
        let current = commonfabric_core_compiler::VERSION.to_string();
        let plan = if source.compiler_version == current {
            None
        } else {
            match self.core.plan(plan) {
                Ok(plan) => Some(plan),
                // The save itself answers that the plan is unavailable (LIFE-98).
                Err(commonfabric_core_store::binding::Error::Plan(_)) => return Ok(None),
                Err(error) => return Err(error.into()),
            }
        };
        Ok(Some(super::source::Installed {
            lineage,
            plan,
            source,
        }))
    }

    pub(super) fn branch(&self, peer: &Peer, id: u64) -> Option<BranchView> {
        if !peer.access(self)?.is_owner() {
            return None;
        }
        self.core
            .branches(peer.session.principal)
            .ok()?
            .into_iter()
            .find(|v| v.branch_id == id)
    }

    fn positions_for(&self, peer: &Peer, branch: Option<u64>) -> crate::protocol::Positions {
        let mut pos = self.positions();
        if let Some(view) = branch.and_then(|id| self.branch(peer, id)) {
            pos.space = view.event_count as u64;
        }
        pos
    }

    pub(super) fn publish_home(&mut self, id: BTreeSet<SpaceId>) -> HostResult<()> {
        self.release(None, true, None, Publication::Home(id))
    }

    pub(super) fn publish_clock(&mut self, now: i64) -> HostResult<()> {
        self.release(None, true, None, Publication::Clock(now))
    }

    pub(super) fn publish_response(&mut self, instance: SpaceId) -> HostResult<()> {
        self.release(
            None,
            true,
            None,
            Publication::Application(instance, None, DeliveryOrigin::Other),
        )
    }

    pub(super) fn publication_changed(&mut self, installed: bool) -> HostResult<()> {
        if installed {
            self.retire_engine()?;
        }
        self.release(
            None,
            true,
            None,
            if installed {
                Publication::Space
            } else {
                Publication::Private
            },
        )?;
        self.application
            .directory
            .upgrade()
            .ok_or("Directory stopped")?
            .finish_sources(self)
    }

    fn publish(
        &mut self,
        caller: &Peer,
        reply: Option<EventOutcome>,
        changed: bool,
        branch: Option<u64>,
        publication: Publication,
    ) -> HostResult<()> {
        self.release(
            reply.map(|event| (caller, event)),
            changed,
            branch,
            publication,
        )
    }

    fn release<'a>(
        &mut self,
        replies: impl IntoIterator<Item = (&'a Peer, EventOutcome)>,
        changed: bool,
        branch: Option<u64>,
        publication: Publication,
    ) -> HostResult<()> {
        self.release_frames(replies, BTreeMap::new(), changed, branch, publication)
    }

    // Even an unchanged pending indicator can stand for a new request.
    // Keep only the subscription identity until the worker rechecks it.
    fn queue_missing_requests(
        &mut self,
        peer: &Peer,
        sub: u32,
        read: &super::application::Subscription,
    ) {
        if !read.missing_requests.is_empty() {
            self.application.refresh_demand.insert((peer.id, sub));
            self.application.pending = true;
        }
    }

    pub(super) fn release_frames<'a>(
        &mut self,
        replies: impl IntoIterator<Item = (&'a Peer, EventOutcome)>,
        mut deliveries: super::engine::BrowserFrames,
        changed: bool,
        branch: Option<u64>,
        publication: Publication,
    ) -> HostResult<()> {
        // Individual events and connector responses can publish from inside
        // execution, before the outer dispatch returns to the directory.
        if branch.is_none()
            && let Some(cause) = self
                .application
                .writer
                .upgrade()
                .map(|p| RuleCause::session(&p))
                .or_else(|| {
                    let writer = self.application.response_writer.clone();
                    writer.map(|writer| RuleCause { writer, peer: None })
                })
            && let Some(directory) = self.application.directory.upgrade()
            && directory.unpublished_cut(self.core.space_id()).is_some()
        {
            let space = self.core.space_id();
            if directory.catalog.causes_rules(space)? {
                directory.invalidate_from(space, Some(cause))?;
            } else {
                directory.end_chain(space);
            }
        }
        // The outcome comes in one frame with the deltas of its author. If
        // another space that a page reads is in use, the frame has only what
        // the event left in the tab, and the rows follow (CLIENT-54). A writer
        // without subscriptions can receive the receipt immediately.
        let (publication, mut departed) = match publication {
            Publication::Departed(id, ended) => (Publication::Space, BTreeMap::from([(id, ended)])),
            publication => (publication, BTreeMap::new()),
        };
        let mut authors = BTreeMap::new();
        let mut author_result = Ok(());
        let mut release = Release {
            origin: match publication {
                Publication::Application(_, _, origin) | Publication::Session(_, origin)
                    if branch.is_none() =>
                {
                    origin
                }
                _ => DeliveryOrigin::Other,
            },
            ..Default::default()
        };
        for (caller, event) in replies {
            if caller.verified.live_edits
                && let Ok(id) = <[u8; 16]>::try_from(event.client_event_id.as_slice())
                && (matches!(&event.kind, crate::protocol::Outcome::Committed { .. })
                    || matches!(&event.kind,crate::protocol::Outcome::Receipt(r) if matches!(r.disposition,call::Disposition::Committed{..})))
                && caller.verified.sealing(&id)
            {
                release.seals.insert((caller.id, id));
            }
            if changed && self.subscribers.contains_key(&caller.id) {
                // Each socket waits for its reply before submitting another event.
                authors
                    .entry(caller.id)
                    .or_insert_with(Vec::new)
                    .push(event);
            } else {
                let mut batch = frame();
                batch.replies.push(event);
                if let Some(delivery) = deliveries.remove(&caller.id) {
                    batch.deltas = delivery.deltas;
                    batch.dictionaries = delivery.dictionaries;
                }
                let ended = departed.remove(&caller.id).unwrap_or_default();
                if let Err(error) = self.send_batch(caller, batch, &ended, &[], None, &release) {
                    caller.closed.cancel();
                    author_result = Err(error);
                }
            }
        }
        if changed {
            let before = self.subscribers.len();
            let mut subscribers = std::mem::take(&mut self.subscribers);
            let mut fanout = super::application::Fanout::default();
            let mut pending = Vec::new();
            let mut publish = |subscriber: &mut Subscriber, outcome: Option<Vec<EventOutcome>>| {
                let Some(peer) = subscriber.peer.upgrade() else {
                    return false;
                };

                let mut batch = frame();
                let delivery = deliveries.remove(&peer.id);
                let mut rows = FrameDelivery::default();
                let mut ended = departed.remove(&peer.id).unwrap_or_default();
                let mut policies = Vec::new();
                // Preserve atomic multi-demand frames and enqueue each author
                // before starting the independent recipient checks.
                let background =
                    (outcome.is_none() && delivery.is_none() && subscriber.demands.len() == 1)
                        .then_some(&peer);
                subscriber.demands.retain(|&sub, demand| {
                    if self.core.deleted() {
                        ended.push((sub, demand.request));
                        return false;
                    }
                    if branch.is_some() && branch != demand.branch {
                        return true;
                    }
                    // A membership or plan change can end an application read
                    // without changing any of its rows.
                    match (&demand.application, &publication) {
                        (Some(read), Publication::Home(home))
                            if !read.dependencies.is_disjoint(home)
                                || !read.upstream.is_disjoint(home) => {}
                        (Some(read), Publication::Home(home))
                            if home.iter().any(|&id| peer.uses_home(id))
                                && read.current(self, &peer, demand.branch).is_some_and(|p| {
                                    p.plan.inputs.values().any(|i| i.wish.is_some())
                                }) => {}
                        (_, Publication::Home(_)) => return true,
                        (Some(read), Publication::Clock(now)) if read.expiry.passed(*now) => {}
                        (_, Publication::Clock(_)) => return true,
                        (Some(read), Publication::Application(instance, destination, _)) => {
                            // A delegated write can affect both the caller's
                            // instance and its destination in one batch.
                            let affected = |id: &SpaceId| {
                                read.instance() == *id || read.dependencies.contains(id)
                            };
                            if branch != demand.branch
                                || !affected(instance)
                                    && !destination.as_ref().is_some_and(affected)
                                    && (branch.is_some()
                                        || !self
                                            .with_space_engine(|engine| {
                                                Ok(read.window.changed(engine))
                                            })
                                            .unwrap_or(true))
                            {
                                return true;
                            }
                        }
                        (Some(read), Publication::Session(instance, _)) => {
                            if read.instance() != *instance && !read.dependencies.contains(instance)
                                || branch != demand.branch
                            {
                                return true;
                            }
                        }
                        (Some(read), Publication::Rebind(instance)) => {
                            if demand.branch.is_some()
                                || read.instance() != *instance
                                    && !read.dependencies.contains(instance)
                            {
                                return true;
                            }
                        }
                        // Cached previews depend on membership for writer access
                        // and the snapshot used when a writer disconnects.
                        (Some(read), Publication::Removed(instance))
                            if demand.branch == branch && read.dependencies.contains(instance) => {}
                        // A compatible provider upgrade keeps the reader's
                        // plan hash, but can change every projected value.
                        (Some(read), Publication::Space | Publication::Private)
                            if !read.dependencies.is_empty()
                                && read.current(self, &peer, demand.branch).is_some() => {}
                        (Some(read), Publication::Space | Publication::Removed(_))
                            if read.overlay.is_some()
                                || read.mounted_membership
                                || read.presence.is_some()
                                || read
                                    .current(self, &peer, demand.branch)
                                    .is_some_and(|p| p.plan.reads_membership()) => {}
                        (Some(_), Publication::Merge) => {}
                        (Some(read), _) => {
                            if read.current(self, &peer, demand.branch).is_some() {
                                return true;
                            }
                            ended.push((sub, demand.request));
                            return false;
                        }
                        (None, Publication::Application(..) | Publication::Session(..)) => {
                            return true;
                        }
                        (None, Publication::Releases) if !matches!(demand.view, 15 | 16) => {
                            return true;
                        }
                        (None, Publication::Requests) if demand.view != 18 => return true,
                        (None, Publication::Private)
                            if demand.view < 6
                                || peer.access(self) != Some(Role::Owner)
                                || !peer.verified.owner_metadata() =>
                        {
                            return true;
                        }
                        _ => {}
                    }
                    // Merging browser dictionaries rewrites counts and can
                    // reorder classes. Stage each release until its delta survives.
                    let mut tables = Dictionaries::default();
                    let released = if let Some(mut read) = demand.application.take() {
                        use super::application::Released;
                        let result = read.release_with(
                            self,
                            &peer,
                            demand,
                            sub,
                            &mut tables,
                            true,
                            Some(&mut fanout),
                            background,
                        );
                        if result.is_some() {
                            self.queue_missing_requests(&peer, sub, &read);
                        }
                        demand.application = Some(read);
                        match result {
                            Some(Released::Pending(job)) => {
                                pending.push((peer.clone(), sub, job));
                                return true;
                            }
                            Some(Released::Ready(bytes)) => Some(bytes),
                            None => None,
                        }
                    } else {
                        demand.release(self, &peer, sub, &mut tables, true)
                    };
                    if let Some(delta) = released {
                        // Do not announce writes that changed no visible row.
                        // Of a request, not even the sender may know them.
                        if (outcome.is_none() || demand.view == 18)
                            && demand.suppress_unchanged(self, &peer, sub)
                        {
                            return true;
                        }
                        let deltas = if demand.application.as_ref().is_some_and(|r| r.is_browser())
                        {
                            let start = batch.dictionaries.identifiers.len();
                            if super::application::append_delta(&mut batch.dictionaries, tables)
                                .is_none()
                            {
                                ended.push((sub, demand.request));
                                return false;
                            }
                            policies.push(start..batch.dictionaries.identifiers.len());
                            &mut batch.deltas
                        } else {
                            rows.dictionaries.identifiers.extend(tables.identifiers);
                            &mut rows.deltas
                        };
                        deltas.push(SubscriptionDelta {
                            sub_id: sub,
                            request_id: None,
                            positions: demand.positions(self.positions_for(&peer, demand.branch)),
                            delta,
                        });
                        true
                    } else if demand.application.as_ref().is_some_and(|r| r.deferred) {
                        true
                    } else {
                        ended.push((sub, demand.request));
                        false
                    }
                });
                subscriber.refresh_presence(self.core.space_id(), &peer);
                batch.replies.extend(outcome.into_iter().flatten());
                if super::application::combine_deliveries(&mut batch, delivery, rows, &mut policies)
                    .is_none()
                {
                    peer.closed.cancel();
                    return false;
                }
                if batch.replies.is_empty() && batch.deltas.is_empty() && ended.is_empty() {
                    return !subscriber.demands.is_empty();
                }
                // Queue the end before another space can reuse the same ID.
                let mut subs = peer.subs.lock().expect("session subscriptions");
                for (sub, _) in &ended {
                    subs.remove(sub);
                }
                if self
                    .send_batch(&peer, batch, &ended, &policies, Some(subscriber), &release)
                    .is_err()
                {
                    peer.closed.cancel();
                }
                !subscriber.demands.is_empty()
            };
            let mut retained = BTreeMap::new();
            for (id, event) in authors {
                if let Some(mut subscriber) = subscribers.remove(&id)
                    && publish(&mut subscriber, Some(event))
                {
                    retained.insert(id, subscriber);
                }
            }
            if !matches!(publication, Publication::Session(..)) {
                subscribers.retain(|_, subscriber| publish(subscriber, None));
            }
            for (peer, sub, job) in pending {
                let subscriber = subscribers.get_mut(&peer.id).expect("retained subscriber");
                let demand = subscriber.demands.get_mut(&sub).expect("pending demand");
                let mut batch = frame();
                let mut ended = Vec::new();
                let mut policies = Vec::new();
                if let Some(delta) = job.finish(
                    demand.application.as_mut().expect("browser"),
                    &mut batch.dictionaries,
                ) {
                    if demand.suppress_unchanged(self, &peer, sub) {
                        continue;
                    }
                    policies.push(0..batch.dictionaries.identifiers.len());
                    batch.deltas.push(SubscriptionDelta {
                        sub_id: sub,
                        request_id: None,
                        positions: demand.positions(self.positions_for(&peer, demand.branch)),
                        delta,
                    });
                } else {
                    ended.push((sub, demand.request));
                    subscriber.demands.remove(&sub);
                }
                let mut subs = peer.subs.lock().expect("session subscriptions");
                if !ended.is_empty() {
                    subs.remove(&sub);
                }
                if self
                    .send_batch(&peer, batch, &ended, &policies, Some(subscriber), &release)
                    .is_err()
                {
                    peer.closed.cancel();
                }
                if subscriber.demands.is_empty() {
                    subscribers.remove(&peer.id);
                }
            }
            subscribers.extend(retained);
            self.subscribers = subscribers;
            self.clear_departed(before);
        }
        if changed
            && branch.is_none()
            && matches!(
                publication,
                Publication::Private
                    | Publication::Space
                    | Publication::Releases
                    | Publication::Merge
            )
            && let Some(directory) = self.application.directory.upgrade()
        {
            directory.resume_replaced()?;
        }
        author_result
    }

    pub(super) fn end_subscriptions(&self, peer: &Peer, ended: &[(u32, u32)]) {
        if !ended.is_empty()
            && self
                .send_batch(peer, frame(), ended, &[], None, &Release::default())
                .is_err()
        {
            peer.closed.cancel();
        }
    }

    /// Registers exactly the frame being queued. Only a subscription end
    /// needs the consuming batch encoder for its additional extension.
    fn send_batch(
        &self,
        peer: &Peer,
        batch: FrameMessage,
        ended: &[(u32, u32)],
        policies: &[std::ops::Range<usize>],
        mut subscriber: Option<&mut Subscriber>,
        release: &Release,
    ) -> HostResult<()> {
        let mut message = ServerMessage::Frame(batch);
        let mut changes = vec![];
        if peer.verified.live_edits
            && let (Some(subscriber), ServerMessage::Frame(frame)) =
                (subscriber.as_deref_mut(), &message)
        {
            for delta in &frame.deltas {
                let Some(demand) = subscriber.demands.get_mut(&delta.sub_id) else {
                    continue;
                };
                let Some(mut p) = demand.application.as_mut().and_then(|r| r.overlay.take()) else {
                    continue;
                };
                let matched = p.edits.len() == 1 && release.seals.contains(&p.edits[0].key);
                p.edits.retain(|e| !release.seals.contains(&e.key));
                let change = if matched {
                    Some(p.window.seal(
                        delta.positions,
                        Projection {
                            rows: delta.delta.clone(),
                            spans: vec![],
                        },
                        None,
                    ))
                } else {
                    let remaining = p.project(self, peer, demand, delta.sub_id);
                    p.window.rebase(delta.positions, remaining)
                };
                changes.extend(change.and_then(|c| Provisional::change(delta.sub_id, c)));
                demand.application.as_mut().unwrap().keep_overlay(p);
            }
        }
        // A frame addresses each subscription once. A rebase follows its
        // durable delta in the next frame on the same ordered queue.
        let rebased: Vec<_> = changes
            .extract_if(.., |c| c.kind != LiveKind::Sealed)
            .collect();
        let mut bytes = if !changes.is_empty() {
            let ServerMessage::Frame(mut confirmed) = message.clone() else {
                unreachable!()
            };
            let sealed: BTreeSet<_> = changes.iter().map(|c| c.sub_id).collect();
            commonfabric_core_protocol::describe::remove_sealed_rows(&mut confirmed, &sealed)
                .map_err(|_| "Invalid row bindings in live frame")?;
            confirmed.encode_live(self.generation, ended, &changes)?
        } else if ended.is_empty() {
            with_generation(message.encode()?, self.generation)?
        } else {
            let ServerMessage::Frame(batch) = &message else {
                unreachable!()
            };
            batch.clone().encode_batch(self.generation, ended)?
        };
        let mut registered = message.clone();
        if let ServerMessage::Frame(frame) = &mut registered {
            frame.normalize_replies();
            peer.log_refusals(&self.core.space_id(), frame);
        }
        {
            let mut ids = peer.ids.lock().unwrap();
            if let Some(compact) = ids.batch(self.core.space_id(), &registered, policies)
                && changes.is_empty()
                && ended.is_empty()
                && peer.verified.mount_reuse
                && let ServerMessage::Frame(frame) = &mut message
            {
                frame.dictionaries = compact;
                bytes = with_generation(message.encode()?, self.generation)?;
            }
            message = registered;
            if let (Some(subscriber), ServerMessage::Frame(frame)) = (subscriber, &message) {
                for delta in &frame.deltas {
                    if let Some(inputs) = subscriber
                        .demands
                        .get_mut(&delta.sub_id)
                        .and_then(|d| d.application.as_mut())
                        .and_then(super::application::Subscription::take_session_inputs)
                    {
                        ids.session_inputs(self.core.space_id(), delta.sub_id, inputs);
                    }
                }
            }
            for &(sub, _) in ended {
                ids.end(self.core.space_id(), sub);
            }
        }
        let space = self.core.space_id();
        let wait = match &message {
            ServerMessage::Frame(f) => peer.wait_for_tick(f, release.origin),
            _ => false,
        };
        peer.enqueue_for(Some(space), bytes, wait);
        if let Some(engine) = &self.engine
            && let ServerMessage::Frame(batch) = &message
            && !batch.deltas.is_empty()
        {
            engine.published(peer, batch);
        }
        if !rebased.is_empty() {
            peer.enqueue_for(
                Some(self.core.space_id()),
                frame().encode_live(self.generation, &[], &rebased)?,
                true,
            );
        }
        Ok(())
    }
}

use commonfabric_core_exec::space_instance::{
    Busy, Presentation, PrincipalId, QueueLimits, QueueSlot, SenderQueueQuota, Subject,
};

/// A snapshot used only to select the queue share. The writer rechecks
/// authority for every call, including calls waiting behind a revocation.
pub(super) struct Ingress {
    instance: SpaceId,
    roles: std::collections::HashMap<Subject, Role>,
    events: SenderQueueQuota,
    // Parking within a rate window must preserve its charges.
    pub(super) charged: Option<u64>,
}

pub(super) fn preview_quota(policy: &super::CreationPolicy) -> SenderQueueQuota {
    let limits = QueueLimits {
        slots: 8,
        per_principal_per_second: policy.preview_rate.unwrap_or(10),
    };
    SenderQueueQuota::new(limits, limits)
}

impl Ingress {
    pub fn new(instance: SpaceId, policy: &super::CreationPolicy) -> Self {
        let limits = Limits::default();
        let members = QueueLimits {
            slots: limits.max_queued_requests,
            per_principal_per_second: limits.events_per_principal_instance_per_second as u32,
        };
        let limited = |rate| QueueLimits {
            slots: 8,
            per_principal_per_second: rate,
        };
        Self {
            instance,
            roles: Default::default(),
            charged: None,
            events: SenderQueueQuota::new(limited(policy.sender_rate.unwrap_or(10)), members),
        }
    }

    pub fn refresh(&mut self, live: &Live) {
        self.roles = live.core.queue_roles().collect();
    }

    /// Charges an event to the share of its principal's role, up to `cap`.
    pub(super) fn charge(
        &mut self,
        actor: PrincipalId,
        cap: Role,
        now: u64,
    ) -> Result<QueueSlot, Busy> {
        let role = self
            .roles
            .get(&Subject::Principal(actor))
            .max(self.roles.get(&Subject::Everyone))
            .copied()
            .unwrap_or(Role::Sender)
            .min(cap);
        self.charged = Some(now / 1000);
        self.events.admit(role, actor, now)
    }
}

#[derive(Default)]
pub(crate) struct Admission {
    pub(super) branch_outcome: Option<Box<super::receipts::BranchOutcome>>,
    deferred: bool,
    _slot: Option<QueueSlot>,
    presented: Option<Presentation>,
    /// Receives the event if it lacks remote images. A caller that sets none
    /// has the event answered as unavailable.
    pub(super) aside: Option<Arc<Mutex<Option<SetAside>>>>,
    /// Set while a view is read if its session stops waiting. Only a request
    /// that opens a view or moves its window has one, never a save or a rule.
    pub(crate) left: Option<Left>,
    /// Lets a slow view that is read once leave the turn. Without it the view is
    /// evaluated in the turn.
    pub(crate) outside: Option<Outside>,
}

impl Admission {
    /// For a request that was admitted and comes back to the turn.
    pub(super) fn resumed(left: Option<Left>, outside: Outside) -> Self {
        Self {
            left,
            outside: Some(outside),
            ..Default::default()
        }
    }
}

impl Shared {
    /// Removes presented secrets and charges capacity before waiting for the
    /// writer. Only the reserved instance interprets handlers 5 and 8 here.
    pub(crate) fn admit(
        &self,
        peer: &Peer,
        request: &mut Request,
        defer: bool,
    ) -> Option<Admission> {
        use commonfabric_core_abi::space::{preview, space_verb};
        use commonfabric_core_exec::space_instance::SpaceVerb;
        let actor = peer.session.principal;
        let mut result = Admission::default();
        let Request::View(message, options) = request else {
            return Some(result);
        };
        let space = match message {
            ClientMessage::Subscribe(m) if m.view == 5 => &m.space,
            ClientMessage::Event(m) => &m.space,
            _ => return Some(result),
        };
        let Ok(space) = SpaceId::try_from(space.as_slice()) else {
            peer.refuse(request);
            return None;
        };
        let mut registry = self.ingress.lock().unwrap();
        let q = registry.get_mut(&space);
        // A parked space has no queue snapshot. Its first call needs the
        // instance and membership from the recovered writer before admission.
        if q.is_none() && defer {
            result.deferred = true;
            return Some(result);
        }
        // A one-shot invitation preview can address ~space before the guest
        // has permission to resolve it. Only a successful preview returns its ID.
        if let ClientMessage::Subscribe(m) = message
            && options.once
            && m.instance.is_empty()
            && let Some(queue) = &q
        {
            m.instance.extend_from_slice(&queue.instance);
        }
        let reserved = |instance: &[u8]| q.as_ref().is_none_or(|q| instance == q.instance);
        let now = crate::lifecycle::now();
        let retry_after_ms = peer.limits.retry_after_ms;
        let reservation = match message {
            ClientMessage::Subscribe(m) if reserved(&m.instance) => {
                let params = std::mem::take(&mut m.parameters);
                let Some((id, secret)) = preview(&params) else {
                    peer.refuse(request);
                    return None;
                };
                m.parameters = id.to_vec();
                if let Some(secret) = secret {
                    let Some(p) = Presentation::new(space, id, secret) else {
                        peer.refuse(request);
                        return None;
                    };
                    result.presented = Some(p);
                }
                self.previews
                    .lock()
                    .unwrap()
                    .admit(Role::Sender, actor, now)
                    .map_err(|_| {
                        ServerMessage::Refusal(crate::protocol::RefusalMessage {
                            seq: 1,
                            sub_id: m.sub_id,
                            request_id: m.request_id,
                            reason: crate::protocol::Refusal::Busy { retry_after_ms },
                        })
                    })
            }
            ClientMessage::Event(m) => {
                if reserved(&m.instance) && m.handler == 8 {
                    let args = std::mem::take(&mut m.arguments);
                    let Some(SpaceVerb::Redeem(id, secret)) = space_verb(8, &args) else {
                        peer.refuse(request);
                        return None;
                    };
                    m.arguments = id.to_vec();
                    if let Some(secret) = secret {
                        let Some(p) = Presentation::new(space, id, secret) else {
                            peer.refuse(request);
                            return None;
                        };
                        result.presented = Some(p);
                    }
                }
                let Some(q) = q else {
                    peer.refuse(request);
                    return None;
                };
                q.charge(actor, peer.verified.cap(), now).map_err(|_| {
                    let mut f = frame();
                    f.outcomes.push(EventOutcome {
                        client_event_id: m.client_event_id.clone(),
                        kind: crate::protocol::Outcome::Busy { retry_after_ms },
                    });
                    ServerMessage::Frame(f)
                })
            }
            _ => return Some(result),
        };
        match reservation {
            Ok(slot) => {
                result._slot = Some(slot);
                Some(result)
            }
            Err(reply) => {
                peer.send(reply.encode().ok()?);
                None
            }
        }
    }
}

impl Peer {
    /// LIFE-84 also records the signing instrument of a represented session.
    pub(super) fn creator_delegate(&self) -> Option<PrincipalId> {
        let link = self.verified.chain().last()?;
        let delegate = if self.verified.acts_for() {
            self.verified.principal()
        } else {
            &link.delegate
        };
        Some(PrincipalId(delegate.digest()))
    }

    pub(crate) fn provenance(&self) -> Option<commonfabric_core_store::space::Provenance> {
        self.verified
            .provenance()
            .map(|p| commonfabric_core_store::space::Provenance {
                delegate: PrincipalId(self.verified.principal().digest()),
                delegation_ids: p.delegations,
            })
    }
}

#[cfg(test)]
type PreSelectRefusedHook = Box<dyn FnOnce(&Shared, SpaceId) + Send + 'static>;

#[cfg(test)]
static PRE_SELECT_REFUSED_HOOKS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<(usize, SpaceId), PreSelectRefusedHook>>,
> = std::sync::OnceLock::new();

#[cfg(test)]
fn run_pre_select_refused_hook(directory: &Arc<Shared>, space: SpaceId) {
    let key = (Arc::as_ptr(directory) as usize, space);
    let hook = PRE_SELECT_REFUSED_HOOKS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .remove(&key);
    if let Some(hook) = hook {
        hook(directory, space);
    }
}

#[cfg(test)]
struct PreSelectRefusedHookGuard {
    key: (usize, SpaceId),
}

#[cfg(test)]
impl Drop for PreSelectRefusedHookGuard {
    fn drop(&mut self) {
        if let Some(map) = PRE_SELECT_REFUSED_HOOKS.get()
            && let Ok(mut guard) = map.lock()
        {
            guard.remove(&self.key);
        }
    }
}

#[cfg(test)]
fn install_pre_select_refused_hook(
    directory: &Arc<Shared>,
    space: SpaceId,
    hook: PreSelectRefusedHook,
) -> PreSelectRefusedHookGuard {
    let key = (Arc::as_ptr(directory) as usize, space);
    PRE_SELECT_REFUSED_HOOKS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .insert(key, hook);
    PreSelectRefusedHookGuard { key }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::{
        lifecycle::{Deployment, open_bytes},
        protocol::{Outcome, SubscribeMessage, ViewWindow},
    };
    use commonfabric_core_abi::session::{ClientKind, Open};
    use commonfabric_core_exec::space_instance::{Genesis, SpaceInstance};
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_store::{binding::Store, members::Subject};

    pub(in crate::directory) fn connect(
        host: &Deployment,
    ) -> (crate::lifecycle::Lease, Arc<Peer>, DeliveryQueue) {
        connect_writer(host, AuthorityCase::Direct)
    }

    pub(in crate::directory) fn connect_writer(
        host: &Deployment,
        case: AuthorityCase,
    ) -> (crate::lifecycle::Lease, Arc<Peer>, DeliveryQueue) {
        connect_as(host, case, 2)
    }

    fn connect_as(
        host: &Deployment,
        case: AuthorityCase,
        seed: u8,
    ) -> (crate::lifecycle::Lease, Arc<Peer>, DeliveryQueue) {
        use commonfabric_core_identity::{Covered, Delegation, Kind, Scope};
        let delegated = matches!(
            case,
            AuthorityCase::Delegate
                | AuthorityCase::DelegateWriter
                | AuthorityCase::DelegateVerbs(_)
                | AuthorityCase::Revoked
        );
        let owner = SigningKey::from_seed(&[seed; 32]);
        let signer = SigningKey::from_seed(&[if delegated { 4 } else { seed }; 32]);
        let session = Session {
            principal: PrincipalId(owner.did().digest()),
            session_signing_key: signer.did().digest(),
            acts_for: delegated,
        };
        let (chain, scope) = if delegated {
            let start = crate::lifecycle::now() / 1000 * 1000;
            let scope = Scope {
                reads: Some(vec![owner.did().clone()]),
                verbs: match case {
                    AuthorityCase::DelegateWriter => Covered::All,
                    AuthorityCase::DelegateVerbs(verbs) => {
                        let verbs = verbs.iter().map(|&(lineage, verb)| (lineage, verb.into()));
                        Covered::Only(verbs.collect())
                    }
                    _ => Covered::Only(vec![]),
                },
                ..Scope::ALL
            };
            let grant = Delegation::issue(
                &owner,
                signer.did().clone(),
                Some(host.key.did().clone()),
                Kind::ActsFor,
                Scope::ALL,
                start,
                Some(start + 60000),
            )
            .unwrap();
            (vec![grant], Some(scope.encode().unwrap()))
        } else if let AuthorityCase::Verb(lineage, verb) = case {
            let scope = Scope {
                verbs: Covered::Only(vec![(lineage, verb.into())]),
                ..Scope::ALL
            };
            (vec![], Some(scope.encode().unwrap()))
        } else if let AuthorityCase::Within(space) = case {
            let scope = Scope {
                spaces: Covered::Only(vec![crate::auth::did(&space).parse().unwrap()]),
                ..Scope::ALL
            };
            (vec![], Some(scope.encode().unwrap()))
        } else {
            (vec![], None)
        };

        let nonce = [3; 16];
        let challenge = open_bytes(&nonce, host.key.did().as_str(), "localhost");
        let mut open = Open {
            kind: ClientKind::Row,
            understands: vec!["base".into()],
            requires: vec![],
            client_nonce: [4; 16],
            keys: chain.iter().map(|l| l.issuer_key.to_vec()).collect(),
            signing_key: signer.public_key().to_vec(),
            signature: signer.try_sign1(&challenge).unwrap(),
            chain: chain.iter().map(|l| l.encode_detached().unwrap()).collect(),
            scope,
            client: None,
        };
        let grant = if let AuthorityCase::ReadsFor(issuer, space) = case {
            use commonfabric_core_identity::{ReadDelegation, ReadsFor, Role};
            let start = crate::lifecycle::now() / 1000 * 1000;
            let grant = ReadDelegation::issue(
                &SigningKey::from_seed(&[issuer; 32]),
                signer.did().clone(),
                Some(host.key.did().clone()),
                ReadsFor,
                Scope {
                    spaces: Covered::Only(vec![crate::auth::did(&space).parse().unwrap()]),
                    role: Role::Reader,
                    further: false,
                    verbs: Covered::Only(vec![]),
                    reads: None,
                },
                start,
                Some(start + 60000),
            )
            .unwrap();
            open.present(grant.issuer_key.as_slice());
            Some(grant.encode_detached().unwrap())
        } else {
            None
        };
        let (lease, _) = host
            .open(
                &nonce,
                "localhost",
                open,
                grant.as_deref(),
                &mut Default::default(),
            )
            .unwrap();
        let verified = lease.verified().unwrap();
        let (peer, rx) = Peer::channel(
            (
                lease.public_id,
                commonfabric_core_address::Authority::new("localhost", None).unwrap(),
            ),
            matches!(case, AuthorityCase::EngineWrite(_)),
            Limits::default(),
            session,
            verified,
            host.sessions.clone(),
            lease.token,
        );
        (lease, peer, rx)
    }

    pub(in crate::directory) fn create_space(
        directory: &super::super::Directory,
        peer: &Peer,
    ) -> HostResult<(SpaceId, SpaceId)> {
        create_seeded(directory, peer, 3)
    }

    pub(in crate::directory) fn create_seeded(
        directory: &super::super::Directory,
        peer: &Peer,
        seed: u8,
    ) -> HostResult<(SpaceId, SpaceId)> {
        let key = SigningKey::from_seed(&[seed; 32]);
        let id = key.did().digest();
        let mut genesis = commonfabric_core_abi::space::Genesis {
            space_id: id,
            first_owner: peer.session.principal.0,
            root: None,
            created_at_ms: 0,
            space_key: vec![],
            signature: vec![],
        };
        genesis.sign(&key).unwrap();
        let CreateResult::Created { space_instance, .. } =
            directory.create(peer.session.principal, &genesis)?
        else {
            panic!()
        };
        Ok((id, space_instance))
    }

    #[test]
    fn a_closed_delivery_queue_ends_demand_before_the_session_unregisters() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, output) = connect(&host);
        assert!(peer.accepts_demand());
        drop(output);
        assert!(peer.active());
        assert!(!peer.closed.is_cancelled());
        assert!(!peer.accepts_demand());
        peer.send(vec![1]);
        assert!(peer.closed.is_cancelled());
        assert!(peer.active());
        assert!(!peer.accepts_demand());
        Ok(())
    }

    #[tokio::test]
    async fn a_delivery_graph_asks_no_revocation_provider() -> HostResult<()> {
        use commonfabric_core_identity::{DelegationId, MlDsa65Did, Target};
        use std::sync::atomic::{AtomicUsize, Ordering};

        #[derive(Default)]
        struct Counted(AtomicUsize);
        impl crate::lifecycle::chain::Revocations for Counted {
            fn revoked(&self, _: &MlDsa65Did, _: DelegationId, _: &MlDsa65Did) -> Option<bool> {
                self.0.fetch_add(1, Ordering::Relaxed);
                Some(false)
            }
            fn record(&self, _: &MlDsa65Did, _: &Target) -> HostResult<()> {
                unreachable!()
            }
        }

        // The graph holds the watcher lock, and the provider can block.
        let provider = Arc::new(Counted::default());
        let mut config = crate::lifecycle::SessionConfig::default();
        config.delegations.as_mut().unwrap().revocations = provider.clone();
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), config)?;
        let (lease, peer, _output) = connect_writer(&host, AuthorityCase::Delegate);
        let dir = tempfile::tempdir()?;
        let directory = super::super::Directory::open(dir.path(), Default::default())?;
        let shared = &directory.shared;
        let (source, consumer) = ([5; 32], [6; 32]);
        peer.subs.lock().unwrap().insert(1, consumer.to_vec());
        shared.watchers.lock().unwrap().insert(
            source,
            [((consumer, peer.id), Arc::downgrade(&peer))].into(),
        );

        let checks = provider.0.load(Ordering::Relaxed);
        assert_ne!(checks, 0);
        let (ranks, _) = shared.delivery_graph(source, false)?;
        assert_eq!(ranks, [[(consumer, [source].into())].into()]);
        assert_eq!(provider.0.load(Ordering::Relaxed), checks);

        // A session that has ended watches nothing.
        drop(lease);
        assert!(shared.delivery_graph(source, false)?.0.is_empty());
        assert!(shared.watchers.lock().unwrap()[&source].is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn a_canceled_receive_preserves_the_frame_tick_and_reply_order() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, mut out) = connect(&host);
        peer.enqueue(vec![1], true);
        peer.send(vec![2]);
        let deadline = out.receiver.recv().await.unwrap();
        let at = deadline.0.expect("delta scheduled at a frame boundary");
        out.pending = Some(deadline);
        if tokio::time::Instant::now() < at {
            assert!(futures_util::poll!(Box::pin(out.recv())).is_pending());
        }
        assert_eq!(out.recv().await.unwrap().0, [1]);
        assert!(tokio::time::Instant::now() >= at);
        assert_eq!(out.recv().await.unwrap().0, [2]);
        Ok(())
    }

    #[tokio::test]
    async fn cross_space_refresh_can_run_during_a_connector_wait_with_one_permit() -> HostResult<()>
    {
        use std::time::Duration;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(2),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let _others = shared
            .deliveries
            .acquire_many((directory.delivery_permits() - 1) as u32)
            .await?;
        let mut turn = shared.turn(id).await?;
        turn.slot.wake(shared, id)?;
        let signal = Arc::new(tokio::sync::Notify::new());
        turn.slot.delivering = Some(signal.clone());
        let permit = shared.deliveries.clone().acquire_owned().await?;
        drop((turn, permit));
        let waiting = shared.wait_delivery(id, &signal, crate::lifecycle::now() as i64 + 60_000);
        tokio::pin!(waiting);
        assert!(futures_util::poll!(&mut waiting).is_pending());
        drop(shared.refresh_sources(id, [[7; 32]].into(), None, BTreeSet::new(), false, None));
        shared.tasks.close();
        tokio::time::timeout(Duration::from_secs(10), shared.tasks.wait()).await?;
        signal.notify_one();
        let (mut turn, _permit) = tokio::time::timeout(Duration::from_secs(10), waiting).await??;
        assert_eq!(turn.id, id);
        assert_eq!(directory.delivery_permits(), 0);
        turn.slot.delivering = None;
        Ok(())
    }

    /// What a rule wave from a source to its consumer leaves once the gate
    /// admits both: (the source's effects failed, the consumer's effects
    /// failed, rules still queued, deliveries a source turn starts).
    async fn settled(
        shared: &Arc<super::super::create::Shared>,
        source: SpaceId,
        consumer: SpaceId,
    ) -> HostResult<(bool, bool, usize, usize)> {
        const LIMIT: std::time::Duration = std::time::Duration::from_secs(10);
        shared.tasks.close();
        tokio::time::timeout(LIMIT, shared.tasks.wait()).await?;
        let failed = shared.failed_effects.lock().unwrap().clone();
        let queued = shared.catalog.pending_rules(None)?.len();
        let turn = shared.turn(source).await?;
        shared.deliver(turn);
        let started = shared.tasks.len();
        tokio::time::timeout(LIMIT, shared.tasks.wait()).await?;
        Ok((
            failed.contains(&source),
            failed.contains(&consumer),
            queued,
            started,
        ))
    }

    /// The wave that has reserved `id` gives its reservation up.
    async fn reservation_ends(shared: &super::super::create::Shared, id: SpaceId) {
        let token = shared.waves.lock().unwrap().reserved.get(&id).cloned();
        if let Some(token) = token {
            token.cancelled().await;
        }
    }

    /// A mover seals the space of a rule before the rule fires, in a wave if the
    /// space has a mounted copy of the source. Once the gate admits the space
    /// again the rule fires and both spaces' effects are delivered as if no seal
    /// had happened.
    #[tokio::test]
    async fn a_rule_wave_the_gate_refuses_waits_for_the_gate() -> HostResult<()> {
        use super::super::catalog::EdgeKind;
        use crate::interconnect::GateTable;
        for (seal, wave) in [(false, false), (true, false), (false, true), (true, true)] {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _out) = connect(&host);
            let dir = tempfile::tempdir()?;
            let gate = Arc::new(GateTable::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
            gate.open(&name(3), 1);
            gate.open(&name(5), 1);
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (consumer, _) = create_seeded(&directory, &peer, 5)?;
            if wave {
                let edge = [(source, EdgeKind::RuleTrigger)];
                shared.catalog.replace_edges(consumer, &edge)?;
            }
            if seal {
                gate.seal(&name(5));
            }
            shared.catalog.queue_rules(
                source,
                (0, 1),
                &RuleWriter::new(peer.session.principal, None),
                &[consumer].into(),
            )?;
            let cut = RuleCut {
                source,
                generation: 0,
                position: 1,
            };
            shared.resume_cut(cut, None)?;
            let reserved = shared
                .waves
                .lock()
                .unwrap()
                .reserved
                .contains_key(&consumer);
            assert_eq!(reserved, wave);
            reservation_ends(shared, consumer).await;
            shared.rules_rest(consumer).await;
            if seal {
                assert!(shared.failed_effects.lock().unwrap().is_empty());
                assert_eq!(shared.catalog.pending_rules(None)?.len(), 1);
                gate.open(&name(5), 2);
            }
            assert_eq!(
                settled(shared, source, consumer).await?,
                (false, false, 0, 1),
                "sealed: {seal}, wave: {wave}"
            );
        }
        Ok(())
    }

    /// A restart replays a queued rule before the router has told the gate
    /// which spaces the host serves. The replay waits for the gate.
    #[tokio::test]
    async fn a_restart_replays_its_rules_once_the_gate_admits_them() -> HostResult<()> {
        use crate::interconnect::GateTable;
        use std::time::Duration;
        for known in [true, false] {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _out) = connect(&host);
            let dir = tempfile::tempdir()?;
            let policy = || super::super::CreationPolicy {
                default: Some(4),
                ..Default::default()
            };
            let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
            let gate = Arc::new(GateTable::default());
            gate.open(&name(3), 1);
            gate.open(&name(5), 1);
            let directory = super::super::Directory::gated(dir.path(), policy(), Some(gate))?;
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (consumer, _) = create_seeded(&directory, &peer, 5)?;
            directory.park_idle(Duration::ZERO)?;
            directory.shared.catalog.queue_rules(
                source,
                (0, 1),
                &RuleWriter::new(peer.session.principal, None),
                &[consumer].into(),
            )?;
            directory.shutdown().await;
            drop(directory);

            let gate = Arc::new(GateTable::default());
            if known {
                gate.open(&name(3), 1);
                gate.open(&name(5), 1);
            }
            let directory =
                super::super::Directory::gated(dir.path(), policy(), Some(gate.clone()))?;
            let shared = &directory.shared;
            shared.rules_rest(consumer).await;
            assert!(shared.failed_effects.lock().unwrap().is_empty());
            gate.open(&name(3), 1);
            gate.open(&name(5), 1);
            assert_eq!(
                settled(shared, source, consumer).await?,
                (false, false, 0, 1),
                "known: {known}"
            );
        }
        Ok(())
    }

    /// On restart in the mounted layout, `recover_rules` must wait for the
    /// gate before calling `current_cut` instead of opening unmounted space
    /// files and poisoning `failed_effects`; and evicting or reopening a space
    /// clears `failed_effects`.
    #[tokio::test]
    async fn mounted_restart_defers_rule_recovery_and_evict_clears_failed_effects() -> HostResult<()>
    {
        use crate::interconnect::GateTable;
        use std::time::Duration;

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let source_root = tempfile::tempdir()?;
        let consumer_root = tempfile::tempdir()?;
        let policy = || super::super::CreationPolicy {
            default: Some(4),
            ..Default::default()
        };
        let source = SigningKey::from_seed(&[2; 32]).did().digest();
        let consumer = SigningKey::from_seed(&[15; 32]).did().digest();
        let source_name = crate::auth::did(&source);
        let consumer_name = crate::auth::did(&consumer);

        let gate = Arc::new(GateTable::default());
        let directory = super::super::Directory::gated(dir.path(), policy(), Some(gate.clone()))?;
        directory.shared.mount(source, source_root.path()).await?;
        directory
            .shared
            .mount(consumer, consumer_root.path())
            .await?;
        gate.open(&source_name, 1);
        gate.open(&consumer_name, 1);
        create_seeded(&directory, &peer, 2)?;
        create_seeded(&directory, &peer, 15)?;
        directory.park_idle(Duration::ZERO)?;
        directory.shared.catalog.queue_rules(
            source,
            (0, 1),
            &RuleWriter::new(peer.session.principal, None),
            &[consumer].into(),
        )?;
        directory.shutdown().await;
        drop(directory);

        // Restart BEFORE mounting either space root or opening the gate.
        let gate = Arc::new(GateTable::default());
        let directory = super::super::Directory::gated(dir.path(), policy(), Some(gate.clone()))?;
        let shared = &directory.shared;
        shared.rules_rest(consumer).await;
        assert!(
            shared.failed_effects.lock().unwrap().is_empty(),
            "recover_rules must defer on gate refusal without poisoning failed_effects"
        );
        assert_eq!(shared.catalog.pending_rules(None)?.len(), 1);

        // Mount and open both spaces: the deferred rules now run and settle.
        shared.mount(source, source_root.path()).await?;
        shared.mount(consumer, consumer_root.path()).await?;
        gate.open(&source_name, 1);
        gate.open(&consumer_name, 1);
        assert_eq!(
            settled(shared, source, consumer).await?,
            (false, false, 0, 1)
        );

        // Verify `hosts_home` checks the mounted space root and respects the gate (LABS-6).
        assert!(shared.hosts_home(source));
        gate.seal(&source_name);
        assert!(!shared.hosts_home(source));

        // Verify `failed_effects` is cleared when a space is evicted.
        shared.failed_effects.lock().unwrap().insert(source);
        assert!(shared.failed_effects.lock().unwrap().contains(&source));
        shared.evict(source).await?;
        assert!(!shared.failed_effects.lock().unwrap().contains(&source));

        // Verify `failed_effects` is also cleared when a space is reopened.
        shared.failed_effects.lock().unwrap().insert(source);
        gate.open(&source_name, 2);
        {
            let mut turn = shared.turn(source).await?;
            turn.slot.wake(shared, source)?;
        }
        assert!(!shared.failed_effects.lock().unwrap().contains(&source));

        directory.shutdown().await;
        Ok(())
    }

    /// A deferred rule run must stop waiting when its refused space departs
    /// permanently from this host (either forgotten from the gate after
    /// sealing, or unmounted).
    #[tokio::test]
    async fn deferred_rule_wave_exits_when_refused_space_departs_permanently() -> HostResult<()> {
        use crate::interconnect::GateTable;
        use std::time::Duration;

        // Case 1: consumer sealed, forgotten, and placed Elsewhere -> run exits cleanly.
        {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _out) = connect(&host);
            let dir = tempfile::tempdir()?;
            let gate = Arc::new(LocationGate::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
            gate.table.open(&name(3), 1);
            gate.table.open(&name(5), 1);
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (consumer, _) = create_seeded(&directory, &peer, 5)?;
            gate.table.seal(&name(5));
            shared.catalog.queue_rules(
                source,
                (0, 1),
                &RuleWriter::new(peer.session.principal, None),
                &[consumer].into(),
            )?;
            let cut = RuleCut {
                source,
                generation: 0,
                position: 1,
            };
            shared.resume_cut(cut, None)?;
            shared.rules_rest(consumer).await;
            gate.table.forget(&name(5));
            gate.set_location(&name(5), crate::interconnect::SpaceLocation::Elsewhere);
            shared.tasks.close();
            tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait()).await?;
        }

        // Case 2: source mounted, sealed, evicted, and unmounted -> departed_token stops the run.
        {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _out) = connect(&host);
            let dir = tempfile::tempdir()?;
            let source_root = tempfile::tempdir()?;
            let gate = Arc::new(GateTable::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            let source = SigningKey::from_seed(&[3; 32]).did().digest();
            let consumer = SigningKey::from_seed(&[5; 32]).did().digest();
            let source_name = crate::auth::did(&source);
            let consumer_name = crate::auth::did(&consumer);
            shared.mount(source, source_root.path()).await?;
            gate.open(&source_name, 1);
            gate.open(&consumer_name, 1);
            create_seeded(&directory, &peer, 3)?;
            create_seeded(&directory, &peer, 5)?;
            gate.seal(&source_name);
            shared.evict(source).await?;
            shared.catalog.queue_rules(
                source,
                (0, 1),
                &RuleWriter::new(peer.session.principal, None),
                &[consumer].into(),
            )?;
            let cut = RuleCut {
                source,
                generation: 0,
                position: 1,
            };
            shared.resume_cut(cut, None)?;
            shared.rules_rest(consumer).await;
            shared.unmount(source).await?;
            shared.tasks.close();
            tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait()).await?;
        }

        Ok(())
    }

    /// An event waits for a source that this host serves, even while its gate
    /// is sealed, and for one that the host may open. Waiting does not help
    /// once the source has left the host, or if no source is in use.
    #[tokio::test]
    async fn an_event_is_busy_only_while_the_host_can_serve_its_source() -> HostResult<()> {
        use crate::{
            interconnect::SpaceLocation,
            protocol::{Outcome, ReasonClass},
        };

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let gate = Arc::new(LocationGate::default());
        let policy = super::super::CreationPolicy {
            default: Some(2),
            ..Default::default()
        };
        let directory = super::super::Directory::gated(dir.path(), policy, Some(gate.clone()))?;
        let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
        gate.table.open(&name(3), 1);
        gate.table.open(&name(5), 1);
        let (source, _) = create_seeded(&directory, &peer, 3)?;
        let (consumer, _) = create_seeded(&directory, &peer, 5)?;
        let mut turn = directory.shared.turn(consumer).await?;
        let live = turn.slot.live.as_mut().unwrap();
        let unread = live.before_admission(&peer, ReasonClass::Unavailable);
        assert!(
            matches!(
                &unread,
                Outcome::Rejected { reason } if reason.class() == ReasonClass::Unavailable
            ),
            "{unread:?}"
        );
        live.application.busy_sources.get_mut().insert(source);
        let outcome = || live.before_admission(&peer, ReasonClass::Unavailable);

        assert!(matches!(outcome(), Outcome::Busy { .. }));
        gate.table.seal(&name(3));
        assert!(matches!(outcome(), Outcome::Busy { .. }));
        gate.table.forget(&name(3));
        for location in [SpaceLocation::Here, SpaceLocation::Parked] {
            gate.set_location(&name(3), location);
            assert!(matches!(outcome(), Outcome::Busy { .. }), "{location:?}");
        }
        for location in [SpaceLocation::Elsewhere, SpaceLocation::Unknown] {
            gate.set_location(&name(3), location);
            assert!(
                matches!(
                    outcome(),
                    Outcome::Rejected { reason } if reason.class() == ReasonClass::Unavailable
                ),
                "{location:?}"
            );
        }
        Ok(())
    }

    /// A refresh leaves out another space that the gate refuses. If the gate
    /// refuses the space to refresh, the refresh runs again once the gate
    /// admits the space, and it ends when the space leaves.
    #[tokio::test]
    async fn a_refresh_waits_for_the_gate_only_for_its_own_space() -> HostResult<()> {
        use std::time::Duration;

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let gate = Arc::new(crate::interconnect::GateTable::default());
        let policy = super::super::CreationPolicy {
            default: Some(4),
            ..Default::default()
        };
        let directory = super::super::Directory::gated(dir.path(), policy, Some(gate.clone()))?;
        let shared = &directory.shared;
        let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
        for n in [3, 5] {
            gate.open(&name(n), 1);
        }
        let (source, _) = create_seeded(&directory, &peer, 3)?;
        let (reader, _) = create_seeded(&directory, &peer, 5)?;
        shared.tasks.close();
        let ends = async |limit: Duration| tokio::time::timeout(limit, shared.tasks.wait()).await;
        let refreshes = || shared.refreshes.lock().unwrap()[&reader];

        gate.seal(&name(3));
        let refresh =
            shared.refresh_sources(reader, [source].into(), None, [source].into(), false, None);
        assert!(matches!(refresh.await?, Refreshed::Done));

        // Of two refreshes that the gate refuses, one waits for it.
        gate.seal(&name(5));
        for _ in 0..2 {
            shared.retry_source(reader, source, [source].into());
        }
        tokio::time::timeout(Duration::from_secs(10), async {
            while refreshes() < 3 || shared.tasks.len() > 1 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        gate.open(&name(5), 2);
        ends(Duration::from_secs(10)).await?;
        assert_eq!(refreshes(), 4);

        gate.seal(&name(5));
        shared.retry_source(reader, source, [source].into());
        gate.forget(&name(5));
        shared.evict(reader).await?;
        ends(Duration::from_secs(10)).await?;
        Ok(())
    }

    #[test]
    fn a_later_event_waits_for_a_repeat_only_for_a_time() -> HostResult<()> {
        use std::time::{Duration, Instant};

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let (space, other) = ([3; 32], [5; 32]);
        let (first, later) = ([1; 32], [2; 32]);
        let expect = |remaining: Duration| {
            let repeat = Repeat {
                event: first.to_vec(),
                order: 7,
                until: Instant::now() + remaining,
            };
            peer.repeats.lock().unwrap().insert(space, repeat);
        };

        expect(Duration::from_secs(60));
        assert!(peer.awaits_repeat(space, &later, 8));
        assert!(!peer.awaits_repeat(other, &later, 8));
        // The events that the session sent before it go on.
        assert!(!peer.awaits_repeat(space, &[0; 32], 6));
        assert!(!peer.awaits_repeat(space, &first, 9));
        assert!(!peer.awaits_repeat(space, &later, 10));

        expect(Duration::ZERO);
        assert!(!peer.awaits_repeat(space, &later, 8));

        // The earliest of several events is the one to wait for.
        peer.await_repeat_at(space, &first, 11);
        peer.await_repeat_at(space, &later, 12);
        assert!(peer.awaits_repeat(space, &later, 13));
        // It keeps its place if it comes again and finds no room.
        peer.await_repeat_at(space, &first, 14);
        assert!(peer.awaits_repeat(space, &later, 13));
        assert!(!peer.awaits_repeat(space, &first, 15));
        assert!(!peer.awaits_repeat(space, &later, 16));
        Ok(())
    }

    /// Regression test for 1.C7: a rule run started after its consumer has
    /// already left this host (sealed, forgotten, evicted) must settle
    /// immediately instead of waiting until shutdown.
    #[tokio::test]
    async fn rule_wave_started_after_its_consumer_left_does_not_hang() -> HostResult<()> {
        use crate::interconnect::GateTable;
        use std::time::Duration;

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let gate = Arc::new(GateTable::default());
        let directory = super::super::Directory::gated(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(4),
                ..Default::default()
            },
            Some(gate.clone()),
        )?;
        let shared = &directory.shared;
        let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
        gate.open(&name(3), 1);
        gate.open(&name(5), 1);
        let (source, _) = create_seeded(&directory, &peer, 3)?;
        let (consumer, _) = create_seeded(&directory, &peer, 5)?;
        // Record a dependency edge, then have the consumer leave permanently.
        shared.catalog.replace_follows(
            consumer,
            &[super::super::catalog::Follow {
                source_space: source,
                lineage: commonfabric_core_ir::plan::LineageId([7; 32]),
                publisher: peer.session.principal.0,
            }],
        )?;
        gate.seal(&name(5));
        gate.forget(&name(5));
        shared.evict(consumer).await?;
        assert!(
            shared.catalog.follows(consumer)?.is_empty(),
            "evicting a forgotten consumer must clear its consumer dependency edges"
        );
        // Even if a rule row is queued for the departed consumer, the run must
        // settle its queue row and exit without waiting until shutdown.
        shared.catalog.queue_rules(
            source,
            (0, 1),
            &RuleWriter::new(peer.session.principal, None),
            &[consumer].into(),
        )?;
        let cut = RuleCut {
            source,
            generation: 0,
            position: 1,
        };
        shared.resume_cut(cut, None)?;
        shared.rules_rest(consumer).await;
        shared.tasks.close();
        let ended = tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait()).await;
        assert!(
            ended.is_ok(),
            "the rule run still waits for a consumer that left before it started"
        );
        assert!(
            shared.catalog.pending_rules(None)?.is_empty(),
            "settled departed-consumer rule row should be cleared from rule_queue"
        );
        Ok(())
    }

    /// Regression test for 1.C7: repeated rule runs targeting a departed
    /// consumer must not accumulate parked tasks, while a run for a still-
    /// sealed consumer (present on this host) continues to park until reopened.
    #[tokio::test]
    async fn waves_for_a_departed_consumer_do_not_accumulate() -> HostResult<()> {
        use crate::interconnect::GateTable;
        use std::time::Duration;

        // 1. Departed consumer (forgotten + evicted): 3 runs leave 0 parked tasks.
        {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _out) = connect(&host);
            let dir = tempfile::tempdir()?;
            let gate = Arc::new(GateTable::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
            gate.open(&name(3), 1);
            gate.open(&name(5), 1);
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (consumer, _) = create_seeded(&directory, &peer, 5)?;
            gate.seal(&name(5));
            gate.forget(&name(5));
            shared.evict(consumer).await?;
            let writer = RuleWriter::new(peer.session.principal, None);
            for position in 1..=3u64 {
                shared
                    .catalog
                    .queue_rules(source, (0, position), &writer, &[consumer].into())?;
                shared.resume_cut(
                    RuleCut {
                        source,
                        generation: 0,
                        position,
                    },
                    None,
                )?;
                shared.rules_rest(consumer).await;
            }
            shared.tasks.close();
            let ended = tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait()).await;
            assert!(
                ended.is_ok(),
                "{} rule-run tasks still wait for a consumer that left for good",
                shared.tasks.len()
            );
            assert!(shared.catalog.pending_rules(None)?.is_empty());
        }

        // 2. Control: consumer is sealed (still known on this host, not forgotten)
        // -> run parks until gate reopens, then completes cleanly.
        {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _out) = connect(&host);
            let dir = tempfile::tempdir()?;
            let gate = Arc::new(GateTable::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
            gate.open(&name(3), 1);
            gate.open(&name(5), 1);
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (consumer, _) = create_seeded(&directory, &peer, 5)?;
            gate.seal(&name(5));
            shared.evict(consumer).await?;
            let writer = RuleWriter::new(peer.session.principal, None);
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[consumer].into())?;
            shared.resume_cut(
                RuleCut {
                    source,
                    generation: 0,
                    position: 1,
                },
                None,
            )?;
            shared.rules_rest(consumer).await;
            assert_eq!(
                shared.catalog.pending_rules(None)?.len(),
                1,
                "sealed consumer rule must remain queued until gate reopens"
            );
            gate.open(&name(5), 2);
            shared.tasks.close();
            tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait()).await?;
            assert!(shared.catalog.pending_rules(None)?.is_empty());
        }

        Ok(())
    }

    /// Regression test for P1-1: subscribing to a view that fires `PerUser`
    /// issues (`routing.rs` `if let Some((instance, installed, view)) = issues`)
    /// must call `WritePermit::finish()` BEFORE sending `First` or deltas, and
    /// block the reply + undo the subscription if `finish()` returns an error.
    #[tokio::test]
    async fn subscribe_with_user_issues_blocks_reply_when_write_guard_finish_fails()
    -> HostResult<()> {
        use crate::interconnect::{
            GateRefusal, GateTable, InterconnectGate, WriteGuard, WritePermit,
        };
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };

        const ISSUE_PLAN: &str = r#"
import { pattern, once, handler, UI, type Default, type PerUser, type PatternState } from "@commonfabric/pattern-language";
interface State {
    version: Default<number, 1>;
    seen: PerUser<Default<string, "">>;
}
const remember = handler<{ text: string }, State>(({ text }, s) => { s.seen = s.seen + text; });
export const Work = pattern((s: PatternState<State>) => {
    const rememberTask = remember(s);
    const mine = once<PerUser<boolean>>(rememberTask, s.version > 0 ? { text: "x" } : undefined, s.version);
    return { rememberTask, seen: s.seen, mine, [UI]: <p>{mine.pending ? "Waiting" : s.seen}</p> };
});
"#;

        struct FailingGuard {
            inner: Option<WritePermit>,
            refusal: GateRefusal,
        }
        impl WriteGuard for FailingGuard {
            fn finish(mut self: Box<Self>) -> Result<(), GateRefusal> {
                drop(self.inner.take());
                Err(self.refusal)
            }
        }
        #[derive(Default)]
        struct FailingGate {
            table: GateTable,
            fail: Mutex<Option<GateRefusal>>,
        }
        impl InterconnectGate for FailingGate {
            fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal> {
                self.table.check(space, epoch)
            }
            fn admit_write(&self, space: &str, epoch: u64) -> Result<WritePermit, GateRefusal> {
                let inner = self.table.admit_write(space, epoch)?;
                if let Some(refusal) = *self.fail.lock().unwrap() {
                    Ok(WritePermit::with_guard(FailingGuard {
                        inner: Some(inner),
                        refusal,
                    }))
                } else {
                    Ok(inner)
                }
            }
            fn admit_local(&self, space: &str) -> Result<WritePermit, GateRefusal> {
                let inner = self.table.admit_local(space)?;
                if let Some(refusal) = *self.fail.lock().unwrap() {
                    Ok(WritePermit::with_guard(FailingGuard {
                        inner: Some(inner),
                        refusal,
                    }))
                } else {
                    Ok(inner)
                }
            }
            fn changes(&self, space: &str) -> tokio::sync::watch::Receiver<()> {
                self.table.changes(space)
            }
            fn drained<'a>(&'a self, space: &str) -> futures_util::future::BoxFuture<'a, ()> {
                self.table.drained(space)
            }
        }

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, direct_peer, mut direct_out) = connect(&host);
        let (_lease2, routed_peer, mut routed_out) = connect(&host);
        routed_peer.mark_routed(Some("router-test.cf".into()));
        assert_eq!(routed_peer.router_identity(), Some("router-test.cf"));
        // Another person, for whom the first two steps sent no event.
        let (_lease3, mut browser, mut browser_out) = connect_as(&host, AuthorityCase::Direct, 4);
        Arc::get_mut(&mut browser).unwrap().engine = true;

        let dir = tempfile::tempdir()?;
        let gate = Arc::new(FailingGate::default());
        let space_seed = 3u8;
        let space_id = SigningKey::from_seed(&[space_seed; 32]).did().digest();
        gate.table.open(&crate::auth::did(&space_id), 1);
        let directory = super::super::Directory::gated(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(2),
                ..Default::default()
            },
            Some(gate.clone()),
        )?;
        let (id, _) = create_seeded(&directory, &direct_peer, space_seed)?;
        let shared = &directory.shared;
        let (instance, mine_view, page_view) = {
            let mut turn = shared.turn(id).await?;
            turn.slot.wake(shared, id)?;
            let live = turn.slot.live.as_mut().unwrap();
            let request = CompileRequest {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), ISSUE_PLAN.into())].into(),
                lock: None,
                edits: Default::default(),
                lock_mode: LockMode::Init,
                limits: Default::default(),
            };
            let CompileResponse::Analyzed {
                executable: Some(compiled),
                ..
            } = compile_in_process(&request)
            else {
                panic!("failed to compile ISSUE_PLAN");
            };
            let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes)?;
            let lineage = plan.header.lineage;
            live.save_system(direct_peer.session, lineage, request, compiled)?;
            let instance = *live
                .core
                .instantiate_event(
                    direct_peer.session,
                    lineage,
                    &Default::default(),
                    false,
                    crate::lifecycle::now() as i64,
                    Some((&[42; 32], live.position + 1)),
                )
                .unwrap()
                .instance_id
                .as_bytes();
            live.position += 1;
            grant_role(live, &direct_peer, 2, &browser, Role::Writer)?;
            direct_peer.ids.lock().unwrap().sent(id, instance);
            routed_peer.ids.lock().unwrap().sent(id, instance);
            browser.ids.lock().unwrap().sent(id, instance);
            let installed = live.instance_plan(&direct_peer, instance, None).unwrap();
            let page_view = crate::http::root_view(&installed.plan).unwrap().0;
            let mine_view = installed
                .plan
                .interface
                .outputs
                .iter()
                .find(|(_, out)| out.name.current == "mine".into())
                .map(|(v, _)| v.0)
                .expect("mine output view");
            (instance, mine_view, page_view)
        };

        let refusal = GateRefusal::GateClosed { current: Some(1) };
        *gate.fail.lock().unwrap() = Some(refusal);

        let make_sub = |sub_id: u32, view: u32| {
            Request::View(
                ClientMessage::Subscribe(SubscribeMessage {
                    sub_id,
                    request_id: sub_id,
                    space: id.to_vec(),
                    instance: instance.to_vec(),
                    view,
                    parameters: vec![],
                    window: crate::protocol::ViewWindow {
                        cursor: vec![],
                        count: 16,
                    },
                    held_plan_hashes: vec![],
                    positions: None,
                    include_changes: false,
                    session_values: vec![],
                }),
                Default::default(),
            )
        };

        // 1. Direct peer: finish() fails after fire_read_issues -> must NOT send First;
        // must send Refusal and undo the subscription registration.
        let turn = shared.turn(id).await?;
        shared.dispatch(
            Some(turn),
            Admission::default(),
            &direct_peer,
            make_sub(1, mine_view),
            Options::default(),
            super::super::source::Compilations::default(),
        )?;
        let (bytes, _) = direct_out.try_recv().expect("expected Refusal reply");
        assert!(
            matches!(ServerMessage::decode(&bytes), Ok(ServerMessage::Refusal(_))),
            "expected Refusal when finish() fails on subscribe-fired issues, got: {:?}",
            ServerMessage::decode(&bytes)
        );
        assert!(direct_out.try_recv().is_err(), "no First or delta may leak");
        assert!(
            direct_peer.subs.lock().unwrap().is_empty(),
            "subscription must be undone on refusal"
        );

        // 2. Routed peer: finish() fails -> dispatch returns Err(GateRefusal),
        // zero frames sent to routed peer, subscription undone.
        let turn = shared.turn(id).await?;
        let err = shared
            .dispatch(
                Some(turn),
                Admission::default(),
                &routed_peer,
                make_sub(2, mine_view),
                Options::default(),
                super::super::source::Compilations::default(),
            )
            .unwrap_err();
        assert_eq!(err.downcast_ref::<GateRefusal>(), Some(&refusal));
        assert!(routed_out.try_recv().is_err(), "no First or delta may leak");
        assert!(
            routed_peer.subs.lock().unwrap().is_empty(),
            "routed subscription must be undone on refusal"
        );

        // 3. Browser: the queue delivers the page, and the same rules hold.
        let turn = shared.turn(id).await?;
        shared.dispatch(
            Some(turn),
            Admission::default(),
            &browser,
            make_sub(3, page_view),
            Options::default(),
            super::super::source::Compilations::default(),
        )?;
        let (bytes, _) = browser_out.try_recv().expect("expected Refusal reply");
        assert!(
            matches!(ServerMessage::decode(&bytes), Ok(ServerMessage::Refusal(_))),
            "expected Refusal when finish() fails on a page's first read, got: {:?}",
            ServerMessage::decode(&bytes)
        );
        assert!(
            browser_out.try_recv().is_err(),
            "no First or delta may leak"
        );
        assert!(
            browser.subs.lock().unwrap().is_empty(),
            "the page's subscription must be undone on refusal"
        );

        directory.shutdown().await;
        Ok(())
    }

    /// A gate takes its final cut of a space once every permit has finished.
    #[tokio::test]
    async fn a_root_change_writes_nothing_after_its_permit_finishes() -> HostResult<()> {
        use crate::interconnect::{
            GateRefusal, GateTable, InterconnectGate, WriteGuard, WritePermit,
        };
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        use std::path::PathBuf;

        const PLAN: &str = r#"
import { pattern, UI, type Default, type PatternState } from "@commonfabric/pattern-language";
export const Title = pattern((s: PatternState<{ title: Default<string, "Untitled"> }>) => ({
    [UI]: <p>{s.title}</p>,
}));
"#;

        /// The file's identity and the last epoch a writer claimed in it.
        type Version = ([u8; 32], u64);
        fn version(file: &PathBuf) -> Version {
            let read = commonfabric_core_store::binding::ParkedRead::open(file).unwrap();
            read.writer_version().unwrap()
        }

        struct RecordingGuard {
            _inner: WritePermit,
            file: PathBuf,
            finished: Arc<Mutex<Option<Version>>>,
        }
        impl WriteGuard for RecordingGuard {
            fn finish(self: Box<Self>) -> Result<(), GateRefusal> {
                *self.finished.lock().unwrap() = Some(version(&self.file));
                Ok(())
            }
        }
        struct RecordingGate {
            table: GateTable,
            file: PathBuf,
            finished: Arc<Mutex<Option<Version>>>,
        }
        impl RecordingGate {
            fn record(&self, inner: WritePermit) -> WritePermit {
                WritePermit::with_guard(RecordingGuard {
                    _inner: inner,
                    file: self.file.clone(),
                    finished: self.finished.clone(),
                })
            }
        }
        impl InterconnectGate for RecordingGate {
            fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal> {
                self.table.check(space, epoch)
            }
            fn admit_write(&self, space: &str, epoch: u64) -> Result<WritePermit, GateRefusal> {
                Ok(self.record(self.table.admit_write(space, epoch)?))
            }
            fn admit_local(&self, space: &str) -> Result<WritePermit, GateRefusal> {
                Ok(self.record(self.table.admit_local(space)?))
            }
            fn changes(&self, space: &str) -> tokio::sync::watch::Receiver<()> {
                self.table.changes(space)
            }
            fn drained<'a>(&'a self, space: &str) -> futures_util::future::BoxFuture<'a, ()> {
                self.table.drained(space)
            }
        }

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, owner, _out) = connect(&host);
        let (_browser_lease, mut browser, mut view_out) = connect(&host);
        Arc::get_mut(&mut browser).unwrap().engine = true;
        let dir = tempfile::tempdir()?;
        let key = SigningKey::from_seed(&[3; 32]);
        let id = key.did().digest();
        let gate = Arc::new(RecordingGate {
            table: GateTable::default(),
            file: super::super::sharded_path(&dir.path().join("data"), id).join("space.sqlite"),
            finished: Default::default(),
        });
        gate.table.open(&crate::auth::did(&id), 1);
        let directory = super::super::Directory::gated(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(2),
                ..Default::default()
            },
            Some(gate.clone()),
        )?;
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), PLAN.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compile_in_process(&request)
        else {
            panic!("failed to compile PLAN");
        };
        let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes)?;
        let lineage = plan.header.lineage;
        // A space accepts a root of the lineage that its genesis names.
        let mut genesis = commonfabric_core_abi::space::Genesis {
            space_id: id,
            first_owner: owner.session.principal.0,
            root: Some(lineage),
            created_at_ms: 0,
            space_key: vec![],
            signature: vec![],
        };
        genesis.sign(&key).unwrap();
        directory.create(owner.session.principal, &genesis)?;
        let shared = &directory.shared;
        let (instance, view) = {
            let mut turn = shared.turn(id).await?;
            turn.slot.wake(shared, id)?;
            let live = turn.slot.live.as_mut().unwrap();
            live.save_system(owner.session, lineage, request, compiled)?;
            let instance = *live
                .core
                .instantiate_event(
                    owner.session,
                    lineage,
                    &Default::default(),
                    false,
                    crate::lifecycle::now() as i64,
                    Some((&[42; 32], live.position + 1)),
                )
                .unwrap()
                .instance_id
                .as_bytes();
            live.position += 1;
            for peer in [&owner, &browser] {
                peer.ids.lock().unwrap().sent(id, instance);
            }
            (instance, crate::http::root_view(&plan).unwrap().0)
        };
        let subscribe = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: id.to_vec(),
            instance: instance.to_vec(),
            view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        });
        let designate = ClientMessage::DesignateRoot {
            client_event_id: vec![7; 32],
            space: id.to_vec(),
            instance: Some(instance.to_vec()),
        };
        for (peer, message) in [(&browser, subscribe), (&owner, designate)] {
            gate.finished.lock().unwrap().take();
            let turn = shared.turn(id).await?;
            shared.dispatch(
                Some(turn),
                Admission::default(),
                peer,
                Request::View(message, Default::default()),
                Options::default(),
                super::super::source::Compilations::default(),
            )?;
        }
        let first = ServerMessage::decode(&view_out.try_recv()?.0)?;
        assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
        let finished = gate.finished.lock().unwrap().take();
        assert_eq!(finished, Some(version(&gate.file)));

        let turn = shared.turn(id).await?;
        let live = turn.slot.live.as_ref().unwrap();
        assert!(live.engine.is_some());
        let behind = live.with_space_engine(|image| image.external_report(live.core.store()))?;
        assert!(behind.is_none(), "{behind:?}");
        drop(turn);
        directory.shutdown().await;
        Ok(())
    }

    /// The queue refuses a read when it has no session left for the browser.
    /// Such a read sends no event (VIEW-90).
    #[tokio::test]
    async fn a_single_read_that_the_queue_refuses_sends_no_event() -> HostResult<()> {
        const GREETING: &str = r#"
import { pattern, once, handler, UI, type Default, type PerUser, type PatternState } from "@commonfabric/pattern-language";
interface State {
    version: Default<number, 1>;
    seen: PerUser<Default<string, "">>;
}
const remember = handler<{ text: string }, State>(({ text }, s) => { s.seen = s.seen + text; });
export const Work = pattern((s: PatternState<State>) => {
    const mine = once<PerUser<boolean>>(remember(s), s.version > 0 ? { text: "x" } : undefined, s.version);
    return { remember: remember(s), seen: s.seen, [UI]: <p>{mine.pending ? "Waiting" : s.seen}</p> };
});
"#;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_author_lease, author, _author_out) = connect(&host);
        let (_first_lease, mut first, mut first_out) = connect_as(&host, AuthorityCase::Direct, 4);
        let (_other_lease, mut other, mut other_out) = connect_as(&host, AuthorityCase::Direct, 5);
        for peer in [&mut first, &mut other] {
            let peer = Arc::get_mut(peer).unwrap();
            peer.engine = true;
            peer.limits.max_sessions = 1;
        }
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (space, _) = create_space(&directory, &author)?;
        let shared = &directory.shared;
        let mut turn = shared.available(space).unwrap();
        turn.slot.wake(shared, space)?;
        let live = turn.slot.live.as_mut().unwrap();
        grant_role(live, &author, 2, &first, Role::Writer)?;
        grant_role(live, &author, 2, &other, Role::Writer)?;
        let (instance, ..) = install_setter(live, &author, GREETING)?;
        let plan = live.instance_plan(&first, instance, None).unwrap();
        let view = crate::http::root_view(&plan.plan).unwrap().0;
        let mut read = |peer: &Arc<Peer>, once: bool| -> HostResult<bool> {
            let mut wrote = false;
            shared.serve(
                &mut turn.slot,
                peer,
                Request::View(
                    ClientMessage::Subscribe(SubscribeMessage {
                        sub_id: 1,
                        request_id: 1,
                        space: space.to_vec(),
                        instance: instance.to_vec(),
                        view,
                        parameters: vec![],
                        window: ViewWindow {
                            cursor: vec![],
                            count: 10,
                        },
                        held_plan_hashes: vec![],
                        positions: None,
                        include_changes: false,
                        session_values: vec![],
                    }),
                    crate::protocol::ReadOptions {
                        once,
                        ..Default::default()
                    },
                ),
                Default::default(),
                Default::default(),
                Default::default(),
                &mut wrote,
            )?;
            Ok(wrote)
        };
        assert!(
            read(&first, false)?,
            "the first person's page sends an event"
        );
        assert!(matches!(
            ServerMessage::decode(&first_out.try_recv()?.0)?,
            ServerMessage::First(_)
        ));
        assert!(!read(&other, true)?, "a refused read sends no event");
        assert!(matches!(
            ServerMessage::decode(&other_out.try_recv()?.0)?,
            ServerMessage::Refusal(_)
        ));
        Ok(())
    }

    /// Regression test for 1.A5: overlapping stage guards on one peer (same
    /// space or concurrent turns on two different spaces, plus cross-thread
    /// engine delivery for a staged space) must never overwrite, reorder, or
    /// lose staged frames.
    #[tokio::test]
    async fn overlapping_stage_guards_on_one_peer_do_not_lose_frames() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, mut out) = connect(&host);
        let space_a = [0xAA; 32];
        let space_b = [0xBB; 32];

        // 1. Overlapping guards interleaved on the same space.
        let stage_a = StageGuard::for_peers(space_a, [peer.clone()]);
        peer.send_for(space_a, vec![0xA1]);
        let stage_b = StageGuard::for_peers(space_a, [peer.clone()]);
        peer.send_for(space_a, vec![0xB1]);
        stage_b.flush();
        stage_a.flush();
        let mut got = vec![];
        while let Ok((bytes, _)) = out.try_recv() {
            got.push(bytes);
        }
        assert!(
            got.contains(&vec![0xA1]) && got.contains(&vec![0xB1]),
            "a staged frame was lost: received {got:?}"
        );

        // 2. Concurrent turns on two different spaces sharing one peer.
        let both_begun = Arc::new(std::sync::Barrier::new(2));
        let both_sent = Arc::new(std::sync::Barrier::new(2));
        std::thread::scope(|scope| {
            let p1 = peer.clone();
            let b1 = both_begun.clone();
            let s1 = both_sent.clone();
            let t1 = scope.spawn(move || {
                let stage = StageGuard::for_peers(space_a, [p1.clone()]);
                b1.wait();
                p1.send_for(space_a, vec![0xC1]);
                s1.wait();
                stage.flush();
            });
            let p2 = peer.clone();
            let b2 = both_begun.clone();
            let s2 = both_sent.clone();
            let t2 = scope.spawn(move || {
                let stage = StageGuard::for_peers(space_b, [p2.clone()]);
                b2.wait();
                p2.send_for(space_b, vec![0xD1]);
                s2.wait();
                stage.flush();
            });
            t1.join().unwrap();
            t2.join().unwrap();
        });
        let mut concurrent = vec![];
        while let Ok((bytes, _)) = out.try_recv() {
            concurrent.push(bytes);
        }
        assert!(
            concurrent.contains(&vec![0xC1]) && concurrent.contains(&vec![0xD1]),
            "a concurrently staged frame was lost: received {concurrent:?}"
        );

        // 3. Cross-thread delivery for the same space (as engine.rs delivers
        // follow-up deltas from its worker thread) stays staged behind the
        // turn's receipt until flush.
        let stage = StageGuard::for_peers(space_a, [peer.clone()]);
        peer.send_for(space_a, vec![0xE1]);
        std::thread::scope(|scope| {
            let p = peer.clone();
            scope.spawn(move || p.send_for(space_a, vec![0xE2]));
        });
        assert!(
            out.try_recv().is_err(),
            "cross-thread frame for the staged space bypassed StageGuard"
        );
        stage.flush();
        let mut ordered = vec![];
        while let Ok((bytes, _)) = out.try_recv() {
            ordered.push(bytes);
        }
        assert_eq!(
            ordered,
            vec![vec![0xE1], vec![0xE2]],
            "receipt must precede cross-thread follow-up delta"
        );
        Ok(())
    }

    /// Regression test for 1.A5: dropping a refused stage guard must never drop
    /// frames emitted by another space's concurrent or overlapping turn (staged
    /// or unstaged) on the same peer.
    #[tokio::test]
    async fn refused_stage_does_not_drop_another_spaces_frames() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, mut out) = connect(&host);
        let space_a = [0xAA; 32];
        let space_b = [0xBB; 32];

        // 1. Overlapping staged guards for two spaces: A is refused (dropped), B flushes.
        let stage_a = StageGuard::for_peers(space_a, [peer.clone()]);
        peer.send_for(space_a, vec![0xA1]);
        let stage_b = StageGuard::for_peers(space_b, [peer.clone()]);
        peer.send_for(space_b, vec![0xB1]);
        drop(stage_a);
        stage_b.flush();
        let mut got = vec![];
        while let Ok((bytes, _)) = out.try_recv() {
            got.push(bytes);
        }
        assert_eq!(got, vec![vec![0xB1]], "B's committed frame was dropped");

        // 2. Concurrent threads: Thread 1 holds an open stage on space A (later
        // refused) while Thread 2 publishes an unstaged frame for space B to
        // the same peer.
        let stage_open = Arc::new(std::sync::Barrier::new(2));
        let other_sent = Arc::new(std::sync::Barrier::new(2));
        std::thread::scope(|scope| {
            let p1 = peer.clone();
            let o1 = stage_open.clone();
            let s1 = other_sent.clone();
            let t1 = scope.spawn(move || {
                let stage_a = StageGuard::for_peers(space_a, [p1.clone()]);
                p1.send_for(space_a, vec![0xA2]);
                o1.wait();
                s1.wait();
                drop(stage_a);
            });
            let p2 = peer.clone();
            let o2 = stage_open.clone();
            let s2 = other_sent.clone();
            let t2 = scope.spawn(move || {
                o2.wait();
                p2.send_for(space_b, vec![0xB2]);
                s2.wait();
            });
            t1.join().unwrap();
            t2.join().unwrap();
        });
        let mut concurrent = vec![];
        while let Ok((bytes, _)) = out.try_recv() {
            concurrent.push(bytes);
        }
        assert_eq!(
            concurrent,
            vec![vec![0xB2]],
            "another space's unstaged frame was captured or dropped by A's refused stage"
        );
        Ok(())
    }

    /// Regression test for R3-5: provisional overlay frames emitted via
    /// `Peer::enqueue_live` must be staged under the space's `StageGuard` so
    /// a refused write drops them and a flushed write keeps them ordered
    /// behind the staged receipt.
    #[tokio::test]
    async fn enqueue_live_is_staged_under_stage_guard() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, mut out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(2),
                ..Default::default()
            },
        )?;
        let (space, _) = create_seeded(&directory, &peer, 3)?;
        let mut turn = directory.shared.turn(space).await?;
        turn.slot.wake(&directory.shared, space)?;
        let live = turn.slot.live.as_ref().unwrap();
        let change = LiveChange {
            sub_id: 1,
            kind: LiveKind::Reverted,
            positions: Default::default(),
            revision: 7,
            delta: vec![],
        };
        let expected_live =
            frame().encode_live(live.generation, &[], std::slice::from_ref(&change))?;

        // 1. Refused (dropped) stage: neither the receipt nor the provisional
        //    overlay frame escapes.
        {
            let stage = StageGuard::for_peers(space, [peer.clone()]);
            peer.send_for(space, vec![0xD1]);
            peer.enqueue_live(space, live, std::slice::from_ref(&change));
            assert!(
                out.try_recv().is_err(),
                "staged receipt or live overlay frame escaped before finish"
            );
            drop(stage);
        }
        assert!(
            out.try_recv().is_err(),
            "refused stage leaked a provisional overlay frame"
        );

        // 2. Flushed stage: receipt and live overlay frame are both held until
        //    flush and arrive in exact order (receipt before live overlay).
        {
            let stage = StageGuard::for_peers(space, [peer.clone()]);
            peer.send_for(space, vec![0xD2]);
            peer.enqueue_live(space, live, std::slice::from_ref(&change));
            assert!(
                out.try_recv().is_err(),
                "frames must stay buffered until StageGuard::flush"
            );
            stage.flush();
        }
        let mut got = vec![];
        while let Ok((bytes, _)) = out.try_recv() {
            got.push(bytes);
        }
        assert_eq!(
            got,
            vec![vec![0xD2], expected_live],
            "staged receipt must precede live overlay frame on flush"
        );
        Ok(())
    }

    /// Test gate wrapping `GateTable` with configurable `SpaceLocation` answers
    /// (modeling a cluster placement feed that can lag behind local admission
    /// or report `Here`/`Parked`/`Elsewhere`).
    #[derive(Default)]
    struct LocationGate {
        table: crate::interconnect::GateTable,
        locations: Mutex<BTreeMap<String, crate::interconnect::SpaceLocation>>,
    }

    impl LocationGate {
        fn set_location(&self, space: &str, location: crate::interconnect::SpaceLocation) {
            self.locations
                .lock()
                .unwrap()
                .insert(space.to_owned(), location);
            self.table.notify_changed(space);
        }
    }

    impl crate::interconnect::InterconnectGate for LocationGate {
        fn check(&self, space: &str, epoch: u64) -> Result<(), crate::interconnect::GateRefusal> {
            self.table.check(space, epoch)
        }
        fn admit_write(
            &self,
            space: &str,
            epoch: u64,
        ) -> Result<crate::interconnect::WritePermit, crate::interconnect::GateRefusal> {
            self.table.admit_write(space, epoch)
        }
        fn admit_local(
            &self,
            space: &str,
        ) -> Result<crate::interconnect::WritePermit, crate::interconnect::GateRefusal> {
            self.table.admit_local(space)
        }
        fn changes(&self, space: &str) -> tokio::sync::watch::Receiver<()> {
            self.table.changes(space)
        }
        fn drained<'a>(&'a self, space: &str) -> futures_util::future::BoxFuture<'a, ()> {
            self.table.drained(space)
        }
        fn space_location(&self, space: &str) -> crate::interconnect::SpaceLocation {
            self.locations
                .lock()
                .unwrap()
                .get(space)
                .copied()
                .unwrap_or(crate::interconnect::SpaceLocation::Unknown)
        }
    }

    /// Regression test for R3-6: a stale/laggy placement feed reporting
    /// `Elsewhere` or `Parked` while `admit_local` succeeds must never cause
    /// `turn_once_admitted` or rule runs to abandon an admitted local space.
    #[tokio::test]
    async fn laggy_placement_feed_does_not_abandon_admitted_local_space() -> HostResult<()> {
        use crate::interconnect::SpaceLocation;
        use std::time::Duration;

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let gate = Arc::new(LocationGate::default());
        let directory = super::super::Directory::gated(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(4),
                ..Default::default()
            },
            Some(gate.clone()),
        )?;
        let shared = &directory.shared;
        let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
        gate.table.open(&name(3), 1);
        gate.table.open(&name(5), 1);
        let (source, _) = create_seeded(&directory, &peer, 3)?;
        let (consumer, _) = create_seeded(&directory, &peer, 5)?;

        for stale in [SpaceLocation::Elsewhere, SpaceLocation::Parked] {
            gate.set_location(&name(3), stale);
            gate.set_location(&name(5), stale);
            let turn =
                tokio::time::timeout(Duration::from_secs(5), shared.turn_once_admitted(consumer))
                    .await?;
            assert!(
                turn.is_some(),
                "turn_once_admitted abandoned an admitted local space when feed lagged as {stale:?}"
            );
            drop(turn);
        }

        // A rule run while both spaces are locally admitted and the feed still
        // lags as `Elsewhere` must execute and settle normally.
        gate.set_location(&name(3), SpaceLocation::Elsewhere);
        gate.set_location(&name(5), SpaceLocation::Elsewhere);
        shared.catalog.queue_rules(
            source,
            (0, 1),
            &RuleWriter::new(peer.session.principal, None),
            &[consumer].into(),
        )?;
        shared.resume_cut(
            RuleCut {
                source,
                generation: 0,
                position: 1,
            },
            None,
        )?;
        shared.rules_rest(consumer).await;
        shared.tasks.close();
        tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait()).await?;
        assert!(shared.catalog.pending_rules(None)?.is_empty());
        Ok(())
    }

    /// Regression test for R3-6: while a consumer is sealed (`GateClosed { current: Some(_) }`),
    /// e.g. during an aborted move, reporting `Parked` or `Elsewhere` must NOT
    /// strand pending rule runs or `turn_once_admitted` — both must wait for
    /// gate change and complete after reopen.
    #[tokio::test]
    async fn sealed_gate_waits_and_resumes_after_reopen_even_if_location_is_parked_or_elsewhere()
    -> HostResult<()> {
        use crate::interconnect::SpaceLocation;
        use std::time::Duration;

        for loc in [SpaceLocation::Parked, SpaceLocation::Elsewhere] {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _out) = connect(&host);
            let dir = tempfile::tempdir()?;
            let gate = Arc::new(LocationGate::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
            gate.table.open(&name(3), 1);
            gate.table.open(&name(5), 1);
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (consumer, _) = create_seeded(&directory, &peer, 5)?;

            gate.table.seal(&name(5));
            gate.set_location(&name(5), loc);

            let waiting_turn = {
                let shared = shared.clone();
                tokio::spawn(async move { shared.turn_once_admitted(consumer).await.is_some() })
            };

            shared.catalog.queue_rules(
                source,
                (0, 1),
                &RuleWriter::new(peer.session.principal, None),
                &[consumer].into(),
            )?;
            shared.resume_cut(
                RuleCut {
                    source,
                    generation: 0,
                    position: 1,
                },
                None,
            )?;
            shared.rules_rest(consumer).await;
            tokio::task::yield_now().await;

            assert_eq!(
                shared.catalog.pending_rules(None)?.len(),
                1,
                "sealed consumer rule must stay queued while sealed with location {loc:?}"
            );
            assert!(
                !waiting_turn.is_finished(),
                "turn_once_admitted must wait while sealed with location {loc:?}"
            );

            // Abort the move: reopen the consumer even while the placement feed
            // still lags as `loc`.
            gate.table.open(&name(5), 2);
            assert!(
                tokio::time::timeout(Duration::from_secs(5), waiting_turn).await??,
                "turn_once_admitted must succeed after reopen with lagging {loc:?}"
            );
            shared.tasks.close();
            tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait()).await?;
            assert!(
                shared.catalog.pending_rules(None)?.is_empty(),
                "queued rule must run and settle after reopen with {loc:?}"
            );
        }
        Ok(())
    }

    /// Regression test for R3-4 (kills `C7_ALWAYS`): during a restart or
    /// activation window where the consumer has not yet reopened (`GateClosed { current: None }`,
    /// not explicitly unmounted/evicted here, and `space_location` is `Here`,
    /// `Parked`, or `Unknown`), queued rules must remain pending and execute
    /// once the consumer opens instead of being settled unrun.
    #[tokio::test]
    async fn restart_window_keeps_rules_pending_until_consumer_opens() -> HostResult<()> {
        use crate::interconnect::SpaceLocation;
        use std::time::Duration;

        for loc in [
            SpaceLocation::Here,
            SpaceLocation::Parked,
            SpaceLocation::Unknown,
        ] {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _out) = connect(&host);
            let dir = tempfile::tempdir()?;
            let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
            let (source, consumer);
            // Phase 1: create both spaces, park the consumer so it has no
            // `active` row or in-memory slot, and queue a rule for it.
            {
                let gate = Arc::new(LocationGate::default());
                gate.table.open(&name(3), 1);
                gate.table.open(&name(5), 1);
                let directory = super::super::Directory::gated(
                    dir.path(),
                    super::super::CreationPolicy {
                        default: Some(4),
                        ..Default::default()
                    },
                    Some(gate.clone()),
                )?;
                (source, _) = create_seeded(&directory, &peer, 3)?;
                (consumer, _) = create_seeded(&directory, &peer, 5)?;
                directory.shared.catalog.parked(consumer)?;
                directory.shared.catalog.queue_rules(
                    source,
                    (0, 1),
                    &RuleWriter::new(peer.session.principal, None),
                    &[consumer].into(),
                )?;
                directory.shared.stop.cancel();
                directory.shared.tasks.close();
                directory.shared.tasks.wait().await;
            }

            // Phase 2: simulate process restart. `space_roots` is empty,
            // `active` has no row for `consumer`, and `consumer`'s gate is
            // still `GateClosed { current: None }`. Source opens first.
            let gate = Arc::new(LocationGate::default());
            gate.set_location(&name(5), loc);
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            gate.table.open(&name(3), 1);
            shared.rules_rest(consumer).await;
            tokio::task::yield_now().await;

            assert_eq!(
                shared.catalog.pending_rules(None)?.len(),
                1,
                "queued rule was settled unrun during restart window with location {loc:?}"
            );

            // Consumer now opens on this host -> run resumes and settles it.
            gate.table.open(&name(5), 1);
            shared.tasks.close();
            tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait()).await?;
            assert!(
                shared.catalog.pending_rules(None)?.is_empty(),
                "queued rule must run and settle once consumer opens (location {loc:?})"
            );
        }
        Ok(())
    }

    /// Regression test for C7 (kills `C7_NOCLEAR_UNMOUNT`): unmounting a
    /// mounted consumer clears its dependency edges and queued rules, and marks
    /// it departed so subsequent runs targeting it settle without hanging.
    #[tokio::test]
    async fn unmount_clears_departed_consumer_and_unblocks_subsequent_waves() -> HostResult<()> {
        use crate::interconnect::GateTable;
        use std::time::Duration;

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let consumer_root = tempfile::tempdir()?;
        let gate = Arc::new(GateTable::default());
        let directory = super::super::Directory::gated(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(4),
                ..Default::default()
            },
            Some(gate.clone()),
        )?;
        let shared = &directory.shared;
        let source = SigningKey::from_seed(&[3; 32]).did().digest();
        let consumer = SigningKey::from_seed(&[5; 32]).did().digest();
        let source_name = crate::auth::did(&source);
        let consumer_name = crate::auth::did(&consumer);

        shared.mount(consumer, consumer_root.path()).await?;
        gate.open(&source_name, 1);
        gate.open(&consumer_name, 1);
        create_seeded(&directory, &peer, 3)?;
        create_seeded(&directory, &peer, 5)?;

        shared.catalog.replace_follows(
            consumer,
            &[super::super::catalog::Follow {
                source_space: source,
                lineage: commonfabric_core_ir::plan::LineageId([7; 32]),
                publisher: peer.session.principal.0,
            }],
        )?;
        let writer = RuleWriter::new(peer.session.principal, None);
        shared
            .catalog
            .queue_rules(source, (0, 1), &writer, &[consumer].into())?;

        // Seal, forget, and evict while still mounted: `close` leaves consumer
        // rows intact until `unmount` completes.
        gate.seal(&consumer_name);
        gate.forget(&consumer_name);
        shared.evict(consumer).await?;
        assert!(
            !shared.catalog.follows(consumer)?.is_empty(),
            "mounted consumer rows should remain until unmount"
        );

        shared.unmount(consumer).await?;
        assert!(
            shared.catalog.follows(consumer)?.is_empty(),
            "unmount must clear departed consumer's dependency edges"
        );
        assert!(
            shared.catalog.pending_rules(None)?.is_empty(),
            "unmount must clear departed consumer's queued rules"
        );

        // Any subsequent run queued for the unmounted consumer must settle
        // immediately without hanging.
        shared
            .catalog
            .queue_rules(source, (0, 2), &writer, &[consumer].into())?;
        shared.resume_cut(
            RuleCut {
                source,
                generation: 0,
                position: 2,
            },
            None,
        )?;
        shared.rules_rest(consumer).await;
        shared.tasks.close();
        let ended = tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait()).await;
        assert!(
            ended.is_ok(),
            "rule run hung after consumer was explicitly unmounted"
        );
        assert!(shared.catalog.pending_rules(None)?.is_empty());
        Ok(())
    }

    /// Regression test for N1: when a rule run stalls on a `Parked` consumer
    /// in an earlier rank while a live consumer sits in a later rank, flipping
    /// the parked consumer's placement to `Elsewhere` (notifying `changes` with
    /// no gate open/seal/forget) must wake and resume the run so BOTH
    /// consumers settle and 0 tasks leak without any later cut or restart.
    #[tokio::test]
    async fn location_flip_to_elsewhere_resumes_waiting_wave_for_later_ranks() -> HostResult<()> {
        use crate::interconnect::{GateTable, SpaceLocation};
        use std::time::Duration;

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
        let policy = || super::super::CreationPolicy {
            default: Some(4),
            ..Default::default()
        };
        let (source, parked, live) = {
            let gate = Arc::new(GateTable::default());
            let directory =
                super::super::Directory::gated(dir.path(), policy(), Some(gate.clone()))?;
            gate.open(&name(3), 1);
            gate.open(&name(5), 1);
            gate.open(&name(7), 1);
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (parked, _) = create_seeded(&directory, &peer, 5)?;
            let (live, _) = create_seeded(&directory, &peer, 7)?;
            assert_eq!(directory.park_idle(Duration::ZERO)?, 3);
            directory.shutdown().await;
            (source, parked, live)
        };

        let gate = Arc::new(LocationGate::default());
        gate.set_location(&name(5), SpaceLocation::Parked);
        let directory = super::super::Directory::gated(dir.path(), policy(), Some(gate.clone()))?;
        let shared = &directory.shared;
        gate.table.open(&name(3), 2);
        gate.table.open(&name(7), 2);

        let writer = RuleWriter::new(peer.session.principal, None);
        let cut = RuleCut {
            source,
            generation: 0,
            position: 1,
        };
        // Queue C (parked) before D (live): each consumer missing from the
        // live graph gets its own rank in queue order, so D follows C.
        shared
            .catalog
            .queue_rules(source, (0, 1), &writer, &[parked].into())?;
        shared
            .catalog
            .queue_rules(source, (0, 1), &writer, &[live].into())?;
        shared.resume_cut(cut, None)?;
        shared.rules_rest(parked).await;
        tokio::task::yield_now().await;

        assert_eq!(
            shared.catalog.pending_rules(None)?.len(),
            2,
            "cut 1 must stay pending while C is Parked"
        );
        assert!(
            !shared.tasks.is_empty(),
            "run task should be waiting on C while Parked"
        );

        // Placement feed learns C moved Elsewhere (no gate open/seal/forget).
        gate.set_location(&name(5), SpaceLocation::Elsewhere);

        shared.tasks.close();
        tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait())
            .await
            .expect("waiting run did not resume and exit after C moved Elsewhere");
        assert!(
            shared.catalog.pending_rules(None)?.is_empty(),
            "both C (Departed) and later-rank D (live) must settle without a later cut or restart"
        );
        Ok(())
    }

    /// Regression test for N1: when a rule run is waiting on a sealed/refused
    /// consumer in an earlier rank while a live consumer sits in a later rank,
    /// unmounting (or forgetting) the refused consumer must resume the cut so
    /// the later-rank consumer runs and settles with 0 tasks leaked.
    #[tokio::test]
    async fn unmount_of_refused_consumer_resumes_wave_for_later_ranks() -> HostResult<()> {
        use super::super::catalog::EdgeKind;
        use crate::interconnect::GateTable;
        use std::time::Duration;

        // Case 1: consumer is mounted, sealed, evicted, and unmounted (no forget).
        for wave in [false, true] {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _out) = connect(&host);
            let dir = tempfile::tempdir()?;
            let consumer_root = tempfile::tempdir()?;
            let gate = Arc::new(GateTable::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            let source = SigningKey::from_seed(&[3; 32]).did().digest();
            let consumer = SigningKey::from_seed(&[5; 32]).did().digest();
            let live = SigningKey::from_seed(&[7; 32]).did().digest();
            let source_name = crate::auth::did(&source);
            let consumer_name = crate::auth::did(&consumer);
            let live_name = crate::auth::did(&live);

            shared.mount(consumer, consumer_root.path()).await?;
            gate.open(&source_name, 1);
            gate.open(&consumer_name, 1);
            gate.open(&live_name, 1);
            create_seeded(&directory, &peer, 3)?;
            create_seeded(&directory, &peer, 5)?;
            create_seeded(&directory, &peer, 7)?;

            gate.seal(&consumer_name);
            shared.evict(consumer).await?;

            if wave {
                let mounted = [(source, EdgeKind::RuleTrigger)];
                shared.catalog.replace_edges(consumer, &mounted)?;
                shared.catalog.replace_edges(live, &mounted)?;
            }
            let writer = RuleWriter::new(peer.session.principal, None);
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[consumer].into())?;
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[live].into())?;
            shared.resume_cut(
                RuleCut {
                    source,
                    generation: 0,
                    position: 1,
                },
                None,
            )?;
            // The later space waits only in a wave. A run of its own has ended.
            let waiting = if wave { 2 } else { 1 };
            reservation_ends(shared, consumer).await;
            for space in [consumer, live] {
                shared.rules_rest(space).await;
            }
            assert_eq!(shared.catalog.pending_rules(None)?.len(), waiting);

            shared.unmount(consumer).await?;
            shared.tasks.close();
            tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait())
                .await
                .expect("waiting run did not resume after refused consumer unmounted");
            assert!(
                shared.catalog.pending_rules(None)?.is_empty(),
                "unmounting refused consumer must settle later-rank live consumer too"
            );
        }

        // Case 2 (Round 5 blocker 2-4): bare `gate.forget()` without unmount or
        // `SpaceLocation::Elsewhere` must NOT mark the consumer departed or drop
        // its queued rule; reopening the consumer runs both its rule and the
        // later-rank consumer's rule.
        for wave in [false, true] {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _out) = connect(&host);
            let dir = tempfile::tempdir()?;
            let gate = Arc::new(GateTable::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
            gate.open(&name(3), 1);
            gate.open(&name(5), 1);
            gate.open(&name(7), 1);
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (consumer, _) = create_seeded(&directory, &peer, 5)?;
            let (live, _) = create_seeded(&directory, &peer, 7)?;

            gate.seal(&name(5));
            if wave {
                let mounted = [(source, EdgeKind::RuleTrigger)];
                shared.catalog.replace_edges(consumer, &mounted)?;
                shared.catalog.replace_edges(live, &mounted)?;
            }
            let writer = RuleWriter::new(peer.session.principal, None);
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[consumer].into())?;
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[live].into())?;
            shared.resume_cut(
                RuleCut {
                    source,
                    generation: 0,
                    position: 1,
                },
                None,
            )?;
            // The later space waits only in a wave. A run of its own has ended.
            let waiting = if wave { 2 } else { 1 };
            reservation_ends(shared, consumer).await;
            for space in [consumer, live] {
                shared.rules_rest(space).await;
            }
            assert_eq!(shared.catalog.pending_rules(None)?.len(), waiting);

            gate.forget(&name(5));
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(
                !shared.is_marked_departed(consumer),
                "bare gate.forget() must not mark consumer departed"
            );
            assert_eq!(
                shared.catalog.pending_rules(None)?.len(),
                waiting,
                "bare gate.forget() must keep queued rules pending until reopen or positive departure"
            );

            // Consumer reopens on this host -> run resumes and runs both rules.
            gate.open(&name(5), 2);
            shared.tasks.close();
            tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait())
                .await
                .expect("waiting run did not resume after forgotten consumer reopened");
            assert!(
                shared.catalog.pending_rules(None)?.is_empty(),
                "reopening forgotten consumer must run and settle all queued rules"
            );
        }

        Ok(())
    }

    /// Regression test for Round 5 blocker 2-3: a consumer that is marked
    /// departed while its gate still knows it (`GateClosed { current: Some(_) }`)
    /// must park quietly on `changed` instead of hot-looping `resume_cut`.
    #[tokio::test]
    async fn marked_and_sealed_consumer_does_not_spin_resume_cut() -> HostResult<()> {
        use crate::interconnect::{
            GateRefusal, GateTable, InterconnectGate, SpaceLocation, WritePermit,
        };
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::time::Duration;

        struct CountingGate {
            table: GateTable,
            admit_calls: AtomicUsize,
            target: String,
        }
        impl InterconnectGate for CountingGate {
            fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal> {
                self.table.check(space, epoch)
            }
            fn admit_write(&self, space: &str, epoch: u64) -> Result<WritePermit, GateRefusal> {
                self.table.admit_write(space, epoch)
            }
            fn admit_local(&self, space: &str) -> Result<WritePermit, GateRefusal> {
                if space == self.target {
                    self.admit_calls.fetch_add(1, Ordering::SeqCst);
                }
                self.table.admit_local(space)
            }
            fn changes(&self, space: &str) -> tokio::sync::watch::Receiver<()> {
                self.table.changes(space)
            }
            fn drained<'a>(
                &'a self,
                space: &str,
            ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
                self.table.drained(space)
            }
            fn space_location(&self, _space: &str) -> SpaceLocation {
                SpaceLocation::Unknown
            }
        }

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
        let gate = Arc::new(CountingGate {
            table: GateTable::default(),
            admit_calls: AtomicUsize::new(0),
            target: name(5),
        });
        let directory = super::super::Directory::gated(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(4),
                ..Default::default()
            },
            Some(gate.clone()),
        )?;
        let shared = &directory.shared;
        gate.table.open(&name(3), 1);
        gate.table.open(&name(5), 1);
        gate.table.open(&name(7), 1);
        let (source, _) = create_seeded(&directory, &peer, 3)?;
        let (consumer, _) = create_seeded(&directory, &peer, 5)?;
        let (live, _) = create_seeded(&directory, &peer, 7)?;

        // Seal the consumer AND mark it departed while the gate still knows it.
        gate.table.seal(&name(5));
        shared.mark_departed(consumer);
        gate.admit_calls.store(0, Ordering::SeqCst);

        let writer = RuleWriter::new(peer.session.principal, None);
        shared
            .catalog
            .queue_rules(source, (0, 1), &writer, &[consumer].into())?;
        shared
            .catalog
            .queue_rules(source, (0, 1), &writer, &[live].into())?;
        shared.resume_cut(
            RuleCut {
                source,
                generation: 0,
                position: 1,
            },
            None,
        )?;
        shared.rules_rest(consumer).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let calls = gate.admit_calls.load(Ordering::SeqCst);
        assert!(
            calls <= 6,
            "refused run hot-looped on marked+sealed consumer: {calls} admit_local calls in 300ms"
        );

        // Once the gate forgets the consumer, `changed` wakes the run and
        // settles both the departed consumer and the later-rank live consumer.
        gate.table.forget(&name(5));
        shared.tasks.close();
        tokio::time::timeout(Duration::from_secs(5), shared.tasks.wait())
            .await
            .expect("run did not settle after marked+sealed consumer was forgotten");
        assert!(shared.catalog.pending_rules(None)?.is_empty());
        Ok(())
    }

    /// Instrumented test gate wrapping `GateTable` with configurable
    /// `SpaceLocation` answers and deterministic `admit_local` call-count
    /// watches so stateful interleaving tests synchronize and verify zero
    /// busy-spin without wall-clock sleeps.
    #[derive(Default)]
    struct InstrumentedGate {
        table: crate::interconnect::GateTable,
        locations: Mutex<BTreeMap<String, crate::interconnect::SpaceLocation>>,
        admit_calls: Mutex<BTreeMap<String, tokio::sync::watch::Sender<usize>>>,
    }

    impl InstrumentedGate {
        fn set_location(&self, space: &str, loc: crate::interconnect::SpaceLocation) {
            {
                let mut m = self.locations.lock().unwrap();
                if loc == crate::interconnect::SpaceLocation::Unknown {
                    m.remove(space);
                } else {
                    m.insert(space.to_owned(), loc);
                }
            }
            self.table.notify_changed(space);
        }

        fn admit_count(&self, space: &str) -> usize {
            self.admit_calls
                .lock()
                .unwrap()
                .get(space)
                .map_or(0, |tx| *tx.borrow())
        }

        fn reset_counts(&self) {
            for tx in self.admit_calls.lock().unwrap().values() {
                tx.send_replace(0);
            }
        }

        async fn wait_admit_at_least(&self, space: &str, min: usize, ctx: &str) -> usize {
            let mut rx = self
                .admit_calls
                .lock()
                .unwrap()
                .entry(space.to_owned())
                .or_insert_with(|| tokio::sync::watch::Sender::new(0))
                .subscribe();
            *rx.wait_for(|&n| n >= min)
                .await
                .unwrap_or_else(|_| panic!("{ctx}: instrumented gate sender closed for {space}"))
        }
    }

    impl crate::interconnect::InterconnectGate for InstrumentedGate {
        fn check(&self, space: &str, epoch: u64) -> Result<(), crate::interconnect::GateRefusal> {
            self.table.check(space, epoch)
        }
        fn admit_write(
            &self,
            space: &str,
            epoch: u64,
        ) -> Result<crate::interconnect::WritePermit, crate::interconnect::GateRefusal> {
            self.table.admit_write(space, epoch)
        }
        fn admit_local(
            &self,
            space: &str,
        ) -> Result<crate::interconnect::WritePermit, crate::interconnect::GateRefusal> {
            let result = self.table.admit_local(space);
            self.admit_calls
                .lock()
                .unwrap()
                .entry(space.to_owned())
                .or_insert_with(|| tokio::sync::watch::Sender::new(0))
                .send_modify(|n| *n += 1);
            result
        }
        fn changes(&self, space: &str) -> tokio::sync::watch::Receiver<()> {
            self.table.changes(space)
        }
        fn drained<'a>(&'a self, space: &str) -> futures_util::future::BoxFuture<'a, ()> {
            self.table.drained(space)
        }
        fn space_location(&self, space: &str) -> crate::interconnect::SpaceLocation {
            self.locations
                .lock()
                .unwrap()
                .get(space)
                .copied()
                .unwrap_or(crate::interconnect::SpaceLocation::Unknown)
        }
    }

    /// Deterministically probes a parked run task across repeated runtime
    /// yields to prove zero busy-spin without wall-clock sleeps.
    async fn spin_probe_zero_admits(gate: &InstrumentedGate, space: &str, ctx: &str) {
        for _ in 0..4 {
            tokio::task::yield_now().await;
        }
        let baseline = gate.admit_count(space);
        for _ in 0..24 {
            tokio::task::yield_now().await;
        }
        let after = gate.admit_count(space);
        assert_eq!(
            after,
            baseline,
            "{ctx}: busy-spin detected while parked on {space} ({} extra admit_local calls)",
            after - baseline
        );
    }

    /// Waits for all active directory tasks to settle and reopens the tracker
    /// so subsequent runs can be launched on the same directory.
    async fn wait_tasks_idle(shared: &Arc<super::super::create::Shared>, ctx: &str) {
        shared.tasks.close();
        // A refresh can still be committing on a blocking worker. Keep the
        // fixture alive through the commit and every task the run starts.
        shared.tasks.wait().await;
        assert!(
            shared.waves.lock().unwrap().reserved.is_empty(),
            "{ctx}: run left reservations after all tasks completed"
        );
        assert!(
            shared.failed_effects.lock().unwrap().is_empty(),
            "{ctx}: run failed before settlement"
        );
        shared.tasks.reopen();
    }

    /// Deterministic SplitMix64 PRNG for reproducible stateful interleaving tests.
    struct SplitMix64(u64);

    impl SplitMix64 {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn gen_range(&mut self, upper: usize) -> usize {
            (self.next_u64() as usize) % upper
        }
    }

    /// Stateful randomized interleaving test across `(seal, bare forget, open,
    /// evict, unmount, remount, set_location, mark_departed)` over runs of 3 consumers
    /// using deterministic gate-admission synchronization (zero wall-clock
    /// sleeps) to verify:
    /// 1. Zero busy-spin (bounded per-step admit calls + zero spin-probe calls),
    /// 2. Zero dropped rules for surviving `Here` consumers,
    /// 3. Zero hung runs when a consumer departs or moves `Elsewhere`,
    /// 4. Zero accumulated stale runs after departure, and clean recovery after
    ///    `unmount -> remount -> reopen`.
    #[tokio::test]
    async fn randomized_gate_and_location_interleavings_never_spin_or_drop_rules() -> HostResult<()>
    {
        use crate::interconnect::SpaceLocation;

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let seeds: [u8; 4] = [3, 5, 7, 9];
        let ids: Vec<SpaceId> = seeds
            .iter()
            .map(|&s| SigningKey::from_seed(&[s; 32]).did().digest())
            .collect();
        let names: Vec<String> = ids.iter().map(crate::auth::did).collect();
        let geneses: Vec<commonfabric_core_abi::space::Genesis> = seeds
            .iter()
            .map(|&s| {
                let key = SigningKey::from_seed(&[s; 32]);
                let id = key.did().digest();
                let mut g = commonfabric_core_abi::space::Genesis {
                    space_id: id,
                    first_owner: peer.session.principal.0,
                    root: None,
                    created_at_ms: 0,
                    signature: vec![],
                    space_key: vec![],
                };
                g.sign(&key).unwrap();
                g
            })
            .collect();

        let (source, c1, c2, c3) = (ids[0], ids[1], ids[2], ids[3]);
        let c1_name = &names[1];
        let writer = RuleWriter::new(peer.session.principal, None);

        let mut rng = SplitMix64(0x5EED_CAFE_1234_5678);

        for trial in 0..24usize {
            let scenario = trial % 4;
            let dir = tempfile::tempdir()?;
            let c1_root = tempfile::tempdir()?;
            let gate = Arc::new(InstrumentedGate::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(8),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;

            // Scenario 3 mounts c1 on its own space root to cover
            // seal -> evict -> unmount -> remount -> reopen.
            if scenario == 3 {
                shared.mount(c1, c1_root.path()).await?;
            }
            for name in &names {
                gate.table.open(name, 1);
            }
            for genesis in &geneses {
                assert!(matches!(
                    directory.create(peer.session.principal, genesis)?,
                    CreateResult::Created { .. }
                ));
            }

            // Seal c1 (rank 1) while c2 (rank 2) and c3 (rank 3) remain open.
            gate.table.seal(c1_name);
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[c1].into())?;
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[c2].into())?;
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[c3].into())?;
            gate.reset_counts();

            let cut1 = RuleCut {
                source,
                generation: 0,
                position: 1,
            };
            shared.resume_cut(cut1, None)?;
            let ctx = format!("trial {trial} (scenario {scenario})");
            gate.wait_admit_at_least(c1_name, 2, &ctx).await;
            for consumer in [c1, c2, c3] {
                shared.rules_rest(consumer).await;
            }
            spin_probe_zero_admits(&gate, c1_name, &ctx).await;

            // Perform 6 deterministic non-resolving randomized transitions
            // synchronized via admit_local watch counts (no wall-clock sleeps).
            let mut forgotten = false;
            let mut marked_while_sealed = false;
            for step in 0..6usize {
                let before = gate.admit_count(c1_name);
                match rng.gen_range(6) {
                    0 => {
                        gate.table.seal(c1_name);
                    }
                    1 => {
                        // Bare forget without unmount (allowed unless already
                        // marked while sealed, which would resolve on forget).
                        if !marked_while_sealed && scenario != 2 && scenario != 3 {
                            gate.table.forget(c1_name);
                            forgotten = true;
                        } else {
                            gate.set_location(c1_name, SpaceLocation::Parked);
                        }
                    }
                    2 => {
                        gate.set_location(c1_name, SpaceLocation::Parked);
                    }
                    3 => {
                        gate.set_location(c1_name, SpaceLocation::Here);
                    }
                    4 => {
                        if !forgotten {
                            // `Elsewhere` while still sealed must NOT depart.
                            gate.set_location(c1_name, SpaceLocation::Elsewhere);
                        } else {
                            gate.set_location(c1_name, SpaceLocation::Unknown);
                        }
                    }
                    _ => {
                        if !forgotten {
                            shared.mark_departed(c1);
                            marked_while_sealed = true;
                        } else {
                            gate.set_location(c1_name, SpaceLocation::Unknown);
                        }
                    }
                }
                let step_ctx = format!("{ctx} step {step}");
                let after = gate
                    .wait_admit_at_least(c1_name, before + 2, &step_ctx)
                    .await;
                shared.rules_rest(c1).await;
                spin_probe_zero_admits(&gate, c1_name, &step_ctx).await;
                let final_count = gate.admit_count(c1_name);
                assert!(
                    final_count - before <= 6,
                    "{step_ctx}: excessive admit_local calls ({} -> {} -> {})",
                    before,
                    after,
                    final_count
                );
                assert_eq!(
                    shared.catalog.pending_rules(Some(cut1))?.len(),
                    1,
                    "{step_ctx}: queued rule dropped while c1 was still refused"
                );
                assert_eq!(
                    shared.completed_rule_count(cut1, c1),
                    0,
                    "{step_ctx}: refused c1 should not have completed cut1"
                );
            }

            // Terminal resolution per scenario family.
            match scenario {
                0 => {
                    // Transient move/park: c1 reopens locally -> all 3 ranks run.
                    gate.table.open(c1_name, 2);
                    wait_tasks_idle(shared, &ctx).await;
                    assert!(
                        shared.catalog.pending_rules(None)?.is_empty(),
                        "{ctx}: pending rules did not settle after reopen"
                    );
                    assert_eq!(
                        (
                            shared.completed_rule_count(cut1, c1),
                            shared.completed_rule_count(cut1, c2),
                            shared.completed_rule_count(cut1, c3),
                        ),
                        (1, 1, 1),
                        "{ctx}: all 3 surviving ranks must complete cut1 after reopen",
                    );
                }
                1 => {
                    // Bare forget + SpaceLocation::Elsewhere -> c1 departs, c2 & c3 run.
                    gate.table.forget(c1_name);
                    gate.set_location(c1_name, SpaceLocation::Elsewhere);
                    wait_tasks_idle(shared, &ctx).await;
                    assert!(shared.catalog.pending_rules(None)?.is_empty());
                    assert_eq!(shared.completed_rule_count(cut1, c1), 0);
                    assert_eq!(shared.completed_rule_count(cut1, c2), 1);
                    assert_eq!(shared.completed_rule_count(cut1, c3), 1);

                    // Post-departure cuts must settle immediately with 0 accumulated tasks.
                    for pos in 2..=3u64 {
                        gate.reset_counts();
                        let cut = RuleCut {
                            source,
                            generation: 0,
                            position: pos,
                        };
                        shared
                            .catalog
                            .queue_rules(source, (0, pos), &writer, &[c1].into())?;
                        shared
                            .catalog
                            .queue_rules(source, (0, pos), &writer, &[c2].into())?;
                        shared
                            .catalog
                            .queue_rules(source, (0, pos), &writer, &[c3].into())?;
                        shared.resume_cut(cut, None)?;
                        wait_tasks_idle(shared, &format!("{ctx} post-depart cut {pos}")).await;
                        assert!(shared.catalog.pending_rules(None)?.is_empty());
                        assert_eq!(shared.completed_rule_count(cut, c1), 0);
                        assert_eq!(shared.completed_rule_count(cut, c2), 1);
                        assert_eq!(shared.completed_rule_count(cut, c3), 1);
                    }
                }
                2 => {
                    // Marked while sealed, then forgotten -> c1 departs, c2 & c3 run.
                    if !marked_while_sealed {
                        shared.mark_departed(c1);
                    }
                    gate.table.forget(c1_name);
                    wait_tasks_idle(shared, &ctx).await;
                    assert!(shared.catalog.pending_rules(None)?.is_empty());
                    assert_eq!(shared.completed_rule_count(cut1, c1), 0);
                    assert_eq!(shared.completed_rule_count(cut1, c2), 1);
                    assert_eq!(shared.completed_rule_count(cut1, c3), 1);

                    // Additional cut after departure must not accumulate stale runs.
                    gate.reset_counts();
                    let cut2 = RuleCut {
                        source,
                        generation: 0,
                        position: 2,
                    };
                    shared
                        .catalog
                        .queue_rules(source, (0, 2), &writer, &[c1].into())?;
                    shared
                        .catalog
                        .queue_rules(source, (0, 2), &writer, &[c2].into())?;
                    shared.resume_cut(cut2, None)?;
                    wait_tasks_idle(shared, &format!("{ctx} post-mark-forget cut 2")).await;
                    assert!(shared.catalog.pending_rules(None)?.is_empty());
                    assert_eq!(shared.completed_rule_count(cut2, c1), 0);
                    assert_eq!(shared.completed_rule_count(cut2, c2), 1);
                }
                _ => {
                    // Mounted seal -> evict -> unmount resumes later ranks, then
                    // remount clears stale departure markers and subsequent runs run.
                    shared.evict(c1).await?;
                    shared.unmount(c1).await?;
                    wait_tasks_idle(shared, &format!("{ctx} after unmount")).await;
                    assert!(shared.catalog.pending_rules(None)?.is_empty());
                    assert_eq!(shared.completed_rule_count(cut1, c1), 0);
                    assert_eq!(shared.completed_rule_count(cut1, c2), 1);
                    assert_eq!(shared.completed_rule_count(cut1, c3), 1);

                    // Forget c1 and verify post-unmount cut settles immediately.
                    gate.table.forget(c1_name);
                    gate.reset_counts();
                    let cut2 = RuleCut {
                        source,
                        generation: 0,
                        position: 2,
                    };
                    shared
                        .catalog
                        .queue_rules(source, (0, 2), &writer, &[c1].into())?;
                    shared
                        .catalog
                        .queue_rules(source, (0, 2), &writer, &[c2].into())?;
                    shared.resume_cut(cut2, None)?;
                    wait_tasks_idle(shared, &format!("{ctx} post-unmount cut 2")).await;
                    assert!(shared.catalog.pending_rules(None)?.is_empty());
                    assert_eq!(shared.completed_rule_count(cut2, c1), 0);
                    assert_eq!(shared.completed_rule_count(cut2, c2), 1);

                    // Re-mount c1: stale `departed_consumers` must clear so a
                    // run emitted while c1 is not yet opened WAITS (does not
                    // drop c1's rule), then executes all 3 ranks once opened.
                    shared.mount(c1, c1_root.path()).await?;
                    assert!(
                        !shared.is_marked_departed(c1),
                        "{ctx}: mount must clear stale departed mark"
                    );
                    gate.set_location(c1_name, SpaceLocation::Here);
                    gate.reset_counts();
                    let cut3 = RuleCut {
                        source,
                        generation: 0,
                        position: 3,
                    };
                    shared
                        .catalog
                        .queue_rules(source, (0, 3), &writer, &[c1].into())?;
                    shared
                        .catalog
                        .queue_rules(source, (0, 3), &writer, &[c2].into())?;
                    shared
                        .catalog
                        .queue_rules(source, (0, 3), &writer, &[c3].into())?;
                    shared.resume_cut(cut3, None)?;
                    gate.wait_admit_at_least(c1_name, 2, &format!("{ctx} remount wait"))
                        .await;
                    for consumer in [c1, c2, c3] {
                        shared.rules_rest(consumer).await;
                    }
                    spin_probe_zero_admits(&gate, c1_name, &format!("{ctx} remount spin")).await;
                    assert_eq!(
                        shared.catalog.pending_rules(Some(cut3))?.len(),
                        1,
                        "{ctx}: remounted consumer rule was dropped by stale departure state"
                    );
                    assert_eq!(shared.completed_rule_count(cut3, c1), 0);

                    gate.table.open(c1_name, 2);
                    wait_tasks_idle(shared, &format!("{ctx} remount reopen")).await;
                    assert!(shared.catalog.pending_rules(None)?.is_empty());
                    assert_eq!(
                        (
                            shared.completed_rule_count(cut3, c1),
                            shared.completed_rule_count(cut3, c2),
                            shared.completed_rule_count(cut3, c3),
                        ),
                        (1, 1, 1),
                        "{ctx}: remounted c1 and later ranks must all complete cut3 after reopen"
                    );
                }
            }
            directory.shutdown().await;
        }
        Ok(())
    }

    /// Regression test for Round 6 finding 2-1 and Round 7 P2 hook placement:
    /// exercises the exact race window between the `departed_now` pre-check and
    /// `tokio::select!` across:
    /// 1. Forgotten consumer with `clear_departed_consumer` + `mark_departed`,
    /// 2. Forgotten consumer with `mark_departed` alone (`Refreshed::Departed`),
    /// 3. Forgotten `Parked` consumer flipped to `SpaceLocation::Elsewhere`,
    /// 4. Forgotten source marked departed in the pre-select window,
    /// 5. Sealed consumer marked departed in the pre-select window (no spin).
    #[tokio::test]
    async fn departure_between_precheck_and_select_wakes_refused_wave_for_later_ranks()
    -> HostResult<()> {
        use crate::interconnect::SpaceLocation;
        use std::sync::atomic::{AtomicBool, Ordering};

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let name = |n: u8| crate::auth::did(&SigningKey::from_seed(&[n; 32]).did().digest());
        let writer = RuleWriter::new(peer.session.principal, None);

        // Cases 1 & 2: forgotten consumer marked departed between pre-check and
        // `tokio::select!`, both with and without `clear_departed_consumer`.
        for clear_catalog in [true, false] {
            let dir = tempfile::tempdir()?;
            let gate = Arc::new(InstrumentedGate::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            gate.table.open(&name(3), 1);
            gate.table.open(&name(5), 1);
            gate.table.open(&name(7), 1);
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (consumer, _) = create_seeded(&directory, &peer, 5)?;
            let (live, _) = create_seeded(&directory, &peer, 7)?;

            // Forget the consumer before the run starts so `admit_local` returns
            // `GateClosed { current: None }`, while `has_departed` is still false
            // when the pre-check runs.
            gate.table.forget(&name(5));
            gate.reset_counts();

            let hook_ran = Arc::new(AtomicBool::new(false));
            let hook_ran_clone = hook_ran.clone();
            let _guard = install_pre_select_refused_hook(
                shared,
                consumer,
                Box::new(move |dir, space| {
                    hook_ran_clone.store(true, Ordering::SeqCst);
                    if clear_catalog {
                        let _ = dir.catalog.clear_departed_consumer(space);
                    }
                    dir.mark_departed(space);
                }),
            );

            let cut = RuleCut {
                source,
                generation: 0,
                position: 1,
            };
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[consumer].into())?;
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[live].into())?;
            shared.resume_cut(cut, None)?;
            wait_tasks_idle(shared, &format!("clear_catalog={clear_catalog}")).await;
            assert!(
                hook_ran.load(Ordering::SeqCst),
                "clear_catalog={clear_catalog}: test hook must execute between pre-check and select"
            );
            assert!(
                shared.catalog.pending_rules(None)?.is_empty(),
                "clear_catalog={clear_catalog}: later-rank consumer rule must settle after mid-window departure"
            );
            assert_eq!(shared.completed_rule_count(cut, consumer), 0);
            assert_eq!(
                shared.completed_rule_count(cut, live),
                1,
                "clear_catalog={clear_catalog}: later-rank live consumer must complete its rule"
            );
        }

        // Case 3: forgotten Parked consumer flips to `SpaceLocation::Elsewhere`
        // in the pre-check-to-select window -> `changed` wakes and settles later rank.
        {
            let dir = tempfile::tempdir()?;
            let gate = Arc::new(InstrumentedGate::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            gate.table.open(&name(3), 1);
            gate.table.open(&name(5), 1);
            gate.table.open(&name(7), 1);
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (consumer, _) = create_seeded(&directory, &peer, 5)?;
            let (live, _) = create_seeded(&directory, &peer, 7)?;

            gate.table.forget(&name(5));
            gate.set_location(&name(5), SpaceLocation::Parked);
            gate.reset_counts();

            let hook_ran = Arc::new(AtomicBool::new(false));
            let hook_ran_clone = hook_ran.clone();
            let gate_for_hook = gate.clone();
            let consumer_name = name(5);
            let _guard = install_pre_select_refused_hook(
                shared,
                consumer,
                Box::new(move |_dir, _space| {
                    hook_ran_clone.store(true, Ordering::SeqCst);
                    gate_for_hook.set_location(&consumer_name, SpaceLocation::Elsewhere);
                }),
            );

            let cut = RuleCut {
                source,
                generation: 0,
                position: 1,
            };
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[consumer].into())?;
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[live].into())?;
            shared.resume_cut(cut, None)?;
            wait_tasks_idle(shared, "case 3 elsewhere mid-window").await;
            assert!(hook_ran.load(Ordering::SeqCst));
            assert!(shared.catalog.pending_rules(None)?.is_empty());
            assert_eq!(shared.completed_rule_count(cut, consumer), 0);
            assert_eq!(shared.completed_rule_count(cut, live), 1);
        }

        // Case 4: forgotten source marked departed in the pre-check-to-select
        // window -> `source_departed` wakes and exits cleanly without hanging.
        {
            let dir = tempfile::tempdir()?;
            let gate = Arc::new(InstrumentedGate::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            gate.table.open(&name(3), 1);
            gate.table.open(&name(5), 1);
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (consumer, _) = create_seeded(&directory, &peer, 5)?;

            gate.table.forget(&name(3));
            let hook_ran = Arc::new(AtomicBool::new(false));
            let hook_ran_clone = hook_ran.clone();
            let _guard = install_pre_select_refused_hook(
                shared,
                source,
                Box::new(move |dir, space| {
                    hook_ran_clone.store(true, Ordering::SeqCst);
                    dir.mark_departed(space);
                }),
            );

            let cut = RuleCut {
                source,
                generation: 0,
                position: 1,
            };
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[consumer].into())?;
            shared.resume_cut(cut, None)?;
            wait_tasks_idle(shared, "case 4 source mid-window departure").await;
            assert!(hook_ran.load(Ordering::SeqCst));
            assert_eq!(shared.completed_rule_count(cut, consumer), 0);
        }

        // Case 5: sealed consumer (`current: Some(_)`) marked departed in the
        // pre-check-to-select window -> wakes once, re-parks on a fresh
        // uncancelled token with zero spin, then settles once forgotten.
        {
            let dir = tempfile::tempdir()?;
            let gate = Arc::new(InstrumentedGate::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(4),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;
            gate.table.open(&name(3), 1);
            gate.table.open(&name(5), 1);
            gate.table.open(&name(7), 1);
            let (source, _) = create_seeded(&directory, &peer, 3)?;
            let (consumer, _) = create_seeded(&directory, &peer, 5)?;
            let (live, _) = create_seeded(&directory, &peer, 7)?;

            gate.table.seal(&name(5));
            gate.reset_counts();

            let hook_ran = Arc::new(AtomicBool::new(false));
            let hook_ran_clone = hook_ran.clone();
            let _guard = install_pre_select_refused_hook(
                shared,
                consumer,
                Box::new(move |dir, space| {
                    hook_ran_clone.store(true, Ordering::SeqCst);
                    dir.mark_departed(space);
                }),
            );

            let cut = RuleCut {
                source,
                generation: 0,
                position: 1,
            };
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[consumer].into())?;
            shared
                .catalog
                .queue_rules(source, (0, 1), &writer, &[live].into())?;
            shared.resume_cut(cut, None)?;
            // Attempt 1 (2 calls) + hook cancels token -> Attempt 2 (2 calls) -> parks!
            gate.wait_admit_at_least(&name(5), 4, "case 5 sealed mid-window mark")
                .await;
            shared.rules_rest(consumer).await;
            spin_probe_zero_admits(&gate, &name(5), "case 5 sealed mid-window mark").await;
            assert!(hook_ran.load(Ordering::SeqCst));
            assert_eq!(shared.catalog.pending_rules(None)?.len(), 2);
            assert_eq!(shared.completed_rule_count(cut, consumer), 0);
            assert_eq!(shared.completed_rule_count(cut, live), 0);

            gate.table.forget(&name(5));
            wait_tasks_idle(shared, "case 5 settle after forget").await;
            assert!(shared.catalog.pending_rules(None)?.is_empty());
            assert_eq!(shared.completed_rule_count(cut, consumer), 0);
            assert_eq!(shared.completed_rule_count(cut, live), 1);
        }

        Ok(())
    }

    /// Multi-rank stateful property / state-machine test across 64 deterministic
    /// seeds exercising arbitrary orderings of `seal`, bare `forget`, `open`,
    /// `evict`, `unmount`, `remount`, `SpaceLocation::{Here, Parked, Elsewhere,
    /// Unknown}`, and `mark_departed` (before run start, between pre-check and
    /// `select!`, mid-wait, and cleared after re-mount) over 3-rank rule chains
    /// (`source -> c1 -> c2 -> c3`), verifying after every operation sequence:
    /// 1. Zero busy-spin (bounded per-step admit delta + zero spin-probe calls),
    /// 2. Zero dropped rules for surviving `Here` consumers,
    /// 3. Zero hung runs when any consumer departs or moves `Elsewhere`,
    /// 4. Zero accumulated stale runs after departure & clean post-remount
    ///    rule execution.
    #[tokio::test]
    async fn stateful_multirank_gate_location_and_departure_invariants() -> HostResult<()> {
        use super::super::catalog::EdgeKind;
        use crate::interconnect::SpaceLocation;
        use std::sync::atomic::{AtomicBool, Ordering};

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum GateMode {
            Open,
            Sealed,
            Forgotten,
        }

        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        struct SpaceModel {
            gate: GateMode,
            epoch: u64,
            location: SpaceLocation,
            mounted: bool,
            has_mount_root: bool,
            evicted: bool,
            marked_departed: bool,
            cleared_from_queue: bool,
        }

        impl SpaceModel {
            fn is_departed(&self) -> bool {
                self.gate == GateMode::Forgotten
                    && (self.location == SpaceLocation::Elsewhere || self.marked_departed)
            }

            fn is_refused_waiting(&self) -> bool {
                self.gate != GateMode::Open && !self.is_departed()
            }
        }

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        // A wave handles the spaces of one rank in the order of their identifiers.
        let mut seeds: [u8; 4] = [11, 13, 17, 19];
        seeds[1..].sort_by_key(|&s| SigningKey::from_seed(&[s; 32]).did().digest());
        let ids: Vec<SpaceId> = seeds
            .iter()
            .map(|&s| SigningKey::from_seed(&[s; 32]).did().digest())
            .collect();
        let names: Vec<String> = ids.iter().map(crate::auth::did).collect();
        let geneses: Vec<commonfabric_core_abi::space::Genesis> = seeds
            .iter()
            .map(|&s| {
                let key = SigningKey::from_seed(&[s; 32]);
                let id = key.did().digest();
                let mut g = commonfabric_core_abi::space::Genesis {
                    space_id: id,
                    first_owner: peer.session.principal.0,
                    root: None,
                    created_at_ms: 0,
                    signature: vec![],
                    space_key: vec![],
                };
                g.sign(&key).unwrap();
                g
            })
            .collect();
        let writer = RuleWriter::new(peer.session.principal, None);
        let locations = [
            SpaceLocation::Here,
            SpaceLocation::Parked,
            SpaceLocation::Elsewhere,
            SpaceLocation::Unknown,
        ];

        for seed_idx in 0..64u64 {
            let mut rng = SplitMix64(
                0xD1B5_4A32_D192_ED03u64.wrapping_add(seed_idx.wrapping_mul(0x9E37_79B9_7F4A_7C15)),
            );
            let mut trace: Vec<String> = Vec::new();
            let dir = tempfile::tempdir()?;
            let mount_roots = [
                tempfile::tempdir()?,
                tempfile::tempdir()?,
                tempfile::tempdir()?,
                tempfile::tempdir()?,
            ];
            let gate = Arc::new(InstrumentedGate::default());
            let directory = super::super::Directory::gated(
                dir.path(),
                super::super::CreationPolicy {
                    default: Some(8),
                    ..Default::default()
                },
                Some(gate.clone()),
            )?;
            let shared = &directory.shared;

            let mut model = [SpaceModel {
                gate: GateMode::Open,
                epoch: 1,
                location: SpaceLocation::Unknown,
                mounted: false,
                has_mount_root: false,
                evicted: false,
                marked_departed: false,
                cleared_from_queue: false,
            }; 4];

            // Mount a subset of consumers so unmount/remount paths are heavily
            // interleaved with unmounted evict/bare-forget paths.
            for idx in 1..4 {
                if rng.gen_range(2) == 0 || (idx == 1 && seed_idx % 3 == 0) {
                    shared.mount(ids[idx], mount_roots[idx].path()).await?;
                    model[idx].mounted = true;
                    model[idx].has_mount_root = true;
                    trace.push(format!("mount(c{idx})"));
                }
            }
            for idx in 0..4 {
                gate.table.open(&names[idx], 1);
                assert!(matches!(
                    directory.create(peer.session.principal, &geneses[idx])?,
                    CreateResult::Created { .. }
                ));
            }

            // Initial randomized pre-wave setup on consumers (and occasionally
            // sealing source on every 8th seed to cover source-refused waits).
            if seed_idx % 8 == 7 {
                gate.table.seal(&names[0]);
                model[0].gate = GateMode::Sealed;
                trace.push("init: seal(source)".into());
            }
            for idx in 1..4 {
                let loc = locations[rng.gen_range(4)];
                gate.set_location(&names[idx], loc);
                model[idx].location = loc;
                match rng.gen_range(5) {
                    0 => {
                        gate.table.seal(&names[idx]);
                        model[idx].gate = GateMode::Sealed;
                        trace.push(format!("init: seal(c{idx}), loc={loc:?}"));
                    }
                    1 => {
                        gate.table.forget(&names[idx]);
                        model[idx].gate = GateMode::Forgotten;
                        trace.push(format!("init: bare_forget(c{idx}), loc={loc:?}"));
                    }
                    2 => {
                        // Mark departed BEFORE wave start while sealed!
                        gate.table.seal(&names[idx]);
                        shared.mark_departed(ids[idx]);
                        model[idx].gate = GateMode::Sealed;
                        model[idx].marked_departed = true;
                        trace.push(format!("init: seal+mark_departed(c{idx}), loc={loc:?}"));
                    }
                    3 => {
                        // Depart before wave start (forgotten + marked_departed).
                        gate.table.forget(&names[idx]);
                        shared.mark_departed(ids[idx]);
                        model[idx].gate = GateMode::Forgotten;
                        model[idx].marked_departed = true;
                        trace.push(format!("init: forget+mark_departed(c{idx}), loc={loc:?}"));
                    }
                    _ => {
                        trace.push(format!("init: open(c{idx}), loc={loc:?}"));
                    }
                }
            }
            // Ensure at least rank 1 or 2 starts refused-waiting on most seeds
            // so the wave exercises multi-step waiting, and keep rank 3 open
            // as a surviving later-rank witness.
            model[3].gate = GateMode::Open;
            model[3].marked_departed = false;
            gate.table.open(&names[3], 2);
            model[3].epoch = 2;
            if !model[0].is_refused_waiting()
                && !model[1].is_refused_waiting()
                && !model[2].is_refused_waiting()
            {
                model[1].epoch += 1;
                gate.table.open(&names[1], model[1].epoch);
                gate.table.seal(&names[1]);
                model[1].gate = GateMode::Sealed;
                trace.push(format!("init: force open+seal(c1, ep={})", model[1].epoch));
            }

            // Compute first blocking space in rank order [source, c1, c2, c3].
            let active_blocker = |m: &[SpaceModel; 4]| -> Option<usize> {
                if m[0].is_refused_waiting() {
                    return Some(0);
                }
                if m[0].is_departed() {
                    return None;
                }
                (1..4).find(|&i| !m[i].cleared_from_queue && m[i].is_refused_waiting())
            };

            // On 1/3 of seeds, inject a pre-check-to-select hook on the initial
            // consumer blocker to cover mid-window departure / location flips.
            let hook_ran = Arc::new(AtomicBool::new(false));
            let mut hook_guard = None;
            let mut hook_effect: Option<(usize, u8)> = None;
            if let Some(b) = active_blocker(&model)
                && b >= 1
                && seed_idx % 3 == 1
            {
                let mode = (seed_idx / 3) % 2;
                let hook_flag = hook_ran.clone();
                if mode == 0 {
                    // Mid-window mark_departed right between pre-check and select!
                    hook_guard = Some(install_pre_select_refused_hook(
                        shared,
                        ids[b],
                        Box::new(move |dir, space| {
                            hook_flag.store(true, Ordering::SeqCst);
                            dir.mark_departed(space);
                        }),
                    ));
                    hook_effect = Some((b, 0));
                    trace.push(format!("hook: pre_select mark_departed(c{b})"));
                } else if model[b].gate == GateMode::Forgotten {
                    // Mid-window SpaceLocation::Elsewhere between pre-check and select!
                    let g = gate.clone();
                    let target_name = names[b].clone();
                    hook_guard = Some(install_pre_select_refused_hook(
                        shared,
                        ids[b],
                        Box::new(move |_dir, _space| {
                            hook_flag.store(true, Ordering::SeqCst);
                            g.set_location(&target_name, SpaceLocation::Elsewhere);
                        }),
                    ));
                    hook_effect = Some((b, 1));
                    trace.push(format!("hook: pre_select set_location(c{b}, Elsewhere)"));
                }
            }

            // One wave serves the spaces that have a mounted copy.
            let mounted = |spaces: &[SpaceId]| -> HostResult<()> {
                let edge = [(ids[0], EdgeKind::RuleTrigger)];
                for id in &ids[1..] {
                    let edges = if spaces.contains(id) { &edge[..] } else { &[] };
                    shared.catalog.replace_edges(*id, edges)?;
                }
                Ok(())
            };
            mounted(&ids[1..])?;

            // Queue 3-rank cut 1: c1 (rank 1), c2 (rank 2), c3 (rank 3).
            let cut1 = RuleCut {
                source: ids[0],
                generation: 0,
                position: 1,
            };
            for idx in 1..4 {
                shared
                    .catalog
                    .queue_rules(ids[0], (0, 1), &writer, &[ids[idx]].into())?;
            }
            gate.reset_counts();
            shared.resume_cut(cut1, None)?;

            // Apply the hook's model effect if we installed one on the blocker.
            if let Some((b, mode)) = hook_effect {
                if mode == 0 {
                    model[b].marked_departed = true;
                } else {
                    model[b].location = SpaceLocation::Elsewhere;
                }
            }

            let mut watched = active_blocker(&model);
            if let Some(w) = watched {
                // If a hook fired on a sealed blocker, Wave 1 + Wave 2 together
                // perform 4 admit_local calls before parking cleanly.
                let min_calls = if hook_effect.is_some_and(|(b, m)| b == w && m == 0) {
                    4
                } else {
                    2
                };
                gate.wait_admit_at_least(
                    &names[w],
                    min_calls,
                    &format!("seed {seed_idx} initial park trace={trace:?}"),
                )
                .await;
                reservation_ends(shared, ids[w]).await;
                spin_probe_zero_admits(
                    &gate,
                    &names[w],
                    &format!("seed {seed_idx} initial spin trace={trace:?}"),
                )
                .await;
            } else {
                wait_tasks_idle(
                    shared,
                    &format!("seed {seed_idx} immediate settle trace={trace:?}"),
                )
                .await;
            }
            if hook_effect.is_some() {
                assert!(
                    hook_ran.load(Ordering::SeqCst),
                    "seed {seed_idx}: pre-select hook did not run trace={trace:?}"
                );
            }
            drop(hook_guard);

            // Run up to 8 randomized state transitions while wave 1 is active.
            for step in 0..8usize {
                let Some(w) = watched else {
                    break;
                };
                // Bias half the steps toward mutating the active blocker `w`
                // and half toward mutating another consumer rank.
                let target = if rng.gen_range(2) == 0 {
                    w
                } else {
                    1 + rng.gen_range(3)
                };
                let mut before_all = [
                    gate.admit_count(&names[0]),
                    gate.admit_count(&names[1]),
                    gate.admit_count(&names[2]),
                    gate.admit_count(&names[3]),
                ];
                let action = rng.gen_range(8);
                let mut wakes_watched = false;
                let mut expected_delta = 0usize;
                // How often a change of the gate makes the rules check the space
                // that they wait for: once in the evaluation, and once before
                // they wait again. For the source, they check it before that too.
                let changed = if target == 0 { 3 } else { 2 };
                let mut source_abandoned = false;

                match action {
                    0 => {
                        // `GateTable::seal` only closes an already-known view;
                        // on a forgotten space `view` stays `None` while still
                        // signaling `changed`.
                        gate.table.seal(&names[target]);
                        if model[target].gate == GateMode::Open {
                            model[target].gate = GateMode::Sealed;
                        }
                        trace.push(format!("step {step}: seal({target})"));
                        if target == w {
                            wakes_watched = true;
                            expected_delta = changed;
                        }
                    }
                    1 => {
                        // Bare forget target (without unmount).
                        let was_known = model[target].gate != GateMode::Forgotten;
                        gate.table.forget(&names[target]);
                        model[target].gate = GateMode::Forgotten;
                        trace.push(format!("step {step}: bare_forget({target})"));
                        if target == w {
                            wakes_watched = true;
                            expected_delta = changed;
                            if target == 0 && (was_known || model[0].is_departed()) {
                                source_abandoned = true;
                            }
                        }
                    }
                    2 => {
                        // Open target at next monotonic epoch. Note that
                        // `departed_consumers` is cleared once `admit_local`
                        // actually admits `target`, not on `gate.open` alone
                        // if another rank is still blocking the wave.
                        model[target].epoch += 1;
                        let ep = model[target].epoch;
                        gate.table.open(&names[target], ep);
                        model[target].gate = GateMode::Open;
                        model[target].evicted = false;
                        if target == w {
                            model[target].marked_departed = false;
                            wakes_watched = true;
                            expected_delta = 2;
                        }
                        trace.push(format!("step {step}: open({target}, ep={ep})"));
                    }
                    3..=4 => {
                        // Flip SpaceLocation across all 4 variants.
                        let loc = locations[rng.gen_range(4)];
                        gate.set_location(&names[target], loc);
                        model[target].location = loc;
                        trace.push(format!("step {step}: set_location({target}, {loc:?})"));
                        if target == w {
                            wakes_watched = true;
                            expected_delta = changed;
                        }
                    }
                    5 => {
                        // mark_departed mid-wait (works while sealed or forgotten).
                        shared.mark_departed(ids[target]);
                        model[target].marked_departed = true;
                        trace.push(format!("step {step}: mark_departed({target})"));
                        if target == w {
                            wakes_watched = true;
                            expected_delta = 2;
                            if target == 0 {
                                source_abandoned = true;
                            }
                        } else if target == 0 {
                            wakes_watched = true;
                            source_abandoned = true;
                        }
                    }
                    6 => {
                        // Evict if currently refused (and if unmounted + forgotten,
                        // `close()` clears queue & marks departed!).
                        if model[target].gate != GateMode::Open && target >= 1 {
                            shared.evict(ids[target]).await?;
                            model[target].evicted = true;
                            if model[target].gate == GateMode::Forgotten && !model[target].mounted {
                                model[target].cleared_from_queue = true;
                                model[target].marked_departed = true;
                                if target == w {
                                    wakes_watched = true;
                                }
                            } else if target == w {
                                // `evict` itself calls `admit_local(w)` to verify refusal;
                                // snapshot post-evict count so the spin probe checks only
                                // wave activity.
                                before_all[w] = gate.admit_count(&names[w]);
                            }
                            trace.push(format!("step {step}: evict({target})"));
                        } else {
                            let loc = locations[rng.gen_range(4)];
                            gate.set_location(&names[target], loc);
                            model[target].location = loc;
                            trace.push(format!("step {step}: set_location({target}, {loc:?})"));
                            if target == w {
                                wakes_watched = true;
                                expected_delta = changed;
                            }
                        }
                    }
                    _ => {
                        // Unmount if mounted + refused (evicting first if needed).
                        if target >= 1
                            && model[target].mounted
                            && model[target].gate != GateMode::Open
                        {
                            if !model[target].evicted {
                                shared.evict(ids[target]).await?;
                                model[target].evicted = true;
                            }
                            shared.unmount(ids[target]).await?;
                            model[target].mounted = false;
                            model[target].cleared_from_queue = true;
                            model[target].marked_departed = true;
                            trace.push(format!("step {step}: unmount({target})"));
                            if target == w {
                                wakes_watched = true;
                            }
                        } else {
                            let loc = locations[rng.gen_range(4)];
                            gate.set_location(&names[target], loc);
                            model[target].location = loc;
                            trace.push(format!("step {step}: set_location({target}, {loc:?})"));
                            if target == w {
                                wakes_watched = true;
                                expected_delta = changed;
                            }
                        }
                    }
                }

                let step_ctx = format!("seed {seed_idx} step {step} trace={trace:?}");
                if source_abandoned {
                    // Source departed or was forgotten after seal -> wave must exit cleanly.
                    wait_tasks_idle(shared, &step_ctx).await;
                    watched = None;
                    // Reopen source and resume cut 1 so we still verify later-rank settlement.
                    model[0].epoch += 1;
                    let ep = model[0].epoch;
                    gate.table.open(&names[0], ep);
                    model[0].gate = GateMode::Open;
                    model[0].marked_departed = false;
                    trace.push(format!("step {step}: reopen_source(ep={ep}) & resume_cut"));
                    if !shared.catalog.pending_rules(Some(cut1))?.is_empty() {
                        shared.resume_cut(cut1, None)?;
                        watched = active_blocker(&model);
                        if let Some(nw) = watched {
                            let base = gate.admit_count(&names[nw]);
                            gate.wait_admit_at_least(&names[nw], base + 2, &step_ctx)
                                .await;
                            reservation_ends(shared, ids[nw]).await;
                            spin_probe_zero_admits(&gate, &names[nw], &step_ctx).await;
                        } else {
                            wait_tasks_idle(shared, &step_ctx).await;
                        }
                    }
                    continue;
                }

                if !wakes_watched {
                    // Mutating a non-blocking space must not wake or spin `w`.
                    spin_probe_zero_admits(&gate, &names[w], &step_ctx).await;
                    assert_eq!(
                        gate.admit_count(&names[w]),
                        before_all[w],
                        "{step_ctx}: mutating non-blocking space {target} should not wake {w}"
                    );
                } else {
                    let next_w = active_blocker(&model);
                    match next_w {
                        Some(nw) if nw == w => {
                            let after = gate
                                .wait_admit_at_least(
                                    &names[w],
                                    before_all[w] + expected_delta,
                                    &step_ctx,
                                )
                                .await;
                            reservation_ends(shared, ids[w]).await;
                            spin_probe_zero_admits(&gate, &names[w], &step_ctx).await;
                            let settled_count = gate.admit_count(&names[w]);
                            assert!(
                                settled_count - before_all[w] <= 8,
                                "{step_ctx}: spin on watched space {w} ({} -> {after} -> {settled_count})",
                                before_all[w]
                            );
                        }
                        Some(nw) => {
                            // Blocker advanced to a different rank `nw`.
                            gate.wait_admit_at_least(&names[nw], before_all[nw] + 2, &step_ctx)
                                .await;
                            reservation_ends(shared, ids[nw]).await;
                            spin_probe_zero_admits(&gate, &names[nw], &step_ctx).await;
                        }
                        None => {
                            // All blockers resolved -> wave must settle without hanging.
                            wait_tasks_idle(shared, &step_ctx).await;
                        }
                    }
                    watched = next_w;
                }

                // Invariant 2 (mid-flight): while a blocker remains, every
                // non-cleared consumer's rule must remain in `rule_queue`.
                if watched.is_some() {
                    let expected_pending: BTreeSet<SpaceId> = (1..4)
                        .filter(|&i| !model[i].cleared_from_queue)
                        .map(|i| ids[i])
                        .collect();
                    let actual_pending: BTreeSet<SpaceId> = shared
                        .catalog
                        .pending_rules(Some(cut1))?
                        .into_iter()
                        .map(|p| p.consumer)
                        .collect();
                    assert_eq!(
                        actual_pending, expected_pending,
                        "{step_ctx}: pending rules diverged while wave was blocked"
                    );
                }
            }

            // Force terminal resolution for any still-blocking spaces on cut 1:
            // alternate between reopening locally and departing cleanly.
            if watched.is_some() {
                if model[0].gate != GateMode::Open {
                    model[0].epoch += 1;
                    gate.table.open(&names[0], model[0].epoch);
                    model[0].gate = GateMode::Open;
                    model[0].marked_departed = false;
                    trace.push("resolve: open(source)".into());
                }
                for idx in 1..4 {
                    if !model[idx].cleared_from_queue && model[idx].is_refused_waiting() {
                        if (seed_idx + idx as u64).is_multiple_of(2) {
                            model[idx].epoch += 1;
                            let ep = model[idx].epoch;
                            gate.table.open(&names[idx], ep);
                            model[idx].gate = GateMode::Open;
                            model[idx].marked_departed = false;
                            model[idx].evicted = false;
                            trace.push(format!("resolve: open(c{idx}, ep={ep})"));
                        } else {
                            gate.table.forget(&names[idx]);
                            gate.set_location(&names[idx], SpaceLocation::Elsewhere);
                            model[idx].gate = GateMode::Forgotten;
                            model[idx].location = SpaceLocation::Elsewhere;
                            trace.push(format!("resolve: depart(c{idx})"));
                        }
                    }
                }
                wait_tasks_idle(
                    shared,
                    &format!("seed {seed_idx} terminal settle trace={trace:?}"),
                )
                .await;
            }

            // Verify Invariant 2 & 3 after cut 1 settles: 0 pending rules and
            // every surviving `Open` consumer completed cut 1 (while departed
            // or cleared consumers completed 0 times).
            assert!(
                shared.catalog.pending_rules(Some(cut1))?.is_empty(),
                "seed {seed_idx}: cut 1 rules did not settle trace={trace:?}"
            );
            for idx in 1..4 {
                let expected = usize::from(
                    !model[idx].cleared_from_queue && model[idx].gate == GateMode::Open,
                );
                assert_eq!(
                    shared.completed_rule_count(cut1, ids[idx]),
                    expected,
                    "seed {seed_idx}: unexpected cut 1 rule completion count for c{idx} trace={trace:?}"
                );
            }

            // Verify Invariant 4a: for any positively departed consumer, emitting
            // 2 follow-up cuts settles immediately with 0 stale wave accumulation
            // while surviving consumers complete every cut.
            let departed_idx = (1..4).find(|&i| model[i].is_departed());
            let open_idx = (1..4).find(|&i| model[i].gate == GateMode::Open);
            if let (Some(dep), Some(live_i)) = (departed_idx, open_idx) {
                mounted(&[ids[dep], ids[live_i]])?;
                for pos in 2..=3u64 {
                    gate.reset_counts();
                    let cut = RuleCut {
                        source: ids[0],
                        generation: 0,
                        position: pos,
                    };
                    shared
                        .catalog
                        .queue_rules(ids[0], (0, pos), &writer, &[ids[dep]].into())?;
                    shared
                        .catalog
                        .queue_rules(ids[0], (0, pos), &writer, &[ids[live_i]].into())?;
                    shared.resume_cut(cut, None)?;
                    wait_tasks_idle(
                        shared,
                        &format!("seed {seed_idx} post-depart cut {pos} trace={trace:?}"),
                    )
                    .await;
                    assert!(
                        shared.catalog.pending_rules(Some(cut))?.is_empty(),
                        "seed {seed_idx}: post-depart cut {pos} left pending rules trace={trace:?}"
                    );
                    assert_eq!(
                        shared.completed_rule_count(cut, ids[dep]),
                        0,
                        "seed {seed_idx}: departed c{dep} must not complete cut {pos}"
                    );
                    assert_eq!(
                        shared.completed_rule_count(cut, ids[live_i]),
                        1,
                        "seed {seed_idx}: surviving c{live_i} must complete cut {pos}"
                    );
                }
            }

            // Verify Invariant 4b: if any mounted consumer was unmounted during
            // the trial, re-mounting it clears stale departure state so a new
            // wave waits while closed and then executes upon reopen.
            if let Some(unmounted_i) =
                (1..4).find(|&i| model[i].has_mount_root && !model[i].mounted)
            {
                gate.table.forget(&names[unmounted_i]);
                shared
                    .mount(ids[unmounted_i], mount_roots[unmounted_i].path())
                    .await?;
                mounted(&[ids[unmounted_i]])?;
                assert!(
                    !shared.is_marked_departed(ids[unmounted_i]),
                    "seed {seed_idx}: remount must clear stale departed marker on c{unmounted_i}"
                );
                gate.set_location(&names[unmounted_i], SpaceLocation::Here);
                gate.reset_counts();
                let remount_cut = RuleCut {
                    source: ids[0],
                    generation: 0,
                    position: 4,
                };
                shared
                    .catalog
                    .queue_rules(ids[0], (0, 4), &writer, &[ids[unmounted_i]].into())?;
                shared.resume_cut(remount_cut, None)?;
                gate.wait_admit_at_least(
                    &names[unmounted_i],
                    2,
                    &format!("seed {seed_idx} remount c{unmounted_i} wait trace={trace:?}"),
                )
                .await;
                reservation_ends(shared, ids[unmounted_i]).await;
                spin_probe_zero_admits(
                    &gate,
                    &names[unmounted_i],
                    &format!("seed {seed_idx} remount c{unmounted_i} spin trace={trace:?}"),
                )
                .await;
                assert_eq!(
                    shared.catalog.pending_rules(Some(remount_cut))?.len(),
                    1,
                    "seed {seed_idx}: remounted c{unmounted_i} rule dropped due to stale departure state"
                );
                assert_eq!(
                    shared.completed_rule_count(remount_cut, ids[unmounted_i]),
                    0,
                    "seed {seed_idx}: remounted c{unmounted_i} must not complete while closed"
                );
                model[unmounted_i].epoch += 1;
                gate.table
                    .open(&names[unmounted_i], model[unmounted_i].epoch);
                wait_tasks_idle(
                    shared,
                    &format!("seed {seed_idx} remount c{unmounted_i} settle trace={trace:?}"),
                )
                .await;
                assert!(shared.catalog.pending_rules(Some(remount_cut))?.is_empty());
                assert_eq!(
                    shared.completed_rule_count(remount_cut, ids[unmounted_i]),
                    1,
                    "seed {seed_idx}: remounted c{unmounted_i} must complete once reopened"
                );
            }

            directory.shutdown().await;
        }
        Ok(())
    }

    /// Regression test for N1: `turn_once_admitted` waiting on a `Parked` space
    /// wakes immediately and returns `None` when `set_location(..., Elsewhere)`
    /// signals `changes`.
    #[tokio::test]
    async fn location_flip_to_elsewhere_wakes_turn_once_admitted() -> HostResult<()> {
        use crate::interconnect::SpaceLocation;
        use std::time::Duration;

        let dir = tempfile::tempdir()?;
        let gate = Arc::new(LocationGate::default());
        let space = SigningKey::from_seed(&[5; 32]).did().digest();
        let space_name = crate::auth::did(&space);
        gate.set_location(&space_name, SpaceLocation::Parked);
        let directory = super::super::Directory::gated(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(4),
                ..Default::default()
            },
            Some(gate.clone()),
        )?;
        let shared = directory.shared.clone();
        let wait_task = tokio::spawn(async move { shared.turn_once_admitted(space).await });

        // Wait briefly so `turn_once_admitted` parks on `select!`.
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            !wait_task.is_finished(),
            "turn_once_admitted must keep waiting while space is Parked"
        );

        // Placement flips to Elsewhere without any gate open/seal/forget.
        gate.set_location(&space_name, SpaceLocation::Elsewhere);
        let result = tokio::time::timeout(Duration::from_secs(5), wait_task)
            .await
            .expect("turn_once_admitted did not wake when location flipped to Elsewhere")?;
        assert!(
            result.is_none(),
            "turn_once_admitted must return None once space moved Elsewhere"
        );
        Ok(())
    }

    /// Regression test for A5 (kills `A5_NOENGINE_BEGIN`): `StageGuard::begin`
    /// must include `live.engine` clients even when they are neither the author
    /// nor in `live.subscribers`, so tagged frames for that space stay staged
    /// until flush and are discarded on refusal.
    #[test]
    fn stage_guard_begin_stages_non_subscriber_engine_clients() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_author_lease, author, _author_out) = connect(&host);
        let (_engine_lease, mut engine_peer, mut engine_out) =
            connect_as(&host, AuthorityCase::Direct, 4);
        Arc::get_mut(&mut engine_peer).unwrap().engine = true;

        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (space, _) = create_space(&directory, &author)?;
        let shared = &directory.shared;
        let mut turn = shared.available(space).unwrap();
        turn.slot.wake(shared, space)?;
        let live = turn.slot.live.as_mut().unwrap();
        grant_role(live, &author, 2, &engine_peer, Role::Writer)?;
        let (instance, ..) = install_setter(live, &author, MOUNTED_EDITOR)?;
        let plan = live.instance_plan(&engine_peer, instance, None).unwrap();
        let view = crate::http::root_view(&plan.plan).unwrap().0;
        subscribe_preview(
            shared,
            &mut turn,
            &engine_peer,
            &mut engine_out,
            instance,
            view,
            1,
        )?;

        let live = turn.slot.live.as_ref().unwrap();
        assert!(
            !live.subscribers.contains_key(&engine_peer.id),
            "engine client must not be in live.subscribers for this test to pin StageGuard::begin"
        );
        assert!(
            live.engine
                .as_ref()
                .is_some_and(|e| e.has_client(&engine_peer)),
            "engine client must be registered on live.engine"
        );

        // Refused stage: tagged frame to engine client is buffered and dropped.
        {
            let stage = StageGuard::begin(space, &author, live);
            engine_peer.send_for(space, vec![0xE1]);
            assert!(
                engine_out.try_recv().is_err(),
                "engine client frame escaped open StageGuard::begin"
            );
            drop(stage);
        }
        assert!(
            engine_out.try_recv().is_err(),
            "refused StageGuard::begin leaked an engine client frame"
        );

        // Flushed stage: tagged frame is held until flush, then delivered.
        {
            let stage = StageGuard::begin(space, &author, live);
            engine_peer.send_for(space, vec![0xE2]);
            assert!(engine_out.try_recv().is_err());
            stage.flush();
        }
        assert_eq!(engine_out.try_recv()?.0, vec![0xE2]);
        Ok(())
    }

    /// A gate that says when a caller starts waiting for a space's writes to
    /// drain, and when that wait ends.
    #[derive(Default)]
    struct Watched {
        table: crate::interconnect::GateTable,
        waiting: tokio::sync::Notify,
        drained: tokio::sync::Notify,
    }

    impl crate::interconnect::InterconnectGate for Watched {
        fn check(&self, space: &str, epoch: u64) -> Result<(), crate::interconnect::GateRefusal> {
            self.table.check(space, epoch)
        }

        fn admit_write(
            &self,
            space: &str,
            epoch: u64,
        ) -> Result<crate::interconnect::WritePermit, crate::interconnect::GateRefusal> {
            self.table.admit_write(space, epoch)
        }

        fn admit_local(
            &self,
            space: &str,
        ) -> Result<crate::interconnect::WritePermit, crate::interconnect::GateRefusal> {
            self.table.admit_local(space)
        }

        fn changes(&self, space: &str) -> tokio::sync::watch::Receiver<()> {
            self.table.changes(space)
        }

        fn drained<'a>(&'a self, space: &str) -> futures_util::future::BoxFuture<'a, ()> {
            let drained = self.table.drained(space);
            Box::pin(async move {
                self.waiting.notify_one();
                drained.await;
                self.drained.notify_one();
            })
        }
    }

    /// A gated directory with one live space the gate admits.
    async fn watched() -> HostResult<(
        tempfile::TempDir,
        super::super::Directory,
        Arc<Watched>,
        SpaceId,
        String,
    )> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let gate = Arc::new(Watched::default());
        let name = crate::auth::did(&SigningKey::from_seed(&[3; 32]).did().digest());
        gate.table.open(&name, 1);
        let directory = super::super::Directory::gated(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(2),
                ..Default::default()
            },
            Some(gate.clone()),
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        directory
            .shared
            .turn(id)
            .await?
            .slot
            .wake(&directory.shared, id)?;
        Ok((dir, directory, gate, id, name))
    }

    /// Eviction waits out every write the gate admitted before it refused
    /// the space: while one is outstanding the space stays live.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn eviction_waits_for_admitted_writes_to_drain() -> HostResult<()> {
        let (_dir, directory, gate, id, name) = watched().await?;
        let shared = directory.shared.clone();
        let permit = shared.admit_local(id)?;
        gate.table.seal(&name);
        let evicting = tokio::spawn({
            let shared = shared.clone();
            async move { shared.evict(id).await }
        });
        tokio::pin!(evicting);
        tokio::select! {
            () = gate.waiting.notified() => (),
            evicted = &mut evicting => panic!("evicted with a write outstanding: {evicted:?}"),
        }
        assert!(shared.turn_holding(id, None).await.slot.live.is_some());
        drop(permit);
        evicting.await??;
        assert!(shared.turn_holding(id, None).await.slot.live.is_none());
        Ok(())
    }

    /// The gate can admit the space again while eviction waits for its
    /// writer, as when a move is abandoned: eviction then refuses.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn eviction_refuses_a_space_the_gate_admits_again() -> HostResult<()> {
        let (_dir, directory, gate, id, name) = watched().await?;
        let shared = directory.shared.clone();
        gate.table.seal(&name);
        let writer = shared.turn_holding(id, None).await;
        let evicting = tokio::spawn({
            let shared = shared.clone();
            async move { shared.evict(id).await }
        });
        gate.drained.notified().await;
        gate.table.open(&name, 1);
        drop(writer);
        assert!(evicting.await?.is_err());
        assert!(shared.turn(id).await?.slot.live.is_some());
        Ok(())
    }

    /// A predecessor lookup reads the space's files, so a space the gate
    /// refuses is not looked up, and an admitted lookup is counted as a write
    /// the space drains.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_predecessor_lookup_answers_only_for_a_space_the_gate_admits() -> HostResult<()> {
        let (_dir, directory, gate, id, name) = watched().await?;
        let pool = crate::http::lookup_pool()?;
        let event = crate::protocol::EventMessage {
            client_event_id: vec![1; 16],
            space: id.to_vec(),
            instance: vec![2; 32],
            plan: None,
            handler: 0,
            created_at_ms: 0.0,
            owning_row: None,
            arguments: vec![],
            session_values: vec![],
            dependencies: vec![],
            evidence: None,
        };
        let actor = commonfabric_core_exec::space_instance::PrincipalId([9; 32]);
        let lookup = || directory.predecessor_settled(&pool, actor, &event, &[3; 16]);
        assert!(!lookup().await?);
        gate.table.seal(&name);
        assert!(lookup().await.is_err());
        assert_eq!(gate.table.in_flight(&name), 0);
        gate.table.open(&name, 2);
        assert!(!lookup().await?);
        Ok(())
    }

    /// Journal maintenance writes a space's files, so it takes no turn on a
    /// space the gate refuses.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn maintenance_takes_no_turn_the_gate_refuses() -> HostResult<()> {
        let (_dir, directory, gate, id, name) = watched().await?;
        let shared = &directory.shared;
        assert!(shared.maintenance_turn(id).await.is_some());
        gate.table.seal(&name);
        assert!(shared.maintenance_turn(id).await.is_none());
        gate.table.open(&name, 2);
        assert!(shared.maintenance_turn(id).await.is_some());
        Ok(())
    }

    #[tokio::test]
    async fn background_writers_keep_until_the_gate_admits_their_space() -> HostResult<()> {
        use crate::interconnect::{GateRefusal, GateTable, InterconnectGate};
        use std::time::Duration;
        const LIMIT: Duration = Duration::from_secs(10);
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let gate = Arc::new(GateTable::default());
        let directory = super::super::Directory::gated(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(2),
                ..Default::default()
            },
            Some(gate.clone()),
        )?;
        let shared = &directory.shared;
        let name = crate::auth::did(&SigningKey::from_seed(&[3; 32]).did().digest());
        gate.open(&name, 1);
        let (id, _) = create_space(&directory, &peer)?;
        assert_eq!(gate.in_flight(&name), 0);

        // A connector's response waits out the seal, then takes its turn.
        let signal = Arc::new(tokio::sync::Notify::new());
        shared.turn(id).await?.slot.delivering = Some(signal.clone());
        gate.seal(&name);
        let due = crate::lifecycle::now() as i64;
        let mut waiting = Box::pin(shared.wait_delivery(id, &signal, due));
        signal.notify_one();
        assert!(futures_util::poll!(&mut waiting).is_pending());
        // A refresh of its projections gives its turns up instead, since a
        // rule wave holding writers behind it would hold up the drain.
        let refresh =
            shared.refresh_sources(id, [[7; 32]].into(), None, BTreeSet::new(), false, None);
        assert!(matches!(
            tokio::time::timeout(LIMIT, refresh).await??,
            Refreshed::Refused { .. }
        ));
        assert!(futures_util::poll!(&mut waiting).is_pending());
        tokio::time::timeout(LIMIT, gate.drained(&name)).await?;

        // Neither sweeps, timers nor the directory's own calls write it.
        let refusal = GateRefusal::GateClosed { current: Some(1) };
        assert_eq!(shared.turn(id).await.err(), Some(refusal));
        assert_eq!(directory.park_idle(Duration::ZERO)?, 0);
        directory.collect_files()?;
        assert!(directory.reschedule(id, None).is_err());
        assert!(directory.replace_follows(id, &[]).is_err());
        assert_eq!(gate.in_flight(&name), 0);

        gate.open(&name, 2);
        let (mut turn, permit) = tokio::time::timeout(LIMIT, waiting).await??;
        assert_eq!(turn.id, id);
        turn.slot.delivering = None;
        assert_eq!(gate.in_flight(&name), 1);
        drop((turn, permit));
        shared.tasks.close();
        tokio::time::timeout(LIMIT, shared.tasks.wait()).await?;
        assert_eq!(gate.in_flight(&name), 0);
        assert_eq!(directory.park_idle(Duration::ZERO)?, 1);
        Ok(())
    }

    #[tokio::test]
    async fn a_gated_directory_recovers_each_space_once_the_gate_admits_it() -> HostResult<()> {
        use crate::interconnect::GateTable;
        use std::time::Duration;
        const LIMIT: Duration = Duration::from_secs(10);
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = || super::super::CreationPolicy {
            default: Some(2),
            ..Default::default()
        };
        let gate = Arc::new(GateTable::default());
        let name = crate::auth::did(&SigningKey::from_seed(&[3; 32]).did().digest());
        gate.open(&name, 1);
        let directory = super::super::Directory::gated(dir.path(), policy(), Some(gate))?;
        let (id, _) = create_space(&directory, &peer)?;
        // An interrupted creation has a reservation and data, but no record. A
        // database that cannot be read may belong to a space in use.
        let [unpublished, unreadable] = [[9; 32], [10; 32]];
        let mut data = vec![];
        for (space, database) in [(unpublished, &b""[..]), (unreadable, b"unreadable")] {
            let shared = &directory.shared;
            let owner = peer.session.principal.0;
            assert!(shared.catalog.reserve(space, owner, 3)?);
            let path = super::super::layout::prepare(&shared.root.join("data"), space)?;
            std::fs::create_dir(&path)?;
            std::fs::write(path.join("space.sqlite"), database)?;
            data.push(path);
        }
        // Exit with the space open.
        directory.shutdown().await;
        drop(directory);

        let gate = Arc::new(GateTable::default());
        let directory = super::super::Directory::gated(dir.path(), policy(), Some(gate.clone()))?;
        let shared = &directory.shared;
        assert!(shared.catalog.active(id)?.is_some());
        assert!(data.iter().all(|path| path.exists()));
        gate.open(&name, 1);
        for space in [unpublished, unreadable] {
            gate.open(&crate::auth::did(&space), 1);
        }
        shared.tasks.close();
        tokio::time::timeout(LIMIT, shared.tasks.wait()).await?;
        // Recovery parked the space and removed the unpublished one.
        assert!(shared.catalog.active(id)?.is_none());
        assert!(shared.catalog.active(unpublished)?.is_none());
        assert!(!data[0].exists());
        assert!(shared.catalog.active(unreadable)?.is_some());
        assert_eq!(std::fs::read(data[1].join("space.sqlite"))?, b"unreadable");
        assert_eq!(directory.open_spaces(), 0);
        Ok(())
    }

    #[tokio::test]
    async fn upload_wakes_collection_in_an_already_subscribed_space() -> HostResult<()> {
        use std::time::Duration;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, mut out) = connect(&host);
        let dir = tempfile::tempdir()?;
        std::fs::write(
            dir.path().join("parking.json"),
            r#"{"idle_ms":3600000,"sweep_ms":10}"#,
        )?;
        let directory = super::super::Directory::open(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(2),
                max_file_bytes: 10,
                max_pending_file_bytes: 10,
                upload_lifetime_ms: 50,
                ..Default::default()
            },
        )?;
        let (id, instance) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let request = SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: id.to_vec(),
            instance: instance.to_vec(),
            view: 1,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 1,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        };
        shared.dispatch(
            Some(shared.turn(id).await?),
            Default::default(),
            &peer,
            Request::View(ClientMessage::Subscribe(request), Default::default()),
            Default::default(),
            Default::default(),
        )?;
        assert!(matches!(
            ServerMessage::decode(&out.try_recv()?.0)?,
            ServerMessage::First(_)
        ));
        let turn = shared.turn(id).await?;
        let path = turn
            .slot
            .live
            .as_ref()
            .unwrap()
            .core
            .store()
            .path()
            .with_file_name("files.sqlite");
        drop(turn);
        let marker = dir.path().join("file-jobs").join(crate::auth::hex(&id));
        std::fs::create_dir_all(marker.parent().unwrap())?;
        std::fs::File::create(&marker)?.set_modified(std::time::SystemTime::UNIX_EPOCH)?;
        let modified = marker.metadata()?.modified()?;
        // Re-arm the idle job twice with exactly the same marker timestamp.
        for bytes in [b"first".as_slice(), b"second"] {
            let result = shared.upload(shared.turn(id).await?, &peer, "text/plain".into(), bytes);
            assert!(matches!(result, Ok(Some(Ok(_)))));
            assert_eq!(marker.metadata()?.modified()?, modified);
            assert!(shared.file_deadlines.lock().unwrap().contains_key(&id));
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    shared.collected.notified().await;
                    if shared.file_deadlines.lock().unwrap().get(&id) == Some(&u64::MAX) {
                        break;
                    }
                }
            })
            .await?;
        }
        let db = rusqlite::Connection::open(path)?;
        for table in ["pending", "files"] {
            assert_eq!(
                db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, u64>(0))?,
                0
            );
        }
        Ok(())
    }

    #[test]
    fn description_reads_a_committed_snapshot_while_the_writer_holds_the_turn() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, mut output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(2),
                ..Default::default()
            },
        )?;
        let (id, space_instance) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let describe = |request_id| {
            Request::Describe(crate::protocol::Describe {
                space: id,
                instance: space_instance,
                request_id,
            })
        };
        shared.dispatch(
            shared.available(id).ok(),
            Default::default(),
            &peer,
            describe(1),
            Default::default(),
            Default::default(),
        )?;
        let mut expected =
            commonfabric_core_abi::describe::Described::decode(&output.try_recv()?.0).unwrap();
        expected.request_id = 2;
        let me = || {
            Request::View(
                ClientMessage::Subscribe(SubscribeMessage {
                    sub_id: 1,
                    request_id: 5,
                    space: id.to_vec(),
                    instance: space_instance.to_vec(),
                    view: 1,
                    parameters: vec![],
                    window: ViewWindow {
                        cursor: vec![],
                        count: 1,
                    },
                    held_plan_hashes: vec![],
                    positions: None,
                    include_changes: false,
                    session_values: vec![],
                }),
                crate::protocol::ReadOptions {
                    once: true,
                    ..Default::default()
                },
            )
        };
        shared.dispatch(
            shared.available(id).ok(),
            Default::default(),
            &peer,
            me(),
            Default::default(),
            Default::default(),
        )?;
        let baseline = output.try_recv()?.0;
        let held = shared.available(id).unwrap();
        assert!(shared.available(id).is_err());
        shared.read_metadata(&peer, &me()).unwrap();
        assert_eq!(output.try_recv()?.0, baseline);
        shared.read_metadata(&peer, &describe(2)).unwrap();
        assert_eq!(
            commonfabric_core_abi::describe::Described::decode(&output.try_recv()?.0),
            Some(expected)
        );
        drop(held);
        assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);
        assert!(shared.read_metadata(&peer, &describe(3)).is_none());
        Ok(())
    }

    #[tokio::test]
    async fn branch_receipt_keeps_an_unsubscribed_space_resident() -> HostResult<()> {
        use std::time::Duration;

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let pool = crate::http::lookup_pool()?;
        let mut turn = directory.shared.turn(id).await.unwrap();
        turn.slot.wake(&directory.shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let base = live.core.store().read(|s| s.image_positions())?.batch;
        let branch = live.core.branch(peer.session, base).unwrap();
        let reader = live.core.store().reader()?;
        drop(turn);

        let (blocked, waiting) = tokio::sync::oneshot::channel();
        let (paused, ready) = tokio::sync::oneshot::channel();
        let (resume, wait) = std::sync::mpsc::channel();
        let limit = Duration::from_secs(10);
        let maintenance = std::thread::spawn(move || {
            reader.pause_reads_for_test(
                move || {
                    let _ = blocked.send(());
                },
                || {
                    paused.send(()).unwrap();
                    wait.recv_timeout(limit).unwrap();
                },
            )
        });
        ready.await?;
        let mut lookup =
            Box::pin(directory.save_recorded(&pool, &peer, Some(branch), id, &[9; 32]));
        assert!(futures_util::poll!(&mut lookup).is_pending());
        tokio::time::timeout(limit, waiting).await??;
        assert!(directory.shared.available(id).is_ok());
        assert_eq!(directory.park_idle(Duration::ZERO)?, 0);
        resume.send(())?;
        assert!(!lookup.await?);
        maintenance.join().unwrap()?;
        assert_eq!(directory.park_idle(Duration::ZERO)?, 1);
        Ok(())
    }

    fn install_title(live: &mut Live, writer: &Peer) -> HostResult<(SpaceId, u32, u32, [u8; 32])> {
        let source = r#"
import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
type State = {title: Default<string, "Room">};
const save = handler<{value:string},State>(({value},s)=>{s.title=value;});
export default pattern((s: PatternState<State>)=>({save:save(s),title:s.title}));
"#;
        install_setter(live, writer, source)
    }

    pub(in crate::directory) fn install_setter(
        live: &mut Live,
        writer: &Peer,
        source: &str,
    ) -> HostResult<(SpaceId, u32, u32, [u8; 32])> {
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compile_in_process(&request)
        else {
            panic!()
        };
        let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes)?;
        let hash = compiled.plan_hash;
        let lineage = plan.header.lineage;
        live.save_system(writer.session, lineage, request, compiled)?;
        let instance = *live
            .core
            .instantiate_event(
                writer.session,
                lineage,
                &Default::default(),
                false,
                crate::lifecycle::now() as i64,
                Some((&[33; 32], live.position + 1)),
            )
            .unwrap()
            .instance_id
            .as_bytes();
        for label in crate::exec_core::principal_labels(writer.session.principal) {
            live.core.admin_class(label).unwrap();
        }
        Ok((
            instance,
            plan.interface.verbs.first_key_value().unwrap().0.0,
            plan.interface.outputs.first_key_value().unwrap().0.0,
            hash,
        ))
    }

    fn preview_demand(live: &Live, peer: &Peer, request: &SubscribeMessage) -> Demand {
        let mut demand = Demand::new(live, peer, request, &Default::default(), None, None).unwrap();
        demand
            .release(
                live,
                peer,
                request.sub_id,
                &mut Dictionaries::default(),
                false,
            )
            .unwrap();
        demand
    }

    #[test]
    fn surviving_preview_omits_collection_rows_that_expired_after_capture() -> HostResult<()> {
        use commonfabric_core_protocol::payload::{Edit, decode_projection};
        use commonfabric_core_store::schema::Value;
        with_preview(|_, live, peer, request, setter, expiry| {
            let demand = preview_demand(live, peer, request);
            let base = demand
                .application
                .as_ref()
                .unwrap()
                .preview(live, peer)
                .unwrap();
            let note = |time| {
                let delta = base
                    .render(live, peer, &demand, 1, &[&setter], time)
                    .unwrap();
                let changes = decode_projection(&delta, true).unwrap();
                changes
                    .values()
                    .flatten()
                    .find_map(|edit| match edit {
                        Edit::Update { fields, .. } => fields
                            .values()
                            .flatten()
                            .find_map(|field| field.value.clone()),
                        _ => None,
                    })
                    .unwrap()
            };
            assert_eq!(note(expiry), Value::text(&"Survivor1".into()));
            assert_eq!(note(expiry + 1), Value::text(&"Survivor0".into()));
            Ok(())
        })
    }

    #[test]
    fn preview_cache_excludes_expired_rows() -> HostResult<()> {
        with_preview(|_, live, peer, request, _, _| {
            let demand = preview_demand(live, peer, request);
            let read = demand.application.as_ref().unwrap();
            let base = read.preview(live, peer).unwrap();
            assert!(!base.contains_row([46; 32]));
            assert!(base.contains_row([45; 32]));
            Ok(())
        })
    }

    #[test]
    fn preview_cache_bounds_payloads_across_subscriptions() -> HostResult<()> {
        with_preview(|_, live, peer, request, _, _| {
            let demand = preview_demand(live, peer, request);
            let other = preview_demand(
                live,
                peer,
                &SubscribeMessage {
                    sub_id: 2,
                    ..request.clone()
                },
            );
            let read = other.application.as_ref().unwrap();
            let budget = &live.application.directory.upgrade().unwrap().preview_bytes;
            let total = budget.available_permits();
            assert_eq!(total, 16 * 1024 * 1024);
            // Leave room for one live payload, including its row metadata.
            let _occupied = budget
                .try_acquire_many((total - 384 * 1024) as u32)
                .unwrap();
            let held = demand
                .application
                .as_ref()
                .unwrap()
                .preview(live, peer)
                .unwrap();
            assert!(budget.available_permits() <= 128 * 1024);
            assert!(read.preview(live, peer).is_none());
            drop(held);
            assert_eq!(budget.available_permits(), 384 * 1024);
            assert!(read.preview(live, peer).is_some());
            Ok(())
        })
    }

    fn with_live_previews(
        count: u32,
        check: impl FnOnce(&Shared, SpaceId, &Arc<Peer>, &mut DeliveryQueue, Opening) -> HostResult<()>,
    ) -> HostResult<()> {
        with_preview_source(
            count,
            &r#"
import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
type State = {title: Default<string, "Room">, sibling: Default<string, "PADDING">};
const save = handler<{value:string},State>(({value},s)=>{s.title=value;});
export default pattern((s: PatternState<State>)=>({save:save(s),title:s.title}));
"#
            .replace("PADDING", &"s".repeat(12 * 1024)),
            check,
        )
    }

    fn with_preview_source(
        count: u32,
        source: &str,
        check: impl FnOnce(&Shared, SpaceId, &Arc<Peer>, &mut DeliveryQueue, Opening) -> HostResult<()>,
    ) -> HostResult<()> {
        use commonfabric_core_protocol::interaction::Target;

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, mut writer, mut output) = connect(&host);
        Arc::get_mut(&mut writer).unwrap().verified.live_edits = true;
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &writer)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let (instance, handler, view, plan_hash) =
            install_setter(turn.slot.live.as_mut().unwrap(), &writer, source)?;
        for sub_id in 1..=count {
            subscribe_preview(
                shared,
                &mut turn,
                &writer,
                &mut output,
                instance,
                view,
                sub_id,
            )?;
        }
        drop(turn);
        let opening = Opening {
            target: Target {
                instance,
                handler,
                owning_row: None,
            },
            space_digest: id,
            plan_hash,
            burst_id: [7; 16],
            after_burst_id: None,
            created_at_ms: crate::lifecycle::now(),
        };
        check(shared, id, &writer, &mut output, opening)
    }

    fn subscribe_preview(
        shared: &Shared,
        turn: &mut Turn,
        writer: &Arc<Peer>,
        output: &mut DeliveryQueue,
        instance: SpaceId,
        view: u32,
        sub_id: u32,
    ) -> HostResult<()> {
        shared.serve(
            &mut turn.slot,
            writer,
            Request::View(
                ClientMessage::Subscribe(SubscribeMessage {
                    sub_id,
                    request_id: sub_id,
                    space: turn.id.to_vec(),
                    instance: instance.to_vec(),
                    view,
                    parameters: vec![],
                    window: ViewWindow {
                        cursor: vec![],
                        count: 10,
                    },
                    held_plan_hashes: vec![],
                    positions: None,
                    include_changes: false,
                    session_values: vec![],
                }),
                Default::default(),
            ),
            Default::default(),
            Default::default(),
            Default::default(),
            &mut false,
        )?;
        assert!(matches!(
            ServerMessage::decode(&output.try_recv()?.0)?,
            ServerMessage::First(_)
        ));
        Ok(())
    }

    #[test]
    fn removing_an_instance_releases_its_session_columns() -> HostResult<()> {
        let source = r#"
import {pattern, handler, type PatternState, type Default, type PerSession} from "@commonfabric/pattern-language";
type State = {items:Default<{name:string;open:PerSession<Default<boolean,false>>}[],[]>};
const add = handler<{value:string},State>(({value},s)=>{
    s.items.push({name:value});
    for (const item of s.items) item.open=true;
});
export default pattern((s: PatternState<State>)=>({add:add(s), names:s.items.map(item=>item.name)}));
"#;
        with_preview_source(0, source, |shared, id, peer, output, opening| {
            let mut turn = shared.available(id).unwrap();
            let space = turn.slot.live.as_ref().unwrap().instance;
            let instance = opening.target.instance;
            peer.ids.lock().unwrap().sent(id, instance);
            let mut invoke = |message| -> HostResult<()> {
                shared.serve(
                    &mut turn.slot,
                    peer,
                    Request::View(ClientMessage::Event(message), Default::default()),
                    Default::default(),
                    Default::default(),
                    Default::default(),
                    &mut false,
                )?;
                let (frame, _) = FrameMessage::decode_batch(&output.try_recv()?.0)?;
                assert!(
                    matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
                    "{frame:?}"
                );
                Ok(())
            };
            invoke(crate::protocol::EventMessage {
                space: id.to_vec(),
                instance: instance.to_vec(),
                handler: opening.target.handler,
                plan: Some(opening.plan_hash),
                ..setter_message(1, "item")
            })?;
            assert_eq!(peer.columns.lock().unwrap().len(), 1);
            invoke(crate::protocol::EventMessage {
                space: id.to_vec(),
                instance: space.to_vec(),
                handler: SpaceVerbId::Remove as u32,
                arguments: commonfabric_core_abi::space::arguments(
                    &[(1, call::Value::Bytes(instance.to_vec()))].into(),
                )
                .unwrap(),
                ..setter_message(2, "")
            })?;
            assert!(peer.columns.lock().unwrap().is_empty());
            Ok(())
        })
    }

    #[test]
    fn instantiated_note_stream_follows_its_subscription() -> HostResult<()> {
        check_editor_stream(include_str!(
            "../../../../../patterns/system/notes/note.tsx"
        ))
    }

    #[test]
    fn a_mounted_roster_keeps_the_editor_stream_and_presence_grant() -> HostResult<()> {
        check_editor_stream(MOUNTED_EDITOR)
    }

    #[test]
    fn confidential_instantiated_note_keeps_editor_stream_and_edits() -> HostResult<()> {
        check_editor_stream(CONFIDENTIAL_EDITOR)
    }

    #[test]
    fn confidential_editor_with_protected_highlights_keeps_editor_stream_and_edits()
    -> HostResult<()> {
        check_editor_stream(CONFIDENTIAL_HIGHLIGHTS_EDITOR)
    }

    #[test]
    fn mixed_member_view_and_editor_keeps_editor_stream_and_edits() -> HostResult<()> {
        check_editor_stream(MIXED_MEMBER_EDITOR)
    }

    #[test]
    fn an_editor_in_a_conditional_part_never_gets_the_field_of_the_editor_before_it()
    -> HostResult<()> {
        for show in [true, false] {
            for second in ["Default<Text,\"\">", "Private"] {
                let page = conditional_editor("<cf-code-editor $value={s.a}/>", second, show);
                assert_eq!(known_editors(&page)?, [false], "{page}");
            }
        }
        Ok(())
    }

    #[test]
    fn an_editor_at_the_number_of_another_hole_is_unknown() -> HostResult<()> {
        // The heading, the control and the title have number 0 on these pages,
        // as the editor in the conditional part does. The page's own editor
        // has number 1, which no other editor has.
        let editor = "<cf-code-editor $value={s.a}/>";
        for other in ["<h1>{s.title}</h1>", "<cf-checkbox checked={s.show}/>"] {
            let page = conditional_editor(other, "Private", true);
            assert_eq!(known_editors(&page)?, [false]);
            let page = conditional_editor(&format!("{other}{editor}"), "Private", true);
            assert_eq!(known_editors(&page)?, [false, true]);
        }
        let page = conditional_editor(editor, "Private", true)
            .replace("pattern,UI", "pattern,TITLE,UI")
            .replace("[UI]:", "[TITLE]: s.title, [UI]:");
        assert_eq!(known_editors(&page)?, [false, true]);
        Ok(())
    }

    #[test]
    fn a_page_keeps_the_private_text_of_a_conditional_editor_from_other_readers() -> HostResult<()>
    {
        for before in ["", "<cf-code-editor $value={s.a}/>"] {
            let page = conditional_editor(before, "Private", true);
            with_editor_page(
                &page,
                |shared, turn, [(owner, inbox), (other, others)], page| {
                    let view = crate::http::root_view(&page.plan.plan).unwrap().0;
                    fill_editor(shared, turn, owner, inbox, &page, 41, "written first")?;
                    let shown = open_view(shared, turn, other, others, page.instance, view, 1)?;
                    assert!(!bytes_have_text(&shown, "written first"));

                    fill_editor(shared, turn, owner, inbox, &page, 42, "written later")?;
                    while let Ok(packet) = others.try_recv() {
                        assert!(!bytes_have_text(&packet.0, "written later"));
                    }
                    Ok(())
                },
            )?;
        }

        // The message of a page that shows the text to its owner has it.
        let page = conditional_editor("<p>{s.b}</p>", "Private", true);
        with_editor_page(&page, |shared, turn, [(owner, inbox), _], page| {
            let view = crate::http::root_view(&page.plan.plan).unwrap().0;
            fill_editor(shared, turn, owner, inbox, &page, 41, "written first")?;
            let shown = open_view(shared, turn, owner, inbox, page.instance, view, 1)?;
            assert!(bytes_have_text(&shown, "written first"));
            Ok(())
        })
    }

    /// A page with `before`, and an editor of `b` in a conditional part.
    fn conditional_editor(before: &str, second: &str, show: bool) -> String {
        format!(
            r#"
import {{handler,pattern,UI,type Confidential,type CurrentPrincipal,type Default,type PatternState,type Text}} from "@commonfabric/pattern-language";
type Private = Confidential<Default<Text,"">,readonly [{{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}}]>;
interface PageState {{ a: Default<Text,"">; b: {second}; show: Default<boolean,{show}>; title: Default<string,"Page"> }}
const fill = handler<{{value:string}},Pick<PageState,"b">>(({{value}},s)=>{{s.b=value;}});
export const Page = pattern((s: PatternState<PageState>) => ({{
    a: s.a, b: s.b, fill: fill(s),
    [UI]: <div>{before}{{s.show ? <cf-code-editor $value={{s.b}}/> : null}}</div>
}}));
"#
        )
    }

    /// An installed page, as the tests of its editors need it.
    struct EditorPage {
        instance: SpaceId,
        verb: u32,
        plan: super::super::views::InstancePlan,
    }

    /// Installs a page in a space with an owner and one more writer.
    fn with_editor_page(
        source: &str,
        check: impl FnOnce(
            &Shared,
            &mut Turn,
            [(&Arc<Peer>, &mut DeliveryQueue); 2],
            EditorPage,
        ) -> HostResult<()>,
    ) -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, mut owner, mut inbox) = connect(&host);
        let (_other_lease, mut other, mut others) = connect_as(&host, AuthorityCase::Direct, 4);
        for peer in [&mut owner, &mut other] {
            Arc::get_mut(peer).unwrap().engine = true;
        }
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &owner)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        grant_role(live, &owner, 2, &other, Role::Writer)?;
        let (instance, verb, ..) = install_setter(live, &owner, source)?;
        let plan = live.instance_plan(&owner, instance, None).unwrap();
        let page = EditorPage {
            instance,
            verb,
            plan,
        };
        let peers = [(&owner, &mut inbox), (&other, &mut others)];
        check(shared, &mut turn, peers, page)
    }

    /// Sets the text of the editor in the conditional part through a handler.
    fn fill_editor(
        shared: &Shared,
        turn: &mut Turn,
        peer: &Arc<Peer>,
        inbox: &mut DeliveryQueue,
        page: &EditorPage,
        id: u8,
        text: &str,
    ) -> HostResult<()> {
        let event = crate::protocol::EventMessage {
            instance: page.instance.to_vec(),
            handler: page.verb,
            plan: Some(page.plan.hash.0),
            ..setter_message(id, text)
        };
        assert!(send_event(shared, turn, peer, inbox, event)?);
        Ok(())
    }

    /// Subscribes to a view and returns the bytes of its first message.
    fn open_view(
        shared: &Shared,
        turn: &mut Turn,
        peer: &Arc<Peer>,
        inbox: &mut DeliveryQueue,
        instance: SpaceId,
        view: u32,
        sub_id: u32,
    ) -> HostResult<Vec<u8>> {
        let request = ClientMessage::Subscribe(SubscribeMessage {
            sub_id,
            request_id: sub_id,
            space: turn.id.to_vec(),
            instance: instance.to_vec(),
            view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        });
        shared.serve(
            &mut turn.slot,
            peer,
            Request::View(request, Default::default()),
            Default::default(),
            Default::default(),
            Default::default(),
            &mut false,
        )?;
        let first = inbox.try_recv()?.0.to_vec();
        assert!(matches!(
            ServerMessage::decode(&first)?,
            ServerMessage::First(_)
        ));
        Ok(first)
    }

    /// Sends an event to the space and returns whether it was committed.
    pub(in crate::directory) fn send_event(
        shared: &Shared,
        turn: &mut Turn,
        peer: &Arc<Peer>,
        inbox: &mut DeliveryQueue,
        event: crate::protocol::EventMessage,
    ) -> HostResult<bool> {
        use commonfabric_core_abi::collaborative::Delivery;
        let event = crate::protocol::EventMessage {
            space: turn.id.to_vec(),
            session_values: vec![],
            ..event
        };
        shared.serve(
            &mut turn.slot,
            peer,
            Request::View(ClientMessage::Event(event), Default::default()),
            Default::default(),
            Default::default(),
            Default::default(),
            &mut false,
        )?;
        let mut outcomes = vec![];
        while let Ok(packet) = inbox.try_recv() {
            if Delivery::decode(&packet.0).is_none() {
                outcomes.extend(FrameMessage::decode_batch(&packet.0)?.0.outcomes);
            }
        }
        let [outcome] = &outcomes[..] else {
            panic!("expected one outcome: {outcomes:?}");
        };
        Ok(matches!(outcome.kind, Outcome::Committed { .. }))
    }

    /// Opens a page and uses the address of each of its editors, in the order
    /// of their numbers. Returns which ones the server knows. An editor that it
    /// does not know gets no text and no room, and an edit changes no field.
    fn known_editors(source: &str) -> HostResult<Vec<bool>> {
        use commonfabric_core_abi::collaborative::{
            Action, Delivery, EDIT, Editor, Request as Control, Submission, Update,
        };
        let mut known = vec![];
        with_editor_page(source, |shared, turn, [(owner, inbox), _], page| {
            let interface = &page.plan.plan.interface;
            let regions = interface
                .region_editors
                .iter()
                .map(|(id, holes)| (page.plan.plan.templates[id].view, holes));
            let addresses: BTreeSet<_> = interface
                .text_editors
                .iter()
                .map(|(&view, holes)| (view, holes))
                .chain(regions)
                .flat_map(|(view, holes)| holes.keys().map(move |hole| (hole.0, view.0)))
                .collect();
            let root = crate::http::root_view(&page.plan.plan).unwrap().0;
            open_view(shared, turn, owner, inbox, page.instance, root, 1)?;
            for (hole, view) in addresses {
                let editor = Editor {
                    sub_id: 1,
                    view,
                    hole,
                };
                let mut request = |action| -> HostResult<Update> {
                    shared.serve(
                        &mut turn.slot,
                        owner,
                        Request::Editor(Control { editor, action }),
                        Default::default(),
                        Default::default(),
                        Default::default(),
                        &mut false,
                    )?;
                    Ok(Delivery::decode(&inbox.try_recv()?.0).unwrap().update)
                };
                let text = request(Action::Snapshot)? != Update::Closed;
                let Update::Presence { admitted, .. } = request(Action::Join)? else {
                    panic!("expected the editor's room")
                };
                let change = commonfabric_core_ir::collaborative::Change {
                    from: 0,
                    to: 0,
                    insert: "typed".encode_utf16().collect(),
                };
                let arguments = Submission {
                    editor,
                    base: 0,
                    changes: vec![change],
                };
                let edited = send_event(
                    shared,
                    turn,
                    owner,
                    inbox,
                    crate::protocol::EventMessage {
                        instance: page.instance.to_vec(),
                        handler: EDIT,
                        plan: Some(page.plan.hash.0),
                        arguments: arguments.encode().unwrap(),
                        ..setter_message(50 + hole as u8, "")
                    },
                )?;
                assert_eq!((text, admitted), (edited, edited));
                known.push(edited);
            }
            for (sub_id, (view, output)) in (2..).zip(&interface.outputs) {
                let name = output.name.current.index_key();
                if name == b"a" || name == b"b" {
                    let value =
                        open_view(shared, turn, owner, inbox, page.instance, view.0, sub_id)?;
                    let edited = name == b"a" && known.contains(&true);
                    assert_eq!(bytes_have_text(&value, "typed"), edited);
                }
            }
            Ok(())
        })?;
        Ok(known)
    }

    const CONFIDENTIAL_EDITOR: &str = r#"
import {handler,pattern,UI,type Confidential,type CurrentPrincipal,type Default,type PatternState,type Text} from "@commonfabric/pattern-language";
type SecretText = Confidential<Default<Text,"">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
interface NoteState { body: SecretText; title: Default<string,""> }
const rename = handler<void,NoteState>((_,s)=>{s.title="Named";});
export const ConfidentialNote = pattern((s: PatternState<NoteState>) => ({
    title: s.title, rename: rename(s), [UI]: <div><cf-code-editor $value={s.body} /></div>
}));
"#;

    const CONFIDENTIAL_HIGHLIGHTS_EDITOR: &str = r#"
import {handler,pattern,UI,type Confidential,type CurrentPrincipal,type Default,type PatternState,type Text,type TextRange} from "@commonfabric/pattern-language";
type Secret<T> = Confidential<T,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
interface NoteState { body: Secret<Default<Text,"">>; comments: Secret<Default<{ range: TextRange }[],[]>>; title: Default<string,""> }
const rename = handler<void,NoteState>((_,s)=>{s.title="Named";});
export const HighlightedNote = pattern((s: PatternState<NoteState>) => ({
    title: s.title,
    rename: rename(s),
    [UI]: <div><cf-code-editor $value={s.body} highlights={s.comments.map((row) => ({ range: row.range, active: true }))} /></div>
}));
"#;

    const MIXED_MEMBER_EDITOR: &str = r#"
import {handler,pattern,UI,type Confidential,type CurrentPrincipal,type Default,type InstanceRef,type PatternState,type Text} from "@commonfabric/pattern-language";
type SecretText = Confidential<Default<Text,"">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}]>;
interface Child { title: string; }
interface MixedState { body: SecretText; title: Default<string,"">; items: Default<{ item: InstanceRef<Child> }[], []> }
const rename = handler<void,MixedState>((_,s)=>{s.title="Named";});
export const MixedNote = pattern((s: PatternState<MixedState>) => ({
    title: s.title,
    rename: rename(s),
    [UI]: <section><cf-code-editor $value={s.body} />{s.items.map((row) => <div>{row.item}</div>)}</section>
}));
"#;

    const DIRECTORY_MEMBER_VIEW: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
interface Child { title: string; }
interface HostState { title: Default<string,"">; items: Default<{ item: InstanceRef<Child> }[], []> }
const rename = handler<void,HostState>((_,s)=>{s.title="Named";});
export const Host = pattern((s: PatternState<HostState>) => ({
    title: s.title,
    rename: rename(s),
    [UI]: <section>{s.items.map((row) => <div>{row.item}</div>)}</section>
}));
"#;

    const ROW_EMBEDDED_PROVIDER: &str = r#"
import {handler,pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
interface ProviderState { status: Default<string,"ready">; latest: Default<string,""> }
const add = handler<{ label: string },ProviderState>(({ label }, s) => { s.latest = label; });
export const Provider = pattern((s: PatternState<ProviderState>) => ({
    suggestionsStatus: s.status,
    suggestions: s.latest === "" ? [] : [{ label: s.latest }],
    add: add(s),
}));
"#;

    const ROW_EMBEDDED_CONSUMER: &str = r#"
import {handler,isUnavailable,pattern,UI,type Default,type InstanceRef,type PatternState,type PerUser} from "@commonfabric/pattern-language";
interface ResourceProvider {
    suggestionsStatus: string;
    suggestions: { label: string }[];
}
interface ConsumerState {
    sources: PerUser<Default<{ provider: InstanceRef<ResourceProvider> }[], []>>;
}
const connect = handler<{ provider: InstanceRef<ResourceProvider> },ConsumerState>(({ provider }, s) => {
    s.sources.push({ provider });
});
function readView(s: PatternState<ConsumerState>) {
    const p = s.sources.at(0)?.provider;
    if (p === undefined || isUnavailable(p.suggestionsStatus) || isUnavailable(p.suggestions)) {
        return { status: "unavailable", labels: "" };
    }
    return { status: p.suggestionsStatus, labels: p.suggestions.map((item) => item.label).join(", ") };
}
export const Consumer = pattern((s: PatternState<ConsumerState>) => {
    const view = readView(s);
    return {
        connect: connect(s),
        [UI]: (
            <section>
                <p>{view.status}</p>
                <div>{view.labels}</div>
            </section>
        ),
    };
});
"#;

    /// Whether a message has this text in one of its fields.
    fn bytes_have_text(payload: &[u8], needle: &str) -> bool {
        let utf16: Vec<u8> = needle.encode_utf16().flat_map(u16::to_le_bytes).collect();
        payload.windows(utf16.len()).any(|window| window == utf16)
    }

    #[test]
    fn row_embedded_instance_exports_project_live_in_browser_panes() -> HostResult<()> {
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_driver_lease, driver, mut driver_output) = connect(&host);
        let (_browser_lease, mut browser, mut output) = connect(&host);
        let (_other_lease, mut other, mut other_output) =
            connect_as(&host, AuthorityCase::Direct, 4);
        Arc::get_mut(&mut browser).unwrap().engine = true;
        Arc::get_mut(&mut other).unwrap().engine = true;
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &driver)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        grant_role(live, &driver, 2, &other, Role::Writer)?;
        let install =
            |live: &mut Live, source: &str, event_id: u8| -> HostResult<(SpaceId, [u8; 32])> {
                let request = CompileRequest {
                    entry: "main.tsx".into(),
                    modules: [("main.tsx".into(), source.into())].into(),
                    lock: None,
                    edits: Default::default(),
                    lock_mode: LockMode::Init,
                    limits: Default::default(),
                };
                let CompileResponse::Analyzed {
                    executable: Some(compiled),
                    ..
                } = compile_in_process(&request)
                else {
                    panic!("failed to compile test pattern");
                };
                let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes)?;
                let hash = compiled.plan_hash;
                let lineage = plan.header.lineage;
                live.save_system(driver.session, lineage, request, compiled)?;
                let instance = *live
                    .core
                    .instantiate_event(
                        driver.session,
                        lineage,
                        &Default::default(),
                        false,
                        crate::lifecycle::now() as i64,
                        Some((&[event_id; 32], live.position + 1)),
                    )
                    .unwrap()
                    .instance_id
                    .as_bytes();
                live.position += 1;
                driver.ids.lock().unwrap().sent(id, instance);
                for label in crate::exec_core::principal_labels(driver.session.principal) {
                    live.core.admin_class(label).unwrap();
                }
                Ok((instance, hash))
            };
        let (provider, _) = install(live, ROW_EMBEDDED_PROVIDER, 33)?;
        let (consumer, consumer_hash) = install(live, ROW_EMBEDDED_CONSUMER, 34)?;
        assert_ne!(provider, consumer);
        let provider_plan = live.instance_plan(&driver, provider, None).unwrap();
        let consumer_plan = live.instance_plan(&driver, consumer, None).unwrap();
        let view = crate::http::root_view(&consumer_plan.plan).unwrap().0;
        let first_has_text = |first: &crate::protocol::FirstMessage, needle: &str| {
            bytes_have_text(&first.rows, needle)
                || first
                    .changes
                    .as_deref()
                    .is_some_and(|changes| bytes_have_text(changes, needle))
        };
        // 1. Both principals mount `[UI]` while PerUser `sources` is empty and see "unavailable".
        let subscribe_first = |turn: &mut Turn,
                               peer: &Arc<Peer>,
                               queue: &mut DeliveryQueue,
                               sub_id: u32|
         -> HostResult<crate::protocol::FirstMessage> {
            shared.serve(
                &mut turn.slot,
                peer,
                Request::View(
                    ClientMessage::Subscribe(SubscribeMessage {
                        sub_id,
                        request_id: sub_id,
                        space: id.to_vec(),
                        instance: consumer.to_vec(),
                        view,
                        parameters: vec![],
                        window: ViewWindow {
                            cursor: vec![],
                            count: 10,
                        },
                        held_plan_hashes: vec![],
                        positions: None,
                        include_changes: false,
                        session_values: vec![],
                    }),
                    Default::default(),
                ),
                Default::default(),
                Default::default(),
                Default::default(),
                &mut false,
            )?;
            let first = queue.try_recv()?.0;
            let ServerMessage::First(first) = ServerMessage::decode(&first)? else {
                panic!("expected ServerMessage::First");
            };
            Ok(first)
        };
        let initial = subscribe_first(&mut turn, &browser, &mut output, 1)?;
        assert!(
            first_has_text(&initial, "unavailable") && !first_has_text(&initial, "ready"),
            "expected initial empty PerUser mount to render 'unavailable'"
        );
        let other_initial = subscribe_first(&mut turn, &other, &mut other_output, 1)?;
        assert!(
            first_has_text(&other_initial, "unavailable")
                && !first_has_text(&other_initial, "ready"),
            "expected second principal's empty PerUser mount to render 'unavailable'"
        );
        // 2. Directory client connects the provider into the PerUser row collection.
        let connect_verb = *consumer_plan
            .plan
            .interface
            .verbs
            .iter()
            .find(|(_, v)| v.name.current.index_key() == b"connect")
            .unwrap()
            .0;
        use commonfabric_core_protocol::argument::{Argument, encode_arguments};
        let connect_args = encode_arguments(&[(0, Argument::Handle(provider))].into()).unwrap();
        shared.serve(
            &mut turn.slot,
            &driver,
            Request::View(
                ClientMessage::Event(crate::protocol::EventMessage {
                    space: id.to_vec(),
                    instance: consumer.to_vec(),
                    handler: connect_verb.0,
                    plan: Some(consumer_hash),
                    arguments: connect_args,
                    ..setter_message(50, "")
                }),
                Default::default(),
            ),
            Default::default(),
            Default::default(),
            Default::default(),
            &mut false,
        )?;
        let mut saw_commit = false;
        while let Ok(packet) = driver_output.try_recv() {
            let (frame, _) = FrameMessage::decode_batch(&packet.0)?;
            for outcome in &frame.outcomes {
                assert!(
                    matches!(outcome.kind, Outcome::Committed { .. }),
                    "connect failed: {:?}",
                    outcome.kind
                );
                saw_commit = true;
            }
        }
        assert!(saw_commit, "missing connect commit");
        let mut saw_ready = false;
        while let Ok(packet) = output.try_recv() {
            assert!(
                !matches!(
                    crate::protocol::ServerMessage::decode(&packet.0),
                    Ok(crate::protocol::ServerMessage::Refusal(_))
                ),
                "unexpected subscription refusal"
            );
            let (frame, _) = FrameMessage::decode_batch(&packet.0)?;
            if frame
                .deltas
                .iter()
                .any(|d| d.sub_id == 1 && bytes_have_text(&d.delta, "ready"))
            {
                saw_ready = true;
            }
        }
        assert!(
            saw_ready,
            "expected projected 'ready' status after connecting provider"
        );
        // 3. Mutate the provider and verify the browser pane receives the update live.
        let add_verb = *provider_plan
            .plan
            .interface
            .verbs
            .iter()
            .find(|(_, v)| v.name.current.index_key() == b"add")
            .unwrap()
            .0;
        let add_args =
            encode_arguments(&[(0, Argument::Text("Fresh idea".into()))].into()).unwrap();
        shared.serve(
            &mut turn.slot,
            &driver,
            Request::View(
                ClientMessage::Event(crate::protocol::EventMessage {
                    space: id.to_vec(),
                    instance: provider.to_vec(),
                    handler: add_verb.0,
                    plan: Some(provider_plan.hash.0),
                    arguments: add_args,
                    ..setter_message(51, "")
                }),
                Default::default(),
            ),
            Default::default(),
            Default::default(),
            Default::default(),
            &mut false,
        )?;
        let mut saw_add_commit = false;
        while let Ok(packet) = driver_output.try_recv() {
            let (frame, _) = FrameMessage::decode_batch(&packet.0)?;
            for outcome in &frame.outcomes {
                assert!(
                    matches!(outcome.kind, Outcome::Committed { .. }),
                    "add failed: {:?}",
                    outcome.kind
                );
                saw_add_commit = true;
            }
        }
        assert!(saw_add_commit, "missing provider add commit");
        let mut saw_fresh_idea = false;
        while let Ok(packet) = output.try_recv() {
            assert!(
                !matches!(
                    crate::protocol::ServerMessage::decode(&packet.0),
                    Ok(crate::protocol::ServerMessage::Refusal(_))
                ),
                "unexpected subscription refusal"
            );
            let (frame, _) = FrameMessage::decode_batch(&packet.0)?;
            if frame
                .deltas
                .iter()
                .any(|d| d.sub_id == 1 && bytes_have_text(&d.delta, "Fresh idea"))
            {
                saw_fresh_idea = true;
            }
        }
        assert!(
            saw_fresh_idea,
            "expected projected 'Fresh idea' when connected row-embedded provider changed"
        );
        // 4. Another principal's PerUser collection stays empty (isolated from driver's sources).
        while let Ok(packet) = other_output.try_recv() {
            let (frame, _) = FrameMessage::decode_batch(&packet.0)?;
            assert!(
                frame
                    .deltas
                    .iter()
                    .all(|d| !bytes_have_text(&d.delta, "ready")
                        && !bytes_have_text(&d.delta, "Fresh idea")),
                "other principal must not see driver's PerUser connected provider"
            );
        }
        let other_fresh = subscribe_first(&mut turn, &other, &mut other_output, 2)?;
        assert!(
            first_has_text(&other_fresh, "unavailable")
                && !first_has_text(&other_fresh, "ready")
                && !first_has_text(&other_fresh, "Fresh idea"),
            "expected other principal's fresh subscribe to remain 'unavailable'"
        );
        // 5. A reconnected browser session for the same principal receives the projected data.
        let (_reconnect_lease, mut reconnect, mut reconnect_output) = connect(&host);
        Arc::get_mut(&mut reconnect).unwrap().engine = true;
        let fresh = subscribe_first(&mut turn, &reconnect, &mut reconnect_output, 1)?;
        assert!(
            first_has_text(&fresh, "ready") && first_has_text(&fresh, "Fresh idea"),
            "expected reconnected browser session to receive projected 'ready' and 'Fresh idea'"
        );
        Ok(())
    }

    #[test]
    fn directory_delivered_member_view_grants_fetch_source_while_subscribed() -> HostResult<()> {
        use commonfabric_core_abi::source::{SourceMessage, SourceResult};
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_owner, owner, _) = connect(&host);
        let (_lease, mut reader, mut output) = connect_as(&host, AuthorityCase::Direct, 4);
        Arc::get_mut(&mut reader).unwrap().engine = true;
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &owner)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        grant_role(live, &owner, 2, &reader, Role::Reader)?;
        let (instance, _, _, hash) = install_setter(live, &owner, DIRECTORY_MEMBER_VIEW)?;
        let plan = live.instance_plan(&reader, instance, None).unwrap();
        let view = crate::http::root_view(&plan.plan).unwrap().0;
        let fetch = |turn: &mut Turn,
                     output: &mut DeliveryQueue,
                     request_id: u32|
         -> HostResult<SourceResult> {
            shared.serve(
                &mut turn.slot,
                &reader,
                Request::Source(SourceMessage::FetchSource {
                    request_id,
                    space: id.to_vec(),
                    plan_hash: hash,
                }),
                Default::default(),
                Default::default(),
                Default::default(),
                &mut false,
            )?;
            let packet = output.try_recv()?;
            let reply = SourceMessage::decode(&packet.0).ok_or("Expected source reply")?;
            let SourceMessage::SourceReply { result, .. } = reply else {
                panic!("unexpected source message: {reply:?}");
            };
            Ok(result)
        };
        assert!(matches!(
            fetch(&mut turn, &mut output, 1)?,
            SourceResult::Refused
        ));
        subscribe_preview(shared, &mut turn, &reader, &mut output, instance, view, 1)?;
        assert!(matches!(
            fetch(&mut turn, &mut output, 2)?,
            SourceResult::Found { .. }
        ));
        shared.serve(
            &mut turn.slot,
            &reader,
            Request::View(
                ClientMessage::Unsubscribe(crate::protocol::UnsubscribeMessage { sub_id: 1 }),
                Default::default(),
            ),
            Default::default(),
            Default::default(),
            Default::default(),
            &mut false,
        )?;
        assert!(matches!(
            fetch(&mut turn, &mut output, 3)?,
            SourceResult::Refused
        ));
        Ok(())
    }

    #[test]
    fn directory_delivered_member_view_supports_one_shot_reads() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, mut peer, mut output) = connect(&host);
        Arc::get_mut(&mut peer).unwrap().engine = true;
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let (instance, ..) = install_setter(live, &peer, DIRECTORY_MEMBER_VIEW)?;
        let plan = live.instance_plan(&peer, instance, None).unwrap();
        let view = crate::http::root_view(&plan.plan).unwrap().0;
        let once_request = |request_id| SubscribeMessage {
            sub_id: 1,
            request_id,
            space: id.to_vec(),
            instance: instance.to_vec(),
            view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: true,
            session_values: vec![],
        };
        for request_id in [1, 2] {
            shared.serve(
                &mut turn.slot,
                &peer,
                Request::View(
                    ClientMessage::Subscribe(once_request(request_id)),
                    crate::protocol::ReadOptions {
                        once: true,
                        ..Default::default()
                    },
                ),
                Default::default(),
                Default::default(),
                Default::default(),
                &mut false,
            )?;
            let packet = output.try_recv()?;
            let message = ServerMessage::decode(&packet.0)?;
            assert!(matches!(message, ServerMessage::First(f) if f.sub_id == 1));
            assert!(peer.subs.lock().unwrap().is_empty());
        }
        Ok(())
    }

    const NEWEST_NOTES: &str = r#"
import {handler,pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
interface Note { body: string; at: number; open: boolean }
interface State { notes: Default<Note[],[]> }
const add = handler<{body: string},State>(({body},s)=>{
    for (const at of [3,1,2,5,4]) s.notes.push({body, at, open: at !== 2});
});
export const Notes = pattern((s: PatternState<State>) => ({
    add: add(s),
    notes: s.notes.filter((n) => n.open).toSorted((a, b) => b.at - a.at),
}));
"#;

    /// A read can end at each of its statements. It then sends nothing and
    /// leaves nothing, and the next read of the view is complete.
    #[test]
    fn a_read_whose_session_left_ends_and_leaves_nothing() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, mut inbox) = connect(&host);
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let (instance, handler, view, _) = install_setter(live, &peer, NEWEST_NOTES)?;
        // The fixture wrote its rows outside the sequencer.
        turn.slot.live = None;
        turn.slot.wake(shared, id)?;
        let event = |n: u8| crate::protocol::EventMessage {
            instance: instance.to_vec(),
            handler,
            ..setter_message(n, "note")
        };
        for n in 0..6 {
            assert!(send_event(shared, &mut turn, &peer, &mut inbox, event(n))?);
        }
        let window = |count| ViewWindow {
            cursor: vec![],
            count,
        };
        let subscribe = || {
            ClientMessage::Subscribe(SubscribeMessage {
                sub_id: 1,
                request_id: 1,
                space: id.to_vec(),
                instance: instance.to_vec(),
                view,
                parameters: vec![],
                window: window(20),
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![],
            })
        };
        let serve = |turn: &mut Turn, message, once, left: Option<Left>| {
            shared.serve(
                &mut turn.slot,
                &peer,
                Request::View(
                    message,
                    crate::protocol::ReadOptions {
                        once,
                        ..Default::default()
                    },
                ),
                Default::default(),
                Default::default(),
                Admission {
                    left,
                    ..Default::default()
                },
                &mut false,
            )
        };
        // Nothing that an earlier read left in memory helps the next one.
        let wake = |turn: &mut Turn| {
            turn.slot.live = None;
            peer.subs.lock().unwrap().clear();
            turn.slot.wake(shared, id)
        };
        for once in [true, false] {
            wake(&mut turn)?;
            serve(&mut turn, subscribe(), once, None)?;
            let whole = inbox.try_recv()?.0.to_vec();
            let ServerMessage::First(first) = ServerMessage::decode(&whole)? else {
                panic!("expected a baseline")
            };
            // Each row has at least its identifier of 32 bytes.
            assert!(first.rows.len() > 20 * 32);
            for questions in 0.. {
                wake(&mut turn)?;
                let left = Left::after(questions);
                serve(&mut turn, subscribe(), once, Some(left))?;
                if let Ok(packet) = inbox.try_recv() {
                    assert_eq!(packet.0.to_vec(), whole);
                    assert!(questions > 3, "the read asked {questions} times");
                    break;
                }
                assert!(peer.subs.lock().unwrap().is_empty());
                let live = turn.slot.live.as_mut().expect("the space stays open");
                assert_eq!(live.active_subscriptions(), 0);
                serve(&mut turn, subscribe(), once, None)?;
                assert_eq!(inbox.try_recv()?.0.to_vec(), whole, "{questions} questions");
            }
        }
        // A window that does not move leaves the view as it was.
        let scroll = || {
            ClientMessage::Window(crate::protocol::WindowMessage {
                sub_id: 1,
                request_id: 2,
                window: window(24),
            })
        };
        let open = |turn: &mut Turn, inbox: &mut DeliveryQueue| -> HostResult<()> {
            wake(turn)?;
            serve(turn, subscribe(), false, None)?;
            drop(inbox.try_recv()?);
            Ok(())
        };
        open(&mut turn, &mut inbox)?;
        serve(&mut turn, scroll(), false, None)?;
        let whole = inbox.try_recv()?.0.to_vec();
        for questions in 0.. {
            open(&mut turn, &mut inbox)?;
            serve(&mut turn, scroll(), false, Some(Left::after(questions)))?;
            if let Ok(packet) = inbox.try_recv() {
                assert_eq!(packet.0.to_vec(), whole);
                break;
            }
            assert!(peer.subs.lock().unwrap().is_empty());
            let live = turn.slot.live.as_mut().expect("the space stays open");
            assert_eq!(live.active_subscriptions(), 0);
            open(&mut turn, &mut inbox)?;
            serve(&mut turn, scroll(), false, None)?;
            assert_eq!(inbox.try_recv()?.0.to_vec(), whole, "{questions} questions");
        }
        assert!(send_event(shared, &mut turn, &peer, &mut inbox, event(9))?);
        Ok(())
    }

    /// A save waits for the turn that a read holds. It commits when the
    /// session of the read leaves, and another session still gets the view.
    #[test]
    fn a_save_does_not_wait_for_a_read_that_nobody_waits_for() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, mut inbox) = connect(&host);
        let (_other_lease, other, mut other_inbox) = connect(&host);
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let (instance, handler, view, _) = install_setter(live, &peer, NEWEST_NOTES)?;
        // The fixture wrote its rows outside the sequencer.
        turn.slot.live = None;
        turn.slot.wake(shared, id)?;
        let event = |n: u8| crate::protocol::EventMessage {
            instance: instance.to_vec(),
            handler,
            ..setter_message(n, "note")
        };
        assert!(send_event(shared, &mut turn, &peer, &mut inbox, event(1))?);
        let (running, started) = std::sync::mpsc::channel();
        let left = Left::held(running);
        let request = Request::View(
            ClientMessage::Subscribe(SubscribeMessage {
                sub_id: 1,
                request_id: 1,
                space: id.to_vec(),
                instance: instance.to_vec(),
                view,
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 100,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![],
            }),
            Default::default(),
        );
        std::thread::scope(|scope| -> HostResult<()> {
            let reader = scope.spawn(|| {
                let mut turn = turn;
                shared
                    .serve(
                        &mut turn.slot,
                        &peer,
                        request,
                        Default::default(),
                        Default::default(),
                        Admission {
                            left: Some(left.clone()),
                            ..Default::default()
                        },
                        &mut false,
                    )
                    .map_err(|error| error.to_string())
            });
            started.recv()?;
            assert!(shared.available(id).is_err(), "the read holds the turn");
            left.set();
            reader.join().expect("the read ends")?;
            Ok(())
        })?;
        assert!(inbox.try_recv().is_err(), "nobody waits for an answer");
        let mut turn = shared.available(id).unwrap();
        assert!(send_event(shared, &mut turn, &peer, &mut inbox, event(2))?);
        let first = open_view(
            shared,
            &mut turn,
            &other,
            &mut other_inbox,
            instance,
            view,
            1,
        )?;
        let ServerMessage::First(first) = ServerMessage::decode(&first)? else {
            panic!("expected a baseline")
        };
        // Four rows of each event pass the filter.
        assert!(first.rows.len() > 8 * 32);
        Ok(())
    }

    const MOUNTED_EDITOR: &str = r#"
import {handler,members,pattern,UI,type PatternState,type Default,type Text} from "@commonfabric/pattern-language";
const Roster = pattern((s: PatternState<{}>) => ({[UI]:<p>{members().length}</p>}));
interface PageState { body: Default<Text,"">; title: Default<string,""> }
const rename = handler<void,PageState>((_,s)=>{s.title="Named";});
export const Page = pattern((s: PatternState<PageState>) => ({
    title:s.title, rename:rename(s), [UI]:<div><cf-code-editor $value={s.body}/><Roster/></div>
}));
"#;

    fn connect_presence(peer: &Peer) {
        use commonfabric_core_protocol::presence::PresenceLimits;
        let relay = crate::presence::dispatch::Relay::new(PresenceLimits {
            max_presence_bytes: 256,
            max_presence_rate_per_sec: 30,
            max_room_entries: 8,
            max_principal_room_entries: 2,
            presence_flush_interval_ms: 16,
        })
        .unwrap();
        relay.connect(peer.id, peer.session.principal.0);
        assert!(peer.presence.set(relay).is_ok());
    }

    #[test]
    fn leave_clears_presence_for_a_browser_with_a_row_export() -> HostResult<()> {
        use commonfabric_core_exec::space_instance::SpaceVerb;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_owner, owner, _) = connect(&host);
        let (_lease, mut peer, mut output) = connect_as(&host, AuthorityCase::Direct, 4);
        Arc::get_mut(&mut peer).unwrap().engine = true;
        connect_presence(&peer);
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, space_instance) = create_space(&directory, &owner)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        grant_role(live, &owner, 2, &peer, Role::Writer)?;
        let (instance, _, export, _) = install_setter(live, &owner, MOUNTED_EDITOR)?;
        let plan = live.instance_plan(&peer, instance, None).unwrap();
        let view = plan.plan.interface.text_editors.keys().next().unwrap().0;
        subscribe_preview(shared, &mut turn, &peer, &mut output, instance, view, 1)?;
        subscribe_preview(shared, &mut turn, &peer, &mut output, instance, export, 2)?;
        assert!(
            turn.slot.live.as_ref().unwrap().subscribers[&peer.id]
                .demands
                .contains_key(&2)
        );
        assert!(
            peer.presence_reads.lock().unwrap()[&id]
                .engine
                .contains_key(&1)
        );
        let event = crate::protocol::EventMessage {
            space: id.to_vec(),
            instance: space_instance.to_vec(),
            handler: SpaceVerbId::Leave as u32,
            arguments: SpaceVerb::Leave.arguments(),
            session_values: vec![],
            ..setter_message(54, "")
        };
        shared.serve(
            &mut turn.slot,
            &peer,
            Request::View(ClientMessage::Event(event), Default::default()),
            Default::default(),
            Default::default(),
            Default::default(),
            &mut false,
        )?;
        let (frame, ended) = FrameMessage::decode_batch(&output.try_recv()?.0)?;
        assert!(
            matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
            "{frame:?}"
        );
        assert_eq!(
            ended.iter().map(|e| e.sub_id).collect::<BTreeSet<_>>(),
            [1, 2].into()
        );
        assert!(!peer.presence_reads.lock().unwrap().contains_key(&id));
        Ok(())
    }

    #[test]
    fn refused_browser_subscriptions_leave_quota_for_a_valid_mount() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, mut peer, mut output) = connect(&host);
        let config = Arc::get_mut(&mut peer).unwrap();
        config.engine = true;
        config.limits.max_subscriptions_per_session = 2;
        config.limits.max_queue_bytes = 1024;
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let (instance, ..) = install_setter(live, &peer, MOUNTED_EDITOR)?;
        let plan = live.instance_plan(&peer, instance, None).unwrap();
        let view = plan.plan.interface.text_editors.keys().next().unwrap().0;
        for sub_id in 1..=4 {
            let oversized = sub_id % 2 == 0;
            let request = ClientMessage::Subscribe(SubscribeMessage {
                sub_id,
                request_id: sub_id,
                space: id.to_vec(),
                instance: instance.to_vec(),
                view: if oversized { view } else { u32::MAX },
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 10,
                },
                held_plan_hashes: if oversized {
                    (0..40).map(|n| [n; 32]).collect()
                } else {
                    vec![]
                },
                positions: None,
                include_changes: false,
                session_values: vec![],
            });
            shared.serve(
                &mut turn.slot,
                &peer,
                Request::View(request, Default::default()),
                Default::default(),
                Default::default(),
                Default::default(),
                &mut false,
            )?;
            let ServerMessage::Refusal(refusal) = ServerMessage::decode(&output.try_recv()?.0)?
            else {
                panic!()
            };
            assert_eq!(matches!(refusal.reason, Refusal::Busy { .. }), oversized);
            assert!(peer.subs.lock().unwrap().is_empty());
        }
        subscribe_preview(shared, &mut turn, &peer, &mut output, instance, view, 5)
    }

    fn check_editor_stream(source: &str) -> HostResult<()> {
        use commonfabric_core_abi::collaborative::{
            Action, Delivery, Editor, Request as Control, Update,
        };
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, mut peer, mut output) = connect(&host);
        Arc::get_mut(&mut peer).unwrap().engine = true;
        use commonfabric_core_protocol::presence::{Channel, Owner};
        connect_presence(&peer);
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let (instance, ..) = install_setter(live, &peer, source)?;
        let plan = live.instance_plan(&peer, instance, None).unwrap();
        let (&view, holes) = plan.plan.interface.text_editors.first_key_value().unwrap();
        let editor = Editor {
            sub_id: 1,
            view: view.0,
            hole: holes.first_key_value().unwrap().0.0,
        };
        subscribe_preview(shared, &mut turn, &peer, &mut output, instance, view.0, 1)?;
        let has_caret = || {
            peer.presence_reads
                .lock()
                .unwrap()
                .get(&id)
                .and_then(|reads| reads.engine.get(&1))
                .is_some_and(|rooms| {
                    rooms.keys().any(|r| {
                        r.channel == Channel::Caret && r.owner == Owner::Instance(instance)
                    })
                })
        };
        assert!(has_caret(), "editor did not receive a caret grant");
        let mut request = |editor, action| -> HostResult<Update> {
            shared.serve(
                &mut turn.slot,
                &peer,
                Request::Editor(Control { editor, action }),
                Default::default(),
                Default::default(),
                Default::default(),
                &mut false,
            )?;
            Ok(Delivery::decode(&output.try_recv()?.0).unwrap().update)
        };
        assert_eq!(
            request(editor, Action::Snapshot)?,
            Update::Snapshot {
                version: 0,
                value: vec![]
            }
        );
        assert!(matches!(
            request(editor, Action::Join)?,
            Update::Presence { admitted: true, .. }
        ));
        assert_eq!(
            request(
                Editor {
                    sub_id: 2,
                    ..editor
                },
                Action::Snapshot
            )?,
            Update::Closed
        );
        use commonfabric_core_abi::collaborative::{EDIT, Submission};
        let change = commonfabric_core_ir::collaborative::Change {
            from: 0,
            to: 0,
            insert: "hello".encode_utf16().collect(),
        };
        let message = crate::protocol::EventMessage {
            space: id.to_vec(),
            instance: instance.to_vec(),
            handler: EDIT,
            plan: Some(plan.hash.0),
            session_values: vec![],
            arguments: Submission {
                editor,
                base: 0,
                changes: vec![change.clone()],
            }
            .encode()
            .unwrap(),
            ..setter_message(42, "")
        };
        let mut wrong = message.clone();
        wrong.instance = vec![0; 32];
        wrong.client_event_id = vec![43; 32];
        let mut edit = None;
        for (event, valid) in [(wrong, false), (message.clone(), true)] {
            shared.serve(
                &mut turn.slot,
                &peer,
                Request::View(ClientMessage::Event(event), Default::default()),
                Default::default(),
                Default::default(),
                Default::default(),
                &mut false,
            )?;
            let mut outcome = None;
            while let Ok(packet) = output.try_recv() {
                if let Some(delivery) = Delivery::decode(&packet.0) {
                    assert!(valid);
                    assert!(edit.replace(delivery.update).is_none());
                } else {
                    let (frame, _) = FrameMessage::decode_batch(&packet.0)?;
                    for o in frame.outcomes {
                        assert!(outcome.replace(o.kind).is_none());
                    }
                }
            }
            if valid {
                assert!(
                    matches!(outcome, Some(Outcome::Committed { .. })),
                    "{outcome:?}"
                );
            } else {
                assert!(
                    matches!(outcome, Some(Outcome::Refused { .. })),
                    "{outcome:?}"
                );
            }
        }
        assert!(has_caret(), "editor lost its caret grant after an edit");
        assert_eq!(
            edit.unwrap(),
            Update::Edit {
                version: 1,
                changes: vec![change],
                event: Some(message.client_event_id),
            }
        );
        Ok(())
    }

    fn preview_arguments(value: &str) -> Vec<u8> {
        commonfabric_core_abi::space::arguments(
            &[(0, crate::protocol::call::Value::text(&value.into()))].into(),
        )
        .unwrap()
    }

    fn with_two_preview_writers(
        check: impl FnOnce(
            &Shared,
            SpaceId,
            &Arc<Peer>,
            &Arc<Peer>,
            &mut DeliveryQueue,
            Opening,
        ) -> HostResult<()>,
    ) -> HostResult<()> {
        with_live_previews(1, |shared, id, viewer, output, opening| {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, writer, mut replies) = connect_as(&host, AuthorityCase::Direct, 4);
            let mut turn = shared.available(id).unwrap();
            grant_role(
                turn.slot.live.as_mut().unwrap(),
                viewer,
                2,
                &writer,
                Role::Writer,
            )?;
            let view = turn.slot.live.as_ref().unwrap().subscribers[&viewer.id].demands[&1].view;
            subscribe_preview(
                shared,
                &mut turn,
                &writer,
                &mut replies,
                opening.target.instance,
                view,
                1,
            )?;
            drop(turn);
            check(shared, id, viewer, &writer, output, opening)
        })
    }

    #[test]
    fn preview_removal_releases_all_edits_by_a_departing_writer() -> HostResult<()> {
        with_two_preview_writers(|shared, id, _, writer, output, mut opening| {
            let total = shared.preview_bytes.available_permits();
            for (burst, value) in [(7, "one"), (8, "two")] {
                opening.burst_id = [burst; 16];
                shared
                    .micro(
                        shared.available(id).unwrap(),
                        writer,
                        &opening,
                        &preview_arguments(value),
                    )
                    .unwrap();
                let (_, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
                assert_eq!(changes[0].kind, LiveKind::Provisional);
            }
            assert!(shared.preview_bytes.available_permits() < total);
            shared.serve(
                &mut shared.available(id).unwrap().slot,
                writer,
                Request::View(
                    ClientMessage::Unsubscribe(crate::protocol::UnsubscribeMessage { sub_id: 1 }),
                    Default::default(),
                ),
                Default::default(),
                Default::default(),
                Default::default(),
                &mut false,
            )?;
            assert_eq!(shared.preview_bytes.available_permits(), total);
            let (_, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
            assert_eq!(changes.len(), 1);
            assert_eq!(
                (changes[0].kind, changes[0].revision),
                (LiveKind::Reverted, 3)
            );
            assert!(output.try_recv().is_err());
            Ok(())
        })
    }

    #[test]
    fn preview_revisions_advance_after_budget_recovery() -> HostResult<()> {
        with_live_previews(1, |shared, id, writer, output, opening| {
            let mut step = |value: &str| -> HostResult<_> {
                shared
                    .micro(
                        shared.available(id).unwrap(),
                        writer,
                        &opening,
                        &preview_arguments(value),
                    )
                    .unwrap();
                let (_, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
                assert_eq!(changes.len(), 1);
                Ok((changes[0].kind, changes[0].revision))
            };
            assert_eq!(step("first")?, (LiveKind::Provisional, 1));
            let budget = &shared.preview_bytes;
            let occupied = budget
                .try_acquire_many(budget.available_permits() as u32)
                .unwrap();
            assert_eq!(step("too large")?, (LiveKind::Reverted, 2));
            drop(occupied);
            assert_eq!(step("next")?, (LiveKind::Provisional, 3));
            Ok(())
        })
    }

    fn preview_step(
        shared: &Shared,
        writer: &Arc<Peer>,
        opening: &Opening,
        value: &str,
        output: &mut DeliveryQueue,
    ) -> HostResult<Vec<u8>> {
        shared
            .micro(
                shared.available(opening.space_digest).unwrap(),
                writer,
                opening,
                &preview_arguments(value),
            )
            .unwrap();
        let (_, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
        assert_eq!(changes[0].kind, LiveKind::Provisional);
        Ok(changes[0].delta.clone())
    }

    #[test]
    fn membership_demotion_immediately_reverts_the_writers_preview() -> HostResult<()> {
        with_two_preview_writers(|shared, id, owner, writer, output, opening| {
            let total = shared.preview_bytes.available_permits();
            preview_step(shared, writer, &opening, "draft", output)?;
            let mut turn = shared.available(id).unwrap();
            let live = turn.slot.live.as_mut().unwrap();
            grant_role(live, owner, 2, writer, Role::Reader)?;
            live.release(None, true, None, Publication::Space)?;
            let (frame, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
            assert!(frame.deltas.is_empty());
            assert_eq!(changes.len(), 1);
            assert_eq!(
                (changes[0].kind, changes[0].revision),
                (LiveKind::Reverted, 2)
            );
            assert_eq!(shared.preview_bytes.available_permits(), total);
            Ok(())
        })
    }

    #[test]
    fn membership_refresh_preserves_the_surviving_preview_on_disconnect() -> HostResult<()> {
        with_two_preview_writers(|shared, id, owner, writer, output, opening| {
            let first = preview_step(shared, owner, &opening, "first", output)?;
            assert_ne!(
                preview_step(shared, writer, &opening, "cover", output)?,
                first
            );
            let mut turn = shared.available(id).unwrap();
            let live = turn.slot.live.as_mut().unwrap();
            grant_role(live, owner, 2, writer, Role::Owner)?;
            live.release(None, true, None, Publication::Space)?;
            assert!(output.try_recv().is_err());
            live.remove_subscriber(writer.id);
            let (frame, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
            assert!(frame.deltas.is_empty());
            assert_eq!(changes.len(), 1);
            assert_eq!(
                (changes[0].kind, changes[0].revision),
                (LiveKind::Provisional, 3)
            );
            assert_eq!(changes[0].delta, first);
            Ok(())
        })
    }

    #[test]
    fn durable_write_changes_only_the_preview_of_a_conditional_output() -> HostResult<()> {
        use commonfabric_core_protocol::payload::{Edit, decode_projection};
        use commonfabric_core_store::schema::Value;

        let source = r#"
import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
type State = {title: Default<string, "Room">, body: Default<string, "">};
const save = handler<{value:string},State>(({value},s)=>{s.title=value;});
const updateBody = handler<{value:string},State>(({value},s)=>{s.body=value;});
export default pattern((s: PatternState<State>)=>({
  save:save(s), updateBody:updateBody(s), note:s.title === "Room" ? "Room" : s.title + s.body
}));
"#;
        with_preview_source(1, source, |shared, id, viewer, output, mut opening| {
            let instance = opening.target.instance;
            let turn = shared.available(id).unwrap();
            let live = turn.slot.live.as_ref().unwrap();
            let plan = live.instance_plan(viewer, instance, None).unwrap().plan;
            let verb = |name: &str| {
                plan.interface
                    .verbs
                    .iter()
                    .find(|(_, v)| v.name.current.index_key() == name.as_bytes())
                    .unwrap()
                    .0
                    .0
            };
            opening.target.handler = verb("save");
            let mut event = shared
                .micro(turn, viewer, &opening, &preview_arguments("Hall"))
                .unwrap();
            let (_, first) = FrameMessage::decode_live(&output.try_recv()?.0)?;
            assert_eq!(first[0].kind, LiveKind::Provisional);

            event.handler = verb("updateBody");
            event.arguments = preview_arguments("way");
            event.client_event_id = vec![8; 32];
            let mut turn = shared.available(id).unwrap();
            turn.slot.update(|live| {
                let effects = live.application.effects.clone();
                let (mut live, outcome, publication) =
                    live.application_event(viewer, &event, &shared.policy, &effects, None)?;
                assert!(publication.is_some(), "{outcome:?}");
                live.release(None, true, None, publication.unwrap())?;
                Ok(live)
            })?;
            let (frame, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
            assert!(frame.deltas.is_empty());
            assert_eq!(changes.len(), 1);
            assert_eq!(
                (changes[0].kind, changes[0].revision),
                (LiveKind::Provisional, 2)
            );
            assert_eq!(changes[0].positions, first[0].positions);
            let edits = decode_projection(&changes[0].delta, true).unwrap();
            assert!(edits.values().flatten().any(|edit| matches!(edit,
                Edit::Update { fields, .. } if fields.values().flatten()
                    .any(|field| field.value == Some(Value::text(&"Hallway".into())))
            )));
            Ok(())
        })
    }

    #[test]
    fn preview_revalidation_reveals_the_surviving_setter_on_unchanged_rows() -> HostResult<()> {
        with_two_preview_writers(|shared, id, viewer, writer, output, opening| {
            let first = preview_step(shared, viewer, &opening, "first", output)?;
            let remaining = shared.preview_bytes.available_permits();
            assert_ne!(
                preview_step(shared, writer, &opening, "cover", output)?,
                first
            );
            *writer.ids.lock().unwrap() = Default::default();
            let mut turn = shared.available(id).unwrap();
            turn.slot
                .live
                .as_mut()
                .unwrap()
                .publish_response(opening.target.instance)?;
            let (frame, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
            assert!(frame.deltas.is_empty());
            assert_eq!(changes.len(), 1);
            assert_eq!(
                (changes[0].kind, changes[0].revision),
                (LiveKind::Provisional, 3)
            );
            assert_eq!(changes[0].delta, first);
            assert_eq!(shared.preview_bytes.available_permits(), remaining);
            Ok(())
        })
    }

    #[test]
    fn preview_revalidation_reverts_an_unauthorized_setter_on_unchanged_rows() -> HostResult<()> {
        with_live_previews(1, |shared, id, writer, output, opening| {
            let total = shared.preview_bytes.available_permits();
            let event = shared
                .micro(
                    shared.available(id).unwrap(),
                    writer,
                    &opening,
                    &preview_arguments("draft"),
                )
                .unwrap();
            let (_, first) = FrameMessage::decode_live(&output.try_recv()?.0)?;
            assert_eq!(first[0].kind, LiveKind::Provisional);
            *writer.ids.lock().unwrap() = Default::default();
            let mut turn = shared.available(id).unwrap();
            let live = turn.slot.live.as_mut().unwrap();
            assert!(
                live.speculative_setter(writer, &event, &shared.policy)
                    .is_none()
            );
            live.publish_response(opening.target.instance)?;
            let (frame, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
            assert!(frame.deltas.is_empty());
            assert_eq!(changes.len(), 1);
            assert_eq!(changes[0].kind, LiveKind::Reverted);
            assert_eq!(changes[0].positions, first[0].positions);
            assert_eq!(shared.preview_bytes.available_permits(), total);
            Ok(())
        })
    }

    #[test]
    fn preview_budget_bounds_overlapping_bursts_across_subscriptions() -> HostResult<()> {
        with_live_previews(2, |shared, id, writer, output, mut opening| {
            let budget = &shared.preview_bytes;
            let total = budget.available_permits();
            let snapshot = {
                let turn = shared.available(id).unwrap();
                let live = turn.slot.live.as_ref().unwrap();
                let read = live.subscribers[&writer.id].demands[&1]
                    .application
                    .as_ref()
                    .unwrap();
                let _base = read.preview(live, writer).unwrap();
                total - budget.available_permits()
            };
            assert!(snapshot >= 12 * 1024, "large sibling missing from snapshot");
            // One base and two argument/replacement pairs fit. A second
            // copy of the unchanged sibling would exhaust the budget.
            let limit = snapshot + 10 * 1024;
            let _occupied = budget.try_acquire_many((total - limit) as u32).unwrap();
            let mut previous = limit;
            for burst in [7, 8] {
                opening.burst_id = [burst; 16];
                let args = preview_arguments(&burst.to_string().repeat(1024));
                shared
                    .micro(shared.available(id).unwrap(), writer, &opening, &args)
                    .unwrap();
                let (_, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
                assert_eq!(changes.len(), 1);
                assert_eq!(
                    (changes[0].sub_id, changes[0].kind),
                    (1, LiveKind::Provisional)
                );
                let remaining = budget.available_permits();
                let base = if burst == 7 { snapshot } else { 0 };
                assert!(previous - remaining >= base + args.len() + 1024);
                previous = remaining;
                let turn = shared.available(id).unwrap();
                let demands = &turn.slot.live.as_ref().unwrap().subscribers[&writer.id].demands;
                assert!(demands[&2].application.as_ref().unwrap().overlay.is_none());
            }
            // The argument alone fits beside a fresh snapshot. Its decoded
            // replacement does not, so neither subscription can keep it.
            opening.burst_id = [9; 16];
            let args = preview_arguments(&"x".repeat(6 * 1024));
            shared
                .micro(shared.available(id).unwrap(), writer, &opening, &args)
                .unwrap();
            let (_, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
            assert_eq!(changes.len(), 1);
            assert_eq!(
                (changes[0].sub_id, changes[0].kind),
                (1, LiveKind::Reverted)
            );
            assert_eq!(budget.available_permits(), limit);
            Ok(())
        })
    }

    #[test]
    fn preview_budget_failure_reverts_an_unchanged_publication() -> HostResult<()> {
        with_live_previews(1, |shared, id, writer, output, opening| {
            shared
                .micro(
                    shared.available(id).unwrap(),
                    writer,
                    &opening,
                    &preview_arguments("draft"),
                )
                .unwrap();
            let (_, first) = FrameMessage::decode_live(&output.try_recv()?.0)?;
            assert_eq!(first[0].kind, LiveKind::Provisional);
            // Make reacquisition fail even after refresh returns the old permits.
            shared.preview_bytes.close();
            let mut turn = shared.available(id).unwrap();
            let live = turn.slot.live.as_mut().unwrap();
            live.publish_response(opening.target.instance)?;
            let (frame, changes) = FrameMessage::decode_live(&output.try_recv()?.0)?;
            assert!(frame.deltas.is_empty());
            assert_eq!(changes.len(), 1);
            let revert = &changes[0];
            assert_eq!((revert.sub_id, revert.kind), (1, LiveKind::Reverted));
            assert_eq!(revert.positions, first[0].positions);
            assert!(revert.revision > first[0].revision);
            assert!(revert.delta.is_empty());
            assert!(
                live.subscribers[&writer.id].demands[&1]
                    .application
                    .as_ref()
                    .unwrap()
                    .overlay
                    .is_none()
            );
            assert_eq!(shared.preview_bytes.available_permits(), 16 * 1024 * 1024);
            live.publish_response(opening.target.instance)?;
            assert!(output.try_recv().is_err());
            Ok(())
        })
    }

    #[tokio::test]
    async fn surviving_preview_invalidates_when_a_direct_reader_loses_delegated_access()
    -> HostResult<()> {
        with_preview(|host, live, owner, request, setter, expiry| {
            let (_issuer, issuer, _) = connect_as(host, AuthorityCase::Direct, 5);
            let (_viewer, viewer, _) =
                connect_as(host, AuthorityCase::ReadsFor(5, live.core.space_id()), 4);
            grant_role(live, owner, 2, &issuer, Role::Reader)?;
            grant_role(live, owner, 2, &viewer, Role::Reader)?;
            assert_eq!(viewer.reader(live), Some(issuer.session.principal));
            assert_eq!(viewer.read_access(live), Some(Role::Reader));
            let demand = preview_demand(live, &viewer, request);
            let base = demand
                .application
                .as_ref()
                .unwrap()
                .preview(live, &viewer)
                .unwrap();
            let render = |live: &Live| base.render(live, &viewer, &demand, 1, &[&setter], expiry);
            assert!(render(live).is_some());
            let position = live.core.membership_position();
            live.core.invoke(
                &crate::plans::ReviewCrypto,
                issuer.session,
                &[88; 32],
                commonfabric_core_exec::space_instance::SpaceVerb::Leave,
                None,
                crate::lifecycle::now() as i64,
            )?;
            assert!(live.core.membership_position() > position);
            assert_eq!(viewer.reader(live), None);
            assert_eq!(viewer.read_access(live), Some(Role::Reader));
            assert!(render(live).is_none());
            grant_role(live, owner, 2, &issuer, Role::Reader)?;
            assert_eq!(viewer.reader(live), Some(issuer.session.principal));
            assert!(render(live).is_none());
            Ok(())
        })
    }

    fn with_preview(
        check: impl FnOnce(
            &Deployment,
            &mut Live,
            &Peer,
            &SubscribeMessage,
            super::super::application::Setter,
            u64,
        ) -> HostResult<()>,
    ) -> HostResult<()> {
        use commonfabric_core_store::{
            TimestampSecs,
            schema::{RelationKey, Value},
        };

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let mut turn = directory.shared.available(id).unwrap();
        turn.slot.wake(&directory.shared, id)?;
        let mut live = turn.slot.live.take().unwrap();
        let (instance, handler, view, hash) = install_setter(
            &mut live,
            &peer,
            r#"
import {pattern, handler, type PatternState, type Default} from "@commonfabric/pattern-language";
type State = {title: Default<string, "Room">, items: Default<{text:string}[], []>};
const save = handler<{value:string},State>(({value},s)=>{s.title=value;});
export default pattern((s: PatternState<State>)=>({save:save(s),note:s.title + String(s.items.length)}));
"#,
        )?;
        let event = crate::protocol::EventMessage {
            space: id.to_vec(),
            instance: instance.to_vec(),
            handler,
            client_event_id: vec![42; 32],
            plan: Some(hash),
            created_at_ms: crate::lifecycle::now() as f64,
            arguments: commonfabric_core_abi::space::arguments(
                &[(0, Value::text(&"Survivor".into()))].into(),
            )
            .unwrap(),
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
        };
        peer.ids.lock().unwrap().sent(id, instance);
        let setter = live
            .speculative_setter(&peer, &event, &directory.shared.policy)
            .unwrap();
        let plan = live.instance_plan(&peer, instance, None).unwrap().plan;
        let singleton = setter.relation;
        let (&relation, def) = plan
            .relations
            .iter()
            .find(|(r, _)| **r != singleton)
            .unwrap();
        let key = RelationKey {
            lineage: plan.header.lineage,
            relation,
        };
        let (mut store, resume) = live.core.pause_rows()?;
        let expiry = crate::lifecycle::now() / 1000 + 60;
        let mut row = crate::exec_core::empty([45; 32], instance, 0, &store.indexes(key)?);
        row.occurrence = Some(1u64.to_be_bytes().to_vec());
        row.expiry = Some(TimestampSecs(expiry as i64));
        row.fields.insert(
            def.fields.first_key_value().unwrap().0.0,
            Value::Text(vec![b'x'; 256 * 1024]),
        );
        store.write(|w| {
            w.upsert(key, &row)?;
            row.id = [46; 32];
            row.expiry = Some(TimestampSecs(1));
            row.occurrence = Some(2u64.to_be_bytes().to_vec());
            w.upsert(key, &row)
        })?;
        live.core = resume(store)?;
        // The fixture wrote the rows outside the sequencer.
        live.with_space_engine(|engine| engine.open_directory(live.core.store(), id))?;
        let request = SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: id.to_vec(),
            instance: instance.to_vec(),
            view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        };
        check(&host, &mut live, &peer, &request, setter, expiry)
    }

    pub(in crate::directory) fn grant_role(
        live: &mut Live,
        owner: &Peer,
        seed: u8,
        recipient: &Peer,
        role: Role,
    ) -> HostResult<()> {
        use commonfabric_core_exec::space_instance::SpaceVerb;
        let subject = Subject::Principal(recipient.session.principal);
        administer(live, owner, seed, SpaceVerb::Grant(subject, role))
    }

    /// Runs a verb of the space with the review that its owner signs.
    pub(in crate::directory) fn administer(
        live: &mut Live,
        owner: &Peer,
        seed: u8,
        verb: commonfabric_core_exec::space_instance::SpaceVerb<'_>,
    ) -> HostResult<()> {
        use commonfabric_core_exec::space_instance::{
            Review, ReviewEvidence, ReviewSurface, space_review_signing_bytes,
        };
        let space_id = live.core.space_id();
        let time = crate::lifecycle::now() as i64;
        let issued = live
            .core
            .reviews()
            .issue_nonce(
                space_id,
                verb.id(),
                owner.session.principal,
                false,
                time,
                1000,
            )
            .unwrap();
        let review = Review {
            space_id,
            verb_id: verb.id(),
            args_digest: verb.args_digest(),
            nonce: issued.nonce,
            gesture_time_ms: time,
            surface: ReviewSurface::Terminal,
        };
        let signer = SigningKey::from_seed(&[seed; 32]);
        let proof = ReviewEvidence {
            review,
            key: signer.public_key().to_vec(),
            signature: signer
                .try_sign_cose(&space_review_signing_bytes(&review))
                .unwrap()
                .to_vec(),
        };
        let outcome = live.core.invoke(
            &crate::plans::ReviewCrypto,
            owner.session,
            &issued.nonce,
            verb,
            Some(&proof),
            time,
        )?;
        assert!(
            matches!(outcome.disposition, call::Disposition::Committed { .. }),
            "{outcome:?}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn branch_outcome_rechecks_the_instance_after_the_snapshot() -> HostResult<()> {
        check_branch_outcome(BranchChange::RemoveInstance).await
    }

    #[tokio::test]
    async fn branch_outcome_releases_the_value_only_through_its_label_deadline() -> HostResult<()> {
        check_branch_outcome(BranchChange::Timed).await
    }

    #[tokio::test]
    async fn branch_outcome_survives_owner_demotion_before_the_snapshot() -> HostResult<()> {
        check_branch_outcome(BranchChange::Demote).await
    }

    #[tokio::test]
    async fn branch_outcome_retries_after_discard_before_the_snapshot() -> HostResult<()> {
        check_branch_outcome(BranchChange::Discard).await
    }

    #[tokio::test]
    async fn branch_outcome_hides_private_removal_misses_after_trimming() -> HostResult<()> {
        check_branch_outcome(BranchChange::Trim).await
    }

    #[tokio::test]
    async fn branch_outcome_finishes_under_continuous_unrelated_writes() -> HostResult<()> {
        check_branch_outcome(BranchChange::UnrelatedWrites).await
    }

    /// The turn that finds old history leaves it alone, so that its caller does not
    /// wait. The space loses the history when nobody uses it.
    #[tokio::test]
    async fn old_history_goes_after_the_turn_that_finds_it() -> HostResult<()> {
        use commonfabric_core_store::log::history_floor;

        const DAY_MS: i64 = 24 * 60 * 60 * 1000;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_first, owner, _output) = connect(&host);
        let (_second, other, _output) = connect_as(&host, AuthorityCase::Direct, 4);
        let root = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(root.path(), policy)?;
        let (id, _) = create_space(&directory, &owner)?;
        let shared = &directory.shared;
        let trims = shared.observe_trims();
        let positions = |live: &Live| {
            let store = live.core.store();
            store.read(|s| Ok((history_floor(s)?.max(1), s.image_positions()?.batch)))
        };

        let mut turn = shared.turn(id).await.unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        for role in [Role::Reader, Role::Writer, Role::Reader, Role::Writer] {
            grant_role(live, &owner, 2, &other, role)?;
        }
        let (floor, head) = positions(live)?;
        assert!(head > floor, "{floor} {head}");
        assert!(!live.application.has_old_history());
        live.application.trim_time = Some(crate::lifecycle::now() as i64 + 2 * DAY_MS);
        assert!(live.application.has_old_history());
        grant_role(live, &owner, 2, &other, Role::Reader)?;
        assert_eq!(positions(live)?, (floor, head + 1));
        drop(turn);

        while trims
            .recv_timeout(std::time::Duration::from_secs(30))?
            .is_some()
        {}
        let turn = shared.turn(id).await.unwrap();
        let live = turn.slot.live.as_ref().unwrap();
        assert_eq!(positions(live)?, (head + 1, head + 1));
        assert!(!live.application.has_old_history());
        Ok(())
    }

    /// A trim that cannot go on leaves the space alone for a minute and then comes
    /// again, also if nobody uses the space.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_trim_that_cannot_go_on_comes_again_after_a_minute() -> HostResult<()> {
        use super::super::create::TRIM_RETRY;
        use commonfabric_core_store::log::history_floor;
        use std::time::{Duration, Instant};

        #[derive(Clone, Copy, Debug, PartialEq)]
        enum Hindrance {
            Branch,
            Checkpoint,
            Gate,
        }
        const DAY_MS: i64 = 24 * 60 * 60 * 1000;
        for hindrance in [Hindrance::Branch, Hindrance::Checkpoint, Hindrance::Gate] {
            let (_dir, directory, gate, id, name) = watched().await?;
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_first, owner, _output) = connect(&host);
            let (_second, other, _output) = connect_as(&host, AuthorityCase::Direct, 4);
            let shared = &directory.shared;
            let trims = shared.observe_trims();
            let floor = |live: &Live| live.core.store().read(|s| Ok(history_floor(s)?.max(1)));

            let mut turn = shared.turn(id).await.unwrap();
            turn.slot.wake(shared, id)?;
            let live = turn.slot.live.as_mut().unwrap();
            for role in [Role::Reader, Role::Writer] {
                grant_role(live, &owner, 2, &other, role)?;
            }
            let first = floor(live)?;
            let kept = live.core.store().read(|s| Ok(s.image_positions()?.batch))?;
            assert!(kept > first);
            if hindrance == Hindrance::Branch {
                live.core.branch(owner.session, kept).unwrap();
            }
            for role in [Role::Reader, Role::Writer] {
                grant_role(live, &owner, 2, &other, role)?;
            }
            let old = Some(crate::lifecycle::now() as i64 + 2 * DAY_MS);
            let mut reader = live.core.store().reader()?;
            reader.set_checkpoint_timeout_for_test(Duration::ZERO);
            let asked = Instant::now();
            // A trim can also end because its time is up.
            let wait = || loop {
                let wait = trims.recv_timeout(Duration::from_secs(30)).unwrap();
                if wait != Some(Duration::ZERO) {
                    break wait;
                }
            };
            let wait = match hindrance {
                Hindrance::Checkpoint => reader.read(|_| {
                    turn.slot
                        .update(|mut live| {
                            let (mut store, resume) = live.core.pause_rows()?;
                            store.fill_wal_for_test()?;
                            live.core = resume(store)?;
                            live.application.trim_time = old;
                            Ok(live)
                        })
                        .unwrap();
                    drop(turn);
                    Ok(wait())
                })?,
                _ => {
                    live.application.trim_time = old;
                    if hindrance == Hindrance::Gate {
                        gate.table.seal(&name);
                    }
                    drop(turn);
                    let wait = wait();
                    gate.table.open(&name, 2);
                    wait
                }
            };
            assert_eq!(wait, Some(TRIM_RETRY), "{hindrance:?}");
            assert!(!shared.fenced(id), "{hindrance:?}");
            let next = shared.trim_asked(id);
            assert!(next.is_some_and(|at| at >= asked + TRIM_RETRY));
            let turn = shared.turn(id).await.unwrap();
            let live = turn.slot.live.as_ref().unwrap();
            let expected = if hindrance == Hindrance::Branch {
                kept
            } else {
                first
            };
            assert_eq!(floor(live)?, expected, "{hindrance:?}");
        }
        Ok(())
    }

    /// Old history does not add to the work of a press on a page.
    #[tokio::test]
    async fn a_press_beside_old_history_writes_only_its_own_change() -> HostResult<()> {
        let add = (false, 1, 1);
        // The directory projects a page that reads another instance. It stores
        // nothing for a press that changes only the session.
        let profile = r#"profile?:Wish<InstanceRef<{displayName:string}>,"space","profile">;"#;
        let work = presses_beside_old_history(profile, "<i>{s.profile?.displayName}</i>").await?;
        let look = (true, 0, 0);
        assert_eq!(work, [look, add, look, add]);
        // The queue stores the outcome of each event.
        let work = presses_beside_old_history("", "").await?;
        let look = (true, 1, 1);
        assert_eq!(work, [look, add, look, add]);
        Ok(())
    }

    /// Presses "Look" and "Add" in turn on a page with the given field and
    /// content. Returns whether each press was "Look", its transactions and its
    /// syncs.
    async fn presses_beside_old_history(
        field: &str,
        content: &str,
    ) -> HostResult<Vec<(bool, u64, u64)>> {
        use commonfabric_core_abi::Core;
        use commonfabric_core_exec::{
            Datum, Value,
            client::{Event, TabValues, Target, session_key, views::REFRESH},
        };
        use commonfabric_core_ir::plan::{FieldId, HandlerId, PlanHash, RelationId};
        const DAY_MS: i64 = 24 * 60 * 60 * 1000;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, mut owner, mut output) = connect(&host);
        Arc::get_mut(&mut owner).unwrap().engine = true;
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,UI,type PatternState,type Default,type InstanceRef,type PerSession,type Wish} from "@commonfabric/pattern-language";
interface State {FIELD total:Default<number,0>; open:PerSession<Default<boolean,false>>}
const look=handler<void,Pick<State,"open">>((_,s)=>{s.open=!s.open;});
const add=handler<void,Pick<State,"total">>((_,s)=>{s.total=s.total+1;});
export const Tally=pattern((s:PatternState<State>)=>({[UI]:<main>
  <button onClick={look(s)}>Look</button>
  <button onClick={add(s)}>Add</button>
  {s.open ? <p>{s.total}</p> : null}CONTENT
</main>}));"#;
        let code = &code.replace("FIELD", field).replace("CONTENT", content);
        let space = RuleSpace::install(&directory, &owner, code, |_| {}).await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let serve = |turn: &mut Turn, message| {
            shared.serve(
                &mut turn.slot,
                &owner,
                Request::View(message, Default::default()),
                Options::default(),
                Default::default(),
                Default::default(),
                &mut false,
            )
        };
        let page = SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: space.id.to_vec(),
            instance: space.instance.to_vec(),
            view: space.lock.views.active["entry#Tally.[UI]"],
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![0; 4],
        };
        serve(&mut turn, ClientMessage::Subscribe(page))?;
        while output.try_recv().is_ok() {}

        // The browser handles a press on "Look" itself, and tells the server the
        // new value of the session.
        let relation = space.lock.relations.active["entry#Tally/PerSession"];
        let open = FieldId(space.lock.fields[&relation].active["open"]);
        let actor = owner.session.principal.0;
        let partition = u32::from_le_bytes(actor[..4].try_into()?).max(1);
        let session = session_key(space.instance, RelationId(relation), partition);
        let press = |n: u8, look: bool| {
            let public = commonfabric_core_kernel::LabelDictionary::new().public();
            let value = Datum::new(Value::Bool(n % 4 == 2), public);
            let event = Event {
                subscription: 1,
                id: vec![n; 32],
                space: space.id.to_vec(),
                instance: space.instance.to_vec(),
                plan: PlanHash(space.hash),
                handler: if look {
                    REFRESH
                } else {
                    HandlerId(space.lock.handlers.active["entry#add"])
                },
                target: look.then_some(Target::Refresh),
                causes: Default::default(),
                session_values: TabValues {
                    fields: look
                        .then(|| ((session.clone(), open), value))
                        .into_iter()
                        .collect(),
                    ..Default::default()
                },
                created_at: crate::lifecycle::now() as f64,
                owning_row: None,
                arguments: Default::default(),
                dependencies: vec![],
            };
            ClientMessage::decode(&Core::encode_event(&event).unwrap()).unwrap()
        };
        let mut work = vec![];
        // The first press of a person can add what later ones find.
        for n in 1..=5 {
            let look = n % 2 == 0;
            let live = turn.slot.live.as_mut().unwrap();
            live.application.trim_time = Some(crate::lifecycle::now() as i64 + 2 * DAY_MS);
            assert!(live.application.has_old_history());
            live.core.store().take_work();
            serve(&mut turn, press(n, look))?;
            let done = turn.slot.live.as_ref().unwrap().core.store().take_work();
            let mut outcomes = vec![];
            while let Ok(sent) = output.try_recv() {
                outcomes.extend(FrameMessage::decode_batch(&sent.0)?.0.outcomes);
            }
            assert!(
                matches!(outcomes.as_slice(), [outcome] if matches!(outcome.kind, Outcome::Committed { .. })),
                "{n}: {outcomes:?}"
            );
            work.push((look, done.transactions, done.syncs));
        }
        work.remove(0);
        Ok(work)
    }

    enum BranchChange {
        UnrelatedWrites,
        Timed,
        RemoveInstance,
        Demote,
        Discard,
        Trim,
    }

    async fn check_branch_outcome(change: BranchChange) -> HostResult<()> {
        use crate::protocol::{EventMessage, SettledState};
        use commonfabric_core_protocol::outcome_query::{OutcomeQuery, branch_target};
        use std::task::{Context, Wake, Waker};

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, owner, _) = connect(&host);
        let (_other_lease, other, _) = connect_as(&host, AuthorityCase::Direct, 4);
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, space_instance) = create_space(&directory, &owner)?;
        let shared = &directory.shared;
        let pool = crate::http::lookup_pool()?;
        let mut turn = shared.turn(id).await.unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let (instance, handler, _, hash) = install_title(live, &owner)?;
        let trim = matches!(change, BranchChange::Trim);
        grant_role(
            live,
            &owner,
            2,
            &other,
            if trim { Role::Reader } else { Role::Owner },
        )?;
        let base = live.core.store().read(|s| Ok(s.image_positions()?.batch))?;
        let branch = live.core.branch(owner.session, base).unwrap();
        let query = |target| OutcomeQuery {
            request_id: 1,
            space_id: id,
            client_event_id: [42; 32],
            target,
        };
        if trim {
            for _ in 0..3 {
                live.core.retain_outcomes(i64::MAX, 0)?;
            }
            drop(turn);
            let remove = EventMessage::target_for(space_instance, SpaceVerbId::Remove as u32, None);
            let mut states = vec![];
            for id in [branch + 1, branch] {
                let q = query(branch_target(remove, id));
                let mut admission = Admission::default();
                let mut turn = directory
                    .outcome_turn(&pool, &other, &q, &mut admission, None)
                    .await?;
                let key = Retry {
                    principal: other.session.principal.0,
                    target: q.target,
                    event: q.client_event_id,
                };
                states.push(turn.slot.live.as_mut().unwrap().lookup(
                    key,
                    &other,
                    admission.branch_outcome.map(|b| *b),
                )?);
            }
            assert!(
                matches!(states[0], SettledState::NotRecorded { trimmed_before_ms } if trimmed_before_ms > 0),
                "{states:?}"
            );
            assert_eq!(states[0], states[1]);
            return Ok(());
        }

        let q = query(branch_target(
            EventMessage::target_for(instance, handler, None),
            branch,
        ));
        use commonfabric_core_store::{
            events::EventTarget,
            log::EventOutcome,
            schema::Value,
            sequencer::{EventOverlay, QueuedEvent},
        };
        let event = QueuedEvent {
            ingress: live.core.branch_ingress(owner.session.principal)?,
            principal: owner.session.principal.0,
            target: EventTarget {
                instance,
                handler,
                owning_row: None,
            }
            .encode(),
            retry_key: Some(q.client_event_id.to_vec()),
            plan_hash: hash,
            arguments: vec![],
            evidence: None,
            admitted_at_ms: crate::lifecycle::now() as i64,
            random_seed: [0; 32],
        };
        let deadline = crate::lifecycle::now() / 1000 + 60;
        let receipt = call::Outcome {
            observation: matches!(change, BranchChange::Timed).then(|| {
                Box::new(call::ObservationLabel {
                    id: 0,
                    label: commonfabric_core_kernel::Label {
                        confidentiality: vec![vec![commonfabric_core_kernel::Atom::Expires(
                            deadline,
                        )]],
                        ..Default::default()
                    },
                })
            }),
            generation: live.generation,
            event: Some(q.client_event_id.to_vec()),
            request: None,
            disposition: call::Disposition::Committed {
                positions: call::Positions {
                    space: 1,
                    user: None,
                },
                result: call::Shown::Value(Value::Int(77)),
                minted: vec![],
            },
        };
        live.core
            .branch_event(
                owner.session,
                branch,
                event,
                EventOverlay::new(EventOutcome::Invocation {
                    applied: true,
                    receipt: Box::new(receipt),
                }),
            )
            .unwrap();
        drop(turn);

        // Hold the reader until the lookup yields its first turn. The
        // worker wakes its caller when the snapshot has closed.
        struct Finished(tokio::sync::Notify);
        impl Wake for Finished {
            fn wake(self: Arc<Self>) {
                self.0.notify_one();
            }
        }
        let finished = Arc::new(Finished(Default::default()));
        let waker = Waker::from(finished.clone());
        let mut admission = Admission::default();
        let mut lookup = Box::pin(directory.outcome_turn(&pool, &owner, &q, &mut admission, None));
        let mut held = {
            let readers = shared.readers(id).unwrap();
            let _guard = readers.lock().unwrap();
            assert!(
                lookup
                    .as_mut()
                    .poll(&mut Context::from_waker(&waker))
                    .is_pending()
            );
            let mut held = shared.available(id).unwrap();
            let live = held.slot.live.as_mut().unwrap();
            match change {
                BranchChange::Demote => grant_role(live, &other, 4, &owner, Role::Reader)?,
                BranchChange::Discard => live.core.discard_branch(owner.session, branch).unwrap(),
                _ => {}
            }
            held
        };
        if matches!(change, BranchChange::RemoveInstance) {
            tokio::time::timeout(std::time::Duration::from_secs(10), finished.0.notified()).await?;
            held.slot
                .live
                .as_mut()
                .unwrap()
                .core
                .remove(
                    owner.session,
                    commonfabric_core_ir::identity::Id::from_bytes(instance),
                    crate::lifecycle::now() as i64,
                )
                .unwrap();
        }
        let mut turn = if matches!(change, BranchChange::UnrelatedWrites) {
            // Commit a fresh nonce after every off-turn snapshot. A lookup
            // requiring a quiet space would keep yielding to this writer.
            let mut writes = 0;
            loop {
                tokio::time::timeout(std::time::Duration::from_secs(10), finished.0.notified())
                    .await?;
                held.slot
                    .live
                    .as_mut()
                    .unwrap()
                    .core
                    .reviews()
                    .issue_nonce(
                        id,
                        SpaceVerbId::Grant,
                        owner.session.principal,
                        false,
                        crate::lifecycle::now() as i64,
                        1000,
                    )
                    .unwrap();
                writes += 1;
                drop(held);
                if let std::task::Poll::Ready(result) =
                    lookup.as_mut().poll(&mut Context::from_waker(&waker))
                {
                    drop(lookup);
                    break result?;
                }
                assert!(writes < 4, "unrelated writes starved the lookup");
                let Ok(next) = shared.available(id) else {
                    break lookup.await?;
                };
                held = next;
            }
        } else {
            drop(held);
            lookup.await?
        };
        if matches!(change, BranchChange::Timed) {
            let Some(super::super::receipts::BranchOutcome::Application { valid, .. }) =
                admission.branch_outcome.as_deref()
            else {
                panic!("Expected a checked application receipt");
            };
            assert!(valid.contains(&deadline));
            assert!(!valid.contains(&(deadline + 1)));
        }
        let key = Retry {
            principal: owner.session.principal.0,
            target: q.target,
            event: q.client_event_id,
        };
        let state = turn.slot.live.as_mut().unwrap().lookup(
            key,
            &owner,
            admission.branch_outcome.map(|b| *b),
        )?;
        if matches!(change, BranchChange::Timed | BranchChange::UnrelatedWrites) {
            assert!(
                matches!(
                    state,
                    SettledState::Found(call::Outcome {
                        disposition: call::Disposition::Committed {
                            result: call::Shown::Value(Value::Int(77)),
                            ..
                        },
                        ..
                    })
                ),
                "{state:?}"
            );
        } else if matches!(change, BranchChange::Discard) {
            assert!(
                matches!(state, SettledState::NotRecorded { .. }),
                "{state:?}"
            );
        } else {
            assert!(
                matches!(
                    state,
                    SettledState::Found(call::Outcome {
                        disposition: call::Disposition::Undisclosed,
                        ..
                    })
                ),
                "{state:?}"
            );
        }
        Ok(())
    }

    #[tokio::test]
    async fn branch_lookup_yields_the_space_to_expiration_during_maintenance() -> HostResult<()> {
        use crate::{http::socket::during_lookup, lifecycle::burst::Bursts};
        use commonfabric_core_client::burst::Setter;
        use commonfabric_core_protocol::interaction::Target;
        use futures_util::{future::maybe_done, poll};
        use std::time::Duration;

        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (lease, mut writer, mut output) = connect(&host);
        Arc::get_mut(&mut writer).unwrap().verified.live_edits = true;
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &writer)?;
        let shared = &directory.shared;
        let pool = crate::http::lookup_pool()?;
        let mut turn = shared.turn(id).await.unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let (instance, handler, view, hash) = install_title(live, &writer)?;
        let base = live.core.store().read(|s| Ok(s.image_positions()?.batch))?;
        let branch = live.core.branch(writer.session, base).unwrap();
        let reader = live.core.store().reader()?;
        shared.serve(
            &mut turn.slot,
            &writer,
            Request::View(
                ClientMessage::Subscribe(SubscribeMessage {
                    sub_id: 1,
                    request_id: 1,
                    space: id.to_vec(),
                    instance: instance.to_vec(),
                    view,
                    parameters: vec![],
                    window: ViewWindow {
                        cursor: vec![],
                        count: 10,
                    },
                    held_plan_hashes: vec![],
                    positions: None,
                    include_changes: false,
                    session_values: vec![],
                }),
                Default::default(),
            ),
            Default::default(),
            Default::default(),
            Default::default(),
            &mut false,
        )?;
        let first = ServerMessage::decode(&output.try_recv()?.0)?;
        assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
        let key = SigningKey::from_seed(&[2; 32]);
        let session = lease.interaction.clone();
        let opened = tokio::time::Instant::now();
        let deadline = opened
            + Duration::from_millis(session.welcome.as_ref().unwrap().seal_deadline_ms.into());
        let mut setter = Setter::new(
            session.clone(),
            SigningKey::from_seed(&[3; 32]).public_key(),
            Target {
                instance,
                handler,
                owning_row: None,
            },
            hash,
        )?;
        let args = commonfabric_core_abi::space::arguments(
            &[(0, crate::protocol::call::Value::text(&"Preview".into()))].into(),
        )
        .unwrap();
        let now = crate::lifecycle::now();
        setter.edit(&key, now, [7; 16], 0, 1, args.clone())?;
        setter.settled([7; 16]);
        let micro = setter.edit(&key, now + 1, [8; 16], 0, 2, args)?;
        let mut bursts = Bursts::default();
        let mut event = None;
        bursts
            .micro(&session, &micro[0], opened, |open, step| {
                event = shared.micro(turn, &writer, open, step);
                Ok(())
            })
            .unwrap();
        let event = event.expect("accepted preview");
        let change = |bytes: &[u8]| FrameMessage::decode_live(bytes).unwrap().1[0].kind;
        assert_eq!(change(&output.try_recv()?.0), LiveKind::Provisional);

        let (blocked, waiting) = tokio::sync::oneshot::channel();
        let (paused, ready) = tokio::sync::oneshot::channel();
        let (resume, wait) = std::sync::mpsc::channel();
        let limit = Duration::from_secs(10);
        let maintenance = std::thread::spawn(move || {
            reader.pause_reads_for_test(
                move || {
                    let _ = blocked.send(());
                },
                || {
                    paused.send(()).unwrap();
                    wait.recv_timeout(limit).unwrap();
                },
            )
        });
        ready.await?;
        // Queue the lookup first, then expire the burst and queue cleanup
        // behind it before releasing the space to either waiter.
        let held = shared.turn(id).await.unwrap();
        let mut lookup = Box::pin(directory.branch_recorded(&pool, &writer, branch, &event));
        assert!(poll!(&mut lookup).is_pending());
        let expired = bursts.drop_due(Some(deadline));
        let mut pending = Some(maybe_done(lookup));
        {
            let mut cleanup = Box::pin(during_lookup(
                &mut pending,
                shared.clear_micro(id, &writer, expired[0].burst_id),
            ));
            assert!(poll!(&mut cleanup).is_pending());
            drop(held);
            tokio::time::timeout(limit, cleanup).await?;
        }
        tokio::time::timeout(limit, waiting).await??;
        assert_eq!(change(&output.try_recv()?.0), LiveKind::Reverted);
        resume.send(())?;
        let mut lookup = std::pin::Pin::new(pending.as_mut().unwrap());
        tokio::time::timeout(limit, lookup.as_mut()).await?;
        assert!(!lookup.take_output().unwrap()?);
        maintenance.join().unwrap()?;
        Ok(())
    }

    #[tokio::test]
    async fn duplicate_branch_installation_skips_compiler_admission() -> HostResult<()> {
        use commonfabric_core_abi::{
            administration::Condition,
            source::{LockMode, SaveResult, SourceBundle, SourceMessage},
        };
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let image = super::super::branch::Image::fork(live, peer.session.principal).unwrap();
        let base = live.core.store().read(|s| s.image_positions())?.batch;
        let branch = live
            .core
            .fork(
                peer.session,
                base,
                crate::persistence::encode(&image)?,
                crate::lifecycle::now() as i64,
            )
            .unwrap();
        let request = Request::Source(SourceMessage::SavePattern {
            request_id: 1,
            space: id.to_vec(),
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [(
                    "main.tsx".into(),
                    r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
                export const Draft=pattern((s:PatternState<{}>)=>({title:"Draft"}));"#
                        .into(),
                )]
                .into(),
                lock: None,
            },
            lock_mode: LockMode::Init,
            expected_plan_hash: None,
        });
        let options = Options {
            branch: Some(branch),
            condition: Some(Condition::First),
            client_event_id: Some(vec![73; 32]),
            ..Default::default()
        };
        let pool = crate::compile::CompilePool::new(crate::compile::CompileConfig {
            mode: crate::compile::CompileMode::InProcess,
            ..Default::default()
        })?;
        let work = shared
            .prepare_source(turn, &peer, &request, &options)?
            .expect("new installation");
        let compiled = work.finish(&pool, &peer).await;
        let Request::Source(message) = &request else {
            unreachable!()
        };
        let save = |compiled| -> HostResult<_> {
            let mut turn = shared.available(id).unwrap();
            Ok(turn
                .slot
                .live
                .as_mut()
                .unwrap()
                .source_request(&peer, message, &options, compiled)?
                .0
                .unwrap())
        };
        let first = save(compiled)?;
        assert!(matches!(
            SourceMessage::decode(&first),
            Some(SourceMessage::SavePatternResult {
                result: SaveResult::Accepted { .. },
                ..
            })
        ));
        assert!(
            shared
                .prepare_source(shared.available(id).unwrap(), &peer, &request, &options)?
                .is_none()
        );
        // Only the first rehearsal includes a schema change report.
        // The durable installation supplies both the accepted result and outcome.
        assert_eq!(
            SourceMessage::decode(&first),
            SourceMessage::decode(&save(Default::default())?)
        );
        Ok(())
    }

    /// The stored source shows which request or search has which number in a lock
    /// that numbers them by their order (PLAN-12).
    #[tokio::test]
    async fn a_save_names_the_requests_that_the_stored_lock_numbers() -> HostResult<()> {
        use commonfabric_core_abi::{
            administration::Condition,
            source::{LockMode, SaveResult, SourceBundle, SourceMessage},
        };
        use commonfabric_core_compiler as compiler;
        use compiler::PlanLock;
        const FIRST: &str = "const first = once(send, {text: \"one\"});";
        const SECOND: &str = "const second = once(send, {text: \"two\"});";
        const SEARCH: &str = "/const:found/searchText:items";
        let source = |requests: &str, shown: &str| {
            format!(
                r#"import {{handler, once, pattern, searchText, type Default, type PatternState}} from "@commonfabric/pattern-language";
interface Item {{title: string}}
type State = {{log: Default<string, "">; items: Default<Item[], []>}};
const say = handler<{{text: string}}, State>(({{text}}, s) => {{ s.log = text; }});
export default pattern((s: PatternState<State>) => {{
  const send = say(s);
  const found = searchText(s.items, s.log, {{fields: (row) => [row.title]}}).map((hit) => hit.row.title);
  {requests}
  return {{send, found, shown: {shown}}};
}});"#
            )
        };
        let modules = |source: &str| [("main.tsx".to_owned(), source.to_owned())].into();
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(6),
                ..Default::default()
            },
        )?;
        let shared = &directory.shared;
        let pool = crate::compile::CompilePool::new(crate::compile::CompileConfig {
            mode: crate::compile::CompileMode::InProcess,
            per_minute: 100,
            ..Default::default()
        })?;
        let seed = std::cell::Cell::new(3);
        let new_space = || create_seeded(&directory, &peer, seed.replace(seed.get() + 1));
        // Installs the plan of `source` in a new space with a lock that has
        // numbers. The space stores the source `stored`.
        let install_with = |source: &str, stored: &str| -> HostResult<_> {
            let mut initial = compiler::CompileRequest {
                entry: "main.tsx".into(),
                modules: modules(source),
                lock: None,
                edits: Default::default(),
                lock_mode: compiler::LockMode::Init,
                limits: Default::default(),
            };
            let compiler::CompileResponse::Analyzed {
                executable: Some(mut compiled),
                ..
            } = compiler::compile_in_process(&initial)
            else {
                panic!("the fixture compiles")
            };
            let named = compiled.updated_lock.to_json().unwrap();
            let numbered = PlanLock::parse(
                &named
                    .replace("/const:first/once:say", "/request/0")
                    .replace("/const:second/once:say", "/request/1")
                    .replace(SEARCH, "/searchText/0")
                    .replace("/const:one/searchText:items", "/searchText/1")
                    .replace("/const:two/searchText:items", "/searchText/2"),
            )
            .unwrap();
            assert!(numbered.numbers_sites());
            compiled.updated_lock = numbered.clone();
            let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes).unwrap();
            let (id, _) = new_space()?;
            let mut turn = shared.available(id).unwrap();
            turn.slot.wake(shared, id)?;
            let live = turn.slot.live.as_mut().unwrap();
            let hash = compiled.plan_hash;
            initial.modules = modules(stored);
            live.save_system(peer.session, plan.header.lineage, initial, compiled)?;
            Ok((id, numbered, hash))
        };
        let install = |source: &str| install_with(source, source);

        // Returns the lock that the compiler gives, or the rule that it cites.
        // With `keep`, the space also stores the source.
        let request_id = std::cell::Cell::new(0);
        let send = async |(id, lock, hash): &(SpaceId, PlanLock, [u8; 32]),
                          branch: Option<u64>,
                          source: &str,
                          lock_mode,
                          first: bool,
                          keep: bool|
               -> HostResult<(Result<PlanLock, String>, Option<SaveResult>)> {
            request_id.set(request_id.get() + 1);
            let message = SourceMessage::SavePattern {
                request_id: request_id.get(),
                space: id.to_vec(),
                bundle: SourceBundle {
                    entry: "main.tsx".into(),
                    modules: modules(source),
                    lock: Some(lock.to_json().unwrap().into_bytes()),
                },
                lock_mode,
                expected_plan_hash: first.then_some(*hash),
            };
            let request = Request::Source(message.clone());
            let mut turn = shared.available(*id).unwrap();
            turn.slot.wake(shared, *id)?;
            let live = turn.slot.live.as_ref().unwrap();
            let lineage = commonfabric_core_ir::plan::LineageId(
                crate::auth::decode_hex(&lock.lineage).unwrap(),
            );
            let revision = if let Some(branch) = branch {
                let view = live.branch(&peer, branch).unwrap();
                let image = super::super::branch::Image::load(live, view).unwrap();
                image.version(lineage).map(|v| v.revision)
            } else {
                let versions = live.core.lineages(peer.session.principal).unwrap();
                let version = versions.into_iter().find(|v| v.lineage == lineage);
                version.map(|v| v.revision)
            };
            let options = Options {
                condition: Some(if first {
                    Condition::First
                } else {
                    Condition::ExpectedRevision(revision.unwrap_or_default())
                }),
                branch,
                check: !keep,
                ..Default::default()
            };
            let work = shared
                .prepare_source(turn, &peer, &request, &options)?
                .expect("a save to compile");
            let compiled = work.finish(&pool, &peer).await;
            let lock = match &compiled.save {
                Some(Ok((
                    _,
                    compiler::CompileResponse::Analyzed {
                        executable: Some(plan),
                        ..
                    },
                ))) => Ok(plan.updated_lock.clone()),
                Some(Ok((_, compiler::CompileResponse::Rejected(d)))) => Err(d[0].rule.clone()),
                other => panic!("{other:?}"),
            };
            if !keep {
                return Ok((lock, None));
            }
            let mut turn = shared.available(*id).unwrap();
            let live = turn.slot.live.as_mut().unwrap();
            let (reply, _) = live.source_request(&peer, &message, &options, compiled)?;
            let Some(SourceMessage::SavePatternResult { result, .. }) =
                SourceMessage::decode(&reply.unwrap())
            else {
                panic!("a save has a result")
            };
            Ok((lock, Some(result)))
        };
        let check = async |space: &_, branch, source: &str, lock_mode| -> HostResult<_> {
            Ok(send(space, branch, source, lock_mode, false, false)
                .await?
                .0)
        };
        let keep = async |space: &_, branch, source: &str| -> HostResult<_> {
            let (lock, result) = send(space, branch, source, LockMode::Update, false, true).await?;
            let result = result.unwrap();
            assert!(matches!(result, SaveResult::Accepted { .. }), "{result:?}");
            Ok(lock.unwrap())
        };
        let refused = Err("PLAN-11".to_owned());

        let both = source(
            &format!("{FIRST}{SECOND}"),
            "first.pending || second.pending",
        );
        let swapped = source(
            &format!("{SECOND}{FIRST}"),
            "first.pending || second.pending",
        );
        let second = source(SECOND, "second.pending");
        let space = install(&both)?;
        let numbered = Ok(space.1.clone());
        let mut turn = shared.available(space.0).unwrap();
        let live = turn.slot.live.as_mut().unwrap();
        let image = super::super::branch::Image::fork(live, peer.session.principal).unwrap();
        let image = crate::persistence::encode(&image)?;
        let base = live.core.store().read(|s| s.image_positions())?.batch;
        let now = crate::lifecycle::now() as i64;
        let branch = Some(live.core.fork(peer.session, base, image, now).unwrap());
        drop(turn);

        // The lock can stay as it is while each number stands for the same
        // request, also after an edit.
        let edited = source(
            &format!("{FIRST}{SECOND}"),
            "first.pending && second.pending",
        );
        for (source, expected) in [
            (&both, &numbered),
            (&edited, &numbered),
            (&swapped, &refused),
        ] {
            assert_eq!(
                &check(&space, None, source, LockMode::Check).await?,
                expected
            );
        }

        // Another space does not have the source of this lock.
        let (other, _) = new_space()?;
        let other = (other, space.1.clone(), space.2);
        for lock_mode in [LockMode::Check, LockMode::Update] {
            assert_eq!(check(&other, None, &both, lock_mode).await?, refused);
        }
        // A room starts with the source, the lock and the plan of another space.
        // A space that has the pattern does not start it again.
        let (_, room) = send(&space, None, &both, LockMode::Check, true, true).await?;
        assert_eq!(room, Some(SaveResult::Refused));
        let (_, room) = send(&other, None, &swapped, LockMode::Check, true, true).await?;
        assert!(
            matches!(room, Some(SaveResult::Mismatch { .. })),
            "{room:?}"
        );
        let (lock, room) = send(&other, None, &both, LockMode::Check, true, true).await?;
        assert!(
            matches!(room, Some(SaveResult::Accepted { .. })),
            "{room:?}"
        );
        assert_eq!(lock, numbered);

        // The only request of a source does not continue another one that the
        // stored source has, also if the save leaves the lock as it is.
        let single = install(&source(FIRST, "first.pending"))?;
        for lock_mode in [LockMode::Check, LockMode::Update] {
            assert_eq!(check(&single, None, &second, lock_mode).await?, refused);
        }
        let edited_single = source(FIRST, "!first.pending");
        let same = check(&single, None, &edited_single, LockMode::Check).await?;
        assert_eq!(same.as_ref(), Ok(&single.1));

        // Two searches of a stored source can have one name. They keep their
        // numbers while nobody edits the source: when it is saved as it is,
        // when another space starts it, and when the server compiles it again.
        // The author of an edit then has to give them constants.
        let search = |n| {
            format!(
                "searchText(s.items, s.log, {{fields: (row) => [row.title]}}).slice(0, {n}).length"
            )
        };
        let [one, two] = [1, 2].map(search);
        let constants = format!("const one = {one}; const two = {two};");
        let alike = source("", &format!("{one} + {two}"));
        let (id, lock, _) = install_with(&source(&constants, "one + two"), &alike)?;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_ref().unwrap();
        let lineage = crate::auth::decode_hex(&lock.lineage).unwrap();
        let lineage = commonfabric_core_ir::plan::LineageId(lineage);
        let (_, stored) = live.core.source(peer.session.principal, lineage).unwrap();
        drop(turn);
        let again = compiler::compile_in_process(&crate::source::stored_request(&stored).unwrap());
        let compiler::CompileResponse::Analyzed {
            executable: Some(again),
            ..
        } = again
        else {
            panic!("{again:?}")
        };
        assert_eq!(again.updated_lock, lock);
        let hash = commonfabric_core_ir::plan::PlanHash(again.plan_hash);
        let version = crate::source::compiled_plan(&pool, peer.session.principal, &stored, hash);
        assert!(version.await.unwrap().is_some());
        let space_of_two = (id, lock.clone(), again.plan_hash);
        let same = check(&space_of_two, None, &alike, LockMode::Check).await?;
        assert_eq!(same.as_ref(), Ok(&lock));
        let room = (new_space()?.0, lock.clone(), again.plan_hash);
        let (started, result) = send(&room, None, &alike, LockMode::Check, true, true).await?;
        assert!(
            matches!(result, Some(SaveResult::Accepted { .. })),
            "{result:?}"
        );
        assert_eq!(started.as_ref(), Ok(&lock));
        let other_order = source("", &format!("{two} + {one}"));
        for lock_mode in [LockMode::Check, LockMode::Update] {
            assert_eq!(
                check(&space_of_two, None, &other_order, lock_mode).await?,
                Err("PLAN-12".to_owned())
            );
        }

        // A stored source that does not compile shows no names, so the author
        // decides, also about a single request.
        let unnamed = install_with(&edited_single, "export default 1;")?;
        for lock_mode in [LockMode::Check, LockMode::Update] {
            assert_eq!(
                check(&unnamed, None, &edited_single, lock_mode).await?,
                refused
            );
        }

        let named = |updated: &PlanLock| {
            let old = &space.1.relations.active;
            let new = &updated.relations.active;
            let name = "entry#default/const:second/once:say";
            assert_eq!(new[name], old["entry#default/request/1"]);
            let removed = old["entry#default/request/0"];
            assert!(updated.relations.retired.contains(&removed));
            let site =
                |lock: &PlanLock, name| lock.derived_sites.active[&format!("entry#default{name}")];
            assert_eq!(site(updated, SEARCH), site(&space.1, "/searchText/0"));
            assert!(!updated.numbers_sites());
        };
        named(&keep(&space, None, &second).await?);

        // A lock from before that save takes the names from the source that is
        // stored now, so the removed request does not come back by its number.
        named(
            &check(&space, None, &second, LockMode::Update)
                .await?
                .unwrap(),
        );
        assert_eq!(check(&space, None, &both, LockMode::Update).await?, refused);

        // The branch still has the source that it was forked with, and then its
        // own.
        for source in [&both, &edited] {
            assert_eq!(
                check(&space, branch, source, LockMode::Check).await?,
                numbered
            );
        }
        named(&keep(&space, branch, &second).await?);
        assert_eq!(
            check(&space, branch, &both, LockMode::Update).await?,
            refused
        );

        // A merge compiles a source that a branch saved with such a lock.
        let bundle = commonfabric_core_ir::bundle::SourceBundle {
            entry: "main.tsx".into(),
            modules: modules(&both),
            lock: Some(space.1.to_json().unwrap().into_bytes()),
            debug_hash: None,
        };
        let merge = super::super::source::Work::Merge(1, vec![(bundle, None)]);
        let mut replays = merge.finish(&pool, &peer).await.replays;
        let (_, replay) = replays.pop_first().unwrap();
        let Ok((_, compiler::CompileResponse::Analyzed { executable, .. })) = replay else {
            panic!("the source of a branch compiles")
        };
        assert_eq!(executable.unwrap().updated_lock, space.1);
        Ok(())
    }

    pub(in crate::directory) fn setter_message(
        n: u8,
        value: &str,
    ) -> crate::protocol::EventMessage {
        use commonfabric_core_protocol::argument::{Argument, encode_arguments};
        crate::protocol::EventMessage {
            space: vec![3; 32],
            instance: vec![4; 32],
            handler: 1,
            client_event_id: vec![n; 32],
            plan: None,
            created_at_ms: crate::lifecycle::now() as f64,
            arguments: encode_arguments(&[(0, Argument::Text(value.into()))].into()).unwrap(),
            evidence: None,
            session_values: vec![0; 4],
            owning_row: None,
            dependencies: vec![],
        }
    }

    pub(in crate::directory) fn attach_signature(peer: &Peer, m: &crate::protocol::EventMessage) {
        use crate::lifecycle::interaction::{Evidence, InvocationProof};
        *peer.verified.invocation.lock().unwrap() = Some(Evidence::Event(
            Box::new(m.clone()),
            InvocationProof {
                ui_dispatch: false,
                export: false,
                signature: vec![m.client_event_id[0]; commonfabric_core_identity::SIGNATURE_LEN],
                seal: false,
                paired: None,
                render_deadline: None,
            },
        ));
    }

    /// CLIENT-90. The check of the evidence refuses such a session by itself,
    /// also where an earlier rule refuses the call.
    #[tokio::test]
    async fn a_session_that_acts_for_a_person_confirms_no_decision() -> HostResult<()> {
        use crate::directory::{gesture::verify_gesture, system};
        use commonfabric_core_exec::cfc;
        use commonfabric_core_kernel::{LabelDictionary, trusted::Refusal};
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let policy = super::super::CreationPolicy::default();
        let plan = system::PROPOSALS.hash();
        let handler = system::PROPOSALS.verb("approve");
        let surface = policy.surface(plan, handler, None).unwrap();
        let mut event = setter_message(1, "proposal");
        event.handler = handler;
        event.plan = Some(plan.0);
        event.evidence = Some(vec![1]);
        let root = tempfile::tempdir()?;
        let store = Store::open(root.path().join("space.sqlite"))?;
        for (case, expected) in [
            (AuthorityCase::Direct, Refusal::Binding),
            (AuthorityCase::Delegate, Refusal::Session),
        ] {
            let (_lease, peer, _output) = connect_writer(&host, case);
            let mut session = cfc::Session::authenticated(
                "".into(),
                LabelDictionary::new().public(),
                cfc::Access::default().clearances(0, Default::default()).0,
                vec![],
                vec![],
                0,
            );
            let refused = verify_gesture(
                &mut store.reader()?,
                &peer,
                &event,
                Some(&surface),
                &mut session,
                None,
                None,
            );
            assert_eq!(refused.err(), Some(expected));
        }
        Ok(())
    }

    #[test]
    fn only_one_committed_ui_event_releases_deltas_without_a_tick() -> HostResult<()> {
        use crate::lifecycle::interaction::Evidence;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, mut peer, _output) = connect(&host);
        let mut event = setter_message(1, "hello");
        event.plan = Some([5; 32]);
        let mut batch = frame();
        batch.deltas.push(SubscriptionDelta {
            sub_id: 1,
            request_id: None,
            positions: crate::protocol::Positions {
                space: 1,
                user: None,
            },
            delta: vec![],
        });
        let waits = |p: &Peer, f: &FrameMessage| {
            p.wait_for_tick(f, p.verified.delivery_origin(&event, true))
        };
        attach_signature(&peer, &event);
        assert!(peer.wait_for_tick(&batch, DeliveryOrigin::Gesture));
        Arc::get_mut(&mut peer).unwrap().engine = true;
        assert!(waits(&peer, &batch));
        peer.verified.mark_ui_dispatch(&event);
        assert!(!waits(&peer, &batch));
        let mut wrong = event.clone();
        wrong.space[0] += 1;
        assert!(peer.wait_for_tick(&batch, peer.verified.delivery_origin(&wrong, true)));
        wrong = event.clone();
        wrong.client_event_id[0] += 1;
        assert!(peer.wait_for_tick(&batch, peer.verified.delivery_origin(&wrong, true)));
        assert!(peer.wait_for_tick(&batch, peer.verified.delivery_origin(&event, false)));
        assert!(!peer.wait_for_tick(&frame(), DeliveryOrigin::Other));

        let change = |export, seal, render_deadline| {
            let mut guard = peer.verified.invocation.lock().unwrap();
            let Some(Evidence::Event(_, proof)) = guard.as_mut() else {
                unreachable!()
            };
            proof.export = export;
            proof.seal = seal;
            proof.render_deadline = render_deadline;
        };
        change(true, false, None);
        assert!(waits(&peer, &batch));
        change(false, true, None);
        assert!(waits(&peer, &batch));
        let mut refresh = event.clone();
        refresh.handler = commonfabric_core_exec::client::views::REFRESH.0;
        refresh.arguments.clear();
        attach_signature(&peer, &refresh);
        peer.verified.mark_ui_dispatch(&refresh);
        assert!(crate::exec_core::is_refresh(&refresh));
        assert!(!waits(&peer, &batch));
        let mut event = event.clone();
        event.evidence = Some(vec![1]);
        attach_signature(&peer, &event);
        peer.verified.mark_ui_dispatch(&event);
        assert!(waits(&peer, &batch));
        change(false, false, Some(1234));
        assert!(!waits(&peer, &batch));
        peer.verified.invocation.lock().unwrap().take();
        assert!(waits(&peer, &batch));
        Ok(())
    }

    #[test]
    fn pending_queue_charges_the_matching_detached_signature() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let mut lane = Pending::default();
        let message = setter_message(1, "hello");
        let unsigned = lane.charge(&peer, &message).unwrap();
        attach_signature(&peer, &message);
        let signed = unsigned + commonfabric_core_identity::SIGNATURE_LEN;
        lane.bytes = peer.limits.max_queue_bytes - signed;
        assert_eq!(lane.charge(&peer, &message), Some(signed));
        lane.bytes += 1;
        assert_eq!(lane.charge(&peer, &message), None);
        assert_eq!(
            lane.charge(&peer, &setter_message(2, "hello")),
            Some(unsigned)
        );
        Ok(())
    }

    #[test]
    fn directory_group_splits_before_the_last_signed_setter() -> HostResult<()> {
        use crate::lifecycle::now;
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let source = r#"
import { pattern, handler, type PatternState, type Default, type PerSpace } from "@commonfabric/pattern-language";
type State = {title: PerSpace<Default<string, "Room">>};
const save = handler<{value:string},State>(({value},s)=>{s.title=value;});
export default pattern((s: PatternState<State>)=>({save:save(s),title:s.title}));
"#;
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compile_in_process(&request)
        else {
            panic!()
        };
        let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes)?;
        let lineage = plan.header.lineage;
        let handler = plan.interface.verbs.first_key_value().unwrap().0.0;
        let hash = compiled.plan_hash;
        let actor = peer.session;
        live.save_system(actor, lineage, request, compiled)?;
        let app = live
            .core
            .instantiate_event(
                actor,
                lineage,
                &Default::default(),
                false,
                now() as i64,
                Some((&[33; 32], live.position + 1)),
            )
            .unwrap();
        let instance = app.instance_id.as_bytes().to_vec();
        for label in crate::exec_core::principal_labels(actor.principal) {
            live.core.admin_class(label).unwrap();
        }
        let message = |peer: &Peer, n, value: &str| {
            peer.ids
                .lock()
                .unwrap()
                .sent(id, *app.instance_id.as_bytes());
            crate::protocol::EventMessage {
                space: id.to_vec(),
                instance: instance.clone(),
                handler,
                plan: Some(hash),
                ..setter_message(n, value)
            }
        };
        let single = |live: Live, peer: &Peer, m: &crate::protocol::EventMessage| {
            let effects = live.application.effects.clone();
            let (live, outcome, _) =
                live.application_event(peer, m, &shared.policy, &effects, None)?;
            assert!(
                matches!(&outcome, Some(Outcome::Receipt(r)) if matches!(r.disposition, crate::protocol::Disposition::Committed{..})),
                "{outcome:?}"
            );
            Ok(live)
        };
        turn.slot
            .update(|live| single(live, &peer, &message(&peer, 1, "warm")))?;
        // Six encoded values leave 1 KiB each for framing, less than one signature.
        let limit = commonfabric_core_store::sequencer::BatchLimits::default().max_bytes;
        let sessions = (0..6).map(|_| connect(&host)).collect::<Vec<_>>();
        let committed = |outcome: &Outcome| matches!(outcome, Outcome::Receipt(r) if matches!(r.disposition, crate::protocol::Disposition::Committed { .. }));
        let value = "a".repeat(limit / 12 - 512);
        for (first_id, signed) in [(2, false), (8, true)] {
            let messages = sessions
                .iter()
                .enumerate()
                .map(|(i, (_, peer, _))| {
                    let m = message(peer, first_id + i as u8, &value);
                    if signed {
                        attach_signature(peer, &m);
                    }
                    m
                })
                .collect::<Vec<_>>();
            let calls = sessions
                .iter()
                .zip(&messages)
                .map(|((_, peer, _), m)| (peer.as_ref(), m))
                .collect::<Vec<_>>();
            turn.slot.update(|live| {
                let (live, outcomes, _) = live.application_group(&calls, &shared.policy)?;
                assert_eq!(outcomes.len(), if signed { 5 } else { 6 }, "{outcomes:?}");
                assert!(outcomes.iter().all(committed));
                if signed {
                    single(live, calls[5].0, calls[5].1)
                } else {
                    Ok(live)
                }
            })?;
        }
        Ok(())
    }

    fn fork_form(
        live: &mut Live,
        actor: Session,
        request: commonfabric_core_compiler::CompileRequest,
        compiled: Box<commonfabric_core_compiler::CompiledPlan>,
    ) -> HostResult<(commonfabric_core_ir::identity::Id, u64)> {
        let lineage = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes)?
            .header
            .lineage;
        live.save_system(actor, lineage, request, compiled)?;
        let app = live
            .core
            .instantiate_event(
                actor,
                lineage,
                &Default::default(),
                false,
                crate::lifecycle::now() as i64,
                Some((&[33; 32], live.position + 1)),
            )
            .unwrap();
        for label in crate::exec_core::principal_labels(actor.principal) {
            live.core.admin_class(label).unwrap();
        }
        let image = super::super::branch::Image::fork(live, actor.principal).unwrap();
        let base = live.core.store().read(|s| s.image_positions())?.batch;
        let branch = live
            .core
            .fork(
                actor,
                base,
                crate::persistence::encode(&image)?,
                crate::lifecycle::now() as i64,
            )
            .unwrap();
        Ok((app.instance_id, branch))
    }

    #[test]
    fn engine_mount_binds_opened_results_and_requires_evidence_for_both_review_surfaces()
    -> HostResult<()> {
        use crate::protocol::ReasonClass;
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let source = r#"
import { pattern, handler, UI, open, type Default, type PatternState, type TrustedActionWrite } from "@commonfabric/pattern-language";
type State = {
  title: Default<string, "Room">;
  saved: TrustedActionWrite<Default<string, "">, typeof save,"Save","Room">;
  rooms: Default<{title: string}[], []>;
};
const save = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.saved = detail.value;
});
const add = handler<void, State>((_, s) => {
  s.rooms.push({title: "Room"});
  const room = s.rooms.at(-1);
  if (room === undefined) throw new Error("Room absent");
  return open(room);
});
const reset = handler<void, State>((_, s) => { s.title = "Reset"; });
const record = handler<void, State>((_, s) => { s.title = "Left"; });
export const Form = pattern((s: PatternState<State>) => ({
  reset: reset(s), record: record(s), saved: s.saved,
  [UI]: <div>
    <cf-space-act act="leave" verb="record"/>
    <button onClick={add(s)}>Add</button>
    {s.title}<cf-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Save" discloses={[s.title]} oncf-submit={save(s)} />
    {s.rooms.map(room => <a href={room}>{room.title}</a>)}
  </div>
}));
"#;
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let response = compile_in_process(&request);
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes)?;
        let hash = compiled.plan_hash;
        let add = plan.interface.opened_handlers.first().unwrap().0;
        let save = plan.interface.reviewed_writers.first().unwrap().0;
        let verb = |name: &[u8]| {
            plan.interface
                .verbs
                .iter()
                .find(|(_, export)| export.name.current.index_key() == name)
                .unwrap()
                .0
                .0
        };
        let reset = verb(b"reset");
        let record = verb(b"record");
        let view = crate::http::root_view(&plan).unwrap().0;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, mut peer, mut output) = connect(&host);
        Arc::get_mut(&mut peer).unwrap().engine = true;
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                reviewed_actions: vec![super::super::Surface {
                    plan: crate::auth::hex(&hash),
                    kind: super::super::SurfaceKind::Verb,
                    verb: reset,
                    template: crate::auth::hex(&[9; 32]),
                    action: "reset".into(),
                    purpose: "Reset the title".into(),
                    inputs: Default::default(),
                }],
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let (_other, mut observer, mut updates) = connect_as(&host, AuthorityCase::Direct, 4);
        Arc::get_mut(&mut observer).unwrap().engine = true;
        assert_ne!(peer.session.principal, observer.session.principal);
        grant_role(live, &peer, 2, &observer, Role::Writer)?;
        let lineage = plan.header.lineage;
        live.save_system(peer.session, lineage, request, compiled)?;
        let instance = *live
            .core
            .instantiate_event(
                peer.session,
                lineage,
                &Default::default(),
                false,
                crate::lifecycle::now() as i64,
                Some((&[33; 32], live.position + 1)),
            )
            .unwrap()
            .instance_id
            .as_bytes();
        // Only save needs a field binding. Its unavailable lock cannot
        // prevent a separate deployment review of reset.
        let mut installed = live.instance_plan(&peer, instance, None).unwrap();
        installed.lock = None;
        let reset_handler =
            plan.interface.verbs[&commonfabric_core_ir::plan::VerbId(reset)].handler;
        assert!(matches!(
            live.named_review_target(&peer, instance, &installed, reset_handler),
            Some(None)
        ));
        assert!(
            live.named_review_target(
                &peer,
                instance,
                &installed,
                commonfabric_core_ir::plan::HandlerId(save)
            )
            .is_none()
        );
        subscribe_preview(shared, &mut turn, &peer, &mut output, instance, view, 1)?;
        subscribe_preview(
            shared,
            &mut turn,
            &observer,
            &mut updates,
            instance,
            view,
            1,
        )?;
        let live = turn.slot.live.as_mut().unwrap();
        let engine = live.engine.as_mut().expect("Engine mount");
        assert!(
            engine
                .mounted_controls(
                    &peer,
                    instance,
                    commonfabric_core_ir::plan::PlanHash(hash),
                    commonfabric_core_ir::plan::ViewId(view)
                )
                .is_some()
        );
        let (sent, committed) = std::sync::mpsc::channel();
        engine
            .writer()
            .observe_commits(move |n, _| sent.send(n).unwrap());
        for (id_byte, handler) in [(1, save), (2, reset), (3, add), (4, record)] {
            let arguments = if handler == save {
                let detail = call::Value::Record([(0, call::Value::text(&"Room".into()))].into());
                commonfabric_core_abi::space::arguments(&[(0, detail)].into()).unwrap()
            } else {
                vec![0; 4]
            };
            let message = crate::protocol::EventMessage {
                space: id.to_vec(),
                instance: instance.to_vec(),
                handler,
                plan: Some(hash),
                arguments,
                ..setter_message(id_byte, "")
            };
            if handler == add || handler == record {
                attach_signature(&peer, &message);
            }
            let message = ClientMessage::Event(message);
            shared.serve(
                &mut turn.slot,
                &peer,
                Request::View(message, Default::default()),
                Default::default(),
                Default::default(),
                Default::default(),
                &mut false,
            )?;
            let (deadline, (bytes, _permit)) = output.receiver.try_recv()?;
            let (frame, _) = FrameMessage::decode_batch(&bytes)?;
            assert!(
                turn.slot
                    .live
                    .as_ref()
                    .unwrap()
                    .engine
                    .as_ref()
                    .unwrap()
                    .has_client(&peer)
            );
            assert_eq!(committed.try_recv()?, 1);
            if handler == add {
                assert!(!frame.deltas.is_empty());
                assert!(deadline.is_none());
                let (other_deadline, (other, _permit)) = updates.receiver.try_recv()?;
                assert!(other_deadline.is_none());
                let (other, _) = FrameMessage::decode_batch(&other)?;
                assert!(!other.deltas.is_empty());
                assert!(other.outcomes.is_empty());
                peer.verified.invocation.lock().unwrap().take();
                assert!(
                    matches!(&frame.replies[0].kind, Outcome::Receipt(r) if matches!(r.disposition,call::Disposition::Committed{result:call::Shown::Value(call::Value::Ref(_)),..})),
                    "{frame:?}"
                );
                assert!(bytes.windows(9).any(|s| s == b"localhost"));
            } else if handler == record {
                assert!(deadline.is_some());
                let (wait, other) = updates.scheduled_frame()?;
                assert!(!other.deltas.is_empty());
                assert!(wait);
                peer.verified.invocation.lock().unwrap().take();
                // The shell awaits the result verb's receipt before leaving.
                assert!(
                    matches!(&frame.replies[0].kind, Outcome::Receipt(r) if matches!(r.disposition,call::Disposition::Committed{..})),
                    "{frame:?}"
                );
                assert_eq!(frame.deltas.len(), 1);
            } else {
                assert!(
                    matches!(&frame.outcomes[0].kind, Outcome::Refused {reason} if reason.class() == ReasonClass::Evidence),
                    "{frame:?}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn engine_admission_checks_scalar_and_roster_principals() -> HostResult<()> {
        check_principal_admission(false)
    }

    #[test]
    fn branch_admission_checks_scalar_and_roster_principals() -> HostResult<()> {
        check_principal_admission(true)
    }

    /// LIFE-21. A page whose pattern shows another pattern opens on a branch and
    /// takes an event there.
    #[test]
    fn a_branch_serves_a_pattern_that_shows_another_one() -> HostResult<()> {
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let source = r#"
import {handler, pattern, UI, type Default, type PatternState} from "@commonfabric/pattern-language";
type State = {entries: Default<{name: string}[], []>};
const Entry = pattern((s: PatternState<{name: string}>) => ({[UI]: <b>{s.name}</b>}));
const add = handler<void, State>((_, s) => { s.entries.push({name: "Added"}); });
export const List = pattern((s: PatternState<State>) => ({
    [UI]: <div>
        <button onClick={add(s)}>Add</button>
        {s.entries.map(entry => <Entry name={entry.name}/>)}
    </div>
}));
"#;
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let response = compile_in_process(&request);
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        assert_eq!(compiled.links.len(), 1);
        let plans = 2u32.to_le_bytes();
        let handler = compiled.updated_lock.handlers.active["entry#add"];
        let view = compiled.updated_lock.views.active["entry#List.[UI]"];
        let hash = compiled.plan_hash;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, mut peer, mut output) = connect(&host);
        Arc::get_mut(&mut peer).unwrap().engine = true;
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let (instance, branch) = fork_form(live, peer.session, request, compiled)?;
        for branch in [None, Some(branch)] {
            let mut serve = |message| {
                shared.serve(
                    &mut turn.slot,
                    &peer,
                    Request::View(message, Default::default()),
                    Options {
                        branch,
                        ..Default::default()
                    },
                    Default::default(),
                    Default::default(),
                    &mut false,
                )
            };
            let sub_id = 1 + u32::from(branch.is_some());
            serve(ClientMessage::Subscribe(SubscribeMessage {
                sub_id,
                request_id: sub_id,
                space: id.to_vec(),
                instance: instance.as_bytes().to_vec(),
                view,
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 10,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![0; 4],
            }))?;
            let first = ServerMessage::decode(&output.try_recv()?.0)?;
            let ServerMessage::First(first) = first else {
                panic!("{branch:?} {first:?}")
            };
            // The browser needs the linked plan to draw the page.
            assert_eq!(first.dictionaries.plans[..4], plans, "{branch:?}");
            serve(ClientMessage::Event(crate::protocol::EventMessage {
                space: id.to_vec(),
                instance: instance.as_bytes().to_vec(),
                handler,
                plan: Some(hash),
                arguments: commonfabric_core_protocol::argument::encode_arguments(
                    &Default::default(),
                )
                .unwrap(),
                ..setter_message(sub_id as u8, "")
            }))?;
            let (frame, _) = FrameMessage::decode_batch(&output.try_recv()?.0)?;
            let [outcome] = frame.outcomes.as_slice() else {
                panic!("{branch:?} {frame:?}")
            };
            assert!(
                matches!(outcome.kind, Outcome::Committed { .. }),
                "{branch:?} {frame:?}"
            );
            assert!(!frame.deltas.is_empty(), "{branch:?} {frame:?}");
        }
        Ok(())
    }

    fn check_principal_admission(on_branch: bool) -> HostResult<()> {
        use crate::protocol::ReasonClass;
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        use commonfabric_core_protocol::argument::{Argument, encode_arguments};
        use commonfabric_core_store::instances::Instance;

        let source = r#"
import {handler, pattern, UI, type Default, type PatternState, type Principal} from "@commonfabric/pattern-language";
type State = {saved: Default<boolean, false>};
const save = handler<{owner: Principal, roster: Principal[]}, State>((_, s) => { s.saved = true; });
export const Form = pattern((s: PatternState<State>, { viewer }) => {
    const submit = save(s);
    return { [UI]: <button onClick={() => submit({owner: viewer, roster: [viewer]})}>
        {s.saved ? "Saved" : "Ready"}
    </button> };
});
"#;
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let response = compile_in_process(&request);
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        let handler = compiled.updated_lock.handlers.active["entry#save"];
        let view = compiled.updated_lock.views.active["entry#Form.[UI]"];
        let hash = compiled.plan_hash;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, mut peer, mut output) = connect(&host);
        Arc::get_mut(&mut peer).unwrap().engine = true;
        let actor = peer.session;
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let (instance, branch) = if on_branch {
            let mut turn = shared.available(id).unwrap();
            turn.slot.wake(shared, id)?;
            let live = turn.slot.live.as_mut().unwrap();
            let (instance, branch) = fork_form(live, actor, request, compiled)?;
            (instance, Some(branch))
        } else {
            directory.park_idle(std::time::Duration::ZERO)?;
            let path =
                super::super::sharded_path(&root.path().join("data"), id).join("space.sqlite");
            let mut store = Store::open(path)?;
            let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes)?;
            let lineage = plan.header.lineage;
            store.install_plan(&plan)?;
            let root = Instance {
                id: store.configured_instance(lineage)?,
                lineage,
                plan: commonfabric_core_ir::plan::PlanHash(hash),
                owner: None,
            };
            store.write(|w| {
                w.initialize_root(Some(actor.principal))?;
                w.install_root_candidate(root)?;
                w.set_root(Some(root.id))
            })?;
            use crate::{
                exec_core::{Bootstrap, ExecSpaceCore},
                http::PlanAssets,
                queue::SpaceCore,
            };
            let assets = PlanAssets::from_store(&store, root.plan)?;
            let (&relation, def) = plan.relations.first_key_value().unwrap();
            let field = def.fields.keys().next().unwrap();
            let seed = Bootstrap {
                inputs: plan
                    .inputs
                    .keys()
                    .map(|input| [input.0, relation.0, field.0])
                    .collect(),
                ..Default::default()
            };
            ExecSpaceCore::new(assets, vec![actor.principal], seed).open(&mut store)?;
            store.park()?;
            (root.id, None)
        };
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let mut serve = |message| {
            shared.serve(
                &mut turn.slot,
                &peer,
                Request::View(message, Default::default()),
                Options {
                    branch,
                    ..Default::default()
                },
                Default::default(),
                Default::default(),
                &mut false,
            )
        };
        serve(ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: id.to_vec(),
            instance: instance.as_bytes().to_vec(),
            view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        }))?;
        let first = ServerMessage::decode(&output.try_recv()?.0)?;
        assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
        let owner = || Argument::Principal(crate::auth::did(&actor.principal.0).as_str().into());
        let reader = || Argument::Principal(crate::auth::did(&[9; 32]).as_str().into());
        let invalid = || Argument::Principal("did:peer:3zQm".into());
        for (n, principal, roster, valid) in [
            (1, invalid(), vec![reader()], false),
            (2, owner(), vec![reader(), invalid()], false),
            (3, owner(), vec![reader(), owner()], true),
        ] {
            serve(ClientMessage::Event(crate::protocol::EventMessage {
                space: id.to_vec(),
                instance: instance.as_bytes().to_vec(),
                handler,
                plan: Some(hash),
                arguments: encode_arguments(&[(0, principal), (1, Argument::Array(roster))].into())
                    .unwrap(),
                ..setter_message(n, "")
            }))?;
            let (frame, _) = FrameMessage::decode_batch(&output.try_recv()?.0)?;
            let [outcome] = frame.outcomes.as_slice() else {
                panic!("{frame:?}")
            };
            assert_eq!(outcome.client_event_id, [n; 32]);
            if valid {
                assert!(
                    matches!(outcome.kind, Outcome::Committed { .. }),
                    "{frame:?}"
                );
            } else {
                assert!(
                    matches!(&outcome.kind, Outcome::Refused { reason } if reason.class() == ReasonClass::Invalid),
                    "{frame:?}"
                );
                assert!(frame.deltas.is_empty());
            }
        }
        Ok(())
    }

    #[test]
    fn branch_draft_publishes_only_to_its_session_without_invalidating_other_spaces()
    -> HostResult<()> {
        use crate::lifecycle::now;
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, mut peer, mut output) = connect(&host);
        Arc::get_mut(&mut peer).unwrap().engine = true;
        let root = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            root.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let (id, _) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let source = r#"
import {pattern, handler, UI, type Default, type PerSession, type PatternState} from "@commonfabric/pattern-language";
type State = {draft:PerSession<Default<string,"">>, title:Default<string,"">};
const edit = handler<void,State>((_,s)=>{s.draft="private";});
const save = handler<void,State>((_,s)=>{s.draft="";s.title="published";});
export const Form=pattern((s:PatternState<State>)=>({
    [UI]:<div><button onClick={edit(s)}>Edit</button><button onClick={save(s)}>Save</button>
        <span>{s.draft} {s.title}</span></div>
}));
"#;
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compile_in_process(&request)
        else {
            panic!()
        };
        let hash = compiled.plan_hash;
        let lock = compiled.updated_lock.clone();
        let (instance, branch) = fork_form(live, peer.session, request, compiled)?;
        let instance = instance.as_bytes().to_vec();
        let mut serve = |message, write: &mut bool| {
            shared.serve(
                &mut turn.slot,
                &peer,
                Request::View(message, Default::default()),
                Options {
                    branch: Some(branch),
                    ..Default::default()
                },
                Default::default(),
                Default::default(),
                write,
            )
        };
        serve(
            ClientMessage::Subscribe(SubscribeMessage {
                sub_id: 1,
                request_id: 1,
                space: id.to_vec(),
                instance: instance.clone(),
                view: lock.views.active["entry#Form.[UI]"],
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 10,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![],
            }),
            &mut false,
        )?;
        let first = ServerMessage::decode(&output.try_recv()?.0)?;
        assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
        for (name, expected) in [("entry#edit", false), ("entry#save", true)] {
            let handler = lock.handlers.active[name];
            let mut write = true;
            serve(
                ClientMessage::Event(crate::protocol::EventMessage {
                    space: id.to_vec(),
                    instance: instance.clone(),
                    handler,
                    client_event_id: vec![handler as u8; 32],
                    plan: Some(hash),
                    created_at_ms: now() as f64,
                    arguments: commonfabric_core_protocol::argument::encode_arguments(
                        &Default::default(),
                    )
                    .unwrap(),
                    evidence: None,
                    session_values: vec![0; 4],
                    owning_row: None,
                    dependencies: vec![],
                }),
                &mut write,
            )?;
            let (frame, _) = FrameMessage::decode_batch(&output.try_recv()?.0)?;
            assert!(
                matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
                "{frame:?}"
            );
            assert_eq!(frame.deltas.len(), 1);
            assert_eq!(write, expected, "cross-space invalidation for {name}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn local_budget_retries_only_the_keys_of_the_same_cause_at_the_deadline() -> HostResult<()>
    {
        check_local_retry(LocalRetry::Live, Call::Once).await?;
        check_local_retry(LocalRetry::Live, Call::Agent).await
    }

    #[tokio::test]
    async fn reopening_restores_local_retry_deadlines_and_pins() -> HostResult<()> {
        check_local_retry(LocalRetry::Restart, Call::Once).await?;
        check_local_retry(LocalRetry::Restart, Call::Agent).await
    }

    #[tokio::test]
    async fn a_parked_retry_rearms_while_its_ancestor_is_reserved() -> HostResult<()> {
        check_local_retry(LocalRetry::Busy, Call::Once).await?;
        check_local_retry(LocalRetry::Busy, Call::Agent).await
    }

    #[tokio::test]
    async fn disabled_connectors_recover_pending_scans_without_a_deferred_table() -> HostResult<()>
    {
        check_local_retry(LocalRetry::Legacy, Call::Once).await
    }

    #[tokio::test]
    async fn an_event_that_an_older_server_held_is_sent_as_the_creator() -> HostResult<()> {
        check_local_retry(LocalRetry::OlderHeld, Call::Once).await
    }

    #[tokio::test]
    async fn an_event_that_an_older_server_gave_up_is_sent_after_the_next_change() -> HostResult<()>
    {
        check_local_retry(LocalRetry::OlderEnded, Call::Once).await
    }

    #[tokio::test]
    async fn a_withdrawn_deferred_key_can_fire_for_the_same_writer_again() -> HostResult<()> {
        check_local_retry(LocalRetry::Withdraw, Call::Once).await
    }

    #[tokio::test]
    async fn a_revoked_writers_deferred_key_stays_pinned_after_refusal() -> HostResult<()> {
        check_local_retry(LocalRetry::Revoke, Call::Agent).await
    }

    #[tokio::test]
    async fn the_next_commit_refuses_what_a_revoked_creator_would_have_sent() -> HostResult<()> {
        check_local_retry(LocalRetry::Revoke, Call::Once).await
    }

    #[tokio::test]
    async fn a_failed_trigger_query_keeps_the_deferred_key_pinned_to_its_cause() -> HostResult<()> {
        check_local_retry(LocalRetry::ExhaustFuel, Call::Agent).await
    }

    #[tokio::test]
    async fn a_failed_trigger_query_leaves_the_creators_event_to_the_next_commit() -> HostResult<()>
    {
        check_local_retry(LocalRetry::ExhaustFuel, Call::Once).await
    }

    #[tokio::test]
    async fn a_deferred_key_whose_row_failed_can_fire_after_the_row_is_mended() -> HostResult<()> {
        check_local_retry(LocalRetry::FailHeld, Call::Once).await
    }

    #[tokio::test]
    async fn a_deferred_key_is_withdrawn_beside_a_row_that_fails() -> HostResult<()> {
        check_local_retry(LocalRetry::FailBesideWithdrawn, Call::Once).await
    }

    /// A sink's grant names one writer, and the commit checks it.
    #[tokio::test]
    async fn an_agent_request_refused_at_commit_reads_as_an_error() -> HostResult<()> {
        use crate::connectors::{Harness, Registry, SinkBinding};
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        use commonfabric_core_exec::outbox::SinkSpec;
        use commonfabric_core_ir::plan::{self, RelationId};
        use commonfabric_core_store::{
            labels::{Grant, LabelStore},
            members::Subject,
            schema::{RelationKey, Value},
        };
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, granted, _out_a) = connect(&host);
        let (_b, other, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let code = r#"
import {pattern,handler,agent,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
export const Tasks=pattern((s:PatternState<State>)=>({
 add:add(s),
 tasks:s.tasks.map(task=>{
  const run=agent<{answer:string}>({prompt:["Summarize",task.text]});
  return {pending:run.pending,error:run.error};
 }),
}));"#;
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), code.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let response = compile_in_process(&request);
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        let plan = plan::decode_executable(&compiled.plan_bytes)?;
        let (hash, lineage) = (compiled.plan_hash, plan.header.lineage);
        let markers = RelationKey {
            lineage,
            relation: RelationId(plan.rules.keys().next().unwrap().0),
        };
        let mut registry = Registry::default();
        registry.register_harness(
            SinkSpec {
                sink_id: [7; 32],
                ceiling: vec![],
                integrity: vec![commonfabric_core_kernel::IntegrityAtom::PolicyCertified {
                    policy_id: "harness".into(),
                    enforcer: None,
                }],
                response_confidentiality: vec![],
                repeatable: false,
                idempotent: true,
                max_retries: 0,
                max_response_bytes: 4096,
            },
            Harness::new([6; 32], [[5; 32]].into()),
            vec![SinkBinding {
                plan: plan::executable_hash(&plan)?,
                effect: *plan.effects.keys().next().unwrap(),
                name: "harness".into(),
                site: commonfabric_core_ir::identity::SiteId([8; 32]),
                grant: [9; 32],
                lifetime: std::time::Duration::from_secs(60),
                demand_installer: None,
            }],
        )?;
        let dir = tempfile::tempdir()?;
        let directory = super::super::Directory::with_effects(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
            Arc::new(registry),
        )?;
        let (id, _) = create_space(&directory, &granted)?;
        let shared = &directory.shared;
        let target;
        {
            let mut turn = shared.turn(id).await.unwrap();
            let live = turn.slot.live.as_mut().unwrap();
            live.save_system(granted.session, lineage, request, compiled)?;
            target = *live
                .core
                .instantiate_event(
                    granted.session,
                    lineage,
                    &Default::default(),
                    false,
                    crate::lifecycle::now() as i64,
                    Some((&[33; 32], live.position + 1)),
                )
                .unwrap()
                .instance_id
                .as_bytes();
        }
        directory.park_idle(std::time::Duration::ZERO)?;
        let path = super::super::sharded_path(&dir.path().join("data"), id).join("space.sqlite");
        let mut store = Store::open(&path)?;
        store.set_member(
            Subject::Principal(other.session.principal),
            Some(Role::Writer),
        )?;
        LabelStore::open(&store)?.write(&mut store, |tx| {
            tx.record_grant(Grant {
                id: [9; 32],
                kind: "send".into(),
                resource: [7; 32],
                grantee: commonfabric_core_kernel::Atom::User(crate::auth::did(
                    &granted.session.principal.0,
                )),
                deadline: None,
            })
        })?;
        store.park()?;
        let mut turn = shared.turn(id).await.unwrap();
        turn.slot.wake(shared, id)?;
        let handler = plan.interface.verbs.keys().next().unwrap().0;
        let mut runs = vec![];
        for (n, peer) in [(1, &other), (2, &granted)] {
            let message = crate::protocol::EventMessage {
                space: id.to_vec(),
                instance: target.to_vec(),
                handler,
                client_event_id: vec![n; 32],
                plan: Some(hash),
                created_at_ms: crate::lifecycle::now() as f64,
                arguments: commonfabric_core_protocol::argument::encode_arguments(
                    &Default::default(),
                )
                .unwrap(),
                evidence: None,
                session_values: vec![0; 4],
                owning_row: None,
                dependencies: vec![],
            };
            turn.slot.update(|live| {
                let effects = live.application.effects.clone();
                let (live, outcome, publication) =
                    live.application_event(peer, &message, &shared.policy, &effects, None)?;
                assert!(publication.is_some(), "{outcome:?}");
                Ok(live)
            })?;
            let live = turn.slot.live.as_ref().unwrap();
            let rows = live.core.store().read(|s| s.scan_relation(markers))?;
            runs.push(
                rows.into_iter()
                    .map(|row| (row.fields[&7].clone(), row.fields[&11].clone()))
                    .collect::<Vec<_>>(),
            );
        }
        let refused = (
            Value::Bytes(other.session.principal.0.to_vec()),
            Value::Record([(0, Value::text(&"policy".into())), (1, Value::Bool(false))].into()),
        );
        let pending = (
            Value::Bytes(granted.session.principal.0.to_vec()),
            Value::Record([(1, Value::Bool(true))].into()),
        );
        assert_eq!(runs[0], std::slice::from_ref(&refused));
        assert_eq!(runs[1].len(), 2, "{runs:?}");
        assert!(runs[1].contains(&refused), "{runs:?}");
        assert!(runs[1].contains(&pending), "{runs:?}");
        Ok(())
    }

    /// The pattern asks for an agent because of what a session did that has less
    /// access than its person. The list of verbs applies only to what the session
    /// calls itself.
    #[tokio::test]
    async fn an_agent_starts_after_an_act_of_a_limited_session() -> HostResult<()> {
        use crate::connectors::{Harness, Registry, SinkBinding};
        use commonfabric_core_exec::outbox::SinkSpec;
        use commonfabric_core_ir::plan;
        use commonfabric_core_kernel::{Atom, IntegrityAtom};
        use commonfabric_core_store::{
            labels::{Grant, LabelStore},
            schema::Value,
        };
        let code = r#"
import {pattern,handler,agent,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
export const Tasks=pattern((s:PatternState<State>)=>({
 add:add(s),
 tasks:s.tasks.map(task=>({pending:agent<string>({prompt:task.text}).pending})),
}));"#;
        let compiled = compile_rules(code);
        let plan = plan::decode_executable(&compiled.1.plan_bytes)?;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, person, _output) = connect(&host);
        let user = Atom::User(crate::auth::did(&person.session.principal.0));
        let mut registry = Registry::default();
        registry.register_harness(
            SinkSpec {
                sink_id: [7; 32],
                ceiling: vec![vec![user.clone()]],
                integrity: vec![IntegrityAtom::PolicyCertified {
                    policy_id: "harness".into(),
                    enforcer: None,
                }],
                response_confidentiality: vec![],
                repeatable: false,
                idempotent: true,
                max_retries: 0,
                max_response_bytes: 4096,
            },
            Harness::new([6; 32], [[5; 32]].into()),
            vec![SinkBinding {
                plan: plan::executable_hash(&plan)?,
                effect: *plan.effects.keys().next().unwrap(),
                name: "harness".into(),
                site: commonfabric_core_ir::identity::SiteId([8; 32]),
                grant: [9; 32],
                lifetime: std::time::Duration::from_secs(60),
                demand_installer: None,
            }],
        )?;
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory =
            super::super::Directory::with_effects(dir.path(), policy, Arc::new(registry))?;
        let space = RuleSpace::install_compiled(&directory, &person, 3, compiled, |_| {}).await?;
        let shared = &directory.shared;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        space.edit(shared, &mut turn, |store| {
            LabelStore::open(store)?.write(store, |tx| {
                tx.record_grant(Grant {
                    id: [9; 32],
                    kind: "send".into(),
                    resource: [7; 32],
                    grantee: user,
                    deadline: None,
                })
            })?;
            Ok(())
        })?;
        let markers = space.key(plan.rules.keys().next().unwrap().0);
        let pending = (
            Value::Bytes(person.session.principal.0.to_vec()),
            Value::Record([(1, Value::Bool(true))].into()),
        );
        let limits = [
            AuthorityCase::DelegateWriter,
            AuthorityCase::Verb(plan.header.lineage.0, "add"),
        ];
        for (n, limits) in (1..).zip(limits) {
            let (_lease, session, _output) = connect_writer(&host, limits);
            space.submit(shared, &mut turn, n, &session, "add")?;
            let store = turn.slot.live.as_ref().unwrap().core.store();
            let rows = store.read(|s| s.scan_relation(markers))?;
            let runs = rows.iter().map(|row| (&row.fields[&7], &row.fields[&11]));
            let runs = Vec::from_iter(runs);
            assert_eq!(runs, vec![(&pending.0, &pending.1); n.into()]);
        }
        Ok(())
    }

    /// As above, with a call for each user in place of an agent. Its argument has
    /// the limit of what the session may read, so the handler keeps it in a field
    /// that only the person can read.
    #[tokio::test]
    async fn a_call_for_each_user_runs_after_an_act_of_a_limited_session() -> HostResult<()> {
        use commonfabric_core_store::schema::Value;
        let code = r#"
import {pattern,handler,once,type PatternState,type Default,type PerUser,type Confidential,type CurrentPrincipal} from "@commonfabric/pattern-language";
type Own=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface State {tasks:Default<{text:string}[],[]>; last:PerUser<Confidential<Default<string,"">,Own>>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
const see=handler<{text:string},State>(({text},s)=>{s.last=text;});
export const Tasks=pattern((s:PatternState<State>)=>{
 const seeTask=see(s);
 return {add:add(s),seeTask,tasks:s.tasks.map(task=>({pending:once<PerUser<boolean>>(seeTask,{text:task.text}).pending}))};
});"#;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, person, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let space = RuleSpace::install(&directory, &person, code, |_| {}).await?;
        let shared = &directory.shared;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let markers = space.key(space.plan.rules.keys().next().unwrap().0);
        let returned = (
            Value::Bytes(person.session.principal.0.to_vec()),
            Value::Record([(1, Value::Bool(false)), (2, Value::Bool(true))].into()),
        );
        let limits = [
            AuthorityCase::DelegateWriter,
            AuthorityCase::Verb(space.plan.header.lineage.0, "add"),
        ];
        for (n, limits) in (1..).zip(limits) {
            let (_lease, session, _output) = connect_writer(&host, limits);
            space.submit(shared, &mut turn, n, &session, "add")?;
            let store = turn.slot.live.as_ref().unwrap().core.store();
            let rows = store.read(|s| s.scan_relation(markers))?;
            let runs = rows.iter().map(|row| (&row.fields[&7], &row.fields[&11]));
            let runs = Vec::from_iter(runs);
            assert_eq!(runs, vec![(&returned.0, &returned.1); n.into()]);
        }
        Ok(())
    }

    /// A verb of a relay sends an event to a board in the same space. A session
    /// that has less access than its person needs the verb of the board as well
    /// (IDENT-14). A value that it states has the limit of what it may read
    /// (IDENT-26), and a send cannot carry a limit yet.
    #[tokio::test]
    async fn a_limited_session_sends_an_event_to_another_instance() -> HostResult<()> {
        use crate::protocol::ReasonClass;
        use commonfabric_core_protocol::argument::Argument;
        let relay = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb} from "@commonfabric/pattern-language";
type Board=InstanceRef<{add:Verb<{by:number}>}>;
interface State {board?:Board}
const connect=handler<{board:Board},State>(({board},s)=>{s.board=board;});
const addTwo=handler<void,State>((_,{board})=>{if(board!==undefined)board.add({by:2});});
const pass=handler<{by:number},State>(({by},{board})=>{if(board!==undefined)board.add({by});});
export const Relay=pattern((s:PatternState<State>)=>({connect:connect(s),addTwo:addTwo(s),pass:pass(s)}));"#;
        let board = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {lines:Default<{by:number}[],[]>}
const add=handler<{by:number},State>(({by},s)=>{s.lines.push({by});});
export const Board=pattern((s:PatternState<State>)=>({count:s.lines.length,add:add(s)}));"#;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, person, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let relay = RuleSpace::install(&directory, &person, relay, |_| {}).await?;
        let board = relay.beside(&directory, &person, board).await?;
        let shared = &directory.shared;
        let mut turn = shared.turn(relay.id).await.unwrap();
        turn.slot.wake(shared, relay.id)?;
        // A session can only name an instance that it has received.
        person.ids.lock().unwrap().sent(board.id, board.instance);
        let handle = Some(Argument::Handle(board.instance));
        relay.submit_with(shared, &mut turn, (1, &person), "connect", handle)?;

        let by = || {
            Some(Argument::Number(commonfabric_core_ir::plan::Number::new(
                1.0,
            )))
        };
        let (sender, receiver) = (relay.plan.header.lineage.0, board.plan.header.lineage.0);
        let covered = vec![(sender, "addTwo"), (sender, "pass"), (receiver, "add")].leak();
        let (own, all) = (&covered[..2], &covered[..]);
        let (mut lines, mut n) = (0, 1);
        let scope = Some(ReasonClass::SCOPE);
        for (limits, verb, argument, expected) in [
            (AuthorityCase::Direct, "pass", by(), None),
            (AuthorityCase::Within(relay.id), "pass", by(), None),
            (AuthorityCase::DelegateWriter, "addTwo", None, None),
            (AuthorityCase::DelegateVerbs(all), "addTwo", None, None),
            (
                AuthorityCase::DelegateVerbs(all),
                "pass",
                by(),
                Some(ReasonClass::Policy),
            ),
            (AuthorityCase::DelegateVerbs(own), "addTwo", None, scope),
            (AuthorityCase::Verb(sender, "addTwo"), "addTwo", None, scope),
        ] {
            n += 1;
            let (_lease, session, _output) = connect_writer(&host, limits);
            let event = (n, &session);
            let reason = relay.refusal(shared, &mut turn, event, verb, argument)?;
            assert_eq!(reason, expected, "event {n}");
            lines += usize::from(expected.is_none());
            let store = turn.slot.live.as_ref().unwrap().core.store();
            let rows = store.read(|s| s.scan_relation(board.relation("by")))?;
            assert_eq!(rows.len(), lines, "event {n}");
        }
        Ok(())
    }

    /// A handler refuses because of a field that only the person it runs as may
    /// read. The commit is another member's than the creator's.
    #[tokio::test]
    async fn a_call_that_depends_on_a_refusal_is_sent_as_the_same_person() -> HostResult<()> {
        check_dependent_call(false).await?;
        check_dependent_call(true).await
    }

    async fn check_dependent_call(personal: bool) -> HostResult<()> {
        use commonfabric_core_store::{labels::LabelStore, members::Subject, schema::Value};
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let (_b, peer, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type Confidential,type CurrentPrincipal,type PatternState,type Default,type PerUser} from "@commonfabric/pattern-language";
type Own=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface State {tasks:Default<{text:string}[],[]>; mine:PerUser<Confidential<Default<string,"">,Own>>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
const check=handler<{text:string},State>((_,s)=>{if(s.mine==="") throw new Error("unset");});
const tell=handler<{text:string},State>(({text},s)=>{s.mine=text;});
export const Tasks=pattern((s:PatternState<State>)=>{
 const checkTask=check(s), tellWriter=tell(s);
 return {add:add(s),checkTask,tellWriter,tasks:s.tasks.map(task=>{
  const checked=once(checkTask,{text:task.text});
  const told=once(tellWriter,checked.error!==undefined?{text:task.text}:undefined);
  return {error:checked.error,told:told.pending};
 })};
});"#;
        let code = match personal {
            true => code.replace("=once(", "=once<PerUser<boolean>>("),
            false => code.into(),
        };
        let space = RuleSpace::install(&directory, &creator, &code, |_| {}).await?;
        let path = super::super::sharded_path(&dir.path().join("data"), space.id);
        let mut store = Store::open(path.join("space.sqlite"))?;
        store.set_member(
            Subject::Principal(peer.session.principal),
            Some(Role::Writer),
        )?;
        store.park()?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        space.submit(shared, &mut turn, 1, &peer, "add")?;
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let labels = LabelStore::open(store)?;
        let runner = if personal { &peer } else { &creator };
        let actor = runner.session.principal.0;
        let mut outcomes = vec![];
        for rule in space.plan.rules.keys() {
            let rows = store.read(|s| s.scan_relation(space.key(rule.0)))?;
            let [row] = &rows[..] else { panic!("{rows:?}") };
            assert_eq!(row.fields[&7], Value::Bytes(actor.to_vec()));
            let label = labels.class_shape(row.field_labels[&11]).unwrap();
            outcomes.push((row.fields[&11].clone(), label.confidentiality().to_vec()));
        }
        let user = commonfabric_core_kernel::Atom::User(crate::auth::did(&actor));
        let refused =
            Value::Record([(0, Value::text(&"handler".into())), (1, Value::Bool(false))].into());
        let returned = Value::Record([(1, Value::Bool(false)), (2, Value::Bool(true))].into());
        // The refusal's label follows the event that depends on it.
        for value in [refused, returned] {
            let expected = (value, vec![vec![user.clone()]]);
            assert!(outcomes.contains(&expected), "{outcomes:?}");
        }
        Ok(())
    }

    /// The stored text is private to one person and was written by another. No
    /// event before it had a label with both.
    #[tokio::test]
    async fn a_call_stores_the_text_of_another_person_in_a_private_field() -> HostResult<()> {
        use commonfabric_core_kernel::{Atom, IntegrityAtom};
        use commonfabric_core_store::{labels::LabelStore, members::Subject, schema::Value};
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, reader, _out_a) = connect(&host);
        let (_b, author, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type AuthoredByCurrentUser,type Confidential,type CurrentPrincipal,type PatternState,type Default,type PerUser,type WriteAuthorizedBy} from "@commonfabric/pattern-language";
type Own=readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}];
interface Note {text:AuthoredByCurrentUser<WriteAuthorizedBy<string,typeof add>>}
interface State {notes:Default<Note[],[]>; seen:Default<{copy?:string}[],[]>; open:PerUser<Confidential<Default<boolean,false>,Own>>; kept:PerUser<Confidential<Default<string,"">,Own>>}
const add=handler<void,State>((_,s)=>{s.notes.push({text:"note"});});
const start=handler<void,State>((_,s)=>{s.open=true;});
const keep=handler<{text:string},State>(({text},s)=>{s.kept=text;});
const copy=handler<{text:string},State>(({text},s)=>{s.seen.push({copy:text});});
export const Notes=pattern((s:PatternState<State>)=>{
 const send=keep(s);
 const see=copy(s);
 return {add:add(s),start:start(s),send,see,
 copied:s.notes.map(note=>once(see,{text:note.text}).pending),
 saved:once<PerUser<boolean>>(send,s.open?{text:s.notes.at(0)?.text??""}:undefined).pending};
});"#;
        let space = RuleSpace::install(&directory, &reader, code, |_| {}).await?;
        let path = super::super::sharded_path(&dir.path().join("data"), space.id);
        let mut store = Store::open(path.join("space.sqlite"))?;
        let member = Subject::Principal(author.session.principal);
        store.set_member(member, Some(Role::Writer))?;
        store.park()?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        space.submit(shared, &mut turn, 1, &author, "add")?;
        space.submit(shared, &mut turn, 2, &reader, "start")?;
        let user = Atom::User(crate::auth::did(&reader.session.principal.0));
        let store = turn.slot.live.as_ref().unwrap().core.store();
        // The field of the shared list is optional.
        for (name, readers) in [("kept", vec![vec![user]]), ("copy", vec![])] {
            let mut fields = space.lock.fields.iter();
            let (&relation, names) = fields.find(|(_, f)| f.active.contains_key(name)).unwrap();
            let field = names.active[name];
            let rows = store.read(|s| s.scan_relation(space.key(relation)))?;
            let stored = |row: &&commonfabric_core_store::binding::Row| {
                row.fields.get(&field) == Some(&Value::text(&"note".into()))
            };
            let [row] = rows.iter().filter(stored).collect::<Vec<_>>()[..] else {
                panic!("{name}: {rows:?}")
            };
            let label = LabelStore::open(store)?;
            let label = label.class_shape(row.field_labels[&field]).unwrap();
            assert_eq!(label.confidentiality(), readers, "{name}");
            let written = IntegrityAtom::AuthoredBy {
                sender: crate::auth::did(&author.session.principal.0),
                message_id: None,
            };
            assert_eq!(label.integrity(), [written], "{name}");
        }
        Ok(())
    }

    /// A second person's first read sends one event for each row, and the
    /// allowance is one for each second.
    #[tokio::test]
    async fn an_event_that_a_read_causes_is_sent_when_its_allowance_renews() -> HostResult<()> {
        use commonfabric_core_store::{members::Subject, schema::Value};
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let (_b, second, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type PatternState,type Default,type PerUser} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; seen:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{for(const text of ["a","b","c"]) s.tasks.push({text});});
const see=handler<{text:string},State>(({text},s)=>{s.seen.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const seeTask=see(s);
 return {add:add(s),seeTask,tasks:s.tasks.map(task=>({pending:once<PerUser<boolean>>(seeTask,{text:task.text}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &first, code, |plan| {
            let budget = &mut plan.rules.values_mut().next().unwrap().budget;
            budget.effects = 1;
            budget.interval_seconds = 1;
        })
        .await?;
        let path = super::super::sharded_path(&dir.path().join("data"), space.id);
        let mut store = Store::open(path.join("space.sqlite"))?;
        store.set_member(
            Subject::Principal(second.session.principal),
            Some(Role::Writer),
        )?;
        store.park()?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        space.submit(shared, &mut turn, 1, &first, "add")?;
        second.ids.lock().unwrap().sent(space.id, space.instance);
        let mut outputs = space.plan.interface.outputs.iter();
        let (view, _) = outputs
            .find(|(_, o)| o.name.current == "tasks".into())
            .unwrap();
        let request = Request::View(
            ClientMessage::Subscribe(SubscribeMessage {
                sub_id: 1,
                request_id: 1,
                space: space.id.to_vec(),
                instance: space.instance.to_vec(),
                view: view.0,
                parameters: vec![],
                window: crate::protocol::ViewWindow {
                    cursor: vec![],
                    count: 16,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![],
            }),
            Default::default(),
        );
        let markers = space.key(space.plan.rules.keys().next().unwrap().0);
        let sent = |turn: &Turn| -> HostResult<Vec<i64>> {
            let store = turn.slot.live.as_ref().unwrap().core.store();
            let rows = store.read(|s| s.scan_relation(markers))?;
            let actor = Value::Bytes(second.session.principal.0.to_vec());
            let own = rows.iter().filter(|row| row.fields[&7] == actor);
            let mut times: Vec<_> = own
                .map(|row| match row.fields[&6] {
                    Value::Int(at) => at / 1000,
                    _ => panic!("{row:?}"),
                })
                .collect();
            times.sort();
            Ok(times)
        };
        shared.dispatch(
            Some(turn),
            Admission::default(),
            &second,
            request,
            Options::default(),
            super::super::source::Compilations::default(),
        )?;
        shared.tasks.close();
        shared.tasks.wait().await;
        let turn = shared.turn(space.id).await.unwrap();
        let times = sent(&turn)?;
        assert_eq!(times.len(), 3, "{times:?}");
        assert!(times[0] < times[1] && times[1] < times[2], "{times:?}");
        assert!(second.held_reads.lock().unwrap().is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn a_held_event_does_not_need_the_session_that_caused_it() -> HostResult<()> {
        check_local_retry(LocalRetry::Ended, Call::Once).await
    }

    /// The session covers one space. It ends while the events of its commit wait
    /// for their allowance, and the next attempt leaves some of them again.
    #[tokio::test]
    async fn a_held_event_keeps_the_limits_of_its_session() -> HostResult<()> {
        use super::super::restore::deferred_scan;
        use commonfabric_core_store::members::Subject;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let id = SigningKey::from_seed(&[3; 32]).did().digest();
        let (lease, limited, _out_b) = connect_as(&host, AuthorityCase::Within(id), 5);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; told:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{for(const text of ["a","b","c"]) s.tasks.push({text});});
const tell=handler<{text:string},State>(({text},s)=>{s.told.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const tellTask=tell(s);
 return {add:add(s),tellTask,
 tasks:s.tasks.map(task=>({pending:once(tellTask,{text:task.text}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &first, code, |plan| {
            plan.rules.values_mut().next().unwrap().budget.effects = 1;
        })
        .await?;
        assert_eq!(space.id, id);
        let path = super::super::sharded_path(&dir.path().join("data"), id).join("space.sqlite");
        let mut store = Store::open(&path)?;
        let member = Subject::Principal(limited.session.principal);
        store.set_member(member, Some(Role::Writer))?;
        store.park()?;
        let mut turn = shared.turn(id).await.unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        live.application.issue_time = Some(crate::lifecycle::now());
        space.submit(shared, &mut turn, 1, &limited, "add")?;
        let held = |turn: &Turn| -> HostResult<_> {
            let deadlines = &turn.slot.live.as_ref().unwrap().application.issue_deadlines;
            let (&ingress, &at) = deadlines.first_key_value().unwrap();
            let scan = deferred_scan(&path, ingress)?.unwrap();
            Ok((ingress, at, scan))
        };
        let (ingress, at, scan) = held(&turn)?;
        assert!(scan.writer == RuleWriter::new(limited.session.principal, Some(&limited)));
        assert!(scan.writer.session.is_some());
        assert_eq!(scan.targets.len(), 2);

        drop(lease);
        turn.slot.update(|mut live| {
            live.application.issue_time = Some(at);
            Ok(live
                .drain_issue_scan(Some(ingress), None, &shared.policy)?
                .0)
        })?;
        let (_, _, left) = held(&turn)?;
        assert_eq!(left.targets.len(), 1);
        assert!(left.writer == scan.writer);
        Ok(())
    }

    #[tokio::test]
    async fn a_refusal_that_no_marker_records_is_recorded_by_the_next_scan() -> HostResult<()> {
        check_local_retry(LocalRetry::Refused, Call::Once).await
    }

    /// The name of a pattern decides the order of its rules. The names are tried
    /// until the call that a held event causes was evaluated before the event in
    /// one pattern and after it in another.
    #[tokio::test]
    async fn a_held_event_without_its_session_has_all_of_its_effects() -> HostResult<()> {
        let mut orders = std::collections::BTreeSet::new();
        for name in ["Tasks", "Rules", "Page", "List", "Board"] {
            for interrupted in [false, true] {
                orders.insert(check_held_effects(name, interrupted).await?);
            }
            if orders.len() == 2 {
                return Ok(());
            }
        }
        panic!("All patterns order their rules alike")
    }

    /// An event that waited sets a field, removes a row and causes the event of
    /// another call, without the session that caused it. The retry sends it also
    /// where the server stopped before it stored which events the last attempt
    /// left. Returns whether its rule comes first.
    async fn check_held_effects(name: &str, interrupted: bool) -> HostResult<bool> {
        use commonfabric_core_store::schema::Value;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type PatternState,type Default,type PerUser} from "@commonfabric/pattern-language";
interface Task {text:string; seen:PerUser<Default<boolean,false>>}
interface State {tasks:Default<Task[],[]>; told:Default<{note:string}[],[]>}
const fill=handler<void,State>((_,s)=>{for(const text of ["a","b"]) s.tasks.push({text});});
const add=handler<void,State>((_,s)=>{for(const text of ["keep","drop"]) s.tasks.push({text});});
const mark=handler<void,State>((_,s)=>{for(const task of s.tasks) if(task.text==="drop") task.seen=true;});
const see=handler<{text:string},State>(({text},s)=>{
 for(const task of s.tasks.filter(task=>task.text===text)) {
  if(text==="drop") s.tasks.remove(task); else task.seen=true;
 }
});
const tell=handler<{text:string},State>(({text},s)=>{s.told.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const seeTask=see(s), tellTask=tell(s);
 return {fill:fill(s),add:add(s),mark:mark(s),seeTask,tellTask,
 seen:s.tasks.map(task=>({seen:task.seen})),
 tasks:s.tasks.map(task=>{
  const seen=once(seeTask,{text:task.text});
  const told=once(tellTask,seen.pending?undefined:{text:task.text});
  return {pending:told.pending};
 })};
});"#;
        let code = code.replace("Tasks=", &format!("{name}="));
        let space = RuleSpace::install(&directory, &peer, &code, |plan| {
            for rule in plan.rules.values_mut() {
                rule.budget.effects = 2;
            }
        })
        .await?;
        let first = space.plan.rules.values().next().unwrap().handler;
        let first = space.plan.handlers[&first].exported_verb.unwrap();
        let first = &space.plan.interface.verbs[&first].name.current;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let live = turn.slot.live.as_mut().unwrap();
        live.application.issue_time = Some(crate::lifecycle::now());
        for (n, verb) in ["fill", "add", "mark"].into_iter().enumerate() {
            space.submit(shared, &mut turn, n as u8, &peer, verb)?;
        }
        let texts = |turn: &Turn, field: &str| -> HostResult<BTreeMap<[u8; 32], String>> {
            let store = turn.slot.live.as_ref().unwrap().core.store();
            let relation = space.relation(field);
            let number = space.lock.fields[&relation.relation.0].active[field];
            let rows = store.read(|s| s.scan_relation(relation))?;
            let text = |value: &Value| {
                let mut known = ["a", "b", "keep", "drop"].into_iter();
                let text = known.find(|&text| *value == Value::text(&text.into()));
                text.unwrap().to_string()
            };
            Ok(rows
                .iter()
                .map(|r| (r.id, text(&r.fields[&number])))
                .collect())
        };
        // The rows that have a value of the person's own field.
        let path = super::super::sharded_path(&dir.path().join("data"), space.id);
        let db = rusqlite::Connection::open(path.join("space.sqlite"))?;
        let seen = |turn: &Turn| -> HostResult<Vec<String>> {
            let tasks = texts(turn, "text")?;
            let mut query = db.prepare("SELECT owner FROM owner_state WHERE partition=?")?;
            let owners = query.query_map([peer.session.principal.0], |r| r.get(0))?;
            let mut seen = vec![];
            for owner in owners {
                let owner: [u8; 32] = owner?;
                seen.push(tasks.get(&owner).cloned().unwrap_or("removed".into()));
            }
            seen.sort();
            Ok(seen)
        };
        assert_eq!(seen(&turn)?, ["a", "b", "drop"]);

        drop(lease);
        assert!(!peer.active());
        let live = turn.slot.live.as_ref().unwrap();
        let deadlines = &live.application.issue_deadlines;
        assert_eq!(deadlines.len(), 1);
        let (&ingress, &at) = deadlines.first_key_value().unwrap();
        if interrupted {
            use super::super::restore::{defer_scan, deferred_scan};
            let database = live.core.store().path();
            let mut scan = deferred_scan(database, ingress)?.unwrap();
            assert!(!scan.targets.is_empty());
            scan.targets.clear();
            defer_scan(database, ingress, &scan)?;
        }
        turn.slot.update(|mut live| {
            live.application.issue_time = Some(at);
            let scan = live.drain_issue_scan(Some(ingress), Some(&peer), &shared.policy)?;
            Ok(scan.0)
        })?;
        assert_eq!(seen(&turn)?, ["a", "b", "keep"]);
        let mut told: Vec<_> = texts(&turn, "note")?.into_values().collect();
        told.sort();
        assert_eq!(told, ["a", "b", "keep"]);
        Ok(first.index_key() == b"seeTask")
    }

    #[tokio::test]
    async fn a_retry_leaves_an_event_that_appeared_since_to_the_next_commit() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; told:Default<{note:string}[],[]>}
const fill=handler<void,State>((_,s)=>{for(const text of ["a","b","c"]) s.tasks.push({text});});
const tell=handler<{text:string},State>(({text},s)=>{s.told.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const tellTask=tell(s);
 return {fill:fill(s),tellTask,
 tasks:s.tasks.map(task=>({pending:once(tellTask,{text:task.text}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &peer, code, |plan| {
            plan.rules.values_mut().next().unwrap().budget.effects = 2;
        })
        .await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let live = turn.slot.live.as_mut().unwrap();
        live.application.issue_time = Some(crate::lifecycle::now());
        space.submit(shared, &mut turn, 1, &peer, "fill")?;
        space.copies(shared, &mut turn, space.relation("text"), 0..1, true)?;
        let told = |turn: &Turn| -> HostResult<usize> {
            let store = turn.slot.live.as_ref().unwrap().core.store();
            Ok(store
                .read(|s| s.scan_relation(space.relation("note")))?
                .len())
        };
        assert_eq!(told(&turn)?, 2);

        // The allowance permits both events that are left.
        let live = turn.slot.live.as_ref().unwrap();
        let (&ingress, &at) = live.application.issue_deadlines.first_key_value().unwrap();
        turn.slot.update(|mut live| {
            live.application.issue_time = Some(at);
            let scan = live.drain_issue_scan(Some(ingress), Some(&peer), &shared.policy)?;
            Ok(scan.0)
        })?;
        assert_eq!(told(&turn)?, 3);
        Ok(())
    }

    /// Each hop sends three events and the allowance is eight in a second, so
    /// the chains reach the limit only over many retries.
    #[tokio::test]
    async fn held_events_count_toward_the_hop_limit() -> HostResult<()> {
        use commonfabric_core_exec::firing::HOP_LIMIT;
        use commonfabric_core_store::schema::Value;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>}
const add=handler<void,State>((_,s)=>{for(const text of ["a","b","c"]) s.tasks.push({text});});
const repeat=handler<{text:string},State>(({text},s)=>{s.tasks.push({text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const repeatTask=repeat(s);
 return {add:add(s),repeatTask,tasks:s.tasks.map(task=>({pending:once(repeatTask,{text:task.text}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &peer, code, |plan| {
            plan.rules.values_mut().next().unwrap().budget.effects = 8;
        })
        .await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let live = turn.slot.live.as_mut().unwrap();
        live.application.issue_time = Some(crate::lifecycle::now());
        space.submit(shared, &mut turn, 1, &peer, "add")?;
        let next = |turn: &Turn| {
            let live = turn.slot.live.as_ref().unwrap();
            let next = live.application.issue_deadlines.first_key_value();
            next.map(|(&ingress, &at)| (ingress, at))
        };
        // Every retry but the last sends eight events.
        let sent = 3 * (HOP_LIMIT + 1);
        let mut retries = 0;
        while let Some((ingress, at)) = next(&turn) {
            retries += 1;
            assert!(retries < sent.div_ceil(8), "The chains go on");
            turn.slot.update(|mut live| {
                live.application.issue_time = Some(at);
                let scan = live.drain_issue_scan(Some(ingress), Some(&peer), &shared.policy)?;
                Ok(scan.0)
            })?;
        }
        let markers = space.key(space.plan.rules.keys().next().unwrap().0);
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let rows = store.read(|s| s.scan_relation(markers))?;
        let mut depths: Vec<_> = rows.iter().map(|row| row.fields[&4].clone()).collect();
        depths.sort_by_key(|depth| match depth {
            Value::Int(depth) => *depth,
            _ => panic!("{depth:?}"),
        });
        let expected = (0..sent).map(|n| Value::Int(i64::from(n / 3 + 1)));
        assert_eq!(depths, expected.collect::<Vec<_>>());
        let refused =
            Value::Record([(0, Value::text(&"budget".into())), (1, Value::Bool(false))].into());
        let refused = rows.iter().filter(|row| row.fields[&11] == refused);
        assert_eq!(refused.count(), 3);
        Ok(())
    }

    /// Each answer from outside starts the count of events again, so an import
    /// that reads one page after the other has no limit on its pages.
    #[tokio::test]
    async fn an_answer_starts_the_count_of_hops_again() -> HostResult<()> {
        use crate::connectors::{Connector, Delivery, Registry, Reply, SinkBinding};
        use commonfabric_core_exec::{
            firing::HOP_LIMIT,
            outbox::{SinkSpec, derived::Site},
        };
        use commonfabric_core_ir::plan::RuleId;
        use commonfabric_core_store::labels::{Grant, LabelStore};
        const PAGES: usize = HOP_LIMIT as usize + 8;
        /// Answers with one page after the other.
        struct Pages(Arc<Mutex<usize>>);
        impl Connector for Pages {
            fn sink_id(&self) -> [u8; 32] {
                [7; 32]
            }
            fn accepts(&self, _: &[u8]) -> bool {
                true
            }
            fn decodes(&self, _: &[u8]) -> bool {
                true
            }
            fn send(&mut self, _: Delivery<'_>) -> Reply {
                let mut page = self.0.lock().unwrap();
                *page += 1;
                let next = if *page < PAGES { *page + 1 } else { 0 };
                // The head, and the body of the answer after it.
                let answer = format!("{{\"headers\":{{}},\"status\":200}}\n{{\"next\":{next}}}");
                Reply::Immediate(Ok(answer.into_bytes()))
            }
        }
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,fetchJson,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {page:Default<number,0>;read:Default<{seen:number}[],[]>}
const start=handler<void,State>((_,s)=>{s.page=1;});
const save=handler<{next:number},State>(({next},s)=>{s.read.push({seen:s.page});s.page=next;});
export const Pages=pattern((s:PatternState<State>)=>{
 const send=save(s);
 const answer=fetchJson<{next:number}>({url:s.page>0?`/?page=${s.page}`:undefined});
 return {start:start(s),send,pending:once(send,answer.result,s.page).pending};
});"#;
        let space = RuleSpace::install(&directory, &peer, code, |_| ()).await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;

        let verified = commonfabric_core_verify::verify_plan(&space.plan)?;
        let (&effect, definition) = space.plan.effects.first_key_value().unwrap();
        let name = std::str::from_utf8(definition.sink.index_key())?;
        let site = Site::from_plan(&verified, space.instance, RuleId(effect.0), name)?;
        let asked = Arc::new(Mutex::new(0));
        let mut registry = Registry::default();
        registry.register(
            SinkSpec {
                sink_id: [7; 32],
                ceiling: vec![],
                integrity: vec![],
                response_confidentiality: vec![],
                repeatable: true,
                idempotent: true,
                max_retries: 0,
                max_response_bytes: 4096,
            },
            Pages(asked.clone()),
            vec![SinkBinding {
                plan: verified.hash(),
                effect,
                name: name.into(),
                site: site.call_site,
                grant: [7; 32],
                lifetime: std::time::Duration::from_secs(60),
                demand_installer: Some(peer.session.principal),
            }],
        )?;
        turn.slot.live.as_mut().unwrap().application.effects = Arc::new(registry);
        let grant = Grant {
            id: [7; 32],
            kind: "send".into(),
            resource: [7; 32],
            grantee: commonfabric_core_kernel::Atom::User(crate::auth::did(
                &peer.session.principal.0,
            )),
            deadline: None,
        };
        space.edit(shared, &mut turn, |store| {
            LabelStore::open(store)?.write(store, |tx| tx.record_grant(grant))?;
            Ok(())
        })?;
        space.submit(shared, &mut turn, 1, &peer, "start")?;
        shared.deliver(turn);
        shared.tasks.close();
        tokio::time::timeout(std::time::Duration::from_secs(60), shared.tasks.wait()).await?;

        assert_eq!(*asked.lock().unwrap(), PAGES);
        let turn = shared.turn(space.id).await.unwrap();
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let read = store.read(|s| s.scan_relation(space.relation("seen")))?;
        assert_eq!(read.len(), PAGES);
        Ok(())
    }

    /// A pattern that searches the longest text that a field can hold, one
    /// part in each event. `once` sends all these events after one act.
    #[tokio::test]
    async fn a_pattern_searches_the_longest_text() -> HostResult<()> {
        use commonfabric_core_protocol::argument::Argument;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = include_str!("../../../../../patterns/dev/regression/long-text-in-parts.tsx");
        let space = RuleSpace::install(&directory, &peer, code, |_| ()).await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;

        let words = "word ".repeat(1_990);
        let last = "https://example.org/z";
        let mut text = format!("{words}https://example.org/a\n").repeat(106);
        text.truncate(1_048_576 - last.len());
        text.push_str(last);
        let text = Argument::Text(text.as_str().into());
        space.submit_with(shared, &mut turn, (1, &peer), "load", Some(text))?;
        shared.deliver(turn);
        shared.tasks.close();
        tokio::time::timeout(std::time::Duration::from_secs(60), shared.tasks.wait()).await?;

        let turn = shared.turn(space.id).await.unwrap();
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let links = store.read(|s| s.scan_relation(space.relation("url")))?;
        // The text has 105 whole lines, and a link in its last characters.
        assert_eq!(links.len(), 106);
        Ok(())
    }

    #[derive(Clone, Copy)]
    enum LocalRetry {
        Ended,
        ExhaustFuel,
        FailBesideWithdrawn,
        FailHeld,
        Refused,
        Revoke,
        /// A server that sent these events as the person who caused them has
        /// pinned one, and stopped before or after it tried it again. Somebody
        /// else's change is evaluated before the retry.
        OlderHeld,
        OlderEnded,
        Live,
        Restart,
        Busy,
        Legacy,
        Withdraw,
    }

    /// `once` runs as the creator of the instance, and an agent as the person
    /// whose commit asked for it.
    #[derive(Clone, Copy, PartialEq)]
    enum Call {
        Once,
        Agent,
    }

    /// A bound that a trigger query passes with `COPIES` rows and not with the
    /// few rows that a test adds itself. The callbacks that these tests use it
    /// for read the index, so that all rows of the list share the bound.
    const QUERY_FUEL: u64 = 2048;
    const COPIES: u64 = 256;

    /// One instance of a compiled pattern whose rules fire in its commits.
    #[derive(Clone)]
    pub(in crate::directory) struct RuleSpace {
        pub(in crate::directory) id: [u8; 32],
        pub(in crate::directory) instance: [u8; 32],
        plan: commonfabric_core_ir::plan::ExecutablePlan,
        pub(in crate::directory) hash: [u8; 32],
        lock: commonfabric_core_compiler::PlanLock,
        created: u64,
    }

    type CompiledRules = (
        commonfabric_core_compiler::CompileRequest,
        Box<commonfabric_core_compiler::CompiledPlan>,
    );

    fn compile_rules(code: &str) -> CompiledRules {
        compile_after(code, None)
    }

    /// Compiles the next version of the pattern that has `lock`, or a new one.
    fn compile_after(
        code: &str,
        lock: Option<commonfabric_core_compiler::PlanLock>,
    ) -> CompiledRules {
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), code.into())].into(),
            edits: Default::default(),
            lock_mode: match lock {
                Some(_) => LockMode::Update,
                None => LockMode::Init,
            },
            lock,
            limits: Default::default(),
        };
        let response = compile_in_process(&request);
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        (request, compiled)
    }

    impl RuleSpace {
        pub(in crate::directory) async fn install(
            directory: &super::super::Directory,
            peer: &Arc<Peer>,
            code: &str,
            edit: impl FnOnce(&mut commonfabric_core_ir::plan::ExecutablePlan),
        ) -> HostResult<Self> {
            Self::install_seeded(directory, peer, 3, code, edit).await
        }

        async fn install_seeded(
            directory: &super::super::Directory,
            peer: &Arc<Peer>,
            seed: u8,
            code: &str,
            edit: impl FnOnce(&mut commonfabric_core_ir::plan::ExecutablePlan),
        ) -> HostResult<Self> {
            Self::install_compiled(directory, peer, seed, compile_rules(code), edit).await
        }

        async fn install_compiled(
            directory: &super::super::Directory,
            peer: &Arc<Peer>,
            seed: u8,
            compiled: CompiledRules,
            edit: impl FnOnce(&mut commonfabric_core_ir::plan::ExecutablePlan),
        ) -> HostResult<Self> {
            let (id, _) = create_seeded(directory, peer, seed)?;
            Self::install_in(directory, peer, (id, 33), compiled, edit).await
        }

        /// Installs another pattern in the same space.
        async fn beside(
            &self,
            directory: &super::super::Directory,
            peer: &Arc<Peer>,
            code: &str,
        ) -> HostResult<Self> {
            let compiled = compile_rules(code);
            Self::install_in(directory, peer, (self.id, 34), compiled, |_| {}).await
        }

        /// Creates an instance in the space `id` for the event `n`.
        async fn install_in(
            directory: &super::super::Directory,
            peer: &Arc<Peer>,
            (id, n): (SpaceId, u8),
            (request, mut compiled): CompiledRules,
            edit: impl FnOnce(&mut commonfabric_core_ir::plan::ExecutablePlan),
        ) -> HostResult<Self> {
            use commonfabric_core_ir::plan;
            use commonfabric_core_store::schema::Value;
            let mut plan = plan::decode_executable(&compiled.plan_bytes)?;
            edit(&mut plan);
            let mut full = plan::decode_plan(&compiled.with_debug())?;
            full.executable = plan.clone();
            compiled.plan_bytes = plan::encode_executable(&plan)?;
            compiled.debug_frame = plan::encode_plan(&full)?.split_off(compiled.plan_bytes.len());
            compiled.plan_hash = plan::executable_hash(&plan)?.0;
            let hash = compiled.plan_hash;
            let lock = compiled.updated_lock.clone();
            let lineage = plan.header.lineage;
            let mut turn = directory.shared.turn(id).await.unwrap();
            turn.slot.wake(&directory.shared, id)?;
            let live = turn.slot.live.as_mut().unwrap();
            live.save_system(peer.session, lineage, request, compiled)?;
            let created = crate::lifecycle::now();
            let arguments = [
                (1, Value::Bytes(lineage.0.to_vec())),
                (2, Value::Record(Default::default())),
                (3, Value::Bool(false)),
            ];
            let message = crate::protocol::EventMessage {
                space: id.to_vec(),
                instance: live.instance.to_vec(),
                handler: SpaceVerbId::Instantiate as u32,
                client_event_id: vec![n; 32],
                plan: None,
                created_at_ms: created as f64,
                arguments: commonfabric_core_abi::space::arguments(&arguments.into()).unwrap(),
                evidence: None,
                session_values: vec![],
                owning_row: None,
                dependencies: vec![],
            };
            let made = live.admin(peer, &message, None, &Default::default());
            let Value::Bytes(instance) = made.unwrap() else {
                panic!("The creation returns no instance")
            };
            let instance = instance.try_into().unwrap();
            drop(turn);
            directory.park_idle(std::time::Duration::ZERO)?;
            Ok(Self {
                id,
                instance,
                plan,
                hash,
                lock,
                created,
            })
        }

        /// The relation whose rows have `field`.
        fn relation(&self, field: &str) -> commonfabric_core_store::schema::RelationKey {
            let mut fields = self.lock.fields.iter();
            let (&relation, _) = fields.find(|(_, f)| f.active.contains_key(field)).unwrap();
            self.key(relation)
        }

        fn key(&self, relation: u32) -> commonfabric_core_store::schema::RelationKey {
            commonfabric_core_store::schema::RelationKey {
                lineage: self.plan.header.lineage,
                relation: commonfabric_core_ir::plan::RelationId(relation),
            }
        }

        /// Calls the verb `name` without arguments as event `n`.
        fn submit(
            &self,
            shared: &Shared,
            turn: &mut Turn,
            n: u8,
            peer: &Arc<Peer>,
            name: &str,
        ) -> HostResult<()> {
            self.submit_with(shared, turn, (n, peer), name, None)
        }

        /// Calls the verb `name` as event `n`, with a value for its first field.
        fn submit_with(
            &self,
            shared: &Shared,
            turn: &mut Turn,
            event: (u8, &Arc<Peer>),
            name: &str,
            argument: Option<commonfabric_core_protocol::argument::Argument>,
        ) -> HostResult<()> {
            let refusal = self.refusal(shared, turn, event, name, argument)?;
            assert_eq!(refusal, None, "{name}");
            Ok(())
        }

        /// Makes the same call, and returns why the event was refused.
        fn refusal(
            &self,
            shared: &Shared,
            turn: &mut Turn,
            (n, peer): (u8, &Arc<Peer>),
            name: &str,
            argument: Option<commonfabric_core_protocol::argument::Argument>,
        ) -> HostResult<Option<crate::protocol::ReasonClass>> {
            let mut verbs = self.plan.interface.verbs.iter();
            let (verb, _) = verbs
                .find(|(_, v)| v.name.current.index_key() == name.as_bytes())
                .unwrap();
            let message = crate::protocol::EventMessage {
                space: self.id.to_vec(),
                instance: self.instance.to_vec(),
                handler: verb.0,
                client_event_id: vec![n; 32],
                plan: Some(self.hash),
                created_at_ms: self.created as f64,
                arguments: commonfabric_core_protocol::argument::encode_arguments(
                    &argument.map(|value| (0, value)).into_iter().collect(),
                )
                .unwrap(),
                evidence: None,
                session_values: vec![0; 4],
                owning_row: None,
                dependencies: vec![],
            };
            let mut refusal = None;
            turn.slot.update(|live| {
                let effects = live.application.effects.clone();
                let (live, outcome, publication) =
                    live.application_event(peer, &message, &shared.policy, &effects, None)?;
                if publication.is_none() {
                    refusal = Some(match outcome {
                        Some(Outcome::Refused { reason } | Outcome::Rejected { reason }) => {
                            reason.class()
                        }
                        Some(Outcome::Receipt(receipt)) => match &receipt.disposition {
                            call::Disposition::Refused { reason } => reason.class(),
                            other => panic!("{name}: {other:?}"),
                        },
                        other => panic!("{name}: {other:?}"),
                    });
                }
                Ok(live)
            })?;
            Ok(refusal)
        }

        /// Adds copies of a row of `relation` under the identifiers in
        /// `range`, or deletes them. No rule sees the change as a commit.
        fn copies(
            &self,
            shared: &Shared,
            turn: &mut Turn,
            relation: commonfabric_core_store::schema::RelationKey,
            range: std::ops::Range<u64>,
            add: bool,
        ) -> HostResult<()> {
            self.edit(shared, turn, |store| {
                let mut row = store.read(|s| s.scan_relation(relation))?.pop().unwrap();
                Ok(store.write(|w| {
                    for n in range {
                        row.id = [0; 32];
                        row.id[..8].copy_from_slice(&n.to_le_bytes());
                        if add {
                            w.upsert(relation, &row)?;
                        } else {
                            w.delete(relation, &row.id)?;
                        }
                    }
                    Ok(())
                })?)
            })
        }

        /// Changes the store without a commit that a rule could see.
        fn edit(
            &self,
            shared: &Shared,
            turn: &mut Turn,
            edit: impl FnOnce(&mut Store) -> HostResult<()>,
        ) -> HostResult<()> {
            turn.slot.update(|mut live| {
                let mut store = live.core.into_store()?;
                edit(&mut store)?;
                live.core = SpaceInstance::open(store, shared.policy.sender_role)?;
                shared.policy.configure(&mut live.core);
                live.application.clear_page();
                live.with_space_engine(|engine| engine.open_directory(live.core.store(), self.id))?;
                Ok(live)
            })
        }
    }

    #[tokio::test]
    async fn a_failed_trigger_query_is_reported_once_and_other_rules_still_fire() -> HostResult<()>
    {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type PatternState,type Default,type Wish} from "@commonfabric/pattern-language";
interface Task {text:string}
interface State {tasks:Default<Task[],[]>; marks:Default<{mark:string}[],[]>; saved:Default<{note:string}[],[]>}
interface Offered extends State {offer:Wish<string,"space","label">}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});s.marks.push({mark:"mark"});});
const save=handler<{text:string},State>(({text},s)=>{s.saved.push({note:text});});
export const Tasks=pattern((s:PatternState<Offered>)=>{
 const send=save(s);
 return {add:add(s),send,
 offered:once(send,{text:s.offer}).pending,
 marks:s.marks.map(mark=>({pending:once(send,{text:mark.mark}).pending})),
 tasks:s.tasks.map((task,index)=>({pending:once(send,{text:index<0?"":task.text}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &first, code, |plan| {
            for rule in plan.rules.values_mut() {
                rule.budget.fuel = QUERY_FUEL;
            }
        })
        .await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let markers = |turn: &Turn| -> HostResult<Vec<usize>> {
            let core = &turn.slot.live.as_ref().unwrap().core;
            let count = |rule: &commonfabric_core_ir::plan::RuleId| {
                let key = space.key(rule.0);
                Ok(core.store().read(|s| s.scan_relation(key))?.len())
            };
            space.plan.rules.keys().map(count).collect()
        };
        let reported = || {
            let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
            let rules = lines
                .into_iter()
                .filter(|l| l.starts_with("Rule did not run"));
            rules.collect::<Vec<_>>()
        };
        let outcomes = || -> HostResult<Vec<Vec<u8>>> {
            let path = super::super::sharded_path(&dir.path().join("data"), space.id);
            let db = rusqlite::Connection::open(path.join("space.sqlite"))?;
            let mut scans = db.prepare(
                "SELECT outcome FROM events WHERE outcome IN (x'64656C697665726564', x'6661696C6564') ORDER BY ingress",
            )?;
            let scans = scans.query_map([], |r| r.get(0))?;
            Ok(scans.collect::<Result<_, _>>()?)
        };

        space.submit(shared, &mut turn, 1, &first, "add")?;
        let before = markers(&turn)?;
        // The rule whose wish has no value waits, which is not a failure.
        assert_eq!(before.len(), 3);
        assert_eq!(before.iter().sum::<usize>(), 2, "{before:?}");
        assert_eq!(reported(), Vec::<String>::new());
        assert!(outcomes()?.iter().all(|o| o == b"delivered"));

        let tasks = space.relation("text");
        space.copies(shared, &mut turn, tasks, 0..COPIES, true)?;
        space.submit(shared, &mut turn, 2, &first, "add")?;
        let after = markers(&turn)?;
        assert_eq!(after.iter().sum::<usize>(), 3, "{after:?}");
        assert_eq!(outcomes()?.last().unwrap(), b"failed");
        let lines = reported();
        let [line] = &lines[..] else {
            panic!("{lines:?}")
        };
        let site = "Tasks/key:tasks/map:tasks/key:pending/once:save";
        let plan = crate::auth::hex(&space.hash);
        assert!(line.contains(site) && line.contains(&plan), "{line}");
        assert!(line.ends_with("it passed the fuel bound of 2048"), "{line}");

        space.submit(shared, &mut turn, 3, &first, "add")?;
        assert_eq!(outcomes()?.last().unwrap(), b"failed");
        assert_eq!(reported(), Vec::<String>::new(), "The cause is the same");

        space.copies(shared, &mut turn, tasks, 0..COPIES, false)?;
        space.submit(shared, &mut turn, 4, &first, "add")?;
        assert_eq!(outcomes()?.last().unwrap(), b"delivered");
        space.copies(shared, &mut turn, tasks, 0..COPIES, true)?;
        space.submit(shared, &mut turn, 5, &first, "add")?;
        assert_eq!(reported().len(), 1, "The query succeeded in between");
        Ok(())
    }

    #[tokio::test]
    async fn a_failed_row_is_reported_once_and_the_other_rows_still_fire() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; saved:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
const addFailing=handler<void,State>((_,s)=>{s.tasks.push({text:"fails"});});
const addLong=handler<void,State>((_,s)=>{s.tasks.push({text:"long"});});
const other=handler<void,State>((_,s)=>{s.saved.push({note:"other"});});
const mend=handler<void,State>((_,s)=>{for(const task of s.tasks) task.text="task";});
const save=handler<{text:string},State>(({text},s)=>{s.saved.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),addFailing:addFailing(s),addLong:addLong(s),other:other(s),mend:mend(s),send,
 tasks:s.tasks.map(task=>({pending:once(send,{text:
  task.text==="fails"?"x".repeat(-1):task.text==="long"?"x".repeat(4000):task.text}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &first, code, |plan| {
            for rule in plan.rules.values_mut() {
                rule.budget.fuel = QUERY_FUEL;
            }
        })
        .await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let marker = space.key(space.plan.rules.keys().next().unwrap().0);
        // The rows that a write loads when the rule has nothing left to do.
        let mut settled = None;
        for (n, (name, sent, reports)) in (1..).zip([
            ("add", 1, 0),
            ("other", 1, 0),
            ("addLong", 1, 1),
            ("other", 1, 0),
            ("mend", 2, 0),
            ("addFailing", 2, 1),
            ("add", 3, 0),
            ("other", 3, 0),
            // The change of one row sends the event that it lacked.
            ("mend", 4, 0),
            ("addFailing", 4, 1),
        ]) {
            crate::auth::LOGGED.with_borrow_mut(Vec::clear);
            let rows = rows_loaded(|| space.submit(shared, &mut turn, n, &first, name))?;
            if name == "other" && !crate::exec_core::cursor::check_loads() {
                // A row over its bound waits for a change to the list. Another
                // failure can end without one, so the list is read again.
                let settled = *settled.get_or_insert(rows);
                assert_eq!(rows > settled, sent == 3, "{n} {rows} {settled}");
            }
            let core = &turn.slot.live.as_ref().unwrap().core;
            let markers = core.store().read(|s| s.scan_relation(marker))?;
            assert_eq!(markers.len(), sent, "{n} {name}");
            let mut lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
            lines.retain(|line| line.starts_with("Rule "));
            assert_eq!(lines.len(), reports, "{n} {name} {lines:?}");
            let report = |line: &String| {
                line.starts_with("Rule left out rows of its list for one principal in ")
                    && line.contains(" failed: for some rows, it ")
            };
            assert!(lines.iter().all(report), "{lines:?}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_scan_that_waits_for_its_budget_remembers_a_failed_rule() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; marks:Default<{mark:string}[],[]>; saved:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});s.marks.push({mark:"mark"});});
const save=handler<{text:string},State>(({text},s)=>{s.saved.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),send,
 marks:s.marks.map(mark=>({pending:once(send,{text:mark.mark}).pending})),
 tasks:s.tasks.map((task,index)=>({pending:once(send,{text:index<0?"":task.text}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &first, code, |plan| {
            for rule in plan.rules.values_mut() {
                rule.budget.fuel = QUERY_FUEL;
                rule.budget.effects = 1;
            }
        })
        .await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let start = crate::lifecycle::now();
        turn.slot.live.as_mut().unwrap().application.issue_time = Some(start);
        space.submit(shared, &mut turn, 1, &first, "add")?;
        let tasks = space.relation("text");
        space.copies(shared, &mut turn, tasks, 0..COPIES, true)?;
        space.submit(shared, &mut turn, 2, &first, "add")?;
        space.copies(shared, &mut turn, tasks, 0..COPIES, false)?;

        let live = turn.slot.live.as_ref().unwrap();
        let (&ingress, &at) = live.application.issue_deadlines.first_key_value().unwrap();
        let path = super::super::sharded_path(&dir.path().join("data"), space.id);
        let path = path.join("space.sqlite");
        let scan = super::super::restore::deferred_scan(&path, ingress)?.unwrap();
        assert_eq!((scan.targets.len(), scan.failed.len()), (1, 1));
        // The retry sends the event that waited. The other query now
        // succeeds, but its rule did not run for the commit of this scan.
        turn.slot.update(|mut live| {
            live.application.issue_time = Some(at);
            let scan = live.drain_issue_scan(Some(ingress), Some(&first), &shared.policy)?;
            Ok(scan.0)
        })?;
        assert!(super::super::restore::deferred_scan(&path, ingress)?.is_none());
        let outcome: Vec<u8> = rusqlite::Connection::open(&path)?.query_row(
            "SELECT outcome FROM events WHERE ingress=?",
            [ingress],
            |r| r.get(0),
        )?;
        assert_eq!(outcome, b"failed");
        Ok(())
    }

    #[tokio::test]
    async fn a_scan_waits_while_its_plan_cannot_run() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {marks:Default<{mark:string}[],[]>; saved:Default<number,0>}
const add=handler<void,State>((_,s)=>{s.marks.push({mark:"mark"});});
const save=handler<{text:string},State>((_,s)=>{s.saved=s.saved+1;});
const Total=pattern((s:PatternState<{saved:number}>)=>({[UI]:<b>{s.saved}</b>}));
export const Marks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),send,[UI]:<p><Total saved={s.saved}/></p>,
 marks:s.marks.map(mark=>({pending:once(send,{text:mark.mark}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &first, code, |plan| {
            for rule in plan.rules.values_mut() {
                rule.budget.effects = 1;
            }
        })
        .await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let start = crate::lifecycle::now();
        turn.slot.live.as_mut().unwrap().application.issue_time = Some(start);
        // The rule may send one event, so the second one waits.
        space.submit(shared, &mut turn, 1, &first, "add")?;
        space.submit(shared, &mut turn, 2, &first, "add")?;
        let live = turn.slot.live.as_ref().unwrap();
        let (&ingress, &at) = live.application.issue_deadlines.first_key_value().unwrap();
        let path = super::super::sharded_path(&dir.path().join("data"), space.id);
        let path = path.join("space.sqlite");

        let db = rusqlite::Connection::open(&path)?;
        let rename = |from: [u8; 32], to: [u8; 32]| {
            db.execute("UPDATE plans SET hash = ? WHERE hash = ?", [to, from])
        };
        let retry = |turn: &mut Turn| {
            turn.slot.update(|mut live| {
                live.application.issue_time = Some(at);
                live.application.plans = Default::default();
                let scan = live.drain_issue_scan(Some(ingress), Some(&first), &shared.policy)?;
                Ok(scan.0)
            })
        };
        let sub = space.plan.sub_plans.values().next().unwrap();
        let commonfabric_core_ir::plan::SubPlanTarget::Plan { hash } = sub.target else {
            panic!("{sub:?}")
        };
        // This build refuses an import.
        let refused = &commonfabric_core_verify::REFUSED;
        refused.lock().unwrap().insert(hash);
        retry(&mut turn)?;
        assert!(super::super::restore::deferred_scan(&path, ingress)?.is_some());

        // The log names the import and the plan that links it, once for each
        // time the space opens.
        let refusals = || {
            let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
            let refusals = lines.into_iter().filter(|l| l.starts_with("Plan "));
            refusals.collect::<Vec<_>>()
        };
        drop(turn);
        directory.park_idle(std::time::Duration::ZERO)?;
        refusals();
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let live = turn.slot.live.as_ref().unwrap();
        assert!(live.withheld(&first, space.instance, None).is_some());
        assert!(live.withheld(&first, space.instance, None).is_some());
        let lines = refusals();
        assert_eq!(lines.len(), 2, "{lines:?}");
        for plan in [hash.0, space.hash] {
            let plan = format!("Plan {} refused: ", crate::auth::hex(&plan));
            assert!(lines.iter().any(|l| l.starts_with(&plan)), "{lines:?}");
        }
        refused.lock().unwrap().remove(&hash);

        // An import is missing.
        assert_eq!(rename(hash.0, [0; 32])?, 1);
        assert!(retry(&mut turn).is_err());
        assert!(super::super::restore::deferred_scan(&path, ingress)?.is_some());

        assert_eq!(rename([0; 32], hash.0)?, 1);
        shared.reopen_fenced(turn);
        assert!(!shared.fenced(space.id));
        let mut turn = shared.turn(space.id).await.unwrap();
        retry(&mut turn)?;
        assert!(super::super::restore::deferred_scan(&path, ingress)?.is_none());
        let outcome: Vec<u8> = db.query_row(
            "SELECT outcome FROM events WHERE ingress=?",
            [ingress],
            |r| r.get(0),
        )?;
        assert_eq!(outcome, b"delivered");
        Ok(())
    }

    #[tokio::test]
    async fn a_change_in_another_space_waits_for_a_rule_whose_plan_is_refused() -> HostResult<()> {
        use commonfabric_core_ir::plan::{PlanHash, RulePrincipal, Scope};
        use commonfabric_core_store::events::EventTarget;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(2),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type PatternState,type PerSpace,type Default} from "@commonfabric/pattern-language";
interface State {incoming:PerSpace<Default<string,"">>; stamp:PerSpace<Default<string,"">>}
const save=handler<{text:string},State>(({text},s)=>{s.stamp=text;});
export const Work=pattern((s:PatternState<State>)=>{
 const send=save(s);
 const saved=once(send,{text:s.incoming},s.incoming);
 return {send,stamp:s.stamp,pending:saved.pending};
});"#;
        let space = RuleSpace::install(&directory, &first, code, |_| ()).await?;
        let mut rules = space.plan.rules.values().map(|rule| &rule.principal);
        assert!(rules.any(|p| matches!(
            p,
            RulePrincipal::Writer {
                scope: Scope::PerSpace,
                ..
            }
        )));

        let code = r#"
import {pattern,handler,type PatternState,type PerSpace,type Default} from "@commonfabric/pattern-language";
interface State {count:PerSpace<Default<number,0>>}
const add=handler<void,State>((_,s)=>{s.count=s.count+1;});
export const Source=pattern((s:PatternState<State>)=>({add:add(s),count:s.count}));"#;
        let source = RuleSpace::install_seeded(&directory, &first, 5, code, |_| ()).await?;
        let path = super::super::sharded_path(&dir.path().join("data"), source.id);
        let path = path.join("space.sqlite");
        let pinned = super::super::sharded_path(&dir.path().join("data"), space.id);
        let pinned = pinned.join("space.sqlite");
        let writer = RuleWriter::new(first.session.principal, None);
        let targets = [space.id].into();
        let queue = &shared.catalog;
        let refused = &commonfabric_core_verify::REFUSED;
        refused.lock().unwrap().insert(PlanHash(space.hash));
        let pins = || -> HostResult<usize> {
            let db = rusqlite::Connection::open(&pinned)?;
            Ok(db.query_row("SELECT count(*) FROM queued_issues", [], |r| r.get(0))?)
        };
        // A later change of the same source replaces the one that waits, and the
        // event of a person that waited with it is refused (VIEW-95).
        let mut cuts = Vec::new();
        for (n, events) in [(1, 1), (2, 0), (3, 0)] {
            let mut turn = shared.turn(source.id).await?;
            turn.slot.wake(shared, source.id)?;
            source.submit(shared, &mut turn, n, &first, "add")?;
            drop(turn);
            directory.park_idle(std::time::Duration::ZERO)?;
            let read = commonfabric_core_store::binding::ParkedRead::open(&path)?;
            let position = (read.head().generation, read.head().space_position);
            let cut = RuleCut {
                source: source.id,
                generation: position.0,
                position: position.1,
            };
            assert!(!cuts.contains(&cut));
            cuts.push(cut);
            queue.queue_rules(source.id, position, &writer, &targets)?;
            if n == 1 {
                // The event that runs as the creator holds nothing. The next
                // evaluation finds it again.
                let cause = queue.pending_rules(None)?[0].id;
                for creator in [false, true] {
                    let target = EventTarget {
                        instance: space.instance,
                        handler: 0,
                        owning_row: Some([7 + u8::from(creator); 32]),
                    };
                    super::super::restore::issue_writers(
                        &pinned,
                        None,
                        Some(cause),
                        (&writer, 0, creator),
                        [target].into_iter(),
                    )?;
                }
            }
            shared.resume_cut(cut, None)?;
            shared.rules_rest(space.id).await;
            let waiting = queue.pending_rules(None)?.into_iter().map(|r| r.cut);
            assert!(waiting.eq([cut]));
            assert_eq!(pins()?, events);
        }

        // A change that can have installed another plan takes up the rule.
        refused.lock().unwrap().remove(&PlanHash(space.hash));
        directory.park_idle(std::time::Duration::ZERO)?;
        let mut turn = shared.turn(space.id).await?;
        turn.slot.wake(shared, space.id)?;
        let live = turn.slot.live.as_mut().unwrap();
        live.publication_changed(true)?;
        drop(turn);
        shared.rules_rest(space.id).await;
        assert!(queue.pending_rules(None)?.is_empty());
        let completed = cuts
            .into_iter()
            .map(|cut| shared.completed_rule_count(cut, space.id));
        assert!(completed.eq([1, 1, 1]));
        Ok(())
    }

    /// A change that is no longer the last one is refused. Each evaluation finds
    /// this again while the rule waits for a plan.
    #[tokio::test]
    async fn a_waiting_rule_records_one_refusal_for_each_change() -> HostResult<()> {
        use super::super::catalog::PendingRule;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type PatternState,type PerSpace,type Default} from "@commonfabric/pattern-language";
interface State {incoming:PerSpace<Default<string,"">>; copied:PerSpace<Default<string,"">>}
const save=handler<{text:string},State>(({text},s)=>{s.copied=text;});
export const Work=pattern((s:PatternState<State>)=>{
 const send=save(s);
 const saved=once(send,{text:s.incoming},s.incoming);
 return {send,copied:s.copied,pending:saved.pending};
});"#;
        let space = RuleSpace::install(&directory, &first, code, |_| ()).await?;
        let hash = commonfabric_core_ir::plan::PlanHash(space.hash);
        let change = |position: u64| PendingRule {
            id: position as i64,
            consumer: space.id,
            cut: RuleCut {
                source: [9; 32],
                generation: 0,
                position,
            },
            writer: RuleWriter::new(first.session.principal, None),
            depth: 0,
        };
        let file = super::super::sharded_path(&dir.path().join("data"), space.id);
        let database = rusqlite::Connection::open(file.join("space.sqlite"))?;
        // The refusal of a rule as a whole names no handler of the plan and no
        // row.
        let refusals = || -> HostResult<usize> {
            Ok(database.query_row(
                "SELECT count(*) FROM events WHERE substr(target,33)=? AND retry_key NOT NULL",
                [(u32::MAX - 4).to_le_bytes()],
                |row| row.get(0),
            )?)
        };
        let refused = &commonfabric_core_verify::REFUSED;
        for (accepted, position, recorded) in [(false, 1, 1), (false, 2, 2), (true, 2, 2)] {
            if accepted {
                refused.lock().unwrap().remove(&hash);
            } else {
                refused.lock().unwrap().insert(hash);
            }
            directory.park_idle(std::time::Duration::ZERO)?;
            let mut turn = shared.turn(space.id).await.unwrap();
            turn.slot.wake(shared, space.id)?;
            for _ in 0..2 {
                let mut waits = false;
                turn.slot.update(|live| {
                    let held = BTreeSet::new();
                    let cause = change(position);
                    let live =
                        live.fire_space_issues(&cause, None, false, &held, &shared.policy)?;
                    waits = live.1.is_some();
                    Ok(live.0)
                })?;
                assert_eq!(waits, !accepted);
                assert_eq!(refusals()?, recorded);
            }
        }
        Ok(())
    }

    thread_local! {
        static LOADED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// The rows that this thread's projections load while `run` runs.
    fn rows_loaded(run: impl FnOnce() -> HostResult<()>) -> HostResult<usize> {
        use super::super::measurement::{OBSERVER, Observation};
        OBSERVER.get_or_init(|| {
            |event| {
                if let Observation::Rows(rows) = event {
                    LOADED.set(LOADED.get() + rows);
                }
            }
        });
        LOADED.set(0);
        run()?;
        Ok(LOADED.get())
    }

    #[tokio::test]
    async fn a_write_that_no_rule_reads_loads_nothing_for_the_rules() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let code = r#"
import {pattern,handler,once,type PatternState,type Default,type PerSpace} from "@commonfabric/pattern-language";
interface Task {text:string}
interface State {tasks:Default<Task[],[]>; stamp:PerSpace<Default<string,"">>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
const fire=handler<void,State>((_,s)=>{s.tasks.push({text:"fire"});});
const other=handler<void,State>((_,s)=>{s.stamp="other";});
const save=handler<{text:string},State>(({text},s)=>{s.stamp=text;});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),fire:fire(s),other:other(s),send,
 tasks:s.tasks.map(task=>({pending:once(send,task.text==="fire"?{text:task.text}:undefined).pending}))};
});"#;
        let mut loads = vec![];
        for size in [20, 200] {
            let dir = tempfile::tempdir()?;
            let policy = super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            };
            let directory = super::super::Directory::open(dir.path(), policy)?;
            let shared = &directory.shared;
            let space = RuleSpace::install(&directory, &first, code, |_| {}).await?;
            let mut turn = shared.turn(space.id).await.unwrap();
            turn.slot.wake(shared, space.id)?;
            space.submit(shared, &mut turn, 1, &first, "add")?;
            let tasks = space.relation("text");
            space.copies(shared, &mut turn, tasks, 0..size, true)?;
            let mut n = 1;
            let mut load = |name: &str| {
                n += 1;
                rows_loaded(|| space.submit(shared, &mut turn, n, &first, name))
            };
            let rows = ["add", "other", "fire", "other"].map(&mut load);
            loads.push(rows.into_iter().collect::<HostResult<Vec<_>>>()?);
            let core = &turn.slot.live.as_ref().unwrap().core;
            let marker = space.key(space.plan.rules.keys().next().unwrap().0);
            assert_eq!(core.store().read(|s| s.scan_relation(marker))?.len(), 1);
        }
        let [small, large] = &loads[..] else {
            unreachable!()
        };
        // The check evaluates the rules that the loop skips.
        if crate::exec_core::cursor::check_loads() {
            return Ok(());
        }
        assert_eq!(small[1], large[1], "{loads:?}");
        assert_eq!(small[3], large[3], "{loads:?}");
        // A write that sends no event reads the list once. An event that was
        // sent needs a second read, which finds no further event.
        assert!((200..2 * 200).contains(&large[0]), "{loads:?}");
        assert!((2 * 200..3 * 200).contains(&large[2]), "{loads:?}");
        Ok(())
    }

    #[tokio::test]
    async fn a_lookup_in_a_list_with_nullable_fields_loads_only_its_rows() -> HostResult<()> {
        use commonfabric_core_store::schema::Value;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let code = r#"
import {pattern,handler,type PatternState,type Default,type PerSpace} from "@commonfabric/pattern-language";
interface Issue {title:string; closed:string|null; rank?:number|null}
interface State {issues:Default<Issue[],[]>; seen:PerSpace<Default<string,"">>}
const fill=handler<void,State>((_,s)=>{s.issues.push({title:"copy",closed:"2026-01-02",rank:1});});
const add=handler<void,State>((_,s)=>{s.issues.push({title:"open",closed:null,rank:-0});});
const byNull=handler<void,State>((_,s)=>{s.seen=`null ${s.issues.filter((i)=>i.closed===null).map((i)=>i.title).join(" ")}`;});
const byRank=handler<void,State>((_,s)=>{s.seen=`rank ${s.issues.filter((i)=>i.rank===0).map((i)=>i.title).join(" ")}`;});
const byTitle=handler<void,State>((_,s)=>{s.seen=`title ${s.issues.filter((i)=>i.title==="open").map((i)=>i.title).join(" ")}`;});
const byStart=handler<void,State>((_,s)=>{s.seen=`start ${s.issues.filter((i)=>i.title.startsWith("o")).map((i)=>i.title).join(" ")}`;});
export const Issues=pattern((s:PatternState<State>)=>({fill:fill(s),add:add(s),byNull:byNull(s),byRank:byRank(s),byTitle:byTitle(s),byStart:byStart(s)}));"#;
        let (mut loads, mut scans) = (vec![], vec![]);
        for size in [20, 200] {
            let dir = tempfile::tempdir()?;
            let policy = super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            };
            let directory = super::super::Directory::open(dir.path(), policy)?;
            let shared = &directory.shared;
            let space = RuleSpace::install(&directory, &first, code, |_| {}).await?;
            let mut turn = shared.turn(space.id).await.unwrap();
            turn.slot.wake(shared, space.id)?;
            space.submit(shared, &mut turn, 1, &first, "fill")?;
            space.copies(shared, &mut turn, space.relation("closed"), 0..size, true)?;
            space.submit(shared, &mut turn, 2, &first, "add")?;
            for (n, verb, seen) in [
                (3, "byNull", "null open"),
                (4, "byRank", "rank open"),
                (5, "byTitle", "title open"),
                (6, "byStart", "start open"),
            ] {
                let rows = rows_loaded(|| space.submit(shared, &mut turn, n, &first, verb))?;
                if verb == "byStart" {
                    scans.push(rows);
                } else {
                    loads.push(rows);
                }
                let core = &turn.slot.live.as_ref().unwrap().core;
                let rows = core
                    .store()
                    .read(|s| s.scan_relation(space.relation("seen")))?;
                let expected = Value::text(&seen.into());
                assert!(rows[0].fields.values().any(|v| *v == expected), "{rows:?}");
            }
        }
        if !crate::exec_core::cursor::check_loads() {
            assert_eq!(loads[..3], loads[3..]);
            assert!(loads.iter().all(|&rows| rows < 20), "{loads:?}");
        }
        // No index serves a test of the first letters, so it reads each row.
        assert!(scans[0] > 20 && scans[1] > 200, "{scans:?}");
        Ok(())
    }

    #[tokio::test]
    async fn a_rule_loads_only_the_lists_that_it_reads() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let code = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; unread:Default<{note:string}[],[]>; saved:Default<{copy:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
const fill=handler<void,State>((_,s)=>{s.unread.push({note:"note"});});
const save=handler<{text:string},State>(({text},s)=>{const copy=text;const old=s.saved.find(row=>row.copy===copy);if(!old)s.saved.push({copy});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),fill:fill(s),send,unread:s.unread.map(row=>row.note),
 tasks:s.tasks.map(task=>({pending:once(send,{text:task.text}).pending}))};
});"#;
        let mut loads = vec![];
        // The last space has a row that no load without a session admits.
        for (size, refused) in [(20, false), (200, false), (20, true)] {
            let dir = tempfile::tempdir()?;
            let policy = super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            };
            let directory = super::super::Directory::open(dir.path(), policy)?;
            let shared = &directory.shared;
            let space = RuleSpace::install(&directory, &first, code, |plan| {
                for rule in plan.rules.values_mut() {
                    rule.budget.effects = 1;
                }
            })
            .await?;
            // The handler of the rule reads a list through an index.
            let rule = space.plan.rules.values().next().unwrap();
            let seeks = commonfabric_core_exec::eval::indexed::handler_seeks(
                &space.plan,
                &space.plan.handlers[&rule.handler],
            );
            assert_eq!(seeks.unwrap().len(), 1);
            let mut turn = shared.turn(space.id).await.unwrap();
            turn.slot.wake(shared, space.id)?;
            let start = crate::lifecycle::now();
            turn.slot.live.as_mut().unwrap().application.issue_time = Some(start);
            space.submit(shared, &mut turn, 1, &first, "fill")?;
            space.copies(shared, &mut turn, space.relation("note"), 0..size, true)?;
            let marker = space.key(space.plan.rules.keys().next().unwrap().0);
            let sent = |turn: &Turn| -> HostResult<usize> {
                let core = &turn.slot.live.as_ref().unwrap().core;
                Ok(core.store().read(|s| s.scan_relation(marker))?.len())
            };
            let mut rows = vec![];
            for (n, events) in [(2, 1), (3, 1)] {
                rows.push(rows_loaded(|| {
                    space.submit(shared, &mut turn, n, &first, "add")
                })?);
                assert_eq!(sent(&turn)?, events);
            }
            if refused {
                space.edit(shared, &mut turn, |store| {
                    use commonfabric_core_kernel::{Atom, ExchangeUnit, FactoredLabel};
                    use commonfabric_core_store::labels::LabelStore;
                    let reader = vec![vec![Atom::User("reader".into())]];
                    let unit = ExchangeUnit::new(reader, vec![], vec![])?;
                    let shape = FactoredLabel::new(Default::default(), vec![unit])?;
                    let class = LabelStore::open(store)?
                        .write(store, |tx| tx.intern_class_shape(&shape))?;
                    let unread = space.relation("note");
                    let mut row = store.read(|s| s.scan_relation(unread))?.pop().unwrap();
                    row.labels.existence = class;
                    Ok(store.write(|w| w.upsert(unread, &row))?)
                })?;
            }
            // The second event is held. The server sends it later without the
            // session that caused it.
            rows.push(rows_loaded(|| {
                turn.slot.update(|mut live| {
                    let deadlines = &live.application.issue_deadlines;
                    let (&ingress, &at) = deadlines.first_key_value().unwrap();
                    live.application.issue_time = Some(at);
                    Ok(live
                        .drain_issue_scan(Some(ingress), None, &shared.policy)?
                        .0)
                })
            })?);
            assert_eq!(sent(&turn)?, if refused { 1 } else { 2 });
            let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
            let unloaded = |line: &&String| line.contains("the rows could not be loaded");
            assert_eq!(lines.iter().filter(unloaded).count(), usize::from(refused));
            loads.push(rows);
        }
        if !crate::exec_core::cursor::check_loads() {
            assert!(loads[0].iter().all(|&rows| rows > 0), "{loads:?}");
            assert_eq!(loads[0], loads[1]);
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_rule_over_its_bound_waits_for_a_change_to_its_rows() -> HostResult<()> {
        use commonfabric_core_store::members::Subject;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let (_b, second, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let code = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; unread:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
const other=handler<void,State>((_,s)=>{s.unread.push({note:"other"});});
const save=handler<{text:string},State>(({text},s)=>{s.unread.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),other:other(s),send,
 tasks:s.tasks.map((task,index)=>({pending:once(send,{text:index<0?"":task.text}).pending}))};
});"#;
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let space = RuleSpace::install(&directory, &first, code, |plan| {
            for rule in plan.rules.values_mut() {
                rule.budget.fuel = QUERY_FUEL;
            }
        })
        .await?;
        let path = super::super::sharded_path(&dir.path().join("data"), space.id);
        let mut store = Store::open(path.join("space.sqlite"))?;
        let member = Subject::Principal(second.session.principal);
        store.set_member(member, Some(Role::Writer))?;
        store.park()?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let tasks = space.relation("text");
        let marker = space.key(space.plan.rules.keys().next().unwrap().0);
        let sent = |turn: &Turn| -> HostResult<usize> {
            let core = &turn.slot.live.as_ref().unwrap().core;
            Ok(core.store().read(|s| s.scan_relation(marker))?.len())
        };
        let scan = || -> HostResult<Vec<u8>> {
            let db = rusqlite::Connection::open(path.join("space.sqlite"))?;
            Ok(db.query_row(
                "SELECT outcome FROM events WHERE outcome IN (x'64656C697665726564', x'6661696C6564') ORDER BY ingress DESC LIMIT 1",
                [],
                |r| r.get(0),
            )?)
        };
        let reported = || {
            let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
            let rules = lines.iter().filter(|l| l.starts_with("Rule did not run"));
            rules.count()
        };

        space.submit(shared, &mut turn, 1, &first, "add")?;
        assert_eq!(sent(&turn)?, 1);
        space.copies(shared, &mut turn, tasks, 0..COPIES, true)?;
        space.submit(shared, &mut turn, 2, &first, "add")?;
        assert_eq!((reported(), scan()?), (1, b"failed".to_vec()));
        // The rule runs as the creator, whoever commits, and fails the same way.
        for (n, peer) in [(3, &first), (4, &second), (5, &second)] {
            let rows = rows_loaded(|| space.submit(shared, &mut turn, n, peer, "other"))?;
            if !crate::exec_core::cursor::check_loads() {
                assert!(rows < COPIES as usize, "{rows}");
            }
            assert_eq!((reported(), scan()?), (0, b"failed".to_vec()));
        }
        assert_eq!(sent(&turn)?, 1);

        space.copies(shared, &mut turn, tasks, 0..COPIES, false)?;
        space.submit(shared, &mut turn, 6, &first, "other")?;
        assert_eq!((reported(), scan()?), (0, b"delivered".to_vec()));
        assert_eq!(sent(&turn)?, 2);
        Ok(())
    }

    #[tokio::test]
    async fn a_rule_runs_again_when_anything_its_query_reads_changes() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let code = r#"
import {pattern,handler,once,type PatternState,type Default,type PerSpace} from "@commonfabric/pattern-language";
interface Task {text:string}
interface State {tasks:Default<Task[],[]>; open:PerSpace<Default<boolean,false>>; unread:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
const other=handler<void,State>((_,s)=>{s.unread.push({note:"other"});});
const start=handler<void,State>((_,s)=>{s.open=true;});
const one=handler<{text:string},State>(({text},s)=>{s.unread.push({note:text});});
const two=handler<{text:string},State>(({text},s)=>{s.unread.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const before=one(s), after=two(s);
 return {add:add(s),other:other(s),start:start(s),before,after,
 tasks:s.tasks.map(task=>{
  const sent=once(before,s.open?{text:task.text}:undefined);
  const next=once(after,sent.result===true?{text:task.text}:undefined);
  return {pending:next.pending};
 })};
});"#;
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let space = RuleSpace::install(&directory, &first, code, |_| {}).await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let results = |turn: &super::super::Turn| -> HostResult<Vec<usize>> {
            let core = &turn.slot.live.as_ref().unwrap().core;
            let markers = space.plan.rules.keys().map(|rule| space.key(rule.0));
            markers
                .map(|key| Ok(core.store().read(|s| s.scan_relation(key))?.len()))
                .collect()
        };
        for (n, name) in (1..).zip(["add", "other", "other"]) {
            space.submit(shared, &mut turn, n, &first, name)?;
            assert_eq!(results(&turn)?, [0, 0], "{name}");
        }
        space.submit(shared, &mut turn, 4, &first, "start")?;
        assert_eq!(results(&turn)?, [1, 1]);
        space.submit(shared, &mut turn, 5, &first, "other")?;
        space.submit(shared, &mut turn, 6, &first, "add")?;
        assert_eq!(results(&turn)?, [2, 2]);
        // No batch records this row, so only the count of such writes shows it.
        space.submit(shared, &mut turn, 7, &first, "other")?;
        space.copies(shared, &mut turn, space.relation("text"), 0..1, true)?;
        space.submit(shared, &mut turn, 8, &first, "other")?;
        assert_eq!(results(&turn)?, [3, 3]);
        Ok(())
    }

    #[tokio::test]
    async fn a_rule_over_personal_rows_runs_for_each_writer() -> HostResult<()> {
        use commonfabric_core_store::members::Subject;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let (_b, second, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let code = r#"
import {pattern,handler,once,type PatternState,type Default,type PerSpace,type PerUser} from "@commonfabric/pattern-language";
interface State {mine:PerUser<Default<{text:string}[],[]>>; open:PerSpace<Default<boolean,false>>; saved:PerSpace<Default<number,0>>; unread:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.mine.push({text:"mine"});});
const start=handler<void,State>((_,s)=>{s.open=true;});
const other=handler<void,State>((_,s)=>{s.unread.push({note:"other"});});
const save=handler<{text:string},State>((_,s)=>{s.saved+=1;});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),start:start(s),other:other(s),send,
 mine:s.mine.map(row=>({pending:once<PerUser<boolean>>(send,s.open?{text:row.text}:undefined).pending}))};
});"#;
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let space = RuleSpace::install(&directory, &first, code, |_| {}).await?;
        let path = super::super::sharded_path(&dir.path().join("data"), space.id);
        let mut store = Store::open(path.join("space.sqlite"))?;
        let member = Subject::Principal(second.session.principal);
        store.set_member(member, Some(Role::Writer))?;
        store.park()?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let marker = space.key(space.plan.rules.keys().next().unwrap().0);
        // The first writer has no row, so opening the list sends nothing. The
        // rule still has to run for the second writer, who has one.
        for (n, (peer, name, sent)) in (1..).zip([
            (&second, "add", 0),
            (&first, "start", 0),
            (&first, "other", 0),
            (&second, "other", 1),
            (&first, "add", 2),
        ]) {
            space.submit(shared, &mut turn, n, peer, name)?;
            let core = &turn.slot.live.as_ref().unwrap().core;
            let rows = core.store().read(|s| s.scan_relation(marker))?;
            assert_eq!(rows.len(), sent, "{n}: {name}");
        }
        Ok(())
    }

    const BOARD: &str = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {n:Default<number,0>}
const add=handler<void,State>((_,s)=>{s.n+=1;});
export const Board=pattern((s:PatternState<State>)=>({n:s.n,add:add(s)}));"#;

    const WATCHER: &str = r#"
import {pattern,handler,once,type PatternState,type Default,type InstanceRef} from "@commonfabric/pattern-language";
type Board=InstanceRef<{n:number}>;
interface State {board?:Board; saved:Default<{n:number}[],[]>}
const connect=handler<{board:Board},State>(({board},s)=>{s.board=board;});
const leave=handler<void,State>((_,s)=>{s.board=undefined;});
const save=handler<{n:number},State>(({n},s)=>{s.saved.push({n});});
export const Watcher=pattern((s:PatternState<State>)=>{
 const {board}=s;
 const send=save(s);
 const n=board===undefined?0:board.n;
 return {connect:connect(s),leave:leave(s),send,
 saved:once(send,n>0?{n}:undefined,`${n}`).pending};
});"#;

    const ASKING_WATCHER: &str = r#"
import {pattern,handler,agent,type PatternState,type Default,type InstanceRef} from "@commonfabric/pattern-language";
type Board=InstanceRef<{n:number}>;
interface State {board?:Board; notes:Default<{n:number}[],[]>}
const connect=handler<{board:Board},State>(({board},s)=>{s.board=board;});
const leave=handler<void,State>((_,s)=>{s.board=undefined;});
const note=handler<void,State>((_,s)=>{s.notes.push({n:1});});
export const Watcher=pattern((s:PatternState<State>)=>{
 const {board}=s;
 const n=board===undefined?0:board.n;
 return {connect:connect(s),leave:leave(s),note:note(s),
 asked:agent<string>(n>0?{prompt:"Look",key:`${n}`}:undefined).pending};
});"#;

    /// `WATCHER` with a rule that sends nothing before `start`.
    fn started_watcher() -> String {
        WATCHER
            .replace("saved:Default", "starts:Default<{on:boolean}[],[]>; saved:Default")
            .replace(
                "const leave=",
                "const start=handler<void,State>((_,s)=>{s.starts.push({on:true});});\nconst leave=",
            )
            .replace("leave:leave(s),", "leave:leave(s),start:start(s),")
            .replace("once(send,n>0?", "once(send,s.starts.length>0&&n>0?")
    }

    const RELAY: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Board=InstanceRef<{n:number}>;
interface State {board?:Board}
const connect=handler<{board:Board},State>(({board},s)=>{s.board=board;});
export const Relay=pattern((s:PatternState<State>)=>{
 const {board}=s;
 return {n:board===undefined?0:board.n,connect:connect(s)};
});"#;

    /// A directory whose spaces have rules that read other spaces.
    fn open_watched(dir: &std::path::Path) -> HostResult<super::super::Directory> {
        super::super::Directory::open(dir, three_spaces())
    }

    fn three_spaces() -> super::super::CreationPolicy {
        super::super::CreationPolicy {
            default: Some(3),
            ..Default::default()
        }
    }

    impl RuleSpace {
        /// Calls the verb `name` as event `n` and tells the other spaces, as a
        /// request of `peer` does. The argument is a reference to `to`.
        fn act(
            &self,
            shared: &Arc<Shared>,
            turn: &mut Turn,
            (n, peer): (u8, &Arc<Peer>),
            name: &str,
            to: Option<&RuleSpace>,
        ) -> HostResult<()> {
            turn.slot.wake(shared, self.id)?;
            let argument = to.map(|to| {
                // A session can pass on only what the server has shown to it.
                peer.ids.lock().unwrap().sent(to.id, to.instance);
                commonfabric_core_protocol::argument::Argument::ExternalInstance {
                    space: to.id,
                    instance: to.instance,
                }
            });
            self.submit_with(shared, turn, (n, peer), name, argument)?;
            shared.finish_sources(turn.slot.live.as_mut().unwrap())?;
            shared.invalidate_from(self.id, Some(RuleCause::session(peer)))
        }

        /// Connects the effects with the names in `services`, which has to include
        /// "model", to services that answer at once and record their number in
        /// `asked`. Returns the relation of the answers of the model.
        fn connect_services(
            &self,
            shared: &Shared,
            turn: &mut Turn,
            creator: &Peer,
            services: &[(u8, &str)],
            asked: &Arc<Mutex<Vec<u8>>>,
        ) -> HostResult<commonfabric_core_store::schema::RelationKey> {
            use crate::connectors::{Connector, Delivery, Registry, Reply, SinkBinding};
            use commonfabric_core_exec::outbox::{SinkSpec, derived::Site};
            use commonfabric_core_ir::{identity::SiteId, plan::RuleId};
            use commonfabric_core_store::labels::{Grant, LabelStore};
            struct Service([u8; 32], Arc<Mutex<Vec<u8>>>);
            impl Connector for Service {
                fn sink_id(&self) -> [u8; 32] {
                    self.0
                }
                fn accepts(&self, _: &[u8]) -> bool {
                    true
                }
                fn decodes(&self, _: &[u8]) -> bool {
                    true
                }
                fn send(&mut self, _: Delivery<'_>) -> Reply {
                    self.1.lock().unwrap().push(self.0[0]);
                    Reply::Immediate(Ok(br#"{"text":"fruit"}"#.to_vec()))
                }
            }
            let verified = commonfabric_core_verify::verify_plan(&self.plan)?;
            let mut registry = Registry::default();
            let mut grants = vec![];
            let mut responses = None;
            for &(n, name) in services {
                let model = name == "model";
                let mut effects = self.plan.effects.iter();
                let (&effect, _) = effects.find(|(_, e)| e.sink == name.into()).unwrap();
                let site = match model {
                    true => {
                        let id = RuleId(effect.0);
                        let site = Site::from_plan(&verified, self.instance, id, name)?;
                        responses = Some(site.relation);
                        site.call_site
                    }
                    false => SiteId([n; 32]),
                };
                registry.register(
                    SinkSpec {
                        sink_id: [n; 32],
                        ceiling: vec![],
                        integrity: vec![],
                        response_confidentiality: vec![],
                        repeatable: model,
                        idempotent: true,
                        max_retries: 0,
                        max_response_bytes: 4096,
                    },
                    Service([n; 32], asked.clone()),
                    vec![SinkBinding {
                        plan: verified.hash(),
                        effect,
                        name: name.into(),
                        site,
                        grant: [n; 32],
                        lifetime: std::time::Duration::from_secs(60),
                        demand_installer: model.then_some(creator.session.principal),
                    }],
                )?;
                grants.push(Grant {
                    id: [n; 32],
                    kind: "send".into(),
                    resource: [n; 32],
                    grantee: commonfabric_core_kernel::Atom::User(crate::auth::did(
                        &creator.session.principal.0,
                    )),
                    deadline: None,
                });
            }
            turn.slot.live.as_mut().unwrap().application.effects = Arc::new(registry);
            self.edit(shared, turn, |store| {
                LabelStore::open(store)?.write(store, |tx| {
                    grants
                        .into_iter()
                        .try_for_each(|grant| tx.record_grant(grant))
                })?;
                Ok(())
            })?;
            Ok(responses.unwrap())
        }

        /// Lets everybody read the space, so that rules can store what they read
        /// here. The space has to be parked.
        fn open_to_all(&self, dir: &std::path::Path) -> HostResult<()> {
            self.admit(dir, &[(Subject::Everyone, Role::Reader)])
        }

        /// Gives these roles in the space, which has to be parked.
        fn admit(&self, dir: &std::path::Path, members: &[(Subject, Role)]) -> HostResult<()> {
            let file = super::super::sharded_path(&dir.join("data"), self.id);
            let mut store = Store::open(file.join("space.sqlite"))?;
            for &(subject, role) in members {
                store.set_member(subject, Some(role))?;
            }
            store.park()?;
            Ok(())
        }

        /// How many events the rules here have sent that run as the creator, and
        /// how many that run as a person.
        fn sent_as(&self, dir: &std::path::Path) -> HostResult<[usize; 2]> {
            use commonfabric_core_ir::plan::RulePrincipal;
            let file = super::super::sharded_path(&dir.join("data"), self.id);
            let rows =
                commonfabric_core_store::binding::ParkedRead::open(file.join("space.sqlite"))?;
            let mut sent = [0, 0];
            for (id, rule) in &self.plan.rules {
                if matches!(rule.principal, RulePrincipal::Writer { .. }) {
                    let personal = commonfabric_core_exec::firing::personal(&rule.principal);
                    let events = rows.snapshot().scan_relation(self.key(id.0))?;
                    sent[usize::from(personal)] += events.len();
                }
            }
            Ok(sent)
        }

        /// How many events the first rule here has sent, with those that were
        /// refused.
        fn sent(&self, dir: &std::path::Path) -> HostResult<usize> {
            let key = self.key(self.plan.rules.keys().next().unwrap().0);
            let file = super::super::sharded_path(&dir.join("data"), self.id);
            let rows =
                commonfabric_core_store::binding::ParkedRead::open(file.join("space.sqlite"))?;
            Ok(rows.snapshot().scan_relation(key)?.len())
        }
    }

    /// Waits until all queued rules have run.
    async fn rules_have_run(shared: &Arc<Shared>) -> HostResult<()> {
        shared.tasks.close();
        shared.tasks.wait().await;
        assert!(shared.catalog.pending_rules(None)?.is_empty());
        Ok(())
    }

    /// Nobody opens a page of the space with the rule, and the server restarts
    /// before the board changes. The rule stops when it reads the board no more.
    #[tokio::test]
    async fn a_rule_runs_when_a_space_changes_that_only_the_rule_reads() -> HostResult<()> {
        use commonfabric_core_ir::plan::RuleId;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let watcher = RuleSpace::install(&directory, &peer, WATCHER, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;

        let shared = &directory.shared;
        assert!(shared.catalog.watching_rules(board.id)?.is_empty());
        let mut turn = shared.turn(watcher.id).await.unwrap();
        watcher.act(shared, &mut turn, (1, &peer), "connect", Some(&board))?;
        drop(turn);
        assert_eq!(
            shared.catalog.watching_rules(board.id)?,
            [watcher.id].into()
        );
        assert!(shared.catalog.pending_rules(None)?.is_empty());
        // The rule of an instance that is gone.
        let gone = ([7; 32], RuleId(0), None);
        let stale = BTreeMap::from([(gone, BTreeSet::from([board.id]))]);
        shared.catalog.replace_rule_sources(watcher.id, &stale)?;
        directory.park_idle(std::time::Duration::ZERO)?;
        drop(directory);

        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        assert_eq!(watcher.sent(dir.path())?, 0);
        let mut turn = shared.turn(board.id).await.unwrap();
        board.act(shared, &mut turn, (2, &peer), "add", None)?;
        drop(turn);
        rules_have_run(shared).await?;
        assert_eq!(watcher.sent(dir.path())?, 1);
        let kept = shared.catalog.rule_sources(watcher.id)?;
        assert_eq!(kept.len(), 1);
        assert!(!kept.contains_key(&gone));

        let mut turn = shared.turn(watcher.id).await.unwrap();
        watcher.act(shared, &mut turn, (3, &peer), "leave", None)?;
        drop(turn);
        assert!(shared.catalog.watching_rules(board.id)?.is_empty());
        Ok(())
    }

    /// A view can open another space for what it shows from there, and the rules
    /// that wait in that space then run in the same read.
    #[tokio::test]
    async fn a_reader_who_leaves_does_not_end_the_rules_of_a_space_that_opens() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let code = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; saved:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
const save=handler<{text:string},State>(({text},s)=>{s.saved.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),send,tasks:s.tasks.map(task=>({pending:once(send,{text:task.text}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &peer, code, |_| {}).await?;
        let marker = space.key(space.plan.rules.keys().next().unwrap().0);
        let shared = &directory.shared;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        for tasks in 1..=30 {
            let live = turn.slot.live.as_mut().unwrap();
            live.application.leaves_rules = true;
            space.submit(shared, &mut turn, tasks, &peer, "add")?;
            turn.slot.live = None;
            let left = Left::after(usize::from(tasks) - 1);
            let opened = Left::during(Some(&left), || turn.slot.wake(shared, space.id));
            if opened.is_err() {
                turn.slot.wake(shared, space.id)?;
            }
            let core = &turn.slot.live.as_ref().unwrap().core;
            let sent = core.store().read(|s| s.scan_relation(marker))?.len();
            assert_eq!(sent, usize::from(tasks));
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_reader_who_leaves_a_view_over_three_spaces_leaves_no_gap_in_it() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, mut inbox) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let outer = RuleSpace::install(&directory, &peer, RELAY, |_| {}).await?;
        let inner = RuleSpace::install_seeded(&directory, &peer, 9, RELAY, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 10, BOARD, |_| {}).await?;
        let shared = &directory.shared;
        for (n, space, verb, to) in [
            (1, &board, "add", None),
            (2, &inner, "connect", Some(&board)),
            (3, &outer, "connect", Some(&inner)),
        ] {
            let mut turn = shared.turn(space.id).await.unwrap();
            space.act(shared, &mut turn, (n, &peer), verb, to)?;
        }
        let view = outer.plan.interface.outputs.keys().next().unwrap().0;
        let mut turn = shared.turn(outer.id).await.unwrap();
        let wake = |turn: &mut Turn| {
            turn.slot.live = None;
            peer.subs.lock().unwrap().clear();
            turn.slot.wake(shared, outer.id)
        };
        wake(&mut turn)?;
        while inbox.try_recv().is_ok() {}
        let open = |turn: &mut Turn, inbox: &mut DeliveryQueue| {
            open_view(shared, turn, &peer, inbox, outer.instance, view, 1)
        };
        let whole = open(&mut turn, &mut inbox)?;
        for questions in 0.. {
            wake(&mut turn)?;
            crate::auth::LOGGED.with_borrow_mut(Vec::clear);
            let request = ClientMessage::Subscribe(SubscribeMessage {
                sub_id: 1,
                request_id: 1,
                space: outer.id.to_vec(),
                instance: outer.instance.to_vec(),
                view,
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 10,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![],
            });
            shared.serve(
                &mut turn.slot,
                &peer,
                Request::View(request, Default::default()),
                Default::default(),
                Default::default(),
                Admission {
                    left: Some(Left::after(questions)),
                    ..Default::default()
                },
                &mut false,
            )?;
            if let Ok(packet) = inbox.try_recv() {
                assert_eq!(packet.0.to_vec(), whole);
                assert!(questions > 3, "the read asked {questions} times");
                break;
            }
            let logged = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
            assert_eq!(logged, Vec::<String>::new(), "{questions} questions");
            assert_eq!(open(&mut turn, &mut inbox)?, whole, "{questions} questions");
        }
        Ok(())
    }

    /// What happens to a space right after a change.
    #[derive(Clone, Copy, PartialEq)]
    enum AfterChange {
        Nothing,
        /// The gate refuses it for a while.
        Sealed,
        /// The server also closes its files, and nothing may open them until the
        /// gate admits the space again.
        Evicted,
    }

    /// A server whose gate can seal the space of the rule and the board.
    fn open_gated(
        dir: &std::path::Path,
    ) -> HostResult<(super::super::Directory, Arc<LocationGate>)> {
        let gate = Arc::new(LocationGate::default());
        for seed in [3, 9] {
            let key = SigningKey::from_seed(&[seed; 32]);
            gate.table.open(&crate::auth::did(&key.did().digest()), 1);
        }
        let directory = super::super::Directory::gated(dir, three_spaces(), Some(gate.clone()))?;
        Ok((directory, gate))
    }

    /// The board changes after the rule has read it and before the catalog has
    /// the edge, so the commit finds no rule to run.
    async fn change_before_the_edge(then: AfterChange) -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let (directory, gate) = open_gated(dir.path())?;
        let watcher = RuleSpace::install(&directory, &peer, WATCHER, |_| {}).await?;
        let board = BOARD
            .replace("type Default}", "type Default,type PerUser}")
            .replace(
                "n:Default<number,0>",
                "n:Default<number,0>; own:PerUser<Default<number,0>>",
            )
            .replace(
                "export const",
                "const note=handler<void,State>((_,s)=>{s.own+=1;});\nexport const",
            )
            .replace("add:add(s)", "add:add(s),note:note(s)");
        let board = RuleSpace::install_seeded(&directory, &peer, 9, &board, |_| {}).await?;
        let shared = &directory.shared;
        // The changes that a person makes for themself do not count for a rule.
        let mut turn = shared.turn(board.id).await.unwrap();
        for n in [3, 4] {
            board.act(shared, &mut turn, (n, &peer), "note", None)?;
        }
        drop(turn);
        let read = shared.heads.get(board.id).unwrap().root.positions().clone();
        assert!(read.batch > read.space_position + 1);
        let mut turn = shared.turn(watcher.id).await.unwrap();
        turn.slot.wake(shared, watcher.id)?;
        let file = super::super::sharded_path(&dir.path().join("data"), board.id);
        let file = file.join("space.sqlite");
        let aside = file.with_extension("aside");
        let change = {
            let (file, aside) = (file.clone(), aside.clone());
            let (shared, peer, board) = (shared.clone(), peer.clone(), board.clone());
            let gate = gate.clone();
            let runtime = tokio::runtime::Handle::current();
            move || {
                let _runtime = runtime.enter();
                let wakes = shared.catalog.watching_rules(board.id);
                assert!(wakes.unwrap().is_empty());
                let mut turn = shared.available(board.id).ok().unwrap();
                let add = board.act(&shared, &mut turn, (2, &peer), "add", None);
                add.unwrap();
                if then != AfterChange::Nothing {
                    gate.table.seal(&crate::auth::did(&board.id));
                }
                if then == AfterChange::Evicted {
                    shared.close(turn).unwrap();
                    shared.heads.retain(|&id| id != board.id);
                    std::fs::rename(file, aside).unwrap();
                }
            }
        };
        // Other requests commit on threads of their own.
        let change = move || std::thread::spawn(change).join().unwrap();
        let live = turn.slot.live.as_mut().unwrap();
        live.application.after_rule_read = Some(Box::new(change));
        watcher.act(shared, &mut turn, (1, &peer), "connect", Some(&board))?;
        drop(turn);
        if then != AfterChange::Nothing {
            shared.rules_rest(watcher.id).await;
            assert_eq!(watcher.sent(dir.path())?, 0);
            // The server still has the head of a space whose files are open.
            let evicted = then == AfterChange::Evicted;
            let last = read.space_position + 1;
            let queued = shared.catalog.pending_rules(None)?;
            let cuts = queued.iter().map(|rule| rule.cut.position);
            assert!(cuts.eq([last - u64::from(evicted)]));
            // Without it, a restart finds the change later.
            let unseen = shared
                .catalog
                .unqueued_rules(board.id, (read.generation, last))?;
            assert_eq!(unseen.contains(&watcher.id), evicted);
            if then == AfterChange::Evicted {
                std::fs::rename(aside, file)?;
            }
            gate.table.open(&crate::auth::did(&board.id), 2);
        }
        rules_have_run(shared).await?;
        assert_eq!(watcher.sent(dir.path())?, 1);
        Ok(())
    }

    #[tokio::test]
    async fn a_rule_runs_for_a_change_that_came_before_its_edge() -> HostResult<()> {
        change_before_the_edge(AfterChange::Nothing).await
    }

    #[tokio::test]
    async fn a_rule_runs_for_a_change_before_its_edge_after_the_space_was_sealed() -> HostResult<()>
    {
        change_before_the_edge(AfterChange::Sealed).await?;
        change_before_the_edge(AfterChange::Evicted).await
    }

    /// An event waits for its allowance, and the board is sealed before the retry
    /// ends. The retry evaluates the rule that reads the board too, and cannot read
    /// it. If the board `changes`, that is because its writer has the turn, and the
    /// catalog has no edge for the rule, as when an older server held the event.
    async fn retry_beside_a_sealed_board(changes: bool) -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let (directory, gate) = open_gated(dir.path())?;
        let code = WATCHER
            .replace("saved:Default", "rows:Default<{n:number}[],[]>; saved:Default")
            .replace(
                "const leave=",
                "const add=handler<void,State>((_,s)=>{for(const n of [-1,-2]) s.rows.push({n});});\nconst leave=",
            )
            .replace(
                "leave:leave(s),",
                "leave:leave(s),add:add(s),rows:s.rows.map(row=>({told:once(send,{n:row.n}).pending})),",
            );
        let watcher = RuleSpace::install(&directory, &peer, &code, |plan| {
            for rule in plan.rules.values_mut() {
                rule.budget.effects = 1;
            }
        })
        .await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
        let shared = &directory.shared;
        let sent = || -> HostResult<usize> {
            let file = super::super::sharded_path(&dir.path().join("data"), watcher.id);
            let read =
                commonfabric_core_store::binding::ParkedRead::open(file.join("space.sqlite"))?;
            let events = |rule: &commonfabric_core_ir::plan::RuleId| {
                let rows = read.snapshot().scan_relation(watcher.key(rule.0))?;
                Ok(rows.len())
            };
            watcher.plan.rules.keys().map(events).sum()
        };
        let mut turn = shared.turn(watcher.id).await.unwrap();
        watcher.act(shared, &mut turn, (1, &peer), "connect", Some(&board))?;
        assert_eq!(
            shared.catalog.watching_rules(board.id)?,
            [watcher.id].into()
        );
        let live = turn.slot.live.as_mut().unwrap();
        live.application.issue_time = Some(crate::lifecycle::now());
        watcher.act(shared, &mut turn, (2, &peer), "add", None)?;
        assert_eq!(sent()?, 1);
        let did = crate::auth::did(&board.id);
        let mut writing = None;
        if changes {
            let recorded = shared.catalog.rule_sources(watcher.id)?.into_keys();
            let none = recorded.map(|rule| (rule, BTreeSet::new())).collect();
            shared.catalog.replace_rule_sources(watcher.id, &none)?;
            let mut writer = shared.turn(board.id).await.unwrap();
            board.act(shared, &mut writer, (3, &peer), "add", None)?;
            assert!(shared.catalog.pending_rules(None)?.is_empty());
            writing = Some(writer);
            let (gate, did) = (gate.clone(), did.clone());
            let live = turn.slot.live.as_mut().unwrap();
            live.application.rule_sources = None;
            live.application.after_rule_read = Some(Box::new(move || gate.table.seal(&did)));
        } else {
            gate.table.seal(&did);
        }
        turn.slot.update(|mut live| {
            let held = &live.application.issue_deadlines;
            let (&ingress, &at) = held.first_key_value().unwrap();
            live.application.issue_time = Some(at);
            Ok(live
                .drain_issue_scan(Some(ingress), None, &shared.policy)?
                .0)
        })?;
        drop((turn, writing));
        shared.rules_rest(watcher.id).await;
        assert_eq!(sent()?, 2);
        let waiting = shared.catalog.pending_rules(None)?;
        assert_eq!(waiting.len(), usize::from(changes));
        gate.table.open(&did, 2);
        if !changes {
            let mut turn = shared.turn(board.id).await.unwrap();
            board.act(shared, &mut turn, (3, &peer), "add", None)?;
        }
        rules_have_run(shared).await?;
        assert_eq!(sent()?, 3);
        Ok(())
    }

    /// The rule does not wait for the board, and runs when it changes.
    #[tokio::test]
    async fn a_rule_does_not_wait_for_a_sealed_space_that_did_not_change() -> HostResult<()> {
        retry_beside_a_sealed_board(false).await
    }

    #[tokio::test]
    async fn a_rule_runs_for_a_change_of_a_space_that_it_could_not_read() -> HostResult<()> {
        retry_beside_a_sealed_board(true).await
    }

    /// The space with the rule cannot be opened when the board changes. Nothing
    /// else happens in either of them afterwards.
    #[tokio::test]
    async fn a_rule_runs_again_after_its_space_could_not_be_opened() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        let watcher = RuleSpace::install(&directory, &peer, WATCHER, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
        let mut turn = shared.turn(watcher.id).await.unwrap();
        watcher.act(shared, &mut turn, (1, &peer), "connect", Some(&board))?;
        drop(turn);
        shared.rules_rest(watcher.id).await;
        drop(shared.turn(watcher.id).await.unwrap());
        directory.park_idle(std::time::Duration::ZERO)?;
        let record = super::super::layout::locate(&dir.path().join("records"), watcher.id)?;
        let away = dir.path().join("away");
        std::fs::rename(&record, &away)?;

        let mut turn = shared.turn(board.id).await.unwrap();
        board.act(shared, &mut turn, (2, &peer), "add", None)?;
        drop(turn);
        shared.rules_rest(watcher.id).await;
        assert_eq!(watcher.sent(dir.path())?, 0);
        // While the rule waits, nothing else does: not the effects of its space,
        // and nobody who needs a turn or a worker. The space stays closed.
        assert!(!shared.failed_effects.lock().unwrap().contains(&watcher.id));
        let turn = shared.free_turn(watcher.id).expect("a free turn");
        assert!(turn.slot.live.is_none());
        drop(turn);
        assert!(shared.free_turn(board.id).is_some());
        let workers = crate::launch::directory_workers()?.div_ceil(2);
        assert_eq!(shared.rule_runs.available_permits(), workers);
        std::fs::rename(&away, &record)?;
        rules_have_run(shared).await?;
        assert_eq!(watcher.sent(dir.path())?, 1);
        Ok(())
    }

    /// The rule waits to try again, and the board or its own space is deleted.
    #[tokio::test]
    async fn a_rule_that_fails_ends_with_either_space() -> HostResult<()> {
        for board_ends in [false, true] {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _output) = connect(&host);
            let dir = tempfile::tempdir()?;
            let directory = open_watched(dir.path())?;
            let shared = &directory.shared;
            let (board, [watcher, _]) = watched_board(&directory, &peer).await?;
            shared.rules_rest(watcher.id).await;
            drop(shared.turn(watcher.id).await.unwrap());
            directory.park_idle(std::time::Duration::ZERO)?;
            let record = super::super::layout::locate(&dir.path().join("records"), watcher.id)?;
            std::fs::rename(&record, dir.path().join("away"))?;
            let mut turn = shared.turn(board.id).await.unwrap();
            board.act(shared, &mut turn, (2, &peer), "add", None)?;
            drop(turn);
            shared.rules_rest(watcher.id).await;
            assert!(!shared.catalog.pending_rules(None)?.is_empty());

            let ended = if board_ends { board.id } else { watcher.id };
            let mut turn = shared.turn(ended).await.unwrap();
            shared.delete(ended, &mut turn.slot)?;
            drop(turn);
            // The run ends, though the space with the rule still cannot be opened.
            rules_have_run(shared).await?;
        }
        Ok(())
    }

    /// Two rules read the board, and the query of the first one always fails.
    #[tokio::test]
    async fn a_rule_that_always_fails_does_not_stop_the_others() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        let code = WATCHER.replace(
            "saved:once(",
            "told:once(send,n>0?{n:-n}:undefined,`${n}`).pending,\n saved:once(",
        );
        let watcher = RuleSpace::install(&directory, &peer, &code, |plan| {
            plan.rules.values_mut().next().unwrap().budget.fuel = 1;
        })
        .await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
        let mut turn = shared.turn(watcher.id).await.unwrap();
        watcher.act(shared, &mut turn, (1, &peer), "connect", Some(&board))?;
        drop(turn);
        for n in [2, 3] {
            let mut turn = shared.turn(board.id).await.unwrap();
            board.act(shared, &mut turn, (n, &peer), "add", None)?;
            drop(turn);
            shared.rules_rest(watcher.id).await;
            assert!(shared.catalog.pending_rules(None)?.is_empty());
        }
        let file = super::super::sharded_path(&dir.path().join("data"), watcher.id);
        let read = commonfabric_core_store::binding::ParkedRead::open(file.join("space.sqlite"))?;
        let events = |rule: &commonfabric_core_ir::plan::RuleId| {
            let rows = read.snapshot().scan_relation(watcher.key(rule.0)).unwrap();
            rows.len()
        };
        let sent: Vec<_> = watcher.plan.rules.keys().map(events).collect();
        assert_eq!(sent, [0, 2]);
        Ok(())
    }

    /// An attempt ends, and the queue cannot be read. Its changes stay there, and
    /// the effects of the space do not wait for them.
    #[tokio::test]
    async fn a_run_that_cannot_read_the_queue_tries_again() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
        let watcher = [1; 32];
        let db = rusqlite::Connection::open(dir.path().join("catalog.sqlite"))?;
        db.execute_batch("ALTER TABLE rule_queue RENAME TO away")?;
        let cause = |id: i64| PendingRule {
            id,
            consumer: watcher,
            cut: RuleCut {
                source: board.id,
                generation: 0,
                position: id as u64,
            },
            writer: RuleWriter::new(PrincipalId([1; 32]), None),
            depth: 0,
        };
        let key = (watcher, board.id);
        let attempt = runs::Attempt::after(key, vec![cause(7), cause(8)], Some(8));
        let settled = shared.settle_run(&attempt, Refreshed::Done);
        assert!(matches!(settled, runs::Settled::Failed(_)));
        assert!(!shared.failed_effects.lock().unwrap().contains(&watcher));
        assert!(shared.waves.lock().unwrap().owned.is_empty());

        shared
            .hold_fences
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let mut turn = shared.turn(board.id).await.unwrap();
        turn.slot.fence(&std::fmt::Error);
        drop(turn);
        let attempt = runs::Attempt::after(key, vec![cause(9)], None);
        let settled = shared.settle_run(&attempt, Refreshed::Done);
        assert!(matches!(settled, runs::Settled::Ended));
        // The rules run for it when the board is open again.
        assert!(!shared.failed_effects.lock().unwrap().contains(&watcher));
        let waves = shared.waves.lock().unwrap();
        assert!(waves.stalled.contains_key(&9) && !waves.owned.contains(&9));
        Ok(())
    }

    /// The rule reads a value that its source computes from a third space, and
    /// nobody has a page open.
    #[tokio::test]
    async fn a_rule_runs_when_a_space_changes_that_its_source_reads() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let watcher = RuleSpace::install(&directory, &peer, WATCHER, |_| {}).await?;
        let relay = RuleSpace::install_seeded(&directory, &peer, 10, RELAY, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
        let shared = &directory.shared;
        for (n, (from, to)) in (1..).zip([(&relay, &board), (&watcher, &relay)]) {
            let mut turn = shared.turn(from.id).await.unwrap();
            from.act(shared, &mut turn, (n, &peer), "connect", Some(to))?;
        }
        assert_eq!(
            shared.catalog.watching_rules(board.id)?,
            [watcher.id].into()
        );
        directory.park_idle(std::time::Duration::ZERO)?;
        drop(directory);

        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        let mut turn = shared.turn(board.id).await.unwrap();
        board.act(shared, &mut turn, (3, &peer), "add", None)?;
        drop(turn);
        rules_have_run(shared).await?;
        assert_eq!(watcher.sent(dir.path())?, 1);
        // The rule has now read the prepared value of the relay too.
        assert_eq!(
            shared.catalog.watching_rules(board.id)?,
            [watcher.id].into()
        );
        assert_eq!(
            shared.catalog.watching_rules(relay.id)?,
            [watcher.id].into()
        );
        Ok(())
    }

    /// A source that cannot open now still leads to the spaces behind it.
    #[tokio::test]
    async fn a_rule_keeps_the_edges_behind_a_damaged_source() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let watcher = started_watcher();
        let watcher = RuleSpace::install(&directory, &peer, &watcher, |_| {}).await?;
        let relay = RuleSpace::install_seeded(&directory, &peer, 10, RELAY, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
        let shared = &directory.shared;
        for (n, (from, to)) in (1..).zip([(&relay, &board), (&watcher, &relay)]) {
            let mut turn = shared.turn(from.id).await.unwrap();
            from.act(shared, &mut turn, (n, &peer), "connect", Some(to))?;
        }
        assert_eq!(
            shared.catalog.watching_rules(board.id)?,
            [watcher.id].into()
        );
        let mut turn = shared.turn(relay.id).await.unwrap();
        turn.slot.fence(&super::super::fence::damage());
        drop(turn);
        let mut turn = shared.turn(watcher.id).await.unwrap();
        watcher.act(shared, &mut turn, (3, &peer), "start", None)?;
        assert_eq!(
            shared.catalog.watching_rules(board.id)?,
            [watcher.id].into()
        );
        Ok(())
    }

    /// The server stops after the commit that makes an event due and before it
    /// has evaluated the rule. The next time that the space opens, other work can
    /// have the board, and nothing changes afterwards.
    async fn interrupted_rule(occupied: bool) -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let watcher = RuleSpace::install(&directory, &peer, WATCHER, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
        let shared = &directory.shared;
        let mut turn = shared.turn(board.id).await.unwrap();
        board.act(shared, &mut turn, (1, &peer), "add", None)?;
        drop(turn);
        let mut turn = shared.turn(watcher.id).await.unwrap();
        turn.slot.wake(shared, watcher.id)?;
        let live = turn.slot.live.as_mut().unwrap();
        live.application.after_rule_read = Some(Box::new(|| panic!("The server stops")));
        let runtime = tokio::runtime::Handle::current();
        let stopped = std::thread::scope(|scope| {
            let connect = || {
                let _runtime = runtime.enter();
                watcher.act(shared, &mut turn, (2, &peer), "connect", Some(&board))
            };
            scope.spawn(connect).join()
        });
        assert!(stopped.is_err());
        drop(turn);
        directory.shutdown().await;
        drop(directory);
        assert_eq!(watcher.sent(dir.path())?, 0);

        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        if occupied {
            let held = shared.turn(board.id).await.unwrap();
            let mut turn = shared.turn(watcher.id).await.unwrap();
            turn.slot.wake(shared, watcher.id)?;
            drop(turn);
            assert_eq!(watcher.sent(dir.path())?, 0);
            assert!(!shared.catalog.pending_rules(None)?.is_empty());
            drop(held);
        }
        rules_have_run(shared).await?;
        assert_eq!(watcher.sent(dir.path())?, 1);
        assert_eq!(
            shared.catalog.watching_rules(board.id)?,
            [watcher.id].into()
        );
        directory.shutdown().await;
        drop(directory);

        // Another restart evaluates nothing, because the board is the same.
        let directory = open_watched(dir.path())?;
        assert!(directory.shared.catalog.pending_rules(None)?.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn a_rule_that_a_stop_interrupted_runs_after_the_restart() -> HostResult<()> {
        interrupted_rule(false).await
    }

    #[tokio::test]
    async fn a_rule_that_a_stop_interrupted_waits_for_an_occupied_space() -> HostResult<()> {
        interrupted_rule(true).await
    }

    /// The server stops after a commit of the board and before the catalog has
    /// the rules that the commit evaluates.
    #[tokio::test]
    async fn a_rule_runs_for_the_last_change_before_a_stop() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let watcher = RuleSpace::install(&directory, &peer, WATCHER, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
        let shared = &directory.shared;
        let mut turn = shared.turn(watcher.id).await.unwrap();
        watcher.act(shared, &mut turn, (1, &peer), "connect", Some(&board))?;
        drop(turn);
        let mut turn = shared.turn(board.id).await.unwrap();
        turn.slot.wake(shared, board.id)?;
        board.submit(shared, &mut turn, 2, &peer, "add")?;
        assert!(shared.catalog.pending_rules(None)?.is_empty());
        drop(turn);
        directory.shutdown().await;
        drop(directory);

        let directory = open_watched(dir.path())?;
        rules_have_run(&directory.shared).await?;
        assert_eq!(watcher.sent(dir.path())?, 1);
        directory.shutdown().await;
        drop(directory);

        // Another restart evaluates nothing for the same change.
        let directory = open_watched(dir.path())?;
        assert!(directory.shared.catalog.pending_rules(None)?.is_empty());
        Ok(())
    }

    /// The server stops while one evaluation of the rule waits for three changes.
    #[test]
    fn a_stop_leaves_one_event_for_the_changes_that_one_run_was_for() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        // The tasks of a server end with its runtime, wherever they are.
        let server = || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
        };
        let runtime = server()?;
        let watcher = runtime.block_on(async {
            let directory = open_watched(dir.path())?;
            let shared = &directory.shared;
            let watcher = RuleSpace::install(&directory, &peer, WATCHER, |_| {}).await?;
            let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
            let mut turn = shared.turn(watcher.id).await.unwrap();
            watcher.act(shared, &mut turn, (1, &peer), "connect", Some(&board))?;
            for n in 2..5 {
                let mut turn = free_turn(shared, &board).await?;
                board.act(shared, &mut turn, (n, &peer), "add", None)?;
            }
            assert_eq!(shared.catalog.pending_rules(None)?.len(), 3);
            HostResult::Ok(watcher)
        })?;
        drop(runtime);
        assert_eq!(watcher.sent(dir.path())?, 0);
        server()?.block_on(async {
            for _restart in 0..2 {
                let directory = open_watched(dir.path())?;
                rules_have_run(&directory.shared).await?;
                assert_eq!(watcher.sent(dir.path())?, 1);
                directory.shutdown().await;
            }
            Ok(())
        })
    }

    /// The rule of one space changes what the rule of another one reads. The
    /// session that changed the board has ended.
    #[tokio::test]
    async fn a_chain_of_rules_does_not_need_the_session_that_caused_it() -> HostResult<()> {
        let middle = WATCHER
            .replace("saved:Default", "total:Default<number,0>; saved:Default")
            .replace("s.saved.push({n});", "s.saved.push({n}); s.total+=1;")
            .replace("leave:leave(s),", "leave:leave(s),n:s.total,");
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let last = RuleSpace::install(&directory, &peer, WATCHER, |_| {}).await?;
        let middle = RuleSpace::install_seeded(&directory, &peer, 10, &middle, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
        board.open_to_all(dir.path())?;
        let shared = &directory.shared;
        for (n, (from, to)) in (1..).zip([(&middle, &board), (&last, &middle)]) {
            let mut turn = shared.turn(from.id).await.unwrap();
            from.act(shared, &mut turn, (n, &peer), "connect", Some(to))?;
        }
        let mut turn = shared.turn(board.id).await.unwrap();
        turn.slot.wake(shared, board.id)?;
        board.submit(shared, &mut turn, 3, &peer, "add")?;
        let ended = RuleCause::detached(RuleWriter::ended(peer.session.principal));
        shared.invalidate_from(board.id, Some(ended))?;
        drop(turn);
        rules_have_run(shared).await?;
        assert_eq!(middle.sent(dir.path())?, 1);
        assert_eq!(last.sent(dir.path())?, 1);
        Ok(())
    }

    /// Two spaces with a rule each, which reads the other space and changes its
    /// own.
    async fn install_mutual(
        dir: &std::path::Path,
        peer: &Arc<Peer>,
    ) -> HostResult<(super::super::Directory, [RuleSpace; 2])> {
        let code = WATCHER
            .replace("saved:Default", "total:Default<number,0>; saved:Default")
            .replace("s.saved.push({n});", "s.saved.push({n}); s.total+=1;")
            .replace(
                "const leave=",
                "const add=handler<void,State>((_,s)=>{s.total+=1;});\nconst leave=",
            )
            .replace("leave:leave(s),", "leave:leave(s),add:add(s),n:s.total,");
        let directory = open_watched(dir)?;
        let first = RuleSpace::install(&directory, peer, &code, |_| {}).await?;
        let second = RuleSpace::install_seeded(&directory, peer, 10, &code, |_| {}).await?;
        let shared = &directory.shared;
        first.open_to_all(dir)?;
        second.open_to_all(dir)?;
        for (n, (from, to)) in (1..).zip([(&first, &second), (&second, &first)]) {
            let mut turn = shared.turn(from.id).await.unwrap();
            from.act(shared, &mut turn, (n, peer), "connect", Some(to))?;
        }
        // A rule that still waits for one of these acts would count from it.
        shared.rules_rest(first.id).await;
        Ok((directory, [first, second]))
    }

    /// Each event in one space makes the next one in the other space due, so the
    /// chain ends only at the limit on its length (VIEW-70).
    #[tokio::test]
    async fn rules_of_two_spaces_that_read_each_other_stop() -> HostResult<()> {
        use commonfabric_core_exec::firing::HOP_LIMIT;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let (directory, [first, second]) = install_mutual(dir.path(), &peer).await?;
        let shared = &directory.shared;
        let mut turn = shared.turn(first.id).await.unwrap();
        first.act(shared, &mut turn, (3, &peer), "add", None)?;
        drop(turn);
        let run = rules_have_run(shared);
        tokio::time::timeout(std::time::Duration::from_secs(300), run).await??;
        // The last event is refused and recorded.
        let sent = first.sent(dir.path())? + second.sent(dir.path())?;
        assert_eq!(sent, HOP_LIMIT as usize + 1);

        // Another act starts a chain of its own.
        let mut turn = shared.turn(first.id).await.unwrap();
        first.act(shared, &mut turn, (4, &peer), "add", None)?;
        drop(turn);
        let run = rules_have_run(shared);
        tokio::time::timeout(std::time::Duration::from_secs(300), run).await??;
        let sent = first.sent(dir.path())? + second.sent(dir.path())?;
        assert_eq!(sent, 2 * (HOP_LIMIT as usize + 1));
        Ok(())
    }

    /// The rules of a space run at depth 5. What they commit before their first
    /// event, such as a request to a model, continues the chain. The next act
    /// starts a chain of its own.
    #[tokio::test]
    async fn every_commit_of_a_rule_continues_its_chain() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let watcher = RuleSpace::install(&directory, &peer, WATCHER, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
        let shared = &directory.shared;
        let mut turn = shared.turn(watcher.id).await.unwrap();
        watcher.act(shared, &mut turn, (1, &peer), "connect", Some(&board))?;
        drop(turn);

        let mut turn = shared.turn(board.id).await.unwrap();
        let mut chain = Some(RunningChain::start(shared, board.id, 5));
        for (n, depth) in [(2, 5), (3, 5), (4, 0)] {
            if n == 4 {
                chain.take();
            }
            // The rules here wait for the turn.
            board.act(shared, &mut turn, (n, &peer), "add", None)?;
            let waiting = shared.catalog.pending_rules(None)?;
            assert_eq!(waiting.last().unwrap().depth, depth, "event {n}");
        }
        drop(turn);
        rules_have_run(shared).await
    }

    /// The server stops while a rule waits for a change that a long chain made.
    /// The chain goes on from there, and does not start again (VIEW-70).
    #[tokio::test]
    async fn rules_of_two_spaces_keep_the_length_of_their_chain_over_a_restart() -> HostResult<()> {
        use commonfabric_core_exec::firing::HOP_LIMIT;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let (directory, [first, second]) = install_mutual(dir.path(), &peer).await?;
        let shared = &directory.shared;
        let mut turn = shared.turn(first.id).await.unwrap();
        turn.slot.wake(shared, first.id)?;
        first.submit(shared, &mut turn, 3, &peer, "add")?;
        let writer = RuleWriter::ended(peer.session.principal);
        let cut = shared.last_cut(first.id)?;
        let chain = (&writer, HOP_LIMIT - 2);
        shared
            .catalog
            .queue_chain(first.id, cut, chain, &[second.id].into())?;
        drop(turn);
        directory.shutdown().await;
        drop(directory);

        let directory = open_watched(dir.path())?;
        rules_have_run(&directory.shared).await?;
        // Two events run. The one after them is refused and recorded.
        let sent = first.sent(dir.path())? + second.sent(dir.path())?;
        assert_eq!(sent, 3);
        Ok(())
    }

    /// A rule stores the value of a board that changed, and a model is asked
    /// about it. The answer makes an agent's call due. The call works for the
    /// person who changed the board, if there is one whose authority it can use.
    #[tokio::test]
    async fn an_answer_starts_an_agent_only_for_a_person_who_began_the_chain() -> HostResult<()> {
        let code = r#"
import {pattern,handler,once,agent,generateText,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Board=InstanceRef<{n:number}>;
interface State {board?:Board; seen?:string; kind?:string}
const connect=handler<{board:Board},State>(({board},s)=>{s.board=board;});
const see=handler<{seen:string},State>(({seen},s)=>{s.seen=seen;});
const save=handler<{kind:string},State>(({kind},s)=>{s.kind=kind;});
export const Reader=pattern((s:PatternState<State>)=>{
 const {board}=s;
 const store=see(s),send=save(s);
 const n=board===undefined?0:board.n;
 const kind=generateText({prompt:s.seen}).result;
 return {connect:connect(s),store,send,
 stored:once(store,n>0?{seen:`${n}`}:undefined,`${n}`).pending,
 saved:once(send,kind?{kind}:undefined,s.seen??"").pending,
 run:agent<string>(s.kind?{prompt:s.kind}:undefined).pending};
});"#;
        let person = |peer: &Peer| peer.session.principal;
        let limited = |peer: &Peer| RuleWriter {
            actor: person(peer),
            session: Some([9; 32]),
            proof: None,
        };
        type Writer<'a> = &'a dyn Fn(&Peer) -> RuleWriter;
        let writers: [(Writer<'_>, usize); 3] = [
            (&|peer| RuleWriter::new(person(peer), None), 1),
            (&|peer| RuleWriter::ended(person(peer)), 0),
            // The session was still open when it changed the board.
            (&limited, 0),
        ];
        for (n, (writer, agents)) in writers.into_iter().enumerate() {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _output) = connect(&host);
            let dir = tempfile::tempdir()?;
            let directory = open_watched(dir.path())?;
            let reader = RuleSpace::install(&directory, &peer, code, |_| {}).await?;
            let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
            board.open_to_all(dir.path())?;
            let shared = &directory.shared;
            let asked = Arc::new(Mutex::new(vec![]));
            let mut turn = shared.turn(reader.id).await.unwrap();
            turn.slot.wake(shared, reader.id)?;
            let services = [(7, "model")];
            reader.connect_services(shared, &mut turn, &peer, &services, &asked)?;
            reader.act(shared, &mut turn, (1, &peer), "connect", Some(&board))?;
            drop(turn);
            let mut turn = shared.turn(board.id).await.unwrap();
            turn.slot.wake(shared, board.id)?;
            board.submit(shared, &mut turn, 2, &peer, "add")?;
            let cause = RuleCause::detached(writer(&peer));
            shared.invalidate_from(board.id, Some(cause))?;
            drop(turn);
            rules_have_run(shared).await?;
            assert_eq!(*asked.lock().unwrap(), [7]);
            assert_eq!(reader.sent_as(dir.path())?, [2, agents], "writer {n}");
        }
        Ok(())
    }

    /// Sends the answer of a model that is asked about the number of a board.
    const MODEL_READER: &str = r#"
import {pattern,handler,once,generateText,type PatternState,type Default,type InstanceRef} from "@commonfabric/pattern-language";
type Board=InstanceRef<{n:number}>;
interface State {board?:Board; saved:Default<{kind:string}[],[]>}
const connect=handler<{board:Board},State>(({board},s)=>{s.board=board;});
const save=handler<{kind:string},State>(({kind},s)=>{s.saved.push({kind});});
export const Reader=pattern((s:PatternState<State>)=>{
 const {board}=s;
 const send=save(s);
 const n=board===undefined?0:board.n;
 const kind=generateText({prompt:n>0?`${n}`:undefined}).result;
 return {connect:connect(s),send,
 saved:once(send,kind?{kind}:undefined,`${n}`).pending};
});"#;

    /// Nobody opens a page of the space with the rule. Each change of the board
    /// asks the model again, also if the person who made it has left.
    #[tokio::test]
    async fn a_rule_asks_a_model_about_a_value_of_another_space() -> HostResult<()> {
        for ended in [false, true] {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _output) = connect(&host);
            let dir = tempfile::tempdir()?;
            let directory = open_watched(dir.path())?;
            let reader = RuleSpace::install(&directory, &peer, MODEL_READER, |_| {}).await?;
            let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
            board.open_to_all(dir.path())?;
            let shared = &directory.shared;
            let asked = Arc::new(Mutex::new(vec![]));
            let mut turn = shared.turn(reader.id).await.unwrap();
            turn.slot.wake(shared, reader.id)?;
            reader.connect_services(shared, &mut turn, &peer, &[(7, "model")], &asked)?;
            reader.act(shared, &mut turn, (1, &peer), "connect", Some(&board))?;
            drop(turn);
            for changes in [1, 2] {
                let mut turn = shared.turn(board.id).await.unwrap();
                turn.slot.wake(shared, board.id)?;
                board.submit(shared, &mut turn, 1 + changes, &peer, "add")?;
                let person = peer.session.principal;
                let writer = match ended {
                    true => RuleWriter::ended(person),
                    false => RuleWriter::new(person, None),
                };
                shared.invalidate_from(board.id, Some(RuleCause::detached(writer)))?;
                drop(turn);
                rules_have_run(shared).await?;
                let changes = usize::from(changes);
                assert_eq!(asked.lock().unwrap().len(), changes, "ended {ended}");
                assert_eq!(reader.sent_as(dir.path())?, [changes, 0], "ended {ended}");
            }
        }
        Ok(())
    }

    /// The model is asked about a card whose page has a later version by now. All
    /// lines are in one table, which has the fields of that version.
    #[tokio::test]
    async fn a_rule_asks_a_model_about_a_card_from_before_a_save() -> HostResult<()> {
        let page = |field: &str| {
            r#"
import {pattern,handler,type PatternState,type Default,type InstanceRef,type JSX,UI} from "@commonfabric/pattern-language";
interface Bare {}
interface Line {text:string FIELD}
type CardInput={lines:Line[]};
export const Card=pattern<CardInput,{n:number; [UI]:JSX.Element}>((s:PatternState<CardInput>)=>({
    n:s.lines.length, [UI]:<p>card</p>
}));
type State={lines:Line[]; cards:Default<{piece:InstanceRef<Bare>}[],[]>};
const make=handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare>=Card({lines:[{text:"first"}]});
    s.cards.push({piece});
});
const lend=handler<void,State>((_,s)=>{
    const piece:InstanceRef<Bare>=Card({lines:s.lines});
    s.cards.push({piece});
});
export const Page=pattern((s:PatternState<State>)=>({
    make:make(s), lend:lend(s), [UI]:<p>page</p>
}));"#
                .replace("FIELD", field)
        };
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        let reader = RuleSpace::install(&directory, &peer, MODEL_READER, |_| {}).await?;
        let owner = RuleSpace::install_seeded(&directory, &peer, 9, &page(""), |_| {}).await?;
        let mut turn = shared.turn(owner.id).await.unwrap();
        owner.act(shared, &mut turn, (1, &peer), "make", None)?;
        let live = turn.slot.live.as_mut().unwrap();
        let instances = live.core.instances(peer.session.principal).unwrap();
        let mut made = instances
            .iter()
            .map(|view| view.instance_id)
            .filter(|id| *id.as_bytes() != owner.instance);
        let card = made.next().unwrap();
        assert_eq!(made.next(), None);
        let field = r#"; color:Default<string,"red">"#;
        let (request, compiled) = compile_after(&page(field), Some(owner.lock.clone()));
        let later = compiled.plan_hash;
        let fields = compiled.updated_lock.fields.values();
        let mut tables = fields.filter(|table| table.active.contains_key("text"));
        assert!(tables.next().unwrap().active.contains_key("color"));
        assert!(tables.next().is_none());
        let version = |live: &Live, id| live.core.store().read(|s| s.instance(id));
        let earlier = version(live, card)?.unwrap().plan;
        live.save_system(peer.session, owner.plan.header.lineage, request, compiled)?;
        let page = commonfabric_core_ir::identity::Id::from_bytes(owner.instance);
        assert_eq!(version(live, page)?.unwrap().plan.0, later);
        assert_eq!(version(live, card)?.unwrap().plan, earlier);
        drop(turn);
        directory.park_idle(std::time::Duration::ZERO)?;
        owner.open_to_all(dir.path())?;

        let asked = Arc::new(Mutex::new(vec![]));
        let mut turn = shared.turn(reader.id).await.unwrap();
        turn.slot.wake(shared, reader.id)?;
        reader.connect_services(shared, &mut turn, &peer, &[(7, "model")], &asked)?;
        let card = RuleSpace {
            instance: *card.as_bytes(),
            ..owner
        };
        reader.act(shared, &mut turn, (2, &peer), "connect", Some(&card))?;
        // The commit itself stores the request, which the server sends then.
        assert!(turn.slot.live.as_ref().unwrap().application.pending);
        shared.deliver(turn);
        rules_have_run(shared).await?;
        assert_eq!(*asked.lock().unwrap(), [7]);
        assert_eq!(reader.sent_as(dir.path())?, [1, 0]);
        Ok(())
    }

    /// What runs the rules can still hold the connection of a session that has
    /// ended.
    #[tokio::test]
    async fn a_session_with_limits_lends_its_authority_only_while_it_is_open() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (lease, peer, _output) = connect(&host);
        let actor = peer.session.principal;
        let writer = RuleWriter {
            actor,
            session: Some(peer.id),
            proof: None,
        };
        assert_eq!(writer.began(Some(&peer)), actor);
        drop(lease);
        assert_eq!(writer.began(Some(&peer)), NOBODY);
        Ok(())
    }

    /// A board, and two spaces with a rule that reads it.
    async fn watched_board(
        directory: &super::super::Directory,
        peer: &Arc<Peer>,
    ) -> HostResult<(RuleSpace, [RuleSpace; 2])> {
        let first = RuleSpace::install(directory, peer, WATCHER, |_| {}).await?;
        let second = RuleSpace::install_seeded(directory, peer, 10, WATCHER, |_| {}).await?;
        let board = RuleSpace::install_seeded(directory, peer, 9, BOARD, |_| {}).await?;
        for watcher in [&first, &second] {
            let mut turn = directory.shared.turn(watcher.id).await.unwrap();
            watcher.act(
                &directory.shared,
                &mut turn,
                (1, peer),
                "connect",
                Some(&board),
            )?;
        }
        Ok((board, [first, second]))
    }

    /// The turn of a writer, which has to be free without the help of the test.
    async fn free_turn(shared: &Shared, space: &RuleSpace) -> HostResult<Turn> {
        let limit = std::time::Duration::from_secs(20);
        let turn = tokio::time::timeout(limit, shared.turn(space.id)).await;
        Ok(turn.map_err(|_| "A writer waits for the rules of another space")??)
    }

    /// Somebody works in a space whose rule reads the board, so that this rule
    /// waits.
    #[tokio::test]
    async fn no_writer_waits_for_a_rule_of_another_space() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        let (board, [occupied, other]) = watched_board(&directory, &peer).await?;
        let turn = shared.turn(occupied.id).await.unwrap();
        for n in [2, 3] {
            let mut turn = free_turn(shared, &board).await?;
            board.act(shared, &mut turn, (n, &peer), "add", None)?;
            drop(turn);
            shared.rules_rest(other.id).await;
            assert_eq!(other.sent(dir.path())?, usize::from(n) - 1);
            // Pages that show the space of the rule get its new rows.
            assert_eq!(shared.unpublished_cut(other.id), None);
            drop(free_turn(shared, &other).await?);
        }
        drop(turn);
        rules_have_run(shared).await?;
        // One evaluation is enough for all the changes that waited for it.
        assert_eq!(occupied.sent(dir.path())?, 1);
        Ok(())
    }

    /// The rules of other spaces use all that the server has for rules.
    #[tokio::test]
    async fn a_writer_does_not_wait_until_a_rule_of_the_same_space_can_run() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        let (board, watchers) = watched_board(&directory, &peer).await?;
        let all = shared.rule_runs.available_permits() as u32;
        assert!(all < shared.deliveries.available_permits() as u32);
        let permits = shared.rule_runs.acquire_many(all).await?;
        let mut turn = free_turn(shared, &board).await?;
        board.act(shared, &mut turn, (2, &peer), "add", None)?;
        drop(turn);
        // The rules get as far as they can.
        tokio::task::yield_now().await;
        for watcher in &watchers {
            drop(free_turn(shared, watcher).await?);
            assert_eq!(watcher.sent(dir.path())?, 0);
        }
        drop(permits);
        rules_have_run(shared).await?;
        for watcher in &watchers {
            assert_eq!(watcher.sent(dir.path())?, 1);
        }
        Ok(())
    }

    /// Two people change a board in turn, so that the next writer always waits
    /// for the turn of the last one. One of the calls becomes due with the
    /// changes of the first person, and the other one with those of the second.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_agent_starts_while_the_board_is_always_in_use() -> HostResult<()> {
        use commonfabric_core_store::{binding::ParkedRead, schema::Value};
        let code = r#"
import {pattern,handler,agent,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Board=InstanceRef<{n:number}>;
interface State {board?:Board}
const connect=handler<{board:Board},State>(({board},s)=>{s.board=board;});
export const Watcher=pattern((s:PatternState<State>)=>{
 const {board}=s;
 const n=board===undefined?0:board.n;
 return {connect:connect(s),
 odd:agent<string>(n%2===1?{prompt:"Look",key:`${n}`}:undefined).pending,
 even:agent<string>(n>0&&n%2===0?{prompt:"Look",key:`${n}`}:undefined).pending};
});"#;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let (_b, second, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let people = [&second, &first];
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        let watcher = RuleSpace::install(&directory, &first, code, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &first, 9, BOARD, |_| {}).await?;
        let writer = (Subject::Principal(second.session.principal), Role::Writer);
        board.admit(dir.path(), &[writer, (Subject::Everyone, Role::Reader)])?;
        watcher.admit(dir.path(), &[writer])?;
        let mut turn = shared.turn(watcher.id).await.unwrap();
        watcher.act(shared, &mut turn, (1, &first), "connect", Some(&board))?;
        drop(turn);

        // For whom the events of each call ran.
        let asked = || -> HostResult<Vec<Vec<Vec<u8>>>> {
            let file = super::super::sharded_path(&dir.path().join("data"), watcher.id);
            let read = ParkedRead::open(file.join("space.sqlite"))?;
            let rules = watcher.plan.rules.keys();
            rules
                .map(|rule| {
                    let rows = read.snapshot().scan_relation(watcher.key(rule.0))?;
                    let people = rows.iter().filter_map(|row| match &row.fields[&7] {
                        Value::Bytes(person) => Some(person.clone()),
                        _ => None,
                    });
                    Ok(people.collect())
                })
                .collect()
        };
        let count = |asked: &[Vec<Vec<u8>>]| asked.iter().map(Vec::len).sum::<usize>();
        let mut n = 1u8;
        let mut turn = shared.turn(board.id).await.unwrap();
        while count(&asked()?) < 3 {
            assert!(n < 250, "No agent has started while the board was in use");
            let person = people[usize::from(n % 2)];
            board.act(shared, &mut turn, (n, person), "add", None)?;
            n += 1;
            let next = shared.turn(board.id);
            tokio::pin!(next);
            assert!(futures_util::poll!(&mut next).is_pending());
            drop(turn);
            turn = next.await.unwrap();
        }
        drop(turn);
        shared.rules_rest(watcher.id).await;
        for _ in people {
            let before = asked()?;
            let mut turn = shared.turn(board.id).await.unwrap();
            let person = people[usize::from(n % 2)];
            board.act(shared, &mut turn, (n, person), "add", None)?;
            n += 1;
            drop(turn);
            shared.rules_rest(watcher.id).await;
            let after = asked()?;
            assert_eq!(count(&after), count(&before) + 1);
            // The call that this change made due has only ever run for its person.
            let mut calls = before.iter().zip(&after);
            let (_, ran) = calls.find(|(old, new)| old.len() < new.len()).unwrap();
            assert!(ran.iter().all(|id| *id == person.session.principal.0));
        }
        Ok(())
    }

    /// The rules of a space that is in use need the turn of the board too.
    #[tokio::test]
    async fn a_run_that_waits_for_one_space_holds_no_other() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        let (board, [watcher, _]) = watched_board(&directory, &peer).await?;
        let spaces = BTreeSet::from([board.id, watcher.id]);
        // Whichever space comes first in the order in which others take turns.
        for (occupied, free) in [(&board, &watcher), (&watcher, &board)] {
            let turn = shared.turn(occupied.id).await.unwrap();
            let run = shared.run_place(&spaces);
            tokio::pin!(run);
            assert!(futures_util::poll!(&mut run).is_pending());
            drop(free_turn(shared, free).await?);
            assert_eq!(
                shared.rule_runs.available_permits(),
                shared.deliveries.available_permits().div_ceil(2)
            );
            drop(turn);
            let (turns, _place) = run.await;
            assert!(turns.keys().eq(&spaces));
        }
        Ok(())
    }

    /// Each time the run gets the space or a worker, the other one is in use. In
    /// the end it takes a worker first and then waits for the space.
    #[tokio::test]
    async fn a_run_that_never_finds_its_place_free_holds_up_no_other() -> HostResult<()> {
        for space_first in [false, true] {
            let dir = tempfile::tempdir()?;
            let directory = open_watched(dir.path())?;
            let shared = &directory.shared;
            let space = [1; 32];
            let spaces = BTreeSet::from([space]);
            let count = u32::try_from(shared.rule_runs.available_permits())?;
            let all = || shared.rule_runs.clone().acquire_many_owned(count);
            let mut workers = all().await?;
            let mut turn = None;
            if space_first {
                turn = Some(shared.turn(space).await.unwrap());
            }
            let run = shared.run_place(&spaces);
            tokio::pin!(run);
            assert!(futures_util::poll!(&mut run).is_pending());
            if !space_first {
                turn = Some(shared.turn(space).await.unwrap());
            }
            let mut waits_for_space = space_first;
            for _ in 1..runs::TRIES {
                if waits_for_space {
                    drop(turn.take());
                    assert!(futures_util::poll!(&mut run).is_pending());
                    turn = Some(shared.turn(space).await.unwrap());
                } else {
                    drop(workers);
                    assert!(futures_util::poll!(&mut run).is_pending());
                    workers = all().await?;
                }
                waits_for_space = !waits_for_space;
            }
            if waits_for_space {
                drop(turn.take());
                assert!(futures_util::poll!(&mut run).is_pending());
                // The runs that have the workers can wait for this line.
                let line = shared.waves.lock().unwrap().runs.line(space);
                assert!(line.try_lock().is_ok());
                drop(workers);
            } else {
                // One worker is enough for a run.
                drop(workers.split(1));
                assert!(futures_util::poll!(&mut run).is_pending());
                drop(turn.take());
            }
            let limit = std::time::Duration::from_secs(20);
            let (turns, _place) = tokio::time::timeout(limit, run).await?;
            assert!(turns.keys().eq(&spaces));
        }
        Ok(())
    }

    /// What the next writer does can need another evaluation for the same change.
    #[tokio::test]
    async fn a_change_is_settled_before_the_next_writer_gets_the_turn() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        let (board, [watcher, other]) = watched_board(&directory, &peer).await?;
        shared.catalog.replace_rule_sources(
            other.id,
            &shared
                .catalog
                .rule_sources(other.id)?
                .into_keys()
                .map(|rule| (rule, BTreeSet::new()))
                .collect(),
        )?;
        let (sender, mut evaluated) = tokio::sync::mpsc::unbounded_channel();
        let mut turn = shared.turn(watcher.id).await.unwrap();
        let live = turn.slot.live.as_mut().unwrap();
        live.application.after_rule_read = Some(Box::new(move || sender.send(()).unwrap()));
        drop(turn);
        let mut turn = shared.turn(board.id).await.unwrap();
        board.act(shared, &mut turn, (2, &peer), "add", None)?;
        drop(turn);
        evaluated.recv().await.unwrap();
        let _turn = free_turn(shared, &watcher).await?;
        assert!(shared.catalog.pending_rules(None)?.is_empty());
        Ok(())
    }

    /// An error closes the board or the space with the rule while the rule waits.
    #[tokio::test]
    async fn a_rule_that_waited_runs_after_its_spaces_open_again() -> HostResult<()> {
        for board_fails in [false, true] {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (_lease, peer, _output) = connect(&host);
            let dir = tempfile::tempdir()?;
            let directory = open_watched(dir.path())?;
            let shared = &directory.shared;
            let (board, [watcher, _]) = watched_board(&directory, &peer).await?;
            let mut rules = shared.turn(watcher.id).await.unwrap();
            let mut turn = shared.turn(board.id).await.unwrap();
            board.act(shared, &mut turn, (2, &peer), "add", None)?;
            let failed = if board_fails { &board } else { &watcher };
            let slot = if board_fails { &mut turn } else { &mut rules };
            slot.slot.fence(&std::io::Error::other("The disk is full"));
            drop((turn, rules));
            shared.rules_rest(watcher.id).await;
            assert_eq!(watcher.sent(dir.path())?, 0);
            shared.reopen_fenced(shared.turn(failed.id).await.unwrap());
            assert!(!shared.fenced(failed.id));
            rules_have_run(shared).await?;
            assert_eq!(watcher.sent(dir.path())?, 1, "board: {board_fails}");
        }
        Ok(())
    }

    /// A fence ends an evaluation, and the space opens again before the run learns
    /// of it.
    #[tokio::test]
    async fn a_short_fence_does_not_end_a_run() -> HostResult<()> {
        use runs::Settled;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let shared = &directory.shared;
        let (board, [watcher, _]) = watched_board(&directory, &peer).await?;
        let rules = shared.turn(watcher.id).await.unwrap();
        let mut turn = shared.turn(board.id).await.unwrap();
        board.act(shared, &mut turn, (2, &peer), "add", None)?;
        drop(turn);
        let attempt = Attempt::new((watcher.id, board.id));
        let settled = shared.settle_run(&attempt, Refreshed::Fenced);
        assert!(matches!(settled, Settled::Changed));
        drop(rules);
        rules_have_run(shared).await?;
        assert_eq!(watcher.sent(dir.path())?, 1);
        Ok(())
    }

    /// Two people change the board one after the other. The rule was to run for
    /// the first change, and reads what the second one left.
    #[tokio::test]
    async fn an_agent_does_not_work_for_one_person_on_the_change_of_another() -> HostResult<()> {
        use super::super::catalog::PendingRule;
        use commonfabric_core_store::members::Subject;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let (_b, second, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let watcher = RuleSpace::install(&directory, &first, ASKING_WATCHER, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &first, 9, BOARD, |_| {}).await?;
        let file = super::super::sharded_path(&dir.path().join("data"), board.id);
        let mut store = Store::open(file.join("space.sqlite"))?;
        let member = Subject::Principal(second.session.principal);
        store.set_member(member, Some(Role::Writer))?;
        store.park()?;
        let shared = &directory.shared;
        let mut turn = shared.turn(watcher.id).await.unwrap();
        watcher.act(shared, &mut turn, (1, &first), "connect", Some(&board))?;

        let mut writer = shared.turn(board.id).await.unwrap();
        writer.slot.wake(shared, board.id)?;
        board.submit(shared, &mut writer, 2, &first, "add")?;
        let (generation, position) = shared.last_cut(board.id)?;
        board.submit(shared, &mut writer, 3, &second, "add")?;
        drop(writer);
        let cause = PendingRule {
            id: 1,
            consumer: watcher.id,
            cut: RuleCut {
                source: board.id,
                generation,
                position,
            },
            writer: RuleWriter::new(first.session.principal, Some(&first)),
            depth: 0,
        };
        let held = [watcher.id].into();
        let mut busy = BTreeSet::new();
        turn.slot.update(|live| {
            let policy = &shared.policy;
            let (mut live, _, missing) =
                live.fire_space_issues(&cause, Some(&first), true, &held, policy)?;
            busy = missing;
            shared.finish_sources(&mut live)?;
            Ok(live)
        })?;
        assert_eq!(busy, [board.id].into());
        assert_eq!(watcher.sent(dir.path())?, 0);
        Ok(())
    }

    /// The rule reads the board for the first time after a session has stored
    /// whose rules its write evaluates and before the write.
    #[tokio::test]
    async fn a_rule_runs_for_a_write_that_was_staged_before_its_edge() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let known = RuleSpace::install(&directory, &peer, WATCHER, |_| {}).await?;
        let late = RuleSpace::install_seeded(&directory, &peer, 10, WATCHER, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &peer, 9, BOARD, |_| {}).await?;
        let shared = &directory.shared;
        for (n, watcher) in (1..).zip([&known, &late]) {
            let mut turn = shared.turn(watcher.id).await.unwrap();
            watcher.act(shared, &mut turn, (n, &peer), "connect", Some(&board))?;
        }
        let sources = shared.catalog.rule_sources(late.id)?;
        let none = sources.keys().map(|&rule| (rule, BTreeSet::new()));
        shared
            .catalog
            .replace_rule_sources(late.id, &none.collect())?;

        let mut turn = shared.turn(board.id).await.unwrap();
        turn.slot.wake(shared, board.id)?;
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let staged = shared.stage_engine_rules(store, board.id, &peer)?.unwrap();
        shared.catalog.replace_rule_sources(late.id, &sources)?;
        board.submit(shared, &mut turn, 3, &peer, "add")?;
        let store = turn.slot.live.as_ref().unwrap().core.store();
        staged.publish(store, board.id)?;
        drop(turn);
        rules_have_run(shared).await?;
        assert_eq!(known.sent(dir.path())?, 1);
        assert_eq!(late.sent(dir.path())?, 1);
        Ok(())
    }

    /// A call to an agent runs as the person who made the last change. What it
    /// reads is the same for everybody, so one person's act can end it for all,
    /// but not where that person may not read the board.
    #[tokio::test]
    async fn a_rule_that_runs_as_each_person_has_the_same_edges_for_all() -> HostResult<()> {
        use commonfabric_core_store::members::Subject;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let (_b, second, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let dir = tempfile::tempdir()?;
        let directory = open_watched(dir.path())?;
        let watcher = RuleSpace::install(&directory, &first, ASKING_WATCHER, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &first, 9, BOARD, |_| {}).await?;
        let file = super::super::sharded_path(&dir.path().join("data"), watcher.id);
        let mut store = Store::open(file.join("space.sqlite"))?;
        let member = Subject::Principal(second.session.principal);
        store.set_member(member, Some(Role::Writer))?;
        store.park()?;
        let shared = &directory.shared;
        for (n, (peer, name, to, read)) in (1..).zip([
            (&first, "connect", Some(&board), true),
            (&second, "note", None, true),
            (&second, "leave", None, false),
        ]) {
            let mut turn = shared.turn(watcher.id).await.unwrap();
            watcher.act(shared, &mut turn, (n, peer), name, to)?;
            let wakes = shared.catalog.watching_rules(board.id)?;
            assert_eq!(wakes.contains(&watcher.id), read, "{name}");
        }
        Ok(())
    }

    /// What happens while a rule waits for the turn of another space.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Meanwhile {
        Nothing,
        /// Another person changes the board that the rules watch.
        Change,
        /// The board is free. The handlers of the `once` calls read another space.
        /// That of the `agent` call loads all rows of its instance, so it needs
        /// that space too.
        HandlerReads,
        /// As above. The space of the rules is sealed for a while.
        HandlerReadsAndSeal,
        /// As above. Another person changes the board while the space of the rules
        /// is sealed.
        HandlerReadsThenChange,
        /// The handlers of the `once` calls read the board too.
        HandlersReadBoard,
        /// The board is sealed for a while.
        BoardSeal,
        /// The space of the rules also refers to a space, which leaves the server.
        Departure,
        /// The space of the rules also refers to a space, which is sealed for a
        /// move.
        Seal,
    }

    /// Whom the events of the `once` calls and that of the `agent` call ran for.
    type Runs = [Vec<&'static str>; 2];

    /// A second person changes a board that the rules of another space watch,
    /// while other work has the turn of a space that a rule or its handler
    /// needs. Nothing runs before that turn is free. Returns what ran after.
    async fn rules_over_occupied_space(case: Meanwhile) -> HostResult<Runs> {
        use crate::connectors::{Harness, Registry, SinkBinding};
        use commonfabric_core_exec::outbox::SinkSpec;
        use commonfabric_core_protocol::argument::Argument;
        use commonfabric_core_store::{
            binding::ParkedRead,
            labels::{Grant, LabelStore},
            members::Subject,
            schema::Value,
        };
        let board = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {n:Default<number,0>}
const add=handler<void,State>((_,s)=>{s.n+=1;});
export const Board=pattern((s:PatternState<State>)=>({n:s.n,add:add(s)}));"#;
        let watcher = r#"
import {pattern,handler,once,agent,type PatternState,type Default,type InstanceRef} from "@commonfabric/pattern-language";
type Board=InstanceRef<{n:number}>;
interface State {board?:Board; other?:Board; list:Default<{to:Board}[],[]>}
const connect=handler<{board:Board},State>(({board},s)=>{s.board=board;});
const refer=handler<{board:Board},State>(({board},s)=>{s.other=board;});
const append=handler<{board:Board},State>(({board},s)=>{s.list.push({to:board});});
const note=handler<{n:number},State>((_,s)=>{
 const to=s.list.at(0)?.to;
 return to===undefined||to.n>=0;
});
export const Watcher=pattern((s:PatternState<State>)=>{
 const {board}=s;
 const send=note(s);
 const changed=board!==undefined&&board.n>0;
 return {connect:connect(s),refer:refer(s),append:append(s),send,
 noted:once(send,changed?{n:1}:undefined,"changed").pending,
 again:once(send,changed?{n:2}:undefined,"changed").pending,
 asked:agent<string>(changed?{prompt:"Look",key:"changed"}:undefined).pending};
});"#;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let (_b, second, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let dir = tempfile::tempdir()?;
        let gate = Arc::new(LocationGate::default());
        for seed in [3, 9, 10] {
            let key = SigningKey::from_seed(&[seed; 32]);
            gate.table.open(&crate::auth::did(&key.did().digest()), 1);
        }
        let policy = super::super::CreationPolicy {
            default: Some(4),
            ..Default::default()
        };
        // The agent works only for the person who made the last change.
        let last = match case {
            Meanwhile::Change | Meanwhile::HandlerReadsThenChange => &first,
            _ => &second,
        };
        let watcher = compile_rules(watcher);
        let plan = commonfabric_core_ir::plan::decode_executable(&watcher.1.plan_bytes)?;
        // The harness has no queue in this space, so the server answers what the
        // agent asks for with an error.
        let (&effect, _) = plan.effects.iter().next().unwrap();
        let name = "harness";
        let id = [7; 32];
        let spec = SinkSpec {
            sink_id: id,
            ceiling: vec![],
            integrity: vec![commonfabric_core_kernel::IntegrityAtom::PolicyCertified {
                policy_id: name.into(),
                enforcer: None,
            }],
            response_confidentiality: vec![],
            repeatable: false,
            idempotent: true,
            max_retries: 0,
            max_response_bytes: 4096,
        };
        let binding = SinkBinding {
            plan: commonfabric_core_ir::plan::executable_hash(&plan)?,
            effect,
            name: name.into(),
            site: commonfabric_core_ir::identity::SiteId(id),
            grant: id,
            lifetime: std::time::Duration::from_secs(60),
            demand_installer: None,
        };
        let mut registry = Registry::default();
        let harness = Harness::new([6; 32], [[5; 32]].into());
        registry.register_harness(spec, harness, vec![binding])?;
        let mut grant = Some(Grant {
            id,
            kind: "send".into(),
            resource: id,
            grantee: commonfabric_core_kernel::Atom::User(crate::auth::did(
                &last.session.principal.0,
            )),
            deadline: None,
        });
        let directory = super::super::Directory::gated_with_effects(
            dir.path(),
            policy,
            gate.clone(),
            registry,
        )?;
        let shared = &directory.shared;
        let watcher = RuleSpace::install_compiled(&directory, &first, 3, watcher, |_| {}).await?;
        let other = RuleSpace::install_seeded(&directory, &first, 10, board, |_| {}).await?;
        let board = RuleSpace::install_seeded(&directory, &first, 9, board, |_| {}).await?;
        // The rules take turns in this order. While they wait for the first one,
        // the gate has not admitted their space yet.
        assert!(other.id < watcher.id);
        let file = |space: &RuleSpace| {
            let path = super::super::sharded_path(&dir.path().join("data"), space.id);
            path.join("space.sqlite")
        };
        for space in [&board, &other, &watcher] {
            let mut store = Store::open(file(space))?;
            let person = Subject::Principal(second.session.principal);
            store.set_member(person, Some(Role::Writer))?;
            if space.id == watcher.id {
                let grant = grant.take().unwrap();
                LabelStore::open(&store)?.write(&mut store, |tx| tx.record_grant(grant))?;
            } else {
                // The rules may send what everybody can read.
                store.set_member(Subject::Everyone, Some(Role::Reader))?;
            }
            store.park()?;
        }
        let mut turn = shared.turn(watcher.id).await.unwrap();
        turn.slot.wake(shared, watcher.id)?;
        let links = [
            Some(("connect", &board)),
            match case {
                Meanwhile::HandlerReads
                | Meanwhile::HandlerReadsAndSeal
                | Meanwhile::HandlerReadsThenChange => Some(("append", &other)),
                Meanwhile::HandlersReadBoard => Some(("append", &board)),
                Meanwhile::Departure | Meanwhile::Seal => Some(("refer", &other)),
                Meanwhile::Nothing | Meanwhile::Change | Meanwhile::BoardSeal => None,
            },
        ];
        let act = |turn: &mut Turn, n, verb, to: &RuleSpace| {
            // A session can pass on only what the server has shown to it.
            first.ids.lock().unwrap().sent(to.id, to.instance);
            let reference = Argument::ExternalInstance {
                space: to.id,
                instance: to.instance,
            };
            watcher.submit_with(shared, turn, (n, &first), verb, Some(reference))
        };
        for (n, (verb, to)) in (1..).zip(links.into_iter().flatten()) {
            act(&mut turn, n, verb, to)?;
        }
        drop(turn);
        let markers = [false, true].map(|agent| {
            let personal = commonfabric_core_exec::firing::personal;
            let rules = watcher.plan.rules.iter();
            let rules = rules.filter(|(_, rule)| personal(&rule.principal) == agent);
            rules
                .map(|(rule, _)| watcher.key(rule.0))
                .collect::<Vec<_>>()
        });
        let people = [(&first, "first"), (&second, "second")]
            .map(|(peer, name)| (Value::Bytes(peer.session.principal.0.to_vec()), name));
        // The rules can have the turn of their space while they wait.
        let runs = || -> HostResult<Runs> {
            let read = ParkedRead::open(file(&watcher))?;
            let mut runs = Runs::default();
            for (agent, (runs, markers)) in runs.iter_mut().zip(&markers).enumerate() {
                let mut rows = Vec::new();
                for marker in markers {
                    rows.extend(read.snapshot().scan_relation(*marker)?);
                }
                for row in rows {
                    // The handler of an agent makes a request, and the others
                    // return a value.
                    let ran = match (&row.fields[&5], &row.fields[&11]) {
                        (Value::Bytes(request), _) if agent == 1 => !request.is_empty(),
                        (_, Value::Record(output)) => output.get(&2) == Some(&Value::Bool(true)),
                        _ => false,
                    };
                    assert!(ran, "{row:?}");
                    let person = people.iter().find(|(id, _)| *id == row.fields[&7]);
                    runs.push(person.unwrap().1);
                }
            }
            Ok(runs)
        };

        let mut occupied = shared.turn(other.id).await.unwrap();
        let mut turn = shared.turn(board.id).await.unwrap();
        turn.slot.wake(shared, board.id)?;
        let change = |turn: &mut Turn, n, peer: &Arc<Peer>| {
            board.submit(shared, turn, n, peer, "add")?;
            shared.invalidate_from(board.id, Some(RuleCause::session(peer)))
        };
        change(&mut turn, 7, &second)?;
        let board_is_free = links[1].is_some_and(|(_, to)| to.id == other.id);
        if board_is_free {
            std::mem::swap(&mut turn, &mut occupied);
        }
        drop(occupied);
        // The rules can wait for a space that is free again at once. The test goes
        // on when they wait for the one that it has the turn of.
        let mut awaited = shared.awaited_sources.subscribe();
        tokio::select! {
            spaces = awaited.wait_for(|spaces| spaces.contains(&turn.id)) => drop(spaces?),
            _ = shared.rules_rest(watcher.id) => panic!("The rule did not wait"),
        }
        assert_eq!(runs()?, Runs::default());
        match case {
            Meanwhile::Change => change(&mut turn, 8, &first)?,
            Meanwhile::HandlerReadsAndSeal | Meanwhile::HandlerReadsThenChange => {
                gate.table.seal(&crate::auth::did(&watcher.id));
            }
            Meanwhile::BoardSeal => gate.table.seal(&crate::auth::did(&board.id)),
            Meanwhile::Departure | Meanwhile::Seal => {
                let name = crate::auth::did(&other.id);
                gate.table.seal(&name);
                if case == Meanwhile::Departure {
                    gate.table.forget(&name);
                    gate.set_location(&name, crate::interconnect::SpaceLocation::Elsewhere);
                }
            }
            Meanwhile::Nothing | Meanwhile::HandlerReads | Meanwhile::HandlersReadBoard => (),
        }
        drop(turn);
        shared.rules_rest(watcher.id).await;
        if case == Meanwhile::HandlerReadsThenChange {
            let mut turn = shared.turn(board.id).await.unwrap();
            turn.slot.wake(shared, board.id)?;
            change(&mut turn, 8, &first)?;
        }
        let sealed = match case {
            Meanwhile::HandlerReadsAndSeal | Meanwhile::HandlerReadsThenChange => Some(&watcher),
            Meanwhile::BoardSeal => Some(&board),
            _ => None,
        };
        if let Some(space) = sealed {
            assert_eq!(runs()?, Runs::default());
            gate.table.open(&crate::auth::did(&space.id), 2);
        }
        shared.tasks.close();
        shared.tasks.wait().await;
        assert!(shared.catalog.pending_rules(None)?.is_empty());
        let store = rusqlite::Connection::open(file(&watcher))?;
        for table in ["queued_issues", "issue_writers"] {
            let count = format!("SELECT count(*) FROM {table}");
            let rows: i64 = store.query_row(&count, [], |row| row.get(0))?;
            assert_eq!(rows, 0, "{table}");
        }
        runs()
    }

    /// The first person made the instance with the rules, so the events of its
    /// `once` calls run for them. That of the `agent` call runs for the person
    /// who made the last change.
    async fn check_occupied_space(case: Meanwhile) -> HostResult<()> {
        let limit = std::time::Duration::from_secs(60);
        let runs = tokio::time::timeout(limit, rules_over_occupied_space(case)).await??;
        let last = match case {
            Meanwhile::Change | Meanwhile::HandlerReadsThenChange => "first",
            _ => "second",
        };
        assert_eq!(runs, [vec!["first"; 2], vec![last]]);
        Ok(())
    }

    #[tokio::test]
    async fn a_rule_waits_for_the_turn_of_a_space_that_it_reads() -> HostResult<()> {
        check_occupied_space(Meanwhile::Nothing).await
    }

    #[tokio::test]
    async fn a_rule_waits_for_the_turn_of_a_space_that_its_handler_reads() -> HostResult<()> {
        check_occupied_space(Meanwhile::HandlerReads).await
    }

    #[tokio::test]
    async fn two_rules_run_whose_handlers_read_the_space_that_has_changed() -> HostResult<()> {
        check_occupied_space(Meanwhile::HandlersReadBoard).await
    }

    #[tokio::test]
    async fn an_agent_that_waited_works_for_the_person_who_made_the_last_change() -> HostResult<()>
    {
        check_occupied_space(Meanwhile::Change).await
    }

    #[tokio::test]
    async fn an_agent_whose_event_waited_works_for_the_person_who_made_the_last_change()
    -> HostResult<()> {
        check_occupied_space(Meanwhile::HandlerReadsThenChange).await
    }

    #[tokio::test]
    async fn an_event_that_waited_is_sent_after_its_space_was_sealed() -> HostResult<()> {
        check_occupied_space(Meanwhile::HandlerReadsAndSeal).await
    }

    #[tokio::test]
    async fn a_rule_waits_while_the_space_that_has_changed_is_sealed() -> HostResult<()> {
        check_occupied_space(Meanwhile::BoardSeal).await
    }

    #[tokio::test]
    async fn a_rule_runs_when_a_space_that_it_waited_for_has_left() -> HostResult<()> {
        check_occupied_space(Meanwhile::Departure).await
    }

    #[tokio::test]
    async fn a_rule_runs_when_a_space_that_it_waited_for_is_sealed() -> HostResult<()> {
        check_occupied_space(Meanwhile::Seal).await
    }

    /// Another member caused the events with a change in another space, and may
    /// not read the instance that has the calls.
    #[tokio::test]
    async fn an_event_that_another_space_caused_needs_only_the_rights_of_the_creator()
    -> HostResult<()> {
        use super::super::catalog::PendingRule;
        use commonfabric_core_store::{labels::LabelStore, members::Subject, schema::Value};
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let (_b, member, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let (_c, delegate, _out_c) = connect_as(&host, AuthorityCase::Delegate, 5);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; saved:Default<{note:string}[],[]>}
const add=handler<void,State>((_,s)=>{s.tasks.push({text:"task"});});
const save=handler<{text:string},State>(({text},s)=>{s.saved.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),send,tasks:s.tasks.map(task=>({pending:once(send,{text:task.text}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &creator, code, |plan| {
            let budget = &mut plan.rules.values_mut().next().unwrap().budget;
            budget.effects = 1;
            budget.interval_seconds = 1;
        })
        .await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let start = crate::lifecycle::now();
        turn.slot.live.as_mut().unwrap().application.issue_time = Some(start);
        space.submit(shared, &mut turn, 1, &creator, "add")?;
        space.edit(shared, &mut turn, |store| {
            store.set_member(
                Subject::Principal(member.session.principal),
                Some(Role::Writer),
            )?;
            let user = crate::auth::did(&creator.session.principal.0);
            let label = commonfabric_core_kernel::Label {
                confidentiality: vec![vec![commonfabric_core_kernel::Atom::User(user)]],
                integrity: vec![],
            };
            let shape = commonfabric_core_kernel::FactoredLabel::try_from(label)?;
            let class =
                LabelStore::open(store)?.write(store, |tx| tx.intern_class_shape(&shape))?;
            let instance = commonfabric_core_ir::identity::Id::from_bytes(space.instance);
            Ok(store.write(|w| w.label_instance(instance, class))?)
        })?;
        space.copies(shared, &mut turn, space.relation("text"), 0..3, true)?;
        let relation = space.key(space.plan.rules.keys().next().unwrap().0);
        let markers = |turn: &Turn| {
            let store = turn.slot.live.as_ref().unwrap().core.store();
            store.read(|s| s.scan_relation(relation))
        };
        assert_eq!(markers(&turn)?.len(), 1);
        // The first change keeps the two events that its allowance holds. A
        // newer change in the other space does not take them from the creator.
        for (n, (id, peer, current, held)) in (2..).zip([
            (7, &member, true, 2),
            (7, &member, false, 1),
            (8, &delegate, true, 1),
            (7, &member, false, 0),
        ]) {
            let cause = PendingRule {
                id,
                consumer: space.id,
                cut: RuleCut {
                    source: [9; 32],
                    generation: 0,
                    position: 1,
                },
                writer: RuleWriter::new(peer.session.principal, Some(peer)),
                depth: 0,
            };
            let mut retry = None;
            turn.slot.update(|mut live| {
                live.application.issue_time = Some(start + n * 2_000);
                let live = live.fire_space_issues(
                    &cause,
                    None,
                    current,
                    &BTreeSet::new(),
                    &shared.policy,
                )?;
                retry = live.1;
                Ok(live.0)
            })?;
            let store = turn.slot.live.as_ref().unwrap().core.store();
            assert_eq!(store.queued_issues(7)?.len(), held, "{n}");
            assert_eq!(retry.is_some(), id == 7 && held > 0, "{n}");
        }
        let rows = markers(&turn)?;
        assert_eq!(rows.len(), 4);
        let actor = Value::Bytes(creator.session.principal.0.to_vec());
        assert!(rows.iter().all(|row| row.fields[&7] == actor));
        Ok(())
    }

    /// A session causes an event over the allowance. It ends, and its person
    /// leaves the space. The retry sends the event as the creator. Another space
    /// learns who caused the change: the session, if it acts for its person, and
    /// otherwise the person, here one who might only send.
    #[tokio::test]
    async fn a_retry_keeps_who_caused_an_event_after_they_have_left() -> HostResult<()> {
        check_retry_after_end(AuthorityCase::DelegateWriter, Role::Writer).await?;
        check_retry_after_end(AuthorityCase::Direct, Role::Sender).await
    }

    async fn check_retry_after_end(case: AuthorityCase, role: Role) -> HostResult<()> {
        use commonfabric_core_store::{members::Subject, schema::Value};
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let (_b, other, _out_b) = connect_as(&host, case, 5);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            sender_role: true,
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,type AdmitsSender,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; saved:Default<{note:string}[],[]>}
const add=handler<AdmitsSender<void>,State>((_,s)=>{s.tasks.push({text:"task"});});
const save=handler<{text:string},State>(({text},s)=>{s.saved.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),send,tasks:s.tasks.map(task=>({pending:once(send,{text:task.text}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &creator, code, |plan| {
            let budget = &mut plan.rules.values_mut().next().unwrap().budget;
            budget.effects = 1;
            budget.interval_seconds = 1;
        })
        .await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let start = crate::lifecycle::now();
        turn.slot.live.as_mut().unwrap().application.issue_time = Some(start);
        space.edit(shared, &mut turn, |store| {
            let person = Subject::Principal(other.session.principal);
            Ok(store.set_member(person, Some(role))?)
        })?;
        space.submit(shared, &mut turn, 1, &creator, "add")?;
        space.submit(shared, &mut turn, 2, &other, "add")?;
        let relation = space.key(space.plan.rules.keys().next().unwrap().0);
        let runner = Value::Bytes(creator.session.principal.0.to_vec());
        let markers = |turn: &Turn| -> HostResult<usize> {
            let store = turn.slot.live.as_ref().unwrap().core.store();
            let rows = store.read(|s| s.scan_relation(relation))?;
            assert!(rows.iter().all(|row| row.fields[&7] == runner));
            Ok(rows.len())
        };
        assert_eq!(markers(&turn)?, 1);
        space.edit(shared, &mut turn, |store| {
            let person = Subject::Principal(other.session.principal);
            Ok(store.set_member(person, None)?)
        })?;

        let edge = (space.id, crate::directory::catalog::EdgeKind::RuleTrigger);
        shared.catalog.replace_edges([9; 32], &[edge])?;
        turn.slot.update(|mut live| {
            live.application.issue_time = Some(start + 2_000);
            let (&ingress, _) = live.application.issue_deadlines.first_key_value().unwrap();
            Ok(live
                .drain_issue_scan(Some(ingress), None, &shared.policy)?
                .0)
        })?;
        assert_eq!(markers(&turn)?, 2);
        let causes = shared.catalog.pending_rules(None)?;
        let [cause] = &causes[..] else {
            panic!("{} causes", causes.len())
        };
        assert!(cause.writer.actor == other.session.principal);
        let limited = (role == Role::Writer).then_some(other.id);
        assert_eq!(cause.writer.session, limited);
        assert_eq!(cause.writer.proof.is_some(), limited.is_some());
        Ok(())
    }

    /// Two instances of one pattern in a space, made by two people. A sender's
    /// change starts the event of its row, as the creator, also through a session
    /// that covers only this space. It starts no run of an agent and no call in the
    /// user scope. The next change of a
    /// member starts these for all rows, as that member. Then a creator leaves:
    /// a sender's change sends nothing, and the next one of a member refuses the
    /// events of both rows.
    #[tokio::test]
    async fn each_instance_sends_its_events_as_its_own_creator() -> HostResult<()> {
        use commonfabric_core_ir::plan::RulePrincipal;
        use commonfabric_core_store::{members::Subject, schema::Value};
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, first, _out_a) = connect(&host);
        let (_b, second, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let (_c, sender, _out_c) = connect_as(&host, AuthorityCase::Direct, 6);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            sender_role: true,
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,agent,type AdmitsSender,type PatternState,type PerUser,type Default} from "@commonfabric/pattern-language";
interface State {tasks:Default<{text:string}[],[]>; saved:Default<{note:string}[],[]>}
const add=handler<AdmitsSender<void>,State>((_,s)=>{s.tasks.push({text:"task"});});
const save=handler<{text:string},State>(({text},s)=>{s.saved.push({note:text});});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),send,
 tasks:s.tasks.map(task=>({pending:once(send,{text:task.text}).pending})),
 mine:s.tasks.map(task=>({pending:once<PerUser<boolean>>(send,{text:task.text}).pending})),
 runs:s.tasks.map(task=>({pending:agent<string>({prompt:task.text}).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &first, code, |_| {}).await?;
        let (_d, limited, _out_d) = connect_as(&host, AuthorityCase::Within(space.id), 6);
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        let mut own = [0; 32];
        space.edit(shared, &mut turn, |store| {
            for (peer, role) in [(&second, Role::Writer), (&sender, Role::Sender)] {
                store.set_member(Subject::Principal(peer.session.principal), Some(role))?;
            }
            Ok(())
        })?;
        turn.slot.update(|mut live| {
            let created = space.created as i64;
            let place = Some((&[34; 32][..], live.position + 1));
            let made = live.core.instantiate_event(
                second.session,
                space.plan.header.lineage,
                &Default::default(),
                false,
                created,
                place,
            );
            own = *made.unwrap().instance_id.as_bytes();
            Ok(live)
        })?;
        let rows = |turn: &Turn, personal: bool| -> HostResult<Vec<_>> {
            let is = |rule: &RulePrincipal| commonfabric_core_exec::firing::personal(rule);
            let store = turn.slot.live.as_ref().unwrap().core.store();
            let mut rows = Vec::new();
            for (rule, def) in &space.plan.rules {
                if is(&def.principal) == personal {
                    rows.extend(store.read(|s| s.scan_relation(space.key(rule.0)))?);
                }
            }
            Ok(rows)
        };
        let sent = |turn: &Turn, personal: bool| -> HostResult<Vec<Value>> {
            let rows = rows(turn, personal)?;
            Ok(rows.iter().map(|row| row.fields[&7].clone()).collect())
        };
        // How the evaluation for the last change ended. Its target names one of
        // two handlers, by whether the session has limits.
        let outcome = |turn: &Turn| -> HostResult<Vec<u8>> {
            let store = turn.slot.live.as_ref().unwrap().core.store();
            let db = rusqlite::Connection::open(store.path())?;
            let handlers = [3, 4].map(|n| (u32::MAX - n).to_le_bytes());
            Ok(db.query_row(
                "SELECT outcome FROM events WHERE substr(target,33,4) IN (?,?) \
                 ORDER BY batch DESC, ingress DESC LIMIT 1",
                handlers,
                |row| row.get(0),
            )?)
        };
        let mut steps = 1..;
        for (n, instance, creator, member) in [
            (1, space.instance, &first, &second),
            (2, own, &second, &first),
        ] {
            let space = RuleSpace {
                instance,
                plan: space.plan.clone(),
                lock: space.lock.clone(),
                ..space
            };
            let creator = Value::Bytes(creator.session.principal.0.to_vec());
            let personal = sent(&turn, true)?;
            for (own, peer) in [(1, &sender), (2, &limited), (3, member)] {
                space.submit(shared, &mut turn, steps.next().unwrap(), peer, "add")?;
                assert_eq!(outcome(&turn)?, b"delivered", "{n} {own}");
                let actors = sent(&turn, false)?;
                assert_eq!(actors.len(), 3 * (n - 1) + own);
                assert_eq!(actors.iter().filter(|&a| *a == creator).count(), own);
                if own < 3 {
                    assert_eq!(sent(&turn, true)?, personal, "{n} {own}");
                }
            }
            // Two calls for each of the three rows.
            let member = Value::Bytes(member.session.principal.0.to_vec());
            let personal = sent(&turn, true)?;
            assert_eq!(personal.len(), 6 * n);
            assert_eq!(personal.iter().filter(|&a| *a == member).count(), 6);
        }

        space.edit(shared, &mut turn, |store| {
            let person = |peer: &Peer| Subject::Principal(peer.session.principal);
            store.set_member(person(&second), Some(Role::Owner))?;
            store.set_member(person(&first), None)?;
            Ok(())
        })?;
        let before = rows(&turn, false)?;
        space.submit(shared, &mut turn, steps.next().unwrap(), &sender, "add")?;
        assert_eq!(rows(&turn, false)?.len(), before.len());
        space.submit(shared, &mut turn, steps.next().unwrap(), &second, "add")?;
        let mut refused = rows(&turn, false)?;
        refused.retain(|row| before.iter().all(|old| old.id != row.id));
        assert_eq!(refused.len(), 2);
        let error = Value::text(&"creator-lost-access".into());
        let error = Value::Record([(0, error), (1, Value::Bool(false))].into());
        assert!(refused.iter().all(|row| row.fields[&11] == error));
        Ok(())
    }

    /// A row makes an event of the instance due, whose query asks a model and
    /// whose handler asks a service. Both requests are made as the creator. The
    /// agent that the answers make due works for the person who added the row. The
    /// run for a sender's row waits for the next change of a member. Where several
    /// people wait for the same answer, the first of them who may write when it
    /// arrives starts it.
    #[test]
    fn an_answer_starts_an_agent_only_for_the_person_who_began() {
        /// The stack of a directory worker. An evaluation nests deeply.
        const STACK: usize = crate::launch::EVALUATION_STACK_BYTES;
        let test = async {
            let principal = |seed: u8| SigningKey::from_seed(&[seed; 32]).did().digest();
            let (writer, sender) = ((5, Role::Writer), (6, Role::Sender));
            // The store does not return them in the order of their names.
            let (first, second) = match principal(5) > principal(7) {
                true => (5, 7),
                false => (7, 5),
            };
            let writers = [first, second].map(|seed| (seed, Role::Writer));
            for people in [&[writer][..], &[sender], &[sender, writer], &writers] {
                check_agent_after_answers(people, false, false).await?;
            }
            check_agent_after_answers(&writers, false, true).await?;
            check_agent_after_answers(&[writer], true, false).await
        };
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        let runtime = runtime.enable_all().thread_stack_size(STACK).build();
        std::thread::scope(|scope| {
            let thread = std::thread::Builder::new().stack_size(STACK);
            let run = || runtime.unwrap().block_on(test).unwrap();
            let run = thread.spawn_scoped(scope, run).unwrap();
            run.join().unwrap();
        });
    }

    /// Each of `people` adds a row with the same text. With `over_rate`, each adds
    /// another one at once, while the call may ask the model once in a second.
    /// `leaves` takes the first person's right to write before the answers arrive.
    async fn check_agent_after_answers(
        people: &[(u8, Role)],
        over_rate: bool,
        leaves: bool,
    ) -> HostResult<()> {
        use commonfabric_core_store::{members::Subject, schema::Value};
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_a, creator, _out_a) = connect(&host);
        let sessions = people
            .iter()
            .map(|&(seed, role)| (connect_as(&host, AuthorityCase::Direct, seed), role))
            .collect::<Vec<_>>();
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            sender_role: true,
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,agent,fetch,generateText,type AdmitsSender,type PatternState,type Default} from "@commonfabric/pattern-language";
interface Task {text:string; kind?:string}
interface State {tasks:Default<Task[],[]>}
const add=handler<AdmitsSender<void>,State>((_,s)=>{s.tasks.push({text:"fig"});});
const plum=handler<void,State>((_,s)=>{s.tasks.push({text:"plum"});});
const save=handler<{task:Task;kind:string},State>(({task,kind})=>{
 task.kind=kind;
 fetch({method:"POST",url:"/save",body:kind,sink:"save"});
});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {add:add(s),plum:plum(s),send,
 kinds:s.tasks.map(task=>{
  const kind=generateText({prompt:task.text}).result;
  return {pending:once(send,kind?{task,kind}:undefined,task.text).pending};
 }),
 runs:s.tasks.map(task=>({pending:agent<string>(task.kind?{prompt:task.kind}:undefined).pending}))};
});"#;
        let space = RuleSpace::install(&directory, &creator, code, |plan| {
            for rule in plan.rules.values_mut() {
                let personal = commonfabric_core_exec::firing::personal(&rule.principal);
                if over_rate && !personal {
                    rule.budget.effects = 1;
                    rule.budget.interval_seconds = 1;
                }
            }
        })
        .await?;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;

        let asked = Arc::new(Mutex::new(vec![]));
        let services = [(7, "model"), (8, "save")];
        let responses = space.connect_services(shared, &mut turn, &creator, &services, &asked)?;
        space.edit(shared, &mut turn, |store| {
            for ((_, person, _), role) in &sessions {
                store.set_member(Subject::Principal(person.session.principal), Some(*role))?;
            }
            Ok(())
        })?;

        let mut steps = 1..;
        for ((_, person, _), _) in &sessions {
            for verb in ["add", "plum"].iter().take(1 + usize::from(over_rate)) {
                let step = steps.next().unwrap();
                space.submit(shared, &mut turn, step, person, verb)?;
            }
        }
        // Nobody is recorded for a request that was not sent.
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let responses = store.read(|s| s.scan_relation(responses))?;
        let db = rusqlite::Connection::open(store.path())?;
        let sql = "SELECT count(DISTINCT request) FROM request_causes";
        let recorded: usize = db.query_row(sql, [], |row| row.get(0))?;
        assert_eq!(recorded, responses.len());
        drop(db);
        if leaves {
            let ((_, person, _), _) = &sessions[0];
            let person = Subject::Principal(person.session.principal);
            space.edit(shared, &mut turn, |store| {
                Ok(store.set_member(person, Some(Role::Reader))?)
            })?;
        }
        // As in the server, the answers arrive in a task of their own.
        shared.deliver(turn);
        shared.tasks.close();
        tokio::time::timeout(std::time::Duration::from_secs(60), shared.tasks.wait()).await?;
        // The model is asked once for each text, also after a sender's change.
        let texts = 1 + usize::from(over_rate);
        let rows = people.len() * texts;
        let mut expected = vec![7; texts];
        expected.extend(vec![8; rows]);
        asked.lock().unwrap().sort();
        assert_eq!(*asked.lock().unwrap(), expected);
        let turn = shared.turn(space.id).await.unwrap();
        let store = turn.slot.live.as_ref().unwrap().core.store();
        let sent = |agent: bool| -> HostResult<Vec<Value>> {
            let mut actors = vec![];
            for (rule, r) in &space.plan.rules {
                let call = matches!(
                    r.principal,
                    commonfabric_core_ir::plan::RulePrincipal::Writer { .. }
                );
                if call && commonfabric_core_exec::firing::personal(&r.principal) == agent {
                    let rows = store.read(|s| s.scan_relation(space.key(rule.0)))?;
                    actors.extend(rows.iter().map(|row| row.fields[&7].clone()));
                }
            }
            Ok(actors)
        };
        let actor = |peer: &Peer| Value::Bytes(peer.session.principal.0.to_vec());
        assert_eq!(sent(false)?, vec![actor(&creator); rows]);
        let here = sessions.iter().skip(usize::from(leaves));
        let mut writers = here.filter(|(_, role)| role.can_write());
        let runs = writers
            .next()
            .map_or(vec![], |((_, writer, _), _)| vec![actor(writer); rows]);
        assert_eq!(sent(true)?, runs);
        Ok(())
    }

    /// The second version of the pattern has another request, which takes the
    /// number of the first one in the lock.
    #[tokio::test]
    async fn an_answer_belongs_to_the_version_that_sent_its_request() -> HostResult<()> {
        // The save comes before the request is sent, or while the sink holds it.
        for held in [false, true] {
            check_answer_after_save(held).await?;
        }
        Ok(())
    }

    async fn check_answer_after_save(held: bool) -> HostResult<()> {
        use crate::connectors::{Connector, Delivery, Frame, Registry, Reply, SinkBinding};
        use commonfabric_core_compiler::{CompileResponse, LockMode, PlanLock, compile_in_process};
        use commonfabric_core_exec::outbox::SinkSpec;
        use commonfabric_core_ir::{identity::SiteId, plan};
        use commonfabric_core_store::{
            events::EventTarget,
            labels::{Grant, LabelStore},
            log::read_batch,
        };
        use tokio::sync::mpsc;

        type Sent = (u8, String, mpsc::Sender<Frame>);
        struct Service(u8, mpsc::UnboundedSender<Sent>);
        impl Connector for Service {
            fn sink_id(&self) -> [u8; 32] {
                [self.0; 32]
            }
            fn accepts(&self, _: &[u8]) -> bool {
                true
            }
            fn decodes(&self, _: &[u8]) -> bool {
                true
            }
            fn send(&mut self, delivery: Delivery<'_>) -> Reply {
                let (answer, frames) = mpsc::channel(1);
                let text = String::from_utf8_lossy(delivery.bytes);
                let urls = ["/save", "/audit"];
                let url = urls.into_iter().find(|url| text.contains(url)).unwrap();
                self.1.send((self.0, url.into(), answer)).unwrap();
                Reply::Deferred(frames)
            }
        }

        const SAVE: &str = r#"fetch({method:"POST",url:"/save",body:"one",sink:"save"});"#;
        const AUDIT: &str = r#"fetch({method:"POST",url:"/audit",body:"two",sink:"save"});"#;
        let code = |requests: &str| {
            format!(
                r#"import {{pattern,handler,fetch,type PatternState,type Default}} from "@commonfabric/pattern-language";
interface State {{sent:Default<number,0>}}
const send=handler<void,State>((_,s)=>{{s.sent+=1;{requests}}});
export const Letter=pattern((s:PatternState<State>)=>({{send:send(s),sent:s.sent}}));"#
            )
        };
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _output) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = super::super::CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let shared = &directory.shared;
        let (mut request, compiled) = compile_rules(&code(SAVE));
        let first = (request.clone(), compiled);
        let mut space = RuleSpace::install_compiled(&directory, &peer, 3, first, |_| {}).await?;

        // The author gives the number of the request to the new one. An answer
        // to the first version could then reach the wrong receiver.
        request.modules = [("main.tsx".into(), code(&format!("{AUDIT}{SAVE}")))].into();
        let lock = space.lock.to_json().unwrap().replace("%2Fsave", "%2Faudit");
        request.lock = Some(PlanLock::parse(&lock).unwrap());
        request.lock_mode = LockMode::Update;
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compile_in_process(&request)
        else {
            panic!("the second version compiles")
        };
        let next = plan::decode_executable(&compiled.plan_bytes)?;
        let (&old, _) = space.plan.effects.iter().next().unwrap();
        let (&added, _) = next.effects.iter().find(|(id, _)| **id != old).unwrap();
        assert!(next.effects.contains_key(&old));

        let (sent, mut requests) = mpsc::unbounded_channel();
        let mut registry = Registry::default();
        let mut register = |n: u8, sites: &[(plan::PlanHash, plan::EffectId, u8)]| {
            let spec = SinkSpec {
                sink_id: [n; 32],
                ceiling: vec![],
                integrity: vec![],
                response_confidentiality: vec![],
                repeatable: false,
                idempotent: true,
                max_retries: 0,
                max_response_bytes: 4096,
            };
            let binding = |&(plan, effect, site): &(_, _, u8)| SinkBinding {
                plan,
                effect,
                name: "save".into(),
                site: SiteId([site; 32]),
                grant: [n; 32],
                lifetime: std::time::Duration::from_secs(60),
                demand_installer: None,
            };
            let bindings = sites.iter().map(binding).collect();
            registry.register(spec, Service(n, sent.clone()), bindings)
        };
        // The sink 7 is for `/save`, and the sink 8 for `/audit`.
        let (before, after) = (
            plan::PlanHash(space.hash),
            plan::PlanHash(compiled.plan_hash),
        );
        register(7, &[(before, old, 1), (after, added, 2)])?;
        register(8, &[(after, old, 3)])?;

        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        turn.slot.live.as_mut().unwrap().application.effects = Arc::new(registry);
        space.edit(shared, &mut turn, |store| {
            let grant = |n: u8| Grant {
                id: [n; 32],
                kind: "send".into(),
                resource: [n; 32],
                grantee: commonfabric_core_kernel::Atom::User(crate::auth::did(
                    &peer.session.principal.0,
                )),
                deadline: None,
            };
            Ok(LabelStore::open(store)?.write(store, |tx| {
                [7, 8]
                    .into_iter()
                    .try_for_each(|n| tx.record_grant(grant(n)))
            })?)
        })?;
        space.submit(shared, &mut turn, 1, &peer, "send")?;

        let mut waiting = None;
        if held {
            shared.deliver(turn);
            waiting = Some(requests.recv().await.unwrap());
            turn = shared.turn(space.id).await.unwrap();
        }
        let live = turn.slot.live.as_mut().unwrap();
        live.save_system(peer.session, next.header.lineage, request, compiled)?;
        space.edit(shared, &mut turn, |_| Ok(()))?;
        let instance = commonfabric_core_ir::identity::Id::from_bytes(space.instance);
        let live = turn.slot.live.as_ref().unwrap();
        let running = live.core.store().read(|s| s.instance(instance))?;
        assert_eq!(running.unwrap().plan, after);
        shared.deliver(turn);

        let (sink, url, answer) = match waiting {
            Some(waiting) => waiting,
            None => requests.recv().await.unwrap(),
        };
        assert_eq!((sink, url.as_str()), (7, "/save"));
        answer.send(Frame::End(Ok(b"done".to_vec()))).await?;
        // The answers that the space has taken, when no task is left.
        let limit = std::time::Duration::from_secs(60);
        let settled = async || -> HostResult<Vec<_>> {
            shared.tasks.close();
            tokio::time::timeout(limit, shared.tasks.wait()).await?;
            shared.tasks.reopen();
            let turn = shared.turn(space.id).await.unwrap();
            let live = turn.slot.live.as_ref().unwrap();
            let events = live.core.store().read(|s| {
                let head = s.image_positions()?;
                let mut events = vec![];
                for batch in 1..=head.batch {
                    let batch = read_batch(s, head.generation, batch)?;
                    events.extend(batch.into_iter().flat_map(|batch| batch.events));
                }
                Ok(events)
            })?;
            let receivers = [&space.plan, &next].map(|plan| {
                let targets = plan.effects.values().map(|effect| {
                    EventTarget {
                        instance: space.instance,
                        handler: effect.receiver.0,
                        owning_row: None,
                    }
                    .encode()
                });
                targets.collect::<Vec<_>>()
            });
            let receivers = receivers.concat();
            let answers = events.into_iter();
            Ok(answers.filter(|e| receivers.contains(&e.target)).collect())
        };
        let answers = settled().await?;
        let [answer] = answers.as_slice() else {
            panic!("{answers:?}")
        };
        // It runs in no other version. The function that receives it is empty.
        assert!(!answer.outcome.applied(), "{answer:?}");
        assert_eq!(answer.plan_hash, before.0);
        assert_eq!(answer.principal, peer.session.principal.0);

        // Events that come later run in the second version, also one from a page
        // that still shows the first. Each request goes to its own sink.
        for (event, hash) in [(2, before), (3, after)] {
            space.hash = hash.0;
            let mut turn = shared.turn(space.id).await.unwrap();
            space.submit(shared, &mut turn, event, &peer, "send")?;
            shared.deliver(turn);
            let mut seen = vec![];
            for _ in 0..2 {
                let (sink, url, answer) = requests.recv().await.unwrap();
                answer.send(Frame::End(Ok(b"done".to_vec()))).await?;
                seen.push((sink, url));
            }
            seen.sort();
            assert_eq!(seen, [(7, "/save".into()), (8, "/audit".into())]);
        }
        let answers = settled().await?;
        assert_eq!(answers.len(), 5);
        for answer in &answers[1..] {
            assert!(answer.outcome.applied(), "{answer:?}");
            assert_eq!(answer.plan_hash, after.0);
        }
        Ok(())
    }

    async fn check_local_retry(case: LocalRetry, call: Call) -> HostResult<()> {
        let restart = matches!(case, LocalRetry::Restart | LocalRetry::Legacy);
        use commonfabric_core_store::{members::Subject, schema::Value};
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (lease, first, _out_a) = connect(&host);
        let (_b, second, _out_b) = connect_as(&host, AuthorityCase::Direct, 5);
        let dir = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(1),
                ..Default::default()
            },
        )?;
        let shared = &directory.shared;
        let code = r#"
import {pattern,handler,once,agent,type PatternState,type Default,type PerSpace} from "@commonfabric/pattern-language";
interface Task {text:string}
interface State {tasks:Default<Task[],[]>; stamp:PerSpace<Default<string,"">>}
const seed=handler<void,State>((_,s)=>{s.tasks.push({text:"seed"});});
const x=handler<void,State>((_,s)=>{s.tasks.push({text:"X"});});
const y=handler<void,State>((_,s)=>{s.tasks.push({text:"Y"});});
const hide=handler<void,State>((_,s)=>{
 for(const task of s.tasks) if(task.text==="X") task.text="withdrawn";
});
const show=handler<void,State>((_,s)=>{
 for(const task of s.tasks) if(task.text==="withdrawn") task.text="X";
});
const breakX=handler<void,State>((_,s)=>{
 for(const task of s.tasks) if(task.text==="X") task.text="fails";
});
const mendX=handler<void,State>((_,s)=>{
 for(const task of s.tasks) if(task.text==="fails") task.text="X";
});
const breakSeed=handler<void,State>((_,s)=>{
 for(const task of s.tasks) if(task.text==="seed") task.text="fails";
});
const save=handler<{text:string},State>(({text},s)=>{s.stamp=text;});
export const Tasks=pattern((s:PatternState<State>)=>{
 const send=save(s);
 return {seed:seed(s),x:x(s),y:y(s),hide:hide(s),show:show(s),breakX:breakX(s),mendX:mendX(s),breakSeed:breakSeed(s),send,
 tasks:s.tasks.map(task=>{
 const saved=CALL;
 return {pending:saved.pending};
 })};
});"#;
        let mut code = code.replace(
            "CALL",
            match call {
                Call::Once => "once(send,{text:TEXT},KEY)",
                Call::Agent => "agent<string>({prompt:TEXT,key:KEY})",
            },
        );
        let mut text = "task.text";
        if matches!(case, LocalRetry::ExhaustFuel) {
            // One call takes the rows together (see `QUERY_FUEL`).
            code = code.replace("s.tasks.map(task=>", "s.tasks.map((task,index)=>");
            text = r#"index<0?"":task.text"#;
        }
        let code = code
            .replace("TEXT", text)
            .replace("KEY", r#"task.text==="fails"?"x".repeat(-1):task.text"#);
        let creator = first.session.principal;
        let runs_as = |cause: PrincipalId| match call {
            Call::Once => creator,
            Call::Agent => cause,
        };
        let space = RuleSpace::install(&directory, &first, &code, |plan| {
            let budget = &mut plan.rules.values_mut().next().unwrap().budget;
            if matches!(case, LocalRetry::ExhaustFuel) {
                budget.fuel = QUERY_FUEL;
            }
            budget.effects = 1;
            budget.interval_seconds = 1;
        })
        .await?;
        let (id, target) = (space.id, space.instance);
        let tasks = space.relation("text");
        let markers = space.key(space.plan.rules.keys().next().unwrap().0);
        let path = super::super::sharded_path(&dir.path().join("data"), id).join("space.sqlite");
        let mut store = Store::open(&path)?;
        store.set_member(
            Subject::Principal(second.session.principal),
            Some(Role::Writer),
        )?;
        store.park()?;
        let mut turn = shared.turn(id).await.unwrap();
        turn.slot.wake(shared, id)?;
        // Hold the writer and fix the first interval across all three commits.
        let start = crate::lifecycle::now();
        turn.slot.live.as_mut().unwrap().application.issue_time = Some(start);
        let submit = |turn: &mut Turn, n: u8, peer: &Arc<Peer>, name: &str| {
            space.submit(shared, turn, n, peer, name)
        };
        submit(&mut turn, 1, &first, "seed")?;
        if matches!(case, LocalRetry::OlderHeld | LocalRetry::OlderEnded) {
            submit(&mut turn, 2, &second, "x")?;
            directory.shutdown().await;
            drop(turn);
            drop(directory);
            let db = super::super::restore::space_writer(&path)?;
            let (key, pin): (Vec<u8>, Vec<u8>) =
                db.query_row("SELECT target, writer FROM issue_writers", [], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
            let pin: super::super::restore::IssueWriter = rmp_serde::from_slice(&pin)?;
            assert_eq!(pin.actor(), creator);
            let cause = RuleWriter::new(second.session.principal, Some(&second));
            // The older server had no field for the creator.
            let pin = (cause.actor, cause.session, &cause.proof, pin.depth);
            let pin = rmp_serde::to_vec(&pin)?;
            db.execute("UPDATE issue_writers SET writer=?", [pin])?;
            if matches!(case, LocalRetry::OlderEnded) {
                let scan = "SELECT ingress FROM deferred_issue_scans";
                let sql = format!("UPDATE events SET outcome=? WHERE ingress IN ({scan})");
                assert_eq!(db.execute(&sql, [b"refused"])?, 1);
                assert!(!db.prepare(scan)?.exists([])?);
            }
            drop(db);
            let directory = super::super::Directory::open(dir.path(), Default::default())?;
            let shared = &directory.shared;
            // The server sends a held event itself at its deadline.
            shared.tasks.close();
            shared.tasks.wait().await;
            let mut turn = shared.turn(id).await.unwrap();
            turn.slot.wake(shared, id)?;
            let sent = |turn: &Turn| -> HostResult<Vec<([u8; 32], Value)>> {
                let live = turn.slot.live.as_ref().unwrap();
                let rows = live.core.store().read(|s| s.scan_relation(markers))?;
                Ok(rows.iter().map(|r| (r.id, r.fields[&7].clone())).collect())
            };
            let ended = matches!(case, LocalRetry::OlderEnded);
            assert_eq!(sent(&turn)?.len(), if ended { 1 } else { 2 });
            turn.slot.live.as_mut().unwrap().application.issue_time = Some(start);
            space.submit(shared, &mut turn, 3, &first, "y")?;
            for wait in [2_000, 4_000] {
                turn.slot.update(|mut live| {
                    live.application.issue_time = Some(start + wait);
                    let held = live.application.issue_deadlines.keys().copied();
                    for ingress in held.collect::<Vec<_>>() {
                        live = live
                            .drain_issue_scan(Some(ingress), None, &shared.policy)?
                            .0;
                    }
                    Ok(live)
                })?;
            }
            let sent = sent(&turn)?;
            let marker: [u8; 32] = key[36..].try_into()?;
            assert!(sent.iter().any(|(id, _)| *id == marker));
            assert_eq!(sent.len(), 3);
            let creator = Value::Bytes(creator.0.to_vec());
            assert!(sent.iter().all(|(_, actor)| *actor == creator));
            let db = rusqlite::Connection::open(&path)?;
            for table in ["issue_sources", "issue_writers", "deferred_issue_scans"] {
                let sql = format!("SELECT 1 FROM {table}");
                assert!(!db.prepare(&sql)?.exists([])?, "{table}");
            }
            return Ok(());
        }
        submit(&mut turn, 2, &first, "x")?;
        if matches!(case, LocalRetry::Revoke | LocalRetry::ExhaustFuel) {
            let live = turn.slot.live.as_ref().unwrap();
            let (&ingress, &at) = live.application.issue_deadlines.first_key_value().unwrap();
            let scan = super::super::restore::deferred_scan(&path, ingress)?.unwrap();
            assert_eq!(scan.targets.len(), 1);
            let key = scan.targets.first().unwrap();
            // Expand the input beyond the query budget only during A's retry.
            let resize = |turn: &mut Turn, expand: bool| {
                space.copies(shared, turn, tasks, 0..COPIES, expand)
            };
            if matches!(case, LocalRetry::ExhaustFuel) {
                resize(&mut turn, true)?;
            }
            turn.slot.update(|mut live| {
                if matches!(case, LocalRetry::Revoke) {
                    let mut store = live.core.into_store()?;
                    store.set_member(
                        Subject::Principal(second.session.principal),
                        Some(Role::Owner),
                    )?;
                    store.set_member(Subject::Principal(first.session.principal), None)?;
                    live.core = SpaceInstance::open(store, shared.policy.sender_role)?;
                    shared.policy.configure(&mut live.core);
                }
                live.application.issue_time = Some(at);
                Ok(live
                    .drain_issue_scan(Some(ingress), Some(&first), &shared.policy)?
                    .0)
            })?;
            let db = rusqlite::Connection::open(&path)?;
            let outcome: Vec<u8> = db.query_row(
                "SELECT outcome FROM events WHERE ingress=?",
                [ingress],
                |r| r.get(0),
            )?;
            let failed = |turn: &Turn| {
                let live = turn.slot.live.as_ref().unwrap();
                live.application.failed_triggers.clone()
            };
            if matches!(case, LocalRetry::ExhaustFuel) {
                assert_eq!(outcome, b"failed");
                let reported = failed(&turn);
                let [((instance, rule, writer, _), (_, cause))] = &Vec::from_iter(&reported)[..]
                else {
                    panic!("{reported:?}")
                };
                assert_eq!((*instance, rule.0), (target, markers.relation.0));
                assert_eq!(*writer, first.session.principal);
                assert!(
                    cause.ends_with("it passed the fuel bound of 2048"),
                    "{cause}"
                );
                resize(&mut turn, false)?;
            } else {
                let expected = match call {
                    Call::Once => "delivered",
                    Call::Agent => "refused",
                };
                assert_eq!(outcome, expected.as_bytes());
                assert!(failed(&turn).is_empty());
            }
            assert!(super::super::restore::deferred_scan(&path, ingress)?.is_none());
            let live = turn.slot.live.as_ref().unwrap();
            let before = live.core.store().read(|s| s.scan_relation(markers))?;
            assert_eq!(before.len(), 1, "Only the seed should have fired");
            submit(&mut turn, 3, &second, "y")?;
            if matches!((case, call), (LocalRetry::ExhaustFuel, Call::Once)) {
                // The other member's commit finds the held event and its own.
                // One of the two waits for the next interval.
                turn.slot.update(|mut live| {
                    live.application.issue_time = Some(at + 2_000);
                    let held = live.application.issue_deadlines.keys().copied();
                    for ingress in held.collect::<Vec<_>>() {
                        live = live
                            .drain_issue_scan(Some(ingress), None, &shared.policy)?
                            .0;
                    }
                    Ok(live)
                })?;
                let live = turn.slot.live.as_ref().unwrap();
                let rows = live.core.store().read(|s| s.scan_relation(markers))?;
                assert_eq!(rows.len(), 3);
                assert!(rows.iter().any(|row| row.id == key[36..]));
                let actor = Value::Bytes(creator.0.to_vec());
                assert!(rows.iter().all(|row| row.fields[&7] == actor));
                return Ok(());
            }
            let live = turn.slot.live.as_ref().unwrap();
            let rows = live.core.store().read(|s| s.scan_relation(markers))?;
            assert_eq!(rows.len(), 2);
            let new = rows.iter().find(|row| row.id != before[0].id).unwrap();
            if matches!((case, call), (LocalRetry::Revoke, Call::Once)) {
                // The second writer's commit finds both events. One of them
                // uses up what the rule may send in this interval.
                let error = Value::text(&"creator-lost-access".into());
                let error = Value::Record([(0, error), (1, Value::Bool(false))].into());
                assert_eq!(new.fields[&11], error);
                // A member who joins later may read it too.
                let labels = commonfabric_core_store::labels::LabelStore::open(live.core.store())?;
                let label = labels.class_shape(new.field_labels[&11]).unwrap();
                assert!(label.confidentiality().is_empty());
                // With access again, the other member's commit sends an event
                // that was not refused, and the refused one stays refused.
                turn.slot.update(|mut live| {
                    let mut store = live.core.into_store()?;
                    store.set_member(Subject::Principal(creator), Some(Role::Writer))?;
                    live.core = SpaceInstance::open(store, shared.policy.sender_role)?;
                    shared.policy.configure(&mut live.core);
                    live.application.issue_time = Some(at + 2_000);
                    Ok(live)
                })?;
                submit(&mut turn, 4, &second, "y")?;
                let live = turn.slot.live.as_ref().unwrap();
                let later = live.core.store().read(|s| s.scan_relation(markers))?;
                let sent = later.iter().find(|m| rows.iter().all(|row| row.id != m.id));
                let sent = sent.expect("The creator's event should have been sent");
                let returned =
                    Value::Record([(1, Value::Bool(false)), (2, Value::Bool(true))].into());
                assert_eq!(sent.fields[&11], returned);
                assert_eq!(sent.fields[&7], Value::Bytes(creator.0.to_vec()));
                let refused = later.iter().find(|row| row.id == new.id).unwrap();
                assert_eq!(refused.fields[&11], error);
                return Ok(());
            }
            assert_ne!(new.id, key[36..]);
            let runner = runs_as(second.session.principal);
            assert_eq!(new.fields[&7], Value::Bytes(runner.0.to_vec()));
            let writer: Vec<u8> = db.query_row(
                "SELECT writer FROM issue_writers JOIN issue_sources USING(target) WHERE target=?",
                [key],
                |r| r.get(0),
            )?;
            assert_eq!(
                rmp_serde::from_slice::<super::super::restore::IssueWriter>(&writer)?.actor(),
                first.session.principal
            );
            if matches!(case, LocalRetry::ExhaustFuel) {
                submit(&mut turn, 4, &first, "seed")?;
                assert!(
                    failed(&turn).is_empty(),
                    "A query that succeeds should clear the report"
                );
            }
            return Ok(());
        }
        if matches!(case, LocalRetry::Ended) {
            drop(lease);
            assert!(!first.active());
            let live = turn.slot.live.as_ref().unwrap();
            let (&ingress, &at) = live.application.issue_deadlines.first_key_value().unwrap();
            turn.slot.update(|mut live| {
                live.application.issue_time = Some(at);
                Ok(live
                    .drain_issue_scan(Some(ingress), Some(&first), &shared.policy)?
                    .0)
            })?;
            let live = turn.slot.live.as_ref().unwrap();
            let rows = live.core.store().read(|s| s.scan_relation(markers))?;
            let returned = Value::Record([(1, Value::Bool(false)), (2, Value::Bool(true))].into());
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().all(|row| row.fields[&11] == returned));
            return Ok(());
        }
        if matches!(case, LocalRetry::Refused) {
            use commonfabric_core_store::{
                events::{Admission, EventAdmission, EventTarget},
                log::{EventOutcome, RefusalReason},
                sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
            };
            let live = turn.slot.live.as_ref().unwrap();
            let (&ingress, &at) = live.application.issue_deadlines.first_key_value().unwrap();
            let scan = super::super::restore::deferred_scan(&path, ingress)?.unwrap();
            let marker: [u8; 32] = scan.targets.first().unwrap()[36..].try_into()?;
            let rule = space.plan.rules.values().next().unwrap();
            // The server refused the event and stopped before it recorded that.
            turn.slot.update(|mut live| {
                let store = live.core.into_store()?;
                let (bound, append) = crate::queue::journal(&store)?;
                let mut admission = EventAdmission::open(store, Default::default(), bound, append)?;
                let Admission::New(entry) = admission.admit(
                    first.session.principal,
                    EventTarget {
                        instance: target,
                        handler: rule.handler.0,
                        owning_row: Some(marker),
                    },
                    Some(marker.to_vec()),
                    at as i64,
                    at as i64,
                )?
                else {
                    panic!("The event ran before")
                };
                let event = entry.queue(space.hash, vec![], None, at as i64, marker);
                let mut store = admission.into_store();
                Sequencer::open(&mut store, Default::default())?.submit(
                    vec![event],
                    &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                        Ok(EventOverlay::new(EventOutcome::Refused(
                            RefusalReason::CommitPages,
                        )))
                    },
                    BatchOptions::default(),
                )?;
                live.core = SpaceInstance::open(store, shared.policy.sender_role)?;
                shared.policy.configure(&mut live.core);
                live.application.clear_page();
                live.with_space_engine(|engine| engine.open_directory(live.core.store(), id))?;
                live.application.issue_time = Some(at);
                Ok(live
                    .drain_issue_scan(Some(ingress), Some(&first), &shared.policy)?
                    .0)
            })?;
            let live = turn.slot.live.as_ref().unwrap();
            let row = live
                .core
                .store()
                .read(|s| s.get(markers, &marker))?
                .unwrap();
            assert_eq!(
                (&row.fields[&7], &row.fields[&11]),
                (
                    &Value::Bytes(first.session.principal.0.to_vec()),
                    &Value::Record(
                        [(0, Value::text(&"budget".into())), (1, Value::Bool(false))].into()
                    )
                )
            );
            // Nothing states what the handler read, so only the person it ran
            // as may read the refusal.
            let labels = commonfabric_core_store::labels::LabelStore::open(live.core.store())?;
            let label = labels.class_shape(row.field_labels[&11]).unwrap();
            let user =
                commonfabric_core_kernel::Atom::User(crate::auth::did(&first.session.principal.0));
            assert_eq!(label.confidentiality(), [vec![user]]);
            return Ok(());
        }
        if matches!(
            case,
            LocalRetry::Withdraw | LocalRetry::FailBesideWithdrawn | LocalRetry::FailHeld
        ) {
            let live = turn.slot.live.as_ref().unwrap();
            let (&ingress, &at) = live.application.issue_deadlines.first_key_value().unwrap();
            let scan = super::super::restore::deferred_scan(&path, ingress)?.unwrap();
            let key = scan.targets.first().unwrap();
            // The marker includes the owning row. Withdraw the candidate
            // through a normal write and restore that same occurrence.
            match case {
                LocalRetry::FailBesideWithdrawn => {
                    submit(&mut turn, 5, &first, "breakSeed")?;
                    submit(&mut turn, 3, &first, "hide")?;
                }
                LocalRetry::FailHeld => submit(&mut turn, 3, &first, "breakX")?,
                _ => submit(&mut turn, 3, &first, "hide")?,
            }
            turn.slot.update(|mut live| {
                live.application.issue_time = Some(at);
                Ok(live
                    .drain_issue_scan(Some(ingress), Some(&first), &shared.policy)?
                    .0)
            })?;
            assert!(super::super::restore::deferred_scan(&path, ingress)?.is_none());
            let db = rusqlite::Connection::open(&path)?;
            for table in ["issue_sources", "issue_writers"] {
                assert!(
                    !db.prepare(&format!("SELECT 1 FROM {table} WHERE target=?"))?
                        .exists([key])?
                );
            }
            let live = turn.slot.live.as_ref().unwrap();
            assert!(
                live.core
                    .store()
                    .read(|s| s.get(markers, key[36..].try_into().unwrap()))?
                    .is_none()
            );
            let restore = match case {
                LocalRetry::FailHeld => "mendX",
                _ => "show",
            };
            submit(&mut turn, 4, &first, restore)?;
            let live = turn.slot.live.as_ref().unwrap();
            let row = live
                .core
                .store()
                .read(|s| s.get(markers, key[36..].try_into().unwrap()))?
                .unwrap();
            assert_eq!(
                row.fields[&7],
                Value::Bytes(first.session.principal.0.to_vec())
            );
            return Ok(());
        }
        submit(&mut turn, 3, &second, "y")?;
        let live = turn.slot.live.as_mut().unwrap();
        live.application.issue_time = None;
        let mut retained = vec![];
        for (&ingress, &at) in &live.application.issue_deadlines {
            assert_eq!(at, (start / 1000 + 1) * 1000);
            let scan = super::super::restore::deferred_scan(&path, ingress)?.unwrap();
            assert_eq!(scan.targets.len(), 1);
            retained.push((scan.writer.actor, scan.targets.into_iter().next().unwrap()));
        }
        assert_eq!(
            retained.iter().map(|(w, _)| *w).collect::<Vec<_>>(),
            [first.session.principal, second.session.principal]
        );
        assert_ne!(retained[0].1, retained[1].1);
        if restart {
            directory.shutdown().await;
        }
        drop(turn);
        if matches!(case, LocalRetry::Busy) {
            assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);
            let ancestor = directory.bind_test_input(id)?;
            let token = Arc::new(CancellationToken::new());
            shared
                .waves
                .lock()
                .unwrap()
                .reserve(&[ancestor].into(), &token);
            shared.issue_busy.notified().await;
            shared.waves.lock().unwrap().reserved.remove(&ancestor);
            token.cancel();
        }
        let directory = if restart {
            drop(directory);
            if matches!(case, LocalRetry::Legacy) {
                let db = super::super::restore::space_writer(&path)?;
                db.execute_batch(
                    "DROP TRIGGER finish_deferred_scan; DROP TABLE deferred_issue_scans;",
                )?;
            }
            super::super::Directory::open(dir.path(), Default::default())?
        } else {
            directory
        };
        let shared = &directory.shared;
        shared.tasks.close();
        shared.tasks.wait().await;
        let mut turn = shared.turn(id).await.unwrap();
        if matches!(case, LocalRetry::Legacy) {
            turn.slot.wake(shared, id)?;
        }
        let live = turn.slot.live.as_ref().unwrap();
        assert!(live.application.issue_deadlines.is_empty());
        for (actor, key) in retained {
            let row = live
                .core
                .store()
                .read(|s| s.get(markers, key[36..].try_into().unwrap()))?
                .unwrap();
            assert_eq!(row.fields[&7], Value::Bytes(runs_as(actor).0.to_vec()));
            assert!(matches!(row.fields[&6], Value::Int(at) if at as u64 >= (start/1000+1)*1000));
        }
        Ok(())
    }

    #[test]
    fn queued_rule_causes_survive_reopen_and_duplicate_notifications() -> HostResult<()> {
        use super::super::catalog::Catalog;
        let dir = tempfile::tempdir()?;
        let source = [1; 32];
        let target = [2; 32];
        let first = RuleWriter::new(PrincipalId([3; 32]), None);
        let next = RuleWriter::new(PrincipalId([4; 32]), None);
        let catalog = Catalog::open(dir.path(), false)?;
        for (cut, writer) in [(1, &first), (1, &next), (2, &next)] {
            catalog.queue_rules(source, (0, cut), writer, &[target].into())?;
        }
        drop(catalog);
        let catalog = Catalog::open(dir.path(), false)?;
        let causes = catalog.pending_rules(None)?;
        assert_eq!(causes.len(), 2);
        assert_eq!(causes[0].writer.actor, first.actor);
        assert_eq!(causes[1].writer.actor, next.actor);
        Ok(())
    }

    #[tokio::test]
    async fn grouped_commit_wakes_parked_rule_consumers_at_each_rank() -> HostResult<()> {
        check_rule_delivery(false, Role::Writer, AuthorityCase::Direct).await?;
        check_rule_delivery(true, Role::Writer, AuthorityCase::Direct).await?;
        // The creator of the instance may write, so the event is sent even if
        // the person whose commit caused it may not.
        check_rule_delivery(true, Role::Reader, AuthorityCase::Direct).await?;
        check_rule_delivery(true, Role::Reader, AuthorityCase::Agent).await?;
        Ok(())
    }

    #[tokio::test]
    async fn parked_writer_retains_the_delegation_and_bound_when_the_verb_is_refused()
    -> HostResult<()> {
        check_rule_delivery(true, Role::Writer, AuthorityCase::Delegate).await?;
        Ok(())
    }

    #[derive(Clone, Copy)]
    pub(in crate::directory) enum AuthorityCase {
        Direct,
        Agent,
        ReadsFor(u8, SpaceId),
        Delegate,
        DelegateWriter,
        /// A session that covers one verb.
        Verb([u8; 32], &'static str),
        /// A delegate that covers these verbs.
        DelegateVerbs(&'static [([u8; 32], &'static str)]),
        /// A session that covers one space.
        Within(SpaceId),
        Revoked,
        Independent,
        Deferred,
        Restart,
        DamagedSource,
        DamagedConsumer,
        FencedAfterReservation,
        FencedDuringProjectionWait,
        AncestorFencedDuringProjectionWait,
        QueueFailure,
        EngineWrite(EngineCase),
        StaleAuthority,
        FailedRank,
    }

    #[derive(Clone, Copy)]
    pub(in crate::directory) enum EngineCase {
        Publish,
        Panic,
        Fail(&'static str),
        /// The space reopens after the failure, without a restart.
        Reopen(&'static str),
    }

    #[tokio::test]
    async fn parked_writer_rechecks_revocation_under_the_authority_fence() -> HostResult<()> {
        check_rule_delivery(true, Role::Writer, AuthorityCase::Revoked).await
    }

    #[tokio::test]
    async fn independent_cuts_fire_under_their_own_writers() -> HostResult<()> {
        check_rule_delivery(false, Role::Writer, AuthorityCase::Independent).await
    }

    #[tokio::test]
    async fn deferred_cut_retains_its_writer_until_recovery_records_refusal() -> HostResult<()> {
        check_rule_delivery(false, Role::Writer, AuthorityCase::Deferred).await
    }

    #[tokio::test]
    async fn damaged_source_keeps_its_pending_rule_without_blocking_healthy_effects()
    -> HostResult<()> {
        check_rule_delivery(false, Role::Writer, AuthorityCase::DamagedSource).await
    }

    #[tokio::test]
    async fn damaged_consumer_keeps_its_pending_rule_without_blocking_healthy_effects()
    -> HostResult<()> {
        check_rule_delivery(false, Role::Writer, AuthorityCase::DamagedConsumer).await
    }

    #[tokio::test]
    async fn fencing_a_reserved_consumer_preserves_sibling_effects() -> HostResult<()> {
        check_rule_delivery(false, Role::Writer, AuthorityCase::FencedAfterReservation).await
    }

    #[tokio::test]
    async fn fencing_a_consumer_waiting_for_its_projection_releases_the_wave() -> HostResult<()> {
        check_rule_delivery(
            false,
            Role::Writer,
            AuthorityCase::FencedDuringProjectionWait,
        )
        .await
    }

    #[tokio::test]
    async fn fencing_a_completed_ancestor_releases_the_waiting_branch_and_sibling_effects()
    -> HostResult<()> {
        check_rule_delivery(
            false,
            Role::Writer,
            AuthorityCase::AncestorFencedDuringProjectionWait,
        )
        .await
    }

    #[tokio::test]
    async fn startup_fires_a_parked_rule_without_a_new_write() -> HostResult<()> {
        check_rule_delivery(false, Role::Writer, AuthorityCase::Restart).await
    }

    #[tokio::test]
    async fn failed_queue_insertion_recovers_the_commit_before_releasing_its_receipt()
    -> HostResult<()> {
        check_rule_delivery(false, Role::Writer, AuthorityCase::QueueFailure).await
    }

    #[tokio::test]
    async fn failed_descendant_keeps_the_intermediate_outbox_pending() -> HostResult<()> {
        check_rule_delivery(false, Role::Writer, AuthorityCase::FailedRank).await
    }

    #[tokio::test]
    async fn engine_output_waits_for_durable_intent_and_recovery_fires_once() -> HostResult<()> {
        for case in [
            EngineCase::Publish,
            EngineCase::Fail("rule_intents"),
            EngineCase::Fail("rule_queue"),
        ] {
            check_rule_delivery(false, Role::Writer, AuthorityCase::EngineWrite(case)).await?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_space_reopened_after_a_failed_publication_fires_its_rule_once() -> HostResult<()> {
        for table in ["rule_intents", "rule_queue"] {
            let case = AuthorityCase::EngineWrite(EngineCase::Reopen(table));
            check_rule_delivery(false, Role::Writer, case).await?;
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_precommit_panic_replays_the_write_and_fires_the_dependent_rule_once()
    -> HostResult<()> {
        check_rule_delivery(
            false,
            Role::Writer,
            AuthorityCase::EngineWrite(EngineCase::Panic),
        )
        .await
    }

    #[tokio::test]
    async fn stale_transitive_grant_fences_the_outbox_until_reattachment() -> HostResult<()> {
        check_rule_delivery(true, Role::Writer, AuthorityCase::StaleAuthority).await
    }

    async fn check_rule_delivery(
        open_hub: bool,
        role: Role,
        case: AuthorityCase,
    ) -> HostResult<()> {
        // An agent runs as the person whose commit caused it, and `once` as the
        // creator of the instance. The sink here is not a harness, so the event of
        // an agent is refused.
        let personal = matches!(
            case,
            AuthorityCase::Agent
                | AuthorityCase::Delegate
                | AuthorityCase::Revoked
                | AuthorityCase::Independent
                | AuthorityCase::Deferred
        );
        use super::super::{
            catalog::EdgeKind,
            catchup::{BoundRange, ColdEngine, Export, Input, Refresh, TransientExportDelta},
        };
        use crate::exec_core::{empty, fixture};
        use commonfabric_core_store::{
            binding::{self, Snapshot, Writer},
            members::Subject,
            schema::{Index, RelationKey, Value},
            watermarks::{Authority, ExportKey},
        };

        const EXPORT: ExportKey = ExportKey {
            instance: [3; 32],
            export: 1,
            params_digest: [0; 32],
        };
        enum Stage {
            Fail,
            Recheck(Authority),
            Double(RelationKey),
            Input(RelationKey, SpaceId, u32, u32),
            Subscriber(u32, Arc<Mutex<Vec<Value>>>),
        }
        impl ColdEngine for Stage {
            fn authority(&self, _: Export) -> HostResult<Vec<Authority>> {
                Ok(match self {
                    Self::Recheck(dep) => vec![*dep],
                    _ => vec![],
                })
            }
            fn next_clock(&self, _: Export) -> HostResult<Option<u64>> {
                Ok(None)
            }
            fn reset_translations(&mut self, _: SpaceId) {}
            fn reevaluate(
                &mut self,
                _: SpaceId,
                _: &Snapshot<'_>,
                inputs: &[Refresh],
            ) -> HostResult<BTreeMap<ExportKey, TransientExportDelta>> {
                if matches!(self, Self::Recheck(_)) {
                    assert!(inputs[0].invalidation.auth_changed);
                    assert!(inputs[0].rows.is_empty());
                }
                Ok([(
                    EXPORT,
                    TransientExportDelta {
                        full: true,
                        rows: Default::default(),
                    },
                )]
                .into())
            }
            fn persist(
                &self,
                _: SpaceId,
                w: &Writer<'_>,
                inputs: &[Refresh],
            ) -> binding::Result<()> {
                assert_eq!(inputs.len(), 1);
                if matches!(self, Self::Fail) {
                    return Err(binding::Error::Format("Descendant failed"));
                }
                for row in inputs[0].rows.values().flatten() {
                    if let Self::Subscriber(stamp, observed) = self {
                        observed.lock().unwrap().push(row.fields[stamp].clone());
                        continue;
                    }
                    let Value::Int(n) = row.fields[&fixture::KEY.0] else {
                        panic!()
                    };
                    match self {
                        Self::Double(key) => {
                            let mut output = row.clone();
                            output.fields.insert(fixture::KEY.0, Value::Int(n * 2));
                            w.upsert(*key, &output)?;
                        }
                        Self::Input(key, instance, input, stamp) => {
                            let mut output = empty([9; 32], *instance, 0, &[Index::Owner]);
                            output
                                .fields
                                .insert(*input, Value::text(&n.to_string().as_str().into()));
                            output.fields.insert(*stamp, Value::text(&"".into()));
                            w.upsert(*key, &output)?;
                        }
                        Self::Subscriber(..) | Self::Fail | Self::Recheck(_) => unreachable!(),
                    }
                }
                Ok(())
            }
        }

        use commonfabric_core_identity::{DelegationId, MlDsa65Did, Target};
        #[derive(Default)]
        struct Revoked(Mutex<Weak<Shared>>);
        impl crate::lifecycle::chain::Revocations for Revoked {
            fn revoked(&self, _: &MlDsa65Did, _: DelegationId, _: &MlDsa65Did) -> Option<bool> {
                let Some(shared) = self.0.lock().unwrap().upgrade() else {
                    return Some(false);
                };
                assert!(matches!(
                    shared.authority.try_write(),
                    Err(std::sync::TryLockError::WouldBlock)
                ));
                Some(true)
            }
            fn record(&self, _: &MlDsa65Did, _: &Target) -> HostResult<()> {
                unreachable!()
            }
        }
        let revocation = Arc::new(Revoked::default());
        let mut config = crate::lifecycle::SessionConfig::default();
        if matches!(case, AuthorityCase::Revoked) {
            config.delegations.as_mut().unwrap().revocations = revocation.clone();
        }
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), config)?;
        let (_lease, peer, mut output) = connect_writer(&host, case);
        let dir = tempfile::tempdir()?;
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let code = r#"
import {pattern, handler, once, agent, fetch, type PatternState, type PerSpace, type Default} from "@commonfabric/pattern-language";
interface State { incoming:PerSpace<Default<string,"">>; stamp:PerSpace<Default<string,"">> }
const save=handler<{text:string},State>(({text},s)=>{s.stamp=text;fetch({method:"POST",url:"/save",body:text,sink:"save"});});
export const Work=pattern((s:PatternState<State>)=>{
 const send=save(s);
 const saved=CALL;
 return {send,stamp:s.stamp,pending:saved.pending};
});"#;
        let call = match personal {
            true => "agent<string>({prompt:s.incoming,key:s.incoming})",
            false => "once(send,{text:s.incoming},s.incoming)",
        };
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), code.replace("CALL", call))].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let CompileResponse::Analyzed {
            executable: Some(mut compiled),
            ..
        } = compile_in_process(&request)
        else {
            panic!("Invalid rule fixture")
        };
        let mut plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes)?;
        let deferred = matches!(case, AuthorityCase::Deferred);
        let independent = matches!(case, AuthorityCase::Independent) || deferred;
        let engine_write = matches!(case, AuthorityCase::EngineWrite(_));
        let restart = engine_write
            || matches!(
                case,
                AuthorityCase::Restart
                    | AuthorityCase::QueueFailure
                    | AuthorityCase::DamagedSource
                    | AuthorityCase::DamagedConsumer
                    | AuthorityCase::FencedAfterReservation
                    | AuthorityCase::FencedDuringProjectionWait
                    | AuthorityCase::AncestorFencedDuringProjectionWait
            );
        if deferred {
            let budget = &mut plan.rules.values_mut().next().unwrap().budget;
            budget.effects = 1;
            budget.interval_seconds = 4_000_000_000;
            let mut full = commonfabric_core_ir::plan::decode_plan(&compiled.with_debug())?;
            full.executable = plan.clone();
            compiled.plan_bytes = commonfabric_core_ir::plan::encode_executable(&plan)?;
            compiled.debug_frame = commonfabric_core_ir::plan::encode_plan(&full)?
                .split_off(compiled.plan_bytes.len());
            compiled.plan_hash = commonfabric_core_ir::plan::executable_hash(&plan)?.0;
        }
        use crate::connectors::{Connector, Delivery, Registry, Reply, SinkBinding};
        use commonfabric_core_exec::outbox::SinkSpec;
        let calls = Arc::new(Mutex::new(Vec::new()));
        let observed = Arc::new(Mutex::new(vec![]));
        struct Sink {
            recheck: bool,
            calls: Arc<Mutex<Vec<Vec<u8>>>>,
            descendant: Option<Arc<Mutex<Vec<Value>>>>,
            deployment: std::path::PathBuf,
        }
        impl Connector for Sink {
            fn sink_id(&self) -> [u8; 32] {
                [7; 32]
            }
            fn accepts(&self, _: &[u8]) -> bool {
                true
            }
            fn decodes(&self, _: &[u8]) -> bool {
                true
            }
            fn send(&mut self, d: Delivery<'_>) -> Reply {
                if let Some(observed) = &self.descendant {
                    if !self.recheck {
                        assert_eq!(*observed.lock().unwrap(), [Value::text(&"42".into())]);
                    }
                    // A separate snapshot sees the watermark only after the
                    // descendant has committed its projection transaction.
                    let consumer = SigningKey::from_seed(&[9; 32]).did().digest();
                    let subscriber = SigningKey::from_seed(&[10; 32]).did().digest();
                    let path =
                        super::super::sharded_path(&self.deployment.join("data"), subscriber)
                            .join("space.sqlite");
                    let read = binding::ParkedRead::open(path).unwrap();
                    let mark = read
                        .snapshot()
                        .watermark(consumer, EXPORT)
                        .unwrap()
                        .unwrap();
                    if self.recheck {
                        let [(space, generation, policy, grant)] = mark.authority_deps.as_slice()
                        else {
                            panic!("Missing authority dependency")
                        };
                        let authority = binding::ParkedRead::open(
                            super::super::sharded_path(&self.deployment.join("data"), *space)
                                .join("space.sqlite"),
                        )
                        .unwrap();
                        assert_eq!(authority.head().generation, *generation);
                        assert_eq!(
                            authority.snapshot().authority_positions().unwrap(),
                            (*policy, *grant)
                        );
                    }
                }
                self.calls.lock().unwrap().push(d.bytes.to_vec());
                Reply::Immediate(Ok(vec![]))
            }
        }
        let sinks = &mut plan.effects.iter();
        let sink = sinks.find(|(_, effect)| (effect.sink == "harness".into()) == personal);
        let mut registry = Registry::default();
        registry.register(
            SinkSpec {
                sink_id: [7; 32],
                ceiling: vec![],
                integrity: vec![],
                response_confidentiality: vec![],
                repeatable: false,
                idempotent: true,
                max_retries: 0,
                max_response_bytes: 4096,
            },
            Sink {
                recheck: matches!(case, AuthorityCase::StaleAuthority),
                calls: calls.clone(),
                descendant: (!independent && !restart).then(|| observed.clone()),
                deployment: dir.path().to_owned(),
            },
            vec![SinkBinding {
                plan: commonfabric_core_ir::plan::executable_hash(&plan)?,
                effect: *sink.unwrap().0,
                name: if personal { "harness" } else { "save" }.into(),
                site: commonfabric_core_ir::identity::SiteId([8; 32]),
                grant: [9; 32],
                lifetime: std::time::Duration::from_secs(60),
                demand_installer: None,
            }],
        )?;
        let effects = Arc::new(registry);
        let panic_once = std::sync::atomic::AtomicBool::new(true);
        let before_invoke: crate::exec_core::BeforeInvoke = Arc::new(move |_, _| {
            if panic_once.swap(false, std::sync::atomic::Ordering::Relaxed) {
                panic!("injected pre-commit panic");
            }
        });
        let directory = super::super::Directory::with_effects(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(4),
                before_invoke: matches!(case, AuthorityCase::EngineWrite(EngineCase::Panic))
                    .then_some(before_invoke),
                ..Default::default()
            },
            effects.clone(),
        )?;
        let shared = &directory.shared;
        let create = |n| -> HostResult<SpaceId> {
            let key = SigningKey::from_seed(&[n; 32]);
            let id = key.did().digest();
            let mut g = commonfabric_core_abi::space::Genesis {
                space_id: id,
                first_owner: id,
                root: None,
                created_at_ms: 0,
                space_key: vec![],
                signature: vec![],
            };
            g.sign(&key)?;
            directory.create(PrincipalId(id), &g)?;
            Ok(id)
        };
        let (source, hub, consumer) = (create(7)?, create(8)?, create(9)?);
        let subscriber = create(10)?;
        let lineage = plan.header.lineage;
        let (&relation, fields) = compiled
            .updated_lock
            .fields
            .iter()
            .find(|(_, f)| f.active.contains_key("stamp"))
            .unwrap();
        let stamp = fields.active["stamp"];
        let incoming = fields.active["incoming"];
        let key = commonfabric_core_store::schema::RelationKey {
            lineage,
            relation: commonfabric_core_ir::plan::RelationId(relation),
        };
        let actor = Session {
            principal: PrincipalId(consumer),
            session_signing_key: consumer,
            acts_for: false,
        };
        let target;
        {
            let mut turn = shared.turn(consumer).await.unwrap();
            let live = turn.slot.live.as_mut().unwrap();
            live.save_system(actor, lineage, request, compiled)?;
            target = *live
                .core
                .instantiate_event(
                    actor,
                    lineage,
                    &Default::default(),
                    false,
                    crate::lifecycle::now() as i64,
                    Some((&[33; 32], live.position + 1)),
                )
                .unwrap()
                .instance_id
                .as_bytes();
            assert!(live.core.store().read(|s| s.scan_relation(key))?.is_empty());
        }
        directory.park_idle(std::time::Duration::ZERO)?;
        let path =
            |id| super::super::sharded_path(&dir.path().join("data"), id).join("space.sqlite");
        let mut store = Store::open(path(consumer))?;
        store.set_member(Subject::Principal(peer.session.principal), Some(role))?;
        use commonfabric_core_store::labels::{Grant, LabelStore};
        let runner = match personal {
            true => peer.session.principal.0,
            false => consumer,
        };
        LabelStore::open(&store)?.write(&mut store, |tx| {
            tx.record_grant(Grant {
                id: [9; 32],
                kind: "send".into(),
                resource: [7; 32],
                grantee: commonfabric_core_kernel::Atom::User(crate::auth::did(&runner)),
                deadline: None,
            })
        })?;
        store.park()?;
        let mut fixture_plan = fixture::fixture();
        if engine_write {
            fixture::scan_template(&mut fixture_plan, fixture::REL, fixture::ROW);
        }
        let numbers = RelationKey {
            lineage: fixture_plan.header.lineage,
            relation: fixture::REL,
        };
        for id in [source, hub] {
            let mut store = Store::open(path(id))?;
            store.install_plan(&fixture_plan)?;
            store.set_member(
                Subject::Principal(peer.session.principal),
                Some(Role::Writer),
            )?;
            store.park()?;
        }
        let write = |source, n, ingress, principal| -> HostResult<()> {
            use commonfabric_core_store::{
                log::EventOutcome,
                sequencer::{BatchOptions, EventOverlay, OverlayView, QueuedEvent, Sequencer},
            };
            let mut store = Store::open(path(source))?;
            let event = QueuedEvent {
                ingress,
                principal,
                target: vec![0; 36],
                retry_key: None,
                plan_hash: [0; 32],
                arguments: vec![],
                evidence: None,
                admitted_at_ms: 1,
                random_seed: [0; 32],
            };
            let mut row = empty([1; 32], source, 0, &[Index::Owner]);
            row.fields.insert(fixture::KEY.0, Value::Int(n));
            let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![]));
            overlay.upserts.push((numbers, row));
            let proof = peer.provenance();
            let mut overlay = Some(overlay);
            Sequencer::open(&mut store, Default::default())?.submit(
                vec![event],
                &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| Ok(overlay.take().unwrap()),
                BatchOptions {
                    write_plane: Some(Box::new(move |w, _| {
                        w.advance_export(EXPORT)?;
                        if let Some(proof) = proof {
                            w.record_provenance(ingress, &proof)?;
                        }
                        Ok(())
                    })),
                    ..Default::default()
                },
            )?;
            store.park()?;
            Ok(())
        };
        if !engine_write {
            write(source, 4, 1, peer.session.principal.0)?;
        }
        let input = |source, relation| Input {
            source: (source, EXPORT),
            bucket_ms: None,
            ranges: vec![BoundRange {
                relation,
                index: Index::Owner,
                visibility: 0,
                prefix: vec![],
                lower: vec![],
                upper: vec![],
            }],
        };
        let damage = match case {
            AuthorityCase::DamagedSource => Some((hub, hub, consumer)),
            AuthorityCase::DamagedConsumer => Some((subscriber, consumer, subscriber)),
            _ => None,
        };
        if independent || restart {
            let first = peer.session.principal;
            let second = if deferred {
                first
            } else {
                PrincipalId(consumer)
            };
            let mut inputs = vec![input(source, numbers)];
            let mut edges = vec![(source, EdgeKind::RuleTrigger)];
            if independent {
                write(hub, 19, 1, second.0)?;
                inputs.push(input(hub, numbers));
                edges.push((hub, EdgeKind::RuleTrigger));
            }
            directory.bind_cold_projection(
                consumer,
                inputs,
                Stage::Input(key, target, incoming, stamp),
            )?;
            shared.catalog.replace_dependencies(
                consumer,
                &edges,
                &edges
                    .iter()
                    .map(|(id, _)| (*id, EXPORT))
                    .collect::<Vec<_>>(),
            )?;
            if matches!(
                case,
                AuthorityCase::FencedAfterReservation
                    | AuthorityCase::FencedDuringProjectionWait
                    | AuthorityCase::AncestorFencedDuringProjectionWait
            ) {
                let late = matches!(case, AuthorityCase::AncestorFencedDuringProjectionWait);
                let mut branch = vec![hub, subscriber];
                let waiting = if late {
                    branch.insert(1, create(11)?);
                    Some(subscriber)
                } else if matches!(case, AuthorityCase::FencedDuringProjectionWait) {
                    Some(hub)
                } else {
                    None
                };
                let mut input = source;
                for &id in &branch {
                    let export = (waiting == Some(id)).then_some((input, EXPORT));
                    shared.catalog.replace_dependencies(
                        id,
                        &[(input, EdgeKind::RuleTrigger)],
                        export.as_slice(),
                    )?;
                    input = id;
                }
                let queue = |position, targets| -> HostResult<()> {
                    shared.catalog.queue_rules(
                        source,
                        (0, position),
                        &RuleWriter::new(first, None),
                        &targets,
                    )?;
                    shared.resume_cut(
                        RuleCut {
                            source,
                            generation: 0,
                            position,
                        },
                        None,
                    )
                };
                let mut maintenance = if late {
                    None
                } else {
                    Some(shared.turn(hub).await.unwrap())
                };
                queue(1, branch.iter().copied().chain([consumer]).collect())?;
                assert!(shared.waves.lock().unwrap().reserved.contains_key(&hub));
                if waiting.is_some() {
                    shared.awaiting_projection.notified().await;
                }
                if late {
                    // Only the subscriber needs an engine. Its wait starts after
                    // both upstream ranks finish, with the wave still reserved.
                    assert!(calls.lock().unwrap().is_empty());
                    maintenance = shared.maintenance_turn(hub).await;
                }
                let mut maintenance = maintenance.unwrap();
                maintenance.slot.fence(&super::super::fence::damage());
                drop(maintenance);
                shared.tasks.close();
                tokio::select! {
                    _ = shared.tasks.wait() => (),
                    _ = shared.awaiting_projection.notified() => panic!("Fenced branch resumed waiting"),
                }
                assert!(shared.waves.lock().unwrap().reserved.is_empty());
                for id in [source, consumer] {
                    assert!(!shared.failed_effects.lock().unwrap().contains(&id));
                }
                let pending = shared.catalog.pending_rules(None)?;
                assert_eq!(
                    pending.iter().map(|c| c.consumer).collect::<BTreeSet<_>>(),
                    branch.into_iter().collect()
                );
                assert_eq!(calls.lock().unwrap().len(), 1);
                write(source, 19, 2, first.0)?;
                queue(2, [consumer].into())?;
                shared.tasks.wait().await;
                assert_eq!(calls.lock().unwrap().len(), 2);
                return Ok(());
            }
            if let AuthorityCase::EngineWrite(engine_case) = case {
                use commonfabric_core_exec::{Datum, client::Event};
                use commonfabric_core_store::instances::Instance;
                let mut store = Store::open(path(source))?;
                let root = Instance {
                    id: store.configured_instance(numbers.lineage)?,
                    lineage: numbers.lineage,
                    plan: commonfabric_core_ir::plan::executable_hash(&fixture_plan)?,
                    owner: None,
                };
                store.write(|w| {
                    w.initialize_root(Some(PrincipalId(source)))?;
                    w.install_root_candidate(root)?;
                    w.set_root(Some(root.id))
                })?;
                store.park()?;
                let dispatch = |message| {
                    shared.dispatch(
                        shared.available(source).ok(),
                        Default::default(),
                        &peer,
                        Request::View(message, Default::default()),
                        Default::default(),
                        Default::default(),
                    )
                };
                dispatch(ClientMessage::Subscribe(SubscribeMessage {
                    sub_id: 1,
                    request_id: 1,
                    space: source.to_vec(),
                    instance: root.id.as_bytes().to_vec(),
                    view: fixture::VIEW.0,
                    parameters: vec![],
                    window: ViewWindow {
                        cursor: vec![],
                        count: 10,
                    },
                    held_plan_hashes: vec![],
                    positions: None,
                    include_changes: false,
                    session_values: vec![],
                }))?;
                assert!(matches!(
                    ServerMessage::decode(&output.try_recv()?.0)?,
                    ServerMessage::First(_)
                ));
                assert!(
                    shared
                        .available(source)
                        .unwrap()
                        .slot
                        .live
                        .as_ref()
                        .unwrap()
                        .engine
                        .is_some()
                );
                let message = commonfabric_core_abi::Core::encode_event(&Event {
                    subscription: 1,
                    id: vec![8; 32],
                    space: source.to_vec(),
                    instance: root.id.as_bytes().to_vec(),
                    plan: root.plan,
                    handler: fixture::HANDLER,
                    target: None,
                    causes: Default::default(),
                    session_values: Default::default(),
                    created_at: crate::lifecycle::now() as f64,
                    owning_row: None,
                    arguments: [(
                        fixture::KEY.0,
                        Datum::new(
                            commonfabric_core_exec::Value::Int(4),
                            commonfabric_core_kernel::LabelDictionary::new().public(),
                        ),
                    )]
                    .into(),
                    dependencies: vec![],
                })
                .unwrap();
                let (EngineCase::Fail(table) | EngineCase::Reopen(table)) = engine_case else {
                    let result = dispatch(ClientMessage::decode(&message)?);
                    if matches!(engine_case, EngineCase::Panic) {
                        let error = result.unwrap_err();
                        assert!(error.is::<super::super::engine::EnginePanic>(), "{error}");
                        assert_eq!(
                            binding::ParkedRead::open(path(source))?
                                .head()
                                .space_position,
                            1
                        );
                    } else {
                        result?;
                        assert!(output.try_recv().is_ok());
                    }
                    assert_eq!(shared.catalog.pending_rules(None)?.len(), 1);
                    assert!(
                        shared
                            .waves
                            .lock()
                            .unwrap()
                            .reserved
                            .contains_key(&consumer)
                    );
                    shared.tasks.close();
                    shared.tasks.wait().await;
                    assert!(shared.catalog.pending_rules(None)?.is_empty());
                    assert_eq!(calls.lock().unwrap().len(), 1);
                    return Ok(());
                };
                let db = rusqlite::Connection::open(dir.path().join("catalog.sqlite"))?;
                db.execute_batch(&format!(
                    "CREATE TRIGGER refuse_intent BEFORE INSERT ON {table}
                    BEGIN SELECT RAISE(ABORT,'intent failed'); END;"
                ))?;
                let hold = std::sync::atomic::Ordering::Relaxed;
                shared.hold_fences.store(true, hold);
                let error = dispatch(ClientMessage::decode(&message)?).unwrap_err();
                assert!(error.to_string().contains("intent failed"), "{error}");
                assert!(shared.fenced(source));
                assert!(output.try_recv().is_err());
                assert!(shared.catalog.pending_rules(None)?.is_empty());
                assert_eq!(shared.published.lock().unwrap()[&source], (0, 0));
                assert_eq!(
                    binding::ParkedRead::open(path(source))?
                        .head()
                        .space_position,
                    1
                );
                db.execute_batch("DROP TRIGGER refuse_intent")?;
                if matches!(engine_case, EngineCase::Reopen(_)) {
                    directory.bind_cold_projection(
                        consumer,
                        vec![input(source, numbers)],
                        Stage::Input(key, target, incoming, stamp),
                    )?;
                    shared.reopen_fenced(shared.turn(source).await.unwrap());
                    assert!(!shared.fenced(source));
                    shared.tasks.close();
                    shared.tasks.wait().await;
                    assert!(shared.catalog.pending_rules(None)?.is_empty());
                    let turn = shared.turn(consumer).await.unwrap();
                    let store = turn.slot.live.as_ref().unwrap().core.store();
                    assert_eq!(
                        store.read(|s| s.scan_relation(key))?[0].fields[&stamp],
                        Value::text(&"4".into())
                    );
                    assert_eq!(calls.lock().unwrap().len(), 1);
                    return Ok(());
                }
            } else if restart {
                // Persist the projected input and the cause, then park before evaluation.
                let mut turn = shared.turn(consumer).await.unwrap();
                turn.slot.wake(shared, consumer)?;
                drop(turn);
                directory.park_idle(std::time::Duration::ZERO)?;
                if matches!(case, AuthorityCase::QueueFailure) {
                    let mut turn = shared.turn(source).await.unwrap();
                    turn.slot.wake(shared, source)?;
                    shared.published.lock().unwrap().insert(source, (0, 0));
                    let db = rusqlite::Connection::open(dir.path().join("catalog.sqlite"))?;
                    db.execute_batch(
                        "CREATE TRIGGER refuse_queue BEFORE INSERT ON rule_queue
                         BEGIN SELECT RAISE(ABORT,'queue failed'); END;",
                    )?;
                    let receipt = EventOutcome {
                        client_event_id: vec![1; 32],
                        kind: Outcome::Committed {
                            allocations: vec![],
                        },
                    };
                    let live = turn.slot.live.as_mut().unwrap();
                    let instance = live.instance;
                    assert!(
                        shared
                            .publish_group(live, &peer, [(&*peer, receipt)], true, instance)
                            .is_err()
                    );
                    assert!(output.try_recv().is_err());
                    assert_eq!(shared.published.lock().unwrap()[&source], (0, 0));
                    assert!(shared.catalog.pending_rules(None)?.is_empty());
                    db.execute_batch("DROP TRIGGER refuse_queue")?;
                } else {
                    if let Some((damaged, from, to)) = damage {
                        shared.catalog.mark_open(damaged, damaged)?;
                        shared.catalog.queue_rules(
                            from,
                            (0, 1),
                            &RuleWriter::new(first, None),
                            &[to].into(),
                        )?;
                    }
                    shared.catalog.queue_rules(
                        source,
                        (0, 1),
                        &RuleWriter::new(first, None),
                        &[consumer].into(),
                    )?;
                }
            } else {
                directory.bind_cold_projection(
                    subscriber,
                    vec![input(consumer, key)],
                    Stage::Subscriber(stamp, observed.clone()),
                )?;
                // Both heads exist before either consumer turn can run.
                let resume = shared.paused_catch_up(subscriber)?;
                let hold = shared.turn(consumer).await.unwrap();
                for (space, actor) in [(source, first), (hub, second)] {
                    let mut turn = shared.turn(space).await.unwrap();
                    turn.slot.wake(shared, space)?;
                    shared.published.lock().unwrap().insert(space, (0, 0));
                    shared.invalidate_from(
                        space,
                        Some(RuleCause {
                            writer: RuleWriter::new(actor, None),
                            peer: None,
                        }),
                    )?;
                }
                assert_eq!(shared.catalog.pending_rules(None)?.len(), 2);
                drop(hold);
                // The current-thread executor has reserved both waves but
                // has yet to poll either. The ancestor turn itself is free.
                assert!(shared.available(consumer).is_ok());
                let mut downstream = shared.available(subscriber).unwrap();
                assert_eq!(resume().unwrap_err().to_string(), "Projection writer busy");
                assert_eq!(
                    downstream
                        .slot
                        .wake(shared, subscriber)
                        .unwrap_err()
                        .to_string(),
                    "Projection writer busy"
                );
                drop(downstream);
                let snapshot = binding::ParkedRead::open(path(consumer))?;
                assert!(snapshot.snapshot().watermark(hub, EXPORT)?.is_none());
                drop(snapshot);
                let turn = shared.turn(consumer).await.unwrap();
                let live = turn.slot.live.as_ref().unwrap();
                let markers = RelationKey {
                    lineage,
                    relation: commonfabric_core_ir::plan::RelationId(
                        plan.rules.keys().next().unwrap().0,
                    ),
                };
                let rows = live.core.store().read(|s| s.scan_relation(markers))?;
                let actors = rows
                    .iter()
                    .map(|row| row.fields[&7].clone())
                    .collect::<Vec<_>>();
                assert!(actors.contains(&Value::Bytes(first.0.to_vec())));
                let pending = shared.catalog.pending_rules(None)?;
                if !deferred {
                    assert!(pending.is_empty());
                    // Only the first writer holds the connector grant. The second
                    // attempt must be refused under its own principal. Its call
                    // then reads as an error.
                    assert_eq!(rows.len(), 2);
                    let refused = rows
                        .iter()
                        .find(|row| row.fields[&7] == Value::Bytes(second.0.to_vec()))
                        .unwrap();
                    assert_eq!(
                        refused.fields[&11],
                        Value::Record(
                            [(0, Value::text(&"policy".into())), (1, Value::Bool(false))].into()
                        )
                    );
                    let attempts = live.core.store().read(|s| {
                        let head = s.image_positions()?;
                        let mut attempts = vec![];
                        for batch in 1..=head.batch {
                            for event in
                                commonfabric_core_store::log::read_batch(s, head.generation, batch)?
                                    .unwrap()
                                    .events
                            {
                                if event.target.len() == 68
                                    && event.target[..32] == target
                                    && event.target[32..36]
                                        == plan
                                            .rules
                                            .values()
                                            .next()
                                            .unwrap()
                                            .handler
                                            .0
                                            .to_le_bytes()
                                {
                                    attempts.push((event.principal, event.outcome.applied()));
                                }
                            }
                        }
                        Ok(attempts)
                    })?;
                    // The host refuses the second request before the commit, so
                    // one event records the refusal and sends nothing.
                    assert_eq!(attempts, [(first.0, true), (second.0, true)]);
                    assert_eq!(
                        live.core.store().read(|s| s.scan_relation(key))?[0].fields[&incoming],
                        Value::text(&"19".into())
                    );
                    drop(turn);
                    shared.tasks.close();
                    shared.tasks.wait().await;
                    // The first writer's run waits until a harness asks for it.
                    assert!(calls.lock().unwrap().is_empty());
                    return Ok(());
                }
                assert_eq!(actors.len(), 1);
                assert_eq!(pending.len(), 1);
                assert_eq!(
                    pending[0].cut,
                    RuleCut {
                        source: hub,
                        generation: 0,
                        position: 1
                    }
                );
                assert_eq!(pending[0].writer.actor, first);
                // The rule waits for its budget. Another space's recovery
                // must not start it again without the person's session.
                drop(turn);
                shared
                    .hold_fences
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                let mut turn = shared.turn(subscriber).await.unwrap();
                turn.slot.fence(&binding::Error::WritePoisoned);
                drop(turn);
                assert!(shared.waves.lock().unwrap().reserved.is_empty());
                shared.reopen_fenced(shared.turn(subscriber).await.unwrap());
                assert!(!shared.fenced(subscriber));
                assert!(shared.waves.lock().unwrap().reserved.is_empty());
            }
            directory.shutdown().await;
            drop(directory);
            if deferred {
                let mut store = Store::open(path(consumer))?;
                store.set_member(Subject::Principal(first), Some(Role::Reader))?;
                store.park()?;
            }
            if let Some((damaged, _, _)) = damage {
                std::fs::write(path(damaged), b"damaged")?;
            }
            let reopened =
                super::super::Directory::with_effects(dir.path(), Default::default(), effects)?;
            if engine_write {
                reopened.bind_cold_projection(
                    consumer,
                    vec![input(source, numbers)],
                    Stage::Input(key, target, incoming, stamp),
                )?;
            }
            reopened.shared.tasks.close();
            reopened.shared.tasks.wait().await;
            let pending = reopened.shared.catalog.pending_rules(None)?;
            if let Some((_, from, to)) = damage {
                assert_eq!(pending.len(), 1);
                assert_eq!((pending[0].cut.source, pending[0].consumer), (from, to));
            } else {
                assert!(pending.is_empty());
            }
            let turn = reopened.shared.turn(consumer).await.unwrap();
            let live = turn.slot.live.as_ref().expect("startup scheduled consumer");
            if deferred {
                let event = live
                    .core
                    .store()
                    .read(|s| {
                        let head = s.image_positions()?;
                        commonfabric_core_store::log::read_batch(s, head.generation, head.batch)
                    })?
                    .unwrap()
                    .events
                    .remove(0);
                assert_eq!(event.principal, first.0);
                assert!(matches!(
                    event.outcome,
                    commonfabric_core_store::log::EventOutcome::Refused(_)
                ));
            } else {
                assert_eq!(
                    live.core.store().read(|s| s.scan_relation(key))?[0].fields[&stamp],
                    Value::text(&"4".into())
                );
                assert_eq!(calls.lock().unwrap().len(), 1);
            }
            return Ok(());
        }
        directory.bind_cold_projection(
            hub,
            vec![input(source, numbers)],
            Stage::Double(numbers),
        )?;
        if open_hub {
            let mut turn = shared.turn(hub).await.unwrap();
            turn.slot.wake(shared, hub)?;
            assert_eq!(
                turn.slot
                    .live
                    .as_ref()
                    .unwrap()
                    .core
                    .store()
                    .read(|s| s.get(numbers, &[1; 32]))?
                    .unwrap()
                    .fields[&fixture::KEY.0],
                Value::Int(8)
            );
            // Check the intermediate before the leaf can mask a skipped
            // refresh by pulling its ancestors during its own cold start.
            drop(turn);
            write(source, 10, 2, peer.session.principal.0)?;
            assert!(matches!(
                shared
                    .refresh_sources(hub, [source].into(), None, BTreeSet::new(), true, None)
                    .await?,
                Refreshed::Done
            ));
            let turn = shared.turn(hub).await.unwrap();
            let live = turn.slot.live.as_ref().unwrap();
            assert_eq!(
                live.core
                    .store()
                    .read(|s| s.get(numbers, &[1; 32]))?
                    .unwrap()
                    .fields[&fixture::KEY.0],
                Value::Int(20)
            );
            assert!(!live.application.pending);
        }
        directory.bind_cold_projection(
            consumer,
            vec![input(hub, numbers)],
            Stage::Input(key, target, incoming, stamp),
        )?;
        shared.catalog.replace_dependencies(
            consumer,
            &[(hub, EdgeKind::RuleTrigger)],
            &[(hub, EXPORT)],
        )?;
        let stale = matches!(case, AuthorityCase::StaleAuthority);
        let fail = stale || matches!(case, AuthorityCase::FailedRank);
        directory.bind_cold_projection(
            subscriber,
            vec![input(consumer, key)],
            if fail {
                Stage::Fail
            } else {
                Stage::Subscriber(stamp, observed.clone())
            },
        )?;
        shared.catalog.replace_dependencies(
            subscriber,
            &[(consumer, EdgeKind::RuleTrigger)],
            &[(consumer, EXPORT)],
        )?;
        write(source, 21, 3, peer.session.principal.0)?;
        let mut turn = shared.turn(source).await.unwrap();
        turn.slot.wake(shared, source)?;
        let live = turn.slot.live.as_mut().unwrap();
        let instance = live.instance;
        shared
            .published
            .lock()
            .unwrap()
            .insert(source, (0, if open_hub { 2 } else { 1 }));
        *revocation.0.lock().unwrap() = Arc::downgrade(shared);
        shared.publish_group(live, &peer, [], true, instance)?;
        drop(turn);
        shared.tasks.close();
        shared.tasks.wait().await;
        let turn = shared.turn(consumer).await.unwrap();
        let live = turn.slot.live.as_ref().unwrap();
        let rows = live.core.store().read(|s| s.scan_relation(key))?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].fields[&incoming], Value::text(&"42".into()));
        if fail {
            assert!(live.application.pending);
            assert!(!shared.catalog.pending_rules(None)?.is_empty());
            shared.deliver(turn);
            shared.tasks.wait().await;
            assert!(calls.lock().unwrap().is_empty());
            directory.shutdown().await;
            drop(directory);
            let mut stage = Stage::Subscriber(stamp, observed.clone());
            if stale {
                // All data positions match. Only the grant on a transitive
                // authority changes before the pending wave recovers.
                let read = binding::ParkedRead::open(path(consumer))?;
                let head = read.head();
                let mut authority = Store::open(path(source))?;
                let (policy, grant) = authority.read(|s| s.authority_positions())?;
                let generation = authority.read(|s| Ok(s.image_positions()?.generation))?;
                let mark = commonfabric_core_store::watermarks::Watermark {
                    source_space: consumer,
                    source_gen: head.generation,
                    source_batch: head.batch,
                    source_space_pos: head.space_position,
                    export_rev: read.snapshot().export_rev(EXPORT)?,
                    next_clock_ms: None,
                    authority_deps: vec![(source, generation, policy, grant)],
                };
                binding::ParkedRead::open(path(subscriber))?
                    .catch_up(|w| w.absorb(EXPORT, &mark))?;
                LabelStore::open(&authority)?.write(&mut authority, |tx| {
                    tx.record_grant(Grant {
                        id: [23; 32],
                        kind: "send".into(),
                        resource: [7; 32],
                        grantee: commonfabric_core_kernel::Atom::User(crate::auth::did(
                            &peer.session.principal.0,
                        )),
                        deadline: None,
                    })
                })?;
                assert_eq!(
                    authority.read(|s| Ok(s.image_positions()?.generation))?,
                    generation
                );
                assert_ne!(
                    authority.read(|s| s.authority_positions())?,
                    (policy, grant)
                );
                let (policy, grant) = authority.read(|s| s.authority_positions())?;
                stage = Stage::Recheck((source, generation, policy, grant));
                authority.park()?;
            }
            let reopened =
                super::super::Directory::with_effects(dir.path(), Default::default(), effects)?;
            let shared = &reopened.shared;
            shared.awaiting_projection.notified().await;
            assert!(!shared.catalog.pending_rules(None)?.is_empty());
            assert!(
                shared
                    .waves
                    .lock()
                    .unwrap()
                    .reserved
                    .contains_key(&consumer)
            );
            assert!(calls.lock().unwrap().is_empty());
            assert_eq!(
                binding::ParkedRead::open(path(subscriber))?
                    .snapshot()
                    .watermark(consumer, EXPORT)?
                    .is_some(),
                stale
            );
            reopened.bind_cold_projection(subscriber, vec![input(consumer, key)], stage)?;
            shared.tasks.close();
            shared.tasks.wait().await;
            assert!(shared.catalog.pending_rules(None)?.is_empty());
            assert_eq!(calls.lock().unwrap().len(), 1);
            return Ok(());
        }
        let expected = Value::text(&if personal { "" } else { "42" }.into());
        assert_eq!(rows[0].fields[&stamp], expected);
        assert_eq!(*observed.lock().unwrap(), [expected]);
        assert_eq!(calls.lock().unwrap().len(), usize::from(!personal));
        assert!(!live.application.pending);
        {
            let event = live
                .core
                .store()
                .read(|s| {
                    let pos = s.image_positions()?;
                    commonfabric_core_store::log::read_batch(s, pos.generation, pos.batch)
                })?
                .unwrap()
                .events
                .remove(0);
            assert_eq!(event.principal, runner);
            if personal && !role.can_write() || matches!(case, AuthorityCase::Revoked) {
                assert!(matches!(
                    event.outcome,
                    commonfabric_core_store::log::EventOutcome::Refused(_)
                ));
            }
            assert_eq!(
                live.core.store().event_provenance(event.ingress)?,
                peer.provenance().filter(|_| personal)
            );
            if matches!(case, AuthorityCase::Delegate) {
                let floor = commonfabric_core_kernel::FactoredLabel::try_from(
                    peer.verified.write_bound().unwrap(),
                )?;
                let marker = RelationKey {
                    lineage,
                    relation: commonfabric_core_ir::plan::RelationId(
                        plan.rules.keys().next().unwrap().0,
                    ),
                };
                let row = live
                    .core
                    .store()
                    .read(|s| s.scan_relation(marker))?
                    .remove(0);
                let labels = commonfabric_core_store::labels::LabelStore::open(live.core.store())?;
                let shape = labels.class_shape(row.labels.existence).unwrap();
                assert_eq!(shape.join(&floor), *shape);
                assert!(
                    matches!(&row.fields[&11], Value::Record(output) if output.contains_key(&0))
                );
            }
        }
        Ok(())
    }

    #[test]
    fn group_publication_continues_when_a_caller_disconnects_between_outcomes() -> HostResult<()> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let dir = tempfile::tempdir()?;
        let directory = super::super::Directory::open(
            dir.path(),
            super::super::CreationPolicy {
                default: Some(2),
                ..Default::default()
            },
        )?;
        let (_writer, author, _out) = connect(&host);
        let (id, _) = create_space(&directory, &author)?;
        let mut turn = directory.shared.available(id).unwrap();
        turn.slot.wake(&directory.shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        // Disconnect the middle caller exactly as the committed batch
        // starts publishing, after the first socket received its outcome.
        let (_first, first, before) = connect(&host);
        let (_lost, lost, disconnected) = connect(&host);
        let (_last, last, after) = connect(&host);
        let mut disconnected = Some(disconnected);
        let replies = [&first, &lost, &last]
            .into_iter()
            .enumerate()
            .map(|(i, peer)| {
                if i == 1 {
                    assert_eq!(before.receiver.len(), 1);
                    drop(disconnected.take());
                }
                (
                    &**peer,
                    EventOutcome {
                        client_event_id: vec![i as u8; 32],
                        kind: Outcome::Committed {
                            allocations: vec![],
                        },
                    },
                )
            });
        live.release(replies, false, None, Publication::Space)
            .unwrap();
        assert!(lost.closed.is_cancelled());
        for (mut output, n) in [(before, 0), (after, 2)] {
            let (bytes, _) = output.try_recv().unwrap();
            let (batch, _) = FrameMessage::decode_batch(&bytes).unwrap();
            assert_eq!(batch.outcomes.len(), 1);
            assert_eq!(batch.outcomes[0].client_event_id, vec![n; 32]);
        }
        Ok(())
    }

    #[test]
    fn a_failed_author_frame_still_publishes_the_committed_instance() {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default()).unwrap();
        let (_writer, author, _output) = connect(&host);
        let (_reader, subscriber, mut updates) = connect(&host);
        let session = author.session;
        let principal = session.principal;
        let mut store = Store::open_in_memory().unwrap();
        let plan = crate::exec_core::fixture::fixture();
        store.install_plan(&plan).unwrap();
        let reader = store.reader().unwrap();
        let application =
            super::super::application::Worker::new(&mut store, &Default::default()).unwrap();
        let space_id = [5; 32];
        let core = SpaceInstance::create(
            store,
            Genesis {
                space_id,
                first_owner: principal,
                root_lineage: None,
                created_at_ms: 1,
            },
            false,
        )
        .unwrap();
        let mut live = Live {
            journal_gap_gen: 0,
            core,
            application: Box::new(application),
            reader: reader.into(),
            instance: [6; 32],
            generation: 1,
            position: 1,
            stages: Default::default(),
            compared: Default::default(),
            consumers: vec![],
            engine: None,
            subscribers: Default::default(),
        };
        let request = SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: space_id.to_vec(),
            instance: live.instance.to_vec(),
            view: 9,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        };
        let mut demand = Demand::new(
            &live,
            &subscriber,
            &request,
            &Default::default(),
            None,
            None,
        )
        .unwrap();
        demand
            .release(&live, &subscriber, 1, &mut frame().dictionaries, false)
            .unwrap();
        live.subscribers.insert(
            subscriber.id,
            Subscriber {
                peer: Arc::downgrade(&subscriber),
                demands: [(1, demand)].into(),
            },
        );
        let created = live
            .core
            .instantiate(session, plan.header.lineage, &Default::default(), false, 2)
            .unwrap();
        let invalid = EventOutcome {
            client_event_id: vec![],
            kind: Outcome::Fault,
        };
        assert!(
            live.publish(&author, Some(invalid), true, None, Publication::Space)
                .is_err()
        );
        let (bytes, _) = updates.try_recv().expect("subscription update");
        let (frame, _) = FrameMessage::decode_batch(&bytes).unwrap();
        assert_eq!(frame.deltas.len(), 1);
        assert!(
            frame.deltas[0]
                .delta
                .windows(32)
                .any(|id| id == created.instance_id.as_bytes())
        );
    }
}

#[cfg(test)]
#[path = "../../tests/support/answers.rs"]
mod answers;
