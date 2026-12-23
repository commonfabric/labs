//! Mutually pinned server links. The source authorizes each read independently.

use super::*;
use crate::{
    auth::{decode_hex, parse_did},
    directory::create::Unavailable,
    peers::{Peer, Reply, Request},
};
use commonfabric_core_abi::material::{MaterialRequest, MaterialResponse};
use commonfabric_core_identity::{PUBLIC_KEY_LEN, SIGNATURE_LEN, verify_signature};
use serde::Deserialize;
use std::net::{SocketAddr, TcpStream};

const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Config {
    operators: BTreeSet<String>,
    pub workers: usize,
    peers: Vec<Link>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    server: String,
    secret: String,
    listen: Option<SocketAddr>,
    connect: Option<SocketAddr>,
    #[serde(default)]
    sources: BTreeSet<String>,
}

// Interrupt both the synchronous handshake and subsequent reads. The
// reader drops the sender on normal exit so the watcher releases its fd.
fn interrupt_on_stop(
    socket: &TcpStream,
    tasks: &tokio_util::task::TaskTracker,
    stop: tokio_util::sync::CancellationToken,
    handle: &tokio::runtime::Handle,
) -> Option<tokio::sync::oneshot::Sender<()>> {
    let cancel = socket.try_clone().ok()?;
    let (done, finished) = tokio::sync::oneshot::channel();
    tasks.spawn_on(
        async move {
            tokio::select! {
                _ = stop.cancelled() => { let _ = cancel.shutdown(std::net::Shutdown::Both); }
                _ = finished => {}
            }
        },
        handle,
    );
    Some(done)
}

impl Config {
    /// Returns true if the releases of `space` come from another server.
    pub fn is_peer_source(&self, space: SpaceId) -> bool {
        let space = MlDsa65Did::from_digest(space);
        self.peers
            .iter()
            .any(|link| link.sources.contains(space.as_str()))
    }

    pub fn open(shared: &Arc<Shared>, key: Arc<SigningKey>) -> HostResult<Self> {
        let path = shared.root.join("follow.json");
        let mut config: Self = if path.try_exists()? {
            serde_json::from_slice(&std::fs::read(path)?)?
        } else {
            Self::default()
        };
        if config.workers == 0 {
            config.workers = 4;
        }
        if config.workers > 256 || config.operators.iter().any(|s| parse_did(s).is_none()) {
            return Err("Invalid follow policy".into());
        }
        let mut sources = BTreeSet::new();
        for link in &mut config.peers {
            let remote = parse_did(&link.server).ok_or("Unknown peer")?;
            let secret = decode_hex::<32>(&link.secret).ok_or("Invalid peer secret")?;
            if link
                .sources
                .iter()
                .any(|s| parse_did(s).is_none() || !sources.insert(s))
            {
                return Err("Invalid publication route".into());
            }
            let Some(address) = link.listen else { continue };
            let listener = std::net::TcpListener::bind(address)?;
            link.listen = Some(listener.local_addr()?);
            listener.set_nonblocking(true)?;
            let listener = tokio::net::TcpListener::from_std(listener)?;
            let key = key.clone();
            let stop = shared.stop.clone();
            let directory = Arc::downgrade(shared);
            let slots = Arc::new(Semaphore::new(config.workers));
            let tasks = shared.tasks.clone();
            shared.tasks.spawn(async move {
                loop {
                    let socket = tokio::select! {
                        _=stop.cancelled()=>break,
                        result=listener.accept()=>result,
                    };
                    let Ok((socket, _)) = socket else { break };
                    let Ok(slot) = slots.clone().try_acquire_owned() else {
                        continue;
                    };
                    let (key, directory, remote) = (key.clone(), directory.clone(), remote.clone());
                    let Ok(socket) = socket.into_std() else {
                        continue;
                    };
                    let stop = stop.clone();
                    let Some(done) = interrupt_on_stop(
                        &socket,
                        &tasks,
                        stop.clone(),
                        &tokio::runtime::Handle::current(),
                    ) else {
                        continue;
                    };
                    let reader = (tasks.token(), done);
                    tasks.spawn_blocking(move || {
                        let _slot = slot;
                        if stop.is_cancelled() {
                            return;
                        }
                        if socket.set_nonblocking(false).is_err() {
                            return;
                        }
                        let Ok((link, calls)) =
                            Peer::open_tracked(socket, key, remote, &secret, TIMEOUT, Some(reader))
                        else {
                            return;
                        };
                        if let Some(dir) = directory.upgrade() {
                            dir.retry_revocations(link.clone());
                        }
                        while !stop.is_cancelled()
                            && let Ok(call) = calls.recv_timeout(TIMEOUT)
                        {
                            if stop.is_cancelled() {
                                break;
                            }
                            let Some(dir) = directory.upgrade() else {
                                break;
                            };
                            if call
                                .handle_chained(|peer, request| match request {
                                    Request::Control(crate::peers::Control::PathUpdate(path)) => {
                                        dir.federation.path(peer, path, true)
                                    }
                                    Request::Control(crate::peers::Control::PathRelease(path)) => {
                                        dir.federation.path(peer, path, false)
                                    }
                                    other => serve(&dir, peer, other)
                                        .ok_or(crate::peers::PeerError::Refusal),
                                })
                                .is_err()
                            {
                                break;
                            }
                        }
                    });
                }
            });
        }
        Ok(config)
    }
}

