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
    protocol::{ClientMessage, ServerMessage, with_generation},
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

// A projection contains Rc values. Keep it on one worker even when the
// next directory turn arrives on a different thread. The space turn bounds
// each engine to one outstanding job and stays held through publication.
type Job = Box<dyn FnOnce(&mut BTreeMap<SpaceId, Worlds>) + Send>;
struct Worker {
    send: Arc<std::sync::mpsc::Sender<Job>>,
    thread: std::thread::JoinHandle<()>,
}

pub(super) struct WorldPool {
    workers: std::sync::Mutex<std::collections::VecDeque<Worker>>,
}

impl WorldPool {
    pub(super) fn new(count: usize) -> HostResult<Self> {
        let mut pool = Self {
            workers: Default::default(),
        };
        for _ in 0..count {
            let (send, jobs) = std::sync::mpsc::channel::<Job>();
            let thread = std::thread::Builder::new()
                .name("row-engine".into())
                .spawn(move || {
                    let mut spaces = BTreeMap::new();
                    for job in jobs {
                        job(&mut spaces);
                    }
                })?;
            pool.workers
                .get_mut()
                .expect("engine workers")
                .push_back(Worker {
                    send: Arc::new(send),
                    thread,
                });
        }
        Ok(pool)
    }

    fn attach(&self, id: SpaceId) -> HostResult<Arc<EngineWorlds>> {
        let mut workers = self.workers.lock().expect("engine workers");
        let worker = Arc::downgrade(&workers.front().ok_or("Engine pool stopped")?.send);
        workers.rotate_left(1);
        Ok(Arc::new(EngineWorlds { id, worker }))
    }

    pub(super) fn shutdown(&self) {
        let workers = std::mem::take(&mut *self.workers.lock().expect("engine workers"));
        for Worker { send, thread } in workers {
            drop(send);
            let _ = thread.join();
        }
    }
}

impl Drop for WorldPool {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[derive(Debug)]
pub(super) struct EnginePanic;

impl std::fmt::Display for EnginePanic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Engine turn failed")
    }
}

impl std::error::Error for EnginePanic {}

struct EngineWorlds {
    id: SpaceId,
    // Parked or idle engines must not keep a queue open during shutdown.
    worker: Weak<std::sync::mpsc::Sender<Job>>,
}

impl EngineWorlds {
    fn run<T: Send + 'static>(
        &self,
        step: impl FnOnce(&mut Worlds) -> HostResult<T> + Send + 'static,
    ) -> HostResult<T> {
        let id = self.id;
        let runtime = tokio::runtime::Handle::try_current().ok();
        let (send, reply) = std::sync::mpsc::sync_channel(1);
        self.worker
            .upgrade()
            .ok_or("Engine pool stopped")?
            .send(Box::new(move |spaces| {
                let _guard = runtime.as_ref().map(|handle| handle.enter());
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    step(spaces.entry(id).or_default())
                }))
                .unwrap_or_else(|_| {
                    // The step owns the engine and writer. Discard its projection
                    // before returning the fault to the directory turn.
                    spaces.remove(&id);
                    Err(EnginePanic.into())
                });
                let _ = send.send(result);
            }))
            .map_err(|_| "Engine worker stopped")?;
        reply.recv()?
    }
}

impl Drop for EngineWorlds {
    fn drop(&mut self) {
        // Retirement and reattachment are ordered by the same space turn.
        let id = self.id;
        if let Some(worker) = self.worker.upgrade() {
            let _ = worker.send(Box::new(move |spaces| {
                spaces.remove(&id);
            }));
        }
    }
}

pub(super) struct Engine {
    id: SpaceId,
    root: commonfabric_core_store::instances::Instance,
    queue: Arc<Queue>,
    clients: BTreeMap<SpaceId, Client>,
    core: ExecSpaceCore,
    worlds: Arc<EngineWorlds>,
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
                worlds: self
                    .application
                    .directory
                    .upgrade()
                    .ok_or("Directory stopped")?
                    .worlds
                    .attach(id)?,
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
        self.core = Self::pump(&mut self.engine, store, policy, self.generation)?;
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
            self.core = Self::pump(&mut self.engine, store, policy, self.generation)?;
        }
        self.publish_home(home)?;
        Ok(self)
    }

    fn pump(
        slot: &mut Option<Engine>,
        store: commonfabric_core_store::binding::Store,
        policy: &CreationPolicy,
        generation: u64,
    ) -> HostResult<SpaceInstance> {
        let engine = slot.take().expect("active engine");
        let (engine, store) = engine.pump(store, generation)?;
        *slot = Some(engine);
        let mut core = SpaceInstance::open(store, policy.sender_role)?;
        policy.configure(&mut core);
        Ok(core)
    }
}

impl Engine {
    fn pump(
        mut self,
        store: commonfabric_core_store::binding::Store,
        generation: u64,
    ) -> HostResult<(Self, commonfabric_core_store::binding::Store)> {
        self.worlds.clone().run(move |worlds| {
            let store = self.drain(store, worlds, generation)?;
            Ok((self, store))
        })
    }

