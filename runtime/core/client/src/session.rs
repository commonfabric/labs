//! Discovery and signed leases share a deployment authority and TLS roots.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use commonfabric_core_abi::session::{self, ClientKind, Control, Further, Limits, Open, Routing};
use commonfabric_core_address::Authority;
use commonfabric_core_identity::{
    Delegation, MlDsa65Did, ReadDelegation, Scope, SigningKey, verify_chain,
    verify_principal_signature,
};
use commonfabric_core_server::{
    auth::PROTOCOL,
    lifecycle::{description_bytes, open_bytes, renew_bytes, welcome_bytes},
    protocol::{Refusal, ServerMessage},
};
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Request, Uri, body::Bytes, client::conn::http1};
use hyper_util::rt::TokioIo;
use tokio::{
    net::TcpStream,
    sync::{mpsc, oneshot},
    time::{Instant, sleep_until, timeout},
};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore},
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

use crate::{Failure, Id, Journal, Json, Result, json, random, usage};

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;
const TIMEOUT: Duration = Duration::from_secs(60);

/// Key and ordered authority statements for one session.
pub struct Credentials {
    pub signer: SigningKey,
    pub chain: Vec<Delegation>,
    pub scope: Option<Scope>,
    pub deployment: Option<MlDsa65Did>,
}

struct Destination {
    endpoint: String,
    authority: Authority,
    deployment: MlDsa65Did,
    journal: Journal,
}

/// One sequential request or subscription stream on a shared connection.
pub struct Client {
    commands: mpsc::Sender<Command>,
    inbox: mpsc::Receiver<Result<Vec<u8>>>,
    session: u32,
    reads_for: Option<ReadDelegation>,
    /// Session count bound advertised by the deployment.
    pub max_sessions: Option<u32>,
    pub(crate) credentials: Arc<Credentials>,
    pub(crate) endpoint: String,
    pub(crate) journal: Journal,
    journal_root: Journal,
    pub(crate) authority: Authority,
    pub(crate) deployment: MlDsa65Did,
    pub(crate) principal: MlDsa65Did,
    pub(crate) branch: Option<u64>,
    token: Id,
    sequence: u64,
    pub retry_window_ms: u64,
    pub limits: Limits,
}

async fn discover(authority: &str, tls: bool) -> Result<Json> {
    let host = authority.parse::<hyper::http::uri::Authority>()?;
    let name = host.host().trim_matches(['[', ']']);
    let tcp =
        TcpStream::connect((name, host.port_u16().unwrap_or(if tls { 443 } else { 80 }))).await?;
    let stream = if tls {
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        #[expect(
            deprecated,
            reason = "Use the same ring provider as the WebSocket transport"
        )]
        let config = ClientConfig::builder_with_provider(Arc::new(
            tokio_rustls::rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()?
        .with_root_certificates(roots)
        .with_no_client_auth();
        MaybeTlsStream::Rustls(
            TlsConnector::from(Arc::new(config))
                .connect(name.to_owned().try_into()?, tcp)
                .await?,
        )
    } else {
        MaybeTlsStream::Plain(tcp)
    };
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(connection);
    let response = sender
        .send_request(
            Request::get("/.well-known/cf-server")
                .header("host", authority)
                .body(Empty::<Bytes>::new())?,
        )
        .await?;
    if !response.status().is_success() {
        return Err(format!("Discovery failed with {}", response.status()).into());
    }
    let bytes = Limited::new(response.into_body(), 1024 * 1024)
        .collect()
        .await?
        .to_bytes();
    let mut body: Json = serde_json::from_slice(&bytes)?;
    let signature = body
        .as_object_mut()
        .and_then(|m| m.remove("signature"))
        .ok_or("Unsigned description")?;
    verify_principal_signature(
        body["identity"].as_str().ok_or("Missing identity")?,
        &description_bytes(authority, &body),
        &hex::decode(signature.as_str().ok_or("Missing signature")?)?,
    )?;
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
        }) => Err(Failure(json!({
            "status": "refused", "reason": reason, "features": features,
            "retry_after_ms": retry_after_ms
        }))
        .into()),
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

impl Client {
    /// Discovers a signed description before presenting any credentials.
    pub async fn connect(
        endpoint: &str,
        credentials: Arc<Credentials>,
        journal: Journal,
        branch: Option<u64>,
    ) -> Result<Self> {
        timeout(
            TIMEOUT,
            Self::open(endpoint, credentials, journal, branch, None),
        )
        .await?
    }

    pub(crate) async fn reconnect(&self) -> Result<Self> {
        let mut next = timeout(
            TIMEOUT,
            Self::open(
                &self.endpoint,
                self.credentials.clone(),
                self.journal.clone(),
                self.branch,
                self.reads_for.clone(),
            ),
        )
        .await??;
        next.journal_root = self.journal_root.clone();
        Ok(next)
    }

