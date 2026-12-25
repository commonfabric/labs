//! One reader demultiplexes authenticated replies and incoming operations.
//! Writers assign sequence numbers under the socket lock in wire order.

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    net::{Shutdown, TcpStream},
    sync::{Arc, Mutex, Weak, mpsc},
    thread,
    time::Duration,
};

use commonfabric_core_exec::{
    mirror::{Delta, Lease, Mirror, RepairRequest, Scope},
    remote::{Failure, Failure::Refusal, Key, Outcome, RemoteStageResponse},
};
use commonfabric_core_identity::{MlDsa65Did, SigningKey};
use commonfabric_core_store::fence::{
    FenceConfirmation, FenceDependency, FenceError, FenceRefusal, SpendRequest, SpendResult,
};

use super::{
    Identity, PeerError, PeerResult, disconnected, invalid,
    node::{Incoming, Notice, Query, Request, Revoked, verify_delta, verify_lease},
    wire::{self, Frame, Kind, fields, pack},
};

use super::{
    federation::{decode, encode},
    topology::{Origin, PathUpdate, Paths, Topology},
};

type Waiters = BTreeMap<u64, (Kind, mpsc::Sender<PeerResult<Vec<u8>>>)>;

struct Writer {
    stream: TcpStream,
    traffic: wire::Traffic,
}

impl Writer {
    fn write(&mut self, bytes: &[u8]) -> Outcome<()> {
        self.stream.write_all(bytes).map_err(|error| {
            // A partial write leaves the stream between frame boundaries.
            let _ = self.stream.shutdown(Shutdown::Both);
            disconnected(error)
        })
    }
}

struct Link {
    key: Arc<SigningKey>,
    remote: MlDsa65Did,
    /// The remote server's public key, which its hello frame carried. Every
    /// later statement the remote server signs is verified with it.
    remote_key: commonfabric_core_identity::PublicKey,
    writer: Mutex<Writer>,
    waiters: Mutex<Option<Waiters>>,
    viewer_proofs: Mutex<BTreeSet<Key>>,
    timeout: Duration,
}

impl Drop for Link {
    fn drop(&mut self) {
        if let Ok(writer) = self.writer.get_mut() {
            let _ = writer.stream.shutdown(Shutdown::Both);
        }
    }
}

/// A pinned server connection. Incoming requests must be dispatched separately
/// from any thread waiting for that peer to return a reply.
#[derive(Clone)]
pub struct Peer(Arc<Link>);

pub(crate) struct WeakPeer(Weak<Link>);

impl Peer {
    pub(crate) fn downgrade(&self) -> WeakPeer {
        WeakPeer(Arc::downgrade(&self.0))
    }
}

impl WeakPeer {
    pub(crate) fn upgrade(&self) -> Option<Peer> {
        let link = self.0.upgrade()?;
        let open = link.waiters.lock().ok()?.is_some();
        open.then_some(Peer(link))
    }

    pub(crate) fn same_link(&self, peer: &Peer) -> bool {
        self.0.ptr_eq(&Arc::downgrade(&peer.0))
    }
}

/// An in-flight call. Dropping the handle abandons delivery of the result.
pub struct Pending {
    peer: Peer,
    id: u64,
    reply: mpsc::Receiver<PeerResult<Vec<u8>>>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Ok(mut state) = self.peer.0.waiters.lock()
            && let Some(waiters) = state.as_mut()
        {
            waiters.remove(&self.id);
        }
    }
}

impl Pending {
    pub(super) fn wait(self) -> Outcome<Vec<u8>> {
        Ok(self.wait_peer()?)
    }

    pub(super) fn wait_peer(self) -> PeerResult<Vec<u8>> {
        self.reply
            .recv_timeout(self.peer.0.timeout)
            .map_err(disconnected)?
    }

    pub fn acknowledged(self) -> PeerResult<()> {
        fields::<0>(&self.wait_peer()?)?;
        Ok(())
    }
}

