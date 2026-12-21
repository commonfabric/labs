//! Audience-bound remote leases and role confirmations for a directory.

use super::{Directory, SpaceId, create::Shared};
use crate::{
    HostResult,
    peers::{
        WeakPeer,
        watch::{RuleWake, RuleWatch},
    },
};
use commonfabric_core_kernel::FactoredLabel;
use commonfabric_core_store::watermarks::Occurrence;

type Commit = dyn Fn(&[Occurrence], &FactoredLabel) -> HostResult<()> + Send + Sync;
type Consumer = Mutex<Option<Box<Commit>>>;

type Stream = (SpaceId, SpaceId, SpaceId, SpaceId);

use crate::{
    lifecycle::now,
    peers::{
        Notice, Peer, PeerError, PeerResult, Publication, Reply,
        membership::{MembershipBasis, RoleCache, RoleCheck},
        topology::{PathUpdate, Paths, Topology},
    },
};
use commonfabric_core_exec::mirror::Lease;
use commonfabric_core_store::log::RemoteBasisEntry;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

struct Mounted {
    lease: Lease,
    paths: Paths,
    topology: Topology,
}

struct Role {
    peer: Peer,
    proof: RoleCheck,
    cache: Mutex<RoleCache>,
}

type Audience = (SpaceId, SpaceId, SpaceId);

#[derive(Default)]
pub(super) struct Federation {
    routes: Mutex<BTreeMap<SpaceId, Vec<WeakPeer>>>,
    consumers: Mutex<BTreeMap<Stream, Arc<Consumer>>>,
    paths: Mutex<BTreeMap<(SpaceId, SpaceId), Mounted>>,
    roles: Mutex<BTreeMap<Audience, Arc<Role>>>,
}

/// Hold the exact lease consulted at admission. A renewal or revocation
/// cannot silently substitute a different decision at commit.
pub(super) struct Fence {
    role: Arc<Role>,
    basis: MembershipBasis,
}

impl Fence {
    pub(super) fn check(&self) -> Option<RemoteBasisEntry> {
        let cache = self.role.cache.lock().ok()?;
        self.basis.recheck(&cache, now()).ok()
    }
}

impl Directory {
    /// Issue only from a publication authorized by the source's Access check.
    /// An arbitrary path update cannot create or retarget this lease.
    pub fn issue_projection(
        &self,
        publication: &Publication<'_>,
        path: Vec<SpaceId>,
        topology: Topology,
    ) -> PeerResult<Reply> {
        let (lease, image) = publication.issue()?;
        let mut paths = Paths::default();
        paths.attach(path, lease.source_space, &topology)?;
        let mut mounted = self.shared.federation.paths.lock().unwrap();
        mounted.retain(|_, m| m.lease.expires_at_ms > now());
        let key = (lease.grantee, lease.id);
        if mounted.contains_key(&key) || lease.expires_at_ms <= now() {
            return Err(PeerError::Refusal);
        }
        mounted.insert(
            key,
            Mounted {
                lease: lease.clone(),
                paths,
                topology: topology.clone(),
            },
        );
        Ok(Reply::Chained(lease, image, topology))
    }

    /// Complete the viewer's signed role check outside a space turn. The
    /// consuming writer must confirm this display fact before using the cut.
    pub fn bind_remote_membership(
        &self,
        consumer: SpaceId,
        peer: &Peer,
        proof: RoleCheck,
    ) -> PeerResult<()> {
        let point = proof.point();
        let mut cache = RoleCache::default();
        let (_, pending) = cache.request(peer, point, now(), || Ok(proof.clone()))?;
        cache.complete(peer, pending.ok_or(PeerError::Refusal)?.receive(), now())?;
        let key = (consumer, point.principal, point.space);
        let role = Arc::new(Role {
            peer: peer.clone(),
            proof,
            cache: Mutex::new(cache),
        });
        if let Some(old) = self
            .shared
            .federation
            .roles
            .lock()
            .unwrap()
            .insert(key, role)
        {
            old.cache.lock().unwrap().revoke(old.proof.point());
        }
        Ok(())
    }
}

