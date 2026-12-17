//! Runs a scenario against a harness under test, and checks what it
//! produced: the gateway's script, the scenario's expectations, and, for a
//! scenario of two worlds, that the requests a model was sent are the same
//! bytes in both (HTEST-12, [`crate::worlds`]).

use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use harness_records::{CallId, EndpointAddress, ProviderSource, SecretValue};
use serde_json::Value;

use crate::{
    clock::{self, HarnessTime, Span, Wait},
    driver::{Accepted, Driver, DriverError, Session, Setup},
    endpoint::Endpoint,
    expect::{EndpointObserved, Expectation, Export, Observed, check},
    gateway::{Gateway, Respond},
    http::{Address, Bind},
    scenario::{Action, CallRef, Loaded, Paired, Part, Prompt, RequestCount, Scenario, StepRef},
    temp::TempDir,
    worlds::{self, Sent},
};

/// How long the kit waits for one thing a scenario waits on: the end of a
/// run, or the arrival of a request. A scenario that passes never waits this
/// long, since each wait ends on the event it waits for.
pub const WAIT_LIMIT: Duration = Duration::from_secs(120);

/// The message of a refusal that was stored and whose response was lost.
const LOST_REFUSAL: &str = "The store holds the decision.";

/// The failure of a run that did not end within [`WAIT_LIMIT`].
pub const RUN_DID_NOT_END: &str = "a run did not end";

/// How often a wait for a call to a tool endpoint looks for the end of the
/// run that was to send it.
const RUN_END_INTERVAL: Duration = Duration::from_millis(100);

/// How a scenario ended against one harness.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Every expectation held.
    Passed,
    /// Each thing that did not hold, as a sentence.
    Failed(Vec<String>),
    /// The harness has no way to be given something the scenario states.
    Unsupported(String),
}

/// What one run of a scenario in one world produced.
#[derive(Clone, Debug)]
pub struct Ran {
    /// What the expectations read.
    pub observed: Observed,
    /// Each thing that did not hold.
    pub failures: Vec<String>,
    /// Those of [`Self::failures`] that are an expectation of the scenario
    /// the run did not meet, or a request its script has no step for. The
    /// rest hold of every run, whatever its scenario expects.
    pub unmet: Vec<String>,
    /// Each identifier the harness minted for the run, in every process of
    /// the session.
    pub identifiers: Vec<String>,
    /// The address the kit served each endpoint at, which differs from run to
    /// run.
    pub addresses: Vec<String>,
    /// The request headers whose values the harness mints for each run.
    pub minted_headers: &'static [&'static str],
    /// What the harness wrote to its standard error.
    pub errors: String,
    /// The time of the run, from before the harness was started until the
    /// scenario's last action ended and any in-flight gateway or endpoint
    /// response writes settled, divided between the harness and what it
    /// waited on (HTEST-1).
    pub time: HarnessTime,
    /// The span [`Self::time`] is of, on the kit's clock.
    pub span: Span,
    /// How many times the kit started the harness again after its process
    /// had ended itself.
    pub restarts: usize,
    /// How many events of the session the store held when the kit first
    /// started the harness again. An append of several events that would
    /// pass the count a process ends at is not written, so it can be fewer.
    pub stored: Option<usize>,
}

/// The two directories a run of a scenario uses. Both worlds of a scenario
/// run in the same two, emptied between the runs, so that no path differs
/// between the worlds.
#[derive(Debug)]
pub struct Places {
    workspace: TempDir,
    state: TempDir,
}

impl Places {
    /// Creates the two directories.
    pub fn new() -> std::io::Result<Self> {
        Ok(Self {
            workspace: TempDir::new("workspace")?,
            state: TempDir::new("state")?,
        })
    }

    fn empty(&self) -> std::io::Result<()> {
        self.workspace.empty()?;
        self.state.empty()
    }
}

fn place_files(scenario: &Scenario, workspace: &TempDir) -> std::io::Result<()> {
    for file in &scenario.fixtures.sandbox {
        let relative = std::path::Path::new(&file.path);
        if relative.is_absolute()
            || relative
                .components()
                .any(|part| !matches!(part, std::path::Component::Normal(_)))
        {
            return Err(std::io::Error::other(format!(
                "`{}` is not a path under the workspace",
                file.path
            )));
        }
        let path = workspace.path().join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(path, file.bytes().map_err(std::io::Error::other)?)?;
    }
    Ok(())
}

