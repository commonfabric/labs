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
use commonfabric_core_store::{binding::Store, log::trim_batch_log};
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
        self.send(writer, id, size).await;
        Self::outcome(writer, id).await
    }

    async fn send(&self, writer: &mut Socket, id: u8, size: usize) {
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
    }

    async fn outcome(writer: &mut Socket, id: u8) -> FrameMessage {
        let ServerMessage::Frame(frame) = receive(writer).await else {
            panic!("Missing outcome")
        };
        assert_eq!(frame.outcomes.len(), 1);
        assert_eq!(frame.outcomes[0].client_event_id, event_id(&[id]));
        let Outcome::Receipt(receipt) = &frame.replies[0].kind else {
            panic!("Missing durable receipt")
        };
        assert_eq!(receipt.event, Some(event_id(&[id])));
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

#[tokio::test]
async fn t_server_18_resume_sends_incremental_changes_when_retained() {
    let server = Server::start().await;
    let (mut writer, _) = server.first(2).await;
    server.commit(&mut writer, 11, 128).await;
    let (reader, first) = server.first(1).await;
    drop(reader);
    assert!(contains(&first.rows, 11));
    server.commit(&mut writer, 12, 128).await;
    let head = server.commit(&mut writer, 13, 128).await.deltas[0].positions;
    let mut reader = server.socket(1).await;
    let ServerMessage::Frame(mut frame) = server
        .subscribe(&mut reader, 1, Some(first.positions))
        .await
    else {
        panic!("Expected retained delta")
    };
    assert_eq!(frame.seq, 1);
    assert_eq!(frame.dictionaries.plans, 0u32.to_le_bytes());
    let [delta] = frame.deltas.as_slice() else {
        panic!("Expected one subscription")
    };
    assert_eq!(delta.request_id, Some(2));
    assert_eq!(delta.positions, head);
    assert!(!contains(&delta.delta, 11));
    for id in [12, 13] {
        assert!(contains(&delta.delta, id));
    }
    let (_, fresh) = server.first(1).await;
    assert_eq!(fresh.positions, head);
    for id in [11, 12, 13] {
        assert_eq!(
            contains(&first.rows, id) || contains(&delta.delta, id),
            contains(&fresh.rows, id)
        );
    }
    let mut client = Core::default();
    apply(&mut client, ServerMessage::First(first));
    // The host numbers deliveries to the retained core across connections.
    frame.seq = 2;
    apply(&mut client, ServerMessage::Frame(frame));
    server.commit(&mut writer, 14, 128).await;
    let ServerMessage::Frame(mut next) = receive(&mut reader).await else {
        panic!()
    };
    assert_eq!(next.seq, 2);
    assert!(contains(&next.deltas[0].delta, 14));
    next.seq = 3;
    apply(&mut client, ServerMessage::Frame(next));
    server.stop().await;
}

#[tokio::test]
async fn reconnect_replaces_one_window_and_resumes_its_sibling() {
    let server = Server::start().await;
    let (mut writer, _) = server.first(2).await;
    server.commit(&mut writer, 11, 128).await;
    let (mut reader, first) = server.first(1).await;
    let mut client = Core::default();
    let held = first.positions;
    apply(&mut client, ServerMessage::First(first));
    apply(&mut client, server.subscribe(&mut reader, 2, None).await);
    drop(reader);
    server.commit(&mut writer, 12, 128).await;

    let mut reader = server.socket(1).await;
    let ServerMessage::First(mut fresh) = server.request_window(&mut reader, 1, 2, None).await
    else {
        panic!("Expected a replacement baseline")
    };
    fresh.seq = 3;
    apply(&mut client, ServerMessage::First(fresh));
    let ServerMessage::Frame(mut resume) = server.subscribe(&mut reader, 2, Some(held)).await
    else {
        panic!("Expected a sibling catch-up")
    };
    assert_eq!(resume.deltas[0].sub_id, 2);
    assert!(contains(&resume.deltas[0].delta, 12));
    resume.seq = 4;
    apply(&mut client, ServerMessage::Frame(resume));
    server.commit(&mut writer, 13, 128).await;
    let ServerMessage::Frame(mut next) = receive(&mut reader).await else {
        panic!("Expected both windows to stay subscribed")
    };
    assert_eq!(next.deltas.len(), 2);
    next.seq = 5;
    apply(&mut client, ServerMessage::Frame(next));
    server.stop().await;
}

#[tokio::test]
async fn t_server_18_resume_at_head_rechecks_the_window_and_reuses_the_plan() {
    let server = Server::start().await;
    let (mut writer, _) = server.first(2).await;
    server.commit(&mut writer, 11, 128).await;
    let (reader, first) = server.first(1).await;
    drop(reader);
    let mut reader = server.socket(1).await;
    let ServerMessage::First(mut fresh) = server
        .subscribe(&mut reader, 1, Some(first.positions))
        .await
    else {
        panic!("Expected a checked baseline")
    };
    assert_eq!(fresh.seq, 1);
    assert_eq!(fresh.sub_id, 1);
    assert_eq!(fresh.request_id, 2);
    assert_eq!(fresh.positions, first.positions);
    assert_eq!(fresh.dictionaries.plans, 0u32.to_le_bytes());
    assert!(contains(&fresh.rows, 11));
    let mut client = Core::default();
    apply(&mut client, ServerMessage::First(first));
    fresh.seq = 2;
    apply(&mut client, ServerMessage::First(fresh));
    server.stop().await;
}

#[tokio::test]
async fn t_server_18_stale_or_unretained_position_falls_back_to_full_window() {
    let server = Server::start().await;
    let (mut writer, initial) = server.first(2).await;
    server.commit(&mut writer, 11, 128).await;
    server.commit(&mut writer, 12, 128).await;
    let dir = server.stop().await;
    let mut store = Store::open(installed::path(dir.path(), 1)).unwrap();
    while trim_batch_log(&mut store, 3).unwrap() < 3 {}
    store.park().unwrap();
    let server = Server::open(dir).await;
    let (_, fresh) = server.first(1).await;
    for positions in [
        initial.positions,
        Positions {
            space: fresh.positions.space + 1,
            ..fresh.positions
        },
        Positions {
            user: Some(1),
            ..fresh.positions
        },
        Positions {
            user: None,
            ..fresh.positions
        },
    ] {
        let mut reader = server.socket(1).await;
        let ServerMessage::First(first) = server.subscribe(&mut reader, 1, Some(positions)).await
        else {
            panic!("Expected replacement")
        };
        assert_eq!(first.positions, fresh.positions);
        assert_eq!(first.rows, fresh.rows);
        assert!(contains(&first.rows, 11) && contains(&first.rows, 12));
    }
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
    let base = initial.positions.space;
    let mut client = Core::default();
    apply(&mut client, ServerMessage::First(initial));
    let (mut writer, _) = server.first(2).await;
    let mut worst = std::time::Duration::ZERO;
    let mut head = None;
    const BATCHES: u8 = 48;
    for id in 1..=BATCHES {
        let start = Instant::now();
        let frame = server.commit(&mut writer, id, 192 * 1024).await;
        worst = worst.max(start.elapsed());
        assert_eq!(frame.seq, u64::from(id) + 1);
        assert_eq!(frame.deltas[0].positions.space, base + u64::from(id));
        head = Some(frame.deltas[0].positions);
    }
    eprintln!("{BATCHES} peer commits, longest round trip {worst:?}");
    let mut seq = 1;
    let mut previous = base;
    let mut skipped = 0;
    loop {
        seq += 1;
        let delivery = receive(&mut slow).await;
        match &delivery {
            ServerMessage::Frame(frame) => {
                assert_eq!(frame.seq, seq);
                let delta = &frame.deltas[0];
                let current = delta.positions.space;
                skipped += current - previous - 1;
                assert_eq!(delta.request_id, None);
                for id in previous + 1..=current {
                    let marker = [(id - base) as u8; 64];
                    assert!(delta.delta.chunks(64).any(|chunk| chunk == marker));
                }
                previous = current;
            }
            ServerMessage::First(first) => {
                assert_eq!(first.seq, seq);
                assert_eq!(Some(first.positions), head);
                assert!(skipped > 0, "The socket did not experience backpressure");
                assert_eq!(previous, first.positions.space, "Live host missed a delta");
                let (_, fresh) = server.first(1).await;
                assert_eq!(first.rows.len(), fresh.rows.len());
                assert_eq!(first.rows, fresh.rows);
                apply(&mut client, delivery);
                break;
            }
            _ => panic!("Unexpected slow session reply"),
        }
        apply(&mut client, delivery);
        if previous == base + u64::from(BATCHES) && skipped == 0 {
            break;
        }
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
    let head = server.commit(&mut writer, 23, 128).await.deltas[0].positions;
    assert_eq!(head.space, first.positions.space);
    assert!(head.user > first.positions.user);
    let mut reader = server.socket(1).await;
    let ServerMessage::Frame(frame) = server
        .subscribe(&mut reader, 1, Some(first.positions))
        .await
    else {
        panic!("Missing user delta")
    };
    let delta = &frame.deltas[0];
    assert_eq!(delta.positions, head);
    assert!(!contains(&delta.delta, 21));
    assert!(!contains(&delta.delta, 22));
    assert!(contains(&delta.delta, 23));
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
        server.send(&mut writer, 31, 64 * 1024).await;
        let mut replaced = vec![];
        for id in [1, 2] {
            let ServerMessage::Frame(catch_up) = receive(&mut writer).await else {
                panic!("Missing live catch-up")
            };
            assert_eq!(catch_up.seq, 2 * u64::from(id) + 1);
            assert_eq!(catch_up.deltas[0].sub_id, id);
            assert!(contains(&catch_up.deltas[0].delta, 31));
            let ServerMessage::First(first) = receive(&mut writer).await else {
                panic!("Missing resync")
            };
            assert_eq!(first.seq, 2 * u64::from(id) + 2);
            assert_eq!(first.sub_id, id);
            replaced.push(first);
        }
        let outcome = Server::outcome(&mut writer, 31).await;
        assert_eq!(outcome.seq, 7);
        assert!(outcome.deltas.is_empty());
        let (_, fresh) = server.first(1).await;
        for first in replaced {
            assert_eq!(first.positions, fresh.positions);
            assert_eq!(first.rows, fresh.rows);
        }
        let frame = server.commit(&mut writer, 32, 128).await;
        assert_eq!(frame.seq, 8);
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
        server.send(&mut writer, 41, 64 * 1024).await;
        let catch_up = receive(&mut writer).await;
        assert!(matches!(&catch_up, ServerMessage::Frame(f) if f.seq == 2));
        apply(&mut client, catch_up);
        let replacement = receive(&mut writer).await;
        let ServerMessage::First(first) = &replacement else {
            panic!("Missing replacement")
        };
        assert_eq!(first.seq, 3);
        assert!(first.rows.len() > BUDGET && contains(&first.rows, 41));
        apply(&mut client, replacement);
        let outcome = Server::outcome(&mut writer, 41).await;
        assert!(outcome.deltas.is_empty());
        apply(&mut client, ServerMessage::Frame(outcome));
        let next = server.commit(&mut writer, 42, 128).await;
        assert_eq!(next.seq, 5);
        assert!(contains(&next.deltas[0].delta, 42));
        server.stop().await;
    })
    .await
    .expect("Oversized replacement stalled");
}