impl Runtime {
    pub(super) fn operator(&self, body: &[u8]) -> HostResult<(SpaceId, Hash)> {
        // The command, then the signature alone, then the operator's key.
        let (signed, proof) = body
            .split_at_checked(
                body.len()
                    .checked_sub(SIGNATURE_LEN + PUBLIC_KEY_LEN)
                    .ok_or("Missing signature")?,
            )
            .ok_or("Invalid signature")?;
        let (sig, key) = proof.split_at(SIGNATURE_LEN);
        let data = signed
            .strip_prefix(b"cf-row/wake-followers-v2\0")
            .ok_or("Invalid command")?;
        let (ids, address) = data.split_at_checked(136).ok_or("Short command")?;
        let principal = MlDsa65Did::from_digest(ids[32..64].try_into()?);
        let time = u64::from_le_bytes(ids[64..72].try_into()?);
        let source = ids[72..104].try_into()?;
        if ids[..32] != self.key.did().digest()
            || !self.config.operators.contains(principal.as_str())
            || now().abs_diff(time) > 60_000
            || !source_address(std::str::from_utf8(address)?, source)
        {
            return Err("Refused operator command".into());
        }
        if verify_signature(key.try_into()?, signed, sig)? != principal {
            return Err("Refused operator command".into());
        }
        Ok((source, ids[104..].try_into()?))
    }
}

pub(super) fn source_address(text: &str, source: Hash) -> bool {
    commonfabric_core_address::parse_strict(text).is_ok_and(|a| {
        a.entity().is_none()
            && a.tokens().is_empty()
            && a.space() == Some(MlDsa65Did::from_digest(source).as_str())
    })
}

fn serve(dir: &Shared, peer: &Peer, request: Request) -> Option<Reply> {
    use crate::peers::Control;
    match request {
        Request::Release {
            space,
            generation,
            lease,
        } => dir.federation.release(peer, space, generation, lease),
        Request::Notice(notice @ crate::peers::Notice::Revoke { .. }) => {
            dir.federation.notice(peer, &notice);
            Some(Reply::Ack)
        }
        Request::Control(Control::RoleCheck(check)) => {
            let source = check.point().space;
            let mut turn = local_turn(dir, source, None)?;
            turn.slot.wake(dir, source).ok()?;
            let core = &turn.slot.live.as_ref()?.core;
            check
                .issue(
                    peer,
                    core.space_id(),
                    core.store(),
                    crate::lifecycle::now(),
                    TIMEOUT.as_millis() as u64,
                )
                .ok()
                .map(Reply::RoleLease)
        }
        Request::Control(Control::RuleWake(wake)) => dir.accept_wake(peer, wake).ok(),
        Request::Control(Control::RuleEndAck(w)) => {
            dir.catalog
                .confirm_revocation(peer.remote().digest(), &w)
                .ok()?;
            Some(Reply::Ack)
        }
        Request::Control(Control::RuleWatch(w)) => {
            // Only an existing source-side registration can authorize a
            // renewal. The peer cannot select a new stream or rewind it.
            let remote = peer.remote().digest();
            if dir.catalog.pending_revocation(remote, &w).ok()? {
                return Some(Reply::RuleWake(w.revocation()));
            }
            dir.catalog.registered_watch(remote, &w).ok()??;
            let mut turn = local_turn(dir, w.source_space, None)?;
            turn.slot.wake(dir, w.source_space).ok()?;
            let core = &turn.slot.live.as_ref()?.core;
            let wake = dir.rule_wake(remote, &w, core.store()).ok()?;
            if !wake.revoked {
                dir.catalog.acknowledge_watch(remote, &w).ok()?;
                dir.track_watch(peer);
            }
            Some(Reply::RuleWake(wake))
        }
        Request::Releases {
            source,
            lineage,
            proof,
        } => {
            let records = local(dir, source, lineage, Viewer::Peer(peer, &proof), None, None)?.0;
            Some(Reply::Releases(encode(&records)))
        }
        Request::Material(r) => {
            let material = local(
                dir,
                r.source_space,
                r.lineage,
                Viewer::Peer(peer, &r.viewer_proof),
                Some(r.hash),
                None,
            )
            .and_then(|v| v.1);
            Some(Reply::Material(MaterialResponse {
                request_id: r.request_id,
                generation: r.generation,
                material,
            }))
        }
        _ => None,
    }
}

