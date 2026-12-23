//! A scripted gateway, a tool provider whose tools the tests define, and a
//! harness over both. No model is called and no network is used.

#![allow(dead_code)]

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use commonfabric_core_kernel as kernel;
use harness_loop::{
    BoxFuture, Call, Capture, Clock, ContextItem, Destinations, Fault, Gateway, GatewayFailure,
    Gateways, Harness, ModelRequest, ModelResponse, ModelSupport, Notices, OpenRequest, Opening,
    Options, Parts, Profiles, Provider, Providers, Purpose, Reference, RequestedCall, Setup,
    Surfaces, TurnStart,
};
use harness_records::{
    Attribution, Boundary, CallContext, CallId, CapturedCommand, Class, ContextReplacement,
    CredentialBinding, DescribedTool, Destination, Disposition, EffectClass, EnforcementMode,
    Event, EventBody, Health, Label, Limits, LoopTool, ModelChoice, ModelView, NetworkPosture,
    Notice, Profile, ProfileChoice, ProfileName, PromptEvidence, PromptPart, PromptRole,
    ProviderEntry, ProviderName, RunStatus, RunsIn, SessionId, Span, TerminalReport, Timestamp,
    ToolDescriptor, ToolEffect, ToolName, ToolOutcome, TrustKind, WireFormat,
    profile::ProviderSource,
};
use harness_store::{Faults, Store, StoreOptions};
use serde_json::{Map, Value, json};
use tokio::sync::{Notify, watch};

/// A label that only `user` may read.
pub fn secret(user: &str) -> Label {
    Label(kernel::Label {
        confidentiality: vec![vec![kernel::Atom::User(user.into())]],
        integrity: Vec::new(),
    })
}

/// What the scripted gateway does with one attempt.
pub enum Reply {
    Respond(Box<ModelResponse>),
    Fail(GatewayFailure),
    /// Begins a response, and fails before its end.
    Break(GatewayFailure),
    /// Waits until the request's run is canceled.
    Hang,
    /// Begins a response, and waits until the request's run is canceled.
    Stall,
}

/// A response the scripted gateway returns.
pub fn respond(response: ModelResponse) -> Reply {
    Reply::Respond(Box::new(response))
}

/// A response with text and no call.
pub fn says(text: &str) -> Reply {
    respond(ModelResponse {
        text: Some(text.into()),
        ..ModelResponse::default()
    })
}

/// A response that calls tools.
pub fn calls(calls: &[(&str, Value)]) -> Reply {
    respond(ModelResponse {
        calls: calls
            .iter()
            .map(|(tool, input)| RequestedCall {
                tool: (*tool).into(),
                input: input.clone(),
            })
            .collect(),
        ..ModelResponse::default()
    })
}

/// A failure of the gateway. `retry` says whether the request may be sent
/// again.
pub fn fails(class: Class, retry: bool) -> Reply {
    Reply::Fail(GatewayFailure {
        canceled: false,
        class,
        message: "The gateway failed.".into(),
        detail: Some("the operator's detail of the gateway".into()),
        retry_after_ms: retry.then_some(0),
        usage: None,
    })
}

/// One attempt the scripted gateway received.
#[derive(Clone, Debug)]
pub struct Seen {
    pub session: SessionId,
    pub attempt: String,
    pub purpose: Purpose,
    pub tools: Vec<String>,
    pub context: Vec<ContextItem>,
    pub attribution: Attribution,
    /// Everything of the request a model is shown, as text.
    pub shown: String,
    /// The bytes of each attachment the context names, in order, as the
    /// gateway read them from the request.
    pub attached: Vec<Vec<u8>>,
}

/// What a test runs when an attempt arrives.
pub type OnRequest = Box<dyn Fn(&Seen) + Send + Sync>;

/// A gateway that returns the replies a test wrote, in order.
pub struct Script {
    replies: Mutex<VecDeque<Reply>>,
    pub seen: Mutex<Vec<Seen>>,
    pub support: Mutex<ModelSupport>,
    /// Runs when an attempt arrives, before its reply.
    pub on_request: Mutex<Option<OnRequest>>,
}

impl Script {
    fn new() -> Self {
        Self {
            replies: Mutex::new(VecDeque::new()),
            seen: Mutex::new(Vec::new()),
            support: Mutex::new(ModelSupport {
                adapter: "scripted".into(),
                format: WireFormat::Responses,
                context_tokens: None,
                native_tools: Vec::new(),
                controls: Vec::new(),
                compacts: false,
                service: Label::default(),
                credential: CredentialBinding {
                    owner: "owner".into(),
                    source: "configuration".into(),
                    account: None,
                },
            }),
            on_request: Mutex::new(None),
        }
    }

    pub fn push(&self, replies: impl IntoIterator<Item = Reply>) {
        self.replies.lock().unwrap().extend(replies);
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    /// What the model was shown in each attempt, as text.
    pub fn shown(&self) -> Vec<String> {
        self.seen().into_iter().map(|seen| seen.shown).collect()
    }
}

impl Gateway for Script {
    fn support(&self) -> ModelSupport {
        self.support.lock().unwrap().clone()
    }

