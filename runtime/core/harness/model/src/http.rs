//! HTTP/1.1 transport for model and tool requests. Each in-flight request
//! owns its socket so cancellation closes it immediately (AGENT-18).
//! Only fully drained responses can return it to the idle pool. The
//! client follows no redirect (AGENT-22).

use std::{future::Future, net::IpAddr, pin::Pin, sync::Arc, time::Duration};

use http_body_util::{BodyExt, Full};
use hyper::{
    Request, Uri,
    body::{Bytes, Incoming},
    client::conn::http1,
    header::{HOST, HeaderMap, HeaderName, HeaderValue},
};
use hyper_util::rt::TokioIo;
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    runtime::{Handle, Id},
};
use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, pki_types::ServerName},
};

/// Where requests are sent: the scheme, the host, the port, and the path
/// that each request's own path is added to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    tls: bool,
    host: String,
    port: u16,
    prefix: String,
}

impl Target {
    /// Reads an address. The error completes the sentence "the address ...".
    pub(crate) fn parse(address: &str) -> Result<Self, &'static str> {
        let uri: Uri = address.parse().map_err(|_| "is not a URL")?;
        let tls = match uri.scheme_str() {
            Some("https") => true,
            Some("http") => false,
            _ => return Err("has neither the scheme `https` nor `http`"),
        };
        let authority = uri.authority().ok_or("names no host")?;
        if authority.as_str().contains('@') {
            return Err("holds a user name or a password");
        }
        if uri.query().is_some() {
            return Err("holds a query");
        }
        // A port that cannot be read is refused and is not taken for the
        // scheme's own, which is another origin.
        let stated = authority.as_str().strip_prefix(authority.host());
        let port = match stated.ok_or("names no host")? {
            "" => {
                if tls {
                    443
                } else {
                    80
                }
            }
            port => port
                .strip_prefix(':')
                .filter(|port| port.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|port| port.parse::<u16>().ok())
                .filter(|port| *port != 0)
                .ok_or("states a port that is not a number from 1 to 65535")?,
        };
        let host = authority.host().trim_matches(['[', ']']).to_owned();
        if host.is_empty() {
            return Err("names no host");
        }
        Ok(Self {
            tls,
            port,
            host,
            prefix: uri.path().trim_end_matches('/').to_owned(),
        })
    }

    /// Whether requests are sent over TLS.
    pub(crate) fn tls(&self) -> bool {
        self.tls
    }

    /// Whether the host is this machine.
    pub(crate) fn loopback(&self) -> bool {
        self.host == "localhost"
            || self
                .host
                .parse::<IpAddr>()
                .is_ok_and(|address| address.is_loopback())
    }

    fn authority(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if self.port == if self.tls { 443 } else { 80 } {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }

    /// The scheme, the host, and the port, which a stored credential is
    /// bound to.
    pub(crate) fn origin(&self) -> String {
        let scheme = if self.tls { "https" } else { "http" };
        format!("{scheme}://{}", self.authority())
    }

    /// The path of a request whose own path is `path`.
    pub(crate) fn path(&self, path: &str) -> String {
        format!("{}{path}", self.prefix)
    }

    /// The URL of `path` under this address.
    pub(crate) fn url(&self, path: &str) -> String {
        format!("{}{}", self.origin(), self.path(path))
    }
}

/// One header of a request.
#[derive(Clone)]
pub(crate) struct Header {
    /// The name, in lower case.
    pub(crate) name: &'static str,
    pub(crate) value: String,
    /// Whether the value is a credential. A tap is not shown it.
    pub(crate) secret: bool,
}

impl Header {
    pub(crate) fn plain(name: &'static str, value: impl Into<String>) -> Self {
        Self {
            name,
            value: value.into(),
            secret: false,
        }
    }

    pub(crate) fn secret(name: &'static str, value: impl Into<String>) -> Self {
        Self {
            name,
            value: value.into(),
            secret: true,
        }
    }
}

/// Recognizes an event stream regardless of media type case or parameters.
pub(crate) fn is_event_stream(content_type: &str) -> bool {
    let kind = content_type.split(';').next().unwrap_or_default().trim();
    kind.eq_ignore_ascii_case("text/event-stream")
}

