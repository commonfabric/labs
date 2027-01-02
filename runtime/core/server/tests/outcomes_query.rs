//! Signed row sessions recover receipts from one durable space across restarts.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::{
    Core,
    session::{ClientKind, Control, Open},
};
use commonfabric_core_exec::roles::Subject;
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::{
    auth::{PROTOCOL, did},
    lifecycle::open_proof,
    protocol::*,
};
use commonfabric_core_store::{
    binding::Store, events::PrincipalId, labels::LabelStore, schema::RelationKey,
};
use futures_util::{SinkExt, StreamExt};
use socket::{LIMIT, Socket, key};
use std::{net::SocketAddr, path::Path};
use tokio::sync::oneshot;
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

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
    async fn start(root: &Path) -> Self {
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
        if !installed::path(root, 1).exists() {
            installed::synthetic(root, 1, &p);
            installed::writer(root, 1, 2);
        }
        let instance = *Store::open(installed::path(root, 1))
            .unwrap()
            .configured_instance(REL.lineage)
            .unwrap()
            .as_bytes();
        let (addr, stop, task) = installed::serve(root).await;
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
            keys: vec![],
            signing_key: key(signer).public_key().to_vec(),
            signature: open_proof(&key(signer), &nonce, &identity, &self.addr.to_string()).unwrap(),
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
            space: installed::id(1).to_vec(),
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
            session_values: vec![],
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
        space_id: installed::id(1),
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

fn committed(outcome: Outcome) -> call::ReceivedOutcome {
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
    let store = Store::open(installed::path(root, 1)).unwrap();
    store
        .reader()
        .unwrap()
        .read(|s| Ok((s.image_positions()?.batch, s.scan_relation(REL)?.len())))
        .unwrap()
}

#[tokio::test]
async fn wal_rollback_with_a_withheld_result_delivers_only_the_budget_class() {
    use commonfabric_core_store::{
        binding::COMMIT_PAGES,
        events::{Admission, EventAdmission, EventTarget},
        log::{EventOutcome, RefusalReason},
        sequencer::{EventOverlay, OutboxEntry, OverlayView, QueuedEvent, Sequencer},
    };

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path()).await;
    let sender = server.connect(1).await;
    let event = server.event(&sender, 1);
    drop(sender);
    server.stop().await;

    let store = Store::open(installed::path(dir.path(), 1)).unwrap();
    let mut events = EventAdmission::open(store, Default::default(), 0, |_| Ok(())).unwrap();
    let principal = PrincipalId(installed::id(1));
    let target = EventTarget {
        instance: event.instance.as_slice().try_into().unwrap(),
        handler: event.handler,
        owning_row: None,
    };
    let Admission::New(action) = events
        .admit(principal, target, Some(event.client_event_id.clone()), 1, 1)
        .unwrap()
    else {
        panic!()
    };
    let input = action.queue(event.plan.unwrap(), vec![], None, 1, [4; 32]);
    let mut store = events.into_store();
    let report = Sequencer::open(&mut store, Default::default())
        .unwrap()
        .submit(
            vec![input],
            &mut |_: &QueuedEvent, _: &mut OverlayView<'_>| {
                let mut overlay = EventOverlay::new(EventOutcome::Invocation {
                    applied: true,
                    receipt: Box::new(call::Outcome {
                        generation: 0,
                        request: None,
                        event: Some(event.client_event_id.clone()),
                        not_kept: vec![],
                        observation: None,
                        disposition: Disposition::Committed {
                            positions: Default::default(),
                            result: Shown::Withheld,
                            minted: vec![],
                        },
                    }),
                });
                // Force the SQLite page guard after the handler has returned.
                overlay.outbox.push(OutboxEntry {
                    idempotency_key: [1; 32],
                    sink: vec![1],
                    payload: vec![0; COMMIT_PAGES as usize * 4096 + 1],
                    label: 0,
                    principal: principal.0,
                    expires_at_ms: i64::MAX,
                });
                Ok(overlay)
            },
            Default::default(),
        )
        .unwrap();
    assert_eq!(report.refused, 1);
    assert!(report.outbox.is_empty());
    let EventOutcome::Invocation {
        receipt: stored,
        applied: false,
    } = &report.outcomes[0].1
    else {
        panic!()
    };
    drop(store);

    let server = Server::start(dir.path()).await;
    let mut sender = server.connect(1).await;
    let SettledState::Found(receipt) = lookup(&mut sender, &event).await else {
        panic!()
    };
    assert_eq!(
        receipt.disposition,
        Disposition::Refused {
            reason: call::ReceivedReason::plain(ReasonClass::Budget)
        }
    );
    let mut receipt = receipt;
    let label = receipt.observation.take().unwrap();
    assert_ne!(label.id, 0);
    assert_eq!(label.label, Label::default());
    assert_eq!(RefusalReason::CommitPages.disposition(), stored.disposition);
    assert_eq!(receipt, call::ReceivedOutcome::from(*stored.clone()));
    server.stop().await;
}

