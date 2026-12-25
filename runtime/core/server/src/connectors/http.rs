//! One HTTP/1.1 exchange per reservation. The host fixes the origin and
//! supplies credentials. HTTPS verifies the configured host against WebPKI roots.
//! Fetch payloads are compact JSON metadata, LF, then the raw body bytes.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    io,
    sync::Arc,
    time::Duration,
};

use axum::http::{
    HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode, Uri,
    header::{CONTENT_LENGTH, CONTENT_TYPE, TRANSFER_ENCODING},
    uri::PathAndQuery,
};
use commonfabric_core_exec::outbox::{Failure, SinkId};
use commonfabric_core_ir::http::refused_response_header;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpStream,
    sync::mpsc::{self, Sender},
    time::{Instant, sleep_until},
};

use tokio_rustls::{
    TlsConnector,
    rustls::{ClientConfig, RootCertStore, pki_types::ServerName},
};

use super::{Connector, Delivery, Frame, Reply, note_refusal};
use crate::auth::hex;

/// Host-only binding. Fetch uses an origin, model generation a full endpoint.
pub struct HttpConfig {
    /// What the log calls the service.
    pub name: String,
    pub sink_id: SinkId,
    pub url: Uri,

    /// The headers that each request has. An authorization, and each value that
    /// is marked as sensitive, is a secret: a response that repeats it is
    /// refused.
    pub headers: HeaderMap,
    pub idempotency_header: HeaderName,
    pub timeout: Duration,
    pub max_response_bytes: usize,
}

/// The request target starts with a single slash. Header names are lowercase.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpRequest {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    pub method: String,
    pub path: String,
    /// The lowercase names of the response headers to return.
    #[serde(
        default,
        rename = "responseHeaders",
        skip_serializing_if = "BTreeSet::is_empty"
    )]
    pub response_headers: BTreeSet<String>,
}

impl HttpRequest {
    /// Encodes the outbox payload without any host configuration.
    pub fn encode(&self, body: &[u8]) -> Vec<u8> {
        encode(self, body)
    }

    /// Reads the payload of a `fetch` and returns a borrowed body.
    pub fn decode(bytes: &[u8]) -> Option<(Self, &[u8])> {
        decode(bytes)
    }
}

/// The status and the requested headers, retained with the response body.
/// Redirects are returned as status codes and never followed.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpResponse {
    pub headers: BTreeMap<String, String>,
    pub status: u16,
}

impl HttpResponse {
    /// Checks the canonical header and returns a borrowed body.
    pub fn decode(bytes: &[u8]) -> Option<(Self, &[u8])> {
        let (head, body) = decode::<Self>(bytes)?;
        ((200..=599).contains(&head.status)
            && head.headers.iter().all(|(name, value)| {
                refused_response_header(name).is_none() && value.chars().all(is_header_character)
            }))
        .then_some((head, body))
    }
}

/// Whether this can stand for a byte of a header value. As in the `Headers` of
/// the Fetch standard, each byte is the character with the same number.
fn is_header_character(c: char) -> bool {
    matches!(c, '\t' | ' '..='~' | '\u{80}'..='\u{ff}')
}

fn encode(head: &impl Serialize, body: &[u8]) -> Vec<u8> {
    let mut bytes =
        serde_json::to_vec(head).expect("HTTP metadata contains only strings and integers");
    bytes.push(b'\n');
    bytes.extend_from_slice(body);
    bytes
}

fn decode<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Option<(T, &[u8])> {
    let at = bytes.iter().position(|b| *b == b'\n')?;
    let head = serde_json::from_slice::<T>(&bytes[..at]).ok()?;
    (serde_json::to_vec(&head).ok()? == bytes[..at]).then_some((head, &bytes[at + 1..]))
}

/// The headers that a pattern can set.
const REQUEST_HEADERS: [&str; 5] = [
    "accept",
    "accept-language",
    "content-type",
    "if-none-match",
    "if-modified-since",
];

/// The response headers that a binding returns unless it lists others.
const RESPONSE_HEADERS: [&str; 6] = [
    "cache-control",
    "content-encoding",
    "content-language",
    "content-type",
    "etag",
    "last-modified",
];