pub(super) fn encode(records: &[RecordedStatement]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for r in records {
        bytes.extend(r.recorded_at_ms.to_le_bytes());
        bytes.extend((r.bytes.len() as u64).to_le_bytes());
        bytes.extend(&r.bytes);
    }
    bytes
}

pub(super) fn decode(mut data: &[u8]) -> Option<Vec<RecordedStatement>> {
    let mut rows = vec![];
    while !data.is_empty() {
        let (head, tail) = data.split_at_checked(16)?;
        let (bytes, rest) = tail.split_at_checked(
            u64::from_le_bytes(head[8..].try_into().ok()?)
                .try_into()
                .ok()?,
        )?;
        rows.push(RecordedStatement {
            recorded_at_ms: i64::from_le_bytes(head[..8].try_into().ok()?),
            bytes: bytes.to_vec(),
        });
        data = rest;
    }
    Some(rows)
}

enum Viewer<'a> {
    Local(Hash),
    Peer(&'a Peer, &'a [u8]),
}

fn local_turn(
    dir: &Shared,
    source: Hash,
    held: Option<SpaceId>,
) -> Option<crate::directory::create::Turn> {
    match dir.available(source) {
        Ok(turn) => Some(turn),
        Err(Unavailable::Refused(_)) => None,
        Err(Unavailable::Busy) if held == Some(source) => None,
        Err(Unavailable::Busy) => dir.following.runtime().handle.block_on(async {
            tokio::select! {
                _ = dir.stop.cancelled() => None,
                result = tokio::time::timeout(TIMEOUT, dir.turn(source)) => result.ok()?.ok(),
            }
        }),
    }
}

fn local(
    dir: &Shared,
    source: Hash,
    lineage: Hash,
    viewer: Viewer<'_>,
    hash: Option<Hash>,
    held: Option<SpaceId>,
) -> Option<(Vec<RecordedStatement>, Option<Vec<u8>>)> {
    let mut turn = local_turn(dir, source, held)?;
    turn.slot.wake(dir, source).ok()?;
    let core = &turn.slot.live.as_ref()?.core;
    let actor = match viewer {
        Viewer::Local(id) => id,
        Viewer::Peer(peer, proof) => {
            let audience = core
                .store()
                .list_publications()
                .ok()?
                .into_iter()
                .find(|p| p.lineage == lineage)?
                .audience;
            match audience {
                api::Audience::Everyone if proof.is_empty() => [0; 32],
                api::Audience::Members if proof.is_empty() && hash.is_none() => {
                    return Some((vec![], None));
                }
                api::Audience::Members => viewer_proof(peer, source, lineage, proof)?,
                _ => return None,
            }
        }
    };
    let records = core.releases(PrincipalId(actor), LineageId(lineage)).ok()?;
    let bytes = match hash {
        None => None,
        Some(h) => Some(material(core.store(), &records, h)?),
    };
    Some((records, bytes))
}

fn viewer_proof(peer: &Peer, source: Hash, lineage: Hash, proof: &[u8]) -> Option<Hash> {
    // The claim, then the signature alone, then the issuer's key.
    let (claim, proof) = proof.split_at_checked(40)?;
    let (sig, key) = proof.split_at_checked(SIGNATURE_LEN)?;
    let issuer = MlDsa65Did::from_digest(claim[..32].try_into().ok()?);
    let until = u64::from_le_bytes(claim[32..].try_into().ok()?);
    if until <= now() {
        return None;
    }
    let message = [
        b"cf-row/releases/viewer-v2\0".as_slice(),
        &peer.remote().digest(),
        &source,
        &lineage,
        claim,
    ]
    .concat();
    if verify_signature(key.try_into().ok()?, &message, sig).ok()? != issuer {
        return None;
    }
    Some(issuer.digest())
}

