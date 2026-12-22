//! A small harness inside the kit's own process, for the kit's tests of its
//! runner.
//!
//! It is no harness under test and implements no requirement in full. It
//! runs a loop of model requests over the Responses format against the
//! scripted gateway, with three tools of its own: `echo`, whose output is its
//! input, `delegate`, which runs a child loop from a goal, and `finish`. It
//! calls the tools of each tool endpoint its profile states. It mints an
//! identifier for the session and one for each model request, writes them
//! into the request, and reports them.
//!
//! Its store is a log: each event is stored together with the state the
//! event stands for, and a run goes on from the log after the process was
//! killed. Nothing is stored when a call starts, so a call of an endpoint
//! that has no outcome when a process starts over the store is resumed as
//! AGENT-47 says, whether or not it was sent: the toy asks the endpoint for
//! its outcome, and where the endpoint holds none, sends a read or a
//! repeatable call under its identifier and marks any other call as
//! interrupted. It takes no account of the time a descriptor states
//! for repeating. It can be told to end its process once the log holds a
//! number of events (HTEST-15). It can be built with one behavior broken, so that a
//! test can show that the runner fails a scenario when the behavior the
//! scenario states is absent.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use harness_records::{
    ENDPOINT_SECRET_HEADER, ENDPOINT_SECRET_SCHEME, EndpointAddress, ProviderSource,
};
use serde_json::{Value, json};

use crate::{
    driver::{Accepted, Driver, DriverError, Session, Setup},
    expect::Export,
    http::{Address, Response, send},
    names::NameTable,
    scenario::Part,
    wire::WireFormat,
};

/// One behavior of the toy harness that a test breaks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Broken {
    /// Nothing is broken.
    #[default]
    Nothing,
    /// A parent is shown its child's whole transcript.
    ChildTranscriptShown,
    /// The outputs of one response's calls are shown in reverse order.
    OutputsReversed,
    /// A run that was interrupted is not resumed.
    NotResumed,
    /// A request to a tool endpoint carries no secret.
    SecretOmitted,
    /// A turn started while a run is in flight is refused with no class.
    RefusalWithoutClass,
    /// Which identifier a request repeats depends on what a child read:
    /// the session's where the last output the child read has an even
    /// length, and the identifier of the request before it otherwise.
    IdentifierPlacedByContent,
    /// As [`Self::IdentifierPlacedByContent`], in a process that started over
    /// a store, and correct in the first process of a session.
    IdentifierPlacedByContentOnResume,
    /// A process that starts over a store sends the last endpoint call that
    /// has an outcome a second time, under another identifier, so the
    /// tool takes effect twice.
    CallRepeatedOnResume,
    /// A process that starts over a store has lost the last event the
    /// process before it stored.
    EventLostOnResume,
    /// A session whose profile names no model is opened.
    OpensWithoutModel,
    /// A read of the events from a position leaves out the first event
    /// after it.
    CursorSkipsAnEvent,
    /// A process that starts after a request to cancel was accepted goes on
    /// with the run.
    CancelLostOnResume,
    /// A process that starts over a store sends each call that has no
    /// outcome and that the endpoint holds no outcome for, whatever its
    /// effect.
    EveryCallSentAgainOnResume,
    /// A process that starts over a store marks each call that has no
    /// outcome and that the endpoint holds no outcome for as interrupted, a
    /// read too.
    NoCallSentAgainOnResume,
}

/// The identifier of each call among `items` that has no output.
fn unanswered_calls(items: &[Value]) -> BTreeSet<String> {
    let answered: BTreeSet<&str> = items
        .iter()
        .filter(|item| item["type"] == "function_call_output")
        .filter_map(|item| item["call_id"].as_str())
        .collect();
    items
        .iter()
        .filter(|item| item["type"] == "function_call")
        .filter_map(|item| item["call_id"].as_str())
        .filter(|call| !answered.contains(call))
        .map(str::to_owned)
        .collect()
}

static MINTED: AtomicU64 = AtomicU64::new(0);

