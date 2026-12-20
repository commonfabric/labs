//! T-XSPACE-18 peer processes connected only through authenticated relays.

#![cfg(not(target_arch = "wasm32"))]

#[path = "../src/peers/proxy.rs"]
#[allow(dead_code)]
mod proxy;

use commonfabric_core_exec::{
    mirror::{Delta, Edit, Lease},
    remote::{Key, RemoteRow, RemoteStageRequest, RemoteStageResponse},
};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::{
    identity::Id,
    plan::{UnavailableReason, ViewId},
};
use commonfabric_core_kernel::{FactoredLabel, Label};
use commonfabric_core_server::{
    directory::catalog::Catalog,
    peers::{membership::*, topology::*, watch::*, *},
};
use commonfabric_core_store::{
    binding::{ParkedRead, Store},
    events::PrincipalId,
    members::{Role, Subject},
    watermarks::*,
};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader},
    net::{SocketAddr, TcpListener, TcpStream},
    process::{Child, Command, Stdio},
    sync::{Arc, mpsc::Receiver},
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(30);
const C: Key = [1; 32];
const A: Key = [4; 32];
const WATCH: Key = [5; 32];

fn signer(n: u8) -> Arc<SigningKey> {
    Arc::new(SigningKey::from_seed(&[n; 32]))
}
fn session(socket: TcpStream, local: u8, remote: u8) -> (Peer, Receiver<Incoming>) {
    Peer::open(
        socket,
        signer(local),
        signer(remote).did().clone(),
        &[77; 32],
        TIMEOUT,
    )
    .unwrap()
}

fn node(n: u8, upstream: Option<SocketAddr>) -> (Child, SocketAddr) {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", "child", "--ignored", "--nocapture"])
        .env("D51_NODE", n.to_string())
        .stdout(Stdio::piped());
    if let Some(addr) = upstream {
        cmd.env("D51_UPSTREAM", addr.to_string());
    }
    let mut child = cmd.spawn().unwrap();
    let mut child_stdout = BufReader::new(child.stdout.take().unwrap());
    let addr = (&mut child_stdout)
        .lines()
        .map_while(Result::ok)
        .find_map(|line| line.split_once('@').map(|(_, addr)| addr.parse().unwrap()))
        .unwrap();
    std::thread::spawn(move || {
        let mut out = child_stdout;
        std::io::copy(&mut out, &mut std::io::sink()).unwrap();
    });
    (child, addr)
}

fn origin(position: u64) -> Origin {
    Origin {
        space: C,
        generation: 0,
        position,
    }
}
fn topology(position: u64) -> Topology {
    Topology::root(origin(position))
}

fn subscribe(peer: &Peer, space: Key, path: Vec<Key>) -> RemoteMirror {
    let stage = RemoteStageRequest {
        source_space: space,
        generation: 0,
        export_view: ViewId(1),
        parameters: BTreeMap::new(),
        projected_fields: Default::default(),
        window: 1,
        viewer_clearance: [7; 32],
    };
    let query = Query::sign(stage, [8; 32], 500, &signer(9), peer.remote(), peer.local())
        .unwrap()
        .with_path(path)
        .unwrap();
    peer.subscribe(&query, || 10).unwrap()
}

fn receive(rx: &Receiver<Incoming>, mirror: &mut RemoteMirror, frames: &mut Coalescer, now: u64) {
    rx.recv_timeout(TIMEOUT)
        .unwrap()
        .handle_chained(|peer, request| {
            let Request::Notice(notice) = request else {
                panic!()
            };
            let Notice::Push(id, _, ref topology, stamp) = notice else {
                panic!()
            };
            let t = topology.clone();
            mirror.apply(peer, notice, 10)?;
            frames.arrive(id, t, stamp, now);
            Ok(Reply::Ack)
        })
        .unwrap();
    assert_eq!(mirror.projection().retained_rows(), 1);
}

fn subscription(
    p: &Peer,
    q: &Query,
    n: u8,
    labels: &Arc<FactoredLabel>,
) -> commonfabric_core_exec::remote::Outcome<(Lease, RemoteStageResponse)> {
    let projection = commonfabric_core_ir::bundle::content_hash(&q.request().encode()?);
    let lease = Lease {
        id: [n; 32],
        source_space: [n; 32],
        generation: 0,
        grantee: p.remote().digest(),
        resource: [8; 32],
        grant: [7; 32],
        projection,
        ceiling: labels.clone(),
        issued_at_ms: 1,
        expires_at_ms: 400,
        skew_allowance_ms: 1,
        position: 0,
    };
    let image = RemoteStageResponse {
        source_space: [n; 32],
        resource: lease.resource,
        projection,
        viewer_clearance: lease.grant,
        rows: vec![],
        labels: labels.clone(),
        source_position: 0,
        generation: 0,
    };
    Ok((lease, image))
}

