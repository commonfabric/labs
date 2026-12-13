//! Build registration, upgrades and plan delivery over the deployment socket.

#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use std::{fs, net::SocketAddr, path::Path, sync::Arc};

use commonfabric_core_abi::session::*;
use commonfabric_core_identity::verify_principal_signature;
use commonfabric_core_ir::plan::{ProfileHash, encode_executable};
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL},
    exec_core::ExecSpaceCore,
    http::{HttpConfig, PlanAssets, serve},
    lifecycle::{SessionConfig, description_bytes, open_bytes},
    protocol::*,
    queue::*,
    session::ActingSession,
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
struct OtherProfile;

impl SpaceCore for OtherProfile {
    fn event_preparer(&self) -> EventPreparer {
        Box::new(|_, _| unreachable!())
    }

    fn subscribe(
        &mut self,
        _: CoreRead<'_, '_>,
        _: ActingSession,
        m: SubscribeMessage,
    ) -> HostResult<ViewReply<FirstMessage>> {
        let mut plan = fixture::fixture();
        plan.header.execution_profile = ProfileHash([7; 32]);
        let payload = encode_executable(&plan)?;
        let mut plans = 1u32.to_le_bytes().to_vec();
        plans.extend(Sha256::digest(&payload));
        plans.extend((payload.len() as u32).to_le_bytes());
        plans.extend(payload);
        Ok(ViewReply::Delivery(FirstMessage {
            seq: 0,
            sub_id: m.sub_id,
            request_id: m.request_id,
            positions: Positions {
                space: 0,
                user: None,
            },
            dictionaries: Dictionaries {
                plans,
                identifiers: [32u32.to_le_bytes().as_slice(), &[0; 32]].concat(),
                ..Default::default()
            },
            rows: vec![9, 8, 7],
            support_rows: vec![],
            changes: None,
        }))
    }

    fn window(
        &mut self,
        _: CoreRead<'_, '_>,
        _: ActingSession,
        _: WindowMessage,
    ) -> HostResult<ViewReply<FrameDelivery>> {
        unreachable!()
    }

    fn unsubscribe(&mut self, _: CoreRead<'_, '_>, _: ActingSession, _: u32) {}

    fn batch(
        &mut self,
        _: SpaceResources<'_, '_>,
        _: &[AdmittedRequest],
    ) -> HostResult<BatchDelivery> {
        unreachable!()
    }
}

struct Server {
    addr: SocketAddr,
    stop: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
}

impl Server {
    async fn start(dir: &Path) -> Self {
        let public = dir.join("public");
        fs::create_dir_all(&public).unwrap();
        let auth = Auth::new(key(99).did().clone(), [key(1).did().clone()], 0, LIMIT, 4)
            .unwrap()
            .with_sessions(
                key(99),
                SessionConfig {
                    lifetime_ms: 90_000,
                    valid_for_ms: 2_000,
                    ..Default::default()
                },
            )
            .unwrap();
        let space = Space::start(
            SpaceConfig {
                id: vec![1; 32],
                database: dir.join("space.sqlite"),
                limits: Default::default(),
            },
            OtherProfile,
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve(
            listener,
            HttpConfig {
                static_dir: public,
                auth,
                plans: Arc::new(PlanAssets::default()),
            },
            space,
            async {
                let _ = done.await;
            },
        ));
        Self { addr, stop, task }
    }

    async fn start_real(dir: &Path) -> Self {
        let public = dir.join("public-real");
        fs::create_dir_all(&public).unwrap();
        let mut plan = fixture::fixture();
        fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
        let plan_path = dir.join("root.plan");
        fs::write(&plan_path, encode_executable(&plan).unwrap()).unwrap();
        let plans = Arc::new(PlanAssets::load(&[plan_path]).unwrap());
        let auth = Auth::new(key(99).did().clone(), [key(1).did().clone()], 0, LIMIT, 4)
            .unwrap()
            .with_sessions(
                key(99),
                SessionConfig {
                    lifetime_ms: 90_000,
                    valid_for_ms: 2_000,
                    ..Default::default()
                },
            )
            .unwrap();
        let space = Space::start(
            SpaceConfig {
                id: vec![1; 32],
                database: dir.join("real-space.sqlite"),
                limits: Default::default(),
            },
            ExecSpaceCore::new(plans.clone(), auth.principals(), Default::default()),
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve(
            listener,
            HttpConfig {
                static_dir: public,
                auth,
                plans,
            },
            space,
            async {
                let _ = done.await;
            },
        ));
        Self { addr, stop, task }
    }