impl Peer {
    /// Open a mutually authenticated session. Provision an independent random
    /// 32-byte secret privately to this pair of principals before connecting.
    pub fn open(
        stream: TcpStream,
        key: Arc<SigningKey>,
        remote: MlDsa65Did,
        shared_secret: &Key,
        timeout: Duration,
    ) -> Outcome<(Self, mpsc::Receiver<Incoming>)> {
        Self::open_tracked(stream, key, remote, shared_secret, timeout, None)
    }

    pub(crate) fn open_tracked(
        mut stream: TcpStream,
        key: Arc<SigningKey>,
        remote: MlDsa65Did,
        shared_secret: &Key,
        timeout: Duration,
        reader: Option<(
            tokio_util::task::task_tracker::TaskTrackerToken,
            tokio::sync::oneshot::Sender<()>,
        )>,
    ) -> Outcome<(Self, mpsc::Receiver<Incoming>)> {
        stream.set_nodelay(true).map_err(disconnected)?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(disconnected)?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(disconnected)?;
        let (traffic, mut receive, remote_key) =
            wire::authenticate(&mut stream, &key, &remote, shared_secret)?;
        stream.set_read_timeout(None).map_err(disconnected)?;
        let peer = Self(Arc::new(Link {
            key,
            remote,
            remote_key,
            writer: Mutex::new(Writer {
                stream: stream.try_clone().map_err(disconnected)?,
                traffic,
            }),
            waiters: Mutex::new(Some(BTreeMap::new())),
            viewer_proofs: Mutex::default(),
            timeout,
        }));
        let (send, recv) = mpsc::sync_channel(64);
        let weak = Arc::downgrade(&peer.0);
        thread::Builder::new()
            .spawn(move || {
                let _reader = reader;
                let result = Self::receive(&mut stream, &mut receive, &weak, send, timeout);
                let _ = stream.shutdown(Shutdown::Both);
                if let Failure::Limit(limit) = result {
                    eprintln!("Closed the connection to another server: {limit}");
                }
                if let Some(link) = weak.upgrade()
                    && let Ok(mut state) = link.waiters.lock()
                    && let Some(waiters) = state.take()
                {
                    for (_, (_, reply)) in waiters {
                        let _ = reply.send(Err(result.into()));
                    }
                }
            })
            .map_err(disconnected)?;
        Ok((peer, recv))
    }

    fn receive(
        stream: &mut TcpStream,
        traffic: &mut wire::Traffic,
        link: &Weak<Link>,
        send: mpsc::SyncSender<Incoming>,
        timeout: Duration,
    ) -> Failure {
        let mut next = || -> Outcome<()> {
            let frame = traffic.receive(stream, timeout)?;
            let peer = Peer(link.upgrade().ok_or(Refusal)?);
            if frame.reply {
                let mut state = peer.0.waiters.lock().map_err(disconnected)?;
                if let Some((kind, reply)) = state.as_mut().ok_or(Refusal)?.remove(&frame.id) {
                    if kind != frame.kind {
                        return Err(Refusal);
                    }
                    let _ = reply.send(wire::unpack_response(&frame.body));
                }
            } else {
                let request = Request::decode(&peer, frame.kind, &frame.body)?;
                send.try_send(Incoming {
                    peer,
                    id: frame.id,
                    kind: frame.kind,
                    request,
                })
                .map_err(disconnected)?;
            }
            Ok(())
        };
        loop {
            if let Err(failure) = next() {
                return failure;
            }
        }
    }

    pub fn remote(&self) -> &MlDsa65Did {
        &self.0.remote
    }
    pub fn local(&self) -> &MlDsa65Did {
        self.0.key.did()
    }
    pub(super) fn key(&self) -> &SigningKey {
        &self.0.key
    }

    pub(super) fn remote_key(&self) -> &commonfabric_core_identity::PublicKey {
        &self.0.remote_key
    }

