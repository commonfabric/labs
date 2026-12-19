//! Dispatch for the space writer and the receiving server's subscriptions.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, mpsc},
    thread,
};

use crate::{HostResult, lifecycle::chain::Revocations};
use commonfabric_core_exec::{
    across::Viewer,
    mirror::{Delta, Lease, RepairRequest, VerifiedLease},
    remote::{
        Failure::Refusal, Key, LeasePolicy, Outcome, RemoteStageRequest, RemoteStageResponse,
        Stage, Subscription,
    },
    roles::{Role, SpaceRoles, role},
};
use commonfabric_core_identity::{
    DelegationId, MlDsa65Did, PublicKey, SigningKey, Target, did_from_public_key, verify_signature,
};
use commonfabric_core_ir::plan::FieldId;
use commonfabric_core_kernel::{Atom, IntegrityPattern};
use commonfabric_core_store::{
    binding::{Store, Work},
    events::PrincipalId,
    fence::{
        AuthorityConsumer, AuthorityResponder, FenceDependency, FenceRefusal, SpendRequest,
        SpendResult,
    },
    sequencer::{QueuedEvent, Sequencer},
    two_commit::Space,
};

use super::{
    Identity, Peer, PeerResult, invalid,
    wire::{self, Kind, fields, fixed, number, pack},
};

use super::{
    Control,
    federation::{decode, encode},
    membership::RoleLease,
    topology::{Origin, Topology},
    watch::RuleWake,
};

/// A viewer authorizes one bound export on a named server for a named peer.
#[derive(Clone)]
pub struct Query {
    // Local delivery state never crosses the wire or participates in the proof.
    pub(super) attested: bool,
    visited_path: Vec<Key>,
    pub(super) stage: RemoteStageRequest,
    pub(super) resource: Key,
    pub(super) until_ms: u64,
    source: Key,
    consumer: Key,
    viewer: MlDsa65Did,
    /// The viewer's public key, which a query the viewer signs carries in
    /// place of the viewer's digest.
    viewer_key: Option<Box<PublicKey>>,
    /// The signature alone.
    signature: Vec<u8>,
}

impl Query {
    pub fn sign(
        stage: RemoteStageRequest,
        resource: Key,
        until_ms: u64,
        viewer: &SigningKey,
        source: &MlDsa65Did,
        consumer: &MlDsa65Did,
    ) -> Outcome<Self> {
        let mut q = Self {
            attested: false,
            visited_path: vec![],
            source: source.digest(),
            consumer: consumer.digest(),
            stage,
            resource,
            until_ms,
            viewer: viewer.did().clone(),
            viewer_key: Some(Box::new(*viewer.public_key())),
            signature: vec![],
        };
        q.signature = viewer
            .try_sign_bare(&q.statement()?)
            .map_err(invalid)?
            .to_vec();
        Ok(q)
    }
    pub fn visited_path(&self) -> &[Key] {
        &self.visited_path
    }

    pub fn with_path(
        mut self,
        path: Vec<Key>,
    ) -> Result<Self, commonfabric_core_ir::plan::UnavailableReason> {
        self.visited_path = path;
        self.check_path()?;
        Ok(self)
    }

    fn check_path(&self) -> Result<(), commonfabric_core_ir::plan::UnavailableReason> {
        let target = self.stage.source_space;
        Topology::root(Origin {
            space: target,
            generation: self.stage.generation,
            position: 0,
        })
        .check(&self.visited_path, target)
    }

