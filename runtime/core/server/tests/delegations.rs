//! Live principal-only sockets and the row-specific checks for scoped hosts.

#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::{Core, session::*};
use commonfabric_core_exec::roles::{Role, SpaceRoles};
use commonfabric_core_identity::{
    Covered, Delegation, DelegationId, Kind, MlDsa65Did, Revocation, Role as Ceiling, Scope,
    SigningKey, Target,
};
use commonfabric_core_ir::plan::executable_hash;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_protocol::cose;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL},
    http::serve_directory,
    lifecycle::{SessionConfig, Sessions, chain::*, open_bytes, renew_bytes, verify_welcome},
    protocol::{ReasonClass, ServerMessage},
};
use commonfabric_core_store::{
    binding::Store,
    events::{Admission, EventAdmission, EventOutcome, EventTarget, PrincipalId},
};
use futures_util::{SinkExt, StreamExt};
use socket::{Socket, get_with_bearer, hex, key};
use std::{
    collections::BTreeSet,
    fs,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

#[derive(Default)]
struct Records(Mutex<BTreeSet<(MlDsa65Did, Target)>>);

impl Revocations for Records {
    fn revoked(
        &self,
        issuer: &MlDsa65Did,
        id: DelegationId,
        delegate: &MlDsa65Did,
    ) -> Option<bool> {
        let records = self.0.lock().ok()?;
        Some(
            records.contains(&(issuer.clone(), Target::Id(id)))
                || records.contains(&(issuer.clone(), Target::Delegate(delegate.clone()))),
        )
    }
    fn record(&self, issuer: &MlDsa65Did, target: &Target) -> HostResult<()> {
        self.0
            .lock()
            .unwrap()
            .insert((issuer.clone(), target.clone()));
        Ok(())
    }
}

fn policy() -> Policy {
    Policy {
        represents_ms: 120_000,
        reads_for_ms: 120_000,
        acts_for_ms: 60_000,
        revocations: Arc::new(Records::default()),
    }
}

fn did(n: u8) -> MlDsa65Did {
    key(n).did().clone()
}
fn id(n: u8) -> PrincipalId {
    PrincipalId(did(n).digest())
}

fn issue(a: u8, b: u8, kind: Kind, scope: Scope, start: u64, end: Option<u64>) -> Delegation {
    Delegation::issue(
        &key(a),
        did(b),
        end.is_some().then(|| did(99)),
        kind,
        scope,
        start,
        end,
    )
    .unwrap()
}

fn open(signer: u8, links: &[Delegation], scope: Option<Scope>, challenge: &[u8]) -> Open {
    Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce: [7; 16],
        keys: links
            .iter()
            .map(|link| link.issuer_key.to_vec())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect(),
        signing_key: key(signer).public_key().to_vec(),
        signature: key(signer).try_sign1(challenge).unwrap(),
        chain: links
            .iter()
            .map(|link| link.encode_detached().unwrap())
            .collect(),
        scope: scope.map(|s| s.encode().unwrap()),
        client: None,
    }
}

fn event() -> Event<'static> {
    Event {
        lineage: [4; 32],
        export: "edit",
        requires: Role::Writer,
        reviewed: false,
        evidence: None,
    }
}

