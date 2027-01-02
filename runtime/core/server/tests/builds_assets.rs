//! Build registration, upgrades and plan delivery over the deployment socket.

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

use std::{fs, net::SocketAddr, path::Path};

use commonfabric_core_abi::session::*;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL},
    http::serve_directory,
    lifecycle::{SessionConfig, open_proof, verify_description},
    protocol::*,
};
use commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use socket::{LIMIT, get, key};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::JoinHandle,
    time::timeout,
};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

/// The installed verifier accepts one profile. This fixture models a space
/// running a second profile behind the real queue and authenticated socket.
struct Server {
    instance: [u8; 32],
    addr: SocketAddr,
    stop: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
}

impl Server {
    async fn start(dir: &Path) -> Self {
        let public = dir.join("public");
        fs::create_dir_all(&public).unwrap();
        let auth = Auth::new(
            key(99),
            SessionConfig {
                lifetime_ms: 90000,
                valid_for_ms: 2000,
                ..Default::default()
            },
        )
        .unwrap();
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let instance = installed::root(dir, 1, &key(1), &plan);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve_directory(
            listener,
            public,
            auth,
            dir.join("spaces"),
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
            stop,
            task,
            instance,
        }
    }
    async fn shutdown(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }

    async fn subscribe_instance(
        &self,
        kind: ClientKind,
        resume: bool,
        instance: Vec<u8>,
    ) -> Vec<u8> {
        let mut request = format!("ws://{}/ws", self.addr)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        let (mut ws, _) = connect_async(request).await.unwrap();
        let Control::Challenge {
            nonce, identity, ..
        } = Control::decode(&ws.next().await.unwrap().unwrap().into_data()).unwrap()
        else {
            panic!("missing challenge")
        };
        let open = Control::Open(Open {
            kind,
            understands: vec!["base".into()],
            requires: vec![],
            client_nonce: [2; 16],
            keys: vec![],
            signing_key: key(1).public_key().to_vec(),
            signature: open_proof(&key(1), &nonce, &identity, &self.addr.to_string()).unwrap(),
            chain: vec![],
            scope: None,
            client: None,
        });
        ws.send(Message::Binary(open.encode().unwrap().into()))
            .await
            .unwrap();
        assert!(matches!(
            Control::decode(&ws.next().await.unwrap().unwrap().into_data()),
            Some(Control::Welcome { .. })
        ));
        let sub = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: installed::id(1).to_vec(),
            instance,
            view: 0,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 1,
            },
            held_plan_hashes: vec![],
            positions: resume.then_some(Positions {
                space: 0,
                user: None,
            }),
            include_changes: false,
            session_values: vec![],
        })
        .encode()
        .unwrap();
        let sub = if resume {
            with_generation(sub, 0).unwrap()
        } else {
            sub
        };
        ws.send(Message::Binary(sub.into())).await.unwrap();
        timeout(LIMIT, ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data()
            .to_vec()
    }

    async fn builds(&self) -> Vec<Value> {
        let (status, bytes) = get(self.addr, "/.well-known/cf-server").await;
        assert_eq!(status, 200);
        let mut body: Value = serde_json::from_slice(&bytes).unwrap();
        verify_description(&self.addr.to_string(), &mut body).unwrap();
        assert_eq!(body["identity"], key(99).did().as_str());
        body["builds"].as_array().unwrap().clone()
    }
}

#[tokio::test]
async fn t_conn_8_checks_each_plan_on_first_and_resume_and_keeps_rows_plan_free() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path()).await;
    let core = CoreSupport {
        formats: vec![1],
        profiles: vec![BOOTSTRAP_EXECUTION_PROFILE.0],
    };
    let real = server;
    let engine_packet = real
        .subscribe_instance(ClientKind::Engine(core), false, real.instance.to_vec())
        .await;
    let ServerMessage::First(real_engine) = ServerMessage::decode(&engine_packet).unwrap() else {
        panic!()
    };
    assert!(real_engine.dictionaries.plans.len() > 4);
    let row_packet = real
        .subscribe_instance(ClientKind::Row, false, real.instance.to_vec())
        .await;
    let ServerMessage::First(row) = ServerMessage::decode(&row_packet).unwrap() else {
        panic!()
    };
    assert_eq!(row.rows, real_engine.rows);
    assert_eq!(row.dictionaries.plans, 0u32.to_le_bytes());
    real.shutdown().await;
}

