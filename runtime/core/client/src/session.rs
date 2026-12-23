//! Discovery and signed leases share a deployment authority and TLS roots.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use commonfabric_core_address::Authority;
use commonfabric_core_identity::{
    Delegation, MlDsa65Did, PublicKey, ReadDelegation, Scope, SigningKey, verify_chain,
    verify_sign1,
};
use commonfabric_core_protocol::session::{
    self, ClientKind, Control, Further, Limits, Open, Refused, Routing,
};
use commonfabric_core_protocol::{
    lifecycle::{D52_COMPACT, LOCK_EDITS, PROTOCOL, WRITE_BOUND, missing},
    lifecycle::{open_proof, renew_bytes, verify_description, welcome_bytes},
    protocol::{Refusal, ServerMessage},
};
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Request, Uri, body::Bytes, client::conn::http1};
use hyper_util::rt::TokioIo;
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
    time::{Instant, sleep_until, timeout},
};
use tokio_rustls::{
    TlsConnector,
    rustls::{
        ClientConfig as TlsConfig, RootCertStore,
        pki_types::{CertificateDer, pem::PemObject},
    },
};
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config,
    tungstenite::{Message, client::IntoClientRequest},
};

mod routes;
use crate::{ClientError, ClientResult, Failure, Id, Journal, Json, Result, json, random, usage};
use routes::Routes;
pub use routes::{EngineDelivery, EngineMount, EngineStream};
pub(crate) use routes::{Inbox, Key};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
const TIMEOUT: Duration = Duration::from_secs(60);

/// Network deadlines and additional PEM certificates trusted by both transports.
#[derive(Clone, Debug)]
pub struct ClientConfig {
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub ca_roots: Vec<Vec<u8>>,
    /// Negotiate the native engine profile for a host that links the core.
    pub engine: bool,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: TIMEOUT,
            request_timeout: TIMEOUT,
            ca_roots: Vec::new(),
            engine: false,
        }
    }
}

impl ClientConfig {
    /// The TLS configuration for `wss://` sessions: the web PKI roots and
    /// `ca_roots`, with the aws-lc-rs provider named explicitly, so it holds in
    /// a binary that links another rustls provider too.
    pub fn tls(&self) -> Result<Arc<TlsConfig>> {
        let mut roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        for pem in &self.ca_roots {
            let count = roots.len();
            for der in CertificateDer::pem_slice_iter(pem) {
                roots
                    .add(der.map_err(|_| usage("Invalid PEM certificate"))?)
                    .map_err(|_| usage("Invalid CA certificate"))?;
            }
            if roots.len() == count {
                return Err(usage("Expected a PEM certificate").into());
            }
        }
        let config = TlsConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
        Ok(Arc::new(config))
    }
}

/// Key and ordered authority statements for one session.
pub struct Credentials {
    pub signer: SigningKey,
    pub chain: Vec<Delegation>,
    pub scope: Option<Scope>,
    pub deployment: Option<MlDsa65Did>,
}

struct Destination {
    config: Arc<ClientConfig>,
    endpoint: String,
    authority: Authority,
    deployment: MlDsa65Did,
    journal: Journal,
}

/// A lease on a shared socket. Clones share request routing and interface metadata.
#[derive(Clone)]
pub struct Client {
    pub(crate) space_keys: Arc<std::sync::Mutex<BTreeMap<Id, Vec<u8>>>>,
    pub(crate) busy: Arc<std::sync::Mutex<std::collections::BTreeSet<Id>>>,
    /// How requests answered `busy` are retried; `None` retries nothing.
    pub(crate) busy_retry: Option<crate::BusyRetry>,
    pub(crate) busy_hook: Option<crate::retry::BusyHook>,
    pub(crate) generations: Arc<std::sync::Mutex<BTreeMap<Id, u64>>>,
    pub(crate) interaction: Option<commonfabric_core_protocol::interaction::Session>,
    challenge: (u64, Instant),
    commands: mpsc::Sender<Command>,
    routes: Arc<Routes>,
    session: u32,
    reads_for: Option<ReadDelegation>,
    #[cfg(feature = "replica")]
    retention_ms: Option<u64>,
    #[cfg(feature = "replica")]
    discovery: Option<Arc<crate::replica::Discovery>>,
    /// Session count bound advertised by the deployment.
    pub max_sessions: Option<u32>,
    pub(crate) auto_reconnect: bool,
    pub(crate) lock_edits: bool,
    pub(crate) system_patterns: Option<Arc<Json>>,
    pub(crate) credentials: Arc<Credentials>,
    pub(crate) endpoint: String,
    pub(crate) journal: Journal,
    journal_root: Journal,
    pub(crate) authority: Authority,
    pub(crate) deployment: MlDsa65Did,
    pub(crate) principal: MlDsa65Did,
    pub(crate) branch: Option<u64>,
    token: Id,
    pub(crate) config: Arc<ClientConfig>,
    pub(crate) cache: crate::read::Cache,
    pub retry_window_ms: u64,
    pub limits: Limits,
}

async fn discovery_stream(name: &str, port: u16) -> Result<TcpStream> {
    let tcp = TcpStream::connect((name, port))
        .await
        .map_err(|e| ClientError::Unreachable(e.to_string()))?;
    tcp.set_nodelay(true)?;
    Ok(tcp)
}

