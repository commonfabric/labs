//! Loopback browser sessions and observations shared by the live server tests.

use super::fixture;
use std::{
    net::SocketAddr,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::Core;
use commonfabric_core_exec::{Datum, Value, client::Event};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::{HandlerId, PlanHash};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{
    auth::{Challenge, PROTOCOL},
    protocol::*,
};
use futures_util::{SinkExt, StreamExt};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

pub(super) struct Socket {
    pub(super) inner: WebSocketStream<MaybeTlsStream<TcpStream>>,
    pub instance: [u8; 32],
}

impl std::ops::Deref for Socket {
    type Target = WebSocketStream<MaybeTlsStream<TcpStream>>;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl std::ops::DerefMut for Socket {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

pub(super) async fn bootstrap(addr: SocketAddr, prefix: &str, plan: Option<PlanHash>) -> [u8; 32] {
    let (status, body) = get(addr, &format!("{prefix}/api/bootstrap")).await;
    assert_eq!(status, 200);
    let metadata: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let items = metadata["instances"].as_array().unwrap();
    let row = items
        .iter()
        .find(|row| plan.is_none_or(|p| row["planHash"] == hex(&p.0)))
        .unwrap_or_else(|| panic!("Missing root {metadata:?}"));
    let id = row["instanceId"].as_str().unwrap();
    let id: commonfabric_core_ir::identity::Id = format!("cfrow1:{id}").parse().unwrap();
    assert_ne!(hex(id.as_bytes()), row["planHash"]);
    *id.as_bytes()
}
pub(super) const LIMIT: Duration = Duration::from_secs(30);

pub(super) fn hex(id: &[u8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}

pub(super) async fn get(addr: SocketAddr, path: &str) -> (u16, Vec<u8>) {
    get_with_bearer(addr, path, None).await
}

pub(super) async fn get_with_bearer(
    addr: SocketAddr,
    path: &str,
    token: Option<&str>,
) -> (u16, Vec<u8>) {
    let auth = token
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n{auth}Connection: close\r\n\r\n")
                .as_bytes(),
        )
        .await
        .unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).await.unwrap();
    let end = bytes.windows(4).position(|p| p == b"\r\n\r\n").unwrap() + 4;
    (
        std::str::from_utf8(&bytes[9..12]).unwrap().parse().unwrap(),
        bytes.split_off(end),
    )
}

pub(super) async fn receive(socket: &mut Socket) -> ServerMessage {
    let Message::Binary(bytes) = socket.next().await.unwrap().unwrap() else {
        panic!("Expected binary reply")
    };
    ServerMessage::decode(&bytes).unwrap()
}

pub(super) async fn authenticate(addr: SocketAddr, n: u8, signer: u8) -> Socket {
    authenticate_url(format!("ws://{addr}/spaces/{}/ws", hex(&[n; 32])), signer).await
}

pub(super) async fn authenticate_url(url: String, signer: u8) -> Socket {
    let mut request = url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (mut socket, _) = connect_async(request).await.unwrap();
    let challenge: Challenge =
        serde_json::from_str(socket.next().await.unwrap().unwrap().to_text().unwrap()).unwrap();
    let proof = challenge
        .proof(&key(signer), key(99).did().as_str())
        .unwrap();
    socket.send(Message::Text(proof.into())).await.unwrap();
    Socket {
        inner: socket,
        instance: [0; 32],
    }
}

pub(super) async fn connect(
    addr: SocketAddr,
    n: u8,
    hash: PlanHash,
    signer: u8,
    paint: bool,
) -> (Socket, FirstMessage) {
    connect_view(addr, n, hash, signer, paint, fixture::VIEW.0).await
}

pub(super) async fn connect_view(
    addr: SocketAddr,
    n: u8,
    hash: PlanHash,
    signer: u8,
    paint: bool,
    view: u32,
) -> (Socket, FirstMessage) {
    let mut socket = authenticate(addr, n, signer).await;
    // Sending the proof does not pin the writer. The server handles the ping
    // after attaching the session, so a zero-idle pool cannot park during bootstrap.
    socket
        .send(Message::Ping(Default::default()))
        .await
        .unwrap();
    assert_eq!(
        socket.next().await.unwrap().unwrap(),
        Message::Pong(Default::default())
    );
    let instance = bootstrap(addr, &format!("/spaces/{}", hex(&[n; 32])), Some(hash)).await;
    subscription(socket, vec![n; 32], instance.to_vec(), paint, view).await
}

#[allow(dead_code)]
pub(super) async fn connect_root(
    addr: SocketAddr,
    hash: PlanHash,
    signer: u8,
) -> (Socket, FirstMessage) {
    subscription(
        authenticate_url(format!("ws://{addr}/ws"), signer).await,
        vec![1; 32],
        bootstrap(addr, "", Some(hash)).await.to_vec(),
        false,
        fixture::VIEW.0,
    )
    .await
}

pub(super) async fn subscription(
    mut socket: Socket,
    space: Vec<u8>,
    instance: Vec<u8>,
    paint: bool,
    view: u32,
) -> (Socket, FirstMessage) {
    let request = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 1,
        request_id: 42,
        space,
        instance,
        view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: paint,
    });
    socket
        .send(Message::Binary(request.encode().unwrap().into()))
        .await
        .unwrap();
    let reply = receive(&mut socket).await;
    let ServerMessage::First(first) = reply else {
        panic!("Expected first, got {reply:?}")
    };
    assert_eq!(first.request_id, 42);
    assert!(!first.dictionaries.plans.is_empty());
    assert!(!first.rows.is_empty());
    assert_eq!(first.changes.is_some(), paint);
    let ids = &first.dictionaries.identifiers;
    socket.instance = if ids.len() == 73 {
        // C.6 plan-free Row delivery header: sub(4) | instance(32) | plan_hash(32) | export(4) | more(1).
        ids[4..36].try_into().unwrap()
    } else {
        let units = u32::from_le_bytes(ids[36..40].try_into().unwrap()) as usize;
        let start = 40 + units * 2 + 40;
        ids[start..start + 32].try_into().unwrap()
    };
    if let ClientMessage::Subscribe(request) = request
        && !request.instance.is_empty()
    {
        assert_eq!(socket.instance.as_slice(), request.instance);
    }
    (socket, first)
}

