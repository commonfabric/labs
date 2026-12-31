//! Bounded admission and durable sequencing for authenticated sessions.

mod admission;
mod worker;
pub(crate) use worker::{Paused, RuleScan, Running, journal};

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, mpsc as thread_channel},
    thread::{self, JoinHandle},
    time::Instant,
};

use commonfabric_core_store::{
    binding::Work,
    events::{Admission, AdmissionRefusal, AdmittedEvent, EventTarget, IngressId, PrincipalId},
};
use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, mpsc};

use crate::{
    HostResult,
    lifecycle::statement,
    protocol::{
        ClientMessage, EventMessage, Identifier, MAX_FRAME_BYTES, MAX_IDENTIFIER_BYTES, Outcome,
        Reason, ReasonClass, Refusal, RefusalMessage, ServerMessage,
    },
    session::{ActingSession, Outbound, Session, SessionId},
    source::{PatternCommand, SaveError},
};

pub(crate) use admission::event_target;
use admission::{AdmissionState, send_outcome};
pub use admission::{AdmittedRequest, BatchEnd, EventInput, EventPreparer};
pub use worker::{
    BatchDelivery, CoreRead, FrameDelivery, Reopen, SpaceCore, SpaceResources, ViewReply,
};

/// Limits for the queue, network sessions, and each sequencing turn.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub max_batch_events: usize,
    /// Host byte cap using the sequencer's input encoding.
    pub max_batch_bytes: usize,

    pub max_sequencer_bytes: usize,
    /// Sum of the execution fuel budgets in one batch.
    pub max_batch_fuel: u64,

    pub max_queued_requests: usize,
    /// Combined wire and prepared input bytes held by the queue.
    pub max_queue_bytes: usize,

    pub max_sessions: usize,
    pub max_subscriptions_per_session: usize,
    pub max_outbound_messages: usize,
    pub max_outbound_bytes: usize,
    pub events_per_principal_instance_per_second: usize,
    pub max_rate_buckets: usize,
    pub max_busy_ids_per_session: usize,
    pub retry_after_ms: u32,
}

#[test]
fn a_session_has_room_for_256_subscriptions() {
    let limits = Limits::default();
    limits.validate().unwrap();
    assert_eq!(limits.max_subscriptions_per_session, 256);
}

impl Limits {
    pub(crate) fn batch_bytes(&self) -> usize {
        self.max_batch_bytes.min(self.max_sequencer_bytes)
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_batch_events: 100,
            max_batch_bytes: MAX_FRAME_BYTES,
            max_sequencer_bytes: MAX_FRAME_BYTES,
            max_batch_fuel: 100_000_000,
            max_queued_requests: 1_024,
            max_queue_bytes: 4 * MAX_FRAME_BYTES,
            max_sessions: 64,
            max_subscriptions_per_session: 256,
            max_outbound_messages: 256,
            max_outbound_bytes: 2 * MAX_FRAME_BYTES,
            events_per_principal_instance_per_second: 100,
            max_rate_buckets: 4_096,
            max_busy_ids_per_session: 1_024,
            retry_after_ms: 100,
        }
    }
}

/// A single file-backed space and the bounds of its worker.
pub struct SpaceConfig {
    pub id: Identifier,
    pub database: PathBuf,
    pub limits: Limits,
}

/// A running space worker. Shutdown drains all requests already in its queue.
pub struct Space {
    pub(crate) queue: Arc<Queue>,

    worker: Option<JoinHandle<HostResult<()>>>,
}