async fn connect_socket(url: &str, tls: Arc<TlsConfig>) -> Result<Socket> {
    let mut request = url.into_client_request()?;
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse()?);
    let (socket, response) =
        connect_async_tls_with_config(request, None, true, Some(Connector::Rustls(tls))).await?;
    if response
        .headers()
        .get("sec-websocket-protocol")
        .is_none_or(|h| h != PROTOCOL)
    {
        return Err("Row protocol missing".into());
    }
    Ok(socket)
}

pub(crate) async fn http<B>(
    authority: &str,
    tls: bool,
    config: &ClientConfig,
    request: Request<B>,
) -> Result<hyper::Response<hyper::body::Incoming>>
where
    B: hyper::body::Body<Data = Bytes> + Send + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    let host = authority.parse::<hyper::http::uri::Authority>()?;
    let name = host.host().trim_matches(['[', ']']);
    let tcp = discovery_stream(name, host.port_u16().unwrap_or(if tls { 443 } else { 80 })).await?;
    let stream = if tls {
        MaybeTlsStream::Rustls(
            TlsConnector::from(config.tls()?)
                .connect(name.to_owned().try_into()?, tcp)
                .await
                .map_err(|e| ClientError::Unreachable(e.to_string()))?,
        )
    } else {
        MaybeTlsStream::Plain(tcp)
    };
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(connection);
    let response = sender.send_request(request).await?;
    if !response.status().is_success() {
        let message = format!("Server returned {}", response.status());
        return Err(if response.status() == hyper::StatusCode::NOT_FOUND {
            ClientError::NotFound(message)
        } else if response.status().is_server_error() {
            ClientError::Unreachable(message)
        } else {
            ClientError::Refused {
                class: Some(response.status().to_string()),
                message,
            }
        }
        .into());
    }
    Ok(response)
}

pub(crate) async fn response_json(
    response: hyper::Response<hyper::body::Incoming>,
) -> Result<Json> {
    let bytes = Limited::new(response.into_body(), 1024 * 1024)
        .collect()
        .await?
        .to_bytes();
    Ok(serde_json::from_slice(&bytes)?)
}

async fn discover(authority: &str, tls: bool, config: &ClientConfig) -> Result<Json> {
    let request = Request::get("/.well-known/cf-server")
        .header("host", authority)
        .body(Full::default())?;
    let body = response_json(http(authority, tls, config, request).await?).await?;
    // A deployment that requires a feature this client lacks may sign its
    // description in a form the client cannot read, so the requirement is
    // checked first, as the deployment would check the client's `open`
    // (CONN-7).
    let requires: Vec<String> = serde_json::from_value(body["requires"].clone())
        .map_err(|_| "Invalid description requirements")?;
    let absent = missing(&requires, &understands(config.engine));
    if !absent.is_empty() {
        return Err(refusal(Refused::UpdateRequired, absent, None).into());
    }
    // The verifier consumes the envelope. Keep it for offline verification.
    verify_description(authority, &mut body.clone())?;
    Ok(body)
}

/// The features this client lists as understood in every `open`.
const UNDERSTANDS: [&str; 5] = ["base", "d52", D52_COMPACT, WRITE_BOUND, LOCK_EDITS];

fn understands(engine: bool) -> Vec<String> {
    let mut features = UNDERSTANDS.map(String::from).to_vec();
    if engine && cfg!(feature = "replica") {
        features.push("replica".into());
    }
    features
}

fn refusal(reason: Refused, features: Vec<String>, retry_after_ms: Option<u32>) -> Failure {
    Failure(json!({
        "status": "refused", "reason": reason, "features": features,
        "retry_after_ms": retry_after_ms
    }))
}

fn wake_body(
    key: &SigningKey,
    deployment: &MlDsa65Did,
    source: &crate::Address,
    lineage: Id,
    time: u64,
) -> Result<Vec<u8>> {
    let mut body = b"cf-row/wake-followers-v2\0".to_vec();
    body.extend(deployment.digest());
    body.extend(key.did().digest());
    body.extend(time.to_le_bytes());
    body.extend(crate::releases::space_id(source)?);
    body.extend(lineage);
    body.extend(source.to_string().as_bytes());
    // The signature follows the command, and the operator's key follows it.
    body.extend(key.try_sign(&body)?);
    body.extend(key.public_key());
    Ok(body)
}

async fn binary(socket: &mut Socket) -> Result<Vec<u8>> {
    loop {
        match socket
            .next()
            .await
            .ok_or(std::io::ErrorKind::UnexpectedEof)
            .map_err(std::io::Error::from)??
        {
            Message::Binary(bytes) => return Ok(bytes.to_vec()),
            Message::Ping(_) => socket.flush().await?,
            Message::Pong(_) => (),
            Message::Close(_) => {
                return Err(std::io::Error::from(std::io::ErrorKind::ConnectionAborted).into());
            }
            _ => return Err("Expected binary session message".into()),
        }
    }
}

fn control(bytes: &[u8]) -> Result<Option<Control>> {
    match Control::decode(bytes) {
        Some(Control::Refused {
            reason,
            features,
            retry_after_ms,
        }) => Err(refusal(reason, features, retry_after_ms).into()),
        Some(Control::Closing {
            reason,
            retry_after_ms,
        }) => Err(Failure(json!({
            "status": "closing", "reason": reason, "retry_after_ms": retry_after_ms
        }))
        .into()),
        other => Ok(other),
    }
}

