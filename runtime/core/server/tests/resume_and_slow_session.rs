//! Exercises retained and replacement windows through signed loopback sockets.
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

use std::{fs, net::SocketAddr, time::Instant};

use commonfabric_core_abi::Core;
use commonfabric_core_exec::{Datum, Value};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{
    HostResult, auth::Auth, http::serve_directory, protocol::*, queue::Limits,
};
use futures_util::SinkExt;
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::tungstenite::Message;

use socket::*;

const DATA: FieldId = FieldId(2);

/// Each insert carries a distinct byte string so a redundant row is observable.
fn plan() -> ExecutablePlan {
    let mut plan = fixture::fixture();
    let bytes = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Bytes);
    let TypeDef::Row { fields } = &mut plan.types[fixture::ROW.0 as usize] else {
        unreachable!()
    };
    fields.insert(DATA, fixture::field(bytes));
    let relation = plan.relations.get_mut(&fixture::REL).unwrap();
    let mut field = relation.fields[&fixture::KEY].clone();
    field.ty = fixture::field(bytes);
    relation.fields.insert(DATA, field);
    let value = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: bytes,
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
    dir: tempfile::TempDir,
    addr: SocketAddr,
    hash: PlanHash,
    instance: [u8; 32],
    stop: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
}

impl Server {
    async fn start() -> Self {
        Self::open(tempfile::tempdir().unwrap()).await
    }

    async fn open(dir: tempfile::TempDir) -> Self {
        Self::configured(dir, Scope::PerSpace, Limits::default().max_outbound_bytes).await
    }

    async fn configured(dir: tempfile::TempDir, scope: Scope, max_outbound_bytes: usize) -> Self {
        let public = dir.path().join("public");
        fs::create_dir_all(&public).unwrap();
        let mut plan = plan();
        plan.relations.get_mut(&fixture::REL).unwrap().scope = scope;
        let hash = executable_hash(&plan).unwrap();
        let instance = installed::root(dir.path(), 1, &key(1), &plan);
        installed::writer(dir.path(), 1, 2);
        let auth = Auth::new(
            key(99),
            commonfabric_core_server::lifecycle::SessionConfig {
                limits: Limits {
                    max_outbound_messages: 1,
                    max_outbound_bytes,
                    ..Default::default()
                },
                ..Default::default()
            },
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            auth,
            dir.path().join("spaces"),
            Default::default(),
            Default::default(),
            async {
                let _ = done.await;
            },
        ));
        Self {
            dir,
            addr,
            hash,
            instance,
            stop,
            task,
        }
    }

    async fn stop(self) -> tempfile::TempDir {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
        self.dir
    }

    async fn socket(&self, signer: u8) -> Socket {
        let mut socket = authenticate_url(format!("ws://{}/ws", self.addr), signer).await;
        socket.instance = self.instance;
        socket
    }

    async fn subscribe(
        &self,
        socket: &mut Socket,
        sub_id: u32,
        positions: Option<Positions>,
    ) -> ServerMessage {
        self.request_window(
            socket,
            sub_id,
            if positions.is_some() { 2 } else { 1 },
            positions,
        )
        .await
    }

    async fn request_window(
        &self,
        socket: &mut Socket,
        sub_id: u32,
        request_id: u32,
        positions: Option<Positions>,
    ) -> ServerMessage {
        let request = ClientMessage::Subscribe(SubscribeMessage {
            sub_id,
            request_id,
            space: installed::id(1).to_vec(),
            instance: self.instance.to_vec(),
            view: fixture::VIEW.0,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 128,
            },
            held_plan_hashes: if positions.is_some() {
                vec![self.hash.0]
            } else {
                vec![]
            },
            positions,
            include_changes: false,
            session_values: vec![],
        });
        socket
            .send(Message::Binary(request.encode().unwrap().into()))
            .await
            .unwrap();
        receive(socket).await
    }

    async fn first(&self, signer: u8) -> (Socket, FirstMessage) {
        let mut socket = self.socket(signer).await;
        let ServerMessage::First(first) = self.subscribe(&mut socket, 1, None).await else {
            panic!("Missing baseline")
        };
        (socket, first)
    }

    async fn commit(&self, writer: &mut Socket, id: u8, size: usize) -> FrameMessage {
        let mut event = browser_event(writer, 1, self.hash, &[id]);
        event.arguments.insert(
            DATA.0,
            Datum::new(
                Value::Bytes(Bytes(vec![id; size])),
                LabelDictionary::new().public(),
            ),
        );
        writer
            .send(Message::Binary(Core::encode_event(&event).unwrap().into()))
            .await
            .unwrap();
        let ServerMessage::Frame(frame) = receive(writer).await else {
            panic!("Missing outcome")
        };
        assert_eq!(frame.outcomes.len(), 1);
        assert_eq!(frame.outcomes[0].client_event_id, [id]);
        let Outcome::Receipt(receipt) = &frame.replies[0].kind else {
            panic!("Missing durable receipt")
        };
        assert_eq!(receipt.event.as_deref(), Some([id].as_slice()));
        assert!(
            matches!(&receipt.disposition,
                Disposition::Committed { minted, .. } if minted.len() == 1
            ),
            "{receipt:?}"
        );
        frame
    }
}

