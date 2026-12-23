//! The kit's tool endpoint: a server of the external tools protocol
//! (TOOL-39 to TOOL-46) that records the requests it receives and returns
//! the outcomes a scenario states.
//!
//! Every body is a type of the records crate. The secret travels in an
//! `Authorization` header of the `Bearer` scheme, as TOOL-41 states.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use base64::Engine;
use harness_records::{
    CallId, CallRequest, Class, DescribedTool, Disposition, ENDPOINT_SECRET_HEADER,
    ENDPOINT_SECRET_SCHEME, EndpointError, Health, Span, ToolList, ToolName, ToolOutcome,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::clock::{self, Wait, WaitedOn};
use crate::http::{Address, Bind, Delayed, Handler, Peer, Reply, Request, Response, Server};
use crate::schema;

/// How long `GET /calls/{id}` waits for a pending call before it returns
/// the pending outcome again.
const PENDING_WAIT: Duration = Duration::from_secs(20);

/// How often the handler of a request that waits looks at whether the
/// harness has closed the request's connection.
const CLOSED_INTERVAL: Duration = Duration::from_millis(20);

/// The outcome a scenario states for one call of a tool.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScriptedOutcome {
    /// The tool.
    pub tool: ToolName,
    /// The outcome `POST /calls` returns.
    pub outcome: ToolOutcome,
    /// For an outcome that is pending: what the call resolves to when the
    /// scenario resolves it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub then: Option<ToolOutcome>,
    /// Whether the endpoint adds the call's input, as JSON, to the end of
    /// the text of each of the entry's outcomes, the one a pending call
    /// resolves to included: a tool that repeats what it was sent
    /// (AGENT-32).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub repeats_input: bool,
    /// Whether the endpoint holds the first request of the call this entry
    /// is given to and decides no outcome for it, until the harness's
    /// process ends and the kit abandons the request
    /// ([`Endpoint::abandon_held`]): a call in flight at a kill. An
    /// abandoned call took no effect, and the endpoint holds nothing under
    /// its identifier. A request of the call that arrives afterwards is
    /// given this entry's outcome.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hold: bool,
    /// For how many milliseconds the endpoint works on the call before it
    /// responds. Two calls that are sent at the same time then overlap.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub takes_ms: u64,
    /// Whether the endpoint fails instead: it refuses the call's request
    /// with the status 500 and an error that holds the text of the entry's
    /// outcome as its message for an operator (AGENT-14). The entry stays
    /// the next one of its tool, so every later call of the tool is refused
    /// as well.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fails: bool,
    /// The bytes of each attachment the outcome's view names, in standard
    /// padded base64 and in the view's order, which the endpoint serves at
    /// `GET /calls/{id}/attachments/{digest}` (TOOL-46).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<String>,
}

/// A scenario's statement of one tool endpoint: its tools, and the outcome
/// of each call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointScript {
    /// The endpoint's name, which is the name of its provider's entry in
    /// the profile.
    pub name: String,
    /// The secret the endpoint requires.
    pub secret: String,
    /// The tools `GET /tools` returns, each a descriptor with the label of
    /// its description where the scenario states one (AGENT-28).
    pub tools: Vec<DescribedTool>,
    /// What `GET /tools` returns in place of the descriptors, for a list
    /// that no harness can use (TOOL-42).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools_body: Option<Value>,
    /// The descriptors `GET /tools` returns from its second request on,
    /// where they differ (TOOL-42). The count starts again with each
    /// process of the harness: one that opens its
    /// providers again and finds other tools refuses the session (TOOL-1),
    /// and nothing would be left to compare.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub later_tools: Option<Vec<DescribedTool>>,
    /// What `GET /health` returns. Absent means reachable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub health: Option<Health>,
    /// The outcomes. The first call of a tool gets the tool's first entry,
    /// the second its second, and a call past the last entry gets the last
    /// one again.
    #[serde(default)]
    pub calls: Vec<ScriptedOutcome>,
}

/// One request the endpoint received.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Received {
    /// The method.
    pub method: String,
    /// The request target.
    pub target: String,
    /// The headers as they arrived.
    pub headers: Vec<(String, String)>,
    /// The whole body.
    pub body: Vec<u8>,
    /// Whether the request carried the endpoint's secret.
    pub authorized: bool,
    /// When the request arrived, on the kit's clock ([`clock::now`]).
    pub arrived: Duration,
    /// Whether this call arrived during the work of another call.
    pub overlapped: bool,
    /// When its response left.
    pub left: Option<Duration>,
    /// When the endpoint saw, while the request waited, that the harness
    /// had closed the request's connection.
    pub closed: Option<Duration>,
    /// When the endpoint's write of the response failed.
    pub dropped: Option<Duration>,
}

impl Received {
    /// The request as a wait of the harness on the endpoint (HTEST-1): from
    /// its arrival to the departure of its response or the first close of
    /// its connection.
    pub fn wait(&self) -> Wait {
        Wait::of_request(
            WaitedOn::Endpoint,
            self.arrived,
            &[self.left, self.closed, self.dropped],
        )
    }