    fn send<'a>(
        &'a self,
        request: ModelRequest<'a>,
        parts: &'a dyn Parts,
    ) -> BoxFuture<'a, Result<ModelResponse, GatewayFailure>> {
        Box::pin(async move {
            let seen = Seen {
                session: request.session.clone(),
                attempt: request.attempt.to_string(),
                purpose: request.purpose,
                tools: request
                    .tools
                    .iter()
                    .map(|tool| tool.name.to_string())
                    .collect(),
                context: request.context.to_vec(),
                attribution: request.attribution.clone(),
                shown: format!(
                    "{:?}\n{:?}\n{:#?}",
                    request.instructions, request.tools, request.context
                ),
                attached: request
                    .context
                    .iter()
                    .flat_map(|item| match item {
                        ContextItem::Prompt { attachments, .. } => attachments.as_slice(),
                        ContextItem::Outcome { outcome, .. } => outcome
                            .view
                            .as_ref()
                            .map_or(&[][..], |view| view.attachments.as_slice()),
                        ContextItem::Model { .. } | ContextItem::Summary { .. } => &[],
                    })
                    .map(|attachment| request.attachments.read(&attachment.digest).unwrap())
                    .collect(),
            };
            if let Some(on_request) = &*self.on_request.lock().unwrap() {
                on_request(&seen);
            }
            self.seen.lock().unwrap().push(seen);
            let reply = self.replies.lock().unwrap().pop_front();
            if !matches!(reply, None | Some(Reply::Fail(_) | Reply::Hang)) {
                parts.arrived();
            }
            match reply {
                Some(Reply::Respond(response)) => {
                    if let Some(text) = &response.text {
                        parts.text(text);
                    }
                    Ok(*response)
                }
                Some(Reply::Fail(failure) | Reply::Break(failure)) => Err(failure),
                Some(Reply::Hang | Reply::Stall) => {
                    request.canceled.canceled().await;
                    Err(GatewayFailure::canceled())
                }
                None => Err(GatewayFailure {
                    canceled: false,
                    class: Class::gateway(),
                    message: "The script has no reply for this request.".into(),
                    detail: None,
                    retry_after_ms: None,
                    usage: None,
                }),
            }
        })
    }
}