pub(crate) fn discovery_origin(endpoint: &str) -> Result<(Uri, Authority)> {
    let uri: Uri = endpoint
        .parse()
        .map_err(|_| usage("Expected a WebSocket origin"))?;
    uri.scheme_str()
        .filter(|s| matches!(*s, "ws" | "wss"))
        .ok_or_else(|| usage("Expected ws or wss"))?;
    let host = uri
        .authority()
        .filter(|a| {
            !a.as_str().contains('@')
                && matches!(uri.path(), "" | "/" | "/ws")
                && uri.query().is_none()
        })
        .ok_or_else(|| usage("Expected a WebSocket origin"))?;
    let authority = Authority::new(host.host(), host.port_u16())?;
    Ok((uri, authority))
}

async fn discover_endpoint(
    endpoint: &str,
    credentials: &Credentials,
    config: &ClientConfig,
) -> Result<(Uri, Authority, MlDsa65Did, Json)> {
    let (uri, authority) = discovery_origin(endpoint)?;
    let host = uri
        .authority()
        .ok_or("Missing deployment authority")?
        .as_str();
    let scheme = uri.scheme_str().ok_or("Missing deployment scheme")?;
    let body = discover(host, scheme == "wss", config).await?;
    let deployment: MlDsa65Did = body["identity"]
        .as_str()
        .ok_or("No deployment identity")?
        .parse()?;
    if credentials
        .deployment
        .as_ref()
        .is_some_and(|d| d != &deployment)
    {
        return Err("Deployment identity mismatch".into());
    }
    if credentials
        .scope
        .as_ref()
        .is_some_and(|s| s.reads.is_some())
        && credentials
            .chain
            .iter()
            .any(|l| l.kind == commonfabric_core_identity::Kind::ActsFor)
        && !body["offers"]
            .as_array()
            .is_some_and(|names| names.iter().any(|n| n == WRITE_BOUND))
    {
        return Err("Deployment does not offer acts-for-write-bound".into());
    }
    Ok((uri, authority, deployment, body))
}

impl Client {
    /// Requests a deployment-local wake over HTTP. The operator never
    /// opens a space session or submits an upgrade event.
    pub async fn wake_followers(
        endpoint: &str,
        credentials: &Credentials,
        source: &crate::Address,
        lineage: Id,
    ) -> Result<Json> {
        if !credentials.chain.is_empty() || credentials.scope.is_some() {
            return Err(usage("Use a direct operator key without a session scope").into());
        }
        let (uri, _, deployment, _) = timeout(
            TIMEOUT,
            discover_endpoint(endpoint, credentials, &ClientConfig::default()),
        )
        .await??;
        // The operator waits for all destinations, including any paged
        // migrations interleaved with live writers.
        timeout(Duration::from_secs(300), async {
            let authority = uri
                .authority()
                .ok_or("Missing deployment authority")?
                .as_str();
            let body = wake_body(
                &credentials.signer,
                &deployment,
                source,
                lineage,
                crate::now(),
            )?;
            let request = Request::post("/operator/wake-followers")
                .header("host", authority)
                .header("content-type", "application/octet-stream")
                .body(Full::new(Bytes::from(body)))?;
            response_json(
                http(
                    authority,
                    uri.scheme_str() == Some("wss"),
                    &ClientConfig::default(),
                    request,
                )
                .await?,
            )
            .await
        })
        .await?
    }

    /// Discovers a signed description before presenting any credentials.
    pub async fn connect(
        endpoint: &str,
        credentials: Arc<Credentials>,
        journal: Journal,
        branch: Option<u64>,
    ) -> Result<Self> {
        Self::connect_inner(
            endpoint,
            credentials,
            journal,
            branch,
            None,
            Arc::new(ClientConfig::default()),
            None,
        )
        .await
    }

    /// Opens a signed engine lease for projected reads and rendered mounts.
    /// The host coordinates recovery of the whole lease after a disconnect.
    pub async fn connect_engine(
        endpoint: &str,
        credentials: Arc<Credentials>,
        journal: Journal,
        branch: Option<u64>,
    ) -> Result<Self> {
        Self::connect_inner(
            endpoint,
            credentials,
            journal,
            branch,
            None,
            Arc::new(ClientConfig {
                engine: true,
                ..Default::default()
            }),
            None,
        )
        .await
    }

    /// Applies one deadline to discovery, TLS, and signed session opening.
    pub async fn connect_with_config(
        endpoint: &str,
        credentials: Arc<Credentials>,
        journal: Journal,
        branch: Option<u64>,
        config: ClientConfig,
    ) -> ClientResult<Self> {
        Self::connect_inner(
            endpoint,
            credentials,
            journal,
            branch,
            None,
            Arc::new(config),
            None,
        )
        .await
        .map_err(ClientError::classify)
    }

    /// Leaves recovery to a caller that queries settlement before replay.
    pub fn manual_recovery(&mut self) {
        self.auto_reconnect = false;
    }

    /// Replaces this lease only after authenticating the same deployment.
    /// Handles and subscriptions on the prior lease remain bound to it.
    pub async fn reconnect(&mut self) -> ClientResult<()> {
        *self = self.reopened().await.map_err(ClientError::classify)?;
        Ok(())
    }

