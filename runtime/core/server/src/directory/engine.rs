//! Browser sessions share the directory's writer. A checked executable and
//! its bindings come from the instance selected under that same writer turn.

use super::{
    Peer, SpaceId,
    create::{CreationPolicy, Live},
};
use crate::{
    HostResult,
    exec_core::{ExecSpaceCore, Worlds, install},
    http::PlanAssets,
    protocol::{ClientMessage, with_generation},
    queue::{Paused, Queue, Running, SpaceConfig},
    session::{Outbound, Session},
};
use commonfabric_core_exec::space_instance::{PrincipalId, SpaceInstance, Subject};
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};
use tokio::sync::mpsc;

struct Client {
    peer: Weak<Peer>,
    session: Arc<Session>,
    output: mpsc::Receiver<Outbound>,
}

pub(super) struct Engine {
    id: SpaceId,
    queue: Arc<Queue>,
    clients: BTreeMap<SpaceId, Client>,
    core: ExecSpaceCore,
    paused: Option<Paused>,
}

impl Engine {
    pub(super) fn retire(self) {
        for client in self.clients.into_values() {
            if let Some(peer) = client.peer.upgrade() {
                peer.closed.cancel();
            }
        }
    }
    pub(super) fn delivered(&self, peer: &Peer, hash: [u8; 32]) -> bool {
        use crate::queue::SpaceCore;
        self.clients.get(&peer.id).is_some_and(|client| {
            self.core.may_receive_plan(
                client.session.acting,
                commonfabric_core_ir::plan::PlanHash(hash),
            )
        })
    }
    pub fn active(&self) -> usize {
        self.clients
            .values()
            .filter(|c| c.peer.strong_count() > 0)
            .count()
    }
}

pub(super) fn handles(live: &Live, peer: &Peer, message: &ClientMessage) -> bool {
    match message {
        ClientMessage::Subscribe(m) => m.instance != live.instance,
        ClientMessage::Event(m) => m.instance != live.instance,
        ClientMessage::Unsubscribe(_) | ClientMessage::Window(_) => live
            .engine
            .as_ref()
            .is_some_and(|e| e.clients.contains_key(&peer.id)),
        ClientMessage::DesignateRoot { .. } => true,
    }
}

impl Live {
    pub(super) fn engine_turn(
        mut self,
        peer: &Arc<Peer>,
        message: ClientMessage,
        policy: &CreationPolicy,
    ) -> HostResult<Self> {
        let id = self.core.space_id();
        let root = self.reader.borrow_mut().read(|s| s.root_instance())?;
        let Some(root) =
            root.filter(|row| self.instance_plan(peer, *row.id.as_bytes(), None).is_some())
        else {
            peer.refuse(&crate::http::socket::Request::View(
                message,
                Default::default(),
            ));
            return Ok(self);
        };
        let target = match &message {
            ClientMessage::Subscribe(m) => Some(m.instance.as_slice()),
            ClientMessage::Event(m) => Some(m.instance.as_slice()),
            _ => None,
        };
        if let Some(bytes) = target
            && bytes != root.id.as_bytes()
            && bytes
                .try_into()
                .ok()
                .is_none_or(|id| self.instance_plan(peer, id, None).is_none())
        {
            peer.refuse(&crate::http::socket::Request::View(
                message,
                Default::default(),
            ));
            return Ok(self);
        }
        let actor = peer.session.principal;
        let writing = matches!(message, ClientMessage::Event(_));
        let mut store = self.core.into_store()?;
        if self.engine.is_none() {
            let assets = PlanAssets::from_store(&store, root.plan)?;
            let seed = install::bindings(&store, root.lineage)?;
            let founder = store.root_founder()?.unwrap_or(actor);
            let space = SpaceInstance::open(store, policy.sender_role)?;
            let mut principals: Vec<_> = space
                .members(founder)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|m| match m.subject {
                    Subject::Principal(p) => Some(p),
                    _ => None,
                })
                .collect();
            if !principals.contains(&actor) {
                principals.push(actor);
            }
            store = space.into_store()?;
            let config = SpaceConfig {
                id: id.to_vec(),
                database: Default::default(),
                limits: peer.limits.clone(),
            };
            let queue = config.queue(true)?;
            let mut core = ExecSpaceCore::new(assets, principals, seed);
            for (target, ceiling) in &policy.outcome_policies {
                core.set_outcome_policy(
                    crate::auth::decode_hex(target).ok_or("Invalid outcome target")?,
                    *ceiling,
                );
            }
            core.route_roots(
                id,
                commonfabric_core_exec::roles::SpaceRoles::new(store.members()),
                self.application.homes.clone(),
            );
            let running =
                Running::from_store(store, &config, &mut core, &queue, Some(self.generation))?;
            let (writer, paused) = running.pause()?;
            store = writer;
            self.engine = Some(Engine {
                id,
                queue,
                core,
                paused: Some(paused),
                clients: BTreeMap::new(),
            });
        }
        let engine = self.engine.as_mut().unwrap();

