//! Drives the durable outbox from host ticks and connector notifications.

// Reserved internal destinations for the Home handoff, never exported verbs.
pub(crate) const NOTICE: u32 = u32::MAX - 1;
pub(crate) const CANCEL_NOTICE: u32 = u32::MAX - 2;
mod harness;
pub use harness::{AgentPayload, Harness, agent_bytes};
pub(crate) use harness::{RequestWrite, ends_request, requests};
pub mod http;
pub mod model;

use std::{
    collections::BTreeMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Mutex,
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

use commonfabric_core_exec::outbox::{
    Failure, OutboxCheck, OutboxResponse, RequestId, SinkId, SinkSpec, State, can_resume, recover,
};
use commonfabric_core_store::{
    binding::Store,
    events::{AdmissionConfig, EventAdmission, PrincipalId},
    outbox::{Egress, Outbox, Request, largest_response},
};
use tokio::sync::mpsc::{Receiver, error::TryRecvError};
use tokio_util::sync::CancellationToken;

use crate::{HostResult, auth::did, queue::journal};

/// How long a turn of a space runs the events of responses. The turn before it
/// sends requests for twice as long and records responses within the first half
/// of that time, at least one of each (EFFECT-83).
pub(crate) const RESPONSE_SHARE: Duration = Duration::from_millis(25);

/// Decides which turns of a space run the events of responses (EFFECT-83).
#[derive(Default)]
pub(crate) struct Turns {
    /// How many turns in a row ran no event of a response.
    sending: u8,
}

impl Turns {
    /// One of this many turns runs an event although requests wait.
    pub(crate) const RUNS: u8 = 10;

    /// Whether this turn leaves the events of responses to a later one. While
    /// requests wait to be sent, their deadlines come closer, and a response
    /// that has arrived has none.
    pub(crate) fn only_sends(&mut self, unsent: bool) -> bool {
        self.sending = if unsent { self.sending + 1 } else { 0 };
        self.sending %= Self::RUNS;
        self.sending > 0
    }
}

/// The complete connector input. Credentials belong to connector configuration.
pub struct Delivery<'a> {
    pub sink_id: SinkId,
    pub idempotency_key: RequestId,
    pub bytes: &'a [u8],
    pub now_ms: i64,
    pub expires_at_ms: i64,
    pub cancellation: CancellationToken,
}

/// Deferred connectors send chunks in order, then one terminal frame.
/// Closing the channel before the terminal frame is a transport failure.
pub enum Frame {
    Chunk(Vec<u8>),
    End(Result<Vec<u8>, Failure>),
}

/// Result of advancing a deferred request on a host tick.
#[derive(Debug, Eq, PartialEq)]
pub enum Progress {
    Pending,
    Chunk(Vec<u8>, commonfabric_core_kernel::Label),
    End,
}

/// Immediate result or a bounded channel driven by an asynchronous connector.
pub enum Reply {
    Immediate(Result<Vec<u8>, Failure>),
    Deferred(Receiver<Frame>),
}

/// A connector is bound to one immutable destination. Parsing and decoding
/// run at the boundary before sending and before accepting a typed result.
pub trait Connector {
    fn sink_id(&self) -> SinkId;
    fn accepts(&self, bytes: &[u8]) -> bool;
    fn send(&mut self, delivery: Delivery<'_>) -> Reply;
    fn decodes(&self, bytes: &[u8]) -> bool;

    /// True when chunks are display previews of a complete encoded end frame.
    /// Otherwise the chunks and the end frame form one concatenated response.
    fn complete_end_frame(&self) -> bool {
        false
    }
}

/// Links a verified plan's effect site to a space-local destination.
/// A demand rule also needs an explicit sponsor with a live send grant.
pub struct SinkBinding {
    pub plan: commonfabric_core_ir::plan::PlanHash,
    pub effect: commonfabric_core_ir::plan::EffectId,
    pub name: String,
    pub site: commonfabric_core_ir::identity::SiteId,
    pub grant: commonfabric_core_store::labels::GrantId,
    pub lifetime: Duration,
    pub demand_installer: Option<PrincipalId>,
}

/// Trusted connector bindings for one space. A parked space retains only
/// configuration. Requests and attempts always come from its own store.
#[derive(Default)]
pub struct Registry {
    harnesses: BTreeMap<SinkId, Harness>,
    specs: BTreeMap<SinkId, SinkSpec>,
    connectors: BTreeMap<SinkId, Mutex<Box<dyn Connector + Send>>>,
    bindings: BTreeMap<
        (
            commonfabric_core_ir::plan::PlanHash,
            commonfabric_core_ir::plan::EffectId,
        ),
        (SinkId, SinkBinding),
    >,
}

impl Registry {
    /// Registers the immutable sink once, with the sites allowed to use it.
    pub fn register(
        &mut self,
        spec: SinkSpec,
        connector: impl Connector + Send + 'static,
        bindings: Vec<SinkBinding>,
    ) -> HostResult<()> {
        let id = spec.sink_id;
        if id != connector.sink_id() {
            return Err("Mismatched connector".into());
        }
        self.register_sites(spec, bindings)?;
        self.connectors.insert(id, Mutex::new(Box::new(connector)));
        Ok(())
    }