    // Only the signature check is stable. The connection fixes source and
    // consumer, and the digest covers viewer, statement fields and signature.
    // Access::authorize and Stage::execute still check live policy on every use.
    pub(super) fn verify_viewer(&self, query: &Query) -> Outcome<()> {
        let digest = commonfabric_core_ir::bundle::content_hash(&query.encode()?);
        let proofs = &self.0.viewer_proofs;
        if proofs.lock().map_err(disconnected)?.contains(&digest) {
            return Ok(());
        }
        query.verify(self.remote_key())?;
        let mut verified = proofs.lock().map_err(disconnected)?;
        if verified.len() >= 256 {
            verified.clear();
        }
        verified.insert(digest);
        Ok(())
    }

    pub(super) fn respond(&self, kind: Kind, id: u64, result: PeerResult<Vec<u8>>) -> Outcome<()> {
        let frame = Frame {
            kind,
            id,
            reply: true,
            body: wire::response(result)?,
        };
        let mut writer = self.0.writer.lock().map_err(disconnected)?;
        let mut bytes = Vec::new();
        writer.traffic.seal(&frame, &mut bytes)?;
        writer.write(&bytes)
    }

    fn send_all(&self, kind: Kind, bodies: Vec<Vec<u8>>) -> Outcome<Vec<Pending>> {
        let mut writer = self.0.writer.lock().map_err(disconnected)?;
        let mut calls = Vec::with_capacity(bodies.len());
        let mut bytes = Vec::new();
        let mut state = self.0.waiters.lock().map_err(disconnected)?;
        let waiters = state.as_mut().ok_or_else(|| disconnected(()))?;
        if waiters.len() + bodies.len() > 64 {
            return Err(Refusal);
        }
        writer.traffic.check_batch(&bodies)?;
        for body in bodies {
            let id = writer.traffic.next()?;
            let frame = Frame {
                kind,
                id,
                reply: false,
                body,
            };
            writer.traffic.seal(&frame, &mut bytes)?;
            let (tx, reply) = mpsc::channel();
            waiters.insert(id, (kind, tx));
            calls.push(Pending {
                peer: self.clone(),
                id,
                reply,
            });
        }
        drop(state);
        writer.write(&bytes)?;
        Ok(calls)
    }

    pub(super) fn send(&self, kind: Kind, body: Vec<u8>) -> Outcome<Pending> {
        self.send_all(kind, vec![body])?.pop().ok_or(Refusal)
    }

    pub(crate) fn releases(&self, source: Key, lineage: Key, proof: &[u8]) -> Outcome<Vec<u8>> {
        self.send(Kind::Releases, pack(&[&source, &lineage, proof])?)?
            .wait()
    }

    pub(crate) fn material(
        &self,
        req: &commonfabric_core_abi::material::MaterialRequest,
    ) -> Outcome<Vec<u8>> {
        let bytes = self
            .send(Kind::Material, req.encode().ok_or(Refusal)?)?
            .wait()?;
        req.decode_response(&bytes)
            .and_then(|r| r.material)
            .ok_or(Refusal)
    }

    pub fn read(&self, query: &Query) -> PeerResult<RemoteStageResponse> {
        let bytes = self.send(Kind::Stage, query.encode()?)?.wait_peer()?;
        Ok(query.image(bytes)?)
    }