    fn statement(&self) -> Outcome<Vec<u8>> {
        if self.attested {
            return pack(&[
                b"cf-row-peer/session/v2",
                &self.source,
                &self.consumer,
                &self.viewer.digest(),
                &self.resource,
                &self.until_ms.to_le_bytes(),
                &self.stage.encode()?,
            ]);
        }
        pack(&[
            b"cf-row-peer/viewer/v2",
            &self.source,
            &self.consumer,
            &self.resource,
            &self.until_ms.to_le_bytes(),
            &self.stage.encode()?,
        ])
    }
    pub(super) fn encode(&self) -> Outcome<Vec<u8>> {
        let stage = self.stage.encode()?;
        let until = self.until_ms.to_le_bytes();
        let digest = self.viewer.digest();
        let viewer: &[u8] = match &self.viewer_key {
            Some(key) if !self.attested => &key[..],
            _ => &digest,
        };
        let parts: [&[u8]; 6] = [
            &stage,
            &self.resource,
            &until,
            viewer,
            &self.signature,
            b"session",
        ];
        pack(&[
            &pack(if self.attested { &parts } else { &parts[..5] })?,
            &encode(&self.visited_path)?,
        ])
    }
    fn decode(peer: &Peer, data: &[u8]) -> Outcome<Self> {
        let [data, path] = fields(data)?;
        let (attested, [request, resource, until, viewer, signature]) = match fields::<5>(data) {
            Ok(parts) => (false, parts),
            Err(_) => {
                let [a, b, c, d, e, b"session"] = fields(data)? else {
                    return Err(Refusal);
                };
                (true, [a, b, c, d, e])
            }
        };
        let viewer_key = if attested {
            None
        } else {
            Some(Box::new(PublicKey::try_from(viewer).map_err(invalid)?))
        };
        let q = Self {
            attested,
            visited_path: decode(path)?,
            source: peer.local().digest(),
            consumer: peer.remote().digest(),
            stage: RemoteStageRequest::decode(request)?,
            resource: fixed(resource)?,
            until_ms: number(until)?,
            viewer: match viewer_key.as_deref() {
                Some(key) => did_from_public_key(key),
                None => MlDsa65Did::from_digest(fixed(viewer)?),
            },
            viewer_key,
            signature: signature.into(),
        };

        Ok(q)
    }
    /// Verifies the signature with the viewer's key that the query carries,
    /// or for an attested query with the key of the server that sent it.
    pub(super) fn verify(&self, remote_key: &PublicKey) -> Outcome<()> {
        let (key, signer) = match &self.viewer_key {
            Some(key) if !self.attested => (&**key, self.viewer.clone()),
            None if self.attested => (remote_key, MlDsa65Did::from_digest(self.consumer)),
            _ => return Err(Refusal),
        };
        match verify_signature(key, &self.statement()?, &self.signature) {
            Ok(did) if did == signer => Ok(()),
            _ => Err(Refusal),
        }
    }

    pub(super) fn image(&self, data: Vec<u8>) -> Outcome<RemoteStageResponse> {
        let image = self.stage.exchange(|_| Ok(data))?;
        if image.resource != self.resource {
            return Err(Refusal);
        }
        Ok(image)
    }
    pub fn request(&self) -> &RemoteStageRequest {
        &self.stage
    }
    pub fn viewer(&self) -> &MlDsa65Did {
        &self.viewer
    }
}

/// The host resolves policy and facts locally. A viewer proof caps the lifetime
/// of every lease, including extensions and change-index repairs.
pub struct Access<'a> {
    pub policy: &'a LeasePolicy,
    pub required: &'a BTreeMap<FieldId, Vec<IntegrityPattern>>,
    pub facts: &'a [Atom],
    pub now_ms: u64,
}

impl Access<'_> {
    /// Recheck live membership and the source's grant scope at each use.
    pub fn authorize<'a>(
        &'a self,
        peer: &'a Peer,
        q: &'a Query,
        source: &'a Space<'a>,
        stage: &'a Stage<'a>,
    ) -> Outcome<Publication<'a>> {
        let scope = self.policy.scope;
        if q.source != peer.local().digest()
            || q.consumer != peer.remote().digest()
            || scope.grantee != peer.remote().digest()
            || scope.resource != q.resource
            || scope.grant != q.stage.viewer_clearance
            || self.now_ms >= q.until_ms
            || !role(
                PrincipalId(q.viewer.digest()),
                &SpaceRoles::new(source.store().members()),
            )
            .is_some_and(Role::can_read)
        {
            return Err(Refusal);
        }
        Ok(Publication {
            source,
            stage,
            q,
            access: self,
            peer: peer.remote().digest(),
        })
    }
}

/// A single use of an installed export under current authority.
pub struct Publication<'a> {
    source: &'a Space<'a>,
    stage: &'a Stage<'a>,
    q: &'a Query,
    access: &'a Access<'a>,
    peer: Key,
}

