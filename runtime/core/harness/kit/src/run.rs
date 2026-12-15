//! Runs a scenario against a harness under test, and checks what it
//! produced: the gateway's script, the scenario's expectations, and, for a
//! scenario of two worlds, that the requests a model was sent are the same
//! bytes in both (HTEST-12, [`crate::worlds`]).

use std::{
    collections::BTreeMap,
    fs,
    time::{Duration, Instant},
};

use harness_records::{EndpointAddress, ProviderSource, SecretValue};

use crate::{
    driver::{Accepted, Driver, DriverError, Session, Setup},
    endpoint::Endpoint,
    expect::{EndpointObserved, Observed, check},
    gateway::{Gateway, Recorded},
    http::{Address, Bind},
    scenario::{Action, CallRef, Loaded, Prompt, RequestCount, Scenario, StepRef},
    temp::TempDir,
    worlds::{self, Sent},
};

/// How long the kit waits for one thing a scenario waits on: the end of a
/// run, or the arrival of a request. A scenario that passes never waits this
/// long, since each wait ends on the event it waits for.
pub const WAIT_LIMIT: Duration = Duration::from_secs(120);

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
    /// Each identifier the harness minted for the run, in every process of
    /// the session.
    pub identifiers: Vec<String>,
    /// The request headers whose values the harness mints for each run.
    pub minted_headers: &'static [&'static str],
    /// What the harness wrote to its standard error.
    pub errors: String,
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
        fs::write(path, &file.text)?;
    }
    Ok(())
}

