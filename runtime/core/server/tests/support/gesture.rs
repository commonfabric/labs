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

use commonfabric_core_abi::Core;
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, compile_in_process,
    isolated::{read_frame, write_frame},
};
use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_server::{HostResult, protocol::*};
use futures_util::SinkExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::tungstenite::Message;

const SPACE: u8 = 7;

/// Compiles an inline entry. Multi-file tests can pass their own CompiledPlan to install.
pub fn compile(source: &str) -> CompiledPlan {
    match compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        lock_mode: LockMode::Init,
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
    events: Vec<String>,
}

/// A snapshot in DOM order, including any refusal in this render batch.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct View {
    elements: Vec<Element>,
    pub refused: bool,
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

/// Immediate DOM and outbound message before any network round trip.
pub struct Submission {
    actor: usize,
    pub predicted: View,
    pub event: Option<EventMessage>,
}

/// The actor's submission and correlated server outcome. Local gestures have no outcome.
pub struct Delivery {
    pub submission: Submission,
    pub outcome: Option<Outcome>,
    pub broadcasts: usize,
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

struct Viewer {
    signer: u8,
    socket: Socket,
    core: Core,
    renderer: Renderer,
    view: View,
    request: u32,
    subscription: u32,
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

    fn start(socket: Socket, first: FirstMessage, signer: u8) -> Self {
        let mut viewer = Self {
            signer,
            socket,
            core: Core::default(),
            renderer: Renderer::new(),
            view: View::default(),
            request: first.request_id,
            subscription: first.sub_id,
        };
        viewer.deliver(&ServerMessage::First(first));
        viewer
    }

    fn paint(&mut self, op: u8, reply: Vec<u8>) -> Option<EventMessage> {
        self.view = serde_json::from_slice(&self.renderer.request(op, success(&reply))).unwrap();
        let bytes = self.renderer.read();
        if bytes.is_empty() {
            return None;
        }
        let ClientMessage::Event(event) = ClientMessage::decode(&bytes).unwrap() else {
            panic!("Expected a browser event")
        };
        Some(event)
    }

    fn deliver(&mut self, message: &ServerMessage) {
        success(&self.core.deliver(&message.encode().unwrap()));
        let batch = self.core.tick(&timed(b"CRAB\x01".to_vec()));
        assert!(self.paint(b'T', batch).is_none());
    }

    async fn send(&mut self, message: ClientMessage) {
        self.socket
            .send(Message::Binary(message.encode().unwrap().into()))
            .await
            .unwrap();
    }

    async fn frame(&mut self) -> FrameMessage {
        let message = timeout(LIMIT, receive(&mut self.socket))
            .await
            .expect("Missing server frame");
        self.deliver(&message);
        let ServerMessage::Frame(frame) = message else {
            panic!("Expected a frame, got {message:?}")
        };
        frame
    }

    /// A peer may have no visible delta. A correlated window reply bounds its
    /// stream without a sleep. Count only unsolicited frames as broadcasts.
    async fn sync(&mut self) -> usize {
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

/// A single installed space with independently authenticated viewers in caller order.
pub struct Harness {
    addr: SocketAddr,
    hash: PlanHash,
    root: u32,
    viewers: Vec<Viewer>,
    stop: oneshot::Sender<()>,
    task: JoinHandle<HostResult<()>>,
    _dir: tempfile::TempDir,
}

impl Harness {
    /// Serve one space with plan defaults. Signers are test key seeds and
    /// can repeat to open independent sessions for the same principal.
    pub async fn install(plan: CompiledPlan, signers: &[u8]) -> Self {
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
        let unbound: Vec<_> = inputs
            .iter()
            .filter_map(|&[i, r, f]| {
                verified
                    .inputs
                    .get(&commonfabric_core_ir::plan::InputId(i))
                    .is_some_and(|def| def.wish.is_some())
                    .then_some((r, f))
            })
            .collect();
        inputs.retain(|[_, r, f]| !unbound.contains(&(*r, *f)));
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
        let (addr, stop, task) = installed::serve(&path).await;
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

            _dir: dir,
        }
    }

    pub fn view(&self, index: usize) -> &View {
        &self.viewers[index].view
    }

    /// Stage a gesture separately to model two users acting on the same baseline.
    pub fn submit(&mut self, actor: usize, gesture: Gesture<'_>) -> Submission {
        let viewer = &mut self.viewers[actor];
        let encoded = viewer.renderer.request(b'G', &gesture.select(&viewer.view));
        let reply = viewer.core.submit(&timed(encoded));
        let event = viewer.paint(b'S', reply);
        Submission {
            actor,
            predicted: viewer.view.clone(),
            event,
        }
    }

    /// Send a staged event once and drain each viewer's own frames. The
    /// server sends the outcome only to the originating session.
    pub async fn settle(&mut self, submission: Submission) -> Delivery {
        let mut broadcasts = 0;
        let mut outcome = None;
        if let Some(event) = &submission.event {
            let viewer = &mut self.viewers[submission.actor];
            viewer.send(ClientMessage::Event(event.clone())).await;
            let frame = viewer.frame().await;
            let [receipt] = frame.outcomes.as_slice() else {
                panic!("Expected one settlement, got {:?}", frame.outcomes)
            };
            assert_eq!(receipt.client_event_id, event.client_event_id);
            outcome = Some(receipt.kind.clone());
            for (index, peer) in self.viewers.iter_mut().enumerate() {
                if index != submission.actor {
                    broadcasts += peer.sync().await;
                }
            }
        }
        Delivery {
            submission,
            outcome,
            broadcasts,
        }
    }

    /// Dispatch, paint the immediate result, then settle any outbound event.
    pub async fn fire(&mut self, actor: usize, gesture: Gesture<'_>) -> Delivery {
        let submission = self.submit(actor, gesture);
        self.settle(submission).await
    }

    /// Reauthenticate the same principal with an empty client and DOM.
    pub async fn reload(&mut self, index: usize) {
        let viewer = &mut self.viewers[index];
        viewer.socket.close(None).await.unwrap();
        *viewer = Viewer::open(self.addr, self.hash, self.root, viewer.signer).await;
    }

    pub async fn shutdown(self) {
        drop(self.viewers);
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}
