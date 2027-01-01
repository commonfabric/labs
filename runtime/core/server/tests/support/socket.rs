//! Loopback browser sessions and observations shared by the live server tests.

use super::fixture;
use std::{
    net::SocketAddr,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::{
    Core,
    session::{ClientKind, CoreSupport},
};
use commonfabric_core_exec::{Datum, Value, client::Event};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_ir::plan::{HandlerId, PlanHash};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_protocol::session::{TAB_LIST_CHANGES, UNANSWERED_EVENTS};
use commonfabric_core_server::{auth::PROTOCOL, protocol::*};
use futures_util::{SinkExt, StreamExt};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

/// Gives a message to a browser and returns what it paints.
#[allow(dead_code)]
pub(super) fn paint(browser: &mut Core, message: &[u8]) -> Vec<u8> {
    let reply = browser.deliver(message);
    assert!(reply.starts_with(b"CRAB\x01\x00"), "{reply:?}");
    let clock = [b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat();
    let render = browser.tick(&clock);
    assert!(render.starts_with(b"CRAB\x01\x00"), "{render:?}");
    render
}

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
    let (session, token) = open_engine(format!("ws://{addr}/ws"), 1).await;
    let instance = lookup(addr, prefix, plan, token).await;
    drop(session);
    instance
}
async fn lookup(
    addr: SocketAddr,
    prefix: &str,
    plan: Option<PlanHash>,
    token: [u8; 32],
) -> [u8; 32] {
    let n = if prefix.is_empty() {
        1
    } else {
        u8::from_str_radix(&prefix[8..10], 16).unwrap()
    };
    let (status, body) = get_with_bearer(
        addr,
        &format!("/spaces/{}/api/bootstrap", hex(&key(n).did().digest())),
        Some(&hex(&token)),
    )
    .await;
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
#[allow(dead_code)]
pub(super) const LIMIT: Duration = Duration::from_secs(30);

pub(super) fn hex(id: &[u8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

pub(super) fn key(n: u8) -> SigningKey {
    SigningKey::from_seed(&[n; 32])
}

/// The keyless forms of delegations and of a read grant that an `open`
/// carries, and the keys of their issuers in the order an `open` requires.
#[allow(dead_code)]
pub(super) struct Detached {
    pub chain: Vec<Vec<u8>>,
    pub grant: Option<Vec<u8>>,
    pub keys: Vec<Vec<u8>>,
}

/// Splits encoded delegations and an encoded read grant for an `open`.
#[allow(dead_code)]
pub(super) fn detach(chain: &[Vec<u8>], grant: Option<&[u8]>) -> Detached {
    // A stored delegation ends with the byte string of its issuer's key.
    use commonfabric_core_identity::cose;
    let mut keys = std::collections::BTreeSet::new();
    let mut split = |bytes: &[u8]| {
        let Some((link, key)) = bytes
            .len()
            .checked_sub(cose::KEY_ITEM_BYTES)
            .and_then(|at| Some((&bytes[..at], cose::read_key(&bytes[at..])?)))
        else {
            return bytes.to_vec();
        };
        keys.insert(key.to_vec());
        link.to_vec()
    };
    let chain = chain.iter().map(|link| split(link)).collect();
    let grant = grant.map(&mut split);
    Detached {
        chain,
        grant,
        keys: keys.into_iter().collect(),
    }
}

pub(super) async fn get(addr: SocketAddr, path: &str) -> (u16, Vec<u8>) {
    get_with_bearer(addr, path, None).await
}

pub(super) async fn get_with_bearer(
    addr: SocketAddr,
    path: &str,
    token: Option<&str>,
) -> (u16, Vec<u8>) {
    request(addr, "GET", path, token).await
}
pub(super) async fn request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    token: Option<&str>,
) -> (u16, Vec<u8>) {
    let auth = token
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    let mut stream = TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(
            format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\n{auth}Connection: close\r\n\r\n")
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
    ServerMessage::decode(&bytes).unwrap_or_else(|error| {
        let control = commonfabric_core_protocol::session::Control::decode(&bytes);
        panic!("{error:?}: {control:?}")
    })
}

#[allow(dead_code)]
pub(super) async fn authenticate(addr: SocketAddr, _n: u8, signer: u8) -> Socket {
    authenticate_url(format!("ws://{addr}/ws"), signer).await
}

/// The rows of the instances a page names for independent subscriptions.
#[allow(dead_code)]
pub(super) fn part_rows(first: &commonfabric_core_server::protocol::FirstMessage) -> Vec<[u8; 32]> {
    [&first.rows, &first.dictionaries.identifiers]
        .into_iter()
        .flat_map(|bytes| part_addresses(bytes))
        .map(|(_, _, row)| row)
        .collect()
}

#[allow(dead_code)]
pub(super) fn part_addresses(
    bytes: &[u8],
) -> Vec<(
    commonfabric_core_exec::client::views::Opening,
    [u8; 32],
    [u8; 32],
)> {
    use commonfabric_core_client::{Entity, parse_lenient};
    use commonfabric_core_exec::client::views::PartAddress;
    let mut found = Vec::new();
    for (at, _) in bytes.windows(5).enumerate().filter(|(_, b)| *b == b"cf://") {
        let Some(prefix) = at.checked_sub(5).and_then(|start| bytes.get(start..at - 1)) else {
            continue;
        };
        let length = u32::from_le_bytes(prefix.try_into().unwrap()) as usize;
        let Some(part) = bytes
            .get(at - 1..at - 1 + length)
            .and_then(PartAddress::decode)
        else {
            continue;
        };
        let address = parse_lenient(&part.address, None).unwrap();
        if let Some(Entity::Row(row)) = address.entity() {
            found.push((
                part.opening,
                commonfabric_core_client::space(&address).unwrap(),
                *row,
            ));
        }
    }
    found
}

/// What a browser says of itself when it opens a session.
pub(super) fn browser() -> ClientKind {
    ClientKind::Engine(CoreSupport {
        formats: vec![1],
        profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
    })
}

pub(super) async fn authenticate_url(url: String, signer: u8) -> Socket {
    open_engine(url, signer).await.0
}
pub(super) async fn open_engine(url: String, signer: u8) -> (Socket, [u8; 32]) {
    open_kind(url, signer, browser()).await
}

pub(super) async fn open_kind(url: String, signer: u8, kind: ClientKind) -> (Socket, [u8; 32]) {
    open_with_reader(url, signer, kind, None).await
}
pub(super) async fn open_with_reader(
    url: String,
    signer: u8,
    kind: ClientKind,
    reads_for: Option<&[u8]>,
) -> (Socket, [u8; 32]) {
    let mut understands = vec!["base".into()];
    if matches!(kind, ClientKind::Engine(_)) {
        let named = [
            "called-values",
            "list-reason",
            TAB_LIST_CHANGES,
            UNANSWERED_EVENTS,
        ];
        understands.extend(named.map(String::from));
    }
    open_with_features(url, signer, kind, reads_for, understands).await
}

/// Opens a session as a browser of an earlier build does.
#[allow(dead_code)]
pub(super) async fn authenticate_earlier(url: String, signer: u8) -> Socket {
    let understands = vec!["base".into()];
    let opened = open_with_features(url, signer, browser(), None, understands).await;
    opened.0
}

pub(super) async fn open_with_features(
    url: String,
    signer: u8,
    kind: ClientKind,
    reads_for: Option<&[u8]>,
    understands: Vec<String>,
) -> (Socket, [u8; 32]) {
    let (socket, token, _) =
        open_session(url, signer, kind, &[], reads_for, understands, None).await;
    (socket, token)
}

/// Opens a session whose signer acts through the encoded delegations.
#[allow(dead_code)]
pub(super) async fn open_with_chain(
    url: String,
    signer: u8,
    kind: ClientKind,
    chain: &[Vec<u8>],
) -> (Socket, [u8; 32]) {
    let understands = vec!["base".into()];
    let (socket, token, _) = open_session(url, signer, kind, chain, None, understands, None).await;
    (socket, token)
}

/// Opens a session of a program with a scope of its own (IDENT-17), which can also
/// read for another person.
#[allow(dead_code)]
pub(super) async fn open_with_scope(
    url: String,
    signer: u8,
    reads_for: Option<&[u8]>,
    scope: Option<Vec<u8>>,
) -> Socket {
    let base = vec!["base".into()];
    let open = open_session(url, signer, ClientKind::Row, &[], reads_for, base, scope);
    open.await.0
}

/// Opens the session of a page whose signer acts through the delegations.
#[allow(dead_code)]
pub(super) async fn open_page(addr: SocketAddr, signer: u8, chain: &[Vec<u8>]) -> Socket {
    let understands = [
        "base",
        "called-values",
        "list-reason",
        TAB_LIST_CHANGES,
        UNANSWERED_EVENTS,
    ];
    let understands = understands.map(String::from);
    let url = format!("ws://{addr}/ws");
    open_session(
        url,
        signer,
        browser(),
        chain,
        None,
        understands.into(),
        None,
    )
    .await
    .0
}

async fn open_session(
    url: String,
    signer: u8,
    kind: ClientKind,
    chain: &[Vec<u8>],
    reads_for: Option<&[u8]>,
    understands: Vec<String>,
    scope: Option<Vec<u8>>,
) -> (
    Socket,
    [u8; 32],
    Option<commonfabric_core_protocol::interaction::Session>,
) {
    let mut request = url.into_client_request().unwrap();
    let authority = request.uri().authority().unwrap().to_string();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (mut socket, _) = connect_async(request).await.unwrap();
    use commonfabric_core_abi::session::{Control, Open};
    use commonfabric_core_server::lifecycle::open_proof;
    let Control::Challenge {
        nonce, identity, ..
    } = Control::decode(&socket.next().await.unwrap().unwrap().into_data()).unwrap()
    else {
        panic!()
    };
    let Detached {
        chain,
        grant: reads_for,
        keys,
    } = detach(chain, reads_for);
    let reads_for = reads_for.as_deref();
    let mut understands = understands;
    if matches!(kind, ClientKind::Engine(_)) && !understands.iter().any(|f| f == "parts") {
        understands.push("parts".into());
    }
    let open = Control::Open(Open {
        kind,
        understands,
        requires: vec![],
        client_nonce: [8; 16],
        keys,
        signing_key: key(signer).public_key().to_vec(),
        signature: open_proof(&key(signer), &nonce, &identity, &authority).unwrap(),
        chain,
        scope,
        client: None,
    });
    let mut bytes = open.encode().unwrap();
    if reads_for.is_some() {
        bytes = commonfabric_core_abi::session::Routing {
            reads_for,
            ..Default::default()
        }
        .attach(bytes)
        .unwrap();
    }
    socket.send(Message::Binary(bytes.into())).await.unwrap();
    let reply = socket.next().await.unwrap().unwrap().into_data();
    let Some(Control::Welcome { token, .. }) = Control::decode(&reply) else {
        panic!("Expected welcome")
    };
    (
        Socket {
            inner: socket,
            instance: [0; 32],
        },
        token,
        commonfabric_core_protocol::interaction::Session::decode(&reply).ok(),
    )
}

#[allow(dead_code)]
pub(super) async fn signed_view(
    addr: SocketAddr,
    n: u8,
    hash: PlanHash,
    signer: u8,
    view: u32,
) -> (Socket, commonfabric_core_protocol::interaction::Session) {
    let (socket, session, _) = signed_page(addr, n, hash, signer, view).await;
    (socket, session)
}

/// Opens a page in a session that signs its events, with the page's first rows.
#[allow(dead_code)]
pub(super) async fn signed_page(
    addr: SocketAddr,
    n: u8,
    hash: PlanHash,
    signer: u8,
    view: u32,
) -> (
    Socket,
    commonfabric_core_protocol::interaction::Session,
    FirstMessage,
) {
    let (socket, token, session) = signed_session(addr, signer, &[]).await;
    let instance = lookup(
        addr,
        &format!("/spaces/{}", hex(&[n; 32])),
        Some(hash),
        token,
    )
    .await;
    let (socket, first) = subscription(
        socket,
        key(n).did().digest().to_vec(),
        instance.to_vec(),
        false,
        view,
    )
    .await;
    (socket, session, first)
}

/// Opens a session that signs its events. Its key acts for the person who
/// issued the first of the `delegations`, or for itself without any.
#[allow(dead_code)]
pub(super) async fn signed_session(
    addr: SocketAddr,
    signer: u8,
    delegations: &[Vec<u8>],
) -> (
    Socket,
    [u8; 32],
    commonfabric_core_protocol::interaction::Session,
) {
    let understands = vec!["base".into(), "d52".into(), "d52-compact".into()];
    let url = format!("ws://{addr}/ws");
    let opened = open_session(url, signer, browser(), delegations, None, understands, None).await;
    (opened.0, opened.1, opened.2.unwrap())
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
    let opened = open_engine(format!("ws://{addr}/ws"), signer).await;
    view_in(opened, addr, n, hash, paint, view).await
}

/// Opens a view in a session that is already open.
pub(super) async fn view_in(
    (socket, token): (Socket, [u8; 32]),
    addr: SocketAddr,
    n: u8,
    hash: PlanHash,
    paint: bool,
    view: u32,
) -> (Socket, FirstMessage) {
    let instance = lookup(
        addr,
        &format!("/spaces/{}", hex(&[n; 32])),
        Some(hash),
        token,
    )
    .await;
    subscription(
        socket,
        key(n).did().digest().to_vec(),
        instance.to_vec(),
        paint,
        view,
    )
    .await
}

#[allow(dead_code)]
pub(super) async fn connect_root(
    addr: SocketAddr,
    hash: PlanHash,
    signer: u8,
) -> (Socket, FirstMessage) {
    subscription(
        authenticate_url(format!("ws://{addr}/ws"), signer).await,
        key(1).did().digest().to_vec(),
        bootstrap(addr, "", Some(hash)).await.to_vec(),
        false,
        fixture::VIEW.0,
    )
    .await
}

/// Asks for the first rows of a page.
pub(super) fn subscribe(
    space: Vec<u8>,
    instance: Vec<u8>,
    paint: bool,
    view: u32,
) -> ClientMessage {
    ClientMessage::Subscribe(SubscribeMessage {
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
        session_values: vec![],
    })
}

pub(super) async fn subscription(
    mut socket: Socket,
    space: Vec<u8>,
    instance: Vec<u8>,
    paint: bool,
    view: u32,
) -> (Socket, FirstMessage) {
    let request = subscribe(space, instance, paint, view);
    let mut attempts = 0..100;
    let first = loop {
        socket
            .send(Message::Binary(request.encode().unwrap().into()))
            .await
            .unwrap();
        match receive(&mut socket).await {
            ServerMessage::First(first) => break first,
            // A space that the view reads is in use. The server asks for the
            // same request after this time.
            ServerMessage::Refusal(RefusalMessage {
                reason: Refusal::Busy { retry_after_ms },
                ..
            }) if attempts.next().is_some() => {
                tokio::time::sleep(Duration::from_millis(retry_after_ms.into())).await;
            }
            reply => panic!("Expected first, got {reply:?}"),
        }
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
        space: key(space).did().digest().to_vec(),
        instance: socket.instance.to_vec(),
        plan: hash,
        handler: HandlerId(0),
        target: None,
        causes: Default::default(),
        session_values: Default::default(),
        spare_values: Default::default(),
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as f64,
        owning_row: None,
        provenance: Default::default(),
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
    // The directory catalog stays open independently of space writers.
    let data = root.join("spaces/data");
    let mut files = paths
        .iter()
        .filter(|p| p.starts_with(&data) && p.extension().is_some_and(|s| s == "sqlite"))
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>();
    files.sort();
    files.dedup();
    files
}

/// Saves an installed pattern's source as principal 1, and returns the new
/// revision of the source. A handler can create instances of a pattern only
/// from saved source.
#[allow(dead_code)]
pub async fn save_pattern(
    addr: std::net::SocketAddr,
    space: [u8; 32],
    lock: &commonfabric_core_compiler::PlanLock,
    revision: u64,
    source: &str,
) -> (u64, commonfabric_core_compiler::PlanLock) {
    use commonfabric_core_abi::source::SaveResult;
    let (revision, result) = try_save_pattern(addr, space, lock, revision, source).await;
    let SaveResult::Accepted { lock, .. } = &result else {
        panic!("{result:?}")
    };
    let lock = commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(lock).unwrap());
    (revision.unwrap(), lock.unwrap())
}

/// Sends a save that can also return diagnostics about stored data.
pub async fn try_save_pattern(
    addr: std::net::SocketAddr,
    space: [u8; 32],
    lock: &commonfabric_core_compiler::PlanLock,
    revision: u64,
    source: &str,
) -> (Option<u64>, commonfabric_core_abi::source::SaveResult) {
    use commonfabric_core_abi::{
        administration::{Condition, Options},
        session::ClientKind,
        source::{LockMode, SourceBundle, SourceMessage},
    };
    use futures_util::StreamExt;
    let (mut owner, _) = open_kind(format!("ws://{addr}/ws"), 1, ClientKind::Row).await;
    let save = SourceMessage::SavePattern {
        request_id: 1,
        space: space.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: Some(lock.to_json().unwrap().into_bytes()),
        },
    }
    .encode_with(&Options {
        condition: Some(Condition::ExpectedRevision(revision)),
        client_event_id: Some(vec![revision as u8; 32]),
        ..Default::default()
    })
    .unwrap();
    owner.send(Message::Binary(save.into())).await.unwrap();
    let reply = owner.next().await.unwrap().unwrap().into_data();
    let (message, options) = SourceMessage::decode_with(&reply).unwrap();
    let SourceMessage::SavePatternResult { result, .. } = message else {
        panic!("{message:?}")
    };
    (options.revision, result)
}
