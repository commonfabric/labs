//! A small harness inside the kit's own process, for the kit's tests of its
//! runner.
//!
//! It is no harness under test and implements no requirement in full. It
//! runs a loop of model requests over the Responses format against the
//! scripted gateway, with three tools: `echo`, whose output is its input,
//! `delegate`, which runs a child loop from a goal, and `finish`. It can be
//! built with one behavior broken, so that a test can show that the runner
//! fails a scenario when the behavior the scenario states is absent.

use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::Duration,
};

use serde_json::{Value, json};

use crate::{
    driver::{Accepted, Driver, DriverError, Session, Setup},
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
}

struct Shared {
    broken: Broken,
    gateway: Address,
    model: String,
    limit: u64,
    tools: Vec<&'static str>,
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
        let body = json!({ "model": self.model, "input": items, "tools": tools });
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

    /// Runs a child loop from `goal` and returns what its parent is shown.
    fn child(&self, goal: &str) -> Result<String, String> {
        let mut items = vec![json!({ "role": "user", "content": goal })];
        loop {
            let output = self.ask(&items)?;
            let mut called = false;
            let mut text = String::new();
            for item in &output {
                items.push(item.clone());
                if item["type"] == "function_call" {
                    called = true;
                    items.push(json!({ "type": "function_call_output",
                        "call_id": item["call_id"], "output": item["arguments"] }));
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
                    _ => (
                        json!({ "state": "failed", "correctable": true }),
                        "no such tool".to_owned(),
                    ),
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
        let shared = Arc::new(Shared {
            broken: self.broken,
            gateway: Address::Loopback(address),
            model: setup.profile.model.model.clone(),
            limit: setup.profile.limits.model_requests,
            tools: vec!["echo", "delegate", "finish"],
            store: Mutex::new(Store::default()),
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
                    class: "busy".into(),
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
        Vec::new()
    }

    fn stop(&mut self) -> String {
        self.shared.lock().killed += 1;
        String::new()
    }
}