    fn register_sites(&mut self, spec: SinkSpec, bindings: Vec<SinkBinding>) -> HostResult<()> {
        let id = spec.sink_id;
        if self.specs.contains_key(&id) || spec.max_response_bytes == 0 {
            return Err("Invalid or duplicate connector".into());
        }
        let largest = largest_response();
        if spec.max_response_bytes > largest {
            return Err(format!(
                "`max_response_bytes` of the sink {} is {}, but no response above {largest} \
                 bytes can be delivered",
                crate::auth::hex(&id),
                spec.max_response_bytes
            )
            .into());
        }
        let mut sites = self
            .bindings
            .values()
            .map(|(_, b)| b.site)
            .collect::<std::collections::BTreeSet<_>>();
        let mut keys = self
            .bindings
            .keys()
            .copied()
            .collect::<std::collections::BTreeSet<_>>();
        for binding in &bindings {
            if binding.name.is_empty()
                || !keys.insert((binding.plan, binding.effect))
                || !sites.insert(binding.site)
                || !(1..=i64::MAX as u128).contains(&binding.lifetime.as_millis())
                || (binding.demand_installer.is_some() && !spec.repeatable)
            {
                return Err("Invalid effect binding".into());
            }
        }
        self.specs.insert(id, spec);
        for binding in bindings {
            self.bindings
                .insert((binding.plan, binding.effect), (id, binding));
        }
        Ok(())
    }

    /// Resolves only the installed plan version and declared sink name.
    pub fn binding(
        &self,
        plan: commonfabric_core_ir::plan::PlanHash,
        effect: commonfabric_core_ir::plan::EffectId,
        name: &commonfabric_core_ir::plan::Text,
    ) -> Option<(&SinkSpec, &SinkBinding)> {
        let (id, binding) = self.bindings.get(&(plan, effect))?;
        (binding.name.as_bytes() == name.index_key()).then(|| (&self.specs[id], binding))
    }

    /// Exposes the core's policy inputs without exposing credentials.
    pub fn specs(&self) -> &BTreeMap<SinkId, SinkSpec> {
        &self.specs
    }
}

/// Protocol boundaries for host instrumentation and crash testing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Step {
    Verified,
    Reserved,
    Sent,
    Recorded,
    Delivered,
}

struct InFlight {
    request: Request,
    cancellation: CancellationToken,
    frames: Receiver<Frame>,
    /// The size of the chunks so far.
    received: usize,
    /// The chunks, unless the end frame holds the complete response.
    bytes: Vec<u8>,
    limit: usize,
    complete_end_frame: bool,
}

