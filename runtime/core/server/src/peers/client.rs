//! One reader demultiplexes signed replies and incoming operations. Writers
//! share the socket only for the final write, so a delayed call holds no lock.

use std::{
    collections::BTreeMap,
    io::Write,
    net::{Shutdown, TcpStream},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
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
    Identity, disconnected, invalid,
    node::{Incoming, Notice, Query, Request, Revoked, verify_delta, verify_lease},
    wire::{self, Frame, Kind, fields, pack},
};

type Waiters = BTreeMap<u64, (Kind, mpsc::Sender<Outcome<Vec<u8>>>)>;

struct Link {
    key: Arc<SigningKey>,
    remote: MlDsa65Did,
    session: Key,
    stream: Mutex<TcpStream>,
    next: AtomicU64,
    waiters: Mutex<Option<Waiters>>,
    timeout: Duration,
}

impl Drop for Link {
    fn drop(&mut self) {
        if let Ok(stream) = self.stream.get_mut() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}

/// A pinned server connection. Incoming requests must be dispatched separately
/// from any thread waiting for that peer to return a reply.
#[derive(Clone)]
pub struct Peer(Arc<Link>);

/// An in-flight call. Dropping the handle abandons delivery of the result.
pub struct Pending {
    peer: Peer,
    id: u64,
    reply: mpsc::Receiver<Outcome<Vec<u8>>>,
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
    fn wait(self) -> Outcome<Vec<u8>> {
        self.reply
            .recv_timeout(self.peer.0.timeout)
            .map_err(disconnected)?
    }

    pub fn acknowledged(self) -> Outcome<()> {
        fields::<0>(&self.wait()?)?;
        Ok(())
    }
}

// A bounded replay window permits independent deliveries, including a
// revocation overtaking an earlier push. Older frames fail closed.
#[derive(Default)]
struct Window {
    high: u64,
    seen: u128,
}

impl Window {
    fn accept(&mut self, id: u64) -> Outcome<()> {
        if id == 0 {
            return Err(Refusal);
        }
        if id > self.high {
            self.seen = self
                .seen
                .checked_shl((id - self.high).min(128) as u32)
                .unwrap_or(0);
            self.high = id;
        }
        let offset = self.high - id;
        if offset >= 128 || self.seen & (1 << offset) != 0 {
            return Err(Refusal);
        }
        self.seen |= 1 << offset;
        Ok(())
    }
}

impl Peer {
    pub fn open(
        mut stream: TcpStream,
        key: Arc<SigningKey>,
        remote: MlDsa65Did,
        timeout: Duration,
    ) -> Outcome<(Self, mpsc::Receiver<Incoming>)> {
        stream.set_nodelay(true).map_err(disconnected)?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(disconnected)?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(disconnected)?;
        let session = wire::authenticate(&mut stream, &key, &remote)?;
        stream.set_read_timeout(None).map_err(disconnected)?;
        let peer = Self(Arc::new(Link {
            key,
            remote: remote.clone(),
            session,
            stream: Mutex::new(stream.try_clone().map_err(disconnected)?),
            next: AtomicU64::new(1),
            waiters: Mutex::new(Some(BTreeMap::new())),
            timeout,
        }));
        let (send, recv) = mpsc::sync_channel(64);
        let weak = Arc::downgrade(&peer.0);
        thread::Builder::new()
            .spawn(move || {
                let result = Self::receive(&mut stream, &remote, &session, &weak, send);
                let _ = stream.shutdown(Shutdown::Both);
                if let Some(link) = weak.upgrade()
                    && let Ok(mut state) = link.waiters.lock()
                    && let Some(waiters) = state.take()
                {
                    for (_, (_, reply)) in waiters {
                        let _ = reply.send(Err(result));
                    }
                }
            })
            .map_err(disconnected)?;
        Ok((peer, recv))
    }