    /// Resolves a stored target within a signed export, including its link
    /// evidence. A failed transport affects only this reference.
    pub fn read_reference(
        &self,
        query: &Query,
        target: commonfabric_core_ir::identity::Id,
        plan: &commonfabric_core_ir::plan::ExecutablePlan,
        relation: commonfabric_core_ir::plan::RelationId,
        labels: &mut commonfabric_core_kernel::LabelDictionary,
    ) -> commonfabric_core_exec::runtime::ReferenceRead {
        use commonfabric_core_exec::{
            Row,
            availability::{Reason, Unavailable},
            runtime::ReferenceRead,
        };
        let result = self
            .read(query)
            .and_then(|image| {
                let row = image
                    .rows
                    .into_iter()
                    .find(|row| row.id == target)
                    .ok_or(Refusal)?;
                let mut existence = labels.intern((*image.labels).clone()).map_err(invalid)?;
                for evidence in [&row.label, &row.header[4]] {
                    let mark = labels.intern((**evidence).clone()).map_err(invalid)?;
                    existence = labels.join_ids(&existence, &mark).map_err(invalid)?;
                }
                let definition = plan.relations.get(&relation).ok_or(Refusal)?;
                let fields = row
                    .fields
                    .into_iter()
                    .map(|(id, value)| {
                        let ty = &definition.fields.get(&id).ok_or(Refusal)?.ty;
                        Ok((id, value.restore(plan, ty, labels)?))
                    })
                    .collect::<Outcome<_>>()?;
                Ok(Row { fields, existence })
            })
            .map_err(|fault| Unavailable {
                label: labels.public(),
                reason: match fault {
                    PeerError::Refusal => Reason::Refused,
                    PeerError::Limit(limit) => Reason::Error {
                        kind: "limit".into(),
                        message: limit.into(),
                    },
                    PeerError::Unavailable(_) => Reason::Syncing,
                    PeerError::TopologyError => Reason::Error {
                        kind: "topology".into(),
                        message: "Cyclic or too deep foreign path".into(),
                    },
                },
            });
        ReferenceRead::new(query.viewer().as_str().into(), result)
    }

    /// Issue all requests in one write before collecting any reply.
    pub fn fanout(&self, queries: &[Query]) -> Outcome<Vec<PeerResult<RemoteStageResponse>>> {
        if queries.len() > 64 {
            return Err(Refusal);
        }
        let bodies = queries.iter().map(Query::encode).collect::<Outcome<_>>()?;
        let calls = self.send_all(Kind::Stage, bodies)?;
        Ok(calls
            .into_iter()
            .zip(queries)
            .map(|(p, q)| p.wait_peer().and_then(|b| Ok(q.image(b)?)))
            .collect())
    }

    pub fn subscribe(&self, q: &Query, now: impl FnOnce() -> u64) -> PeerResult<RemoteMirror> {
        let data = self.send(Kind::Subscribe, q.encode()?)?.wait_peer()?;
        self.decode_mirror(q, &data, now)
    }

    fn decode_mirror(
        &self,
        q: &Query,
        data: &[u8],
        now: impl FnOnce() -> u64,
    ) -> PeerResult<RemoteMirror> {
        let [terms, sig, rows, header] = fields(data)?;
        let topology: Topology = decode(header)?;
        let mut paths = Paths::default();
        paths.attach(q.visited_path().to_vec(), q.stage.source_space, &topology)?;
        let lease = Lease::decode(terms)?;
        if lease.expires_at_ms > q.until_ms {
            return Err(PeerError::Refusal);
        }
        let id = lease.id;
        let scope = Scope {
            grantee: self.local().digest(),
            resource: q.resource,
            grant: q.stage.viewer_clearance,
        };
        let verified = verify_lease(self.remote_key(), lease, sig, header)?;
        Ok(RemoteMirror {
            topology,
            paths,
            id,
            scope,
            viewer: q.viewer().digest(),
            source: self.remote().digest(),
            space: q.stage.source_space,
            generation: q.stage.generation,
            mirror: Mirror::install(verified, scope, q.image(rows.into())?, now())?,
        })
    }

    pub fn push(&self, delta: &Delta<Lease>) -> Outcome<Pending> {
        let t = Topology::local(&delta.lease);
        self.push_chained(delta, &t, Some(t.upstream_origins[0]))
    }

    pub fn push_chained(
        &self,
        delta: &Delta<Lease>,
        t: &Topology,
        origin: Option<Origin>,
    ) -> Outcome<Pending> {
        self.send(
            Kind::Push,
            super::node::delta_frame(self, delta, t, origin)?,
        )
    }