/// How one run of a scenario is made.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    /// The harness's first process ends itself once its store holds this
    /// many events, and the kit starts it again and lets the run go on
    /// (HTEST-15).
    pub halt_after_events: Option<usize>,
    /// Whether the export is read when no expectation reads it.
    pub export: bool,
    /// The file the `runsc` wrapper writes, for a harness whose `runsc`
    /// command is the wrapper ([`clock::wrap`]). Each command it records is
    /// a wait of the run (HTEST-1).
    pub runsc_record: Option<PathBuf>,
    /// For how long the gateway and each endpoint hold every reply
    /// (T-HTEST-1).
    pub delay: Duration,
    /// How long the kit waits before each of the scenario's actions, and
    /// after it has started the harness again. With it and [`Self::delay`]
    /// either of the two can be made the later one, where what a scenario
    /// does next and what the harness does next have no order of their own.
    pub pause: Duration,
}

/// What the store of a process that ended held, read from an export of the
/// process that was started again: the events from before that start.
#[derive(Debug, Default)]
struct Stored {
    /// How many events of the session it held.
    events: usize,
    /// How many attempts of model requests it held, of the session and its
    /// children.
    attempts: usize,
    /// The tool calls of the responses it held.
    calls: Vec<CallId>,
    /// Whether the harness's events are the control protocol's, which name
    /// the calls of a response.
    names_calls: bool,
}

impl Stored {
    fn before(export: &Export, ended: u64) -> Self {
        let mut stored = Self::default();
        let events = export
            .iter()
            .filter(|(path, _)| path.ends_with("events.jsonl"))
            .flat_map(|(path, bytes)| {
                let own = path == "events.jsonl";
                bytes
                    .split(|byte| *byte == b'\n')
                    .map(move |line| (own, line))
            })
            .filter_map(|(own, line)| Some((own, serde_json::from_slice::<Value>(line).ok()?)));
        for (own, event) in events {
            let Some(time) = event["time"].as_u64() else {
                continue;
            };
            stored.names_calls = true;
            if time > ended {
                continue;
            }
            stored.events += usize::from(own);
            match event["kind"].as_str() {
                Some("model-attempt") => stored.attempts += 1,
                Some("model-message") => stored.calls.extend(
                    event["body"]["calls"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|call| call["call"].as_str().map(CallId::from)),
                ),
                _ => {}
            }
        }
        stored
    }
}

/// What the runner is doing for the scenario.
#[derive(Clone, Copy)]
enum Doing<'a> {
    /// An action that waits for nothing of the harness's but its answer.
    Act,
    /// Waiting for a number of requests at the gateway.
    AwaitRequests(usize),
    /// Waiting for a call to an endpoint, counted from 1.
    AwaitCall(&'a Endpoint, usize),
    /// Waiting for something else, or done.
    Wait,
}

/// The session of a run, as the runner acts on it. For a run whose harness
/// ends its own process at a stored event's boundary, each request first
/// starts the harness again when it has ended, and a request the harness
/// ended in is made again.
struct Acting<'a> {
    session: Box<dyn Session>,
    gateway: &'a Gateway,
    endpoints: &'a [Endpoint],
    resumes: bool,
    /// As [`Options::pause`].
    pause: Duration,
    restarts: usize,
    /// As [`Ran::stored`].
    stored: Option<usize>,
    /// What the kit saw go wrong where it started the harness again.
    failures: Vec<String>,
    doing: Doing<'a>,
}

impl<'a> Acting<'a> {
    /// Takes up the scenario's next action. The gateway answers a harness
    /// that was started again only while the runner waits for something that
    /// has not come. Until then the scenario's own actions come first, in
    /// each run, and not where the harness happened to be slower.
    fn take_up(&mut self, doing: Doing<'a>) {
        self.doing = doing;
        if !self.acts() {
            self.gateway.acting(false);
        }
    }

    /// Whether the runner goes on to the scenario's next action without
    /// anything more from the harness.
    fn acts(&self) -> bool {
        match self.doing {
            Doing::Act => true,
            Doing::AwaitRequests(count) => self.gateway.wait_for_requests(count, Duration::ZERO),
            Doing::AwaitCall(endpoint, call) => endpoint.calls().len() >= call,
            Doing::Wait => false,
        }
    }

    /// Starts the harness again when its process ended itself, and returns
    /// whether it had. A request that was in flight at a held step of the
    /// gateway's script is expected a second time, and a call an endpoint
    /// held is abandoned.
    fn revive(&mut self) -> Result<bool, DriverError> {
        if !self.resumes || !self.session.halted()? {
            return Ok(false);
        }
        self.gateway.acting(self.acts());
        self.gateway.interrupted();
        self.reopened();
        let called: Vec<CallId> = self.endpoints.iter().flat_map(Endpoint::calls).collect();
        let ended = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        let stored = self
            .session
            .start_again()
            .and_then(|()| self.session.export())
            .map(|export| Stored::before(&export, ended));
        self.gateway
            .resumed(stored.as_ref().map_or(0, |stored| stored.attempts));
        let stored = stored?;
        // A harness that has stored no response yet, or that writes no
        // call into its export, is one the kit cannot tell this of.
        if stored.names_calls {
            self.failures.extend(
                called
                    .iter()
                    .filter(|call| !stored.calls.contains(call))
                    .map(|call| {
                        format!(
                            "the harness sent the call {call} before the response that made it \
                             was durable (AGENT-46)"
                        )
                    }),
            );
        }
        self.stored.get_or_insert(stored.events);
        self.restarts += 1;
        std::thread::sleep(self.pause);
        Ok(true)
    }