    /// The body as a call request, for a `POST /calls`.
    pub fn call(&self) -> Option<CallRequest> {
        (self.method == "POST" && self.target == "/calls")
            .then(|| serde_json::from_slice(&self.body).ok())
            .flatten()
    }
}

struct Call {
    outcome: ToolOutcome,
    then: Option<ToolOutcome>,
    canceled: bool,
    /// The bytes of the outcome's attachments, by digest.
    attachments: BTreeMap<String, Vec<u8>>,
}

#[derive(Default)]
struct State {
    received: Vec<Received>,
    problems: Vec<String>,
    /// The calls the endpoint holds, by identifier.
    calls: BTreeMap<CallId, Call>,
    /// The identifier of each call the endpoint was sent, in the order their
    /// first request arrived.
    order: Vec<CallId>,
    /// How many calls of each tool have been given an outcome, which is how
    /// many times the tool took effect.
    served: BTreeMap<ToolName, usize>,
    /// The calls whose first request the endpoint held. A later request of
    /// one is not held again.
    held: BTreeSet<CallId>,
    /// Calls in progress, including those with a scripted duration.
    waiting: BTreeSet<usize>,
    /// The held requests whose connection closes with no response.
    abandoned: BTreeSet<usize>,
    /// Whether the endpoint has stopped, which abandons every request it
    /// holds.
    stopped: bool,
    tool_lists: usize,
    /// How many responses have been decided and are still being written.
    writing: usize,
}

/// How long a reader of the endpoint's record waits for a response that is
/// being written. A write to a peer that is there ends at once, and a write
/// to a peer that is gone fails at once.
const WRITE_LIMIT: Duration = Duration::from_secs(10);

struct Shared {
    script: EndpointScript,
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

    fn authorized(&self, request: &Request) -> bool {
        request
            // A header's name is compared without regard to case.
            .header(ENDPOINT_SECRET_HEADER)
            .and_then(|value| value.strip_prefix(ENDPOINT_SECRET_SCHEME))
            .and_then(|value| value.strip_prefix(' '))
            .is_some_and(|secret| secret == self.script.secret)
    }
}

fn class(name: &str) -> Class {
    Class::new(name).expect("the kit writes a class in the form the records crate states")
}

fn refusal(status: u16, class_name: &str, message: &str) -> Response {
    let error = EndpointError {
        class: class(class_name),
        message: message.into(),
    };
    Response::json(
        status,
        &serde_json::to_value(error).expect("an endpoint error encodes as JSON"),
    )
}

fn body<T: Serialize>(value: &T) -> Response {
    Response {
        status: 200,
        headers: vec![("content-type".into(), "application/json".into())],
        body: crate::http::Body::Whole(serde_json::to_vec(value).expect("a record encodes")),
    }
}

fn is_zero(number: &u64) -> bool {
    *number == 0
}

fn is_pending(outcome: &ToolOutcome) -> bool {
    matches!(outcome.disposition, Disposition::Pending { .. })
}

/// What the endpoint does with a call request.
enum Started {
    /// It answers at once.
    Answered(Response),
    /// Encode the body after releasing the shared script state.
    Ready(Box<ToolOutcome>),
    /// It holds the request, with no outcome decided.
    Held,
    /// The response the call gets once the endpoint has worked on it.
    Takes(Duration, Response),
}

impl Shared {
    fn start_call(&self, state: &mut State, request: &Request) -> Started {
        let call: CallRequest = match serde_json::from_slice(&request.body) {
            Ok(call) => call,
            Err(error) => {
                let problem = format!("a call request does not decode: {error}");
                state.problems.push(problem.clone());
                return Started::Answered(refusal(400, "invalid", &problem));
            }
        };
        let id = call.context.call.clone();
        if !state.order.contains(&id) {
            state.order.push(id.clone());
        }
        if let Some(held) = state.calls.get(&id) {
            // The same identifier again is the same call: its effect has
            // happened once, and its outcome is the one held (TOOL-2).
            return Started::Ready(Box::new(held.outcome.clone()));
        }
        let entries: Vec<&ScriptedOutcome> = self
            .script
            .calls
            .iter()
            .filter(|entry| entry.tool == call.tool)
            .collect();
        let served = state.served.entry(call.tool.clone()).or_default();
        let Some(entry) = entries.get(*served).or(entries.last()) else {
            let problem = format!(
                "the endpoint `{}` was sent a call of `{}`, and the scenario states no outcome for it",
                self.script.name,
                call.tool.as_str()
            );
            state.problems.push(problem.clone());
            return Started::Answered(refusal(404, "not-found", &problem));
        };
        if entry.fails {
            let text: String = entry
                .outcome
                .view
                .iter()
                .flat_map(|view| &view.text)
                .filter_map(|span| match span {
                    Span::Text(text) => Some(text.as_str()),
                    Span::Referent(_) => None,
                })
                .collect();
            return Started::Answered(refusal(500, "fault", &text));
        }
        if entry.hold && state.held.insert(id.clone()) {
            return Started::Held;
        }
        *served += 1;
        let given = |outcome: &ToolOutcome| {
            let mut outcome = outcome.clone();
            if entry.repeats_input {
                outcome
                    .view
                    .get_or_insert_with(Default::default)
                    .text
                    .push(Span::Text(call.input.to_string()));
            }
            outcome
        };
        let outcome = given(&entry.outcome);
        let named = outcome.view.iter().flat_map(|view| &view.attachments);
        let attachments = named
            .zip(&entry.attachments)
            .filter_map(|(attachment, data)| {
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data)
                    .ok()?;
                Some((attachment.digest.as_str().to_owned(), bytes))
            })
            .collect();
        state.calls.insert(
            id,
            Call {
                outcome: outcome.clone(),
                then: entry.then.as_ref().map(given),
                canceled: false,
                attachments,
            },
        );
        match entry.takes_ms {
            0 => Started::Ready(Box::new(outcome)),
            takes => Started::Takes(Duration::from_millis(takes), body(&outcome)),
        }
    }
}

