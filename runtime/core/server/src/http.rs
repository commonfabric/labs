//! HTTP asset delivery and the authenticated binary session endpoint.

use std::{
    collections::BTreeMap, fs, future::Future, net::SocketAddr, path::PathBuf, pin::pin, sync::Arc,
    time::Duration,
};

use axum::{
    Extension, Json, Router,
    body::{Body, Bytes},
    extract::{
        ConnectInfo, Path, Request, State, WebSocketUpgrade,
        ws::{Message, WebSocket},
    },
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
    serve::Listener,
};
use commonfabric_core_ir::plan::{
    PlanHash, SubPlanTarget, decode_executable, decode_plan, encode_executable, executable_hash,
};
use commonfabric_core_store::binding::Store;
use commonfabric_core_verify::InstalledPlan;
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use serde::Serialize;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinSet,
    time::{timeout, timeout_at},
};
use tokio_util::{sync::CancellationToken, task::TaskTracker};
use tower_http::services::ServeFile;

use crate::{
    HostResult,
    auth::{Auth, Challenge, PROTOCOL, hex},
    protocol::{ClientMessage, MAX_FRAME_BYTES},
    queue::{Queue, Space},
    session::{Outbound, Session},
};

const WRITE_DEADLINE: Duration = Duration::from_secs(10);
const HTTP_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

/// Verified plan files supplied by the operator for HTTP delivery.
#[derive(Default)]
pub struct PlanAssets {
    pub(crate) entries: BTreeMap<PlanHash, PlanAsset>,
    order: Vec<PlanHash>,
}

pub(crate) struct PlanAsset {
    bytes: Bytes,
    pub(crate) installed: InstalledPlan,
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
    stopping: CancellationToken,
}

/// Serves the configured assets and WebSockets until the shutdown signal.
/// A production deployment terminates TLS before forwarding to this listener.
pub async fn serve(
    mut listener: TcpListener,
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
    let stopping = CancellationToken::new();
    let state = Arc::new(HttpState {
        queue: queue.clone(),
        address,
        static_dir,
        plans: config.plans,
        auth: config.auth,
        connections: connections.clone(),
        stopping: stopping.clone(),
    });
    let router = Router::new()
        .route("/api/bootstrap", get(bootstrap))
        .route("/health", get(health))
        .route("/auth/dev/{principal}", post(development))
        .route("/ws", get(websocket))
        .route("/plans/{file}", get(plan))
        .fallback(static_file)
        .with_state(state);
    let mut shutdown = pin!(shutdown);
    let mut http = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = &mut shutdown => break,
            Some(_) = http.join_next() => {},
            (stream, peer) = Listener::accept(&mut listener) => {
                let router = router.clone().layer(Extension(ConnectInfo(peer)));
                http.spawn(serve_connection(stream, router, stopping.clone()));
            }
        }
    }
    drop(listener);
    queue.stop();
    stopping.cancel();
    let drain_http = async {
        if timeout(HTTP_DRAIN_TIMEOUT, async {
            while http.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            http.shutdown().await;
        }
    };
    let (parked, ()) = tokio::join!(space.shutdown(), drain_http);
    connections.close();
    connections.wait().await;
    parked
}

/// Serves one HTTP connection with graceful shutdown until its task is aborted.
async fn serve_connection(stream: TcpStream, router: Router, stopping: CancellationToken) {
    let service = TowerToHyperService::new(router);
    let mut builder = http1::Builder::new();
    builder.timer(TokioTimer::new());
    let mut connection = pin!(
        builder
            .serve_connection(TokioIo::new(stream), service)
            .with_upgrades()
    );
    tokio::select! {
        _ = &mut connection => {}
        _ = stopping.cancelled() => {
            connection.as_mut().graceful_shutdown();
            let _ = connection.await;
        }
    }
}

async fn bootstrap(State(state): State<Arc<HttpState>>) -> Response {
    let instances = state
        .plans
        .entries
        .iter()
        .filter_map(|(hash, asset)| {
            let verified = asset.installed.verified();
            let (&view, _) = verified
                .executable()
                .views
                .iter()
                .find(|(_, view)| view.template.is_some())?;
            Some(serde_json::json!({
                "instanceId": hex(&hash.0),
                "planHash": hex(&hash.0),
                "rootViewId": view.0
            }))
        })
        .collect::<Vec<_>>();
    let body = Json(serde_json::json!({
        "spaceId": hex(&state.queue.id),
        "instances": instances,
        "viewers": state.auth.viewers()
    }));
    ([(header::CACHE_CONTROL, "no-store")], body).into_response()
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

#[derive(Serialize)]
struct DevelopmentProof {
    proof: String,
}

async fn development(
    State(state): State<Arc<HttpState>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Path(index): Path<usize>,
    headers: HeaderMap,
    Json(challenge): Json<Challenge>,
) -> Response {
    if !state.auth.development_enabled() {
        return StatusCode::NOT_FOUND.into_response();
    }
    if !local_origin(&state, peer, &headers) {
        return StatusCode::FORBIDDEN.into_response();
    }
    match state.auth.development_proof(index, &challenge) {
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
    let has_protocol = headers
        .get_all(header::SEC_WEBSOCKET_PROTOCOL)
        .iter()
        .filter_map(|header| header.to_str().ok())
        .flat_map(|header| header.split(','))
        .any(|protocol| protocol.trim() == PROTOCOL);
    if !has_protocol {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if !state.queue.is_ready() {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let tracked = state.connections.token();
    upgrade
        .protocols([PROTOCOL])
        .max_message_size(MAX_FRAME_BYTES)
        .max_frame_size(MAX_FRAME_BYTES)
        .on_upgrade(move |mut socket| async move {
            let _tracked = tracked;
            let principal = tokio::select! {
                _ = state.stopping.cancelled() => return,
                principal = authenticate(&state.auth, &mut socket) => principal,
            };
            let Some((session, output)) =
                principal.and_then(|principal| state.queue.connect(principal))
            else {
                let _ = timeout(WRITE_DEADLINE, socket.send(Message::Close(None))).await;
                return;
            };
            let connection = Connection {
                queue: state.queue.clone(),
                session,
            };
            connection.run(socket, output).await;
        })
}

/// Completes the connection's text handshake before reading application frames.
async fn authenticate(
    auth: &Auth,
    socket: &mut WebSocket,
) -> Option<commonfabric_core_store::events::PrincipalId> {
    let challenge = auth.challenge()?;
    let deadline = challenge.expires.into();
    let message = serde_json::to_string(&challenge.message).ok()?;
    timeout_at(deadline, socket.send(Message::Text(message.into())))
        .await
        .ok()?
        .ok()?;
    let Message::Text(proof) = timeout_at(deadline, socket.recv()).await.ok()??.ok()? else {
        return None;
    };
    auth.authenticate(challenge, proof.as_str())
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
                            let queue = self.queue.clone();
                            let session = self.session.clone();
                            let size = bytes.len();
                            let result = tokio::task::spawn_blocking(move || queue.request(session, message, size)).await;
                            match result {
                                Ok(Ok(())) => {}
                                Ok(Err(error)) => {
                                    eprintln!("Space admission failed: {error}");
                                    self.queue.stop();
                                    break;
                                }
                                Err(error) => {
                                    eprintln!("Space admission task failed: {error}");
                                    self.queue.stop();
                                    break;
                                }
                            }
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
