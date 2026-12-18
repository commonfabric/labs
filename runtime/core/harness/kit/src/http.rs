//! A small HTTP/1.1 server and client over a loopback address or a Unix
//! socket, for the scripted gateway and the kit's tool endpoint.
//!
//! The server reads one request at a time from each connection, gives it to
//! a handler, and writes the handler's reply. It records nothing itself: the
//! gateway and the endpoint record what they receive.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

/// The largest body the kit accepts, in bytes. A model request of
/// the largest context a scenario builds is well under it.
const MAX_BODY_BYTES: usize = 256 * 1024 * 1024;

/// One HTTP request as it arrived.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// The accepted socket, numbered from zero within this server.
    pub connection: u64,
    /// The method, as written.
    pub method: String,
    /// The request target: the path, with the query where there is one.
    pub target: String,
    /// The headers in the order they arrived, with names as written.
    pub headers: Vec<(String, String)>,
    /// The whole body.
    pub body: Vec<u8>,
}

impl Request {
    /// The first header named `name`, compared without regard to case.
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }

    /// The target without its query.
    pub fn path(&self) -> &str {
        self.target.split('?').next().unwrap_or(&self.target)
    }
}

/// The body of a response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Body {
    /// Sent with its length.
    Whole(Vec<u8>),
    /// One byte short of the stated length. A silent server waits for the
    /// client to give up on the missing byte before closing.
    Incomplete { prefix: Vec<u8>, silent: bool },
    /// Sent with chunked transfer coding, one chunk for each part.
    Chunks(Vec<Vec<u8>>),
}

/// One HTTP response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Response {
    /// The status code.
    pub status: u16,
    /// The headers, without the ones that state the body's length.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Body,
}

impl Response {
    /// A response whose body is `value` as JSON.
    pub fn json(status: u16, value: &serde_json::Value) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: Body::Whole(value.to_string().into_bytes()),
        }
    }

    /// A response with no body.
    pub fn empty(status: u16) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body: Body::Whole(Vec::new()),
        }
    }

    /// The first header named `name`, compared without regard to case.
    pub fn header(&self, name: &str) -> Option<&str> {
        header(&self.headers, name)
    }

    /// The body's bytes, with the chunks of a chunked body joined.
    pub fn bytes(&self) -> Vec<u8> {
        match &self.body {
            Body::Whole(bytes) | Body::Incomplete { prefix: bytes, .. } => bytes.clone(),
            Body::Chunks(chunks) => chunks.concat(),
        }
    }
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// What a handler does with a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Send this response.
    Respond(Response),
    /// Send this response, and call [`Handler::written`] with `request` once
    /// it has been written and flushed, or could not be.
    Tracked {
        /// The response.
        response: Response,
        /// The handler's own number for the request.
        request: usize,
    },
    /// Close the connection and send nothing, as a peer that failed would.
    Drop,
}

/// The connection a request arrived on, for a handler that holds a request
/// and asks whether its sender is still there.
pub struct Peer<'a> {
    connection: &'a Connection,
}

impl Peer<'_> {
    /// Whether the sender has closed the connection. A connection over a
    /// Unix socket is never seen as closed.
    pub fn closed(&self) -> bool {
        self.connection.closed()
    }
}

/// Decides the reply to each request. A handler may block, and the
/// connection waits for it.
pub trait Handler: Send + Sync + 'static {
    /// Returns the reply to `request`, which arrived from `peer`.
    fn handle(&self, request: Request, peer: &Peer<'_>) -> Reply;

    /// Called after any scripted delay, before writing the first response byte.
    fn writing(&self, _request: usize) {}

    /// Hears that the response of a [`Reply::Tracked`] is no longer being
    /// written. `sent` is whether all of it was written and flushed.
    fn written(&self, _request: usize, _sent: bool) {}
}

impl<F: Fn(Request) -> Reply + Send + Sync + 'static> Handler for F {
    fn handle(&self, request: Request, _peer: &Peer<'_>) -> Reply {
        self(request)
    }
}

/// A handler each of whose replies is held for a fixed time, as those of a
/// slow service are (T-HTEST-1).
pub struct Delayed<H> {
    /// The handler.
    pub handler: Arc<H>,
    /// The time.
    pub delay: Duration,
}

impl<H: Handler> Handler for Delayed<H> {
    fn handle(&self, request: Request, peer: &Peer<'_>) -> Reply {
        let reply = self.handler.handle(request, peer);
        thread::sleep(self.delay);
        reply
    }