    pub(crate) async fn reopened(&self) -> Result<Self> {
        let mut next = Self::connect_inner(
            &self.endpoint,
            self.credentials.clone(),
            self.journal.clone(),
            self.branch,
            self.reads_for.clone(),
            self.config.clone(),
            Some(&self.deployment),
        )
        .await?;
        next.journal_root = self.journal_root.clone();
        next.auto_reconnect = self.auto_reconnect;
        next.busy_retry = self.busy_retry;
        next.busy_hook.clone_from(&self.busy_hook);
        Ok(next)
    }

    async fn connect_inner(
        endpoint: &str,
        credentials: Arc<Credentials>,
        journal: Journal,
        branch: Option<u64>,
        reads_for: Option<ReadDelegation>,
        config: Arc<ClientConfig>,
        pinned: Option<&MlDsa65Did>,
    ) -> Result<Self> {
        timeout(config.connect_timeout, async {
            let tls = config.tls()?;
            #[cfg(feature = "replica")]
            let observed = crate::now();
            let (uri, authority, deployment, body) =
                discover_endpoint(endpoint, &credentials, &config).await?;
            if pinned.is_some_and(|d| d != &deployment) {
                return Err("Deployment identity mismatch".into());
            }
            let scheme = uri.scheme_str().ok_or("Missing deployment scheme")?;
            let host = uri
                .authority()
                .ok_or("Missing deployment authority")?
                .as_str();
            let path = body["socket"]
                .as_str()
                .filter(|p| p.starts_with('/') && !p.starts_with("//"))
                .ok_or("Expected same-origin socket path")?;
            let socket = connect_socket(&format!("{scheme}://{host}{path}"), tls).await?;
            let destination = Destination {
                config,
                endpoint: endpoint.into(),
                authority,
                deployment,
                journal,
            };
            let mut client = Self::authenticate(
                socket,
                host.into(),
                destination,
                credentials,
                reads_for,
                branch,
            )
            .await?;
            #[cfg(feature = "replica")]
            {
                let advertised = serde_json::from_value::<Vec<String>>(body["offers"].clone())
                    .ok()
                    .and_then(|names| session::retention_ms(&names));
                if client.retention_ms != advertised {
                    client.retention_ms = None;
                }
            }
            client.system_patterns = body.get("system_patterns").cloned().map(Arc::new);
            #[cfg(feature = "replica")]
            if client.config.engine {
                client.discovery = Some(Arc::new(crate::replica::Discovery {
                    observed,
                    origin: format!("{scheme}://{host}"),
                    body,
                }));
            }
            Ok(client)
        })
        .await?
    }

    async fn authenticate(
        socket: Socket,
        host: String,
        destination: Destination,
        credentials: Arc<Credentials>,
        reads_for: Option<ReadDelegation>,
        branch: Option<u64>,
    ) -> Result<Self> {
        let (commands, ready) = Connection::start(
            socket,
            host,
            &destination.config,
            destination.deployment.clone(),
            credentials.clone(),
            reads_for.clone(),
        );
        Ok(Self::from_welcome(
            ready.await??,
            commands,
            destination,
            credentials,
            reads_for,
            branch,
        ))
    }

    fn from_welcome(
        ready: Ready,
        commands: mpsc::Sender<Command>,
        destination: Destination,
        credentials: Arc<Credentials>,
        reads_for: Option<ReadDelegation>,
        branch: Option<u64>,
    ) -> Self {
        let Destination {
            config,
            endpoint,
            authority,
            deployment,
            journal: journal_root,
        } = destination;
        let journal = if ready.session == 0 {
            journal_root.clone()
        } else {
            Journal(journal_root.0.join(hex::encode(ready.principal.digest())))
        };
        Self {
            commands,
            credentials,
            endpoint,
            journal_root,
            journal,
            authority,
            deployment,
            branch,
            reads_for,
            session: ready.session,
            #[cfg(feature = "replica")]
            retention_ms: ready.retention_ms,
            #[cfg(feature = "replica")]
            discovery: None,
            interaction: Some(ready.interaction),
            challenge: ready.challenge,
            space_keys: Default::default(),
            generations: Default::default(),
            busy: Default::default(),
            busy_retry: Some(crate::BusyRetry::default()),
            busy_hook: None,
            routes: ready.routes,
            principal: ready.principal,
            token: ready.token,
            config: config.clone(),
            cache: Default::default(),
            retry_window_ms: ready.retry_window_ms,
            limits: ready.limits,
            max_sessions: ready.max_sessions,
            auto_reconnect: !config.engine,
            lock_edits: ready.lock_edits,
            system_patterns: None,
        }
    }

    /// Opens an independent row client on this socket, using its own signer and chain.
    pub async fn open_further_session(&self, credentials: Arc<Credentials>) -> Result<Self> {
        self.open_further_session_with_grant(credentials, None)
            .await
    }

