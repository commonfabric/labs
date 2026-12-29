//! Discovery and signed leases share a deployment authority and TLS roots.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::IpAddr,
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
use hyper::{Request, StatusCode, Uri, body::Bytes, client::conn::http1};
use hyper_util::rt::TokioIo;
use socket2::{SockRef, TcpKeepalive};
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
use crate::{
    ClientError, ClientResult, Ended, Failure, Id, Journal, Json, Result, Waits, json, random,
    usage,
};
use routes::Routes;
pub(crate) use routes::{Inbox, Key};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
const TIMEOUT: Duration = Duration::from_secs(60);

/// Network deadlines and additional PEM certificates trusted by both transports.
#[derive(Clone, Debug)]
pub struct ClientConfig {
    pub connect_timeout: Duration,
    pub request_timeout: Duration,
    pub ca_roots: Vec<Vec<u8>>,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            connect_timeout: TIMEOUT,
            request_timeout: TIMEOUT,
            ca_roots: Vec::new(),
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
    commands: mpsc::Sender<Command>,
    routes: Arc<Routes>,
    session: u32,
    reads_for: Option<ReadDelegation>,
    /// Session count bound advertised by the deployment.
    pub max_sessions: Option<u32>,
    /// Sends this client's writes, where another session has to.
    pub(crate) writer: Option<Box<Client>>,
    pub(crate) auto_reconnect: bool,
    /// The waits before the connections that replace this session.
    waits: Waits,
    /// Events that this session got an answer about that it does not know.
    pub(crate) uncertain: Arc<std::sync::Mutex<BTreeSet<Id>>>,
    pub(crate) lock_edits: bool,
    /// Whether the server reads what this client states with an event.
    pub(crate) statements: bool,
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
    // A subscriber may send nothing for hours. If its peer vanishes without
    // closing the connection, as when the computer sleeps or changes networks,
    // only unanswered probes end it. They take about a minute to do so.
    SockRef::from(socket.get_ref().get_ref()).set_tcp_keepalive(
        &TcpKeepalive::new()
            .with_time(Duration::from_secs(30))
            .with_interval(Duration::from_secs(10))
            .with_retries(3),
    )?;
    Ok(socket)
}

type Response = hyper::Response<hyper::body::Incoming>;

pub(crate) async fn http<B>(
    authority: &str,
    tls: bool,
    config: &ClientConfig,
    request: Request<B>,
) -> Result<Response>
where
    B: hyper::body::Body<Data = Bytes> + Send + 'static,
    B::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    accepted(exchange(authority, tls, config, request).await?)
}

async fn exchange<B>(
    authority: &str,
    tls: bool,
    config: &ClientConfig,
    request: Request<B>,
) -> Result<Response>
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
    Ok(sender.send_request(request).await?)
}

fn accepted(response: Response) -> Result<Response> {
    if !response.status().is_success() {
        let message = format!("Server returned {}", response.status());
        return Err(match response.status() {
            StatusCode::NOT_FOUND => ClientError::NotFound(message),
            status => ClientError::Refused {
                class: Some(status.to_string()),
                message,
            },
        }
        .into());
    }
    Ok(response)
}

pub(crate) async fn response_json(response: Response) -> Result<Json> {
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
    let response = exchange(authority, tls, config, request).await?;
    // A proxy answers with these for a deployment it cannot reach, and a
    // deployment that is not ready to describe itself answers with the second.
    if matches!(
        response.status(),
        StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT
    ) {
        return Err(
            ClientError::Unreachable(format!("Server returned {}", response.status())).into(),
        );
    }
    let mut body = response_json(accepted(response)?).await?;
    // A deployment that requires a feature this client lacks may sign its
    // description in a form the client cannot read, so the requirement is
    // checked first, as the deployment would check the client's `open`
    // (CONN-7).
    let requires: Vec<String> = serde_json::from_value(body["requires"].clone())
        .map_err(|_| "Invalid description requirements")?;
    let absent = missing(&requires, &UNDERSTANDS.map(String::from));
    if !absent.is_empty() {
        return Err(refusal(Refused::UpdateRequired, absent, None).into());
    }
    verify_description(authority, &mut body)?;
    Ok(body)
}