/// How a request failed to return a whole response.
#[derive(Debug)]
pub enum HttpError {
    /// The request could not be written as a request: a header's value
    /// holds a character a header cannot.
    Request,
    /// No connection was made, or it failed before the response's status
    /// arrived.
    Connect(String),
    /// The gateway sent nothing for as long as the entry's bound allows.
    Idle,
    /// The connection failed while the response's body arrived.
    Broken(String),
    /// The body is larger than the bound.
    TooLarge,
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

type Connection = Pin<Box<dyn Future<Output = hyper::Result<()>> + Send>>;

/// Runs `work` while the connection it depends on makes progress. The
/// connection is polled here and is no task of its own, so dropping the
/// caller's future drops the socket.
async fn drive<T>(connection: &mut Option<Connection>, work: impl Future<Output = T>) -> T {
    tokio::pin!(work);
    loop {
        let Some(running) = connection.as_mut() else {
            return work.await;
        };
        tokio::select! {
            biased;
            _ = running => *connection = None,
            output = &mut work => return output,
        }
    }
}

/// The TLS configuration of every adapter: the web's root certificates, the
/// protocol versions the library holds safe, and no client certificate.
pub(crate) fn tls() -> Result<Arc<ClientConfig>, String> {
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = ClientConfig::builder_with_provider(Arc::new(
        tokio_rustls::rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|error| error.to_string())?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(Arc::new(config))
}

type Sender = http1::SendRequest<Full<Bytes>>;

// A suspended current-thread runtime cannot drive a socket handoff.
#[derive(PartialEq, Eq)]
struct PoolKey {
    runtime: Id,
    origin: String,
}

/// A parked socket watches for EOF until it expires or a request claims it.
struct Idle {
    key: PoolKey,
    claim: tokio::sync::oneshot::Sender<()>,
    socket: tokio::task::JoinHandle<Option<(Sender, Connection)>>,
}

/// Idle HTTP/1.1 connections shared by the clients of one configuration.
#[derive(Clone, Default)]
pub struct Pool(Arc<std::sync::Mutex<Vec<Idle>>>);

const MAX_PER_ORIGIN: usize = 128;
const MAX_IDLE: usize = 256;
const IDLE_LIFETIME: Duration = Duration::from_secs(30);

fn closes(headers: &HeaderMap) -> bool {
    headers
        .get_all(hyper::header::CONNECTION)
        .iter()
        .any(|value| {
            value.to_str().map_or(true, |tokens| {
                tokens
                    .split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case("close"))
            })
        })
}

impl Pool {
    fn take(&self, key: &PoolKey) -> Option<Idle> {
        let mut idle = self.0.lock().unwrap();
        while let Some(index) = idle.iter().rposition(|item| item.key == *key) {
            let socket = idle.swap_remove(index);
            if !socket.claim.is_closed() {
                return Some(socket);
            }
        }
        None
    }

    fn park(&self, key: PoolKey, sender: Sender, mut connection: Connection) {
        // A reply can be drained on a different runtime from the one that opened it.
        if !sender.is_ready() || Handle::current().id() != key.runtime {
            return;
        }
        let (claim, claimed) = tokio::sync::oneshot::channel();
        let expires = tokio::time::Instant::now() + IDLE_LIFETIME;
        let socket = tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = &mut connection => None,
                _ = tokio::time::sleep_until(expires) => None,
                result = claimed => result.ok().map(|()| (sender, connection)),
            }
        });
        // Starting a watcher can wake another executor. Keep it outside
        // the pool lock and only sweep other sockets at a capacity limit.
        let mut idle = self.0.lock().unwrap();
        if idle.len() >= MAX_PER_ORIGIN {
            idle.retain(|item| !item.claim.is_closed());
            if idle.len() >= MAX_IDLE
                || idle
                    .iter()
                    .filter(|item| item.key.origin == key.origin)
                    .count()
                    >= MAX_PER_ORIGIN
            {
                return;
            }
        }
        idle.push(Idle { key, claim, socket });
    }

    /// Sends a request to the exact origin served by `open`. The caller
    /// owns the socket throughout the exchange, including body reads.
    pub async fn send<I>(
        &self,
        origin: String,
        mut request: Request<Full<Bytes>>,
        open: impl Future<Output = Result<I, HttpError>>,
        connect: Duration,
        idle: Duration,
    ) -> Result<Reply, HttpError>
    where
        I: hyper::rt::Read + hyper::rt::Write + Unpin + Send + 'static,
    {
        let key = PoolKey {
            runtime: Handle::current().id(),
            origin,
        };
        let keep = !closes(request.headers());
        let mut reused = None;
        if let Some(parked) = self.take(&key)
            && parked.claim.send(()).is_ok()
        {
            reused = tokio::time::timeout(connect, parked.socket)
                .await
                .map_err(|_| HttpError::Idle)?
                .ok()
                .flatten();
        }
        let mut open = Some(open);
        loop {
            let (mut sender, connection) = if let Some(pair) = reused.take() {
                pair
            } else {
                let io = tokio::time::timeout(connect, open.take().unwrap())
                    .await
                    .map_err(|_| {
                        HttpError::Connect("the connection was not made in time".into())
                    })??;
                let (sender, connection) = http1::handshake(io)
                    .await
                    .map_err(|error| HttpError::Connect(error.to_string()))?;
                (sender, Box::pin(connection) as Connection)
            };
            let mut connection = Some(connection);
            let result = tokio::time::timeout(
                idle,
                drive(&mut connection, sender.try_send_request(request)),
            )
            .await
            .map_err(|_| HttpError::Idle)?;
            match result {
                Ok(response) => {
                    let (head, body) = response.into_parts();
                    let reusable = keep
                        && head.version == hyper::Version::HTTP_11
                        && !head.status.is_informational()
                        && !closes(&head.headers);
                    return Ok(Reply {
                        status: head.status.as_u16(),
                        headers: head.headers,
                        body,
                        connection,
                        idle,
                        sender: Some(sender),
                        recycle: reusable.then(|| (self.clone(), key)),
                    });
                }
                Err(mut error) => {
                    // Hyper returns the request only before serialization.
                    // A closed socket alone cannot establish that a POST was unsent.
                    if open.is_some()
                        && let Some(unsent) = error.take_message()
                    {
                        request = unsent;
                        continue;
                    }
                    return Err(HttpError::Connect(error.into_error().to_string()));
                }
            }
        }
    }
}

