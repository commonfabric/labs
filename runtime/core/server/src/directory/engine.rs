//! Browser sessions share the directory's writer. A checked executable and
//! its bindings come from the instance selected under that same writer turn.

use super::{
    Peer, SpaceId,
    create::{CreationPolicy, Live, Shared, SpaceSlot},
    routing::Publication,
    views::InstancePlan,
};
use crate::session::{DeliveryOrigin, SessionId};
use crate::{
    HostResult,
    exec_core::{ExecSpaceCore, RetrySubscriptions, Worlds, answers::Kept, embedded, install},
    http::PlanAssets,
    plans::verified::SpacePlans,
    protocol::{ClientMessage, EventOutcome, Outcome, ServerMessage, call, with_generation},
    queue::{EventBatch, FrameDelivery, Limits, Paused, Queue, Running, SpaceConfig},
    session::{Outbound, Session},
};
use commonfabric_core_exec::roles::SpaceRoles;
use commonfabric_core_exec::space_instance::{PrincipalId, Role, SpaceInstance, Subject};
use commonfabric_core_ir::plan::{
    EventTarget, ExecutablePlan, HandlerDef, HandlerId, PlanHash, RefKind, RulePrincipal, TypeDef,
    UnavailableReason, VerbId,
};
use commonfabric_core_kernel::Label;
use commonfabric_core_store::{
    binding::Store,
    instances::{ExternalInstance, Instance},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, Ordering},
    },
};
use tokio::sync::mpsc;

struct Client {
    peer: Weak<Peer>,
    session: Arc<Session>,
    output: mpsc::Receiver<Outbound>,
    presence_position: Option<commonfabric_core_kernel::MemoPosition>,
}

/// A retired queue cannot resume its mounts. Until the write permit finishes,
/// the sockets still own their subscription IDs and have received no ends.
#[derive(Default)]
pub(super) struct BrowserEnds(Vec<BrowserEnd>);

struct BrowserEnd {
    peer: Arc<Peer>,
    resume_editors: bool,
    requests: Vec<(u32, u32)>,
}

impl BrowserEnds {
    fn take(&mut self, engine: &mut Engine) {
        let editors = engine.paused().directory_editor_sessions();
        let core = engine.core.borrow();
        for client in std::mem::take(&mut engine.clients).into_values() {
            if let Some(peer) = client.peer.upgrade() {
                let session = client.session.acting.id;
                self.0.push(BrowserEnd {
                    peer,
                    requests: core.subscription_requests(session),
                    resume_editors: editors.contains(&session),
                });
            }
        }
    }

    pub(super) fn release(mut self, live: &Live) {
        for BrowserEnd {
            peer,
            requests,
            resume_editors,
        } in self.0.drain(..)
        {
            peer.update_presence(live.core.space_id(), |reads| reads.engine.clear());
            // Queue the end before another space can reuse the same ID.
            let mut subs = peer.subs.lock().unwrap();
            forget_mounts(&peer, &mut subs, &requests);
            live.end_subscriptions(&peer, &requests);
            // The directory still serves the page, so no end tells its editors
            // that their stream of changes has gone away.
            if resume_editors {
                peer.closed.cancel();
            }
        }
    }
}

impl Drop for BrowserEnds {
    fn drop(&mut self) {
        // As in Engine::drop, reconnect clients whose mounts the server lost.
        // No frame from a refused write may reach them.
        for end in &self.0 {
            if end.resume_editors || !end.requests.is_empty() {
                end.peer.closed.cancel();
            }
        }
    }
}

fn forget_mounts(peer: &Peer, subs: &mut BTreeMap<u32, Vec<u8>>, ended: &[(u32, u32)]) {
    let mut rooms = peer.rooms.lock().unwrap();
    for &(sub, _) in ended {
        subs.remove(&sub);
        rooms.retain(|e| e.sub_id != sub);
    }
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
                .stack_size(crate::launch::EVALUATION_STACK_BYTES)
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

    /// Run a recipient's release checks without borrowing the space writer.
    /// The caller joins before the next batch can advance this recipient.
    pub(super) fn project<T: Send + 'static>(
        &self,
        step: impl FnOnce() -> T + Send + 'static,
    ) -> Option<std::sync::mpsc::Receiver<T>> {
        let mut workers = self.workers.lock().expect("engine workers");
        let (send, reply) = std::sync::mpsc::sync_channel(1);
        workers
            .front()?
            .send
            .send(Box::new(move |_| {
                if let Ok(result) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(step)) {
                    let _ = send.send(result);
                }
            }))
            .ok()?;
        workers.rotate_left(1);
        Some(reply)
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

struct Interrupted {
    prior: u64,
    batch: Arc<EventBatch>,
    limits: Limits,
    retry: Option<usize>,
    subscriptions: Option<Arc<RetrySubscriptions>>,
}

pub(super) struct EnginePanic(Option<Interrupted>);

impl std::fmt::Debug for EnginePanic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Display::fmt(self, f)
    }
}

impl std::fmt::Display for EnginePanic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Engine turn failed")
    }
}

impl std::error::Error for EnginePanic {}

pub(crate) struct EngineWorlds {
    id: SpaceId,
    // Parked or idle engines must not keep a queue open during shutdown.
    worker: Weak<std::sync::mpsc::Sender<Job>>,
}

impl EngineWorlds {
    pub(super) fn run<T: Send + 'static>(
        &self,
        step: impl FnOnce(&mut Worlds) -> HostResult<T> + Send + 'static,
    ) -> HostResult<T> {
        self.run_tracked(move |worlds, _| step(worlds))
    }

    fn run_tracked<T: Send + 'static>(
        &self,
        step: impl FnOnce(&mut Worlds, &mut Option<Interrupted>) -> HostResult<T> + Send + 'static,
    ) -> HostResult<T> {
        let id = self.id;
        let runtime = tokio::runtime::Handle::try_current().ok();
        let (send, reply) = std::sync::mpsc::sync_channel(1);
        self.worker
            .upgrade()
            .ok_or("Engine pool stopped")?
            .send(Box::new(move |spaces| {
                let _guard = runtime.as_ref().map(|handle| handle.enter());
                let mut interrupted = None;
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    step(spaces.entry(id).or_default(), &mut interrupted)
                }))
                .unwrap_or_else(|_| {
                    // The step owns the engine and writer. Discard its projection
                    // before returning the fault to the directory turn.
                    spaces.remove(&id);
                    Err(EnginePanic(interrupted).into())
                });
                let _ = send.send(result);
            }))
            .map_err(|_| "Engine worker stopped")?;
        reply.recv()?
    }
}

impl ExecSpaceCore {
    fn worker(&mut self, pool: &WorldPool, id: SpaceId) -> HostResult<Arc<EngineWorlds>> {
        let worker = self.projection_thread();
        if worker.is_none() {
            *worker = Some(pool.attach(id)?);
        }
        Ok(worker.as_ref().unwrap().clone())
    }
}

impl Live {
    pub(super) fn projection_worker(&self) -> HostResult<Arc<EngineWorlds>> {
        let directory = self
            .application
            .directory
            .upgrade()
            .ok_or("Directory stopped")?;
        self.with_space_engine(|engine| engine.worker(&directory.worlds, self.core.space_id()))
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

/// Checked browser deltas awaiting a receipt or row exports on the same socket.
pub(super) type BrowserFrames = BTreeMap<SpaceId, FrameDelivery>;

// A reader can reach different sources through the same wrapper. Retain
// only edges of handles still used by that reader's subscriptions.
type Upstream = BTreeMap<(SpaceId, SpaceId), std::collections::BTreeSet<SpaceId>>;

pub(super) struct Engine {
    upstream: Upstream,
    id: SpaceId,
    journal_gap_gen: u64,
    // Only a change of membership or root needs space for a pending reply.
    administrative_reply: Option<(SpaceId, Box<FrameDelivery>)>,
    landing: Option<Instance>,
    queue: Arc<Queue>,
    clients: BTreeMap<SpaceId, Client>,
    link_reads: Arc<std::sync::Mutex<LinkReads>>,
    // These two are in boxes, because each step of an evaluation moves the engine.
    core: Box<std::cell::RefCell<ExecSpaceCore>>,
    worlds: Arc<EngineWorlds>,
    members: Option<super::application::Members>,
    paused: Option<Box<Paused>>,
    publication: Option<super::routing::EnginePublication>,
    /// The directory has changed something that the editor streams lack.
    editors_behind: bool,
}

impl Engine {
    /// Carry only identities back from checked queue releases. A one-shot
    /// view has already left the subscription table by the end of the turn.
    pub(super) fn queue_missing_requests(&mut self, application: &mut super::application::Worker) {
        let mut pending = self.core.get_mut().take_pending_requests();
        if pending.is_empty() {
            return;
        }
        let paused = self.paused.as_ref().expect("paused engine");
        for (&id, client) in &self.clients {
            let session = client.session.acting.id;
            if let Some(subs) = pending.remove(&session) {
                for sub in subs {
                    if paused.is_subscribed(session, sub) {
                        application.refresh_demand.insert((id, sub));
                        application.pending = true;
                    }
                }
            }
        }
    }

    pub(super) fn missing_requests(
        &self,
        id: SpaceId,
        sub: u32,
    ) -> Option<(
        Arc<Peer>,
        commonfabric_core_exec::client::BrowserSubscription,
        Vec<super::application::Missing>,
    )> {
        let client = self.clients.get(&id)?;
        let session = client.session.acting.id;
        if !self.paused.as_ref()?.is_subscribed(session, sub) {
            return None;
        }
        let peer = client.peer.upgrade()?;
        let core = self.core.borrow();
        let (request, missing) = core.missing_requests(session, sub)?;
        Some((peer, request.clone(), missing.to_vec()))
    }

    pub(super) fn take_ingress(
        &self,
        bound: u64,
        count: u64,
    ) -> Option<commonfabric_core_store::events::IngressBlock> {
        self.paused
            .as_ref()?
            .take_ingress(&self.queue, bound, count)
    }

    pub(super) fn writer(&mut self) -> &mut ExecSpaceCore {
        self.core.get_mut()
    }

    /// The directory owns the writer between engine turns.
    pub(super) fn paused(&mut self) -> &mut Paused {
        self.paused.as_mut().expect("paused engine")
    }

    pub(super) fn plan(
        &self,
        hash: commonfabric_core_ir::plan::PlanHash,
        bytes: &[u8],
    ) -> Option<std::cell::Ref<'_, crate::plans::verified::PlanAsset>> {
        std::cell::Ref::filter_map(self.core.borrow(), |core| core.matching_plan(hash, bytes)).ok()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        for client in self.clients.values() {
            if let Some(peer) = client.peer.upgrade() {
                peer.closed.cancel();
            }
        }
    }
}

impl Engine {
    pub(super) fn mounted_controllers(
        &self,
        peer: &Peer,
        instance: SpaceId,
        hash: commonfabric_core_ir::plan::PlanHash,
        plan: &ExecutablePlan,
    ) -> commonfabric_core_ir::plan::PlanKeys<commonfabric_core_ir::plan::ViewId> {
        let Some(client) = self.clients.get(&peer.id) else {
            return Default::default();
        };
        self.core
            .borrow()
            .mounted_controllers(client.session.acting.id, instance, hash, plan)
    }

    pub(super) fn mounted_controls(
        &self,
        peer: &Peer,
        instance: SpaceId,
        hash: commonfabric_core_ir::plan::PlanHash,
        requested: commonfabric_core_ir::plan::ViewId,
    ) -> Option<super::application::Controls> {
        let session = self.clients.get(&peer.id)?.session.acting.id;
        self.core
            .borrow()
            .mounted_controls(session, instance, hash, requested)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn commit_controls(
        &mut self,
        peer: &Peer,
        instance: SpaceId,
        hash: commonfabric_core_ir::plan::PlanHash,
        batch: u64,
        edits: Option<&super::application::Controls>,
        call: Option<u64>,
        returned: Option<Kept>,
        columns: &std::collections::BTreeSet<SpaceId>,
    ) {
        if let Some(client) = self.clients.get(&peer.id) {
            self.core.get_mut().commit_controls(
                client.session.acting.id,
                instance,
                hash,
                batch,
                edits,
                call,
                returned,
                columns,
            );
        }
    }

    /// Notes the rows that the values of the tab of `peer` name which a
    /// committed event carried.
    pub(super) fn carry(
        &mut self,
        peer: &Peer,
        page: (SpaceId, commonfabric_core_ir::plan::PlanHash),
        named: &BTreeMap<commonfabric_core_ir::plan::FieldUse, BTreeSet<[u8; 32]>>,
    ) {
        if let Some(client) = self.clients.get(&peer.id) {
            let id = client.session.acting.id;
            self.core.get_mut().carry(id, page, named);
        }
    }

    /// Leaves in the page of `peer` what `call` changes there when it commits.
    /// Gives false if no page shows the instance on its own.
    pub(super) fn await_call(
        &mut self,
        peer: &Peer,
        page: (SpaceId, commonfabric_core_ir::plan::PlanHash),
        call: u64,
        values: &super::application::Controls,
    ) -> bool {
        self.clients.get(&peer.id).is_some_and(|client| {
            let session = client.session.acting.id;
            self.core.get_mut().await_call(session, page, call, values)
        })
    }

    /// Takes what `call` still changes in the page of `peer`. Gives nothing if
    /// the page has gone.
    pub(super) fn awaited(
        &mut self,
        peer: &Peer,
        page: (SpaceId, commonfabric_core_ir::plan::PlanHash),
        call: u64,
    ) -> Option<super::application::Controls> {
        let session = self.clients.get(&peer.id)?.session.acting.id;
        self.core.get_mut().awaited(session, page, call)
    }

    pub(super) fn delivered_file(
        &self,
        peer: &Peer,
        at: &super::files::Location,
    ) -> Option<super::files::Delivery> {
        self.core
            .borrow()
            .delivered_file(self.clients.get(&peer.id)?.session.acting.id, at)
    }

    pub(super) fn published(&self, peer: &Peer, frame: &crate::protocol::FrameMessage) {
        if let Some(client) = self.clients.get(&peer.id) {
            client.session.published(frame);
        }
    }

    /// Gives a refused page's place to another subscription of the session.
    pub(super) fn forget_refused_page(&mut self, peer: &Peer, sub: u32) {
        if let Some(client) = self.clients.get(&peer.id) {
            let session = client.session.acting.id;
            crate::queue::SpaceCore::forget_refused(self.core.get_mut(), session, sub);
        }
    }

    pub(super) fn has_client(&self, peer: &Peer) -> bool {
        self.clients.contains_key(&peer.id)
    }

    pub(super) fn peers(&self) -> Vec<Arc<Peer>> {
        self.clients
            .values()
            .filter_map(|client| client.peer.upgrade())
            .collect()
    }

    /// Identify the editor through the same subscription that serves its text.
    pub(super) fn editor_input(
        &self,
        peer: &Peer,
        editor: &commonfabric_core_abi::collaborative::Editor,
        hash: commonfabric_core_ir::plan::PlanHash,
        instance: SpaceId,
    ) -> Option<commonfabric_core_ir::plan::InputId> {
        let actor = self.clients.get(&peer.id)?.session.acting;
        self.core
            .borrow()
            .editor_input(actor, editor, hash, &instance)
    }

    /// Record the event ID before the committed version reaches subscribers.
    pub(super) fn settle_edit(
        &mut self,
        peer: &Peer,
        message: &crate::protocol::EventMessage,
        outcome: &crate::protocol::Outcome,
    ) {
        if let Some(client) = self.clients.get(&peer.id) {
            let id = client.session.acting.id;
            self.paused().settle_edit(id, message, outcome);
        }
    }

    pub(super) fn mounted(
        &self,
        peer: &Peer,
        instance: SpaceId,
        hash: commonfabric_core_ir::plan::PlanHash,
    ) -> bool {
        self.clients.get(&peer.id).is_some_and(|client| {
            self.core
                .borrow()
                .mounted(client.session.acting.id, instance, hash)
        })
    }

    pub(super) fn has_page(
        &self,
        peer: &Peer,
        instance: SpaceId,
        hash: commonfabric_core_ir::plan::PlanHash,
    ) -> bool {
        self.clients.get(&peer.id).is_some_and(|client| {
            self.core
                .borrow()
                .has_page(client.session.acting.id, instance, hash)
        })
    }

    pub(super) fn watches(
        &self,
        leases: &BTreeMap<crate::exec_core::Target, super::application::Lease>,
        id: SpaceId,
        watchers: &mut super::routing::Watchers,
    ) {
        let core = self.core.borrow();
        for (&peer, client) in &self.clients {
            for target in core.session_targets(client.session.acting.id) {
                let mut watch = |&source: &SpaceId| {
                    watchers
                        .entry(source)
                        .or_default()
                        .insert((id, peer), client.peer.clone());
                };
                if let Some(lease) = leases.get(target) {
                    watch(&lease.space);
                }
                if let crate::exec_core::Target::Handle(handle) = target
                    && let Some(sources) = self.upstream.get(&(peer, *handle))
                {
                    sources.iter().for_each(watch);
                }
            }
        }
    }

    pub fn active(&self) -> usize {
        self.clients
            .values()
            .filter(|c| c.peer.strong_count() > 0)
            .count()
    }
}

#[derive(Default)]
struct LinkReads {
    upstream: Upstream,
    reserved: BTreeMap<SpaceId, super::create::Turn>,
    observed: BTreeMap<SpaceId, Arc<crate::exec_core::PublishedSpaceHead>>,
    busy: std::collections::BTreeSet<SpaceId>,
    remote: super::remote::Pass,
}

impl LinkReads {
    fn target(&mut self, directory: &Shared, space: SpaceId) -> Option<super::create::Turn> {
        let mut turn = match self.reserved.remove(&space) {
            Some(turn) => turn,
            None => match directory.available(space) {
                Ok(turn) => turn,
                // Any refusal from an installed gate (including a space this
                // host has no view of because it is hosted elsewhere or
                // unmounted) marks the source busy/unavailable rather than
                // silently reading it as absent and committing wrong state.
                Err(_) => {
                    self.busy.insert(space);
                    return None;
                }
            },
        };
        if turn.slot.wake(directory, space).is_err() {
            self.remote.closed.insert(space);
            return None;
        }
        if let Some(head) = directory.heads.get(space)
            && let Some(prior) = self.observed.insert(space, head.clone())
            && !Arc::ptr_eq(&head, &prior)
        {
            self.busy.insert(space);
        }
        Some(turn)
    }

    fn absence(&self, directory: &Shared, target: &ExternalInstance) -> UnavailableReason {
        self.remote.absence(directory, target, &self.busy)
    }
}

#[tokio::test]
async fn a_busy_external_destination_is_observed_on_retry() -> HostResult<()> {
    use commonfabric_core_identity::SigningKey;
    let root = tempfile::tempdir()?;
    let directory = super::Directory::open(
        root.path(),
        CreationPolicy {
            default: Some(1),
            ..Default::default()
        },
    )?;
    let key = SigningKey::from_seed(&[9; 32]);
    let space = key.did().digest();
    let mut genesis = commonfabric_core_abi::space::Genesis {
        space_id: space,
        first_owner: space,
        created_at_ms: 0,
        root: None,
        space_key: vec![],
        signature: vec![],
    };
    genesis.sign(&key)?;
    directory.create(PrincipalId(space), &genesis)?;
    let host = &directory.shared;
    let mut first = LinkReads::default();
    let held = host.turn(space).await;
    assert!(first.target(host, space).is_none());
    assert!(first.busy.contains(&space));
    drop(held);
    let mut retry = LinkReads::default();
    assert!(retry.target(host, space).is_some());
    assert!(Arc::ptr_eq(
        &retry.observed[&space],
        &host.heads.get(space).unwrap()
    ));
    Ok(())
}

#[tokio::test]
async fn a_non_local_linked_space_in_a_gated_directory_is_busy_not_absent() -> HostResult<()> {
    use crate::interconnect::{
        GateRefusal, GateTable, InterconnectGate, SpaceLocation, WritePermit,
    };
    use commonfabric_core_identity::SigningKey;
    use futures_util::future::BoxFuture;
    use std::collections::BTreeMap;

    struct ClusterGate {
        inner: GateTable,
        locations: std::sync::Mutex<BTreeMap<String, SpaceLocation>>,
    }
    impl InterconnectGate for ClusterGate {
        fn check(&self, space: &str, epoch: u64) -> Result<(), GateRefusal> {
            self.inner.check(space, epoch)
        }
        fn admit_write(&self, space: &str, epoch: u64) -> Result<WritePermit, GateRefusal> {
            self.inner.admit_write(space, epoch)
        }
        fn admit_local(&self, space: &str) -> Result<WritePermit, GateRefusal> {
            self.inner.admit_local(space)
        }
        fn changes(&self, space: &str) -> tokio::sync::watch::Receiver<()> {
            self.inner.changes(space)
        }
        fn drained<'a>(&'a self, space: &str) -> BoxFuture<'a, ()> {
            self.inner.drained(space)
        }
        fn space_location(&self, space: &str) -> SpaceLocation {
            self.locations
                .lock()
                .unwrap()
                .get(space)
                .copied()
                .unwrap_or(SpaceLocation::Unknown)
        }
    }

    let root = tempfile::tempdir()?;
    let gate = Arc::new(ClusterGate {
        inner: GateTable::default(),
        locations: Default::default(),
    });
    let directory = super::Directory::gated(
        root.path(),
        CreationPolicy {
            default: Some(2),
            ..Default::default()
        },
        Some(gate.clone()),
    )?;
    let remote = SigningKey::from_seed(&[19; 32]).did().digest();
    let no_home = SigningKey::from_seed(&[20; 32]).did().digest();
    // 1. Explicit linked space not admitted on this host (`GateClosed { current: None }`)
    // must be recorded as busy/unavailable, never silently absent (P1-2).
    let mut reads = LinkReads::default();
    assert!(reads.target(&directory.shared, remote).is_none());
    assert!(
        reads.busy.contains(&remote),
        "non-local gated space must be recorded as busy/unavailable, not silently absent"
    );