/// An identifier that no other run of the toy mints.
fn mint(what: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_nanos())
        .unwrap_or_default();
    let count = MINTED.fetch_add(1, Ordering::Relaxed);
    format!("toy-{what}-{nanos:x}-{count}")
}

/// The driver of the toy harness.
#[derive(Clone, Copy, Debug, Default)]
pub struct Toy {
    /// What is broken.
    pub broken: Broken,
}

/// The toy's store, and the state of its process.
#[derive(Default)]
struct Store {
    /// The conversation, as the items of a Responses request.
    items: Vec<Value>,
    events: Vec<Value>,
    running: bool,
    /// Whether a model request is in flight.
    asking: bool,
    /// Whether the last response of the run held a tool call.
    called: bool,
    /// Whether a call of `finish` has an outcome in this run.
    finished: bool,
    /// The message the run ends with.
    message: Option<String>,
    /// Whether a request to cancel the run was accepted and the run has not
    /// ended yet. The request is stored before it is answered (AGENT-18).
    cancel_requested: bool,
    /// Each child a `delegate` call started, by the call's identifier, with
    /// what it returned once it has.
    children: BTreeMap<String, Option<Result<String, String>>>,
    /// The pending calls the log holds a change of status for.
    awaited: BTreeSet<String>,
    model_requests: u64,
    /// Each identifier minted for the session: the session's, and then one
    /// for each model request.
    minted: Vec<String>,
    /// Whether the last output a child read had an even length.
    even_output: bool,
    /// Whether the process started over a store.
    resumed: bool,
    /// The calls that had no outcome when the process started over the
    /// store. The process cannot tell which of them were sent.
    unanswered_at_start: BTreeSet<String>,

    /// How many times the process ended: by a kill, or by itself.
    killed: u64,
    /// Whether the process ended itself and has not been started again.
    halted: bool,
    /// The number of stored events at which the process ends itself.
    halt_after: Option<usize>,
    /// Whether the session is closed. A closed session stores nothing more.
    closed: bool,
}

impl Store {
    /// Ends the run in flight as cancelled.
    fn cancel(&mut self) {
        self.cancel_requested = false;
        self.running = false;
        self.asking = false;
        self.events
            .push(json!({ "kind": "run-cancelled", "body": { "report": {
            "outcome": { "state": "cancelled" } } } }));
    }
}

/// A tool endpoint of the session's profile.
struct ToolEndpoint {
    address: Address,
    secret: String,
    caller: Option<Value>,
    tools: Vec<String>,
    /// The tools the endpoint described when the session opened, each
    /// with whether a call of it may be sent again (AGENT-47): a read, or
    /// a tool the descriptor states a time for repeating.
    repeatable: BTreeMap<String, bool>,
}

struct Shared {
    broken: Broken,
    gateway: Address,
    model: String,
    limit: u64,
    tools: Vec<String>,
    endpoints: Vec<ToolEndpoint>,
    store: Mutex<Store>,
    changed: Condvar,
}

fn ended_process() -> DriverError {
    DriverError::Failed("the toy's process has ended".into())
}