/// Sends requests using the gateway configuration and its connection pool.
#[derive(Clone)]
pub(crate) struct Client {
    pub(crate) pool: Pool,
    pub(crate) tls: Arc<ClientConfig>,
    pub(crate) connect: Duration,
    pub(crate) idle: Duration,
}

/// A response whose status and headers have arrived.
pub struct Reply {
    /// HTTP status code.
    pub status: u16,
    pub(crate) headers: HeaderMap,
    body: Incoming,
    connection: Option<Connection>,
    idle: Duration,
    // The connection stays open for the body while the sender lives.
    sender: Option<Sender>,
    recycle: Option<(Pool, PoolKey)>,
}

impl Client {
    async fn open(&self, target: &Target) -> Result<Box<dyn Io>, HttpError> {
        let failed = |error: std::io::Error| HttpError::Connect(error.to_string());
        let tcp = TcpStream::connect((target.host.as_str(), target.port))
            .await
            .map_err(failed)?;
        // A request is written whole and its response is read as it
        // arrives, so nothing is gained by delaying small writes.
        tcp.set_nodelay(true).map_err(failed)?;
        if !target.tls {
            return Ok(Box::new(tcp));
        }
        let name = ServerName::try_from(target.host.clone())
            .map_err(|_| HttpError::Connect("the host is not a name TLS can verify".into()))?;
        let stream = TlsConnector::from(self.tls.clone())
            .connect(name, tcp)
            .await
            .map_err(failed)?;
        Ok(Box::new(stream))
    }

    /// Sends one request and returns the response once its status and
    /// headers have arrived.
    pub(crate) async fn send(
        &self,
        target: &Target,
        method: &'static str,
        path: &str,
        headers: &[Header],
        body: Vec<u8>,
    ) -> Result<Reply, HttpError> {
        self.send_with_idle(target, method, path, headers, body, self.idle)
            .await
    }

    /// Sends one request using an explicit per-request idle timeout.
    pub(crate) async fn send_with_idle(
        &self,
        target: &Target,
        method: &'static str,
        path: &str,
        headers: &[Header],
        body: Vec<u8>,
        idle: Duration,
    ) -> Result<Reply, HttpError> {
        let mut request = Request::builder()
            .method(method)
            .uri(target.path(path))
            .header(HOST, target.authority());
        for header in headers {
            let mut value = HeaderValue::from_str(&header.value).map_err(|_| HttpError::Request)?;
            value.set_sensitive(header.secret);
            request = request.header(HeaderName::from_static(header.name), value);
        }
        let request = request
            .body(Full::new(Bytes::from(body)))
            .map_err(|_| HttpError::Request)?;

        self.pool
            .send(
                target.origin(),
                request,
                async { self.open(target).await.map(TokioIo::new) },
                self.connect,
                idle,
            )
            .await
    }
}

