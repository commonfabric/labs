//! Authority checks against a revocation provider that waits.

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use commonfabric_core_identity::{
    Covered, Delegation, DelegationId, Kind, MlDsa65Did, ReadDelegation, ReadsFor, Role, Scope,
    Target,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::*;
use crate::interconnect::{SessionBinding, SessionDelegation};

const AUTHORITY: &str = "localhost";
const NONCE: Nonce = [3; 16];

fn key(seed: u8) -> SigningKey {
    SigningKey::from_seed(&[seed; 32])
}

fn deployment(revocations: Arc<dyn chain::Revocations>) -> Deployment {
    let config = SessionConfig {
        delegations: Some(chain::Policy {
            revocations,
            ..chain::Policy::local()
        }),
        ..Default::default()
    };
    Deployment::new(key(1), config).unwrap()
}

/// Key 2 lets key 3 represent it on `host`.
fn delegation(host: &Deployment) -> Delegation {
    let start = now() - 1000;
    let signer = key(3).did().clone();
    Delegation::issue(
        &key(2),
        signer,
        Some(host.key.did().clone()),
        Kind::Represents,
        Scope::ALL,
        start,
        Some(start + 600_000),
    )
    .unwrap()
}

/// Opens a session of key 3, which represents key 2.
fn open(host: &Deployment) -> Option<(Lease, Nonce)> {
    let (lease, welcome) = answer(host, None).ok()?;
    let Control::Welcome { renewal_nonce, .. } = welcome else {
        panic!("expected a welcome")
    };
    Some((lease, renewal_nonce))
}

/// As [`open`], with the server's whole answer.
fn answer(
    host: &Deployment,
    read: Option<&ReadDelegation>,
) -> Result<(Lease, Control), Box<Control>> {
    let link = delegation(host);
    let challenge = open_bytes(&NONCE, host.key.did().as_str(), AUTHORITY);
    let mut keys = vec![link.issuer_key.to_vec()];
    let reads_for = read.map(|grant| {
        keys.push(grant.issuer_key.to_vec());
        grant.encode_detached().unwrap()
    });
    let message = Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce: [4; 16],
        keys,
        signing_key: key(3).public_key().to_vec(),
        signature: key(3).try_sign1(&challenge).unwrap(),
        chain: vec![link.encode_detached().unwrap()],
        scope: None,
        client: None,
    };
    host.open(
        &NONCE,
        AUTHORITY,
        message,
        reads_for.as_deref(),
        &mut Default::default(),
    )
}

/// Admits the same session through a router.
fn admit(host: &Deployment) -> Option<Lease> {
    let binding = SessionBinding {
        slot: 0,
        anchor: [5; 32],
        render_validity_ms: 60_000,
        public_key: Box::new(*key(3).public_key()),
    };
    let delegation = SessionDelegation {
        chain: vec![delegation(host).encode().unwrap()],
        ..Default::default()
    };
    host.admit_routed(
        PrincipalId(key(2).did().digest()),
        Some(&binding),
        true,
        Some(&delegation),
        &ClientKind::Row,
        AUTHORITY,
        None,
        Some(host.key.did()),
        true,
    )
    .ok()
}

/// Answers from `revoked`. An armed provider first reads its answer, then
/// reports that it has and waits, so that the answer can go stale.
#[derive(Default)]
struct Parked {
    revoked: AtomicBool,
    gate: Mutex<Option<Gate>>,
}

struct Gate {
    /// The checks to answer without waiting.
    skip: usize,
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

impl chain::Revocations for Parked {
    fn revoked(&self, _: &MlDsa65Did, _: DelegationId, _: &MlDsa65Did) -> Option<bool> {
        let answer = self.revoked.load(Ordering::SeqCst);
        let gate = {
            let mut gate = self.gate.lock().unwrap();
            match gate.as_mut() {
                Some(Gate { skip: 0, .. }) => gate.take(),
                Some(gate) => {
                    gate.skip -= 1;
                    None
                }
                None => None,
            }
        };
        if let Some(gate) = gate {
            gate.entered.send(()).unwrap();
            // A test that fails while this waits drops the other end.
            let _ = gate.release.recv();
        }
        Some(answer)
    }

