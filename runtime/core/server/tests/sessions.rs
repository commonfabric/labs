//! Deployment sessions against live sockets and a file-backed space.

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
use commonfabric_core_exec::{Datum, Value};
use commonfabric_core_identity::{IdentityError, jose};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{
    auth::{Auth, PROTOCOL},
    http::serve_directory,
    lifecycle::{
        Features, SessionConfig, Sessions, open_proof, renew_bytes, verify_description,
        verify_welcome,
    },
    protocol::{ClientMessage, ServerMessage, SubscribeMessage, ViewWindow, with_generation},
    queue::Limits as QueueLimits,
};
use commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use socket::{LIMIT, Socket, get, get_with_bearer, hex, key};
use std::{fs, net::SocketAddr, time::Duration};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

const DATA: FieldId = FieldId(2);

/// A variable-width field makes the combined delta exceed the buffer while
/// each individual replacement fits.
fn plan() -> ExecutablePlan {
    let mut plan = fixture::fixture();
    let ty = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Bytes);
    let TypeDef::Row { fields } = &mut plan.types[fixture::ROW.0 as usize] else {
        panic!()
    };
    fields.insert(DATA, fixture::field(ty));
    let relation = plan.relations.get_mut(&fixture::REL).unwrap();
    let mut field = relation.fields[&fixture::KEY].clone();
    field.ty = fixture::field(ty);
    relation.fields.insert(DATA, field);
    let value = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty,
        value: Literal::Bytes {
            value: Bytes(vec![]),
        },
    });
    let click = fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
    click.prediction = Prediction::ConfirmedOnly;
    click
        .arguments
        .insert(DATA, EventArgument::Constant { value });
    plan
}

struct Server {
    deflate: bool,
    addr: SocketAddr,
    sessions: Sessions,
    stop: oneshot::Sender<()>,
    task: JoinHandle<commonfabric_core_server::HostResult<()>>,
    dir: tempfile::TempDir,
}

impl Server {
    async fn start() -> Self {
        Self::run(tempfile::tempdir().unwrap(), 1, LIMIT, 60000).await
    }