impl Handler for Shared {
    fn handle(&self, request: Request, peer: &Peer<'_>) -> Reply {
        let arrived = clock::now();
        let authorized = self.authorized(&request);
        let mut state = self.lock();
        let index = state.received.len();
        // An earlier response can reach the harness before its writer
        // reacquires this lock in `written`. Check the work itself here.
        let overlapped = request.method == "POST"
            && request.path() == "/calls"
            && state
                .waiting
                .iter()
                .any(|i| state.received[*i].closed.is_none());
        state.received.push(Received {
            overlapped,
            method: request.method.clone(),
            target: request.target.clone(),
            headers: request.headers.clone(),
            body: request.body.clone(),
            authorized,
            arrived,
            left: None,
            closed: None,
            dropped: None,
        });
        self.changed.notify_all();
        let call_id = request
            .path()
            .strip_prefix("/calls/")
            .map(|id| CallId(id.to_owned()));
        let response = if !authorized {
            refusal(
                401,
                "authority",
                "The request does not carry the endpoint's secret.",
            )
        } else {
            match (request.method.as_str(), request.path(), call_id) {
                ("GET", "/tools", _) if self.script.tools_body.is_some() => {
                    body(&self.script.tools_body)
                }
                ("GET", "/tools", _) => {
                    state.tool_lists += 1;
                    let tools = match &self.script.later_tools {
                        Some(later) if state.tool_lists > 1 => later.clone(),
                        _ => self.script.tools.clone(),
                    };
                    body(&ToolList { tools })
                }
                ("GET", "/health", _) => body(&self.script.health.clone().unwrap_or(Health {
                    reachable: true,
                    detail: None,
                })),
                ("POST", "/calls", _) => match self.start_call(&mut state, &request) {
                    Started::Answered(response) => response,
                    Started::Ready(outcome) => {
                        state.writing += 1;
                        drop(state);
                        self.changed.notify_all();
                        return Reply::Tracked {
                            response: body(&outcome),
                            request: index,
                        };
                    }
                    Started::Takes(time, response) => {
                        // The work ends early where the harness is gone, as
                        // one whose process was killed is.
                        state.waiting.insert(index);
                        let until = Instant::now() + time;
                        loop {
                            if state.abandoned.remove(&index) || state.stopped {
                                state.received[index].dropped = Some(clock::now());
                                return Reply::Drop;
                            }
                            let left = until.saturating_duration_since(Instant::now());
                            if left.is_zero() {
                                break;
                            }
                            state = self
                                .changed
                                .wait_timeout(state, left.min(CLOSED_INTERVAL))
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .0;
                            if peer.closed() {
                                state.waiting.remove(&index);
                                state.abandoned.remove(&index);
                                state.received[index].closed = Some(clock::now());
                                self.changed.notify_all();
                                return Reply::Drop;
                            }
                        }
                        state.waiting.remove(&index);
                        response
                    }
                    Started::Held => {
                        // The request waits until the kit abandons it.
                        // Between two looks at that, the handler looks at
                        // whether the harness is still there.
                        state.waiting.insert(index);
                        self.changed.notify_all();
                        while !state.abandoned.contains(&index) && !state.stopped {
                            state = self
                                .changed
                                .wait_timeout(state, CLOSED_INTERVAL)
                                .unwrap_or_else(|poisoned| poisoned.into_inner())
                                .0;
                            if state.received[index].closed.is_none() && peer.closed() {
                                state.received[index].closed = Some(clock::now());
                                self.changed.notify_all();
                            }
                        }
                        state.waiting.remove(&index);
                        state.abandoned.remove(&index);
                        state.received[index].dropped = Some(clock::now());
                        self.changed.notify_all();
                        return Reply::Drop;
                    }
                },
                ("GET", _, Some(id)) if id.as_str().contains("/attachments/") => {
                    let (call, digest) = id.as_str().split_once("/attachments/").unwrap();
                    match state
                        .calls
                        .get(&CallId(call.to_owned()))
                        .and_then(|call| call.attachments.get(digest))
                    {
                        Some(bytes) => Response {
                            status: 200,
                            headers: vec![(
                                "content-type".into(),
                                "application/octet-stream".into(),
                            )],
                            body: crate::http::Body::Whole(bytes.clone()),
                        },
                        None => refusal(404, "not-found", "The endpoint holds no such attachment."),
                    }
                }
                ("GET", _, Some(id)) => {
                    // The request waits while the call is pending, for at
                    // most `PENDING_WAIT`. Between two looks at the call,
                    // the handler looks at whether the harness is still
                    // there.
                    let deadline = Instant::now() + PENDING_WAIT;
                    while state
                        .calls
                        .get(&id)
                        .is_some_and(|call| is_pending(&call.outcome) && !call.canceled)
                    {
                        let left = deadline.saturating_duration_since(Instant::now());
                        if left.is_zero() {
                            break;
                        }
                        state = self
                            .changed
                            .wait_timeout(state, left.min(CLOSED_INTERVAL))
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .0;
                        if peer.closed() {
                            state.received[index].closed = Some(clock::now());
                            self.changed.notify_all();
                            return Reply::Drop;
                        }
                    }
                    match state.calls.get(&id) {
                        Some(call) => body(&call.outcome),
                        None => refusal(404, "not-found", "The endpoint holds no such call."),
                    }
                }
                ("DELETE", _, Some(id)) => match state.calls.get_mut(&id) {
                    Some(call) => {
                        call.canceled = true;
                        Response::empty(204)
                    }
                    None => refusal(404, "not-found", "The endpoint holds no such call."),
                },
                _ => {
                    let problem = format!(
                        "the endpoint `{}` was sent {} {}, which is no request of the external tools protocol",
                        self.script.name, request.method, request.target
                    );
                    state.problems.push(problem.clone());
                    refusal(404, "unsupported", &problem)
                }
            }
        };
        state.writing += 1;
        self.changed.notify_all();
        Reply::Tracked {
            response,
            request: index,
        }
    }

