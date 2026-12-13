//! Signed row sessions recover receipts from one durable space across restarts.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::{
    Core,
    session::{ClientKind, Control, Open},
};
use commonfabric_core_exec::roles::{Role, Subject};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::{
    auth::{Auth, PROTOCOL, did},
    exec_core::ExecSpaceCore,
    http::{HttpConfig, PlanAssets, serve},
    lifecycle::open_bytes,
    protocol::*,
    queue::{Space, SpaceConfig},
};
use commonfabric_core_store::{
    binding::Store, events::PrincipalId, labels::LabelStore, schema::RelationKey,
};
use futures_util::{SinkExt, StreamExt};
use socket::{LIMIT, Socket, key};
use std::{net::SocketAddr, path::Path, sync::Arc};
use tokio::{net::TcpListener, sync::oneshot};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

const SPACE: [u8; 32] = [1; 32];
const REL: RelationKey = RelationKey {
    lineage: LineageId([1; 32]),
    relation: fixture::REL,
};

struct Server {
    addr: SocketAddr,
    instance: [u8; 32],
    hash: PlanHash,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<commonfabric_core_server::HostResult<()>>,
}

impl Server {
    async fn start(root: &Path, configure: impl FnOnce(&mut ExecSpaceCore)) -> Self {
        Self::with_capacity(root, configure, 1024).await
    }