fn arguments_of(item: &Value) -> Value {
    serde_json::from_str(item["arguments"].as_str().unwrap_or("{}")).unwrap_or(Value::Null)
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Store> {
        self.store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Stores `event` together with the state `change` makes, as the
    /// process numbered `generation`. Returns whether that process goes on:
    /// it does not when it was killed before, in which case nothing is
    /// stored, and when the log now holds the number of events at which the
    /// process ends itself.
    fn store(&self, generation: u64, event: Value, change: impl FnOnce(&mut Store)) -> bool {
        let mut store = self.lock();
        if store.killed != generation || store.closed {
            return false;
        }
        // The loop looks at a request to cancel when it next stores
        // something, and ends the run there.
        let cancels = store.cancel_requested && store.running;
        if cancels {
            store.cancel();
        } else {
            change(&mut store);
            store.events.push(event);
        }
        let halts = store.halt_after == Some(store.events.len());
        if halts {
            store.killed += 1;
            store.halted = true;
        }
        self.changed.notify_all();
        !halts && !cancels
    }

    /// Sends one model request and returns the output items of the reply.
    fn ask(&self, items: &[Value]) -> Result<Vec<Value>, String> {
        let tools: Vec<Value> = self
            .tools
            .iter()
            .map(|name| json!({ "type": "function", "name": name, "description": "" }))
            .collect();
        let metadata = {
            let mut store = self.lock();
            let session = store.minted[0].clone();
            let placed_by_content = match self.broken {
                Broken::IdentifierPlacedByContent => true,
                Broken::IdentifierPlacedByContentOnResume => store.resumed,
                _ => false,
            };
            let before = if placed_by_content && store.even_output {
                session.clone()
            } else {
                store.minted[store.minted.len() - 1].clone()
            };
            let request = mint("request");
            store.minted.push(request.clone());
            json!({ "session": session, "request": request, "before": before })
        };
        let body = json!({ "model": self.model, "input": items, "tools": tools,
            "metadata": metadata });
        let response = send(
            &self.gateway,
            "POST",
            crate::wire::path(WireFormat::Responses),
            &[("content-type", "application/json")],
            body.to_string().as_bytes(),
        )
        .map_err(|error| error.to_string())?;
        if response.status != 200 {
            return Err(format!("the gateway returned {}", response.status));
        }
        let reply: Value =
            serde_json::from_slice(&response.bytes()).map_err(|error| error.to_string())?;
        Ok(reply["output"].as_array().cloned().unwrap_or_default())
    }

    fn endpoint_of(&self, tool: &str) -> Option<&ToolEndpoint> {
        self.endpoints
            .iter()
            .find(|endpoint| endpoint.tools.iter().any(|name| name == tool))
    }

    /// Sends a request to an endpoint, with the endpoint's secret.
    fn to_endpoint(
        &self,
        endpoint: &ToolEndpoint,
        method: &str,
        path: &str,
        body: &[u8],
    ) -> std::io::Result<Response> {
        let secret = format!("{ENDPOINT_SECRET_SCHEME} {}", endpoint.secret);
        let headers: &[(&str, &str)] = match self.broken {
            Broken::SecretOmitted => &[],
            _ => &[(ENDPOINT_SECRET_HEADER, &secret)],
        };
        send(&endpoint.address, method, path, headers, body)
    }

    fn post_call(
        &self,
        endpoint: &ToolEndpoint,
        call: &str,
        tool: &str,
        input: &Value,
    ) -> std::io::Result<Response> {
        let open = json!({ "confidentiality": [], "integrity": [] });
        let body = json!({
            "context": { "call": call, "session": "toy-session", "run": "toy-run",
                         "ceiling": open, "conversation": open, "deadline": 1 },
            "tool": tool,
            "input": input,
            "caller": endpoint.caller,
        });
        self.to_endpoint(endpoint, "POST", "/calls", body.to_string().as_bytes())
    }

    /// Calls a tool of an endpoint, waits while the call is pending, and
    /// returns the outcome's disposition and the text the model is shown,
    /// or nothing when the process ended while it waited. A call the
    /// endpoint already holds under `call` takes no second effect there.
    fn call_endpoint(
        &self,
        generation: u64,
        endpoint: &ToolEndpoint,
        call: &str,
        tool: &str,
        input: &Value,
    ) -> Option<(Value, String)> {
        let response = self.post_call(endpoint, call, tool, input);
        self.follow(generation, endpoint, call, response)
    }

    /// Resumes a call that had no outcome when the process started (AGENT-47): asks the
    /// endpoint for the call's outcome by its identifier, and where the
    /// endpoint holds none, sends a call that may be sent again and marks
    /// any other call as interrupted.
    fn resume_call(
        &self,
        generation: u64,
        endpoint: &ToolEndpoint,
        call: &str,
        tool: &str,
        input: &Value,
    ) -> Option<(Value, String)> {
        let held = self.to_endpoint(endpoint, "GET", &format!("/calls/{call}"), b"");
        if !matches!(&held, Ok(response) if response.status == 404) {
            return self.follow(generation, endpoint, call, held);
        }
        let again = match self.broken {
            Broken::EveryCallSentAgainOnResume => true,
            Broken::NoCallSentAgainOnResume => false,
            _ => endpoint.repeatable.get(tool).copied().unwrap_or(false),
        };
        if again {
            return self.call_endpoint(generation, endpoint, call, tool, input);
        }
        Some((
            json!({ "state": "failed", "class": "interrupted", "correctable": false }),
            "The call was interrupted, and its effect is unknown.".to_owned(),
        ))
    }

    /// Reads the outcome of a call from the endpoint's response, and waits
    /// while the call is pending.
    fn follow(
        &self,
        generation: u64,
        endpoint: &ToolEndpoint,
        call: &str,
        mut response: std::io::Result<Response>,
    ) -> Option<(Value, String)> {
        loop {
            let outcome: Value = match &response {
                Ok(response) if response.status == 200 => {
                    serde_json::from_slice(&response.bytes()).unwrap_or(Value::Null)
                }
                Ok(response) => {
                    let text = format!("the endpoint returned {}", response.status);
                    return Some((json!({ "state": "failed" }), text));
                }
                Err(error) => return Some((json!({ "state": "failed" }), error.to_string())),
            };
            if outcome["disposition"]["state"] != "pending" {
                let shown = outcome["view"]["text"][0]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                return Some((outcome["disposition"].clone(), shown));
            }
            if !self.lock().awaited.contains(call) {
                let event = json!({ "kind": "status-changed", "body": { "status": {
                    "status": "awaiting",
                    "awaited": [{ "call": call, "on": outcome["disposition"]["on"] }],
                } } });
                let goes_on = self.store(generation, event, |store| {
                    store.awaited.insert(call.to_owned());
                });
                if !goes_on {
                    return None;
                }
            }
            if self.lock().killed != generation {
                return None;
            }
            response = self.to_endpoint(endpoint, "GET", &format!("/calls/{call}"), b"");
        }
    }

    /// Runs a child loop from `goal` and returns what its parent is shown.
    /// The child is a run of its own, with the profile's limit on model
    /// requests.
    fn child(&self, goal: &str) -> Result<String, String> {
        let mut items = vec![json!({ "role": "user", "content": goal })];
        let mut model_requests = 0;
        loop {
            if model_requests == self.limit {
                return Err("the child reached the limit model-requests".into());
            }
            model_requests += 1;
            let output = self.ask(&items)?;
            let mut called = false;
            let mut text = String::new();
            for item in &output {
                items.push(item.clone());
                if item["type"] == "function_call" {
                    called = true;
                    items.push(json!({ "type": "function_call_output",
                        "call_id": item["call_id"], "output": item["arguments"] }));
                    let length = item["arguments"].as_str().map_or(0, str::len);
                    self.lock().even_output = length % 2 == 0;
                } else {
                    text = item["content"][0]["text"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                }
            }
            if !called {
                return Ok(match self.broken {
                    Broken::ChildTranscriptShown => Value::Array(items).to_string(),
                    _ => text,
                });
            }
        }
    }

    /// Runs one call of a tool to its outcome and stores the outcome.
    /// Returns whether the process goes on.
    fn call(&self, generation: u64, item: &Value) -> bool {
        let call = item["call_id"].as_str().unwrap_or_default().to_owned();
        let tool = item["name"].as_str().unwrap_or_default();
        let arguments = arguments_of(item);
        let mut finish = None;
        let (state, shown) = match tool {
            "echo" => (json!({ "state": "ok" }), arguments.to_string()),
            "finish" => {
                finish = Some(arguments["message"].as_str().map(str::to_owned));
                (json!({ "state": "ok" }), "finished".to_owned())
            }
            "delegate" => {
                let known = self.lock().children.get(&call).cloned();
                if known.is_none() {
                    let started = json!({ "kind": "child-started", "body": {} });
                    if !self.store(generation, started, |store| {
                        store.children.insert(call.clone(), None);
                    }) {
                        return false;
                    }
                }
                let returned = match known.flatten() {
                    Some(returned) => returned,
                    None => {
                        let returned = self.child(arguments["goal"].as_str().unwrap_or_default());
                        let completed = json!({ "kind": "child-completed", "body": {} });
                        let stored = returned.clone();
                        if !self.store(generation, completed, |store| {
                            store.children.insert(call.clone(), Some(stored));
                        }) {
                            return false;
                        }
                        returned
                    }
                };
                match returned {
                    Ok(text) => (json!({ "state": "ok" }), text),
                    Err(text) => (json!({ "state": "failed" }), text),
                }
            }
            _ => match self.endpoint_of(tool) {
                Some(endpoint) => {
                    let resumed = self.lock().unanswered_at_start.contains(&call);
                    let outcome = if resumed {
                        self.resume_call(generation, endpoint, &call, tool, &arguments)
                    } else {
                        self.call_endpoint(generation, endpoint, &call, tool, &arguments)
                    };
                    match outcome {
                        Some(outcome) => outcome,
                        None => return false,
                    }
                }
                None => (
                    json!({ "state": "failed", "correctable": true }),
                    "no such tool".to_owned(),
                ),
            },
        };
        let event = json!({ "kind": "tool-call-outcome", "body": { "record": {
            "call": call, "tool": tool, "outcome": { "disposition": state } } } });
        let output = json!({ "type": "function_call_output", "call_id": call, "output": shown });
        self.store(generation, event, |store| {
            store.items.push(output);
            if let Some(message) = finish {
                store.finished = true;
                store.message = message;
            }
        })
    }

    /// The items of a model request: the conversation, with the outputs of
    /// each response's calls in the order of the calls.
    fn shown(&self, mut items: Vec<Value>) -> Vec<Value> {
        if self.broken == Broken::OutputsReversed {
            let is_output = |item: &Value| item["type"] == "function_call_output";
            let mut at = 0;
            while at < items.len() {
                let length = items[at..]
                    .iter()
                    .take_while(|item| is_output(item))
                    .count();
                items[at..at + length].reverse();
                at += length.max(1);
            }
        }
        items
    }

    /// Runs the loop of one run, from what the store holds, until the run
    /// ends or the process does.
    fn run(&self, generation: u64) {
        let ended = |kind: &str, outcome: Value| {
            let event = json!({ "kind": kind, "body": { "report": { "outcome": outcome } } });
            self.store(generation, event, |store| store.running = false);
        };
        loop {
            // The calls of the last response that have no outcome yet.
            let (pending, items) = {
                let store = self.lock();
                if store.killed != generation {
                    return;
                }
                let answered: BTreeSet<&str> = store
                    .items
                    .iter()
                    .filter(|item| item["type"] == "function_call_output")
                    .filter_map(|item| item["call_id"].as_str())
                    .collect();
                let pending: Vec<Value> = store
                    .items
                    .iter()
                    .filter(|item| item["type"] == "function_call")
                    .filter(|item| !answered.contains(item["call_id"].as_str().unwrap_or_default()))
                    .cloned()
                    .collect();
                (pending, store.items.clone())
            };
            if !pending.is_empty() {
                for item in &pending {
                    if !self.call(generation, item) {
                        return;
                    }
                }
                continue;
            }
            {
                let mut store = self.lock();
                if store.killed != generation {
                    return;
                }
                let answered = store.model_requests > 0 && !store.asking;
                if answered && (store.finished || !store.called) {
                    let message = store.message.clone();
                    drop(store);
                    return ended(
                        "run-completed",
                        json!({ "state": "completed", "message": message }),
                    );
                }
                if store.model_requests == self.limit {
                    drop(store);
                    return ended(
                        "run-failed",
                        json!({ "state": "failed", "failure": { "limit": "model-requests" } }),
                    );
                }
                store.model_requests += 1;
                store.asking = true;
            }
            let output = match self.ask(&self.shown(items)) {
                Ok(output) => output,
                Err(message) => {
                    return ended(
                        "run-failed",
                        json!({ "state": "failed", "failure": { "message": message } }),
                    );
                }
            };
            let called = output.iter().any(|item| item["type"] == "function_call");
            let text = output
                .iter()
                .filter(|item| item["type"] != "function_call")
                .filter_map(|item| item["content"][0]["text"].as_str())
                .next_back()
                .map(str::to_owned);
            let answer = |store: &mut Store| {
                store.items.extend(output.iter().cloned());
                store.asking = false;
                store.called = called;
                if text.is_some() {
                    store.message.clone_from(&text);
                }
            };
            match &text {
                Some(text) => {
                    let event = json!({ "kind": "model-message", "body": { "text": text } });
                    if !self.store(generation, event, answer) {
                        return;
                    }
                }
                // A response of calls alone is no event of the toy's, so
                // the log holds it with no boundary of its own.
                None => {
                    let mut store = self.lock();
                    if store.killed != generation {
                        return;
                    }
                    answer(&mut store);
                }
            }
        }
    }
}

struct ToySession {
    shared: Arc<Shared>,
}

impl ToySession {
    fn start(&self) {
        let shared = self.shared.clone();
        let generation = shared.lock().killed;
        thread::spawn(move || shared.run(generation));
    }

    /// Stores an event of the caller's request, and fails when the process
    /// has ended or ends with it.
    fn store(&self, event: Value, change: impl FnOnce(&mut Store)) -> Result<(), DriverError> {
        let generation = {
            let store = self.shared.lock();
            if store.halted {
                return Err(ended_process());
            }
            store.killed
        };
        if self.shared.store(generation, event, change) {
            Ok(())
        } else {
            Err(ended_process())
        }
    }
}

/// Each tool an endpoint describes, with whether a call of it may be sent
/// again (AGENT-47). An endpoint that does not answer describes nothing.
fn described(broken: Broken, endpoint: &ToolEndpoint) -> BTreeMap<String, bool> {
    let secret = format!("{ENDPOINT_SECRET_SCHEME} {}", endpoint.secret);
    let headers: &[(&str, &str)] = match broken {
        Broken::SecretOmitted => &[],
        _ => &[(ENDPOINT_SECRET_HEADER, &secret)],
    };
    let Ok(response) = send(&endpoint.address, "GET", "/tools", headers, b"") else {
        return BTreeMap::new();
    };
    let list: Value = serde_json::from_slice(&response.bytes()).unwrap_or(Value::Null);
    list["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|tool| {
            let name = tool["name"].as_str()?.to_owned();
            let repeatable = tool["effect"] == "read" || tool["repeatable_for_ms"].is_u64();
            Some((name, repeatable))
        })
        .collect()
}

impl Driver for Toy {
    fn name(&self) -> &'static str {
        "the kit's toy harness"
    }

    fn names(&self) -> NameTable {
        NameTable::same()
    }

    fn halts_after_events(&self) -> bool {
        true
    }

    fn start(&self, setup: &Setup<'_>) -> Result<Box<dyn Session>, DriverError> {
        if setup.format != WireFormat::Responses {
            return Err(DriverError::Unsupported(
                "a format other than Responses".into(),
            ));
        }
        if setup.profile.model.model.trim().is_empty() && self.broken != Broken::OpensWithoutModel {
            return Err(DriverError::Refused {
                class: "configuration".into(),
                message: "the profile names no model".into(),
                field: None,
            });
        }
        let address = setup
            .gateway
            .strip_prefix("http://")
            .and_then(|address| address.parse().ok())
            .ok_or_else(|| DriverError::Failed(format!("`{}` is no address", setup.gateway)))?;
        let mut endpoints = Vec::new();
        for provider in &setup.profile.providers {
            let ProviderSource::ToolEndpoint(endpoint) = &provider.source else {
                continue;
            };
            let EndpointAddress::Loopback(address) = &endpoint.connect else {
                return Err(DriverError::Unsupported(
                    "an endpoint on a Unix socket".into(),
                ));
            };
            let address = address
                .parse()
                .map_err(|_| DriverError::Failed(format!("`{address}` is no address")))?;
            let tools: Vec<String> = provider
                .tools
                .iter()
                .map(|tool| tool.as_str().to_owned())
                .collect();
            let mut served = ToolEndpoint {
                address: Address::Loopback(address),
                secret: endpoint.secret.value.clone(),
                caller: endpoint.caller.clone().map(Value::Object),
                tools: tools.clone(),
                repeatable: BTreeMap::new(),
            };
            served.repeatable = described(self.broken, &served);
            endpoints.push((served, tools));
        }
        let shared = Arc::new(Shared {
            broken: self.broken,
            gateway: Address::Loopback(address),
            model: setup.profile.model.model.clone(),
            limit: setup.profile.limits.model_requests,
            tools: ["echo", "delegate", "finish"]
                .iter()
                .map(|name| (*name).to_owned())
                .chain(endpoints.iter().flat_map(|(_, tools)| tools.clone()))
                .collect(),
            endpoints: endpoints
                .into_iter()
                .map(|(endpoint, _)| endpoint)
                .collect(),
            store: Mutex::new(Store {
                minted: vec![mint("session")],
                halt_after: setup.halt_after_events,
                ..Store::default()
            }),
            changed: Condvar::new(),
        });
        // A process that ends with this event has opened the session.
        shared.store(0, json!({ "kind": "session-opened", "body": {} }), |_| {});
        Ok(Box::new(ToySession { shared }))
    }
}

