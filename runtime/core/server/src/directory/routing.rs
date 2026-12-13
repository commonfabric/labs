//! Each space writer serializes admission, commit and publication. Outbound
//! queues preserve that order across sockets, including a principal's own event.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
};

use crate::{compile::CompilePool, lifecycle::chain::Verified, protocol::call};
use commonfabric_core_abi::{
    administration::Options,
    outcome_query::Settled,
    resolve::ResolvedMessage,
    space::{CreateResult, Created, reviewed_verb},
};
use commonfabric_core_exec::space_instance::{BranchView, Role, SPACE_VERBS, Session, SpaceVerbId};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc};
use tokio_util::sync::CancellationToken;

use super::{
    SpaceId,
    create::{Live, Shared, SpaceSlot, Turn},
    views::{self, Demand},
};
use crate::{
    HostResult,
    exec_core::Retry,
    http::socket::Request,
    protocol::{
        ClientMessage, Dictionaries, EventOutcome, FirstMessage, FrameMessage, ServerMessage,
        SubscriptionDelta, with_generation,
    },
    queue::Limits,
};

pub(crate) type DeliveryQueue = mpsc::Receiver<(Vec<u8>, OwnedSemaphorePermit)>;

pub(crate) struct Peer {
    pub(super) id: SpaceId,
    pub session: Session,
    pub verified: Verified,
    registry: crate::lifecycle::Sessions,
    token: [u8; 32],
    pub closed: CancellationToken,
    output: mpsc::Sender<(Vec<u8>, OwnedSemaphorePermit)>,
    capacity: Arc<Semaphore>,
    subs: Mutex<BTreeMap<u32, Vec<u8>>>,
}

impl Peer {
    pub fn channel(
        id: SpaceId,
        session: Session,
        verified: Verified,
        registry: crate::lifecycle::Sessions,
        token: [u8; 32],
    ) -> (Arc<Self>, DeliveryQueue) {
        let (output, receiver) = mpsc::channel(Limits::default().max_outbound_messages);
        (
            Arc::new(Self {
                id,
                session,
                verified,
                registry,
                token,
                output,
                capacity: Arc::new(Semaphore::new(Limits::default().max_outbound_bytes)),
                closed: CancellationToken::new(),
                subs: Mutex::default(),
            }),
            receiver,
        )
    }