impl Reply {
    /// Updates the idle bound applied while reading this response's body.
    pub(crate) fn set_idle(&mut self, idle: Duration) {
        self.idle = idle;
    }

    /// The value of a header, where it is text.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    /// The next part of the body, or `None` at its end.
    pub(crate) async fn chunk(&mut self) -> Result<Option<Bytes>, HttpError> {
        loop {
            let frame =
                tokio::time::timeout(self.idle, drive(&mut self.connection, self.body.frame()))
                    .await
                    .map_err(|_| HttpError::Idle)?;
            match frame {
                None => {
                    if let Some((pool, key)) = self.recycle.take()
                        && let (Some(sender), Some(connection)) =
                            (self.sender.take(), self.connection.take())
                    {
                        pool.park(key, sender, connection);
                    }
                    return Ok(None);
                }
                Some(Err(error)) => return Err(HttpError::Broken(error.to_string())),
                Some(Ok(frame)) => {
                    // A frame that is not data holds trailers, which no
                    // format of a model service uses.
                    if let Ok(data) = frame.into_data() {
                        return Ok(Some(data));
                    }
                }
            }
        }
    }

    /// Consumes a buffered HTTP terminator. A service can keep the
    /// connection open indefinitely after the last server-sent event.
    pub(crate) async fn finish_stream(&mut self) {
        tokio::select! {
            biased;
            _ = self.chunk() => {}
            _ = std::future::ready(()) => {}
        }
    }