impl Session for ToySession {
    fn start_turn(&mut self, parts: &[Part]) -> Result<Accepted, DriverError> {
        {
            let store = self.shared.lock();
            if store.halted {
                return Err(ended_process());
            }
            if store.running {
                return Ok(Accepted::Refused {
                    class: match self.shared.broken {
                        Broken::RefusalWithoutClass => String::new(),
                        _ => "busy".into(),
                    },
                    message: "a run of the session is in flight".into(),
                });
            }
        }
        if parts.iter().any(|part| part.image.is_some()) {
            return Err(DriverError::Unsupported(
                "a prompt part that is an image".into(),
            ));
        }
        self.store(json!({ "kind": "turn-started", "body": {} }), |store| {
            store.running = true;
            store.model_requests = 0;
            store.asking = false;
            store.called = false;
            store.finished = false;
            store.message = None;
            for part in parts {
                store
                    .items
                    .push(json!({ "role": "user", "content": part.text }));
            }
        })?;
        self.start();
        Ok(Accepted::Accepted)
    }

    fn message(&mut self, _parts: &[Part]) -> Result<Accepted, DriverError> {
        Err(DriverError::Unsupported(
            "prompt parts for a run in flight".into(),
        ))
    }

    fn cancel(&mut self) -> Result<(), DriverError> {
        // The toy stops no request that is in flight: its loop ends the run
        // when it next stores something, or when the process starts again.
        let mut store = self.shared.lock();
        if store.halted {
            return Err(ended_process());
        }
        if !store.running {
            return Err(DriverError::Failed("no run is in flight".into()));
        }
        store.cancel_requested = true;
        Ok(())
    }