pub(super) fn browser_event(socket: &Socket, space: u8, hash: PlanHash, id: &[u8]) -> Event {
    Event {
        subscription: 1,
        id: id.to_vec(),
        space: vec![space; 32],
        instance: socket.instance.to_vec(),
        plan: hash,
        handler: HandlerId(0),
        target: None,
        causes: Default::default(),
        session_values: Default::default(),
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as f64,
        owning_row: None,
        arguments: [(
            0,
            Datum::new(Value::Int(7), LabelDictionary::new().public()),
        )]
        .into(),
        dependencies: vec![],
    }
}

pub(super) async fn send_event(socket: &mut Socket, space: u8, hash: PlanHash, id: &[u8]) {
    let event = browser_event(socket, space, hash, id);
    socket
        .send(Message::Binary(Core::encode_event(&event).unwrap().into()))
        .await
        .unwrap();
}

pub(super) async fn outcome(socket: &mut Socket, id: &[u8]) -> Outcome {
    let ServerMessage::Frame(frame) = receive(socket).await else {
        panic!("Expected frame")
    };
    assert_eq!(frame.outcomes.len(), 1);
    assert_eq!(frame.outcomes[0].client_event_id, id);
    frame.outcomes.into_iter().next().unwrap().kind
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) fn open_files(root: &Path) -> Vec<String> {
    #[cfg(target_os = "macos")]
    let paths = {
        let out = std::process::Command::new("lsof")
            .args(["-nP", "-Fn", "-p", &std::process::id().to_string()])
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout)
            .unwrap()
            .lines()
            .filter_map(|p| p.strip_prefix('n').map(std::path::PathBuf::from))
            .collect::<Vec<_>>()
    };
    #[cfg(target_os = "linux")]
    let paths = std::fs::read_dir("/proc/self/fd")
        .unwrap()
        .flatten()
        .filter_map(|e| e.path().read_link().ok())
        .collect::<Vec<_>>();
    let mut files = paths
        .iter()
        .filter(|p| p.starts_with(root) && p.extension().is_some_and(|s| s == "sqlite"))
        .map(|p| p.file_name().unwrap().to_str().unwrap().to_owned())
        .collect::<Vec<_>>();
    files.sort();
    files.dedup();
    files
}