    pub fn heartbeat(&self, lease: &Lease) -> Outcome<Pending> {
        self.heartbeat_chained(lease, &Topology::local(lease))
    }

    pub fn heartbeat_chained(&self, lease: &Lease, t: &Topology) -> Outcome<Pending> {
        let header = encode(t)?;
        self.send(
            Kind::Heartbeat,
            pack(&[
                &lease.encode()?,
                &super::node::sign_lease(self, lease, &header)?,
                &header,
            ])?,
        )
    }

    /// Fetch outside the mirror lock. Applying the signed repair checks the
    /// paths attached when the reply arrives, including any new consumers.
    pub fn repair(&self, gap: &RepairRequest) -> PeerResult<Repair> {
        let data = self
            .send(Kind::Repair, pack(&[&gap.encode()?])?)?
            .wait_peer()?;
        let (id, delta, topology, _) = verify_delta(self.remote_key(), &data)?;
        if id != gap.lease {
            return Err(PeerError::Refusal);
        }
        Ok(Repair {
            source: self.remote().digest(),
            id,
            delta,
            topology,
        })
    }

    pub fn release(&self, space: Key, generation: u64, lease: Key) -> Outcome<()> {
        self.send(
            Kind::Release,
            pack(&[&space, &generation.to_le_bytes(), &lease])?,
        )?
        .acknowledged()
        .map_err(Into::into)
    }

    pub fn revoke(&self, space: Key, generation: u64, target: Revoked) -> Outcome<Pending> {
        let (kind, id) = match target {
            Revoked::Grant(g) => (Kind::Revoke, g),
            Revoked::Member(m) => (Kind::Role, m),
        };
        self.send(kind, pack(&[&space, &generation.to_le_bytes(), &id])?)
    }

    pub fn confirm(&self, d: &FenceDependency) -> Result<FenceConfirmation, FenceRefusal> {
        let bytes = wire::dependency(d)
            .and_then(|b| self.send(Kind::Fence, b))
            .and_then(Pending::wait)
            .map_err(|_| FenceRefusal::InvalidWindow)?;
        let [status, data] = fields(&bytes).map_err(|_| FenceRefusal::InvalidWindow)?;
        match status {
            [0] => wire::parse_confirmation(data).map_err(|_| FenceRefusal::InvalidWindow),
            [1] => Err(FenceRefusal::Changed {
                at_position: wire::number(data).map_err(|_| FenceRefusal::InvalidWindow)?,
            }),
            _ => Err(FenceRefusal::InvalidWindow),
        }
    }

    pub fn spend(&self, s: &SpendRequest) -> Result<SpendResult, FenceError> {
        let data = wire::spend(s)
            .and_then(|b| self.send(Kind::Spend, b))
            .and_then(Pending::wait)
            .map_err(|_| FenceError::DispatchFailed)?;
        if data.is_empty() {
            return Ok(SpendResult::AlreadySpent);
        }
        let receipt = wire::parse_receipt(&data).map_err(|_| FenceError::RequestMismatch)?;
        receipt.verify::<Identity>(s, self.remote().as_str())?;
        Ok(SpendResult::Committed(receipt))
    }

    pub fn record(
        &self,
        generation: u64,
        record: &commonfabric_core_identity::Revocation,
    ) -> Outcome<()> {
        self.send(
            Kind::Record,
            pack(&[
                &generation.to_le_bytes(),
                &record.encode().map_err(invalid)?,
            ])?,
        )?
        .acknowledged()
        .map_err(Into::into)
    }

    pub fn home(&self, lease: &super::node::RevocationLease) -> Outcome<Pending> {
        self.send(Kind::Home, lease.encode()?)
    }
}

/// A verified repair keeps the signed topology paired with its delta.
pub struct Repair {
    source: Key,
    id: Key,
    delta: Delta,
    topology: Topology,
}