fn safe_target(path: &str) -> bool {
    path.starts_with('/')
        && path.bytes().all(|b| b.is_ascii_graphic())
        && percent_encoding::percent_decode_str(path).nth(1) != Some(b'/')
        && !path.contains(['#', '\\'])
        && path.parse::<PathAndQuery>().is_ok()
        && !percent_encoding::percent_decode_str(path).any(|b| b.is_ascii_control() || b == b'\\')
}

/// A fetch binding with a fixed set of allowed methods and response headers.
pub struct HttpConnector {
    endpoint: Arc<Endpoint>,
    methods: Vec<Method>,
    response_headers: BTreeSet<String>,
}

impl HttpConnector {
    /// Refuses tunneling, request reflection, and non-origin base URLs.
    pub fn new(config: HttpConfig, methods: Vec<Method>) -> Result<Self, Failure> {
        if config.url.path() != "/"
            || methods.is_empty()
            || methods.iter().any(|m| {
                m.as_str().eq_ignore_ascii_case("CONNECT")
                    || m.as_str().eq_ignore_ascii_case("TRACE")
            })
        {
            return Err(Failure::Destination);
        }
        Ok(Self {
            endpoint: Endpoint::new(config)?,
            methods,
            response_headers: RESPONSE_HEADERS.map(String::from).into(),
        })
    }

    /// Sets the response headers that a request can ask for.
    pub fn with_response_headers(
        mut self,
        names: impl IntoIterator<Item = String>,
    ) -> Result<Self, String> {
        self.response_headers.clear();
        for name in names {
            let lower = name.to_ascii_lowercase();
            if let Some(reason) = refused_response_header(&lower) {
                return Err(format!(
                    "A connector cannot return the response header {name:?}. {reason}"
                ));
            }
            self.response_headers.insert(lower);
        }
        Ok(self)
    }

    /// Decodes a request and the names of the response headers it asks for. The
    /// error is a reason for the log, which gets no path, because that can hold
    /// data of the space.
    fn request<'a>(
        &self,
        bytes: &'a [u8],
    ) -> Result<(Request<&'a [u8]>, BTreeSet<String>), String> {
        let (head, body) =
            HttpRequest::decode(bytes).ok_or("it takes web requests, and this is another one")?;
        let method = head.method.parse::<Method>().ok();
        let method = method
            .filter(|method| self.methods.contains(method))
            .ok_or("its \"methods\" do not list the method of the request")?;
        if !safe_target(&head.path) {
            return Err("the path must begin with one slash, without spaces and \"#\"".into());
        }
        if let Some(name) = head
            .response_headers
            .difference(&self.response_headers)
            .next()
        {
            let name: String = name.chars().take(100).collect();
            return Err(format!("its \"response_headers\" do not list {name:?}"));
        }
        let mut request = Request::builder().method(method).uri(head.path);
        for (name, value) in head.headers {
            let header = REQUEST_HEADERS
                .contains(&name.as_str())
                .then(|| HeaderName::from_bytes(name.as_bytes()).ok())
                .flatten()
                .ok_or_else(|| format!("a pattern can set only the headers {REQUEST_HEADERS:?}"))?;
            if self.endpoint.config.headers.contains_key(&header)
                || self.endpoint.config.idempotency_header == header
            {
                return Err(format!("its entry sets the header {name:?} already"));
            }
            request = request.header(header, value);
        }
        let request = request
            .body(body)
            .map_err(|_| "the value of a header is invalid")?;
        Ok((request, head.response_headers))
    }
}

impl Connector for HttpConnector {
    fn sink_id(&self) -> SinkId {
        self.endpoint.config.sink_id
    }

    fn accepts(&self, bytes: &[u8]) -> bool {
        self.request(bytes)
            .inspect_err(|reason| note_refusal(&self.endpoint.config.name, reason))
            .is_ok()
    }

