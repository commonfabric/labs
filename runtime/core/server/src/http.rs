//! HTTP asset delivery and the authenticated binary session endpoint.

use std::{
    collections::BTreeMap, fs, future::Future, net::SocketAddr, path::PathBuf, sync::Arc,
    time::Duration,
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{
        ConnectInfo, Path, Request, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use commonfabric_core_ir::plan::{
    PlanHash, SubPlanTarget, decode_executable, decode_plan, encode_executable, executable_hash,
};
use commonfabric_core_store::binding::Store;
use commonfabric_core_verify::InstalledPlan;
use serde::Serialize;
use tokio::{net::TcpListener, sync::mpsc, time::timeout};
use tokio_util::task::TaskTracker;
use tower_http::services::ServeFile;

use crate::{
    HostResult,
    auth::{Auth, PROTOCOL, hex},
    protocol::{ClientMessage, MAX_FRAME_BYTES},
    queue::{Queue, Space},
    session::{Outbound, Session},
};

const WRITE_DEADLINE: Duration = Duration::from_secs(10);

/// Verified plan files supplied by the operator for HTTP delivery.
#[derive(Default)]
pub struct PlanAssets {
    entries: BTreeMap<PlanHash, PlanAsset>,
    order: Vec<PlanHash>,
}

struct PlanAsset {
    bytes: Bytes,
    installed: InstalledPlan,
}

impl PlanAssets {
    /// Loads compiled plan files, resolving imports against the supplied files.
    pub fn load(paths: &[PathBuf]) -> HostResult<Self> {
        let mut pending = BTreeMap::new();
        for path in paths {
            let bytes = fs::read(path)?;
            let executable = match decode_plan(&bytes) {
                Ok(plan) => plan.executable,
                Err(_) => decode_executable(&bytes)?,
            };
            let hash = executable_hash(&executable)?;
            pending.insert(hash, (bytes, executable));
        }
        let mut assets = Self::default();
        while !pending.is_empty() {
            let ready = pending
                .iter()
                .find(|(_, (_, executable))| {
                    executable.sub_plans.values().all(|sub| match sub.target {
                        SubPlanTarget::Plan { hash } => assets.entries.contains_key(&hash),
                        SubPlanTarget::Reference { .. } => true,
                    })
                })
                .map(|(&hash, _)| hash)
                .ok_or("An installed plan has an unresolved import")?;
            let (bytes, executable) = pending.remove(&ready).expect("ready plan exists");
            let mut imports: Vec<_> = executable
                .sub_plans
                .values()
                .filter_map(|sub| match sub.target {
                    SubPlanTarget::Plan { hash } => Some(hash),
                    SubPlanTarget::Reference { .. } => None,
                })
                .collect();
            imports.sort_unstable();
            imports.dedup();
            let imports: Vec<_> = imports
                .iter()
                .map(|hash| &assets.entries[hash].installed)
                .collect();
            let installed = InstalledPlan::install_with_imports(
                &encode_executable(&executable)?,
                ready,
                &imports,
            )?;
            assets.order.push(ready);
            assets.entries.insert(
                ready,
                PlanAsset {
                    bytes: Bytes::from(bytes),
                    installed,
                },
            );
        }
        Ok(assets)
    }

    /// Installs the verified executables when the worker opens its store.
    pub fn install(&self, store: &mut Store) -> HostResult<()> {
        for hash in &self.order {
            store.install_plan(self.entries[hash].installed.verified().executable())?;
        }
        Ok(())
    }
}

/// HTTP settings for one running space.
pub struct HttpConfig {
    pub static_dir: PathBuf,
    pub plans: Arc<PlanAssets>,
    pub auth: Auth,
}

struct HttpState {
    queue: Arc<Queue>,
    address: SocketAddr,
    static_dir: PathBuf,
    plans: Arc<PlanAssets>,
    auth: Auth,
    connections: TaskTracker,
}

/// Serves the configured assets and WebSockets until the shutdown signal.
/// A production deployment terminates TLS before forwarding to this listener.
pub async fn serve(
    listener: TcpListener,
    config: HttpConfig,
    space: Space,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> HostResult<()> {
    let address = listener.local_addr()?;
    if config.auth.development_enabled() && !address.ip().is_loopback() {
        space.shutdown().await?;
        return Err("Development principals require a loopback listener".into());
    }
    let static_dir = match fs::canonicalize(config.static_dir) {
        Ok(path) => path,
        Err(error) => {
            space.shutdown().await?;
            return Err(error.into());
        }
    };
    if !static_dir.is_dir() {
        space.shutdown().await?;
        return Err("The static asset root must be a directory".into());
    }
    if space.database.starts_with(&static_dir) {
        space.shutdown().await?;
        return Err("The space database must be outside the public asset root".into());
    }
    let connections = TaskTracker::new();
    let queue = space.queue.clone();
    let accepting = queue.clone();
    let state = Arc::new(HttpState {
        queue,
        address,
        static_dir,
        plans: config.plans,
        auth: config.auth,
        connections: connections.clone(),
    });
    let router = Router::new()
        .route("/health", get(health))
        .route("/auth/challenge", get(challenge))
        .route("/auth/dev/{principal}", post(development))
        .route("/ws", get(websocket))
        .route("/plans/{file}", get(plan))
        .fallback(static_file)
        .with_state(state);
    let network = axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown.await;
        accepting.stop();
    })
    .await;
    let parked = space.shutdown().await;
    connections.close();
    connections.wait().await;
    network?;
    parked
}

#[derive(Serialize)]
struct Health {
    status: &'static str,
    space: String,
    installed_plan_hashes: Vec<String>,
}

async fn health(State(state): State<Arc<HttpState>>) -> Response {
    let ready = state.queue.is_ready();
    (
        if ready {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        [(header::CACHE_CONTROL, "no-store")],
        Json(Health {
            status: if ready { "ready" } else { "unavailable" },
            space: hex(&state.queue.id),
            installed_plan_hashes: state
                .plans
                .entries
                .keys()
                .map(|hash| hex(&hash.0))
                .collect(),
        }),
    )
        .into_response()
}

async fn challenge(State(state): State<Arc<HttpState>>) -> Response {
    match state.auth.challenge() {
        Some(challenge) => ([(header::CACHE_CONTROL, "no-store")], Json(challenge)).into_response(),
        None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    }
}

#[derive(Serialize)]
struct DevelopmentProof {
    proof: String,
}

async fn development(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(index): Path<usize>,
    headers: HeaderMap,
) -> Response {
    if !state.auth.development_enabled() {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !local_origin(&state, peer, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state.auth.development_proof(index) {
        Some(proof) => (
            [(header::CACHE_CONTROL, "no-store")],
            Json(DevelopmentProof { proof }),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn local_origin(state: &HttpState, peer: SocketAddr, headers: &HeaderMap) -> bool {
    if !peer.ip().is_loopback() {
        return false;
    }
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|host| host.to_str().ok())
    else {
        return false;
    };
    let port = state.address.port();
    (host == state.address.to_string() || host == format!("localhost:{port}"))
        && headers
            .get(header::ORIGIN)
            .and_then(|origin| origin.to_str().ok())
            == Some(format!("http://{host}").as_str())
}

async fn websocket(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    upgrade: WebSocketUpgrade,
) -> Response {
    if state.auth.development_enabled() && !local_origin(&state, peer, &headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let mut protocols = headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|header| header.split(','))
        .map(str::trim);
    let mut has_protocol = false;
    let mut proof = None;
    for protocol in &mut protocols {
        if protocol == PROTOCOL {
            has_protocol = true;
        } else if protocol.starts_with("cf-auth.") && proof.replace(protocol).is_some() {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    }
    let principal = has_protocol
        .then_some(proof)
        .flatten()
        .and_then(|proof| state.auth.authenticate(proof));
    let Some(principal) = principal else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some((session, output)) = state.queue.connect(principal) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let connection = Connection {
        queue: state.queue.clone(),
        session,
    };
    let tracked = state.connections.token();
    upgrade
        .protocols([PROTOCOL])
        .max_message_size(MAX_FRAME_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .on_upgrade(move |socket| async move {
            let _tracked = tracked;
            connection.run(socket, output).await;
        })
}

struct Connection {
    queue: Arc<Queue>,
    session: Arc<Session>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.queue.disconnect(&self.session);
    }
}

impl Connection {
    async fn run(&self, mut socket: WebSocket, mut output: mpsc::Receiver<Outbound>) {
        loop {
            tokio::select! {
                biased;
                _ = self.session.closed.cancelled() => break,
                _ = self.session.finished.cancelled() => {
                    output.close();
                    let _ = timeout(WRITE_DEADLINE, async {
                        while let Some(message) = output.recv().await {
                            socket.send(Message::Binary(message.bytes.into())).await?;
                        }
                        socket.send(Message::Close(None)).await
                    }).await;
                    break;
                }
                Some(outbound) = output.recv() => {
                    let send = socket.send(Message::Binary(outbound.bytes.into()));
                    if !matches!(timeout(WRITE_DEADLINE, send).await, Ok(Ok(()))) {
                        break;
                    }
                }
                message = socket.recv() => {
                    match message {
                        Some(Ok(Message::Binary(bytes))) => {
                            let Ok(message) = ClientMessage::decode(&bytes) else {
                                break;
                            };
                            self.queue.request(&self.session, message, bytes.len());
                        }
                        Some(Ok(Message::Ping(bytes))) => {
                            let send = socket.send(Message::Pong(bytes));
                            if !matches!(timeout(WRITE_DEADLINE, send).await, Ok(Ok(()))) {
                                break;
                            }
                        }
                        Some(Ok(Message::Pong(_))) => {}
                        _ => break,
                    }
                }
            }
        }
    }
}

async fn plan(State(state): State<Arc<HttpState>>, Path(file): Path<String>) -> Response {
    let asset = file
        .strip_suffix(".plan")
        .and_then(crate::auth::decode_hex::<32>)
        .and_then(|hash| state.plans.entries.get(&PlanHash(hash)));
    match asset {
        Some(asset) => (
            [
                (header::CONTENT_TYPE, "application/octet-stream"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            asset.bytes.clone(),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn static_file(State(state): State<Arc<HttpState>>, request: Request) -> Response {
    if request.method() != axum::http::Method::GET && request.method() != axum::http::Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let target = request.uri().path().trim_start_matches('/');
    let target = if target.is_empty() {
        "index.html"
    } else {
        target
    };
    let Ok(target) = percent_encoding::percent_decode_str(target).decode_utf8() else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(path) = tokio::fs::canonicalize(state.static_dir.join(target.as_ref())).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if !path.starts_with(&state.static_dir) || !path.is_file() {
        return StatusCode::NOT_FOUND.into_response();
    }
    match ServeFile::new(path).try_call(request).await {
        Ok(response) => {
            let mut response = response.map(Body::new);
            response.headers_mut().insert(
                header::X_CONTENT_TYPE_OPTIONS,
                "nosniff".parse().expect("static header"),
            );
            response
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}
