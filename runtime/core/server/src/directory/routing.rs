//! The directory writer serializes admission, commit and publication. Outbound
//! queues preserve that order across sockets, including a principal's own event.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
};

use commonfabric_core_abi::{
    outcome_query::Settled,
    resolve::ResolvedMessage,
    space::{CreateResult, Created, Nonce, reviewed_verb},
};
use commonfabric_core_exec::space_instance::{ReviewError, Session};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

use super::{
    Directory, SpaceId,
    create::Live,
    views::{self, Demand},
};
use crate::{
    HostResult,
    exec_core::Retry,
    http::socket::Request,
    lifecycle::now,
    protocol::{
        ClientMessage, Dictionaries, EventOutcome, FirstMessage, FrameMessage, ServerMessage,
        SubscriptionDelta, with_generation,
    },
    queue::Limits,
};

pub(crate) type DeliveryQueue = mpsc::Receiver<(Vec<u8>, OwnedSemaphorePermit)>;

pub(crate) struct Peer {
    id: SpaceId,
    pub session: Session,
    pub closed: CancellationToken,
    output: mpsc::Sender<(Vec<u8>, OwnedSemaphorePermit)>,
    capacity: Arc<Semaphore>,
    subs: Mutex<BTreeMap<u32, Vec<u8>>>,
}

impl Peer {
    pub fn channel(id: SpaceId, session: Session) -> (Arc<Self>, DeliveryQueue) {
        let (output, receiver) = mpsc::channel(Limits::default().max_outbound_messages);
        (
            Arc::new(Self {
                id,
                session,
                output,
                capacity: Arc::new(Semaphore::new(Limits::default().max_outbound_bytes)),
                closed: CancellationToken::new(),
                subs: Mutex::default(),
            }),
            receiver,
        )
    }

    fn send(&self, bytes: Vec<u8>) {
        let Ok(permit) = self
            .capacity
            .clone()
            .try_acquire_many_owned(bytes.len() as u32)
        else {
            self.closed.cancel();
            return;
        };
        if self.output.try_send((bytes, permit)).is_err() {
            self.closed.cancel();
        }
    }

    fn refuse(&self, request: &Request) {
        let denial = match request {
            Request::View(ClientMessage::Subscribe(m), _) => Some((m.sub_id, m.request_id)),
            Request::View(ClientMessage::Window(m), _) => Some((m.sub_id, m.request_id)),
            _ => None,
        };
        if let Some((sub_id, request_id)) = denial {
            self.send(
                ServerMessage::Refusal(crate::protocol::RefusalMessage {
                    seq: 1,
                    sub_id,
                    request_id,
                    reason: crate::protocol::Refusal::NotFound,
                })
                .encode()
                .expect("bounded subscription refusal"),
            );
        } else if let Some(bytes) = request.refused() {
            self.send(bytes);
        }
    }
}

pub(super) struct Subscriber {
    peer: Weak<Peer>,
    demands: BTreeMap<u32, Demand>,
}

fn frame() -> FrameMessage {
    FrameMessage {
        seq: 1,
        dictionaries: Dictionaries {
            plans: vec![0; 4],
            ..Default::default()
        },
        ..Default::default()
    }
}