    /// Presents an optional reads-for grant alongside the acting chain.
    pub async fn open_further_session_with_grant(
        &self,
        credentials: Arc<Credentials>,
        reads_for: Option<ReadDelegation>,
    ) -> Result<Self> {
        if self.commands.is_closed() {
            return Err(disconnected().into());
        }
        if !self.is_connected() {
            return Err("Session closed".into());
        }
        if credentials
            .deployment
            .as_ref()
            .is_some_and(|d| d != &self.deployment)
        {
            return Err("Deployment identity mismatch".into());
        }
        // The server waits for an `open` once it is asked for a session, so a
        // delegation it would refuse is found before asking.
        for_server(&credentials, reads_for.as_ref(), &self.deployment)?;
        let (opening, ready) = Opening::new(
            credentials.clone(),
            reads_for.clone(),
            true,
            self.config.engine,
        );
        let ready = timeout(self.config.request_timeout, async {
            self.commands
                .send(Command::Further(Box::new(opening)))
                .await
                .map_err(|_| disconnected())?;
            ready.await.map_err(|_| disconnected())
        })
        .await??;
        let destination = Destination {
            config: self.config.clone(),
            endpoint: self.endpoint.clone(),
            journal: self.journal_root.clone(),
            authority: self.authority.clone(),
            deployment: self.deployment.clone(),
        };
        let mut client = Self::from_welcome(
            ready?,
            self.commands.clone(),
            destination,
            credentials,
            reads_for,
            None,
        );
        #[cfg(feature = "replica")]
        if client.retention_ms != self.retention_ms {
            client.retention_ms = None;
        }
        #[cfg(feature = "replica")]
        client.discovery.clone_from(&self.discovery);
        client.system_patterns.clone_from(&self.system_patterns);
        client.busy_retry = self.busy_retry;
        client.busy_hook.clone_from(&self.busy_hook);
        Ok(client)
    }

    /// The lineage the deployment signed for a system pattern.
    pub fn system_lineage(&self, name: &str) -> Option<Id> {
        crate::fixed(self.system_patterns.as_ref()?[name].as_str()?).ok()
    }

    /// Connection-local number. Session zero uses untagged messages.
    pub fn session(&self) -> u32 {
        self.session
    }

    /// Estimate deployment time at the gesture using the same monotonic
    /// clock as lease expiry. The server still checks the render and age.
    pub fn gesture_time_ms(&self) -> u64 {
        let (time, started) = self.challenge;
        time.saturating_add(started.elapsed().as_millis() as u64)
    }

    pub fn principal(&self) -> &MlDsa65Did {
        &self.principal
    }

    /// The identity of the server the session is on.
    pub fn deployment(&self) -> &MlDsa65Did {
        &self.deployment
    }

    /// Bearer credential for this lease's same-deployment HTTP headers.
    pub fn token(&self) -> &Id {
        &self.token
    }
}

/// Refuses a delegation that `server` does not take in a session (IDENT-30).
fn for_server(
    credentials: &Credentials,
    reads_for: Option<&ReadDelegation>,
    server: &MlDsa65Did,
) -> Result<()> {
    if credentials.chain.iter().all(|link| link.holds_on(server))
        && reads_for.is_none_or(|grant| grant.holds_on(server))
    {
        return Ok(());
    }
    Err("The delegation is not for this server. Issue one on it.".into())
}

fn disconnected() -> std::io::Error {
    std::io::ErrorKind::ConnectionAborted.into()
}

#[cfg(test)]
mod tests;

struct Ready {
    #[cfg(feature = "replica")]
    retention_ms: Option<u64>,
    interaction: commonfabric_core_protocol::interaction::Session,
    challenge: (u64, Instant),
    lock_edits: bool,
    session: u32,
    principal: MlDsa65Did,
    routes: Arc<Routes>,
    retry_window_ms: u64,
    token: Id,
    limits: Limits,
    max_sessions: Option<u32>,
}

enum Command {
    Further(Box<Opening>),
    Send(u32, Vec<u8>, Option<oneshot::Sender<()>>),
}

struct Opening {
    credentials: Arc<Credentials>,
    reads_for: Option<ReadDelegation>,
    further: bool,
    engine: bool,
    reply: oneshot::Sender<Result<Ready>>,
    proof: Option<Proof>,
}

struct Proof {
    /// The keys this `open` presents, which the connection holds once the
    /// server has welcomed the session.
    presents: Vec<MlDsa65Did>,
    anchor: Id,
    requires_write_bound: bool,
    client_nonce: [u8; 16],
    principal: MlDsa65Did,
    bound: Option<u64>,
    time: u64,
    started: Instant,
}

impl Opening {
    fn new(
        credentials: Arc<Credentials>,
        reads_for: Option<ReadDelegation>,
        further: bool,
        engine: bool,
    ) -> (Self, oneshot::Receiver<Result<Ready>>) {
        let (reply, ready) = oneshot::channel();
        (
            Self {
                credentials,
                reads_for,
                further,
                engine,
                reply,
                proof: None,
            },
            ready,
        )
    }