    fn send(&mut self, delivery: Delivery<'_>) -> Reply {
        let (request, headers) = self.request(delivery.bytes).ok().unzip();
        let request = request.map(|r| r.map(<[u8]>::to_vec));
        let headers = headers.unwrap_or_default();
        self.endpoint
            .send(delivery, request, move |response| fetch(response, headers))
    }

    fn decodes(&self, bytes: &[u8]) -> bool {
        self.endpoint.valid(bytes)
            && HttpResponse::decode(bytes).is_some_and(|(head, _)| {
                head.headers
                    .keys()
                    .all(|name| self.response_headers.contains(name))
            })
    }

    fn complete_end_frame(&self) -> bool {
        true
    }
}

async fn fetch(
    mut response: Response,
    names: BTreeSet<String>,
) -> Result<Vec<u8>, ExchangeFailure> {
    let mut head = HttpResponse {
        headers: BTreeMap::new(),
        status: response.status.as_u16(),
    };
    for name in names {
        // A header that a server sends several times is one list, as in the
        // `Headers` of the Fetch standard.
        let values: Vec<String> = response
            .headers
            .get_all(&name)
            .into_iter()
            .map(|value| value.as_bytes().iter().map(|b| char::from(*b)).collect())
            .collect();
        if !values.is_empty() {
            head.headers.insert(name, values.join(", "));
        }
    }
    let mut bytes = encode(&head, &[]);
    response.budget(bytes.len())?;
    let start = bytes.len();
    while let Some(part) = response.read().await? {
        response.budget(bytes.len().saturating_add(part.len()))?;
        response.publish(&mut bytes, &part).await?;
    }
    response.flush(&bytes[start..]).await?;
    Ok(bytes)
}

/// The durable failure vocabulary groups invalid encodings and size violations
/// under Decode. Transport failures are eligible for the sink's retry policy.
/// A service that refuses the request itself would refuse it again.
pub(super) enum ExchangeFailure {
    Transport,
    Refused,
    ResponseTooLarge,
    DecodeError,
}

impl From<io::Error> for ExchangeFailure {
    fn from(_: io::Error) -> Self {
        Self::Transport
    }
}

impl From<ExchangeFailure> for Failure {
    fn from(value: ExchangeFailure) -> Self {
        match value {
            ExchangeFailure::Transport => Self::Closed,
            ExchangeFailure::Refused => Self::Destination,
            ExchangeFailure::ResponseTooLarge | ExchangeFailure::DecodeError => Self::Decode,
        }
    }
}

pub(super) struct Endpoint {
    pub config: HttpConfig,
    host: String,
    port: u16,
    tls: Option<(ServerName<'static>, TlsConnector)>,
    secrets: Vec<Vec<u8>>,
}

pub(super) fn reserved(name: &HeaderName) -> bool {
    matches!(
        name.as_str(),
        "host"
            | "connection"
            | "transfer-encoding"
            | "content-length"
            | "upgrade"
            | "trailer"
            | "te"
            | "expect"
            | "proxy-connection"
    )
}

impl Endpoint {
    pub fn new(config: HttpConfig) -> Result<Arc<Self>, Failure> {
        let uri = &config.url;
        let authority = uri.authority().ok_or(Failure::Destination)?;
        let key = &config.idempotency_header;
        let default_port = match uri.scheme_str() {
            Some("http") => 80,
            Some("https") => 443,
            _ => return Err(Failure::Destination),
        };
        if uri.query().is_some()
            || authority.as_str().contains('@')
            || !safe_target(uri.path())
            || config.timeout.is_zero()
            || config.max_response_bytes == 0
            || reserved(key)
            || matches!(
                key.as_str(),
                "authorization" | "cookie" | "proxy-authorization" | "content-type"
            )
            || config.headers.contains_key(key)
            || config.headers.keys().any(reserved)
        {
            return Err(Failure::Destination);
        }
        let host = authority.host().trim_matches(['[', ']']).to_owned();
        let port = match authority.as_str().strip_prefix(authority.host()) {
            Some("") => default_port,
            _ => authority.port_u16().ok_or(Failure::Destination)?,
        };
        if host.is_empty() || port == 0 {
            return Err(Failure::Destination);
        }
        let tls = if uri.scheme_str() == Some("https") {
            let name = ServerName::try_from(host.clone()).map_err(|_| Failure::Destination)?;
            let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            Some((name, connector(roots)))
        } else {
            None
        };
        let mut secrets = Vec::new();
        for (name, value) in &config.headers {
            let raw = value.to_str().map_err(|_| Failure::Destination)?.trim();
            let secret = match name.as_str() {
                "authorization" | "proxy-authorization" => {
                    raw.split_once(' ').map_or(raw, |(_, token)| token.trim())
                }
                _ if value.is_sensitive() => raw,
                _ => continue,
            };
            // `valid` removes the escapes of JSON before it looks for the
            // credential, so it would not find these characters.
            if secret.is_empty() || secret.contains(['"', '\\']) {
                return Err(Failure::Destination);
            }
            secrets.push(secret.as_bytes().to_vec());
        }
        Ok(Arc::new(Self {
            config,
            host,
            port,
            tls,
            secrets,
        }))
    }

