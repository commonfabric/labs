//! A page of a server in a browser core, with the renderer that draws it.

use commonfabric_core_abi::{
    Core,
    session::{ClientKind, Control, CoreSupport, Open, TAB_LIST_CHANGES},
};
use commonfabric_core_client::random;
use commonfabric_core_compiler::isolated::{read_frame, write_frame};
use commonfabric_core_exec::client::Unpredicted;
use commonfabric_core_identity::SigningKey;
use commonfabric_core_protocol::{
    lifecycle::{PROTOCOL, open_proof},
    protocol::*,
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::Write,
    net::SocketAddr,
    process::{Child, Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpStream, time::timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

pub use commonfabric_core_protocol::protocol::Outcome;

pub type Result<T> = std::result::Result<T, String>;
type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

const LIMIT: Duration = Duration::from_secs(20);
const WINDOW: ViewWindow = ViewWindow {
    cursor: vec![],
    count: 65_536,
};

pub fn debug(error: impl std::fmt::Debug) -> String {
    format!("{error:?}")
}

pub fn now_ms() -> f64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.expect("a clock after 1970").as_millis() as f64
}

/// One element of the page. Its own text leaves out that of its children.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Element {
    /// The same for as long as the page keeps the element.
    pub number: u32,
    pub tag: String,
    pub text: String,
    pub own: String,
    pub attributes: BTreeMap<String, String>,
    pub properties: BTreeMap<String, Value>,
    pub value: Value,
    pub checked: bool,
    pub events: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct View {
    pub elements: Vec<Element>,
    pub refused: bool,
    pub wait: Option<Value>,
}

struct Renderer(Child);

impl Renderer {
    fn new() -> Result<Self> {
        let server = concat!(env!("CARGO_MANIFEST_DIR"), "/../server");
        Command::new("deno")
            .current_dir(server)
            .args(["run", "--frozen", "tests/support/renderer.ts"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map(Self)
            .map_err(debug)
    }

    fn request(&mut self, op: u8, bytes: &[u8]) -> Result<Vec<u8>> {
        let pipe = self.0.stdin.as_mut().expect("a pipe");
        pipe.write_all(&[op]).map_err(debug)?;
        write_frame(pipe, bytes).map_err(debug)?;
        self.read()
    }

    fn read(&mut self) -> Result<Vec<u8>> {
        let pipe = self.0.stdout.as_mut().expect("a pipe");
        read_frame(pipe).map_err(|e| format!("The renderer stopped: {e:?}"))
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

pub struct Page {
    socket: Socket,
    core: Core,
    renderer: Renderer,
    pub view: View,
    delivered: u64,
    request: u32,
}

/// What became of a press.
pub struct Answer {
    pub outcome: Outcome,
    /// The page with the answer.
    pub settled: View,
}

fn success(bytes: &[u8]) -> Result<&[u8]> {
    bytes
        .strip_prefix(b"CRAB\x01\0")
        .ok_or_else(|| format!("browser core: {}", String::from_utf8_lossy(bytes)))
}

/// The host inserts its clock directly after the header.
fn timed(mut frame: Vec<u8>) -> Vec<u8> {
    frame.splice(5..5, now_ms().to_le_bytes());
    frame
}

async fn open_session(addr: SocketAddr, key: &SigningKey, kind: ClientKind) -> Result<Socket> {
    let mut request = format!("ws://{addr}/ws")
        .into_client_request()
        .map_err(debug)?;
    let protocol = PROTOCOL.parse().map_err(debug)?;
    request
        .headers_mut()
        .insert("sec-websocket-protocol", protocol);
    let (mut socket, _) = connect_async(request).await.map_err(debug)?;
    let challenge = read(&mut socket).await?;
    let Some(Control::Challenge {
        nonce, identity, ..
    }) = Control::decode(&challenge)
    else {
        return Err("expected a challenge".into());
    };
    let open = Control::Open(Open {
        kind,
        understands: ["base", "list-reason", TAB_LIST_CHANGES]
            .map(String::from)
            .into(),
        requires: vec![],
        client_nonce: random().map_err(debug)?,
        keys: vec![],
        signing_key: key.public_key().to_vec(),
        signature: open_proof(key, &nonce, &identity, &addr.to_string()).map_err(debug)?,
        chain: vec![],
        scope: None,
        client: None,
    });
    let open = open.encode().ok_or("invalid open")?;
    socket
        .send(Message::Binary(open.into()))
        .await
        .map_err(debug)?;
    match Control::decode(&read(&mut socket).await?) {
        Some(Control::Welcome { .. }) => Ok(socket),
        _ => Err("login refused".into()),
    }
}

async fn read(socket: &mut Socket) -> Result<Vec<u8>> {
    loop {
        let message = timeout(LIMIT, socket.next()).await;
        let message = message.map_err(|_| "no message from the server")?;
        match message.ok_or("disconnected")?.map_err(debug)? {
            Message::Binary(bytes) => return Ok(bytes.into()),
            Message::Ping(_) | Message::Pong(_) => {}
            other => return Err(format!("unexpected message {other:?}")),
        }
    }
}

/// A session of a program that has no page.
pub struct Caller(Socket);

impl Caller {
    pub async fn open(addr: SocketAddr, key: &SigningKey) -> Result<Self> {
        open_session(addr, key, ClientKind::Row).await.map(Self)
    }

    /// Calls a verb and returns the outcome.
    pub async fn call(&mut self, event: Vec<u8>) -> Result<Outcome> {
        let id = event_id(&event)?;
        let message = Message::Binary(event.into());
        self.0.send(message).await.map_err(debug)?;
        loop {
            let message = decode(&read(&mut self.0).await?)?;
            let ServerMessage::Frame(frame) = message else {
                return Err(format!("unexpected {message:?}"));
            };
            let mut outcomes = frame.outcomes.into_iter();
            if let Some(own) = outcomes.find(|it| it.client_event_id == id) {
                return Ok(own.kind);
            }
        }
    }
}

fn event_id(event: &[u8]) -> Result<Vec<u8>> {
    match ClientMessage::decode(event).map_err(debug)? {
        ClientMessage::Event(event) => Ok(event.client_event_id),
        _ => Err("expected an event".into()),
    }
}

fn decode(bytes: &[u8]) -> Result<ServerMessage> {
    ServerMessage::decode(bytes).map_err(|e| match Control::decode(bytes) {
        Some(control) => format!("unexpected {control:?}"),
        None => debug(e),
    })
}

impl Page {
    pub async fn open(
        addr: SocketAddr,
        key: &SigningKey,
        space: [u8; 32],
        (instance, view): ([u8; 32], u32),
    ) -> Result<Self> {
        let engine = ClientKind::Engine(CoreSupport {
            formats: vec![1],
            profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
        });
        let mut page = Self {
            socket: open_session(addr, key, engine).await?,
            core: Core::default(),
            renderer: Renderer::new()?,
            view: View::default(),
            delivered: 0,
            request: 1,
        };
        let subscribe = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: space.to_vec(),
            instance: instance.to_vec(),
            view,
            parameters: vec![],
            window: WINDOW,
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        });
        for _ in 0..100 {
            page.send(&subscribe).await?;
            match page.message().await? {
                message @ ServerMessage::First(_) => {
                    page.deliver(&message)?;
                    return Ok(page);
                }
                ServerMessage::Refusal(RefusalMessage {
                    reason: Refusal::Busy { retry_after_ms },
                    ..
                }) => tokio::time::sleep(Duration::from_millis(retry_after_ms.into())).await,
                other => return Err(format!("page refused: {other:?}")),
            }
        }
        Err("the server stays busy".into())
    }

    async fn send(&mut self, message: &ClientMessage) -> Result<()> {
        self.send_bytes(message.encode().map_err(debug)?).await
    }

    async fn send_bytes(&mut self, bytes: Vec<u8>) -> Result<()> {
        let message = Message::Binary(bytes.into());
        self.socket.send(message).await.map_err(debug)
    }

    async fn message(&mut self) -> Result<ServerMessage> {
        decode(&read(&mut self.socket).await?)
    }

    fn paint(&mut self, op: u8, reply: &[u8]) -> Result<Option<Vec<u8>>> {
        let view = self.renderer.request(op, success(reply)?)?;
        self.view = serde_json::from_slice(&view).map_err(debug)?;
        let event = self.renderer.read()?;
        Ok((!event.is_empty()).then_some(event))
    }

    fn deliver(&mut self, message: &ServerMessage) -> Result<()> {
        self.delivered += 1;
        let mut bytes = message.encode().map_err(debug)?;
        // The host marks the first page of a new connection.
        if matches!(message, ServerMessage::First(_)) {
            bytes[5] |= 1 << 4;
        }
        bytes[10..18].copy_from_slice(&self.delivered.to_le_bytes());
        success(&self.core.deliver(&bytes))?;
        let batch = self.core.tick(&timed(b"CRAB\x01".to_vec()));
        self.paint(b'T', &batch)?;
        Ok(())
    }

    /// Dispatches an event on an element and returns the message that the page
    /// sends for it. `view` then has the page before the answer.
    pub fn dispatch(
        &mut self,
        index: usize,
        event: &str,
        value: Option<&Value>,
        detail: Value,
    ) -> Result<Option<Vec<u8>>> {
        let mut request = json!({"index": index, "event": event, "detail": detail});
        if let Some(value) = value {
            request["value"] = value.clone();
        }
        let request = serde_json::to_vec(&request).map_err(debug)?;
        let gesture = self.renderer.request(b'G', &request)?;
        let reply = self.core.submit(&timed(gesture));
        self.paint(b'S', &reply)
    }

    /// Why the browser did not compute the last press.
    pub fn unpredicted(&self) -> Option<&Unpredicted> {
        self.core.unpredicted()
    }

    /// Sends an event and delivers everything up to its answer.
    pub async fn settle(&mut self, event: Vec<u8>) -> Result<Answer> {
        let id = event_id(&event)?;
        self.send_bytes(event).await?;
        loop {
            let message = self.message().await?;
            let ServerMessage::Frame(frame) = &message else {
                return Err(format!("unexpected {message:?}"));
            };
            self.deliver(&message)?;
            let mut outcomes = frame.outcomes.iter();
            if let Some(own) = outcomes.find(|it| it.client_event_id == id) {
                return Ok(Answer {
                    outcome: own.kind.clone(),
                    settled: self.view.clone(),
                });
            }
        }
    }

    /// Delivers what the server has sent so far. The answer to a request for
    /// the window that the page has already marks the end.
    pub async fn sync(&mut self) -> Result<()> {
        self.request += 1;
        let request = self.request;
        self.send(&ClientMessage::Window(WindowMessage {
            sub_id: 1,
            request_id: request,
            window: WINDOW,
        }))
        .await?;
        loop {
            let message = self.message().await?;
            let ServerMessage::Frame(frame) = &message else {
                return Err(format!("unexpected {message:?}"));
            };
            self.deliver(&message)?;
            if frame.deltas.iter().any(|d| d.request_id == Some(request)) {
                return Ok(());
            }
        }
    }
}