fn branch(n: u8, peer: Peer, rx: Receiver<Incoming>) {
    let mut upstream = None;
    let mut terms = None;
    let mut paths = Paths::default();
    let mut t = topology(0);
    let labels: Arc<FactoredLabel> = FactoredLabel::try_from(Label::default()).unwrap().into();
    rx.recv_timeout(TIMEOUT)
        .unwrap()
        .handle(|p, r| {
            let Request::Subscribe(q) = r else { panic!() };
            assert_eq!(q.visited_path().len(), if n == 1 { 2 } else { 1 });
            paths
                .attach(q.visited_path().to_vec(), [n; 32], &t)
                .unwrap();
            if n != 1 {
                let socket = TcpStream::connect(std::env::var("D51_UPSTREAM").unwrap()).unwrap();
                let (source, incoming) = session(socket, n, 1);
                let path = paths.forward([n; 32], C, &t).unwrap().pop().unwrap();
                let m = subscribe(&source, C, path);
                t = Topology::combine(std::slice::from_ref(m.topology())).unwrap();
                upstream = Some((source, incoming, m));
            }
            let (lease, image) = subscription(p, &q, n, &labels)?;
            terms = Some(lease.clone());
            Ok(Reply::Chained(lease, image, t.clone()))
        })
        .unwrap();
    if let Some((_source, incoming, mut m)) = upstream {
        for _ in 0..3 {
            rx.recv_timeout(TIMEOUT)
                .unwrap()
                .handle_chained(|_, r| match r {
                    Request::Control(Control::PathUpdate(path)) => {
                        assert_eq!(path.lease, terms.as_ref().unwrap().id);
                        paths.attach(path.visited_path, [n; 32], &t)?;
                        assert_eq!(paths.forward([n; 32], C, m.topology()).unwrap().len(), 2);
                        Ok(Reply::Topology(t.clone()))
                    }
                    Request::Control(Control::PathRelease(path)) => {
                        assert!(paths.release(&path.visited_path));
                        assert_eq!(paths.forward([n; 32], C, m.topology()).unwrap().len(), 1);
                        Ok(Reply::Ack)
                    }
                    _ => panic!(),
                })
                .unwrap();
        }
        peer.topology_update([n; 32], &t)
            .unwrap()
            .acknowledged()
            .unwrap();
        receive(&incoming, &mut m, &mut Coalescer::default(), 0);
        t = Topology::combine(std::slice::from_ref(m.topology())).unwrap();
    } else {
        t = topology(1);
    }
    let mut lease = terms.unwrap();
    lease.position = 1;
    let row = RemoteRow {
        id: Id::from_bytes([42; 32]),
        owner: C,
        issuer: None,
        header: std::array::from_fn(|_| labels.clone()),
        label: labels.clone(),
        references: BTreeMap::new(),
        fields: BTreeMap::new(),
    };
    let delta = Delta {
        lease,
        from: 0,
        labels,
        edits: vec![Edit::Put {
            at: 0,
            row: Box::new(row),
        }],
    };
    peer.push_chained(&delta, &t, Some(origin(1)))
        .unwrap()
        .acknowledged()
        .unwrap();
}

#[test]
#[ignore = "peer process entry point"]
fn child() {
    let n: u8 = std::env::var("D51_NODE").unwrap().parse().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    println!("@{}", listener.local_addr().unwrap());
    if n == 1 {
        let mut workers = vec![];
        for remote in [2, 3] {
            let (peer, rx) = session(listener.accept().unwrap().0, n, remote);
            workers.push(std::thread::spawn(move || branch(n, peer, rx)));
        }
        for w in workers {
            w.join().unwrap();
        }
    } else {
        let (peer, rx) = session(listener.accept().unwrap().0, n, 4);
        if n == 6 {
            role_source(peer, rx, &listener)
        } else {
            branch(n, peer, rx)
        }
    }
}

#[test]
fn t_xspace_18_four_servers_hold_only_until_sibling_or_deadline() {
    for skew in [5, 20] {
        diamond(skew);
    }
}