    pub fn valid(&self, bytes: &[u8]) -> bool {
        bytes.len() <= self.config.max_response_bytes && !self.repeats_credential(bytes)
    }

    /// Whether a response holds the credential of this endpoint, also with the
    /// escapes of JSON. A body has them more than once where one of its strings
    /// is JSON again.
    fn repeats_credential(&self, bytes: &[u8]) -> bool {
        let mut text = Cow::Borrowed(bytes);
        loop {
            let holds = |secret: &Vec<u8>| text.windows(secret.len()).any(|part| part == secret);
            if self.secrets.iter().any(holds) {
                return true;
            }
            if self.secrets.is_empty() || !text.contains(&b'\\') {
                return false;
            }
            text = Cow::Owned(without_escapes(&text));
        }
    }

    /// How many bytes at the end of `pending` may be the start of a credential,
    /// also with the escapes of JSON. An escape writes one byte of it with six, or
    /// with more where a string is JSON again, because that doubles the
    /// backslashes. From a run of `DEEPEST` backslashes on, no part of the answer
    /// is shown before its end, when the whole of it is checked.
    fn withheld(&self, pending: &[u8]) -> usize {
        const DEEPEST: usize = 32;
        const LONGEST_ESCAPE: usize = DEEPEST + "u0000".len();
        let Some(longest) = self.secrets.iter().map(Vec::len).max() else {
            return 0;
        };
        let mut runs = pending.windows(DEEPEST);
        let end = runs.position(|run| run.iter().all(|byte| *byte == b'\\'));
        let end = end.unwrap_or(pending.len());
        let first = end.saturating_sub(longest * LONGEST_ESCAPE);
        // Any other byte stands for itself, and no credential begins with it.
        let can_start = |byte: &u8| {
            *byte == b'\\'
                || self
                    .secrets
                    .iter()
                    .any(|secret| secret.first() == Some(byte))
        };
        let start = (first..end)
            .filter(|&at| can_start(&pending[at]))
            .find(|&at| self.starts_credential(&pending[at..end]));
        pending.len() - start.unwrap_or(end)
    }

    /// Whether the credential of this endpoint can continue where `part` ends.
    fn starts_credential(&self, part: &[u8]) -> bool {
        let mut text = Cow::Borrowed(part);
        loop {
            let whole = whole_escapes(&text);
            if self.secrets.iter().any(|secret| secret.starts_with(whole)) {
                return true;
            }
            if !whole.contains(&b'\\') {
                return false;
            }
            text = Cow::Owned(without_escapes(whole));
        }
    }