    /// `presented` names the keys the connection has given the server. An
    /// `open` names one of those by its identifier and sends the rest.
    fn prove(
        &mut self,
        nonce: [u8; 16],
        time: u64,
        identity: &str,
        host: &str,
        presented: &BTreeSet<MlDsa65Did>,
    ) -> Result<Vec<u8>> {
        let started = Instant::now();
        let credentials = &self.credentials;
        let key = &credentials.signer;
        for_server(credentials, self.reads_for.as_ref(), &identity.parse()?)?;
        let actor = verify_chain(
            &credentials.chain,
            key.did(),
            credentials.scope.as_ref(),
            time,
            |_| false,
        )?;
        let mut bound = actor.expires;
        let grant = if let Some(grant) = &self.reads_for {
            bound = Some(actor.verify_reads_for(grant, time, |_| false)?.expires);
            Some(grant.encode_detached()?)
        } else {
            None
        };
        let issuers = credentials
            .chain
            .iter()
            .map(|link| (&link.issuer, &link.issuer_key))
            .chain(self.reads_for.iter().map(|g| (&g.issuer, &g.issuer_key)));
        let mut keys = BTreeMap::new();
        for (issuer, issuer_key) in issuers {
            if issuer != key.did() && !presented.contains(issuer) {
                keys.insert(issuer_key.to_vec(), issuer.clone());
            }
        }
        let signing_key = if presented.contains(key.did()) {
            commonfabric_core_identity::key_thumbprint(key.public_key()).to_vec()
        } else {
            key.public_key().to_vec()
        };
        let client_nonce = random()?;
        let requires_write_bound = actor.acts_for && actor.scope.reads.is_some();
        let open = Control::Open(Open {
            kind: if self.engine {
                ClientKind::Engine(session::CoreSupport {
                    formats: vec![1],
                    profiles: vec![commonfabric_core_ir::plan::BOOTSTRAP_EXECUTION_PROFILE.0],
                })
            } else {
                ClientKind::Row
            },
            understands: understands(self.engine),
            requires: if requires_write_bound {
                vec!["base".into(), D52_COMPACT.into(), WRITE_BOUND.into()]
            } else {
                vec!["base".into(), D52_COMPACT.into()]
            },
            client_nonce,
            signing_key,
            signature: open_proof(key, &nonce, identity, host)?,
            chain: credentials
                .chain
                .iter()
                .map(Delegation::encode_detached)
                .collect::<std::result::Result<_, _>>()?,
            keys: keys.keys().cloned().collect(),
            scope: credentials.scope.as_ref().map(Scope::encode).transpose()?,
            client: None,
        });
        self.proof = Some(Proof {
            presents: keys.into_values().chain([key.did().clone()]).collect(),
            anchor: commonfabric_core_identity::session_anchor(
                identity,
                &nonce,
                &client_nonce,
                key.public_key(),
            ),
            requires_write_bound,
            client_nonce,
            principal: actor.principal,
            bound,
            time,
            started,
        });
        Routing {
            reads_for: grant.as_deref(),
            ..Default::default()
        }
        .attach(open.encode().ok_or("Invalid open")?)
        .ok_or_else(|| "Invalid grant".into())
    }
}

struct Lease {
    credentials: Arc<Credentials>,
    routes: std::sync::Weak<Routes>,
    sequence: u64,
    proof: Proof,
    nonce: [u8; 16],
    renewing: bool,
    renew_at: Option<Instant>,
    expires: Instant,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(routes) = self.routes.upgrade() {
            routes.close(None);
        }
    }
}

impl Lease {
    fn schedule(&mut self, expires: u64, nonce: [u8; 16]) -> Result<()> {
        let now = Instant::now();
        let expiry = self
            .proof
            .started
            .checked_add(Duration::from_millis(
                expires.saturating_sub(self.proof.time),
            ))
            .ok_or("Invalid lease expiry")?;
        if expiry <= now || self.proof.bound.is_some_and(|limit| expires > limit) {
            return Err("Invalid session expiry".into());
        }
        self.renewing = false;
        self.nonce = nonce;
        self.renew_at = (expiry > self.expires).then(|| now + (expiry - now) / 2);
        self.expires = expiry;
        Ok(())
    }
}

/// One task owns all socket I/O. A slow transcript cannot block another
/// session's renewals or consume its replies.
struct Connection {
    request_timeout: Duration,
    socket: Socket,
    host: String,
    deployment: MlDsa65Did,
    opening: Option<Opening>,
    leases: BTreeMap<u32, Lease>,
    limit: Option<u32>,
    /// The keys the server holds for this connection (CONN-8).
    presented: BTreeSet<MlDsa65Did>,
    /// The deployment's key, from the connection's first `welcome`.
    server_key: Option<PublicKey>,
}

impl Connection {
    fn start(
        socket: Socket,
        host: String,
        config: &ClientConfig,
        deployment: MlDsa65Did,
        credentials: Arc<Credentials>,
        reads_for: Option<ReadDelegation>,
    ) -> (mpsc::Sender<Command>, oneshot::Receiver<Result<Ready>>) {
        let (opening, ready) = Opening::new(credentials, reads_for, false, config.engine);
        let (tx, rx) = mpsc::channel(16);
        let mut connection = Self {
            request_timeout: config.request_timeout,
            socket,
            host,
            deployment,
            opening: Some(opening),
            leases: BTreeMap::new(),
            limit: None,
            presented: BTreeSet::new(),
            server_key: None,
        };
        tokio::spawn(async move {
            if let Err(error) = connection.run(rx).await
                && let Some(opening) = connection.opening.take()
            {
                let _ = opening.reply.send(Err(error));
            }
        });
        (tx, ready)
    }

    async fn send(&mut self, bytes: Vec<u8>) -> Result<()> {
        timeout(
            self.request_timeout,
            self.socket.send(Message::Binary(bytes.into())),
        )
        .await??;
        Ok(())
    }

    async fn run(&mut self, mut commands: mpsc::Receiver<Command>) -> Result<()> {
        loop {
            let deadline = self
                .leases
                .iter()
                .map(|(&n, l)| (l.renew_at.unwrap_or(l.expires), n))
                .min();
            tokio::select! {
                command = commands.recv() => match command {
                    Some(command) => self.command(command).await?,
                    None => return Ok(()),
                },
                bytes = binary(&mut self.socket) => self.dispatch(bytes?).await?,
                Some(id) = async {
                    let (when, id) = deadline?;
                    sleep_until(when).await;
                    Some(id)
                } => self.renew(id).await?,
            }
        }
    }