    async fn open(
        endpoint: &str,
        credentials: Arc<Credentials>,
        journal: Journal,
        branch: Option<u64>,
        reads_for: Option<ReadDelegation>,
    ) -> Result<Self> {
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
        let body = discover(host, scheme == "wss").await?;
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
        let path = body["socket"]
            .as_str()
            .filter(|p| p.starts_with('/') && !p.starts_with("//"))
            .ok_or("Expected same-origin socket path")?;
        let mut request = format!("{scheme}://{host}{path}").into_client_request()?;
        request
            .headers_mut()
            .insert("sec-websocket-protocol", PROTOCOL.parse()?);
        let (socket, response) = connect_async(request).await?;
        if response
            .headers()
            .get("sec-websocket-protocol")
            .is_none_or(|h| h != PROTOCOL)
        {
            return Err("Row protocol missing".into());
        }
        let destination = Destination {
            endpoint: endpoint.into(),
            authority,
            deployment,
            journal,
        };
        Self::authenticate(
            socket,
            host.into(),
            destination,
            credentials,
            reads_for,
            branch,
        )
        .await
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
            inbox: ready.inbox,
            principal: ready.principal,
            token: ready.token,
            sequence: 0,
            retry_window_ms: ready.retry_window_ms,
            limits: ready.limits,
            max_sessions: ready.max_sessions,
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
        if self.inbox.is_closed() {
            return Err("Session closed".into());
        }
        if credentials
            .deployment
            .as_ref()
            .is_some_and(|d| d != &self.deployment)
        {
            return Err("Deployment identity mismatch".into());
        }
        let (opening, ready) = Opening::new(credentials.clone(), reads_for.clone(), true);
        self.commands
            .send(Command::Further(Box::new(opening)))
            .await
            .map_err(|_| disconnected())?;
        let ready = timeout(TIMEOUT, ready).await??;
        let destination = Destination {
            endpoint: self.endpoint.clone(),
            journal: self.journal_root.clone(),
            authority: self.authority.clone(),
            deployment: self.deployment.clone(),
        };
        Ok(Self::from_welcome(
            ready?,
            self.commands.clone(),
            destination,
            credentials,
            reads_for,
            None,
        ))
    }

    /// Connection-local number. Session zero uses untagged messages.
    pub fn session(&self) -> u32 {
        self.session
    }

    pub fn principal(&self) -> &MlDsa65Did {
        &self.principal
    }

    /// Bearer credential for this lease's same-deployment HTTP headers.
    pub fn token(&self) -> &Id {
        &self.token
    }

    pub(crate) fn sequence(&mut self, seq: u64) -> Result<()> {
        if seq != self.sequence + 1 {
            return Err("Out-of-order session delivery".into());
        }
        self.sequence = seq;
        Ok(())
    }

    async fn send(&mut self, bytes: Vec<u8>) -> Result<()> {
        if self.commands.is_closed() {
            return Err(disconnected().into());
        }
        if self.inbox.is_closed() {
            return Err("Session closed".into());
        }
        let bytes = Routing {
            session: self.session,
            ..Default::default()
        }
        .attach(bytes)
        .ok_or("Invalid request route")?;
        if bytes.len() > self.limits.message as usize {
            return Err(usage("Request exceeds deployment limit").into());
        }
        timeout(
            TIMEOUT,
            self.commands.send(Command::Send(self.session, bytes)),
        )
        .await?
        .map_err(|_| disconnected())?;
        Ok(())
    }

    pub(crate) async fn exchange(&mut self, bytes: Vec<u8>) -> Result<Vec<u8>> {
        self.send(bytes).await?;
        timeout(TIMEOUT, self.receive()).await?
    }

    pub(crate) async fn receive(&mut self) -> Result<Vec<u8>> {
        let bytes = self.inbox.recv().await.ok_or_else(disconnected)??;
        if let Ok(ServerMessage::Refusal(m)) = ServerMessage::decode(&bytes) {
            self.sequence(m.seq)?;
            let detail = match m.reason {
                Refusal::Busy { retry_after_ms } => {
                    json!({"status":"busy","retry_after_ms":retry_after_ms})
                }
                Refusal::NotFound => json!({"status":"refused","class":"not-found"}),
                Refusal::Refused => json!({"status":"refused"}),
            };
            return Err(Failure(detail).into());
        }
        Ok(bytes)
    }
}

fn disconnected() -> std::io::Error {
    std::io::ErrorKind::ConnectionAborted.into()
}

#[cfg(test)]
mod tests;

struct Ready {
    session: u32,
    principal: MlDsa65Did,
    inbox: mpsc::Receiver<Result<Vec<u8>>>,
    retry_window_ms: u64,
    token: Id,
    limits: Limits,
    max_sessions: Option<u32>,
}

enum Command {
    Further(Box<Opening>),
    Send(u32, Vec<u8>),
}