#[test]
fn t_ident_2_checks_link_caps_keys_time_and_open_proofs() {
    let policy = policy();
    let valid = issue(1, 2, Kind::Represents, Scope::ALL, 10, Some(120010));
    let mut request = open(2, std::slice::from_ref(&valid), None, b"nonce");
    let refused = |m: &Open, time| {
        assert!(matches!(
            verify_open(&key(99), m, b"nonce", Some(&policy), time),
            Err(Refused::Authentication)
        ))
    };
    assert!(verify_open(&key(99), &request, b"nonce", None, 10).is_err());
    assert!(verify_open(&key(99), &request, b"nonce", Some(&policy), 10).is_ok());
    refused(&request, 9);
    refused(&request, 120010);
    for (kind, cap) in [
        (Kind::Represents, policy.represents_ms),
        (Kind::ActsFor, policy.acts_for_ms),
    ] {
        let at_limit = issue(1, 2, kind, Scope::ALL, 10, Some(10 + cap));
        let over = issue(1, 2, kind, Scope::ALL, 10, Some(11 + cap));
        let exact = open(2, &[at_limit], None, b"nonce");
        assert!(verify_open(&key(99), &exact, b"nonce", Some(&policy), 10).is_ok());
        refused(&open(2, &[over], None, b"nonce"), 10);
    }
    let control = issue(1, 2, Kind::Represents, Scope::ALL, 10, None);
    let session = verify_open(
        &key(99),
        &open(2, &[control], None, b"nonce"),
        b"nonce",
        Some(&policy),
        120011,
    )
    .unwrap();
    assert_eq!(session.principal(), &did(1));
    let other = issue(1, 3, Kind::Represents, Scope::ALL, 10, Some(100));
    refused(&open(2, &[other], None, b"nonce"), 10);
    let mut bad = request.clone();
    bad.chain[0][20] ^= 1;
    refused(&bad, 10);
    request.scope = Some(vec![1]);
    refused(&request, 10);
    request.scope = None;
    for size in [64, 5325, 5261, 3309] {
        request.signature = vec![0; size];
        refused(&request, 10);
    }
}

/// T-IDENT-18. Every delegation that `open` presents names the server it is
/// presented to. A control statement names none.
#[test]
fn t_ident_18_a_session_takes_only_delegations_for_its_server() {
    let policy = policy();
    let on = |server: Option<u8>, a: u8, b: u8, end| {
        Delegation::issue(
            &key(a),
            did(b),
            server.map(did),
            Kind::Represents,
            Scope::ALL,
            10,
            end,
        )
        .unwrap()
    };
    let accepts = |server: u8, links: &[Delegation]| {
        let signer = [2, 3, 4]
            .into_iter()
            .find(|n| links.last().unwrap().delegate == did(*n))
            .unwrap();
        let request = open(signer, links, None, b"nonce");
        verify_open(&key(server), &request, b"nonce", Some(&policy), 20).is_ok()
    };
    let end = Some(1000);
    let first = on(Some(99), 1, 2, end);
    assert!(accepts(99, std::slice::from_ref(&first)));
    assert!(!accepts(98, std::slice::from_ref(&first)));

    // The delegate issues a delegation of its own that names another server.
    let onward = on(Some(98), 2, 3, end);
    for server in [98, 99] {
        assert!(!accepts(server, &[first.clone(), onward.clone()]));
    }
    assert!(accepts(99, &[first.clone(), on(Some(99), 2, 3, end)]));

    // A control statement holds on both. The link after it holds on one.
    let control = on(None, 1, 2, None);
    let device = on(Some(99), 2, 3, end);
    assert!(accepts(98, std::slice::from_ref(&control)));
    assert!(accepts(99, &[control.clone(), device.clone()]));
    assert!(!accepts(98, &[control, device]));

    // The issuer signed a statement that expires and names no server.
    let mut unbound = first;
    unbound.server = None;
    unbound.signature = key(1)
        .try_sign_cose(&unbound.signing_bytes().unwrap())
        .unwrap()
        .to_vec();
    unbound.verify(20).unwrap();
    assert!(!accepts(99, &[unbound]));
}

