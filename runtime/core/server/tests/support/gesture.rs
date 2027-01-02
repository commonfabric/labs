//! Headless gestures through the native browser ABI and loopback server.
//!
//! Install a compiled bundle, then call `fire` with a viewer index and a DOM
//! selector. Each viewer owns a socket, a Core (including its BrowserCore) and
//! a Deno process running the row-client codec and renderer over a test DOM.
//! Only the renderer supplies the gesture bytes. No test needs a verb ID.
//!
//! `app.fire(0, click("Save").nth(1)).await` clicks the second Save button.
//! `app.fire(1, on("cf-input", "cf-input", json!({"value": "tea"}))).await`
//! delivers component detail. Omit `nth` to require a unique match.

use super::{bundle, installed, socket::*};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    net::SocketAddr,
    process::{Child, Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::{Core, session::Control};
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, PlanLock, compile_in_process,
    isolated::{read_frame, write_frame},
};
use commonfabric_core_ir::plan::{ExecutablePlan, InputId, PlanHash};
use commonfabric_core_protocol::{statement::Provenance, wire::Reader};
use commonfabric_core_server::{HostResult, protocol::*};
use commonfabric_core_store::{
    binding::{Row, Store},
    members::{Role, Subject},
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::tungstenite::Message;

pub(super) const SPACE: u8 = 7;

/// The inputs of a compiled pattern that a fixture binds to stored fields.
pub fn stored_inputs(compiled: &CompiledPlan, plan: &ExecutablePlan) -> Vec<[u32; 3]> {
    let mut inputs = bundle::singleton_inputs(&compiled.updated_lock);
    // A wish finds its value in another place. A stored one would hide it.
    let wishes = inputs
        .iter()
        .filter(|[id, ..]| {
            let input = plan.inputs.get(&InputId(*id));
            input.is_some_and(|input| input.wish.is_some())
        })
        .map(|&[_, relation, field]| (relation, field))
        .collect::<Vec<_>>();
    inputs.retain(|&[_, relation, field]| !wishes.contains(&(relation, field)));
    inputs
}

/// Compiles an inline entry. Multi-file tests can pass their own CompiledPlan to install.
pub fn compile(source: &str) -> CompiledPlan {
    compile_modules([("main.tsx".into(), source.into())].into())
}

pub fn compile_modules(modules: BTreeMap<String, String>) -> CompiledPlan {
    compile_locked(modules, None)
}

fn compile_locked(modules: BTreeMap<String, String>, lock: Option<PlanLock>) -> CompiledPlan {
    let lock_mode = match lock {
        Some(_) => LockMode::Update,
        None => LockMode::Init,
    };
    match compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules,
        lock,
        edits: Default::default(),
        lock_mode,
        limits: Default::default(),
    }) {
        CompileResponse::Analyzed {
            executable: Some(plan),
            ..
        } => *plan,
        CompileResponse::Rejected(errors) => panic!("{errors:?}"),
        _ => panic!("Expected a compiled pattern"),
    }
}

/// A rendered element with its descendant text, attributes and live editor value.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub struct Element {
    tag: String,
    pub text: String,
    pub attributes: BTreeMap<String, String>,
    pub value: String,

    /// The row that a `cf-drag-source` holds.
    #[serde(default)]
    pub cell: Value,

    events: Vec<String>,
}

/// Whether the bytes of a message contain a text.
pub fn carries(message: &ServerMessage, text: &str) -> bool {
    holds(&message.encode().unwrap(), text)
}

/// A snapshot in DOM order, including any refusal in this render batch.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct View {
    elements: Vec<Element>,

    /// The title that the page gives to the shell.
    #[serde(default)]
    pub title: Option<String>,

    pub refused: bool,
    replaced: bool,
    wait: Option<Wait>,
    /// The page does not know what a saved event changed in it (CLIENT-144).
    pub unreturned: bool,
}

impl View {
    pub fn all<'a>(&'a self, tag: &str) -> impl Iterator<Item = &'a Element> {
        self.elements.iter().filter(move |e| e.tag == tag)
    }

    pub fn one(&self, tag: &str) -> &Element {
        let mut matches = self.all(tag);
        let first = matches
            .next()
            .unwrap_or_else(|| panic!("Missing <{tag}> in {self:?}"));
        assert!(matches.next().is_none(), "Ambiguous <{tag}>");
        first
    }
}

/// Selects a mounted listener by tag, event, optional exact text and zero-based occurrence.
pub struct Gesture<'a> {
    tag: &'a str,
    event: &'a str,
    text: Option<&'a str>,
    index: Option<usize>,
    detail: Value,
}

/// Dispatch a DOM event with the supplied CustomEvent detail.
pub fn on<'a>(tag: &'a str, event: &'a str, detail: Value) -> Gesture<'a> {
    Gesture {
        tag,
        event,
        text: None,
        index: None,
        detail,
    }
}

/// Select a button by its full rendered text.
pub fn click(text: &str) -> Gesture<'_> {
    on("button", "click", Value::Null).text(text)
}

impl<'a> Gesture<'a> {
    pub fn text(mut self, text: &'a str) -> Self {
        self.text = Some(text);
        self
    }

    pub fn nth(mut self, index: usize) -> Self {
        self.index = Some(index);
        self
    }

    fn select(&self, view: &View) -> Vec<u8> {
        let mut matches = view.elements.iter().enumerate().filter(|(_, el)| {
            el.tag == self.tag
                && self.text.is_none_or(|s| el.text == s)
                && el.events.iter().any(|e| e == self.event)
        });
        let (index, _) = matches.nth(self.index.unwrap_or(0)).unwrap_or_else(|| {
            panic!(
                "No {} on <{}> {:?} in {view:?}",
                self.event, self.tag, self.text
            )
        });
        assert!(
            self.index.is_some() || matches.next().is_none(),
            "Ambiguous gesture"
        );
        serde_json::to_vec(&json!({"index":index,"event":self.event,"detail":self.detail})).unwrap()
    }
}

/// A gesture of a viewer that the core does not have yet.
pub struct Made {
    actor: usize,
    request: Vec<u8>,
    page: u32,
}

/// Immediate DOM and outbound message before any network round trip.
pub struct Submission {
    actor: usize,
    pub predicted: View,
    pub event: Option<EventMessage>,
    /// The gesture of a press that waits for the answer to an earlier one.
    waits: Option<Vec<u8>>,
}

impl Submission {
    /// Whether the core keeps the press until `earlier` has its answer.
    #[allow(dead_code)]
    pub fn waits_for(&self, earlier: &Submission) -> bool {
        let id = &earlier.event.as_ref().unwrap().client_event_id;
        let id: String = id.iter().map(|byte| format!("{byte:02x}")).collect();
        let wait = self.predicted.wait.as_ref();
        wait.is_some_and(|wait| wait.earlier.contains(&id))
    }
}

/// What the core tells the host about such a press.
#[derive(Clone, Debug, Deserialize)]
struct Wait {
    number: u32,
    repeats: bool,
    earlier: Vec<String>,
}

/// The actor's submission and correlated server outcome. Local gestures have no outcome.
pub struct Delivery {
    pub submission: Submission,
    pub outcome: Option<Outcome>,
    pub broadcasts: usize,
    /// The event as the page sent it again, because the server lacked a value.
    pub restated: Option<EventMessage>,
    /// What the server sent to the actor's page with the outcome.
    #[allow(dead_code)]
    pub answer: Option<FrameMessage>,
}

/// A request of a page for files.
#[derive(Deserialize)]
struct FileRequest {
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl FileRequest {
    /// Returns the status of the server's answer, and the answer for the page.
    async fn send(&self, addr: SocketAddr) -> (u16, Value) {
        let mut headers = format!("Content-Length: {}\r\n", self.body.len());
        for (name, value) in &self.headers {
            headers.push_str(&format!("{name}: {value}\r\n"));
        }
        let answer = request_with(addr, "POST", &self.path, &headers, &self.body).await;
        let (status, headers, body) = answer;
        let mut lines = headers.lines().filter_map(|line| line.split_once(": "));
        let media_type = lines.find(|(name, _)| name.eq_ignore_ascii_case("content-type"));
        let media_type = media_type.map_or("", |(_, value)| value);
        (
            status,
            json!({ "status": status, "mediaType": media_type, "body": body }),
        )
    }
}

struct Renderer(Child);

impl Renderer {
    fn new() -> Self {
        Self(
            Command::new("deno")
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .args(["run", "--frozen", "tests/support/renderer.ts"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("Deno is required for the row renderer"),
        )
    }

    fn request(&mut self, op: u8, bytes: &[u8]) -> Vec<u8> {
        let pipe = self.0.stdin.as_mut().unwrap();
        pipe.write_all(&[op]).unwrap();
        write_frame(pipe, bytes).unwrap();
        self.read()
    }

    fn read(&mut self) -> Vec<u8> {
        read_frame(self.0.stdout.as_mut().unwrap()).expect("Renderer exited")
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        drop(self.0.stdin.take());
        let _ = self.0.wait();
    }
}

/// The page of one person in one tab.
pub struct Viewer {
    signer: u8,
    /// Delegations with which the signer acts for another person.
    chain: Vec<Vec<u8>>,
    socket: Socket,
    connected: bool,
    core: Core,
    renderer: Renderer,
    view: View,
    // Counts the changes of what the page's elements stand for.
    paint_count: u32,
    // The host keeps each paint until its last queued gesture reaches the core.
    queued: Vec<u32>,
    request: u32,
    subscription: u32,
    positions: Positions,
    /// The plans that the core returned for the last baseline.
    held: Vec<[u8; 32]>,
    // The core numbers its deliveries across sessions.
    delivered: u64,
    /// What the server sent since the page opened.
    received: Vec<u8>,
    /// What the core told the renderer since `commands_hold` last asked.
    commands: Vec<u8>,
    /// The space and the view of a page of `visit` that opened again.
    page: Option<([u8; 32], u32)>,
    /// The instance and the view of a page of `watch_provider`.
    provided: Option<([u8; 32], u32)>,
    /// An event that the page wants to send again with its values.
    restated: Option<EventMessage>,
}

/// Whether `bytes` contain `text` in the encoding of rows and commands.
fn holds(bytes: &[u8], text: &str) -> bool {
    times(bytes, text) > 0
}

/// How often `bytes` contain `text` in the encoding of rows and commands.
pub fn times(bytes: &[u8], text: &str) -> usize {
    let text: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let parts = bytes.windows(text.len());
    parts.filter(|part| *part == text).count()
}

fn success(bytes: &[u8]) -> &[u8] {
    bytes
        .strip_prefix(b"CRAB\x01\0")
        .unwrap_or_else(|| panic!("Browser core error {bytes:?}"))
}

/// The bridge inserts the wall clock immediately after the CRAB header.
fn timed(mut frame: Vec<u8>) -> Vec<u8> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as f64;
    frame.splice(5..5, now.to_le_bytes());
    frame
}

impl Viewer {
    async fn open(addr: SocketAddr, hash: PlanHash, view: u32, signer: u8) -> Self {
        let (socket, first) = connect_view(addr, SPACE, hash, signer, false, view).await;
        Self::start(socket, first, signer)
    }