impl Federation {
    pub(super) fn path(&self, peer: &Peer, p: PathUpdate, attach: bool) -> PeerResult<Reply> {
        let mut paths = self.paths.lock().unwrap();
        let m = paths
            .get_mut(&(peer.remote().digest(), p.lease))
            .ok_or(PeerError::Refusal)?;
        if m.lease.source_space != p.target
            || now().saturating_add(m.lease.skew_allowance_ms) >= m.lease.expires_at_ms
        {
            return Err(PeerError::Refusal);
        }
        if attach {
            m.paths.attach(p.visited_path, p.target, &m.topology)?;
            Ok(Reply::Topology(m.topology.clone()))
        } else if m.paths.release(&p.visited_path) {
            Ok(Reply::Ack)
        } else {
            Err(PeerError::Refusal)
        }
    }

    pub(super) fn release(
        &self,
        peer: &Peer,
        space: SpaceId,
        generation: u64,
        lease: SpaceId,
    ) -> Option<Reply> {
        let mut paths = self.paths.lock().unwrap();
        let key = (peer.remote().digest(), lease);
        let terms = &paths.get(&key)?.lease;
        if terms.source_space != space || terms.generation != generation {
            return None;
        }
        paths.remove(&key);
        Some(Reply::Ack)
    }

    pub(super) fn notice(&self, peer: &Peer, notice: &Notice) {
        for role in self
            .roles
            .lock()
            .unwrap()
            .values()
            .filter(|r| r.peer.remote() == peer.remote())
        {
            role.cache.lock().unwrap().notice(peer, notice);
        }
    }

    pub(super) fn fence(
        &self,
        consumer: SpaceId,
        actor: SpaceId,
        source: SpaceId,
    ) -> PeerResult<Option<Fence>> {
        let role = self
            .roles
            .lock()
            .unwrap()
            .get(&(consumer, actor, source))
            .cloned();
        let Some(role) = role else { return Ok(None) };
        let reply = role.peer.role_check(&role.proof)?;
        let basis = role
            .cache
            .lock()
            .unwrap()
            .confirm(&role.proof, reply, now())?;
        Ok(Some(Fence { role, basis }))
    }
}

impl Directory {
    /// The receiver acknowledges an occurrence only after the installed
    /// rule commits it under the generation-scoped retry key.
    pub fn bind_remote_rule(
        &self,
        peer: &Peer,
        watch: RuleWatch,
        commit: impl Fn(&[Occurrence], &FactoredLabel) -> HostResult<()> + Send + Sync + 'static,
    ) -> HostResult<()> {
        let remote = peer.remote().digest();
        self.shared
            .bind_consumer(remote, &watch, Box::new(commit))?;
        let wake = peer
            .rule_watch(&watch)
            .map_err(|_| "Rule watch renewal refused")?;
        if !watch.same_watch(&wake.cursor) {
            return Err("Mismatched rule wake".into());
        }
        let revoked = wake.revoked;
        self.shared.accept_wake(peer, wake)?;
        if revoked {
            peer.confirm_revocation(&watch)?;
        }
        Ok(())
    }
}

impl Shared {
    fn bind_consumer(
        &self,
        remote: SpaceId,
        watch: &RuleWatch,
        commit: Box<Commit>,
    ) -> HostResult<()> {
        let key = (remote, watch.source_space, watch.consumer, watch.watch);
        let consumer = self
            .federation
            .consumers
            .lock()
            .unwrap()
            .entry(key)
            .or_default()
            .clone();
        let mut current = consumer.lock().unwrap();
        self.catalog.save_watch(remote, watch)?;
        *current = Some(commit);
        Ok(())
    }

    pub(super) fn accept_wake(&self, peer: &Peer, wake: RuleWake) -> HostResult<Reply> {
        self.drain_watch(peer.remote().digest(), wake)
    }