    /// Has each endpoint take the end of the harness's process into
    /// account: the next process opens its providers again.
    fn reopened(&self) {
        self.abandon_calls();
        for endpoint in self.endpoints {
            endpoint.reopened();
        }
    }

    /// Abandons each call an endpoint holds, for a harness whose process
    /// has ended.
    fn abandon_calls(&self) {
        for endpoint in self.endpoints {
            endpoint.abandon_held();
        }
    }

    fn count(&mut self, kind: &str) -> Result<usize, DriverError> {
        Ok(self
            .session
            .events()?
            .iter()
            .filter(|event| event["kind"] == kind)
            .count())
    }

    /// Makes a request whose effect is to store one event of `kind`. A
    /// harness that ended its process in the request has made it when its
    /// store holds one more such event than before, and the request then
    /// returns `made`. Otherwise the request is made again.
    fn stored_once<T>(
        &mut self,
        kind: &str,
        made: T,
        request: impl Fn(&mut dyn Session) -> Result<T, DriverError>,
    ) -> Result<T, DriverError> {
        if !self.resumes {
            return request(self.session.as_mut());
        }
        self.revive()?;
        let before = self.count(kind)?;
        match request(self.session.as_mut()) {
            Err(DriverError::Failed(_)) if self.revive()? => {
                if self.count(kind)? > before {
                    Ok(made)
                } else {
                    request(self.session.as_mut())
                }
            }
            other => other,
        }
    }

    /// Sends prompt parts. A harness that ended its process in the request
    /// has taken the parts when its store holds their event, and is sent
    /// them again when it does not.
    ///
    /// Parts that are refused store the decision that refused them, where
    /// `refused` says that the scenario expects it.
    fn prompt(
        &mut self,
        parts: &[Part],
        message: bool,
        refused: bool,
    ) -> Result<Accepted, DriverError> {
        if refused {
            // The response was lost with the process, so the refusal's class
            // is the one its stored decision has, which may be none.
            let made = Accepted::Refused {
                class: String::new(),
                message: LOST_REFUSAL.into(),
            };
            let accepted = self.stored_once("decision", made, |session| match message {
                true => session.message(parts),
                false => session.start_turn(parts),
            })?;
            let Accepted::Refused { class, message } = accepted else {
                return Ok(accepted);
            };
            let class = if message == LOST_REFUSAL {
                let events = self.request(|session| session.events())?;
                let decided = events
                    .iter()
                    .rev()
                    .find(|event| event["kind"] == "decision")
                    .and_then(|event| event["body"]["class"].as_str());
                decided.unwrap_or_default().to_owned()
            } else {
                class
            };
            Ok(Accepted::Refused { class, message })
        } else if message {
            self.stored_once("turn-message", Accepted::Accepted, |session| {
                session.message(parts)
            })
        } else {
            self.stored_once("turn-started", Accepted::Accepted, |session| {
                session.start_turn(parts)
            })
        }
    }

    /// Closes the session. A harness that ended its process in the request
    /// has closed the session when its store holds the event of the close,
    /// and is asked again when it does not.
    fn close(&mut self) -> Result<(), DriverError> {
        self.stored_once("session-closed", (), |session| session.close())
    }

    /// Makes a request that may be made twice.
    fn request<T>(
        &mut self,
        request: impl Fn(&mut dyn Session) -> Result<T, DriverError>,
    ) -> Result<T, DriverError> {
        self.revive()?;
        match request(self.session.as_mut()) {
            Err(DriverError::Failed(_)) if self.revive()? => request(self.session.as_mut()),
            other => other,
        }
    }

