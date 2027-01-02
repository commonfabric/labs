//! A page of a server in a browser core, with the renderer that draws it.

use super::review::ReviewedPress;
use commonfabric_core_abi::{
    Core,
    session::{
        COMPUTED_FILES, COMPUTED_LINKS, COMPUTED_VIEWS, ClientKind, Control, CoreSupport,
        LOOKED_UP_VALUES, Open, TAB_LIST_CHANGES,
    },
};
use commonfabric_core_client::{Entity, at, parse_lenient, random};
use commonfabric_core_compiler::isolated::{read_frame, write_frame};
use commonfabric_core_exec::client::Unpredicted;
use commonfabric_core_identity::SigningKey;
use commonfabric_core_protocol::{
    lifecycle::{PROTOCOL, open_proof},
    protocol::*,
    resolve::{Resolve, ResolvedMessage},
};
use commonfabric_core_store::schema::outcome::{Disposition, Minted};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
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

/// Many servers and pages run at the same time and wait for one disk.
const LIMIT: Duration = Duration::from_secs(60);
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
        let renderer = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../server/tests/support/renderer.ts"
        );
        Command::new("deno")
            .args(["run", "--frozen", renderer])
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
    addr: SocketAddr,
    socket: Socket,
    core: Core,
    renderer: Renderer,
    pub view: View,
    /// Where the page stands. It is absent until the server has sent the page.
    positions: Option<Positions>,
    delivered: u64,
    request: u32,
}

/// The server's answer to an event.
pub struct Reply {
    pub outcome: Outcome,
    /// What the event created.
    pub minted: Vec<Minted>,
}

impl Reply {
    /// Finds the answer to the event `id` in a frame.
    fn find(frame: &FrameMessage, id: &[u8]) -> Option<Self> {
        let own = |it: &&EventOutcome| it.client_event_id == id;
        let outcome = frame.outcomes.iter().find(own)?.kind.clone();
        let minted = match &frame.replies.iter().find(own)?.kind {
            Outcome::Receipt(receipt) => match &receipt.disposition {
                Disposition::Committed { minted, .. } => minted.clone(),
                _ => vec![],
            },
            _ => vec![],
        };
        Some(Self { outcome, minted })
    }
}

/// What became of a press.
pub struct Answer {
    pub reply: Reply,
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
        understands: [
            "base",
            "called-values",
            "list-reason",
            TAB_LIST_CHANGES,
            COMPUTED_VIEWS,
            COMPUTED_LINKS,
            LOOKED_UP_VALUES,
            COMPUTED_FILES,
        ]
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
pub struct Caller {
    addr: SocketAddr,
    socket: Socket,
}

impl Caller {
    pub async fn open(addr: SocketAddr, key: &SigningKey) -> Result<Self> {
        let socket = open_session(addr, key, ClientKind::Row).await?;
        Ok(Self { addr, socket })
    }

