//! Multiplexes authenticated stages and independent leased projections over pinned routes.

mod live;
mod scheduler;
pub(crate) use scheduler::Scheduler;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    net::{Shutdown, SocketAddr, TcpStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use commonfabric_core_exec::{
    InstalledPlan,
    across::Export,
    client,
    instances::{Field, Shape},
    mirror::{Display, Reader, Scope},
    remote::{
        Failure::{Refusal, Unavailable},
        Key, LeasePolicy, Missing, Outcome, RemoteStageResponse, Stage,
    },
    roles::{Role, SpaceRoles, Subject, role},
};
use commonfabric_core_identity::{DelegationId, MlDsa65Did, SigningKey, Target};
use commonfabric_core_ir::{bundle::content_hash, plan::*};
use commonfabric_core_kernel::{Atom, FactoredLabel, Label};
use commonfabric_core_store::{
    binding::Store,
    events::PrincipalId,
    fence::{FenceConfirmation, FenceCoordinator, FenceDependency},
    image::FieldKind,
    labels::LabelStore,
    schema::key::Kind as Column,
    two_commit::Space,
};
use tokio::{net::TcpListener, sync::Semaphore};
use tokio_util::{sync::CancellationToken, task::TaskTracker};

use super::{
    Access, Identity, Incoming, Kind, Notice, Peer, Query, RemoteMirror, Reply, Request,
    RevocationLease, RevocationMirror, Revoked, disconnected, invalid, wire,
};
use crate::{
    HostResult,
    auth::{Auth, decode_hex, hex, space_digest},
    config::{PeerConfig, PeerExport, PeerHome},
    lifecycle::{
        Sessions,
        chain::{Policy, Revocations},
        now,
    },
};

const TIMEOUT: Duration = Duration::from_secs(5);
const LEASE_MS: u64 = 10_000;
const SKEW_MS: u64 = 250;

fn private(path: &Path, public: &Path) -> HostResult<PathBuf> {
    let path = path.canonicalize()?;
    if path.starts_with(public) || !path.is_file() {
        return Err("Peer files must be outside the static asset tree".into());
    }
    Ok(path)
}

fn key_file(path: &Path, public: &Path) -> HostResult<Key> {
    fs::read(private(path, public)?)?
        .try_into()
        .map_err(|_| "Expected a raw 32-byte key".into())
}

struct Source {
    space: Space<'static>,
    plan: InstalledPlan,
    view: ViewId,
    index: SearchIndexId,
    parameters: Vec<ParameterId>,
    scope: Scope,
    leases: BTreeMap<Key, (u64, Query)>,
    trust_sessions: bool,
}

impl Source {
    fn open(config: PeerExport, public: &Path) -> HostResult<Self> {
        let id = space_digest(&config.space_id).ok_or("Invalid peer space")?;
        let hash = PlanHash(decode_hex(&config.plan_hash).ok_or("Invalid peer plan")?);
        let store = Store::open(private(
            config.sqlite_path.as_deref().ok_or("Missing source path")?,
            public,
        )?)?;
        let bytes = store
            .reader()?
            .read(|s| s.plan_bytes(hash))?
            .ok_or("Missing installed export")?;
        let plan = InstalledPlan::install(&bytes, hash).map_err(|_| "Invalid installed export")?;
        let lineage = plan.verified().executable().header.lineage;
        let root = store.configured_instance(lineage)?;
        store
            .reader()?
            .read(|s| s.instance(root))?
            .filter(|instance| {
                instance.plan == hash && instance.lineage == lineage && instance.owner.is_none()
            })
            .ok_or("Expected a configured export instance with the pinned plan")?;
        let (bound, journal) = crate::queue::journal(&store)?;
        let space = Space::open(id, store, bound, journal)?;
        Ok(Self {
            space,
            plan,
            view: ViewId(config.view),
            index: SearchIndexId(config.index),
            parameters: config.parameters.into_iter().map(ParameterId).collect(),
            scope: Scope {
                grantee: config.peer.parse::<MlDsa65Did>()?.digest(),
                resource: decode_hex(&config.resource).ok_or("Invalid export resource")?,
                grant: decode_hex(&config.grant).ok_or("Invalid export grant")?,
            },
            leases: BTreeMap::new(),
            trust_sessions: config.trust_sessions,
        })
    }

    // The installed interface fixes column identities, types and index order.
    // A signed request may narrow the projection within that interface.
    fn shape(
        view_id: ViewId,
        index: SearchIndexId,
        parameters: &[ParameterId],
        plan: &ExecutablePlan,
        q: &Query,
    ) -> Outcome<Shape> {
        let output = plan.interface.outputs.get(&view_id).ok_or(Refusal)?;
        let view = &plan.views[&view_id];
        let query = &plan.queries[&view.query];
        let relation = match view.kept {
            Some(id) => id,
            None => match query.nodes.as_slice() {
                [
                    QueryNode {
                        operator: Operator::Scan { relation },
                        ..
                    },
                ] => *relation,
                _ => return Err(Refusal),
            },
        };
        let columns = client::storage_columns(plan, relation).map_err(invalid)?;
        let column = |field: FieldId| -> Outcome<Column> {
            Ok(match columns.fields.get(&field.0).ok_or(Refusal)? {
                FieldKind::Value(kind) => *kind,
                _ => Column::Ref,
            })
        };
        let mut shape = Shape::default();
        for f in output
            .fields
            .values()
            .filter(|f| q.stage.projected_fields.contains(&f.field))
        {
            shape.fields.insert(
                f.field,
                Field {
                    name: Some(f.name.clone()),
                    kind: column(f.field)?,
                    optional: f.ty.optional
                        || matches!(plan.types[f.ty.ty.0 as usize], TypeDef::Optional { .. }),
                },
            );
        }
        let Some(IndexDef::Ordered { keys }) = plan.relations[&relation].indexes.get(&index) else {
            return Err(Refusal);
        };
        for (&arg, key) in parameters.iter().zip(keys) {
            let OrderColumn::Field { field } = key.column else {
                return Err(Refusal);
            };
            shape.parameters.insert(arg, column(field)?);
        }
        Ok(shape)
    }

    fn publish(
        &self,
        peer: &Peer,
        q: &Query,
        id: Key,
        gap: Option<&commonfabric_core_exec::mirror::RepairRequest>,
        subscribe: bool,
    ) -> Outcome<Reply> {
        if q.attested && !self.trust_sessions {
            return Err(Refusal);
        }
        if q.stage.export_view != self.view {
            return Err(Unavailable(Missing::Binding));
        }
        let verified = self.plan.verified();
        let stage = Stage::bind(
            Export {
                space: self.space.id(),
                resource: self.scope.resource,
                plan: &verified,
                view: self.view,
                index: self.index,
                parameters: self.parameters.clone(),
            },
            &Self::shape(
                self.view,
                self.index,
                &self.parameters,
                verified.executable(),
                q,
            )?,
        )?;
        let policy = LeasePolicy {
            id,
            scope: self.scope,
            ceiling: Arc::new(FactoredLabel::try_from(Label::default()).map_err(invalid)?),
            lifetime_ms: LEASE_MS,
            skew_allowance_ms: SKEW_MS,
        };
        let access = Access {
            policy: &policy,
            facts: &[],
            required: &BTreeMap::new(),
            now_ms: now(),
        };
        let publication = access.authorize(peer, q, &self.space, &stage)?;
        if let Some(gap) = gap {
            return publication.changes(gap).map(Reply::Repair);
        }
        if subscribe {
            let (lease, image) = publication.issue()?;
            Ok(Reply::Lease(lease, image))
        } else {
            publication.read().map(|(image, _)| Reply::Rows(image))
        }
    }

    fn dispatch(&mut self, peer: &Peer, request: Request) -> Outcome<Reply> {
        if peer.remote().digest() != self.scope.grantee {
            return Err(Refusal);
        }
        self.leases.retain(|_, (until, _)| *until > now());
        match request {
            Request::Stage(q) => self.publish(peer, &q, [0; 32], None, false),
            Request::Subscribe(q) => {
                if self.leases.len() >= 64 {
                    return Err(Unavailable(Missing::Lease));
                }
                let mut id = [0; 32];
                getrandom::fill(&mut id).map_err(invalid)?;
                let reply = self.publish(peer, &q, id, None, true)?;
                if let Reply::Lease(lease, _) = &reply {
                    self.leases.insert(id, (lease.expires_at_ms, q));
                }
                Ok(reply)
            }
            Request::Repair(gap) => {
                let (_, q) = self.leases.get(&gap.lease).ok_or(Refusal)?;
                let reply = self.publish(peer, q, gap.lease, Some(&gap), false)?;
                if let Reply::Repair(delta) = &reply {
                    self.leases.get_mut(&gap.lease).ok_or(Refusal)?.0 = delta.lease.expires_at_ms;
                }
                Ok(reply)
            }
            Request::Release {
                generation, lease, ..
            } if generation == self.space.durable().generation => {
                self.leases.remove(&lease);
                Ok(Reply::Ack)
            }
            Request::Fence(d) => {
                // A pin alone confers no authority to probe unrelated rows or members.
                let labels = LabelStore::open(self.space.store()).map_err(invalid)?;
                let grant = labels.grant(&self.scope.grant).ok_or(Refusal)?;
                let Atom::User(user) = &grant.grantee else {
                    return Err(Refusal);
                };
                let viewer = PrincipalId(user.parse::<MlDsa65Did>().map_err(invalid)?.digest());
                if grant.resource != self.scope.resource
                    || grant.kind != "read"
                    || d.required_grants != [grant.id]
                    || d.required_members != [(viewer, Role::Reader)]
                    || !d.relied_rows.is_empty()
                {
                    return Err(Refusal);
                }
                Reply::confirm(
                    peer,
                    self.space.store(),
                    self.space.id(),
                    &d,
                    now(),
                    LEASE_MS,
                )
            }
            _ => Err(Refusal),
        }
    }
}

enum Home {
    Local {
        peer: MlDsa65Did,
        generation: u64,
        journal: PathBuf,
        revoked: Mutex<BTreeSet<Target>>,
    },
    Remote(RevocationMirror),
}

#[derive(Default)]
struct Homes(BTreeMap<Key, Home>);

impl Homes {
    fn register(&mut self, config: PeerHome, public: &Path) -> HostResult<()> {
        let issuer = config.issuer.parse::<MlDsa65Did>()?.digest();
        let peer = config.peer.parse()?;
        let generation = config.generation;
        let home = if let Some(path) = config.journal {
            // This journal is independent of reversible row history. A missing
            // file cannot be interpreted as an empty revocation set.
            let journal = private(&path, public)?;
            let entries: Vec<String> = serde_json::from_slice(&fs::read(&journal)?)?;
            if entries.len() > 65536
                || self
                    .0
                    .values()
                    .any(|h| matches!(h, Home::Local {journal:path,..} if *path == journal))
            {
                return Err("Expected a distinct bounded issuer journal".into());
            }
            let mut revoked = BTreeSet::new();
            for entry in entries {
                revoked.insert(match decode_hex(&entry) {
                    Some(id) => Target::Id(id),
                    None => Target::Delegate(entry.parse()?),
                });
            }
            Home::Local {
                peer,
                generation,
                journal,
                revoked: Mutex::new(revoked),
            }
        } else {
            Home::Remote(RevocationMirror::new(
                peer, issuer, generation, SKEW_MS, now,
            ))
        };
        if self.0.insert(issuer, home).is_some() {
            return Err("Duplicate issuer home".into());
        }
        Ok(())
    }
}

impl Revocations for Homes {
    fn revoked(
        &self,
        issuer: &MlDsa65Did,
        id: DelegationId,
        delegate: &MlDsa65Did,
    ) -> Option<bool> {
        match self.0.get(&issuer.digest())? {
            Home::Remote(mirror) => mirror.revoked(issuer, id, delegate),
            Home::Local { revoked, .. } => {
                let entries = revoked.lock().ok()?;
                Some(
                    entries.contains(&Target::Id(id))
                        || entries.contains(&Target::Delegate(delegate.clone())),
                )
            }
        }
    }

    fn record(&self, issuer: &MlDsa65Did, target: &Target) -> HostResult<()> {
        let Some(Home::Local {
            revoked, journal, ..
        }) = self.0.get(&issuer.digest())
        else {
            return Err("Expected a local issuer home".into());
        };
        let mut entries = revoked.lock().map_err(|_| "Home unavailable")?;
        if entries.contains(target) {
            return Ok(());
        }
        if entries.len() >= 65536 {
            return Err("Home lease capacity exceeded".into());
        }
        let parent = journal.parent().ok_or("Missing home directory")?;
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        let values: Vec<_> = entries
            .iter()
            .chain([target])
            .map(|t| match t {
                Target::Delegate(did) => did.to_string(),
                Target::Id(id) => hex(id),
            })
            .collect();
        serde_json::to_writer(&mut file, &values)?;
        file.as_file().sync_all()?;
        file.persist(journal)?;
        entries.insert(target.clone());
        fs::File::open(parent)?.sync_all()?;
        Ok(())
    }
}

struct Connection {
    peer: Peer,
    socket: TcpStream,
}

impl std::ops::Deref for Connection {
    type Target = Peer;
    fn deref(&self) -> &Peer {
        &self.peer
    }
}

#[derive(Default)]
struct Delivery {
    epoch: u64,
    active: BTreeMap<Key, Subscription>,
}

struct Subscription {
    wake: Option<Arc<tokio::sync::Notify>>,
    projection: Key,
    mirror: RemoteMirror,
    dependency: FenceDependency,
    until: u64,
}

struct Route {
    address: SocketAddr,
    secret: Key,
    connection: Mutex<Option<Arc<Connection>>>,
    mirror: Mutex<Delivery>,
}

/// The native scheduler shares one outgoing multiplexed session per pin.
/// Its blocking operations run off the HTTP executor.
pub struct PeerPool {
    key: Arc<SigningKey>,
    routes: BTreeMap<MlDsa65Did, Route>,
    sources: BTreeMap<Key, Mutex<Option<Source>>>,
    live: BTreeMap<Key, live::ExportSource>,
    inputs: scheduler::Inputs,
    http: std::sync::OnceLock<std::sync::Weak<crate::http::HttpState>>,
    workers: Arc<Semaphore>,
    homes: Arc<Homes>,
    sessions: Sessions,
    stop: CancellationToken,
    tasks: TaskTracker,
    runtime: tokio::runtime::Handle,
    capacity: Arc<Semaphore>,
}

impl PeerPool {
    pub(crate) fn attach(&self, state: std::sync::Weak<crate::http::HttpState>) {
        let _ = self.http.set(state);
    }

    fn state(&self) -> Outcome<Arc<crate::http::HttpState>> {
        self.http
            .get()
            .and_then(std::sync::Weak::upgrade)
            .filter(|s| !s.stopping.is_cancelled())
            .ok_or(Unavailable(Missing::Unreachable))
    }

    fn route(&self, remote: &MlDsa65Did) -> Outcome<&Route> {
        self.routes.get(remote).ok_or(Refusal)
    }

    fn connect(self: &Arc<Self>, remote: &MlDsa65Did) -> Outcome<Arc<Connection>> {
        let route = self.route(remote)?;
        let mut slot = route.connection.lock().map_err(invalid)?;
        if self.stop.is_cancelled() {
            return Err(disconnected(()));
        }
        if let Some(peer) = slot.as_ref() {
            return Ok(peer.clone());
        }
        let mut stream =
            TcpStream::connect_timeout(&route.address, TIMEOUT).map_err(disconnected)?;
        stream
            .set_write_timeout(Some(TIMEOUT))
            .map_err(disconnected)?;
        // A fixed-width selector tells the listener which pin to challenge.
        // Peer::open authenticates both identities and the pair secret.
        stream
            .write_all(&self.key.did().digest())
            .map_err(disconnected)?;
        let peer = self.open(stream, remote.clone())?;
        *slot = Some(peer.clone());
        Ok(peer)
    }

    fn accept(self: &Arc<Self>, mut stream: TcpStream) -> Outcome<Arc<Connection>> {
        stream
            .set_read_timeout(Some(TIMEOUT))
            .map_err(disconnected)?;
        let mut digest = [0; 32];
        stream.read_exact(&mut digest).map_err(disconnected)?;
        self.open(stream, MlDsa65Did::from_digest(digest))
    }

    fn open(self: &Arc<Self>, stream: TcpStream, remote: MlDsa65Did) -> Outcome<Arc<Connection>> {
        let permit = self
            .capacity
            .clone()
            .try_acquire_owned()
            .map_err(disconnected)?;
        let socket = stream.try_clone().map_err(disconnected)?;
        let secret = &self.route(&remote)?.secret;
        let (peer, incoming) = Peer::open(stream, self.key.clone(), remote, secret, TIMEOUT)?;
        let peer = Arc::new(Connection { peer, socket });
        let pool = self.clone();
        let live = peer.clone();
        self.tasks.spawn_on(
            async move {
                let _permit = permit;
                let stop = pool.stop.clone();
                let worker_peer = live.clone();
                let mut worker =
                    tokio::task::spawn_blocking(move || pool.serve(worker_peer, incoming));
                tokio::select! {
                    _ = &mut worker => {},
                    _ = stop.cancelled() => {
                        let _ = live.socket.shutdown(Shutdown::Both);
                        let _ = worker.await;
                    }
                }
            },
            &self.runtime,
        );
        Ok(peer)
    }

    fn serve(self: &Arc<Self>, live: Arc<Connection>, incoming: mpsc::Receiver<Incoming>) {
        let closed = self.stop.child_token();
        let slots = Arc::new(Semaphore::new(8));
        // Bound queued work to one full peer batch, including calls waiting
        // for another request on the same source.
        let pending = Arc::new(Semaphore::new(64));
        let mut tails = BTreeMap::<Key, CancellationToken>::new();
        for call in incoming {
            if closed.is_cancelled() {
                break;
            }
            let space = match &call.request {
                Request::Stage(q) | Request::Subscribe(q) => q.stage.source_space,
                Request::Fence(d) => d.space_id,
                Request::Release { space, .. } => *space,
                Request::Repair(gap) => gap.after.source_space,
                // Apply notices and authority changes in wire order.
                Request::Notice(_) | Request::Record(..) | Request::Spend(_) => {
                    if call.handle(|peer, req| self.notice(peer, req)).is_err() {
                        break;
                    }
                    continue;
                }
            };
            let Ok(queued) = pending.clone().try_acquire_owned() else {
                break;
            };
            // Each source waits for its predecessor before taking either
            // worker permit. Only the connection reader appends to a chain.
            tails.retain(|_, done| !done.is_cancelled());
            let done = CancellationToken::new();
            let previous = tails.insert(space, done.clone());
            let pool = self.clone();
            let slots = slots.clone();
            let closed = closed.clone();
            let live = live.clone();
            self.tasks.spawn_on(
                async move {
                    let _done = done.drop_guard();
                    let ready = async {
                        if let Some(previous) = previous {
                            previous.cancelled().await;
                        }
                        let local = slots.acquire_owned().await.expect("connection slots");
                        let global = pool
                            .workers
                            .clone()
                            .acquire_owned()
                            .await
                            .expect("peer workers");
                        (local, global)
                    };
                    let permits = tokio::select! {
                        biased;
                        _ = closed.cancelled() => return,
                        permits = ready => permits,
                    };
                    // Peer::respond assigns the frame sequence under the
                    // writer lock, so independent replies can finish first.
                    drop(queued);
                    let stop = closed.clone();
                    let result = tokio::task::spawn_blocking(move || {
                        let _permits = permits;
                        if stop.is_cancelled() {
                            return Ok(());
                        }
                        call.handle(|peer, req| pool.dispatch(space, peer, req))
                    })
                    .await;
                    if !matches!(result, Ok(Ok(()))) {
                        closed.cancel();
                        let _ = live.socket.shutdown(Shutdown::Both);
                    }
                },
                &self.runtime,
            );
        }
        closed.cancel();
        self.forget(&live);
    }

    fn forget(&self, live: &Arc<Connection>) {
        let _ = live.socket.shutdown(Shutdown::Both);
        if let Ok(route) = self.route(live.remote())
            && let Ok(mut cached) = route.connection.lock()
            && cached.take_if(|p| Arc::ptr_eq(p, live)).is_some()
            && let Ok(mut state) = route.mirror.lock()
        {
            state.epoch += 1;
            for sub in state.active.values_mut() {
                if let Some(wake) = &sub.wake {
                    sub.mirror.projection().release();
                    wake.notify_one();
                }
            }
        }
    }

    // Only repeat idempotent operations after transport loss. A policy
    // refusal or a stale generation is a definitive source response.
    fn call<T>(
        self: &Arc<Self>,
        remote: &MlDsa65Did,
        run: impl Fn(&Peer) -> Outcome<T>,
    ) -> Outcome<T> {
        let peer = self.connect(remote)?;
        match run(&peer) {
            Err(Unavailable(Missing::Unreachable)) => {
                self.forget(&peer);
                let fresh = self.connect(remote)?;
                run(&fresh)
            }
            result => result,
        }
    }

    /// Executes one signed stage without transferring the input relation.
    pub fn read(
        self: &Arc<Self>,
        remote: &MlDsa65Did,
        query: &Query,
    ) -> Outcome<RemoteStageResponse> {
        self.call(remote, |peer| peer.read(query))
    }

    /// Issues a bounded wave on one pinned connection. Keep completed outcomes
    /// and retry only reads whose replies were lost.
    pub fn fanout(
        self: &Arc<Self>,
        remote: &MlDsa65Did,
        queries: &[Query],
    ) -> Outcome<Vec<Outcome<RemoteStageResponse>>> {
        // A subscription reply includes the signed stage image. Request the
        // lease in that same wave so no second snapshot or per-input RTT is needed.
        if queries.iter().any(|q| q.listener.is_some()) {
            if queries.iter().any(|q| q.listener.is_none()) {
                return Err(Refusal);
            }
            let epoch = self.route(remote)?.mirror.lock().map_err(invalid)?.epoch;
            let replies = self.call(remote, |peer| peer.subscribe_all(queries, now))?;
            return Ok(queries
                .iter()
                .zip(replies)
                .map(|(q, result)| {
                    let key = self.install(remote, q, epoch, result?)?;
                    self.image(remote, key)
                })
                .collect());
        }
        let mut replies = self.call(remote, |peer| peer.fanout(queries))?;
        for (reply, query) in replies.iter_mut().zip(queries) {
            if matches!(reply, Err(Unavailable(Missing::Unreachable))) {
                *reply = self.read(remote, query);
            }
        }
        Ok(replies)
    }

    /// A native submission owns its projection until release or expiry.
    pub fn subscribe(self: &Arc<Self>, remote: &MlDsa65Did, query: &Query) -> Outcome<()> {
        let epoch = self.route(remote)?.mirror.lock().map_err(invalid)?.epoch;
        let mirror = self.call(remote, |peer| peer.subscribe(query, now))?;
        self.install(remote, query, epoch, mirror).map(|_| ())
    }

    fn install(
        self: &Arc<Self>,
        remote: &MlDsa65Did,
        query: &Query,
        epoch: u64,
        mirror: RemoteMirror,
    ) -> Outcome<Key> {
        let route = self.route(remote)?;
        let (key, wake) = match &query.listener {
            Some((key, wake)) => (*key, Some(wake.clone())),
            None => (content_hash(&query.encode()?), None),
        };
        let next = Subscription {
            wake,
            projection: content_hash(&query.stage.encode()?),
            mirror,
            until: query.until_ms,
            dependency: FenceDependency {
                space_id: query.stage.source_space,
                expected_generation: query.stage.generation,
                relied_position: 0,
                required_grants: vec![query.stage.viewer_clearance],
                required_members: vec![(PrincipalId(query.viewer().digest()), Role::Reader)],
                relied_rows: vec![],
            },
        };
        let (prior, accepted) = {
            let mut state = route.mirror.lock().map_err(invalid)?;
            state.active.retain(|_, s| s.until > now());
            if state.epoch != epoch
                || (state.active.len() >= 256 && !state.active.contains_key(&key))
            {
                (Some(next), false)
            } else {
                (state.active.insert(key, next), true)
            }
        };
        if let Some(prior) = prior
            && let Ok(peer) = self.connect(remote)
        {
            let _ = prior.mirror.release(&peer);
        }
        accepted.then_some(key).ok_or(Unavailable(Missing::Lease))
    }

    fn release(&self, remote: &MlDsa65Did, key: Key) -> Outcome<()> {
        let route = self.route(remote)?;
        let active = route
            .mirror
            .lock()
            .map_err(invalid)?
            .active
            .remove(&key)
            .ok_or(Refusal)?;
        let peer = route.connection.lock().map_err(invalid)?.clone();
        if let Some(peer) = peer {
            active.mirror.release(&peer)?;
        }
        Ok(())
    }

    /// Rechecks the lease and clearance locally, including during an outage.
    pub fn mirror(&self, remote: &MlDsa65Did, submission: &[u8]) -> Outcome<RemoteStageResponse> {
        self.image(remote, content_hash(submission))
    }

    fn image(&self, remote: &MlDsa65Did, key: Key) -> Outcome<RemoteStageResponse> {
        let mut state = self.route(remote)?.mirror.lock().map_err(invalid)?;
        let active = state
            .active
            .get_mut(&key)
            .ok_or(Unavailable(Missing::Lease))?;
        if now() >= active.until {
            return Err(Unavailable(Missing::Lease));
        }
        let scope = active.mirror.scope();
        let reader = Reader {
            scope,
            facts: &[Atom::User(
                MlDsa65Did::from_digest(active.mirror.viewer()).to_string(),
            )],
            required: &BTreeMap::new(),
        };
        let read = active
            .mirror
            .projection()
            .read(&reader, now(), Display::WithinLease)?;
        active.dependency.relied_position = read.token.dependency.mirror_position;
        Ok(RemoteStageResponse {
            source_space: active.dependency.space_id,
            generation: active.dependency.expected_generation,
            resource: scope.resource,
            viewer_clearance: scope.grant,
            source_position: read.token.dependency.mirror_position,
            projection: active.projection,
            rows: read.rows.to_vec(),
            labels: read.labels.clone(),
        })
    }

    /// Checks the signed dependency digest, authority, head and expiry.
    pub fn confirm(
        self: &Arc<Self>,
        remote: &MlDsa65Did,
        d: &FenceDependency,
    ) -> Outcome<FenceConfirmation> {
        let proof = self.call(remote, |peer| peer.confirm(d).map_err(invalid))?;
        FenceCoordinator::<Identity>::verify_confirmations(
            std::slice::from_ref(d),
            std::slice::from_ref(&proof),
            &[(d.space_id, remote.to_string())].into(),
            now(),
        )
        .map_err(invalid)?;
        Ok(proof)
    }

    fn dispatch(self: &Arc<Self>, space: Key, peer: &Peer, request: Request) -> Outcome<Reply> {
        if let Some(source) = self.live.get(&space) {
            return source.dispatch(self, peer, request);
        }
        self.sources
            .get(&space)
            .ok_or(Unavailable(Missing::Space))?
            .lock()
            .map_err(invalid)?
            .as_mut()
            .ok_or(Unavailable(Missing::Space))?
            .dispatch(peer, request)
    }

    fn notice(&self, peer: &Peer, request: Request) -> Outcome<Reply> {
        match request {
            Request::Notice(Notice::Home(lease)) => {
                let Some(Home::Remote(mirror)) = self.homes.0.get(&lease.issuer) else {
                    return Err(Refusal);
                };
                if lease.until_ms.saturating_sub(lease.issued_ms) > LEASE_MS {
                    return Err(Refusal);
                }
                mirror.install(peer, lease)?;
                self.sessions.refresh_authority();
            }
            Request::Record(generation, proof) => {
                let Some(Home::Local {
                    peer: reader,
                    generation: expected,
                    ..
                }) = self.homes.0.get(&proof.issuer.digest())
                else {
                    return Err(Refusal);
                };
                if *expected != generation || peer.remote() != reader {
                    return Err(Refusal);
                }
                self.homes
                    .record(&proof.issuer, &proof.target)
                    .map_err(invalid)?;
                self.sessions.refresh_authority();
                self.publish_home(proof.issuer.digest(), peer)?;
            }
            Request::Notice(notice) => {
                let mut slot = self.route(peer.remote())?.mirror.lock().map_err(invalid)?;
                match notice {
                    Notice::Revoke {
                        space,
                        generation,
                        target,
                    } => {
                        slot.epoch += 1;
                        for active in slot.active.values_mut().filter(|a| {
                            a.dependency.space_id == space
                                && a.dependency.expected_generation == generation
                        }) {
                            active.mirror.apply(
                                peer,
                                Notice::Revoke {
                                    space,
                                    generation,
                                    target,
                                },
                                now(),
                            )?;
                            if let Some(wake) = &active.wake {
                                wake.notify_one();
                            }
                        }
                    }
                    Notice::Push(id, _) | Notice::Heartbeat(id, _) => {
                        let active = slot
                            .active
                            .values_mut()
                            .find(|a| a.mirror.id == id)
                            .ok_or(Refusal)?;
                        let result = active.mirror.apply(peer, notice, now());
                        if let Some(wake) = &active.wake {
                            wake.notify_one();
                        }
                        result?;
                    }
                    Notice::Home(_) => return Err(Refusal),
                }
            }
            _ => return Err(Refusal),
        }
        Ok(Reply::Ack)
    }

    fn publish_home(&self, issuer: Key, connection: &Peer) -> Outcome<()> {
        let Some(Home::Local {
            peer,
            generation,
            revoked,
            ..
        }) = self.homes.0.get(&issuer)
        else {
            return Err(Refusal);
        };
        if peer != connection.remote() {
            return Err(Refusal);
        }
        let revoked = revoked.lock().map_err(invalid)?.clone();
        let issued_ms = now();
        connection
            .home(&RevocationLease {
                issuer,
                generation: *generation,
                issued_ms,
                until_ms: issued_ms + LEASE_MS,
                revoked,
            })?
            .acknowledged()
    }
}

/// Owns the listener, its dispatch workers and the outgoing session cache.
pub struct Node {
    pub pool: Arc<PeerPool>,
    pub address: Option<SocketAddr>,
    socket: bool,
}

impl Node {
    /// Shares the deployment identity and revocation policy with HTTP sessions.
    pub async fn start(config: PeerConfig, public: &Path, auth: Auth) -> HostResult<(Self, Auth)> {
        let public = public.canonicalize()?;
        let path = std::env::var_os("CF_ROW_SIGNING_SEED_FILE")
            .ok_or("Peers require CF_ROW_SIGNING_SEED_FILE")?;
        let seed = key_file(Path::new(&path), &public)?;
        let key = Arc::new(SigningKey::from_seed(&seed));
        if config.known_peers.is_empty() || config.known_peers.keys().ne(config.peer_secrets.keys())
        {
            return Err("Configure one private pair secret per pinned peer".into());
        }
        let mut routes = BTreeMap::new();
        let mut secrets = BTreeSet::new();
        for (did, address) in config.known_peers {
            let secret = key_file(&config.peer_secrets[&did], &public)?;
            if did == *key.did() || secret == seed || secret == [0; 32] || !secrets.insert(secret) {
                return Err("Expected distinct peers and independent pair secrets".into());
            }
            routes.insert(
                did,
                Route {
                    address,
                    secret,
                    connection: Mutex::default(),
                    mirror: Mutex::default(),
                },
            );
        }
        let mut homes = Homes::default();
        for home in config.peer_homes {
            if !routes.contains_key(&home.peer.parse::<MlDsa65Did>()?) {
                return Err("Unpinned home peer".into());
            }
            homes.register(home, &public)?;
        }
        let homes = Arc::new(homes);
        let mut sessions = crate::lifecycle::SessionConfig {
            authority: std::env::var("CF_ROW_AUTHORITY").ok(),
            ..Default::default()
        };
        if !homes.0.is_empty() {
            sessions.delegations = Some(Policy {
                revocations: homes.clone(),
                represents_ms: LEASE_MS,
                acts_for_ms: LEASE_MS,
            });
        }
        let mut auth = auth.with_sessions(SigningKey::from_seed(&seed), sessions)?;
        let inputs = scheduler::Inputs::new(config.peer_inputs, &routes)?;
        let mut live = BTreeMap::new();
        let mut sources = BTreeMap::new();
        for export in config.peer_exports {
            if !routes.contains_key(&export.peer.parse::<MlDsa65Did>()?) {
                return Err("Unpinned export reader".into());
            }
            let space = space_digest(&export.space_id).ok_or("Invalid source space")?;
            if live.contains_key(&space) || sources.contains_key(&space) {
                return Err("Duplicate peer source".into());
            }
            if export.sqlite_path.is_none() {
                live.insert(space, live::ExportSource::new(export)?);
                continue;
            }
            let source = Source::open(export, &public)?;
            if sources
                .insert(source.space.id(), Mutex::new(Some(source)))
                .is_some()
            {
                return Err("Duplicate peer source".into());
            }
        }
        let pool = Arc::new(PeerPool {
            key,
            routes,
            sources,
            live,
            inputs,
            http: Default::default(),
            workers: Arc::new(Semaphore::new(16)),
            homes,
            sessions: auth.sessions().ok_or("Missing HTTP deployment identity")?,
            stop: CancellationToken::new(),
            tasks: TaskTracker::new(),
            runtime: tokio::runtime::Handle::current(),
            capacity: Arc::new(Semaphore::new(64)),
        });
        auth.peers = Some(pool.clone());
        let address = if let Some(addr) = config.peer_listen {
            let listener = TcpListener::bind(addr).await?;
            let address = listener.local_addr()?;
            pool.tasks.spawn(pool.clone().listen(listener));
            Some(address)
        } else {
            None
        };
        for (&issuer, home) in &pool.homes.0 {
            if let Home::Local { peer, .. } = home {
                pool.tasks.spawn(pool.clone().renew(issuer, peer.clone()));
            }
        }
        if pool
            .homes
            .0
            .values()
            .any(|home| matches!(home, Home::Remote(_)))
        {
            // An idle session must also close when its home stops renewing.
            let stop = pool.stop.clone();
            let sessions = pool.sessions.clone();
            pool.tasks.spawn(async move {
                let mut timer = tokio::time::interval(Duration::from_millis(SKEW_MS));
                loop {
                    tokio::select! {
                        _ = stop.cancelled() => break,
                        _ = timer.tick() => sessions.refresh_authority(),
                    }
                }
            });
        }
        Ok((
            Self {
                pool,
                address,
                socket: config.peer_socket,
            },
            auth,
        ))
    }

    /// Binds native calls to the same live roles as the HTTP space.
    pub async fn single(&self, auth: &Auth, space: &crate::queue::Space) -> HostResult<()> {
        if !self.socket {
            return Ok(());
        }
        let id = space.queue.id.as_slice().try_into()?;
        let members = crate::source::membership(&space.queue, None)
            .await
            .map_err(|_| "Space unavailable")?;
        self.local(Consumers::Single(
            id,
            auth.pattern_space(&id).with_members(&members),
        ))
    }

    /// Shares the directory's weak runtime handle without keeping spaces awake.
    pub fn multi(&self, config: &mut crate::config::MultiConfig) -> HostResult<()> {
        if !self.socket {
            return Ok(());
        }
        if config.home_link.is_some() || config.spaces.is_empty() {
            return Err("Expected a registered space directory".into());
        }
        let (send, recv) = tokio::sync::oneshot::channel();
        config.home_link = Some(crate::config::RootLink(crate::config::Link::Publisher(
            send,
        )));
        let (directory, reader) = tokio::sync::watch::channel(None);
        self.local(Consumers::Multi(reader))?;
        let stop = self.pool.stop.clone();
        self.pool.tasks.spawn(async move {
            tokio::select! {
                _ = stop.cancelled() => {},
                result = recv => {let _ = directory.send(result.ok());}
            }
        });
        Ok(())
    }

    /// Stops acceptance and drains active peer and native requests.
    pub async fn shutdown(self) -> HostResult<()> {
        self.pool.stop.cancel();
        self.pool.tasks.close();
        self.pool.tasks.wait().await;
        for source in self.pool.sources.values() {
            if let Some(source) = source.lock().map_err(|_| "Peer source fault")?.take() {
                source.space.park()?;
            }
        }
        Ok(())
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.pool.stop.cancel();
    }
}

impl PeerPool {
    async fn listen(self: Arc<Self>, listener: TcpListener) {
        let handshakes = Arc::new(Semaphore::new(16));
        loop {
            tokio::select! {
                _ = self.stop.cancelled() => break,
                result = listener.accept() => {
                    let Ok((stream, _)) = result else {break};
                    let Ok(permit) = handshakes.clone().try_acquire_owned() else {continue};
                    let pool = self.clone();
                    self.tasks.spawn_blocking(move || {
                        let _permit = permit;
                        if let Ok(stream) = stream.into_std() && stream.set_nonblocking(false).is_ok() {
                            let _ = pool.accept(stream);
                        }
                    });
                }
            }
        }
    }

    async fn renew(self: Arc<Self>, issuer: Key, peer: MlDsa65Did) {
        let mut timer = tokio::time::interval(Duration::from_millis(LEASE_MS / 3));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                _ = self.stop.cancelled() => break,
                _ = timer.tick() => {
                    let pool = self.clone();
                    let peer = peer.clone();
                    let _ = tokio::task::spawn_blocking(move || {
                        pool.call(&peer, |link| pool.publish_home(issuer, link))
                    }).await;
                }
            }
        }
    }
}