/// The features this client lists as understood in every `open`.
const UNDERSTANDS: [&str; 5] = ["base", "d52", D52_COMPACT, WRITE_BOUND, LOCK_EDITS];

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

async fn discover_endpoint(
    endpoint: &str,
    credentials: &Credentials,
    config: &ClientConfig,
) -> Result<(Uri, Authority, MlDsa65Did, Json)> {
    let uri: Uri = endpoint
        .parse()
        .map_err(|_| usage("Expected a WebSocket origin"))?;
    let scheme = uri
        .scheme_str()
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
    let host = host.as_str();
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

/// Resolves the `socket` of a verified description against the deployment's
/// `ws` or `wss` origin, or returns `None` for a location the client must not
/// open.
///
/// The location is a path on the origin or an absolute URL. An absolute URL
/// keeps TLS when the origin has it, and names the origin's host or a subdomain
/// of it unless the caller `pinned` the deployment's identity. The session
/// still authenticates the origin's authority, whichever host serves the socket.
fn socket_url(origin: &Uri, location: &str, pinned: bool) -> Option<String> {
    // `Uri` discards a fragment, so the text is checked instead.
    if location.contains(['?', '#']) {
        return None;
    }
    let secure = match origin.scheme_str()? {
        "wss" => true,
        "ws" => false,
        _ => return None,
    };
    if location.starts_with('/') && !location.starts_with("//") {
        let scheme = if secure { "wss" } else { "ws" };
        return Some(format!("{scheme}://{}{location}", origin.authority()?));
    }
    let url: Uri = location.parse().ok()?;
    let scheme = match url.scheme_str()? {
        "wss" | "https" => "wss",
        "ws" | "http" if !secure => "ws",
        _ => return None,
    };
    let host = url.host()?;
    // `Uri` accepts a port that is not a number, which would connect to the
    // default port. Rebuilding the authority refuses that and any user name.
    let authority = match url.port_u16() {
        Some(0) => return None,
        Some(port) => format!("{host}:{port}"),
        None => host.into(),
    };
    if url.authority()?.as_str() != authority || !(pinned || within(host, origin.host()?)) {
        return None;
    }
    Some(format!("{scheme}://{authority}{}", url.path()))
}

/// Whether `host` is `parent` or, when `parent` is a name rather than an IP
/// address, a subdomain of it.
fn within(host: &str, parent: &str) -> bool {
    let (host, parent) = (host.to_ascii_lowercase(), parent.to_ascii_lowercase());
    let address = parent.trim_matches(['[', ']']).parse::<IpAddr>().is_ok();
    host.strip_suffix(&parent)
        .is_some_and(|label| label.is_empty() || (!address && label.ends_with('.')))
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

    /// Connects as [`Client::connect_with_config`] does, and goes on while the
    /// deployment refuses the session for a reason that can pass by itself. It
    /// waits longer before each attempt. It stops when the next attempt would
    /// start later than the connection deadline of `config`. It does not go on
    /// when no deployment answers, because the endpoint can be wrong.
    pub async fn connect_waiting(
        endpoint: &str,
        credentials: Arc<Credentials>,
        journal: Journal,
        branch: Option<u64>,
        config: ClientConfig,
    ) -> Result<Self> {
        let config = Arc::new(config);
        let deadline = Instant::now() + config.connect_timeout;
        let mut waits = Waits::default();
        loop {
            let attempt = Self::connect_inner(
                endpoint,
                credentials.clone(),
                journal.clone(),
                branch,
                None,
                config.clone(),
                None,
            );
            let error = match attempt.await {
                Ok(client) => return Ok(client),
                Err(error) => error,
            };
            let end = Ended::of(&*error);
            if !end.by_itself || !error.is::<Failure>() {
                return Err(error);
            }
            waits.ended(end);
            if waits.ready().is_none_or(|ready| ready >= deadline) {
                return Err(error);
            }
            waits.pause().await;
        }
    }

    /// Leaves recovery to a caller that queries settlement before replay.
    pub fn manual_recovery(&mut self) {
        self.auto_reconnect = false;
    }

    /// Sends every later write on `writer`, a session of the same principal
    /// with its own bound on reads, and none where it is `None`. This session
    /// goes on reading, and looks up an outcome that the server does not
    /// disclose to `writer`. The two share one journal. A `writer` of another
    /// principal, deployment or branch is refused and changes nothing.
    pub fn submit_through(&mut self, writer: Option<Self>) -> Result<()> {
        let Some(mut writer) = writer else {
            self.writer = None;
            return Ok(());
        };
        if writer.principal != self.principal
            || writer.deployment != self.deployment
            || writer.branch != self.branch
        {
            return Err("The writing session belongs to another principal or deployment".into());
        }
        writer.auto_reconnect = false;
        writer.writer = None;
        writer.journal = self.journal.clone();
        writer.space_keys = self.space_keys.clone();
        // An outcome is looked up here, by the generation known at the send.
        writer.generations = self.generations.clone();
        self.writer = Some(Box::new(writer));
        Ok(())
    }

    /// Replaces this lease at once, as a person asks for it, and only after
    /// authenticating the same deployment. Handles and subscriptions on the
    /// prior lease remain bound to it.
    pub async fn reconnect(&mut self) -> ClientResult<()> {
        self.note_end(None);
        *self = self.attempt().await.map_err(ClientError::classify)?;
        Ok(())
    }

    /// Replaces this lease as [`Client::reconnect`] does, for a program that
    /// asks without a person. It waits before each attempt, and goes on after
    /// a failure that can pass by itself. It stops when the next attempt would
    /// start later than the connection deadline of its configuration.
    pub async fn connect_again(&mut self) -> ClientResult<()> {
        self.note_end(None);
        *self = match self.replaced().await.map_err(ClientError::classify)? {
            Some(next) => next,
            None => return Err(ClientError::Unreachable("Session ended".into())),
        };
        Ok(())
    }

    /// The session that replaces this one after `error` ended it, or `None`
    /// when the first attempt would start too late.
    pub(crate) async fn reopened(
        &mut self,
        error: &(dyn std::error::Error + Send + Sync + 'static),
    ) -> Result<Option<Self>> {
        self.note_end(Some(Ended::of(error)));
        self.replaced().await
    }

    /// Starts the wait for the next session, once for each that ended.
    fn note_end(&mut self, end: Option<Ended>) {
        if self.waits.is_open() {
            let stated = |end: &Ended| !end.stated.is_zero();
            let end = end.filter(stated).or_else(|| self.ended());
            self.waits.ended(end.unwrap_or(Ended::LOST));
        }
    }

    async fn replaced(&mut self) -> Result<Option<Self>> {
        let deadline = Instant::now() + self.config.connect_timeout;
        let mut last = None;
        loop {
            if self.waits.ready().is_some_and(|ready| ready >= deadline) {
                return last.map_or(Ok(None), Err);
            }
            self.waits.pause().await;
            let error = match self.attempt().await {
                Ok(next) => {
                    // A caller that drops the new session still waits after it.
                    self.waits.clone_from(&next.waits);
                    return Ok(Some(next));
                }
                Err(error) => error,
            };
            if !Ended::of(&*error).by_itself {
                return Err(error);
            }
            last = Some(error);
        }
    }

    /// Makes one attempt, and starts the next wait if it fails.
    async fn attempt(&mut self) -> Result<Self> {
        let result = self.opened_again().await;
        if let Err(error) = &result {
            self.waits.ended(Ended::of(&**error));
        }
        result
    }

    async fn opened_again(&self) -> Result<Self> {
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
        next.waits = self.waits.clone();
        next.waits.opened();
        next.busy_retry = self.busy_retry;
        next.busy_hook.clone_from(&self.busy_hook);
        if let Some(writer) = &self.writer {
            let mut writer = next
                .open_further_session_with_grant(
                    writer.credentials.clone(),
                    writer.reads_for.clone(),
                )
                .await?;
            writer.branch = self.branch;
            next.submit_through(Some(writer))?;
        }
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
            let (uri, authority, deployment, body) =
                discover_endpoint(endpoint, &credentials, &config).await?;
            if pinned.is_some_and(|d| d != &deployment) {
                return Err("Deployment identity mismatch".into());
            }
            let host = uri
                .authority()
                .ok_or("Missing deployment authority")?
                .as_str();
            let location = body["socket"].as_str().ok_or("Missing deployment socket")?;
            let pinned = pinned.or(credentials.deployment.as_ref()).is_some();
            let url = socket_url(&uri, location, pinned).ok_or("Unexpected deployment socket")?;
            let socket = connect_socket(&url, tls).await?;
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
            client.system_patterns = body.get("system_patterns").cloned().map(Arc::new);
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
            destination.config.request_timeout,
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
        let mut waits = Waits::default();
        waits.opened();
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
            interaction: Some(ready.interaction),
            space_keys: Default::default(),
            generations: Default::default(),
            busy: Default::default(),
            busy_retry: Some(crate::BusyRetry::default()),
            busy_hook: None,
            routes: ready.routes,
            principal: ready.principal,
            token: ready.token,
            config,
            cache: Default::default(),
            retry_window_ms: ready.retry_window_ms,
            limits: ready.limits,
            max_sessions: ready.max_sessions,
            writer: None,
            auto_reconnect: true,
            waits,
            uncertain: Default::default(),
            lock_edits: ready.lock_edits,
            statements: ready.statements,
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
        let (opening, ready) = Opening::new(credentials.clone(), reads_for.clone(), true);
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
        client.system_patterns.clone_from(&self.system_patterns);
        client.busy_retry = self.busy_retry;
        client.busy_hook.clone_from(&self.busy_hook);
        Ok(client)
    }

    /// Opens another session on this socket for the same principal, branch and
    /// grant. The server counts subscriptions by session, so a caller that
    /// follows many views can spread them over several.
    pub async fn open_parallel_session(&self) -> Result<Self> {
        let mut client = self
            .open_further_session_with_grant(self.credentials.clone(), self.reads_for.clone())
            .await?;
        client.branch = self.branch;
        client.auto_reconnect = self.auto_reconnect;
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

    pub fn principal(&self) -> &MlDsa65Did {
        &self.principal
    }

    /// The delegations that the session presented.
    pub fn chain(&self) -> &[Delegation] {
        &self.credentials.chain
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
    interaction: commonfabric_core_protocol::interaction::Session,
    lock_edits: bool,
    statements: bool,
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
    ) -> (Self, oneshot::Receiver<Result<Ready>>) {
        let (reply, ready) = oneshot::channel();
        (
            Self {
                credentials,
                reads_for,
                further,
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
            kind: ClientKind::Row,
            understands: UNDERSTANDS.map(String::from).into(),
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
        request_timeout: Duration,
        deployment: MlDsa65Did,
        credentials: Arc<Credentials>,
        reads_for: Option<ReadDelegation>,
    ) -> (mpsc::Sender<Command>, oneshot::Receiver<Result<Ready>>) {
        let (opening, ready) = Opening::new(credentials, reads_for, false);
        let (tx, rx) = mpsc::channel(16);
        let mut connection = Self {
            request_timeout,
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
                    interaction,
                    lock_edits: offers.iter().any(|name| name == LOCK_EDITS),
                    statements: (offers.iter())
                        .any(|name| name == commonfabric_core_protocol::statement::FEATURE),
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