fn diamond(skew: u64) {
    let (mut root, first) = node(1, None);
    let mut connections = vec![];
    for n in [2, 3] {
        let upstream = proxy::Proxy::new(first);
        let (child, addr) = node(n, Some(upstream.address));
        let relay = proxy::Proxy::new(addr);
        let (peer, rx) = session(TcpStream::connect(relay.address).unwrap(), 4, n);
        let mirror = subscribe(&peer, [n; 32], vec![A]);
        assert_eq!(mirror.topology().max_upstream_hops, 1);
        connections.push((child, relay, peer, rx, mirror));
    }
    let mut frames = Coalescer::default();
    let hold = connections[1]
        .1
        .next(Kind::Push, false, proxy::Action::Hold);
    for (n, (_, _, peer, rx, m)) in (2..=3).zip(&mut connections) {
        frames.install([n; 32], m.topology().clone());
        assert_eq!(m.lease_id(), [n; 32]);
        assert_eq!(
            m.attach_path(peer, vec![[n; 32]]),
            Err(PeerError::TopologyError)
        );
        // Only the remote authority knows that C is upstream of this mirror.
        assert_eq!(m.attach_path(peer, vec![C]), Err(PeerError::TopologyError));
        m.attach_path(peer, vec![[8; 32]]).unwrap();
        m.release_path(peer, vec![A]).unwrap();
        let mut released = topology(0);
        released.upstream_origins[0].space = A;
        m.retarget(released).unwrap();
        rx.recv_timeout(TIMEOUT)
            .unwrap()
            .handle(|_, r| {
                let Request::Control(Control::TopologyUpdate(_, t)) = r else {
                    panic!()
                };
                m.retarget(t).unwrap();
                Ok(Reply::Ack)
            })
            .unwrap();
    }
    hold.reached();
    let (_, _, _, rx, m) = &mut connections[0];
    receive(rx, m, &mut frames, 15);
    assert!(!frames.tick(16));
    if skew > 16 {
        assert!(frames.tick(32));
    }
    hold.release();
    let (_, _, _, rx, m) = &mut connections[1];
    receive(rx, m, &mut frames, 15 + skew);
    let tick = if skew > 16 { 48 } else { 32 };
    assert!(frames.tick(tick));
    assert!(!frames.tick(tick + 16));
    let mut cycle = topology(2);
    cycle.upstream_origins[0].space = [8; 32];
    assert_eq!(m.retarget(cycle), Err(UnavailableReason::Error));
    assert_eq!(m.projection().retained_rows(), 0);
    for (mut child, relay, _, _, _) in connections {
        assert!(relay.stats().requests > 0);
        assert!(child.wait().unwrap().success());
    }
    assert!(root.wait().unwrap().success());
}

#[test]
fn t_xspace_16_18_dynamic_cycle_depth_fan_in_and_slow_peer() {
    let mut paths = Paths::default();
    paths.attach(vec![A], [2; 32], &topology(1)).unwrap();
    assert_eq!(
        paths.forward([2; 32], A, &topology(1)),
        Err(UnavailableReason::Error)
    );
    let mut t = topology(1);
    t.max_upstream_hops = 15;
    assert!(t.check(&[A], C).is_ok());
    assert_eq!(paths.forward([2; 32], C, &t), Err(UnavailableReason::Error));
    assert_eq!(t.check(&[[9; 32]; 17], C), Err(UnavailableReason::Error));
    let roots: Vec<_> = (0..65)
        .map(|n| {
            Topology::root(Origin {
                space: [n; 32],
                ..origin(1)
            })
        })
        .collect();
    let t = Topology::combine(&roots).unwrap();
    assert!(!t.origins_complete);
    assert_eq!(t.upstream_origins.len(), 64);
    for start in [1, 15, 16] {
        let mut f = Coalescer::default();
        f.install([3; 32], topology(0));
        f.arrive([2; 32], topology(1), Some(origin(1)), start);
        assert!(!f.tick(start + 15));
        f.arrive([2; 32], topology(2), Some(origin(2)), start + 15);
        assert!(f.tick(start + 16));
        f.arrive([3; 32], topology(2), Some(origin(2)), start + 40);
        assert!(f.tick(start + 41));
    }
}

fn watch() -> RuleWatch {
    RuleWatch {
        source_space: C,
        consumer: A,
        watch: WATCH,
        source_gen: 0,
        acked_by_gen: [(0, Ack::default())].into(),
        latest_state: false,
    }
}

fn label(value: u8) -> Vec<u8> {
    let label = FactoredLabel::try_from(Label {
        integrity: vec![commonfabric_core_kernel::IntegrityAtom::AuthoredBy {
            sender: value.to_string(),
            message_id: None,
        }],
        ..Default::default()
    })
    .unwrap();
    commonfabric_core_store::two_commit::encode_label(&label).unwrap()
}

fn occurrence(g: u64, p: u64, ordinal: u32) -> Occurrence {
    Occurrence {
        key: RetryKey {
            source_space: C,
            origin_gen: g,
            source_pos: p,
            ordinal,
        },
        batch: p,
        before_label: Some(label(1)),
        after_label: Some(label(2)),
    }
}