    async fn run(dir: tempfile::TempDir, id: u8, challenge: Duration, lifetime_ms: u64) -> Self {
        let public = dir.path().join("public");
        fs::create_dir_all(&public).unwrap();
        installed::synthetic(dir.path(), id, &plan());
        let auth = Auth::new(
            key(99),
            SessionConfig {
                limits: QueueLimits {
                    max_outbound_messages: 1,
                    max_outbound_bytes: 96 * 1024,
                    ..Default::default()
                },
                lifetime_ms,
                server_build: "server-x".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .with_challenge_limits(challenge, 4);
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
            deflate: false,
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
    async fn challenge(&self) -> (Socket, Open) {
        self.challenge_for(key(99).did().as_str(), &self.addr.to_string())
            .await
    }
    async fn upgrade(&self) -> Socket {
        let mut request = format!("ws://{}/ws", self.addr)
            .into_client_request()
            .unwrap();
        let offer = if self.deflate {
            "cf-row-v1.deflate, cf-row-v1"
        } else {
            PROTOCOL
        };
        request
            .headers_mut()
            .insert("sec-websocket-protocol", offer.parse().unwrap());
        let (inner, response) = connect_async(request).await.unwrap();
        let selected = if self.deflate {
            "cf-row-v1.deflate"
        } else {
            PROTOCOL
        };
        assert_eq!(response.headers()["sec-websocket-protocol"], selected);
        Socket {
            inner,
            instance: [0; 32],
        }
    }
    async fn challenge_for(&self, server: &str, authority: &str) -> (Socket, Open) {
        let mut socket = self.upgrade().await;
        let Control::Challenge {
            nonce,
            identity,
            offers,
            requires,
            ..
        } = control(&mut socket).await
        else {
            panic!()
        };
        assert_eq!(identity, key(99).did().as_str());
        assert!(offers.contains(&"base".to_string()));
        let mut client_nonce = [0; 16];
        getrandom::fill(&mut client_nonce).unwrap();
        let signature = open_proof(&key(1), &nonce, server, authority).unwrap();
        (
            socket,
            Open {
                kind: ClientKind::Row,
                understands: requires,
                requires: vec!["base".into()],
                client_nonce,
                keys: vec![],
                signing_key: key(1).public_key().to_vec(),
                signature,
                chain: vec![],
                scope: None,
                client: Some(ClientInfo {
                    name: "anything".into(),
                    build: "unrelated-client".into(),
                }),
            },
        )
    }
    async fn connect(&self) -> (Socket, Control) {
        let (mut s, m) = self.challenge().await;
        let welcome = exchange(&mut s, m).await;
        assert!(matches!(welcome, Control::Welcome { .. }));
        (s, welcome)
    }
    async fn reader(&self) -> (Socket, Control) {
        let (mut s, mut m) = self.challenge().await;
        m.understands.push("parts".into());
        m.kind = ClientKind::Engine(CoreSupport {
            formats: vec![1],
            profiles: vec![BOOTSTRAP_EXECUTION_PROFILE.0],
        });
        let welcome = exchange(&mut s, m).await;
        let Control::Welcome { token, .. } = &welcome else {
            panic!()
        };
        let (status, body) = get_with_bearer(
            self.addr,
            &format!("{}/api/bootstrap", installed::prefix(1)),
            Some(&hex(token)),
        )
        .await;
        assert_eq!(status, 200);
        let metadata: serde_json::Value = serde_json::from_slice(&body).unwrap();
        s.instance = hex::decode(metadata["instances"][0]["instanceId"].as_str().unwrap())
            .unwrap()
            .try_into()
            .unwrap();
        (s, welcome)
    }
}

async fn packet(s: &mut Socket) -> Vec<u8> {
    let msg = timeout(LIMIT, s.next()).await.unwrap().unwrap().unwrap();
    let Message::Binary(bytes) = msg else {
        panic!("Expected binary delivery")
    };
    bytes.to_vec()
}
async fn control(s: &mut Socket) -> Control {
    Control::decode(&packet(s).await).unwrap()
}
async fn send(s: &mut Socket, bytes: Vec<u8>) {
    s.send(Message::Binary(bytes.into())).await.unwrap();
}
async fn exchange(s: &mut Socket, m: Open) -> Control {
    let nonce = m.client_nonce;
    send(s, Control::Open(m).encode().unwrap()).await;
    let reply = control(s).await;
    if let Control::Welcome {
        principal,
        server_key,
        server_signature,
        ..
    } = &reply
    {
        assert_eq!(principal, key(1).did().as_str());
        verify_welcome(
            key(99).did().as_str(),
            &nonce,
            principal,
            server_key.as_deref().unwrap(),
            server_signature,
        )
        .unwrap();
    }
    reply
}
async fn subscribe(
    s: &mut Socket,
    sub_id: u32,
    held: Option<(u64, commonfabric_core_server::protocol::Positions)>,
) -> ServerMessage {
    let mut bytes = ClientMessage::Subscribe(SubscribeMessage {
        sub_id,
        request_id: sub_id,
        space: installed::id(1).to_vec(),
        instance: s.instance.to_vec(),
        view: fixture::VIEW.0,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 128,
        },
        held_plan_hashes: vec![],
        positions: held.map(|p| p.1),
        include_changes: false,
        session_values: vec![],
    })
    .encode()
    .unwrap();
    if let Some((generation, _)) = held {
        bytes = with_generation(bytes, generation).unwrap();
    }
    send(s, bytes).await;
    let (view, generation) = ServerMessage::decode_positioned(&packet(s).await).unwrap();
    assert_eq!(generation, Some(0));
    view
}
fn event(s: &Socket, size: usize) -> Vec<u8> {
    let mut event = socket::browser_event(s, 1, executable_hash(&plan()).unwrap(), &[42]);
    event.space = installed::id(1).to_vec();
    event.arguments.insert(
        DATA.0,
        Datum::new(
            Value::Bytes(Bytes(vec![7; size])),
            LabelDictionary::new().public(),
        ),
    );
    Core::encode_event(&event).unwrap()
}

#[tokio::test]
async fn a_client_that_finishes_its_directory_lookup_gets_a_close_reply() {
    let server = Server::start().await;
    let (mut socket, _) = server.connect().await;
    socket.send(Message::Close(None)).await.unwrap();
    assert!(matches!(socket.next().await, Some(Ok(Message::Close(_)))));
}

#[tokio::test]
async fn t_conn_2_negotiates_features_and_engine_support_independently_of_builds() {
    let server = Server::start().await;
    for (reason, names) in [
        (Refused::Features, vec!["one", "two"]),
        (Refused::UpdateRequired, vec!["base"]),
    ] {
        let (mut s, mut m) = server.challenge().await;
        if reason == Refused::Features {
            m.requires = vec!["one".into(), "base".into(), "two".into()];
        } else {
            m.understands.clear();
        }
        assert!(
            matches!(exchange(&mut s,m).await,Control::Refused{reason:r,features,..} if r==reason && features==names)
        );
        assert!(matches!(s.next().await, Some(Ok(Message::Close(_)))));
    }
    let (mut old, mut open) = server.challenge().await;
    open.kind = ClientKind::Engine(CoreSupport {
        formats: vec![1],
        profiles: vec![BOOTSTRAP_EXECUTION_PROFILE.0],
    });
    open.understands.retain(|f| f != "parts");
    assert!(
        matches!(exchange(&mut old, open).await,Control::Refused{reason:Refused::UpdateRequired,features,..} if features == ["parts"])
    );
    for (formats, profile, ok) in [
        (vec![2], BOOTSTRAP_EXECUTION_PROFILE.0, false),
        (vec![1], [0; 32], false),
        (vec![1], BOOTSTRAP_EXECUTION_PROFILE.0, true),
    ] {
        let (mut s, mut m) = server.challenge().await;
        m.understands.push("parts".into());
        m.kind = ClientKind::Engine(CoreSupport {
            formats,
            profiles: vec![profile],
        });
        let reply = exchange(&mut s, m).await;
        if ok {
            let Control::Welcome { limits, .. } = reply else {
                panic!()
            };
            assert_eq!(
                limits.message,
                commonfabric_core_protocol::MAX_FRAME_BYTES as u32
            );
            assert_eq!(limits.max_event_bytes, Some(limits.message));
            assert_eq!(limits.max_value_bytes, Some(1_048_576));
        } else {
            assert!(matches!(
                reply,
                Control::Refused {
                    reason: Refused::UpdateRequired,
                    ..
                }
            ));
        }
    }
    server.shutdown().await;
}

#[tokio::test]
async fn a_signed_session_learns_the_membership_format_even_with_custom_offers() {
    use commonfabric_core_server::lifecycle::{D52_COMPACT, SIGNED_ACTS};
    let server = Server::start().await;
    for custom in [false, true] {
        if custom {
            server.sessions.set_features(Features {
                offers: vec!["base".into(), D52_COMPACT.into()],
                requires: vec!["base".into()],
            });
        }
        let (mut socket, mut open) = server.challenge().await;
        open.understands.push(SIGNED_ACTS.into());
        open.requires.push(D52_COMPACT.into());
        let Control::Welcome { offers, .. } = exchange(&mut socket, open).await else {
            panic!("expected a signed session");
        };
        assert_eq!(offers.iter().filter(|name| *name == SIGNED_ACTS).count(), 1);
    }
    server.shutdown().await;
}

/// An event that names others carries values of called instances (CLIENT-53).
#[tokio::test]
async fn a_session_can_name_unanswered_events_only_with_called_values() {
    use commonfabric_core_protocol::session::UNANSWERED_EVENTS;
    let server = Server::start().await;
    server.sessions.set_features(Features {
        offers: vec!["base".into()],
        requires: vec!["base".into()],
    });
    for called_values in [false, true] {
        let (mut socket, mut open) = server.challenge().await;
        open.understands.push(UNANSWERED_EVENTS.into());
        if called_values {
            open.understands.push("called-values".into());
        }
        let Control::Welcome { offers, .. } = exchange(&mut socket, open).await else {
            panic!("expected a session");
        };
        let named = offers.iter().any(|name| name == UNANSWERED_EVENTS);
        assert_eq!(named, called_values);
    }
    server.shutdown().await;
}

#[tokio::test]
async fn compact_withdrawal_closes_signed_sessions_and_refuses_new_ones() {
    use commonfabric_core_server::lifecycle::D52_COMPACT;
    let server = Server::start().await;
    let (mut socket, mut open) = server.challenge().await;
    open.requires.push(D52_COMPACT.into());
    assert!(
        matches!(exchange(&mut socket, open).await, Control::Welcome { offers, .. }
        if offers.iter().any(|name| name == D52_COMPACT))
    );
    let mut features = Features::default();
    features.offers.retain(|f| f != D52_COMPACT);
    server.sessions.set_features(features);
    assert_eq!(server.sessions.active(), 0);
    assert!(matches!(
        control(&mut socket).await,
        Control::Closing {
            reason: Closing::Features,
            ..
        }
    ));
    let (mut again, mut open) = server.challenge().await;
    open.requires.push(D52_COMPACT.into());
    assert!(
        matches!(exchange(&mut again, open).await, Control::Refused {
        reason: Refused::Features, features, ..
    } if features == [D52_COMPACT])
    );
    server.shutdown().await;
}

#[tokio::test]
async fn t_conn_3_retires_only_incompatible_sessions() {
    let server = Server::start().await;
    let (mut old, _) = server.reader().await;
    let (mut kept, mut m) = server.challenge().await;
    m.understands.push("parts".into());
    m.kind = ClientKind::Engine(CoreSupport {
        formats: vec![1],
        profiles: vec![BOOTSTRAP_EXECUTION_PROFILE.0],
    });
    m.understands.push("next".into());
    let welcome = exchange(&mut kept, m).await;
    assert!(matches!(welcome, Control::Welcome { .. }));
    kept.instance = old.instance;
    let request = event(&old, 1);
    server.sessions.set_features(Features {
        offers: vec!["base".into(), "next".into()],
        requires: vec!["base".into(), "next".into()],
    });
    assert!(matches!(
        control(&mut old).await,
        Control::Closing {
            reason: Closing::Features,
            ..
        }
    ));
    assert_eq!(server.sessions.active(), 1);
    let _ = old.send(Message::Binary(request.clone().into())).await;
    let (mut again, mut m) = server.challenge().await;
    m.understands.pop();
    assert!(
        matches!(exchange(&mut again,m).await,Control::Refused{reason:Refused::UpdateRequired,features,..} if features==["next"])
    );
    let ServerMessage::First(first) = subscribe(&mut kept, 1, None).await else {
        panic!()
    };
    assert_eq!(first.positions.space, 0);
    send(&mut kept, request).await;
    let ServerMessage::Frame(frame) = socket::receive(&mut kept).await else {
        panic!()
    };
    assert_eq!(frame.deltas[0].positions.space, 1);
    server.shutdown().await;
}

#[tokio::test]
async fn t_conn_4_nonce_is_single_use_and_bound_to_identity_and_authority() {
    let server = Server::start().await;
    let (mut first, m) = server.challenge().await;
    let (mut second, _) = server.challenge().await;
    assert!(matches!(
        exchange(&mut second, m.clone()).await,
        Control::Refused {
            reason: Refused::Authentication,
            ..
        }
    ));
    assert!(matches!(
        exchange(&mut first, m.clone()).await,
        Control::Welcome { .. }
    ));
    assert!(matches!(
        exchange(&mut first, m).await,
        Control::Refused {
            reason: Refused::Authentication,
            ..
        }
    ));
    for (server_id, authority) in [
        (key(98).did().to_string(), server.addr.to_string()),
        (key(99).did().to_string(), "elsewhere.test".to_string()),
    ] {
        let (mut s, m) = server.challenge_for(&server_id, &authority).await;
        assert!(matches!(
            exchange(&mut s, m).await,
            Control::Refused {
                reason: Refused::Authentication,
                ..
            }
        ));
    }
    for i in 0..4 {
        let (mut s, mut m) = server.challenge().await;
        match i {
            0 => *m.signature.last_mut().unwrap() ^= 1,
            1 => m.signing_key = key(2).public_key().to_vec(),
            2 => m.chain.push(vec![1]),
            _ => m.scope = Some(vec![]),
        }
        assert!(matches!(
            exchange(&mut s, m).await,
            Control::Refused {
                reason: Refused::Authentication,
                ..
            }
        ));
    }
    server.shutdown().await;
}

/// The refusal of an answer that came too late, or not at all.
fn late() -> Control {
    Control::Refused {
        reason: Refused::Unavailable,
        features: vec![],
        retry_after_ms: Some(1000),
    }
}

/// Asks for a challenge on the open connection `s`, and answers it as `open`.
async fn further(s: &mut Socket, server: &Server, open: &Open) -> Open {
    send(s, Further.encode()).await;
    let Control::Challenge {
        nonce, identity, ..
    } = control(s).await
    else {
        panic!("Expected a challenge")
    };
    Open {
        signature: open_proof(&key(1), &nonce, &identity, &server.addr.to_string()).unwrap(),
        ..open.clone()
    }
}

#[tokio::test]
async fn t_conn_4_a_connection_without_an_answer_is_refused_as_unavailable() {
    let lifetime = Duration::from_millis(50);
    let server = Server::run(tempfile::tempdir().unwrap(), 1, lifetime, 60000).await;
    let (mut silent, _) = server.challenge().await;
    assert_eq!(control(&mut silent).await, late());
    assert!(matches!(silent.next().await, Some(Ok(Message::Close(_)))));
    server.shutdown().await;
}

#[tokio::test]
async fn t_conn_4_a_late_further_answer_is_refused_once_as_unavailable() {
    // Every answer that has to be in time gets this long.
    let lifetime = Duration::from_secs(3);
    let server = Server::run(tempfile::tempdir().unwrap(), 1, lifetime, 60000).await;
    let (mut s, mut open) = server.challenge().await;
    open.understands.push(RELEASE_SESSION.into());
    let first = exchange(&mut s, open.clone()).await;
    let Control::Welcome { renewal_nonce, .. } = first else {
        panic!("Expected a welcome")
    };
    let refused = |reply| {
        matches!(
            reply,
            Control::Refused {
                reason: Refused::Authentication,
                ..
            }
        )
    };

    // A bad signature in time, and an `open` that no challenge precedes.
    let mut forged = further(&mut s, &server, &open).await;
    *forged.signature.last_mut().unwrap() ^= 1;
    assert!(refused(exchange(&mut s, forged.clone()).await));
    assert!(refused(exchange(&mut s, forged).await));

    // The server took its deadline before it sent the challenge, so the
    // deadline is past when the same time has gone by here.
    let answer = further(&mut s, &server, &open).await;
    tokio::time::sleep(lifetime).await;
    // A `further` that gets no challenge does not change the reason. Four
    // other connections hold every challenge that the server can have open.
    let mut others = Vec::new();
    for _ in 0..4 {
        others.push(server.challenge().await);
    }
    send(&mut s, Further.encode()).await;
    assert_eq!(control(&mut s).await, late());
    for (mut other, open) in others {
        assert!(matches!(
            exchange(&mut other, open).await,
            Control::Welcome { .. }
        ));
    }
    assert_eq!(exchange(&mut s, answer.clone()).await, late());
    assert!(refused(exchange(&mut s, answer.clone()).await));

    // Another challenge ends the wait for the late answer, whose nonce the
    // server still does not take.
    further(&mut s, &server, &open).await;
    assert!(refused(exchange(&mut s, answer).await));
    let fresh = further(&mut s, &server, &open).await;
    assert!(matches!(
        {
            send(&mut s, Control::Open(fresh).encode().unwrap()).await;
            control(&mut s).await
        },
        Control::Welcome { .. }
    ));

    // The first session has gone on.
    let renewal = Control::Renew {
        signature: key(1)
            .try_sign_cose(&renew_bytes(&renewal_nonce))
            .unwrap()
            .to_vec(),
    };
    send(&mut s, renewal.encode().unwrap()).await;
    assert!(matches!(control(&mut s).await, Control::Renewed { .. }));

    // The connection carries no session when the last challenge expires.
    further(&mut s, &server, &open).await;
    for session in [0, 1] {
        send(&mut s, release(session).unwrap()).await;
        assert!(matches!(control(&mut s).await, Control::Closing { .. }));
    }
    assert_eq!(control(&mut s).await, late());
    assert!(matches!(s.next().await, Some(Ok(Message::Close(_)))));
    server.shutdown().await;
}

#[tokio::test]
async fn t_conn_5_and_6_restart_replays_a_receipt_and_rejects_a_foreign_generation() {
    let server = Server::start().await;
    let (mut s, _) = server.reader().await;
    let ServerMessage::First(first) = subscribe(&mut s, 1, None).await else {
        panic!()
    };
    let request = event(&s, 8);
    let (mut peer, _) = server.reader().await;
    subscribe(&mut peer, 1, None).await;
    send(&mut s, request.clone()).await;
    assert!(matches!(
        socket::receive(&mut peer).await,
        ServerMessage::Frame(_)
    ));
    drop(s);
    let dir = server.shutdown().await;
    let server = Server::run(dir, 1, LIMIT, 60000).await;
    assert_eq!(server.sessions.active(), 0);
    let (mut s, _) = server.reader().await;
    let ServerMessage::First(restored) = subscribe(&mut s, 1, Some((42, first.positions))).await
    else {
        panic!()
    };
    assert_eq!(restored.seq, 1);
    assert_eq!(restored.positions.space, 1);
    send(&mut s, request).await;
    let ServerMessage::Frame(replay) = socket::receive(&mut s).await else {
        panic!()
    };
    assert_eq!(replay.outcomes[0].client_event_id, [42]);
    assert!(replay.deltas.is_empty());
    server.shutdown().await;
}

#[tokio::test]
async fn t_conn_6_restoring_an_older_file_exposes_the_regression_and_replays_once() {
    let initial = Server::start().await;
    let (mut s, _) = initial.reader().await;
    subscribe(&mut s, 1, None).await;
    let dir = initial.shutdown().await;
    let backup = dir.path().join("backup.sqlite");
    let database = installed::path(dir.path(), 1);
    fs::copy(&database, &backup).unwrap();

    let server = Server::run(dir, 1, LIMIT, 60000).await;
    let (mut s, _) = server.reader().await;
    subscribe(&mut s, 1, None).await;
    let request = event(&s, 8);
    send(&mut s, request.clone()).await;
    let ServerMessage::Frame(frame) = socket::receive(&mut s).await else {
        panic!()
    };
    let held = frame.deltas[0].positions;
    assert_eq!(held.space, 1);
    let dir = server.shutdown().await;

    // This restore deliberately omits the generation bump. The client has to
    // see the actual older position even though its generation still matches.
    for suffix in ["-wal", "-shm"] {
        let sidecar = format!("{}{suffix}", database.display());
        if std::path::Path::new(&sidecar).exists() {
            fs::remove_file(sidecar).unwrap();
        }
    }
    fs::copy(backup, database).unwrap();
    let server = Server::run(dir, 1, LIMIT, 60000).await;
    let (mut s, _) = server.reader().await;
    let response = subscribe(&mut s, 1, Some((0, held))).await;
    let ServerMessage::First(older) = response else {
        panic!("{response:?}")
    };
    assert_eq!(older.positions.space, 0);
    let ServerMessage::First(fresh) = subscribe(&mut s, 2, None).await else {
        panic!()
    };
    assert_eq!(fresh.positions, older.positions);
    send(&mut s, request.clone()).await;
    let ServerMessage::Frame(applied) = socket::receive(&mut s).await else {
        panic!()
    };
    assert_eq!(applied.deltas[0].positions.space, 1);
    send(&mut s, request).await;
    let ServerMessage::Frame(replay) = socket::receive(&mut s).await else {
        panic!()
    };
    assert_eq!(replay.outcomes, applied.outcomes);
    assert!(replay.deltas.is_empty());
    server.shutdown().await;
}

/// Any identity can open a session with the deployment, so each space has to
/// check its own access.
#[tokio::test]
async fn a_signed_in_nonmember_cannot_read_the_bootstrap_of_a_space() {
    let server = Server::start().await;
    let (_member, _) = server.reader().await;
    let (_outsider, token) = socket::open_engine(format!("ws://{}/ws", server.addr), 98).await;
    let (status, body) = get_with_bearer(
        server.addr,
        &format!("{}/api/bootstrap", installed::prefix(1)),
        Some(&hex(&token)),
    )
    .await;
    assert_eq!(status, 404);
    assert!(body.is_empty());
    server.shutdown().await;
}

#[tokio::test]
async fn t_conn_7_renewal_keeps_sequence_and_expires_the_header_token() {
    let server = Server::start().await;
    let (mut s, welcome) = server.reader().await;
    let Control::Welcome {
        token,
        renewal_nonce,
        expires,
        ..
    } = welcome
    else {
        panic!()
    };
    assert_eq!(
        get(
            server.addr,
            &format!("{}/api/bootstrap", installed::prefix(1))
        )
        .await
        .0,
        401
    );
    assert_eq!(
        get(
            server.addr,
            &format!(
                "{}/api/bootstrap?token={}",
                installed::prefix(1),
                hex(&token)
            )
        )
        .await
        .0,
        401
    );
    assert!(matches!(subscribe(&mut s,1,None).await,ServerMessage::First(f) if f.seq==1));
    let (mut other, other_welcome) = server.connect().await;
    let Control::Welcome {
        token: other_token, ..
    } = other_welcome
    else {
        panic!()
    };
    assert_ne!(token, other_token);
    let path = format!("/api/source/{}", hex(&executable_hash(&plan()).unwrap().0));
    assert_eq!(
        get_with_bearer(server.addr, &path, Some(&hex(&other_token)))
            .await
            .0,
        404
    );
    other.close(None).await.unwrap();
    let renewal = Control::Renew {
        signature: key(1)
            .try_sign_cose(&renew_bytes(&renewal_nonce))
            .unwrap()
            .to_vec(),
    }
    .encode()
    .unwrap();
    send(&mut s, renewal.clone()).await;
    assert!(
        matches!(control(&mut s).await,Control::Renewed{renewal_nonce:n,expires:e} if n!=renewal_nonce && e>expires)
    );
    let request = event(&s, 1);
    send(&mut s, request).await;
    assert!(
        matches!(socket::receive(&mut s).await,ServerMessage::Frame(f) if f.seq==2 && f.deltas.len()==1)
    );
    send(&mut s, renewal).await;
    assert!(matches!(
        control(&mut s).await,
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
    server.shutdown().await;

    let server = Server::run(tempfile::tempdir().unwrap(), 1, LIMIT, 100).await;
    let (mut s, welcome) = server.connect().await;
    let Control::Welcome { token, .. } = welcome else {
        panic!()
    };
    assert!(matches!(
        control(&mut s).await,
        Control::Closing {
            reason: Closing::Expired,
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
    server.shutdown().await;
}

#[tokio::test]
async fn a_socket_can_request_smaller_deliveries_without_compressing_the_handshake() {
    let mut server = Server::start().await;
    server.deflate = true;
    let (mut s, _) = server.reader().await;
    subscribe(&mut s, 1, None).await;
    let request = event(&s, 64 * 1024);
    send(&mut s, request).await;
    let packet = packet(&mut s).await;
    assert_eq!(packet[0], 0);
    assert!(packet.len() < 4096);
    let bytes = miniz_oxide::inflate::decompress_to_vec_zlib(&packet[5..]).unwrap();
    assert_eq!(packet[1..5], (bytes.len() as u32).to_le_bytes());
    assert!(bytes.len() > 64 * 1024);
    let ServerMessage::Frame(frame) = ServerMessage::decode(&bytes).unwrap() else {
        panic!()
    };
    assert_eq!(frame.seq, 2);
    assert_eq!(frame.deltas[0].sub_id, 1);
    assert_eq!(frame.outcomes[0].client_event_id, [42]);
    server.shutdown().await;
}

#[tokio::test]
async fn t_conn_11_overflow_keeps_outcomes_and_replaces_both_windows_in_order() {
    let server = Server::start().await;
    let (mut s, _) = server.reader().await;
    subscribe(&mut s, 1, None).await;
    subscribe(&mut s, 2, None).await;
    let request = event(&s, 64 * 1024);
    send(&mut s, request).await;
    let ServerMessage::Frame(frame) = socket::receive(&mut s).await else {
        panic!()
    };
    assert_eq!(frame.seq, 3);
    assert!(frame.deltas.is_empty());
    assert_eq!(frame.outcomes[0].client_event_id, [42]);
    for id in 1..=2 {
        let ServerMessage::Frame(delta) = socket::receive(&mut s).await else {
            panic!()
        };
        assert_eq!(delta.deltas[0].sub_id, id);
        let ServerMessage::First(first) = ServerMessage::decode(&packet(&mut s).await).unwrap()
        else {
            panic!()
        };
        assert_eq!(first.seq, 3 + 2 * u64::from(id));
        assert_eq!(first.sub_id, id);
        assert_eq!(first.positions.space, 1);
    }
    assert_eq!(server.sessions.active(), 1);
    server.shutdown().await;
}

#[tokio::test]
async fn t_conn_12_description_is_signed_and_independent_of_spaces() {
    let mut observations = vec![];
    for id in [1, 2] {
        let server = Server::run(tempfile::tempdir().unwrap(), id, LIMIT, 60000).await;
        let (status, body) = get(server.addr, "/.well-known/cf-server").await;
        assert_eq!(status, 200);
        // The members of every object are in the order of their names.
        let text = std::str::from_utf8(&body).unwrap();
        assert!(text.starts_with(r#"{"builds":["#));
        assert!(text.contains(r#","header":{"jwk":{"alg":"ML-DSA-65","kty":"AKP","pub":""#));
        assert!(text.contains(r#""}},"identity":"did:peer:3"#));
        let mut description: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(description.as_object().unwrap().len(), 12);
        assert_eq!(
            description["compiler"]["version"],
            commonfabric_core_compiler::VERSION.to_string()
        );
        // A JSON Web Signature whose protected header is
        // `{"alg":"ML-DSA-65"}`, with the deployment's key beside it.
        assert_eq!(description["protected"], "eyJhbGciOiJNTC1EU0EtNjUifQ");
        assert_eq!(
            description["header"],
            json!({ "jwk": {
                "kty": "AKP",
                "alg": "ML-DSA-65",
                "pub": jose::base64url(key(99).public_key()),
            } })
        );
        assert_eq!(description["signature"].as_str().unwrap().len(), 4412);
        assert!(verify_description("wrong", &mut description.clone()).is_err());
        // Another key, a header or a key that names another algorithm, a
        // header or a key with a member of its own, and a description signed
        // the earlier way.
        type Change = fn(&mut serde_json::Value);
        let cases: [(Change, IdentityError); 7] = [
            (
                |other| other["header"]["jwk"]["pub"] = json!(jose::base64url(key(1).public_key())),
                IdentityError::InvalidSignature,
            ),
            (
                |other| other["protected"] = json!("eyJhbGciOiJNTC1EU0EtODcifQ"),
                IdentityError::UnsupportedAlgorithm,
            ),
            (
                |other| other["header"]["jwk"]["alg"] = json!("ML-DSA-87"),
                IdentityError::UnsupportedAlgorithm,
            ),
            (
                |other| other["header"]["jwk"]["kty"] = json!("OKP"),
                IdentityError::UnsupportedAlgorithm,
            ),
            (
                |other| other["header"]["jwk"]["kid"] = json!("deployment"),
                IdentityError::InvalidSignature,
            ),
            (
                |other| other["header"]["alg"] = json!("ML-DSA-65"),
                IdentityError::InvalidSignature,
            ),
            (
                |other| {
                    let members = other.as_object_mut().unwrap();
                    members.remove("protected");
                    members.remove("header");
                    members.insert("key".into(), json!(hex(key(99).public_key())));
                },
                IdentityError::InvalidSignature,
            ),
        ];
        for (change, error) in cases {
            let mut other = description.clone();
            change(&mut other);
            assert_eq!(
                verify_description(&server.addr.to_string(), &mut other),
                Err(error)
            );
        }
        verify_description(&server.addr.to_string(), &mut description).unwrap();
        assert_eq!(description["identity"], key(99).did().as_str());
        assert_eq!(
            description["offers"],
            json!([
                "base",
                "acts-for-write-bound",
                "lock-edits",
                "d52-compact",
                "parts",
                "first-view",
                "held-plans",
                "editor-occurrence",
                "event-provenance",
                "signed-acts"
            ])
        );
        let (mut socket, welcome) = server.connect().await;
        let Control::Welcome {
            principal,
            limits,
            retry_window_ms,
            ..
        } = welcome
        else {
            panic!()
        };
        let mut refusals = Vec::new();
        for reason in [
            Refused::Features,
            Refused::UpdateRequired,
            Refused::Authentication,
        ] {
            let (mut denied, mut m) = server.challenge().await;
            match reason {
                Refused::Features => m.requires.push("unsupported".into()),
                Refused::UpdateRequired => m.understands.clear(),
                Refused::Authentication => *m.signature.last_mut().unwrap() ^= 1,
                Refused::Unavailable => unreachable!(),
            }
            let refusal = exchange(&mut denied, m).await;
            assert!(matches!(refusal, Control::Refused { reason: actual, .. } if actual == reason));
            refusals.push(refusal);
        }
        // Hold all four challenge slots. The next upgrade has to terminate
        // with a retry time, regardless of which spaces this deployment holds.
        let mut pending = Vec::new();
        let mut challenges = Vec::new();
        for _ in 0..4 {
            let mut connection = server.upgrade().await;
            let Control::Challenge {
                identity,
                offers,
                requires,
                ..
            } = control(&mut connection).await
            else {
                panic!()
            };
            challenges.push((identity, offers, requires));
            pending.push(connection);
        }
        let mut busy = server.upgrade().await;
        let unavailable = control(&mut busy).await;
        assert!(matches!(
            unavailable,
            Control::Refused {
                reason: Refused::Unavailable,
                retry_after_ms: Some(1..),
                ..
            }
        ));
        assert!(matches!(busy.next().await, Some(Ok(Message::Close(_)))));
        refusals.push(unavailable);
        drop(pending);
        observations.push((
            description,
            get(server.addr, "/health").await,
            principal,
            limits,
            retry_window_ms,
            challenges,
            refusals,
            get(
                server.addr,
                &format!("{}/api/bootstrap", installed::prefix(1)),
            )
            .await,
        ));
        server.shutdown().await;
        assert!(matches!(
            control(&mut socket).await,
            Control::Closing {
                reason: Closing::Restart,
                ..
            }
        ));
    }
    assert_eq!(observations[0], observations[1]);
}