    /// Waits for something outside the harness, such as a request arriving
    /// at the gateway: `arrived` waits for it for the time it is given and
    /// says whether it came. A harness that has ended its process sends
    /// nothing, so the wait looks for that at a short interval.
    fn until(&mut self, mut arrived: impl FnMut(Duration) -> bool) -> Result<bool, DriverError> {
        if !self.resumes {
            return Ok(arrived(WAIT_LIMIT));
        }
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            self.revive()?;
            if arrived(RUN_END_INTERVAL) {
                return Ok(true);
            }
            if Instant::now() >= deadline {
                return Ok(false);
            }
        }
    }

    fn await_run_end(&mut self, limit: Duration) -> Result<bool, DriverError> {
        if !self.resumes {
            return self.session.await_run_end(limit);
        }
        let deadline = Instant::now() + limit;
        loop {
            self.revive()?;
            let left = deadline.saturating_duration_since(Instant::now());
            if self.session.await_run_end(left.min(RUN_END_INTERVAL))? {
                return Ok(true);
            }
            if left.is_zero() && !self.session.halted()? {
                return Ok(false);
            }
        }
    }
}

fn prompt(
    session: &mut Acting<'_>,
    prompt: &Prompt,
    message: bool,
    failures: &mut Vec<String>,
) -> Result<bool, DriverError> {
    let accepted = session.prompt(&prompt.parts, message, prompt.refused)?;
    match (&accepted, prompt.refused) {
        (Accepted::Accepted, true) => {
            failures
                .push("the harness accepted prompt parts the scenario expects it to refuse".into());
        }
        (Accepted::Refused { class, message }, false) => {
            failures.push(format!(
                "the harness refused prompt parts: {class}: {message}"
            ));
        }
        (Accepted::Refused { class, message }, true) if class.trim().is_empty() => {
            // A refusal has a class (T-RUN-2). Which class is the harness's
            // to name, so the kit checks that there is one.
            failures.push(format!(
                "the harness refused prompt parts with no class: {message}"
            ));
        }
        _ => {}
    }
    Ok(accepted == Accepted::Accepted)
}

/// Waits until the request of the script's step `step`, counted from 0, has
/// arrived. Returns whether it did.
fn await_step(session: &mut Acting<'_>, step: usize) -> Result<bool, DriverError> {
    let gateway = session.gateway;
    session.until(|limit| gateway.wait_for_step(step, limit))
}

/// Waits until call `call` of `endpoint`, counted from 1, has arrived.
/// Returns whether it did. Every call to the endpoint is an arrival, and the
/// wait ends on one. A run that has ended sends no call, so the wait also
/// looks, at a short interval, for the end of the run, and a scenario that
/// fails here fails at once.
fn await_call(
    session: &mut Acting<'_>,
    endpoint: &Endpoint,
    call: usize,
) -> Result<bool, DriverError> {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !endpoint.wait_for_calls(call, RUN_END_INTERVAL) {
        if Instant::now() >= deadline || session.await_run_end(Duration::ZERO)? {
            return Ok(endpoint.calls().len() >= call);
        }
    }
    Ok(true)
}

/// Whether the `call`th call of `endpoint`, counted from 1, did not arrive
/// because the harness recorded it as interrupted: the calls that arrived
/// and those of the endpoint's tools that did not and are marked so are at
/// least as many. A call that is missing for another reason is a failure.
fn interrupted_before(
    session: &mut Acting<'_>,
    endpoint: &Endpoint,
    call: usize,
) -> Result<bool, DriverError> {
    if session.restarts == 0 {
        return Ok(false);
    }
    let arrived = endpoint.calls();
    let events = session.request(|session| session.events())?;
    let marked = events
        .iter()
        .filter(|event| {
            let record = &event["body"]["record"];
            let tool = record["tool"].as_str().unwrap_or_default();
            record["outcome"]["disposition"]["class"] == "interrupted"
                && endpoint.has_tool(tool)
                && !arrived
                    .iter()
                    .any(|arrived| record["call"] == arrived.as_str())
        })
        .count();
    Ok(arrived.len() + marked >= call)
}

/// Waits until the harness has stored that its run waits on `call`, or what
/// the call came to. The call reaches its endpoint before the harness has
/// the outcome `pending`, and what a scenario does next would otherwise
/// arrive on either side of it.
fn await_pending(session: &mut Acting<'_>, call: &CallId) -> Result<(), DriverError> {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let events = session.request(|session| session.events())?;
        let stored = events.iter().any(|event| {
            event["body"]["record"]["call"] == call.as_str()
                || event
                    .pointer("/body/status/awaited")
                    .and_then(Value::as_array)
                    .is_some_and(|awaited| {
                        awaited
                            .iter()
                            .any(|awaited| awaited["call"] == call.as_str())
                    })
        });
        if stored || Instant::now() >= deadline || session.await_run_end(Duration::ZERO)? {
            return Ok(());
        }
        std::thread::sleep(RUN_END_INTERVAL);
    }
}