    /// One deadline includes DNS, writes, response decoding, and backpressure.
    pub fn send<Fut>(
        self: &Arc<Self>,
        delivery: Delivery<'_>,
        request: Option<Request<Vec<u8>>>,
        decode: impl FnOnce(Response) -> Fut + Send + 'static,
    ) -> Reply
    where
        Fut: Future<Output = Result<Vec<u8>, ExchangeFailure>> + Send + 'static,
    {
        let Some(request) = request.filter(|_| delivery.sink_id == self.config.sink_id) else {
            return Reply::Immediate(Err(Failure::Destination));
        };
        let remaining = delivery
            .expires_at_ms
            .saturating_sub(delivery.now_ms)
            .max(0) as u64;
        let deadline = Instant::now() + self.config.timeout.min(Duration::from_millis(remaining));
        let key = hex(&delivery.idempotency_key);
        let cancel = delivery.cancellation;
        let endpoint = Arc::clone(self);
        let (tx, rx) = mpsc::channel(8);
        tokio::spawn(async move {
            let exchange = async {
                if Instant::now() >= deadline {
                    return Err(Failure::Timeout);
                }
                let response = endpoint.exchange(request, key, tx.clone()).await?;
                let bytes = decode(response).await?;
                if !endpoint.valid(&bytes) {
                    return Err(Failure::Decode);
                }
                Ok(bytes)
            };
            let result = tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(Failure::Canceled),
                _ = tx.closed() => return,
                _ = sleep_until(deadline) => Err(Failure::Timeout),
                result = exchange => result,
            };
            let _ = tx.send(Frame::End(result)).await;
        });
        Reply::Deferred(rx)
    }

    async fn exchange(
        self: &Arc<Self>,
        request: Request<Vec<u8>>,
        key: String,
        tx: Sender<Frame>,
    ) -> Result<Response, ExchangeFailure> {
        let tcp = TcpStream::connect((self.host.as_str(), self.port)).await?;
        let stream: Box<dyn Io> = match &self.tls {
            Some((name, tls)) => Box::new(tls.connect(name.clone(), tcp).await?),
            None => Box::new(tcp),
        };
        let mut socket = BufReader::new(stream);
        let config = &self.config;
        let mut head = format!(
            "{} {} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\nContent-Length: {}\r\n{}: {}\r\n",
            request.method(),
            request.uri(),
            config.url.authority().unwrap(),
            request.body().len(),
            config.idempotency_header,
            key,
        )
        .into_bytes();
        for (name, value) in request.headers().iter().chain(&config.headers) {
            head.extend_from_slice(name.as_str().as_bytes());
            head.extend_from_slice(b": ");
            head.extend_from_slice(value.as_bytes());
            head.extend_from_slice(b"\r\n");
        }
        head.extend_from_slice(b"\r\n");
        socket.write_all(&head).await?;
        socket.write_all(request.body()).await?;
        socket.flush().await?;
        let mut budget = 64 * 1024;
        let (status, headers) = loop {
            let line = line(&mut socket, &mut budget).await?;
            let line = String::from_utf8_lossy(&line);
            let mut parts = line.split(' ');
            if !matches!(parts.next(), Some("HTTP/1.0" | "HTTP/1.1")) {
                return Err(ExchangeFailure::DecodeError);
            }
            let status = parts
                .next()
                .and_then(|s| s.parse::<StatusCode>().ok())
                .ok_or(ExchangeFailure::DecodeError)?;
            if status == StatusCode::SWITCHING_PROTOCOLS || status.as_u16() > 599 {
                return Err(ExchangeFailure::DecodeError);
            }
            let headers = headers(&mut socket, &mut budget).await?;
            if !status.is_informational() {
                break (status, headers);
            }
        };
        let framing = if request.method() == Method::HEAD || matches!(status.as_u16(), 204 | 304) {
            Framing::Length(0)
        } else if let Some(te) = headers.get(TRANSFER_ENCODING) {
            if headers.contains_key(CONTENT_LENGTH)
                || !te.as_bytes().eq_ignore_ascii_case(b"chunked")
            {
                return Err(ExchangeFailure::DecodeError);
            }
            Framing::Chunked(0)
        } else if let Some(length) = headers.get(CONTENT_LENGTH) {
            let n = length
                .to_str()
                .ok()
                .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|s| s.parse().ok())
                .ok_or(ExchangeFailure::DecodeError)?;
            if n > config.max_response_bytes {
                return Err(ExchangeFailure::ResponseTooLarge);
            }
            Framing::Length(n)
        } else {
            Framing::Close
        };
        Ok(Response {
            status,
            headers,
            socket,
            framing,
            remaining: config.max_response_bytes,
            tx,
            endpoint: self.clone(),
            held: 0,
        })
    }
}