        let queue = &engine.queue;
        engine.clients.retain(|_, c| {
            let live = c
                .peer
                .upgrade()
                .is_some_and(|p| p.active() && !p.closed.is_cancelled());
            if !live {
                engine.core.authorities().remove(&c.session.acting.id);
                queue.disconnect(&c.session);
            }
            live
        });
        if let std::collections::btree_map::Entry::Vacant(slot) = engine.clients.entry(peer.id) {
            let Some((session, output)) =
                queue.connect(actor, PrincipalId(peer.session.session_signing_key))
            else {
                peer.refuse(&crate::http::socket::Request::View(
                    message,
                    Default::default(),
                ));
                self.core = SpaceInstance::open(store, policy.sender_role)?;
                policy.configure(&mut self.core);
                return Ok(self);
            };
            engine
                .core
                .authorities()
                .insert(session.acting.id, peer.verified.clone());
            slot.insert(Client {
                peer: Arc::downgrade(peer),
                session,
                output,
            });
        }
        match &message {
            ClientMessage::Subscribe(m) => {
                peer.subs.lock().unwrap().insert(m.sub_id, id.to_vec());
            }
            ClientMessage::Unsubscribe(m) => {
                peer.subs.lock().unwrap().remove(&m.sub_id);
            }
            _ => {}
        }

        let size = message.encode()?.len();
        if matches!(message, ClientMessage::Event(_)) {
            engine.clients[&peer.id].session.expect_reply();
        }
        queue.request(engine.clients[&peer.id].session.clone(), message, size)?;
        self.core = Self::pump(engine, store, policy, self.generation)?;
        if writing {
            self.publish_response(*root.id.as_bytes())?;
        }
        Ok(self)
    }

    pub(super) fn refresh_home(
        mut self,
        home: SpaceId,
        policy: &CreationPolicy,
    ) -> HostResult<Self> {
        if let Some(engine) = &mut self.engine {
            for c in engine.clients.values() {
                if c.peer
                    .upgrade()
                    .is_some_and(|p| p.active() && p.uses_home(home))
                {
                    engine.queue.source_changed(c.session.acting.id);
                }
            }
            let store = self.core.into_store()?;
            self.core = Self::pump(engine, store, policy, self.generation)?;
        }
        self.publish_home(home)?;
        Ok(self)
    }

    fn pump(
        engine: &mut Engine,
        store: commonfabric_core_store::binding::Store,
        policy: &CreationPolicy,
        generation: u64,
    ) -> HostResult<SpaceInstance> {
        let queue = &engine.queue;
        let mut running = engine.paused.take().unwrap().resume(store);
        loop {
            while let Some(step) = queue.take_step() {
                running.step(queue, &mut engine.core, &mut Worlds::default(), step)?;
            }
            let mut resync = false;
            for client in engine.clients.values_mut() {
                let Some(peer) = client.peer.upgrade() else {
                    continue;
                };
                if !peer.active() {
                    peer.closed.cancel();
                    continue;
                }
                while let Ok(wake) = client.output.try_recv() {
                    if let Some(bytes) = client.session.next_write(Some(wake)) {
                        if let Ok(message) = crate::protocol::ServerMessage::decode(&bytes) {
                            peer.ids.lock().unwrap().delivery(engine.id, &message);
                        }
                        if matches!(
                            crate::protocol::ServerMessage::decode(&bytes),
                            Ok(crate::protocol::ServerMessage::Refusal(_))
                        ) {
                            peer.send(bytes);
                        } else {
                            peer.send(with_generation(bytes, generation)?);
                        }
                    }
                }
                if client.session.begin_resync() {
                    queue.resync(client.session.acting.id);
                    resync = true;
                }
            }
            if !resync {
                break;
            }
        }
        let (store, paused) = running.pause()?;
        engine.paused = Some(paused);
        let mut core = SpaceInstance::open(store, policy.sender_role)?;
        policy.configure(&mut core);
        Ok(core)
    }
}