    fn writing(&self, request: usize) {
        self.handler.writing(request);
    }

    fn written(&self, request: usize, sent: bool) {
        self.handler.written(request, sent);
    }
}

/// Where a server listens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bind {
    /// A port of the loopback address that the system chooses.
    Loopback,
    /// A specific loopback address and port.
    Tcp(SocketAddr),
    /// A Unix socket at this path, which must not exist.
    Unix(PathBuf),
}

/// Where a server is reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Address {
    /// A loopback address.
    Loopback(SocketAddr),
    /// A Unix socket.
    Unix(PathBuf),
}

impl Address {
    /// The address as the base of a URL, for a loopback address:
    /// `http://127.0.0.1:PORT`.
    pub fn url(&self) -> Option<String> {
        match self {
            Self::Loopback(address) => Some(format!("http://{address}")),
            Self::Unix(_) => None,
        }
    }
}

enum Listener {
    Tcp(TcpListener),
    Unix(UnixListener),
}

enum Connection {
    Tcp(TcpStream),
    Unix(UnixStream),
}

impl Connection {
    fn try_clone(&self) -> io::Result<Self> {
        Ok(match self {
            Self::Tcp(stream) => Self::Tcp(stream.try_clone()?),
            Self::Unix(stream) => Self::Unix(stream.try_clone()?),
        })
    }

    /// Whether the peer has closed the connection: a read would return no
    /// byte and would not wait. Only the thread that reads the connection
    /// asks, between two requests' bytes.
    fn closed(&self) -> bool {
        let Self::Tcp(stream) = self else {
            return false;
        };
        if stream.set_nonblocking(true).is_err() {
            return false;
        }
        let closed = match stream.peek(&mut [0u8; 1]) {
            Ok(read) => read == 0,
            Err(error) => error.kind() != io::ErrorKind::WouldBlock,
        };
        let _ = stream.set_nonblocking(false);
        closed
    }

    fn close(&self) {
        // A connection that is already closed has nothing left to shut down.
        let _ = match self {
            Self::Tcp(stream) => stream.shutdown(Shutdown::Both),
            Self::Unix(stream) => stream.shutdown(Shutdown::Both),
        };
    }
}

impl Read for Connection {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(stream) => stream.read(buffer),
            Self::Unix(stream) => stream.read(buffer),
        }
    }
}

impl Write for Connection {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(stream) => stream.write(buffer),
            Self::Unix(stream) => stream.write(buffer),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Tcp(stream) => stream.flush(),
            Self::Unix(stream) => stream.flush(),
        }
    }
}

/// A running server. Dropping it stops accepting connections.
pub struct Server {
    address: Address,
    stopping: Arc<AtomicBool>,
    accepting: Option<thread::JoinHandle<()>>,
}

impl Server {
    /// Starts a server at `bind` that gives each request to `handler`.
    pub fn start(bind: Bind, handler: Arc<dyn Handler>) -> io::Result<Self> {
        let (listener, address) = match bind {
            Bind::Loopback => {
                return Self::start(Bind::Tcp((Ipv4Addr::LOCALHOST, 0).into()), handler);
            }
            Bind::Tcp(address) => {
                if !address.ip().is_loopback() {
                    return Err(invalid("the server address must be loopback"));
                }
                let listener = TcpListener::bind(address)?;
                let address = Address::Loopback(listener.local_addr()?);
                (Listener::Tcp(listener), address)
            }
            Bind::Unix(path) => {
                let listener = UnixListener::bind(&path)?;
                (Listener::Unix(listener), Address::Unix(path))
            }
        };
        let stopping = Arc::new(AtomicBool::new(false));
        let accepting = thread::spawn({
            let stopping = stopping.clone();
            move || accept(listener, handler, stopping)
        });
        Ok(Self {
            address,
            stopping,
            accepting: Some(accepting),
        })
    }