    fn drain(
        &mut self,
        store: commonfabric_core_store::binding::Store,
        worlds: &mut Worlds,
        generation: u64,
    ) -> HostResult<commonfabric_core_store::binding::Store> {
        let queue = &self.queue;
        let mut running = self.paused.take().unwrap().resume(store);
        loop {
            while let Some(step) = queue.take_step() {
                let source = self
                    .members
                    .as_ref()
                    .map(|m| m.source(running.store()))
                    .transpose()?;
                let run = || running.step(queue, &mut self.core, worlds, step);
                if let Some(source) = source {
                    commonfabric_core_exec::client::member::with_source(source, run)?;
                } else {
                    run()?;
                }
            }
            let mut resync = false;
            for client in self.clients.values_mut() {
                let Some(peer) = client.peer.upgrade() else {
                    continue;
                };
                if !peer.active() {
                    peer.closed.cancel();
                    continue;
                }
                if let Some(relay) = peer.presence.get()
                    && let Some(reads) = self.core.presence_updates(
                        client.session.acting,
                        self.id,
                        peer.verified.cap(),
                        running.policy_position(),
                        &mut client.presence_position,
                    )
                {
                    relay.replace(peer.id, self.id, reads);
                }
                while let Ok(wake) = client.output.try_recv() {
                    if let Some(bytes) = client.session.next_write(Some(wake)) {
                        let message = ServerMessage::decode(&bytes);
                        if let Ok(message) = &message {
                            peer.ids.lock().unwrap().delivery(self.id, message);
                        }
                        if matches!(message, Ok(ServerMessage::Refusal(_)))
                            || matches!(
                                bytes.get(5),
                                Some(
                                    &commonfabric_core_abi::collaborative::TEXT
                                        | &commonfabric_core_abi::collaborative::PRESENCE
                                )
                            )
                        {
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
        self.paused = Some(paused);
        Ok(store)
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
        self.core = Self::pump(&mut self.engine, store, policy, self.generation)?;
        Ok(self)
    }

    fn disconnect(mut self, id: SpaceId, policy: &CreationPolicy) -> HostResult<Self> {
        if let Some(engine) = &mut self.engine
            && let Some(client) = engine.clients.remove(&id)
        {
            engine.core.authorities().remove(&client.session.acting.id);
            engine.queue.disconnect(&client.session);
            self.core = Self::pump(
                &mut self.engine,
                self.core.into_store()?,
                policy,
                self.generation,
            )?;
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

#[tokio::test]
async fn a_space_panic_spares_the_only_lookup_worker_and_other_projections() -> HostResult<()> {
    // Set the worker count in a child process so other tests keep their environment.
    const TEST: &str =
        "directory::engine::a_space_panic_spares_the_only_lookup_worker_and_other_projections";
    if std::env::var("CF_DIRECTORY_WORKERS").as_deref() != Ok("1") {
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", TEST])
            .env("CF_DIRECTORY_WORKERS", "1")
            .output()?;
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let directory = super::Directory::open(dir.path(), Default::default())?;
    let pool = crate::http::lookup_pool()?;
    let a = directory.shared.worlds.attach([1; 32])?;
    let b = directory.shared.worlds.attach([2; 32])?;
    let project = |worlds: &mut Worlds| worlds.probe_projection(1, 9, false);
    assert_eq!(b.run(project)?, (false, 1));
    let broken = a.clone();
    let result = pool
        .lookup(move || {
            broken.run(move |worlds| -> HostResult<()> {
                project(worlds)?;
                panic!("injected engine fault")
            })
        })
        .await;
    assert_eq!(pool.lookup(move || b.run(project)).await??, (true, 1));
    assert!(result?.is_err());
    assert_eq!(a.run(project)?, (false, 1));
    assert!(
        pool.lookup(|| panic!("injected lookup fault"))
            .await
            .is_err()
    );
    assert_eq!(pool.lookup(|| 42).await?, 42);
    directory.shutdown().await;
    assert!(a.run(project).is_err());
    Ok(())
}

#[test]
fn directory_turn_reopens_after_an_engine_panic_at_the_last_commit() -> HostResult<()> {
    use commonfabric_core_abi::space::{CreateResult, Genesis};
    use commonfabric_core_identity::SigningKey;

    let dir = tempfile::tempdir()?;
    let directory = super::Directory::open(
        dir.path(),
        CreationPolicy {
            default: Some(2),
            ..Default::default()
        },
    )?;
    let shared = &directory.shared;
    let create = |seed| -> HostResult<_> {
        let key = SigningKey::from_seed(&[seed; 32]);
        let id = key.did().digest();
        let mut genesis = Genesis {
            space_id: id,
            first_owner: id,
            root: None,
            created_at_ms: 0,
            signature: vec![],
        };
        genesis.signature = key.try_sign(&genesis.signing_bytes()).unwrap().to_vec();
        assert!(matches!(
            directory.create(PrincipalId(id), &genesis)?,
            CreateResult::Created { .. }
        ));
        Ok(id)
    };
    let read = |id| -> HostResult<_> {
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let core = &turn.slot.live.as_ref().unwrap().core;
        Ok((
            core.membership_position(),
            core.members(PrincipalId(id)).unwrap(),
        ))
    };
    let a = create(1)?;
    let b = create(2)?;
    let committed = read(a)?;
    let other = read(b)?;
    {
        let mut turn = shared.available(a).unwrap();
        let engine = shared.worlds.attach(a)?;
        let fault = turn
            .slot
            .update(|live| {
                let store = live.core.into_store()?;
                engine.run(move |worlds| {
                    let _writer = store;
                    worlds.probe_projection(1, 9, false)?;
                    panic!("injected engine fault")
                })
            })
            .unwrap_err();
        assert!(fault.is::<EnginePanic>());
    }
    assert_eq!(read(b)?, other);
    assert_eq!(read(a)?, committed);
    {
        let mut turn = shared.available(a).unwrap();
        assert!(
            turn.slot
                .update(|_| Err("Indeterminate commit".into()))
                .is_err()
        );
    }
    assert_eq!(read(a).unwrap_err().to_string(), "Space needs recovery");
    Ok(())
}

#[test]
fn engine_worlds_survive_turns_and_retire_with_the_engine() -> HostResult<()> {
    let pool = WorldPool::new(1)?;
    let engine = pool.attach([1; 32])?;
    let other = pool.attach([2; 32])?;
    let project = |batch, time, changed| {
        move |worlds: &mut Worlds| worlds.probe_projection(batch, time, changed)
    };
    assert_eq!(engine.run(project(1, 9, false))?, (false, 1));
    assert_eq!(other.run(project(1, 9, false))?, (false, 1));
    assert_eq!(engine.run(project(1, 10, false))?, (true, 1));
    assert_eq!(engine.run(project(1, 11, false))?, (false, 0));
    assert_eq!(engine.run(project(1, 9, false))?, (false, 1));
    assert_eq!(engine.run(project(2, 9, false))?, (false, 1));
    assert_eq!(engine.run(project(2, 9, true))?, (false, 1));
    drop(engine);
    let reopened = pool.attach([1; 32])?;
    assert_eq!(reopened.run(project(2, 9, true))?, (false, 1));
    Ok(())
}

#[test]
fn consecutive_queue_steps_reuse_the_hydrated_projection() -> HostResult<()> {
    use crate::{
        exec_core::fixture::*,
        protocol::{SubscribeMessage, ViewWindow},
    };
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_ir::plan::{encode_executable, executable_hash};
    use commonfabric_core_store::{binding::Store, instances::Instance, members::Role};

    let dir = tempfile::tempdir()?;
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let hash = executable_hash(&plan).unwrap();
    std::fs::write(
        dir.path()
            .join(format!("{}.plan", crate::auth::hex(&hash.0))),
        encode_executable(&plan).unwrap(),
    )?;
    let plans = Arc::new(PlanAssets::catalog(dir.path(), hash, &[])?);
    let principal = PrincipalId(SigningKey::from_seed(&[1; 32]).did().to_bytes());
    let seed =
        serde_json::from_value(serde_json::json!({"rows":[{"relation":0,"fields":{"0":42}}]}))?;
    let mut core = ExecSpaceCore::new(plans, vec![principal], seed);
    core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    let config = SpaceConfig {
        id: vec![1; 32],
        database: dir.path().join("db"),
        limits: Default::default(),
    };
    let queue = config.queue(true)?;
    let mut store = Store::open(&config.database)?;
    store.set_member(Subject::Principal(principal), Some(Role::Owner))?;
    let running = Running::from_store(store, &config, &mut core, &queue, None)?;
    let (mut store, paused) = running.pause()?;
    let lineage = plan.header.lineage;
    let id = store.configured_instance(lineage)?;
    let pool = WorldPool::new(1)?;
    let mut engine = Engine {
        id: [1; 32],
        root: Instance {
            id,
            plan: hash,
            owner: None,
            lineage,
        },
        queue: queue.clone(),
        clients: Default::default(),
        core,
        worlds: pool.attach([1; 32])?,
        members: None,
        paused: Some(paused),
    };
    let (session, _output) = queue.connect(principal, principal).unwrap();
    for sub_id in [1, 2] {
        let request = ClientMessage::Subscribe(SubscribeMessage {
            sub_id,
            request_id: 1,
            space: config.id.clone(),
            instance: id.as_bytes().to_vec(),
            view: VIEW.0,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
        });
        queue.request(session.clone(), request, 1)?;
        (engine, store) = engine.pump(store, 1)?;
        assert_eq!(
            engine.worlds.run(|worlds| Ok(worlds.mark_projection()))?,
            Some(sub_id == 2)
        );
    }
    Ok(())
}
