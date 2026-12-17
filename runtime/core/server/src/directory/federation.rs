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
    sources: Mutex<BTreeMap<SpaceId, BTreeMap<SpaceId, WeakPeer>>>,
    consumers: Mutex<BTreeMap<Stream, Arc<Commit>>>,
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
        let key = (remote, watch.source_space, watch.consumer, watch.watch);
        self.shared.catalog.save_watch(remote, &watch)?;
        self.shared
            .federation
            .consumers
            .lock()
            .unwrap()
            .insert(key, Arc::new(commit));
        let wake = peer
            .rule_watch(&watch)
            .map_err(|_| "Rule watch renewal refused")?;
        self.shared.accept_wake(peer, wake)?;
        Ok(())
    }
}

impl Shared {
    pub(super) fn accept_wake(&self, peer: &Peer, wake: RuleWake) -> HostResult<Reply> {
        let remote = peer.remote().digest();
        let mut registration = self
            .catalog
            .watches(remote)?
            .into_iter()
            .find(|w| w.same_watch(&wake.cursor))
            .ok_or("Unknown remote rule")?;
        let key = (
            remote,
            registration.source_space,
            registration.consumer,
            registration.watch,
        );
        let commit = self
            .federation
            .consumers
            .lock()
            .unwrap()
            .get(&key)
            .cloned()
            .ok_or("Unbound rule")?;
        let ack = registration.drain(&self.catalog, remote, wake, |events, label| {
            commit(events, label)
        })?;
        Ok(Reply::RuleAck(ack))
    }

    pub(super) fn track_watch(&self, source: SpaceId, peer: &Peer) {
        self.federation
            .sources
            .lock()
            .unwrap()
            .entry(source)
            .or_default()
            .insert(peer.remote().digest(), peer.downgrade());
    }

    pub(super) fn push_watches(self: &Arc<Self>, source: SpaceId) {
        let peers = {
            let mut sources = self.federation.sources.lock().unwrap();
            let Some(links) = sources.get_mut(&source) else {
                return;
            };
            let peers = links
                .iter()
                .filter_map(|(&id, p)| Some((id, p.upgrade()?)))
                .collect::<BTreeMap<_, _>>();
            links.retain(|id, _| peers.contains_key(id));
            peers
        };
        if peers.is_empty() {
            return;
        }
        let host = self.clone();
        self.tasks.spawn(async move {
            let turn = host.turn(source).await;
            let _ = tokio::task::spawn_blocking(move || -> HostResult<()> {
                let Some(live) = turn.slot.live.as_ref() else {
                    return Ok(());
                };
                let mut outgoing = Vec::new();
                for (remote, watch) in host.catalog.source_watches(source)? {
                    if let Some(peer) = peers.get(&remote) {
                        let wake = live.core.store().read(|s| Ok(watch.renew(s)))??;
                        if !wake.events.is_empty() {
                            outgoing.push((peer, watch, wake));
                        }
                    }
                }
                // Peer acknowledgments can wait for another space. Never
                // hold the source writer across a network round trip.
                drop(turn);
                for (peer, watch, wake) in outgoing {
                    if host
                        .catalog
                        .source_watches(source)?
                        .contains(&(peer.remote().digest(), watch))
                    {
                        peer.push_watch(&host.catalog, &wake)?;
                    }
                }
                Ok(())
            })
            .await
            .map(|result| {
                if let Err(error) = result {
                    eprintln!("Rule delivery deferred: {error}")
                }
            });
        });
    }
}