fn role_source(peer: Peer, rx: Receiver<Incoming>, listener: &TcpListener) {
    let root = tempfile::tempdir().unwrap();
    let db = Catalog::open(root.path(), false).unwrap();
    let path = root.path().join("source");
    let mut store = Store::open(&path).unwrap();
    let viewer = signer(9).did().digest();
    let subject = Subject::Principal(PrincipalId(viewer));
    store
        .set_member(Subject::Principal(PrincipalId([88; 32])), Some(Role::Owner))
        .unwrap();
    store.set_member(subject, Some(Role::Reader)).unwrap();
    for i in 0..4 {
        rx.recv_timeout(TIMEOUT)
            .unwrap()
            .handle(|p, r| {
                let Request::Control(Control::RoleCheck(q)) = r else {
                    panic!()
                };
                Ok(Reply::RoleLease(q.issue(p, C, &store, 10, 100)?))
            })
            .unwrap();
        if i == 1 {
            store.set_member(subject, None).unwrap();
        }
        if i == 2 {
            peer.revoke(C, 0, Revoked::Member(viewer))
                .unwrap()
                .acknowledged()
                .unwrap();
            store.set_member(subject, Some(Role::Reader)).unwrap();
        }
    }
    store
        .write(|w| {
            w.retain_occurrence(WATCH, &occurrence(0, 1, 0))?;
            w.retain_occurrence(WATCH, &occurrence(0, 2, 1))
        })
        .unwrap();
    store.park().unwrap();
    let mut wake = None;
    rx.recv_timeout(TIMEOUT)
        .unwrap()
        .handle(|p, r| {
            let Request::Control(Control::RuleWatch(w)) = r else {
                panic!()
            };
            db.register_consumer(p.remote().digest(), &w).unwrap();
            let next = w
                .reconcile(&ParkedRead::open(&path).unwrap().snapshot(), 1, 1, 0)
                .unwrap();
            wake = Some(
                w.reconcile(&ParkedRead::open(&path).unwrap().snapshot(), 100, 100, 0)
                    .unwrap(),
            );
            Ok(Reply::RuleWake(next))
        })
        .unwrap();
    peer.push_watch(&db, &wake.unwrap()).unwrap();
    drop(db);
    let db = Catalog::open(root.path(), false).unwrap();
    let ack = db.source_watches(C).unwrap().pop().unwrap().1;
    assert_eq!(ack.acked_by_gen[&0].last, Some((2, 1)));
    assert_eq!(ack.acked_by_gen[&0].verified_through_batch, 100);
    assert!(
        ack.reconcile(&ParkedRead::open(&path).unwrap().snapshot(), 100, 100, 100)
            .unwrap()
            .events
            .is_empty()
    );
    drop(peer);
    drop(rx);
    let mut source = Store::open(&path).unwrap();
    source
        .write(|tx| {
            let (source_pos, ordinal) = ack.acked_by_gen[&0].last.unwrap();
            assert_eq!(
                tx.trim_occurrences(
                    WATCH,
                    RetryKey {
                        source_space: C,
                        origin_gen: 0,
                        source_pos,
                        ordinal
                    }
                )?,
                2
            );
            tx.retain_occurrence(WATCH, &occurrence(0, 101, 0))?;
            tx.retain_occurrence(WATCH, &occurrence(0, 101, 1))
        })
        .unwrap();
    source.park().unwrap();
    let (_peer, rx) = session(listener.accept().unwrap().0, 6, 4);
    rx.recv_timeout(TIMEOUT)
        .unwrap()
        .handle(|p, r| {
            let Request::Control(Control::RuleWatch(w)) = r else {
                panic!()
            };
            assert_eq!(w.acked_by_gen[&0].last, Some((2, 1)));
            db.register_consumer(p.remote().digest(), &w).unwrap();
            let response = w
                .reconcile(&ParkedRead::open(&path).unwrap().snapshot(), 101, 101, 100)
                .unwrap();
            Ok(Reply::RuleWake(response))
        })
        .unwrap();
    rx.recv_timeout(TIMEOUT)
        .unwrap()
        .handle(|p, r| {
            let Request::Control(Control::RuleWatch(w)) = r else {
                panic!()
            };
            assert_eq!(w.acked_by_gen[&0].last, Some((101, 1)));
            db.register_consumer(p.remote().digest(), &w).unwrap();
            Ok(Reply::RuleWake(
                w.reconcile(&ParkedRead::open(&path).unwrap().snapshot(), 101, 101, 101)
                    .unwrap(),
            ))
        })
        .unwrap();
}