    async fn with_capacity(
        root: &Path,
        configure: impl FnOnce(&mut ExecSpaceCore),
        capacity: usize,
    ) -> Self {
        let mut p = fixture::fixture();
        p.types[6] = TypeDef::Signature {
            parameters: vec![fixture::ROW],
            result: fixture::REF,
        };
        p.functions[1].body.exit = Exit::Return {
            value: Some(ValueId(1)),
        };
        p.handlers.get_mut(&fixture::HANDLER).unwrap().result = fixture::REF;
        p.interface.verbs.get_mut(&VerbId(0)).unwrap().result = fixture::REF;
        let database = root.join("space");
        let path = root.join("root.plan");
        std::fs::write(&path, encode_executable(&p).unwrap()).unwrap();
        let plans = Arc::new(PlanAssets::load(&[path]).unwrap());
        let static_dir = root.join("public");
        std::fs::create_dir_all(&static_dir).unwrap();
        let auth = Auth::new(
            key(99).did().clone(),
            [key(1).did().clone(), key(2).did().clone()],
            0,
            LIMIT,
            16,
        )
        .unwrap()
        .with_sessions(key(99), Default::default())
        .unwrap();
        let instance = *Store::open(&database)
            .unwrap()
            .configured_instance(REL.lineage)
            .unwrap()
            .as_bytes();
        let mut core = ExecSpaceCore::new(plans.clone(), auth.principals(), Default::default());
        configure(&mut core);
        let space = Space::start(
            SpaceConfig {
                id: SPACE.to_vec(),
                database,
                limits: commonfabric_core_server::queue::Limits {
                    max_queued_requests: capacity,
                    ..Default::default()
                },
            },
            core,
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve(
            listener,
            HttpConfig {
                auth,
                plans,
                static_dir,
            },
            space,
            async {
                let _ = done.await;
            },
        ));
        Self {
            addr,
            instance,
            hash: executable_hash(&p).unwrap(),
            stop,
            task,
        }
    }
    async fn connect(&self, signer: u8) -> Socket {
        let mut request = format!("ws://{}/ws", self.addr)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        let (inner, _) = connect_async(request).await.unwrap();
        let mut socket = Socket {
            inner,
            instance: self.instance,
        };
        let Some(Control::Challenge {
            identity,
            nonce,
            requires,
            ..
        }) = Control::decode(&receive(&mut socket).await)
        else {
            panic!("challenge")
        };
        let open = Control::Open(Open {
            kind: ClientKind::Row,
            understands: requires,
            requires: vec!["base".into()],
            client_nonce: [1; 16],
            signing_key: key(signer).did().to_string(),
            signature: key(signer)
                .try_sign(&open_bytes(&nonce, &identity, &self.addr.to_string()))
                .unwrap()
                .to_vec(),
            chain: vec![],
            scope: None,
            client: None,
        });
        assert!(matches!(
            Control::decode(&exchange(&mut socket, open.encode().unwrap()).await),
            Some(Control::Welcome { .. })
        ));
        socket
    }
    async fn sender(&self) -> Socket {
        self.writer(1).await
    }
    async fn writer(&self, signer: u8) -> Socket {
        let mut s = self.subscribed(signer).await;
        send(
            &mut s,
            ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 1 })
                .encode()
                .unwrap(),
        )
        .await;
        s
    }
    async fn subscribed(&self, signer: u8) -> Socket {
        let mut s = self.connect(signer).await;
        let request = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: SPACE.to_vec(),
            instance: self.instance.to_vec(),
            view: 0,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
        });
        let first = exchange(&mut s, request.encode().unwrap()).await;
        assert!(matches!(
            ServerMessage::decode(&first),
            Ok(ServerMessage::First(_))
        ));
        s
    }
    fn event(&self, s: &Socket, n: u8) -> EventMessage {
        let event = socket::browser_event(s, 1, self.hash, &[n; 32]);
        let ClientMessage::Event(event) =
            ClientMessage::decode(&Core::encode_event(&event).unwrap()).unwrap()
        else {
            panic!()
        };
        event
    }
    async fn stop(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

async fn send(s: &mut Socket, bytes: Vec<u8>) {
    s.send(Message::Binary(bytes.into())).await.unwrap();
}
async fn receive(s: &mut Socket) -> Vec<u8> {
    tokio::time::timeout(LIMIT, s.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_data()
        .to_vec()
}
async fn exchange(s: &mut Socket, bytes: Vec<u8>) -> Vec<u8> {
    send(s, bytes).await;
    receive(s).await
}
fn query(event: &EventMessage) -> OutcomeQuery {
    OutcomeQuery {
        request_id: 9,
        space_id: SPACE,
        target: event.outcome_target().unwrap(),
        client_event_id: event.client_event_id.as_slice().try_into().unwrap(),
    }
}
async fn lookup(s: &mut Socket, event: &EventMessage) -> SettledState {
    let bytes = exchange(s, query(event).encode().unwrap()).await;
    let m = Settled::decode(&bytes).unwrap_or_else(|| panic!("Unexpected reply {bytes:?}"));
    assert_eq!(m.request_id, 9);
    m.state
}
async fn invoke(s: &mut Socket, event: &EventMessage) -> Outcome {
    let bytes = exchange(s, ClientMessage::Event(event.clone()).encode().unwrap()).await;
    let ServerMessage::Frame(m) = ServerMessage::decode(&bytes).unwrap() else {
        panic!()
    };
    assert_eq!(m.replies.len(), 1);
    assert_eq!(m.replies[0].client_event_id, event.client_event_id);
    m.replies.into_iter().next().unwrap().kind
}
fn rejected(outcome: Outcome, class: ReasonClass) {
    let Outcome::Rejected { reason } = outcome else {
        panic!("{outcome:?}")
    };
    assert_eq!(reason.class(), class);
}

fn committed(outcome: Outcome) -> call::Outcome {
    let Outcome::Receipt(receipt) = outcome else {
        panic!("{outcome:?}")
    };
    assert!(
        matches!(receipt.disposition, Disposition::Committed { .. }),
        "{receipt:?}"
    );
    *receipt
}
fn counts(root: &Path) -> (u64, usize) {
    let store = Store::open(root.join("space")).unwrap();
    store
        .reader()
        .unwrap()
        .read(|s| Ok((s.image_positions()?.batch, s.scan_relation(REL)?.len())))
        .unwrap()
}

#[tokio::test]
async fn t_call_2_3_8_principal_target_restart_and_responses() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), |_| {}).await;
    let mut sender = server.sender().await;
    let event = server.event(&sender, 1);
    let receipt = committed(invoke(&mut sender, &event).await);
    let Disposition::Committed {
        ref positions,
        ref minted,
        ref result,
    } = receipt.disposition
    else {
        panic!()
    };
    assert_eq!(minted.len(), 1);
    assert_eq!(*result, Shown::Value(call::Value::Ref(minted[0].id)));
    assert_eq!(positions.space, 1);
    let mut second = server.connect(1).await;
    assert_eq!(
        lookup(&mut second, &event).await,
        SettledState::Found(receipt.clone())
    );
    assert_eq!(committed(invoke(&mut second, &event).await), receipt);
    let mut other = server.connect(2).await;
    let mut unknown = server.connect(2).await;
    // Compare equal sequence numbers within a single server clock tick.
    let a = tokio::time::timeout(LIMIT, async {
        loop {
            let tick = || {
                std::time::SystemTime::UNIX_EPOCH
                    .elapsed()
                    .unwrap()
                    .as_secs()
            };
            let before = tick();
            let (a, b) = tokio::join!(
                exchange(&mut other, query(&event).encode().unwrap()),
                exchange(
                    &mut unknown,
                    query(&server.event(&sender, 2)).encode().unwrap()
                ),
            );
            if before == tick() {
                assert_eq!(a, b);
                break a;
            }
        }
    })
    .await
    .unwrap();
    assert!(
        matches!(Settled::decode(&a).unwrap().state, SettledState::NotRecorded { trimmed_before_ms } if event.created_at_ms > trimmed_before_ms as f64)
    );
    let mut target = event.clone();
    target.handler += 1;
    assert!(matches!(
        lookup(&mut second, &target).await,
        SettledState::NotRecorded { .. }
    ));
    let mut invalid = server.event(&sender, 3);
    invalid.arguments.clear();
    rejected(invoke(&mut sender, &invalid).await, ReasonClass::Invalid);
    assert!(matches!(
        lookup(&mut second, &invalid).await,
        SettledState::NotRecorded { .. }
    ));
    let mut expired = server.event(&sender, 4);
    expired.created_at_ms = 0.0;
    rejected(invoke(&mut sender, &expired).await, ReasonClass::Expired);
    assert!(matches!(
        lookup(&mut second, &expired).await,
        SettledState::NotRecorded { .. }
    ));
    let mut denied = server.event(&sender, 5);
    denied.evidence = Some(vec![1]);
    let Outcome::Receipt(refusal) = invoke(&mut sender, &denied).await else {
        panic!()
    };
    assert!(
        matches!(&refusal.disposition, Disposition::Refused { reason } if reason.class() == ReasonClass::Evidence)
    );
    assert_eq!(
        lookup(&mut second, &denied).await,
        SettledState::Found(*refusal)
    );
    drop((sender, second, other, unknown));
    server.stop().await;
    assert_eq!(counts(dir.path()), (2, 1));
    let server = Server::start(dir.path(), |_| {}).await;
    let mut s = server.connect(1).await;
    assert_eq!(
        lookup(&mut s, &event).await,
        SettledState::Found(receipt.clone())
    );
    assert_eq!(committed(invoke(&mut s, &event).await), receipt);
    drop(s);
    server.stop().await;
    assert_eq!(counts(dir.path()), (2, 1));
}

