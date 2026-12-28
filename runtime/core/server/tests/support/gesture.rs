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
use commonfabric_core_server::{HostResult, protocol::*};
use commonfabric_core_store::{
    binding::Store,
    members::{Role, Subject},
};
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::{sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::tungstenite::Message;

const SPACE: u8 = 7;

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
    connected: bool,
    core: Core,
    renderer: Renderer,
    view: View,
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
}

/// Whether `bytes` contain `text` in the encoding of rows and commands.
fn holds(bytes: &[u8], text: &str) -> bool {
    let text: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.windows(text.len()).any(|part| part == text)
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
            connected: true,
            core: Core::default(),
            renderer: Renderer::new(),
            view: View::default(),
            request: first.request_id,
            subscription: first.sub_id,
            positions: first.positions,
            held: vec![],
            delivered: 0,
            received: vec![],
            commands: vec![],
        };
        viewer.offer_called_values(true);
        viewer.deliver(&ServerMessage::First(first), 0);
        viewer
    }

    /// Says to the core whether the server offers `called-values`, as the host
    /// of a page does.
    fn offer_called_values(&mut self, offered: bool) {
        let mut control = b"CRAB\x01\x48\x05\0\0\0".to_vec();
        control.extend([u8::from(offered), 0, 0, 0, 0]);
        assert!(success(&self.core.deliver(&control)).is_empty());
    }

    fn paint(&mut self, op: u8, reply: Vec<u8>) -> Option<EventMessage> {
        self.commands.extend(&reply);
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

    /// Hands a message to the core with its delivery number, which counts
    /// neither a nonce nor a new session. `mode` is the tag's high nibble.
    fn deliver(&mut self, message: &ServerMessage, mode: u8) {
        self.delivered += 1;
        let mut bytes = message.encode().unwrap();
        self.received.extend(&bytes);
        bytes[5] |= mode << 4;
        bytes[10..18].copy_from_slice(&self.delivered.to_le_bytes());
        let reply = self.core.deliver(&bytes);
        // The delivery number, a count, and the hashes.
        let (count, hashes) = success(&reply)[8..].split_first_chunk().unwrap();
        if matches!(message, ServerMessage::First(_)) {
            let count = u32::from_le_bytes(*count) as usize;
            self.held = hashes.as_chunks::<32>().0[..count].to_vec();
        }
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
    providers: BTreeMap<String, ([u8; 32], u32)>,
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

    /// Stops the server and returns the owner of each stored row of a relation.
    /// The name is the one in the plan's lock.
    pub async fn stored_owners(self, plan: &CompiledPlan, relation: &str) -> Vec<[u8; 32]> {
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
        let rows = store.read(|s| s.scan_relation(relation)).unwrap();
        rows.into_iter().map(|row| row.owner).collect()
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
        // The parts that the reader draws. A link comes after those that it uses.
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

    /// Saves an edit of the pattern, and opens each page again with its plan.
    #[allow(dead_code)]
    pub async fn edit(&mut self, source: &str, lock: PlanLock, revision: u64) {
        let pages = std::mem::take(&mut self.viewers);
        let signers: Vec<_> = pages.into_iter().map(|page| page.signer).collect();
        save_pattern(self.addr, installed::id(SPACE), &lock, revision, source).await;
        let modules = [("main.tsx".into(), source.into())].into();
        let plan = compile_locked(modules, Some(lock));
        self.root = plan.updated_lock.views.active[&format!("{}.[UI]", plan.root)];
        self.hash = PlanHash(plan.plan_hash);
        for signer in signers {
            let page = Viewer::open(self.addr, self.hash, self.root, signer).await;
            self.viewers.push(page);
        }
    }

    /// Subscribe directly to the installed provider, independently of the reader.
    pub async fn watch_provider(&mut self, name: &str, signer: u8) -> usize {
        let (instance, view) = self.providers[name];
        let socket = authenticate_url(format!("ws://{}/ws", self.addr), signer).await;
        let (socket, first) = subscription(
            socket,
            key(SPACE).did().digest().to_vec(),
            instance.to_vec(),
            false,
            view,
        )
        .await;
        self.viewers.push(Viewer::start(socket, first, signer));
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

    /// Delivers frames to a viewer until its view passes `done`.
    #[allow(dead_code)]
    pub(super) async fn wait(&mut self, index: usize, done: impl Fn(&View) -> bool) {
        while !done(&self.viewers[index].view) {
            self.viewers[index].frame().await;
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
        let viewer = &mut self.viewers[actor];
        let encoded = viewer.renderer.request(b'G', &gesture.select(&viewer.view));
        self.predict(actor, encoded)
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

    fn predict(&mut self, actor: usize, encoded: Vec<u8>) -> Submission {
        let viewer = &mut self.viewers[actor];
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
            // Changes of other people can come before the answer.
            let frame = loop {
                let frame = viewer.frame().await;
                if !frame.outcomes.is_empty() {
                    break frame;
                }
            };
            let [receipt] = frame.outcomes.as_slice() else {
                panic!("Expected one settlement, got {:?}", frame.outcomes)
            };
            assert_eq!(receipt.client_event_id, event.client_event_id);
            outcome = Some(receipt.kind.clone());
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

    /// Returns what the page would bring to a new session, or nothing if it
    /// reads no value of its own.
    #[allow(dead_code)]
    pub fn resumed_values(&mut self, index: usize) -> Option<Vec<u8>> {
        let viewer = &mut self.viewers[index];
        let reply = viewer.core.deliver(b"CRAB\x01\x47\0\0\0\0");
        match success(&reply) {
            [] => None,
            // A count of one, the subscription's number, the values, and what
            // the page states about them.
            edits => {
                assert_eq!(edits[..4], 1u32.to_le_bytes());
                assert_eq!(edits[4..8], viewer.subscription.to_le_bytes());
                let (length, edits) = edits[8..].split_first_chunk().unwrap();
                Some(edits[..u32::from_le_bytes(*length) as usize].to_vec())
            }
        }
    }

    /// Sends an event and loses the connection with the reply to it.
    #[allow(dead_code)]
    pub async fn lose_reply(&mut self, submission: &Submission) {
        let viewer = &mut self.viewers[submission.actor];
        let event = submission.event.clone().unwrap();
        viewer.send(ClientMessage::Event(event)).await;
        receive(&mut viewer.socket).await;
        self.reconnect(submission.actor).await;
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
        let socket = authenticate(self.addr, SPACE, self.viewers[index].signer).await;
        self.viewers[index].offer_called_values(true);
        self.resume(index, socket, installed::id(SPACE), self.root, plans)
            .await
    }

    /// Continues the same page on a session where neither side names
    /// `called-values`, as with an earlier build of the browser or the server.
    #[allow(dead_code)]
    pub async fn reconnect_earlier(&mut self, index: usize) {
        let url = format!("ws://{}/ws", self.addr);
        let socket = authenticate_earlier(url, self.viewers[index].signer).await;
        self.viewers[index].offer_called_values(false);
        let held = self.viewers[index].held.clone();
        self.resume(index, socket, installed::id(SPACE), self.root, held)
            .await;
    }

    /// Continues a page of `visit` on a new session of its person.
    #[allow(dead_code)]
    pub(super) async fn reconnect_at(&mut self, index: usize, at: ([u8; 32], [u8; 32]), view: u32) {
        let url = format!("ws://{}/ws", self.addr);
        let socket = authenticate_url(url, self.viewers[index].signer).await;
        self.viewers[index].socket.instance = at.1;
        self.resume(index, socket, at.0, view, vec![]).await;
    }

    #[allow(dead_code)]
    async fn resume(
        &mut self,
        index: usize,
        mut socket: Socket,
        space: [u8; 32],
        view: u32,
        plans: Vec<[u8; 32]>,
    ) -> ServerMessage {
        let values = self.resumed_values(index);
        if self.viewers[index].connected {
            self.disconnect(index).await;
        }
        let viewer = &mut self.viewers[index];
        viewer.connected = true;
        let positions = values.is_none().then_some(viewer.positions);
        let session_values = values.unwrap_or_default();
        socket.instance = viewer.socket.instance;
        viewer.socket = socket;
        viewer.request += 1;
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
        viewer.send(ClientMessage::Subscribe(request)).await;
        let message = receive(&mut viewer.socket).await;
        let mode = match &message {
            ServerMessage::First(first) => {
                viewer.positions = first.positions;
                1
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

    /// Closes the last viewer's connection.
    pub async fn leave(&mut self) {
        let mut viewer = self.viewers.pop().unwrap();
        viewer.socket.close(None).await.unwrap();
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