#[test]
fn t_xspace_18_signed_point_lease_revoke_fence_regrant_expire_and_parked_watch() {
    let (mut child, addr) = node(6, None);
    let relay = proxy::Proxy::new(addr);
    let (peer, rx) = session(TcpStream::connect(relay.address).unwrap(), 4, 6);
    let q = RoleCheck::sign(&peer, C, &signer(9), 200).unwrap();
    let point = q.point();
    let mut cache = RoleCache::default();
    cache.skew_ms = 5;
    let (allowed, fetch) = cache.request(&peer, point, 10, || Ok(q.clone())).unwrap();
    assert!(!allowed);
    assert!(
        cache
            .request(&peer, point, 10, || panic!("duplicate fetch"))
            .unwrap()
            .1
            .is_none()
    );
    cache.complete(&peer, fetch.unwrap().receive(), 10).unwrap();
    assert!(cache.tick(10).contains(&point));
    for _ in 0..10 {
        assert!(cache.display(point, 10, || panic!("round trip")).unwrap());
    }
    let basis = cache.fence(&peer, &q, || 10).unwrap();
    assert_eq!(basis.point(), point);
    assert_eq!(basis.valid_until(), 110);
    assert_eq!(basis.positions().0, 0);
    assert!(basis.positions().3 > 0);
    let record = basis.recheck(&cache, 104).unwrap();
    assert_eq!(record.space_id, C);
    assert_eq!(record.generation, basis.positions().0);
    assert!(basis.recheck(&cache, 105).is_err());
    assert!(cache.fence(&peer, &q, || 10).is_err());
    assert!(basis.recheck(&cache, 11).is_err());
    rx.recv_timeout(TIMEOUT)
        .unwrap()
        .handle(|_, r| {
            let Request::Notice(notice) = r else { panic!() };
            cache.notice(&peer, &notice);
            Ok(Reply::Ack)
        })
        .unwrap();
    assert!(basis.recheck(&cache, 11).is_err());
    assert!(cache.tick(11).contains(&point));
    let next = RoleCheck::sign(&peer, C, &signer(9), 200).unwrap();
    assert!(!cache.display(point, 11, || Ok(next.clone())).unwrap());
    cache
        .install(&peer, &next, peer.role_check(&next).unwrap(), 11)
        .unwrap();
    assert!(basis.recheck(&cache, 11).is_err());
    cache.tick(11);
    assert!(cache.display(point, 104, || panic!()).unwrap());
    assert!(cache.tick(105).contains(&point));
    assert!(!cache.display(point, 105, || Ok(q.clone())).unwrap());

    let root = tempfile::tempdir().unwrap();
    let db = Catalog::open(root.path(), false).unwrap();
    let mut w = watch();
    let source = peer.remote().digest();
    db.save_watch(source, &w).unwrap();
    assert!(db.recovery().unwrap().is_empty());
    let wake = peer.rule_watch(&w).unwrap();
    w.drain(&db, source, wake, |events, label| {
        assert!(label.integrity().is_empty());
        assert_eq!(events, [occurrence(0, 1, 0)]);
        Ok(())
    })
    .unwrap();
    rx.recv_timeout(TIMEOUT)
        .unwrap()
        .handle(|_, r| {
            let Request::Control(Control::RuleWake(wake)) = r else {
                panic!()
            };
            let mut fired = vec![];
            let ack = w
                .drain(&db, source, wake, |events, _| {
                    fired.extend_from_slice(events);
                    Ok(())
                })
                .unwrap();
            assert_eq!(fired, [occurrence(0, 2, 1)]);
            Ok(Reply::RuleAck(ack))
        })
        .unwrap();
    assert_eq!(db.watches(source).unwrap(), [w]);
    drop(peer);
    drop(rx);
    drop(db);
    let db = Catalog::open(root.path(), false).unwrap();
    let relay = proxy::Proxy::new(addr);
    let (peer, _rx) = session(TcpStream::connect(relay.address).unwrap(), 4, 6);
    let mut received = vec![];
    peer.renew_watches(&db, |_, events, _| {
        received.extend_from_slice(events);
        Ok(())
    })
    .unwrap();
    assert_eq!(received, [occurrence(0, 101, 0), occurrence(0, 101, 1)]);
    assert!(db.recovery().unwrap().is_empty());
    assert!(child.wait().unwrap().success());
}