    // 2. A principal who legitimately has NO Home space anywhere (not open, not
    // mounted, not active, `SpaceLocation::Unknown`) must NOT be refused by `load_home` (C8).
    directory.shared.load_home(no_home)?;
    assert!(directory.shared.homes.get(no_home).is_none());

    // 3. When a Home space IS known to exist in the cluster (`Here`, `Elsewhere`,
    // or `Parked`) or is sealed on this host (`GateClosed { current: Some(_) }`),
    // `load_home` refuses cleanly with `GateRefusal` so the caller retries
    // instead of reading absent.
    for location in [
        SpaceLocation::Here,
        SpaceLocation::Elsewhere,
        SpaceLocation::Parked,
    ] {
        gate.locations
            .lock()
            .unwrap()
            .insert(crate::auth::did(&remote), location);
        let err = directory.shared.load_home(remote).unwrap_err();
        assert!(
            err.is::<GateRefusal>(),
            "expected GateRefusal from load_home for {location:?} Home, got: {err}"
        );
        assert!(directory.shared.homes.get(remote).is_none());
        let waits = location != SpaceLocation::Elsewhere;
        assert_eq!(directory.shared.home_wait(remote).is_some(), waits);
    }

    let sealed_home = SigningKey::from_seed(&[21; 32]).did().digest();
    let sealed_did = crate::auth::did(&sealed_home);
    gate.inner.open(&sealed_did, 1);
    gate.inner.seal(&sealed_did);
    let err = directory.shared.load_home(sealed_home).unwrap_err();
    assert!(
        err.is::<GateRefusal>(),
        "expected GateRefusal for sealed Home: {err}"
    );
    assert!(directory.shared.home_wait(sealed_home).is_some());

    // 4. A rule waits for a Home that is mounted here, also while the gate does
    // not know it. After an unmount it goes on without the Home.
    let mounted = SigningKey::from_seed(&[22; 32]).did().digest();
    let files = tempfile::tempdir()?;
    assert_eq!(directory.shared.home_wait(mounted), None);
    directory.shared.mount(mounted, files.path()).await?;
    assert!(directory.shared.home_wait(mounted).is_some());
    directory.shared.unmount(mounted).await?;
    assert_eq!(directory.shared.home_wait(mounted), None);
    Ok(())
}

impl Live {
    /// Rechecks a delivered file with the engine that resolved the page's
    /// wishes. Keep the source turns until the bytes have been read, but do
    /// not install dependencies for a download.
    pub(super) fn check_file(
        mut self,
        peer: &Peer,
        at: super::files::Location,
        delivery: crate::directory::files::Delivery,
        sources: &mut BTreeMap<SpaceId, super::create::Turn>,
        needed: &mut std::collections::BTreeSet<SpaceId>,
    ) -> HostResult<(Self, crate::directory::files::Rechecked)> {
        let mut engine = self.engine.take().expect("delivering engine");
        let actor = engine.clients[&peer.id].session.acting;
        let prior = std::mem::replace(
            &mut *engine.link_reads.lock().unwrap(),
            LinkReads {
                reserved: std::mem::take(sources),
                ..Default::default()
            },
        );
        let (store, resume) = self.core.pause_rows()?;
        let (engine, store, file) = engine.worlds.clone().run(move |worlds| {
            let mut running = engine.paused.take().expect("paused engine").resume(store);
            let source = engine
                .members
                .as_ref()
                .map(super::application::Members::source);
            let run = || running.check_file(engine.core.get_mut(), worlds, actor, &at, delivery);
            let file = match source {
                Some(source) => commonfabric_core_exec::client::member::with_source(source, run),
                None => run(),
            };
            let (store, paused) = running.pause();
            engine.paused = Some(Box::new(paused));
            Ok((engine, store, file))
        })?;
        let reads = std::mem::replace(&mut *engine.link_reads.lock().unwrap(), prior);
        *sources = reads.reserved;
        needed.extend(reads.busy);
        needed.extend(reads.remote.lacking.union(&reads.remote.closed));
        self.engine = Some(engine);
        self.core = resume(store)?;
        Ok((self, file))
    }

    pub(super) fn finish_links(&mut self) {
        let Some(engine) = &mut self.engine else {
            return;
        };
        let reads = std::mem::take(&mut *engine.link_reads.lock().unwrap());
        engine.upstream.extend(reads.upstream);
        let core = engine.core.get_mut();
        let mut active = Upstream::new();
        for (&peer, client) in &engine.clients {
            for target in core.session_targets(client.session.acting.id) {
                if let crate::exec_core::Target::Handle(handle) = target
                    && let Some(sources) = engine.upstream.remove(&(peer, *handle))
                {
                    active.insert((peer, *handle), sources);
                }
            }
        }
        engine.upstream = active;
        for (space, head) in reads.observed {
            self.record_head(space, &head);
        }
        self.notes.remote.get_mut().absorb(reads.remote);
        self.notes.remote_dependencies.get_mut().extend(&reads.busy);
        self.notes.busy_sources.get_mut().extend(reads.busy);
    }
}

/// Resolves a link under the receiving session and the writer's current cut.
struct Destinations {
    session: SpaceId,
    // The socket can disappear during recovery. Accepted occurrence values
    // remain available to every retry of the admitted batch.
    columns: Arc<std::sync::Mutex<super::application::SessionValues>>,
    reads: Arc<std::sync::Mutex<LinkReads>>,
    space: SpaceId,
    directory: Weak<Shared>,
    peer: Weak<Peer>,
    /// Set only by an external read that lost its recipient. Closing a
    /// socket after both reads finished leaves the comparison valid.
    departed: AtomicBool,
}

impl Destinations {
    fn record_departure(&self, peer: &Peer) {
        if peer.closed.is_cancelled() {
            self.departed.store(true, Ordering::Relaxed);
        }
    }

    /// Reads another space of this host. `None` if it is busy or closed.
    fn with_target<T>(
        &self,
        directory: &Shared,
        space: SpaceId,
        read: impl FnOnce(&Live) -> T,
    ) -> Option<T> {
        // Parallel recipients share this lock. Release the exclusive
        // destination turn before the next recipient tries to acquire it.
        let mut reads = self.reads.lock().unwrap();
        let reserved = reads.reserved.contains_key(&space);
        let turn = reads.target(directory, space)?;
        let result = turn.slot.live.as_deref().map(read);
        if reserved {
            reads.reserved.insert(space, turn);
        }
        result
    }
}

impl crate::exec_core::DirectoryLinks for Destinations {
    fn make_room_elsewhere(&self, sub: u32) -> bool {
        let Some(directory) = self.directory.upgrade() else {
            return false;
        };
        self.peer
            .upgrade()
            .is_some_and(|peer| directory.make_room_elsewhere(&peer, self.space, sub))
    }

    fn session_id(&self) -> SpaceId {
        self.session
    }

    fn departed(&self) -> bool {
        self.departed.load(Ordering::Relaxed)
    }

    fn columns(&self) -> Option<Arc<std::sync::Mutex<super::application::SessionValues>>> {
        Some(self.columns.clone())
    }
    fn busy(&self) -> bool {
        !self.reads.lock().unwrap().busy.is_empty()
    }
    fn returns_in_ms(&self, space: SpaceId) -> Option<u32> {
        let directory = self.directory.upgrade()?;
        let peer = self.peer.upgrade()?;
        let soon = peer.limits.retry_after_ms;
        directory
            .returns(space)
            .then(|| directory.fenced_for_ms(space).unwrap_or(soon))
    }
    fn opens_in_ms(&self) -> Option<u32> {
        let busy = self.reads.lock().unwrap().busy.clone();
        busy.into_iter()
            .filter_map(|space| self.returns_in_ms(space))
            .min()
    }
    fn inside(&self, store: &Store, handle: SpaceId) -> Option<String> {
        use commonfabric_core_address::{Address, Entity};
        use commonfabric_core_ir::identity::Id;
        let peer = self.peer.upgrade()?;
        if !peer.active() || !peer.verified.covers(&self.space) {
            return None;
        }
        peer.verified.live(crate::lifecycle::now()).ok()?;
        if let Some(target) = store
            .read(|s| s.external_instance(Id::from_bytes(handle)))
            .ok()?
        {
            if target.space == self.space || !peer.verified.covers(&target.space) {
                return None;
            }
            let directory = self.directory.upgrade()?;
            if directory.elsewhere(target.space) {
                return self.reads.lock().unwrap().remote.address(&peer, &target);
            }
            return self.with_target(&directory, target.space, |live| {
                let role = peer.direct_read(live).filter(|r| r.can_read())?;
                let address = Address::new(
                    peer.authority.clone(),
                    Some(crate::auth::did(&target.space)),
                    Some(Entity::Row(*target.instance.as_bytes())),
                    vec![],
                )
                .ok()?;
                match live.resolve(role, &address, &peer, None)? {
                    commonfabric_core_abi::resolve::Resolved::Found { canonical, .. } => {
                        Some(canonical)
                    }
                    _ => None,
                }
            })?;
        }
        let roles = commonfabric_core_exec::roles::SpaceRoles::new(store.members());
        let resolver = crate::resolve::Resolver {
            verified: Some(&peer.verified),
            authority: &peer.authority,
            space: self.space,
            actor: peer.session.principal,
            roles: &roles,
        };
        if !resolver.access(store)?.can_read() {
            return None;
        }
        let address = Address::new(
            peer.authority.clone(),
            Some(crate::auth::did(&self.space)),
            Some(Entity::Row(handle)),
            vec![],
        )
        .ok()?;
        match resolver.resolve(store, &address.to_string()) {
            commonfabric_core_abi::resolve::Resolved::Found { canonical, .. } => Some(canonical),
            _ => None,
        }
    }

    fn outside(&self, url: &str) -> bool {
        super::application::outside_url(url)
    }

    fn part(&self, target: &ExternalInstance) -> Option<String> {
        embedded::address(&self.peer.upgrade()?.authority, target)
    }

    fn watchers(
        &self,
        handle: commonfabric_core_ir::identity::Id,
        target: &ExternalInstance,
    ) -> Option<Label> {
        // Nobody can be shown to read the reference while the plan and the
        // members of the target are not known.
        let unknown = Some(Label::default());
        let peer = self.peer.upgrade()?;
        if !peer.active() || !peer.verified.covers(&target.space) {
            return None;
        }
        let Some(directory) = self.directory.upgrade() else {
            return unknown;
        };
        // A handle from the person's home has no lease on its address. Record
        // the space also if the read has to be tried again.
        let mut reads = self.reads.lock().unwrap();
        let sources = reads.upstream.entry((peer.id, *handle.as_bytes()));
        sources.or_default().insert(target.space);
        drop(reads);
        if directory.elsewhere(target.space) {
            return unknown;
        }
        self.with_target(&directory, target.space, |live| {
            live.watchers(&peer, target.instance)
        })
        .unwrap_or(unknown)
    }

    fn project_external(
        &self,
        external: &dyn Fn(
            commonfabric_core_ir::identity::Id,
        ) -> HostResult<
            Option<commonfabric_core_store::instances::ExternalInstance>,
        >,
        homes: &crate::exec_core::roots::Homes,
        reader: &commonfabric_core_exec::VerifiedPlan,
        world: &mut commonfabric_core_exec::World,
        session: &commonfabric_core_exec::cfc::Session,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
        handle: commonfabric_core_ir::identity::Id,
        interface: commonfabric_core_ir::plan::InterfaceId,
        audience: &mut commonfabric_core_kernel::TimedLabel,
        display: bool,
        trail: &super::application::Trail,
    ) -> HostResult<Result<(ExternalInstance, super::application::ProviderExpiry), UnavailableReason>>
    {
        let refused = Ok(Err(UnavailableReason::Refused));
        let Some(peer) = self.peer.upgrade() else {
            self.departed.store(true, Ordering::Relaxed);
            return refused;
        };
        if !peer.active() || !peer.verified.covers(&self.space) {
            self.record_departure(&peer);
            return refused;
        }
        if peer.verified.live(crate::lifecycle::now()).is_err() {
            return refused;
        }
        let Some(target) = external(handle)?
            .or_else(|| homes.external(peer.session.principal, Some(&peer.verified), handle))
        else {
            return refused;
        };
        if target.space == self.space || !peer.verified.covers(&target.space) {
            return refused;
        }
        let Some(directory) = self.directory.upgrade() else {
            return refused;
        };
        // Concurrent recipients share these source turns. A second reader
        // must wait until the first has returned its borrowed reservations.
        let mut reads = self.reads.lock().unwrap();
        // A handle resolved by Home has no local address lease. Record the
        // direct dependency even when the first acquire needs a retry.
        reads
            .upstream
            .entry((peer.id, *handle.as_bytes()))
            .or_default()
            .insert(target.space);
        reads.remote.begin(&peer, display);
        let Some(trail) = trail.leave(*target.instance.as_bytes()) else {
            return Ok(Err(UnavailableReason::Error));
        };
        if directory.elsewhere(target.space) {
            if !display {
                world.withheld.instance(handle, target.space);
                return Ok(Ok((target, super::application::ProviderExpiry(None))));
            }
            let path = vec![self.space];
            let above = trail.outer();
            let key = super::remote::ImageKey::new(&peer, target, reader, interface, path, above);
            let Some(key) = key else {
                return refused;
            };
            let super::remote::RemoteLookup::Ready(image) =
                reads.remote.read(directory.remote.as_ref(), &key)
            else {
                return Ok(Err(reads.absence(&directory, &target)));
            };
            // The provider ended at the levels that were left for it (XSPACE-59).
            // Its image takes no stack here.
            trail.reach(image.levels);
            if image.sources.iter().any(|s| s.space_id == self.space) {
                return Ok(Err(UnavailableReason::Error));
            }
            let LinkReads {
                observed, remote, ..
            } = &mut *reads;
            let view = directory.remote.as_ref();
            if remote.mixes(view, target.space, &image)
                || observed
                    .iter()
                    .any(|(_, head)| remote.contradicts(view, &head.basis()))
            {
                return Ok(Err(UnavailableReason::Syncing));
            }
            // The provider sends another image when this one ends.
            let current = super::application::ProviderExpiry(None);
            let edge = (target.space, handle, interface, audience);
            return Ok(
                match image.project(&peer, reader, world, session, edge, labels) {
                    Some(()) => Ok((target, current)),
                    None => {
                        self.record_departure(&peer);
                        Err(UnavailableReason::Refused)
                    }
                },
            );
        }
        let held = reads.reserved.contains_key(&target.space);
        let Some(turn) = reads.target(&directory, target.space) else {
            let reason = reads.absence(&directory, &target);
            if !display && matches!(reason, UnavailableReason::Syncing) {
                world.withheld.instance(handle, target.space);
            }
            return Ok(Err(reason));
        };
        let Some(remote) = turn.slot.live.as_ref() else {
            return refused;
        };
        // Both the primary projection and inherited owners can consult
        // another space. Return their exact observations to the reader.
        let notes = &remote.notes;
        let previous = notes.observed.take();
        let mut attempt = super::application::Attempt::default();
        attempt.swap(notes);
        let reserved = notes.sources.replace(std::mem::take(&mut reads.reserved));
        let path = notes.held.replace(vec![self.space]);
        let cuts = notes.cuts.take();
        let touched = std::mem::take(&mut reads.remote.touched);
        notes.remote.replace(std::mem::take(&mut reads.remote));
        let result = remote.project_external_handle(
            &peer,
            reader,
            world,
            session,
            (handle, interface, audience),
            target,
            labels,
            &trail,
        );
        // A nested read can lose the recipient and leave an unavailable
        // field in an otherwise successful projection. Both loads of the
        // refresh must then run again for the departed recipient.
        self.record_departure(&peer);
        reads.reserved.extend(notes.sources.replace(reserved));
        notes.held.replace(path);
        notes.cuts.replace(cuts);
        reads.remote = notes.remote.take();
        let images = std::mem::replace(&mut reads.remote.touched, touched);
        reads.remote.touched.extend(&images);
        let observed = notes.observed.replace(previous);
        attempt.swap(notes);
        if held {
            reads.reserved.insert(target.space, turn);
        }
        let sources = reads
            .upstream
            .entry((peer.id, *handle.as_bytes()))
            .or_default();
        sources.extend(observed.keys().copied());
        sources.extend(attempt.all());
        sources.extend(&attempt.busy);
        sources.extend(images);
        sources.remove(&self.space);
        let mut ready = attempt.busy.is_empty();
        reads
            .busy
            .extend(attempt.obstacles().filter(|&s| s != self.space));
        for (space, cut) in observed {
            if cut.cut.image().is_some() {
                continue;
            }
            if let Some(head) = cut.cut.head()
                && reads
                    .observed
                    .get(&space)
                    .is_none_or(|prior| Arc::ptr_eq(prior, &head))
            {
                ready &= !reads
                    .remote
                    .contradicts(directory.remote.as_ref(), &head.basis());
                reads.observed.insert(space, head);
            } else {
                reads.busy.insert(space);
                ready = false;
            }
        }
        match result {
            Some(Ok(expiry)) if ready => Ok(Ok((target, expiry))),
            Some(Err(error)) => Ok(Err(failure(&*error))),
            // Another source on the path is busy or shows a different cut.
            _ if !ready => {
                if !display {
                    world.withheld.instance(handle, target.space);
                }
                Ok(Err(UnavailableReason::Syncing))
            }
            _ => Ok(Err(reads.absence(&directory, &target))),
        }
    }
}