    fn close(&mut self) -> Result<(), DriverError> {
        // A run in flight is canceled first, and its terminal state is
        // stored before the session closes (RUN-7). A closed session stores
        // nothing more, so the loop of the canceled run stores nothing when
        // the request it waits on returns.
        let (running, generation) = {
            let store = self.shared.lock();
            if store.halted {
                return Err(ended_process());
            }
            (store.running, store.killed)
        };
        if running {
            // A cancel the loop has not acted on yet stores the same event.
            let cancelled = json!({ "kind": "run-cancelled", "body": { "report": {
                "outcome": { "state": "cancelled" } } } });
            self.shared.store(generation, cancelled, |store| {
                store.running = false;
                store.asking = false;
            });
            if self.shared.lock().halted {
                return Err(ended_process());
            }
        }
        self.store(json!({ "kind": "session-closed", "body": {} }), |store| {
            store.closed = true;
        })
    }

    fn await_run_end(&mut self, limit: Duration) -> Result<bool, DriverError> {
        let store = self.shared.lock();
        // A process that has ended reports nothing, so the wait is over.
        let (store, _waited) = self
            .shared
            .changed
            .wait_timeout_while(store, limit, |store| store.running && !store.halted)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(!store.running && !store.halted)
    }

    fn events(&mut self) -> Result<Vec<Value>, DriverError> {
        let store = self.shared.lock();
        if store.halted {
            return Err(ended_process());
        }
        Ok(store.events.clone())
    }