fn prompt(
    session: &mut dyn Session,
    prompt: &Prompt,
    message: bool,
    failures: &mut Vec<String>,
) -> Result<bool, DriverError> {
    let accepted = if message {
        session.message(&prompt.parts)?
    } else {
        session.start_turn(&prompt.parts)?
    };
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

fn await_step(gateway: &Gateway, step: usize) -> bool {
    // Each request advances the script by at most one step, so the request
    // of step N is among the first requests once enough have arrived. The
    // kit waits on arrivals, one at a time, until that request is there.
    let arrived = |recorded: &[Recorded]| recorded.iter().any(|request| request.step == Some(step));
    let mut count = gateway.recorded().len();
    while !arrived(&gateway.recorded()) {
        count += 1;
        if !gateway.wait_for_requests(count, WAIT_LIMIT) {
            return false;
        }
    }
    true
}

fn act(
    scenario: &Scenario,
    session: &mut dyn Session,
    gateway: &Gateway,
    endpoints: &[Endpoint],
    failures: &mut Vec<String>,
) -> Result<(), DriverError> {
    for action in &scenario.actions {
        match action {
            Action::Turn(parts) => {
                if prompt(session, parts, false, failures)? && !session.await_run_end(WAIT_LIMIT)? {
                    failures.push("a run did not end".into());
                    return Ok(());
                }
            }
            Action::Start(parts) => {
                prompt(session, parts, false, failures)?;
            }
            Action::Message(parts) => {
                prompt(session, parts, true, failures)?;
            }
            Action::Cancel(_) => session.cancel()?,
            Action::Close(_) => session.close()?,
            Action::AwaitRequest(RequestCount { count }) => {
                if !gateway.wait_for_requests(*count, WAIT_LIMIT) {
                    failures.push(format!(
                        "the gateway received {} requests while the scenario waited for {count}",
                        gateway.recorded().len()
                    ));
                    return Ok(());
                }
            }
            Action::AwaitRunEnd(_) => {
                if !session.await_run_end(WAIT_LIMIT)? {
                    failures.push("a run did not end".into());
                    return Ok(());
                }
            }
            Action::AwaitClose(StepRef { step }) => {
                if !gateway.wait_for_close(step - 1, WAIT_LIMIT) {
                    failures.push(format!(
                        "the harness did not close the connection of the request held at step \
                         {step}"
                    ));
                    return Ok(());
                }
            }
            Action::Release(StepRef { step }) => gateway.release(step - 1),
            Action::Restart(StepRef { step }) => {
                if !await_step(gateway, step - 1) {
                    failures.push(format!("the request of step {step} did not arrive"));
                    return Ok(());
                }
                session.kill()?;
                gateway.abandon(step - 1);
                session.start_again()?;
            }
            Action::Resolve(CallRef { endpoint, call }) => {
                let endpoint = endpoints
                    .iter()
                    .find(|served| served.name() == endpoint)
                    .expect("a scenario's actions name its own endpoints");
                // The call's request has to have arrived before it can be
                // resolved. Every request to the endpoint is an arrival, and
                // the wait ends on one. A run that has ended sends no call,
                // so the wait also looks, at a short interval, for the end
                // of the run, and a scenario that fails here fails at once.
                let deadline = Instant::now() + WAIT_LIMIT;
                while endpoint.calls().len() < *call {
                    let count = endpoint.received().len() + 1;
                    let arrived = endpoint.wait_for_requests(count, RUN_END_INTERVAL);
                    let over = !arrived
                        && (Instant::now() >= deadline || session.await_run_end(Duration::ZERO)?);
                    if over && endpoint.calls().len() < *call {
                        failures.push(format!(
                            "call {call} of the endpoint `{}` did not arrive",
                            endpoint.name()
                        ));
                        return Ok(());
                    }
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
    let gateway = Gateway::start(scenario.gateway.clone(), driver.names())
        .map_err(|error| failed("the gateway", error))?;

    let mut profile = scenario.profile.clone();
    let mut endpoints = Vec::new();
    for script in &scenario.fixtures.endpoints {
        let endpoint = Endpoint::start(script.clone(), Bind::Loopback)
            .map_err(|error| failed("a tool endpoint", error))?;
        let Address::Loopback(address) = endpoint.address() else {
            unreachable!("the endpoint was bound to a loopback address");
        };
        let entry = profile
            .providers
            .iter_mut()
            .find(|provider| provider.name.as_str() == script.name)
            .and_then(|provider| match &mut provider.source {
                ProviderSource::ToolEndpoint(endpoint) => Some(endpoint),
                ProviderSource::BuiltIn { .. } => None,
            })
            .ok_or_else(|| {
                DriverError::Failed(format!(
                    "the profile has no tool endpoint provider named `{}`",
                    script.name
                ))
            })?;
        entry.connect = EndpointAddress::Loopback(address.to_string());
        entry.secret = SecretValue {
            value: script.secret.clone(),
        };
        endpoints.push(endpoint);
    }

    let url = gateway.url();
    let mut session = driver.start(&Setup {
        profile: &profile,
        gateway: url.trim_end_matches('/'),
        format: scenario.gateway.format,
        workspace: workspace.path(),
        state: state.path(),
    })?;
    let mut failures = Vec::new();
    let acted = act(
        scenario,
        session.as_mut(),
        &gateway,
        &endpoints,
        &mut failures,
    );
    let events = session.events();
    let export = if scenario
        .expect
        .iter()
        .any(|expectation| expectation.reads_export())
    {
        Some(session.export())
    } else {
        None
    };
    let identifiers = session.identifiers();
    let errors = session.stop();
    acted?;

    failures.extend(gateway.problems());
    let left = gateway.steps_left();
    if left > 0 && failures.is_empty() {
        failures.push(format!(
            "{left} of the script's {} steps were not reached",
            scenario.gateway.steps.len()
        ));
    }
    let observed = Observed {
        requests: gateway.recorded(),
        names: driver.names(),
        events: events?,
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
                    received,
                    effects,
                }
            })
            .collect(),
        export: export.transpose()?,
    };
    failures.extend(check(&scenario.expect, &observed));
    if let Some(directory) = std::env::var_os("HARNESS_KIT_DUMP") {
        dump(scenario, world, &observed, std::path::Path::new(&directory));
    }
    Ok(Ran {
        observed,
        failures,
        identifiers,
        minted_headers: driver.minted_headers(),
        errors,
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
            Err(DriverError::Failed(what)) => Err(Verdict::Failed(vec![format!("{name}{what}")])),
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
        sent(&first),
        sent(&second),
        paired.same_requests.as_deref(),
    ));
    if differences.is_empty() {
        Verdict::Passed
    } else {
        Verdict::Failed(differences)
    }
}