/// Every permitted hash is reachable from a non-retracted statement.
/// Earlier locks and manifests remain pinned even after a source-only save.
fn material(
    store: &commonfabric_core_store::binding::Store,
    records: &[RecordedStatement],
    hash: Hash,
) -> Option<Vec<u8>> {
    use rusqlite::{Connection, OpenFlags};
    let db = Connection::open_with_flags(store.path(), OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    let blob = |h: Hash| {
        db.query_row("SELECT bytes FROM blobs WHERE hash=?", [h], |r| {
            r.get::<_, Vec<u8>>(0)
        })
        .ok()
        .filter(|v| content_hash(v) == h)
    };
    let mut retired = BTreeSet::new();
    for r in records.iter().rev() {
        let Statement::Publication(p) = SignedStatement::decode_stored(&r.bytes).ok()?.statement
        else {
            return None;
        };
        match p.action {
            Action::Retract { target, .. } => {
                retired.insert(target);
            }
            Action::Release {
                plan,
                subplans,
                lock,
                bundle,
                ..
            } if !retired.contains(&p.number) => {
                if plan == hash || subplans.contains(&hash) {
                    return store
                        .reader()
                        .ok()?
                        .read(|s| s.plan_bytes(PlanHash(hash)))
                        .ok()?
                        .filter(|v| content_hash(v) == hash);
                }
                if lock == hash || bundle == Some(hash) {
                    return blob(hash);
                }
                if let Some(h) = bundle
                    && let Ok(manifest) =
                        commonfabric_core_ir::bundle::SourceManifest::decode(&blob(h)?)
                    && manifest.modules.values().any(|v| *v == hash)
                {
                    return blob(hash);
                }
            }
            _ => {}
        }
    }
    None
}

pub(super) struct Source<'a> {
    directory: &'a Shared,
    key: Key,
    held: Option<SpaceId>,
    remote: Option<Peer>,
    proof: Vec<u8>,
    pub records: Vec<RecordedStatement>,
    pub expires: u64,
}

impl<'a> Source<'a> {
    /// RULING-PENDING(FOLLOW-43). Public reads name only the peer and
    /// publication. A members-only retry requires the issuer's proof.
    pub fn open(dir: &'a Shared, key: Key) -> Option<Self> {
        Self::open_for(dir, key, None)
    }

    pub fn open_for(dir: &'a Shared, key: Key, held: Option<SpaceId>) -> Option<Self> {
        if dir.stop.is_cancelled() {
            return None;
        }
        let rt = dir.following.runtime();
        let source = MlDsa65Did::from_digest(key.source);
        let mut proof = vec![];
        let mut expires = u64::MAX;
        let (remote, records) = if let Some(link) = rt
            .config
            .peers
            .iter()
            .find(|l| l.sources.contains(source.as_str()))
        {
            let address = link.connect?;
            let socket = rt.handle.block_on(async {
                tokio::select! {
                    _ = dir.stop.cancelled() => None,
                    result = tokio::time::timeout(TIMEOUT, tokio::net::TcpStream::connect(address)) =>
                        result.ok()?.ok()?.into_std().ok(),
                }
            })?;
            socket.set_nonblocking(false).ok()?;
            let done = interrupt_on_stop(&socket, &dir.tasks, dir.stop.clone(), &rt.handle)?;
            let (peer, calls) = Peer::open_tracked(
                socket,
                rt.key.clone(),
                parse_did(&link.server)?,
                &decode_hex(&link.secret)?,
                TIMEOUT,
                Some((dir.tasks.token(), done)),
            )
            .ok()?;
            // The authenticated link is bidirectional even when this end
            // opened it for a short-lived release fetch.
            let host = rt.host.clone();
            let _runtime = rt.handle.enter();
            host.upgrade()?.retry_revocations(peer.clone());
            dir.tasks.spawn_blocking(move || {
                while let Ok(call) = calls.recv() {
                    let Some(dir) = host.upgrade() else { break };
                    if dir.stop.is_cancelled()
                        || call
                            .handle_chained(|peer, request| match request {
                                Request::Control(crate::peers::Control::RuleWake(wake)) => dir
                                    .accept_wake(peer, wake)
                                    .map_err(|_| crate::peers::PeerError::Refusal),
                                _ => Err(crate::peers::PeerError::Refusal),
                            })
                            .is_err()
                    {
                        break;
                    }
                }
            });
            drop(_runtime);
            expires = now().checked_add(5000)?;
            let mut bytes = peer.releases(key.source, key.lineage, &[]).ok()?;
            // An authenticated empty snapshot requests proof. Transport failures
            // and busy writers never cause a public reader to identify itself.
            if bytes.is_empty() {
                proof = dir.following.proofs.lock().unwrap().get(&key).cloned()?;
                expires = expires.min(u64::from_le_bytes(proof[32..40].try_into().ok()?));
                if expires <= now() {
                    return None;
                }
                bytes = peer.releases(key.source, key.lineage, &proof).ok()?;
            }
            (Some(peer), decode(&bytes)?)
        } else {
            (
                None,
                local(
                    dir,
                    key.source,
                    key.lineage,
                    Viewer::Local(key.issuer),
                    None,
                    held,
                )?
                .0,
            )
        };
        Some(Self {
            directory: dir,
            key,
            held,
            remote,
            proof,
            records,
            expires,
        })
    }