#[tokio::test]
async fn t_call_2_3_8_principal_target_restart_and_responses() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path()).await;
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
    assert_eq!(
        (positions.space, positions.user),
        (commonfabric_core_server::protocol::Positions::TOLD, None)
    );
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
        matches!(Settled::decode(&a).unwrap().state, SettledState::NotRecorded { trimmed_before_ms } if trimmed_before_ms == 0)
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
    let server = Server::start(dir.path()).await;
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
    let server = Server::start(dir.path()).await;
    let mut s = server.writer(2).await;
    let event = server.event(&s, 7);
    let mut expected = committed(invoke(&mut s, &event).await);
    assert_eq!(
        lookup(&mut s, &event).await,
        SettledState::Found(expected.clone())
    );
    drop(s);
    server.stop().await;
    let db = installed::path(dir.path(), 1);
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
    // The result is withheld but the disposition is still public.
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
            expected.observation = None;
        }
        let server = Server::start(dir.path()).await;
        let mut s = server.connect(2).await;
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
        .set_member(Subject::Principal(PrincipalId(key(2).did().digest())), None)
        .unwrap();
    let server = Server::start(dir.path()).await;
    let mut s = server.connect(2).await;
    let mut missing = server.connect(2).await;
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
async fn disconnect_after_acknowledgement_preserves_the_retry_key() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path()).await;
    let mut sender = server.sender().await;
    let event = server.event(&sender, 1);
    let receipt = committed(invoke(&mut sender, &event).await);
    drop(sender);
    let mut reconnect = server.sender().await;
    assert_eq!(
        lookup(&mut reconnect, &event).await,
        SettledState::Found(receipt.clone())
    );
    assert_eq!(committed(invoke(&mut reconnect, &event).await), receipt);
    server.stop().await;
    assert_eq!(counts(dir.path()), (1, 1));
}

#[tokio::test]
async fn t_call_7_trimmed_retry_is_unknown_and_too_old_to_resend() {
    use commonfabric_core_store::{binding::Retention, events::AdmissionConfig};
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path()).await;
    let mut sender = server.sender().await;
    let mut old = server.event(&sender, 1);
    committed(invoke(&mut sender, &old).await);
    let newer = server.event(&sender, 2);
    committed(invoke(&mut sender, &newer).await);
    drop(sender);
    server.stop().await;
    {
        let mut store = Store::open(installed::path(dir.path(), 1)).unwrap();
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
    let server = Server::start(dir.path()).await;
    let mut s = server.sender().await;
    let SettledState::NotRecorded { trimmed_before_ms } = lookup(&mut s, &old).await else {
        panic!()
    };
    assert!(trimmed_before_ms as f64 > old.created_at_ms);
    // Move creation time by the same interval as the maintenance clock.
    old.created_at_ms -= AdmissionConfig::default().retry_window_ms as f64 + 60_000.;
    rejected(invoke(&mut s, &old).await, ReasonClass::Expired);
    drop(s);
    server.stop().await;
    assert_eq!(counts(dir.path()), (2, 2));
}

#[tokio::test]
async fn t_call_2_8_9_independent_writers_rejections_and_changed_plan() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path()).await;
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
        statement: vec![],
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
async fn t_call_2_13_process_loss_before_park() {
    const CRASH_DIR: &str = "CF_OUTCOME_QUERY_CRASH_DIR";
    if let Some(path) = std::env::var_os(CRASH_DIR) {
        let root = Path::new(&path);
        let server = Server::start(root).await;
        let mut a = server.subscribed(1).await;
        let b = server.subscribed(1).await;
        let first = server.event(&a, 21);
        let next = server.event(&b, 22);
        let save = |name: &str, event: &EventMessage| {
            let bytes = ClientMessage::Event(event.clone()).encode().unwrap();
            std::fs::write(root.join(name), &bytes).unwrap();
            bytes
        };
        save("first", &first);
        save("next", &next);
        committed(invoke(&mut a, &first).await);
        // Exit without draining the socket or parking the directory.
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
    let server = Server::start(dir.path()).await;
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