impl Publication<'_> {
    fn viewer(&self) -> Viewer<'_> {
        Viewer {
            user: self.q.viewer.as_str(),
            grant: self.q.stage.viewer_clearance,
            now: self.access.now_ms / 1000,
            facts: self.access.facts,
            required: self.access.required,
        }
    }
    fn subscription(&self) -> Subscription<'_> {
        Subscription {
            policy: self.access.policy,
            peer: self.peer,
            now_ms: self.access.now_ms,
        }
    }
    pub fn read(&self) -> Outcome<(RemoteStageResponse, Work)> {
        let (image, work) = Stage::execute(
            Some(self.stage),
            Some(self.source),
            &self.q.stage,
            &self.viewer(),
        )?;
        if image.resource != self.q.resource {
            return Err(Refusal);
        }
        Ok((image, work))
    }
    pub fn issue(&self) -> Outcome<(Lease, RemoteStageResponse)> {
        let (mut lease, image) = self.stage.issue(
            self.source,
            &self.q.stage,
            &self.viewer(),
            self.subscription(),
        )?;
        lease.expires_at_ms = lease.expires_at_ms.min(self.q.until_ms);
        Ok((lease, image))
    }
    pub fn changes(&self, gap: &RepairRequest) -> Outcome<Delta<Lease>> {
        let mut delta = self.stage.changes(
            self.source,
            &self.q.stage,
            &self.viewer(),
            gap,
            self.subscription(),
        )?;
        delta.lease.expires_at_ms = delta.lease.expires_at_ms.min(self.q.until_ms);
        Ok(delta)
    }
}

fn lease_statement(lease: &Lease, header: &[u8]) -> Outcome<Vec<u8>> {
    pack(&[b"cf-row-peer/lease/v3", &lease.encode()?, header])
}

pub(super) fn sign_lease(peer: &Peer, lease: &Lease, header: &[u8]) -> Outcome<Vec<u8>> {
    if lease.grantee != peer.remote().digest() {
        return Err(Refusal);
    }
    Ok(peer
        .key()
        .try_sign_bare(&lease_statement(lease, header)?)
        .map_err(invalid)?
        .to_vec())
}

/// `peer` is the key of the server on the other end of the link.
fn authentic(peer: &PublicKey, lease: &Lease, sig: &[u8], header: &[u8]) -> bool {
    lease_statement(lease, header).is_ok_and(|data| verify_signature(peer, &data, sig).is_ok())
}

pub(super) fn verify_lease(
    peer: &PublicKey,
    lease: Lease,
    sig: &[u8],
    header: &[u8],
) -> Outcome<VerifiedLease> {
    lease.verify(|l| authentic(peer, l, sig, header))
}

pub(super) fn delta_frame(
    peer: &Peer,
    delta: &Delta<Lease>,
    t: &Topology,
    origin: Option<Origin>,
) -> Outcome<Vec<u8>> {
    let header = encode(&(t, origin))?;
    pack(&[
        &delta.encode()?,
        &sign_lease(peer, &delta.lease, &header)?,
        &header,
    ])
}

pub(super) fn verify_delta(
    peer: &PublicKey,
    data: &[u8],
) -> Outcome<(Key, Delta, Topology, Option<Origin>)> {
    let [bytes, sig, header] = fields(data)?;
    let delta = Delta::<Lease>::decode(bytes)?;
    let (t, o): (Topology, Option<Origin>) = decode(header)?;
    Ok((
        delta.lease.id,
        delta.verify(|l| authentic(peer, l, sig, header))?,
        t,
        o,
    ))
}

#[derive(Clone, Copy)]
pub enum Revoked {
    Grant(Key),
    Member(Key),
}

pub enum Notice {
    Push(Key, Delta, Topology, Option<Origin>),
    Heartbeat(Key, VerifiedLease, Topology),
    Revoke {
        space: Key,
        generation: u64,
        target: Revoked,
    },
    Home(RevocationLease),
}

pub enum Request {
    Control(Control),
    Releases {
        source: Key,
        lineage: Key,
        proof: Vec<u8>,
    },
    Material(commonfabric_core_abi::material::MaterialRequest),
    Stage(Query),
    Subscribe(Query),
    Repair(RepairRequest),
    Release {
        space: Key,
        generation: u64,
        lease: Key,
    },
    Notice(Notice),
    Fence(FenceDependency),
    Spend(SpendRequest),
    Record(u64, commonfabric_core_identity::Revocation),
}

