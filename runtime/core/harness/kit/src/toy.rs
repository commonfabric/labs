//! A small harness inside the kit's own process, for the kit's tests of its
//! runner.
//!
//! It is no harness under test and implements no requirement in full. It
//! runs a loop of model requests over the Responses format against the
//! scripted gateway, with three tools of its own: `echo`, whose output is its
//! input, `delegate`, which runs a child loop from a goal, and `finish`. It
//! calls the tools of each tool endpoint its profile states. It mints an
//! identifier for the session and one for each model request, writes them
//! into the request, and reports them. It can be built with one behavior
//! broken, so that a test can show that the runner fails a scenario when the
//! behavior the scenario states is absent.

use std::{
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use harness_records::{EndpointAddress, ProviderSource};
use serde_json::{Value, json};

use crate::{
    driver::{Accepted, Driver, DriverError, Session, Setup},
    endpoint::{SECRET_HEADER, SECRET_SCHEME},
    expect::Export,
    http::{Address, send},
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

#[derive(Default)]
struct Store {
    /// The conversation, as the items of a Responses request.
    items: Vec<Value>,
    events: Vec<Value>,
    running: bool,
    /// How many times the process was killed.
    killed: u64,
    model_requests: u64,
    /// Each identifier minted for the session: the session's, and then one
    /// for each model request.
    minted: Vec<String>,
    /// Whether the last output a child read had an even length.
    even_output: bool,
}

/// A tool endpoint of the session's profile.
struct ToolEndpoint {
    address: Address,
    secret: String,
    caller: Option<Value>,
    tools: Vec<String>,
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

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Store> {
        self.store
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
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
            let before = match (self.broken, store.even_output) {
                (Broken::IdentifierPlacedByContent, true) => session.clone(),
                _ => store.minted[store.minted.len() - 1].clone(),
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
            WireFormat::Responses.path(),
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

    /// Calls a tool of an endpoint, waits while the call is pending, and
    /// returns the outcome's disposition and the text the model is shown.
    fn call_endpoint(
        &self,
        endpoint: &ToolEndpoint,
        call: &str,
        tool: &str,
        input: &Value,
    ) -> (Value, String) {
        let secret = format!("{SECRET_SCHEME}{}", endpoint.secret);
        let headers: &[(&str, &str)] = match self.broken {
            Broken::SecretOmitted => &[],
            _ => &[(SECRET_HEADER, &secret)],
        };
        let open = json!({ "confidentiality": [], "integrity": [] });
        let body = json!({
            "context": { "call": call, "session": "toy-session", "run": "toy-run",
                         "ceiling": open, "conversation": open, "deadline": 1 },
            "tool": tool,
            "input": input,
            "caller": endpoint.caller,
        });
        let mut response = send(
            &endpoint.address,
            "POST",
            "/calls",
            headers,
            body.to_string().as_bytes(),
        );
        loop {
            let outcome: Value = match &response {
                Ok(response) if response.status == 200 => {
                    serde_json::from_slice(&response.bytes()).unwrap_or(Value::Null)
                }
                Ok(response) => {
                    let text = format!("the endpoint returned {}", response.status);
                    return (json!({ "state": "failed" }), text);
                }
                Err(error) => return (json!({ "state": "failed" }), error.to_string()),
            };
            if outcome["disposition"]["state"] != "pending" {
                let shown = outcome["view"]["text"][0]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                return (outcome["disposition"].clone(), shown);
            }
            self.lock()
                .events
                .push(json!({ "kind": "status-changed", "body": { "status": {
                "status": "awaiting",
                "awaited": [{ "call": call, "on": outcome["disposition"]["on"] }],
            } } }));
            response = send(
                &endpoint.address,
                "GET",
                &format!("/calls/{call}"),
                headers,
                b"",
            );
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

    /// Runs the loop of one run until it ends or the process is killed.
    fn run(&self, generation: u64) {
        let ended = |kind: &str, outcome: Value| {
            let mut store = self.lock();
            if store.killed == generation {
                store
                    .events
                    .push(json!({ "kind": kind, "body": { "report": { "outcome": outcome } } }));
                store.running = false;
            }
            self.changed.notify_all();
        };
        loop {
            let items = {
                let mut store = self.lock();
                if store.killed != generation {
                    return;
                }
                if store.model_requests == self.limit {
                    drop(store);
                    return ended(
                        "run-failed",
                        json!({ "state": "failed", "failure": { "limit": "model-requests" } }),
                    );
                }
                store.model_requests += 1;
                store.items.clone()
            };
            let output = match self.ask(&items) {
                Ok(output) => output,
                Err(message) => {
                    return ended(
                        "run-failed",
                        json!({ "state": "failed", "failure": { "message": message } }),
                    );
                }
            };
            let mut added = Vec::new();
            let mut outputs = Vec::new();
            let mut events = Vec::new();
            let mut message = None;
            let mut finished = false;
            for item in &output {
                added.push(item.clone());
                if item["type"] != "function_call" {
                    let text = item["content"][0]["text"].as_str().unwrap_or_default();
                    events.push(json!({ "kind": "model-message", "body": { "text": text } }));
                    message = Some(text.to_owned());
                    continue;
                }
                let tool = item["name"].as_str().unwrap_or_default();
                let arguments: Value =
                    serde_json::from_str(item["arguments"].as_str().unwrap_or("{}"))
                        .unwrap_or(Value::Null);
                let (state, shown) = match tool {
                    "echo" => (json!({ "state": "ok" }), arguments.to_string()),
                    "finish" => {
                        finished = true;
                        message = arguments["message"].as_str().map(str::to_owned);
                        (json!({ "state": "ok" }), "finished".to_owned())
                    }
                    "delegate" => {
                        events.push(json!({ "kind": "child-started", "body": {} }));
                        let returned = self.child(arguments["goal"].as_str().unwrap_or_default());
                        events.push(json!({ "kind": "child-completed", "body": {} }));
                        match returned {
                            Ok(text) => (json!({ "state": "ok" }), text),
                            Err(text) => (json!({ "state": "failed" }), text),
                        }
                    }
                    _ => match self
                        .endpoints
                        .iter()
                        .find(|endpoint| endpoint.tools.iter().any(|name| name == tool))
                    {
                        Some(endpoint) => {
                            let call = item["call_id"].as_str().unwrap_or_default();
                            self.call_endpoint(endpoint, call, tool, &arguments)
                        }
                        None => (
                            json!({ "state": "failed", "correctable": true }),
                            "no such tool".to_owned(),
                        ),
                    },
                };
                events.push(json!({ "kind": "tool-call-outcome", "body": { "record": {
                    "tool": tool, "outcome": { "disposition": state } } } }));
                outputs.push(json!({ "type": "function_call_output",
                    "call_id": item["call_id"], "output": shown }));
            }
            let called = !outputs.is_empty();
            if self.broken == Broken::OutputsReversed {
                outputs.reverse();
            }
            added.extend(outputs);
            {
                let mut store = self.lock();
                if store.killed != generation {
                    return;
                }
                store.items.extend(added);
                store.events.extend(events);
            }
            if finished || !called {
                return ended(
                    "run-completed",
                    json!({ "state": "completed", "message": message }),
                );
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
}

impl Driver for Toy {
    fn name(&self) -> &'static str {
        "the kit's toy harness"
    }

    fn names(&self) -> NameTable {
        NameTable::same()
    }

    fn start(&self, setup: &Setup<'_>) -> Result<Box<dyn Session>, DriverError> {
        if setup.format != WireFormat::Responses {
            return Err(DriverError::Unsupported(
                "a format other than Responses".into(),
            ));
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
            endpoints.push((
                ToolEndpoint {
                    address: Address::Loopback(address),
                    secret: endpoint.secret.value.clone(),
                    caller: endpoint.caller.clone().map(Value::Object),
                    tools: tools.clone(),
                },
                tools,
            ));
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
                ..Store::default()
            }),
            changed: Condvar::new(),
        });
        shared
            .lock()
            .events
            .push(json!({ "kind": "session-opened", "body": {} }));
        Ok(Box::new(ToySession { shared }))
    }
}

impl Session for ToySession {
    fn start_turn(&mut self, parts: &[Part]) -> Result<Accepted, DriverError> {
        {
            let mut store = self.shared.lock();
            if store.running {
                return Ok(Accepted::Refused {
                    class: match self.shared.broken {
                        Broken::RefusalWithoutClass => String::new(),
                        _ => "busy".into(),
                    },
                    message: "a run of the session is in flight".into(),
                });
            }
            store.running = true;
            store.model_requests = 0;
            for part in parts {
                store
                    .items
                    .push(json!({ "role": "user", "content": part.text }));
            }
            store
                .events
                .push(json!({ "kind": "turn-started", "body": {} }));
        }
        self.start();
        Ok(Accepted::Accepted)
    }

    fn message(&mut self, _parts: &[Part]) -> Result<Accepted, DriverError> {
        Err(DriverError::Unsupported(
            "prompt parts for a run in flight".into(),
        ))
    }

    fn cancel(&mut self) -> Result<(), DriverError> {
        Err(DriverError::Unsupported("canceling a run".into()))
    }

    fn close(&mut self) -> Result<(), DriverError> {
        self.shared
            .lock()
            .events
            .push(json!({ "kind": "session-closed", "body": {} }));
        Ok(())
    }

    fn await_run_end(&mut self, limit: Duration) -> Result<bool, DriverError> {
        let store = self.shared.lock();
        let (_store, waited) = self
            .shared
            .changed
            .wait_timeout_while(store, limit, |store| store.running)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(!waited.timed_out())
    }

    fn events(&mut self) -> Result<Vec<Value>, DriverError> {
        Ok(self.shared.lock().events.clone())
    }

    fn export(&mut self) -> Result<Export, DriverError> {
        let store = self.shared.lock();
        let events: String = store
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

    fn start_again(&mut self) -> Result<(), DriverError> {
        let mut store = self.shared.lock();
        if !store.running {
            return Ok(());
        }
        if self.shared.broken == Broken::NotResumed {
            store.running = false;
            store.events.push(
                json!({ "kind": "run-failed", "body": { "report": { "outcome": {
                "state": "failed", "failure": { "class": "interrupted" } } } } }),
            );
            self.shared.changed.notify_all();
            return Ok(());
        }
        // The request in flight when the process was killed is sent again.
        store.model_requests -= 1;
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