/// Reads the fixture that the row client's session test reads.
#[test]
fn t_conn_4_open_carries_the_key_and_the_signature_in_separate_fields() {
    let v: serde_json::Value =
        serde_json::from_str(include_str!("../../abi/vectors/open.json")).unwrap();
    let text = |name: &str| v[name].as_str().unwrap();
    let bytes = |hex: &serde_json::Value| ::hex::decode(hex.as_str().unwrap()).unwrap();
    let open = |hex: &serde_json::Value| match Control::decode(&bytes(hex)) {
        Some(Control::Open(open)) => open,
        _ => panic!("Expected open"),
    };
    let nonce = bytes(&v["nonce"]).try_into().unwrap();
    let challenge = open_bytes(&nonce, text("identity"), text("authority"));
    let signer = SigningKey::from_seed(&bytes(&v["seed"]).try_into().unwrap());

    let valid = open(&v["valid"]);
    let signature = signer
        .try_sign_deterministic(&cose::to_be_signed(&challenge))
        .unwrap();
    assert_eq!(valid.signing_key, signer.public_key());
    assert_eq!(valid.signature, cose::sign1(&signature));
    assert_eq!(
        Control::Open(valid.clone()).encode().unwrap(),
        bytes(&v["valid"])
    );
    let session = verify_open(&key(99), &valid, &challenge, None, 0).unwrap();
    assert_eq!(session.principal().as_str(), text("signer"));

    for case in v["refused"].as_array().unwrap() {
        let name = &case["name"];
        let decodes = case["decodes"].as_bool().unwrap();
        match Control::decode(&bytes(&case["hex"])) {
            Some(Control::Open(m)) => {
                assert!(decodes, "{name}");
                assert!(
                    verify_open(&key(99), &m, &challenge, None, 0).is_err(),
                    "{name}"
                );
            }
            None => assert!(!decodes, "{name}"),
            _ => panic!("Expected open"),
        }
    }
    let mut short = valid.clone();
    short.signing_key.pop();
    assert!(verify_open(&key(99), &short, &challenge, None, 0).is_err());
    let mut long = valid.clone();
    long.signature.push(0);
    assert!(verify_open(&key(99), &long, &challenge, None, 0).is_err());

    let policy = policy();
    let time = v["time"].as_u64().unwrap();
    let person = SigningKey::from_seed(&bytes(&v["principalSeed"]).try_into().unwrap());
    let delegated = open(&v["delegated"]);
    assert_eq!(delegated.keys, [person.public_key().to_vec()]);
    // Two keys of other sizes that add up to two keys do not encode.
    let mut uneven = delegated.clone();
    uneven.keys = vec![vec![0; 1951], vec![1; 1953]];
    assert!(Control::Open(uneven).encode().is_none());
    // The delegation names the server that sent the challenge.
    let host = key(3);
    assert_eq!(host.did().as_str(), text("identity"));
    let session = verify_open(&host, &delegated, &challenge, Some(&policy), time).unwrap();
    assert!(verify_open(&key(99), &delegated, &challenge, Some(&policy), time).is_err());
    assert_eq!(session.principal(), person.did());
    assert_eq!(session.principal().as_str(), text("principal"));
    for name in ["missingKey", "unknownKey"] {
        let refused = open(&v[name]);
        assert!(
            verify_open(&host, &refused, &challenge, Some(&policy), time).is_err(),
            "{name}"
        );
    }
}

#[test]
fn t_conn_14_a_connection_presents_each_key_once() {
    let policy = policy();
    let link = issue(1, 2, Kind::Represents, Scope::ALL, 10, Some(120010));
    let first = open(2, std::slice::from_ref(&link), None, b"nonce");
    let mut further = first.clone();
    further.signing_key = commonfabric_core_identity::key_thumbprint(key(2).public_key()).to_vec();
    further.keys.clear();
    let verify = |m: &Open, keys: &mut Keys| {
        verify_further_open(&key(99), m, keys, b"nonce", Some(&policy), 10)
    };

    let mut keys = Keys::default();
    assert!(verify(&further, &mut keys).is_err());
    let mut forged = first.clone();
    *forged.signature.last_mut().unwrap() ^= 1;
    assert!(verify(&forged, &mut keys).is_err());
    assert!(verify(&further, &mut keys).is_err());

    assert_eq!(verify(&first, &mut keys).unwrap().principal(), &did(1));
    assert_eq!(verify(&further, &mut keys).unwrap().principal(), &did(1));
    assert_eq!(verify(&first, &mut keys).unwrap().principal(), &did(1));
    assert!(verify(&further, &mut Keys::default()).is_err());
}