    /// The whole body, where it is at most `bound` bytes. `arrived` is called
    /// when its first bytes have arrived.
    pub async fn collect(&mut self, bound: u64, arrived: impl Fn()) -> Result<Vec<u8>, HttpError> {
        let mut body = Vec::new();
        while let Some(chunk) = self.chunk().await? {
            if body.is_empty() && !chunk.is_empty() {
                arrived();
            }
            if (body.len() + chunk.len()) as u64 > bound {
                return Err(HttpError::TooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }

    /// The start of the body, up to `bound` bytes, for a response that is
    /// read only to say why it failed. What does not arrive within the
    /// time the gateway may send nothing is left out.
    pub(crate) async fn excerpt(&mut self, bound: usize) -> Vec<u8> {
        let mut body = Vec::new();
        let idle = self.idle;
        let read = async {
            while body.len() < bound {
                match self.chunk().await {
                    Ok(Some(chunk)) => {
                        let room = bound - body.len();
                        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
                    }
                    Ok(None) | Err(_) => break,
                }
            }
        };
        let _ = tokio::time::timeout(idle, read).await;
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapters_offer_hybrid_post_quantum_key_exchange_first() {
        assert_eq!(
            tls().unwrap().crypto_provider().kx_groups[0].name(),
            tokio_rustls::rustls::NamedGroup::X25519MLKEM768
        );
    }

    #[test]
    fn an_address_is_read_into_its_origin_and_its_path() {
        let target = Target::parse("https://gateway.example:8443/openai/").unwrap();
        assert!(target.tls());
        assert_eq!(target.origin(), "https://gateway.example:8443");
        assert_eq!(target.path("/v1/responses"), "/openai/v1/responses");
        assert_eq!(
            target.url("/v1/responses"),
            "https://gateway.example:8443/openai/v1/responses"
        );
        let plain = Target::parse("http://[::1]:9000").unwrap();
        assert!(plain.loopback());
        assert_eq!(plain.origin(), "http://[::1]:9000");
        assert_eq!(plain.path("/v1/responses"), "/v1/responses");
    }

    #[test]
    fn a_port_that_cannot_be_used_is_refused() {
        for port in ["99999", "65536", "0", "", "80a", "-1", "+80"] {
            let address = format!("https://gateway.example:{port}/v1");
            assert!(Target::parse(&address).is_err(), "{address}");
            assert!(Target::parse(&format!("http://[::1]:{port}")).is_err());
        }
        let highest = Target::parse("https://gateway.example:65535").unwrap();
        assert_eq!(highest.origin(), "https://gateway.example:65535");
    }

    #[test]
    fn the_default_port_is_left_out_of_an_origin() {
        assert_eq!(
            Target::parse("https://gateway.example:443")
                .unwrap()
                .origin(),
            "https://gateway.example"
        );
        assert_eq!(
            Target::parse("http://localhost:80").unwrap().origin(),
            "http://localhost"
        );
    }

    #[test]
    fn only_this_machine_is_a_loopback_host() {
        assert!(Target::parse("http://127.0.0.1:1").unwrap().loopback());
        assert!(Target::parse("http://localhost:1").unwrap().loopback());
        assert!(
            !Target::parse("http://localhost.example:1")
                .unwrap()
                .loopback()
        );
        assert!(!Target::parse("http://10.0.0.1:1").unwrap().loopback());
    }

    #[test]
    fn the_tls_configuration_is_built_with_the_webs_roots() {
        assert!(tls().is_ok());
    }

    fn keep_alive_fixture() -> (harness_kit::http::Server, Client, Target) {
        use harness_kit::http::{Bind, Body, Reply, Request, Response, Server};
        let server = Server::start(
            Bind::Loopback,
            Arc::new(|request: Request| {
                let id = request.connection.to_string();
                Reply::Respond(Response {
                    status: 200,
                    headers: if request.path() == "/close" {
                        vec![("Connection".into(), "keep-alive, Close".into())]
                    } else {
                        Vec::new()
                    },
                    body: Body::Chunks(vec![id.into_bytes()]),
                })
            }),
        )
        .unwrap();
        let limit = Duration::from_secs(3);

        let target = Target::parse(&server.address().url().unwrap()).unwrap();
        let client = Client {
            pool: Pool::default(),
            tls: tls().unwrap(),
            connect: limit,
            idle: limit,
        };
        (server, client, target)
    }

    async fn connection_id(client: &Client, target: &Target, path: &str) -> Vec<u8> {
        let mut reply = client
            .send(target, "POST", path, &[], vec![1])
            .await
            .unwrap();
        reply.collect(128, || {}).await.unwrap()
    }

    #[tokio::test]
    async fn keep_alive_reuses_a_drained_connection_until_the_peer_requests_close() {
        let (_server, client, target) = keep_alive_fixture();
        let send = |path| connection_id(&client, &target, path);

        let first = send("/").await;
        assert_eq!(first, send("/close").await);
        assert_ne!(first, send("/").await);
    }

    #[test]
    fn a_shared_client_reuses_connections_only_on_their_own_runtime() {
        let (_server, client, target) = keep_alive_fixture();
        let runtime = || {
            tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap()
        };
        let first = runtime();
        let second = runtime();
        let send = || connection_id(&client, &target, "/");

        // Each runtime stops driving its parked socket outside block_on.
        let a = first.block_on(send());
        let b = second.block_on(send());
        assert_ne!(a, b);
        assert_eq!(a, first.block_on(send()));
        assert_eq!(b, second.block_on(send()));
    }

    #[tokio::test]
    async fn idle_eof_opens_a_fresh_connection_but_a_received_post_is_never_replayed() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};

        async fn receive(reader: &mut BufReader<DuplexStream>) {
            let mut line = String::new();
            loop {
                line.clear();
                assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
            }
            assert_eq!(reader.read_u8().await.unwrap(), 42);
        }

        let pool = Pool::default();
        let limit = Duration::from_secs(3);
        let post = |open| {
            pool.send(
                "http://localhost".to_owned(),
                Request::post("/")
                    .body(Full::new(Bytes::from_static(&[42])))
                    .unwrap(),
                open,
                limit,
                limit,
            )
        };
        let exchange = |stream| async move {
            let mut reader = BufReader::new(stream);
            receive(&mut reader).await;
            reader
                .get_mut()
                .write_all(
                    b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n1\r\nx\r\n0\r\n\r\n",
                )
                .await
                .unwrap();
            reader
        };

        for attempt in 0..2 {
            let (client, server) = tokio::io::duplex(1024);
            let peer = tokio::spawn(exchange(server));
            let mut response = post(std::future::ready(Ok(TokioIo::new(client))))
                .await
                .unwrap();
            assert_eq!(response.chunk().await.unwrap().unwrap(), &b"x"[..]);
            response.finish_stream().await;
            let mut socket = peer.await.unwrap();
            assert_eq!(pool.0.lock().unwrap().len(), 1);
            if attempt == 0 {
                // Close only after the complete response has been pooled.
                drop(socket);
            } else {
                let reset = async {
                    receive(&mut socket).await;
                    drop(socket);
                };
                let request = post(std::future::ready(Err(HttpError::Request)));
                let (result, ()) = tokio::join!(request, reset);
                assert!(matches!(result, Err(HttpError::Connect(_))));
            }
        }
    }
}