impl InFlight {
    fn keep(&mut self, chunk: &[u8]) {
        self.received += chunk.len();
        if !self.complete_end_frame {
            self.bytes.extend_from_slice(chunk);
        }
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

/// One dispatcher per space writer. A tick releases eligible requests and
/// checks deadlines. The host drains deferred channels with `next_frame`.
pub struct OutboxDispatcher {
    outbox: Outbox,
    sinks: BTreeMap<SinkId, SinkSpec>,
    active: BTreeMap<RequestId, InFlight>,
    publications: std::collections::BTreeSet<[u8; 32]>,
}

impl OutboxDispatcher {
    /// Reconciles the journal before making pending work available. An
    /// interrupted non-idempotent attempt is fenced even if access was revoked.
    pub fn open(store: Store, sinks: BTreeMap<SinkId, SinkSpec>) -> HostResult<Self> {
        Self::start(store, sinks, true)
    }

    /// Opens the outbox again in the process that opened the space, which has
    /// checked the whole journal.
    pub(crate) fn reopen(store: Store, sinks: BTreeMap<SinkId, SinkSpec>) -> HostResult<Self> {
        Self::start(store, sinks, false)
    }

    fn start(store: Store, sinks: BTreeMap<SinkId, SinkSpec>, opening: bool) -> HostResult<Self> {
        let initial = crate::directory::restore::first_dispatch(&store)?;
        let (bound, append) = journal(&store)?;
        let admission = EventAdmission::open(store, AdmissionConfig::default(), bound, append)?;
        let mut outbox = Outbox::open(admission)?;
        crate::directory::restore::reconcile(&mut outbox, initial, opening)?;
        for id in outbox.ready()? {
            recover(&mut outbox, id, &sinks)?;
        }
        Ok(Self {
            outbox,
            sinks,
            active: BTreeMap::new(),
            publications: Default::default(),
        })
    }

    /// Resumes internal allocation beyond the browser's new durable block.
    pub(crate) fn reserve_browser_block(
        self,
    ) -> HostResult<(Self, commonfabric_core_store::events::IngressBlock)> {
        let Self {
            outbox,
            sinks,
            active,
            publications,
        } = self;
        let mut store = outbox.into_store();
        let block = crate::runtime::browser::ingress(&mut store)?;
        let mut dispatcher = Self::reopen(store, sinks)?;
        dispatcher.active = active;
        dispatcher.publications = publications;
        Ok((dispatcher, block))
    }

    /// Removes the requests from the restore journal that had ended and expired
    /// by `before` (SERVER-48). Returns whether more are left.
    pub fn sweep_journal(&self, before: i64) -> HostResult<bool> {
        crate::directory::restore::sweep(&self.outbox, before)
    }

    pub fn outbox(&self) -> &Outbox {
        &self.outbox
    }

    /// Provides the exclusive writer for sequencing and policy changes between turns.
    pub fn store_mut(&mut self) -> &mut Store {
        self.outbox.store_mut()
    }

    pub fn into_store(self) -> Store {
        self.outbox.into_store()
    }

    pub fn sinks_mut(&mut self) -> &mut BTreeMap<SinkId, SinkSpec> {
        &mut self.sinks
    }

    pub fn cancel(&mut self, id: RequestId) -> HostResult<bool> {
        if !self.outbox.cancel(id)? {
            return Ok(false);
        }
        if let Some(active) = self.active.get(&id) {
            active.cancellation.cancel();
        }
        Ok(true)
    }

    pub fn dispatch(&mut self, connector: &mut dyn Connector, now: i64) -> HostResult<()> {
        self.dispatch_with(connector, now, |_, _| {})
    }

    /// Advances each ready request for this connector at most once per tick.
    pub fn dispatch_with(
        &mut self,
        connector: &mut dyn Connector,
        now: i64,
        observe: impl FnMut(RequestId, Step),
    ) -> HostResult<()> {
        self.send_ready(connector, now, observe, None).map(|_| ())
    }

    /// Sends the ready requests for this connector, at least one, until the time
    /// `until`. Returns whether any is left. It stays ready. Without that time it
    /// also records what the requests in flight have reached by their deadline.
    fn send_ready(
        &mut self,
        connector: &mut dyn Connector,
        now: i64,
        mut observe: impl FnMut(RequestId, Step),
        until: Option<Instant>,
    ) -> HostResult<bool> {
        let mut advanced = false;
        for (id, sink) in self.outbox.ready_sinks()? {
            if sink != connector.sink_id() {
                continue;
            }
            if let Some(active) = self.active.get(&id) {
                if until.is_none() && now >= active.request.expires_at_ms {
                    self.poll_frame(id, connector, now, None)?;
                }
                continue;
            }
            if advanced && until.is_some_and(|until| Instant::now() >= until) {
                return Ok(true);
            }
            advanced = true;
            let Some(mut request) = recover(&mut self.outbox, id, &self.sinks)? else {
                continue;
            };
            let check = OutboxCheck {
                sinks: &self.sinks,
                subject: did,
            };
            let verified = check
                .verify(self.outbox.store(), &request, now)
                .and_then(|_| {
                    catch_unwind(AssertUnwindSafe(|| {
                        connector.accepts(&request.payload_bytes)
                    }))
                    .unwrap_or(false)
                    .then_some(())
                    .ok_or(Failure::Destination)
                });
            if let Err(reason) = verified {
                self.outbox
                    .settle(&request, OutboxResponse::Error(reason))?;
                continue;
            }
            observe(id, Step::Verified);
            if request.state == State::Pending {
                self.outbox.reserve(&request, now)?;
                request.attempt += 1;
                request.state = State::Reserved;
            }
            crate::directory::restore::mirror(&self.outbox, id, request.attempt)?;
            observe(id, Step::Reserved);
            let cancellation = CancellationToken::new();
            let reply = catch_unwind(AssertUnwindSafe(|| {
                connector.send(Delivery {
                    sink_id: request.sink_id,
                    idempotency_key: id,
                    bytes: &request.payload_bytes,
                    now_ms: now,
                    expires_at_ms: request.expires_at_ms,
                    cancellation: cancellation.clone(),
                })
            }))
            .unwrap_or(Reply::Immediate(Err(Failure::Connector)));
            observe(id, Step::Sent);
            match reply {
                Reply::Immediate(result) => {
                    self.finish(&request, result, connector, now, &mut observe)?
                }
                Reply::Deferred(frames) => {
                    self.active.insert(
                        id,
                        InFlight {
                            cancellation,
                            frames,
                            received: 0,
                            bytes: Vec::new(),
                            limit: self.sinks[&request.sink_id].max_response_bytes,
                            complete_end_frame: connector.complete_end_frame(),
                            request,
                        },
                    );
                }
            }
        }
        Ok(false)
    }

    /// Consumes at most one available frame without holding up the space
    /// writer. The response label applies to each chunk before publication.
    pub fn next_frame(
        &mut self,
        id: RequestId,
        connector: &dyn Connector,
        now: i64,
    ) -> HostResult<Progress> {
        self.poll_frame(id, connector, now, None)
    }

    fn poll_frame(
        &mut self,
        id: RequestId,
        connector: &dyn Connector,
        now: i64,
        waker: Option<&Waker>,
    ) -> HostResult<Progress> {
        let active = self.active.get_mut(&id).ok_or("No pending connector")?;
        if active.request.sink_id != connector.sink_id() {
            return Err("Wrong connector".into());
        }
        let expired = now >= active.request.expires_at_ms;
        // A response counts until its timeout is recorded, because the space can
        // be busy at the deadline. Its chunks are no longer published.
        let frame = loop {
            let frame = if let Some(waker) = waker {
                match active.frames.poll_recv(&mut Context::from_waker(waker)) {
                    Poll::Ready(Some(frame)) => Ok(frame),
                    Poll::Ready(None) => Err(TryRecvError::Disconnected),
                    Poll::Pending => Err(TryRecvError::Empty),
                }
            } else {
                active.frames.try_recv()
            };
            match frame {
                Ok(Frame::Chunk(chunk))
                    if expired && chunk.len() <= active.limit.saturating_sub(active.received) =>
                {
                    active.keep(&chunk);
                }
                frame => break frame,
            }
        };
        let result = if expired && !matches!(frame, Ok(Frame::End(_))) {
            active.cancellation.cancel();
            Err(Failure::Timeout)
        } else {
            // The chunks before a complete end frame are not part of the response.
            let received = match frame {
                Ok(Frame::End(_)) if active.complete_end_frame => 0,
                _ => active.received,
            };
            match frame {
                Ok(Frame::Chunk(bytes) | Frame::End(Ok(bytes)))
                    if bytes.len() > active.limit.saturating_sub(received) =>
                {
                    active.cancellation.cancel();
                    Err(Failure::Decode)
                }
                Ok(Frame::Chunk(chunk)) => {
                    active.keep(&chunk);
                    return Ok(Progress::Chunk(
                        chunk,
                        active.request.binding.response_label.clone(),
                    ));
                }
                Ok(Frame::End(result)) if active.complete_end_frame => result,
                Ok(Frame::End(result)) => result.map(|tail| {
                    active.bytes.extend(tail);
                    std::mem::take(&mut active.bytes)
                }),
                Err(TryRecvError::Disconnected) => Err(Failure::Closed),
                Err(TryRecvError::Empty) => return Ok(Progress::Pending),
            }
        };
        let active = self.active.remove(&id).unwrap();
        self.finish(&active.request, result, connector, now, &mut |_, _| {})?;
        Ok(Progress::End)
    }

    /// Starts recovered and newly committed attempts on the current Tokio
    /// runtime, at least one for each connector, until the time `until`.
    /// Returns whether any is left.
    pub(crate) fn start_ready(
        &mut self,
        registry: &Registry,
        now: i64,
        until: Instant,
    ) -> HostResult<bool> {
        tokio::runtime::Handle::try_current()?;
        let mut unsent = false;
        for connector in registry.connectors.values() {
            let mut connector = connector.lock().map_err(|_| "Connector fault")?;
            unsent |= self.send_ready(connector.as_mut(), now, |_, _| {}, Some(until))?;
        }
        Ok(unsent)
    }

    /// Advances connector work on the writer. Channels wake the lane when
    /// data arrives. Returns the earliest outstanding deadline, which the caller
    /// also arms, and whether requests that can be sent are left. Each request
    /// that is sent or refused and each response that ends is several durable
    /// writes. The responses stop once `limit` is over and the requests after
    /// twice that time, each after at least one, and wake the lane for the rest
    /// (EFFECT-83).
    pub fn drive(
        &mut self,
        registry: &Registry,
        now: i64,
        wake: &Waker,
        limit: Duration,
    ) -> HostResult<(Option<i64>, bool)> {
        let start = Instant::now();
        let sends_until = start + 2 * limit;
        let mut unsent = self.start_ready(registry, now, sends_until)?;
        let until = start + limit;
        let requests = self.active.values().map(|active| &active.request);
        let mut waiting: Vec<_> = requests
            .map(|request| (request.expires_at_ms, request.request_id, request.sink_id))
            .collect();
        waiting.sort_unstable();
        for (_, id, sink) in waiting {
            let Some(connector) = registry.connectors.get(&sink) else {
                continue;
            };
            let connector = connector.lock().map_err(|_| "Connector fault")?;
            // Every open channel is polled, because that is what lets it wake
            // the lane.
            match self.poll_frame(id, connector.as_ref(), now, Some(wake))? {
                Progress::Pending => {}
                Progress::Chunk(..) => wake.wake_by_ref(),
                Progress::End if Instant::now() >= until => {
                    wake.wake_by_ref();
                    break;
                }
                Progress::End => {}
            }
        }
        let mut advanced = false;
        for (id, sink) in self.outbox.ready_sinks()? {
            if self.active.contains_key(&id) {
                continue;
            }
            if registry.connectors.contains_key(&sink) {
                wake.wake_by_ref();
                continue;
            }
            if advanced && Instant::now() >= sends_until {
                wake.wake_by_ref();
                unsent = true;
                break;
            }
            advanced |= match recover(&mut self.outbox, id, &self.sinks)? {
                Some(request) => match registry.harnesses.get(&sink) {
                    Some(target) => self.harness(target, request, now)?,
                    None => {
                        self.outbox
                            .settle(&request, OutboxResponse::Error(Failure::Destination))?;
                        true
                    }
                },
                None => true,
            };
        }
        let deadlines = self.active.values().map(|v| v.request.expires_at_ms);
        Ok((deadlines.min(), unsent))
    }

    fn finish(
        &mut self,
        request: &Request,
        result: Result<Vec<u8>, Failure>,
        connector: &dyn Connector,
        now: i64,
        observe: &mut impl FnMut(RequestId, Step),
    ) -> HostResult<()> {
        let id = request.request_id;
        let response = match result {
            Ok(bytes)
                if self
                    .sinks
                    .get(&request.sink_id)
                    .is_some_and(|sink| bytes.len() <= sink.max_response_bytes)
                    && catch_unwind(AssertUnwindSafe(|| connector.decodes(&bytes)))
                        .unwrap_or(false) =>
            {
                OutboxResponse::Ok(bytes)
            }
            Ok(_) => OutboxResponse::Error(Failure::Decode),
            Err(reason) => OutboxResponse::Error(reason),
        };
        let retry = matches!(
            response,
            OutboxResponse::Error(Failure::Timeout | Failure::Closed | Failure::Connector)
        ) && can_resume(request, &self.sinks)
            && now < request.expires_at_ms
            && request.attempt <= self.sinks[&request.sink_id].max_retries;
        self.outbox.record(
            request,
            Egress {
                response,
                recorded_at_ms: now,
                retry,
            },
        )?;
        crate::directory::restore::mirror(&self.outbox, id, request.attempt)?;
        observe(id, Step::Recorded);
        if !retry {
            recover(&mut self.outbox, id, &self.sinks)?;
            observe(id, Step::Delivered);
        }
        Ok(())
    }
}