#[test]
fn t_ident_3_and_13_gesture_is_bound_to_the_authenticated_device() {
    let link = issue(1, 2, Kind::Represents, Scope::ALL, 0, Some(500));
    let session = verify_open(
        &key(99),
        &open(2, &[link], None, b"c"),
        b"c",
        Some(&policy()),
        1,
    )
    .unwrap();
    let review = |key: &[u8], signature: &[u8]| {
        session.event(
            1,
            &did(8),
            &home(id(1)),
            &Event {
                reviewed: true,
                evidence: Some(Gesture {
                    payload: b"review",
                    key,
                    signature,
                }),
                ..event()
            },
        )
    };
    let signed = |n: u8| key(n).try_sign_cose(b"review").unwrap();
    assert_eq!(review(key(2).public_key(), &signed(2)), Ok(None));
    assert_eq!(
        review(key(1).public_key(), &signed(1)),
        Err(ReasonClass::Evidence)
    );
    // The session's key beside another key's signature, and the reverse.
    assert_eq!(
        review(key(2).public_key(), &signed(1)),
        Err(ReasonClass::Evidence)
    );
    assert_eq!(
        review(key(1).public_key(), &signed(2)),
        Err(ReasonClass::Evidence)
    );
    assert_eq!(review(&[0; 64], &signed(2)), Err(ReasonClass::Evidence));
    assert_eq!(
        review(key(2).public_key(), &[0; 64]),
        Err(ReasonClass::Evidence)
    );
}

#[test]
fn t_ident_4_agent_uses_only_issuer_membership_partition_and_read_ceiling() {
    let space = did(8);
    let scope = Scope {
        spaces: Covered::Only(vec![space.clone()]),
        verbs: Covered::Only(vec![(event().lineage, "edit".into())]),
        role: Ceiling::Writer,
        reads: Some(vec![did(1)]),
        further: false,
    };
    let link = issue(1, 2, Kind::ActsFor, scope, 0, Some(500));
    let delegation = link.id;
    let session = verify_open(
        &key(99),
        &open(2, &[link], None, b"c"),
        b"c",
        Some(&policy()),
        1,
    )
    .unwrap();
    assert_eq!(session.principal(), &did(2));
    assert_ne!(session.principal(), &did(1));
    assert_eq!(session.access_principal(), id(1));
    let private = |n| Label {
        confidentiality: vec![vec![Atom::User(did(n).to_string())]],
        ..Default::default()
    };
    let members = roles(id(2), Some(id(1)));
    let read = |space: &MlDsa65Did, label: &Label| {
        session
            .read(1, space, &members, label, |actor, _| actor == id(1))
            .unwrap()
    };
    assert!(read(&space, &private(1)));
    assert!(!read(&space, &private(2)));
    assert!(!read(&did(9), &Label::default()));
    assert!(
        !session
            .read(1, &space, &members, &Label::default(), |_, _| false)
            .unwrap()
    );
    assert_eq!(
        session.event(1, &space, &members, &event()),
        Ok(Some(Provenance {
            issuer: id(1),
            delegations: vec![delegation]
        }))
    );
    assert_eq!(
        session.event(1, &did(9), &members, &event()),
        Err(ReasonClass::NotFound)
    );
    assert_eq!(
        session.event(1, &space, &home(id(2)), &event()),
        Err(ReasonClass::NotFound)
    );
    let owners = Event {
        requires: Role::Owner,
        ..event()
    };
    assert_eq!(
        session.event(1, &space, &members, &owners),
        Err(ReasonClass::Role(Role::Owner))
    );
    for denied in [
        Event {
            export: "other",
            ..event()
        },
        Event {
            lineage: [0; 32],
            ..event()
        },
    ] {
        assert_eq!(
            session.event(1, &space, &members, &denied),
            Err(ReasonClass::SCOPE)
        );
    }
}