type Directory = std::sync::Weak<crate::runtime::SpaceRuntime<crate::runtime::browser::Browser>>;

enum Consumers {
    Single(Key, SpaceRoles),
    Multi(tokio::sync::watch::Receiver<Option<Directory>>),
}

impl Consumers {
    async fn roles(&self, space: Key) -> Outcome<SpaceRoles> {
        match self {
            Self::Single(id, roles) if space == *id => Ok(roles.clone()),
            Self::Multi(directory) => {
                let runtime = directory
                    .clone()
                    .wait_for(Option::is_some)
                    .await
                    .map_err(invalid)?
                    .as_ref()
                    .and_then(Directory::upgrade)
                    .ok_or(Refusal)?;
                runtime
                    .access(space, |root| root.endpoint().map(|e| e.roles.clone()))
                    .await
                    .map_err(invalid)?
                    .ok_or(Refusal)
            }
            _ => Err(Refusal),
        }
    }
}

impl Query {
    /// Canonical POST body for the private native stage endpoint. The viewer
    /// signs for the source and consumer DIDs before handing off the query.
    pub fn submission(&self) -> Outcome<Vec<u8>> {
        self.encode()
    }
}

#[cfg(not(unix))]
impl Node {
    fn local(&self, _: Consumers) -> HostResult<()> {
        Err("The private peer socket requires Unix".into())
    }
}