/// What a kit tool returns for a call.
pub type Run = Arc<dyn Fn(&Call<'_>) -> Result<ToolOutcome, Fault> + Send + Sync>;

/// The child runs a consulting call asks for.
pub type Asks = Arc<dyn Fn(&Call<'_>) -> Vec<harness_loop::ChildRequest> + Send + Sync>;
/// What a consulting call returns, from its children's returns.
pub type Answers = Arc<dyn Fn(&[harness_loop::ChildReturn]) -> ToolOutcome + Send + Sync>;

/// How a kit tool behaves when it is invoked.
#[derive(Clone)]
pub enum Behavior {
    /// Returns at once.
    Return(Run),
    /// Waits until this many calls of the provider are in flight, and then
    /// returns as `Return` does.
    Overlap(usize, Run),
    /// Waits until the call's run is canceled.
    Hang,
    /// Returns `pending`, and its other outcome when the test settles it.
    Pending(Run),
    /// Asks the loop for the child runs the first function names, and then
    /// returns what the second makes of their returns (AGENT-57).
    Consult(Asks, Answers),
    /// Never returns the first time the provider is invoked for any call,
    /// as a call in flight when its process is killed, and returns as
    /// `Return` does afterwards.
    StallOnce(Run),
    /// Stores these bytes, of this media type, as a file of the session,
    /// and returns what `run` makes of the stored file.
    Store(
        Vec<u8>,
        String,
        Arc<dyn Fn(harness_records::FileRef) -> ToolOutcome + Send + Sync>,
    ),
}

/// One tool of the kit's provider.
#[derive(Clone)]
pub struct KitTool {
    pub descriptor: ToolDescriptor,
    pub label: Option<Label>,
    pub behavior: Behavior,
}

/// A descriptor for a tool that takes any object.
pub fn descriptor(name: &str, effect: ToolEffect) -> ToolDescriptor {
    ToolDescriptor {
        name: ToolName::new(name).unwrap(),
        title: name.into(),
        description: format!("The kit's tool {name}."),
        input_schema: json!({ "type": "object" }),
        effect,
        references: Vec::new(),
        concurrent: false,
        repeatable_for_ms: None,
        runs_in: RunsIn::Process,
        owes: Vec::new(),
        view_bytes: None,
    }
}

/// An outcome with a text view and a label.
pub fn outcome(text: &str, label: Option<Label>) -> ToolOutcome {
    ToolOutcome {
        label_assumed: false,
        disposition: Disposition::Ok,
        view: Some(ModelView {
            text: vec![Span::Text(text.into())],
            fields: None,
            field_referents: Vec::new(),
            attachments: Vec::new(),
        }),
        raw: None,
        label,
        referents: Vec::new(),
        usage: None,
        resources: Vec::new(),
        origin: None,
        receipts: Vec::new(),
        described: Vec::new(),
    }
}

/// A tool that returns `text` with no restriction on who may read it.
pub fn tool(name: &str, effect: ToolEffect, text: &str) -> KitTool {
    let text = text.to_owned();
    KitTool {
        descriptor: descriptor(name, effect),
        label: Some(Label::default()),
        behavior: Behavior::Return(Arc::new(move |_| {
            Ok(outcome(&text, Some(Label::default())))
        })),
    }
}

/// A tool that returns what `run` returns.
pub fn tool_with(
    descriptor: ToolDescriptor,
    run: impl Fn(&Call<'_>) -> Result<ToolOutcome, Fault> + Send + Sync + 'static,
) -> KitTool {
    KitTool {
        descriptor,
        label: Some(Label::default()),
        behavior: Behavior::Return(Arc::new(run)),
    }
}

/// One invocation the kit's provider received.
#[derive(Clone, Debug)]
pub struct Invoked {
    pub ifc: Option<harness_records::WriteLabel>,
    pub tool: String,
    pub input: Value,
    pub context: CallContext,
    pub references: Vec<Reference>,
    /// The order in which the invocation started and ended among all of
    /// the kit's.
    pub started: usize,
    pub ended: usize,
}

/// The state of the kit's provider, which every instance the factory makes
/// shares, as a tool endpoint outside the harness would hold it.
#[derive(Default)]
pub struct Kit {
    pub sinks: Mutex<HashMap<String, harness_records::Sink>>,
    pub tools: Mutex<Vec<KitTool>>,
    pub invoked: Mutex<Vec<Invoked>>,
    /// The calls the provider received, whether or not they ended.
    pub received: Mutex<Vec<(String, CallId)>>,
    stalled: std::sync::atomic::AtomicBool,
    pub outcome_asked: Mutex<Vec<CallId>>,
    pub canceled: Mutex<Vec<CallId>>,
    /// An outcome that becomes available only when cancellation arrives.
    pub on_cancel: Mutex<Option<ToolOutcome>>,
    /// Which cleanup operations never complete.
    pub hang_cancel: Mutex<bool>,
    pub hang_outcome: Mutex<bool>,
    pub openings: Mutex<Vec<(SessionId, String, Option<CallId>)>>,
    /// The atoms the provider lists in its session's ceiling (AGENT-60).
    pub listed: Mutex<Vec<commonfabric_core_kernel::Atom>>,
    /// The outcomes the provider holds by a call's identifier.
    pub outcomes: Mutex<HashMap<CallId, ToolOutcome>>,
    /// Whether the provider has forgotten the identifiers of its calls.
    pub forgetful: Mutex<bool>,
    /// Whether opening the provider fails.
    pub broken: Mutex<bool>,
    /// Whether the provider, once open, says it is not reachable.
    pub unreachable: Mutex<bool>,
    pub instances: AtomicUsize,
    /// How many times a session's providers were ended (TOOL-1).
    pub ended: AtomicUsize,
    /// Whether its calls are anonymous fetches (CFC §5.6.1).
    pub anonymous: std::sync::atomic::AtomicBool,
    /// Whether a message to the run interrupts its calls that consult.
    pub yields: std::sync::atomic::AtomicBool,
    /// Whether the provider says it is the host's own web fetcher.
    pub fetcher: std::sync::atomic::AtomicBool,
    in_flight: AtomicUsize,
    order: AtomicUsize,
    changed: Notify,
    settle: Notify,
    settled: Mutex<bool>,
}

impl Kit {
    pub fn invoked(&self) -> Vec<Invoked> {
        self.invoked.lock().unwrap().clone()
    }

    pub fn invoked_of(&self, tool: &str) -> Vec<Invoked> {
        self.invoked()
            .into_iter()
            .filter(|invoked| invoked.tool == tool)
            .collect()
    }

    /// Lets every pending call have its other outcome.
    pub fn settle(&self) {
        *self.settled.lock().unwrap() = true;
        self.settle.notify_waiters();
    }

    fn find(&self, tool: &ToolName) -> KitTool {
        self.tools
            .lock()
            .unwrap()
            .iter()
            .find(|held| &held.descriptor.name == tool)
            .cloned()
            .expect("the loop invokes only a tool the provider described")
    }
}

struct KitInstance(Arc<Kit>);

impl Provider for KitInstance {
    fn consults(&self, tool: &ToolName) -> bool {
        matches!(self.0.find(tool).behavior, Behavior::Consult(..))
    }

    fn consult<'a>(
        &'a self,
        call: Call<'a>,
        returns: &'a [harness_loop::ChildReturn],
    ) -> BoxFuture<'a, Result<harness_loop::Consulted, Fault>> {
        Box::pin(async move {
            let Behavior::Consult(asks, answers) = &self.0.find(call.tool).behavior else {
                return Ok(harness_loop::Consulted::Outcome(Box::new(
                    self.invoke(call).await?,
                )));
            };
            Ok(if returns.is_empty() {
                harness_loop::Consulted::Children(asks(&call))
            } else {
                harness_loop::Consulted::Outcome(Box::new(answers(returns)))
            })
        })
    }

    fn yields_to_messages(&self, tool: &ToolName) -> bool {
        self.consults(tool) && self.0.yields.load(Ordering::SeqCst)
    }

    fn listed(&self) -> Vec<commonfabric_core_kernel::Atom> {
        self.0.listed.lock().unwrap().clone()
    }

    fn records_fetches(&self) -> bool {
        self.0.fetcher.load(Ordering::SeqCst)
    }

    fn open<'a>(
        &'a self,
        opening: Opening<'a>,
    ) -> BoxFuture<'a, Result<Vec<DescribedTool>, Fault>> {
        Box::pin(async move {
            if *self.0.broken.lock().unwrap() {
                return Err(Fault {
                    boundary: Boundary::Tool,
                    class: Class::configuration(),
                    message: "The kit's provider does not open.".into(),
                    detail: Some("the operator's detail of the provider".into()),
                });
            }
            self.0.openings.lock().unwrap().push((
                opening.session.clone(),
                opening.profile.working_directory.clone(),
                opening.parent.map(|parent| parent.call.clone()),
            ));
            Ok(self
                .0
                .tools
                .lock()
                .unwrap()
                .iter()
                .map(|tool| DescribedTool {
                    sink: self
                        .0
                        .sinks
                        .lock()
                        .unwrap()
                        .get(tool.descriptor.name.as_str())
                        .cloned(),
                    descriptor: tool.descriptor.clone(),
                    label: tool.label.clone(),
                })
                .collect())
        })
    }

    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async {
            Health {
                reachable: !*self.0.unreachable.lock().unwrap(),
                detail: None,
            }
        })
    }

    fn authority(&self) -> Option<String> {
        Some("the kit".into())
    }

    fn effect_of(&self, _tool: &ToolName, input: &Value) -> EffectClass {
        if input.get("change").is_some() {
            EffectClass::Change
        } else {
            EffectClass::Read
        }
    }

    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async move {
            let kit = &self.0;
            let tool = kit.find(call.tool);
            let started = kit.order.fetch_add(1, Ordering::SeqCst);
            kit.received
                .lock()
                .unwrap()
                .push((call.tool.to_string(), call.context.call.clone()));
            kit.in_flight.fetch_add(1, Ordering::SeqCst);
            kit.changed.notify_waiters();
            let returned = match &tool.behavior {
                Behavior::Return(run) => run(&call),
                Behavior::Store(bytes, media_type, run) => call
                    .files
                    .put(bytes.clone(), Some(media_type.clone()))
                    .await
                    .map(|file| run(file)),
                Behavior::Overlap(count, run) => {
                    loop {
                        let changed = kit.changed.notified();
                        if kit.in_flight.load(Ordering::SeqCst) >= *count {
                            break;
                        }
                        tokio::time::timeout(LIMIT, changed)
                            .await
                            .unwrap_or_else(|_| {
                                panic!(
                                    "{} of {count} calls that may overlap were in flight",
                                    kit.in_flight.load(Ordering::SeqCst)
                                )
                            });
                    }
                    // The calls that overlap all see the count before any
                    // of them ends.
                    tokio::task::yield_now().await;
                    run(&call)
                }
                Behavior::StallOnce(run) => {
                    if !kit.stalled.swap(true, Ordering::SeqCst) {
                        std::future::pending::<()>().await;
                    }
                    run(&call)
                }
                Behavior::Hang => {
                    call.canceled.canceled().await;
                    Err(Fault {
                        boundary: Boundary::Tool,
                        class: Class::fault(),
                        message: "The call was canceled.".into(),
                        detail: None,
                    })
                }
                Behavior::Pending(_) => Ok(ToolOutcome::of(Disposition::Pending {
                    on: harness_records::PendingOn::Person,
                })),
                Behavior::Consult(_, answers) => Ok(answers(&[])),
            };
            kit.in_flight.fetch_sub(1, Ordering::SeqCst);
            let ended = kit.order.fetch_add(1, Ordering::SeqCst);
            kit.invoked.lock().unwrap().push(Invoked {
                ifc: call.ifc.cloned(),
                tool: call.tool.to_string(),
                input: call.input.clone(),
                context: call.context.clone(),
                references: call.references.to_vec(),
                started,
                ended,
            });
            if let Ok(returned) = &returned {
                kit.outcomes
                    .lock()
                    .unwrap()
                    .insert(call.context.call.clone(), returned.clone());
            }
            returned
        })
    }

    fn outcome<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<Option<ToolOutcome>, Fault>> {
        Box::pin(async move {
            let kit = &self.0;
            kit.outcome_asked
                .lock()
                .unwrap()
                .push(call.context.call.clone());
            if *kit.hang_outcome.lock().unwrap() {
                std::future::pending::<()>().await;
            }
            if *kit.forgetful.lock().unwrap() {
                return Ok(None);
            }
            Ok(kit
                .outcomes
                .lock()
                .unwrap()
                .get(&call.context.call)
                .cloned())
        })
    }

    fn settled<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async move {
            let kit = &self.0;
            loop {
                let settled = kit.settle.notified();
                if *kit.settled.lock().unwrap() {
                    break;
                }
                settled.await;
            }
            match kit.find(call.tool).behavior {
                Behavior::Pending(run) => run(&call),
                _ => unreachable!("only a pending tool is settled"),
            }
        })
    }

    fn cancel<'a>(&'a self, call: &'a CallId) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            self.0.canceled.lock().unwrap().push(call.clone());
            if let Some(outcome) = self.0.on_cancel.lock().unwrap().clone() {
                self.0
                    .outcomes
                    .lock()
                    .unwrap()
                    .insert(call.clone(), outcome);
            }
            if *self.0.hang_cancel.lock().unwrap() {
                std::future::pending::<()>().await;
            }
        })
    }

    fn anonymous_fetch(&self, _tool: &ToolName, input: &Value) -> Option<String> {
        self.0
            .anonymous
            .load(Ordering::SeqCst)
            .then(|| input["url"].as_str().unwrap_or_default().to_owned())
    }

    fn end(&self) -> BoxFuture<'_, ()> {
        self.0.ended.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {})
    }

    fn holds_beyond_process(&self) -> bool {
        true
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }
}