#[test]
fn t_ident_5_no_reviewed_action_even_for_an_owner() {
    let link = issue(1, 2, Kind::ActsFor, Scope::ALL, 0, Some(500));
    let session = verify_open(
        &key(99),
        &open(2, &[link], None, b"c"),
        b"c",
        Some(&policy()),
        1,
    )
    .unwrap();
    let members = home(id(1));
    let copier = key(1);
    let copied = copier.try_sign_cose(b"review").unwrap();
    let action = |e| session.event(1, &did(8), &members, &e);
    assert_eq!(
        action(Event {
            evidence: Some(Gesture {
                payload: b"review",
                key: copier.public_key(),
                signature: &copied,
            }),
            ..event()
        }),
        Err(ReasonClass::Evidence)
    );
    for export in ["grant", "delete", "invite"] {
        assert_eq!(
            action(Event {
                export,
                reviewed: true,
                ..event()
            }),
            Err(ReasonClass::Evidence)
        );
    }
    assert!(
        action(Event {
            export: "save",
            requires: Role::Owner,
            ..event()
        })
        .is_ok()
    );
}

#[test]
fn t_ident_7_and_8_profile_isolation_and_stated_scope() {
    let control = issue(3, 1, Kind::Represents, Scope::ALL, 0, None);
    let device = issue(1, 2, Kind::Represents, Scope::ALL, 0, Some(500));
    let request = open(2, &[control, device], None, b"c");
    let profile = verify_open(&key(99), &request, b"c", Some(&policy()), 1).unwrap();
    assert_eq!(profile.principal(), &did(3));
    assert_eq!(profile.access_principal(), id(3));
    let visible = |session: &Verified, n| {
        session
            .read(1, &did(n), &home(id(n)), &Label::default(), |_, _| true)
            .unwrap()
    };
    assert!(!visible(&profile, 1));
    assert!(visible(&profile, 3));
    let scope = Scope {
        role: Ceiling::Reader,
        reads: Some(vec![]),
        ..Scope::ALL
    };
    let person = verify_open(&key(99), &open(1, &[], Some(scope), b"c"), b"c", None, 1).unwrap();
    // The home's only reader is its owner, which this bound does not name.
    assert!(!visible(&person, 1));
    assert!(!visible(&person, 3));
    let own = Scope {
        role: Ceiling::Reader,
        reads: Some(vec![did(1)]),
        ..Scope::ALL
    };
    let own = verify_open(&key(99), &open(1, &[], Some(own), b"c"), b"c", None, 1).unwrap();
    assert!(visible(&own, 1));
    let home = home(id(1));
    let secret = Label {
        confidentiality: vec![vec![Atom::User(did(1).to_string())]],
        ..Default::default()
    };
    assert!(
        !person
            .read(1, &did(1), &home, &secret, |_, _| true)
            .unwrap()
    );
    assert_eq!(
        person.event(1, &did(1), &home, &event()),
        Err(ReasonClass::SCOPE)
    );
}

#[test]
fn t_ident_6_and_12_event_time_and_commit_order() {
    let members = home(id(1));
    for revoke_first in [true, false] {
        let policy = policy();
        let link = issue(1, 2, Kind::Represents, Scope::ALL, 10, Some(100));
        let target = Target::Id(link.id);
        let m = open(2, &[link], None, b"c");
        let session = verify_open(&key(99), &m, b"c", Some(&policy), 10).unwrap();
        let check = |time| session.event(time, &did(8), &members, &event());
        assert_eq!(check(10), Ok(None));
        assert_eq!(check(100), Err(ReasonClass::ENDED));
        assert_eq!(session.live(100), Err(Closing::Authority));
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("events.sqlite")).unwrap();
        let mut journal = EventAdmission::open(store, Default::default(), 0, |_| Ok(())).unwrap();
        let submit = |journal: &mut EventAdmission<'_>, handler| {
            journal
                .admit(
                    session.access_principal(),
                    EventTarget {
                        instance: [8; 32],
                        handler,
                        owning_row: None,
                    },
                    Some(vec![42]),
                    10,
                    10,
                )
                .unwrap()
        };
        let mut batch = Vec::new();
        for handler in if revoke_first { [0, 1] } else { [1, 0] } {
            let Admission::New(entry) = submit(&mut journal, handler) else {
                panic!()
            };
            batch.push(entry);
        }
        let record = Revocation::sign(&key(1), did(1), target).unwrap();
        record.verify(&[], 10, |_| false).unwrap();
        let outcomes: Vec<_> = batch
            .iter()
            .map(|entry| {
                let outcome: &[u8] = if entry.target().handler == 0 {
                    policy
                        .revocations
                        .record(&record.issuer, &record.target)
                        .unwrap();
                    b"revoked"
                } else {
                    match check(10) {
                        Ok(None) => b"committed",
                        Err(ReasonClass::ENDED) => b"ended",
                        other => panic!("Unexpected result {other:?}"),
                    }
                };
                EventOutcome {
                    event: entry,
                    outcome,
                }
            })
            .collect();
        journal.write_batch(1, &outcomes, |_| Ok(())).unwrap();
        journal.clear_completed_retries();
        let Admission::Redelivery { outcome, .. } = submit(&mut journal, 1) else {
            panic!()
        };
        let expected: &[u8] = if revoke_first { b"ended" } else { b"committed" };
        assert_eq!(outcome, expected);
        assert_eq!(check(11), Err(ReasonClass::ENDED));
        assert!(verify_open(&key(99), &m, b"c", Some(&policy), 11).is_err());
    }
}