    /// Calls a verb and returns the answer. `names` has the rows and instances
    /// that the call names.
    pub async fn call(
        &mut self,
        event: Vec<u8>,
        space: &str,
        names: &BTreeSet<[u8; 32]>,
    ) -> Result<Reply> {
        look_up(&mut self.socket, self.addr, space, names).await?;
        let id = event_id(&event)?;
        let message = Message::Binary(event.into());
        self.socket.send(message).await.map_err(debug)?;
        loop {
            let message = receive(&mut self.socket).await?;
            let ServerMessage::Frame(frame) = message else {
                return Err(format!("unexpected {message:?}"));
            };
            if let Some(reply) = Reply::find(&frame, &id) {
                return Ok(reply);
            }
        }
    }
}

/// Asks for rows and instances by address. An event of a session may only name
/// what the server has sent to the session.
async fn look_up(
    socket: &mut Socket,
    addr: SocketAddr,
    space: &str,
    names: &BTreeSet<[u8; 32]>,
) -> Result<()> {
    let space = parse_lenient(&format!("cf://{addr}/{space}"), None).map_err(debug)?;
    for (request_id, id) in (1..).zip(names) {
        let address = at(&space, Entity::Row(*id), vec![]).map_err(debug)?;
        let address = address.to_string();
        let request = Resolve {
            request_id,
            address,
        };
        let request = request.encode().ok_or("invalid request")?;
        let message = Message::Binary(request.into());
        socket.send(message).await.map_err(debug)?;
    }
    Ok(())
}

/// The next message that is not the answer to [`look_up`].
async fn receive(socket: &mut Socket) -> Result<ServerMessage> {
    loop {
        let bytes = read(socket).await?;
        if ResolvedMessage::decode(&bytes).is_none() {
            return decode(&bytes);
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
            addr,
            socket: open_session(addr, key, engine).await?,
            core: Core::default(),
            renderer: Renderer::new()?,
            view: View::default(),
            positions: None,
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
        // The host says that the server offers `called-values`.
        let offer = b"CRAB\x01\x48\x05\0\0\0\x01\0\0\0\0";
        success(&page.core.deliver(offer))?;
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
        receive(&mut self.socket).await
    }

    fn paint(&mut self, op: u8, reply: &[u8]) -> Result<Option<Vec<u8>>> {
        let view = self.renderer.request(op, success(reply)?)?;
        self.view = serde_json::from_slice(&view).map_err(debug)?;
        let event = self.renderer.read()?;
        Ok((!event.is_empty()).then_some(event))
    }

    fn deliver(&mut self, message: &ServerMessage) -> Result<()> {
        self.delivered += 1;
        match message {
            ServerMessage::First(first) => self.positions = Some(first.positions),
            ServerMessage::Frame(frame) => {
                if let Some(delta) = frame.deltas.last() {
                    self.positions = Some(delta.positions);
                }
            }
            _ => {}
        }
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
    /// sends for it. `view` then has the page before the answer. `key` signs
    /// the press of a reviewed control.
    pub async fn dispatch(
        &mut self,
        index: usize,
        events: &[&str],
        value: Option<&Value>,
        detail: Value,
        key: &SigningKey,
    ) -> Result<Option<Vec<u8>>> {
        let mut request = json!({"index": index, "event": events, "detail": detail});
        if let Some(value) = value {
            request["value"] = value.clone();
        }
        let request = serde_json::to_vec(&request).map_err(debug)?;
        let gesture = self.renderer.request(b'G', &request)?;
        if gesture.is_empty() {
            return Ok(None);
        }
        let positions = self.positions;
        let reply = self.core.submit(&timed(gesture));
        let Some(event) = self.paint(b'S', &reply)? else {
            return Ok(None);
        };
        let review = self.renderer.request(b'R', &[])?;
        match serde_json::from_slice::<Option<Value>>(&review).map_err(debug)? {
            Some(review) if self.view.wait.is_none() => {
                let positions = positions.ok_or("no page")?;
                self.sign(event, review, positions, key).await.map(Some)
            }
            _ => Ok(Some(event)),
        }
    }

    /// Adds the evidence for the press of a reviewed control.
    async fn sign(
        &mut self,
        event: Vec<u8>,
        review: Value,
        positions: Positions,
        key: &SigningKey,
    ) -> Result<Vec<u8>> {
        let ClientMessage::Event(mut event) = ClientMessage::decode(&event).map_err(debug)? else {
            return Err("expected an event".into());
        };
        let signed = review["inputs"].as_object().ok_or("no inputs")?.iter();
        let signed = signed.map(|(name, value)| match value {
            Value::String(text) => (name.clone(), json!(text)),
            value => (name.clone(), json!(value.to_string())),
        });
        let signed = Value::Object(signed.collect());
        let press = ReviewedPress::new(&event, review, positions);
        self.send_bytes(press.request(&event)).await?;
        let nonce = loop {
            let bytes = read(&mut self.socket).await?;
            match ReviewedPress::nonce(&bytes) {
                Some(nonce) => break nonce,
                None => self.deliver(&decode(&bytes)?)?,
            }
        };
        event.evidence = Some(press.sign(key, nonce, signed));
        ClientMessage::Event(event).encode().map_err(debug)
    }

    /// Why the browser did not compute the last press.
    pub fn unpredicted(&self) -> Option<Unpredicted> {
        self.core.unpredicted()
    }

    /// Asks for the rows and instances that a call names.
    pub async fn look_up(&mut self, space: &str, names: &BTreeSet<[u8; 32]>) -> Result<()> {
        look_up(&mut self.socket, self.addr, space, names).await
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
            if let Some(reply) = Reply::find(frame, &id) {
                return Ok(Answer {
                    reply,
                    settled: self.view.clone(),
                });
            }
        }
    }

    /// Delivers what the server has sent so far. The answer to a request for
    /// the window that the page has already marks the end. Returns whether the
    /// person can still open the page.
    pub async fn sync(&mut self) -> Result<bool> {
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
            let frame = match &message {
                ServerMessage::Frame(frame) => frame,
                ServerMessage::Refusal(RefusalMessage {
                    reason: Refusal::NotFound,
                    ..
                }) => return Ok(false),
                other => return Err(format!("unexpected {other:?}")),
            };
            self.deliver(&message)?;
            if frame.deltas.iter().any(|d| d.request_id == Some(request)) {
                return Ok(true);
            }
        }
    }
}