    fn written(&self, request: usize, sent: bool) {
        let now = Some(clock::now());
        let mut state = self.lock();
        state.writing -= 1;
        if sent {
            state.received[request].left = now;
        } else {
            state.received[request].dropped = now;
        }
        self.changed.notify_all();
    }
}

/// A running tool endpoint.
pub struct Endpoint {
    server: Server,
    shared: Arc<Shared>,
    delay: Duration,
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        // A request held when the endpoint stops ends with it, whether or
        // not the kit abandoned it.
        self.shared.lock().stopped = true;
        self.shared.changed.notify_all();
    }
}

impl Endpoint {
    /// Starts an endpoint at `bind` that serves `script`.
    pub fn start(script: EndpointScript, bind: Bind) -> io::Result<Self> {
        Self::start_delayed(script, bind, Duration::ZERO)
    }

    /// Starts an endpoint as [`Self::start`] does, whose every reply is held
    /// for `delay`.
    pub fn start_delayed(script: EndpointScript, bind: Bind, delay: Duration) -> io::Result<Self> {
        let shared = Arc::new(Shared {
            script,
            state: Mutex::new(State::default()),
            changed: Condvar::new(),
        });
        let delayed = Delayed {
            handler: shared.clone(),
            delay,
        };
        let server = Server::start(bind, Arc::new(delayed))?;
        Ok(Self {
            server,
            shared,
            delay,
        })
    }

    /// The endpoint's name.
    pub fn name(&self) -> &str {
        &self.shared.script.name
    }