    fn record(&self, _: &MlDsa65Did, _: &Target) -> HostResult<()> {
        self.revoked.store(true, Ordering::SeqCst);
        Ok(())
    }
}

/// Runs `check` on another thread, and `during` while the provider holds the
/// answer to the check numbered `skip`. The registry has to be free then.
fn parked<T: Send>(
    provider: &Parked,
    sessions: &Sessions,
    skip: usize,
    check: impl FnOnce() -> T + Send,
    during: impl FnOnce(),
) -> T {
    let (entered, waiting) = mpsc::channel();
    let (go, release) = mpsc::channel();
    *provider.gate.lock().unwrap() = Some(Gate {
        skip,
        entered,
        release,
    });
    thread::scope(|scope| {
        let check = scope.spawn(check);
        waiting.recv().expect("the check asks the provider");
        let free = sessions.0.try_lock().is_ok();
        if free {
            during();
        }
        // The scope joins the check, so release it even to fail.
        go.send(()).unwrap();
        let result = check.join().unwrap();
        assert!(free, "the registry is locked while the provider waits");
        result
    })
}

type Check = fn(&mut Lease, Nonce) -> bool;

const CHECKS: [(&str, Check); 4] = [
    ("live", |lease, _| lease.live().is_ok()),
    ("verified", |lease, _| lease.verified().is_some()),
    ("principal", |lease, _| {
        lease.sessions.principal(&lease.token).is_some()
    }),
    ("renew", |lease, nonce| {
        let signature = key(3).try_sign_cose(&renew_bytes(&nonce)).unwrap();
        lease.renew(&signature, 60_000).is_ok()
    }),
];

#[tokio::test]
async fn a_waiting_revocation_check_leaves_the_registry_free() {
    let provider = Arc::new(Parked::default());
    let host = deployment(provider.clone());
    let sessions = &host.sessions;
    for (name, check) in CHECKS {
        let (mut lease, nonce) = open(&host).unwrap();
        let live = parked(&provider, sessions, 0, || check(&mut lease, nonce), || {});
        assert!(live, "{name} refused a live session");
    }

    let (lease, _) = open(&host).unwrap();
    parked(
        &provider,
        sessions,
        0,
        || sessions.refresh_authority(),
        || {},
    );
    assert_eq!(lease.live(), Ok(()));
    drop(lease);

    // Each path checks the chain, then checks again once it has registered.
    let runtime = tokio::runtime::Handle::current();
    for skip in [0, 1] {
        for admission in [|host: &_| open(host).map(|(lease, _)| lease), admit] {
            let enter = || {
                let _runtime = runtime.enter();
                admission(&host)
            };
            let lease = parked(&provider, sessions, skip, enter, || {}).unwrap();
            assert_eq!(lease.live(), Ok(()));
        }
    }
    assert_eq!(sessions.active(), 0);
}

#[tokio::test]
async fn a_revocation_during_a_check_ends_the_session() {
    let provider = Arc::new(Parked::default());
    let host = deployment(provider.clone());
    let sessions = &host.sessions;
    let revoke = || {
        provider.revoked.store(true, Ordering::SeqCst);
        sessions.refresh_authority();
    };
    for (name, check) in CHECKS {
        provider.revoked.store(false, Ordering::SeqCst);
        let (mut lease, nonce) = open(&host).unwrap();
        let live = parked(&provider, sessions, 0, || check(&mut lease, nonce), revoke);
        assert!(!live, "{name} accepted a revoked session");
        assert_eq!(*lease.ended.borrow(), Some(Closing::Authority));
        assert_eq!(lease.live(), Err(Closing::Authority));
        assert_eq!(sessions.active(), 0);
    }

    let runtime = tokio::runtime::Handle::current();
    for admission in [|host: &_| open(host).map(|(lease, _)| lease), admit] {
        let enter = || {
            let _runtime = runtime.enter();
            admission(&host)
        };
        // The refresh runs before the session registers and cannot evict it.
        provider.revoked.store(false, Ordering::SeqCst);
        assert!(parked(&provider, sessions, 0, enter, revoke).is_none());
        assert_eq!(sessions.active(), 0);

        // The refresh evicts the session that has just registered.
        provider.revoked.store(false, Ordering::SeqCst);
        let lease = parked(&provider, sessions, 1, enter, revoke).unwrap();
        assert_eq!(*lease.ended.borrow(), Some(Closing::Authority));
        assert_eq!(lease.live(), Err(Closing::Authority));
        assert_eq!(sessions.active(), 0);
    }
}

#[tokio::test]
async fn a_session_keeps_the_first_reason_it_ended_for() {
    let provider = Arc::new(Parked::default());
    let host = deployment(provider.clone());
    let (lease, _) = open(&host).unwrap();
    let features = Features {
        requires: vec!["unknown".into()],
        ..Default::default()
    };
    let end = || {
        host.sessions.set_features(features.clone());
        provider.revoked.store(true, Ordering::SeqCst);
    };
    let live = parked(&provider, &host.sessions, 0, || lease.live(), end);
    assert_eq!(live, Err(Closing::Features));
    assert_eq!(lease.live(), Err(Closing::Features));

    provider.revoked.store(false, Ordering::SeqCst);
    host.sessions.set_features(Features::default());
    let (lease, _) = open(&host).unwrap();
    provider.revoked.store(true, Ordering::SeqCst);
    assert_eq!(lease.live(), Err(Closing::Authority));
    host.sessions.set_features(features);
    assert_eq!(lease.live(), Err(Closing::Authority));
}

/// The first checks can succeed before the issuer's records become unreadable.
struct Closed {
    home: bool,
    first: AtomicBool,
}

impl chain::Revocations for Closed {
    fn revoked(&self, _: &MlDsa65Did, _: DelegationId, _: &MlDsa65Did) -> Option<bool> {
        self.first.swap(false, Ordering::SeqCst).then_some(false)
    }