struct Server {
    addr: SocketAddr,
    sessions: Sessions,
    stop: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
    dir: tempfile::TempDir,
}

impl Server {
    async fn start(policy: Policy, dir: tempfile::TempDir) -> Self {
        let public = dir.path().join("public");
        fs::create_dir_all(&public).unwrap();
        installed::root(dir.path(), 1, &key(1), &fixture::fixture());
        installed::writer(dir.path(), 1, 3);
        let auth = Auth::new(
            key(99),
            SessionConfig {
                delegations: Some(policy),
                ..Default::default()
            },
        )
        .unwrap();
        let sessions = auth.sessions();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            auth,
            dir.path().join("spaces"),
            Default::default(),
            commonfabric_core_server::compile::CompileConfig {
                mode: commonfabric_core_server::compile::CompileMode::InProcess,
                ..Default::default()
            },
            async {
                let _ = done.await;
            },
        ));
        Self {
            addr,
            sessions,
            stop,
            task,
            dir,
        }
    }

    async fn shutdown(self) -> tempfile::TempDir {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
        self.dir
    }

    async fn connect(
        &self,
        signer: u8,
        links: &[Delegation],
        scope: Option<Scope>,
    ) -> (Socket, Control) {
        let mut request = format!("ws://{}/ws", self.addr)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        let (inner, _) = connect_async(request).await.unwrap();
        let mut socket = Socket {
            inner,
            instance: [0; 32],
        };
        let Control::Challenge {
            nonce, identity, ..
        } = receive(&mut socket).await
        else {
            panic!()
        };
        let mut m = open(
            signer,
            links,
            scope,
            &open_bytes(&nonce, &identity, &self.addr.to_string()),
        );
        m.understands.push("parts".into());
        m.kind = ClientKind::Engine(commonfabric_core_abi::session::CoreSupport {
            formats: vec![1],
            profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
        });
        send(&mut socket, Control::Open(m)).await;
        let reply = receive(&mut socket).await;
        if let Control::Welcome {
            principal,
            server_key,
            server_signature,
            ..
        } = &reply
        {
            verify_welcome(
                &identity,
                &[7; 16],
                principal,
                server_key.as_deref().unwrap(),
                server_signature,
            )
            .unwrap();
        }
        (socket, reply)
    }

    async fn subscribe(&self, s: Socket, token: &[u8; 32]) -> (Socket, Vec<u8>) {
        let (status, bytes) = get_with_bearer(
            self.addr,
            &format!("{}/api/bootstrap", installed::prefix(1)),
            Some(&hex(token)),
        )
        .await;
        assert_eq!(status, 200);
        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let instance = hex::decode(body["instances"][0]["instanceId"].as_str().unwrap()).unwrap();
        let (s, mut first) = socket::subscription(
            s,
            installed::id(1).to_vec(),
            instance,
            false,
            fixture::VIEW.0,
        )
        .await;
        // The public session identifier is freshly random for engine connections;
        // C.6 plan-free Row deliveries use the deterministic 73-byte header.
        if first.dictionaries.identifiers.len() != 73 {
            let ids = &mut first.dictionaries.identifiers;
            bind_first_session(ids, &[0; 32]).unwrap();
            // Two authenticated reads can fall on opposite sides of a clock tick.
            let units = u32::from_le_bytes(ids[36..40].try_into().unwrap()) as usize;
            let clock = 40 + 2 * units + 118 + 16;
            ids[clock..clock + 8].fill(0);
        }
        (s, ServerMessage::First(first).encode().unwrap())
    }
}