#[test]
fn t_xspace_17_18_branch_restore_and_reconnect_preserve_ordinal_labels_and_quiet_prefix() {
    let root = tempfile::tempdir().unwrap();
    let db = Catalog::open(root.path(), false).unwrap();
    let mut w = watch();
    let mut first = Store::open_in_memory().unwrap();
    first
        .write(|tx| {
            tx.fork_generation(1)?;
            tx.retain_occurrence(WATCH, &occurrence(1, 5, 0))
        })
        .unwrap();
    let renew = |s: &Store, w: &RuleWatch, floor| {
        s.read(|snap| Ok(w.reconcile(snap, 100, 100, floor)))
            .unwrap()
    };
    let mut seen = vec![];
    w.drain(&db, C, renew(&first, &w, 0).unwrap(), |e, _| {
        seen.extend_from_slice(e);
        Ok(())
    })
    .unwrap();
    let mut sibling = Store::open_in_memory().unwrap();
    sibling
        .write(|tx| {
            tx.retain_occurrence(WATCH, &occurrence(0, 0, 0))?;
            tx.fork_generation(2)?;
            tx.retain_occurrence(WATCH, &occurrence(2, 5, 0))?;
            tx.retain_occurrence(WATCH, &occurrence(2, 5, 1))
        })
        .unwrap();
    let response = renew(&sibling, &w, 0).unwrap();
    assert!(
        w.drain(&db, C, response, |e, _| {
            if e[0].key.ordinal == 1 {
                return Err("disconnected".into());
            }
            seen.extend_from_slice(e);
            Ok(())
        })
        .is_err()
    );
    let mut w = db.watches(C).unwrap().pop().unwrap();
    let response = renew(&sibling, &w, 0).unwrap();
    w.drain(&db, C, response, |e, _| {
        seen.extend_from_slice(e);
        Ok(())
    })
    .unwrap();
    assert_eq!(
        seen,
        [
            occurrence(1, 5, 0),
            occurrence(0, 0, 0),
            occurrence(2, 5, 0),
            occurrence(2, 5, 1)
        ]
    );
    let quiet = renew(&sibling, &w, 0).unwrap();
    w.drain(&db, C, quiet, |_, _| panic!("quiet wake")).unwrap();
    assert_eq!(w.acked_by_gen[&2].verified_through_batch, 100);
    assert!(renew(&sibling, &w, 100).unwrap().events.is_empty());
    assert!(renew(&sibling, &watch(), 50).is_err());
    let mut unknown = watch();
    unknown.acked_by_gen.clear();
    assert!(renew(&sibling, &unknown, 0).is_err());
}