fn publish(dir: &Path, name: &str, data: &[u8]) -> String {
    let path = format!("/assets/{}/{name}", hex::encode(Sha256::digest(data)));
    let file = dir.join(&path[1..]);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, data).unwrap();
    path
}

fn deploy(dir: &Path, id: &str) -> Value {
    let files: Vec<_> = [
        ("commonfabric_core_wasm.wasm", "application/wasm"),
        ("index.html", "text/html;charset=utf-8"),
        ("main.js", "text/javascript"),
        ("worker.js", "text/javascript"),
    ]
    .into_iter()
    .map(|(name, media)| {
        let data = format!("{name} {id}").into_bytes();
        json!({
            "name": name,
            "path": publish(dir, name, &data),
            "sha256": hex::encode(Sha256::digest(&data)),
            "length": data.len(),
            "contentType": media,
        })
    })
    .collect();
    let m = json!({
        "identifier": id,
        "formats": [1],
        "profiles": [hex::encode(BOOTSTRAP_EXECUTION_PROFILE.0)],
        "files": files,
    });
    let bytes = serde_json::to_vec(&m).unwrap();
    publish(dir, "build-manifest.json", &bytes);
    fs::write(dir.join("build-manifest.json"), bytes).unwrap();
    m
}

/// Returns the head and the body of the answer to a `GET` of `path`.
async fn answer(addr: SocketAddr, path: &str) -> (String, Vec<u8>) {
    let mut socket = TcpStream::connect(addr).await.unwrap();
    socket
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
    let mut head = vec![];
    socket.read_to_end(&mut head).await.unwrap();
    let end = head.windows(4).position(|p| p == b"\r\n\r\n").unwrap() + 4;
    let body = head.split_off(end);
    (String::from_utf8(head).unwrap(), body)
}

async fn check_asset(addr: SocketAddr, file: &Value) {
    let (headers, body) = answer(addr, file["path"].as_str().unwrap()).await;
    assert!(headers.starts_with("HTTP/1.1 200"));
    assert!(headers.contains("cache-control: public, max-age=31536000, immutable"));
    assert!(headers.contains(&format!(
        "content-type: {}",
        file["contentType"].as_str().unwrap()
    )));
    for header in [
        "content-security-policy: default-src 'none'; script-src 'self' ",
        "referrer-policy: no-referrer",
        "x-dns-prefetch-control: off",
    ] {
        assert_eq!(headers.contains(header), file["name"] == "index.html");
    }
    assert_eq!(file["length"], body.len());
    assert_eq!(file["sha256"], hex::encode(Sha256::digest(&body)));
}

#[tokio::test]
async fn t_conn_9_a_tab_finishes_its_build_after_replacement_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let public = dir.path().join("public");
    let first = deploy(&public, "z");
    let server = Server::start(dir.path()).await;
    let listed = server.builds().await;
    assert_eq!(listed.len(), 1);
    check_asset(server.addr, &first["files"][2]).await;
    server.shutdown().await;
    let next = deploy(&public, "a");
    let replaced = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let server = Server::start(dir.path()).await;
    let builds = server.builds().await;
    assert_eq!(builds.len(), 2);
    assert_eq!(builds[0]["identifier"], "a");
    assert_eq!(builds[1], listed[0]);
    let retention = || -> Value {
        serde_json::from_slice(&fs::read(public.join("assets/retained.json")).unwrap()).unwrap()
    };
    let old = builds[1]["manifest"].as_str().unwrap();
    let until = retention()[old]["until"].as_u64().unwrap();
    assert!(until >= replaced + 90_000 + 2_000);
    let (_, manifest) = get(server.addr, builds[1]["manifest"].as_str().unwrap()).await;
    assert_eq!(serde_json::from_slice::<Value>(&manifest).unwrap(), first);
    let extra = publish(&public, "worker.js", b"unlisted");
    assert_eq!(get(server.addr, &extra).await.0, 404);
    assert_eq!(get(server.addr, "/assets/retained.json").await.0, 404);
    for file in first["files"]
        .as_array()
        .unwrap()
        .iter()
        .chain(next["files"].as_array().unwrap())
    {
        check_asset(server.addr, file).await;
    }
    server.shutdown().await;
    let server = Server::start(dir.path()).await;
    assert_eq!(server.builds().await, builds);
    assert_eq!(retention()[old]["until"], until);
    let path = first["files"][0]["path"].as_str().unwrap();
    fs::write(public.join(&path[1..]), b"changed").unwrap();
    check_asset(server.addr, &first["files"][0]).await;
    server.shutdown().await;
    let server = Server::start(dir.path()).await;
    let err = server.task.await.unwrap().unwrap_err();
    assert!(err.to_string().contains("digest mismatch"));
}

