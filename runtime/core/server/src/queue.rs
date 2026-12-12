//! Bounded admission and durable sequencing on one worker per space.

mod worker;

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, mpsc as thread_channel},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use commonfabric_core_store::events::PrincipalId;
use serde::{Deserialize, Serialize};
use tokio::sync::{Semaphore, mpsc};

use crate::{
    HostResult,
    protocol::{
        ClientMessage, EventOutcome, FrameMessage, Identifier, MAX_FRAME_BYTES, Outcome, Refusal,
        RefusalMessage, ServerMessage,
    },
    session::{ActingSession, Outbound, Session, SessionId},
};

pub use worker::{
    AdmittedRequest, BatchDelivery, CoreRead, FrameDelivery, SpaceCore, SpaceResources, ViewReply,
};

/// Limits for the queue, network sessions, and each sequencing turn.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub max_batch_events: usize,
    pub max_batch_bytes: usize,
    pub max_sequencer_bytes: usize,
    pub max_queued_requests: usize,
    pub max_queue_bytes: usize,
    pub max_sessions: usize,
    pub max_subscriptions_per_session: usize,
    pub max_outbound_messages: usize,
    pub max_outbound_bytes: usize,
    pub events_per_principal_instance_per_second: usize,
    pub max_rate_held_per_principal_instance: usize,
    pub max_rate_buckets: usize,
    pub max_busy_ids_per_session: usize,
    pub retry_after_ms: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_batch_events: 100,
            max_batch_bytes: MAX_FRAME_BYTES,
            max_sequencer_bytes: MAX_FRAME_BYTES,
            max_queued_requests: 1_024,
            max_queue_bytes: 4 * MAX_FRAME_BYTES,
            max_sessions: 64,
            max_subscriptions_per_session: 64,
            max_outbound_messages: 256,
            max_outbound_bytes: 2 * MAX_FRAME_BYTES,
            events_per_principal_instance_per_second: 100,
            max_rate_held_per_principal_instance: 16,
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
        config.validate()?;
        let queue = Arc::new(Queue {
            id: config.id.clone(),
            limits: config.limits.clone(),
            slots: Arc::new(Semaphore::new(config.limits.max_sessions)),
            origin: Instant::now(),
            state: Mutex::default(),
            wake: Condvar::new(),
        });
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
    fn validate(&self) -> HostResult<()> {
        let l = &self.limits;
        if self.id.is_empty()
            || self.id.len() > 4_096
            || [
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
            || l.max_batch_events > 65_536
            || [
                l.max_sessions,
                l.max_outbound_messages,
                l.max_outbound_bytes,
            ]
            .into_iter()
            .any(|value| value > Semaphore::MAX_PERMITS)
        {
            return Err("Invalid space identifier or queue limits".into());
        }
        Ok(())
    }
}

pub(crate) struct Queue {
    pub id: Identifier,
    limits: Limits,
    slots: Arc<Semaphore>,
    origin: Instant,
    state: Mutex<State>,
    wake: Condvar,
}

#[derive(Default)]
struct State {
    pending: VecDeque<Request>,
    queued_bytes: usize,
    sessions: HashMap<SessionId, Arc<Session>>,
    closed: Vec<Arc<Session>>,
    next_session: u64,
    stopping: bool,
    done: bool,
    rates: HashMap<(PrincipalId, Identifier), Rate>,
    rate_second: u64,
}

#[derive(Default)]
struct Rate {
    current: usize,
    next: usize,
}

struct Request {
    session: Arc<Session>,
    message: ClientMessage,
    size: usize,
    eligible: Instant,
}

enum Turn {
    Requests(Vec<Request>),
    Closed(Vec<Arc<Session>>),
    Stop,
}

struct CloseOnExit<'a>(&'a Queue);

impl Drop for CloseOnExit<'_> {
    fn drop(&mut self) {
        let mut state = self.0.state.lock().expect("queue lock");
        state.done = true;
        for session in state.sessions.values() {
            session.finished.cancel();
        }
        state.sessions.clear();
        state.pending.clear();
        state.closed.clear();
    }
}

impl Queue {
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

    pub fn is_ready(&self) -> bool {
        let state = self.state.lock().expect("queue lock");
        !state.stopping && !state.done
    }

