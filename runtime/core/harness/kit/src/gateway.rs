//! The scripted gateway (HTEST-9): a server that speaks each wire format of
//! AGENT-21, returns a scenario's scripted response to each request in turn,
//! records every request whole, and reports a request the scenario did not
//! expect.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use harness_records::{Handle, ShownView};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    clock::{self, Wait, WaitedOn},
    http::{Address, Bind, Body, Delayed, Handler, Peer, Reply, Request, Response, Server},
    names::NameTable,
    wire::{Item, ModelReply, RequestView, WireFormat, read_request, write_reply},
};

/// A value a step takes from the request it replies to, for a later reply
/// to use (HTEST-9). The value is the output of one tool call, or the text
/// of the request's messages, or a part of either.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    /// The name a reply writes as `{{capture.NAME}}`.
    pub name: String,
    /// The ordinal, among the tool calls of the request, of the call whose
    /// output is read. Absent, the text of the request's messages is read,
    /// each on a line of its own, such as the list of the handles a child
    /// holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_of: Option<usize>,
    /// A JSON Pointer into the output read as JSON. The value there is
    /// captured, as its text where it is a string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pointer: Option<String>,
    /// Text of the output after which the value starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// Text of the output at which the value ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
    /// Whether the value is the handle the output's withheld view names
    /// (AGENT-27). The view is found in the output by its fixed text, which
    /// is the records crate's, so the output may hold it inside an object
    /// of the adapter's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub withheld: bool,
}

/// The body of a response that is not a model's message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusReply {
    /// The HTTP status.
    pub code: u16,
    /// The body, sent as JSON.
    #[serde(default)]
    pub body: Value,
}

/// A response written by the scenario byte for byte, for what a model
/// service sends that [`ModelReply`] cannot state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawReply {
    /// The HTTP status.
    pub status: u16,
    /// The content type.
    pub content_type: String,
    /// The body's text.
    pub body: String,
}

/// What the gateway does with the request a step expects.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Respond {
    /// Reply with a model's message, in the request's format.
    Message(ModelReply),
    /// Reply with an HTTP status and a JSON body, as a model service that
    /// fails does.
    Status(StatusReply),
    /// Reply with these bytes.
    Raw(RawReply),
    /// Send a prefix and close before the advertised end of the body.
    Short(RawReply),
    /// Send a prefix and stay silent until the client closes the stream.
    Silent(RawReply),
    /// A temporary redirect to another endpoint.
    Redirect(String),
    /// The JSON response of the Responses compaction endpoint.
    Compaction(Value),
    /// Close the connection with no response.
    Drop,
}

/// One step of a gateway's script: the request it expects, and the response.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step {
    /// The format the request arrives in. Absent means the script's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<WireFormat>,
    /// Values to take from the request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub capture: Vec<Capture>,
    /// Whether the response waits until the scenario releases it, so that a
    /// scenario can act while the request is in flight.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold: bool,
    /// The response.
    pub respond: Respond,
}

/// A gateway's script: the response to each request in turn (HTEST-9).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    /// The format the session's configuration states for its gateway.
    pub format: WireFormat,
    /// The steps.
    #[serde(default)]
    pub steps: Vec<Step>,
}

/// One request the gateway received.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recorded {
    /// The method.
    pub method: String,
    /// The request target.
    pub target: String,
    /// The headers as they arrived.
    pub headers: Vec<(String, String)>,
    /// The whole body.
    pub body: Vec<u8>,
    /// The format of the path the request was sent to.
    pub format: Option<WireFormat>,
    /// The step of the script that served the request, from 0. Absent for a
    /// request the script did not expect.
    pub step: Option<usize>,
    /// When the request arrived, on the kit's clock ([`clock::now`]).
    pub arrived: Duration,
    /// When the gateway began sending the response. Absent for a held,
    /// dropped or incomplete response.
    pub left: Option<Duration>,
    /// When the gateway saw, while it held the response, that the harness
    /// had closed the request's connection.
    pub closed: Option<Duration>,
    /// When the gateway closed the request's connection with no response:
    /// at a step that drops the connection, for a request a scenario
    /// abandoned, and for a response whose write failed.
    pub dropped: Option<Duration>,
}

impl Recorded {
    /// Counts complete JSON objects in the HTTP request body. A malformed
    /// object or a body encoded as a JSON string fails the measurement.
    pub fn wire_bodies(&self) -> Result<usize, serde_json::Error> {
        serde_json::Deserializer::from_slice(&self.body)
            .into_iter::<serde_json::Map<String, Value>>()
            .try_fold(0, |n, body| body.map(|_| n + 1))
    }

    /// The request as a wait of the harness on the gateway (HTEST-1): from
    /// its arrival to the departure of its response or the first close of
    /// its connection.
    pub fn wait(&self) -> Wait {
        Wait::of_request(
            WaitedOn::Gateway,
            self.arrived,
            &[self.left, self.closed, self.dropped],
        )
    }

    /// What the request shows a model, with each tool named as this design
    /// names it.
    pub fn view(&self, names: NameTable) -> Result<RequestView, String> {
        let format = self
            .format
            .ok_or_else(|| format!("{} is not the path of a wire format", self.target))?;
        let mut view = read_request(format, &self.body)?;
        for tool in &mut view.tools {
            tool.name = names.to_design(&tool.name).to_owned();
        }
        for item in &mut view.items {
            match item {
                Item::Call { tool, .. } => *tool = names.to_design(tool).to_owned(),
                Item::Output {
                    tool: Some(tool), ..
                } => *tool = names.to_design(tool).to_owned(),
                _ => {}
            }
        }
        Ok(view)
    }
}

type Route = Box<dyn FnMut(&RequestView) -> Result<usize, String> + Send>;

#[derive(Default)]
struct State {
    stopping: bool,
    route: Option<Route>,
    /// The step the next expected request is served by.
    next: usize,
    recorded: Vec<Recorded>,
    captures: BTreeMap<String, String>,
    problems: Vec<String>,
    /// The held steps whose response a scenario has released.
    released: BTreeSet<usize>,
    /// The requests, by their place in `recorded`, that wait at a held step.
    waiting: BTreeSet<usize>,
    /// The requests, by their place in `recorded`, whose connection closes
    /// with no response. An abandonment names the request and not its step,
    /// since the request that arrives in its place is at the same step.
    abandoned: BTreeSet<usize>,
    /// How many responses have been decided and are still being written.
    writing: usize,
    /// Start times of socket writes, by request, until the write completes.
    write_starts: BTreeMap<usize, Duration>,
    /// Whether the harness's process has ended and the kit has not said yet
    /// what its store holds. A request waits for that.
    undecided: bool,
    /// Whether the kit has started the harness again and has not yet made
    /// the scenario's next actions, up to the next thing it waits for. A
    /// request waits for that, so that what it is answered never depends on
    /// whether the harness or the kit was faster.
    acting: bool,
    /// Whether a run is canceled that has not ended, in a harness that was
    /// started again.
    canceling: bool,
    /// How many requests wait for one of these.
    arriving: usize,
    /// The requests, by their place in `recorded`, that wait for one of
    /// these.
    parked: BTreeSet<usize>,
    /// Those that were waiting when their run was canceled, or that arrived
    /// before it ended. None is answered, and the harness closes each.
    stale: BTreeSet<usize>,
    /// Number of requests recorded at the last interruption. A release
    /// after restart applies only to requests from the new process.
    interrupted_at: Option<usize>,
    /// The requests of a process that ended, by their place in `recorded`,
    /// that the harness's store holds no attempt for, so that the harness
    /// may send them again. A failed attempt need not be durable before the
    /// next is sent, so there can be several.
    unstored: Vec<usize>,
    /// The requests, by their place in `recorded`, that the harness sent
    /// again after its process ended.
    repeated: BTreeSet<usize>,
}