async fn receive(socket: &mut Socket) -> Control {
    let Message::Binary(bytes) = socket.next().await.unwrap().unwrap() else {
        panic!()
    };
    Control::decode(&bytes).unwrap()
}

async fn send(socket: &mut Socket, m: Control) {
    socket
        .send(Message::Binary(m.encode().unwrap().into()))
        .await
        .unwrap();
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
}

async fn compare_deliveries(signer: u8, links: &[Delegation], expected: u8) {
    let server = Server::start(policy(), tempfile::tempdir().unwrap()).await;
    let (
        root,
        Control::Welcome {
            token: root_token, ..
        },
    ) = server.connect(expected, &[], None).await
    else {
        panic!()
    };
    let (
        other,
        Control::Welcome {
            token, principal, ..
        },
    ) = server.connect(signer, links, None).await
    else {
        panic!()
    };
    assert_eq!(principal, did(expected).as_str());
    let (mut root, baseline) = server.subscribe(root, &root_token).await;
    let (mut other, first) = server.subscribe(other, &token).await;
    assert_eq!(first, baseline);
    let event = socket::browser_event(
        &other,
        1,
        executable_hash(&fixture::fixture()).unwrap(),
        &[42],
    );
    let request = Message::Binary(Core::encode_event(&event).unwrap().into());
    other.send(request.clone()).await.unwrap();
    let ServerMessage::Frame(committed) = socket::receive(&mut other).await else {
        panic!()
    };
    let ServerMessage::Frame(update) = socket::receive(&mut root).await else {
        panic!()
    };
    assert_eq!(committed.deltas.len(), 1);
    assert_eq!(committed.outcomes.len(), 1);
    assert_eq!(committed.deltas, update.deltas);
    assert_eq!(committed.dictionaries, update.dictionaries);
    // Same retry key under the same acting principal finds the original receipt.
    root.send(request).await.unwrap();
    let ServerMessage::Frame(replay) = socket::receive(&mut root).await else {
        panic!()
    };
    assert_eq!(committed.outcomes, replay.outcomes);
    assert!(replay.deltas.is_empty());
    server.shutdown().await;
}

#[tokio::test]
async fn t_ident_3_and_7_device_and_profile_deliveries_match_their_principal() {
    let device = issue(
        1,
        2,
        Kind::Represents,
        Scope::ALL,
        now(),
        Some(now() + 60000),
    );
    compare_deliveries(2, std::slice::from_ref(&device), 1).await;
    let control = issue(3, 1, Kind::Represents, Scope::ALL, 0, None);
    compare_deliveries(1, std::slice::from_ref(&control), 3).await;
    compare_deliveries(2, &[control, device], 3).await;
}