/// The configuration a test world is made from.
pub struct Config {
    pub profiles: BTreeMap<ProfileName, Profile>,
    pub kits: HashMap<String, Arc<Kit>>,
    pub gateways: HashMap<String, Arc<Script>>,
    /// The surfaces the configuration names.
    pub surfaces: Vec<String>,
    pub destinations: HashMap<String, Label>,
    pub options: Options,
}

impl Config {
    /// Writes each kit's tools into the entries that list no tool.
    fn allow_each_kits_tools(&mut self) {
        for entry in self
            .profiles
            .values_mut()
            .flat_map(|profile| &mut profile.providers)
            .filter(|entry| entry.tools.is_empty())
        {
            if let Some(kit) = self.kits.get(entry.name.as_str()) {
                entry.tools = kit
                    .tools
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|tool| tool.descriptor.name.clone())
                    .collect();
            }
        }
    }
}

impl Profiles for Config {
    fn profile(&self, name: &ProfileName) -> Option<Profile> {
        self.profiles.get(name).cloned()
    }
}

impl Providers for Config {
    fn provider(&self, entry: &ProviderEntry) -> Result<Arc<dyn Provider>, Fault> {
        let kit = self.kits.get(entry.name.as_str()).ok_or_else(|| Fault {
            boundary: Boundary::Configuration,
            class: Class::configuration(),
            message: "The configuration holds no such provider.".into(),
            detail: None,
        })?;
        kit.instances.fetch_add(1, Ordering::SeqCst);
        Ok(Arc::new(KitInstance(kit.clone())))
    }
}