impl Space {
    /// Opens the space on its worker, returning only when it is ready.
    pub fn start(config: SpaceConfig, core: impl SpaceCore + Send + 'static) -> HostResult<Self> {
        let queue = config.queue(false)?;
        let (ready, startup) = thread_channel::sync_channel(1);
        let worker = thread::Builder::new()
            .name("row-space".into())
            .stack_size(crate::launch::EVALUATION_STACK_BYTES)
            .spawn({
                let queue = queue.clone();
                move || {
                    let _finish = CloseOnExit(&queue);
                    worker::run(config, core, &queue, ready)
                }
            })?;
        match startup.recv()? {
            Ok(_) => Ok(Self {
                queue,

                worker: Some(worker),
            }),
            Err(error) => {
                let _ = worker.join();
                Err(error)
            }
        }
    }

    /// Stops accepting work, then joins the thread after it parks the store.
    pub async fn shutdown(mut self) -> HostResult<()> {
        self.queue.stop();
        let worker = self.worker.take().expect("live space worker");
        tokio::task::spawn_blocking(move || worker.join())
            .await?
            .map_err(|_| "The space worker panicked")?
    }
}

impl Drop for Space {
    fn drop(&mut self) {
        self.queue.stop();
    }
}

impl SpaceConfig {
    pub(crate) fn queue(&self, pooled: bool) -> HostResult<Arc<Queue>> {
        if self.id.is_empty() || self.id.len() > MAX_IDENTIFIER_BYTES {
            return Err("Invalid space identifier".into());
        }
        self.limits.validate()?;
        Ok(Arc::new(Queue {
            pooled,

            id: self.id.clone(),
            limits: self.limits.clone(),
            slots: Arc::new(Semaphore::new(self.limits.max_sessions)),
            origin: Instant::now(),
            state: Mutex::default(),
            wake: Condvar::new(),
        }))
    }
}

impl Limits {
    pub(crate) fn validate(&self) -> HostResult<()> {
        let l = self;
        if [
            l.max_batch_events,
            l.max_batch_bytes,
            l.max_sequencer_bytes,
            l.max_queued_requests,
            l.max_queue_bytes,
            l.max_sessions,
            l.max_subscriptions_per_session,
            l.max_outbound_messages,
            l.max_outbound_bytes,
            l.events_per_principal_instance_per_second,
            l.max_rate_buckets,
            l.max_busy_ids_per_session,
            l.retry_after_ms as usize,
        ]
        .contains(&0)
            || l.max_batch_fuel == 0
            || l.max_batch_events > 65_536
            || [
                l.max_sessions,
                l.max_outbound_messages,
                l.max_outbound_bytes,
            ]
            .into_iter()
            .any(|value| value > Semaphore::MAX_PERMITS)
        {
            return Err("Invalid queue limits".into());
        }
        Ok(())
    }
}

pub(crate) struct Queue {
    pooled: bool,

    pub id: Identifier,
    pub(crate) limits: Limits,
    slots: Arc<Semaphore>,
    origin: Instant,
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Default)]
struct State {
    admission: Option<AdmissionState>,
    pending: VecDeque<Pending>,
    waiters: HashMap<IngressId, Vec<Request<Identifier>>>,
    waiter_count: usize,
    queued_bytes: usize,
    sessions: HashMap<SessionId, Arc<Session>>,
    closed: Vec<Arc<Session>>,
    next_session: u64,
    refresh: std::collections::BTreeSet<SessionId>,
    stopping: bool,
    done: bool,
    rates: HashMap<(PrincipalId, [u8; 32]), usize>,
    rate_second: u64,
}

struct Request<T> {
    session: Arc<Session>,
    message: T,
    size: usize,
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ViewMode {
    Live,
    Once,
    Replace,
}

enum Pending {
    Pattern(PatternCommand, usize),

    Event(Request<Box<AdmittedRequest>>),
    View(Request<ClientMessage>, ViewMode),
}

enum Turn {
    Pattern(PatternCommand),