struct Opening {
    credentials: Arc<Credentials>,
    reads_for: Option<ReadDelegation>,
    further: bool,
    reply: oneshot::Sender<Result<Ready>>,
    proof: Option<Proof>,
}

struct Proof {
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

    fn prove(&mut self, nonce: [u8; 16], time: u64, identity: &str, host: &str) -> Result<Vec<u8>> {
        let started = Instant::now();
        let credentials = &self.credentials;
        let key = &credentials.signer;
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
            Some(grant.encode()?)
        } else {
            None
        };
        let client_nonce = random()?;
        let open = Control::Open(Open {
            kind: ClientKind::Row,
            understands: vec!["base".into()],
            requires: vec!["base".into()],
            client_nonce,
            signing_key: key.did().to_string(),
            signature: key.try_sign(&open_bytes(&nonce, identity, host))?.to_vec(),
            chain: credentials
                .chain
                .iter()
                .map(Delegation::encode)
                .collect::<std::result::Result<_, _>>()?,
            scope: credentials.scope.as_ref().map(Scope::encode).transpose()?,
            client: None,
        });
        self.proof = Some(Proof {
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
    deliveries: mpsc::Sender<Result<Vec<u8>>>,
    proof: Proof,
    nonce: [u8; 16],
    renewing: bool,
    renew_at: Option<Instant>,
    expires: Instant,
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
    socket: Socket,
    host: String,
    deployment: MlDsa65Did,
    opening: Option<Opening>,
    leases: BTreeMap<u32, Lease>,
    limit: Option<u32>,
}

impl Connection {
    fn start(
        socket: Socket,
        host: String,
        deployment: MlDsa65Did,
        credentials: Arc<Credentials>,
        reads_for: Option<ReadDelegation>,
    ) -> (mpsc::Sender<Command>, oneshot::Receiver<Result<Ready>>) {
        let (opening, ready) = Opening::new(credentials, reads_for, false);
        let (tx, rx) = mpsc::channel(16);
        let mut connection = Self {
            socket,
            host,
            deployment,
            opening: Some(opening),
            leases: BTreeMap::new(),
            limit: None,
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
        timeout(TIMEOUT, self.socket.send(Message::Binary(bytes.into()))).await??;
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
            Command::Send(id, bytes) => {
                if self.leases.contains_key(&id) {
                    self.send(bytes).await?;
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
        if lease.deliveries.is_closed() || Instant::now() >= lease.expires {
            let _ = lease.deliveries.try_send(Err("Lease expired".into()));
            self.leases.remove(&session);
            return Ok(());
        }
        let signature = lease
            .credentials
            .signer
            .try_sign(&renew_bytes(&lease.nonce))?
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
        if kind > session::FURTHER {
            return Ok(());
        }
        let route = Routing::decode(&bytes).ok_or("Invalid session route")?;
        let id = route.session;
        if !matches!(kind, 13..=19) {
            if !matches!(kind, 4..=7 | 10 | 11 | 21 | 23 | 25 | 27 | 29) {
                return Err("Unexpected client message".into());
            }
            if let Some(lease) = self.leases.get(&id)
                && lease.deliveries.try_send(Ok(bytes)).is_err()
            {
                self.leases.remove(&id);
            }
            return Ok(());
        }
        match control(&bytes) {
            Err(error) if kind == 16 && self.opening.is_some() => {
                let opening = self.opening.take().unwrap();
                let _ = opening.reply.send(Err(error));
            }
            Err(error) => {
                if let Some(lease) = self.leases.remove(&id) {
                    let _ = lease.deliveries.try_send(Err(error));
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
                match opening.prove(nonce, time, &identity, &self.host) {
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
                server_signature,
            })) => {
                let opening = self.opening.as_mut().ok_or("Unexpected welcome")?;
                let proof = opening.proof.take().ok_or("Missing challenge")?;
                verify_principal_signature(
                    self.deployment.as_str(),
                    &welcome_bytes(&proof.client_nonce, &principal),
                    &server_signature,
                )?;
                if principal != proof.principal.as_str()
                    || opening.further != (id != 0)
                    || self.leases.contains_key(&id)
                {
                    return Err("Invalid session principal or number".into());
                }
                self.limit = route.max_sessions.or(self.limit);
                let (deliveries, inbox) = mpsc::channel(32);
                let ready = Ready {
                    session: id,
                    principal: proof.principal.clone(),
                    inbox,
                    retry_window_ms,
                    limits,
                    token,
                    max_sessions: self.limit,
                };
                let mut lease = Lease {
                    credentials: opening.credentials.clone(),
                    deliveries,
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
                    let _ = lease.deliveries.try_send(Err(error));
                    self.leases.remove(&id);
                }
            }
            _ => return Err("Unexpected control message".into()),
        }
        Ok(())
    }
}