    fn events_from(&mut self, after: usize) -> Result<Vec<Value>, DriverError> {
        let from = match self.shared.broken {
            Broken::CursorSkipsAnEvent => after + 1,
            _ => after,
        };
        Ok(self.events()?.into_iter().skip(from).collect())
    }

    fn export(&mut self) -> Result<Export, DriverError> {
        if self.shared.lock().halted {
            return Err(ended_process());
        }
        self.stored_export()
    }

    fn stored_export(&mut self) -> Result<Export, DriverError> {
        let events: String = self
            .shared
            .lock()
            .events
            .iter()
            .map(|event| format!("{event}\n"))
            .collect();
        Ok(Export::from([(
            "events.jsonl".to_owned(),
            events.into_bytes(),
        )]))
    }

    fn kill(&mut self) -> Result<(), DriverError> {
        // The loop's thread stops at its next look at the store. What it
        // had not stored is lost, as a killed process loses it.
        self.shared.lock().killed += 1;
        Ok(())
    }

    fn halted(&mut self) -> Result<bool, DriverError> {
        Ok(self.shared.lock().halted)
    }

    fn start_again(&mut self) -> Result<(), DriverError> {
        let shared = &self.shared;
        let repeated = {
            let mut store = shared.lock();
            store.halted = false;
            store.resumed = true;
            // Only the first process of a session ends itself.
            store.halt_after = None;
            if shared.broken == Broken::EventLostOnResume {
                store.events.pop();
            }
            let unanswered = unanswered_calls(&store.items);
            store.unanswered_at_start = unanswered;
            // The last call of an endpoint's tool that has an outcome.
            let answered: BTreeSet<&str> = store
                .items
                .iter()
                .filter(|item| item["type"] == "function_call_output")
                .filter_map(|item| item["call_id"].as_str())
                .collect();
            store
                .items
                .iter()
                .rev()
                .filter(|item| item["type"] == "function_call")
                .filter(|item| answered.contains(item["call_id"].as_str().unwrap_or_default()))
                .find(|item| {
                    shared
                        .endpoint_of(item["name"].as_str().unwrap_or_default())
                        .is_some()
                })
                .cloned()
        };
        if let (Broken::CallRepeatedOnResume, Some(item)) = (shared.broken, repeated) {
            let tool = item["name"].as_str().unwrap_or_default();
            if let Some(endpoint) = shared.endpoint_of(tool) {
                let call = format!("{}-again", item["call_id"].as_str().unwrap_or_default());
                let _ = shared.post_call(endpoint, &call, tool, &arguments_of(&item));
            }
        }
        let mut store = shared.lock();
        if !store.running {
            return Ok(());
        }
        if shared.broken == Broken::NotResumed {
            store.running = false;
            store.events.push(
                json!({ "kind": "run-failed", "body": { "report": { "outcome": {
                "state": "failed", "failure": { "class": "interrupted" } } } } }),
            );
            shared.changed.notify_all();
            return Ok(());
        }
        if store.cancel_requested {
            if shared.broken == Broken::CancelLostOnResume {
                store.cancel_requested = false;
            } else {
                store.cancel();
                shared.changed.notify_all();
                return Ok(());
            }
        }
        // A request that was in flight when the process ended is sent
        // again, and counts once.
        if store.asking {
            store.asking = false;
            store.model_requests -= 1;
        }
        drop(store);
        self.start();
        Ok(())
    }

    fn identifiers(&mut self) -> Vec<String> {
        self.shared.lock().minted.clone()
    }

    fn stop(&mut self) -> String {
        self.shared.lock().killed += 1;
        String::new()
    }
}