#[tokio::test]
async fn t_call_4_5_6_live_row_instance_and_membership() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), |_| {}).await;
    let mut s = server.sender().await;
    let event = server.event(&s, 7);
    let mut expected = committed(invoke(&mut s, &event).await);
    assert_eq!(
        lookup(&mut s, &event).await,
        SettledState::Found(expected.clone())
    );
    drop(s);
    server.stop().await;
    let db = dir.path().join("space");
    let Disposition::Committed { minted, result, .. } = &mut expected.disposition else {
        panic!()
    };
    let id = minted[0].id;
    let hidden = {
        let mut store = Store::open(&db).unwrap();
        let mut row = store
            .reader()
            .unwrap()
            .read(|s| s.get(REL, &id))
            .unwrap()
            .unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        labels
            .write(&mut store, |tx| {
                let secret = tx.intern_class(Label {
                    confidentiality: vec![vec![Atom::User(did(&[55; 32]))]],
                    ..Default::default()
                })?;
                row.labels.existence = secret;
                row.visibility.values_mut().for_each(|v| *v = secret);
                tx.upsert_row(REL, &row)?;
                Ok(secret)
            })
            .unwrap()
    };
    *result = Shown::Withheld;
    minted.clear();
    for private in [false, true] {
        if private {
            let mut store = Store::open(&db).unwrap();
            store
                .write(|w| {
                    w.label_instance(
                        Id::from_bytes(event.instance.as_slice().try_into().unwrap()),
                        hidden,
                    )
                })
                .unwrap();
            expected.disposition = Disposition::Undisclosed;
        }
        let server = Server::start(dir.path(), |_| {}).await;
        let mut s = server.connect(1).await;
        assert_eq!(
            lookup(&mut s, &event).await,
            SettledState::Found(expected.clone())
        );
        assert_eq!(
            invoke(&mut s, &event).await,
            Outcome::Receipt(Box::new(expected.clone()))
        );
        drop(s);
        server.stop().await;
    }
    Store::open(&db)
        .unwrap()
        .set_member(
            Subject::Principal(PrincipalId(key(2).did().digest())),
            Some(Role::Owner),
        )
        .unwrap();
    let server = Server::start(dir.path(), |_| {}).await;
    let mut s = server.connect(1).await;
    let mut missing = server.connect(1).await;
    let mut absent = query(&event);
    absent.space_id = [99; 32];
    let denied = exchange(&mut s, query(&event).encode().unwrap()).await;
    assert_eq!(
        denied,
        exchange(&mut missing, absent.encode().unwrap()).await
    );
    assert!(matches!(
        ServerMessage::decode(&denied),
        Ok(ServerMessage::Refusal(RefusalMessage {
            reason: Refusal::NotFound,
            request_id: 9,
            ..
        }))
    ));
    rejected(invoke(&mut s, &event).await, ReasonClass::NotFound);
    drop((s, missing));
    server.stop().await;
    assert_eq!(counts(dir.path()), (1, 1));
}