/// Reports a provider that failed, and says what its reader learns.
fn failure(error: &(dyn std::error::Error + Send + Sync + 'static)) -> UnavailableReason {
    if error.is::<super::application::Ended>() {
        return UnavailableReason::Error;
    }
    crate::exec_core::diagnostics::provider(error);
    UnavailableReason::Refused
}

pub(super) enum Invocation {
    Action,
    Export(VerbId),
}

/// A handler in a nested pattern uses its own plan and handler numbers.
/// The directory verifies the path in the mounted view before dispatch.
pub(super) fn applied_control(
    event: &crate::protocol::EventMessage,
) -> Option<commonfabric_core_protocol::statement::Control> {
    let control = crate::lifecycle::statement::read(&event.statement)
        .ok()??
        .control?;
    let at = &control.at;
    (!at.path.is_empty()
        && Some(at.plan) == event.plan
        && event.space == at.space
        && event.instance == at.instance)
        .then_some(control)
}

/// Selects the authenticated engine writer for reviewed actions, row verbs
/// and calls into another space. A mounted browser uses its handler namespace
/// for ordinary input.
pub(super) fn invocation(
    live: &Live,
    peer: &Peer,
    event: &crate::protocol::EventMessage,
    policy: &CreationPolicy,
    sender: bool,
) -> (Option<Invocation>, Option<InstancePlan>) {
    let export = Invocation::Export(VerbId(event.handler));
    if sender
        || !peer.engine
        || peer.session.acts_for
        || !peer.verified.unrestricted()
        || peer.verified.calls_export(event)
    {
        return (Some(export), None);
    }
    let Ok(instance) = event.instance.as_slice().try_into() else {
        return (Some(export), None);
    };
    let Some(installed) = live.instance_plan(peer, instance, None) else {
        return (Some(export), None);
    };
    let route = classify_invocation(live, peer, event, policy, instance, &installed);
    (route, Some(installed))
}

fn classify_invocation(
    live: &Live,
    peer: &Peer,
    event: &crate::protocol::EventMessage,
    policy: &CreationPolicy,
    instance: SpaceId,
    installed: &InstancePlan,
) -> Option<Invocation> {
    let export = Invocation::Export(VerbId(event.handler));
    // Only system verbs bind the worker or delegate to its signing key.
    // A browser must pass the same checks as a directory client.
    if live.application.supplied.contains(installed.hash) {
        return Some(export);
    }
    // Directory subscriptions retain their checked controls for both
    // the root and the member instances they actually delivered.
    let directory_mounted = live
        .application
        .directory_mount(peer, instance, installed.hash);
    if crate::exec_core::is_refresh(event) {
        return directory_mounted.then_some(Invocation::Action);
    }
    if event.handler == commonfabric_core_abi::collaborative::EDIT {
        return directory_mounted.then_some(Invocation::Action);
    }
    if event.plan != Some(installed.hash.0) && applied_control(event).is_some() {
        return Some(Invocation::Action);
    }
    let classify = |plan: &ExecutablePlan| {
        !plan.interface.verbs.contains_key(&VerbId(event.handler))
            || plan.handlers.contains_key(&HandlerId(event.handler))
                && (directory_mounted
                    || live
                        .engine
                        .as_ref()
                        .is_some_and(|e| e.mounted(peer, instance, installed.hash))
                    || !peer
                        .ids
                        .lock()
                        .unwrap()
                        .contains(live.core.space_id(), instance))
    };
    let browser = if let Some(hash) = event.plan
        && hash != installed.hash.0
    {
        live.core
            .executable_bytes(commonfabric_core_ir::plan::PlanHash(hash))
            .ok()
            .flatten()
            .and_then(|bytes| {
                let hash = commonfabric_core_ir::plan::PlanHash(hash);
                live.application
                    .plans
                    .declared(live.core.store(), hash, &bytes)
            })
            // An unknown version can still name a mounted handler. Let its
            // session report PlanChanged before interpreting its arguments.
            .map_or_else(
                || classify(&installed.plan),
                |old| old.header.lineage == installed.plan.header.lineage && classify(&old),
            )
    } else {
        classify(&installed.plan)
    };
    if !browser {
        return Some(export);
    }
    let handler = HandlerId(event.handler);
    // The queue writes rows. The directory writer also creates instances,
    // stages requests, calls the instances that stored references name, writes to the
    // lists that other instances own and evaluates `once` and `agent` calls.
    let directory_only = installed.plan.handlers.get(&handler).is_some_and(|h| {
        h.bound
            && (!h.effects.creates_instances.is_empty()
                || !h.effects.effects.is_empty()
                || h.effects
                    .sends
                    .iter()
                    .any(|target| matches!(target, EventTarget::Space { .. }))
                || calls_references(&installed.plan, h)
                || installed
                    .plan
                    .rules
                    .values()
                    .any(|r| matches!(r.principal, RulePrincipal::Writer { .. })))
    });
    // The queue settles every event it runs. The directory writer can leave
    // one unsettled while it lacks an instance on another server.
    let references = !installed.plan.interface.requires.is_empty()
        && live
            .application
            .directory
            .upgrade()
            .is_some_and(|directory| directory.remote.connected())
        && live.has_presentation(peer, 0, instance, installed);
    // The queue commits only the events of writers.
    let admits_reader = peer.access(live).is_some_and(|role| role < Role::Writer);
    (directory_only
        || admits_reader
        || directory_mounted
        || live.embedding_keys_enabled(&installed.plan)
        || references
        || event.evidence.is_some()
        || peer.verified.paired_bytes(event).is_some()
        || policy.requires_review(installed.hash, &installed.plan, handler)
        || installed.plan.interface.opened_handlers.contains(&handler)
        || live.calls_elsewhere(peer, event, instance, installed)
        || live.writes_elsewhere(peer, event, instance, installed))
    .then_some(Invocation::Action)
}

/// Notes the session rows of the members that a frame changed for `session`.
fn note_members(
    space: &SpaceId,
    core: &mut ExecSpaceCore,
    session: SessionId,
    message: &ServerMessage,
    ids: &mut crate::resolve::SessionIds,
) {
    let ServerMessage::Frame(frame) = message else {
        return;
    };
    for delta in &frame.deltas {
        if let Some(inputs) = core.changed_session_inputs(session, delta.sub_id) {
            ids.session_inputs(*space, delta.sub_id, inputs);
        }
    }
}

/// Whether a handler calls an instance through an interface that none of the
/// plan's `Members` inputs lists. The queue finds a called instance only in the
/// collection of such an input.
fn calls_references(plan: &ExecutablePlan, handler: &HandlerDef) -> bool {
    handler.effects.sends.iter().any(|target| {
        let EventTarget::Member { interface, .. } = *target else {
            return false;
        };
        let members = TypeDef::Reference {
            kind: RefKind::Members { interface },
        };
        !plan
            .inputs
            .values()
            .any(|input| plan.types[input.ty.0 as usize] == members)
    })
}

/// CALL-8. Returns the installed plan where a browser event formed under an
/// earlier plan may run in it. The handler the event names is its retry target
/// (STORE-15), so the event runs that handler or none: both plans must export
/// it as the same verb, and the installed one must take each sent argument,
/// found by its name where both plans state names. Returns the arguments as
/// well, under the numbers of the installed plan.
pub(super) fn upgraded_plan(
    live: &Live,
    peer: &Peer,
    event: &crate::protocol::EventMessage,
    policy: &CreationPolicy,
    current: &InstancePlan,
    action: bool,
) -> HostResult<Option<(PlanHash, Vec<u8>)>> {
    let handler = HandlerId(event.handler);
    if !crate::exec_core::is_refresh(event)
        && let Some(previous) = event.plan
        && current.hash.0 != previous
        && applied_control(event).is_none()
        // Evidence and a paired edit describe the view of the earlier plan.
        && !(action
            && (event.evidence.is_some()
                || peer.verified.paired_bytes(event).is_some()
                || current.plan.interface.reviewed_writers.contains(&handler)))
        && let Some(bytes) = live.core.executable_bytes(PlanHash(previous))?
        && let Some(old) =
            live.application
                .plans
                .declared(live.core.store(), PlanHash(previous), &bytes)
        && let Some(verb) = old.handlers.get(&handler).and_then(|h| h.exported_verb)
        && let Some(arguments) =
            crate::describe::moved_arguments(&old, &current.plan, verb, &event.arguments)
        && current.plan.interface.verbs[&verb].handler == handler
        && !policy.requires_review(current.hash, &current.plan, handler)
        && !current.plan.interface.opened_handlers.contains(&handler)
    {
        return Ok(Some((current.hash, arguments)));
    }
    Ok(None)
}

/// Checks reachable provider plans before loading a viewer's Home.
pub(super) fn any_provider(
    live: &Live,
    peer: &Peer,
    instance: SpaceId,
    plan: &ExecutablePlan,
    matches: impl Fn(&crate::plans::verified::PlanAsset) -> bool,
) -> bool {
    use commonfabric_core_ir::{
        identity::Id,
        plan::{RefKind, TypeDef},
    };
    use commonfabric_core_store::instances::Source;
    let has_edges = |p: &ExecutablePlan| {
        p.inputs.values().any(|input| {
            matches!(
                p.types[input.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Instance { .. }
                }
            )
        })
    };
    if !has_edges(plan) {
        return false;
    }
    let mut pending = vec![instance];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Ok(bindings) = live
            .reader
            .borrow_mut()
            .read(|s| s.bindings(Id::from_bytes(id)))
        else {
            return true;
        };
        for binding in bindings.values() {
            let Source::Instance(edge) = &binding.source else {
                continue;
            };
            let Some(provider) = live.instance_plan(peer, edge.instance, None) else {
                continue;
            };
            if matches(&provider.plan) {
                return true;
            }
            if has_edges(&provider.plan) {
                pending.push(edge.instance);
            }
        }
    }
    false
}

/// The parts of [`Live`] that connecting a browser session needs while the
/// rows of the space are taken out of it.
struct Connecting<'a> {
    space: SpaceId,
    engine: &'a mut Option<Engine>,
    application: &'a mut super::application::Worker,
    generation: u64,
    journal_gap_gen: u64,
}

impl Connecting<'_> {
    /// Opens the engine of this space, if it is not open, and connects the
    /// browser session of `peer` to its queue. Returns whether the queue has
    /// room for the session.
    fn connect(
        self,
        peer: &Arc<Peer>,
        mut store: Store,
        root: Option<Instance>,
        event: bool,
        writing: bool,
    ) -> HostResult<(Store, bool)> {
        let actor = peer.session.principal;
        if self.engine.is_none() {
            let directory = self
                .application
                .directory
                .upgrade()
                .ok_or("Directory stopped")?;
            let (mut engine, writer) = Engine::open(
                store,
                &directory,
                root,
                actor,
                peer.limits.clone(),
                self.generation,
                self.application.space.get_mut().take(),
                &self.application.plans,
            )?;
            engine.journal_gap_gen = self.journal_gap_gen;
            store = writer;
            *self.engine = Some(engine);
        }
        let engine = self.engine.as_mut().unwrap();

        let paused = engine.paused.as_mut().expect("paused engine");
        // A draft refresh is admitted through the same queue as a write.
        if event {
            paused.refresh_admission(&mut store, &engine.queue, |bound| {
                self.application.return_ingress(bound)
            })?;
        }
        if writing || !engine.clients.contains_key(&peer.id) {
            engine
                .core
                .get_mut()
                .prepare_writer(&mut store, paused.labels_mut(), actor)?;
        }
        let queue = &engine.queue;
        engine.clients.retain(|_, c| {
            let live = c
                .peer
                .upgrade()
                .is_some_and(|p| p.active() && !p.closed.is_cancelled());
            if !live {
                engine
                    .core
                    .get_mut()
                    .authorities()
                    .remove(&c.session.acting.id);
                engine
                    .core
                    .get_mut()
                    .directory_links()
                    .remove(&c.session.acting.id);
                queue.disconnect(&c.session);
            }
            live
        });
        if let std::collections::btree_map::Entry::Vacant(slot) = engine.clients.entry(peer.id) {
            let Some((session, output)) =
                queue.connect(actor, PrincipalId(peer.session.session_signing_key))
            else {
                return Ok((store, false));
            };
            let (_, reader) = crate::exec_core::Receipts::attach(&store, engine.core.get_mut())?;
            session
                .delivery
                .get_or_init(|| (peer.verified.clone(), reader));
            engine
                .core
                .get_mut()
                .authorities()
                .insert(session.acting.id, peer.verified.clone());
            engine.core.get_mut().directory_links().insert(
                session.acting.id,
                Arc::new(Destinations {
                    session: peer.id,
                    departed: Default::default(),
                    columns: peer.columns.clone(),
                    reads: engine.link_reads.clone(),
                    peer: Arc::downgrade(peer),
                    space: self.space,
                    directory: self.application.directory.downgrade(),
                }),
            );
            slot.insert(Client {
                peer: Arc::downgrade(peer),
                session,
                output,
                presence_position: None,
            });
        }
        Ok((store, true))
    }
}

impl Live {
    pub(super) fn attach_head(&mut self, directory: &Shared) -> HostResult<()> {
        let id = self.core.space_id();
        let mut engine = match self.application.space.take() {
            Some(engine) if engine.head_reader().load().is_none() => engine,
            previous => {
                self.application.space.replace(previous);
                super::application::Worker::engine()
            }
        };
        engine.open_directory(self.core.store(), id)?;
        if self.application.home {
            engine.directory_home(&mut self.core, &directory.homes, &self.application.plans)?;
        }
        directory.heads.insert(id, engine.head_reader());
        self.application.pages.replace(engine.pages());
        self.application.space.replace(Some(engine));
        Ok(())
    }

    /// A history command can follow the last unsubscribe on the same
    /// connection. Its reply comes from the directory after this engine
    /// retires. Only detach its caller if the old engine owes it nothing.
    pub(super) fn detach_idle_history_caller(&mut self, peer: &Peer) {
        let Some(engine) = &mut self.engine else {
            return;
        };
        if let Some(client) = engine.clients.get(&peer.id)
            && client.output.is_empty()
            && client.session.output_drained()
            && engine
                .core
                .get_mut()
                .subscription_requests(client.session.acting.id)
                .is_empty()
        {
            engine.clients.remove(&peer.id);
        }
    }

    /// Replaces installation state after a change of code or authority.
    pub(super) fn retire_engine(&mut self) -> HostResult<()> {
        let directory = self
            .application
            .directory
            .upgrade()
            .ok_or("Directory stopped")?;
        self.attach_head(&directory)?;
        self.application.clear_page();
        self.application.call_reads.clear();
        self.application.leases.clear();
        // Another plan may have none of the calls that read other spaces.
        for creator in self.application.creators.values_mut() {
            creator.forget_reads();
        }
        self.engine = None;
        // A role or installation change may leave unaffected windows open.
        // Transfer their demands even if they need no new projection.
        let engine = self
            .application
            .space
            .get_mut()
            .as_ref()
            .ok_or("Missing replacement engine")?;
        for subscriber in self.subscribers.values_mut() {
            for read in subscriber
                .demands
                .values_mut()
                .filter_map(|d| d.application.as_mut())
            {
                read.window.lease.reattach(engine);
            }
        }
        Ok(())
    }

    pub(super) fn with_space_engine<T>(
        &self,
        f: impl FnOnce(&mut ExecSpaceCore) -> HostResult<T>,
    ) -> HostResult<T> {
        if let Some(queue) = &self.engine {
            f(&mut queue.core.borrow_mut())
        } else {
            let mut engine = self.application.space.borrow_mut();
            f(engine.as_mut().ok_or("Missing space engine")?)
        }
    }