    fn drain_watch(&self, remote: SpaceId, wake: RuleWake) -> HostResult<Reply> {
        let key = (
            remote,
            wake.cursor.source_space,
            wake.cursor.consumer,
            wake.cursor.watch,
        );
        // Cancellation is durable even while the application is unbound.
        // A lost reply can outlive both the binding and the process.
        if wake.revoked {
            let lock = self.catalog.drain_lock(remote, &wake.cursor);
            let _guard = lock.lock().unwrap();
            let ack = if let Some(active) = self.catalog.watch_in_state(remote, &wake.cursor, 0)? {
                self.catalog.cancel_watch(remote, &active, false)?;
                active
            } else {
                self.catalog
                    .watch_in_state(remote, &wake.cursor, -1)?
                    .ok_or("Unknown remote rule")?
            };
            self.federation.consumers.lock().unwrap().remove(&key);
            return Ok(Reply::RuleAck(ack));
        }
        let commit = self
            .federation
            .consumers
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .ok_or("Unbound rule")?;
        // Concurrent renewals and pushes must drain from the last durable
        // cursor, including a cancellation made by the preceding wake.
        let binding = commit.lock().unwrap();
        let callback = binding.as_ref().ok_or("Unbound rule")?;
        let mut registration = self
            .catalog
            .watches(remote)?
            .into_iter()
            .find(|w| w.same_watch(&wake.cursor))
            .ok_or("Unknown remote rule")?;
        let ack = registration.drain(&self.catalog, remote, wake, callback)?;
        Ok(Reply::RuleAck(ack))
    }

    /// The registered consumer must still be a reader at the source cut.
    pub(super) fn rule_wake(
        &self,
        remote: SpaceId,
        watch: &RuleWatch,
        store: &commonfabric_core_store::binding::Store,
    ) -> HostResult<RuleWake> {
        use commonfabric_core_store::events::PrincipalId;
        let mut current = self
            .catalog
            .registered_watch(remote, watch)?
            .ok_or("RuleWatch canceled")?;
        current.advance_from(watch);
        let wake = store.read(|snapshot| {
            if !snapshot
                .me(PrincipalId(watch.consumer))?
                .is_some_and(|m| m.role.can_read())
            {
                return Ok(None);
            }
            Ok(Some(current.renew(snapshot)))
        })?;
        if let Some(wake) = wake {
            return wake;
        }
        self.catalog.defer_revocation(remote, watch)?;
        Ok(watch.revocation())
    }

    pub(super) fn track_watch(&self, peer: &Peer) {
        let mut routes = self.federation.routes.lock().unwrap();
        let links = routes.entry(peer.remote().digest()).or_default();
        links.retain(|link| link.upgrade().is_some());
        if !links.iter().any(|link| link.same_link(peer)) {
            links.push(peer.downgrade());
        }
    }

    // A release exchange can close while a watch is in flight. Retry on
    // another authenticated link using the same durable receiver cursor.
    fn push_on_live_link(&self, remote: SpaceId, wake: &RuleWake) -> HostResult<()> {
        let peers = self
            .federation
            .routes
            .lock()
            .unwrap()
            .get(&remote)
            .into_iter()
            .flatten()
            .filter_map(WeakPeer::upgrade)
            .collect::<Vec<_>>();
        let mut result: HostResult<()> = Err("No live rule connection".into());
        for peer in peers {
            if !wake.revoked
                && self
                    .catalog
                    .registered_watch(remote, &wake.cursor)?
                    .is_none()
            {
                return Ok(());
            }
            result = peer.push_watch(&self.catalog, wake);
            if result.is_ok() {
                break;
            }
        }
        result
    }

    pub(super) fn retry_revocations(self: &Arc<Self>, peer: Peer) {
        self.track_watch(&peer);
        let host = self.clone();
        self.tasks.spawn_blocking(move || {
            match host.catalog.pending_ends(peer.remote().digest()) {
                Ok(watches) => {
                    for watch in watches {
                        if let Err(error) =
                            host.push_on_live_link(peer.remote().digest(), &watch.revocation())
                        {
                            crate::auth::log_error("Rule revocation deferred", error);
                        }
                    }
                }
                Err(error) => crate::auth::log_error("Cannot read pending revocations", error),
            }
        });
    }