impl Gateways for Config {
    fn gateway(
        &self,
        model: &ModelChoice,
        _credential_owner: Option<&str>,
    ) -> Result<Arc<dyn Gateway>, Fault> {
        match self.gateways.get(&model.gateway) {
            Some(script) if !model.model.is_empty() => Ok(script.clone()),
            _ => Err(Fault {
                boundary: Boundary::Configuration,
                class: Class::configuration(),
                message: "The configuration holds no such gateway or model.".into(),
                detail: None,
            }),
        }
    }
}

impl Surfaces for Config {
    fn capture(&self, _session: &SessionId, evidence: &PromptEvidence) -> Option<Capture> {
        let bound: kernel::PromptSlotBound = evidence.clone().into();
        self.surfaces
            .contains(&bound.influence.surface)
            .then(|| Capture {
                bound,
                floor: Vec::new(),
            })
    }
}

impl Destinations for Config {
    fn label(&self, destination: &Destination) -> Option<Label> {
        let name = match destination {
            Destination::OpenInternet {} => "open-internet",
            Destination::ToolEndpoint {} => "tool-endpoint",
            Destination::Site { site } => site,
        };
        self.destinations.get(name).cloned()
    }
}

/// A clock a test moves.
pub struct TestClock {
    now: watch::Sender<u64>,
    active: watch::Sender<u64>,
    /// How far each reading moves the clock.
    pub tick: AtomicU64,
}

impl TestClock {
    pub fn advance(&self, by: u64) {
        self.now.send_modify(|now| *now += by);
        self.active.send_modify(|active| *active += by);
    }