impl Request {
    pub(super) fn decode(peer: &Peer, kind: Kind, data: &[u8]) -> Outcome<Self> {
        Ok(match kind {
            Kind::PathUpdate
            | Kind::PathRelease
            | Kind::TopologyUpdate
            | Kind::RuleWatch
            | Kind::RuleWake
            | Kind::RuleEndAck
            | Kind::RoleCheck => Self::Control(Control::parse(kind, data)?),
            Kind::Hello | Kind::Proof => return Err(Refusal),
            Kind::Releases => {
                let [source, lineage, proof] = fields(data)?;
                Self::Releases {
                    source: fixed(source)?,
                    lineage: fixed(lineage)?,
                    proof: proof.to_vec(),
                }
            }
            Kind::Material => Self::Material(
                commonfabric_core_abi::material::MaterialRequest::decode(data).ok_or(Refusal)?,
            ),
            Kind::Stage => Self::Stage(Query::decode(peer, data)?),
            Kind::Subscribe => Self::Subscribe(Query::decode(peer, data)?),
            Kind::Push => {
                let (id, delta, t, o) = verify_delta(peer.remote_key(), data)?;
                Self::Notice(Notice::Push(id, delta, t, o))
            }
            Kind::Heartbeat => {
                let [terms, sig, header] = fields(data)?;
                let l = Lease::decode(terms)?;
                Self::Notice(Notice::Heartbeat(
                    l.id,
                    verify_lease(peer.remote_key(), l, sig, header)?,
                    decode(header)?,
                ))
            }
            Kind::Repair => Self::Repair(RepairRequest::decode(fields::<1>(data)?[0])?),
            Kind::Release | Kind::Revoke | Kind::Role => {
                let [s, g, v] = fields(data)?;
                let (space, generation, id) = (fixed(s)?, number(g)?, fixed(v)?);
                if kind == Kind::Release {
                    Self::Release {
                        space,
                        generation,
                        lease: id,
                    }
                } else {
                    Self::Notice(Notice::Revoke {
                        space,
                        generation,
                        target: if kind == Kind::Role {
                            Revoked::Member(id)
                        } else {
                            Revoked::Grant(id)
                        },
                    })
                }
            }
            Kind::Home => Self::Notice(Notice::Home(RevocationLease::decode(data)?)),
            Kind::Fence => Self::Fence(wire::parse_dependency(data)?),
            Kind::Record => {
                let [generation, proof] = fields(data)?;
                let record =
                    commonfabric_core_identity::Revocation::decode(proof).map_err(invalid)?;
                record.verify(&[], 0, |_| true).map_err(|error| {
                    if record.signed_old_style(&[]) {
                        commonfabric_core_identity::warn_old_style("a forwarded revocation");
                    }
                    invalid(error)
                })?;
                Self::Record(number(generation)?, record)
            }
            Kind::Spend => Self::Spend(wire::parse_spend(data)?),
        })
    }
}

/// An authenticated request and its return path on the same connection.
pub struct Incoming {
    pub(super) peer: Peer,
    pub(super) id: u64,
    pub(super) kind: Kind,
    pub(super) request: Request,
}

impl Incoming {
    /// Dispatch independent requests on a bounded pool and return the number
    /// dispatched when the connection closes. The host synchronizes access
    /// to each space writer. Ordered notice consumers use `handle` directly.
    pub fn serve(
        incoming: mpsc::Receiver<Self>,
        run: impl Fn(&Peer, Request) -> Outcome<Reply> + Sync,
    ) -> usize {
        let queue = Mutex::new(incoming);
        let worker = || {
            let mut count = 0;
            loop {
                let next = queue.lock().expect("peer queue").recv();
                let Ok(call) = next else { return count };
                count += 1;
                let _ = call.handle(&run);
            }
        };
        let parallelism = thread::available_parallelism().map_or(1, |n| n.get().min(8));
        thread::scope(|scope| {
            let mut workers = Vec::new();
            for _ in 1..parallelism {
                // The calling thread can drain the queue on its own.
                let Ok(handle) = thread::Builder::new().spawn_scoped(scope, worker) else {
                    break;
                };
                workers.push(handle);
            }
            let mut count = worker();
            for handle in workers {
                count += handle.join().expect("peer worker");
            }
            count
        })
    }

    /// Return an acknowledgment only after the receiver applies the operation.
    pub fn handle(self, run: impl FnOnce(&Peer, Request) -> Outcome<Reply>) -> Outcome<()> {
        self.handle_chained(|peer, request| Ok(run(peer, request)?))
    }

