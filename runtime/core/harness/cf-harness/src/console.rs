//! The console's static files and the WebSocket of the control protocol
//! (RUN-6, RUN-12, RUN-22). Each page signs in with a socket entry.

use std::{
    convert::Infallible,
    net::Ipv4Addr,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use futures_util::{SinkExt, Stream, StreamExt};
use http_body_util::Full;
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header::{CONTENT_SECURITY_POLICY, CONTENT_TYPE, HOST, ORIGIN},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use tokio::{
    io::AsyncReadExt,
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::timeout,
};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Error, Message,
        handshake::server::create_response_with_body,
        protocol::{Role, WebSocketConfig},
    },
};

use crate::{
    connection::{self, Access, FIRST_LINE_BYTES, FIRST_LINE_WAIT, LINE_BYTES, Line},
    service::Service,
    socket::CONNECTIONS,
};

/// Serves the console on an ephemeral loopback port. Each connection
/// occupies one slot through the HTTP handshake and the entire follow.
pub(crate) async fn serve(listener: TcpListener, service: Arc<Service>, access: Access) {
    let Ok(address) = listener.local_addr() else {
        return;
    };
    let host = address.to_string();
    eprintln!("cf-harness: console http://{host}/");
    let mut tasks = JoinSet::new();
    loop {
        if tasks.len() == CONNECTIONS {
            tasks.join_next().await;
        }
        while tasks.try_join_next().is_some() {}
        let (stream, _) = match listener.accept().await {
            Ok(pair) => pair,
            Err(error) => {
                eprintln!("cf-harness: a console connection could not be accepted: {error}");
                tokio::time::sleep(crate::socket::ACCEPT_AGAIN).await;
                continue;
            }
        };
        tasks.spawn(client(
            stream,
            host.clone(),
            service.clone(),
            access.clone(),
        ));
    }
}

/// Binds only the loopback interface, regardless of the host's configuration.
pub(crate) async fn bind() -> Result<TcpListener, String> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .map_err(|error| format!("The console cannot listen on loopback: {error}."))
}

/// Only the page's own origin can open its WebSocket from a browser.
/// A non-browser control client may omit Origin. Both must present a secret.
fn route(request: Request<Incoming>, host: &str, upgrade: &AtomicBool) -> Response<Full<Bytes>> {
    let reject = |status| {
        let mut response = Response::new(Full::default());
        *response.status_mut() = status;
        response
    };
    let headers = request.headers();
    if headers.get(HOST).is_none_or(|value| value != host)
        || headers.get_all(HOST).iter().count() != 1
        || headers
            .get_all(ORIGIN)
            .iter()
            .any(|value| value != &format!("http://{host}"))
    {
        return reject(StatusCode::FORBIDDEN);
    }
    if request.method() != Method::GET {
        return reject(StatusCode::METHOD_NOT_ALLOWED);
    }
    let (mime, body) = match request.uri().path() {
        "/control" => {
            let Ok(response) = create_response_with_body(&request, Full::default) else {
                return reject(StatusCode::BAD_REQUEST);
            };
            upgrade.store(true, Ordering::Relaxed);
            return response;
        }
        "/" | "/index.html" => (
            "text/html; charset=utf-8",
            include_str!("../../../../harness-console/src/index.html"),
        ),
        "/console.css" => (
            "text/css",
            include_str!("../../../../harness-console/src/console.css"),
        ),
        "/console.js" => (
            "text/javascript",
            include_str!("../../../../harness-console/generated/console.js"),
        ),
        _ => return reject(StatusCode::NOT_FOUND),
    };
    Response::builder()
        .header(CONTENT_TYPE, mime)
        .header("cache-control", "no-store")
        .header("x-content-type-options", "nosniff")
        .header(CONTENT_SECURITY_POLICY, format!(
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src ws://{host}; frame-ancestors 'none'; form-action 'none'; base-uri 'none'"
        ))
        .body(Full::new(Bytes::from_static(body.as_bytes())))
        .expect("static headers and a loopback address")
}

/// Preserves any bytes Hyper read beyond the upgrade. Before admission,
/// bound the wire bytes too, so a fragmented message cannot allocate the
/// full allowance for an authenticated caller.
async fn client(stream: TcpStream, host: String, service: Arc<Service>, access: Access) {
    let upgrade = AtomicBool::new(false);
    let handler = service_fn(|request| {
        std::future::ready(Ok::<_, Infallible>(route(request, &host, &upgrade)))
    });
    let http = http1::Builder::new()
        .keep_alive(false)
        .max_buf_size(FIRST_LINE_BYTES)
        .serve_connection(TokioIo::new(stream), handler)
        .without_shutdown();
    let Ok(Ok(parts)) = timeout(FIRST_LINE_WAIT, http).await else {
        return;
    };
    if !upgrade.load(Ordering::Relaxed) {
        return;
    }
    let config = WebSocketConfig::default()
        .read_buffer_size(8192)
        .max_message_size(Some(LINE_BYTES.max(connection::FILE_BYTES)))
        .max_frame_size(Some(LINE_BYTES.max(connection::FILE_BYTES)));
    let (reader, writer) = parts.io.into_inner().into_split();
    let mut socket = WebSocketStream::from_partially_read(
        tokio::io::join(reader.take((2 * FIRST_LINE_BYTES) as u64), writer),
        parts.read_buf.to_vec(),
        Role::Server,
        Some(config),
    )
    .await;
    let Ok(first) = timeout(FIRST_LINE_WAIT, message(&mut socket, FIRST_LINE_BYTES)).await else {
        return;
    };
    socket.get_mut().reader_mut().set_limit(u64::MAX);
    let (mut sink, frames) = socket.split();
    let input = Frames {
        first: Some(first),
        frames,
    };
    connection::exchange(service, access, input, Text(&mut sink)).await;
    let _ = sink.close().await;
}

struct Frames<S> {
    first: Option<Line>,
    frames: S,
}

impl<S: Stream<Item = Result<Message, Error>> + Unpin> connection::Input for Frames<S> {
    async fn read(&mut self, bound: usize) -> std::io::Result<Line> {
        Ok(match self.first.take() {
            Some(first) => first,
            None => message(&mut self.frames, bound).await,
        })
    }

    /// A file's bytes are the next binary message, which holds exactly them.
    async fn payload(&mut self, bytes: usize) -> std::io::Result<Option<Vec<u8>>> {
        while let Some(Ok(frame)) = self.frames.next().await {
            match frame {
                Message::Binary(payload) if payload.len() == bytes => {
                    return Ok(Some(payload.into()));
                }
                Message::Ping(_) | Message::Pong(_) => continue,
                _ => break,
            }
        }
        Ok(None)
    }
}

struct Text<S>(S);

impl<S: futures_util::Sink<Message> + Unpin> connection::Output for Text<S> {
    async fn send(&mut self, bytes: Vec<u8>) -> bool {
        let Ok(text) = String::from_utf8(bytes) else {
            return false;
        };
        self.0.send(Message::text(text)).await.is_ok()
    }
}

/// Each text message is one request, even if its JSON spans several lines.
async fn message(
    frames: &mut (impl Stream<Item = Result<Message, Error>> + Unpin),
    bound: usize,
) -> Line {
    while let Some(Ok(frame)) = frames.next().await {
        match frame {
            Message::Text(text) if text.len() <= bound => {
                return Line::Read(text.bytes().collect());
            }
            Message::Text(_) => return Line::TooLong,
            Message::Ping(_) | Message::Pong(_) => continue,
            _ => break,
        }
    }
    Line::Ended
}