    pub(super) fn push_watches(self: &Arc<Self>, source: SpaceId) {
        let watches = match self.catalog.source_watches(source) {
            Ok(watches) => watches,
            Err(error) => {
                crate::auth::log_error("Cannot read rule watches", error);
                return;
            }
        };
        for (remote, watch) in watches {
            let host = self.clone();
            self.tasks.spawn(async move {
                let Some(mut turn) = host.turn_once_admitted(source).await else {
                    return;
                };
                let result = tokio::task::spawn_blocking(move || -> HostResult<()> {
                    let wake = if host.catalog.pending_revocation(remote, &watch)? {
                        watch.revocation()
                    } else {
                        turn.slot.wake(&host, source)?;
                        let Some(live) = turn.slot.live.as_ref() else {
                            return Ok(());
                        };
                        host.rule_wake(remote, &watch, live.core.store())?
                    };
                    if !wake.revoked && wake.events.is_empty() {
                        return Ok(());
                    }
                    // The receiver can wait for another space to commit.
                    drop(turn);
                    host.push_on_live_link(remote, &wake)?;
                    Ok(())
                })
                .await;
                if let Ok(Err(error)) = result {
                    crate::auth::log_error("Rule delivery deferred", error);
                }
            });
        }
    }
}

#[tokio::test]
async fn revocation_cancels_a_registered_rule_even_on_a_quiet_cut() -> HostResult<()> {
    use commonfabric_core_store::{
        binding::Store,
        events::PrincipalId,
        members::{Role, Subject},
    };
    let dir = tempfile::tempdir()?;
    let directory = Directory::open(dir.path(), Default::default())?;
    let host = &directory.shared;
    let remote = [1; 32];
    let mut store = Store::open_in_memory()?;
    let watch = RuleWatch {
        source_space: [2; 32],
        consumer: [3; 32],
        watch: [4; 32],
        source_gen: 0,
        acked_by_gen: [(0, Default::default())].into(),
        latest_state: false,
    };
    let reader = Subject::Principal(PrincipalId(watch.consumer));
    store.set_member(
        Subject::Principal(PrincipalId(watch.source_space)),
        Some(Role::Owner),
    )?;
    store.set_member(reader, Some(Role::Reader))?;
    host.catalog.register_consumer(remote, &watch)?;
    assert!(!host.rule_wake(remote, &watch, &store)?.revoked);
    store.set_member(reader, None)?;
    let wake = host.rule_wake(remote, &watch, &store)?;
    assert!(wake.revoked && wake.events.is_empty());
    assert_eq!(
        host.catalog.source_watches(watch.source_space)?,
        [(remote, watch.clone())]
    );
    assert!(host.catalog.acknowledge_watch(remote, &watch).is_err());
    store.set_member(reader, Some(Role::Reader))?;
    assert!(host.rule_wake(remote, &watch, &store).is_err());
    Ok(())
}

#[test]
fn fallback_delivers_only_while_the_watch_is_active() -> HostResult<()> {
    for revoke in [false, true] {
        fail_in_flight(revoke)?;
    }
    Ok(())
}