#[tokio::test]
async fn t_ident_6_and_11_four_links_renewal_revocation_and_restore() {
    let policy = policy();
    let original = Server::start(policy.clone(), tempfile::tempdir().unwrap()).await;
    let dir = original.shutdown().await;
    let backup = tempfile::tempdir().unwrap();
    fn copy_directory(source: &std::path::Path, destination: &std::path::Path) {
        fs::create_dir_all(destination).unwrap();
        for entry in fs::read_dir(source).unwrap().map(Result::unwrap) {
            let dest = destination.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_directory(&entry.path(), &dest);
            } else {
                fs::copy(entry.path(), dest).unwrap();
            }
        }
    }
    copy_directory(dir.path(), backup.path());
    let server = Server::start(policy.clone(), dir).await;
    let start = now();
    let end = start + 60000;
    let links = [
        issue(3, 1, Kind::Represents, Scope::ALL, 0, None),
        issue(1, 2, Kind::Represents, Scope::ALL, start, Some(end + 1000)),
        issue(2, 4, Kind::Represents, Scope::ALL, start, Some(end)),
        issue(4, 5, Kind::Represents, Scope::ALL, start, Some(end)),
    ];
    let (
        s,
        Control::Welcome {
            principal,
            token,
            renewal_nonce,
            expires,
            ..
        },
    ) = server.connect(5, &links, None).await
    else {
        panic!()
    };
    assert_eq!(principal, did(3).as_str());
    assert_eq!(expires, end);
    let (mut s, _) = server.subscribe(s, &token).await;
    send(
        &mut s,
        Control::Renew {
            signature: key(5)
                .try_sign_cose(&renew_bytes(&renewal_nonce))
                .unwrap()
                .to_vec(),
        },
    )
    .await;
    assert!(matches!(receive(&mut s).await,Control::Renewed{expires,..} if expires==end));
    // Simulate a committed home update reaching this mirror. The binary
    // socket tests exercise the issuing session and the home transaction.
    let record = Revocation::sign(&key(1), did(1), Target::Delegate(did(2))).unwrap();
    policy
        .revocations
        .record(&record.issuer, &record.target)
        .unwrap();
    server.sessions.refresh_authority();
    assert!(matches!(
        receive(&mut s).await,
        Control::Closing {
            reason: Closing::Authority,
            ..
        }
    ));
    assert_eq!(
        get_with_bearer(
            server.addr,
            &format!("{}/api/bootstrap", installed::prefix(1)),
            Some(&hex(&token))
        )
        .await
        .0,
        401
    );
    assert!(matches!(
        server.connect(5, &links, None).await.1,
        Control::Refused {
            reason: Refused::Authentication,
            ..
        }
    ));
    let dir = server.shutdown().await;
    // Reopen the worker, then replace its reversible state with an earlier
    // backup. The home hook survives both independently of the worker.
    for dir in [dir, backup] {
        let restarted = Server::start(policy.clone(), dir).await;
        assert!(matches!(
            restarted.connect(5, &links, None).await.1,
            Control::Refused {
                reason: Refused::Authentication,
                ..
            }
        ));
        restarted.shutdown().await;
    }
}

#[tokio::test]
async fn t_ident_8_directory_accepts_narrowed_scopes_and_agents() {
    let server = Server::start(policy(), tempfile::tempdir().unwrap()).await;
    let scope = Scope {
        role: Ceiling::Reader,
        ..Scope::ALL
    };
    assert!(matches!(
        server.connect(1, &[], Some(scope)).await.1,
        Control::Welcome { .. }
    ));
    let start = now();
    let agent = issue(1, 2, Kind::ActsFor, Scope::ALL, start, Some(start + 60000));
    assert!(matches!(
        server.connect(2, &[agent], None).await.1,
        Control::Welcome { .. }
    ));
    server.shutdown().await;
}

struct Members {
    _db: commonfabric_core_store::binding::Store,
    roles: SpaceRoles,
    _dir: tempfile::TempDir,
}
impl std::ops::Deref for Members {
    type Target = SpaceRoles;
    fn deref(&self) -> &SpaceRoles {
        &self.roles
    }
}
fn home(owner: PrincipalId) -> Members {
    roles(owner, None)
}
fn roles(owner: PrincipalId, writer: Option<PrincipalId>) -> Members {
    use commonfabric_core_store::{
        binding::Store,
        members::{Role, Subject},
    };
    let dir = tempfile::tempdir().unwrap();
    let mut db = Store::open(dir.path().join("roles")).unwrap();
    db.set_member(Subject::Principal(owner), Some(Role::Owner))
        .unwrap();
    if let Some(w) = writer {
        db.set_member(Subject::Principal(w), Some(Role::Writer))
            .unwrap();
    }
    let roles = SpaceRoles::new(db.members());
    Members {
        _db: db,
        roles,
        _dir: dir,
    }
}
