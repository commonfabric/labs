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
use commonfabric_core_ir::plan::{ExecutablePlan, Scope, SinkClass, TemplateNode};
use std::{
    collections::BTreeMap,
    sync::{Arc, Weak},
};
use tokio::sync::mpsc;

// A space action needs the result verb's receipt on the same directory
// connection that will subsequently deliver a leave or a deletion.
fn proposes_space_act(node: &TemplateNode) -> bool {
    match node {
        TemplateNode::Component { component, .. }
            if component.index_key().eq_ignore_ascii_case(b"cf-space-act") =>
        {
            true
        }
        TemplateNode::Element { children, .. }
        | TemplateNode::Fragment { children }
        | TemplateNode::Component { children, .. } => children.iter().any(proposes_space_act),
        _ => false,
    }
}

struct Client {
    peer: Weak<Peer>,
    session: Arc<Session>,
    output: mpsc::Receiver<Outbound>,
    presence_position: Option<commonfabric_core_kernel::MemoPosition>,
}

pub(super) struct Engine {
    id: SpaceId,
    root: commonfabric_core_store::instances::Instance,
    queue: Arc<Queue>,
    clients: BTreeMap<SpaceId, Client>,
    core: ExecSpaceCore,
    members: Option<super::application::Members>,
    paused: Option<Paused>,
}

impl Engine {
    /// The directory owns the writer between engine turns.
    pub(super) fn paused(&mut self) -> &mut Paused {
        self.paused.as_mut().expect("paused engine")
    }

    pub(super) fn plan(
        &self,
        hash: commonfabric_core_ir::plan::PlanHash,
        bytes: &[u8],
    ) -> Option<&commonfabric_core_ir::plan::ExecutablePlan> {
        self.core.matching_plan(hash, bytes)
    }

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

// Browser prediction needs whole singleton rows. When the viewer cannot
// read a row or column, let the directory send only the checked projection.
// Viewer-only preferences can still use local prediction.
fn needs_user_projection(plan: &ExecutablePlan, peer: &Peer) -> bool {
    use commonfabric_core_kernel::{Atom, can_access, make_principal};
    let mut floors = plan
        .relations
        .values()
        .filter(|relation| relation.scope == Scope::PerUser)
        .flat_map(|relation| {
            relation
                .policies
                .existence
                .into_iter()
                .chain(relation.policies.declared_floor)
                .chain(relation.fields.values().filter_map(|field| field.floor))
        })
        .map(|id| &plan.policies[&id])
        .filter(|policy| !policy.confidentiality.clauses.is_empty())
        .peekable();
    if floors.peek().is_none() {
        return false;
    }
    let name = crate::auth::did(&peer.session.principal.0);
    let facts = [Atom::User(name.clone())];
    let viewer = make_principal(crate::lifecycle::now() / 1000, &facts);
    floors.any(|policy| {
        !crate::exec_core::audience(policy, &name, &BTreeMap::new())
            .is_ok_and(|label| can_access(&viewer, &label))
    })
}

// The directory resolves link targets and checks URL provenance before
// the browser can receive a destination, including in linked templates.
fn needs_link_projection(live: &Live, installed: &super::views::InstancePlan) -> bool {
    fn needs(plan: &ExecutablePlan) -> bool {
        !plan.interface.opened_handlers.is_empty()
            || plan
                .templates
                .values()
                .flat_map(|template| template.holes.values())
                .any(|hole| {
                    matches!(
                        hole.sink,
                        SinkClass::InsideLink | SinkClass::OutsideLink | SinkClass::Title
                    )
                })
    }
    if needs(&installed.plan) {
        return true;
    }
    if installed.plan.sub_plans.is_empty() {
        return false;
    }
    let Ok(assets) = live.application.assets(live.core.store(), installed.hash) else {
        return true;
    };
    assets
        .entries
        .values()
        .any(|entry| needs(&entry.installed.verified()))
}

pub(super) fn handles(
    live: &Live,
    peer: &Peer,
    message: &ClientMessage,
    policy: &CreationPolicy,
) -> bool {
    let directory = |sub| {
        live.subscribers
            .get(&peer.id)
            .is_some_and(|s| s.demands.contains_key(&sub))
    };
    match message {
        ClientMessage::Window(m) if directory(m.sub_id) => return false,
        ClientMessage::Unsubscribe(m) if directory(m.sub_id) => return false,
        _ => {}
    }
    // The engine owns one configured installation per lineage. Directory
    // instances keep their own bindings and row ownership, even when the
    // owner designates one as the space's landing page.
    if let Some(id) = match message {
        ClientMessage::Subscribe(m) => Some(&m.instance),
        ClientMessage::Event(m) => Some(&m.instance),
        _ => None,
    } && id != &live.instance
        && let Ok(instance) = id.as_slice().try_into()
        && let Some(plan) = live.instance_plan(peer, instance, None)
        // A reviewed write needs the directory mount from the subscription,
        // including when the instance is the configured root.
        && (!plan.plan.interface.reviewed_writers.is_empty()
        || matches!(message, ClientMessage::Event(m) if policy.reviewed_actions.iter().any(|a| a.matches(plan.hash, m.handler)))
        || needs_link_projection(live,&plan)
        || plan.plan.types.iter().any(|ty| matches!(ty, commonfabric_core_ir::plan::TypeDef::Blob))
        // A room must be evaluated against the browser's live session image.
        // For that combination the engine carries the reader's members there.
        || (plan.plan.reads_membership()
            && !(plan.plan.reads_space_members()
                && plan.plan.queries.values().any(|q| q.reads_presence())))
        || needs_user_projection(&plan.plan, peer)
        || plan.plan.templates.values().any(|t| proposes_space_act(&t.root))
        || install::configured(live.core.store(), plan.plan.header.lineage)
            .is_ok_and(|configured| configured.is_none_or(|c| c.id.as_bytes() != &instance))
        // A followed root may have a release lock without source or a
        // configured installation. The directory owns those input bindings.
        && (commonfabric_core_exec::space_instance::following::release_bytes(
                live.core.store(), plan.hash).is_ok_and(|bytes| bytes.is_some())
            || live
            .reader
            .borrow_mut()
            .read(|s| {
                let Some(root) = s.root_instance()? else {
                    return Ok(true);
                };
                // A scalar-bound root can lazily acquire its installation on first open.
                Ok(root.id.as_bytes() != &instance
                    || s.has_root_event()?
                    || super::application::inputs::uses_roles(&plan.plan)
                    || !plan.plan.interface.requires.is_empty()
                    || plan.plan.inputs.values().any(|i| {
                        matches!(
                            plan.plan.types[i.ty.0 as usize],
                            commonfabric_core_ir::plan::TypeDef::Reference {
                                kind: commonfabric_core_ir::plan::RefKind::Collection { .. }
                                    | commonfabric_core_ir::plan::RefKind::Members { .. }
                            }
                        )
                    }))
            })
            .unwrap_or(false)))
    {
        return false;
    }
    match message {
        ClientMessage::Subscribe(m) => m.instance != live.instance,
        ClientMessage::Event(m) => m.instance != live.instance,
        ClientMessage::Unsubscribe(_) | ClientMessage::Window(_) => live
            .engine
            .as_ref()
            .is_some_and(|e| e.clients.contains_key(&peer.id)),
        ClientMessage::DesignateRoot { .. } => false,
    }
}

impl Live {
    pub(super) fn retire_engine(&mut self) {
        if let Some(engine) = self.engine.take() {
            engine.retire();
        }
    }