#[tokio::test]
async fn t_call_3_8_10_busy_and_disconnect_do_not_cancel_queued_work() {
    let dir = tempfile::tempdir().unwrap();
    let (entered, paused) = oneshot::channel();
    let (resume, hold) = std::sync::mpsc::channel();
    let server = Server::with_capacity(
        dir.path(),
        move |core| {
            let entered = std::sync::Mutex::new(Some(entered));
            core.observe_commits(move |_, _| {
                if let Some(signal) = entered.lock().unwrap().take() {
                    signal.send(()).unwrap();
                    hold.recv_timeout(LIMIT).unwrap();
                }
            });
        },
        1,
    )
    .await;
    // Keep both subscriptions active. An unsubscribe could otherwise take
    // the one queue slot before the event that pauses the writer.
    let mut sender = server.subscribed(1).await;
    let mut second = server.subscribed(1).await;
    let first = server.event(&sender, 1);
    let event = server.event(&second, 2);
    send(&mut sender, ClientMessage::Event(first).encode().unwrap()).await;
    tokio::time::timeout(LIMIT, paused).await.unwrap().unwrap();
    send(
        &mut second,
        ClientMessage::Event(event.clone()).encode().unwrap(),
    )
    .await;
    assert_eq!(lookup(&mut second, &event).await, SettledState::Admitted);
    let busy = server.event(&second, 3);
    assert!(matches!(
        invoke(&mut second, &busy).await,
        Outcome::Busy { .. }
    ));
    assert!(matches!(
        lookup(&mut second, &busy).await,
        SettledState::NotRecorded { .. }
    ));
    second.close(None).await.unwrap();
    drop(second);
    resume.send(()).unwrap();
    let mut reconnect = server.sender().await;
    let SettledState::Found(receipt) = lookup(&mut reconnect, &event).await else {
        panic!()
    };
    assert_eq!(committed(invoke(&mut reconnect, &event).await), receipt);
    let after_busy = committed(invoke(&mut reconnect, &busy).await);
    assert_eq!(
        lookup(&mut reconnect, &busy).await,
        SettledState::Found(after_busy)
    );
    drop((sender, reconnect));
    server.stop().await;
    assert_eq!(counts(dir.path()), (3, 3));
}