/// The bytes without an escape of a JSON string that is cut off at their end.
fn whole_escapes(text: &[u8]) -> &[u8] {
    let mut at = 0;
    while let Some(next) = text[at..].iter().position(|b| *b == b'\\') {
        let start = at + next;
        let rest = &text[start + 1..];
        let cut = |digits: &[u8]| digits.len() < 4 && digits.iter().all(u8::is_ascii_hexdigit);
        if rest.is_empty() || rest.strip_prefix(b"u").is_some_and(cut) {
            return &text[..start];
        }
        at = start + 2;
    }
    text
}

/// The bytes with each escape of a JSON string replaced by what it stands for.
fn without_escapes(text: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.iter().position(|b| *b == b'\\') {
        plain.extend_from_slice(&rest[..at]);
        rest = &rest[at + 1..];
        let code = rest
            .strip_prefix(b"u")
            .and_then(|digits| std::str::from_utf8(digits.get(..4)?).ok())
            .and_then(|digits| u32::from_str_radix(digits, 16).ok());
        if let Some(code) = code {
            let c = char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER);
            plain.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            rest = &rest[5..];
        } else if let Some((escaped, tail)) = rest.split_first() {
            plain.push(match escaped {
                b'b' | b'f' | b'n' | b'r' => b'\n',
                b't' => b'\t',
                other => *other,
            });
            rest = tail;
        }
    }
    plain.extend_from_slice(rest);
    plain
}

fn provider() -> Arc<tokio_rustls::rustls::crypto::CryptoProvider> {
    Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider())
}