    pub(super) fn engine_turn(
        mut self,
        peer: &Arc<Peer>,
        message: ClientMessage,
        policy: &CreationPolicy,
    ) -> HostResult<Self> {
        let id = self.core.space_id();
        let root = self.reader.borrow_mut().read(|s| s.root_instance())?;
        let Some(root) = root.filter(|row| {
            self.inspect_plan(peer, *row.id.as_bytes(), |_, _| ())
                .is_some()
        }) else {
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
                .is_none_or(|id| self.inspect_plan(peer, id, |_, _| ()).is_none())
        {
            peer.refuse(&crate::http::socket::Request::View(
                message,
                Default::default(),
            ));
            return Ok(self);
        }
        let actor = peer.session.principal;
        let writing = matches!(message, ClientMessage::Event(_));
        // A source save can replace the executable while the engine is
        // paused. Its image and search ordinals belong to the old root.
        if self.engine.as_ref().is_some_and(|e| e.root != root) {
            self.retire_engine();
        }
        let mut store = self.core.into_store()?;
        if self.engine.is_none() {
            let assets = PlanAssets::from_store(&store, root.plan)?;
            let seed = install::bindings(
                &store,
                assets.entries[&root.plan].installed.verified().executable(),
            )?;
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
            let members = super::application::Members::new(&store, &assets, &seed)?;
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
                root,
                queue,
                core,
                members,
                paused: Some(paused),
                clients: BTreeMap::new(),
            });
        }
        let engine = self.engine.as_mut().unwrap();