    /// Opens a view of an instance that is not the main page of the space.
    async fn provided(socket: Socket, page: ([u8; 32], u32), signer: u8) -> Self {
        let space = key(SPACE).did().digest().to_vec();
        let (socket, first) = subscription(socket, space, page.0.to_vec(), false, page.1).await;
        let mut viewer = Self::start(socket, first, signer);
        viewer.provided = Some(page);
        viewer
    }

    fn start(socket: Socket, first: FirstMessage, signer: u8) -> Self {
        let mut viewer = Self {
            signer,
            chain: vec![],
            socket,
            connected: true,
            core: Core::default(),
            renderer: Renderer::new(),
            view: View::default(),
            paint_count: 0,
            queued: vec![],
            request: first.request_id,
            subscription: first.sub_id,
            positions: first.positions,
            held: vec![],
            delivered: 0,
            received: vec![],
            commands: vec![],
            page: None,
            provided: None,
            restated: None,
        };
        viewer.identify();
        viewer.offer_event_values(3);
        viewer.deliver(&ServerMessage::First(first), 0);
        viewer
    }

    /// Gives the page what it needs to ask for files in this session.
    fn identify(&mut self) {
        let Socket {
            token,
            space,
            instance,
            ..
        } = &self.socket;
        let session = json!({
            "token": hex(token), "space": hex(space), "instance": hex(instance),
        });
        let session = serde_json::to_vec(&session).unwrap();
        assert!(self.renderer.request(b'I', &session).is_empty());
    }

    /// Says to the core whether the server offers `called-values` (1), and also
    /// `unanswered-events` (3), as the host of a page does.
    fn offer_event_values(&mut self, offered: u8) {
        let mut control = b"CRAB\x01\x48\x05\0\0\0".to_vec();
        control.extend([offered, 0, 0, 0, 0]);
        assert!(success(&self.core.deliver(&control)).is_empty());
    }

    fn paint(&mut self, op: u8, reply: Vec<u8>) -> Option<EventMessage> {
        self.commands.extend(&reply);
        self.view = serde_json::from_slice(&self.renderer.request(op, success(&reply))).unwrap();
        self.paint_count += u32::from(self.view.replaced);
        let bytes = self.renderer.read();
        if bytes.is_empty() {
            return None;
        }
        let ClientMessage::Event(event) = ClientMessage::decode(&bytes).unwrap() else {
            panic!("Expected a browser event")
        };
        Some(event)
    }

    /// Hands a message to the core with its delivery number, which counts
    /// neither a nonce nor a new session. `mode` is the tag's high nibble.
    fn deliver(&mut self, message: &ServerMessage, mode: u8) {
        self.delivered += 1;
        let mut bytes = message.encode().unwrap();
        self.received.extend(&bytes);
        bytes[5] |= mode << 4;
        bytes[10..18].copy_from_slice(&self.delivered.to_le_bytes());
        if mode == 6 {
            let ServerMessage::Frame(frame) = message else {
                panic!("Expected an answer")
            };
            let count = frame.outcomes.len();
            let length = u32::try_from(bytes.len() - 10 + 4 + count).unwrap();
            bytes[6..10].copy_from_slice(&length.to_le_bytes());
            let mut flags = (count as u32).to_le_bytes().to_vec();
            flags.resize(4 + count, 1);
            bytes.splice(18..18, flags);
        }
        let reply = self.core.deliver(&bytes);
        // The delivery number, a count, and the hashes.
        let (count, hashes) = success(&reply)[8..].split_first_chunk().unwrap();
        if matches!(message, ServerMessage::First(_)) {
            let count = u32::from_le_bytes(*count) as usize;
            self.held = hashes.as_chunks::<32>().0[..count].to_vec();
        }
        let oldest = self
            .queued
            .iter()
            .min()
            .copied()
            .unwrap_or(self.paint_count);
        let mut request = timed(b"CRAB\x01".to_vec());
        request.extend((self.paint_count - oldest).to_le_bytes());
        let batch = self.core.tick(&request);
        if let Some(event) = self.paint(b'T', batch) {
            assert!(self.restated.replace(event).is_none());
        }
    }

    /// Returns the values that the core gives for the control `request`.
    fn tab_values(&mut self, request: &[u8]) -> Option<(Vec<u8>, ReadOptions)> {
        let reply = self.core.deliver(request);
        match success(&reply) {
            [] => None,
            // The first blob holds the values. The second states their origin.
            edits => {
                let mut read = Reader::payload(edits);
                assert_eq!(read.u32().unwrap(), 1);
                assert_eq!(read.u32().unwrap(), self.subscription);
                let length = read.u32().unwrap() as usize;
                let values = read.take(length).unwrap().to_vec();
                let length = read.u32().unwrap() as usize;
                let origin = Provenance::decode(read.take(length).unwrap()).unwrap();
                read.finish().unwrap();
                let options = ReadOptions {
                    provenance: (!values.is_empty()).then_some(origin),
                    ..Default::default()
                };
                Some((values, options))
            }
        }
    }

    async fn send(&mut self, message: ClientMessage) {
        self.socket
            .send(Message::Binary(message.encode().unwrap().into()))
            .await
            .unwrap();
    }

    /// Sends an event and paints up to its answer.
    async fn answer_to(&mut self, event: &EventMessage) -> (Outcome, FrameMessage) {
        self.send(ClientMessage::Event(event.clone())).await;
        self.answer(event).await
    }

    /// Paints up to the answer to an event that was sent.
    async fn answer(&mut self, event: &EventMessage) -> (Outcome, FrameMessage) {
        // Changes of other people can come before the answer.
        let frame = loop {
            let frame = self.frame().await;
            if !frame.outcomes.is_empty() {
                break frame;
            }
        };
        let [receipt] = frame.outcomes.as_slice() else {
            panic!("Expected one settlement, got {:?}", frame.outcomes)
        };
        assert_eq!(
            receipt.client_event_id, event.client_event_id,
            "{receipt:?}"
        );
        (receipt.kind.clone(), frame)
    }

    async fn frame(&mut self) -> FrameMessage {
        let message = self.message().await;
        self.paint_frame(message)
    }

    async fn message(&mut self) -> ServerMessage {
        timeout(LIMIT, receive(&mut self.socket))
            .await
            .unwrap_or_else(|_| panic!("Missing server frame. The page: {:?}", self.view))
    }

    fn paint_frame(&mut self, message: ServerMessage) -> FrameMessage {
        self.deliver(&message, 0);
        let ServerMessage::Frame(frame) = message else {
            panic!("Expected a frame, got {message:?}")
        };
        self.advance(&frame);
        frame
    }

    fn advance(&mut self, frame: &FrameMessage) {
        for delta in &frame.deltas {
            if delta.sub_id == self.subscription {
                self.positions = delta.positions;
            }
        }
    }

    async fn ask_for_window(&mut self) {
        self.request += 1;
        self.send(ClientMessage::Window(WindowMessage {
            sub_id: self.subscription,
            request_id: self.request,
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
        }))
        .await;
    }

    /// Returns what the server answered before the reply to a later request. That
    /// reply can also be a refusal, because the view reads other spaces.
    async fn answers_so_far(&mut self) -> Vec<EventOutcome> {
        self.ask_for_window().await;
        let mut answers = vec![];
        loop {
            let message = self.message().await;
            if matches!(&message, ServerMessage::Refusal(m) if m.request_id == self.request) {
                return answers;
            }
            let frame = self.paint_frame(message);
            answers.extend(frame.outcomes);
            let mut replies = frame.deltas.iter().map(|delta| delta.request_id);
            if replies.any(|id| id == Some(self.request)) {
                return answers;
            }
        }
    }