    /// Where the server is reached.
    pub fn address(&self) -> &Address {
        &self.address
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        // The accepting thread waits in `accept`, and a connection ends the
        // wait. A connection that fails means the listener is already gone.
        let _ = connect(&self.address);
        if let Some(accepting) = self.accepting.take() {
            let _ = accepting.join();
        }
        if let Address::Unix(path) = &self.address {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn accept(listener: Listener, handler: Arc<dyn Handler>, stopping: Arc<AtomicBool>) {
    // A script can hold every active request until another arrives.
    // Grow to that concurrency, then reuse workers for subsequent sockets.
    // Only the acceptor owns the idle list, so stopping it wakes idle workers.
    type Socket = (u64, Connection);
    let idle = Arc::new(Mutex::new(Vec::<mpsc::Sender<Socket>>::new()));
    for id in 0.. {
        let connection = match &listener {
            Listener::Tcp(listener) => listener.accept().map(|(stream, _)| {
                // A response is written whole, so nothing is gained by
                // waiting to fill a segment.
                let _ = stream.set_nodelay(true);
                Connection::Tcp(stream)
            }),
            Listener::Unix(listener) => listener
                .accept()
                .map(|(stream, _)| Connection::Unix(stream)),
        };
        if stopping.load(Ordering::SeqCst) {
            return;
        }
        if let Ok(connection) = connection {
            if let Some(worker) = idle.lock().unwrap().pop() {
                let _ = worker.send((id, connection));
                continue;
            }
            let handler = handler.clone();
            let workers = Arc::downgrade(&idle);
            thread::spawn(move || {
                let mut socket = (id, connection);
                loop {
                    serve(socket.0, socket.1, handler.as_ref());
                    let (send, receive) = mpsc::channel();
                    if let Some(workers) = workers.upgrade() {
                        workers.lock().unwrap().push(send);
                    } else {
                        return;
                    }
                    let Ok(next) = receive.recv() else { return };
                    socket = next;
                }
            });
        }
    }
}

fn closes(headers: &[(String, String)]) -> bool {
    headers.iter().any(|(name, value)| {
        name.eq_ignore_ascii_case("connection")
            && value
                .split(',')
                .any(|token| token.trim().eq_ignore_ascii_case("close"))
    })
}

fn serve(id: u64, connection: Connection, handler: &dyn Handler) {
    let Ok(mut writer) = connection.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(connection);
    while let Ok(Some(request)) = read_request(id, &mut reader) {
        let closing = closes(&request.headers);
        let peer = Peer {
            connection: reader.get_ref(),
        };
        let (response, tracked) = match handler.handle(request, &peer) {
            Reply::Respond(response) => (response, None),
            Reply::Tracked { response, request } => (response, Some(request)),
            Reply::Drop => break,
        };
        if let Some(request) = tracked {
            handler.writing(request);
        }
        let sent = write_response(&mut writer, &response).is_ok();
        let incomplete = matches!(response.body, Body::Incomplete { .. });
        if sent && matches!(response.body, Body::Incomplete { silent: true, .. }) {
            // The client owns the idle deadline. Its close ends the wait.
            let _ = reader.read(&mut [0]);
        }
        if let Some(request) = tracked {
            handler.written(request, sent && !incomplete);
        }
        if !sent || closing || closes(&response.headers) || incomplete {
            break;
        }
    }
    writer.close();
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

fn read_line(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut line = Vec::new();
    if reader.read_until(b'\n', &mut line)? == 0 {
        return Ok(None);
    }
    while matches!(line.last(), Some(b'\n' | b'\r')) {
        line.pop();
    }
    String::from_utf8(line)
        .map(Some)
        .map_err(|_| invalid("a header line is not UTF-8"))
}

fn read_headers(reader: &mut impl BufRead) -> io::Result<Vec<(String, String)>> {
    let mut headers = Vec::new();
    loop {
        let line = read_line(reader)?.ok_or_else(|| invalid("the headers ended early"))?;
        if line.is_empty() {
            return Ok(headers);
        }
        let (name, value) = line
            .split_once(':')
            .ok_or_else(|| invalid("a header line has no colon"))?;
        headers.push((name.trim().to_owned(), value.trim().to_owned()));
    }
}

fn read_body(reader: &mut impl BufRead, headers: &[(String, String)]) -> io::Result<Vec<u8>> {
    let chunked = header(headers, "transfer-encoding")
        .is_some_and(|value| value.to_ascii_lowercase().contains("chunked"));
    if chunked {
        let mut body = Vec::new();
        loop {
            let line = read_line(reader)?.ok_or_else(|| invalid("a chunked body ended early"))?;
            let size = line.split(';').next().unwrap_or_default().trim();
            let size = usize::from_str_radix(size, 16)
                .map_err(|_| invalid("a chunk's size is not hexadecimal"))?;
            if body.len().saturating_add(size) > MAX_BODY_BYTES {
                return Err(invalid("the body is larger than the server reads"));
            }
            if size == 0 {
                // Trailers, if any, end with an empty line.
                while read_line(reader)?.is_some_and(|line| !line.is_empty()) {}
                return Ok(body);
            }
            let start = body.len();
            body.resize(start + size, 0);
            reader.read_exact(&mut body[start..])?;
            read_line(reader)?;
        }
    }
    let length = match header(headers, "content-length") {
        Some(value) => value
            .parse::<usize>()
            .map_err(|_| invalid("the content length is not a number"))?,
        None => 0,
    };
    if length > MAX_BODY_BYTES {
        return Err(invalid("the body is larger than the server reads"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(body)
}

fn read_request(connection: u64, reader: &mut impl BufRead) -> io::Result<Option<Request>> {
    let Some(line) = read_line(reader)? else {
        return Ok(None);
    };
    let mut words = line.split(' ');
    let (Some(method), Some(target)) = (words.next(), words.next()) else {
        return Err(invalid("the request line has no target"));
    };
    let headers = read_headers(reader)?;
    let body = read_body(reader, &headers)?;
    Ok(Some(Request {
        connection,
        method: method.to_owned(),
        target: target.to_owned(),
        headers,
        body,
    }))
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

fn write_response(writer: &mut impl Write, response: &Response) -> io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\n",
        response.status,
        reason(response.status)
    );
    let bodyless = matches!(response.status, 100..=199 | 204);
    for (name, value) in &response.headers {
        if bodyless
            && (name.eq_ignore_ascii_case("content-length")
                || name.eq_ignore_ascii_case("transfer-encoding"))
        {
            continue;
        }
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    if bodyless {
        head.push_str("\r\n");
        writer.write_all(head.as_bytes())?;
        return writer.flush();
    }
    match &response.body {
        Body::Whole(bytes) | Body::Incomplete { prefix: bytes, .. } => {
            let length =
                bytes.len() + usize::from(matches!(response.body, Body::Incomplete { .. }));
            head.push_str(&format!("content-length: {length}\r\n\r\n"));
            let mut message = head.into_bytes();
            message.extend_from_slice(bytes);
            writer.write_all(&message)?;
        }
        Body::Chunks(chunks) => {
            head.push_str("transfer-encoding: chunked\r\n\r\n");
            writer.write_all(head.as_bytes())?;
            let mut chunks = chunks.iter().filter(|chunk| !chunk.is_empty()).peekable();
            if chunks.peek().is_none() {
                writer.write_all(b"0\r\n\r\n")?;
            }
            while let Some(chunk) = chunks.next() {
                let mut message = format!("{:x}\r\n", chunk.len()).into_bytes();
                message.extend_from_slice(chunk);
                message.extend_from_slice(b"\r\n");
                // A stream reader can stop at the final event. Send the
                // HTTP terminator with it so the socket can be reused.
                if chunks.peek().is_none() {
                    message.extend_from_slice(b"0\r\n\r\n");
                }
                writer.write_all(&message)?;
                writer.flush()?;
            }
        }
    }
    writer.flush()
}

fn connect(address: &Address) -> io::Result<Connection> {
    Ok(match address {
        Address::Loopback(address) => Connection::Tcp(TcpStream::connect(address)?),
        Address::Unix(path) => Connection::Unix(UnixStream::connect(path)?),
    })
}

/// Sends one request to `address` on a connection of its own and returns the
/// response. The kit's tests use it to speak to the gateway and the endpoint
/// as a harness would.
pub fn send(
    address: &Address,
    method: &str,
    target: &str,
    headers: &[(&str, &str)],
    body: &[u8],
) -> io::Result<Response> {
    let connection = connect(address)?;
    // An endpoint supplied by a caller may hold a pending outcome for
    // the full minute the provider waits for one.
    let limit = Some(Duration::from_secs(65));
    match &connection {
        Connection::Tcp(stream) => {
            stream.set_read_timeout(limit)?;
            stream.set_write_timeout(limit)?;
        }
        Connection::Unix(stream) => {
            stream.set_read_timeout(limit)?;
            stream.set_write_timeout(limit)?;
        }
    }
    let host = match address {
        Address::Loopback(socket) => socket.to_string(),
        Address::Unix(_) => "localhost".into(),
    };
    let mut writer = connection.try_clone()?;
    let mut message =
        format!("{method} {target} HTTP/1.1\r\nhost: {host}\r\nconnection: close\r\n");
    for (name, value) in headers {
        message.push_str(&format!("{name}: {value}\r\n"));
    }
    message.push_str(&format!("content-length: {}\r\n\r\n", body.len()));
    let mut message = message.into_bytes();
    message.extend_from_slice(body);
    writer.write_all(&message)?;
    writer.flush()?;

    let mut reader = BufReader::new(connection);
    let line = read_line(&mut reader)?.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the connection closed with no response",
        )
    })?;
    let status = line
        .split(' ')
        .nth(1)
        .and_then(|status| status.parse::<u16>().ok())
        .ok_or_else(|| invalid("the status line has no status"))?;
    let headers = read_headers(&mut reader)?;
    let chunked = header(&headers, "transfer-encoding").is_some();
    let body = if matches!(status, 100..=199 | 204) {
        Vec::new()
    } else if chunked || header(&headers, "content-length").is_some() {
        read_body(&mut reader, &headers)?
    } else {
        read_close_delimited(&mut reader, MAX_BODY_BYTES)?
    };
    Ok(Response {
        status,
        headers,
        body: Body::Whole(body),
    })
}

/// Reads through EOF or the first byte beyond the body limit.
fn read_close_delimited(reader: impl Read, limit: usize) -> io::Result<Vec<u8>> {
    let mut body = Vec::new();
    reader.take((limit + 1) as u64).read_to_end(&mut body)?;
    if body.len() > limit {
        return Err(invalid("the response body is too large"));
    }
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn informational_and_no_content_responses_omit_content_length() {
        for status in [100, 103, 199, 204, 200] {
            let mut bytes = Vec::new();
            write_response(&mut bytes, &Response::empty(status)).unwrap();
            let mut reader = bytes.as_slice();
            read_line(&mut reader).unwrap();
            let headers = read_headers(&mut reader).unwrap();
            assert_eq!(
                header(&headers, "content-length"),
                (status == 200).then_some("0"),
                "{status}"
            );
        }
    }

    #[test]
    fn close_delimited_bodies_stop_at_the_first_excess_byte() {
        assert_eq!(read_close_delimited(&b"abcd"[..], 4).unwrap(), b"abcd");
        let mut reader = &b"abcdef"[..];
        let error = read_close_delimited(&mut reader, 4).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(reader, b"f");
    }

    fn echo() -> Arc<dyn Handler> {
        Arc::new(|request: Request| {
            if request.path() == "/drop" {
                return Reply::Drop;
            }
            let body = if request.path() == "/chunks" {
                Body::Chunks(vec![b"one ".to_vec(), Vec::new(), b"two".to_vec()])
            } else {
                Body::Whole(request.body.clone())
            };
            Reply::Respond(Response {
                status: 200,
                headers: vec![("x-method".into(), request.method.clone())],
                body,
            })
        })
    }

    #[test]
    fn a_loopback_server_returns_the_handlers_response() {
        let server = Server::start(Bind::Loopback, echo()).unwrap();
        let response = send(server.address(), "POST", "/echo?x=1", &[], b"hello").unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.header("X-Method"), Some("POST"));
        assert_eq!(response.bytes(), b"hello");
    }

    #[test]
    fn a_chunked_response_arrives_whole() {
        let server = Server::start(Bind::Loopback, echo()).unwrap();
        let response = send(server.address(), "GET", "/chunks", &[], b"").unwrap();
        assert_eq!(response.bytes(), b"one two");
    }

    #[test]
    fn a_dropped_request_closes_the_connection_with_no_response() {
        let server = Server::start(Bind::Loopback, echo()).unwrap();
        let error = send(server.address(), "GET", "/drop", &[], b"").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn a_unix_socket_serves_the_same_requests() {
        let directory = crate::temp::TempDir::new("http-unix").unwrap();
        let path = directory.path().join("s");
        let server = Server::start(Bind::Unix(path.clone()), echo()).unwrap();
        let response = send(server.address(), "PUT", "/echo", &[], b"over a socket").unwrap();
        assert_eq!(response.bytes(), b"over a socket");
        drop(server);
        assert!(!path.exists());
    }

    #[test]
    fn a_chunked_request_body_is_read_whole() {
        let server = Server::start(Bind::Loopback, echo()).unwrap();
        let Address::Loopback(address) = server.address() else {
            unreachable!()
        };
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .write_all(
                b"POST /echo HTTP/1.1\r\ntransfer-encoding: chunked\r\nconnection: close\r\n\r\n\
                  4\r\nabcd\r\n3\r\nefg\r\n0\r\n\r\n",
            )
            .unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        assert!(text.ends_with("\r\n\r\nabcdefg"), "{text}");
    }
}