        if writing || !engine.clients.contains_key(&peer.id) {
            engine.core.prepare_writer(
                &mut store,
                engine.paused.as_mut().unwrap().labels_mut(),
                actor,
            )?;
        }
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
            let (_, reader) = crate::exec_core::Receipts::attach(&store, &engine.core)?;
            session
                .delivery
                .get_or_init(|| (peer.verified.clone(), reader));
            engine
                .core
                .authorities()
                .insert(session.acting.id, peer.verified.clone());
            slot.insert(Client {
                peer: Arc::downgrade(peer),
                session,
                output,
                presence_position: None,
            });
        }
        match &message {
            ClientMessage::Subscribe(m) => {
                peer.subs.lock().unwrap().insert(m.sub_id, id.to_vec());
            }
            ClientMessage::Unsubscribe(m) => {
                peer.subs.lock().unwrap().remove(&m.sub_id);
                peer.rooms.lock().unwrap().retain(|e| e.sub_id != m.sub_id);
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
                let source = engine
                    .members
                    .as_ref()
                    .map(|m| m.source(running.store()))
                    .transpose()?;
                let run = || running.step(queue, &mut engine.core, &mut Worlds::default(), step);
                if let Some(source) = source {
                    commonfabric_core_exec::client::member::with_source(source, run)?;
                } else {
                    run()?;
                }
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
                if let Some(relay) = peer.presence.get()
                    && let Some(reads) = engine.core.presence_updates(
                        client.session.acting,
                        engine.id,
                        peer.verified.cap(),
                        running.policy_position(),
                        &mut client.presence_position,
                    )
                {
                    relay.replace(peer.id, engine.id, reads);
                }
                while let Ok(wake) = client.output.try_recv() {
                    if let Some(bytes) = client.session.next_write(Some(wake)) {
                        if let Ok(message) = crate::protocol::ServerMessage::decode(&bytes) {
                            peer.ids.lock().unwrap().delivery(engine.id, &message);
                        }
                        if matches!(
                            crate::protocol::ServerMessage::decode(&bytes),
                            Ok(crate::protocol::ServerMessage::Refusal(_))
                        ) || matches!(
                            bytes.get(5),
                            Some(
                                &commonfabric_core_abi::collaborative::TEXT
                                    | &commonfabric_core_abi::collaborative::PRESENCE
                            )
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

impl Live {
    pub(super) fn editor_turn(
        mut self,
        peer: &Peer,
        control: commonfabric_core_abi::collaborative::Request,
        policy: &CreationPolicy,
    ) -> HostResult<Self> {
        let Some((engine, session)) = self.engine.as_mut().and_then(|engine| {
            let session = engine.clients.get(&peer.id)?.session.clone();
            Some((engine, session))
        }) else {
            peer.send(control.refusal().encode().ok_or("Invalid editor denial")?);
            return Ok(self);
        };
        let mut running = engine
            .paused
            .take()
            .unwrap()
            .resume(self.core.into_store()?);
        let editor = control.editor;
        if running.editor(&engine.core, &session, control)? {
            peer.rooms.lock().unwrap().insert(editor);
        } else {
            peer.rooms.lock().unwrap().remove(&editor);
        }
        let (store, paused) = running.pause()?;
        engine.paused = Some(paused);
        self.core = Self::pump(engine, store, policy, self.generation)?;
        Ok(self)
    }

    fn disconnect(mut self, id: SpaceId, policy: &CreationPolicy) -> HostResult<Self> {
        if let Some(engine) = &mut self.engine
            && let Some(client) = engine.clients.remove(&id)
        {
            engine.core.authorities().remove(&client.session.acting.id);
            engine.queue.disconnect(&client.session);
            self.core = Self::pump(engine, self.core.into_store()?, policy, self.generation)?;
        }
        Ok(self)
    }
}

impl Peer {
    /// A socket can close without leaving its rooms. Run the departure on
    /// the same bounded worker pool as a normal request, even when hundreds
    /// of clients disconnect together.
    pub(crate) fn depart(
        &self,
        shared: &Arc<super::create::Shared>,
        state: &Arc<crate::http::HttpState>,
    ) {
        self.closed.cancel();
        let id = self.id;
        let spaces = {
            let subs = self.subs.lock().unwrap();
            self.rooms
                .lock()
                .unwrap()
                .iter()
                .filter_map(|e| SpaceId::try_from(subs.get(&e.sub_id)?.as_slice()).ok())
                .collect::<std::collections::BTreeSet<_>>()
        };
        for space in spaces {
            let directory = shared.clone();
            let state = state.clone();
            shared.tasks.spawn(async move {
                let mut turn = directory.turn(space).await;
                if turn
                    .slot
                    .live
                    .as_ref()
                    .is_none_or(|live| live.engine.is_none())
                {
                    return;
                }
                if let Err(error) = state
                    .lookup(move || {
                        turn.slot
                            .update(|live| live.disconnect(id, &directory.policy))
                    })
                    .await
                    .and_then(|result| result)
                {
                    eprintln!("Subscription cleanup failed: {error}");
                }
            });
        }
    }
}