    Events(Arc<EventBatch>, Work),
    View(Request<ClientMessage>, ViewMode),
    Closed(Vec<Arc<Session>>),
    SourceChanged(SessionId),
    ReserveIngress,
    Stop,
}

/// A fixed prefix of a browser queue, including any ingress reservation.
pub(crate) struct Step(Turn, bool);

pub(crate) struct EventBatch {
    pub sessions: Vec<Arc<Session>>,
    pub events: Vec<AdmittedRequest>,
}

impl Step {
    pub(crate) fn batch(&self) -> Option<Arc<EventBatch>> {
        match &self.0 {
            Turn::Events(batch, _) => Some(batch.clone()),
            _ => None,
        }
    }
}

struct CloseOnExit<'a>(&'a Queue);

impl Drop for CloseOnExit<'_> {
    fn drop(&mut self) {
        self.0.finish();
    }
}

impl Queue {
    pub(crate) fn finish(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.done = true;
        for session in state.sessions.values() {
            session.finished.cancel();
        }
        state.sessions.clear();
        state.admission.take();
        state.pending.clear();
        state.waiters.clear();
        state.closed.clear();
    }

    pub fn connect(
        &self,
        principal: PrincipalId,
        signer: PrincipalId,
    ) -> Option<(Arc<Session>, mpsc::Receiver<Outbound>)> {
        let mut state = self.state.lock().expect("queue lock");
        if state.stopping || state.done {
            return None;
        }
        let slot = self.slots.clone().try_acquire_owned().ok()?;
        state.next_session = state.next_session.checked_add(1)?;
        let id = SessionId(state.next_session);
        let (session, output) = Session::authenticated(
            ActingSession { id, principal },
            signer,
            self.limits.max_outbound_messages,
            self.limits.max_outbound_bytes,
            slot,
        );
        state.sessions.insert(id, session.clone());

        Some((session, output))
    }

    pub fn disconnect(&self, session: &Session) {
        session.closed.cancel();
        let mut state = self.state.lock().expect("queue lock");
        if let Some(closed) = state.sessions.remove(&session.acting.id) {
            state.closed.push(closed);
        }
        self.wake.notify_one();
    }

    /// Reserves the save's ingress under the same lock that orders invocations.
    pub(crate) fn install(
        &self,
        actor: PrincipalId,
        size: usize,
        command: impl FnOnce(AdmittedEvent, i64) -> PatternCommand,
    ) -> Result<(), SaveError> {
        let mut state = self.state.lock().expect("queue lock");
        if state.done || state.stopping || self.full(&state, size) {
            return Err(SaveError::Busy);
        }
        let admission = state.admission.as_mut().ok_or(SaveError::Busy)?;
        let now = admission.now().map_err(|_| SaveError::Busy)?;
        // A source save reserves ingress without a retry key. SourceInstall
        // supplies its own system target when it builds the log record.
        let target = EventTarget {
            instance: [0; 32],
            handler: 0,
            owning_row: None,
        };
        let Some(Admission::New(entry)) = admission.events.admit(actor, target, None, now, now)?
        else {
            self.wake.notify_one();
            return Err(SaveError::Busy);
        };
        admission.last_time = now;
        state.queued_bytes += size;
        state
            .pending
            .push_back(Pending::Pattern(command(entry, now), size));
        self.wake.notify_one();
        Ok(())
    }

    /// Orders source reads and verified installations with subscription changes.
    pub(crate) fn pattern(&self, command: PatternCommand, size: usize) -> Result<(), SaveError> {
        let mut state = self.state.lock().expect("queue lock");
        if state.done || state.stopping || self.full(&state, size) {
            return Err(SaveError::Busy);
        }
        state.queued_bytes += size;
        state.pending.push_back(Pending::Pattern(command, size));
        self.wake.notify_one();
        Ok(())
    }

    pub fn request(
        &self,
        session: Arc<Session>,
        message: ClientMessage,
        size: usize,
    ) -> HostResult<()> {
        self.request_with_mode(session, message, size, ViewMode::Live, None)
    }