    pub fn read(&self, hash: Hash) -> Option<Vec<u8>> {
        if self.directory.stop.is_cancelled() {
            return None;
        }
        let Key {
            source,
            lineage,
            issuer,
        } = self.key;
        if let Some(peer) = &self.remote {
            peer.material(&MaterialRequest {
                source_space: source,
                lineage,
                hash,
                request_id: 1,
                generation: self.expires,
                viewer_proof: self.proof.clone(),
            })
            .ok()
        } else {
            local(
                self.directory,
                source,
                lineage,
                Viewer::Local(issuer),
                Some(hash),
                self.held,
            )?
            .1
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn offline_rule_consumer_receives_pending_revocation_on_reconnect() -> HostResult<()> {
    use crate::{directory::Directory, peers::watch::RuleWatch};
    let root = tempfile::tempdir()?;
    let client = tempfile::tempdir()?;
    let keys = SigningKey::from_seed(&[1; 32]);
    let remote = SigningKey::from_seed(&[2; 32]);
    let server = keys.did().clone();
    let peer = remote.did().digest();
    let watch = RuleWatch {
        source_space: [3; 32],
        consumer: [4; 32],
        watch: [5; 32],
        source_gen: 0,
        acked_by_gen: [(0, Default::default())].into(),
        latest_state: false,
    };
    let consumer = Directory::open(client.path(), Default::default())?;
    consumer
        .dependency_catalog()
        .save_watch(server.digest(), &watch)?;
    {
        let source = Directory::open(root.path(), Default::default())?;
        source
            .dependency_catalog()
            .register_consumer(peer, &watch)?;
        let store = commonfabric_core_store::binding::Store::open_in_memory()?;
        assert!(source.shared.rule_wake(peer, &watch, &store)?.revoked);
    }
    let config = serde_json::json!({"peers": [{
        "listen":"127.0.0.1:0", "server":remote.did().as_str(), "secret":"ab".repeat(32)
    }]});
    std::fs::write(root.path().join("follow.json"), config.to_string())?;
    let directory = Directory::open(root.path(), Default::default())?;
    let shared = &directory.shared;
    shared
        .following
        .start(shared, Arc::new(keys), Default::default())?;
    let address = shared.following.runtime().config.peers[0].listen.unwrap();
    let remote = Arc::new(remote);
    let connect = || {
        Peer::open(
            TcpStream::connect(address).unwrap(),
            remote.clone(),
            server.clone(),
            &[0xab; 32],
            TIMEOUT,
        )
        .unwrap()
    };
    let (link, calls) = connect();
    let first = calls.recv_timeout(TIMEOUT)?;
    // Simulate losing the acknowledgment after the cancellation commits.
    let wake = link.rule_watch(&watch).unwrap();
    assert!(wake.revoked);
    assert!(matches!(
        consumer.shared.accept_wake(&link, wake)?,
        Reply::RuleAck(_)
    ));
    drop((first, link, calls, consumer));
    assert!(shared.catalog.pending_revocation(peer, &watch)?);
    let consumer = Directory::open(client.path(), Default::default())?;
    assert!(
        consumer
            .dependency_catalog()
            .watches(server.digest())?
            .is_empty()
    );
    let (link, calls) = connect();
    let retry = calls.recv_timeout(TIMEOUT)?;
    assert!(shared.catalog.pending_revocation(peer, &watch)?);
    retry.handle_chained(|peer, request| {
        assert!(matches!(&request, Request::Control(crate::peers::Control::RuleWake(w)) if w.revoked && w.cursor == watch));
        serve(&consumer.shared, peer, request).ok_or(crate::peers::PeerError::Refusal)
    }).unwrap();
    // Sending the reply and persisting it on the other end are distinct.
    tokio::time::timeout(TIMEOUT, async {
        while shared.catalog.pending_revocation(peer, &watch).unwrap() {
            tokio::task::yield_now().await;
        }
    })
    .await?;
    assert!(link.rule_watch(&watch).is_err());
    drop((link, calls));
    directory.shutdown().await;
    assert!(!shared.catalog.pending_revocation(peer, &watch)?);
    Ok(())
}

#[tokio::test]
async fn directory_shutdown_interrupts_a_stalled_peer_handshake() {
    use tokio::io::AsyncReadExt;

    let root = tempfile::tempdir().unwrap();
    let keys = SigningKey::from_seed(&[1; 32]);
    let remote = SigningKey::from_seed(&[2; 32]);
    let config = serde_json::json!({
        "peers": [{
            "listen": "127.0.0.1:0",
            "server": remote.did().as_str(),
            "secret": "ab".repeat(32)
        }]
    });
    std::fs::write(root.path().join("follow.json"), config.to_string()).unwrap();
    let directory = crate::directory::Directory::open(root.path(), Default::default()).unwrap();
    let shared = &directory.shared;
    shared
        .following
        .start(shared, Arc::new(keys), Default::default())
        .unwrap();
    let address = shared.following.runtime().config.peers[0].listen.unwrap();
    let mut peer = tokio::net::TcpStream::connect(address).await.unwrap();
    // The worker has sent its hello and is waiting for this peer to answer.
    peer.read_exact(&mut [0; 4]).await.unwrap();
    assert!(!shared.tasks.is_empty());
    directory.shutdown().await;
    assert!(shared.tasks.is_empty());
    assert!(tokio::net::TcpStream::connect(address).await.is_err());
}

#[tokio::test]
async fn local_source_waits_for_busy_source_turn_without_blocking_self() {
    use commonfabric_core_abi::space::{CreateResult, Genesis};

    let root = tempfile::tempdir().unwrap();
    let owner = SigningKey::from_seed(&[10; 32]);
    let source_key = SigningKey::from_seed(&[11; 32]);
    let source_id = source_key.did().digest();
    let follower_id = [12; 32];
    let policy = crate::directory::CreationPolicy {
        default: Some(4),
        ..Default::default()
    };
    let directory = crate::directory::Directory::open(root.path(), policy).unwrap();
    let shared = directory.shared.clone();
    shared
        .following
        .start(
            &shared,
            Arc::new(SigningKey::from_seed(&[13; 32])),
            Default::default(),
        )
        .unwrap();
    let mut genesis = Genesis {
        space_id: source_id,
        first_owner: owner.did().digest(),
        created_at_ms: 1,
        root: None,
        space_key: vec![],
        signature: vec![],
    };
    genesis.sign(&source_key).unwrap();
    assert!(matches!(
        directory
            .create(PrincipalId(owner.did().digest()), &genesis)
            .unwrap(),
        CreateResult::Created { .. }
    ));

    let turn = shared.turn(source_id).await.unwrap();

    // Holding the source turn itself must return immediately instead of self-deadlocking.
    let self_check = shared.clone();
    let self_result = tokio::task::spawn_blocking(move || {
        local_turn(&self_check, source_id, Some(source_id)).is_some()
    })
    .await
    .unwrap();
    assert!(!self_result);

    // Holding a different space's turn must wait for the busy source turn and succeed once released.
    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (done_tx, mut done_rx) = tokio::sync::oneshot::channel();
    let shared_for_apply = shared.clone();
    tokio::task::spawn_blocking(move || {
        let _ = entered_tx.send(());
        let acquired = local_turn(&shared_for_apply, source_id, Some(follower_id)).is_some();
        let _ = done_tx.send(acquired);
    });
    entered_rx.await.unwrap();
    assert!(
        tokio::time::timeout(Duration::from_millis(50), &mut done_rx)
            .await
            .is_err(),
        "local source read must wait for a busy source turn instead of refusing immediately"
    );
    drop(turn);
    assert!(done_rx.await.unwrap());

    directory.shutdown().await;
}