    pub fn request(&self, session: &Arc<Session>, message: ClientMessage, size: usize) {
        let mut state = self.state.lock().expect("queue lock");
        if state.done
            || state.stopping
            || session.closed.is_cancelled()
            || session.finished.is_cancelled()
        {
            return;
        }
        let full = state.pending.len() >= self.limits.max_queued_requests
            || size > self.limits.max_queue_bytes - state.queued_bytes;
        let now = Instant::now();
        let mut eligible = now;
        if let ClientMessage::Event(event) = &message {
            let mut busy = session.busy.lock().expect("busy event lock");
            let refused_request = size > self.limits.max_batch_bytes || event.space != self.id;
            let blocked = event.dependencies.iter().any(|id| busy.contains(id));
            let ready = (!full && !refused_request && !blocked)
                .then(|| {
                    self.reserve_rate(&mut state, session.acting.principal, &event.instance, now)
                })
                .flatten();
            let Some(ready) = ready else {
                let mut reconnect = false;
                let kind = if refused_request {
                    refused()
                } else {
                    if busy.len() >= self.limits.max_busy_ids_per_session {
                        reconnect = !busy.contains(&event.client_event_id);
                    } else {
                        busy.insert(event.client_event_id.clone());
                    }
                    Outcome::Busy {
                        retry_after_ms: if blocked || full {
                            self.limits.retry_after_ms
                        } else {
                            self.limits.retry_after_ms.max(1_000)
                        },
                    }
                };
                drop(state);
                session.send(ServerMessage::Frame(FrameMessage {
                    outcomes: vec![EventOutcome {
                        client_event_id: event.client_event_id.clone(),
                        kind,
                    }],
                    ..FrameMessage::default()
                }));
                if reconnect {
                    session.finished.cancel();
                }
                return;
            };
            busy.remove(&event.client_event_id);
            eligible = ready;
        } else if full {
            drop(state);
            let (sub_id, request_id) = match message {
                ClientMessage::Subscribe(m) => (m.sub_id, m.request_id),
                ClientMessage::Window(m) => (m.sub_id, m.request_id),
                ClientMessage::Unsubscribe(_) => {
                    session.closed.cancel();
                    return;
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
            return;
        }
        state.queued_bytes += size;
        state.pending.push_back(Request {
            session: session.clone(),
            message,
            size,
            eligible,
        });
        self.wake.notify_one();
    }

    fn reserve_rate(
        &self,
        state: &mut State,
        principal: PrincipalId,
        instance: &[u8],
        now: Instant,
    ) -> Option<Instant> {
        let second = now.duration_since(self.origin).as_secs();
        if state.rate_second != second {
            let consecutive = second - state.rate_second == 1;
            state.rates.retain(|_, rate| {
                rate.current = if consecutive { rate.next } else { 0 };
                rate.next = 0;
                rate.current > 0
            });
            state.rate_second = second;
        }
        let key = (principal, instance.to_vec());
        if state.rates.len() == self.limits.max_rate_buckets && !state.rates.contains_key(&key) {
            return None;
        }
        let rate = state.rates.entry(key).or_default();
        if rate.current < self.limits.events_per_principal_instance_per_second {
            rate.current += 1;
            Some(now)
        } else if rate.next
            < self
                .limits
                .max_rate_held_per_principal_instance
                .min(self.limits.events_per_principal_instance_per_second)
        {
            rate.next += 1;
            Some(self.origin + Duration::from_secs(second + 1))
        } else {
            None
        }
    }

    fn next(&self) -> Turn {
        let mut state = self.state.lock().expect("queue lock");
        loop {
            if !state.closed.is_empty() {
                return Turn::Closed(std::mem::take(&mut state.closed));
            }
            let Some(front) = state.pending.front() else {
                if state.stopping {
                    return Turn::Stop;
                }
                state = self.wake.wait(state).expect("queue lock");
                continue;
            };
            let now = Instant::now();
            if front.eligible > now {
                let wait = front.eligible - now;
                (state, _) = self.wake.wait_timeout(state, wait).expect("queue lock");
                continue;
            }
            let mut bytes = 0;
            let count = if matches!(front.message, ClientMessage::Event(_)) {
                state
                    .pending
                    .iter()
                    .take(self.limits.max_batch_events)
                    .take_while(|request| {
                        bytes += request.size;
                        request.eligible <= now
                            && bytes <= self.limits.max_batch_bytes
                            && matches!(request.message, ClientMessage::Event(_))
                    })
                    .count()
            } else {
                1
            };
            let requests: Vec<_> = state.pending.drain(..count).collect();
            state.queued_bytes -= requests.iter().map(|request| request.size).sum::<usize>();
            return Turn::Requests(requests);
        }
    }

    pub(crate) fn stop(&self) {
        self.state.lock().expect("queue lock").stopping = true;
        self.wake.notify_one();
    }
}

fn refused() -> Outcome {
    Outcome::Refused {
        reason: "Refused".encode_utf16().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserves_rate_capacity_per_principal_and_instance_and_bounds_held_work() {
        let origin = Instant::now();
        let queue = Queue {
            id: vec![1],
            limits: Limits {
                events_per_principal_instance_per_second: 2,
                max_rate_held_per_principal_instance: 1,
                ..Limits::default()
            },
            slots: Arc::new(Semaphore::new(1)),
            origin,
            state: Mutex::default(),
            wake: Condvar::new(),
        };
        let mut state = State::default();
        let a = PrincipalId([1; 32]);
        let b = PrincipalId([2; 32]);
        let next = origin + Duration::from_secs(1);
        assert_eq!(
            queue.reserve_rate(&mut state, a, &[1], origin),
            Some(origin)
        );
        assert_eq!(
            queue.reserve_rate(&mut state, a, &[1], origin),
            Some(origin)
        );
        assert_eq!(queue.reserve_rate(&mut state, a, &[1], origin), Some(next));
        assert_eq!(queue.reserve_rate(&mut state, a, &[1], origin), None);
        assert_eq!(
            queue.reserve_rate(&mut state, b, &[1], origin),
            Some(origin)
        );
        assert_eq!(
            queue.reserve_rate(&mut state, a, &[2], origin),
            Some(origin)
        );
        assert_eq!(queue.reserve_rate(&mut state, a, &[1], next), Some(next));
        assert_eq!(
            queue.reserve_rate(&mut state, a, &[1], next),
            Some(next + Duration::from_secs(1))
        );
    }
}