    pub(crate) fn request_with_mode(
        &self,
        session: Arc<Session>,
        message: ClientMessage,
        size: usize,
        mode: ViewMode,
        scan: Option<RuleScan<'_>>,
    ) -> HostResult<()> {
        let mut state = self.state.lock().expect("queue lock");
        if state.done
            || state.stopping
            || session.closed.is_cancelled()
            || session.finished.is_cancelled()
        {
            return Ok(());
        }
        if let ClientMessage::Event(event) = message {
            let id = event.client_event_id.clone();
            let outcome = self.event(&mut state, &session, event, size, scan)?;
            drop(state);
            if let Some(outcome) = outcome {
                let reconnect = matches!(outcome, Outcome::Busy { .. })
                    && session.mark_busy(&id, self.limits.max_busy_ids_per_session);
                send_outcome(&session, id, outcome);
                if reconnect {
                    session.finished.cancel();
                }
            }
            return Ok(());
        }
        if self.full(&state, size) {
            drop(state);
            let (sub_id, request_id) = match message {
                ClientMessage::DesignateRoot {
                    client_event_id, ..
                } => {
                    send_outcome(
                        &session,
                        client_event_id,
                        Outcome::Busy {
                            retry_after_ms: self.limits.retry_after_ms,
                        },
                    );
                    return Ok(());
                }
                ClientMessage::Subscribe(m) => (m.sub_id, m.request_id),
                ClientMessage::Window(m) => (m.sub_id, m.request_id),
                ClientMessage::Unsubscribe(_) => {
                    session.closed.cancel();
                    return Ok(());
                }
                ClientMessage::Event(_) => unreachable!(),
            };
            session.send(ServerMessage::Refusal(RefusalMessage {
                seq: 0,
                sub_id,
                request_id,
                reason: Refusal::Busy {
                    retry_after_ms: self.limits.retry_after_ms,
                },
            }));
            return Ok(());
        }
        state.queued_bytes += size;
        state.pending.push_back(Pending::View(
            Request {
                session,
                message,
                size,
            },
            mode,
        ));
        self.wake.notify_one();
        Ok(())
    }