    fn has_home(&self, _: &MlDsa65Did) -> bool {
        self.home
    }

    fn record(&self, _: &MlDsa65Did, _: &Target) -> HostResult<()> {
        unreachable!()
    }
}

/// A missing Home needs enrollment. A client waits for a registered Home
/// even when only the read grant or the last check before welcome needs it.
#[tokio::test]
async fn a_closed_home_refuses_a_session_in_another_way_than_a_missing_one() {
    for (home, first, read, expected) in [
        (false, false, false, Refused::Authentication),
        (true, false, false, Refused::Unavailable),
        (true, true, false, Refused::Unavailable),
        (true, true, true, Refused::Unavailable),
    ] {
        let host = deployment(Arc::new(Closed {
            home,
            first: AtomicBool::new(first),
        }));
        let start = now() - 1000;
        let grant = read.then(|| {
            ReadDelegation::issue(
                &key(4),
                key(2).did().clone(),
                Some(host.key.did().clone()),
                ReadsFor,
                Scope {
                    role: Role::Reader,
                    verbs: Covered::Only(vec![]),
                    further: false,
                    ..Scope::ALL
                },
                start,
                Some(start + 600_000),
            )
            .unwrap()
        });
        let Err(refusal) = answer(&host, grant.as_ref()) else {
            panic!("expected a refusal")
        };
        let Control::Refused {
            reason,
            retry_after_ms,
            ..
        } = *refusal
        else {
            panic!("expected a refusal")
        };
        assert_eq!(reason, expected);
        assert_eq!(retry_after_ms, home.then_some(1000));
    }
}

/// Asks a server over the caller's own runtime, as a database client does.
struct Remote(SocketAddr);

impl chain::Revocations for Remote {
    fn revoked(&self, _: &MlDsa65Did, _: DelegationId, _: &MlDsa65Did) -> Option<bool> {
        tokio::task::block_in_place(|| {
            tokio::runtime::Handle::current().block_on(async {
                let mut server = tokio::net::TcpStream::connect(self.0).await.ok()?;
                server.write_all(&[1]).await.ok()?;
                Some(server.read_u8().await.ok()? != 0)
            })
        })
    }

    fn record(&self, _: &MlDsa65Did, _: &Target) -> HostResult<()> {
        unreachable!()
    }
}

/// Answers each question after a delay, on threads outside any runtime.
fn remote() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            thread::spawn(move || {
                let mut question = [0];
                if stream.read_exact(&mut question).is_ok() {
                    thread::sleep(Duration::from_millis(2));
                    let _ = stream.write_all(&[0]);
                }
            });
        }
    });
    address
}

#[test]
fn concurrent_remote_checks_do_not_stall_the_runtime() {
    // The longest wait for a timer that fires every few milliseconds. A
    // stalled runtime never fires it again, so a loaded machine has room.
    const STALLED: Duration = Duration::from_secs(10);
    const SESSIONS: usize = 8;
    const CHECKS_EACH: usize = 50;
    enum Event {
        Tick,
        Finished,
    }

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = deployment(Arc::new(Remote(remote())));
    let leases: Vec<_> = {
        let _runtime = runtime.enter();
        (0..SESSIONS).map(|_| open(&host).unwrap().0).collect()
    };
    let (events, watch) = mpsc::channel();
    let ticks = events.clone();
    runtime.spawn(async move {
        let mut timer = tokio::time::interval(Duration::from_millis(5));
        while ticks.send(Event::Tick).is_ok() {
            timer.tick().await;
        }
    });
    for lease in leases {
        let events = events.clone();
        runtime.spawn(async move {
            for _ in 0..CHECKS_EACH {
                assert_eq!(lease.live(), Ok(()));
                tokio::task::yield_now().await;
            }
            events.send(Event::Finished).unwrap();
        });
    }

    let mut finished = 0;
    let mut stalled = false;
    while finished < SESSIONS && !stalled {
        match watch.recv_timeout(STALLED) {
            Ok(Event::Tick) => {}
            Ok(Event::Finished) => finished += 1,
            Err(_) => stalled = true,
        }
    }
    // Dropping a stalled runtime would wait for its workers.
    runtime.shutdown_background();
    assert!(!stalled, "the timer stopped with {finished} sessions done");
}