#[cfg(unix)]
mod local {
    use super::*;
    use axum::{
        Router,
        body::Bytes,
        extract::{Path as Params, State},
        http::StatusCode,
        routing::{delete, post},
    };
    use std::os::unix::fs::PermissionsExt;

    struct Native {
        pool: Arc<PeerPool>,
        consumers: Consumers,
    }

    impl Node {
        pub(super) fn local(&self, consumers: Consumers) -> HostResult<()> {
            let dir = tempfile::Builder::new()
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir()?;
            let path = dir.path().join("peer.sock");
            let listener = tokio::net::UnixListener::bind(&path)?;
            let state = Arc::new(Native {
                pool: self.pool.clone(),
                consumers,
            });
            let router = Router::new()
                .route("/spaces/{consumer}/peers/{peer}/{action}", post(stage))
                .route("/peers/{peer}/revocations/{generation}", post(record))
                .route("/exports/{space}/{kind}/{target}", delete(revoke))
                .with_state(state);
            let stop = self.pool.stop.clone();
            self.pool.tasks.spawn(async move {
                let _dir = dir;
                let _ = axum::serve(listener, router)
                    .with_graceful_shutdown(stop.cancelled_owned())
                    .await;
            });
            eprintln!("Native peer socket {}", path.display());
            Ok(())
        }
    }