#[test]
fn t_xspace_18_latest_state_joins_both_trigger_labels_and_cancels_on_revocation() {
    let root = tempfile::tempdir().unwrap();
    let db = Catalog::open(root.path(), false).unwrap();
    let mut w = watch();
    w.latest_state = true;
    let mut store = Store::open_in_memory().unwrap();
    store
        .write(|tx| {
            tx.retain_occurrence(WATCH, &occurrence(0, 1, 0))?;
            tx.retain_occurrence(WATCH, &occurrence(0, 2, 0))
        })
        .unwrap();
    let wake = store
        .read(|s| Ok(w.reconcile(s, 2, 2, 0).unwrap()))
        .unwrap();
    let mut calls = 0;
    w.drain(&db, C, wake, |changes, joined| {
        assert_eq!(changes.len(), 2);
        assert!(joined.integrity().is_empty());
        calls += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(calls, 1);
    let revoked = RuleWake {
        cursor: w.clone(),
        events: vec![],
        through: BTreeMap::new(),
        revoked: true,
    };
    w.drain(&db, C, revoked, |_, _| panic!("revoked")).unwrap();
    assert!(db.watches(C).unwrap().is_empty());
}

#[test]
fn unrelated_origin_does_not_shorten_diamond_hold() {
    let mut f = Coalescer::default();
    let other = Origin {
        space: [7; 32],
        ..origin(1)
    };
    f.arrive([7; 32], Topology::root(other), Some(other), 0);
    f.install([3; 32], topology(0));
    f.arrive([2; 32], topology(1), Some(origin(1)), 15);
    let mut delivered = vec![];
    assert!(f.release_ready(16, |o| delivered.push(o)));
    assert_eq!(delivered, [other]);
    f.arrive([3; 32], topology(1), Some(origin(1)), 20);
    assert!(f.release_ready(32, |o| delivered.push(o)));
    assert_eq!(delivered, [other, origin(1)]);
}

#[test]
fn stale_renewal_cannot_rewind_source_ack() {
    let root = tempfile::tempdir().unwrap();
    let db = Catalog::open(root.path(), false).unwrap();
    let mut advanced = watch();
    advanced
        .acked_by_gen
        .get_mut(&0)
        .unwrap()
        .verified_through_batch = 100;
    db.register_consumer(A, &advanced).unwrap();
    assert!(db.register_consumer(A, &watch()).is_err());
    assert_eq!(db.source_watches(C).unwrap(), [(A, advanced)]);
}

#[test]
fn staggered_diamonds_release_on_independent_frame_ticks() {
    let mut f = Coalescer::default();
    let other = Origin {
        space: [7; 32],
        ..origin(1)
    };
    f.install([2; 32], topology(0));
    f.install(
        [3; 32],
        Topology::root(Origin {
            position: 0,
            ..other
        }),
    );
    f.arrive(C, topology(1), Some(origin(1)), 1);
    assert!(!f.tick(16));
    f.arrive(other.space, Topology::root(other), Some(other), 17);
    let mut delivered = vec![];
    assert!(f.release_ready(32, |o| delivered.push(o)));
    assert_eq!(delivered, [origin(1)]);
    assert!(f.release_ready(48, |o| delivered.push(o)));
    assert_eq!(delivered, [origin(1), other]);
    assert!(!f.tick(64));
}

#[test]
fn interrupted_drain_resumes_after_trimming_only_the_completed_batch() {
    let root = tempfile::tempdir().unwrap();
    let db = Catalog::open(root.path(), false).unwrap();
    let mut source = Store::open_in_memory().unwrap();
    source
        .write(|tx| {
            tx.retain_occurrence(WATCH, &occurrence(0, 1, 0))?;
            tx.retain_occurrence(WATCH, &occurrence(0, 2, 0))?;
            tx.retain_occurrence(WATCH, &occurrence(0, 2, 1))
        })
        .unwrap();
    for ordinal in [0, 1] {
        let mut w = watch();
        w.consumer = [ordinal as u8; 32];
        let wake = source
            .read(|s| Ok(w.reconcile(s, 2, 2, 0).unwrap()))
            .unwrap();
        assert!(
            w.drain(&db, C, wake, |events, _| {
                if events[0] == occurrence(0, 2, ordinal) {
                    return Err("interrupted".into());
                }
                Ok(())
            })
            .is_err()
        );
        let saved = db
            .watches(C)
            .unwrap()
            .into_iter()
            .find(|x| x.consumer == w.consumer)
            .unwrap();
        assert_eq!(saved.acked_by_gen[&0].verified_through_batch, 1);
        let retry = source
            .read(|s| Ok(saved.reconcile(s, 2, 2, 2).unwrap()))
            .unwrap();
        assert_eq!(
            retry.events,
            (ordinal..=1)
                .map(|o| occurrence(0, 2, o))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn signed_repair_installs_topology_and_rejects_cycles_and_excess_depth_on_attached_spines() {
    for cycle in [false, true] {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let source = std::thread::spawn(move || {
            let (peer, rx) = session(listener.accept().unwrap().0, 2, 4);
            let labels = Arc::new(FactoredLabel::try_from(Label::default()).unwrap());
            let mut terms = None;
            rx.recv_timeout(TIMEOUT)
                .unwrap()
                .handle(|p, r| {
                    let Request::Subscribe(q) = r else { panic!() };
                    let (lease, image) = subscription(p, &q, 2, &labels)?;
                    terms = Some(lease.clone());
                    Ok(Reply::Chained(lease, image, topology(0)))
                })
                .unwrap();
            let mut lease = terms.unwrap();
            for position in [2, 4] {
                lease.position = position;
                peer.heartbeat_chained(&lease, &topology(position))
                    .unwrap()
                    .acknowledged()
                    .unwrap();
                rx.recv_timeout(TIMEOUT)
                    .unwrap()
                    .handle(|_, r| {
                        let Request::Repair(gap) = r else { panic!() };
                        let mut t = topology(position);
                        t.max_upstream_hops = 1;
                        if position == 4 {
                            if cycle {
                                t.upstream_origins[0].space = [8; 32];
                            } else {
                                t.max_upstream_hops = 15;
                            }
                        }
                        Ok(Reply::ChainedRepair(
                            Delta {
                                lease: lease.clone(),
                                from: gap.after.mirror_position,
                                labels: labels.clone(),
                                edits: vec![],
                            },
                            t,
                        ))
                    })
                    .unwrap();
                if position == 2 {
                    rx.recv_timeout(TIMEOUT)
                        .unwrap()
                        .handle(|_, r| {
                            assert!(matches!(r, Request::Control(Control::PathUpdate(_))));
                            Ok(Reply::Topology(topology(2)))
                        })
                        .unwrap();
                }
            }
        });
        let (peer, rx) = session(socket, 4, 2);
        let mut mirror = subscribe(&peer, [2; 32], vec![A]);
        for position in [2, 4] {
            rx.recv_timeout(TIMEOUT)
                .unwrap()
                .handle(|p, r| {
                    let Request::Notice(notice) = r else { panic!() };
                    assert_eq!(
                        mirror.apply(p, notice, 10),
                        Err(PeerError::Unavailable(
                            commonfabric_core_exec::remote::Missing::Gap
                        ))
                    );
                    Ok(Reply::Ack)
                })
                .unwrap();
            let gap = mirror.projection().repair_request().unwrap();
            let repair = peer.repair(&gap).unwrap();
            if position == 2 {
                mirror.apply_repair(repair, 10).unwrap();
                assert_eq!(mirror.topology().max_upstream_hops, 1);
                assert_eq!(mirror.topology().upstream_origins, [origin(2)]);
                mirror.attach_path(&peer, vec![A, [8; 32]]).unwrap();
            } else {
                assert_eq!(
                    mirror.apply_repair(repair, 10),
                    Err(PeerError::TopologyError)
                );
                assert!(mirror.projection().repair_request().is_none());
            }
        }
        source.join().unwrap();
    }
}

#[test]
fn restored_source_accepts_the_consumers_longer_ancestor_cursor() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let source = std::thread::spawn(move || {
        let (peer, _rx) = session(listener.accept().unwrap().0, 2, 4);
        let root = tempfile::tempdir().unwrap();
        let db = Catalog::open(root.path(), false).unwrap();
        db.register_consumer(peer.remote().digest(), &watch())
            .unwrap();
        let mut backup = Store::open_in_memory().unwrap();
        backup
            .write(|w| {
                w.fork_generation(1)?;
                w.retain_occurrence(WATCH, &occurrence(1, 1, 0))
            })
            .unwrap();
        let wake = backup
            .read(|s| Ok(watch().reconcile(s, 1, 1, 0).unwrap()))
            .unwrap();
        peer.push_watch(&db, &wake).unwrap();
        db.source_watches(C).unwrap().pop().unwrap().1
    });
    let (peer, rx) = session(socket, 4, 2);
    let root = tempfile::tempdir().unwrap();
    let db = Catalog::open(root.path(), false).unwrap();
    let mut consumer = watch();
    consumer.acked_by_gen.insert(
        0,
        Ack {
            verified_through_batch: 9,
            last: Some((7, 1)),
        },
    );
    db.save_watch(peer.remote().digest(), &consumer).unwrap();
    rx.recv_timeout(TIMEOUT)
        .unwrap()
        .handle(|p, r| {
            let Request::Control(Control::RuleWake(wake)) = r else {
                panic!()
            };
            let ack = consumer
                .drain(&db, p.remote().digest(), wake, |events, _| {
                    assert_eq!(events, [occurrence(1, 1, 0)]);
                    Ok(())
                })
                .unwrap();
            Ok(Reply::RuleAck(ack))
        })
        .unwrap();
    assert_eq!(source.join().unwrap(), consumer);
    assert_eq!(consumer.acked_by_gen[&0].verified_through_batch, 9);
    assert_eq!(consumer.acked_by_gen[&1].last, Some((1, 0)));
}

#[test]
fn renewal_in_flight_during_a_push_commits_each_occurrence_once() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let source = std::thread::spawn(move || {
        let (peer, calls) = session(listener.accept().unwrap().0, 2, 4);
        let root = tempfile::tempdir().unwrap();
        let db = Catalog::open(root.path(), false).unwrap();
        db.register_consumer(peer.remote().digest(), &watch())
            .unwrap();
        let wake = RuleWake {
            cursor: watch(),
            events: vec![occurrence(0, 1, 0)],
            through: [(0, 1)].into(),
            revoked: false,
        };
        let renewal = calls.recv_timeout(TIMEOUT).unwrap();
        peer.push_watch(&db, &wake).unwrap();
        renewal
            .handle(|_, request| {
                assert!(matches!(request, Request::Control(Control::RuleWatch(_))));
                Ok(Reply::RuleWake(wake))
            })
            .unwrap();
        calls
            .recv_timeout(TIMEOUT)
            .unwrap()
            .handle(|_, request| {
                let Request::Control(Control::RuleWatch(cursor)) = request else {
                    panic!()
                };
                assert_eq!(cursor.acked_by_gen[&0].last, Some((1, 0)));
                Ok(Reply::RuleWake(RuleWake {
                    cursor,
                    events: vec![],
                    through: Default::default(),
                    revoked: false,
                }))
            })
            .unwrap();
    });
    let (peer, calls) = session(socket, 4, 2);
    let root = tempfile::tempdir().unwrap();
    let db = Catalog::open(root.path(), false).unwrap();
    db.save_watch(peer.remote().digest(), &watch()).unwrap();
    let count = std::sync::atomic::AtomicUsize::new(0);
    let record = || {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    };
    std::thread::scope(|scope| {
        scope.spawn(|| peer.renew_watches(&db, |_, _, _| record()).unwrap());
        calls
            .recv_timeout(TIMEOUT)
            .unwrap()
            .handle(|p, request| {
                let Request::Control(Control::RuleWake(wake)) = request else {
                    panic!()
                };
                let ack = watch()
                    .drain(&db, p.remote().digest(), wake, |_, _| record())
                    .unwrap();
                Ok(Reply::RuleAck(ack))
            })
            .unwrap();
    });
    source.join().unwrap();
    assert_eq!(count.into_inner(), 1);
}