    /// Advances only wall-clock time, simulating OS sleep where monotonic
    /// active uptime pauses.
    pub fn advance_wall(&self, by: u64) {
        self.now.send_modify(|now| *now += by);
    }

    /// Advances only monotonic active time.
    pub fn advance_active(&self, by: u64) {
        self.active.send_modify(|active| *active += by);
    }
}

impl Clock for TestClock {
    fn now(&self) -> Timestamp {
        let tick = self.tick.load(Ordering::SeqCst);
        if tick > 0 {
            self.now.send_modify(|now| *now += tick);
            self.active.send_modify(|active| *active += tick);
        }
        Timestamp(*self.now.borrow())
    }

    fn at(&self, time: Timestamp) -> BoxFuture<'static, ()> {
        let mut now = self.now.subscribe();
        Box::pin(async move {
            // The sender lives as long as the test's world.
            let _ = now.wait_for(|now| *now >= time.0).await;
        })
    }

    fn active_ms(&self) -> u64 {
        *self.active.borrow()
    }

    fn at_active(&self, at_ms: u64) -> BoxFuture<'static, ()> {
        let mut active = self.active.subscribe();
        Box::pin(async move {
            let _ = active.wait_for(|now| *now >= at_ms).await;
        })
    }
}

/// What a test does when a run gives a notice.
pub type OnNotice = Box<dyn Fn(&Notice) + Send + Sync>;

/// Collects the notices of runs.
#[derive(Default)]
pub struct Collected(pub Mutex<Vec<Notice>>, pub Mutex<Option<OnNotice>>);

impl Notices for Collected {
    fn notice(&self, notice: Notice) {
        if let Some(act) = &*self.1.lock().unwrap() {
            act(&notice);
        }
        self.0.lock().unwrap().push(notice);
    }
}

/// A profile with one provider, `kit`, and the tool `finish`.
pub fn profile() -> Profile {
    Profile {
        prompt_confidentiality: None,
        instructions: Some("The instructions of the profile.".into()),
        model: ModelChoice {
            gateway: "gateway".into(),
            model: "model".into(),
            controls: Map::new(),
            native_tools: Vec::new(),
        },
        limits: Limits {
            model_requests: 50,
            tool_calls: 50,
            elapsed_ms: 3_600_000,
            output_bytes: 10 << 20,
            model_attempts: std::num::NonZeroU32::new(3).unwrap(),
            context_tokens: None,
            cost: None,
        },
        ceiling: Label::default(),
        enforcement: EnforcementMode::EnforceExplicit,
        context_replacement: ContextReplacement::Never {},
        providers: vec![entry("kit", TrustKind::Mediator)],
        loop_tools: vec![LoopTool::Finish],
        child_profiles: Vec::new(),
        mounts: Vec::new(),
        working_directory: "/".into(),
        network: NetworkPosture::None {},
        skills: Vec::new(),
        owes: Vec::new(),
        owed_reminders: None,
        attachments: None,
        idle_ms: None,
        pending_ms: None,
        task: None,
    }
}

/// A directory of this user alone, as a work root is (AGENT-37).
pub fn private_directory() -> tempfile::TempDir {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.tempdir().unwrap()
}

/// A profile's entry for a kit provider. It lists no tool, and a [`World`]
/// writes the tools of the kit into the entries of its configuration that
/// list none.
pub fn entry(name: &str, trust: TrustKind) -> ProviderEntry {
    ProviderEntry {
        name: ProviderName::from(name),
        source: ProviderSource::BuiltIn {
            provider: name.into(),
            settings: Map::new(),
        },
        trust,
        required: true,
        tools: Vec::new(),
        default_label: None,
        mediator: None,
        destination: None,
    }
}

/// A part of a prompt that states no label.
pub fn part(role: PromptRole, text: &str) -> PromptPart {
    PromptPart {
        role,
        content: text.into(),
        label: None,
        evidence: None,
    }
}

/// The evidence a surface binds for a direct command of `text`.
pub fn evidence(surface: &str, text: &str) -> PromptEvidence {
    static CAPTURES: AtomicU64 = AtomicU64::new(0);
    let capture = format!("capture-{}", CAPTURES.fetch_add(1, Ordering::Relaxed));
    captured(surface, text, &capture)
}

/// The evidence of the capture `capture` of `text` on `surface`.
pub fn captured(surface: &str, text: &str, capture: &str) -> PromptEvidence {
    PromptEvidence::direct_command(
        CapturedCommand {
            source: "prompt".into(),
            kernel_name: "kernel".into(),
            surface: surface.into(),
            subject: "alice".into(),
            capture: capture.into(),
            slot_digest: [7; 32],
            label: Label::default(),
        },
        text,
    )
}

/// A direct command with evidence from the surface `console`, which the
/// test configuration names.
pub fn command(text: &str) -> PromptPart {
    PromptPart {
        role: PromptRole::DirectCommand,
        content: text.into(),
        label: None,
        evidence: Some(evidence("console", text)),
    }
}