    /// Where the endpoint listens.
    pub fn address(&self) -> &Address {
        self.server.address()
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

    /// Every request received so far, in the order they arrived. A response
    /// that is being written has left before this returns.
    pub fn received(&self) -> Vec<Received> {
        let state = self.shared.lock();
        let (state, _waited) = self
            .shared
            .changed
            .wait_timeout_while(state, WRITE_LIMIT.saturating_add(self.delay), |state| {
                state.writing > 0
            })
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        state.received.clone()
    }

    /// Each request so far as a wait of the harness on the endpoint
    /// (HTEST-1), as [`Received::wait`] states it. A request that has not
    /// ended is a wait with no end.
    pub fn waits(&self) -> Vec<Wait> {
        self.received().iter().map(Received::wait).collect()
    }

    /// Each request the scenario did not expect, as a sentence. A scenario
    /// with any has failed.
    pub fn problems(&self) -> Vec<String> {
        let state = self.shared.lock();
        let mut problems = state.problems.clone();
        // Each call it was sent is of the committed schema (T-RUN-8).
        for received in &state.received {
            if received.method == "POST" && received.target == "/calls" {
                problems.extend(match serde_json::from_slice(&received.body) {
                    Ok(call) => schema::breach("CallRequest", &call),
                    Err(error) => Some(format!("a call is not JSON: {error}")),
                });
            }
        }
        problems
    }

    /// The identifier of each call the endpoint was sent, in the order their
    /// first request arrived. A call the endpoint has forgotten keeps its
    /// place, so a scenario's number for a call does not change.
    pub fn calls(&self) -> Vec<CallId> {
        self.shared.lock().order.clone()
    }

    /// How many calls of `tool` took effect: one for each identifier the
    /// endpoint held no call under, however many times its request arrived.
    pub fn effects(&self, tool: &str) -> usize {
        let state = self.shared.lock();
        state
            .served
            .iter()
            .find_map(|(name, count)| (name.as_str() == tool).then_some(*count))
            .unwrap_or(0)
    }

    /// Whether the harness canceled the call `id`.
    pub fn canceled(&self, id: &CallId) -> bool {
        self.shared
            .lock()
            .calls
            .get(id)
            .is_some_and(|call| call.canceled)
    }

    /// Gives the pending call `id` the outcome the scenario states for it,
    /// so that a request that waits on it returns. Returns whether the call
    /// was pending and the scenario states what it resolves to.
    pub fn resolve(&self, id: &CallId) -> bool {
        let mut state = self.shared.lock();
        let resolved = match state.calls.get_mut(id) {
            Some(call) if is_pending(&call.outcome) => match call.then.take() {
                Some(outcome) => {
                    call.outcome = outcome;
                    true
                }
                None => false,
            },
            _ => false,
        };
        self.shared.changed.notify_all();
        resolved
    }

    /// Closes the connection of each call request the endpoint holds, with
    /// no response, as the kit does when the harness's process has ended
    /// while the calls were in flight.
    pub fn abandon_held(&self) {
        let mut state = self.shared.lock();
        // Retire the work before a restarted process can send another
        // call, even if the old handler has yet to wake up.
        let waiting = std::mem::take(&mut state.waiting);
        state.abandoned.extend(waiting);
        self.shared.changed.notify_all();
    }

    /// Whether the endpoint describes a tool named `tool`.
    pub fn has_tool(&self, tool: &str) -> bool {
        let described = |tools: &[DescribedTool]| {
            tools
                .iter()
                .any(|described| described.descriptor.name.as_str() == tool)
        };
        let script = &self.shared.script;
        described(&script.tools) || script.later_tools.as_deref().is_some_and(described)
    }

    /// Whether the `call`th call, counted from 1, was answered `pending`.
    pub fn returns_pending(&self, call: usize) -> bool {
        let state = self.shared.lock();
        state
            .order
            .get(call - 1)
            .and_then(|id| state.calls.get(id))
            .is_some_and(|started| is_pending(&started.outcome))
    }

    /// Counts the requests for the list of tools from the start again, for
    /// a harness that the sweep started again.
    pub fn reopened(&self) {
        self.shared.lock().tool_lists = 0;
    }

    /// Waits until `count` calls have arrived. Returns whether they did
    /// before `limit` passed.
    pub fn wait_for_calls(&self, count: usize, limit: Duration) -> bool {
        let state = self.shared.lock();
        let (_state, waited) = self
            .shared
            .changed
            .wait_timeout_while(state, limit, |state| state.order.len() < count)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        !waited.timed_out()
    }

    /// Forgets every call the endpoint holds that has an outcome other than
    /// `pending`, as an endpoint whose time for repeating a call has passed
    /// does. A pending call is held until it has another outcome (TOOL-12).
    pub fn forget(&self) {
        let mut state = self.shared.lock();
        state.calls.retain(|_, call| is_pending(&call.outcome));
        self.shared.changed.notify_all();
    }

    /// Waits until `count` requests have arrived. Returns whether they did
    /// before `limit` passed.
    pub fn wait_for_requests(&self, count: usize, limit: Duration) -> bool {
        let state = self.shared.lock();
        let (_state, waited) = self
            .shared
            .changed
            .wait_timeout_while(state, limit, |state| state.received.len() < count)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        !waited.timed_out()
    }
}

/// Reads a JSON document of the records crate from this crate's own text,
/// for a fixture a test or the reference scenario builds.
pub fn decode<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).expect("the fixture is a document of the records crate")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        http::{Response, send},
        temp::TempDir,
    };
    use serde_json::json;

    const LIMIT: Duration = Duration::from_secs(10);

    fn descriptor(name: &str, effect: &str) -> DescribedTool {
        decode(json!({
            "name": name,
            "title": name,
            "description": format!("The kit's tool {name}."),
            "input_schema": { "type": "object" },
            "effect": effect,
            "concurrent": false,
            "runs_in": "service",
        }))
    }

    fn ok(text: &str) -> ToolOutcome {
        decode(json!({
            "disposition": { "state": "ok" },
            "view": { "text": [{ "text": text }] },
            "label": { "confidentiality": [], "integrity": [] },
        }))
    }

    fn script() -> EndpointScript {
        EndpointScript {
            name: "bakery".into(),
            secret: "kit-secret".into(),
            tools: vec![
                descriptor("list_flavors", "read"),
                descriptor("confirm_order", "change"),
            ],
            tools_body: None,
            later_tools: Some(vec![descriptor("list_flavors", "read")]),
            health: None,
            calls: vec![
                ScriptedOutcome {
                    tool: ToolName::new("list_flavors").unwrap(),
                    outcome: ok("rye"),
                    then: None,
                    repeats_input: false,
                    hold: false,
                    fails: false,
                    takes_ms: 0,
                    attachments: Vec::new(),
                },
                ScriptedOutcome {
                    tool: ToolName::new("list_flavors").unwrap(),
                    outcome: ok("spelt"),
                    then: None,
                    repeats_input: false,
                    hold: false,
                    fails: false,
                    takes_ms: 0,
                    attachments: Vec::new(),
                },
                ScriptedOutcome {
                    tool: ToolName::new("confirm_order").unwrap(),
                    outcome: decode(
                        json!({ "disposition": { "state": "pending", "on": "person" } }),
                    ),
                    then: Some(ok("confirmed")),
                    repeats_input: false,
                    hold: false,
                    fails: false,
                    takes_ms: 0,
                    attachments: Vec::new(),
                },
            ],
        }
    }

    fn start() -> Endpoint {
        Endpoint::start(script(), Bind::Loopback).unwrap()
    }

    fn ask(endpoint: &Endpoint, method: &str, target: &str, body: &[u8]) -> Response {
        send(
            endpoint.address(),
            method,
            target,
            &[(ENDPOINT_SECRET_HEADER, "Bearer kit-secret")],
            body,
        )
        .unwrap()
    }

    fn call(id: &str, tool: &str) -> Vec<u8> {
        json!({
            "context": {
                "call": id,
                "session": "ses_1",
                "run": "run_1",
                "ceiling": { "confidentiality": [], "integrity": [] },
                "conversation": { "confidentiality": [], "integrity": [] },
                "deadline": 1,
            },
            "tool": tool,
            "input": {},
            "caller": { "shop": "north" },
        })
        .to_string()
        .into_bytes()
    }

    fn read<T: serde::de::DeserializeOwned>(response: &Response) -> T {
        serde_json::from_slice(&response.bytes()).unwrap()
    }

    #[test]
    fn htest_15_a_harness_that_is_started_again_is_returned_the_first_list() {
        let endpoint = start();
        let list = || ask(&endpoint, "GET", "/tools", b"").body;
        let first = list();
        assert_ne!(list(), first);
        endpoint.reopened();
        assert_eq!(list(), first);
        assert_ne!(list(), first);
    }

    #[test]
    fn a_request_without_the_secret_is_refused_and_recorded() {
        let endpoint = start();
        let none = send(endpoint.address(), "GET", "/tools", &[], b"").unwrap();
        let wrong = send(
            endpoint.address(),
            "GET",
            "/tools",
            &[(ENDPOINT_SECRET_HEADER, "Bearer other")],
            b"",
        )
        .unwrap();
        assert_eq!((none.status, wrong.status), (401, 401));
        let error: EndpointError = read(&none);
        assert_eq!(error.class.as_str(), "authority");
        let received = endpoint.received();
        assert_eq!(received.len(), 2);
        assert!(received.iter().all(|request| !request.authorized));
    }

    #[test]
    fn the_tools_and_the_health_are_records_of_the_protocol() {
        let endpoint = start();
        let first: ToolList = read(&ask(&endpoint, "GET", "/tools", b""));
        let second: ToolList = read(&ask(&endpoint, "GET", "/tools", b""));
        assert_eq!(first.tools.len(), 2);
        assert_eq!(second.tools.len(), 1);
        let health: Health = read(&ask(&endpoint, "GET", "/health", b""));
        assert!(health.reachable);
    }

    #[test]
    fn an_outcomes_attachment_is_served_at_its_call_and_digest() {
        let mut script = script();
        let digest = harness_records::Digest::of(b"crust");
        script.calls[0].outcome = decode(json!({
            "disposition": { "state": "ok" },
            "view": { "text": [{ "text": "rye" }],
                      "attachments": [{ "digest": digest, "media_type": "image/png", "bytes": 5 }] },
        }));
        script.calls[0].attachments =
            vec![base64::engine::general_purpose::STANDARD.encode(b"crust")];
        let endpoint = Endpoint::start(script, Bind::Loopback).unwrap();
        ask(&endpoint, "POST", "/calls", &call("c1", "list_flavors"));
        let served = ask(
            &endpoint,
            "GET",
            &format!("/calls/c1/attachments/{digest}"),
            b"",
        );
        assert_eq!((served.status, served.bytes()), (200, b"crust".to_vec()));
        let other = harness_records::Digest::of(b"crumb");
        for target in [
            format!("/calls/c1/attachments/{other}"),
            format!("/calls/c2/attachments/{digest}"),
        ] {
            assert_eq!(ask(&endpoint, "GET", &target, b"").status, 404, "{target}");
        }
    }

    #[test]
    fn each_call_of_a_tool_gets_the_next_outcome_and_the_last_repeats() {
        let endpoint = start();
        let texts: Vec<ToolOutcome> = ["c1", "c2", "c3"]
            .iter()
            .map(|id| read(&ask(&endpoint, "POST", "/calls", &call(id, "list_flavors"))))
            .collect();
        assert_eq!(texts[0], ok("rye"));
        assert_eq!(texts[1], ok("spelt"));
        assert_eq!(texts[2], ok("spelt"));
        assert_eq!(endpoint.effects("list_flavors"), 3);
        let request = endpoint.received()[0].call().unwrap();
        assert_eq!(request.context.call.as_str(), "c1");
        assert_eq!(request.caller.unwrap()["shop"], "north");
    }

    #[test]
    fn a_call_sent_twice_under_one_identifier_takes_effect_once() {
        let endpoint = start();
        let first: ToolOutcome = read(&ask(
            &endpoint,
            "POST",
            "/calls",
            &call("c1", "list_flavors"),
        ));
        let again: ToolOutcome = read(&ask(
            &endpoint,
            "POST",
            "/calls",
            &call("c1", "list_flavors"),
        ));
        assert_eq!(first, again);
        assert_eq!(endpoint.effects("list_flavors"), 1);
        assert_eq!(endpoint.received().len(), 2);
        let held: ToolOutcome = read(&ask(&endpoint, "GET", "/calls/c1", b""));
        assert_eq!(held, first);
        endpoint.forget();
        assert_eq!(ask(&endpoint, "GET", "/calls/c1", b"").status, 404);
        ask(&endpoint, "POST", "/calls", &call("c1", "list_flavors"));
        assert_eq!(endpoint.effects("list_flavors"), 2);
        assert_eq!(endpoint.calls(), [CallId("c1".into())]);
    }

    #[test]
    fn a_pending_call_is_held_when_the_endpoint_forgets_its_calls() {
        let endpoint = start();
        ask(&endpoint, "POST", "/calls", &call("c1", "confirm_order"));
        ask(&endpoint, "POST", "/calls", &call("c2", "list_flavors"));
        endpoint.forget();
        assert_eq!(ask(&endpoint, "GET", "/calls/c2", b"").status, 404);
        assert!(endpoint.resolve(&CallId("c1".into())));
        let outcome: ToolOutcome = read(&ask(&endpoint, "GET", "/calls/c1", b""));
        assert_eq!(outcome, ok("confirmed"));
        assert_eq!(endpoint.calls(), [CallId("c1".into()), CallId("c2".into())]);
    }

    #[test]
    fn a_pending_call_returns_its_outcome_when_the_scenario_resolves_it() {
        let endpoint = Arc::new(start());
        let pending: ToolOutcome = read(&ask(
            &endpoint,
            "POST",
            "/calls",
            &call("c1", "confirm_order"),
        ));
        assert!(is_pending(&pending));
        let waiting = std::thread::spawn({
            let endpoint = endpoint.clone();
            move || ask(&endpoint, "GET", "/calls/c1", b"")
        });
        assert!(endpoint.wait_for_requests(2, LIMIT));
        assert!(endpoint.resolve(&CallId("c1".into())));
        let outcome: ToolOutcome = read(&waiting.join().unwrap());
        assert_eq!(outcome, ok("confirmed"));
        assert!(!endpoint.resolve(&CallId("c1".into())));
    }

    #[test]
    fn a_wait_on_a_pending_call_whose_sender_closes_the_connection_ends_there() {
        use std::{io::Write, net::TcpStream};

        let endpoint = start();
        let before = clock::now();
        ask(&endpoint, "POST", "/calls", &call("c1", "confirm_order"));
        assert!(endpoint.settle_writes());
        let Address::Loopback(address) = endpoint.address() else {
            unreachable!("the endpoint listens on a loopback address");
        };
        let mut stream = TcpStream::connect(address).unwrap();
        write!(
            stream,
            "GET /calls/c1 HTTP/1.1\r\n{ENDPOINT_SECRET_HEADER}: Bearer kit-secret\r\n\r\n"
        )
        .unwrap();
        assert!(endpoint.wait_for_requests(2, LIMIT));
        drop(stream);
        let closed = {
            let state = endpoint.shared.lock();
            let (state, _waited) = endpoint
                .shared
                .changed
                .wait_timeout_while(state, LIMIT, |state| state.received[1].closed.is_none())
                .unwrap();
            state.received[1].clone()
        };
        assert!(closed.closed.is_some());
        assert_eq!(closed.wait().to, closed.closed);
        // Both requests are waits on the kit's clock.
        let waits = endpoint.waits();
        assert!(waits[0].from >= before && waits[0].to.unwrap() <= closed.arrived);
        assert!(endpoint.resolve(&CallId("c1".into())));
    }

    #[test]
    fn a_restart_ends_delayed_work_before_the_next_call_arrives() {
        let mut script = script();
        script.calls[0].takes_ms = 60_000;
        let endpoint = Endpoint::start(script, Bind::Loopback).unwrap();
        std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                send(
                    endpoint.address(),
                    "POST",
                    "/calls",
                    &[(ENDPOINT_SECRET_HEADER, "Bearer kit-secret")],
                    &call("c1", "list_flavors"),
                )
            });
            assert!(endpoint.wait_for_calls(1, LIMIT));
            ask(&endpoint, "POST", "/calls", &call("c2", "confirm_order"));
            endpoint.abandon_held();
            ask(&endpoint, "POST", "/calls", &call("c3", "list_flavors"));
            assert!(first.join().unwrap().is_err());
        });
        let received = endpoint.received();
        assert!(received[1].overlapped);
        assert!(!received[2].overlapped);
        assert!(received[0].dropped.is_some());
    }

    #[test]
    fn a_held_call_takes_no_effect_and_is_answered_when_it_is_sent_again() {
        let mut script = script();
        script.calls[0].hold = true;
        let endpoint = Arc::new(Endpoint::start(script, Bind::Loopback).unwrap());
        let held = std::thread::spawn({
            let endpoint = endpoint.clone();
            move || {
                send(
                    endpoint.address(),
                    "POST",
                    "/calls",
                    &[(ENDPOINT_SECRET_HEADER, "Bearer kit-secret")],
                    &call("c1", "list_flavors"),
                )
            }
        });
        assert!(endpoint.wait_for_calls(1, LIMIT));
        assert_eq!(endpoint.effects("list_flavors"), 0);
        endpoint.abandon_held();
        assert!(held.join().unwrap().is_err());
        // The endpoint holds nothing under the identifier.
        assert_eq!(ask(&endpoint, "GET", "/calls/c1", b"").status, 404);
        let abandoned = &endpoint.received()[0];
        assert_eq!(abandoned.wait().to, abandoned.dropped);
        // The call sent again is not held, and gets the entry's outcome.
        let again: ToolOutcome = read(&ask(
            &endpoint,
            "POST",
            "/calls",
            &call("c1", "list_flavors"),
        ));
        assert_eq!(again, ok("rye"));
        assert_eq!(endpoint.effects("list_flavors"), 1);
        assert_eq!(endpoint.calls(), [CallId("c1".into())]);
    }

    #[test]
    fn a_request_held_when_the_endpoint_stops_ends_with_it() {
        let mut script = script();
        script.calls[0].hold = true;
        let endpoint = Endpoint::start(script, Bind::Loopback).unwrap();
        let address = endpoint.address().clone();
        let held = std::thread::spawn(move || {
            send(
                &address,
                "POST",
                "/calls",
                &[(ENDPOINT_SECRET_HEADER, "Bearer kit-secret")],
                &call("c1", "list_flavors"),
            )
        });
        assert!(endpoint.wait_for_calls(1, LIMIT));
        drop(endpoint);
        assert!(held.join().unwrap().is_err());
    }

    #[test]
    fn a_canceled_call_is_recorded_as_canceled() {
        let endpoint = start();
        ask(&endpoint, "POST", "/calls", &call("c1", "confirm_order"));
        assert_eq!(ask(&endpoint, "DELETE", "/calls/c1", b"").status, 204);
        assert!(endpoint.canceled(&CallId("c1".into())));
        assert_eq!(ask(&endpoint, "DELETE", "/calls/other", b"").status, 404);
    }

    #[test]
    fn a_call_the_scenario_states_no_outcome_for_fails_the_scenario() {
        let endpoint = start();
        let response = ask(&endpoint, "POST", "/calls", &call("c1", "bake"));
        assert_eq!(response.status, 404);
        assert!(endpoint.problems()[0].contains("states no outcome"));
        assert_eq!(ask(&endpoint, "POST", "/other", b"").status, 404);
        assert_eq!(endpoint.problems().len(), 2);
    }

    #[test]
    fn the_endpoint_serves_a_unix_socket() {
        let directory = TempDir::new("endpoint").unwrap();
        let endpoint = Endpoint::start(script(), Bind::Unix(directory.path().join("e"))).unwrap();
        let list: ToolList = read(&ask(&endpoint, "GET", "/tools", b""));
        assert_eq!(list.tools[0].descriptor.name.as_str(), "list_flavors");
    }

    #[test]
    fn a_tool_that_repeats_its_input_shows_it_at_the_end_of_its_view() {
        let mut script = script();
        script.calls[0].repeats_input = true;
        let endpoint = Endpoint::start(script, Bind::Loopback).unwrap();
        let mut request: Value = serde_json::from_slice(&call("call_1", "list_flavors")).unwrap();
        request["input"] = json!({ "order": "of:kit-order" });
        let body = request.to_string();
        let outcome: ToolOutcome = read(&ask(&endpoint, "POST", "/calls", body.as_bytes()));
        assert_eq!(
            outcome.view.unwrap().text,
            [
                Span::Text("rye".into()),
                Span::Text(r#"{"order":"of:kit-order"}"#.into())
            ]
        );
    }

    #[test]
    fn a_pending_call_of_a_tool_that_repeats_its_input_resolves_to_a_view_that_shows_it() {
        let mut script = script();
        script.calls[2].repeats_input = true;
        let endpoint = Endpoint::start(script, Bind::Loopback).unwrap();
        let mut request: Value = serde_json::from_slice(&call("c1", "confirm_order")).unwrap();
        request["input"] = json!({ "order": "of:kit-order" });
        ask(&endpoint, "POST", "/calls", request.to_string().as_bytes());
        assert!(endpoint.resolve(&CallId("c1".into())));
        let outcome: ToolOutcome = read(&ask(&endpoint, "GET", "/calls/c1", b""));
        assert_eq!(
            outcome.view.unwrap().text,
            [
                Span::Text("confirmed".into()),
                Span::Text(r#"{"order":"of:kit-order"}"#.into())
            ]
        );
    }
}