struct Shared {
    script: Script,
    names: NameTable,
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A handler that panicked has already failed its test, and the
        // state it left is still the record of what arrived.
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// The response to a request the script does not expect. Its status is one
/// a harness does not retry, so the run ends and the scenario fails on the
/// problem recorded with it.
fn unexpected(problem: &str) -> Response {
    Response::json(
        400,
        &json!({ "error": { "type": "harness_kit_unexpected_request", "message": problem } }),
    )
}

fn substitute(text: &str, captures: &BTreeMap<String, String>) -> Result<String, String> {
    let mut result = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("{{capture.") {
        result.push_str(&rest[..start]);
        let after = &rest[start + "{{capture.".len()..];
        let end = after
            .find("}}")
            .ok_or_else(|| format!("`{text}` opens a capture and does not close it"))?;
        let name = &after[..end];
        let value = captures
            .get(name)
            .ok_or_else(|| format!("no earlier step captured `{name}`"))?;
        result.push_str(value);
        rest = &after[end + 2..];
    }
    result.push_str(rest);
    Ok(result)
}

fn substitute_value(value: &mut Value, captures: &BTreeMap<String, String>) -> Result<(), String> {
    match value {
        Value::String(text) => *text = substitute(text, captures)?,
        Value::Array(items) => {
            for item in items {
                substitute_value(item, captures)?;
            }
        }
        Value::Object(members) => {
            for member in members.values_mut() {
                substitute_value(member, captures)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn capture(capture: &Capture, view: &RequestView) -> Result<String, String> {
    let output = match capture.output_of {
        Some(ordinal) => view
            .items
            .iter()
            .find_map(|item| match item {
                Item::Output { of, text, .. } if *of == Some(ordinal) => Some(text.clone()),
                _ => None,
            })
            .ok_or_else(|| {
                format!(
                    "capture `{}`: the request holds no output of call {ordinal}",
                    capture.name
                )
            })?,
        None => view
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Message { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n"),
    };
    let output = &output;
    if capture.withheld {
        return held_handle(output)
            .map(|handle| handle.as_str().to_owned())
            .ok_or_else(|| {
                format!(
                    "capture `{}`: the output holds no withheld view that names a handle",
                    capture.name
                )
            });
    }
    let mut value = output.clone();
    if let Some(pointer) = &capture.pointer {
        let parsed: Value = serde_json::from_str(output).map_err(|error| {
            format!(
                "capture `{}`: the output is not JSON: {error}",
                capture.name
            )
        })?;
        let found = parsed.pointer(pointer).ok_or_else(|| {
            format!(
                "capture `{}`: the output has nothing at `{pointer}`",
                capture.name
            )
        })?;
        value = match found {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
    }
    if let Some(after) = &capture.after {
        let start = value.find(after.as_str()).ok_or_else(|| {
            format!(
                "capture `{}`: the output does not hold `{after}`",
                capture.name
            )
        })?;
        value = value[start + after.len()..].to_owned();
    }
    if let Some(until) = &capture.until {
        let end = value.find(until.as_str()).ok_or_else(|| {
            format!(
                "capture `{}`: the output does not hold `{until}` after the value's start",
                capture.name
            )
        })?;
        value.truncate(end);
    }
    Ok(value)
}

/// The handle the withheld view in `output` names, where the output holds
/// one that names a handle.
fn held_handle(output: &str) -> Option<Handle> {
    // The records crate writes the view's text around the handle. Writing
    // it around a marker gives the text before the handle and after it.
    const MARKER: &str = "KIT-HANDLE";
    let around = ShownView::withheld(Some(&Handle(MARKER.into()))).text;
    let (before, after) = around.split_once(MARKER)?;
    let start = output.find(before)? + before.len();
    let length = output[start..].find(after)?;
    let view = ShownView::withheld(Some(&Handle(output[start..start + length].into())));
    view.held()
}

impl Shared {
    fn respond(
        &self,
        step: usize,
        format: WireFormat,
        view: &RequestView,
        captures: &BTreeMap<String, String>,
    ) -> Result<Option<Response>, String> {
        Ok(Some(match &self.script.steps[step].respond {
            Respond::Message(reply) => {
                let mut reply = reply.clone();
                if let Some(text) = &mut reply.text {
                    *text = substitute(text, captures)?;
                }
                for call in &mut reply.calls {
                    call.tool = self.names.to_harness(&call.tool).to_owned();
                    substitute_value(&mut call.input, captures)?;
                    if let Some(text) = &mut call.arguments_text {
                        *text = substitute(text, captures)?;
                    }
                }
                let model = view.model.as_deref().unwrap_or_default();
                // The steps of a script are numbered from 1 where a reply
                // shows the number.
                write_reply(format, &reply, step + 1, model, view.stream)
            }
            Respond::Status(status) => {
                let mut body = status.body.clone();
                substitute_value(&mut body, captures)?;
                Response::json(status.code, &body)
            }
            Respond::Compaction(value) => {
                let mut body = value.clone();
                substitute_value(&mut body, captures)?;
                Response::json(200, &body)
            }
            Respond::Redirect(location) => {
                if location.contains(['\r', '\n']) {
                    return Err("the redirect location contains a line break".into());
                }
                Response {
                    status: 307,
                    headers: vec![("location".into(), location.clone())],
                    body: Body::Whole(Vec::new()),
                }
            }
            Respond::Short(raw) | Respond::Silent(raw) | Respond::Raw(raw) => Response {
                status: raw.status,
                headers: vec![("content-type".into(), raw.content_type.clone())],
                body: {
                    let prefix = substitute(&raw.body, captures)?.into_bytes();
                    match self.script.steps[step].respond {
                        Respond::Short(_) => Body::Incomplete {
                            prefix,
                            silent: false,
                        },
                        Respond::Silent(_) => Body::Incomplete {
                            prefix,
                            silent: true,
                        },
                        _ => Body::Whole(prefix),
                    }
                },
            },
            Respond::Drop => return Ok(None),
        }))
    }
}

impl Handler for Shared {
    fn handle(&self, request: Request, peer: &Peer<'_>) -> Reply {
        let arrived = clock::now();
        let compact = request.path() == crate::wire::COMPACT;
        let format = crate::wire::format_at(request.path());
        // Concurrent sessions can decode their large prompts in parallel.
        // Sequential scripts preserve the order the requests arrived in.
        let mut state = self.lock();
        let routed = if state.route.is_some() {
            drop(state);
            let view = read_request(self.script.format, &request.body);
            state = self.lock();
            Some(view)
        } else {
            None
        };
        let index = state.recorded.len();
        state.recorded.push(Recorded {
            method: request.method.clone(),
            target: request.target.clone(),
            headers: request.headers,
            body: request.body,
            format,
            step: None,
            arrived,
            left: None,
            closed: None,
            dropped: None,
        });
        // Requests are numbered from 1 where a problem names one.
        let number = index + 1;
        let refuse = |mut state: MutexGuard<'_, State>, problem: String| {
            state.problems.push(problem.clone());
            state.writing += 1;
            self.changed.notify_all();
            Reply::Tracked {
                response: unexpected(&problem),
                request: index,
            }
        };

        state.arriving += 1;
        state.parked.insert(index);
        if state.canceling {
            state.stale.insert(index);
        }
        let until = Instant::now() + DECISION_LIMIT;
        while !state.stopping
            && (state.undecided || state.acting || state.stale.contains(&index))
            && Instant::now() < until
            && (state.undecided || !peer.closed())
        {
            state = self
                .changed
                .wait_timeout(state, CLOSED_INTERVAL)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        let waited = state.undecided || state.acting || state.stale.contains(&index);
        state.parked.remove(&index);
        state.arriving -= 1;
        if state.stopping {
            return Reply::Drop;
        }
        if state.interrupted_at.is_some() && peer.closed() {
            // A process that has ended sent it, and the harness sends it
            // again, or it is of a run that was canceled before the gateway
            // answered. It is at no step.
            state.repeated.insert(index);
            state.recorded[index].dropped = Some(clock::now());
            self.changed.notify_all();
            return Reply::Drop;
        }
        if waited {
            let what = if state.stale.contains(&index) {
                "the harness did not close a request of a run that was canceled"
            } else {
                "the kit did not say what the harness had stored"
            };
            return refuse(state, format!("request {number}: {what}"));
        }
        // The first request of a process that was started again is the first
        // one like it that the process before lost the attempt of. Those
        // after it are sent again in their turn. A request of a run that was
        // canceled has no attempt either, and is not sent again.
        let unstored = std::mem::take(&mut state.unstored);
        let alike: Vec<usize> = (0..unstored.len())
            .filter(|place| state.recorded[unstored[*place]].body == state.recorded[index].body)
            .collect();
        // Several are alike where each but the last failed and was sent
        // again, as one whose response held nothing is in a run that no
        // tool ends (AGENT-17). Where one
        // of those was answered, it was canceled, and which of them the
        // harness sends again cannot be told.
        let answered = |place: &usize| {
            state.recorded[unstored[*place]].step.is_some_and(|step| {
                matches!(&self.script.steps[step].respond,
                    Respond::Message(reply) if !reply.calls.is_empty()
                        || reply.text.as_deref().is_some_and(|text| !text.trim().is_empty()))
            })
        };
        if alike
            .split_last()
            .is_some_and(|(_, earlier)| earlier.iter().any(answered))
        {
            return refuse(
                state,
                format!(
                    "request {number}: more than one request before it may be the one it repeats"
                ),
            );
        }
        if let Some(place) = alike.first().copied()
            && let Some(step) = state.recorded[unstored[place]].step
        {
            state.next = step;
            state.repeated.extend(&unstored[place..]);
        }
        let (step, routed) = match (&mut state.route, routed) {
            (Some(route), Some(Ok(view))) => match route(&view) {
                Ok(step) => (step, Some(view)),
                Err(problem) => return refuse(state, problem),
            },
            (_, Some(Err(problem))) => return refuse(state, problem),
            _ => (state.next, None),
        };
        let Some(expected) = self.script.steps.get(step) else {
            let steps = self.script.steps.len();
            return refuse(
                state,
                format!(
                    "request {number} ({} {}) arrived after the last of the script's {steps} steps",
                    request.method, request.target
                ),
            );
        };
        let wanted = expected.format.unwrap_or(self.script.format);
        let wants_compact = matches!(expected.respond, Respond::Compaction(_));
        if request.method != "POST" || format != Some(wanted) || compact != wants_compact {
            return refuse(
                state,
                format!(
                    "request {number} is {} {}, and step {} of the script expects POST {}",
                    request.method,
                    request.target,
                    step + 1,
                    if wants_compact {
                        crate::wire::COMPACT
                    } else {
                        crate::wire::path(wanted)
                    }
                ),
            );
        }
        let view = match routed
            .filter(|_| wanted == self.script.format)
            .map_or_else(|| read_request(wanted, &state.recorded[index].body), Ok)
        {
            Ok(view) => view,
            Err(problem) => return refuse(state, format!("request {number}: {problem}")),
        };
        state.next += 1;
        state.recorded[index].step = Some(step);
        for wanted in &expected.capture {
            match capture(wanted, &view) {
                Ok(value) => {
                    state.captures.insert(wanted.name.clone(), value);
                }
                Err(problem) => return refuse(state, format!("request {number}: {problem}")),
            }
        }
        self.changed.notify_all();

        if expected.hold {
            state.waiting.insert(index);
            let mut check = Instant::now() + CLOSED_INTERVAL;
            while !state.stopping
                && !state.abandoned.contains(&index)
                && (!state.released.contains(&step)
                    || state.interrupted_at.is_some_and(|end| index < end))
            {
                // The wait ends when a scenario releases or abandons the
                // request. Between two looks at that, the handler looks at
                // whether the harness is still there.
                // Other requests wake all waiters. Keep the same deadline
                // across those wakes so a busy gateway still reclaims sockets.
                let now = Instant::now();
                if now < check {
                    state = self
                        .changed
                        .wait_timeout(state, check - now)
                        .unwrap_or_else(|poisoned| poisoned.into_inner())
                        .0;
                    continue;
                }
                check = now + CLOSED_INTERVAL;
                if peer.closed() {
                    // A killed harness cannot receive the reply. Leave
                    // the script position for the restart decision and
                    // return the socket worker to the pool immediately.
                    state.recorded[index].closed = Some(clock::now());
                    state.waiting.remove(&index);
                    self.changed.notify_all();
                    return Reply::Drop;
                }
            }
            state.waiting.remove(&index);
            if state.abandoned.remove(&index) || state.stopping {
                state.recorded[index].dropped = Some(clock::now());
                self.changed.notify_all();
                return Reply::Drop;
            }
        }
        // Snapshot substitutions at the script's decision point. Encoding
        // one response can proceed alongside arrivals on other sockets.
        let captures = state.captures.clone();
        state.writing += 1;
        drop(state);
        let response = match self.respond(step, wanted, &view, &captures) {
            Ok(Some(response)) => response,
            Ok(None) => {
                let mut state = self.lock();
                state.writing -= 1;
                state.recorded[index].dropped = Some(clock::now());
                self.changed.notify_all();
                return Reply::Drop;
            }
            Err(problem) => {
                let mut state = self.lock();
                state.writing -= 1;
                return refuse(state, format!("step {}: {problem}", step + 1));
            }
        };
        self.changed.notify_all();
        Reply::Tracked {
            response,
            request: index,
        }
    }

    fn writing(&self, request: usize) {
        // The harness can sync as soon as it receives the response.
        self.lock().write_starts.insert(request, clock::now());
    }

    fn written(&self, request: usize, sent: bool) {
        let mut state = self.lock();
        state.writing -= 1;
        let started = state.write_starts.remove(&request);
        if sent {
            state.recorded[request].left = started;
        } else {
            state.recorded[request].dropped = Some(clock::now());
        }
        self.changed.notify_all();
    }
}

/// How often the handler of a held request looks at whether the harness
/// has closed the request's connection.
const CLOSED_INTERVAL: Duration = Duration::from_millis(20);

/// How long a request of a harness that was started again waits for the kit
/// to say what its store held.
const DECISION_LIMIT: Duration = Duration::from_secs(120);

/// How long a reader of the gateway's record waits for a response that is
/// being written. A write to a peer that is there ends at once, and a write
/// to a peer that is gone fails at once.
const WRITE_LIMIT: Duration = Duration::from_secs(10);

/// A running scripted gateway.
pub struct Gateway {
    server: Server,
    shared: Arc<Shared>,
    delay: Duration,
}

impl Drop for Gateway {
    fn drop(&mut self) {
        self.shared.lock().stopping = true;
        self.shared.changed.notify_all();
    }
}

impl Gateway {
    /// Starts a gateway on a loopback address that serves `script`, writing
    /// and reading tool names through `names`.
    pub fn start(script: Script, names: NameTable) -> io::Result<Self> {
        Self::start_delayed(script, names, Duration::ZERO)
    }

    /// Starts a gateway as [`Self::start`] does, whose every reply is held
    /// for `delay`.
    pub fn start_delayed(script: Script, names: NameTable, delay: Duration) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            script,
            names,
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        });
        let delayed = Delayed {
            handler: shared.clone(),
            delay,
        };
        let server = Server::start(Bind::Loopback, Arc::new(delayed))?;
        Ok(Self {
            server,
            shared,
            delay,
        })
    }

    /// Selects independent script steps by request for concurrent runs.
    /// Install before the first request on a single-format gateway.
    pub fn route(&self, route: impl FnMut(&RequestView) -> Result<usize, String> + Send + 'static) {
        let mut state = self.shared.lock();
        assert!(state.recorded.is_empty());
        state.route = Some(Box::new(route));
    }

    /// Where the gateway listens.
    pub fn address(&self) -> &Address {
        self.server.address()
    }

    /// The gateway's address as the base of a URL.
    pub fn url(&self) -> String {
        self.server
            .address()
            .url()
            .expect("the gateway listens on a loopback address")
    }

    /// The table the gateway writes and reads tool names through.
    pub fn names(&self) -> NameTable {
        self.shared.names
    }

    /// Wait for any response currently being written to record its departure
    /// time so clocks read afterward order at or after the last response.
    pub(crate) fn settle_writes(&self) -> bool {
        let state = self.shared.lock();
        let (state, _waited) = self
            .shared
            .changed
            .wait_timeout_while(state, WRITE_LIMIT.saturating_add(self.delay), |state| {
                state.writing > 0
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.writing == 0
    }

    /// Every request received so far, in the order they arrived. Waits up to
    /// the write limit plus the scripted delay for writes to finish. Only a
    /// completed response has a departure time.
    pub fn recorded(&self) -> Vec<Recorded> {
        let state = self.shared.lock();
        let (state, _waited) = self
            .shared
            .changed
            .wait_timeout_while(state, WRITE_LIMIT.saturating_add(self.delay), |state| {
                state.writing > 0
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.recorded.clone()
    }

    /// Each request the script did not expect, and each step that could not
    /// be served, as a sentence. A scenario with any has failed.
    pub fn problems(&self) -> Vec<String> {
        self.shared.lock().problems.clone()
    }

    /// How many steps of the script no request has reached.
    pub fn steps_left(&self) -> usize {
        let state = self.shared.lock();
        let reached = if state.route.is_some() {
            state
                .recorded
                .iter()
                .filter_map(|r| r.step)
                .collect::<BTreeSet<_>>()
                .len()
        } else {
            state.next
        };
        self.shared.script.steps.len() - reached
    }

    /// Waits until `count` requests have arrived. Returns whether they did
    /// before `limit` passed.
    pub fn wait_for_requests(&self, count: usize, limit: Duration) -> bool {
        let state = self.shared.lock();
        let (_state, waited) = self
            .shared
            .changed
            .wait_timeout_while(state, limit, |state| {
                state.recorded.len() - state.repeated.len() - state.arriving < count
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        !waited.timed_out()
    }

    /// Waits until a request has reached the script's step `step`, which
    /// counts from 0. Returns whether one did before `limit` passed.
    pub fn wait_for_step(&self, step: usize, limit: Duration) -> bool {
        let state = self.shared.lock();
        let (_state, waited) = self
            .shared
            .changed
            .wait_timeout_while(state, limit, |state| {
                !state
                    .recorded
                    .iter()
                    .any(|request| request.step == Some(step))
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        !waited.timed_out()
    }

    /// Waits up to `limit` for the harness to close the latest request at
    /// zero-based `step`. A retry supersedes the earlier attempt.
    pub fn wait_for_close(&self, step: usize, limit: Duration) -> bool {
        let state = self.shared.lock();
        let (_state, waited) = self
            .shared
            .changed
            .wait_timeout_while(state, limit, |state| {
                state
                    .recorded
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(index, request)| {
                        request.step == Some(step) && !state.repeated.contains(index)
                    })
                    .is_none_or(|(_, request)| request.closed.is_none())
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        !waited.timed_out()
    }

    /// Sends the response of a held step. `step` counts from 0.
    pub fn release(&self, step: usize) {
        self.release_all([step]);
    }

    /// Releases the initial responses of a concurrent sample together.
    pub fn release_all(&self, steps: impl IntoIterator<Item = usize>) {
        self.shared.lock().released.extend(steps);
        self.shared.changed.notify_all();
    }

    /// Closes the connection of each request that waits at the held step
    /// `step` with no response, and expects the step's request a second
    /// time, as a scenario that restarts the harness while the request is in
    /// flight does (HTEST-9). A request that arrives afterwards is held in
    /// the step, whether or not the abandoned connection has closed yet.
    pub fn abandon(&self, step: usize) {
        self.shared.lock().abandon(step);
        self.shared.changed.notify_all();
    }

    /// Keeps held requests waiting for peer closure so `await_close` can
    /// observe it even when the restart precedes the next socket check.
    /// New requests wait for [`Self::resumed`] to report the stored attempts.
    pub fn interrupted(&self) {
        let mut state = self.shared.lock();
        state.undecided = true;
        state.interrupted_at = Some(state.recorded.len());
        self.shared.changed.notify_all();
    }

    /// Says that the store of the process that ended holds `attempts`
    /// attempts of model requests. A harness stores an attempt after its
    /// response has arrived, so one that ended between the two sends the
    /// request again, and the script serves it by the same step (AGENT-47).
    pub fn resumed(&self, attempts: usize) {
        let mut state = self.shared.lock();
        state.undecided = false;
        let sent: Vec<usize> = (0..state.recorded.len())
            .filter(|index| {
                state.recorded[*index].step.is_some() && !state.repeated.contains(index)
            })
            .collect();
        state.unstored = sent.get(attempts..).unwrap_or_default().to_vec();
        self.shared.changed.notify_all();
    }

    /// Says whether the kit has actions of the scenario to make before it
    /// waits for anything. While it has, no request is answered.
    pub fn acting(&self, acting: bool) {
        self.shared.lock().acting = acting;
        self.shared.changed.notify_all();
    }

    /// Says that the harness accepted a request to cancel its run. Where a
    /// process of the harness has ended, a request that has no step yet is
    /// the canceled run's and is never answered, and neither is one that
    /// arrives before [`Self::run_ended`].
    pub fn canceled(&self) {
        let mut state = self.shared.lock();
        if state.interrupted_at.is_some() {
            let parked = state.parked.clone();
            state.stale.extend(parked);
            state.canceling = true;
        }
        self.shared.changed.notify_all();
    }

    /// Says that the canceled run has ended, so that the next request is of
    /// another run.
    pub fn run_ended(&self) {
        self.shared.lock().canceling = false;
    }

    /// The requests received so far, without each that the harness sent
    /// again after [`Self::interrupted`]: those a harness that was not
    /// interrupted would have sent.
    pub fn recorded_once(&self) -> Vec<Recorded> {
        let recorded = self.recorded();
        let state = self.shared.lock();
        recorded
            .into_iter()
            .enumerate()
            .filter(|(index, _)| !state.repeated.contains(index))
            .map(|(_, request)| request)
            .collect()
    }

    /// Each request so far as a wait of the harness on the gateway
    /// (HTEST-1), as [`Recorded::wait`] states it. A request that has not
    /// ended is a wait with no end.
    pub fn waits(&self) -> Vec<Wait> {
        self.recorded().iter().map(Recorded::wait).collect()
    }
}

impl State {
    fn abandon(&mut self, step: usize) {
        let waiting: Vec<usize> = self
            .waiting
            .iter()
            .copied()
            .filter(|&request| self.recorded[request].step == Some(step))
            .collect();
        self.abandoned.extend(waiting);
        self.next = self.next.min(step);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{http::send, wire::ScriptedCall};

    const LIMIT: Duration = Duration::from_secs(10);

    fn message(text: &str) -> Step {
        Step {
            format: None,
            capture: Vec::new(),
            hold: false,
            respond: Respond::Message(ModelReply {
                text: Some(text.into()),
                ..ModelReply::default()
            }),
        }
    }

    fn gateway(format: WireFormat, steps: Vec<Step>) -> Gateway {
        Gateway::start(Script { format, steps }, NameTable::today()).unwrap()
    }

    fn post(gateway: &Gateway, path: &str, body: &Value) -> Response {
        send(
            gateway.address(),
            "POST",
            path,
            &[("content-type", "application/json")],
            body.to_string().as_bytes(),
        )
        .unwrap()
    }

    fn json(response: &Response) -> Value {
        serde_json::from_slice(&response.bytes()).unwrap()
    }

    #[test]
    fn a_capture_reads_a_part_of_an_output_or_says_what_it_lacks() {
        let read = |output: &str, change: &dyn Fn(&mut Capture)| {
            let mut wanted = Capture {
                name: "id".into(),
                output_of: Some(0),
                pointer: None,
                after: None,
                until: None,
                withheld: false,
            };
            change(&mut wanted);
            let view = RequestView {
                items: vec![Item::Output {
                    of: Some(0),
                    tool: None,
                    text: output.into(),
                }],
                ..RequestView::default()
            };
            capture(&wanted, &view)
        };
        let output = r#"{"id":"file 7, page 2","size":3}"#;

        assert_eq!(read(output, &|_| {}).unwrap(), output);
        let part = read(output, &|wanted| {
            wanted.pointer = Some("/id".into());
            wanted.after = Some("file ".into());
            wanted.until = Some(",".into());
        });
        assert_eq!(part.unwrap(), "7");
        let size = read(output, &|wanted| wanted.pointer = Some("/size".into()));
        assert_eq!(size.unwrap(), "3");

        type Change<'a> = &'a dyn Fn(&mut Capture);
        let refused: [(&str, Change<'_>, &str); 6] = [
            (
                output,
                &|wanted| wanted.output_of = Some(1),
                "the request holds no output of call 1",
            ),
            (
                output,
                &|wanted| wanted.withheld = true,
                "holds no withheld view that names a handle",
            ),
            (
                "words",
                &|wanted| wanted.pointer = Some("/id".into()),
                "the output is not JSON",
            ),
            (
                output,
                &|wanted| wanted.pointer = Some("/name".into()),
                "the output has nothing at `/name`",
            ),
            (
                output,
                &|wanted| wanted.after = Some("folder ".into()),
                "the output does not hold `folder `",
            ),
            (
                output,
                &|wanted| wanted.until = Some(";".into()),
                "the output does not hold `;` after the value's start",
            ),
        ];
        for (output, change, why) in refused {
            let said = read(output, change).unwrap_err();
            assert!(said.starts_with("capture `id`: "), "{said}");
            assert!(said.contains(why), "{said}");
        }
    }

    #[test]
    fn each_request_gets_the_next_scripted_response_and_is_recorded_whole() {
        let gateway = gateway(WireFormat::Responses, vec![message("one"), message("two")]);
        let first = json!({ "model": "m", "input": "hello" });
        let second = json!({ "model": "m", "input": "again" });
        let replies = [
            json(&post(&gateway, "/v1/responses", &first)),
            json(&post(&gateway, "/v1/responses", &second)),
        ];
        assert_eq!(replies[0]["output"][0]["content"][0]["text"], "one");
        assert_eq!(replies[1]["output"][0]["content"][0]["text"], "two");
        let recorded = gateway.recorded();
        assert_eq!(recorded[0].body, first.to_string().as_bytes());
        assert_eq!(recorded[1].body, second.to_string().as_bytes());
        assert_eq!(recorded[1].step, Some(1));
        assert!(
            recorded[0]
                .left
                .is_some_and(|left| left >= recorded[0].arrived)
        );
        assert_eq!(gateway.steps_left(), 0);
        assert_eq!(gateway.problems(), Vec::<String>::new());
    }

    #[test]
    fn the_wire_counter_detects_duplicate_and_double_encoded_bodies() {
        let gateway = gateway(WireFormat::Responses, vec![message("one")]);
        post(
            &gateway,
            "/v1/responses",
            &json!({"model":"m","input":"hello"}),
        );
        let mut request = gateway.recorded().pop().unwrap();
        assert_eq!(request.wire_bodies().unwrap(), 1);
        request.body.extend_from_within(..);
        assert_eq!(request.wire_bodies().unwrap(), 2);
        request.body = br#""{}""#.to_vec();
        assert!(request.wire_bodies().is_err());
    }

    #[test]
    fn a_request_after_the_last_step_fails_the_scenario() {
        let gateway = gateway(WireFormat::Responses, vec![message("one")]);
        let body = json!({ "model": "m", "input": "hello" });
        post(&gateway, "/v1/responses", &body);
        let response = post(&gateway, "/v1/responses", &body);
        assert_eq!(response.status, 400);
        let problems = gateway.problems();
        assert_eq!(problems.len(), 1);
        assert!(
            problems[0].contains("arrived after the last"),
            "{problems:?}"
        );
        assert_eq!(gateway.recorded().len(), 2);
    }

    #[test]
    fn a_request_in_another_format_than_the_configured_one_fails_the_scenario() {
        let gateway = gateway(WireFormat::Responses, vec![message("one")]);
        let body = json!({ "model": "m", "messages": [] });
        let response = post(&gateway, "/v1/chat/completions", &body);
        assert_eq!(response.status, 400);
        assert!(gateway.problems()[0].contains("expects POST /v1/responses"));
        assert_eq!(gateway.steps_left(), 1);
    }

    #[test]
    fn a_request_that_is_no_model_request_fails_the_scenario() {
        let gateway = gateway(WireFormat::Responses, vec![message("one")]);
        let response = send(gateway.address(), "GET", "/v1/models", &[], b"").unwrap();
        assert_eq!(response.status, 400);
        assert_eq!(gateway.problems().len(), 1);
    }

    #[test]
    fn a_step_replies_in_the_format_it_names() {
        let mut second = message("two");
        second.format = Some(WireFormat::ChatCompletions);
        let third = Step {
            format: Some(WireFormat::CodexResponses),
            ..message("three")
        };
        let gateway = gateway(WireFormat::Responses, vec![message("one"), second, third]);
        post(
            &gateway,
            "/v1/responses",
            &json!({ "model": "m", "input": "a" }),
        );
        let chat = post(
            &gateway,
            "/v1/chat/completions",
            &json!({ "model": "m", "messages": [] }),
        );
        assert_eq!(json(&chat)["choices"][0]["message"]["content"], "two");
        let codex = post(
            &gateway,
            "/backend-api/codex/responses",
            &json!({ "model": "m", "input": [], "stream": true }),
        );
        assert_eq!(codex.header("content-type"), Some("text/event-stream"));
        assert!(String::from_utf8(codex.bytes()).unwrap().contains("three"));
        assert_eq!(gateway.problems(), Vec::<String>::new());
    }

    #[test]
    fn a_reply_takes_a_value_from_an_earlier_request_and_names_tools_as_the_harness_does() {
        let call = |tool: &str, input: Value| ScriptedCall {
            tool: tool.into(),
            input,
            arguments_text: None,
        };
        let steps = vec![
            Step {
                respond: Respond::Message(ModelReply {
                    calls: vec![call("mint", json!({}))],
                    ..ModelReply::default()
                }),
                ..message("")
            },
            Step {
                capture: vec![
                    Capture {
                        name: "handle".into(),
                        output_of: Some(0),
                        pointer: Some("/handle".into()),
                        after: None,
                        until: None,
                        withheld: false,
                    },
                    Capture {
                        name: "word".into(),
                        output_of: Some(0),
                        pointer: Some("/note".into()),
                        after: Some("is ".into()),
                        until: Some(".".into()),
                        withheld: false,
                    },
                ],
                respond: Respond::Message(ModelReply {
                    text: Some("Using {{capture.handle}} and {{capture.word}}.".into()),
                    calls: vec![call("finish", json!({ "about": ["{{capture.handle}}"] }))],
                    ..ModelReply::default()
                }),
                ..message("")
            },
        ];
        let gateway = gateway(WireFormat::Responses, steps);
        post(
            &gateway,
            "/v1/responses",
            &json!({ "model": "m", "input": "go" }),
        );
        let second = json!({ "model": "m", "input": [
            { "type": "function_call", "call_id": "c1", "name": "mint", "arguments": "{}" },
            { "type": "function_call_output", "call_id": "c1",
              "output": "{\"handle\":\"h_42\",\"note\":\"The word is rye.\"}" },
        ] });
        let reply = json(&post(&gateway, "/v1/responses", &second));
        assert_eq!(gateway.problems(), Vec::<String>::new());
        assert_eq!(
            reply["output"][0]["content"][0]["text"],
            "Using h_42 and rye."
        );
        assert_eq!(reply["output"][1]["name"], "finish_task");
        assert_eq!(reply["output"][1]["arguments"], "{\"about\":[\"h_42\"]}");
    }

    #[test]
    fn htest_9_the_handle_a_withheld_view_names_is_captured_where_the_output_holds_it() {
        let view = ShownView::withheld(Some(&Handle("h-7".into()))).text;
        assert_eq!(held_handle(&view), Some(Handle("h-7".into())));
        // An adapter may write the view inside an object of its own.
        let wrapped = json!({ "outcome": view, "class": "ceiling" }).to_string();
        assert_eq!(held_handle(&wrapped), Some(Handle("h-7".into())));
        // A view withheld because the outcome had no label names no handle.
        assert_eq!(held_handle(&ShownView::withheld(None).text), None);
        assert_eq!(held_handle("order h-7 found"), None);
    }

    #[test]
    fn a_capture_the_request_cannot_supply_fails_the_scenario() {
        let step = Step {
            capture: vec![Capture {
                name: "handle".into(),
                output_of: Some(0),
                pointer: None,
                after: None,
                until: None,
                withheld: false,
            }],
            ..message("one")
        };
        let gateway = gateway(WireFormat::Responses, vec![step]);
        let response = post(
            &gateway,
            "/v1/responses",
            &json!({ "model": "m", "input": "go" }),
        );
        assert_eq!(response.status, 400);
        assert!(gateway.problems()[0].contains("holds no output of call 0"));
    }

    #[test]
    fn a_scripted_failure_and_a_dropped_connection_are_served_in_turn() {
        let steps = vec![
            Step {
                respond: Respond::Status(StatusReply {
                    code: 503,
                    body: json!({ "error": { "message": "overloaded" } }),
                }),
                ..message("")
            },
            Step {
                respond: Respond::Drop,
                ..message("")
            },
            message("third time"),
        ];
        let gateway = gateway(WireFormat::ChatCompletions, steps);
        let body = json!({ "model": "m", "messages": [] });
        assert_eq!(post(&gateway, "/v1/chat/completions", &body).status, 503);
        let dropped = send(
            gateway.address(),
            "POST",
            "/v1/chat/completions",
            &[],
            body.to_string().as_bytes(),
        );
        assert!(dropped.is_err());
        let third = json(&post(&gateway, "/v1/chat/completions", &body));
        assert_eq!(third["choices"][0]["message"]["content"], "third time");
        let recorded = gateway.recorded();
        assert_eq!(recorded.len(), 3);
        assert_eq!(recorded[1].left, None);
        // The dropped request is a wait that ended when it was dropped.
        assert!(recorded[1].dropped.is_some());
        assert_eq!(recorded[1].wait().to, recorded[1].dropped);
        assert_eq!(gateway.problems(), Vec::<String>::new());
    }

    #[test]
    fn a_scripted_status_holds_a_value_from_an_earlier_request() {
        let steps = vec![Step {
            capture: vec![Capture {
                name: "handle".into(),
                output_of: Some(0),
                pointer: None,
                after: None,
                until: None,
                withheld: false,
            }],
            respond: Respond::Status(StatusReply {
                code: 400,
                body: json!({ "error": { "message": "no such handle: {{capture.handle}}" } }),
            }),
            ..message("")
        }];
        let gateway = gateway(WireFormat::Responses, steps);
        let body = json!({ "model": "m", "input": [
            { "type": "function_call", "call_id": "c1", "name": "mint", "arguments": "{}" },
            { "type": "function_call_output", "call_id": "c1", "output": "h_42" },
        ] });
        let reply = json(&post(&gateway, "/v1/responses", &body));
        assert_eq!(reply["error"]["message"], "no such handle: h_42");
        assert_eq!(gateway.problems(), Vec::<String>::new());
    }

    #[test]
    fn a_request_has_left_once_its_response_has_been_read() {
        let gateway = gateway(WireFormat::Responses, vec![message("one")]);
        let before = clock::now();
        post(
            &gateway,
            "/v1/responses",
            &json!({ "model": "m", "input": "go" }),
        );
        let recorded = gateway.recorded();
        let after = clock::now();
        assert!(
            recorded[0]
                .left
                .is_some_and(|left| left >= recorded[0].arrived)
        );
        assert_eq!(gateway.shared.lock().writing, 0);
        // The times are on the kit's clock, which every wait shares.
        let wait = recorded[0].wait();
        assert!(before <= wait.from && wait.to.unwrap() <= after);
    }

    #[test]
    fn an_incomplete_write_never_publishes_a_departure() {
        use std::io::Read;

        let step = Step {
            respond: Respond::Silent(RawReply {
                status: 200,
                content_type: "application/json".into(),
                body: "{".into(),
            }),
            ..message("unused")
        };
        let gateway = gateway(WireFormat::Responses, vec![step]);
        let mut stream = sent(&gateway, "go");
        stream.set_read_timeout(Some(LIMIT)).unwrap();
        stream.read_exact(&mut [0]).unwrap();
        // The writer waits for the peer to close. Inspect the snapshot a
        // reader would get if its wait expired here.
        let left = gateway.shared.lock().recorded[0].left;
        stream.shutdown(std::net::Shutdown::Both).unwrap();
        assert_eq!(left, None);
        let recorded = gateway.recorded();
        assert_eq!(recorded[0].left, None);
        assert!(recorded[0].dropped.is_some());
    }

    #[test]
    fn a_held_response_leaves_when_it_is_released() {
        let step = Step {
            hold: true,
            ..message("late")
        };
        let gateway = Arc::new(gateway(WireFormat::Responses, vec![step]));
        let asking = std::thread::spawn({
            let gateway = gateway.clone();
            move || {
                post(
                    &gateway,
                    "/v1/responses",
                    &json!({ "model": "m", "input": "go" }),
                )
            }
        });
        assert!(gateway.wait_for_requests(1, LIMIT));
        assert_eq!(gateway.recorded()[0].left, None);
        gateway.release(0);
        let reply = json(&asking.join().unwrap());
        assert_eq!(reply["output"][0]["content"][0]["text"], "late");
        assert!(gateway.recorded()[0].left.is_some());
    }

    #[test]
    fn htest_15_each_request_whose_attempt_was_lost_is_served_again_by_its_step() {
        let status = |code| Step {
            format: None,
            capture: Vec::new(),
            hold: false,
            respond: Respond::Status(StatusReply {
                code,
                body: Value::Null,
            }),
        };
        let steps = vec![status(503), status(502), message("Hello.")];
        let gateway = gateway(WireFormat::Responses, steps);
        let body = json!({ "model": "m", "input": "go" });
        let codes = |count: usize| -> Vec<u16> {
            (0..count)
                .map(|_| post(&gateway, "/v1/responses", &body).status)
                .collect()
        };
        assert_eq!(codes(3), [503, 502, 200]);
        // The store holds the first attempt alone.
        gateway.interrupted();
        gateway.resumed(1);
        assert_eq!(codes(2), [502, 200]);
        assert_eq!(gateway.recorded_once().len(), 3);
        assert!(gateway.problems().is_empty());
    }

    #[test]
    fn htest_15_a_request_that_may_repeat_either_of_two_fails_the_run() {
        let steps = vec![message("Too late."), message("Second turn.")];
        let gateway = gateway(WireFormat::Responses, steps);
        let body = json!({ "model": "m", "input": "the same" });
        for _ in 0..2 {
            assert_eq!(post(&gateway, "/v1/responses", &body).status, 200);
        }
        gateway.interrupted();
        gateway.resumed(0);
        assert_eq!(post(&gateway, "/v1/responses", &body).status, 400);
        assert!(gateway.problems()[0].contains("may be the one it repeats"));
    }

    #[test]
    fn htest_15_a_blank_response_is_one_whose_request_may_be_sent_again() {
        let steps = vec![message(""), message("  "), message("Hello.")];
        let gateway = gateway(WireFormat::Responses, steps);
        let body = json!({ "model": "m", "input": "go" });
        let ask = || post(&gateway, "/v1/responses", &body).status;
        assert_eq!([ask(), ask()], [200, 200]);
        gateway.interrupted();
        gateway.resumed(0);
        assert_eq!([ask(), ask(), ask()], [200, 200, 200]);
        assert!(gateway.problems().is_empty());
    }

    #[test]
    fn htest_15_a_canceled_request_is_not_taken_for_one_that_is_sent_again() {
        let steps = vec![message("Too late."), message("Second turn.")];
        let gateway = gateway(WireFormat::Responses, steps);
        let ask = |input: &str| {
            let body = json!({ "model": "m", "input": input });
            post(&gateway, "/v1/responses", &body).status
        };
        assert_eq!([ask("one"), ask("two")], [200, 200]);
        // The store holds neither attempt, and the first one's run was
        // canceled.
        gateway.interrupted();
        gateway.resumed(0);
        assert_eq!(ask("two"), 200);
        assert_eq!(gateway.recorded_once().len(), 2);
        assert!(gateway.problems().is_empty());
    }

    /// Sends a request and returns its connection, whose response is unread.
    fn sent(gateway: &Gateway, input: &str) -> std::net::TcpStream {
        use std::io::Write;

        let Address::Loopback(address) = gateway.address() else {
            unreachable!("the gateway listens on a loopback address");
        };
        let body = json!({ "model": "m", "input": input }).to_string();
        let mut stream = std::net::TcpStream::connect(address).unwrap();
        write!(
            stream,
            "POST /v1/responses HTTP/1.1\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        stream
    }

    /// Waits until `count` requests wait for what the kit does next.
    fn parked(gateway: &Gateway, count: usize) {
        let state = gateway.shared.lock();
        let (state, _) = gateway
            .shared
            .changed
            .wait_timeout_while(state, LIMIT, |state| state.parked.len() != count)
            .unwrap();
        assert_eq!(state.parked.len(), count);
    }

    #[test]
    fn htest_15_a_restarted_harness_is_answered_after_the_kits_own_actions() {
        let gateway = gateway(WireFormat::Responses, vec![message("one")]);
        gateway.acting(true);
        gateway.interrupted();
        gateway.resumed(0);
        let asking = sent(&gateway, "go");
        parked(&gateway, 1);
        assert!(!gateway.wait_for_requests(1, CLOSED_INTERVAL * 5));
        assert_eq!(gateway.steps_left(), 1);
        gateway.acting(false);
        assert!(gateway.wait_for_step(0, LIMIT));
        parked(&gateway, 0);
        drop(asking);
    }

    #[test]
    fn htest_15_a_request_of_a_canceled_run_takes_no_step_whenever_it_arrives() {
        for early in [true, false] {
            let gateway = gateway(WireFormat::Responses, vec![message("the next turn")]);
            gateway.acting(true);
            gateway.interrupted();
            gateway.resumed(0);
            let before = early.then(|| sent(&gateway, "canceled"));
            if early {
                parked(&gateway, 1);
            }
            gateway.canceled();
            let asking = before.unwrap_or_else(|| sent(&gateway, "canceled"));
            parked(&gateway, 1);
            // Neither the end of the kit's actions nor the end of the run
            // has it answered.
            gateway.acting(false);
            gateway.run_ended();
            assert!(!gateway.wait_for_requests(1, CLOSED_INTERVAL * 5));
            drop(asking);
            parked(&gateway, 0);
            let body = json!({ "model": "m", "input": "next" });
            assert_eq!(post(&gateway, "/v1/responses", &body).status, 200);
            assert_eq!(gateway.recorded_once().len(), 1);
            assert!(gateway.problems().is_empty());
        }
    }

    #[test]
    fn a_held_request_whose_sender_closes_the_connection_is_seen_as_closed() {
        use std::{io::Write, net::TcpStream};

        let step = Step {
            hold: true,
            ..message("too late")
        };
        let gateway = gateway(WireFormat::Responses, vec![step]);
        let Address::Loopback(address) = gateway.address() else {
            unreachable!("the gateway listens on a loopback address");
        };
        let body = json!({ "model": "m", "input": "go" }).to_string();
        let mut stream = TcpStream::connect(address).unwrap();
        write!(
            stream,
            "POST /v1/responses HTTP/1.1\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        assert!(gateway.wait_for_requests(1, LIMIT));
        // The sender is still there, so the wait for its close runs out.
        assert!(!gateway.wait_for_close(0, CLOSED_INTERVAL * 5));
        assert_eq!(gateway.recorded()[0].closed, None);
        drop(stream);
        assert!(gateway.wait_for_close(0, LIMIT));
        gateway.release(0);
        let recorded = gateway.recorded();
        assert!(recorded[0].closed.is_some());
        assert!(gateway.shared.lock().waiting.is_empty());
        // A later release cannot extend the closed peer's wait.
        assert_eq!(recorded[0].wait().to, recorded[0].closed);
    }

    #[test]
    fn an_interruption_keeps_a_held_request_until_its_peer_closes() {
        let step = Step {
            hold: true,
            ..message("too late")
        };
        let gateway = gateway(WireFormat::Responses, vec![step, message("next turn")]);
        let asking = sent(&gateway, "wait");
        assert!(gateway.wait_for_step(0, LIMIT));

        gateway.interrupted();
        gateway.resumed(0);
        gateway.canceled();
        gateway.run_ended();
        // A release for the restarted process cannot answer the old request.
        gateway.release(0);
        assert!(!gateway.wait_for_close(0, Duration::ZERO));
        drop(asking);
        assert!(gateway.wait_for_close(0, LIMIT));
        let request = &gateway.recorded()[0];
        assert_eq!(request.dropped, None);
        assert_eq!(request.left, None);

        let body = json!({ "model": "m", "input": "continue" });
        assert_eq!(post(&gateway, "/v1/responses", &body).status, 200);
        assert_eq!(gateway.recorded_once()[1].step, Some(1));
        assert!(gateway.problems().is_empty());
    }

    #[test]
    fn a_retry_waits_for_its_own_close() {
        let held = || Step {
            hold: true,
            ..message("wait")
        };
        let gateway = gateway(WireFormat::Responses, vec![held(), held()]);
        let first = sent(&gateway, "wait");
        assert!(gateway.wait_for_step(0, LIMIT));
        let second = sent(&gateway, "next");
        assert!(gateway.wait_for_step(1, LIMIT));
        gateway.interrupted();
        drop((first, second));
        assert!(gateway.wait_for_close(0, LIMIT));
        assert!(gateway.wait_for_close(1, LIMIT));
        gateway.resumed(0);
        let retry = sent(&gateway, "wait");
        let (state, waited) = gateway
            .shared
            .changed
            .wait_timeout_while(gateway.shared.lock(), LIMIT, |s| !s.waiting.contains(&2))
            .unwrap();
        assert!(!waited.timed_out());
        assert_eq!(state.recorded[2].step, Some(0));
        drop(state);
        // Repeating step zero supersedes both attempts before step one arrives.
        assert!(!gateway.wait_for_close(1, Duration::ZERO));
        assert!(!gateway.wait_for_close(0, Duration::ZERO));
        drop(retry);
        assert!(gateway.wait_for_close(0, LIMIT));
    }

    #[test]
    fn shutdown_drops_an_interrupted_request_with_an_open_peer() {
        use std::io::Read;

        let gateway = gateway(
            WireFormat::Responses,
            vec![Step {
                hold: true,
                ..message("wait")
            }],
        );
        let mut peer = sent(&gateway, "wait");
        assert!(gateway.wait_for_step(0, LIMIT));
        gateway.interrupted();
        drop(gateway);
        peer.set_read_timeout(Some(LIMIT)).unwrap();
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    }

    #[test]
    fn an_abandoned_request_is_expected_a_second_time() {
        let step = Step {
            hold: true,
            ..message("after the restart")
        };
        let gateway = Arc::new(gateway(WireFormat::Responses, vec![step]));
        let body = json!({ "model": "m", "input": "go" });
        let first = std::thread::spawn({
            let (gateway, body) = (gateway.clone(), body.clone());
            move || {
                send(
                    gateway.address(),
                    "POST",
                    "/v1/responses",
                    &[],
                    body.to_string().as_bytes(),
                )
            }
        });
        assert!(gateway.wait_for_requests(1, LIMIT));
        gateway.abandon(0);
        assert!(first.join().unwrap().is_err());
        assert_eq!(gateway.steps_left(), 1);
        let abandoned = &gateway.recorded()[0];
        assert!(abandoned.dropped.is_some());
        assert_eq!(abandoned.wait().to, abandoned.dropped);

        let second = std::thread::spawn({
            let gateway = gateway.clone();
            move || post(&gateway, "/v1/responses", &body)
        });
        assert!(gateway.wait_for_requests(2, LIMIT));
        gateway.release(0);
        let reply = json(&second.join().unwrap());
        assert_eq!(
            reply["output"][0]["content"][0]["text"],
            "after the restart"
        );
        assert_eq!(gateway.problems(), Vec::<String>::new());
        assert_eq!(gateway.recorded().len(), 2);
    }

    #[test]
    fn a_request_that_arrives_before_the_abandoned_one_has_closed_is_held_in_its_place() {
        let step = Step {
            hold: true,
            ..message("after the restart")
        };
        let gateway = Arc::new(gateway(WireFormat::Responses, vec![step]));
        let body = json!({ "model": "m", "input": "go" });
        let ask = |gateway: &Arc<Gateway>| {
            std::thread::spawn({
                let (gateway, body) = (gateway.clone(), body.clone());
                move || {
                    send(
                        gateway.address(),
                        "POST",
                        "/v1/responses",
                        &[],
                        body.to_string().as_bytes(),
                    )
                }
            })
        };
        let first = ask(&gateway);
        assert!(gateway.wait_for_requests(1, LIMIT));
        // The step is abandoned and nothing wakes the first request's
        // handler, so the second request's handler is the next to read the
        // state, which is the order that a restart can produce.
        gateway.shared.lock().abandon(0);
        let second = ask(&gateway);
        assert!(gateway.wait_for_requests(2, LIMIT));
        // A handler records its request and reaches its wait without giving
        // up the state, so the second request is waiting by now.
        assert!(gateway.shared.lock().waiting.contains(&1));
        gateway.shared.changed.notify_all();
        assert!(first.join().unwrap().is_err());
        gateway.release(0);
        let reply = json(&second.join().unwrap().unwrap());
        assert_eq!(
            reply["output"][0]["content"][0]["text"],
            "after the restart"
        );
        assert_eq!(gateway.problems(), Vec::<String>::new());
    }

    #[test]
    fn a_recorded_request_is_viewed_with_this_designs_tool_names() {
        let gateway = gateway(WireFormat::Responses, vec![message("one")]);
        let body = json!({ "model": "m", "input": [
            { "type": "function_call", "call_id": "c1", "name": "finish_task", "arguments": "{}" },
            { "type": "function_call_output", "call_id": "c1", "output": "done" },
        ], "tools": [{ "type": "function", "name": "delegate_task", "description": "" }] });
        post(&gateway, "/v1/responses", &body);
        let view = gateway.recorded()[0].view(gateway.names()).unwrap();
        assert_eq!(view.tool_names(), ["delegate"]);
        assert_eq!(
            view.items[1],
            Item::Output {
                of: Some(0),
                tool: Some("finish".into()),
                text: "done".into()
            }
        );
    }
}