    /// A peer may have no visible delta. A correlated window reply bounds its
    /// stream without a sleep. Count only unsolicited frames as broadcasts.
    async fn sync(&mut self) -> usize {
        self.ask_for_window().await;
        let mut broadcasts = 0;
        loop {
            let before = self.view.elements.clone();
            let frame = self.frame().await;
            assert!(frame.outcomes.is_empty());
            if frame
                .deltas
                .iter()
                .any(|d| d.request_id == Some(self.request))
            {
                assert_eq!(
                    before, self.view.elements,
                    "Window refresh changed the peer DOM"
                );
                return broadcasts;
            }
            broadcasts += 1;
        }
    }
}

/// An instance with its space, the view to open and the number of the person.
pub type Address = (([u8; 32], [u8; 32]), u32, u8);

/// A page whose device has no connection.
#[allow(dead_code)]
pub struct Offline(Viewer);

/// A single installed space with independently authenticated viewers in caller order.
pub struct Harness {
    pub(super) addr: SocketAddr,
    hash: PlanHash,
    root: u32,
    viewers: Vec<Viewer>,
    pub(super) providers: BTreeMap<String, ([u8; 32], u32)>,
    stop: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
    _dir: tempfile::TempDir,
}

impl Harness {
    /// Serve one space with plan defaults. Signers are test key seeds and
    /// can repeat to open independent sessions for the same principal.
    pub async fn install(plan: CompiledPlan, signers: &[u8]) -> Self {
        let dir = Self::seed(&plan, signers);
        Self::start(dir, plan, signers).await
    }

    /// A signer acting for a person needs the person's home on this server.
    #[allow(dead_code)]
    pub async fn with_home(plan: CompiledPlan, signers: &[u8]) -> Self {
        let dir = Self::seed(&plan, signers);
        let home = &commonfabric_core_server::directory::system::HOME_ROOT;
        installed::create(dir.path(), 1, &key(1), &home.plan);
        Self::start(dir, plan, signers).await
    }

    /// Serves a space of `owner` whose page nobody opens yet, for a page that
    /// can be refused.
    #[allow(dead_code)]
    pub async fn unopened(plan: CompiledPlan, owner: u8) -> Self {
        Self::start(Self::seed(&plan, &[owner]), plan, &[]).await
    }

    /// Opens viewers in order with only the owner named in the member list.
    pub async fn everyone_writes(plan: CompiledPlan, signers: &[u8]) -> Self {
        Self::everyone(Role::Writer, plan, signers).await
    }

    /// Opens viewers in order. The first owns the space, and everyone has `role`.
    pub async fn everyone(role: Role, plan: CompiledPlan, signers: &[u8]) -> Self {
        let dir = Self::seed(&plan, &signers[..1]);
        Store::open(installed::path(dir.path(), SPACE))
            .unwrap()
            .set_member(Subject::Everyone, Some(role))
            .unwrap();
        Self::start(dir, plan, signers).await
    }

    /// Stops the server, then serves the same data to these signers in order.
    pub async fn restart(self, plan: CompiledPlan, signers: &[u8]) -> Self {
        let dir = self.stop().await;
        Self::start(dir, plan, signers).await
    }

    /// Stops the server, lets `change` edit each stored state of a call, and
    /// serves the data again. `change` gets a label class that only the first of
    /// `signers` may read.
    #[allow(dead_code)]
    pub async fn change_states(
        self,
        plan: CompiledPlan,
        signers: &[u8],
        change: impl Fn(&mut commonfabric_core_store::binding::Row, u32),
    ) -> Self {
        use commonfabric_core_ir::plan::{RelationId, decode_executable};
        use commonfabric_core_kernel::{Atom, Label};
        use commonfabric_core_store::{labels::LabelStore, schema::RelationKey};
        let dir = self.stop().await;
        let executable = decode_executable(&plan.plan_bytes).unwrap();
        let mut store = Store::open(installed::path(dir.path(), SPACE)).unwrap();
        let private = Label {
            confidentiality: vec![vec![Atom::User(key(signers[0]).did().to_string())]],
            ..Default::default()
        };
        let private = LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| tx.intern_class(private))
            .unwrap();
        for rule in executable.rules.keys() {
            let relation = RelationKey {
                lineage: executable.header.lineage,
                relation: RelationId(rule.0),
            };
            for mut row in store.read(|s| s.scan_relation(relation)).unwrap() {
                let existence = row.labels.existence;
                change(&mut row, private);
                if row.labels.existence != existence {
                    let private = row.labels.existence;
                    row.visibility.values_mut().for_each(|v| *v = private);
                }
                store.write(|w| w.upsert(relation, &row)).unwrap();
            }
        }
        drop(store);
        Self::start(dir, plan, signers).await
    }

    /// Stops the server and returns the stored rows of a relation. The name is
    /// the one in the plan's lock.
    pub async fn stored_rows(self, plan: &CompiledPlan, relation: &str) -> Vec<Row> {
        let dir = self.stop().await;
        let lineage = commonfabric_core_ir::plan::decode_executable(&plan.plan_bytes)
            .unwrap()
            .header
            .lineage;
        let relation = commonfabric_core_store::schema::RelationKey {
            lineage,
            relation: commonfabric_core_ir::plan::RelationId(
                plan.updated_lock.relations.active[relation],
            ),
        };
        let store = Store::open(installed::path(dir.path(), SPACE)).unwrap();
        store.read(|s| s.scan_relation(relation)).unwrap()
    }