    async fn command(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Send(id, bytes, sent) => {
                if self.leases.contains_key(&id) {
                    self.send(bytes).await?;
                    if let Some(sent) = sent {
                        let _ = sent.send(());
                    }
                }
            }
            Command::Further(opening) => {
                if self.opening.is_some() {
                    let _ = opening
                        .reply
                        .send(Err("Session opening in progress".into()));
                } else if self.leases.len() >= self.limit.unwrap_or(1) as usize {
                    let _ = opening.reply.send(Err("Session limit reached".into()));
                } else {
                    self.opening = Some(*opening);
                    self.send(Further.encode()).await?;
                }
            }
        }
        Ok(())
    }

    async fn renew(&mut self, session: u32) -> Result<()> {
        let lease = self.leases.get_mut(&session).ok_or("Unknown session")?;
        if lease.routes.strong_count() == 0 || Instant::now() >= lease.expires {
            if let Some(routes) = lease.routes.upgrade() {
                routes.close(Some(&Failure(
                    json!({"status":"closing","reason":"expired"}),
                )));
            }
            self.leases.remove(&session);
            return Ok(());
        }
        let signature = lease
            .credentials
            .signer
            .try_sign_cose(&renew_bytes(&lease.nonce))?
            .to_vec();
        let bytes = Control::Renew { signature }
            .encode()
            .ok_or("Invalid renewal")?;
        lease.renewing = true;
        lease.renew_at = None;
        self.send(
            Routing {
                session,
                ..Default::default()
            }
            .attach(bytes)
            .ok_or("Invalid renewal route")?,
        )
        .await
    }

    async fn dispatch(&mut self, bytes: Vec<u8>) -> Result<()> {
        let kind = session::kind(&bytes).ok_or("Invalid envelope")?;
        if kind == 43 {
            let failure = commonfabric_core_protocol::interaction::Failure::decode(&bytes)
                .map_err(|_| "Invalid interaction failure")?;
            if let Some(lease) = self.leases.get_mut(&failure.session)
                && let Some(routes) = lease.routes.upgrade()
            {
                routes.dispatch(bytes.into(), &mut lease.sequence)?;
            }
            return Ok(());
        }
        if kind > session::FURTHER {
            return Ok(());
        }
        let route = Routing::decode(&bytes).ok_or("Invalid session route")?;
        let id = route.session;
        if !matches!(kind, 13..=19) {
            if !matches!(kind, 4..=7 | 10 | 11 | 21 | 23 | 25 | 27 | 29) {
                return Err("Unexpected client message".into());
            }
            if let Some(lease) = self.leases.get_mut(&id)
                && let Some(routes) = lease.routes.upgrade()
            {
                routes.dispatch(bytes.into(), &mut lease.sequence)?;
            }
            return Ok(());
        }
        match control(&bytes) {
            Err(error) if kind == 16 && self.opening.is_some() => {
                let opening = self.opening.take().unwrap();
                let _ = opening.reply.send(Err(error));
            }
            Err(error) => {
                if let Some(lease) = self.leases.remove(&id)
                    && let Some(routes) = lease.routes.upgrade()
                {
                    routes.close(error.downcast_ref());
                }
            }
            Ok(Some(Control::Challenge {
                nonce,
                identity,
                time,
                ..
            })) if identity == self.deployment.as_str() => {
                let mut opening = self
                    .opening
                    .take()
                    .filter(|o| o.proof.is_none())
                    .ok_or("Unexpected challenge")?;
                match opening.prove(nonce, time, &identity, &self.host, &self.presented) {
                    Ok(bytes) => {
                        self.opening = Some(opening);
                        self.send(bytes).await?;
                    }
                    Err(error) => {
                        let _ = opening.reply.send(Err(error));
                    }
                }
            }
            Ok(Some(Control::Welcome {
                principal,
                expires,
                renewal_nonce,
                retry_window_ms,
                limits,
                token,
                server_key,
                server_signature,
                offers,
            })) => {
                let opening = self.opening.as_mut().ok_or("Unexpected welcome")?;
                let proof = opening.proof.take().ok_or("Missing challenge")?;
                // The first `welcome` of a connection carries the
                // deployment's key, and a later one relies on it.
                let server_key: PublicKey = match server_key {
                    Some(key) => key.try_into().map_err(|_| "Invalid deployment key")?,
                    None => self.server_key.ok_or("Missing deployment key")?,
                };
                if verify_sign1(
                    &server_key,
                    &welcome_bytes(&proof.client_nonce, &principal),
                    &server_signature,
                )? != self.deployment
                {
                    return Err("Unexpected deployment key".into());
                }
                self.server_key = Some(server_key);
                if principal != proof.principal.as_str()
                    || opening.further != (id != 0)
                    || self.leases.contains_key(&id)
                {
                    return Err("Invalid session principal or number".into());
                }
                if proof.requires_write_bound && !offers.iter().any(|name| name == WRITE_BOUND) {
                    return Err("Session did not negotiate acts-for-write-bound".into());
                }
                if !offers.iter().any(|name| name == D52_COMPACT) {
                    return Err("Session did not negotiate d52-compact".into());
                }
                let interaction = commonfabric_core_protocol::interaction::Session::decode(&bytes)
                    .map_err(|_| "Invalid session binding")?;
                if u32::from(interaction.session_slot) != id
                    || interaction.session_anchor != proof.anchor
                {
                    return Err("Unexpected session binding".into());
                }
                self.limit = route.max_sessions.or(self.limit);
                let routes = Arc::new(Routes::default());
                let ready = Ready {
                    #[cfg(feature = "replica")]
                    retention_ms: session::retention_ms(&offers),
                    interaction,
                    challenge: (proof.time, proof.started),
                    lock_edits: offers.iter().any(|name| name == LOCK_EDITS),
                    session: id,
                    principal: proof.principal.clone(),
                    routes: routes.clone(),
                    retry_window_ms,
                    limits,
                    token,
                    max_sessions: self.limit,
                };
                self.presented.extend(proof.presents.iter().cloned());
                let mut lease = Lease {
                    credentials: opening.credentials.clone(),
                    routes: Arc::downgrade(&routes),
                    sequence: 0,
                    proof,
                    nonce: renewal_nonce,
                    renewing: false,
                    renew_at: None,
                    expires: Instant::now(),
                };
                lease.schedule(expires, renewal_nonce)?;
                self.leases.insert(id, lease);
                let _ = self.opening.take().unwrap().reply.send(Ok(ready));
            }
            Ok(Some(Control::Renewed {
                expires,
                renewal_nonce,
            })) => {
                let Some(lease) = self.leases.get_mut(&id) else {
                    return Ok(());
                };
                let result = if lease.renewing {
                    lease.schedule(expires, renewal_nonce)
                } else {
                    Err("Unexpected renewal".into())
                };
                if let Err(error) = result {
                    if let Some(routes) = lease.routes.upgrade() {
                        routes.close(error.downcast_ref());
                    }
                    self.leases.remove(&id);
                }
            }
            _ => return Err("Unexpected control message".into()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod wake_tests {
    use super::*;
    use commonfabric_core_identity::{PUBLIC_KEY_LEN, SIGNATURE_LEN};

    #[tokio::test]
    async fn wake_uses_discovery_and_operator_post_without_opening_a_socket_session() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let host = listener.local_addr().unwrap().to_string();
        let endpoint = format!("ws://{host}");
        let server = SigningKey::from_seed(&[3; 32]);
        let credentials = Credentials {
            signer: SigningKey::from_seed(&[7; 32]),
            deployment: Some(server.did().clone()),
            chain: Vec::new(),
            scope: None,
        };
        let operator = credentials.signer.did().clone();
        let source =
            crate::parse_lenient(&format!("cf://example.com/{}", server.did()), None).unwrap();
        let worker = std::thread::spawn(move || {
            let mut description = json!({"identity":server.did().as_str(),"requires":["base"]});
            commonfabric_core_protocol::lifecycle::sign_description(
                &server,
                &host,
                &mut description,
            )
            .unwrap();
            for (method, reply) in [
                ("GET /.well-known/cf-server HTTP/1.1", description),
                (
                    "POST /operator/wake-followers HTTP/1.1",
                    json!({"status":"committed"}),
                ),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                assert_eq!(request.trim_end(), method);
                let mut length = 0;
                for header in reader.by_ref().lines() {
                    let header = header.unwrap();
                    if header.is_empty() {
                        break;
                    }
                    if let Some(len) = header.to_lowercase().strip_prefix("content-length: ") {
                        length = len.parse().unwrap();
                    }
                }
                if method.starts_with("POST") {
                    let mut bytes = vec![0; length];
                    reader.read_exact(&mut bytes).unwrap();
                    let (body, proof) = bytes.split_at(length - SIGNATURE_LEN - PUBLIC_KEY_LEN);
                    let (sig, key) = proof.split_at(SIGNATURE_LEN);
                    assert_eq!(
                        commonfabric_core_identity::verify_signature(
                            key.try_into().unwrap(),
                            body,
                            sig
                        )
                        .unwrap(),
                        operator
                    );
                }
                let text = reply.to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                    text.len()
                )
                .unwrap();
            }
        });
        let reply = Client::wake_followers(&endpoint, &credentials, &source, [4; 32])
            .await
            .unwrap();
        worker.join().unwrap();
        assert_eq!(reply["status"], "committed");
    }

    #[test]
    fn operator_signature_binds_deployment_source_address_lineage_and_time() {
        let operator = SigningKey::from_seed(&[7; 32]);
        let server = MlDsa65Did::from_digest([8; 32]);
        let source = MlDsa65Did::from_digest([6; 32]);
        let address = crate::parse_lenient(&format!("cf://example.com/{source}"), None).unwrap();
        let request = wake_body(&operator, &server, &address, [5; 32], 777).unwrap();
        let (body, proof) = request.split_at(request.len() - SIGNATURE_LEN - PUBLIC_KEY_LEN);
        let (sig, key) = proof.split_at(SIGNATURE_LEN);
        assert_eq!(key, operator.public_key());
        assert_eq!(
            commonfabric_core_identity::verify_signature(operator.public_key(), body, sig).unwrap(),
            *operator.did()
        );
        let mut expected = b"cf-row/wake-followers-v2\0".to_vec();
        expected.extend(server.digest());
        expected.extend(operator.did().digest());
        expected.extend(777u64.to_le_bytes());
        expected.extend(source.digest());
        expected.extend([5; 32]);
        expected.extend(address.to_string().as_bytes());
        assert_eq!(body, expected);
    }
}
