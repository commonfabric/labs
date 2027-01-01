//! CLIENT-105 reads use the same revision as a source request (LABEL-96).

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

use commonfabric_core_abi::session::ClientKind;
use commonfabric_core_ir::{
    bundle::{SourceManifest, content_hash},
    plan::{Prediction, TypeDef, executable_hash},
};
use commonfabric_core_server::protocol::{
    ClientMessage, ServerMessage, SubscribeMessage, UnsubscribeMessage, ViewWindow, WindowMessage,
};
use commonfabric_core_store::{
    binding::{SourceFiles, SourcePlan, Store},
    events::PrincipalId,
    members::{Role, Subject},
};
use futures_util::SinkExt;
use socket::{Socket, hex};
use std::{net::SocketAddr, path::Path};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};
use tokio_tungstenite::tungstenite::Message;

const ASSET: &[u8] =
    b"<svg xmlns='http://www.w3.org/2000/svg'><title>bundle picture</title></svg>\r\n";

enum Renderer {
    Engine,
    Directory,
}

fn install(root: &Path, renderer: Renderer) -> (String, [u8; 32], [u8; 32]) {
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW).prediction =
        Prediction::ConfirmedOnly;
    // Plans with a blob type use directory rendering even for a configured root.
    if matches!(renderer, Renderer::Directory) {
        plan.types.push(TypeDef::Blob);
    }
    let hash = executable_hash(&plan).unwrap();
    installed::synthetic(root, 1, &plan);
    let mut store = Store::open(installed::path(root, 1)).unwrap();
    let files = SourceFiles {
        entry: "main.tsx".into(),
        modules: [
            ("main.tsx".into(), b"export {};".to_vec()),
            ("art/picture.svg".into(), ASSET.to_vec()),
        ]
        .into(),
        lock: vec![],
    };
    store
        .install_plans_with_source(
            &[SourcePlan {
                plan: &plan,
                entry: &files.entry,
                export: "default",
                debug: None,
            }],
            &files.record("test").unwrap(),
            Some(&files),
        )
        .unwrap();
    let stored = store.source_bundle(hash).unwrap().unwrap();
    let digest = SourceManifest::decode(&stored.bytes).unwrap().modules["art/picture.svg"];
    let instance = *store
        .reader()
        .unwrap()
        .read(|s| s.root_instance())
        .unwrap()
        .unwrap()
        .id
        .as_bytes();
    store
        .set_member(
            Subject::Principal(PrincipalId(installed::id(2))),
            Some(Role::Reader),
        )
        .unwrap();
    store.park().unwrap();
    (
        format!("{}/plans/{}/files", installed::prefix(1), hex(&hash.0)),
        instance,
        digest,
    )
}

async fn get(addr: SocketAddr, path: &str, token: Option<&str>) -> (String, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let authorization = token
        .map(|t| format!("Authorization: Bearer {t}\r\n"))
        .unwrap_or_default();
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\n{authorization}Connection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut bytes = vec![];
    stream.read_to_end(&mut bytes).await.unwrap();
    let end = bytes.windows(4).position(|p| p == b"\r\n\r\n").unwrap() + 4;
    (
        std::str::from_utf8(&bytes[..end]).unwrap().to_lowercase(),
        bytes.split_off(end),
    )
}

async fn refused(addr: SocketAddr, path: &str, token: Option<&str>) {
    let (headers, bytes) = get(addr, path, token).await;
    assert!(headers.starts_with("http/1.1 404 "), "{path} {headers}");
    assert!(
        headers
            .lines()
            .any(|line| line == "cache-control: no-store"),
        "{headers}"
    );
    assert!(bytes.is_empty(), "{path}");
}

async fn send(peer: &mut Socket, message: ClientMessage) {
    peer.send(Message::Binary(message.encode().unwrap().into()))
        .await
        .unwrap();
}

fn window(request_id: u32) -> ClientMessage {
    ClientMessage::Window(WindowMessage {
        sub_id: 1,
        request_id,
        window: ViewWindow {
            cursor: vec![],
            count: 5,
        },
    })
}

async fn unsubscribe(peer: &mut Socket) {
    send(
        peer,
        ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 1 }),
    )
    .await;
    // Unsubscribe has no reply. A refusal on this same session confirms that
    // the server has removed the subscription before the next HTTP request.
    send(peer, window(44)).await;
    assert!(
        matches!(socket::receive(peer).await, ServerMessage::Refusal(m) if m.request_id == 44 && m.sub_id == 1)
    );
}