#[cfg(test)]
fn fail_in_flight(revoke: bool) -> HostResult<()> {
    use crate::peers::{Control, Request};
    use commonfabric_core_identity::SigningKey;
    use std::{
        net::{TcpListener, TcpStream},
        time::Duration,
    };
    let pair = || {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let open = |stream, a, b| {
            Peer::open(
                stream,
                Arc::new(SigningKey::from_seed(&[a; 32])),
                SigningKey::from_seed(&[b; 32]).did().clone(),
                &[77; 32],
                Duration::from_secs(5),
            )
            .unwrap()
        };
        std::thread::scope(|scope| {
            let remote = scope.spawn(|| open(listener.accept().unwrap().0, 2, 1));
            let interrupt = socket.try_clone().unwrap();
            (open(socket, 1, 2), remote.join().unwrap(), interrupt)
        })
    };
    let root = tempfile::tempdir()?;
    let dir = Directory::open(root.path(), Default::default())?;
    let host = &dir.shared;
    let ((release, _), (_short, first), interrupt) = pair();
    host.track_watch(&release);
    let ((watch_link, _rx), (_receiver, calls), _) = pair();
    let remote = watch_link.remote().digest();
    host.track_watch(&watch_link);
    let watch = RuleWatch {
        source_space: [2; 32],
        consumer: [3; 32],
        watch: [4; 32],
        source_gen: 0,
        acked_by_gen: [(0, Default::default())].into(),
        latest_state: false,
    };
    host.catalog.register_consumer(remote, &watch)?;
    std::thread::scope(|scope| -> HostResult<()> {
        let registration = watch.clone();
        scope.spawn(move || {
            let _in_flight = first.recv_timeout(Duration::from_secs(5)).unwrap();
            if revoke {
                host.catalog
                    .defer_revocation(remote, &registration)
                    .unwrap();
            }
            interrupt.shutdown(std::net::Shutdown::Both).unwrap();
        });
        scope.spawn(move || {
            for revoked in [false, true].into_iter().skip(usize::from(revoke)) {
                calls
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
                    .handle(|_, request| {
                        let Request::Control(Control::RuleWake(wake)) = request else {
                            panic!()
                        };
                        assert_eq!(wake.revoked, revoked);
                        let mut ack = wake.cursor;
                        ack.acked_by_gen.get_mut(&0).unwrap().verified_through_batch = 1;
                        Ok(Reply::RuleAck(ack))
                    })
                    .unwrap();
            }
        });
        host.push_on_live_link(
            remote,
            &RuleWake {
                cursor: watch.clone(),
                events: vec![],
                through: [(0, 1)].into(),
                revoked: false,
            },
        )?;
        let current = if revoke {
            assert!(host.catalog.pending_revocation(remote, &watch)?);
            watch
        } else {
            let current = host.catalog.registered_watch(remote, &watch)?.unwrap();
            assert_eq!(current.acked_by_gen[&0].verified_through_batch, 1);
            host.catalog.defer_revocation(remote, &current)?;
            current
        };
        host.push_on_live_link(remote, &current.revocation())?;
        assert!(host.catalog.pending_ends(remote)?.is_empty());
        Ok(())
    })
}

#[test]
fn rebind_and_cancel_cannot_restore_an_in_flight_drain() -> HostResult<()> {
    use commonfabric_core_kernel::Label;
    use commonfabric_core_store::{two_commit::encode_label, watermarks::RetryKey};
    let root = tempfile::tempdir()?;
    let dir = Directory::open(root.path(), Default::default())?;
    let host = &dir.shared;
    let peer = [1; 32];
    let watch = RuleWatch {
        source_space: [2; 32],
        consumer: [3; 32],
        watch: [4; 32],
        source_gen: 0,
        acked_by_gen: [(0, Default::default())].into(),
        latest_state: false,
    };
    let wake = RuleWake {
        cursor: watch.clone(),
        revoked: false,
        events: vec![Occurrence {
            key: RetryKey {
                source_space: watch.source_space,
                origin_gen: 0,
                source_pos: 1,
                ordinal: 0,
            },
            batch: 1,
            before_label: None,
            after_label: Some(encode_label(&FactoredLabel::try_from(Label::default())?)?),
        }],
        through: [(0, 1)].into(),
    };
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let gate = barrier.clone();
    host.bind_consumer(
        peer,
        &watch,
        Box::new(move |_, _| {
            gate.wait();
            gate.wait();
            Ok(())
        }),
    )?;
    std::thread::scope(|scope| -> HostResult<()> {
        let drain = scope.spawn(|| host.drain_watch(peer, wake));
        barrier.wait();
        let rebind = scope
            .spawn(|| host.bind_consumer(peer, &watch, Box::new(|_, _| panic!("stale firing"))));
        host.catalog.cancel_watch(peer, &watch, false)?;
        barrier.wait();
        assert!(drain.join().unwrap().is_err());
        assert!(rebind.join().unwrap().is_err());
        Ok(())
    })?;
    assert!(host.catalog.watches(peer)?.is_empty());
    Ok(())
}
