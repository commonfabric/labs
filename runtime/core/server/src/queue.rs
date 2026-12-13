//! Bounded admission and durable sequencing for authenticated sessions.

mod admission;
mod worker;
pub(crate) use worker::{Running, journal};

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc as thread_channel,
    },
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
    protocol::{
        ClientMessage, EventMessage, Identifier, MAX_FRAME_BYTES, MAX_IDENTIFIER_BYTES, Outcome,
        Reason, ReasonClass, Refusal, RefusalMessage, ServerMessage,
    },
    session::{ActingSession, Outbound, Session, SessionId},
    source::{PatternCommand, SaveError},
};

use admission::{AdmissionState, event_target, send_outcome};
pub use admission::{AdmittedRequest, EventInput, EventPreparer};
pub use worker::{BatchDelivery, CoreRead, FrameDelivery, SpaceCore, SpaceResources, ViewReply};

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

impl Limits {
    fn batch_bytes(&self) -> usize {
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
            max_subscriptions_per_session: 64,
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
    pub(crate) database: PathBuf,
    worker: Option<JoinHandle<HostResult<()>>>,
}

impl Space {
    /// Opens the space on its worker, returning only when it is ready.
    pub fn start(config: SpaceConfig, core: impl SpaceCore + Send + 'static) -> HostResult<Self> {
        let queue = config.queue(false)?;
        let (ready, startup) = thread_channel::sync_channel(1);
        let worker = thread::Builder::new().name("row-space".into()).spawn({
            let queue = queue.clone();
            move || {
                let _finish = CloseOnExit(&queue);
                worker::run(config, core, &queue, ready)
            }
        })?;
        match startup.recv()? {
            Ok(database) => Ok(Self {
                queue,
                database,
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
            connected: AtomicBool::new(false),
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
    connected: AtomicBool,
    pub id: Identifier,
    limits: Limits,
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

enum Pending {
    Pattern(PatternCommand, usize),
    Rule(Box<AdmittedRequest>),
    Event(Request<Box<AdmittedRequest>>),
    View(Request<ClientMessage>),
}

enum Turn {
    Pattern(PatternCommand),
    Rule(Box<AdmittedRequest>),
    Events(Vec<(Arc<Session>, AdmittedRequest)>, Work),
    View(Request<ClientMessage>),
    Closed(Vec<Arc<Session>>),
    SourceChanged(SessionId),
    ReserveIngress,
    Stop,
}

/// A fixed prefix of a browser queue, including any ingress reservation.
pub(crate) struct Step(Turn, bool);

impl Step {
    pub(crate) fn needs_sync(&self) -> bool {
        self.1
            || matches!(
                self.0,
                Turn::Events(..)
                    | Turn::Rule(_)
                    | Turn::Pattern(PatternCommand::Install { .. })
                    | Turn::View(Request {
                        message: ClientMessage::DesignateRoot { .. },
                        ..
                    })
            )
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
    ) -> Option<(Arc<Session>, mpsc::Receiver<Outbound>)> {
        let mut state = self.state.lock().expect("queue lock");
        if state.stopping || state.done {
            return None;
        }
        let slot = self.slots.clone().try_acquire_owned().ok()?;
        state.next_session = state.next_session.checked_add(1)?;
        let id = SessionId(state.next_session);
        let (session, output) = Session::new(
            ActingSession { id, principal },
            self.limits.max_outbound_messages,
            self.limits.max_outbound_bytes,
            slot,
        );
        state.sessions.insert(id, session.clone());
        self.connected.store(true, Ordering::Release);
        Some((session, output))
    }

    pub fn disconnect(&self, session: &Session) {
        session.closed.cancel();
        let mut state = self.state.lock().expect("queue lock");
        if let Some(closed) = state.sessions.remove(&session.acting.id) {
            state.closed.push(closed);
            self.connected
                .store(!state.sessions.is_empty(), Ordering::Release);
        }
        self.wake.notify_one();
    }

    pub fn is_ready(&self) -> bool {
        let state = self.state.lock().expect("queue lock");
        !state.stopping && !state.done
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
            let outcome = self.event(&mut state, &session, event, size)?;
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
        state.pending.push_back(Pending::View(Request {
            session,
            message,
            size,
        }));
        self.wake.notify_one();
        Ok(())
    }

    fn event(
        &self,
        state: &mut State,
        session: &Arc<Session>,
        event: EventMessage,
        wire_size: usize,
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
                Ok(Some((admission.redeliver)(
                    session.acting,
                    &event,
                    &outcome,
                )?))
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
                let input = match (admission.prepare)(session.acting, &event) {
                    Ok(input) => input,
                    Err(class) => {
                        admission.events.release(&entry);
                        return Ok(Some(rejected(class)));
                    }
                };
                let request =
                    AdmittedRequest::new(session.acting, event, entry, admitted_at_ms, input)?;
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
                state
                    .admission
                    .as_mut()
                    .expect("active admission")
                    .last_time = admitted_at_ms;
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

    /// Enqueues a verified clock transition in admission order. The reserved
    /// session number has no socket or outbound delivery.
    pub(crate) fn schedule(&self, rule: &commonfabric_core_exec::rules::Rule) -> HostResult<bool> {
        let commonfabric_core_exec::rules::Trigger::Schedule { due_ms } = rule.trigger else {
            return Err("Expected a clock trigger".into());
        };
        let mut key = b"rule\0clock".to_vec();
        key.extend(rule.target.instance);
        key.extend(rule.id.to_be_bytes());
        key.extend(due_ms.to_be_bytes());
        let session = ActingSession {
            id: SessionId(0),
            principal: PrincipalId(rule.principal),
        };
        let message = EventMessage {
            client_event_id: key,
            space: self.id.clone(),
            instance: rule.target.instance.to_vec(),
            plan: Some(rule.plan),
            handler: rule.target.handler,
            created_at_ms: 0.0,
            owning_row: None,
            arguments: vec![],
            session_values: vec![],
            dependencies: vec![],
            evidence: None,
        };
        let mut state = self.state.lock().unwrap();
        let admission = state.admission.as_mut().ok_or("Space closed")?;
        let now = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs(),
        )?
        .saturating_mul(1000)
        .max(admission.last_time);
        let entry = match admission.events.admit(
            session.principal,
            rule.target,
            Some(message.client_event_id.clone()),
            now,
            now,
        )? {
            Some(Admission::New(entry)) => entry,
            Some(Admission::Redelivery { .. } | Admission::InFlight { .. }) => return Ok(true),
            None => return Ok(false),
            _ => return Err("Rule admission failed".into()),
        };
        let mut request = AdmittedRequest::new(
            session,
            message,
            entry,
            now,
            EventInput {
                plan_hash: rule.plan,
                arguments: vec![],
                fuel: rule.cost.fuel.try_into()?,
            },
        )?;
        request.rule = Some(commonfabric_core_ir::plan::RuleId(rule.id));
        if request.byte_len() > self.limits.batch_bytes()
            || request.fuel() > self.limits.max_batch_fuel
            || request.byte_len() > self.limits.max_queue_bytes
        {
            return Err("Rule exceeds configured limits".into());
        }
        if self.full(&state, request.byte_len()) {
            state
                .admission
                .as_mut()
                .unwrap()
                .events
                .release(&request.entry);
            return Ok(false);
        }
        state.admission.as_mut().unwrap().last_time = now;
        state.queued_bytes += request.byte_len();
        state.pending.push_back(Pending::Rule(Box::new(request)));
        Ok(true)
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
        let reserve = !state.stopping
            && state
                .admission
                .as_ref()
                .expect("active admission")
                .events
                .needs_ingress();
        let turn = match state.pending.front() {
            _ if !state.closed.is_empty() => Turn::Closed(std::mem::take(&mut state.closed)),
            Some(Pending::Event(_)) => self.next_batch(state),
            Some(Pending::Rule(_)) => {
                let Some(Pending::Rule(request)) = state.pending.pop_front() else {
                    unreachable!()
                };
                state.queued_bytes -= request.byte_len();
                Turn::Rule(request)
            }
            Some(Pending::Pattern(..)) => {
                let Some(Pending::Pattern(command, size)) = state.pending.pop_front() else {
                    unreachable!()
                };
                state.queued_bytes -= size;
                Turn::Pattern(command)
            }
            Some(Pending::View(_)) => {
                let Some(Pending::View(request)) = state.pending.pop_front() else {
                    unreachable!()
                };
                state.queued_bytes -= request.size;
                Turn::View(request)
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

    /// Called under the scheduler lock, independently of SQLite retry lookups.
    pub(crate) fn idle(&self) -> bool {
        !self.connected.load(Ordering::Acquire)
    }

    fn next_batch(&self, state: &mut State) -> Turn {
        let mut bytes_left = self.limits.batch_bytes();
        let mut fuel_left = self.limits.max_batch_fuel;
        let mut requests = Vec::new();
        while let Some(Pending::Event(request)) = state.pending.front() {
            let bytes = request.message.byte_len();
            let fuel = request.message.fuel();
            if requests.len() == self.limits.max_batch_events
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
            requests.push((request.session, *request.message));
        }
        let work = state
            .admission
            .as_ref()
            .expect("active admission")
            .events
            .take_work();
        Turn::Events(requests, work)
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
            send_outcome(&request.session, request.message, outcome.clone());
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