/// The browser keeps a page that the person leaves, and opens no page from a
/// stored copy (CLIENT-146).
#[tokio::test]
async fn a_page_can_come_back_but_opens_only_from_the_server() {
    let dir = tempfile::tempdir().unwrap();
    deploy(&dir.path().join("public"), "shell");
    let server = Server::start(dir.path()).await;
    for path in ["/", "/join?instance=1"] {
        let (head, _) = answer(server.addr, path).await;
        assert!(head.starts_with("HTTP/1.1 200"), "{path}: {head}");
        assert!(head.contains("cache-control: no-cache\r\n"), "{head}");
        assert!(head.contains("vary: *\r\n"), "{head}");
        assert!(!head.contains("no-store"), "{head}");
    }
    server.shutdown().await;
}

#[tokio::test]
async fn t_addr_11_serves_the_shell_for_both_forms_of_a_space_link() {
    let dir = tempfile::tempdir().unwrap();
    deploy(&dir.path().join("public"), "shell");
    let server = Server::start(dir.path()).await;
    // None of these requests has an `Accept` header.
    for path in [
        "/did:peer:3zQm",
        "/did:peer:3zQm/~root",
        "/did:peer:3zQm/orders/release.plan",
        "/did%3Apeer%3A3zQm/~root?panel=history",
        "/did%3apeer%3a3zQm",
        "/cf%3A%2F%2Fhost%2Fdid%3Apeer%3A3zQm%2F~root",
        "/.embed/did:peer:3zQm/~root",
        "/.embed/cf%3A%2F%2Fhost%2Fdid%3Apeer%3A3zQm",
    ] {
        let (status, body) = get(server.addr, path).await;
        assert_eq!(
            (status, &body[..]),
            (200, &b"index.html shell"[..]),
            "{path}"
        );
    }
    for path in ["/did", "/didnt", "/peer:3zQm", "/orders", "/.embed/"] {
        assert_eq!(get(server.addr, path).await.0, 404, "{path}");
    }
    server.shutdown().await;
}

#[tokio::test]
async fn t_conn_9_rejects_incomplete_or_misdirected_inventories_before_listing() {
    for problem in ["length", "path", "media", "missing", "duplicate"] {
        let dir = tempfile::tempdir().unwrap();
        let public = dir.path().join("public");
        let mut m = deploy(&public, "build");
        match problem {
            "length" => m["files"][0]["length"] = json!(1),
            "path" => m["files"][1]["path"] = json!("/index.html"),
            "media" => m["files"][0]["contentType"] = json!("text/javascript"),
            "missing" => {
                m["files"].as_array_mut().unwrap().remove(0);
            }
            _ => m["files"][3] = m["files"][2].clone(),
        }
        let bytes = serde_json::to_vec(&m).unwrap();
        publish(&public, "build-manifest.json", &bytes);
        fs::write(public.join("build-manifest.json"), bytes).unwrap();
        let server = Server::start(dir.path()).await;
        let err = server.task.await.unwrap().unwrap_err();
        assert!(
            err.to_string().contains("build") || err.to_string().contains("Build"),
            "{err}"
        );
        assert!(!public.join("assets/retained.json").exists());
    }
}