    pub(super) fn active(&self) -> bool {
        self.registry.principal(&self.token).is_some()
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

    pub(super) fn permits(&self, verb: SpaceVerbId) -> bool {
        let Some((name, _)) = SPACE_VERBS.iter().find(|(_, v)| *v == verb) else {
            return false;
        };
        self.verified.permits(views::LINEAGE.0, name)
            && (self.verified.owner_metadata() || matches!(verb, SpaceVerbId::Leave))
            && !(self.session.acts_for
                && matches!(
                    verb,
                    SpaceVerbId::Grant
                        | SpaceVerbId::Revoke
                        | SpaceVerbId::Delete
                        | SpaceVerbId::Leave
                        | SpaceVerbId::Recover
                        | SpaceVerbId::Invite
                        | SpaceVerbId::Withdraw
                        | SpaceVerbId::Redeem
                ))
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

impl Shared {
    /// Queue on the destination before consuming a blocking worker permit.
    pub(crate) async fn route(&self, peer: &Peer, request: &Request) -> Option<Turn> {
        let id = match request {
            Request::Create(m) => m.genesis.space_id,
            _ => request
                .space(&peer.subs.lock().expect("session subscriptions"))?
                .try_into()
                .ok()?,
        };
        self.turn(
            id,
            matches!(request, Request::Create(_)) && peer.verified.unrestricted(),
        )
        .await
    }

    pub(crate) fn dispatch(
        self: &Arc<Self>,
        turn: Option<Turn>,
        peer: &Arc<Peer>,
        request: Request,
        extensions: Options,
        compiler: &CompilePool,
    ) -> HostResult<()> {
        let actor = peer.session.principal;
        if let Request::Create(m) = &request {
            let result = if !peer.verified.unrestricted() {
                CreateResult::Refused
            } else {
                self.create(actor, &m.genesis, turn.ok_or("Missing reservation")?)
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
        let Some(mut turn) = turn else {
            peer.refuse(&request);
            return Ok(());
        };
        let id = turn.id;
        let slot = &mut turn.slot;
        if !peer.verified.covers(&id) {
            peer.refuse(&request);
            return Ok(());
        }
        slot.wake(self, id)?;
        let result = self.serve(slot, peer, request, extensions, compiler);
        slot.last_activity = std::time::Instant::now();
        if slot.live.as_ref().is_some_and(|l| l.application.pending) {
            self.deliver(turn);
        }
        result
    }

    // The dispatcher takes over the exclusive writer until all outstanding
    // attempts settle. Sweeps skip this slot while the turn is held.
    pub(super) fn deliver(self: &Arc<Self>, turn: Turn) {
        let shared = self.clone();
        tokio::spawn(async move {
            let permit = tokio::select! {
                biased;
                _ = shared.stop.cancelled() => return,
                permit = shared.deliveries.clone().acquire_owned() => permit.expect("delivery pool"),
            };
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                if let Err(error) = shared.drain(turn)
                    && !shared.stop.is_cancelled()
                {
                    eprintln!("Directory effect delivery failed: {error}");
                }
            });
        });
    }

    fn drain(&self, mut turn: Turn) -> HostResult<()> {
        turn.slot.wake(self, turn.id)?;
        while turn
            .slot
            .live
            .as_ref()
            .is_some_and(|l| l.application.pending)
        {
            turn.slot
                .update(|live| live.deliver(&self.policy, &self.effects, &self.stop))?;
        }
        Ok(())
    }

    fn serve(
        &self,
        slot: &mut SpaceSlot,
        peer: &Arc<Peer>,
        request: Request,
        extensions: Options,
        compiler: &CompilePool,
    ) -> HostResult<()> {
        let Some(live) = slot.live.as_mut() else {
            peer.refuse(&request);
            return Ok(());
        };
        let actor = peer.session.principal;
        live.application.effects = self.effects.clone();
        let id = live.core.space_id();
        let path = self.data(id);
        let branch = extensions.branch;
        let membership = peer.access(live);
        let invitation = matches!(&request,Request::View(ClientMessage::Subscribe(m),o) if m.instance == live.instance && m.view==5 && o.once)
            || matches!(&request,Request::View(ClientMessage::Event(m),_) if m.instance == live.instance && m.handler==SpaceVerbId::Redeem as u32);
        if peer.registry.principal(&peer.token).is_none()
            || membership.is_none() && !invitation
            || invitation
                && (branch.is_some() || peer.session.acts_for || !peer.verified.owner_metadata())
            || branch.is_some_and(|id| live.branch(peer, id).is_none())
        {
            peer.refuse(&request);
            return Ok(());
        }
        let access = membership.unwrap_or(Role::Sender);
        let response = match &request {
            Request::Review(m)
                if access.is_owner()
                    && reviewed_verb(m.verb_id).is_some_and(|v| peer.permits(v)) =>
            {
                super::review::issue(&mut live.core, peer.session, m)?
            }
            Request::Source(m) if access.is_owner() => {
                let (reply, changed) =
                    live.source_request(peer, m, &extensions, compiler, &path)?;
                if let Some(bytes) = reply {
                    peer.send(bytes);
                } else {
                    peer.refuse(&request);
                }
                if changed {
                    live.publish(peer, None, true, branch, Publication::Private)?;
                }
                return Ok(());
            }
            Request::Resolve(m, Some(address)) => live
                .resolve(access, address, peer, branch)
                .and_then(|result| {
                    ResolvedMessage {
                        seq: 1,
                        request_id: m.request_id,
                        result,
                    }
                    .encode()
                }),
            Request::Describe(m) if m.instance == live.instance => {
                let mut description = views::describe(m.request_id, access, peer);
                if let Some(merge) = description.exports.iter_mut().find(|e| e.name == "merge") {
                    merge.result = Some(super::admin::merge_result());
                }
                description.encode()
            }
            Request::Describe(m) => live
                .instance_plan(peer, m.instance, branch)
                .and_then(|p| p.describe(m, access, peer))
                .and_then(|d| d.encode()),
            Request::View(ClientMessage::Subscribe(m), options)
                if access.can_read() || options.once =>
            {
                // A socket dispatches one request at a time. Other writers can
                // only remove subscriptions while this projection runs.
                let available = {
                    let subs = peer.subs.lock().expect("session subscriptions");
                    !subs.contains_key(&m.sub_id)
                        && subs.len() < Limits::default().max_subscriptions_per_session
                };
                if !available {
                    None
                } else if let Some(mut demand) = Demand::new(live, peer, m, options, branch) {
                    let mut dictionaries = frame().dictionaries;
                    let Some(rows) = demand.release(live, peer, m.sub_id, &mut dictionaries, false)
                    else {
                        peer.refuse(&request);
                        return Ok(());
                    };
                    let first = ServerMessage::First(FirstMessage {
                        seq: 1,
                        sub_id: m.sub_id,
                        request_id: m.request_id,
                        positions: demand.positions(live.positions_for(peer, branch)),
                        dictionaries,
                        rows,
                        support_rows: vec![],
                        changes: None,
                    });
                    let bytes = with_generation(first.encode()?, live.generation)?;
                    if !options.once {
                        let activation = demand
                            .application
                            .as_ref()
                            .filter(|_| branch.is_none() && !self.effects.specs().is_empty())
                            .and_then(|read| read.activation(live, peer, &demand.parameters));
                        peer.subs
                            .lock()
                            .expect("session subscriptions")
                            .insert(m.sub_id, id.to_vec());
                        live.subscribers.retain(|_, s| s.peer.strong_count() != 0);
                        live.subscribers
                            .entry(peer.id)
                            .or_insert_with(|| Subscriber {
                                peer: Arc::downgrade(peer),
                                demands: BTreeMap::new(),
                            })
                            .demands
                            .insert(m.sub_id, demand);
                        if let Some(activation) = activation {
                            peer.send(bytes);
                            return slot.update(|live| {
                                live.activate(peer, m.sub_id, activation, &self.policy)
                            });
                        }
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
                let delta = subscriber.demands.get_mut(&m.sub_id).and_then(|d| {
                    let old = std::mem::replace(&mut d.window, m.window.clone());
                    let bytes = d.release(live, peer, m.sub_id, &mut batch.dictionaries, true);
                    if bytes.is_none() {
                        d.window = old;
                    }
                    bytes.map(|bytes| (bytes, d.positions(live.positions_for(peer, branch))))
                });
                live.subscribers.insert(peer.id, subscriber);
                if let Some((delta, positions)) = delta {
                    batch.deltas.push(SubscriptionDelta {
                        sub_id: m.sub_id,
                        request_id: Some(m.request_id),
                        positions,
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
                let Some(&(_, verb)) = SPACE_VERBS.iter().find(|(_, v)| *v as u32 == m.handler)
                else {
                    peer.refuse(&request);
                    return Ok(());
                };
                if !peer.permits(verb)
                    || access < views::required_role(verb)
                    || (peer.session.acts_for && m.evidence.is_some())
                {
                    if invitation {
                        peer.refuse(&request);
                    } else {
                        let reason = if peer.session.acts_for
                            && (m.evidence.is_some() || reviewed_verb(m.handler).is_some())
                        {
                            crate::protocol::ReasonClass::Evidence
                        } else {
                            crate::protocol::ReasonClass::Policy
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
                let previous = live.position;
                let result = match live.settle(&path, peer, m, branch, compiler) {
                    Ok(result) => result,
                    Err(error) => {
                        for subscriber in live.subscribers.values() {
                            if let Some(peer) = subscriber.peer.upgrade() {
                                peer.closed.cancel();
                            }
                        }
                        slot.fence();
                        return Err(error);
                    }
                };
                let committed = matches!(&result,crate::protocol::Outcome::Receipt(r) if matches!(r.disposition,crate::protocol::Disposition::Committed{..}));
                if invitation && !committed {
                    peer.refuse(&request);
                    return Ok(());
                }
                let changed = live.position > previous
                    || committed && (branch.is_some() || m.handler >= 9 || m.handler == 6);
                let event = EventOutcome {
                    client_event_id: m.client_event_id.clone(),
                    kind: result,
                };
                live.publish(
                    peer,
                    Some(event),
                    changed || live.core.deleted(),
                    branch,
                    if m.handler == SpaceVerbId::Bind as u32 && live.position > previous {
                        let Some(call::Value::Bytes(id)) =
                            commonfabric_core_abi::space::read_arguments(&m.arguments)
                                .and_then(|mut args| args.remove(&1))
                        else {
                            return Err("Missing instance for rebind".into());
                        };
                        Publication::Rebind(id.as_slice().try_into()?)
                    } else if m.handler == SpaceVerbId::Merge as u32 && live.position > previous {
                        Publication::Merge
                    } else if matches!(m.handler, 5 | 7) {
                        Publication::Private
                    } else {
                        Publication::Space
                    },
                )?;
                if live.core.deleted() {
                    self.delete(id, slot)?;
                }
                return Ok(());
            }
            Request::View(ClientMessage::Event(m), _) => {
                let Ok(instance) = m.instance.as_slice().try_into() else {
                    peer.refuse(&request);
                    return Ok(());
                };
                return slot.update(|live| {
                    let (mut live, kind, changed) =
                        live.application_event(peer, m, &self.policy, &self.effects, branch)?;
                    if let crate::protocol::Outcome::Receipt(r) = &kind
                        && let crate::protocol::Disposition::Committed { positions, .. } =
                            &r.disposition
                        && let Some(target) = m.outcome_target()
                    {
                        let key = Retry::new(
                            actor.0,
                            super::receipts::scoped(target, branch),
                            &m.client_event_id,
                        );
                        super::receipts::provenance(
                            peer,
                            &path.join(super::receipts::name(key)),
                            positions.space,
                        )?;
                    }
                    let event = EventOutcome {
                        client_event_id: m.client_event_id.clone(),
                        kind,
                    };
                    live.publish(
                        peer,
                        Some(event),
                        changed,
                        branch,
                        Publication::Application(instance),
                    )?;
                    Ok(live)
                });
            }
            Request::Outcome(m) if !peer.verified.bounded() && !peer.session.acts_for => {
                let key = Retry {
                    principal: actor.0,
                    target: m.target,
                    event: m.client_event_id,
                };
                let mut state = live.lookup(&path, key)?;
                if matches!(state, crate::protocol::SettledState::NotRecorded { .. })
                    && let found @ crate::protocol::SettledState::Found(_) =
                        live.application.receipts.query(key)?
                {
                    state = found;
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
            peer.send(bytes);
        } else {
            peer.refuse(&request);
        }
        Ok(())
    }
}

enum Publication {
    Merge,
    Space,
    Private,
    Rebind(SpaceId),
    Application(SpaceId),
}

impl Live {
    pub(super) fn active_subscriptions(&mut self) -> usize {
        self.subscribers.retain(|_, s| s.peer.strong_count() != 0);
        self.subscribers.values().map(|s| s.demands.len()).sum()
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

    pub(super) fn publish_response(&mut self, instance: SpaceId) -> HostResult<()> {
        self.release(None, true, None, Publication::Application(instance))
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

    fn release(
        &mut self,
        mut reply: Option<(&Peer, EventOutcome)>,
        changed: bool,
        branch: Option<u64>,
        publication: Publication,
    ) -> HostResult<()> {
        if changed {
            let mut subscribers = std::mem::take(&mut self.subscribers);
            subscribers.retain(|&id, subscriber| {
                let Some(peer) = subscriber.peer.upgrade() else {
                    return false;
                };

                let mut batch = frame();
                let mut ended = Vec::new();
                subscriber.demands.retain(|&sub, demand| {
                    if branch.is_some() && branch != demand.branch {
                        return true;
                    }
                    // A membership or plan change can end an application read
                    // without changing any of its rows.
                    match (&demand.application, &publication) {
                        (Some(read), Publication::Application(instance)) => {
                            if read.instance() != *instance || branch != demand.branch {
                                return true;
                            }
                        }
                        (Some(read), Publication::Rebind(instance)) => {
                            if demand.branch.is_some() || read.instance() != *instance {
                                return true;
                            }
                        }
                        (Some(_), Publication::Merge) => {}
                        (Some(read), _) => {
                            if read.current(self, &peer, demand.branch).is_some() {
                                return true;
                            }
                            ended.push((sub, demand.request));
                            return false;
                        }
                        (None, Publication::Application(_)) => return true,
                        (None, Publication::Private)
                            if demand.view < 6
                                || peer.access(self) != Some(Role::Owner)
                                || !peer.verified.owner_metadata() =>
                        {
                            return true;
                        }
                        _ => {}
                    }
                    if let Some(delta) =
                        demand.release(self, &peer, sub, &mut batch.dictionaries, true)
                    {
                        batch.deltas.push(SubscriptionDelta {
                            sub_id: sub,
                            request_id: None,
                            positions: demand.positions(self.positions_for(&peer, demand.branch)),
                            delta,
                        });
                        true
                    } else {
                        ended.push((sub, demand.request));
                        false
                    }
                });
                if reply.as_ref().is_some_and(|(caller, _)| id == caller.id) {
                    batch.outcomes.extend(reply.take().map(|(_, event)| event));
                }
                if batch.outcomes.is_empty() && batch.deltas.is_empty() && ended.is_empty() {
                    return !subscriber.demands.is_empty();
                }
                let reply = batch.encode_batch(self.generation, &ended);
                // Queue the end before another space can reuse the same ID.
                let mut subs = peer.subs.lock().expect("session subscriptions");
                for (sub, _) in ended {
                    subs.remove(&sub);
                }
                match reply {
                    Ok(bytes) => peer.send(bytes),
                    Err(_) => peer.closed.cancel(),
                }
                !subscriber.demands.is_empty()
            });
            self.subscribers = subscribers;
        }
        if let Some((caller, event)) = reply {
            let mut batch = frame();
            batch.outcomes.push(event);
            caller.send(batch.encode_batch(self.generation, &[])?);
        }
        Ok(())
    }
}