    fn receive(
        stream: &mut TcpStream,
        remote: &MlDsa65Did,
        session: &Key,
        link: &Weak<Link>,
        send: mpsc::SyncSender<Incoming>,
    ) -> Failure {
        let mut window = Window::default();
        let mut next = || -> Outcome<()> {
            let frame = Frame::receive(stream, remote, session, wire::MAX)?;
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
                window.accept(frame.id)?;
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

    fn write(&self, bytes: &[u8]) -> Outcome<()> {
        self.0
            .stream
            .lock()
            .map_err(disconnected)?
            .write_all(bytes)
            .map_err(disconnected)
    }

    pub(super) fn respond(&self, kind: Kind, id: u64, result: Outcome<Vec<u8>>) -> Outcome<()> {
        self.write(
            &Frame {
                kind,
                id,
                reply: true,
                body: wire::response(result)?,
            }
            .sign(self.key(), &self.0.session)?,
        )
    }

    fn prepare(&self, kind: Kind, body: Vec<u8>) -> Outcome<(Pending, Vec<u8>)> {
        let id = self
            .0
            .next
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |i| i.checked_add(1))
            .map_err(invalid)?;
        let bytes = Frame {
            kind,
            id,
            reply: false,
            body,
        }
        .sign(self.key(), &self.0.session)?;
        let (tx, rx) = mpsc::channel();
        let mut state = self.0.waiters.lock().map_err(disconnected)?;
        let waiters = state.as_mut().ok_or_else(|| disconnected(()))?;
        if waiters.len() >= 64 {
            return Err(Refusal);
        }
        waiters.insert(id, (kind, tx));
        Ok((
            Pending {
                peer: self.clone(),
                id,
                reply: rx,
            },
            bytes,
        ))
    }

    fn send(&self, kind: Kind, body: Vec<u8>) -> Outcome<Pending> {
        let (pending, bytes) = self.prepare(kind, body)?;
        self.write(&bytes)?;
        Ok(pending)
    }

    pub fn read(&self, query: &Query) -> Outcome<RemoteStageResponse> {
        let bytes = self.send(Kind::Stage, query.encode()?)?.wait()?;
        query.image(bytes)
    }

    /// Sign in parallel and issue every request before collecting any reply.
    pub fn fanout(&self, queries: &[Query]) -> Outcome<Vec<Outcome<RemoteStageResponse>>> {
        if queries.len() > 64 {
            return Err(Refusal);
        }
        let calls = thread::scope(|scope| {
            let mut jobs = vec![];
            for q in queries {
                jobs.push(
                    thread::Builder::new()
                        .spawn_scoped(scope, || self.prepare(Kind::Stage, q.encode()?))
                        .map_err(disconnected)?,
                );
            }
            jobs.into_iter()
                .map(|j| j.join().map_err(disconnected)?)
                .collect::<Outcome<Vec<_>>>()
        })?;
        for (_, bytes) in &calls {
            self.write(bytes)?;
        }
        Ok(calls
            .into_iter()
            .zip(queries)
            .map(|((p, _), q)| p.wait().and_then(|b| q.image(b)))
            .collect())
    }

    pub fn subscribe(&self, q: &Query, now: impl FnOnce() -> u64) -> Outcome<RemoteMirror> {
        let data = self.send(Kind::Subscribe, q.encode()?)?.wait()?;
        let [terms, sig, rows] = fields(&data)?;
        let lease = Lease::decode(terms)?;
        if lease.expires_at_ms > q.until_ms {
            return Err(Refusal);
        }
        let id = lease.id;
        let scope = Scope {
            grantee: self.local().digest(),
            resource: q.resource,
            grant: q.stage.viewer_clearance,
        };
        let verified = verify_lease(self.remote(), lease, sig)?;
        Ok(RemoteMirror {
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
        self.send(
            Kind::Push,
            pack(&[
                &delta.encode()?,
                &super::node::sign_lease(self, &delta.lease)?,
            ])?,
        )
    }

    pub fn heartbeat(&self, lease: &Lease) -> Outcome<Pending> {
        self.send(
            Kind::Heartbeat,
            pack(&[&lease.encode()?, &super::node::sign_lease(self, lease)?])?,
        )
    }

    pub fn repair(&self, gap: &RepairRequest) -> Outcome<Delta> {
        let data = self.send(Kind::Repair, pack(&[&gap.encode()?])?)?.wait()?;
        Ok(verify_delta(self.remote(), &data)?.1)
    }

    pub fn release(&self, space: Key, generation: u64, lease: Key) -> Outcome<()> {
        self.send(
            Kind::Release,
            pack(&[&space, &generation.to_le_bytes(), &lease])?,
        )?
        .acknowledged()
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
    }

    pub fn home(&self, lease: &super::node::RevocationLease) -> Outcome<Pending> {
        self.send(Kind::Home, lease.encode()?)
    }
}

/// Delivery state for one authenticated viewer and source generation.
/// Apply notices under the same lock as reads, before acknowledging them.
pub struct RemoteMirror {
    id: Key,
    scope: Scope,
    viewer: Key,
    source: Key,
    space: Key,
    generation: u64,
    mirror: Mirror,
}

impl RemoteMirror {
    pub fn scope(&self) -> Scope {
        self.scope
    }
    pub fn viewer(&self) -> Key {
        self.viewer
    }
    pub fn projection(&mut self) -> &mut Mirror {
        &mut self.mirror
    }
    pub fn apply(&mut self, peer: &Peer, notice: Notice, now: u64) -> Outcome<()> {
        if peer.remote().digest() != self.source || peer.local().digest() != self.scope.grantee {
            return Err(Refusal);
        }
        match notice {
            Notice::Push(id, d) if id == self.id => self.mirror.push(d, now),
            Notice::Heartbeat(id, l) if id == self.id => self.mirror.heartbeat(l, now),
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
            _ => Err(Refusal),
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