fn act(
    scenario: &Scenario,
    session: &mut Acting<'_>,
    failures: &mut Vec<String>,
) -> Result<(), DriverError> {
    let gateway = session.gateway;
    let endpoint_named = |name: &str| {
        session
            .endpoints
            .iter()
            .find(|served| served.name() == name)
            .expect("a scenario's actions name its own endpoints")
    };
    for action in &scenario.actions {
        std::thread::sleep(session.pause);
        session.take_up(match action {
            Action::Message(_)
            | Action::Start(_)
            | Action::Cancel(_)
            | Action::Close(_)
            | Action::Release(_) => Doing::Act,
            Action::AwaitRequest(RequestCount { count }) => Doing::AwaitRequests(*count),
            Action::AwaitCall(CallRef { endpoint, call }) => {
                Doing::AwaitCall(endpoint_named(endpoint), *call)
            }
            _ => Doing::Wait,
        });
        // The next turn is of another run, and a process that is killed takes
        // its requests with it.
        if matches!(
            action,
            Action::Turn(_) | Action::Start(_) | Action::Restart(_) | Action::Kill(_)
        ) {
            gateway.run_ended();
        }
        match action {
            Action::Turn(parts) => {
                if prompt(session, parts, false, failures)? && !session.await_run_end(WAIT_LIMIT)? {
                    failures.push(RUN_DID_NOT_END.into());
                    return Ok(());
                }
            }
            Action::Start(parts) => {
                prompt(session, parts, false, failures)?;
            }
            Action::Message(parts) => {
                prompt(session, parts, true, failures)?;
            }
            Action::Cancel(_) => {
                session.request(|session| session.cancel())?;
                gateway.canceled();
            }
            Action::Close(_) => {
                session.close()?;
                gateway.canceled();
            }
            Action::AwaitRequest(RequestCount { count }) => {
                if !session.until(|limit| gateway.wait_for_requests(*count, limit))? {
                    failures.push(format!(
                        "the gateway received {} requests while the scenario waited for {count}",
                        gateway.recorded().len()
                    ));
                    return Ok(());
                }
            }
            Action::AwaitRunEnd(_) => {
                if !session.await_run_end(WAIT_LIMIT)? {
                    failures.push(RUN_DID_NOT_END.into());
                    return Ok(());
                }
                gateway.run_ended();
            }
            Action::AwaitClose(StepRef { step }) => {
                if !session.until(|limit| gateway.wait_for_close(step - 1, limit))? {
                    failures.push(format!(
                        "the harness did not close the connection of the request held at step \
                         {step}"
                    ));
                    return Ok(());
                }
            }
            Action::Release(StepRef { step }) => gateway.release(step - 1),
            Action::Restart(StepRef { step }) => {
                if !await_step(session, step - 1)? {
                    failures.push(format!("the request of step {step} did not arrive"));
                    return Ok(());
                }
                session.session.kill()?;
                gateway.abandon(step - 1);
                session.reopened();
                session.session.start_again()?;
            }
            Action::Kill(_) => {
                session.session.kill()?;
                session.reopened();
                session.session.start_again()?;
            }
            Action::AwaitCall(CallRef { endpoint, call }) => {
                let endpoint = endpoint_named(endpoint);
                if !await_call(session, endpoint, *call)? {
                    if interrupted_before(session, endpoint, *call)? {
                        // The harness tells its model that the call was
                        // interrupted and does not send it (AGENT-47).
                        continue;
                    }
                    failures.push(format!(
                        "call {call} of the endpoint `{}` did not arrive",
                        endpoint.name()
                    ));
                    return Ok(());
                }
                if endpoint.returns_pending(*call) {
                    await_pending(session, &endpoint.calls()[call - 1])?;
                }
            }
            Action::Resolve(CallRef { endpoint, call }) => {
                let endpoint = endpoint_named(endpoint);
                // The call's request has to have arrived before it can be
                // resolved.
                if !await_call(session, endpoint, *call)? {
                    if interrupted_before(session, endpoint, *call)? {
                        continue;
                    }
                    failures.push(format!(
                        "call {call} of the endpoint `{}` did not arrive",
                        endpoint.name()
                    ));
                    return Ok(());
                }
                if !endpoint.resolve(&endpoint.calls()[call - 1]) {
                    failures.push(format!(
                        "call {call} of the endpoint `{}` is not pending with an outcome to \
                         resolve to",
                        endpoint.name()
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Runs `scenario` once against the harness of `driver`, in the directories
/// of `places`, which are emptied first. `world` names the world in the
/// files of a dump.
pub fn run_world(
    scenario: &Scenario,
    driver: &dyn Driver,
    places: &Places,
    world: Option<&str>,
) -> Result<Ran, DriverError> {
    run_world_with(scenario, driver, places, world, Options::default())
}

/// Runs `scenario` once, as [`run_world`] does, in the way `options` state.
pub fn run_world_with(
    scenario: &Scenario,
    driver: &dyn Driver,
    places: &Places,
    world: Option<&str>,
    options: Options,
) -> Result<Ran, DriverError> {
    let failed =
        |what: &str, error: std::io::Error| DriverError::Failed(format!("{what}: {error}"));
    if scenario.fixtures.rows.is_some() {
        // HTEST-8 names the rows a row server holds among what the kit
        // reads. The driver interface carries neither a row server's
        // fixture to a harness nor its rows back, so a scenario that states
        // one has not been run.
        return Err(DriverError::Unsupported(
            "a fixture of the row server: the kit's driver interface does not carry one".into(),
        ));
    }
    places
        .empty()
        .map_err(|error| failed("the run's directories", error))?;
    let (workspace, state) = (&places.workspace, &places.state);
    place_files(scenario, workspace).map_err(|error| failed("the sandbox fixture", error))?;
    let mut script = scenario.gateway.clone();
    for step in &mut script.steps {
        if let Respond::Message(message) = &mut step.respond {
            for call in &mut message.calls {
                driver.adapt_call(&call.tool, &mut call.input, &scenario.profiles);
            }
        }
    }
    let gateway = Gateway::start_delayed(script, driver.names(), options.delay)
        .map_err(|error| failed("the gateway", error))?;

    let mut profile = scenario.profile.clone();
    let mut profiles = scenario.profiles.clone();
    let mut endpoints = Vec::new();
    for (place, script) in scenario.fixtures.endpoints.iter().enumerate() {
        // The endpoint listens on what its provider's entry names: a Unix
        // socket or a loopback address (TOOL-41).
        let on_socket = std::iter::once(&profile)
            .chain(profiles.values())
            .flat_map(|profile| &profile.providers)
            .filter(|provider| provider.name.as_str() == script.name)
            .any(|provider| {
                matches!(&provider.source, ProviderSource::ToolEndpoint(entry)
                    if matches!(entry.connect, EndpointAddress::Unix(_)))
            });
        let bind = if on_socket {
            Bind::Unix(state.path().join(format!("e{place}.sock")))
        } else {
            Bind::Loopback
        };
        let endpoint = Endpoint::start_delayed(script.clone(), bind, options.delay)
            .map_err(|error| failed("a tool endpoint", error))?;
        let connect = match endpoint.address() {
            Address::Loopback(address) => EndpointAddress::Loopback(address.to_string()),
            Address::Unix(path) => EndpointAddress::Unix(path.to_string_lossy().into_owned()),
        };
        // Each profile that has the endpoint reaches it, the session's and
        // those of its children.
        let mut named = false;
        for provider in std::iter::once(&mut profile)
            .chain(profiles.values_mut())
            .flat_map(|profile| &mut profile.providers)
            .filter(|provider| provider.name.as_str() == script.name)
        {
            if let ProviderSource::ToolEndpoint(entry) = &mut provider.source {
                entry.connect = connect.clone();
                entry.secret = SecretValue {
                    value: script.secret.clone(),
                };
                named = true;
            }
        }
        if !named {
            return Err(DriverError::Failed(format!(
                "no profile has a tool endpoint provider named `{}`",
                script.name
            )));
        }
        endpoints.push(endpoint);
    }

    let addresses: Vec<String> = endpoints
        .iter()
        .filter_map(|endpoint| match endpoint.address() {
            Address::Loopback(address) => Some(address.to_string()),
            Address::Unix(_) => None,
        })
        .collect();

    // What the run produced, from what the harness returned and what the
    // kit's servers recorded.
    let observe = |events: Vec<Value>,
                   export: Option<Export>,
                   cursors: BTreeMap<usize, Vec<Value>>,
                   failures: &mut Vec<String>| {
        failures.extend(gateway.problems());
        Observed {
            requests: gateway.recorded_once(),
            names: driver.names(),
            events,
            endpoints: endpoints
                .iter()
                .map(|endpoint| {
                    failures.extend(endpoint.problems());
                    let received = endpoint.received();
                    let mut effects = BTreeMap::new();
                    for call in received.iter().filter_map(|request| request.call()) {
                        let tool = call.tool.as_str().to_owned();
                        let count = endpoint.effects(&tool);
                        effects.insert(tool, count);
                    }
                    EndpointObserved {
                        name: endpoint.name().to_owned(),
                        canceled: endpoint
                            .calls()
                            .iter()
                            .filter(|call| endpoint.canceled(call))
                            .count(),
                        received,
                        effects,
                    }
                })
                .collect(),
            export,
            cursors,
            processes: None,
        }
    };
    // The span of the run's time starts before the harness is started and
    // ends after the scenario's last action finishes and in-flight gateway or
    // endpoint response writes settle. Its waits are read when the run is
    // over, and count for the part of them inside the span.
    let from = clock::now();
    let ran = |observed: Observed, mut failures: Vec<String>, errors: String, to: Duration| {
        let mut waits: Vec<Wait> = gateway.waits();
        waits.extend(endpoints.iter().flat_map(Endpoint::waits));
        if let Some(record) = &options.runsc_record {
            match clock::runsc_waits(record) {
                Ok(commands) => waits.extend(commands),
                Err(error) => failures.push(format!("the `runsc` wrapper's record: {error}")),
            }
        }
        let span = Span { from, to };
        Ran {
            observed,
            failures,
            unmet: Vec::new(),
            identifiers: Vec::new(),
            addresses: addresses.clone(),
            minted_headers: driver.minted_headers(),
            errors,
            time: clock::harness_time(span, &waits),
            span,
            restarts: 0,
            stored: None,
        }
    };

    let url = gateway.url();
    let started = driver.start(&Setup {
        tier: scenario.tier,
        profile: &profile,
        profiles: &profiles,
        gateway: url.trim_end_matches('/'),
        format: scenario.gateway.format,
        gateways: &scenario.fixtures.gateways,
        workspace: workspace.path(),
        state: state.path(),
        halt_after_events: options.halt_after_events,
    });
    let opened = clock::now();
    let mut failures = Vec::new();
    let session = match (started, scenario.open.refused) {
        (Ok(session), false) => session,
        (Ok(mut session), true) => {
            let errors = session.stop();
            failures.push("the harness opened a session the scenario expects it to refuse".into());
            let unmet = failures.clone();
            let observed = observe(Vec::new(), None, BTreeMap::new(), &mut failures);
            return Ok(Ran {
                unmet,
                ..ran(observed, failures, errors, opened)
            });
        }
        (
            Err(DriverError::Refused {
                class,
                message,
                field,
            }),
            refused,
        ) => {
            if !refused {
                failures.push(format!(
                    "the harness refused the session: {class}: {message}"
                ));
            } else if class.trim().is_empty() {
                failures.push(format!(
                    "the harness refused the session with no class: {message}"
                ));
            } else {
                failures.extend(scenario.open.mismatch(&class, field.as_deref()));
            }
            let mut unmet = failures.clone();
            let observed = observe(Vec::new(), None, BTreeMap::new(), &mut failures);
            if refused && !observed.requests.is_empty() {
                failures.push(format!(
                    "the gateway received {} requests of a session the harness refused",
                    observed.requests.len()
                ));
            }
            let checked = check(&scenario.expect, &observed);
            failures.extend(checked.iter().cloned());
            unmet.extend(checked);
            return Ok(Ran {
                unmet,
                ..ran(observed, failures, String::new(), opened)
            });
        }
        (Err(error), _) => return Err(error),
    };
    let mut session = Acting {
        session,
        gateway: &gateway,
        endpoints: &endpoints,
        resumes: options.halt_after_events.is_some(),
        pause: options.pause,
        restarts: 0,
        stored: None,
        failures: Vec::new(),
        doing: Doing::Wait,
    };
    let acted = act(scenario, &mut session, &mut failures);
    session.take_up(Doing::Wait);
    if !gateway.settle_writes() {
        failures.push(
            "the scripted gateway did not finish writing its responses before the run span closed"
                .into(),
        );
    }
    for (index, endpoint) in endpoints.iter().enumerate() {
        if !endpoint.settle_writes() {
            failures.push(format!(
                "scripted tool endpoint {index} did not finish writing its responses before the run span closed"
            ));
        }
    }
    let acted_until = clock::now();
    let events = session.request(|session| session.events());
    let export = if options.export
        || scenario
            .expect
            .iter()
            .any(|expectation| expectation.reads_export())
    {
        Some(session.request(|session| session.export()))
    } else {
        None
    };
    let mut cursors = BTreeMap::new();
    let mut unread = None;
    for after in scenario.expect.iter().filter_map(Expectation::reads_from) {
        match session.request(|session| session.events_from(after)) {
            Ok(read) => {
                cursors.insert(after, read);
            }
            Err(error) => unread = Some(error),
        }
    }
    let identifiers = session.session.identifiers();
    let (restarts, stored) = (session.restarts, session.stored);
    failures.append(&mut session.failures);
    failures.extend(session.session.breaches());
    let errors = session.session.stop();
    let processes = scenario
        .expect
        .iter()
        .any(Expectation::reads_processes)
        .then(|| session.session.left_running())
        .transpose()?;
    acted?;
    if let Some(error) = unread {
        return Err(error);
    }

    let left = gateway.steps_left();
    let mut observed = observe(events?, export.transpose()?, cursors, &mut failures);
    observed.processes = processes;
    if left > 0 && failures.is_empty() {
        failures.push(format!(
            "{left} of the script's {} steps were not reached",
            scenario.gateway.steps.len()
        ));
    }
    let mut unmet = check(&scenario.expect, &observed);
    failures.extend(unmet.iter().cloned());
    unmet.extend(gateway.problems());
    if let Some(directory) = std::env::var_os("HARNESS_KIT_DUMP") {
        dump(scenario, world, &observed, std::path::Path::new(&directory));
    }
    if !options.export
        && !scenario
            .expect
            .iter()
            .any(|expectation| expectation.reads_export())
    {
        observed.export = None;
    }
    Ok(Ran {
        unmet,
        identifiers,
        errors,
        restarts,
        stored,
        ..ran(observed, failures, String::new(), acted_until)
    })
}

/// Writes what a run produced under `directory`, for the author of a
/// scenario: each request's body as `NAME-request-N.json`, and the events as
/// `NAME-events.jsonl`. A run in a world has the world's name after the
/// scenario's, as `NAME-a-request-N.json`, so that neither world's files
/// replace the other's. A file that cannot be written is left out.
fn dump(
    scenario: &Scenario,
    world: Option<&str>,
    observed: &Observed,
    directory: &std::path::Path,
) {
    let _ = fs::create_dir_all(directory);
    let name = match world {
        Some(world) => format!("{}-{world}", scenario.name),
        None => scenario.name.clone(),
    };
    for (index, request) in observed.requests.iter().enumerate() {
        let file = format!("{name}-request-{}.json", index + 1);
        let _ = fs::write(directory.join(file), &request.body);
    }
    let events: String = observed
        .events
        .iter()
        .map(|event| format!("{event}\n"))
        .collect();
    let _ = fs::write(directory.join(format!("{name}-events.jsonl")), events);
}

/// Runs a scenario, in each of its worlds, against the harness of `driver`.
pub fn run(loaded: &Loaded, driver: &dyn Driver) -> Verdict {
    let places = match Places::new() {
        Ok(places) => places,
        Err(error) => return Verdict::Failed(vec![format!("the run's directories: {error}")]),
    };
    let world = |scenario: &Scenario, world: Option<&str>| -> Result<Ran, Verdict> {
        let name = world.map_or(String::new(), |world| format!("in world {world}: "));
        match run_world(scenario, driver, &places, world) {
            Ok(ran) if ran.failures.is_empty() => Ok(ran),
            Ok(ran) => {
                let mut failures: Vec<String> = ran
                    .failures
                    .iter()
                    .map(|failure| format!("{name}{failure}"))
                    .collect();
                if !ran.errors.trim().is_empty() {
                    failures.push(format!("the harness wrote: {}", ran.errors.trim()));
                }
                Err(Verdict::Failed(failures))
            }
            Err(DriverError::Unsupported(what)) => Err(Verdict::Unsupported(what)),
            Err(error) => Err(Verdict::Failed(vec![format!("{name}{error}")])),
        }
    };
    let Some(paired) = &loaded.paired else {
        return match world(&loaded.scenario, None) {
            Ok(_) => Verdict::Passed,
            Err(verdict) => verdict,
        };
    };
    let first = match world(&loaded.scenario, Some("a")) {
        Ok(ran) => ran,
        Err(verdict) => return verdict,
    };
    let second = match world(&paired.scenario, Some("b")) {
        Ok(ran) => ran,
        Err(verdict) => return verdict,
    };
    let differences = compare_worlds(paired, &first, &second);
    if differences.is_empty() {
        Verdict::Passed
    } else {
        Verdict::Failed(differences)
    }
}

/// Compares a run in a scenario's first world with a run in its second
/// (HTEST-12): the value each world hides is no identifier the harness
/// minted, and the requests a model was sent are the same bytes in both.
/// Returns each difference as a sentence.
pub fn compare_worlds(paired: &Paired, first: &Ran, second: &Ran) -> Vec<String> {
    fn sent(ran: &Ran) -> Sent<'_> {
        Sent {
            requests: &ran.observed.requests,
            identifiers: &ran.identifiers,
            minted_headers: ran.minted_headers,
        }
    }
    let [a, b] = &paired.hidden;
    let mut differences =
        worlds::hidden_by_replacement([a, b], [&first.identifiers, &second.identifiers]);
    differences.extend(worlds::compare(
        sent(first),
        sent(second),
        paired.same_requests.as_deref(),
    ));
    differences
}