    fn status(error: commonfabric_core_exec::remote::Failure) -> StatusCode {
        match error {
            Refusal => StatusCode::FORBIDDEN,
            Unavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    async fn stage(
        State(state): State<Arc<Native>>,
        Params((consumer, peer, action)): Params<(String, String, String)>,
        body: Bytes,
    ) -> Result<Vec<u8>, StatusCode> {
        let id = space_digest(&consumer).ok_or(StatusCode::BAD_REQUEST)?;
        let remote = peer.parse().map_err(|_| StatusCode::BAD_REQUEST)?;
        let roles = state.consumers.roles(id).await.map_err(status)?;
        tokio::task::spawn_blocking(move || {
            let pool = &state.pool;
            if matches!(action.as_str(), "mirror" | "fence" | "release") {
                let (viewer, dependency) = {
                    let state = pool.route(&remote)?.mirror.lock().map_err(invalid)?;
                    let active = state.active.get(&content_hash(&body)).ok_or(Refusal)?;
                    if now() >= active.until {
                        return Err(Refusal);
                    }
                    (
                        PrincipalId(active.mirror.viewer()),
                        active.dependency.clone(),
                    )
                };
                if !role(viewer, &roles).is_some_and(Role::can_read) {
                    return Err(Refusal);
                }
                if action == "release" {
                    pool.release(&remote, content_hash(&body))?;
                    return Ok(vec![]);
                }
                let result = if action == "mirror" {
                    pool.mirror(&remote, &body)?.encode()
                } else {
                    wire::confirmation(&pool.confirm(&remote, &dependency)?)
                }?;
                return role(viewer, &roles)
                    .is_some_and(Role::can_read)
                    .then_some(result)
                    .ok_or(Refusal);
            }
            // Relay the original signature unchanged. The source reconstructs
            // the statement using its local and authenticated remote DIDs.
            let link = pool.connect(&remote)?;
            let Request::Stage(q) = Request::decode(&link, Kind::Stage, &body)? else {
                return Err(Refusal);
            };
            if q.attested {
                return Err(Refusal);
            }
            let viewer = PrincipalId(q.viewer().digest());
            let allowed = || role(viewer, &roles).is_some_and(Role::can_read) && now() < q.until_ms;
            if !allowed() {
                return Err(Refusal);
            }
            let result = match action.as_str() {
                "read" => pool.read(&remote, &q)?.encode(),
                "subscribe" => {
                    pool.subscribe(&remote, &q)?;
                    pool.mirror(&remote, &body)?.encode()
                }
                _ => Err(Refusal),
            }?;
            allowed().then_some(result).ok_or(Refusal)
        })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map_err(status)
    }

    async fn record(
        State(state): State<Arc<Native>>,
        Params((peer, generation)): Params<(String, u64)>,
        body: Bytes,
    ) -> Result<(), StatusCode> {
        let remote = peer.parse().map_err(|_| StatusCode::BAD_REQUEST)?;
        tokio::task::spawn_blocking(move || {
            let proof = commonfabric_core_identity::Revocation::decode(&body).map_err(invalid)?;
            proof.verify(&[], now(), |_| true).map_err(invalid)?;
            state
                .pool
                .call(&remote, |link| link.record(generation, &proof))
        })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map_err(status)
    }

    // Only the private operator endpoint changes membership. The peer
    // transport carries invalidations after the source commits the change.
    async fn revoke(
        State(state): State<Arc<Native>>,
        Params((space, kind, target)): Params<(String, String, String)>,
    ) -> Result<(), StatusCode> {
        let id = space_digest(&space).ok_or(StatusCode::BAD_REQUEST)?;
        let target = match kind.as_str() {
            "members" => Revoked::Member(
                target
                    .parse::<MlDsa65Did>()
                    .map_err(|_| StatusCode::BAD_REQUEST)?
                    .digest(),
            ),
            "grants" => Revoked::Grant(decode_hex(&target).ok_or(StatusCode::BAD_REQUEST)?),
            _ => return Err(StatusCode::BAD_REQUEST),
        };
        tokio::task::spawn_blocking(move || {
            let pool = &state.pool;
            let (remote, generation) = {
                let mut guard = pool
                    .sources
                    .get(&id)
                    .ok_or(Refusal)?
                    .lock()
                    .map_err(invalid)?;
                let source = guard.as_mut().ok_or(Refusal)?;
                let generation = source.space.durable().generation;
                let remote = MlDsa65Did::from_digest(source.scope.grantee);
                match target {
                    Revoked::Grant(grant) => {
                        if grant != source.scope.grant {
                            return Err(Refusal);
                        }
                        if LabelStore::open(source.space.store())
                            .map_err(invalid)?
                            .grant(&grant)
                            .is_some()
                        {
                            source
                                .space
                                .write_labels(|tx| tx.record_revocation(grant))
                                .map_err(invalid)?;
                        }
                        source.leases.clear();
                    }
                    Revoked::Member(viewer) => {
                        // Store::set_member needs the exclusive writer. Hold
                        // the lane through park and reopen, and fail closed
                        // if the writer cannot recover its generation.
                        let mut source = guard.take().ok_or(Refusal)?;
                        let path = source.space.store().path().to_owned();
                        source.space.park().map_err(invalid)?;
                        let mut store = Store::open(path).map_err(invalid)?;
                        let head = store
                            .reader()
                            .and_then(|mut r| r.read(|s| s.image_positions()))
                            .map_err(invalid)?;
                        if head.generation != generation {
                            return Err(Refusal);
                        }
                        let result =
                            store.set_member(Subject::Principal(PrincipalId(viewer)), None);
                        let (bound, journal) = crate::queue::journal(&store).map_err(invalid)?;
                        source.space = Space::open(id, store, bound, journal).map_err(invalid)?;
                        source
                            .leases
                            .retain(|_, (_, q)| q.viewer().digest() != viewer);
                        *guard = Some(source);
                        result.map_err(invalid)?;
                    }
                }
                (remote, generation)
            };
            pool.call(&remote, |peer| {
                peer.revoke(id, generation, target)?.acknowledged()
            })
        })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map_err(status)
    }
}