#[tokio::test]
async fn t_call_5_6_current_grants_gate_detail_and_disposition_separately() {
    use commonfabric_core_server::exec_core::{Observation, OutcomePolicy};
    use commonfabric_core_store::labels::Grant;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("space");
    let target = {
        let mut store = Store::open(&path).unwrap();
        let instance = *store.configured_instance(REL.lineage).unwrap().as_bytes();
        let site = commonfabric_core_store::events::EventTarget {
            instance,
            handler: fixture::HANDLER.0,
            owning_row: None,
        };
        let target = commonfabric_core_ir::bundle::content_hash(&site.encode());
        LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| {
                for id in [[1; 32], [2; 32]] {
                    tx.record_grant(Grant {
                        id,
                        kind: "read".into(),
                        resource: target,
                        grantee: Atom::User(did(&key(1).did().digest())),
                        deadline: None,
                    })?;
                }
                Ok(())
            })
            .unwrap();
        target
    };
    let configure = |core: &mut ExecSpaceCore| {
        core.set_outcome_policy(
            target,
            OutcomePolicy {
                disposition: Observation {
                    grant: Some([1; 32]),
                    policy: None,
                },
                detail: Observation {
                    grant: Some([2; 32]),
                    policy: None,
                },
            },
        )
    };
    let server = Server::start(dir.path(), configure).await;
    let mut sender = server.sender().await;
    let event = server.event(&sender, 12);
    assert_eq!(event.outcome_target(), Some(target));
    let mut expected = committed(invoke(&mut sender, &event).await);
    assert!(
        matches!(&expected.disposition, Disposition::Committed { result: Shown::Value(_), minted, .. } if minted.len() == 1)
    );
    let mut denied = server.event(&sender, 13);
    denied.evidence = Some(vec![1]);
    let Outcome::Receipt(refusal) = invoke(&mut sender, &denied).await else {
        panic!()
    };
    assert!(matches!(refusal.disposition, Disposition::Refused { .. }));
    drop(sender);
    server.stop().await;
    for grant in [2, 1] {
        {
            let mut store = Store::open(&path).unwrap();
            LabelStore::open(&store)
                .unwrap()
                .write(&mut store, |tx| tx.record_revocation([grant; 32]))
                .unwrap();
        }
        if grant == 2 {
            let Disposition::Committed { result, .. } = &mut expected.disposition else {
                panic!()
            };
            *result = Shown::Withheld;
        } else {
            expected.disposition = Disposition::Undisclosed;
        }
        let server = Server::start(dir.path(), configure).await;
        let mut subscribed = server.sender().await;
        assert_eq!(
            lookup(&mut subscribed, &event).await,
            SettledState::Found(expected.clone())
        );
        assert_eq!(
            invoke(&mut subscribed, &event).await,
            Outcome::Receipt(Box::new(expected.clone()))
        );
        if grant == 1 {
            let SettledState::Found(mut hidden) = lookup(&mut subscribed, &denied).await else {
                panic!()
            };
            assert_eq!(
                hidden.event.as_deref(),
                Some(denied.client_event_id.as_slice())
            );
            hidden.event.clone_from(&expected.event);
            assert_eq!(
                call::Response::Settled(hidden).encode(),
                call::Response::Settled(expected.clone()).encode()
            );
        }
        drop(subscribed);
        server.stop().await;
        assert_eq!(counts(dir.path()), (2, 1));
    }
}

#[tokio::test]
async fn t_call_7_trimmed_retry_is_unknown_and_too_old_to_resend() {
    use commonfabric_core_store::{binding::Retention, events::AdmissionConfig};
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), |_| {}).await;
    let mut sender = server.sender().await;
    let mut old = server.event(&sender, 1);
    committed(invoke(&mut sender, &old).await);
    let newer = server.event(&sender, 2);
    committed(invoke(&mut sender, &newer).await);
    drop(sender);
    server.stop().await;
    {
        let mut store = Store::open(dir.path().join("space")).unwrap();
        let retry_window_ms = AdmissionConfig::default().retry_window_ms;
        let policy = Retention {
            keep_from: 2,
            now_ms: old.created_at_ms as i64 + retry_window_ms as i64 + 60_000,
            retry_window_ms,
            vacuum_pages: 1,
        };
        store.retain_and_reclaim(policy).unwrap();
        assert_eq!(store.retain_and_reclaim(policy).unwrap().history_floor, 2);
    }
    let server = Server::start(dir.path(), |_| {}).await;
    let mut s = server.sender().await;
    let SettledState::NotRecorded { trimmed_before_ms } = lookup(&mut s, &old).await else {
        panic!()
    };
    // Move the client's timestamp by the same interval as the maintenance clock.
    old.created_at_ms = (trimmed_before_ms - 1) as f64;
    rejected(invoke(&mut s, &old).await, ReasonClass::Expired);
    drop(s);
    server.stop().await;
    assert_eq!(counts(dir.path()), (2, 2));
}

#[tokio::test]
async fn t_call_2_8_9_independent_writers_rejections_and_changed_plan() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), |_| {}).await;
    let mut first = server.sender().await;
    let mut other = server.writer(2).await;
    let event = server.event(&first, 9);
    let a = committed(invoke(&mut first, &event).await);
    let b = committed(invoke(&mut other, &event).await);
    assert_ne!(a, b);
    assert_eq!(lookup(&mut first, &event).await, SettledState::Found(a));
    assert_eq!(lookup(&mut other, &event).await, SettledState::Found(b));
    let mut missing = server.event(&first, 10);
    missing.instance = vec![99; 32];
    rejected(invoke(&mut first, &missing).await, ReasonClass::NotFound);
    assert!(matches!(
        lookup(&mut first, &missing).await,
        SettledState::NotRecorded { .. }
    ));
    let mut stale = server.event(&first, 11);
    stale.plan = Some([99; 32]);
    let Outcome::Receipt(reply) = invoke(&mut first, &stale).await else {
        panic!()
    };
    assert_eq!(reply.disposition, Disposition::PlanChanged);
    assert_eq!(
        lookup(&mut first, &stale).await,
        SettledState::Found(*reply.clone())
    );
    assert_eq!(invoke(&mut first, &stale).await, Outcome::Receipt(reply));
    drop((first, other));
    server.stop().await;
    assert_eq!(counts(dir.path()), (3, 2));
}