    /// Propagate topology failures through the authenticated response.
    pub fn handle_chained(
        self,
        run: impl FnOnce(&Peer, Request) -> PeerResult<Reply>,
    ) -> Outcome<()> {
        let result = (|| -> PeerResult<Vec<u8>> {
            match &self.request {
                Request::Stage(q) | Request::Subscribe(q) => {
                    q.check_path()?;
                    self.peer.verify_viewer(q)?;
                }
                Request::Control(Control::PathUpdate(p) | Control::PathRelease(p)) => {
                    p.validate()?
                }
                // A push or retarget must reach its mirror so a rejected
                // topology also invalidates the previously visible rows.
                _ => {}
            }
            let reply = run(&self.peer, self.request)?;
            Ok(reply.encode(&self.peer, self.kind)?)
        })();
        self.peer.respond(self.kind, self.id, result)
    }
}

pub enum Reply {
    Topology(Topology),
    RuleWake(RuleWake),
    RuleAck(super::watch::RuleWatch),
    RoleLease(RoleLease),
    Chained(Lease, RemoteStageResponse, Topology),
    Releases(Vec<u8>),
    Material(commonfabric_core_abi::material::MaterialResponse),
    Ack,
    Rows(RemoteStageResponse),
    Lease(Lease, RemoteStageResponse),
    Repair(Delta<Lease>),
    ChainedRepair(Delta<Lease>, Topology),
    Confirmation(commonfabric_core_store::fence::FenceConfirmation),
    Changed(u64),
    Spent(SpendResult),
}

impl Reply {
    /// The host admits the dependency set before consulting the durable head.
    pub fn confirm(
        peer: &Peer,
        store: &Store,
        space: Key,
        d: &FenceDependency,
        now: u64,
        ttl: u64,
    ) -> Outcome<Self> {
        match AuthorityResponder::<Identity>::confirm(store, space, peer.key(), d, now, ttl) {
            Ok(proof) => Ok(Self::Confirmation(proof)),
            Err(FenceRefusal::Changed { at_position }) => Ok(Self::Changed(at_position)),
            Err(_) => Err(Refusal),
        }
    }

    /// The event comes from the authority's admission path, bound to the peer.
    pub fn spend(
        peer: &Peer,
        writer: &mut Sequencer<'_>,
        space: Key,
        s: &SpendRequest,
        event: QueuedEvent,
        now: u64,
    ) -> Outcome<Self> {
        if event.principal != peer.remote().digest() {
            return Err(Refusal);
        }
        AuthorityConsumer::<Identity>::spend_claim(writer, space, peer.key(), s, event, now)
            .map(Self::Spent)
            .map_err(invalid)
    }

    fn encode(self, peer: &Peer, kind: Kind) -> Outcome<Vec<u8>> {
        match (kind, self) {
            (Kind::PathUpdate, Self::Topology(t)) => encode(&t),
            (Kind::RuleWatch, Self::RuleWake(w)) => encode(&w),
            (Kind::RoleCheck, Self::RoleLease(l)) => encode(&l),
            (Kind::RuleWake, Self::RuleAck(cursor)) => encode(&cursor),
            (Kind::PathRelease | Kind::TopologyUpdate | Kind::RuleEndAck, Self::Ack) => Ok(vec![]),
            (Kind::Releases, Self::Releases(bytes)) => Ok(bytes),
            (Kind::Material, Self::Material(response)) => response.encode().ok_or(Refusal),
            (Kind::Stage, Self::Rows(image)) => image.encode(),
            (Kind::Subscribe, Self::Lease(lease, image)) => {
                let t = Topology::local(&lease);
                Self::Chained(lease, image, t).encode(peer, kind)
            }
            (Kind::Subscribe, Self::Chained(lease, image, t)) => {
                let header = encode(&t)?;
                pack(&[
                    &lease.encode()?,
                    &sign_lease(peer, &lease, &header)?,
                    &image.encode()?,
                    &header,
                ])
            }
            (Kind::Repair, Self::ChainedRepair(delta, t)) => delta_frame(peer, &delta, &t, None),
            (Kind::Repair, Self::Repair(delta)) => {
                delta_frame(peer, &delta, &Topology::local(&delta.lease), None)
            }
            (Kind::Fence, Self::Confirmation(proof)) => pack(&[&[0], &wire::confirmation(&proof)?]),
            (Kind::Fence, Self::Changed(at)) => pack(&[&[1], &at.to_le_bytes()]),
            (Kind::Spend, Self::Spent(SpendResult::Committed(receipt))) => wire::receipt(&receipt),
            (Kind::Spend, Self::Spent(SpendResult::AlreadySpent))
            | (
                Kind::Heartbeat
                | Kind::Push
                | Kind::Release
                | Kind::Home
                | Kind::Role
                | Kind::Revoke
                | Kind::Record,
                Self::Ack,
            ) => Ok(vec![]),
            _ => Err(Refusal),
        }
    }
}