fn apply(client: &mut Core, message: ServerMessage) {
    let reply = client.deliver(&message.encode().unwrap());
    assert!(
        reply.starts_with(b"CRAB\x01\0"),
        "Browser rejected delivery {reply:?}"
    );
}

fn contains(bytes: &[u8], id: u8) -> bool {
    bytes.windows(64).any(|w| w == [id; 64])
}

/// The whole window comes back on a new connection, and replaces what the
/// client held. The plan that the client names is not sent again.
#[tokio::test]
async fn t_server_18_a_new_connection_gets_the_whole_window() {
    let server = Server::start().await;
    let (mut writer, _) = server.first(2).await;
    server.commit(&mut writer, 11, 128).await;
    let (mut reader, first) = server.first(1).await;
    let held = first.positions;
    let mut client = Core::default();
    apply(&mut client, ServerMessage::First(first));
    apply(&mut client, server.subscribe(&mut reader, 2, None).await);
    drop(reader);
    server.commit(&mut writer, 12, 128).await;

    let mut reader = server.socket(1).await;
    let (_, expected) = server.first(1).await;
    // The host numbers deliveries to the retained core across connections.
    let mut seq = 2;
    for sub_id in [1, 2] {
        let ServerMessage::First(mut first) =
            server.subscribe(&mut reader, sub_id, Some(held)).await
        else {
            panic!("Expected the whole window")
        };
        assert_eq!((first.sub_id, first.request_id), (sub_id, 2));
        assert_eq!(first.dictionaries.plans, 0u32.to_le_bytes());
        assert_eq!(first.rows, expected.rows);
        assert!(contains(&first.rows, 11) && contains(&first.rows, 12));
        seq += 1;
        first.seq = seq;
        apply(&mut client, ServerMessage::First(first));
    }
    server.commit(&mut writer, 13, 128).await;
    let ServerMessage::Frame(mut next) = receive(&mut reader).await else {
        panic!("Expected both windows to stay subscribed")
    };
    assert_eq!(next.deltas.len(), 2);
    next.seq = 5;
    apply(&mut client, ServerMessage::Frame(next));
    server.stop().await;
}