#[test]
fn t_call_3_browser_gesture_and_provisional_owner_match_row_client() {
    let mut owner = 1u32.to_le_bytes().to_vec();
    owner.push(0x42);
    owner.extend([11; 32]);
    owner.extend(17u64.to_le_bytes());
    let event = EventMessage {
        client_event_id: vec![0x33; 40],
        space: vec![0x11; 32],
        instance: vec![0x22; 32],
        handler: 7,
        plan: None,
        created_at_ms: 1.0,
        owning_row: Some(owner),
        arguments: vec![],
        session_values: vec![],
        dependencies: vec![vec![0x42]],
        evidence: None,
    };
    use commonfabric_core_ir::bundle::content_hash;
    assert_eq!(
        hex::encode(content_hash(&event.outcome_target().unwrap())),
        "5bca61d3f5e4a179825691c11264072beb2aec6a766326d95e049e968c1bda65"
    );
    assert_eq!(
        hex::encode(content_hash(&event.client_event_id)),
        "e69e5e6f3541ea47026a711c50e1b0f79537e2898c0a72af9909c1702821ca6c"
    );
}

#[tokio::test]
async fn t_call_2_13_process_loss_between_sync_and_send() {
    const CRASH_DIR: &str = "CF_OUTCOME_QUERY_CRASH_DIR";
    if let Some(path) = std::env::var_os(CRASH_DIR) {
        let root = Path::new(&path);
        let (signal, paused) = oneshot::channel();
        let (_resume, hold) = std::sync::mpsc::channel::<()>();
        let server = Server::start(root, move |core| {
            let signal = std::sync::Mutex::new(Some(signal));
            core.observe_commits(move |_, _| {
                signal.lock().unwrap().take().unwrap().send(()).unwrap();
                hold.recv_timeout(LIMIT).unwrap();
            });
        })
        .await;
        let mut a = server.subscribed(1).await;
        let mut b = server.subscribed(1).await;
        let first = server.event(&a, 21);
        let next = server.event(&b, 22);
        let save = |name: &str, event: &EventMessage| {
            let bytes = ClientMessage::Event(event.clone()).encode().unwrap();
            std::fs::write(root.join(name), &bytes).unwrap();
            bytes
        };
        send(&mut a, save("first", &first)).await;
        tokio::time::timeout(LIMIT, paused).await.unwrap().unwrap();
        send(&mut b, save("next", &next)).await;
        assert_eq!(lookup(&mut b, &next).await, SettledState::Admitted);
        // The first receipt is durable but unreleased. The second is in the
        // queue. Exit without draining the queue or parking the store.
        std::process::exit(79);
    }
    let dir = tempfile::tempdir().unwrap();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .env(CRASH_DIR, dir.path())
        .output()
        .unwrap();
    assert_eq!(
        child.status.code(),
        Some(79),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
    let load = |name: &str| {
        let bytes = std::fs::read(dir.path().join(name)).unwrap();
        let ClientMessage::Event(event) = ClientMessage::decode(&bytes).unwrap() else {
            panic!()
        };
        event
    };
    let first = load("first");
    let next = load("next");
    let server = Server::start(dir.path(), |_| {}).await;
    let mut sender = server.sender().await;
    let SettledState::Found(receipt) = lookup(&mut sender, &first).await else {
        panic!()
    };
    assert_eq!(committed(invoke(&mut sender, &first).await), receipt);
    assert!(matches!(
        lookup(&mut sender, &next).await,
        SettledState::NotRecorded { .. }
    ));
    let second = committed(invoke(&mut sender, &next).await);
    assert_eq!(
        lookup(&mut sender, &next).await,
        SettledState::Found(second)
    );
    drop(sender);
    server.stop().await;
    assert_eq!(counts(dir.path()), (2, 2));
}