/// A complete, monotone snapshot issued by the pinned home server.
pub struct RevocationLease {
    pub issuer: Key,
    pub generation: u64,
    pub issued_ms: u64,
    pub until_ms: u64,
    pub revoked: BTreeSet<Target>,
}

impl RevocationLease {
    pub(super) fn encode(&self) -> Outcome<Vec<u8>> {
        let mut ids = vec![];
        let mut delegates = vec![];
        for target in &self.revoked {
            match target {
                Target::Id(id) => ids.extend(id),
                Target::Delegate(d) => delegates.extend(d.digest()),
            }
        }
        pack(&[
            &self.issuer,
            &self.generation.to_le_bytes(),
            &self.issued_ms.to_le_bytes(),
            &self.until_ms.to_le_bytes(),
            &ids,
            &delegates,
        ])
    }
    fn decode(data: &[u8]) -> Outcome<Self> {
        let [issuer, generation, start, end, ids, delegates] = fields(data)?;
        let (ids, a) = ids.as_chunks::<16>();
        let (delegates, b) = delegates.as_chunks::<32>();
        if !a.is_empty() || !b.is_empty() || ids.len() + delegates.len() > 65536 {
            return Err(Refusal);
        }
        let revoked = ids
            .iter()
            .copied()
            .map(Target::Id)
            .chain(
                delegates
                    .iter()
                    .map(|d| Target::Delegate(MlDsa65Did::from_digest(*d))),
            )
            .collect();
        let lease = Self {
            issuer: fixed(issuer)?,
            generation: number(generation)?,
            issued_ms: number(start)?,
            until_ms: number(end)?,
            revoked,
        };
        if lease.encode()? != data {
            return Err(Refusal);
        }
        Ok(lease)
    }
}

/// A session policy for an issuer whose home lives on another server.
/// Missing, unreachable past expiry, and unknown homes all fail closed.
pub struct RevocationMirror {
    authority: MlDsa65Did,
    issuer: Key,
    generation: u64,
    skew_ms: u64,
    clock: Arc<dyn Fn() -> u64 + Send + Sync>,
    lease: Mutex<Option<RevocationLease>>,
}

impl RevocationMirror {
    pub fn new(
        authority: MlDsa65Did,
        issuer: Key,
        generation: u64,
        skew_ms: u64,
        clock: impl Fn() -> u64 + Send + Sync + 'static,
    ) -> Self {
        Self {
            authority,
            issuer,
            generation,
            skew_ms,
            clock: Arc::new(clock),
            lease: Mutex::new(None),
        }
    }
    fn current(&self, l: &RevocationLease) -> bool {
        (self.clock)()
            .checked_add(self.skew_ms)
            .is_some_and(|t| t >= l.issued_ms && t < l.until_ms)
    }
    pub fn install(&self, peer: &Peer, next: RevocationLease) -> Outcome<()> {
        let mut state = self.lease.lock().map_err(invalid)?;
        if peer.remote() != &self.authority
            || next.issuer != self.issuer
            || next.generation != self.generation
            || !self.current(&next)
            || state.as_ref().is_some_and(|old| {
                old.issued_ms > next.issued_ms || !old.revoked.is_subset(&next.revoked)
            })
        {
            return Err(Refusal);
        }
        *state = Some(next);
        Ok(())
    }
}

impl Revocations for RevocationMirror {
    fn revoked(
        &self,
        issuer: &MlDsa65Did,
        id: DelegationId,
        delegate: &MlDsa65Did,
    ) -> Option<bool> {
        let state = self.lease.lock().ok()?;
        let lease = state.as_ref()?;
        if issuer.digest() != self.issuer || !self.current(lease) {
            return None;
        }
        Some(
            lease.revoked.contains(&Target::Id(id))
                || lease.revoked.contains(&Target::Delegate(delegate.clone())),
        )
    }
    fn record(&self, _: &MlDsa65Did, _: &Target) -> HostResult<()> {
        Err("Only the issuer's home can record a revocation".into())
    }
}