/// Delivery state for one authenticated viewer and source generation.
/// Apply notices under the same lock as reads, before acknowledging them.
pub struct RemoteMirror {
    topology: Topology,
    paths: Paths,
    pub(super) id: Key,
    scope: Scope,
    viewer: Key,
    source: Key,
    space: Key,
    generation: u64,
    mirror: Mirror,
}

impl RemoteMirror {
    pub fn lease_id(&self) -> Key {
        self.id
    }

    fn check_peer(&self, peer: &Peer) -> PeerResult<()> {
        if peer.remote().digest() != self.source || peer.local().digest() != self.scope.grantee {
            return Err(PeerError::Refusal);
        }
        Ok(())
    }

    pub fn attach_path(&mut self, peer: &Peer, visited_path: Vec<Key>) -> PeerResult<()> {
        self.check_peer(peer)?;
        let path = PathUpdate {
            lease: self.id,
            target: self.space,
            visited_path,
        };
        let t = peer.path_update(&path)?;
        if let Err(reason) = self.retarget(t) {
            peer.path_release(&path)?.acknowledged()?;
            return Err(reason.into());
        }
        self.paths
            .attach(path.visited_path, self.space, &self.topology)?;
        Ok(())
    }

    pub fn release_path(&mut self, peer: &Peer, visited_path: Vec<Key>) -> PeerResult<()> {
        self.check_peer(peer)?;
        if !self.paths.contains(&visited_path) {
            return Err(PeerError::Refusal);
        }
        let path = PathUpdate {
            lease: self.id,
            target: self.space,
            visited_path,
        };
        peer.path_release(&path)?.acknowledged()?;
        self.paths.release(&path.visited_path);
        Ok(())
    }

    pub fn apply_repair(&mut self, repair: Repair, now: u64) -> PeerResult<()> {
        if repair.source != self.source || repair.id != self.id {
            return Err(PeerError::Refusal);
        }
        self.validate_topology(&repair.topology)?;
        self.mirror.repair(repair.delta, now)?;
        self.topology = repair.topology;
        Ok(())
    }

    pub fn topology(&self) -> &Topology {
        &self.topology
    }
    pub fn retarget(
        &mut self,
        t: Topology,
    ) -> Result<(), commonfabric_core_ir::plan::UnavailableReason> {
        self.validate_topology(&t)?;
        self.topology = t;
        Ok(())
    }

    fn validate_topology(
        &mut self,
        t: &Topology,
    ) -> Result<(), commonfabric_core_ir::plan::UnavailableReason> {
        self.paths
            .check(self.space, t)
            .inspect_err(|_| self.mirror.release())
    }

    pub fn scope(&self) -> Scope {
        self.scope
    }
    pub fn viewer(&self) -> Key {
        self.viewer
    }
    pub fn projection(&mut self) -> &mut Mirror {
        &mut self.mirror
    }
    pub fn apply(&mut self, peer: &Peer, notice: Notice, now: u64) -> PeerResult<()> {
        self.check_peer(peer)?;
        match notice {
            Notice::Push(id, d, t, _) if id == self.id => {
                self.validate_topology(&t)?;
                self.mirror.push(d, now)?;
                self.topology = t;
                Ok(())
            }
            Notice::Heartbeat(id, l, t) if id == self.id => {
                self.validate_topology(&t)?;
                self.mirror.heartbeat(l, now)?;
                self.topology = t;
                Ok(())
            }
            Notice::Revoke {
                space,
                generation,
                target,
            } if space == self.space && generation == self.generation => {
                match target {
                    Revoked::Grant(g) => {
                        self.mirror.revoke(space, g);
                    }
                    Revoked::Member(v) if v == self.viewer => self.mirror.release(),
                    _ => {}
                }
                Ok(())
            }
            _ => Err(PeerError::Refusal),
        }
    }

    pub fn release(mut self, peer: &Peer) -> Outcome<()> {
        self.mirror.release();
        if peer.remote().digest() != self.source || peer.local().digest() != self.scope.grantee {
            return Err(Refusal);
        }
        peer.release(self.space, self.generation, self.id)
    }
}