/// Starts `future` as a request of a caller that arrives now. The future is
/// polled once here, so what it does before it first waits is done when
/// this returns, and a task of the test's runtime carries it to its end.
pub fn arrive<T: Send + 'static>(
    future: impl Future<Output = T> + Send + 'static,
) -> tokio::task::JoinHandle<T> {
    let mut future = Box::pin(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    match future.as_mut().poll(&mut context) {
        std::task::Poll::Ready(value) => tokio::spawn(async move { value }),
        std::task::Poll::Pending => tokio::spawn(future),
    }
}

/// The tasks that carry a caller's messages, each with what the harness
/// answered.
pub type Messages = Arc<Mutex<Vec<tokio::task::JoinHandle<Result<(), harness_records::Failure>>>>>;

/// Sends `parts` to the session's run in flight when the scripted gateway
/// receives its next request: after that request was built, and before the
/// run reads the response. Returns the tasks that carry the messages.
pub fn message_at_next_request(
    world: &World,
    session: &SessionId,
    parts: Vec<PromptPart>,
) -> Messages {
    let sent = Arc::new(Mutex::new(Vec::new()));
    let tasks = sent.clone();
    let harness = world.harness.clone();
    let session = session.clone();
    let parts = Mutex::new(Some(parts));
    *world.script.on_request.lock().unwrap() = Some(Box::new(move |_| {
        let Some(parts) = parts.lock().unwrap().take() else {
            return;
        };
        let (harness, session) = (harness.clone(), session.clone());
        tasks.lock().unwrap().push(arrive(async move {
            harness.message(&session, parts, &Label::default()).await
        }));
    }));
    sent
}

/// How long a test waits for something its harness does. A test that passes
/// never waits this long, since each wait ends on what it waits for.
pub const LIMIT: Duration = Duration::from_secs(60);

/// Yields to the other tasks of the test until `done` holds of what `state`
/// returns, and returns that. A wait that passes [`LIMIT`] fails the test
/// with the state it last saw.
pub async fn until<S: std::fmt::Debug>(state: impl Fn() -> S, done: impl Fn(&S) -> bool) -> S {
    let started = Instant::now();
    loop {
        let seen = state();
        if done(&seen) {
            return seen;
        }
        assert!(
            started.elapsed() < LIMIT,
            "the test waited {LIMIT:?}, and last saw {seen:?}"
        );
        tokio::task::yield_now().await;
    }
}

impl World {
    /// Waits until the run in flight of `session` awaits a call.
    pub async fn awaiting(&self, session: &SessionId) {
        until(
            || {
                let kinds: Vec<_> = self
                    .events(session)
                    .iter()
                    .map(|event| event.body.kind())
                    .collect();
                (self.harness.view(session), kinds)
            },
            |(view, _)| {
                view.as_ref()
                    .is_some_and(|view| matches!(view.status, RunStatus::Awaiting { .. }))
            },
        )
        .await;
    }

    /// Waits until the gateway has received a request.
    pub async fn requested(&self) {
        until(|| self.script.seen().len(), |seen| *seen > 0).await;
    }

    /// Waits until the kit's provider has received a call of `tool`, or of
    /// any tool where none is named.
    pub async fn called(&self, tool: Option<&str>) {
        until(
            || {
                let received = self.kit.received.lock().unwrap();
                received
                    .iter()
                    .map(|(name, _)| name.clone())
                    .collect::<Vec<_>>()
            },
            |names| match tool {
                Some(tool) => names.iter().any(|name| name == tool),
                None => !names.is_empty(),
            },
        )
        .await;
    }
}

/// A harness over a store in a directory of its own.
pub struct World {
    pub harness: Harness,
    pub store: Store,
    pub config: Arc<Config>,
    pub script: Arc<Script>,
    pub kit: Arc<Kit>,
    pub clock: Arc<TestClock>,
    pub notices: Arc<Collected>,
    root: PathBuf,
    _directory: Option<tempfile::TempDir>,
}

impl World {
    /// A world whose profile `main` is `profile`, with the kit's tools
    /// `tools`.
    pub fn new(profile: Profile, tools: Vec<KitTool>) -> Self {
        Self::with(profile, tools, |_| {})
    }

    pub fn with(profile: Profile, tools: Vec<KitTool>, change: impl FnOnce(&mut Config)) -> Self {
        let kit = Arc::new(Kit::default());
        *kit.tools.lock().unwrap() = tools;
        let script = Arc::new(Script::new());
        let mut config = Config {
            profiles: BTreeMap::from([(ProfileName::from("main"), profile)]),
            kits: HashMap::from([("kit".to_owned(), kit.clone())]),
            gateways: HashMap::from([("gateway".to_owned(), script.clone())]),
            surfaces: vec!["console".into()],
            destinations: HashMap::new(),
            options: Options::default(),
        };
        change(&mut config);
        config.allow_each_kits_tools();
        let directory = private_directory();
        let root = directory.path().to_owned();
        let config = Arc::new(config);
        let clock = Arc::new(TestClock {
            now: watch::channel(1_000).0,
            active: watch::channel(1_000).0,
            tick: AtomicU64::new(0),
        });
        let notices = Arc::new(Collected::default());
        let (store, harness) = assemble(&root, &config, &clock, &notices, None);
        Self {
            harness,
            store,
            config,
            script,
            kit,
            clock,
            notices,
            root,
            _directory: Some(directory),
        }
    }

    /// Ends this process's hold on the store and opens it again, as a new
    /// process does. `halt_after_events` stops the new store's writer after
    /// that many more events.
    pub fn restart(&mut self, halt_after_events: Option<u64>) {
        // The store is opened by one process at a time, so the old one is
        // dropped before the new one is opened.
        let (store, harness) = {
            let placeholder = private_directory();
            let (store, harness) = assemble(
                placeholder.path(),
                &self.config,
                &self.clock,
                &self.notices,
                None,
            );
            self.store = store;
            self.harness = harness;
            assemble(
                &self.root,
                &self.config,
                &self.clock,
                &self.notices,
                halt_after_events,
            )
        };
        self.store = store;
        self.harness = harness;
    }

    /// Restarts as `restart` does, with a configuration changed by
    /// `change`.
    pub fn reconfigure(&mut self, change: impl FnOnce(&mut Config)) {
        let mut config = Config {
            profiles: self.config.profiles.clone(),
            kits: self.config.kits.clone(),
            gateways: self.config.gateways.clone(),
            surfaces: self.config.surfaces.clone(),
            destinations: self.config.destinations.clone(),
            options: self.config.options.clone(),
        };
        change(&mut config);
        config.allow_each_kits_tools();
        self.config = Arc::new(config);
        self.restart(None);
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn request(&self, session: &str) -> OpenRequest {
        OpenRequest {
            session: session.into(),
            profile: ProfileChoice::Name("main".into()),
            prompt_confidentiality: None,
            idempotency_key: None,
            credential_owner: None,
            attribution: Attribution::default(),
            caller: None,
            workspace: "/workspace".into(),
            salt: Some([9; 32]),
            child_profiles: BTreeMap::new(),
        }
    }

    /// Opens the session `session` from the profile `main`.
    pub async fn open(&self, session: &str) -> SessionId {
        self.harness
            .open(self.request(session))
            .await
            .unwrap()
            .session
    }

    /// Starts a turn and carries its run to its terminal state.
    pub async fn turn(&self, session: &SessionId, parts: Vec<PromptPart>) -> TerminalReport {
        self.harness
            .start(
                session,
                TurnStart {
                    parts,
                    ..TurnStart::default()
                },
            )
            .await
            .unwrap();
        self.harness.drive(session).await.unwrap()
    }

    /// The durable events of a session.
    pub fn events(&self, session: &SessionId) -> Vec<Event> {
        self.store.events(session, 0, 1 << 30).unwrap()
    }

    /// The durable outcomes of a session's tool calls, in order.
    pub fn outcomes(&self, session: &SessionId) -> Vec<harness_records::ToolCallOutcome> {
        self.events(session)
            .into_iter()
            .filter_map(|event| match event.body {
                EventBody::ToolCallOutcome(outcome) => Some(*outcome),
                _ => None,
            })
            .collect()
    }

    /// The durable decisions of a session, in order.
    pub fn decisions(&self, session: &SessionId) -> Vec<harness_records::Decision> {
        self.events(session)
            .into_iter()
            .filter_map(|event| match event.body {
                EventBody::Decision(decision) => Some(decision),
                _ => None,
            })
            .collect()
    }
}

fn assemble(
    root: &Path,
    config: &Arc<Config>,
    clock: &Arc<TestClock>,
    notices: &Arc<Collected>,
    halt_after_events: Option<u64>,
) -> (Store, Harness) {
    let store = Store::open(
        root,
        StoreOptions {
            sync: false,
            faults: Faults {
                halt_after_events,
                ..Faults::default()
            },
            ..StoreOptions::default()
        },
    )
    .unwrap();
    let harness = Harness::new(Setup {
        store: store.clone(),
        providers: config.clone(),
        gateways: config.clone(),
        profiles: config.clone(),
        surfaces: config.clone(),
        destinations: config.clone(),
        notices: notices.clone(),
        clock: clock.clone(),
        options: config.options.clone(),
    });
    (store, harness)
}

/// The text the model is shown for an outcome of the call at `index` among
/// the outcomes in `context`.
pub fn shown_outcomes(context: &[ContextItem]) -> Vec<(Disposition, String)> {
    context
        .iter()
        .filter_map(|item| match item {
            ContextItem::Outcome { outcome, .. } => Some((
                outcome.disposition.clone(),
                outcome
                    .view
                    .as_ref()
                    .map(|view| view.text.clone())
                    .unwrap_or_default(),
            )),
            _ => None,
        })
        .collect()
}