    fn event(
        &self,
        state: &mut State,
        session: &Arc<Session>,
        event: EventMessage,
        wire_size: usize,
        scan: Option<RuleScan<'_>>,
    ) -> HostResult<Option<Outcome>> {
        if event.client_event_id.starts_with(b"rule\0") && self.pooled {
            return Ok(Some(rejected(ReasonClass::Invalid)));
        }
        if event.space != self.id {
            return Ok(Some(rejected(ReasonClass::NotFound)));
        }
        let Some(target) = event_target(&event) else {
            return Ok(Some(rejected(ReasonClass::Invalid)));
        };
        if let Err(reason) = statement::read(&event.statement) {
            return Ok(Some(Outcome::Rejected { reason }));
        }
        let admission = state.admission.as_mut().expect("active admission");
        let (decision, admitted_at_ms) = admission.admit(session.acting, &event, target)?;
        if admission.events.needs_ingress() {
            self.wake.notify_one();
        }
        match decision {
            None => Ok(Some(Outcome::Busy {
                retry_after_ms: self.limits.retry_after_ms,
            })),
            Some(Admission::Redelivery { outcome, .. }) => {
                session.clear_busy(&event.client_event_id);
                let result = (admission.redeliver)(session.acting, &event, &outcome)?;
                Ok(Some(session.checked_outcome(target, result)))
            }
            Some(Admission::InFlight { ingress }) => {
                if self.full(state, wire_size) {
                    return Ok(Some(Outcome::Busy {
                        retry_after_ms: self.limits.retry_after_ms,
                    }));
                }
                session.clear_busy(&event.client_event_id);
                state.waiters.entry(ingress).or_default().push(Request {
                    session: session.clone(),
                    message: event.client_event_id,
                    size: wire_size,
                });
                state.waiter_count += 1;
                state.queued_bytes += wire_size;
                Ok(None)
            }
            Some(Admission::Refused(AdmissionRefusal::OutsideRetryWindow)) => {
                Ok(Some(rejected(ReasonClass::Expired)))
            }
            Some(Admission::New(entry)) => {
                let input = (admission.prepare)(session.acting, &event).map_err(Reason::new);
                let input = match input {
                    Ok(input) => input,
                    Err(reason) => {
                        admission.events.release(&entry);
                        return Ok(Some(Outcome::Rejected { reason }));
                    }
                };
                let mut request =
                    AdmittedRequest::new(session.acting, event, entry, admitted_at_ms, input)?;
                if let Some((authority, _)) = session.delivery.get()
                    && let Some(proof) = authority.invocation_proof(&request.message)
                {
                    request.byte_len = request.byte_len.saturating_add(
                        commonfabric_core_store::log::LoggedSignature::CARRIED_BYTES,
                    );
                    request.signer = Some(Box::new(proof.key));
                    request.signature = Some(proof.signature);
                }
                let size = wire_size.saturating_add(request.byte_len());
                if let Some(outcome) = self.admission_refusal(state, session, &request, size) {
                    state
                        .admission
                        .as_mut()
                        .expect("active admission")
                        .events
                        .release(&request.entry);
                    return Ok(Some(outcome));
                }
                let admission = state.admission.as_mut().expect("active admission");
                if let Some(scan) = scan
                    && let Err(error) = scan.reserve(&mut admission.events, &mut request)
                {
                    admission.events.release(&request.entry);
                    return Err(error);
                }
                admission.last_time = admitted_at_ms;
                session.clear_busy(&request.message.client_event_id);
                state.queued_bytes += size;
                state.pending.push_back(Pending::Event(Request {
                    session: session.clone(),
                    message: Box::new(request),
                    size,
                }));
                self.wake.notify_one();
                Ok(None)
            }
        }
    }

    fn admission_refusal(
        &self,
        state: &mut State,
        session: &Session,
        request: &AdmittedRequest,
        size: usize,
    ) -> Option<Outcome> {
        if request.byte_len() > self.limits.batch_bytes()
            || request.fuel() > self.limits.max_batch_fuel
        {
            return Some(rejected(ReasonClass::Budget));
        }
        let retry_after_ms =
            if session.depends_on_busy(&request.message.dependencies) || self.full(state, size) {
                self.limits.retry_after_ms
            } else if !self.reserve_rate(
                state,
                session.acting.principal,
                request.target.instance,
                Instant::now(),
            ) {
                self.limits.retry_after_ms.max(1_000)
            } else {
                return None;
            };
        Some(Outcome::Busy { retry_after_ms })
    }

    fn full(&self, state: &State, size: usize) -> bool {
        state.pending.len() + state.waiter_count >= self.limits.max_queued_requests
            || size > self.limits.max_queue_bytes - state.queued_bytes
    }

    fn reserve_rate(
        &self,
        state: &mut State,
        principal: PrincipalId,
        instance: [u8; 32],
        now: Instant,
    ) -> bool {
        let second = now.duration_since(self.origin).as_secs();
        if state.rate_second != second {
            state.rates.clear();
            state.rate_second = second;
        }
        let key = (principal, instance);
        if state.rates.len() == self.limits.max_rate_buckets && !state.rates.contains_key(&key) {
            return false;
        }
        let count = state.rates.entry(key).or_default();
        if *count >= self.limits.events_per_principal_instance_per_second {
            return false;
        }
        *count += 1;
        true
    }

    pub(crate) fn source_changed(&self, id: SessionId) {
        let mut state = self.state.lock().expect("queue lock");
        if state.sessions.contains_key(&id) {
            state.refresh.insert(id);
        }
    }

    pub(crate) fn take_step(&self) -> Option<Step> {
        self.take(&mut self.state.lock().unwrap())
            .map(|(turn, reserve)| Step(turn, reserve))
    }