fn connector(roots: RootCertStore) -> TlsConnector {
    let config = ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("aws-lc-rs supports the default TLS versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    TlsConnector::from(Arc::new(config))
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send + Sync {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send + Sync> Io for T {}
type Socket = BufReader<Box<dyn Io>>;

/// Metadata has its own bound even when the body is empty.
async fn line(socket: &mut Socket, budget: &mut usize) -> Result<Vec<u8>, ExchangeFailure> {
    let mut bytes = Vec::new();
    let n = socket
        .take(*budget as u64)
        .read_until(b'\n', &mut bytes)
        .await?;
    *budget -= n;
    if !bytes.ends_with(b"\r\n") {
        return Err(if n == 0 && *budget > 0 {
            ExchangeFailure::Transport
        } else {
            ExchangeFailure::DecodeError
        });
    }
    bytes.truncate(n - 2);
    Ok(bytes)
}

async fn headers(socket: &mut Socket, budget: &mut usize) -> Result<HeaderMap, ExchangeFailure> {
    let mut result = HeaderMap::new();
    loop {
        let field = line(socket, budget).await?;
        if field.is_empty() {
            return Ok(result);
        }
        let colon = field.iter().position(|b| *b == b':');
        let (name, value) = field.split_at(colon.ok_or(ExchangeFailure::DecodeError)?);
        let name = HeaderName::from_bytes(name).map_err(|_| ExchangeFailure::DecodeError)?;
        // Only spaces and tabs may surround a value. `HeaderValue` refuses the
        // other control characters.
        let blank = |byte: &u8| matches!(byte, b' ' | b'\t');
        let start = value.iter().skip(1).position(|byte| !blank(byte));
        let end = value.iter().rposition(|byte| !blank(byte));
        let value = match (start, end) {
            (Some(start), Some(end)) => &value[start + 1..=end],
            _ => &[],
        };
        let value = HeaderValue::from_bytes(value).map_err(|_| ExchangeFailure::DecodeError)?;
        if matches!(name, CONTENT_LENGTH | TRANSFER_ENCODING | CONTENT_TYPE)
            && result.contains_key(&name)
        {
            return Err(ExchangeFailure::DecodeError);
        }
        result.append(name, value);
    }
}

enum Framing {
    Length(usize),
    Chunked(usize),
    Close,
}

pub(super) struct Response {
    pub status: StatusCode,
    pub headers: HeaderMap,
    socket: Socket,
    framing: Framing,
    remaining: usize,
    tx: Sender<Frame>,
    endpoint: Arc<Endpoint>,
    held: usize,
}

impl Response {
    fn budget(&self, size: usize) -> Result<(), ExchangeFailure> {
        if size > self.endpoint.config.max_response_bytes {
            return Err(ExchangeFailure::ResponseTooLarge);
        }
        Ok(())
    }

    /// Returns available data without waiting for a whole chunk or connection close.
    pub async fn read(&mut self) -> Result<Option<Vec<u8>>, ExchangeFailure> {
        if let Framing::Chunked(0) = self.framing {
            let mut budget = 8192;
            let size = line(&mut self.socket, &mut budget).await?;
            let size = String::from_utf8_lossy(&size);
            let digits = size.split(';').next().unwrap();
            if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(ExchangeFailure::DecodeError);
            }
            let n = usize::from_str_radix(digits, 16).map_err(|_| ExchangeFailure::DecodeError)?;
            if n == 0 {
                headers(&mut self.socket, &mut budget).await?;
                return Ok(None);
            }
            if n > self.remaining {
                return Err(ExchangeFailure::ResponseTooLarge);
            }
            self.framing = Framing::Chunked(n);
        }
        let size = match self.framing {
            Framing::Length(0) => return Ok(None),
            Framing::Close => self.remaining.saturating_add(1),
            Framing::Length(n) | Framing::Chunked(n) => n,
        };
        let mut bytes = vec![0; size.min(8192)];
        let n = self.socket.read(&mut bytes).await?;
        if n == 0 {
            return if matches!(self.framing, Framing::Close) {
                Ok(None)
            } else {
                Err(ExchangeFailure::Transport)
            };
        }
        bytes.truncate(n);
        self.remaining = self
            .remaining
            .checked_sub(n)
            .ok_or(ExchangeFailure::ResponseTooLarge)?;
        match &mut self.framing {
            Framing::Length(left) => *left -= n,
            Framing::Chunked(left) => {
                *left -= n;
                if *left == 0 {
                    let mut crlf = [0; 2];
                    self.socket.read_exact(&mut crlf).await?;
                    if crlf != *b"\r\n" {
                        return Err(ExchangeFailure::DecodeError);
                    }
                }
            }
            Framing::Close => {}
        }
        Ok(Some(bytes))
    }

    /// Keep a possible credential prefix private across network or token splits.
    pub async fn publish(
        &mut self,
        bytes: &mut Vec<u8>,
        part: &[u8],
    ) -> Result<(), ExchangeFailure> {
        let start = bytes.len() - self.held;
        bytes.extend_from_slice(part);
        let pending = &bytes[start..];
        if !self.endpoint.valid(pending) {
            return Err(ExchangeFailure::DecodeError);
        }
        self.held = self.endpoint.withheld(pending);
        let visible = &pending[..pending.len() - self.held];
        if !visible.is_empty() {
            self.tx
                .send(Frame::Chunk(visible.to_vec()))
                .await
                .map_err(|_| ExchangeFailure::Transport)?;
        }
        Ok(())
    }

    pub async fn flush(&self, bytes: &[u8]) -> Result<(), ExchangeFailure> {
        if self.held > 0 {
            self.tx
                .send(Frame::Chunk(bytes[bytes.len() - self.held..].to_vec()))
                .await
                .map_err(|_| ExchangeFailure::Transport)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;
    use tokio_rustls::{
        TlsAcceptor,
        rustls::{
            ServerConfig,
            pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
        },
    };

    #[test]
    fn connectors_offer_hybrid_post_quantum_key_exchange_first() {
        let connector = connector(RootCertStore::empty());
        assert_eq!(
            connector.config().crypto_provider().kx_groups[0].name(),
            tokio_rustls::rustls::NamedGroup::X25519MLKEM768
        );
    }

    fn endpoint(url: &str) -> Arc<Endpoint> {
        Endpoint::new(config(url)).unwrap()
    }

    fn config(url: &str) -> HttpConfig {
        HttpConfig {
            name: "test".into(),
            sink_id: [0; 32],
            url: url.parse().unwrap(),
            headers: HeaderMap::new(),
            idempotency_header: HeaderName::from_static("x-request-key"),
            timeout: Duration::from_secs(30),
            max_response_bytes: 4096,
        }
    }

    /// An answer reaches a page in parts, before all of it is checked. No part
    /// may show the start of the credential, in any spelling.
    #[test]
    fn a_part_of_an_answer_does_not_show_the_start_of_a_credential() {
        let mut config = config("http://example.org/");
        let credential = HeaderValue::from_static("Bearer token-1");
        config.headers.insert("authorization", credential);
        let endpoint = Endpoint::new(config).unwrap();
        // A string of JSON in others, with every character as an escape.
        let spelled = |backslashes: usize| {
            let characters = "token".bytes();
            let escapes = characters.map(|c| format!("{}u{c:04x}", r"\".repeat(backslashes)));
            format!("a {}", escapes.collect::<String>())
        };
        let (deep, deeper) = (spelled(16), spelled(64));
        for (pending, shown) in [
            ("a tok", "a "),
            ("a token-2", "a token-2"),
            (r"a \u0074ok", "a "),
            (r"a t\u006fke", "a "),
            (r"a \\u0074ok", "a "),
            // The next part can end an escape in the credential.
            (r"a tok\u00", "a "),
            (r"a \", "a "),
            (r"a\nb", r"a\nb"),
            (r"a \u0062ok", r"a \u0062ok"),
            (&deep, "a "),
            (&deeper, "a "),
        ] {
            let withheld = endpoint.withheld(pending.as_bytes());
            assert_eq!(&pending[..pending.len() - withheld], shown, "{pending}");
        }
    }

    #[test]
    fn https_selects_tls_even_on_an_explicit_http_port() {
        assert_eq!(endpoint("https://example.org/").port, 443);
        let explicit = endpoint("https://example.org:80/");
        assert_eq!(explicit.port, 80);
        assert!(explicit.tls.is_some());
        let plain = endpoint("http://example.org/");
        assert_eq!(plain.port, 80);
        assert!(plain.tls.is_none());
    }

    #[tokio::test]
    async fn https_requires_a_trusted_server_before_sending_the_request() {
        let cert =
            CertificateDer::from_pem_slice(include_bytes!("../../tests/fixtures/localhost.crt"))
                .unwrap();
        let key =
            PrivateKeyDer::from_pem_slice(include_bytes!("../../tests/fixtures/localhost.key"))
                .unwrap();
        let server = ServerConfig::builder_with_provider(provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert.clone()], key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(server));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = endpoint(&format!("https://{}/", listener.local_addr().unwrap()));
        let peer = tokio::spawn(async move {
            assert!(
                acceptor
                    .accept(listener.accept().await.unwrap().0)
                    .await
                    .is_err()
            );
            let tls = acceptor
                .accept(listener.accept().await.unwrap().0)
                .await
                .unwrap();
            let mut socket = BufReader::new(tls);
            let mut line = String::new();
            socket.read_line(&mut line).await.unwrap();
            assert_eq!(line, "GET / HTTP/1.1\r\n");
            socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                .await
                .unwrap();
            socket.shutdown().await.unwrap();
        });
        let request = || Request::get("/").body(vec![]).unwrap();
        let (tx, _rx) = mpsc::channel(1);
        assert!(matches!(
            client.exchange(request(), String::new(), tx.clone()).await,
            Err(ExchangeFailure::Transport)
        ));
        let mut roots = RootCertStore::empty();
        roots.add(cert).unwrap();
        Arc::get_mut(&mut client).unwrap().tls.as_mut().unwrap().1 = connector(roots);
        let Ok(mut response) = client.exchange(request(), String::new(), tx).await else {
            panic!("trusted TLS exchange failed");
        };
        assert_eq!(response.status, StatusCode::OK);
        assert_eq!(
            response.read().await.ok().flatten().as_deref(),
            Some(b"ok".as_slice())
        );
        peer.await.unwrap();
    }
}