    async fn shutdown(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }

    async fn subscribe(&self, kind: ClientKind, resume: bool) -> Vec<u8> {
        self.subscribe_instance(kind, resume, vec![2; 32]).await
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
            signing_key: key(1).did().to_string(),
            signature: key(1)
                .try_sign(&open_bytes(&nonce, &identity, &self.addr.to_string()))
                .unwrap()
                .to_vec(),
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
            space: vec![1; 32],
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
        let signature = body.as_object_mut().unwrap().remove("signature").unwrap();
        verify_principal_signature(
            key(99).did().as_str(),
            &description_bytes(&self.addr.to_string(), &body),
            &hex::decode(signature.as_str().unwrap()).unwrap(),
        )
        .unwrap();
        body["builds"].as_array().unwrap().clone()
    }
}

#[tokio::test]
async fn t_conn_8_checks_each_plan_on_first_and_resume_and_keeps_rows_plan_free() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path()).await;
    let mut core = CoreSupport {
        formats: vec![1],
        profiles: vec![BOOTSTRAP_EXECUTION_PROFILE.0],
    };
    for resume in [false, true] {
        let packet = server
            .subscribe(ClientKind::Engine(core.clone()), resume)
            .await;
        assert!(matches!(
            Control::decode(&packet),
            Some(Control::Closing {
                reason: Closing::Features,
                ..
            })
        ));
    }
    core.profiles.push([7; 32]);
    let packet = server
        .subscribe(ClientKind::Engine(core.clone()), false)
        .await;
    let ServerMessage::First(engine) = ServerMessage::decode(&packet).unwrap() else {
        panic!()
    };
    assert!(engine.dictionaries.plans.len() > 4);
    assert_eq!(engine.rows, vec![9, 8, 7]);
    // C.6 routes ClientKind::Row through verified structural PlanAssets (READ-12),
    // so a synthetic OtherProfile without installed PlanAssets refuses without
    // emitting Closing::Features (CONN-19).
    let packet = server.subscribe(ClientKind::Row, false).await;
    assert!(!matches!(
        Control::decode(&packet),
        Some(Control::Closing {
            reason: Closing::Features,
            ..
        })
    ));
    server.shutdown().await;

    // Against a real installed plan, ClientKind::Row receives identical rows
    // with zero plan bytes (CONN-19 / READ-12).
    let real = Server::start_real(dir.path()).await;
    let engine_packet = real
        .subscribe_instance(ClientKind::Engine(core), false, vec![])
        .await;
    let ServerMessage::First(real_engine) = ServerMessage::decode(&engine_packet).unwrap() else {
        panic!()
    };
    assert!(real_engine.dictionaries.plans.len() > 4);
    let row_packet = real
        .subscribe_instance(ClientKind::Row, false, vec![])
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

async fn check_asset(addr: SocketAddr, file: &Value) {
    let mut socket = TcpStream::connect(addr).await.unwrap();
    let path = file["path"].as_str().unwrap();
    socket
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
    let mut response = vec![];
    socket.read_to_end(&mut response).await.unwrap();
    let end = response.windows(4).position(|p| p == b"\r\n\r\n").unwrap() + 4;
    let headers = std::str::from_utf8(&response[..end]).unwrap();
    assert!(headers.starts_with("HTTP/1.1 200"));
    assert!(headers.contains("cache-control: public, max-age=31536000, immutable"));
    assert!(headers.contains(&format!(
        "content-type: {}",
        file["contentType"].as_str().unwrap()
    )));
    assert_eq!(file["length"], response.len() - end);
    assert_eq!(
        file["sha256"],
        hex::encode(Sha256::digest(&response[end..]))
    );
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