#[tokio::test]
async fn subscribed_file_matches_manifest_and_stays_out_of_first_and_frame() {
    let root = tempfile::tempdir().unwrap();
    let (base, instance, digest) = install(root.path(), Renderer::Engine);
    let (addr, stop, task) = installed::serve(root.path()).await;
    let (peer, token) = socket::open_engine(format!("ws://{addr}/ws"), 1).await;
    let (mut peer, first) = socket::subscription(
        peer,
        installed::id(1).to_vec(),
        instance.to_vec(),
        false,
        fixture::VIEW.0,
    )
    .await;
    let path = format!("{base}/art/picture.svg");
    let token = hex(&token);
    let (headers, bytes) = get(addr, &path, Some(&token)).await;
    assert!(headers.starts_with("http/1.1 200"), "{headers}");
    for field in [
        "content-type: application/octet-stream",
        "x-content-type-options: nosniff",
        "cache-control: private, max-age=31536000, immutable",
        "vary: authorization",
        "content-disposition: attachment",
        "content-security-policy: sandbox; default-src 'none'",
    ] {
        assert!(headers.lines().any(|line| line == field), "{headers}");
    }
    assert_eq!(bytes, ASSET);
    assert_eq!(content_hash(&bytes), digest);
    send(&mut peer, window(43)).await;
    let frame = socket::receive(&mut peer).await;
    assert!(matches!(frame, ServerMessage::Frame(_)));
    for message in [ServerMessage::First(first), frame] {
        assert!(
            !message
                .encode()
                .unwrap()
                .windows(ASSET.len())
                .any(|w| w == ASSET)
        );
    }
    unsubscribe(&mut peer).await;
    assert_eq!(get(addr, &path, Some(&token)).await.1, ASSET);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn directory_files_follow_the_visible_instance_after_unsubscribe() {
    let root = tempfile::tempdir().unwrap();
    let (base, instance, _) = install(root.path(), Renderer::Directory);
    let (addr, stop, task) = installed::serve(root.path()).await;
    let (peer, token) = socket::open_engine(format!("ws://{addr}/ws"), 1).await;
    let (mut peer, _) = socket::subscription(
        peer,
        installed::id(1).to_vec(),
        instance.to_vec(),
        false,
        fixture::VIEW.0,
    )
    .await;
    let token = hex(&token);
    let path = format!("{base}/art/picture.svg");
    let (headers, bytes) = get(addr, &path, Some(&token)).await;
    assert!(headers.starts_with("http/1.1 200 "), "{headers}");
    assert_eq!(bytes, ASSET);
    unsubscribe(&mut peer).await;
    assert_eq!(get(addr, &path, Some(&token)).await.1, ASSET);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_reader_can_get_plan_files_in_a_row_session() {
    let root = tempfile::tempdir().unwrap();
    let (base, instance, _) = install(root.path(), Renderer::Directory);
    let (addr, stop, task) = installed::serve(root.path()).await;
    let (mut peer, token) = socket::open_kind(format!("ws://{addr}/ws"), 2, ClientKind::Row).await;
    let path = format!("{base}/art/picture.svg");
    assert_eq!(get(addr, &path, Some(&hex(&token))).await.1, ASSET);
    send(
        &mut peer,
        ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 42,
            space: installed::id(1).to_vec(),
            instance: instance.to_vec(),
            view: fixture::VIEW.0,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        }),
    )
    .await;
    let first = socket::receive(&mut peer).await;
    assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
    assert_eq!(get(addr, &path, Some(&hex(&token))).await.1, ASSET);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}

#[tokio::test]
async fn missing_unauthorized_and_traversal_have_one_refusal() {
    let root = tempfile::tempdir().unwrap();
    let (base, instance, _) = install(root.path(), Renderer::Engine);
    let (addr, stop, task) = installed::serve(root.path()).await;
    let url = format!("ws://{addr}/ws");
    let (peer, token) = socket::open_engine(url.clone(), 1).await;
    let (_peer, _first) = socket::subscription(
        peer,
        installed::id(1).to_vec(),
        instance.to_vec(),
        false,
        fixture::VIEW.0,
    )
    .await;
    let (_other, stranger) = socket::open_engine(url, 3).await;
    let path = format!("{base}/art/picture.svg");
    for auth in [None, Some("invalid"), Some(hex(&stranger).as_str())] {
        refused(addr, &path, auth).await;
    }
    let token = hex(&token);
    let missing = format!(
        "{}/plans/{}/files/art/picture.svg",
        installed::prefix(1),
        hex(&[0; 32])
    );
    refused(addr, &missing, Some(&token)).await;
    for suffix in [
        "",
        "/",
        "/missing",
        "/../art/picture.svg",
        "/art/../art/picture.svg",
        "//art/picture.svg",
        "/%2Fart/picture.svg",
        "/%2e%2e%2fart/picture.svg",
        "/%252e%252e/art/picture.svg",
        "/art%5Cpicture.svg",
        "/%ff",
    ] {
        refused(addr, &format!("{base}{suffix}"), Some(&token)).await;
    }
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
}