    fn next(&self) -> (Turn, bool) {
        let mut state = self.state.lock().expect("queue lock");
        loop {
            if let Some(turn) = self.take(&mut state) {
                return turn;
            }
            state = self.wake.wait(state).expect("queue lock");
        }
    }

    fn take(&self, state: &mut State) -> Option<(Turn, bool)> {
        // A zero bound marks a block transferred to the directory. Reads
        // can drain the queue before the next writer refreshes admission.
        let events = &state.admission.as_ref().expect("active admission").events;
        let reserve = !state.stopping && events.ingress_bound() != 0 && events.needs_ingress();
        let turn = match state.pending.front() {
            _ if !state.closed.is_empty() => Turn::Closed(std::mem::take(&mut state.closed)),
            Some(Pending::Event(_)) => self.next_batch(state),
            Some(Pending::Pattern(..)) => {
                let Some(Pending::Pattern(command, size)) = state.pending.pop_front() else {
                    unreachable!()
                };
                state.queued_bytes -= size;
                Turn::Pattern(command)
            }
            Some(Pending::View(..)) => {
                let Some(Pending::View(request, mode)) = state.pending.pop_front() else {
                    unreachable!()
                };
                state.queued_bytes -= request.size;
                Turn::View(request, mode)
            }
            None if state.stopping => Turn::Stop,
            None if !state.refresh.is_empty() => {
                Turn::SourceChanged(state.refresh.pop_first().unwrap())
            }
            None if reserve => Turn::ReserveIngress,
            None => return None,
        };
        Some((turn, reserve))
    }

    fn next_batch(&self, state: &mut State) -> Turn {
        let mut bytes_left = self.limits.batch_bytes();
        let mut fuel_left = self.limits.max_batch_fuel;
        let mut events = Vec::new();
        let mut sessions = Vec::new();
        while let Some(Pending::Event(request)) = state.pending.front() {
            let bytes = request.message.byte_len();
            let fuel = request.message.fuel();
            if events.len() == self.limits.max_batch_events
                || bytes > bytes_left
                || fuel > fuel_left
            {
                break;
            }
            bytes_left -= bytes;
            fuel_left -= fuel;
            let Some(Pending::Event(request)) = state.pending.pop_front() else {
                unreachable!()
            };
            state.queued_bytes -= request.size;
            sessions.push(request.session);
            let admission = state.admission.as_ref().expect("active admission");
            // A firing must follow every ingress of the batch that records it.
            let last =
                request.message.scan.is_some() || (admission.ends_batch)(&request.message.message);
            events.push(*request.message);
            if last {
                break;
            }
        }
        let work = state
            .admission
            .as_ref()
            .expect("active admission")
            .events
            .take_work();
        Turn::Events(Arc::new(EventBatch { sessions, events }), work)
    }

    fn complete(&self, event: &AdmittedRequest, outcome: &Outcome) {
        let mut state = self.state.lock().expect("queue lock");
        state
            .admission
            .as_mut()
            .expect("active admission")
            .events
            .release(&event.entry);
        let Some(waiters) = state.waiters.remove(&event.entry.ingress()) else {
            return;
        };
        state.waiter_count -= waiters.len();
        state.queued_bytes -= waiters.iter().map(|request| request.size).sum::<usize>();
        drop(state);
        for request in waiters {
            let checked = request
                .session
                .checked_outcome(event.target, outcome.clone());
            send_outcome(&request.session, request.message, checked);
        }
    }

    pub(crate) fn stop(&self) {
        self.state.lock().expect("queue lock").stopping = true;
        self.wake.notify_one();
    }
}

pub(crate) fn rejected(class: ReasonClass) -> Outcome {
    Outcome::Rejected {
        reason: Reason::new(class),
    }
}

#[cfg(test)]
#[path = "../tests/worker/batching.rs"]
mod batching;