impl Directory {
    pub(crate) fn dispatch(&mut self, peer: &Arc<Peer>, request: Request) -> HostResult<()> {
        if self.fenced {
            return Err("Directory needs recovery".into());
        }
        let actor = peer.session.principal;
        if let Request::Create(m) = &request {
            let result = if peer.session.acts_for {
                CreateResult::Refused
            } else {
                self.create(actor, &m.genesis)
                    .unwrap_or(CreateResult::Busy {
                        retry_after_ms: 1000,
                    })
            };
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
        let id = request
            .space(&peer.subs.lock().expect("session subscriptions"))
            .and_then(|bytes| SpaceId::try_from(bytes).ok());
        let Some(id) = id else {
            peer.refuse(&request);
            return Ok(());
        };
        let path = self.data(id);
        let Some(live) = self.live.get_mut(&id) else {
            peer.refuse(&request);
            return Ok(());
        };
        let Some(access) = live.core.role(actor) else {
            peer.refuse(&request);
            return Ok(());
        };
        let response = match &request {
            Request::Review(m) if access.is_owner() && !peer.session.acts_for => {
                let verb = reviewed_verb(m.verb_id).ok_or("Invalid reviewed verb")?;
                let issued = now() as i64;
                match live.core.reviews().issue_nonce(
                    id,
                    verb,
                    actor,
                    peer.session.acts_for,
                    issued,
                    60_000,
                ) {
                    Ok(n) => {
                        super::review::record(&path, actor, verb, issued, n)?;
                        Nonce {
                            seq: 1,
                            request_id: m.request_id,
                            nonce: n.nonce,
                            expires_at_ms: n.expires_at_ms as u64,
                        }
                        .encode()
                    }
                    Err(ReviewError::Refused(_)) => None,
                    Err(ReviewError::Store(e)) => return Err(e.into()),
                }
            }
            Request::Resolve(m, Some(address)) => {
                live.resolve(access, address).and_then(|result| {
                    ResolvedMessage {
                        seq: 1,
                        request_id: m.request_id,
                        result,
                    }
                    .encode()
                })
            }
            Request::Describe(m) if m.instance == live.instance => {
                views::describe(m.request_id, access).encode()
            }
            Request::View(ClientMessage::Subscribe(m), options)
                if m.instance == live.instance && (access.can_read() || options.once) =>
            {
                let mut subs = peer.subs.lock().expect("session subscriptions");
                if subs.contains_key(&m.sub_id)
                    || subs.len() >= Limits::default().max_subscriptions_per_session
                {
                    None
                } else if let Some(mut demand) = Demand::new(m, options) {
                    let mut dictionaries = frame().dictionaries;
                    let Some(rows) =
                        demand.release(live, actor, m.sub_id, &mut dictionaries, false)
                    else {
                        peer.refuse(&request);
                        return Ok(());
                    };
                    let first = ServerMessage::First(FirstMessage {
                        seq: 1,
                        sub_id: m.sub_id,
                        request_id: m.request_id,
                        positions: live.positions(),
                        dictionaries,
                        rows,
                        support_rows: vec![],
                        changes: None,
                    });
                    let bytes = with_generation(first.encode()?, live.generation)?;
                    if !options.once {
                        subs.insert(m.sub_id, id.to_vec());
                        live.subscribers.retain(|_, s| s.peer.strong_count() != 0);
                        live.subscribers
                            .entry(peer.id)
                            .or_insert_with(|| Subscriber {
                                peer: Arc::downgrade(peer),
                                demands: BTreeMap::new(),
                            })
                            .demands
                            .insert(m.sub_id, demand);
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
                let delta = subscriber.demands.get_mut(&m.sub_id).and_then(|d| {
                    let old = std::mem::replace(&mut d.window, m.window.clone());
                    let bytes = d.release(live, actor, m.sub_id, &mut batch.dictionaries, true);
                    if bytes.is_none() {
                        d.window = old;
                    }
                    bytes
                });
                live.subscribers.insert(peer.id, subscriber);
                if let Some(delta) = delta {
                    batch.deltas.push(SubscriptionDelta {
                        sub_id: m.sub_id,
                        request_id: Some(m.request_id),
                        positions: live.positions(),
                        delta,
                    });
                    Some(batch.encode_batch(live.generation, &[])?)
                } else {
                    None
                }
            }
            Request::View(ClientMessage::Unsubscribe(m), _) => {
                peer.subs
                    .lock()
                    .expect("session subscriptions")
                    .remove(&m.sub_id);
                if let Some(s) = live.subscribers.get_mut(&peer.id) {
                    s.demands.remove(&m.sub_id);
                    if s.demands.is_empty() {
                        live.subscribers.remove(&peer.id);
                    }
                }
                return Ok(());
            }
            Request::View(ClientMessage::Event(m), _) if m.instance == live.instance => {
                let previous = live.position;
                let result = match live.settle(&path, peer.session, m) {
                    Ok(result) => result,
                    Err(error) => {
                        self.fenced = true;
                        for subscriber in live.subscribers.values() {
                            if let Some(peer) = subscriber.peer.upgrade() {
                                peer.closed.cancel();
                            }
                        }
                        return Err(error);
                    }
                };
                let changed = live.position > previous;
                let event = EventOutcome {
                    client_event_id: m.client_event_id.clone(),
                    kind: result,
                };
                live.publish(peer, event, changed || live.core.deleted())?;
                if live.core.deleted() {
                    self.delete(id)?;
                }
                return Ok(());
            }
            Request::Outcome(m) => {
                let key = Retry {
                    principal: actor.0,
                    target: m.target,
                    event: m.client_event_id,
                };
                let state = live.lookup(&path, key)?;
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
            peer.send(bytes);
        } else {
            peer.refuse(&request);
        }
        Ok(())
    }
}

impl Live {
    fn publish(&mut self, caller: &Peer, event: EventOutcome, changed: bool) -> HostResult<()> {
        let mut reply = Some(event);
        if changed {
            let mut subscribers = std::mem::take(&mut self.subscribers);
            subscribers.retain(|&id, subscriber| {
                let Some(peer) = subscriber.peer.upgrade() else {
                    return false;
                };
                let mut batch = frame();
                let mut ended = Vec::new();
                let mut subs = peer.subs.lock().expect("session subscriptions");
                subscriber.demands.retain(|&sub, demand| {
                    if let Some(delta) = demand.release(
                        self,
                        peer.session.principal,
                        sub,
                        &mut batch.dictionaries,
                        true,
                    ) {
                        batch.deltas.push(SubscriptionDelta {
                            sub_id: sub,
                            request_id: None,
                            positions: self.positions(),
                            delta,
                        });
                        true
                    } else {
                        ended.push((sub, demand.request));
                        subs.remove(&sub);
                        false
                    }
                });
                if id == caller.id {
                    batch.outcomes.extend(reply.take());
                }
                match batch.encode_batch(self.generation, &ended) {
                    Ok(bytes) => peer.send(bytes),
                    Err(_) => peer.closed.cancel(),
                }
                !subscriber.demands.is_empty()
            });
            self.subscribers = subscribers;
        }
        if let Some(event) = reply {
            let mut batch = frame();
            batch.outcomes.push(event);
            caller.send(batch.encode_batch(self.generation, &[])?);
        }
        Ok(())
    }
}