    pub(super) fn seed(plan: &CompiledPlan, signers: &[u8]) -> tempfile::TempDir {
        assert!(!signers.is_empty());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().canonicalize().unwrap();
        let write = |hash: &[u8], bytes: &[u8]| {
            let name = hex(hash);
            fs::write(path.join(format!("{name}.plan")), bytes).unwrap();
            name
        };
        let libraries: Vec<_> = plan
            .links
            .iter()
            .map(|p| write(&p.plan_hash, &p.plan_bytes))
            .collect();
        let mut inputs = bundle::singleton_inputs(&plan.updated_lock);
        let verified = commonfabric_core_ir::plan::decode_executable(&plan.plan_bytes).unwrap();
        // As in an installed root, an unbound wish has no column, and its
        // writable slot has one. A server refuses to install a root with a
        // required wish, so these tests leave out its slot as well.
        let is_wish = |input| {
            let input = commonfabric_core_ir::plan::InputId(input);
            verified
                .inputs
                .get(&input)
                .is_some_and(|def| def.wish.is_some())
        };
        let is_optional = |relation, field| {
            let relation = commonfabric_core_ir::plan::RelationId(relation);
            let field = commonfabric_core_ir::plan::FieldId(field);
            verified.relations[&relation].fields[&field].ty.optional
        };
        let required: Vec<_> = inputs
            .iter()
            .filter(|&&[input, relation, field]| is_wish(input) && !is_optional(relation, field))
            .map(|&[_, relation, field]| (relation, field))
            .collect();
        inputs.retain(|&[input, relation, field]| {
            !is_wish(input) && !required.contains(&(relation, field))
        });
        let hash = write(&plan.plan_hash, &plan.plan_bytes);
        let assets = commonfabric_core_server::http::PlanAssets::with_libraries(
            &[path.join(format!("{hash}.plan"))],
            &libraries
                .iter()
                .map(|h| path.join(format!("{h}.plan")))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        installed::seed(
            &path,
            SPACE,
            &verified,
            assets,
            signers,
            commonfabric_core_server::exec_core::Bootstrap {
                inputs,
                ..Default::default()
            },
        );
        dir
    }

    /// Installs two independent roots under the reader's ordered member input.
    pub async fn members(plan: CompiledPlan, signers: &[u8], note_reader: Option<u8>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self::members_in(dir, plan, signers, note_reader, None, 0).await
    }

    /// Does the same with `copies` more instances of the first member.
    #[allow(dead_code)]
    pub async fn crowd(plan: CompiledPlan, signers: &[u8], copies: u32) -> Self {
        let dir = tempfile::tempdir().unwrap();
        Self::members_in(dir, plan, signers, None, None, copies).await
    }

    /// Does the same in a folder that can already hold other spaces. Without a
    /// policy the server accepts no files.
    pub async fn members_in(
        dir: tempfile::TempDir,
        plan: CompiledPlan,
        signers: &[u8],
        note_reader: Option<u8>,
        policy: Option<commonfabric_core_server::directory::CreationPolicy>,
        copies: u32,
    ) -> Self {
        let providers = Self::seed_members(dir.path(), &plan, signers, note_reader, copies);
        let mut app = Self::start_with_policy(dir, plan, signers, policy).await;
        app.providers = providers;
        app
    }

    /// Stores what `members` installs, and returns the instance and the page of
    /// each root in the collection.
    pub(super) fn seed_members(
        path: &std::path::Path,
        plan: &CompiledPlan,
        signers: &[u8],
        note_reader: Option<u8>,
        copies: u32,
    ) -> BTreeMap<String, ([u8; 32], u32)> {
        use commonfabric_core_ir::{
            identity::{Cause, Id, Partition, mint},
            plan::*,
        };
        use commonfabric_core_server::{
            exec_core::{Bootstrap, MemberInput, SeedRow},
            http::PlanAssets,
        };
        use commonfabric_core_store::{
            binding::Store,
            instances::{InterfaceCell, InterfaceRow, Labeled},
            schema::{Value as Stored, key::Kind},
        };
        let reader = decode_executable(&plan.plan_bytes).unwrap();
        let (&interface, contract) = reader.interface.requires.first_key_value().unwrap();
        let title = contract.outputs.first_key_value().unwrap().0.0;
        let input = plan.updated_lock.exports.active[&format!("input:{}.items", plan.root)];
        let mut inputs = stored_inputs(plan, &reader);
        let [_, relation, field] = *inputs.iter().find(|v| v[0] == input).unwrap();
        inputs.retain(|v| (v[1], v[2]) != (relation, field));
        installed::create(path, SPACE, &key(signers[0]), &reader);
        let mut paths = vec![path.join("reader.plan")];
        fs::write(&paths[0], &plan.plan_bytes).unwrap();
        let collection = [8; 32];
        let mut store = Store::open(installed::path(path, SPACE)).unwrap();
        store.prepare_instances().unwrap();
        let cards = plan.updated_lock.relations.active[&format!("{}.cards", plan.root)];
        let name_field = plan.updated_lock.fields[&cards].active["name"];
        let mut site = reader.header.lineage.0;
        site[..4].copy_from_slice(&cards.to_le_bytes());
        let mut providers = BTreeMap::new();
        let mut signers_for_rows = signers.iter();
        let mut members = vec![];
        let mut first = None;
        for (i, link) in plan.links.iter().enumerate() {
            let mut provider = decode_executable(&link.plan_bytes).unwrap();
            if !provider.interface.provides.contains_key(&interface) {
                continue;
            }
            provider.header.lineage = LineageId([i as u8 + 10; 32]);
            let hash = executable_hash(&provider).unwrap();
            first.get_or_insert_with(|| (provider.clone(), hash));
            let file = path.join(format!("{i}.plan"));
            fs::write(&file, encode_executable(&provider).unwrap()).unwrap();
            paths.push(file);
            let name = link.root.split_once('#').unwrap().1;
            let owner = store.configured_instance(provider.header.lineage).unwrap();
            let view = plan.updated_lock.views.active[&format!("{}.[UI]", link.root)];
            providers.insert(name.to_string(), (*owner.as_bytes(), view));
            members.push((name, owner, hash));
        }
        // The page itself is a member if it has the interface.
        if reader.interface.provides.contains_key(&interface) {
            let owner = store.configured_instance(reader.header.lineage).unwrap();
            members.push(("Self", owner, executable_hash(&reader).unwrap()));
        }
        for (name, owner, hash) in members {
            let user = key(*signers_for_rows.next().unwrap())
                .did()
                .to_string()
                .encode_utf16()
                .collect::<Vec<_>>();
            let occurrence = mint(
                &store.space_identity().unwrap(),
                &Cause::State {
                    owner: store.configured_instance(reader.header.lineage).unwrap(),
                    site: SiteId(site),
                    partition: Partition::User(&user),
                },
            );
            // The occurrence has its own identity. The handle names the
            // installed provider, whose live membership the server checks.
            let row = InterfaceRow {
                instance: *owner.as_bytes(),
                plan: hash.0,
                existence: 0,
                allow_skip: false,
                fields: [(
                    title,
                    InterfaceCell::Value(Labeled {
                        label: 0,
                        value: Stored::text(&Text::from(name)),
                    }),
                )]
                .into(),
            };
            store
                .write(|w| {
                    w.put_interface(
                        Id::from_bytes(collection),
                        occurrence,
                        &row,
                        &[(FieldId(title), Kind::Text)].into(),
                        &[],
                    )
                })
                .unwrap();
        }
        drop(store);
        // The parts that the reader draws, and the linked patterns of which its
        // handlers make instances. A link comes after those that it uses.
        let targets = |plan: &ExecutablePlan| {
            let parts = plan
                .sub_plans
                .values()
                .filter_map(|part| match part.target {
                    SubPlanTarget::Plan { hash } => Some(hash.0),
                    SubPlanTarget::Reference { .. } => None,
                });
            parts.collect::<Vec<_>>()
        };
        let mut used = targets(&reader);
        let mut parts = vec![];
        for link in plan.links.iter().rev() {
            if used.contains(&link.plan_hash) {
                used.extend(targets(&decode_executable(&link.plan_bytes).unwrap()));
                let file = path.join(format!("part{}.plan", parts.len()));
                fs::write(&file, &link.plan_bytes).unwrap();
                parts.push(file);
            }
        }
        installed::seed(
            path,
            SPACE,
            &reader,
            PlanAssets::with_libraries(&paths, &parts).unwrap(),
            signers,
            Bootstrap {
                inputs,
                rows: vec![SeedRow {
                    relation: cards,
                    each_principal: true,
                    subject: None,
                    fields: [(name_field, json!("Card"))].into(),
                    attest: Default::default(),
                }],
                members: [(
                    input,
                    MemberInput {
                        collection,
                        order: title,
                    },
                )]
                .into(),
                ..Default::default()
            },
        );
        if let Some((provider, hash)) = first.filter(|_| copies > 0) {
            use commonfabric_core_exec::space_instance::{PrincipalId, Session, SpaceInstance};
            use commonfabric_core_store::binding::{SourceFiles, SourcePlan};
            let lineage = provider.header.lineage;
            let principal = PrincipalId(key(signers[0]).did().digest());
            let session = Session {
                principal,
                session_signing_key: principal.0,
                acts_for: false,
            };
            let mut store = Store::open(installed::path(path, SPACE)).unwrap();
            // The server finds the inputs of an added instance by its lock.
            let mut lock = plan.updated_lock.clone();
            lock.lineage = lineage.0.iter().map(|byte| format!("{byte:02x}")).collect();
            let files = SourceFiles {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), vec![])].into(),
                lock: lock.to_json().unwrap().into_bytes(),
            };
            let member = SourcePlan {
                plan: &provider,
                entry: &files.entry,
                export: "Note",
                debug: None,
            };
            let record = files.record("test").unwrap();
            store
                .install_plans_with_source(&[member], &record, Some(&files))
                .unwrap();
            let mut core = SpaceInstance::open(store, false).unwrap();
            let made = (0..copies)
                .map(|n| {
                    let event = [n.to_le_bytes(); 8].concat();
                    let from = Some((&event[..], u64::from(n) + 1));
                    let inputs = Default::default();
                    let made = core.instantiate_event(session, lineage, &inputs, false, 8, from);
                    made.unwrap().instance_id
                })
                .collect::<Vec<_>>();
            let mut store = core.into_store().unwrap();
            store
                .write(|w| {
                    for id in &made {
                        let value = Stored::text(&Text::from("Copy"));
                        let cell = InterfaceCell::Value(Labeled { label: 0, value });
                        let row = InterfaceRow {
                            instance: *id.as_bytes(),
                            plan: hash.0,
                            existence: 0,
                            allow_skip: false,
                            fields: [(title, cell)].into(),
                        };
                        let kinds = [(FieldId(title), Kind::Text)].into();
                        w.put_interface(Id::from_bytes(collection), *id, &row, &kinds, &[])?;
                    }
                    Ok(())
                })
                .unwrap();
            store.park().unwrap();
        }
        if let Some(reader) = note_reader {
            use commonfabric_core_kernel::{Atom, Label};
            use commonfabric_core_store::labels::LabelStore;
            let mut store = Store::open(installed::path(path, SPACE)).unwrap();
            let mut labels = LabelStore::open(&store).unwrap();
            let class = labels
                .write(&mut store, |tx| {
                    tx.intern_class(Label {
                        confidentiality: vec![vec![Atom::User(key(reader).did().to_string())]],
                        ..Default::default()
                    })
                })
                .unwrap();
            store
                .write(|w| w.label_instance(Id::from_bytes(providers["Note"].0), class))
                .unwrap();
        }
        providers
    }

    /// Opens each page again as a page that does not learn how its lists change.
    #[allow(dead_code)]
    pub async fn reopen_older(&mut self) {
        self.reopen_with(&["base"]).await;
    }

    /// Opens each page again as a page that understands only these features.
    #[allow(dead_code)]
    pub async fn reopen_with(&mut self, features: &[&str]) {
        for viewer in &mut self.viewers {
            let url = format!("ws://{}/ws", self.addr);
            let features = features.iter().map(ToString::to_string).collect();
            let opened = open_with_features(url, viewer.signer, browser(), None, features).await;
            *viewer = if let Some(page) = viewer.provided {
                Viewer::provided(opened.0, page, viewer.signer).await
            } else {
                let (socket, first) =
                    view_in(opened, self.addr, SPACE, self.hash, false, self.root).await;
                Viewer::start(socket, first, viewer.signer)
            };
        }
    }

    /// Saves an edit of the pattern, and opens each page again with its plan.
    #[allow(dead_code)]
    pub async fn edit(&mut self, source: &str, lock: PlanLock, revision: u64) {
        let pages = std::mem::take(&mut self.viewers);
        let signers: Vec<_> = pages.into_iter().map(|page| page.signer).collect();
        self.save(source, lock, revision).await;
        for signer in signers {
            let page = Viewer::open(self.addr, self.hash, self.root, signer).await;
            self.viewers.push(page);
        }
    }

    async fn save(&mut self, source: &str, lock: PlanLock, revision: u64) {
        save_pattern(self.addr, installed::id(SPACE), &lock, revision, source).await;
        let modules = [("main.tsx".into(), source.into())].into();
        let plan = compile_locked(modules, Some(lock));
        self.root = plan.updated_lock.views.active[&format!("{}.[UI]", plan.root)];
        self.hash = PlanHash(plan.plan_hash);
    }

    /// Saves the next version while the pages stay open, and returns the values
    /// that each page brings to it. A page with a `connection` subscribes again
    /// once the server has ended the view of the older version, on the same
    /// connection if the server keeps it. Any other page finds the new version
    /// when it connects again.
    #[allow(dead_code)]
    pub async fn update(
        &mut self,
        source: &str,
        lock: PlanLock,
        revision: u64,
        connection: bool,
    ) -> Vec<Vec<u8>> {
        let held = vec![self.hash.0];
        self.save(source, lock, revision).await;
        let mut brought = Vec::new();
        for index in 0..self.viewers.len() {
            let connected = connection && self.view_ended(index).await;
            let values = if connected {
                let viewer = &mut self.viewers[index];
                let mut request = b"CRAB\x01\x47\x04\0\0\0".to_vec();
                request.extend(viewer.subscription.to_le_bytes());
                viewer.tab_values(&request)
            } else {
                let values = self.resumed(index);
                self.connect(index).await;
                values
            };
            brought.push(
                values
                    .as_ref()
                    .map(|(values, _)| values.clone())
                    .unwrap_or_default(),
            );
            self.subscribe(index, held.clone(), values, None, !connected)
                .await;
        }
        brought
    }

    /// Reads what the server still sends to a page until it ends the view, and
    /// returns whether the connection goes on.
    async fn view_ended(&mut self, index: usize) -> bool {
        let viewer = &mut self.viewers[index];
        loop {
            let message = timeout(LIMIT, viewer.socket.next()).await;
            let bytes = match message.expect("The server did not end the view") {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                Some(Ok(Message::Binary(bytes))) => bytes,
                None | Some(Ok(Message::Close(_)) | Err(_)) => return false,
                message => panic!("Expected the end of the view, got {message:?}"),
            };
            if matches!(Control::decode(&bytes), Some(Control::Closing { .. })) {
                continue;
            }
            let message = ServerMessage::decode(&bytes).unwrap();
            if let ServerMessage::Refusal(end) = &message {
                assert!(matches!(end.reason, Refusal::Busy { .. }), "{end:?}");
                return true;
            }
            viewer.deliver(&message, 0);
            // The directory ends a view inside a frame.
            let (frame, ended) = FrameMessage::decode_batch(&bytes).unwrap();
            viewer.advance(&frame);
            if ended.iter().any(|end| end.sub_id == viewer.subscription) {
                return true;
            }
        }
    }

    /// Subscribe directly to the installed provider, independently of the reader.
    pub async fn watch_provider(&mut self, name: &str, signer: u8) -> usize {
        let socket = authenticate_url(format!("ws://{}/ws", self.addr), signer).await;
        let viewer = Viewer::provided(socket, self.providers[name], signer).await;
        self.viewers.push(viewer);
        self.viewers.len() - 1
    }

    /// Opens one viewer for each address of a server that another fixture runs.
    #[allow(dead_code)]
    pub(super) async fn visit(addr: SocketAddr, pages: &[Address]) -> Self {
        let mut viewers = vec![];
        for &((space, instance), view, signer) in pages {
            let socket = authenticate_url(format!("ws://{addr}/ws"), signer).await;
            let (socket, first) =
                subscription(socket, space.to_vec(), instance.to_vec(), false, view).await;
            viewers.push(Viewer::start(socket, first, signer));
        }
        Self {
            addr,
            hash: PlanHash([0; 32]),
            root: 0,
            viewers,
            providers: Default::default(),
            stop: oneshot::channel().0,
            task: tokio::spawn(async { Ok(()) }),
            _dir: tempfile::tempdir().unwrap(),
        }
    }

    /// Closes the page of a viewer and opens one of another instance in the same
    /// tab: the same session, browser core and renderer.
    #[allow(dead_code)]
    pub(super) async fn turn(&mut self, index: usize, at: ([u8; 32], [u8; 32]), view: u32) {
        let viewer = &mut self.viewers[index];
        let old = viewer.subscription;
        viewer
            .send(ClientMessage::Unsubscribe(UnsubscribeMessage {
                sub_id: old,
            }))
            .await;
        let mut end = b"CRAB\x01\0".to_vec();
        end.extend(old.to_le_bytes());
        let unmounted = viewer.core.unsubscribe(&end);
        assert!(viewer.paint(b'T', unmounted).is_none());
        self.open_beside(index, at, view).await;
    }

    /// Opens a page of another instance beside the one that a viewer has, in the
    /// same tab. Later events wait for the frames of the new page.
    #[allow(dead_code)]
    pub(super) async fn open_beside(&mut self, index: usize, at: ([u8; 32], [u8; 32]), view: u32) {
        let viewer = &mut self.viewers[index];
        viewer.subscription += 1;
        viewer.request += 1;
        let (sub_id, request_id) = (viewer.subscription, viewer.request);
        viewer
            .send(ClientMessage::Subscribe(SubscribeMessage {
                sub_id,
                request_id,
                space: at.0.to_vec(),
                instance: at.1.to_vec(),
                view,
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 10,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![],
            }))
            .await;
        loop {
            let message = timeout(LIMIT, receive(&mut viewer.socket))
                .await
                .expect("Missing first delivery");
            let first = matches!(message, ServerMessage::First(_));
            viewer.deliver(&message, 0);
            if let ServerMessage::First(first) = message {
                viewer.positions = first.positions;
            }
            if first {
                return;
            }
        }
    }

    pub(super) async fn start(dir: tempfile::TempDir, plan: CompiledPlan, signers: &[u8]) -> Self {
        Self::start_with_policy(dir, plan, signers, None).await
    }

    pub(super) async fn start_with_policy(
        dir: tempfile::TempDir,
        plan: CompiledPlan,
        signers: &[u8],
        policy: Option<commonfabric_core_server::directory::CreationPolicy>,
    ) -> Self {
        let server = match policy {
            Some(policy) => installed::serve_with_policy(dir.path(), policy).await,
            None => installed::serve(dir.path()).await,
        };
        Self::open(dir, plan, signers, server).await
    }

    /// Opens the viewers of a server that already runs on `dir`.
    pub(super) async fn open(
        dir: tempfile::TempDir,
        plan: CompiledPlan,
        signers: &[u8],
        (addr, stop, task): (SocketAddr, oneshot::Sender<()>, JoinHandle<HostResult<()>>),
    ) -> Self {
        let root = plan.updated_lock.views.active[&format!("{}.[UI]", plan.root)];
        let hash = PlanHash(plan.plan_hash);
        let mut viewers = Vec::new();
        for &signer in signers {
            viewers.push(Viewer::open(addr, hash, root, signer).await);
        }
        Self {
            addr,
            hash,
            root,
            viewers,
            stop,
            task,
            providers: Default::default(),
            _dir: dir,
        }
    }

    /// Returns the mounted disclosure and the socket that displayed it.
    #[allow(dead_code)]
    pub(super) fn review(&mut self, actor: usize) -> Option<(Value, Positions, &mut Socket)> {
        let viewer = &mut self.viewers[actor];
        let target = viewer.renderer.request(b'R', &[]);
        let target = serde_json::from_slice::<Option<Value>>(&target).unwrap()?;
        Some((target, viewer.positions, &mut viewer.socket))
    }

    /// Adds the page of a browser that loaded an earlier build. Returns its
    /// number.
    #[allow(dead_code)]
    pub(super) async fn join_older(&mut self, signer: u8) -> usize {
        let url = format!("ws://{}/ws", self.addr);
        let understands = vec!["base".into()];
        let session = open_with_features(url, signer, browser(), None, understands).await;
        let (socket, first) = view_in(session, self.addr, SPACE, self.hash, false, self.root).await;
        let mut viewer = Viewer::start(socket, first, signer);
        viewer.offer_event_values(0);
        self.viewers.push(viewer);
        self.viewers.len() - 1
    }

    /// Opens the page once more and returns the encoded message with the
    /// server's drawing, as the first delivery of a new core.
    #[allow(dead_code)]
    pub(super) async fn drawn(&self, signer: u8) -> Vec<u8> {
        let (_socket, mut first) =
            connect_view(self.addr, SPACE, self.hash, signer, true, self.root).await;
        assert!(first.changes.is_some());
        first.seq = 1;
        ServerMessage::First(first).encode().unwrap()
    }

    /// Delivers frames to a viewer until its view passes `done`.
    #[allow(dead_code)]
    pub(super) async fn wait(&mut self, index: usize, done: impl Fn(&View) -> bool) {
        while !done(&self.viewers[index].view) {
            self.viewers[index].frame().await;
        }
    }

    /// Waits for the state of a call outside a list. Until an agent answers,
    /// the page looks the same before and after the request is stored.
    #[allow(dead_code)]
    pub(super) async fn wait_for_call(
        &mut self,
        index: usize,
        rule: commonfabric_core_ir::plan::RuleId,
    ) {
        let viewer = &mut self.viewers[index];
        let instance = commonfabric_core_ir::identity::Id::from_bytes(viewer.socket.instance);
        let id = commonfabric_core_exec::issues::held(rule, instance);
        let bytes = id.as_bytes();
        while !viewer
            .received
            .windows(bytes.len())
            .any(|part| part == bytes)
        {
            viewer.frame().await;
        }
    }

    pub fn view(&self, index: usize) -> &View {
        &self.viewers[index].view
    }

    /// Waits until an element of the page shows `text`.
    #[allow(dead_code)]
    pub async fn shows(&mut self, index: usize, text: &str) {
        let viewer = &mut self.viewers[index];
        while !viewer.view.elements.iter().any(|el| el.text == text) {
            viewer.frame().await;
        }
    }

    /// Stage a gesture separately to model two users acting on the same baseline.
    pub fn submit(&mut self, actor: usize, gesture: Gesture<'_>) -> Submission {
        let made = self.make(actor, gesture);
        self.submit_made(made)
    }

    /// Makes a gesture on the present page. The core gets it later.
    pub fn make(&mut self, actor: usize, gesture: Gesture<'_>) -> Made {
        let viewer = &mut self.viewers[actor];
        let request = viewer.renderer.request(b'G', &gesture.select(&viewer.view));
        assert!(!request.is_empty(), "Expected one bound gesture");
        let page = viewer.paint_count;
        viewer.queued.push(page);
        Made {
            actor,
            request,
            page,
        }
    }

    /// Passes the requests of a page for files to the server, and the answers to
    /// the page. Returns the status of each answer.
    #[allow(dead_code)]
    pub async fn transfer(&mut self, actor: usize) -> Vec<u16> {
        self.exchange(actor).await.0
    }

    /// Also returns the gesture of a person whose files the server has now.
    async fn exchange(&mut self, actor: usize) -> (Vec<u16>, Vec<u8>) {
        let viewer = &mut self.viewers[actor];
        let requests = viewer.renderer.request(b'F', &[]);
        let requests: Vec<FileRequest> = serde_json::from_slice(&requests).unwrap();
        let mut answers = vec![];
        for request in &requests {
            answers.push(request.send(self.addr).await);
        }
        let (statuses, answers): (Vec<_>, Vec<_>) = answers.into_iter().unzip();
        let answers = serde_json::to_vec(&answers).unwrap();
        let elements = viewer.renderer.request(b'A', &answers);
        viewer.view.elements = serde_json::from_slice(&elements).unwrap();
        (statuses, viewer.renderer.read())
    }

    /// Picks pictures with these names and texts in the page's file control, and
    /// hands the core the press that follows once the server has them.
    #[allow(dead_code)]
    pub async fn pick(&mut self, actor: usize, pictures: &[(&str, &str)]) -> Submission {
        let files = pictures
            .iter()
            .map(|(name, text)| json!({ "name": name, "text": text }));
        let files = json!({ "files": files.collect::<Vec<_>>() });
        let viewer = &mut self.viewers[actor];
        let gesture = on("cf-file", "cf-files", files).select(&viewer.view);
        assert!(viewer.renderer.request(b'G', &gesture).is_empty());
        let mut request = vec![];
        for _ in pictures {
            let (statuses, gesture) = self.exchange(actor).await;
            assert_eq!(statuses, [200]);
            request = gesture;
        }
        assert!(!request.is_empty(), "Expected one bound gesture");
        let page = self.viewers[actor].paint_count;
        self.viewers[actor].queued.push(page);
        self.submit_made(Made {
            actor,
            request,
            page,
        })
    }

    /// Hands the core a gesture that a person can have made on an earlier page.
    pub fn submit_made(&mut self, made: Made) -> Submission {
        let Made {
            actor,
            mut request,
            page,
        } = made;
        // The number of pages precedes the number of a waiting press.
        let viewer = &mut self.viewers[actor];
        let index = viewer.queued.iter().position(|&p| p == page).unwrap();
        viewer.queued.swap_remove(index);
        let behind = viewer.paint_count - page;
        let end = request.len() - 4;
        request[end - 4..end].copy_from_slice(&behind.to_le_bytes());
        self.predict(actor, request)
    }

    /// Runs an SDK call on the rendered guest port and returns its final receipt.
    pub async fn guest_bump(&mut self, actor: usize) -> Delivery {
        let encoded = self.viewers[actor].renderer.request(b'B', &[]);
        let submission = self.predict(actor, encoded);
        let result = self.settle(submission).await;
        let committed = matches!(result.outcome, Some(Outcome::Committed { .. }));
        let receipt = self.viewers[actor]
            .renderer
            .request(b'O', &[committed.into()]);
        assert_eq!(
            receipt,
            b"committed",
            "{:?}, predicted {:?}, sent {}",
            result.outcome,
            result.submission.predicted,
            result.submission.event.is_some()
        );
        result
    }

    /// Sets the browser clock for one press, independently of server time.
    #[allow(dead_code)]
    pub fn submit_at(&mut self, actor: usize, gesture: Gesture<'_>, millis: f64) -> Submission {
        let viewer = &mut self.viewers[actor];
        let mut encoded = viewer.renderer.request(b'G', &gesture.select(&viewer.view));
        assert!(!encoded.is_empty(), "Expected one bound gesture");
        encoded.splice(5..5, millis.to_le_bytes());
        self.submit_timed(actor, encoded)
    }

    fn predict(&mut self, actor: usize, encoded: Vec<u8>) -> Submission {
        self.submit_timed(actor, timed(encoded))
    }

    fn submit_timed(&mut self, actor: usize, encoded: Vec<u8>) -> Submission {
        let viewer = &mut self.viewers[actor];
        let reply = viewer.core.submit(&encoded);
        let event = viewer.paint(b'S', reply.clone());
        Submission {
            actor,
            predicted: viewer.view.clone(),
            event,
            waits: viewer.view.wait.is_some().then_some(encoded),
        }
    }

    /// Makes the gesture of a press that has waited again, as the host does
    /// once the earlier presses have their answers.
    fn look_again(&mut self, submission: Submission) -> Submission {
        let (Some(encoded), Some(wait)) = (&submission.waits, &submission.predicted.wait) else {
            return submission;
        };
        let (mut encoded, wait) = (encoded.clone(), wait.clone());
        let number = encoded.len() - 4;
        encoded[number..].copy_from_slice(&wait.number.to_le_bytes());
        let submission = self.submit_timed(submission.actor, encoded);
        assert!(submission.waits.is_none(), "The press still waits");
        // The host says nothing about a press that repeats another one.
        if wait.repeats && submission.event.is_none() {
            self.viewers[submission.actor].view.refused = false;
        }
        submission
    }

    /// Send a staged event once and drain each viewer's own frames. The
    /// server sends the outcome only to the originating session.
    pub async fn settle(&mut self, submission: Submission) -> Delivery {
        let submission = self.look_again(submission);
        let mut broadcasts = 0;
        let mut outcome = None;
        let mut answer = None;
        let mut restated = None;
        if let Some(event) = &submission.event {
            let viewer = &mut self.viewers[submission.actor];
            let mut response = viewer.answer_to(event).await;
            restated = viewer.restated.take();
            if let Some(restated) = &restated {
                assert_eq!(restated.client_event_id, event.client_event_id);
                response = viewer.answer_to(restated).await;
            }
            outcome = Some(response.0);
            answer = Some(response.1);
            for (index, peer) in self.viewers.iter_mut().enumerate() {
                if index != submission.actor && peer.connected {
                    broadcasts += peer.sync().await;
                }
            }
        }
        Delivery {
            submission,
            outcome,
            broadcasts,
            restated,
            answer,
        }
    }

    /// Sends an event that waits for a closed space, until it waits there. The
    /// server asks for it again if it comes while the server tries to open the
    /// space (SERVER-65).
    #[allow(dead_code)]
    pub async fn send_to_closed_space(&mut self, submission: &Submission) {
        loop {
            self.send(submission).await;
            let answers = self.viewers[submission.actor].answers_so_far().await;
            let [answer] = answers.as_slice() else {
                assert!(answers.is_empty(), "{answers:?}");
                return;
            };
            let Outcome::Busy { retry_after_ms } = answer.kind else {
                panic!("{answer:?}")
            };
            tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
        }
    }

    /// Sends an event and does not wait for the answer.
    #[allow(dead_code)]
    pub async fn send(&mut self, submission: &Submission) {
        let event = submission.event.clone().unwrap();
        let viewer = &mut self.viewers[submission.actor];
        viewer.send(ClientMessage::Event(event)).await;
    }

    /// Waits for the answer to an event of `send`.
    #[allow(dead_code)]
    pub async fn answer(&mut self, submission: &Submission) -> Outcome {
        let event = submission.event.as_ref().unwrap();
        self.viewers[submission.actor].answer(event).await.0
    }

    /// An event as the page sends it once it has the values that the server
    /// lacked.
    #[allow(dead_code)]
    pub fn restated(&mut self, mut submission: Submission) -> Submission {
        let restated = self.viewers[submission.actor].restated.take();
        submission.event = Some(restated.expect("a restated event"));
        submission
    }

    /// Lets a viewer send each press at once, as the page of an older build
    /// does (CLIENT-141).
    #[allow(dead_code)]
    pub fn never_waits(&mut self, index: usize) {
        self.viewers[index].core.never_waits();
    }

    /// Dispatch, paint the immediate result, then settle any outbound event.
    pub async fn fire(&mut self, actor: usize, gesture: Gesture<'_>) -> Delivery {
        let submission = self.submit(actor, gesture);
        self.settle(submission).await
    }

    /// Opens the same instance in a second worker on the same connection.
    /// As in the browser, only the deltas of that view reach its worker.
    #[allow(dead_code)]
    pub async fn press_in_second_view(&mut self, index: usize, gesture: Gesture<'_>) {
        let viewer = &mut self.viewers[index];
        viewer.subscription += 1;
        viewer.core = Core::default();
        viewer.renderer = Renderer::new();
        viewer.delivered = 0;
        self.subscribe(index, vec![], None, None, false).await;
        let event = self.submit(index, gesture).event.unwrap();
        let id = event.client_event_id.clone();
        let viewer = &mut self.viewers[index];
        viewer.send(ClientMessage::Event(event)).await;
        let mut message = timeout(LIMIT, receive(&mut viewer.socket)).await.unwrap();
        let ServerMessage::Frame(frame) = &mut message else {
            panic!("Expected the second view's answer")
        };
        assert_eq!(frame.outcomes[0].client_event_id, id);
        // Each group of session edits names the event it answers.
        let answers: Vec<_> = frame
            .deltas
            .iter()
            .filter(|d| d.delta.windows(id.len()).any(|bytes| bytes == id))
            .map(|d| d.sub_id)
            .collect();
        assert_eq!(answers, [viewer.subscription]);
        frame.deltas.retain(|d| d.sub_id == viewer.subscription);
        viewer.deliver(&message, 0);
    }

    /// Reauthenticate the same principal with an empty client and DOM.
    pub async fn reload(&mut self, index: usize) {
        let viewer = &mut self.viewers[index];
        viewer.socket.close(None).await.unwrap();
        *viewer = if let Some(page) = viewer.provided {
            let socket = authenticate_url(format!("ws://{}/ws", self.addr), viewer.signer).await;
            Viewer::provided(socket, page, viewer.signer).await
        } else {
            Viewer::open(self.addr, self.hash, self.root, viewer.signer).await
        };
    }

    /// Returns what the page would bring to a new session, or nothing if it
    /// reads no value of its own.
    #[allow(dead_code)]
    pub fn resumed_values(&mut self, index: usize) -> Option<Vec<u8>> {
        self.resumed(index).map(|(values, _)| values)
    }

    fn resumed(&mut self, index: usize) -> Option<(Vec<u8>, ReadOptions)> {
        self.viewers[index].tab_values(b"CRAB\x01\x47\0\0\0\0")
    }

    /// Sends an event and loses the connection with the reply to it.
    #[allow(dead_code)]
    pub async fn lose_reply(&mut self, submission: &Submission) {
        self.miss_reply(submission).await;
        self.reconnect(submission.actor).await;
    }

    /// Sends an event whose reply does not reach the page.
    pub async fn miss_reply(&mut self, submission: &Submission) {
        let viewer = &mut self.viewers[submission.actor];
        let event = submission.event.clone().unwrap();
        viewer.send(ClientMessage::Event(event)).await;
        receive(&mut viewer.socket).await;
    }

    /// A gap loses a press's reply. The page subscribes again on the same
    /// socket and gets only the receipt of the press.
    #[allow(dead_code)]
    pub async fn gap_before_receipt(&mut self, submission: &Submission, catch_up: bool) {
        let index = submission.actor;
        let viewer = &mut self.viewers[index];
        let held = viewer.held.clone();
        let positions = catch_up.then_some(viewer.positions);
        viewer
            .send(ClientMessage::Event(submission.event.clone().unwrap()))
            .await;
        let ServerMessage::Frame(mut frame) = receive(&mut viewer.socket).await else {
            panic!("Expected a frame with the event's answer")
        };
        assert_eq!(frame.outcomes.len(), 1);
        frame.deltas.clear();
        frame.dictionaries = Default::default();
        self.subscribe(index, held, None, positions, false).await;
        self.viewers[index].deliver(&ServerMessage::Frame(frame), 6);
    }

    /// Asks what became of an event, as a page does that lost the reply. Says
    /// whether the values of the event came before the answer.
    #[allow(dead_code)]
    pub async fn ask(&mut self, submission: &Submission) -> bool {
        self.ask_from(submission.actor, submission).await
    }

    /// Does the same on another page.
    #[allow(dead_code)]
    pub async fn ask_from(&mut self, index: usize, submission: &Submission) -> bool {
        use commonfabric_core_ir::bundle::content_hash;
        use commonfabric_core_protocol::outcome_query::{OutcomeQuery, Settled, SettledState};
        let viewer = &mut self.viewers[index];
        let event = submission.event.as_ref().unwrap();
        let id = &event.client_event_id;
        let query = OutcomeQuery {
            request_id: 9_000,
            space_id: installed::id(SPACE),
            target: content_hash(&event.outcome_target().unwrap()),
            client_event_id: content_hash(id),
        };
        let query = Message::Binary(query.encode().unwrap().into());
        viewer.socket.send(query).await.unwrap();
        let mut repeated = None;
        let receipt = loop {
            let bytes = timeout(LIMIT, viewer.socket.next()).await;
            let bytes = bytes.expect("Missing answer").unwrap().unwrap().into_data();
            if let Some(settled) = Settled::decode(&bytes) {
                let SettledState::Found(receipt) = settled.state else {
                    panic!("Expected a stored outcome, got {settled:?}")
                };
                break receipt;
            }
            let message = ServerMessage::decode(&bytes).unwrap();
            viewer.deliver(&message, 6);
            let ServerMessage::Frame(frame) = message else {
                panic!("Expected a frame, got {message:?}")
            };
            viewer.advance(&frame);
            for outcome in &frame.replies {
                assert_eq!(&outcome.client_event_id, id);
                let Outcome::Receipt(checked) = &outcome.kind else {
                    panic!("Expected the checked receipt, got {outcome:?}")
                };
                assert!(repeated.replace(checked.clone()).is_none());
            }
        };
        // Both answers must disclose the same result to the current session.
        if let Some(checked) = &repeated {
            assert_eq!(checked.disposition, receipt.disposition);
            assert_eq!(checked.observation, receipt.observation);
            assert_eq!(checked.generation, receipt.generation);
        }
        if repeated.is_none() {
            // The host hands the plain answer to its core as a frame.
            let outcome = EventOutcome {
                client_event_id: id.clone(),
                kind: Outcome::Receipt(Box::new(receipt)),
            };
            let frame = FrameMessage {
                seq: 1,
                dictionaries: Default::default(),
                deltas: vec![],
                outcomes: vec![outcome],
                replies: vec![],
            };
            viewer.deliver(&ServerMessage::Frame(frame), 6);
        } else if index == submission.actor {
            // The page restates its final values for server-computed views.
            let mut request = b"CRAB\x01\x47\x04\0\0\0".to_vec();
            request.extend(viewer.subscription.to_le_bytes());
            let held = viewer.held.clone();
            if let Some(tab) = viewer.tab_values(&request) {
                self.subscribe(index, held, Some(tab), None, false).await;
            }
        }
        repeated.is_some()
    }

    /// The same page continues with a session that cannot receive list changes.
    #[allow(dead_code)]
    pub async fn reconnect_without_lists(&mut self, index: usize) {
        let values = self.resumed(index);
        self.disconnect(index).await;
        let viewer = &mut self.viewers[index];
        let url = format!("ws://{}/ws", self.addr);
        let base = vec!["base".into()];
        let (mut socket, _) = open_with_features(url, viewer.signer, browser(), None, base).await;
        socket.instance = viewer.socket.instance;
        viewer.socket = socket;
        viewer.connected = true;
        let held = viewer.held.clone();
        self.subscribe(index, held, values, None, true).await;
    }

    /// Lets another key act for the person of a page from its next session on.
    #[allow(dead_code)]
    pub fn delegate(&mut self, index: usize, scope: commonfabric_core_identity::Scope) {
        use commonfabric_core_identity::{Delegation, Kind};
        const PERSON: u8 = 1;
        const AGENT: u8 = 4;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let start = now.as_secs() * 1000;
        let agent = key(AGENT).did().clone();
        let end = Some(start + 600_000);
        let kind = Kind::Represents;
        let server = Some(key(99).did().clone());
        let link = Delegation::issue(&key(PERSON), agent, server, kind, scope, start, end).unwrap();
        let viewer = &mut self.viewers[index];
        assert!([PERSON, AGENT].contains(&viewer.signer));
        viewer.signer = AGENT;
        viewer.chain = vec![link.encode().unwrap()];
    }

    /// Changes the rows that the stored answer to an event lists.
    pub fn edit_receipt(
        &self,
        submission: &Submission,
        edit: impl FnOnce(&mut Vec<commonfabric_core_store::schema::outcome::Minted>),
    ) {
        use commonfabric_core_store::{log::EventOutcome, schema::outcome::Disposition};
        let db = rusqlite::Connection::open(installed::path(self._dir.path(), SPACE)).unwrap();
        let id = &submission.event.as_ref().unwrap().client_event_id;
        let query = "SELECT outcome FROM events WHERE retry_key = ?";
        let bytes: Vec<u8> = db.query_row(query, [id], |row| row.get(0)).unwrap();
        let mut outcome = EventOutcome::decode(&bytes).unwrap();
        let EventOutcome::Invocation { receipt, .. } = &mut outcome else {
            panic!("Expected a receipt")
        };
        let Disposition::Committed { minted, .. } = &mut receipt.disposition else {
            panic!("Expected a commit")
        };
        edit(minted);
        let update = "UPDATE events SET outcome = ? WHERE retry_key = ?";
        let changed = db.execute(update, (outcome.encode().unwrap(), id)).unwrap();
        assert_eq!(changed, 1);
    }

    /// Closes the connection of a page, which then misses every change until it
    /// reconnects.
    #[allow(dead_code)]
    pub async fn disconnect(&mut self, index: usize) {
        let viewer = &mut self.viewers[index];
        // The server can have ended the connection already.
        let _ = viewer.socket.close(None).await;
        viewer.connected = false;
    }

    /// Continues the same page on a new session of its person. Returns the
    /// answer: a frame has only what changed, and a first image the whole page.
    #[allow(dead_code)]
    pub async fn reconnect(&mut self, index: usize) -> ServerMessage {
        let held = self.viewers[index].held.clone();
        self.reconnect_holding(index, held).await
    }

    /// Continues the same page and names the plans that it holds.
    #[allow(dead_code)]
    pub async fn reconnect_holding(&mut self, index: usize, plans: Vec<[u8; 32]>) -> ServerMessage {
        let values = self.resumed(index);
        let current = values.is_none().then_some(self.viewers[index].positions);
        self.connect(index).await;
        self.subscribe(index, plans, values, current, true).await
    }

    /// Continues the same page on a session where neither side names
    /// `called-values` or `unanswered-events`, as with an earlier build of the
    /// browser or the server.
    #[allow(dead_code)]
    pub async fn reconnect_earlier(&mut self, index: usize) {
        self.reconnect_without(index, false).await;
    }

    /// Continues the same page on a session without `unanswered-events`.
    #[allow(dead_code)]
    pub async fn reconnect_without(&mut self, index: usize, called_values: bool) {
        let held = self.viewers[index].held.clone();
        let values = self.resumed(index);
        let current = values.is_none().then_some(self.viewers[index].positions);
        let url = format!("ws://{}/ws", self.addr);
        let mut features = vec!["base".into()];
        features.extend(called_values.then(|| "called-values".to_string()));
        let signer = self.viewers[index].signer;
        let (socket, _) = open_with_features(url, signer, browser(), None, features).await;
        self.replace(index, socket, u8::from(called_values)).await;
        self.subscribe(index, held, values, current, true).await;
    }

    /// Continues a page of `visit` on a new session of its person.
    #[allow(dead_code)]
    pub(super) async fn reconnect_at(&mut self, index: usize, at: ([u8; 32], [u8; 32]), view: u32) {
        let viewer = &mut self.viewers[index];
        viewer.socket.instance = at.1;
        viewer.page = Some((at.0, view));
        self.reconnect_holding(index, vec![]).await;
    }

    /// Continues a page on a new session, with `values` in place of its own.
    #[allow(dead_code)]
    pub async fn reconnect_stating(&mut self, index: usize, values: Vec<u8>) -> ServerMessage {
        let held = self.viewers[index].held.clone();
        self.connect(index).await;
        self.subscribe(
            index,
            held,
            Some((values, ReadOptions::default())),
            None,
            true,
        )
        .await
    }

    /// Connects a page again.
    async fn connect(&mut self, index: usize) {
        let viewer = &self.viewers[index];
        let socket = open_page(self.addr, viewer.signer, &viewer.chain).await;
        self.replace(index, socket, 3).await;
    }

    /// Replaces the connection of a page. Its server can offer `called-values`
    /// and `unanswered-events`.
    async fn replace(&mut self, index: usize, mut socket: Socket, event_values: u8) {
        if self.viewers[index].connected {
            self.disconnect(index).await;
        }
        let viewer = &mut self.viewers[index];
        viewer.connected = true;
        socket.instance = viewer.socket.instance;
        socket.space = std::mem::take(&mut viewer.socket.space);
        viewer.socket = socket;
        viewer.identify();
        viewer.offer_event_values(event_values);
    }

    /// Asks for the current version with the values that the tab brings to it.
    /// A `fresh` connection has not delivered anything yet.
    async fn subscribe(
        &mut self,
        index: usize,
        plans: Vec<[u8; 32]>,
        values: Option<(Vec<u8>, ReadOptions)>,
        positions: Option<Positions>,
        fresh: bool,
    ) -> ServerMessage {
        let viewer = &mut self.viewers[index];
        viewer.request += 1;
        let (session_values, options) = values.unwrap_or_default();
        let (space, view) = viewer.page.unwrap_or((installed::id(SPACE), self.root));
        let request = SubscribeMessage {
            sub_id: viewer.subscription,
            request_id: viewer.request,
            space: space.to_vec(),
            instance: viewer.socket.instance.to_vec(),
            view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: plans,
            positions,
            include_changes: false,
            session_values,
        };
        let bytes = request.encode_read(&options).unwrap();
        viewer
            .socket
            .send(Message::Binary(bytes.into()))
            .await
            .unwrap();
        let message = receive(&mut viewer.socket).await;
        let mode = match &message {
            ServerMessage::First(first) => {
                viewer.positions = first.positions;
                u8::from(fresh)
            }
            // A page whose rows are current gets only what changed since.
            ServerMessage::Frame(frame) => {
                viewer.advance(frame);
                2
            }
            _ => panic!("Expected a page, got {message:?}"),
        };
        viewer.deliver(&message, mode);
        message
    }

    /// Continues the page of a viewer that has left. Returns whether the server
    /// sent only what the page had missed.
    #[allow(dead_code)]
    pub async fn returns(&mut self, viewer: Viewer) -> bool {
        self.viewers.push(viewer);
        let index = self.viewers.len() - 1;
        let plans = vec![self.hash.0];
        let answer = self.reconnect_holding(index, plans).await;
        matches!(answer, ServerMessage::Frame(_))
    }

    /// Returns whether the page sends `text` to a new session of `signer`.
    pub async fn receives(&self, signer: u8, text: &str) -> bool {
        carries(&ServerMessage::First(self.first(signer).await), text)
    }

    /// The page as the server sends it to a new session of `signer`.
    #[allow(dead_code)]
    pub async fn first(&self, signer: u8) -> FirstMessage {
        let page = connect_view(self.addr, SPACE, self.hash, signer, false, self.root);
        page.await.1
    }

    /// How often the server sent `text` to an open page.
    #[allow(dead_code)]
    pub fn times_received(&self, index: usize, text: &str) -> usize {
        times(&self.viewers[index].received, text)
    }

    /// Whether the server sent `text` to an open page.
    #[allow(dead_code)]
    pub fn received(&self, index: usize, text: &str) -> bool {
        holds(&self.viewers[index].received, text)
    }

    /// Whether the core told the renderer `text` since the last call.
    #[allow(dead_code)]
    pub fn commands_hold(&mut self, index: usize, text: &str) -> bool {
        holds(&std::mem::take(&mut self.viewers[index].commands), text)
    }

    /// Opens the page in a session of `signer` that reads for the first person,
    /// with a bound that names the second person. It admits the shared space
    /// and excludes the first person's private results. The server holds the
    /// Home of the first person, which says what is revoked.
    pub async fn read_for_the_first(&mut self, signer: u8) -> usize {
        let reads = vec![key(self.viewers[1].signer).did().clone()];
        let socket = Self::reader(self.addr, signer, Some(reads)).await;
        let instance = self.viewers[0].socket.instance.to_vec();
        let space = installed::id(SPACE).to_vec();
        let (socket, first) = subscription(socket, space, instance, false, self.root).await;
        self.viewers.push(Viewer::start(socket, first, signer));
        self.viewers.len() - 1
    }

    /// Opens the page of a provider as a profile of the first person does. The
    /// session of `signer` also reads what that person may read.
    #[allow(dead_code)]
    pub async fn watch_as_profile(&mut self, name: &str, signer: u8) -> usize {
        let (instance, view) = self.providers[name];
        let socket = Self::reader(self.addr, signer, None).await;
        let space = installed::id(SPACE).to_vec();
        let (socket, first) = subscription(socket, space, instance.to_vec(), false, view).await;
        self.viewers.push(Viewer::start(socket, first, signer));
        self.viewers.len() - 1
    }

    /// Opens a session of `signer` that reads for the first person, up to what
    /// the people in `reads` may read.
    async fn reader(
        addr: SocketAddr,
        signer: u8,
        reads: Option<Vec<commonfabric_core_identity::MlDsa65Did>>,
    ) -> Socket {
        use commonfabric_core_identity::{Covered, ReadDelegation, ReadsFor, Role, Scope};
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let now = now.as_millis() as u64;
        let scope = Scope {
            spaces: Covered::All,
            role: Role::Reader,
            further: false,
            verbs: Covered::Only(vec![]),
            reads,
        };
        let grant = ReadDelegation::issue(
            &key(1),
            key(signer).did().clone(),
            Some(key(99).did().clone()),
            ReadsFor,
            scope,
            now - 1000,
            Some(now + 600_000),
        )
        .unwrap()
        .encode()
        .unwrap();
        let url = format!("ws://{addr}/ws");
        let opened = open_with_reader(url, signer, browser(), Some(&grant)).await;
        opened.0
    }

    /// Waits until the server ends a page's connection. Before that, the page
    /// may only get the notice of it.
    #[allow(dead_code)]
    pub async fn ended(&mut self, index: usize) {
        let socket = &mut self.viewers[index].socket;
        loop {
            match timeout(LIMIT, socket.next())
                .await
                .expect("The connection stayed open")
            {
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => {}
                Some(Ok(Message::Binary(bytes)))
                    if matches!(Control::decode(&bytes), Some(Control::Closing { .. })) => {}
                None | Some(Ok(Message::Close(_)) | Err(_)) => return,
                message => panic!("Expected the end of the connection, got {message:?}"),
            }
        }
    }

    /// Takes the last viewer off the network, and keeps its page.
    #[allow(dead_code)]
    pub async fn go_offline(&mut self) -> Offline {
        let mut viewer = self.viewers.pop().unwrap();
        viewer.socket.close(None).await.unwrap();
        Offline(viewer)
    }

    /// Continues the page of a viewer that was offline, as the last one.
    #[allow(dead_code)]
    pub async fn come_back(&mut self, viewer: Offline) {
        self.viewers.push(viewer.0);
        self.reconnect(self.viewers.len() - 1).await;
    }

    /// Closes the last viewer's connection. Its page stays open.
    pub async fn leave(&mut self) -> Viewer {
        let mut viewer = self.viewers.pop().unwrap();
        viewer.socket.close(None).await.unwrap();
        viewer
    }

    /// Why the server refuses the page to a new session of this signer, if it does.
    pub async fn refusal(&self, signer: u8) -> Option<Refusal> {
        let mut socket = authenticate(self.addr, SPACE, signer).await;
        let prefix = format!("/spaces/{}", hex(&[SPACE; 32]));
        let instance = bootstrap(self.addr, &prefix, Some(self.hash)).await;
        let request = ClientMessage::Subscribe(SubscribeMessage {
            sub_id: 1,
            request_id: 1,
            space: installed::id(SPACE).to_vec(),
            instance: instance.to_vec(),
            view: self.root,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        });
        socket
            .send(Message::Binary(request.encode().unwrap().into()))
            .await
            .unwrap();
        match receive(&mut socket).await {
            ServerMessage::First(_) => None,
            ServerMessage::Refusal(reply) => Some(reply.reason),
            reply => panic!("Expected a page or a refusal, got {reply:?}"),
        }
    }

    pub async fn shutdown(self) {
        self.stop().await;
    }

    pub(super) async fn stop(self) -> tempfile::TempDir {
        drop(self.viewers);
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
        self._dir
    }
}