    /// A queue's image and search ordinals belong to its installed root.
    pub(super) fn retire_replaced_root(&mut self, root: Option<Instance>) -> HostResult<()> {
        if self
            .engine
            .as_ref()
            .is_some_and(|engine| engine.landing != root)
        {
            self.retire_engine()?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn engine_turn(
        mut self,
        peer: &Arc<Peer>,
        message: ClientMessage,
        once_sent: Option<&mut bool>,
        policy: &CreationPolicy,
        permit: &mut Option<crate::interconnect::WritePermit>,
        refused: &mut Option<crate::interconnect::GateRefusal>,
        repeats: &mut bool,
    ) -> HostResult<Self> {
        let id = self.core.space_id();
        let root = self.reader.borrow_mut().read(|s| s.root_instance())?;
        let once = once_sent.is_some();
        let one_shot = match &message {
            ClientMessage::Subscribe(m) => {
                let available = {
                    let subs = peer.subs.lock().unwrap();
                    match subs.get(&m.sub_id) {
                        None => {
                            subs.len() < peer.limits.max_subscriptions_per_session
                                && !peer.reserved_for_retry(id, m.sub_id, once)
                        }
                        // Only the owning queue may replace a resumed baseline.
                        Some(space) => {
                            !once
                                && space == &id
                                && !self
                                    .subscribers
                                    .get(&peer.id)
                                    .is_some_and(|s| s.demands.contains_key(&m.sub_id))
                        }
                    }
                };
                if !available {
                    peer.refuse(&crate::http::socket::Request::View(
                        message,
                        Default::default(),
                    ));
                    return Ok(self);
                }
                once.then_some(m.sub_id)
            }
            _ => None,
        };
        let target = match &message {
            ClientMessage::Subscribe(m) => Some(m.instance.as_slice()),
            ClientMessage::Event(m) => Some(m.instance.as_slice()),
            _ => None,
        };
        if let Some(bytes) = target
            && bytes
                .try_into()
                .ok()
                .is_none_or(|id| self.inspect_plan(peer, id, |_, _| ()).is_none())
        {
            let request = crate::http::socket::Request::View(message, Default::default());
            self.refuse(peer, &request, None);
            return Ok(self);
        }
        let target = target.map(<[u8; 32]>::try_from).transpose()?;
        let writing =
            matches!(&message, ClientMessage::Event(m) if !crate::exec_core::is_refresh(m));
        let scan = match (&message, target) {
            (ClientMessage::Event(event), Some(instance))
                if event.handler == commonfabric_core_abi::collaborative::EDIT =>
            {
                self.edit_scan(peer, instance)?
            }
            _ => None,
        };
        self.retire_replaced_root(root)?;
        // The edit's frame precedes any changes its rules publish to the
        // same page. Hold both until the scan completes (CLIENT-16).
        let stage = scan.map(|_| super::routing::StageGuard::begin(id, peer, &self));
        let (store, resume) = self.core.pause_rows()?;
        let opening = self.engine.is_none();
        let event = matches!(message, ClientMessage::Event(_));
        let connecting = Connecting {
            space: id,
            engine: &mut self.engine,
            application: &mut self.application,
            generation: self.generation,
            journal_gap_gen: self.journal_gap_gen,
        };
        let (mut store, connected) = connecting.connect(peer, store, root, event, writing)?;
        if !connected {
            drop(stage);
            peer.refuse(&crate::http::socket::Request::View(
                message,
                Default::default(),
            ));
            self.core = SpaceInstance::open(store, policy.sender_role)?;
            policy.configure(&mut self.core);
            return Ok(self);
        }
        let engine = self.engine.as_mut().unwrap();
        let paused = engine.paused.as_mut().expect("paused engine");
        let queue = &engine.queue;
        let subscription = match &message {
            ClientMessage::Subscribe(m) if !once => Some(m.sub_id),
            ClientMessage::Unsubscribe(m) => {
                peer.subs.lock().unwrap().remove(&m.sub_id);
                peer.forget_refused(id, m.sub_id);
                peer.rooms.lock().unwrap().retain(|e| e.sub_id != m.sub_id);
                None
            }
            _ => None,
        };

        let size = message.encode()?.len();
        if writing {
            paused.begin_directory_event();
            for id in self.subscribers.keys() {
                if let Some(client) = engine.clients.get(id) {
                    paused
                        .directory_frames()
                        .insert(client.session.acting.id, None);
                }
            }
        }
        let session = &engine.clients[&peer.id].session;
        if matches!(message, ClientMessage::Event(_))
            && !paused.directory_frames().contains_key(&session.acting.id)
        {
            session.expect_reply();
        }
        let mode = if one_shot.is_some() {
            crate::queue::ViewMode::Once
        } else {
            crate::queue::ViewMode::Live
        };
        queue.request_with_mode(
            session.clone(),
            message,
            size,
            mode,
            scan.map(|handler| crate::queue::RuleScan {
                handler,
                paused,
                store: &mut store,
            }),
        )?;
        if writing {
            let directory = self
                .application
                .directory
                .upgrade()
                .ok_or("Directory stopped")?;
            engine.publication = directory.stage_engine_rules(&store, id, peer)?;
        }
        let store = Self::pump_with_permit(
            &mut self.engine,
            store,
            self.generation,
            writing.then_some(permit),
            writing.then_some(refused),
        )?;
        let engine = self.engine.as_mut().expect("active engine");
        if let Some(sub) = subscription {
            let session = engine.clients[&peer.id].session.acting.id;
            let opened = engine.paused().is_subscribed(session, sub);
            let core = engine.core.get_mut();
            let refused = crate::queue::SpaceCore::refused_views(core, session);
            if (opened || refused.contains(&sub))
                && let Some((old, space)) = peer.gives_way(sub)
                && space == id
            {
                crate::queue::SpaceCore::forget_refused(core, session, old);
                peer.forget_refused(id, old);
            }
            let mut subs = peer.subs.lock().unwrap();
            if !refused.contains(&sub) {
                peer.forget_refused(id, sub);
                if opened {
                    subs.insert(sub, id.to_vec());
                }
            } else {
                subs.remove(&sub);
                if let Some(extra) = peer.refused_at(id, sub, &refused, subs.len()) {
                    crate::queue::SpaceCore::forget_refused(core, session, extra);
                }
            }
        }
        if let (Some(sub), Some(sent)) = (one_shot, once_sent) {
            // Only a First registers this one-shot view on the connection.
            *sent = peer.ids.lock().unwrap().end(id, sub);
        }
        if opening {
            self.core = SpaceInstance::open(store, policy.sender_role)?;
            policy.configure(&mut self.core);
        } else {
            self.core = resume(store)?;
        }
        if refused.is_some() {
            return Ok(self);
        }
        if writing {
            if let Some(permit) = permit.take()
                && let Err(r) = permit.finish()
            {
                *refused = Some(r);
                return Ok(self);
            }
            let mut frames = BrowserFrames::new();
            let mut replies = Vec::new();
            let origin = engine.paused().take_directory_origin();
            let mut pending = std::mem::take(engine.paused().directory_frames());
            for (&id, client) in &engine.clients {
                let Some(Some(frame)) = pending.remove(&client.session.acting.id) else {
                    continue;
                };
                if id == peer.id {
                    replies = frame.outcomes;
                }
                if !frame.deltas.is_empty() {
                    frames.insert(
                        id,
                        FrameDelivery {
                            deltas: frame.deltas,
                            dictionaries: frame.dictionaries,
                        },
                    );
                }
            }
            let unread = engine.core.borrow().take_unread();
            if let Some(space) = unread {
                let directory = self.application.directory.upgrade();
                *repeats = directory.is_some_and(|directory| directory.returns(space));
                self.finish_links();
                self.notes.forget_reads();
            }
            self.release_frames(
                replies.into_iter().map(|reply| (peer.as_ref(), reply)),
                frames,
                true,
                None,
                super::routing::Publication::Application(
                    target.ok_or("Missing event instance")?,
                    vec![],
                    origin,
                    None,
                ),
            )?;
            if let Some(stage) = stage {
                self = self.drain_issues(Some(peer), policy)?.0;
                stage.flush();
            }
        }
        Ok(self)
    }

    pub(super) fn bindings_changed(mut self, policy: &CreationPolicy) -> HostResult<Self> {
        self.application.clear_page();
        self.application.call_reads.clear();
        let Some(engine) = &mut self.engine else {
            self.retire_engine()?;
            return Ok(self);
        };
        engine.landing = self.core.store().read(|s| s.root_instance())?;
        engine.writer().bind_directory_instances(&self.core)?;
        let (mut store, resume) = self.core.pause_rows()?;
        let labels = engine.writer().refresh_binding_labels(&mut store)?;
        engine.paused().replace_labels(labels);
        self.core = resume(store)?;
        engine.worlds.run_tracked(|worlds, _| {
            worlds.invalidate_bindings();
            Ok(())
        })?;
        for client in engine.clients.values() {
            engine.queue.source_changed(client.session.acting.id);
        }
        self = self.sync_external(policy)?;
        let (store, resume) = self.core.pause_rows()?;
        self.core = resume(Self::pump(&mut self.engine, store, self.generation)?)?;
        Ok(self)
    }

    /// Sends the outcome of an event again, together with what the event left in
    /// the tab of `peer`. Without a page that shows the instance it sends
    /// nothing.
    pub(super) fn answer_again(
        mut self,
        peer: &Peer,
        kept: Kept,
        receipt: call::Outcome<call::ReceivedReason>,
    ) -> HostResult<Self> {
        let outcome = EventOutcome {
            client_event_id: kept.event.clone(),
            kind: Outcome::Receipt(Box::new(receipt)),
        };
        if self.return_again(peer, &kept) {
            let publication = Publication::Session(kept.instance, DeliveryOrigin::Other);
            self.release([(peer, outcome)], true, None, publication)?;
            return Ok(self);
        }
        let Some(engine) = &mut self.engine else {
            return Ok(self);
        };
        let Some(client) = engine.clients.get(&peer.id) else {
            return Ok(self);
        };
        let session = client.session.acting.id;
        if !engine.core.get_mut().return_again(session, kept) {
            return Ok(self);
        }
        engine.paused().repeat(Some((session, outcome)));
        engine.queue.source_changed(session);
        let (store, resume) = self.core.pause_rows()?;
        self.core = resume(Self::pump(&mut self.engine, store, self.generation)?)?;
        if let Some(engine) = &mut self.engine {
            engine.paused().repeat(None);
        }
        Ok(self)
    }

    // A caller can lose read access through its own committed action.
    // Detach this space and include its subscription ends with the receipt.
    pub(super) fn withdraw_reader(
        self,
        peer: &Peer,
        policy: &CreationPolicy,
        ended: &mut Vec<(u32, u32)>,
    ) -> HostResult<Self> {
        if !peer.read_access(&self).is_some_and(|r| r.can_read()) {
            self.end_browser_reads(peer, ended);
            return self.disconnect(peer.id, policy);
        }
        Ok(self)
    }

    fn end_browser_reads(&self, peer: &Peer, ended: &mut Vec<(u32, u32)>) {
        peer.update_presence(self.core.space_id(), |reads| *reads = Default::default());
        if let Some(engine) = &self.engine
            && let Some(client) = engine.clients.get(&peer.id)
        {
            *ended = engine
                .core
                .borrow()
                .subscription_requests(client.session.acting.id);
            forget_mounts(peer, &mut peer.subs.lock().unwrap(), ended);
        }
    }

    /// A shell can submit deletion on a different session from its mounted
    /// view. End every mount without closing the socket carrying the receipt.
    pub(super) fn detach_browsers(&mut self, proposer: &Peer, ended: &mut Vec<(u32, u32)>) {
        let Some(engine) = &self.engine else { return };
        for peer in engine.clients.values().filter_map(|c| c.peer.upgrade()) {
            if peer.id == proposer.id {
                self.end_browser_reads(&peer, ended);
            } else {
                let mut reads = Vec::new();
                self.end_browser_reads(&peer, &mut reads);
                self.end_subscriptions(&peer, &reads);
            }
        }
        if let Some(engine) = &mut self.engine {
            engine.clients.clear();
        }
    }

    /// Designation binds the space's open wishes to this instance. As with
    /// a membership change, keep the caller's deltas for its receipt.
    pub(super) fn root_designated(
        mut self,
        policy: &CreationPolicy,
        author: &Peer,
        frames: &mut BrowserFrames,
        ended: &mut BrowserEnds,
    ) -> HostResult<Self> {
        let Some(engine) = &mut self.engine else {
            return self.advance_image(policy);
        };
        let root = self.core.store().read(|s| s.root_instance())?;
        if !root.is_some_and(|root| engine.writer().can_publish_root(root.plan)) {
            // A plan installed only as a library needs a new set of assets.
            // Keep the old mounts until the permit confirms the change.
            ended.take(engine);
            self.retire_engine()?;
            return self.advance_image(policy);
        }
        engine.administrative_reply = Some((author.id, Default::default()));
        self = self.bindings_changed(policy)?;
        self.take_administrative_reply(author.id, frames);
        Ok(self)
    }

    fn take_administrative_reply(&mut self, author: SpaceId, frames: &mut BrowserFrames) {
        if let Some(engine) = &mut self.engine
            && let Some((_, pending)) = engine.administrative_reply.take()
            && !pending.deltas.is_empty()
        {
            frames.insert(author, *pending);
        }
    }

    pub(super) fn membership_changed(
        self,
        policy: &CreationPolicy,
        author: SpaceId,
        frames: &mut BrowserFrames,
    ) -> HostResult<Self> {
        let change = self
            .core
            .store()
            .last_member_change()?
            .ok_or("Missing membership change")?;
        self.refresh_membership(policy, author, frames, &[change])
    }

    /// Publish every affected subject before readers see the application's rows.
    pub(super) fn refresh_membership(
        mut self,
        policy: &CreationPolicy,
        author: SpaceId,
        frames: &mut BrowserFrames,
        changes: &[commonfabric_core_store::members::Change],
    ) -> HostResult<Self> {
        if let Some(engine) = &mut self.engine {
            engine.administrative_reply = Some((author, Default::default()));
        }
        self.application.clear_page();
        let subjects: Vec<_> = changes.iter().map(|change| change.subject).collect();
        if let Some(engine) = &mut self.engine {
            let (mut store, resume) = self.core.pause_rows()?;
            let paused = engine.paused.as_mut().expect("paused engine");
            for &subject in &subjects {
                if let Subject::Principal(actor) = subject {
                    engine
                        .core
                        .get_mut()
                        .update_reader(&mut store, paused.labels_mut(), actor)?;
                }
            }
            self.core = resume(store)?;
        }
        self.with_space_engine(|engine| {
            engine.publish_authority(
                self.core.store(),
                &commonfabric_core_store::labels::LabelStore::open(self.core.store())?,
                &subjects,
            )
        })?;
        self = self.sync_external(policy)?;
        for change in changes {
            if change.after > change.before {
                self = self.creators_promoted(change, policy)?;
            }
        }
        if let Some(engine) = &mut self.engine {
            for client in engine.clients.values() {
                if let Some(peer) = client.peer.upgrade() {
                    let own = self.core.role(peer.session.principal);
                    let members = SpaceRoles::new(self.core.store().members());
                    if !own.is_some_and(Role::can_read)
                        && peer.access_by(&engine.id, &members).is_none()
                    {
                        peer.update_presence(engine.id, |reads| *reads = Default::default());
                        peer.closed.cancel();
                    } else {
                        engine.queue.source_changed(client.session.acting.id);
                    }
                }
            }
            let (store, resume) = self.core.pause_rows()?;
            self.core = resume(Self::pump(&mut self.engine, store, self.generation)?)?;
        }
        self.take_administrative_reply(author, frames);
        Ok(self)
    }

    pub(super) fn refresh_home(
        self,
        homes: std::collections::BTreeSet<SpaceId>,
        _policy: &CreationPolicy,
    ) -> HostResult<Self> {
        let mut live = self.refresh_sessions(|peer, _, reads| {
            homes.iter().any(|&home| peer.uses_home(home)) || !reads.is_disjoint(&homes)
        })?;
        live.publish_home(homes)?;
        Ok(live)
    }

    /// Evaluates the views again whose inputs changed with the clock alone
    /// (T-VIEW-20). `now` is in seconds.
    pub(super) fn refresh_clock(self, now: i64) -> HostResult<Self> {
        let mut live = self.refresh_sessions(|_, expiry, _| expiry.passed(now))?;
        live.publish_clock(now)?;
        Ok(live)
    }

    /// Evaluates the pages again that ask for one of the `responses`, whose
    /// requests could not be made. No commit tells them.
    pub(super) fn refresh_unsent(
        self,
        responses: &std::collections::BTreeSet<crate::connectors::UnsentKey>,
    ) -> HostResult<Self> {
        let Some(engine) = &self.engine else {
            return Ok(self);
        };
        let core = engine.core.borrow();
        let clients = engine.clients.iter();
        let asking = clients
            .filter(|(_, client)| core.asks_for(client.session.acting.id, responses))
            .map(|(&id, _)| id)
            .collect::<std::collections::BTreeSet<_>>();
        drop(core);
        self.refresh_sessions(|peer, _, _| asking.contains(&peer.id))
    }

    /// The last second for which every subscription's release is current.
    pub(super) fn view_expiry(&self) -> super::application::ProviderExpiry {
        let mut expiry = super::application::ProviderExpiry::default();
        let subscribers = self.subscribers.values();
        for subscriber in subscribers.filter(|s| s.peer.strong_count() > 0) {
            for read in subscriber
                .demands
                .values()
                .filter_map(|d| d.application.as_ref())
            {
                expiry.include(read.expiry);
            }
        }
        if let Some(engine) = &self.engine {
            let core = engine.core.borrow();
            for client in engine.clients.values() {
                if client.peer.upgrade().is_some_and(|peer| peer.active()) {
                    expiry.include(core.session_expiry(client.session.acting.id));
                }
            }
        }
        expiry
    }

    /// Renders the queued sessions that `stale` selects from their peer, the
    /// expiry of their views, and the spaces that they read.
    fn refresh_sessions(
        mut self,
        stale: impl Fn(
            &Peer,
            super::application::ProviderExpiry,
            &std::collections::BTreeSet<SpaceId>,
        ) -> bool,
    ) -> HostResult<Self> {
        if let Some(engine) = &mut self.engine {
            // Refreshing one source renders the entire session. Reserve the
            // wrapper and its other inputs as well as the source that changed.
            // Otherwise a busy sibling can look like a withdrawn projection.
            let mut waiting = std::collections::BTreeSet::new();
            let mut needed = std::collections::BTreeSet::new();
            let mut pending = Vec::new();
            for (&id, client) in &engine.clients {
                let Some(peer) = client.peer.upgrade().filter(|p| p.active()) else {
                    continue;
                };
                let session = client.session.acting.id;
                let core = engine.core.borrow();
                let mut reads = std::collections::BTreeSet::new();
                let mut inputs = std::collections::BTreeSet::new();
                for target in core.session_targets(session) {
                    let direct = self
                        .application
                        .leases
                        .get(target)
                        .map(|lease| &lease.space);
                    reads.extend(direct.copied());
                    if let crate::exec_core::Target::Handle(handle) = target {
                        inputs.extend(direct.copied());
                        if let Some(upstream) = engine.upstream.get(&(id, *handle)) {
                            inputs.extend(upstream);
                        }
                    }
                }
                reads.extend(inputs.iter().copied());
                if stale(&peer, core.session_expiry(session), &reads) {
                    needed.extend(inputs.iter().copied());
                    pending.push((session, inputs));
                }
            }
            if let Some(directory) = self.application.directory.upgrade() {
                for &source in &needed {
                    if self.notes.sources.get_mut().contains_key(&source) {
                        continue;
                    }
                    match directory.available(source) {
                        Ok(turn) => {
                            self.notes.sources.get_mut().insert(source, turn);
                        }
                        Err(super::create::Unavailable::Busy) => {
                            waiting.insert(source);
                        }
                        Err(super::create::Unavailable::Refused(_)) => {}
                    }
                }
            }
            self.notes.busy_sources.get_mut().extend(&waiting);
            // A retry reserves the inputs that were free as well.
            if !waiting.is_empty() {
                self.notes.remote_dependencies.get_mut().extend(&needed);
            }
            for (session, inputs) in pending {
                if inputs.is_disjoint(&waiting) {
                    engine.queue.source_changed(session);
                }
            }
            let (store, resume) = self.core.pause_rows()?;
            engine.link_reads.lock().unwrap().reserved =
                std::mem::take(self.notes.sources.get_mut());
            self.core = resume(Self::pump(&mut self.engine, store, self.generation)?)?;
            *self.notes.sources.get_mut() = std::mem::take(
                &mut self
                    .engine
                    .as_ref()
                    .unwrap()
                    .link_reads
                    .lock()
                    .unwrap()
                    .reserved,
            );
        }
        Ok(self)
    }

    fn pump(
        slot: &mut Option<Engine>,
        store: commonfabric_core_store::binding::Store,
        generation: u64,
    ) -> HostResult<Store> {
        Self::pump_with_permit(slot, store, generation, None, None)
    }

    fn pump_with_permit(
        slot: &mut Option<Engine>,
        store: commonfabric_core_store::binding::Store,
        generation: u64,
        mut permit: Option<&mut Option<crate::interconnect::WritePermit>>,
        refused: Option<&mut Option<crate::interconnect::GateRefusal>>,
    ) -> HostResult<Store> {
        let engine = slot.take().expect("active engine");
        let taken = permit.as_deref_mut().and_then(Option::take);
        let (engine, store, remaining, gate_refusal) = engine.pump(store, generation, taken)?;
        if let Some(slot_permit) = permit {
            *slot_permit = remaining;
        }
        if let (Some(out), Some(r)) = (refused, gate_refusal) {
            *out = Some(r);
        }
        *slot = Some(engine);
        Ok(store)
    }
}

impl Engine {
    #[allow(clippy::too_many_arguments)]
    fn open(
        mut store: Store,
        directory: &Shared,
        root: Option<Instance>,
        actor: PrincipalId,
        limits: Limits,
        generation: u64,
        existing: Option<ExecSpaceCore>,
        plans: &SpacePlans,
    ) -> HostResult<(Self, Store)> {
        let policy = &directory.policy;
        let founder = store.root_founder()?.unwrap_or(actor);
        let space = SpaceInstance::open(store, policy.sender_role)?;
        let assets = PlanAssets::directory(&space, root, plans)?;
        let seed = match root.and_then(|r| Some((r.plan, assets.root(r.plan)?))) {
            Some((hash, asset)) => {
                let plan = asset.installed.verified().executable();
                install::bindings(space.store(), plan, hash)?
            }
            None => Default::default(),
        };
        let id = space.space_id();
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
        let config = SpaceConfig {
            id: id.to_vec(),
            database: Default::default(),
            limits,
        };
        let queue = config.queue(true)?;
        let members = super::application::Members::new(&space, &assets)?;
        let mut core = if let Some(mut core) = existing {
            core.configure_directory(assets, principals, seed);
            core
        } else {
            ExecSpaceCore::new(assets, principals, seed)
        };
        #[cfg(test)]
        {
            core.before_invoke = policy.before_invoke.clone();
        }
        // Recovery also opens a new engine to replay admitted events.
        core.bind_effects(directory.effects.clone());
        core.bind_columns(directory.columns.clone());
        core.bind_answers(directory.answers.clone());
        core.opening_actor(actor);
        core.bind_directory_instances(&space)?;
        store = space.into_store()?;
        core.route_roots(
            id,
            commonfabric_core_exec::roles::SpaceRoles::new(store.members()),
            directory.homes.clone(),
        );
        let running = Running::from_store(store, &config, &mut core, &queue, Some(generation))?;
        let (writer, paused) = running.pause();
        directory.heads.insert(id, core.head_reader());
        if core
            .head_reader()
            .load()
            .is_some_and(|head| head.has_home())
        {
            core.mount_home(PrincipalId(id), core.head_reader());
        }
        Ok((
            Engine {
                journal_gap_gen: 0,
                administrative_reply: None,
                id,
                landing: root,
                queue,
                worlds: core.worker(&directory.worlds, id)?,
                core: Box::new(core.into()),
                members,
                paused: Some(Box::new(paused)),
                publication: None,
                editors_behind: false,
                clients: BTreeMap::new(),
                link_reads: Default::default(),
                upstream: Default::default(),
            },
            writer,
        ))
    }

    pub(super) fn mount_home(&self, id: SpaceId) {
        let mut core = self.core.borrow_mut();
        let reader = core.head_reader();
        core.mount_home(PrincipalId(id), reader);
    }

    /// Sends a synced directory batch through the same worker and release
    /// machinery as a queued browser event, preserving all live recipients.
    pub(super) fn committed(
        mut self,
        mut store: Store,
        mut state: Option<commonfabric_core_store::sequencer::SequencerState>,
        report: Option<commonfabric_core_store::sequencer::BatchReport>,
        mut labels: commonfabric_core_store::labels::LabelStore,
        combine: std::collections::BTreeSet<SpaceId>,
        origin: DeliveryOrigin,
    ) -> HostResult<(
        Self,
        Store,
        Option<commonfabric_core_store::sequencer::SequencerState>,
        BrowserFrames,
    )> {
        use commonfabric_core_store::sequencer::{BatchLimits, Sequencer};
        self.worlds.clone().run_tracked(move |worlds, interrupted| {
            let source = self
                .members
                .as_ref()
                .map(super::application::Members::source);
            // Reads can resume the queue before its next admission. Return
            // the writer claim with both positions and the coarse clock.
            let current = match &mut state {
                Some(state) if state.holds(&store)? => state,
                _ => state.insert(commonfabric_core_store::sequencer::SequencerState::open(
                    &mut store,
                    BatchLimits::default(),
                )?),
            };
            let paused = self.paused.as_mut().expect("paused engine");
            paused.sequencing().take_newer_epoch(current);
            let mut sequencer = Sequencer::resume(&mut store, paused.sequencing());
            // A refresh changes only the tab's controls at the current head.
            let report =
                report.unwrap_or_else(|| commonfabric_core_store::sequencer::BatchReport {
                    durable: sequencer.durable().clone(),
                    ..Default::default()
                });
            let mut run = || {
                self.core.get_mut().row_committed(
                    crate::queue::SpaceResources {
                        sequencer: &mut sequencer,
                        labels: &mut labels,
                        admission_work: Default::default(),
                        worlds,
                    },
                    &report,
                    Default::default(),
                )
            };
            let mut delivery = if let Some(source) = source {
                commonfabric_core_exec::client::member::with_source(source, run)?
            } else {
                run()?
            };
            self.paused().replace_labels(labels);
            let mut frames = BTreeMap::new();
            for (&peer, client) in &self.clients {
                let id = client.session.acting.id;
                if delivery.disconnect.contains(&id) {
                    if let Some(peer) = client.peer.upgrade() {
                        peer.closed.cancel();
                    }
                    continue;
                }
                let ended = delivery
                    .refusals
                    .iter()
                    .filter_map(|(session, first)| (*session == id).then_some(first))
                    .collect::<Vec<_>>();
                let frame = delivery.frames.remove(&id);
                // CLIENT-16 joins checked browser deltas with the same
                // recipient's directory projections and any receipt.
                if combine.contains(&peer)
                    && ended.is_empty()
                    && let Some(frame) = frame
                {
                    frames.insert(peer, frame);
                } else if frame.is_some() || !ended.is_empty() {
                    let frame = frame.unwrap_or_default();
                    client.session.enqueue_with_origin(
                        ServerMessage::Frame(crate::protocol::FrameMessage {
                            deltas: frame.deltas,
                            dictionaries: frame.dictionaries,
                            ..Default::default()
                        }),
                        &ended,
                        None,
                        origin,
                    );
                }
                for (session, stream) in &delivery.streams {
                    if *session == id {
                        client.session.send(ServerMessage::Stream(stream.clone()));
                    }
                }
                for first in ended {
                    client.session.unsubscribed(first.sub_id);
                    self.end(client, first.sub_id)?;
                }
                for reopen in &delivery.reopens {
                    if reopen.session == id {
                        let sub_id = reopen.sub_id;
                        client.session.expect_reply();
                        client
                            .session
                            .reopen(sub_id, reopen.request_id, reopen.wait);
                        self.end(client, sub_id)?;
                    }
                }
            }
            self.editors_behind = true;
            let store = self.drain(
                store,
                worlds,
                report.durable.generation,
                interrupted,
                None,
                None,
            )?;
            Ok((self, store, state, frames))
        })
    }

    /// Removes a view from the queue after the core has ended it.
    fn end(&self, client: &Client, sub_id: u32) -> HostResult<()> {
        let message = crate::protocol::UnsubscribeMessage { sub_id };
        let message = ClientMessage::Unsubscribe(message);
        self.queue.request(client.session.clone(), message, 0)
    }

    fn pump(
        mut self,
        store: commonfabric_core_store::binding::Store,
        generation: u64,
        mut permit: Option<crate::interconnect::WritePermit>,
    ) -> HostResult<(
        Self,
        commonfabric_core_store::binding::Store,
        Option<crate::interconnect::WritePermit>,
        Option<crate::interconnect::GateRefusal>,
    )> {
        self.worlds.clone().run_tracked(move |worlds, interrupted| {
            // Move only the affected demands on unwind. The engine still owns
            // the clients and cancels their connections when it drops.
            let mut refused = None;
            let store = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                self.drain(
                    store,
                    worlds,
                    generation,
                    interrupted,
                    Some(&mut permit),
                    Some(&mut refused),
                )
            }))
            .unwrap_or_else(|panic| {
                if let Some(batch) = interrupted {
                    batch.subscriptions =
                        Some(self.core.get_mut().take_subscriptions(&batch.batch.events));
                }
                std::panic::resume_unwind(panic)
            })?;
            Ok((self, store, permit, refused))
        })
    }

    fn drain(
        &mut self,
        store: commonfabric_core_store::binding::Store,
        worlds: &mut Worlds,
        generation: u64,
        interrupted: &mut Option<Interrupted>,
        mut permit: Option<&mut Option<crate::interconnect::WritePermit>>,
        mut refused: Option<&mut Option<crate::interconnect::GateRefusal>>,
    ) -> HostResult<commonfabric_core_store::binding::Store> {
        let queue = &self.queue;
        let mut running = self.paused.take().unwrap().resume(store);
        if std::mem::take(&mut self.editors_behind) {
            running.directory_wrote(self.core.get_mut(), worlds);
        }
        loop {
            while let Some(step) = queue.take_step() {
                if let Some(batch) = step.batch() {
                    *interrupted = Some(Interrupted {
                        prior: running.durable_batch()?,
                        batch,
                        limits: queue.limits.clone(),
                        retry: None,
                        subscriptions: None,
                    });
                }
                let source = self
                    .members
                    .as_ref()
                    .map(super::application::Members::source);
                let run = || running.step(queue, self.core.get_mut(), worlds, step);
                if let Some(source) = source {
                    commonfabric_core_exec::client::member::with_source(source, run)?;
                } else {
                    run()?;
                }
                *interrupted = None;
            }
            // Every client observes the commit only after its rule causes
            // are durable and the dependent turns have been reserved.
            if let Some(publication) = self.publication.take() {
                publication.publish(running.store(), self.id)?;
            }
            // Finalize the write permit after commit durability and BEFORE
            // flushing any engine replies or deltas to connected peers (P1-1).
            if let Some(p) = permit.as_deref_mut()
                && let Some(write_permit) = p.take()
                && let Err(r) = write_permit.finish()
            {
                if let Some(slot) = refused.as_deref_mut() {
                    *slot = Some(r);
                }
                for client in self.clients.values_mut() {
                    while let Ok(wake) = client.output.try_recv() {
                        let _ = client.session.next_write(Some(wake));
                    }
                }
                break;
            }
            let mut resync = false;
            for client in self.clients.values_mut() {
                let Some(peer) = client.peer.upgrade() else {
                    continue;
                };
                if !peer.active() || peer.closed.is_cancelled() {
                    peer.closed.cancel();
                    continue;
                }
                if peer.presence.get().is_some()
                    && let Some(reads) = self.core.get_mut().presence_updates(
                        client.session.acting,
                        self.id,
                        peer.verified.cap(),
                        running.policy_position(),
                        &mut client.presence_position,
                    )
                {
                    peer.update_presence(self.id, |current| current.engine = reads);
                }
                while let Ok(wake) = client.output.try_recv() {
                    if let Some(packet) = client.session.next_write(Some(wake)) {
                        let mut bytes = packet.bytes;
                        let mut message = ServerMessage::decode(&bytes);
                        // Join the author's checked queue delta to the
                        // directory receipt before advancing its visible IDs.
                        if let Some((author, pending)) = &mut self.administrative_reply
                            && *author == peer.id
                            && packet.baseline.is_none()
                            && let Ok(ServerMessage::Frame(frame)) = &mut message
                            && frame.outcomes.is_empty()
                            && frame.replies.is_empty()
                            && !frame.deltas.is_empty()
                        {
                            // A subscription can occur only once in a frame.
                            if frame.deltas.iter().any(|delta| {
                                pending.deltas.iter().any(|d| d.sub_id == delta.sub_id)
                            }) || super::application::append_delta(
                                &mut pending.dictionaries,
                                std::mem::take(&mut frame.dictionaries),
                            )
                            .is_none()
                            {
                                peer.closed.cancel();
                                break;
                            }
                            pending.deltas.append(&mut frame.deltas);
                            continue;
                        }
                        match &message {
                            Ok(ServerMessage::Frame(frame)) => peer.log_refusals(&self.id, frame),
                            Ok(_) => {}
                            // A frame that also ends subscriptions decodes
                            // only as a batch.
                            Err(_) => {
                                if let Ok((frame, ended)) =
                                    crate::protocol::FrameMessage::decode_batch(&bytes)
                                {
                                    peer.log_refusals(&self.id, &frame);
                                    let mut ids = peer.ids.lock().unwrap();
                                    let frame = ServerMessage::Frame(frame);
                                    ids.batch(self.id, &frame, &[], peer.verified.mount_moves);
                                    for end in ended {
                                        ids.end(self.id, end.sub_id);
                                    }
                                    let id = client.session.acting.id;
                                    note_members(
                                        &self.id,
                                        self.core.get_mut(),
                                        id,
                                        &frame,
                                        &mut ids,
                                    );
                                }
                            }
                        }
                        if let Ok(message) = &mut message {
                            // A catch-up delta ends at the checked head. Its starting
                            // image belongs to the previous connection.
                            let mut ids = peer.ids.lock().unwrap();
                            let sub = if let Some(head) = packet.baseline {
                                let sub = head.sub_id;
                                ids.resume(self.id, *head);
                                Some(sub)
                            } else {
                                if let Some(compact) =
                                    ids.batch(self.id, message, &[], peer.verified.mount_moves)
                                    && peer.verified.mount_reuse
                                    && let ServerMessage::Frame(frame) = message
                                {
                                    frame.dictionaries = compact;
                                    bytes = message.encode()?;
                                }
                                if let ServerMessage::First(first) = message {
                                    Some(first.sub_id)
                                } else {
                                    None
                                }
                            };
                            if let Some(sub) = sub {
                                let inputs = self
                                    .core
                                    .get_mut()
                                    .session_inputs(client.session.acting.id, sub);
                                ids.session_inputs(self.id, sub, inputs);
                            }
                            let id = client.session.acting.id;
                            note_members(&self.id, self.core.get_mut(), id, message, &mut ids);
                        }
                        if matches!(message, Ok(ServerMessage::Refusal(_)))
                            || matches!(
                                bytes.get(5),
                                Some(
                                    &commonfabric_core_abi::collaborative::TEXT
                                        | &commonfabric_core_abi::collaborative::PRESENCE
                                        | &commonfabric_core_abi::collaborative::PLACED
                                )
                            )
                        {
                            peer.send_for(self.id, bytes);
                        } else {
                            let wait = |frame: &crate::protocol::FrameMessage| {
                                peer.wait_for_tick(frame, packet.origin)
                            };
                            let wait = match &message {
                                Ok(ServerMessage::Frame(frame)) => wait(frame),
                                Err(_) => crate::protocol::FrameMessage::decode_batch(&bytes)
                                    .is_ok_and(|(frame, _)| wait(&frame)),
                                _ => false,
                            };
                            let bytes = if matches!(message, Ok(ServerMessage::First(_))) {
                                crate::protocol::with_restore(
                                    bytes,
                                    generation,
                                    if peer.verified.restore_gap {
                                        self.journal_gap_gen
                                    } else {
                                        0
                                    },
                                )?
                            } else {
                                with_generation(bytes, generation)?
                            };
                            peer.enqueue_for(Some(self.id), bytes, wait);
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
        let (store, paused) = running.pause();
        self.paused = Some(Box::new(paused));
        Ok(store)
    }
}

impl EnginePanic {
    pub(super) fn recover(
        &mut self,
        slot: &mut SpaceSlot,
        directory: Weak<Shared>,
        id: SpaceId,
    ) -> HostResult<()> {
        let Some(mut interrupted) = self.0.take() else {
            return Ok(());
        };
        let directory = directory.upgrade().ok_or("Directory stopped")?;
        loop {
            // Keep the original writer and targets staged across all retries.
            // Waking transfers the intent and must wait for the final cut.
            let live = slot.reopen(&directory, id)?.ok_or("Missing space")?;
            // A panic during publication can follow a successful commit.
            // The space turn excludes other writers between these two heads.
            let head = live.core.store().read(|s| s.image_positions())?.batch;
            let committed = match head.checked_sub(interrupted.prior) {
                Some(0) => false,
                Some(1) => true,
                _ => return Err("Unexpected batch during panic recovery".into()),
            };
            let start = match interrupted.retry {
                None if committed => {
                    drop(live);
                    return slot.wake(&directory, id);
                }
                None => 0,
                Some(index) => index + 1,
            };
            let generation = live.generation;
            let mut store = live.core.into_store()?;
            if !committed && let Some(index) = interrupted.retry {
                crate::exec_core::record_fault(
                    &mut store,
                    &interrupted.batch.events[index],
                    &interrupted.limits,
                )?;
            }
            if start == interrupted.batch.events.len() {
                drop(store);
                return slot.wake(&directory, id);
            }
            match interrupted.retry_from(store, &directory, generation, start) {
                Ok(()) => return slot.wake(&directory, id),
                Err(mut error) => {
                    let Some(next) = error.downcast_mut::<EnginePanic>().and_then(|e| e.0.take())
                    else {
                        return Err(error);
                    };
                    interrupted = next;
                }
            }
        }
    }
}

impl Interrupted {
    // Keep the admitted inputs, including ingress, time and randomness. A
    // healthy replacement engine can sequence the rest one event at a time.
    fn retry_from(
        self,
        store: Store,
        directory: &Shared,
        generation: u64,
        start: usize,
    ) -> HostResult<()> {
        let root = store.read(|s| s.root_instance())?;
        let (mut engine, store) = Engine::open(
            store,
            directory,
            root,
            self.batch.events[start].session.principal,
            self.limits.clone(),
            generation,
            None,
            &SpacePlans::new(directory.plans.clone()),
        )?;
        engine.core.get_mut().retry_subscriptions(
            self.subscriptions
                .clone()
                .ok_or("Missing interrupted subscriptions")?,
        );
        engine
            .worlds
            .clone()
            .run_tracked(move |worlds, interrupted| {
                let mut running = engine.paused.take().unwrap().resume(store);
                for index in start..self.batch.events.len() {
                    let event = &self.batch.events[index];
                    let (authority, _) = self.batch.sessions[index]
                        .delivery
                        .get()
                        .ok_or("Missing session authority")?;
                    engine
                        .core
                        .get_mut()
                        .authorities()
                        .insert(event.session.id, authority.clone());
                    *interrupted = Some(Interrupted {
                        prior: running.durable_batch()?,
                        batch: self.batch.clone(),
                        limits: self.limits.clone(),
                        retry: Some(index),
                        subscriptions: self.subscriptions.clone(),
                    });
                    let source = engine
                        .members
                        .as_ref()
                        .map(super::application::Members::source);
                    let mut run = || running.retry(engine.core.get_mut(), worlds, event);
                    if let Some(source) = source {
                        commonfabric_core_exec::client::member::with_source(source, run)?;
                    } else {
                        run()?;
                    }
                    *interrupted = None;
                }
                Ok(())
            })
    }
}

impl Live {
    /// Answers a request about the text or the carets of an editor. A page of
    /// the directory can show an instance whose editors need the engine.
    pub(super) fn editor_turn(
        mut self,
        peer: &Arc<Peer>,
        control: commonfabric_core_abi::collaborative::Request,
        policy: &CreationPolicy,
        permit: &mut Option<crate::interconnect::WritePermit>,
        refused: &mut Option<crate::interconnect::GateRefusal>,
    ) -> HostResult<Self> {
        use commonfabric_core_abi::collaborative::{Action, End};
        let id = self.core.space_id();
        let refuse = |end| {
            let answer = control.refusal(end).encode();
            peer.send(answer.ok_or("Invalid editor denial")?);
            HostResult::Ok(())
        };
        let connected = self.engine.as_ref().is_some_and(|e| e.has_client(peer));
        let opens = !connected
            && control.editor.at.as_ref().is_some_and(|at| {
                !matches!(control.action, Action::Leave | Action::Publish(_))
                    && at.space == id
                    && self.inspect_plan(peer, at.instance, |_, _| ()).is_some()
            });
        let subscribed = {
            let subs = peer.subs.lock().unwrap();
            subs.get(&control.editor.sub_id).is_some_and(|s| *s == id)
        };
        if !subscribed || !connected && !opens {
            refuse(if subscribed {
                End::Withheld
            } else {
                End::Changed
            })?;
            return Ok(self);
        }
        let root = self.reader.borrow_mut().read(|s| s.root_instance())?;
        if !connected {
            self.retire_replaced_root(root)?;
        }
        let opening = self.engine.is_none();
        let (mut store, resume) = self.core.pause_rows()?;
        if !connected {
            let connecting = Connecting {
                space: id,
                engine: &mut self.engine,
                application: &mut self.application,
                generation: self.generation,
                journal_gap_gen: self.journal_gap_gen,
            };
            let attached;
            (store, attached) = connecting.connect(peer, store, root, false, false)?;
            if !attached {
                refuse(End::Unavailable)?;
                self.core = SpaceInstance::open(store, policy.sender_role)?;
                policy.configure(&mut self.core);
                return Ok(self);
            }
        }
        let engine = self.engine.as_mut().unwrap();
        let session = engine.clients[&peer.id].session.clone();
        let mut running = engine.paused.take().unwrap().resume(store);
        let editor = control.editor.clone();
        if running.editor(engine.core.get_mut(), &session, control)? {
            peer.rooms.lock().unwrap().insert(editor);
        } else {
            peer.rooms.lock().unwrap().remove(&editor);
        }
        let (store, paused) = running.pause();
        engine.paused = Some(Box::new(paused));
        let store = Self::pump_with_permit(
            &mut self.engine,
            store,
            self.generation,
            Some(permit),
            Some(refused),
        )?;
        if opening {
            self.core = SpaceInstance::open(store, policy.sender_role)?;
            policy.configure(&mut self.core);
        } else {
            self.core = resume(store)?;
        }
        Ok(self)
    }

    /// Ends the editors of a subscription that the directory served. Returns
    /// whether other pages can still show a caret of one of them.
    pub(super) fn forget_editors(&mut self, peer: &Peer, sub: u32) -> bool {
        peer.rooms.lock().unwrap().retain(|e| e.sub_id != sub);
        let Some(engine) = &mut self.engine else {
            return false;
        };
        let Some(client) = engine.clients.get(&peer.id) else {
            return false;
        };
        let session = client.session.acting.id;
        let changed = engine.paused().forget_editors(session, sub);
        engine.editors_behind |= changed;
        changed
    }

    /// Whether ending a page left a caret on another page.
    pub(super) fn owes_carets(&self) -> bool {
        self.engine.as_ref().is_some_and(|e| e.editors_behind)
    }

    /// Sends the carets of the rooms that an editor has left.
    pub(super) fn send_carets(mut self) -> HostResult<Self> {
        if let Some(engine) = &mut self.engine {
            engine.editors_behind = true;
            let (store, resume) = self.core.pause_rows()?;
            self.core = resume(Self::pump(&mut self.engine, store, self.generation)?)?;
        }
        Ok(self)
    }

    fn disconnect(mut self, id: SpaceId, _policy: &CreationPolicy) -> HostResult<Self> {
        if let Some(engine) = &mut self.engine
            && let Some(client) = engine.clients.remove(&id)
        {
            engine
                .core
                .get_mut()
                .authorities()
                .remove(&client.session.acting.id);
            engine
                .core
                .get_mut()
                .directory_links()
                .remove(&client.session.acting.id);
            engine.queue.disconnect(&client.session);
            let (store, resume) = self.core.pause_rows()?;
            self.core = resume(Self::pump(&mut self.engine, store, self.generation)?)?;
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
        self.end_calls();
        let id = self.id;
        let spaces = self
            .subs
            .lock()
            .unwrap()
            .values()
            .filter_map(|space| SpaceId::try_from(space.as_slice()).ok())
            .chain(self.refused.lock().unwrap().values().copied())
            .collect::<std::collections::BTreeSet<_>>();
        for space in spaces {
            let directory = shared.clone();
            let state = state.clone();
            shared.tasks.spawn(async move {
                let Some(mut turn) = directory.turn_once_admitted(space).await else {
                    return;
                };
                if turn
                    .slot
                    .live
                    .as_ref()
                    .is_none_or(|live| live.engine.is_none() && !live.subscribers.contains_key(&id))
                {
                    return;
                }
                if let Err(error) = state
                    .lookup(move || {
                        turn.slot.update(|live| {
                            let mut live = live.disconnect(id, &directory.policy)?;
                            live.remove_subscriber(id);
                            directory.finish_sources(&mut live)?;
                            Ok(live)
                        })
                    })
                    .await
                    .and_then(|result| result)
                {
                    crate::auth::log_error("Subscription cleanup failed", error);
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
            space_key: vec![],
            signature: vec![],
        };
        genesis.sign(&key).unwrap();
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

/// Covers the threads that take work from others, and not the one that parks
/// spaces. Runs again in a process of its own, because an overflow ends the
/// process and with it every other test.
#[test]
fn every_pool_that_evaluates_patterns_has_the_stack() -> HostResult<()> {
    use crate::launch::EVALUATION_STACK_BYTES;
    const CHILD: &str = "CF_TEST_STACK_OF_THREADS";
    if std::env::var_os(CHILD).is_none() {
        let name = std::thread::current().name().unwrap().to_owned();
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", &name, "--nocapture"])
            .env(CHILD, "1")
            .env_remove("RUST_MIN_STACK")
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        return Ok(());
    }
    // More than a thread has by default.
    #[inline(never)]
    fn fill() -> bool {
        let block = [1_u8; EVALUATION_STACK_BYTES / 2];
        std::hint::black_box(&block)[0] == 1
    }
    let dir = tempfile::tempdir()?;
    crate::launch::runtime()?.block_on(async {
        let directory = super::Directory::open(dir.path(), Default::default())?;
        assert!(crate::http::lookup_pool()?.lookup(fill).await?);
        assert!(directory.shared.worlds.project(fill).unwrap().recv()?);
        assert!(crate::exec_core::projection_pool().unwrap().install(fill));
        assert!(tokio::task::spawn_blocking(fill).await?);
        Ok(())
    })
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
    let (mut store, paused) = running.pause();
    let lineage = plan.header.lineage;
    let id = store.configured_instance(lineage)?;
    let pool = WorldPool::new(1)?;
    let mut engine = Engine {
        journal_gap_gen: 0,
        administrative_reply: None,
        id: [1; 32],
        landing: Some(Instance {
            id,
            plan: hash,
            owner: None,
            lineage,
        }),
        queue: queue.clone(),
        clients: Default::default(),
        link_reads: Default::default(),
        upstream: Default::default(),
        core: Box::new(core.into()),
        worlds: pool.attach([1; 32])?,
        members: None,
        paused: Some(Box::new(paused)),
        publication: None,
        editors_behind: false,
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
            session_values: vec![],
        });
        queue.request(session.clone(), request, 1)?;
        let (next, next_store, _, _) = engine.pump(store, 1, None)?;
        engine = next;
        store = next_store;
        assert_eq!(
            engine.worlds.run(|worlds| Ok(worlds.mark_projection()))?,
            Some(sub_id == 2)
        );
    }
    Ok(())
}

/// Regression test for A5 (kills `A5_ENGINE` on both `peer.send_for` and
/// `peer.enqueue_for` in `Engine::drain`): frames emitted on the background
/// engine worker thread while a `StageGuard` is open for `(peer, space)` must
/// stay buffered inside the stage, be discarded if the stage drops, and stay
/// ordered behind staged receipts on flush.
#[tokio::test]
async fn cross_thread_engine_frames_stay_staged_under_stage_guard() -> HostResult<()> {
    use crate::{
        directory::routing::{StageGuard, tests::connect},
        exec_core::fixture::*,
        lifecycle::Deployment,
        protocol::{SubscribeMessage, ViewWindow},
    };
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_ir::plan::{encode_executable, executable_hash};
    use commonfabric_core_store::{binding::Store, instances::Instance, members::Role};

    let host = Deployment::new(SigningKey::from_seed(&[99; 32]), Default::default())?;
    let (_lease, peer, mut out) = connect(&host);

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
    let principal = peer.session.principal;
    let seed =
        serde_json::from_value(serde_json::json!({"rows":[{"relation":0,"fields":{"0":42}}]}))?;
    let mut core = ExecSpaceCore::new(plans, vec![principal], seed);
    core.bind_deployment(&SigningKey::from_seed(&[99; 32]));
    let space_id = [1u8; 32];
    let config = SpaceConfig {
        id: space_id.to_vec(),
        database: dir.path().join("db"),
        limits: Default::default(),
    };
    let queue = config.queue(true)?;
    let mut store = Store::open(&config.database)?;
    store.set_member(Subject::Principal(principal), Some(Role::Owner))?;
    let running = Running::from_store(store, &config, &mut core, &queue, None)?;
    let (mut store, paused) = running.pause();
    let lineage = plan.header.lineage;
    let instance_id = store.configured_instance(lineage)?;
    let pool = WorldPool::new(1)?;
    let (session, output) = queue
        .connect(principal, PrincipalId(peer.session.session_signing_key))
        .unwrap();
    let (_, reader) = crate::exec_core::Receipts::attach(&store, &core)?;
    session
        .delivery
        .get_or_init(|| (peer.verified.clone(), reader));
    core.authorities()
        .insert(session.acting.id, peer.verified.clone());
    let mut clients = BTreeMap::new();
    clients.insert(
        peer.id,
        Client {
            peer: Arc::downgrade(&peer),
            session: session.clone(),
            output,
            presence_position: None,
        },
    );
    let mut engine = Engine {
        journal_gap_gen: 0,
        administrative_reply: None,
        id: space_id,
        landing: Some(Instance {
            id: instance_id,
            plan: hash,
            owner: None,
            lineage,
        }),
        queue: queue.clone(),
        clients,
        link_reads: Default::default(),
        upstream: Default::default(),
        core: Box::new(core.into()),
        worlds: pool.attach(space_id)?,
        members: None,
        paused: Some(Box::new(paused)),
        publication: None,
        editors_behind: false,
    };

    let subscribe = |sub_id: u32, view: u32| {
        ClientMessage::Subscribe(SubscribeMessage {
            sub_id,
            request_id: sub_id,
            space: config.id.clone(),
            instance: instance_id.as_bytes().to_vec(),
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
        })
    };

    // 1. Engine `First` frame (`peer.enqueue_for(Some(self.id), ...)`) dropped
    //    when StageGuard is refused.
    {
        let stage = StageGuard::for_peers(space_id, [peer.clone()]);
        queue.request(session.clone(), subscribe(1, VIEW.0), 1)?;
        let (next, next_store, _, _) = engine.pump(store, 1, None)?;
        engine = next;
        store = next_store;
        assert!(
            out.try_recv().is_err(),
            "cross-thread engine First frame escaped an open StageGuard"
        );
        drop(stage);
    }
    assert!(
        out.try_recv().is_err(),
        "dropped StageGuard leaked a cross-thread engine First frame"
    );

    // 2. Engine `Refusal` frame (`peer.send_for(self.id, ...)`) dropped when
    //    StageGuard is refused.
    {
        let stage = StageGuard::for_peers(space_id, [peer.clone()]);
        queue.request(session.clone(), subscribe(2, 9999), 1)?;
        let (next, next_store, _, _) = engine.pump(store, 1, None)?;
        engine = next;
        store = next_store;
        assert!(
            out.try_recv().is_err(),
            "cross-thread engine Refusal frame escaped an open StageGuard"
        );
        drop(stage);
    }
    assert!(
        out.try_recv().is_err(),
        "dropped StageGuard leaked a cross-thread engine Refusal frame"
    );

    // 3. Flushed StageGuard keeps staged receipt ordered ahead of cross-thread
    //    engine `First` and `Refusal` frames.
    {
        let stage = StageGuard::for_peers(space_id, [peer.clone()]);
        peer.send_for(space_id, vec![0xE1]);
        queue.request(session.clone(), subscribe(3, VIEW.0), 1)?;
        queue.request(session.clone(), subscribe(4, 9999), 1)?;
        let (_next, _next_store, _, _) = engine.pump(store, 1, None)?;
        assert!(
            out.try_recv().is_err(),
            "cross-thread engine frames bypassed open StageGuard before flush"
        );
        stage.flush();
    }
    let mut flushed = vec![];
    while let Ok((bytes, _)) = out.try_recv() {
        flushed.push(bytes);
    }
    assert_eq!(
        flushed.len(),
        3,
        "expected receipt + engine First + engine Refusal on flush"
    );
    assert_eq!(flushed[0], vec![0xE1], "staged receipt must come first");
    assert!(
        matches!(
            ServerMessage::decode(&flushed[1]),
            Ok(ServerMessage::First(_))
        ),
        "second frame must be engine First"
    );
    assert!(
        matches!(
            ServerMessage::decode(&flushed[2]),
            Ok(ServerMessage::Refusal(_))
        ),
        "third frame must be engine Refusal"
    );
    Ok(())
}

#[cfg(test)]
mod recovery {
    use super::*;
    use crate::{
        exec_core::fixture::*,
        protocol::{Disposition, SubscribeMessage, ViewWindow},
    };
    use commonfabric_core_abi::{
        Core,
        collaborative::{EDIT, Editor, Submission},
        session::{ClientKind, Open},
        space::{CreateResult, Genesis},
    };
    use commonfabric_core_exec::{
        Datum, Value, client::Event, space_instance::Session as SpaceSession,
    };
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_ir::plan::executable_hash;
    use commonfabric_core_store::{binding::Store, instances::Instance, log};
    use std::sync::Mutex;

    #[test]
    fn a_ui_commit_reaches_both_engine_sessions_without_a_tick() -> HostResult<()> {
        exercise(Case::UiReply)
    }

    #[test]
    fn interrupted_batch_retries_each_event_and_records_the_repeat_panic() -> HostResult<()> {
        exercise(Case::Batch)
    }

    #[test]
    fn interrupted_batch_commits_editor_changes_around_a_repeat_panic() -> HostResult<()> {
        exercise(Case::Edits)
    }

    #[test]
    fn panic_restarts_both_readers_and_a_reconnected_reader_gets_updates() -> HostResult<()> {
        exercise(Case::Publication)
    }

    #[tokio::test]
    async fn a_waiting_event_gets_the_space_after_one_response() -> HostResult<()> {
        assert_eq!(turns(3, 0, true).await?, [(2, 0), (1, 0), (0, 0)]);
        Ok(())
    }

    /// EFFECT-83. A request has a deadline, and a response that has arrived has
    /// none. Still, neither stands still for more than ten turns.
    #[tokio::test]
    async fn waiting_requests_leave_every_tenth_turn_to_a_response() -> HostResult<()> {
        let mut expected = vec![];
        for turn in 1..=23 {
            let stored = [10, 20, 23].iter().filter(|&&at| at <= turn).count();
            expected.push((3 - stored, turn));
        }
        assert_eq!(turns(3, 23, true).await?, expected);
        Ok(())
    }

    /// One turn reads at most 16 responses. Nothing wakes the space for the
    /// next turn except the delivery itself.
    #[tokio::test]
    async fn a_delivery_goes_on_until_all_responses_are_stored() -> HostResult<()> {
        let left = turns(17, 0, false).await?;
        assert!(left.len() > 1);
        assert_eq!(left.last(), Some(&(0, 0)));
        Ok(())
    }

    /// The engine panics while it takes in the first of three responses. The
    /// others are stored without another event of the space, whether or not
    /// somebody waited for the space at that moment.
    #[tokio::test(start_paused = true)]
    async fn a_delivery_goes_on_after_an_engine_panic() -> HostResult<()> {
        for used in [false, true] {
            panics_in_a_delivery(used).await?;
        }
        Ok(())
    }

    async fn panics_in_a_delivery(used: bool) -> HostResult<()> {
        use super::super::routing::tests::{connect, create_space, fork_form};
        use crate::connectors::{Registry, test_service};
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        use commonfabric_core_store::events::pending_internal;

        let source = r#"
            import {pattern, UI, type PatternState} from "@commonfabric/pattern-language";
            export const Page = pattern((s: PatternState<{}>) => ({[UI]: <p>Page</p>}));
        "#;
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let compiled = match compile_in_process(&request) {
            CompileResponse::Analyzed {
                executable: Some(compiled),
                ..
            } => compiled,
            response => panic!("{response:?}"),
        };
        let host =
            crate::lifecycle::Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = CreationPolicy {
            default: Some(1),
            ..Default::default()
        };
        let mut services = Registry::default();
        let minute = std::time::Duration::from_secs(60);
        services.register("http", minute, test_service(1, false), Service)?;
        let directory =
            super::super::Directory::with_effects(dir.path(), policy, Arc::new(services))?;
        let (id, instance) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.turn(id).await.unwrap();
        turn.slot.wake(shared, id)?;
        // An engine opens only for a space with a pattern.
        let live = turn.slot.live.as_mut().unwrap();
        fork_form(live, peer.session, request, compiled)?;
        queue_responses(&mut turn, shared, &peer, instance, 3)?;
        turn.slot.update(|mut live| {
            let store = live.core.into_store()?;
            let root = store.read(|s| s.root_instance())?;
            let (actor, limits) = (peer.session.principal, peer.limits.clone());
            let plans = &live.application.plans;
            let (mut engine, store) = Engine::open(
                store,
                shared,
                root,
                actor,
                limits,
                live.generation,
                None,
                plans,
            )?;
            // The engine expects its queue and panics without it.
            engine.paused = None;
            live.engine = Some(engine);
            live.core = SpaceInstance::open(store, shared.policy.sender_role)?;
            shared.policy.configure(&mut live.core);
            Ok(live)
        })?;
        let caller = used.then(|| shared.lease(id));
        crate::auth::LOGGED.with_borrow_mut(Vec::clear);
        shared.deliver(turn);
        shared.tasks.close();
        tokio::time::timeout(std::time::Duration::from_secs(60), shared.tasks.wait()).await?;
        let lines = crate::auth::LOGGED.with_borrow_mut(std::mem::take);
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("Engine turn failed"), "{lines:?}");
        assert!(shared.failed_deliveries.lock().unwrap().is_empty());

        let mut turn = shared.turn(id).await.unwrap();
        drop(caller);
        assert!(turn.slot.delivering.is_none());
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_ref().unwrap();
        assert_eq!(live.core.store().read(pending_internal)?.len(), 0);
        Ok(())
    }

    /// The server panics each time it takes in the first of two answers, which
    /// closes the space. After two tries it gives up that answer, and the space
    /// stays open and stores the other one.
    #[tokio::test]
    async fn an_answer_that_panics_twice_does_not_close_the_space_again() -> HostResult<()> {
        use super::super::routing::tests::{connect, create_space};
        use crate::connectors::{Registry, test_service};
        use commonfabric_core_store::events::pending_internal;

        let host =
            crate::lifecycle::Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let tries = Arc::new(Mutex::new(vec![]));
        let seen = tries.clone();
        let policy = CreationPolicy {
            default: Some(1),
            before_answer: Some(Arc::new(move |request| {
                let first = {
                    let mut seen = seen.lock().unwrap();
                    seen.push(request);
                    seen[0]
                };
                assert_ne!(request, first, "injected panic");
            })),
            ..Default::default()
        };
        let mut services = Registry::default();
        let minute = std::time::Duration::from_secs(60);
        services.register("http", minute, test_service(1, false), Service)?;
        let directory =
            super::super::Directory::with_effects(dir.path(), policy, Arc::new(services))?;
        let (id, instance) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        // The test reopens the space itself.
        shared
            .hold_fences
            .store(true, std::sync::atomic::Ordering::Relaxed);
        shared.tasks.close();
        let mut turn = shared.turn(id).await.unwrap();
        queue_responses(&mut turn, shared, &peer, instance, 2)?;
        shared.deliver(turn);
        for panics in 1..=2 {
            tokio::time::timeout(minute, shared.tasks.wait()).await?;
            let turn = shared.turn(id).await.unwrap();
            assert!(turn.slot.fenced());
            assert_eq!(tries.lock().unwrap().len(), panics);
            shared.reopen_fenced(turn);
        }
        tokio::time::timeout(minute, shared.tasks.wait()).await?;
        let turn = shared.turn(id).await.unwrap();
        assert!(!turn.slot.fenced());
        let live = turn.slot.live.as_ref().unwrap();
        assert_eq!(live.core.store().read(pending_internal)?.len(), 0);
        let tries = tries.lock().unwrap();
        assert!(
            matches!(tries[..], [a, b, c] if a == b && b != c),
            "{tries:?}"
        );
        assert!(shared.interrupted_answers.lock().unwrap().is_empty());
        Ok(())
    }

    /// A space looks for unfinished work only on a server with a service.
    struct Service;

    impl crate::connectors::Connector for Service {
        fn sink_id(&self) -> [u8; 32] {
            [1; 32]
        }
        fn accepts(&self, _: &[u8]) -> bool {
            false
        }
        fn decodes(&self, _: &[u8]) -> bool {
            false
        }
        fn send(&mut self, _: crate::connectors::Delivery<'_>) -> crate::connectors::Reply {
            unreachable!()
        }
    }

    /// Leaves `count` responses that the space has not stored yet.
    fn queue_responses(
        turn: &mut super::super::create::Turn,
        shared: &Shared,
        peer: &Peer,
        instance: [u8; 32],
        count: usize,
    ) -> HostResult<()> {
        use crate::connectors::OutboxDispatcher;
        use commonfabric_core_store::events::pending_internal;

        turn.slot.wake(shared, turn.id)?;
        turn.slot.update(|mut live| {
            let mut store = live.core.into_store()?;
            let root = Instance {
                id: commonfabric_core_ir::identity::Id::from_bytes(instance),
                lineage: commonfabric_core_ir::plan::LineageId([0; 32]),
                plan: PlanHash([0; 32]),
                owner: None,
            };
            for _ in 0..count {
                store = suspend_connector(store, peer.session.principal, root, None, 0)?.0;
            }
            // Without a service, each expired request gets a response.
            let mut dispatcher = OutboxDispatcher::open(store, Default::default())?;
            let long = std::time::Duration::from_secs(60);
            dispatcher.drive(
                turn.id,
                &Default::default(),
                0,
                std::task::Waker::noop(),
                long,
            )?;
            let store = dispatcher.into_store();
            assert_eq!(store.read(pending_internal)?.len(), count);
            live.core = SpaceInstance::open(store, shared.policy.sender_role)?;
            shared.policy.configure(&mut live.core);
            live.application.pending = true;
            Ok(live)
        })
    }

    /// LIFE-98. One turn reads at most 16 responses. More than that can wait
    /// for a plan, and a response after them still runs.
    #[tokio::test]
    async fn responses_that_wait_for_their_plan_do_not_hold_up_another() -> HostResult<()> {
        deliver_past_a_refused_plan(false).await
    }

    /// EFFECT-83. After the tenth turn lets a response run, expired requests
    /// still need a turn even when every response so far waits for a plan.
    #[tokio::test]
    async fn a_turn_for_responses_does_not_strand_the_remaining_requests() -> HostResult<()> {
        deliver_past_a_refused_plan(true).await
    }

    async fn deliver_past_a_refused_plan(single_response: bool) -> HostResult<()> {
        use super::super::routing::tests::{RuleSpace, connect};
        use commonfabric_core_store::events::pending_internal;
        use commonfabric_core_verify::PlanRejection;

        const CODE: &str = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
interface State {count:Default<number,0>}
const add=handler<void,State>((_,s)=>{s.count=s.count+1;});
export const Count=pattern((s:PatternState<State>)=>({add:add(s),count:s.count}));"#;
        let host =
            crate::lifecycle::Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = CreationPolicy {
            single_response,
            default: Some(1),
            ..Default::default()
        };
        let directory = super::super::Directory::open(dir.path(), policy)?;
        let space = RuleSpace::install(&directory, &peer, CODE, |_| ()).await?;
        let shared = &directory.shared;
        let mut turn = shared.turn(space.id).await.unwrap();
        turn.slot.wake(shared, space.id)?;
        turn.slot.update(|mut live| {
            let mut store = live.core.into_store()?;
            let refused = PlanHash(space.hash);
            let gone = PlanHash([0; 32]);
            for plan in std::iter::repeat_n(refused, 17).chain([gone]) {
                let root = Instance {
                    id: commonfabric_core_ir::identity::Id::from_bytes(space.instance),
                    lineage: commonfabric_core_ir::plan::LineageId([0; 32]),
                    plan,
                    owner: None,
                };
                store = suspend_connector(store, peer.session.principal, root, None, 0)?.0;
            }
            assert!(store.read(pending_internal)?.is_empty());
            live.core = SpaceInstance::open(store, shared.policy.sender_role)?;
            shared.policy.configure(&mut live.core);
            live.application.plans = Default::default();
            live.application
                .plans
                .refuse(refused, PlanRejection::SizeLimit);
            live.application.pending = true;
            Ok(live)
        })?;
        shared.deliver(turn);
        let delivery = async {
            loop {
                let turn = shared.turn(space.id).await.unwrap();
                if turn.slot.delivering.is_none() {
                    return turn;
                }
                drop(turn);
                tokio::task::yield_now().await;
            }
        };
        let turn = tokio::time::timeout(std::time::Duration::from_secs(60), delivery).await?;
        let store = turn.slot.live.as_ref().unwrap().core.store();
        assert_eq!(store.read(pending_internal)?.len(), 17);
        Ok(())
    }

    /// Delivers `responses` and sends `requests`, which get no answer. Returns how
    /// many responses are left and how many requests were sent each time that a
    /// waiting event gets the space, until the delivery has nothing left to do.
    async fn turns(
        responses: usize,
        requests: usize,
        single_response: bool,
    ) -> HostResult<Vec<(usize, usize)>> {
        use super::super::routing::tests::{connect, create_space};
        use crate::connectors::{Connector, Delivery, Frame, Registry, Reply, test_service};
        use commonfabric_core_exec::outbox::SinkSpec;
        use commonfabric_core_store::events::pending_internal;

        /// Keeps the channel of each request open.
        #[derive(Clone, Default)]
        struct Silent(Arc<Mutex<Vec<tokio::sync::mpsc::Sender<Frame>>>>);
        impl Connector for Silent {
            fn sink_id(&self) -> [u8; 32] {
                [5; 32]
            }
            fn accepts(&self, _: &[u8]) -> bool {
                true
            }
            fn decodes(&self, _: &[u8]) -> bool {
                true
            }
            fn send(&mut self, _: Delivery<'_>) -> Reply {
                let (sender, frames) = tokio::sync::mpsc::channel(1);
                self.0.lock().unwrap().push(sender);
                Reply::Deferred(frames)
            }
        }
        let sent = Silent::default();
        let mut registry = Registry::default();
        let spec = SinkSpec {
            idempotent: false,
            max_response_bytes: 1,
            ..test_service(5, false)
        };
        registry.register(
            "silent",
            std::time::Duration::from_secs(60),
            spec,
            sent.clone(),
        )?;

        let host =
            crate::lifecycle::Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let (_lease, peer, _out) = connect(&host);
        let dir = tempfile::tempdir()?;
        let policy = CreationPolicy {
            default: Some(1),
            single_response,
            ..Default::default()
        };
        let directory =
            super::super::Directory::with_effects(dir.path(), policy, Arc::new(registry))?;
        let (id, instance) = create_space(&directory, &peer)?;
        let shared = &directory.shared;
        let mut turn = shared.turn(id).await.unwrap();
        queue_responses(&mut turn, shared, &peer, instance, responses)?;
        turn.slot.update(|mut live| {
            let mut store = live.core.into_store()?;
            let root = Instance {
                id: commonfabric_core_ir::identity::Id::from_bytes(instance),
                lineage: commonfabric_core_ir::plan::LineageId([0; 32]),
                plan: PlanHash([0; 32]),
                owner: None,
            };
            for _ in 0..requests {
                let principal = peer.session.principal;
                store = suspend_connector(store, principal, root, None, i64::MAX)?.0;
            }
            live.core = SpaceInstance::open(store, shared.policy.sender_role)?;
            shared.policy.configure(&mut live.core);
            Ok(live)
        })?;
        shared.deliver(turn);
        // Another event always waits while the space has a turn. Some of them
        // run before the delivery asks for its next one.
        let mut seen = vec![];
        let delivery = async {
            let mut waiting = Box::pin(shared.turn(id));
            assert!(futures_util::poll!(&mut waiting).is_pending());
            let mut delivering = true;
            while delivering && seen.last() != Some(&(0, requests)) {
                let turn = waiting.await.unwrap();
                delivering = turn.slot.delivering.is_some();
                let live = turn.slot.live.as_ref().unwrap();
                let left = live.core.store().read(pending_internal)?.len();
                seen.push((left, sent.0.lock().unwrap().len()));
                waiting = Box::pin(shared.turn(id));
                assert!(futures_util::poll!(&mut waiting).is_pending());
                drop(turn);
                tokio::task::yield_now().await;
            }
            HostResult::Ok(())
        };
        tokio::time::timeout(std::time::Duration::from_secs(60), delivery).await??;
        seen.dedup();
        Ok(seen)
    }

    #[tokio::test]
    async fn engine_event_follows_a_no_op_connector_response() -> HostResult<()> {
        exercise(Case::Connector)
    }

    #[tokio::test]
    async fn a_reply_waits_while_the_plan_of_its_instance_is_refused() -> HostResult<()> {
        exercise(Case::RefusedReply)
    }

    #[test]
    fn automatic_installation_rebuilds_before_the_next_projection_and_write() -> HostResult<()> {
        exercise(Case::Automatic)
    }

    #[tokio::test]
    async fn harness_publication_precedes_the_next_row_commit() -> HostResult<()> {
        exercise(Case::Harness)
    }

    #[tokio::test]
    async fn consecutive_harness_batches_publish_in_one_turn() -> HostResult<()> {
        exercise(Case::TwoBatches)
    }

    #[test]
    fn refused_engine_upload_leaves_no_classes() -> HostResult<()> {
        exercise(Case::RefusedUpload)
    }

    #[test]
    fn upload_receipts_on_the_engine() -> HostResult<()> {
        exercise(Case::Uploads)
    }

    #[test]
    fn linked_child_releases_captured_collection_edits_to_engine_peers() -> HostResult<()> {
        exercise(Case::Linked)
    }

    #[test]
    fn link_and_blob_mount_stays_on_the_engine_for_peer_edits() -> HostResult<()> {
        exercise(Case::Links)
    }

    #[test]
    fn parallel_subscribers_resolve_the_same_external_link() -> HostResult<()> {
        exercise(Case::ExternalLinks)
    }

    #[test]
    fn links_and_title_use_the_engine_for_peer_edits() -> HostResult<()> {
        exercise(Case::LinkList)
    }

    #[test]
    fn write_io_budget_note_edits_reuse_the_open_writer() -> HostResult<()> {
        isolated_budget(Case::NoteIo)
    }

    #[test]
    fn write_io_budget_engine_edits_reuse_the_open_writer() -> HostResult<()> {
        isolated_budget(Case::EngineIo)
    }

    // The process counters include every worker and the default SQLite VFS
    // used by the catalog. Only this request may be active during a sample.
    fn isolated_budget(case: Case) -> HostResult<()> {
        const CHILD: &str = "CF_TEST_ISOLATED_WRITE_BUDGET";
        if std::env::var_os(CHILD).is_some() {
            commonfabric_core_store::binding::observe_process_io()?;
            return exercise(case);
        }
        let name = std::thread::current().name().unwrap().to_owned();
        let output = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", &name, "--nocapture"])
            .env_remove("CF_WORK_LOG")
            .env(CHILD, "1")
            .output()?;
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "{stdout} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }

    async fn expire_during_maintenance(
        directory: &super::super::Directory,
        pool: &crate::http::LookupPool,
        lease: &crate::lifecycle::Lease,
        key: &SigningKey,
        instance: [u8; 32],
    ) -> HostResult<()> {
        use crate::lifecycle::{
            burst::Bursts,
            interaction::{Invocation, Sequences},
        };
        use commonfabric_core_client::burst::Setter;
        let actor = PrincipalId(key.did().digest());
        let mut session = lease.interaction.clone();
        session.welcome.as_mut().unwrap().seal_deadline_ms = 1;
        let mut setter = Setter::new(
            session.clone(),
            key.public_key(),
            commonfabric_core_protocol::interaction::Target {
                instance,
                handler: 1,
                owning_row: None,
            },
            [3; 32],
        )?;
        let bytes = setter.edit(key, 1, [7; 16], 0, 1, vec![1])?;
        let verified = Sequences::default()
            .event(lease, directory, &bytes[0])
            .unwrap();
        let Invocation::Event(event, _) = verified.message else {
            unreachable!()
        };
        setter.settled([7; 16]);
        let micro = setter.edit(key, 2, [8; 16], 0, 2, vec![2])?;
        let reader = directory
            .shared
            .available(actor.0)
            .unwrap()
            .slot
            .live
            .as_ref()
            .unwrap()
            .core
            .store()
            .reader()?;
        let (blocked, waiting) = tokio::sync::oneshot::channel();
        let (paused, ready) = tokio::sync::oneshot::channel();
        let (resume, wait) = std::sync::mpsc::channel();
        let maintenance = std::thread::spawn(move || {
            reader.pause_reads_for_test(
                move || {
                    let _ = blocked.send(());
                },
                || {
                    paused.send(()).unwrap();
                    wait.recv_timeout(std::time::Duration::from_secs(10))
                        .unwrap();
                },
            )
        });
        ready.await?;
        let check = || directory.predecessor_settled(pool, actor, &event, &event.client_event_id);
        let checks = async { tokio::join!(check(), check()) };
        tokio::pin!(checks);
        tokio::select! {
            biased;
            _ = &mut checks => panic!("readers crossed the maintenance barrier"),
            signal = waiting => signal?,
        }
        let mut bursts = Bursts::default();
        bursts
            .micro(&session, &micro[0], tokio::time::Instant::now(), |_, _| {
                Ok(())
            })
            .unwrap();

        assert_eq!(bursts.expired().await[0].burst_id, [8; 16]);
        resume.send(())?;
        let (first, retry) = checks.await;
        assert!(!first? && !retry?);
        maintenance.join().unwrap()?;
        Ok(())
    }

    #[test]
    fn recovery_keeps_session_writes_before_and_during_retry() -> HostResult<()> {
        exercise(Case::Columns)
    }

    #[test]
    fn deleting_rows_releases_session_values_on_other_connections() -> HostResult<()> {
        exercise(Case::Remove)
    }

    #[test]
    fn session_column_budget_refuses_before_committing_rows() -> HostResult<()> {
        exercise(Case::ColumnBudget)
    }

    enum Case {
        UiReply,
        ExternalLinks,
        ColumnBudget,
        Columns,
        Remove,
        NoteIo,
        EngineIo,
        Uploads,
        RefusedUpload,
        LinkList,
        Linked,
        Links,
        TwoBatches,
        Harness,
        Automatic,
        Connector,
        RefusedReply,
        Batch,
        Edits,
        Publication,
    }

    fn note(
        case: &Case,
        imports: &mut Vec<(commonfabric_core_ir::plan::PlanHash, Vec<u8>)>,
    ) -> ExecutablePlan {
        use commonfabric_core_compiler::{
            CompileRequest, CompileResponse, LockMode, compile_in_process,
        };
        let source = if matches!(case, Case::Columns | Case::Remove | Case::ColumnBudget) {
            r#"
            import {pattern,handler,type PatternState,type Default,type PerSession,UI} from "@commonfabric/pattern-language";
            type State = {items:Default<{value:number; count:PerSession<Default<number,0>>}[],[]>};
            const bump = handler<void,State>((_,s)=>{
                if (s.items.length === 0) s.items.push({value:0});
                for (const item of s.items) {
                    item.count = item.count + 1;
                    item.value = item.count;
                }
            });
            const clear = handler<void,State>((_,s)=>{
                for (const item of s.items.slice()) s.items.remove(item);
            });
            export const Page = pattern((s:PatternState<State>)=>({
                bump:bump(s), clear:clear(s),
                [UI]: <div>{s.items.map(item=><p>{item.value}</p>)}</div>
            }));
            "#
        } else if matches!(case, Case::NoteIo | Case::EngineIo) {
            r#"
            import {type Default, type PatternState, handler, pattern, UI} from "@commonfabric/pattern-language";
            interface Note { entries: Default<{body:string}[],[]> }
            const stamp = handler<void, Note>((_, s) => { s.entries.push({body:"edit"}); });
            export default pattern((s: PatternState<Note>) => ({
                entries:s.entries.map(e=>e.body), stamp:stamp(s), [UI]:<div>{s.entries.map(e=><p>{e.body}</p>)}</div>
            }));
            "#
        } else if matches!(case, Case::Uploads | Case::RefusedUpload) {
            r#"
            import {pattern, handler, UI, type BlobRef, type Default, type PatternState} from "@commonfabric/pattern-language";
            type State = { files: Default<{file:BlobRef}[],[]> };
            const add = handler<{file:BlobRef}, State>(({file},s)=>{s.files.push({file});});
            export const Gallery=pattern((s: PatternState<State>)=>({
                add:add(s), [UI]:<div>{s.files.map(item=><img src={item.file} alt="file"/>)}</div>
            }));
            "#
        } else if matches!(case, Case::Linked) {
            r#"
            import {pattern, handler, UI, TITLE, type Default, type PatternState} from "@commonfabric/pattern-language";
            type Entry = { name: string };
            type State = { entries: Default<Entry[], []> };
            const Child=pattern((s: PatternState<{name: string}>)=>({
                [TITLE]:"Item", [UI]:<a href="https://example.com">{s.name}</a>
            }));
            const add = handler<void, State>((_,s)=>{s.entries.push({name:"Added"});});
            export const Parent=pattern((s: PatternState<State>)=>({
                [UI]:<div><button onClick={add(s)}>Add</button>{s.entries.map(item=><Child name={item.name}/>)}</div>
            }));
            "#
        } else if matches!(case, Case::LinkList) {
            r#"
            import {pattern, handler, UI, TITLE, type Default, type PatternState} from "@commonfabric/pattern-language";
            type State = { entries: Default<{name: string}[], []> };
            const add = handler<void, State>((_,s)=>{s.entries.push({name:"Added"});});
            export const LinkList=pattern((s: PatternState<State>)=>({
                [TITLE]:"LinkList", [UI]:<div><a href="https://example.com">Outside</a>
                  <button onClick={add(s)}>Add</button>
                  {s.entries.map(item=><a href={item}>{item.name}</a>)}
                </div>
            }));
            "#
        } else if matches!(case, Case::Links) {
            r#"
            import {pattern, handler, UI, TITLE, type BlobRef, type Default, type PatternState} from "@commonfabric/pattern-language";
            type State = { entries: Default<{name: string}[], []>, files: Default<{file:BlobRef}[],[]> };
            const add = handler<void, State>((_,s)=>{s.entries.push({name:"Added"});});
            export const Feed=pattern((s: PatternState<State>)=>({
                [TITLE]:"Feed", [UI]:<div><a href="https://example.com">Outside</a>
                  <button onClick={add(s)}>Add</button>
                  {s.entries.map(item=><a href={item}>{item.name}</a>)}
                  {s.files.map(item=><img src={item.file} alt="file"/>)}
                </div>
            }));
        "#
        } else {
            r#"
            import {type Text, type Default, type PatternState, handler, pattern, UI} from "@commonfabric/pattern-language";
            interface Note { body: Default<Text,"abc"> }
            const stamp = handler<void, Note>((_, s) => {
                s.body.applyChanges([{from:0, to:0, insert:"!"}]);
            });
            export default pattern((s: PatternState<Note>) => ({
                body:s.body, stamp:stamp(s), [UI]:<cf-code-editor $value={s.body}/>
            }));
        "#
        };
        let response = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(executable),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        imports.extend(executable.links.into_iter().map(|entry| {
            (
                commonfabric_core_ir::plan::PlanHash(entry.plan_hash),
                entry.plan_bytes,
            )
        }));
        commonfabric_core_ir::plan::decode_executable(&executable.plan_bytes).unwrap()
    }

    fn suspend_connector(
        store: Store,
        principal: PrincipalId,
        root: Instance,
        publish: Option<u8>,
        expires_at_ms: i64,
    ) -> HostResult<(Store, crate::connectors::OutboxDispatcher, u64)> {
        use commonfabric_core_store::{
            events::{Admission, EventAdmission, EventTarget, reserved_bound},
            outbox::{self, Binding},
            sequencer::{BatchOptions, EventOverlay, OutboxEntry, OverlayView, Sequencer},
        };

        let instance = *root.id.as_bytes();
        let target = EventTarget {
            instance,
            handler: HANDLER.0,
            owning_row: None,
        };
        let (bound, append) = crate::queue::journal(&store)?;
        let mut admission = EventAdmission::open(store, Default::default(), bound, append)?;
        let Admission::New(source) = admission.admit(principal, target, None, 7, 7)? else {
            panic!("expected a new event")
        };
        let mut store = admission.into_store();
        let relation = commonfabric_core_store::schema::RelationKey {
            lineage: root.lineage,
            relation: REL,
        };
        let indexes = match publish {
            Some(_) => store.indexes(relation)?,
            None => Default::default(),
        };
        let mut sequencer = Sequencer::open(&mut store, Default::default())?;
        let time = sequencer.coarse_time_ms();
        // Without a service, the request gets its reply when it expires, and the
        // reply changes no rows.
        let binding = Binding {
            idempotent: false,
            response_role: None,
            plan: None,
            response_label: Default::default(),
            instance,
            handler: 99,
            owning_row: None,
        };
        let batch = sequencer.durable().batch + 1;
        let key = [publish.unwrap_or(batch as u8); 32];
        sequencer.submit(
            vec![source.queue(root.plan.0, vec![], None, time, [0; 32])],
            &mut |_: &_, _: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(log::EventOutcome::Accepted(vec![]));
                if let Some(n) = publish {
                    overlay.upserts.push((
                        relation,
                        commonfabric_core_store::binding::Row {
                            id: [n; 32],
                            partition: 0,
                            owner: instance,
                            issuer: None,
                            labels: Default::default(),
                            expiry: None,
                            version: 1,
                            occurrence: None,
                            fields: confirmed(n, 1).row.fields,
                            field_labels: Default::default(),
                            reference_labels: Default::default(),
                            visibility: indexes.iter().map(|&index| (index, 0)).collect(),
                        },
                    ));
                }
                overlay.outbox.push(OutboxEntry {
                    idempotency_key: key,
                    sink: vec![5; 32],
                    payload: vec![],
                    label: 0,
                    principal: principal.0,
                    expires_at_ms,
                });
                Ok(overlay)
            },
            BatchOptions {
                coarse_time_ms: time,
                write_plane: Some(Box::new(|w, _| {
                    outbox::bind(w, batch, key, time, false, &binding)
                })),
                ..Default::default()
            },
        )?;
        let mut dispatcher = crate::connectors::OutboxDispatcher::open(store, Default::default())?;
        let previous = reserved_bound(dispatcher.outbox().store())?;
        let store = std::mem::replace(dispatcher.store_mut(), Store::open_in_memory()?);
        Ok((store, dispatcher, previous))
    }

    fn exercise(case: Case) -> HostResult<()> {
        let batch = matches!(case, Case::Batch | Case::Edits | Case::Columns);
        let dir = tempfile::tempdir()?;
        let key = SigningKey::from_seed(&[1; 32]);
        let id = key.did().digest();
        let principal = PrincipalId(id);
        let budget = matches!(case, Case::NoteIo | Case::EngineIo);
        let mut imports = Vec::new();
        let links = matches!(
            case,
            Case::Uploads
                | Case::RefusedUpload
                | Case::Links
                | Case::LinkList
                | Case::Linked
                | Case::Columns
                | Case::Remove
                | Case::ColumnBudget
        );
        let plan = if budget || links || matches!(case, Case::Edits) {
            note(&case, &mut imports)
        } else {
            let mut plan = fixture();
            scan_template(&mut plan, REL, ROW);
            plan
        };
        let editor = plan
            .interface
            .text_editors
            .iter()
            .next()
            .map(|(&view, holes)| Editor {
                sub_id: 1,
                view: view.0,
                hole: holes.keys().next().unwrap().0,
                at: None,
            });
        let hash = executable_hash(&plan).unwrap();
        let lineage = plan.header.lineage;
        let attempts = Arc::new(Mutex::new(Vec::new()));
        let trace = attempts.clone();
        let hook: crate::exec_core::BeforeInvoke = Arc::new(move |size, event| {
            let ordinal = event.message.client_event_id[0];
            trace.lock().unwrap().push((size, ordinal));
            if ordinal == 2 {
                panic!("injected handler panic");
            }
        });
        let directory = super::super::Directory::open(
            dir.path(),
            CreationPolicy {
                default: Some(1),
                max_file_bytes: 1024,
                max_pending_file_bytes: 1024,
                upload_lifetime_ms: 60_000,
                before_invoke: (batch || matches!(case, Case::Uploads | Case::RefusedUpload))
                    .then_some(hook),
                ..Default::default()
            },
        )?;
        let mut genesis = Genesis {
            space_id: id,
            first_owner: id,
            root: Some(lineage),
            created_at_ms: 7,
            space_key: vec![],
            signature: vec![],
        };
        genesis.sign(&key).unwrap();
        assert!(matches!(
            directory.create(principal, &genesis)?,
            CreateResult::Created { .. }
        ));
        directory.park_idle(std::time::Duration::ZERO)?;
        let mut store = Store::open(
            super::super::sharded_path(&dir.path().join("data"), id).join("space.sqlite"),
        )?;
        let child = imports
            .first()
            .map(|(_, bytes)| commonfabric_core_ir::plan::decode_executable(bytes).unwrap());
        commonfabric_core_exec::space_instance::following::retain_imports(&mut store, imports)?;
        store.install_plan(&plan)?;
        let root = Instance {
            id: store.configured_instance(lineage)?,
            lineage,
            plan: hash,
            owner: None,
        };
        store.write(|w| {
            w.initialize_root(Some(principal))?;
            w.install_root_candidate(root)?;
            w.set_root(Some(root.id))
        })?;
        if editor.is_some() {
            use crate::queue::SpaceCore;
            let mut seed = crate::exec_core::Bootstrap::default();
            let (&relation, def) = plan.relations.iter().next().unwrap();
            let field = def.fields.keys().next().unwrap();
            for input in plan.inputs.keys() {
                seed.inputs.push([input.0, relation.0, field.0]);
            }
            let open = |store: &mut Store| {
                let assets = PlanAssets::from_store(store, hash)?;
                ExecSpaceCore::new(assets, vec![principal], seed.clone()).open(store)
            };
            open(&mut store)?;
            // Opening a space again finds everything that it would write.
            let unchanged = store.unchanged();
            open(&mut store)?;
            assert!(unchanged(&store));
        }
        store.park()?;
        let shared = &directory.shared;
        if matches!(case, Case::Linked) {
            // The home runs the copies that its space keeps.
            shared.load_home(id)?;
            let home = shared.homes.get(id).unwrap();
            let turn = shared.available(id).unwrap();
            let plans = &turn.slot.live.as_ref().unwrap().application.plans;
            let kept = plans.verified(hash, &home.asset().bytes);
            assert!(Arc::ptr_eq(home.asset(), &kept.unwrap()));
        }
        if matches!(case, Case::Edits) {
            let mut writer = shared.available(id).unwrap();
            writer.slot.wake(shared, id)?;
            let pinned = shared.heads.get(id).unwrap();
            let old = Arc::downgrade(&pinned);
            std::thread::scope(|scope| {
                let read = scope.spawn(|| {
                    shared.load_home(id).unwrap();
                    shared.homes.get(id).unwrap()
                });
                assert!(Arc::ptr_eq(&read.join().unwrap(), pinned.home().unwrap()));
            });
            drop(writer);
            assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);
            assert!(shared.heads.get(id).is_none());
            assert!(pinned.home().is_some());
            drop(pinned);
            assert!(old.upgrade().is_none());
        }
        // File collection can hold the writer after an upload. Queue behind
        // that turn as a socket does so the test exercises receipt validation.
        let uploads = matches!(case, Case::Uploads | Case::RefusedUpload);
        let reserve = || {
            if uploads {
                Some(shared.blocking_turn(id))
            } else {
                shared.available(id).ok()
            }
        };
        let dispatch = |peer: &Arc<Peer>, message| {
            shared.dispatch(
                reserve(),
                Default::default(),
                peer,
                crate::http::socket::Request::View(message, Default::default()),
                Default::default(),
                Default::default(),
            )
        };
        let auth = crate::auth::Auth::new(SigningKey::from_seed(&[99; 32]), Default::default())?;
        let connect = || {
            let nonce = [1; 16];
            let authority = "example.com";
            let open = Open {
                kind: ClientKind::Row,
                understands: vec!["base".into()],
                requires: vec![],
                client_nonce: nonce,
                keys: vec![],
                signing_key: key.public_key().to_vec(),
                signature: crate::lifecycle::open_proof(&key, &nonce, auth.identity(), authority)
                    .unwrap(),
                chain: vec![],
                scope: None,
                client: None,
            };
            let (lease, _) = auth
                .deployment
                .open(&nonce, authority, open, None, &mut Default::default())
                .unwrap();
            let (peer, output) = Peer::channel(
                (
                    lease.public_id,
                    commonfabric_core_address::parse_strict("cf://example.com")
                        .unwrap()
                        .authority()
                        .clone(),
                ),
                !matches!(case, Case::NoteIo),
                Default::default(),
                SpaceSession {
                    principal,
                    session_signing_key: id,
                    acts_for: false,
                },
                lease.verified().unwrap(),
                auth.sessions(),
                lease.token,
            );
            (lease, peer, output)
        };
        let subscribe = || {
            ClientMessage::Subscribe(SubscribeMessage {
                sub_id: 1,
                request_id: 1,
                space: id.to_vec(),
                instance: root.id.as_bytes().to_vec(),
                view: if matches!(case, Case::NoteIo) {
                    plan.interface
                        .outputs
                        .iter()
                        .find(|(_, v)| v.name.current.index_key() == b"entries")
                        .unwrap()
                        .0
                        .0
                } else if links || budget {
                    crate::http::root_view(&plan).unwrap().0
                } else {
                    editor.as_ref().map_or(VIEW.0, |e| e.view)
                },
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 10,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![],
            })
        };
        let event = |n: u8| {
            let mut message = ClientMessage::decode(
                &Core::encode_event(&Event {
                    subscription: 1,
                    id: vec![n; 32],
                    space: id.to_vec(),
                    instance: root.id.as_bytes().to_vec(),
                    plan: hash,
                    handler: if matches!(case, Case::Columns | Case::Remove | Case::ColumnBudget) {
                        let name: &[u8] = if matches!(case, Case::Remove) && n.is_multiple_of(2) {
                            b"clear"
                        } else {
                            b"bump"
                        };
                        plan.interface
                            .verbs
                            .values()
                            .find(|v| v.name.current.index_key() == name)
                            .unwrap()
                            .handler
                    } else if budget || links || editor.is_some() {
                        *plan.handlers.keys().next().unwrap()
                    } else {
                        HANDLER
                    },
                    target: None,
                    causes: Default::default(),
                    session_values: Default::default(),
                    spare_values: Default::default(),
                    created_at: crate::lifecycle::now() as f64,
                    owning_row: None,
                    provenance: Default::default(),
                    arguments: if budget || links || editor.is_some() {
                        Default::default()
                    } else {
                        [(
                            KEY.0,
                            Datum::new(
                                Value::Int(7),
                                commonfabric_core_kernel::LabelDictionary::new().public(),
                            ),
                        )]
                        .into()
                    },
                    dependencies: vec![],
                })
                .unwrap(),
            )
            .unwrap();
            if matches!(case, Case::NoteIo) {
                let ClientMessage::Event(event) = &mut message else {
                    unreachable!()
                };
                event.handler = plan.interface.verbs.keys().next().unwrap().0;
                event.arguments =
                    commonfabric_core_protocol::argument::encode_arguments(&Default::default())
                        .unwrap();
            }
            if let Some(editor) = &editor
                && n != 2
            {
                let ClientMessage::Event(event) = &mut message else {
                    unreachable!()
                };
                event.handler = EDIT;
                event.arguments = Submission {
                    editor: editor.clone(),
                    base: 0,
                    changes: vec![commonfabric_core_ir::collaborative::Change {
                        from: 1,
                        to: 1,
                        insert: vec![u16::from(b'A' + n)],
                    }],
                }
                .encode()
                .unwrap();
            }
            message
        };
        let mut suspended = None;
        if matches!(case, Case::Connector) {
            let mut turn = shared.available(id).unwrap();
            turn.slot.wake(shared, id)?;
            turn.slot.update(|mut live| {
                let (store, dispatcher, previous) =
                    suspend_connector(live.core.into_store()?, principal, root, None, 0)?;
                suspended = Some((dispatcher, previous));
                live.core = SpaceInstance::open(store, shared.policy.sender_role)?;
                shared.policy.configure(&mut live.core);
                Ok(live)
            })?;
        }
        let (_a, writer, mut first) = connect();
        let (_b, reader, mut second) = connect();
        for (peer, output) in [(&writer, &mut first), (&reader, &mut second)] {
            dispatch(peer, subscribe())?;
            assert!(matches!(
                ServerMessage::decode(&output.try_recv()?.0)?,
                ServerMessage::First(_)
            ));
        }
        if matches!(case, Case::UiReply) {
            let message = event(1);
            let ClientMessage::Event(action) = &message else {
                unreachable!()
            };
            super::super::routing::tests::attach_signature(&writer, action);
            dispatch(&writer, message)?;
            let (wait, own) = first.scheduled_frame()?;
            assert!(!own.deltas.is_empty());
            assert!(matches!(
                own.outcomes[0].kind,
                crate::protocol::Outcome::Committed { .. }
            ));
            assert!(!wait);
            let (wait, other) = second.scheduled_frame()?;
            assert!(!other.deltas.is_empty());
            assert!(other.outcomes.is_empty());
            assert!(!wait);
            writer.verified.invocation.lock().unwrap().take();
            dispatch(&writer, event(2))?;
            let (wait, next) = second.scheduled_frame()?;
            assert!(!next.deltas.is_empty());
            assert!(wait);
            return Ok(());
        }
        if matches!(case, Case::ExternalLinks) {
            use crate::exec_core::DirectoryLinks;

            let target = ExternalInstance {
                space: id,
                instance: root.id,
            };
            let reads = Arc::new(Mutex::new(LinkReads::default()));
            let start = std::sync::Barrier::new(2);
            let source = || -> HostResult<Store> {
                let mut store = Store::open_in_memory()?;
                store.prepare_instances()?;
                store.write(|w| w.bind_external_instance(target))?;
                Ok(store)
            };
            let sources = (source()?, source()?);
            let project = |peer: &Arc<Peer>, store: Store| {
                let links = Destinations {
                    session: peer.id,
                    departed: Default::default(),
                    columns: peer.columns.clone(),
                    reads: reads.clone(),
                    space: [8; 32],
                    directory: Arc::downgrade(shared),
                    peer: Arc::downgrade(peer),
                };
                start.wait();
                links.inside(&store, *target.handle().as_bytes())
            };
            let (a, b) = std::thread::scope(|scope| {
                let other = scope.spawn(|| project(&reader, sources.0));
                (project(&writer, sources.1), other.join().unwrap())
            });
            assert!(a.is_some());
            assert_eq!(a, b);
            assert!(reads.lock().unwrap().busy.is_empty());
            return Ok(());
        }
        if matches!(case, Case::ColumnBudget) {
            let field = plan.interface.field_scopes.keys().next().unwrap().clone();
            writer.columns.lock().unwrap().columns.insert(
                (id, [7; 32], hash, [8; 32], field),
                commonfabric_core_store::instances::Labeled {
                    value: commonfabric_core_store::schema::Value::Bytes(vec![
                        0;
                        1024 * 1024 - 256
                    ]),
                    label: 0,
                },
            );
            dispatch(&writer, event(1))?;
            let (frame, _) = crate::protocol::FrameMessage::decode_batch(&first.try_recv()?.0)?;
            assert!(
                matches!(&frame.outcomes[0].kind, crate::protocol::Outcome::Refused{reason} if reason.class() == crate::protocol::ReasonClass::Budget),
                "{frame:?}"
            );
            assert_eq!(writer.columns.lock().unwrap().columns.len(), 1);
            assert!(second.try_recv().is_err());
            return Ok(());
        }
        if matches!(case, Case::Columns | Case::Remove) {
            let bump = |n, output: &mut super::super::routing::DeliveryQueue| -> HostResult<()> {
                dispatch(&writer, event(n))?;
                let (frame, _) =
                    crate::protocol::FrameMessage::decode_batch(&output.try_recv()?.0)?;
                assert!(
                    matches!(
                        frame.outcomes[0].kind,
                        crate::protocol::Outcome::Committed { .. }
                    ),
                    "{frame:?}"
                );
                assert_eq!(writer.columns.lock().unwrap().columns.len(), 1);
                Ok(())
            };
            if matches!(case, Case::Remove) {
                for n in (1..=15).step_by(2) {
                    bump(n, &mut first)?;
                    drop(second.try_recv()?);
                    dispatch(&reader, event(n + 1))?;
                    let (frame, _) =
                        crate::protocol::FrameMessage::decode_batch(&second.try_recv()?.0)?;
                    assert!(
                        matches!(
                            frame.outcomes[0].kind,
                            crate::protocol::Outcome::Committed { .. }
                        ),
                        "{frame:?}"
                    );
                    drop(first.try_recv()?);
                    assert!(writer.columns.lock().unwrap().columns.is_empty());
                }
                return Ok(());
            }
            bump(5, &mut first)?;
            attempts.lock().unwrap().clear();
        }
        if uploads {
            use commonfabric_core_protocol::argument::{Argument, BlobRef, encode_arguments};
            let upload = |data: &[u8]| -> HostResult<_> {
                let reply = shared
                    .upload(
                        shared.blocking_turn(id),
                        &writer,
                        "image/png".into(),
                        data,
                        false,
                    )
                    .unwrap()
                    .unwrap()
                    .unwrap();
                let code = hex::decode(reply["receipt"].as_str().unwrap())?;
                let file = BlobRef {
                    space: id,
                    hash: commonfabric_core_ir::bundle::content_hash(data),
                    size: data.len() as u64,
                    media_type: "image/png".into(),
                    upload: None,
                };
                Ok((file, code))
            };
            let (file, code) = upload(b"picture")?;
            let message = |n, file: &BlobRef, code| {
                let ClientMessage::Event(mut message) = event(n) else {
                    unreachable!()
                };
                message.arguments =
                    encode_arguments(&[(0, Argument::Blob(Box::new(file.clone()), code))].into())
                        .unwrap();
                ClientMessage::Event(message)
            };
            let mut forged = code.clone();
            forged[0] ^= 1;
            dispatch(&writer, message(3, &file, forged))?;
            let ServerMessage::Frame(refusal) = ServerMessage::decode(&first.try_recv()?.0)? else {
                panic!()
            };
            assert!(refusal.deltas.is_empty());
            assert!(
                matches!(&refusal.replies[0].kind, crate::protocol::Outcome::Rejected { reason } if reason.class() == crate::protocol::ReasonClass::Invalid),
                "{refusal:?}"
            );
            if matches!(case, Case::RefusedUpload) {
                let before = {
                    let mut turn = shared.blocking_turn(id);
                    let live = turn.slot.live.as_mut().unwrap();
                    live.engine.as_mut().unwrap().writer().guard_for_test = Some(|overlay| {
                        let (key, row) = &overlay.upserts[0];
                        if row.fields.values().any(|v| matches!(v,
                            commonfabric_core_store::schema::Value::Blob(b) if b.hash == commonfabric_core_ir::bundle::content_hash(b"picture")
                        )) {
                            overlay.version_guards.push((*key, row.id, Some(1)));
                        }
                    });
                    commonfabric_core_store::labels::LabelStore::open(live.core.store())?
                        .next_class(0)?
                };
                dispatch(&writer, message(4, &file, code.clone()))?;
                let (frame, _) = crate::protocol::FrameMessage::decode_batch(&first.try_recv()?.0)?;
                assert!(
                    matches!(&frame.outcomes[0].kind, crate::protocol::Outcome::Refused {reason} if reason.class()==crate::protocol::ReasonClass::Guard),
                    "{frame:?}"
                );
                let turn = shared.blocking_turn(id);
                let store = turn.slot.live.as_ref().unwrap().core.store();
                assert_eq!(
                    commonfabric_core_store::labels::LabelStore::open(store)?.next_class(0)?,
                    before
                );
                assert!(!store.file_claimed(&commonfabric_core_ir::bundle::content_hash(&code))?);
                drop(turn);

                // The next accepted upload in a mixed batch must be able to
                // use the class ID vacated by the refused predecessor.
                let (other, receipt) = upload(b"other")?;
                {
                    let turn = shared.blocking_turn(id);
                    let engine = turn.slot.live.as_ref().unwrap().engine.as_ref().unwrap();
                    let session = &engine.clients[&writer.id].session;
                    session.expect_reply();
                    engine
                        .queue
                        .request(session.clone(), message(5, &file, code), 1)?;
                }
                dispatch(&writer, message(6, &other, receipt.clone()))?;
                assert_eq!(*attempts.lock().unwrap(), [(1, 4), (2, 5), (2, 6)]);
                let turn = shared.blocking_turn(id);
                let store = turn.slot.live.as_ref().unwrap().core.store();
                assert!(store.file_claimed(&commonfabric_core_ir::bundle::content_hash(&receipt))?);
                assert_eq!(
                    commonfabric_core_store::labels::LabelStore::open(store)?.next_class(0)?,
                    before + 1
                );
                return Ok(());
            }
            dispatch(&writer, message(4, &file, code))?;
            let ServerMessage::Frame(frame) = ServerMessage::decode(&second.try_recv()?.0)? else {
                panic!()
            };
            assert_eq!(frame.deltas.len(), 1);
            assert_eq!(*attempts.lock().unwrap(), [(1, 4)]);
            let turn = shared.blocking_turn(id);
            let live = turn.slot.live.as_ref().unwrap();
            assert!(live.subscribers.is_empty());
            let store = live.core.store();
            let labels = commonfabric_core_store::labels::LabelStore::open(store)?;
            let rows = store.read(|s| {
                s.scan_relation(commonfabric_core_store::schema::RelationKey {
                    lineage,
                    relation: *plan.relations.keys().next().unwrap(),
                })
            })?;
            assert_eq!(rows.len(), 1);
            let (column, commonfabric_core_store::schema::Value::Blob(stored)) =
                rows[0].fields.first_key_value().unwrap()
            else {
                panic!()
            };
            assert_eq!(stored.hash, file.hash);
            let evidence = commonfabric_core_exec::runtime::file_evidence(stored).unwrap();
            assert!(
                labels
                    .class_shape(rows[0].field_labels[column])
                    .unwrap()
                    .integrity()
                    .contains(&evidence)
            );
            assert!(store.file_claimed(&stored.upload.as_ref().unwrap().id)?);
            return Ok(());
        }
        if budget {
            use super::super::restore::AUXILIARY_IO;
            use commonfabric_core_store::binding::process_io;
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_time()
                .build()?;
            let pool = runtime.block_on(async { crate::http::lookup_pool() })?;
            if matches!(case, Case::EngineIo) {
                runtime.block_on(expire_during_maintenance(
                    &directory,
                    &pool,
                    &_a,
                    &key,
                    *root.id.as_bytes(),
                ))?;
            }
            // First admission durably reserves a block and claims an epoch.
            for n in 1..=4 {
                let take = || {
                    let turn = shared.available(id).unwrap();
                    let live = turn.slot.live.as_ref().unwrap();
                    assert_eq!(live.engine.is_some(), matches!(case, Case::EngineIo));
                    let mut auxiliary = AUXILIARY_IO.get();
                    if let Some(engine) = &live.engine {
                        auxiliary += engine.worlds.run(|_| Ok(AUXILIARY_IO.get())).unwrap();
                    }
                    (live.core.store().take_work(), process_io(), auxiliary)
                };
                let (_, before, prior) = take();
                let message = event(n);
                let ClientMessage::Event(ref request) = message else {
                    unreachable!()
                };
                assert!(!runtime.block_on(directory.predecessor_settled(
                    &pool,
                    principal,
                    request,
                    &request.client_event_id
                ))?);
                dispatch(&writer, message)?;
                let (work, after, auxiliary) = take();
                let reply = ServerMessage::decode(&first.try_recv()?.0)?;
                assert!(
                    matches!(&reply, ServerMessage::Frame(frame) if !frame.deltas.is_empty()),
                    "{reply:?}"
                );
                assert!(
                    matches!(ServerMessage::decode(&second.try_recv()?.0)?,ServerMessage::Frame(frame) if !frame.deltas.is_empty())
                );
                if n > 1 {
                    assert_eq!(auxiliary, prior);
                    assert_eq!(after.opens, before.opens);
                    assert_eq!(after.syncs - before.syncs, 1);
                    assert!(
                        after.bytes_read - before.bytes_read <= 256 * 1024,
                        "{before:?} {after:?}"
                    );
                    assert_eq!(work.syncs, 1, "{work:?}");
                    assert_eq!(work.full_syncs, 1, "{work:?}");
                    assert_eq!(work.transactions, 1, "{work:?}");
                    assert!(work.bytes_read <= 128 * 1024, "{work:?}");
                }
            }
            return Ok(());
        }
        if links && !matches!(case, Case::Columns) {
            use commonfabric_core_ir::plan::{SinkClass, TypeDef};
            let mut sinks = vec![SinkClass::OutsideLink, SinkClass::Title];
            if !matches!(case, Case::Linked) {
                sinks.push(SinkClass::InsideLink);
            }
            if matches!(case, Case::Links) {
                assert!(plan.types.iter().any(|t| matches!(t, TypeDef::Blob)));
                sinks.push(SinkClass::BlobSource);
            }
            let source = if matches!(case, Case::Linked) {
                child.as_ref().unwrap()
            } else {
                &plan
            };
            for sink in sinks {
                assert!(
                    source
                        .templates
                        .values()
                        .flat_map(|t| t.holes.values())
                        .any(|h| h.sink == sink),
                    "Missing {sink:?}"
                );
            }
            let queue = {
                let turn = shared.available(id).unwrap();
                let live = turn.slot.live.as_ref().unwrap();
                assert!(live.engine.as_ref().unwrap().mounted(
                    &writer,
                    *root.id.as_bytes(),
                    root.plan
                ));
                assert!(live.subscribers.is_empty());
                live.engine.as_ref().unwrap().queue.clone()
            };
            for n in 1..=2 {
                dispatch(&writer, event(n))?;
                let ServerMessage::Frame(frame) = ServerMessage::decode(&second.try_recv()?.0)?
                else {
                    panic!("Expected incremental reader frame")
                };
                assert_eq!(frame.deltas.len(), 1);
                if matches!(case, Case::Linked) {
                    let table = &frame.dictionaries.identifiers;
                    let mounts =
                        commonfabric_core_abi::resolve::released_mounts(table, true).unwrap();
                    assert_eq!(
                        mounts.iter().filter(|id| *id == root.id.as_bytes()).count(),
                        usize::from(n)
                    );
                    let outside = b"https://example.com";
                    assert_eq!(
                        table
                            .windows(outside.len())
                            .filter(|window| *window == outside)
                            .count(),
                        usize::from(n)
                    );
                    let value = "Added"
                        .encode_utf16()
                        .flat_map(u16::to_le_bytes)
                        .collect::<Vec<_>>();
                    assert_eq!(
                        table
                            .windows(value.len())
                            .filter(|window| *window == value)
                            .count(),
                        usize::from(n)
                    );
                }
                let turn = shared.available(id).unwrap();
                let live = turn.slot.live.as_ref().unwrap();
                assert!(Arc::ptr_eq(&queue, &live.engine.as_ref().unwrap().queue));
                assert!(live.subscribers.is_empty());
            }
            return Ok(());
        }
        if matches!(case, Case::Harness | Case::TwoBatches) {
            let mut turn = shared.available(id).unwrap();
            // The dispatcher can publish a durable batch independently of
            // the directory's writer. The queued response commits next.
            let mut suspended = None;
            turn.slot.update(|mut live| {
                let mut store = live.core.into_store()?;
                if matches!(case, Case::TwoBatches) {
                    store = suspend_connector(store, principal, root, Some(76), 0)?.0;
                }
                let (store, dispatcher, previous) =
                    suspend_connector(store, principal, root, Some(77), 0)?;
                suspended = Some((dispatcher, previous));
                live.core = SpaceInstance::open(store, shared.policy.sender_role)?;
                shared.policy.configure(&mut live.core);
                live.drive_connectors(
                    &shared.policy,
                    &mut suspended,
                    std::task::Waker::noop(),
                    &mut None,
                    &mut None,
                )
            })?;
            let live = turn.slot.live.as_ref().unwrap();
            assert_eq!(
                shared.heads.get(id).unwrap().root.positions(),
                &live.core.store().read(|s| s.image_positions())?
            );
            let key = commonfabric_core_store::schema::RelationKey {
                lineage,
                relation: REL,
            };
            let head = shared.heads.get(id).unwrap();
            let rows = head.root.relation(key).unwrap();
            assert!(rows.slot(&[77; 32]).is_some());
            if matches!(case, Case::TwoBatches) {
                assert!(rows.slot(&[76; 32]).is_some());
            }
            assert!(
                matches!(ServerMessage::decode(&second.try_recv()?.0)?, ServerMessage::Frame(frame) if !frame.deltas.is_empty())
            );
            drop(turn);
            dispatch(&writer, event(1))?;
            assert!(
                matches!(ServerMessage::decode(&second.try_recv()?.0)?,ServerMessage::Frame(frame) if !frame.deltas.is_empty())
            );
            return Ok(());
        }
        if matches!(case, Case::RefusedReply) {
            let mut turn = shared.available(id).unwrap();
            let batch = |live: &Live| {
                let positions = live.core.store().read(|s| s.image_positions())?;
                HostResult::Ok(positions.batch)
            };
            let mut suspended = None;
            let mut sent = 0;
            for refused in [true, false] {
                turn.slot.update(|mut live| {
                    live.application.plans = Default::default();
                    if refused {
                        let store = live.core.into_store()?;
                        let (store, dispatcher, previous) =
                            suspend_connector(store, principal, root, None, 0)?;
                        suspended = Some((dispatcher, previous));
                        live.core = SpaceInstance::open(store, shared.policy.sender_role)?;
                        shared.policy.configure(&mut live.core);
                        sent = batch(&live)?;
                        let reason = commonfabric_core_verify::PlanRejection::SizeLimit;
                        live.application.plans.refuse(hash, reason);
                    }
                    live.drive_connectors(
                        &shared.policy,
                        &mut suspended,
                        std::task::Waker::noop(),
                        &mut None,
                        &mut None,
                    )
                })?;
                let live = turn.slot.live.as_mut().unwrap();
                assert_eq!(batch(live)?, sent + u64::from(!refused));
                // The reply reads the batch that sent its request, however long
                // it waits. Afterwards nothing keeps that batch.
                for _ in 0..=sent {
                    live.core.retain_outcomes(i64::MAX, 0)?;
                }
                let floor = live.core.store().read(log::history_floor)?;
                assert_eq!(floor > sent, !refused);
                // The request is settled only when its receiver could run.
                let path = super::super::sharded_path(&dir.path().join("data"), id);
                let db = rusqlite::Connection::open(path.join("space.sqlite"))?;
                let settled: bool = db.query_row(
                    "SELECT count(*) = 1 FROM events JOIN outbox_responses USING(ingress)
                     WHERE outcome IS NOT NULL",
                    [],
                    |row| row.get(0),
                )?;
                assert_eq!(settled, !refused);
            }
            return Ok(());
        }
        if matches!(case, Case::Automatic) {
            // Automatic follows publish after the request turn has returned.
            {
                let mut turn = shared.available(id).unwrap();
                let live = turn.slot.live.as_mut().unwrap();
                live.publication_changed(true)?;
                live.with_space_engine(|core| {
                    assert!(core.head_reader().load().is_some());
                    Ok(())
                })?;
            }
            let (_lease, peer, mut output) = connect();
            dispatch(&peer, subscribe())?;
            assert!(matches!(
                ServerMessage::decode(&output.try_recv()?.0)?,
                ServerMessage::First(_)
            ));
            dispatch(&peer, event(1))?;
            assert!(
                matches!(ServerMessage::decode(&output.try_recv()?.0)?,ServerMessage::Frame(frame) if !frame.deltas.is_empty())
            );
            return Ok(());
        }
        if matches!(case, Case::Edits) {
            // The writer is unavailable throughout the Home read. Pin
            // the same exported artifact through both directory paths.
            let held = shared.available(id).unwrap();
            assert!(shared.available(id).is_err());
            shared.load_home(id)?;
            let head = shared.heads.get(id).unwrap();
            assert!(head.attach_home(principal, &mut Default::default()));
            assert!(Arc::ptr_eq(
                head.home().unwrap(),
                &shared.homes.get(id).unwrap()
            ));
            assert_eq!(
                head.root.positions(),
                &held
                    .slot
                    .live
                    .as_ref()
                    .unwrap()
                    .core
                    .store()
                    .read(|s| s.image_positions())?
            );
        }
        if let Some((_, previous)) = &suspended {
            use commonfabric_core_store::events::reserved_bound;

            let mut turn = shared.available(id).unwrap();
            let live = turn.slot.live.as_ref().unwrap();
            let engine_bound = reserved_bound(live.core.store())?;
            assert!(engine_bound > *previous);
            let queue = live.engine.as_ref().unwrap().queue.clone();
            turn.slot.update(|live| {
                live.drive_connectors(
                    &shared.policy,
                    &mut suspended,
                    std::task::Waker::noop(),
                    &mut None,
                    &mut None,
                )
            })?;
            let latest = |live: &Live| {
                live.reader.borrow_mut().read(|s| {
                    let head = s.image_positions()?;
                    log::read_batch(s, head.generation, head.batch)
                })
            };
            let live = turn.slot.live.as_ref().unwrap();
            assert!(Arc::ptr_eq(&queue, &live.engine.as_ref().unwrap().queue));
            let reply = latest(live)?.unwrap();
            assert!(reply.prior_rows.is_empty());
            let response = reply.events[0].ingress;
            let bound = reserved_bound(live.core.store())?;
            assert!(engine_bound < response && response <= bound);
            drop(turn);

            dispatch(&writer, event(1))?;
            let turn = shared.available(id).unwrap();
            let batch = latest(turn.slot.live.as_ref().unwrap())?.unwrap();
            let next = batch.events[0].ingress;
            assert!(
                next > response,
                "engine {next} must follow outbox {response}"
            );
            assert!(next > bound);
            assert!(batch.events[0].outcome.applied());
            let ServerMessage::Frame(frame) = ServerMessage::decode(&second.try_recv()?.0)? else {
                panic!("missing reader update")
            };
            assert!(!frame.deltas.is_empty());
            return Ok(());
        }
        let (_space_lease, space_reader, mut space_output) = connect();
        let turn = shared.available(id).unwrap();
        let ClientMessage::Subscribe(mut space_view) = subscribe() else {
            unreachable!()
        };
        space_view.instance = turn.slot.live.as_ref().unwrap().instance.to_vec();
        space_view.view = 1;
        drop(turn);
        dispatch(&space_reader, ClientMessage::Subscribe(space_view.clone()))?;
        assert!(matches!(
            ServerMessage::decode(&space_output.try_recv()?.0)?,
            ServerMessage::First(_)
        ));
        let mut turn = shared.available(id).unwrap();
        let live = turn.slot.live.as_mut().unwrap();
        let prior = live.reader.borrow_mut().read(|s| s.image_positions())?;
        let engine = live.engine.as_mut().unwrap();
        if batch {
            let session = &engine.clients[&writer.id].session;
            for n in [1, 2] {
                session.expect_reply();
                engine.queue.request(session.clone(), event(n), 1)?;
            }
        } else {
            engine
                .core
                .get_mut()
                .observe_commits(|_, _| panic!("injected publication panic"));
        }
        drop(turn);
        let error = dispatch(&writer, event(3)).unwrap_err();
        assert!(error.is::<EnginePanic>(), "{error}");
        assert!(space_reader.closed.is_cancelled());
        assert!(reader.closed.is_cancelled());
        assert!(writer.closed.is_cancelled());
        let mut turn = shared.available(id).unwrap();
        turn.slot.wake(shared, id)?;
        let live = turn.slot.live.as_mut().unwrap();
        let mut db = live.reader.borrow_mut();
        let head = db.read(|s| s.image_positions())?;
        if batch {
            assert_eq!(
                *attempts.lock().unwrap(),
                [(3, 1), (3, 2), (1, 1), (1, 2), (1, 3)]
            );
            assert_eq!(head.batch, prior.batch + 3);
            for n in 1..=3 {
                let record = db
                    .read(|s| log::read_batch(s, head.generation, prior.batch + n))?
                    .unwrap();
                let [event] = record.events.as_slice() else {
                    panic!("expected one retry")
                };
                let log::EventOutcome::Invocation { receipt, applied } = &event.outcome else {
                    panic!("missing receipt")
                };
                assert_eq!(receipt.event, Some(vec![n as u8; 32]));
                assert_eq!(*applied, n != 2, "event {n}: {:?}", receipt.disposition);
                if n == 2 {
                    assert_eq!(receipt.disposition, Disposition::Fault);
                } else {
                    assert!(matches!(receipt.disposition, Disposition::Committed { .. }));
                }
            }
            if matches!(case, Case::Columns) {
                let rows = db.read(|s| {
                    s.scan_relation(commonfabric_core_store::schema::RelationKey {
                        lineage,
                        relation: *plan.relations.keys().next().unwrap(),
                    })
                })?;
                assert!(
                    rows[0].fields.values().any(|value| *value
                        == commonfabric_core_store::schema::Value::Number(3f64.to_bits())),
                    "{rows:?}"
                );
            }
            drop(db);
            drop(turn);
            let (_lease, retry, mut output) = connect();
            dispatch(&retry, event(2))?;
            let ServerMessage::Frame(frame) = ServerMessage::decode(&output.try_recv()?.0)? else {
                panic!("missing fault on redelivery")
            };
            let [outcome] = frame.outcomes.as_slice() else {
                panic!("expected one outcome")
            };
            assert_eq!(outcome.client_event_id, [2; 32]);
            assert!(matches!(
                outcome.summary().kind,
                crate::protocol::Outcome::Fault
            ));
        } else {
            drop(db);
            drop(turn);
            assert_eq!(head.batch, prior.batch + 1);
            let (_space, reconnected, mut updates) = connect();
            dispatch(&reconnected, ClientMessage::Subscribe(space_view))?;
            assert!(matches!(
                ServerMessage::decode(&updates.try_recv()?.0)?,
                ServerMessage::First(_)
            ));
            let (_c, reader, mut output) = connect();
            let (_d, writer, _out) = connect();
            dispatch(&reader, subscribe())?;
            assert!(matches!(
                ServerMessage::decode(&output.try_recv()?.0)?,
                ServerMessage::First(_)
            ));
            dispatch(&writer, event(4))?;
            let ServerMessage::Frame(frame) = ServerMessage::decode(&output.try_recv()?.0)? else {
                panic!("missing frame")
            };
            assert!(!frame.deltas.is_empty());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../tests/support/instance_engine.rs"]
mod instance_engine;