/// The answer must not depend on the numbers that a client sends, or a client
/// could try them until it finds the position of the space (CLIENT-15).
#[tokio::test]
async fn t_server_18_stated_positions_do_not_change_the_answer() {
    let server = Server::start().await;
    let (mut writer, _) = server.first(2).await;
    for id in [11, 12] {
        server.commit(&mut writer, id, 128).await;
    }
    let mut answers = vec![];
    for space in [0, 1, 2, 3, u64::MAX] {
        for user in [None, Some(0), Some(1), Some(u64::MAX)] {
            let mut reader = server.socket(1).await;
            let positions = Some(Positions { space, user });
            let reply = server.subscribe(&mut reader, 1, positions).await;
            let ServerMessage::First(mut first) = reply else {
                panic!("Expected the whole window")
            };
            // The identifiers name the session, which is new each time.
            first.dictionaries.identifiers.clear();
            answers.push(first);
        }
    }
    assert!(answers.iter().all(|answer| *answer == answers[0]));
    server.stop().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn t_server_6_slow_session_resyncs_without_closing_or_stalling_peers() {
    timeout(LIMIT, slow_session())
        .await
        .expect("Peer or recovery stalled");
}

async fn slow_session() {
    let server = Server::start().await;
    let (mut slow, initial) = server.first(1).await;
    let mut client = Core::default();
    apply(&mut client, ServerMessage::First(initial));
    let (mut writer, _) = server.first(2).await;
    let mut worst = std::time::Duration::ZERO;
    const BATCHES: u8 = 48;
    for id in 1..=BATCHES {
        let start = Instant::now();
        let frame = server.commit(&mut writer, id, 192 * 1024).await;
        worst = worst.max(start.elapsed());
        assert_eq!(frame.seq, u64::from(id) + 1);
        let told = Positions {
            space: Positions::TOLD,
            user: Some(Positions::TOLD),
        };
        assert_eq!(frame.deltas[0].positions, told);
    }
    eprintln!("{BATCHES} peer commits, longest round trip {worst:?}");
    let mut seq = 1;
    let mut received = 0;
    while received < BATCHES {
        seq += 1;
        let delivery = receive(&mut slow).await;
        match &delivery {
            ServerMessage::Frame(frame) => {
                assert_eq!(frame.seq, seq);
                let [delta] = frame.deltas.as_slice() else {
                    panic!("Expected one window")
                };
                assert_eq!(delta.request_id, None);
                received += 1;
                assert!(contains(&delta.delta, received), "A change is missing");
            }
            ServerMessage::First(first) => {
                assert_eq!(first.seq, seq);
                let (_, fresh) = server.first(1).await;
                assert_eq!(first.rows.len(), fresh.rows.len());
                assert_eq!(first.rows, fresh.rows);
                received = BATCHES;
            }
            _ => panic!("Unexpected slow session reply"),
        }
        apply(&mut client, delivery);
    }
    let peer = server.commit(&mut writer, BATCHES + 1, 128).await;
    let next = receive(&mut slow).await;
    let ServerMessage::Frame(frame) = &next else {
        panic!("Expected incremental delivery")
    };
    assert_eq!(frame.seq, seq + 1);
    assert_eq!(frame.deltas, peer.deltas);
    apply(&mut client, next);
    server.stop().await;
}

#[tokio::test]
async fn resume_uses_the_viewers_partition_and_excludes_other_users_writes() {
    let server = Server::configured(
        tempfile::tempdir().unwrap(),
        Scope::PerUser,
        MAX_FRAME_BYTES,
    )
    .await;
    let (mut writer, _) = server.first(1).await;
    server.commit(&mut writer, 21, 128).await;
    let (reader, first) = server.first(1).await;
    drop(reader);
    let (mut other, _) = server.first(2).await;
    server.commit(&mut other, 22, 128).await;
    server.commit(&mut writer, 23, 128).await;
    let mut reader = server.socket(1).await;
    let ServerMessage::First(first) = server
        .subscribe(&mut reader, 1, Some(first.positions))
        .await
    else {
        panic!("Missing window")
    };
    assert!(contains(&first.rows, 21) && contains(&first.rows, 23));
    assert!(!contains(&first.rows, 22));
    server.stop().await;
}

#[tokio::test]
async fn byte_overflow_preserves_the_outcome_and_replaces_each_window() {
    timeout(LIMIT, async {
        let server =
            Server::configured(tempfile::tempdir().unwrap(), Scope::PerSpace, 96 * 1024).await;
        let (mut writer, _) = server.first(1).await;
        let ServerMessage::First(second) = server.subscribe(&mut writer, 2, None).await else {
            panic!()
        };
        assert_eq!(second.seq, 2);
        // Each window fits by itself. The combined delta exceeds the budget.
        let outcome = server.commit(&mut writer, 31, 64 * 1024).await;
        assert_eq!(outcome.seq, 3);
        assert!(outcome.deltas.is_empty());
        let (_, fresh) = server.first(1).await;
        for id in [1, 2] {
            let ServerMessage::First(first) = receive(&mut writer).await else {
                panic!("Missing resync")
            };
            assert_eq!(first.seq, u64::from(id) + 3);
            assert_eq!(first.sub_id, id);
            assert_eq!(first.rows, fresh.rows);
        }
        let frame = server.commit(&mut writer, 32, 128).await;
        assert_eq!(frame.seq, 6);
        assert_eq!(frame.deltas.len(), 2);
        server.stop().await;
    })
    .await
    .expect("One-slot recovery stalled");
}

#[tokio::test]
async fn replacement_larger_than_the_queue_goes_to_the_waiting_writer() {
    timeout(LIMIT, async {
        const BUDGET: usize = 32 * 1024;
        let server =
            Server::configured(tempfile::tempdir().unwrap(), Scope::PerSpace, BUDGET).await;
        let (mut writer, initial) = server.first(1).await;
        let mut client = Core::default();
        apply(&mut client, ServerMessage::First(initial));
        let outcome = server.commit(&mut writer, 41, 64 * 1024).await;
        assert!(outcome.deltas.is_empty());
        apply(&mut client, ServerMessage::Frame(outcome));
        let replacement = receive(&mut writer).await;
        let ServerMessage::First(first) = &replacement else {
            panic!("Missing replacement")
        };
        assert_eq!(first.seq, 3);
        assert!(first.rows.len() > BUDGET && contains(&first.rows, 41));
        apply(&mut client, replacement);
        let next = server.commit(&mut writer, 42, 128).await;
        assert_eq!(next.seq, 4);
        assert!(contains(&next.deltas[0].delta, 42));
        server.stop().await;
    })
    .await
    .expect("Oversized replacement stalled");
}
