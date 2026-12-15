//! Runs a scenario against a harness under test, and checks what it
//! produced: the gateway's script, the scenario's expectations, and, for a
//! scenario of two worlds, that the requests a model was sent are the same
//! bytes in both (HTEST-12).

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
    /// Each identifier the harness minted for the run.
    pub identifiers: Vec<String>,
    /// The request headers whose values the harness mints for each run.
    pub minted_headers: &'static [&'static str],
    /// What the harness wrote to its standard error.
    pub errors: String,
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

/// Runs `scenario` once against the harness of `driver`.
pub fn run_world(scenario: &Scenario, driver: &dyn Driver) -> Result<Ran, DriverError> {
    let failed =
        |what: &str, error: std::io::Error| DriverError::Failed(format!("{what}: {error}"));
    let workspace = TempDir::new("workspace").map_err(|error| failed("the workspace", error))?;
    let state = TempDir::new("state").map_err(|error| failed("the state directory", error))?;
    place_files(scenario, &workspace).map_err(|error| failed("the sandbox fixture", error))?;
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
        dump(scenario, &observed, std::path::Path::new(&directory));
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
/// `NAME-events.jsonl`. A file that cannot be written is left out.
fn dump(scenario: &Scenario, observed: &Observed, directory: &std::path::Path) {
    let _ = fs::create_dir_all(directory);
    for (index, request) in observed.requests.iter().enumerate() {
        let name = format!("{}-request-{}.json", scenario.name, index + 1);
        let _ = fs::write(directory.join(name), &request.body);
    }
    let events: String = observed
        .events
        .iter()
        .map(|event| format!("{event}\n"))
        .collect();
    let _ = fs::write(
        directory.join(format!("{}-events.jsonl", scenario.name)),
        events,
    );
}

fn replace(bytes: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    if from.is_empty() {
        return bytes.to_vec();
    }
    let mut result = Vec::with_capacity(bytes.len());
    let mut rest = bytes;
    while let Some(at) = rest.windows(from.len()).position(|window| window == from) {
        result.extend_from_slice(&rest[..at]);
        result.extend_from_slice(to);
        rest = &rest[at + from.len()..];
    }
    result.extend_from_slice(rest);
    result
}

/// One request as the bytes a model service receives, with each identifier
/// of the run replaced by its position among them. The `host` header names
/// the gateway's port, which is the run's and not the harness's choice, and
/// is left out.
fn bytes_sent(request: &Recorded, ran: &Ran) -> Vec<u8> {
    let identifiers = &ran.identifiers;
    let mut bytes = format!("{} {}\n", request.method, request.target).into_bytes();
    for (name, value) in &request.headers {
        let name = name.to_ascii_lowercase();
        // The body's length follows from the body, which is compared with
        // its identifiers replaced.
        if name != "host"
            && name != "content-length"
            && !ran.minted_headers.contains(&name.as_str())
        {
            bytes.extend_from_slice(format!("{name}: {value}\n").as_bytes());
        }
    }
    bytes.push(b'\n');
    bytes.extend_from_slice(&request.body);
    for (index, identifier) in identifiers.iter().enumerate() {
        bytes = replace(
            &bytes,
            identifier.as_bytes(),
            format!("<id:{index}>").as_bytes(),
        );
    }
    without_times(&bytes)
}

/// Replaces each time of day written as RFC 3339 in UTC, such as
/// `2026-01-02T03:04:05.678Z`, with `<time>`. Two runs happen at different
/// times, and a time is no part of what a hidden value could change
/// (HTEST-16 leaves times out of what a scenario states).
fn without_times(bytes: &[u8]) -> Vec<u8> {
    // The digits and separators of `YYYY-MM-DDTHH:MM:SS`.
    const FORM: &[u8] = b"dddd-dd-ddTdd:dd:dd";
    let is_time = |at: usize| {
        bytes.len() >= at + FORM.len()
            && FORM
                .iter()
                .zip(&bytes[at..])
                .all(|(form, byte)| match form {
                    b'd' => byte.is_ascii_digit(),
                    other => other == byte,
                })
    };
    let mut result = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if !is_time(at) {
            result.push(bytes[at]);
            at += 1;
            continue;
        }
        let mut end = at + FORM.len();
        if bytes.get(end) == Some(&b'.') {
            end += 1;
            while bytes.get(end).is_some_and(u8::is_ascii_digit) {
                end += 1;
            }
        }
        if bytes.get(end) == Some(&b'Z') {
            result.extend_from_slice(b"<time>");
            at = end + 1;
        } else {
            result.push(bytes[at]);
            at += 1;
        }
    }
    result
}

/// Compares the requests of two worlds byte for byte (HTEST-12), and returns
/// each difference as a sentence.
pub fn compare_worlds(first: &Ran, second: &Ran, same: Option<&[usize]>) -> Vec<String> {
    let (a, b) = (&first.observed.requests, &second.observed.requests);
    let numbers: Vec<usize> = match same {
        Some(numbers) => numbers.to_vec(),
        None if a.len() != b.len() => {
            return vec![format!(
                "the gateway received {} requests in one world and {} in the other",
                a.len(),
                b.len()
            )];
        }
        None => (1..=a.len()).collect(),
    };
    let mut differences = Vec::new();
    for number in numbers {
        let (Some(one), Some(other)) = (a.get(number - 1), b.get(number - 1)) else {
            differences.push(format!("request {number} did not arrive in both worlds"));
            continue;
        };
        let one = bytes_sent(one, first);
        let other = bytes_sent(other, second);
        if one != other {
            let at = one
                .iter()
                .zip(&other)
                .position(|(x, y)| x != y)
                .unwrap_or(one.len().min(other.len()));
            let around = |bytes: &[u8]| {
                let from = at.saturating_sub(60);
                let to = (at + 60).min(bytes.len());
                String::from_utf8_lossy(&bytes[from..to]).into_owned()
            };
            differences.push(format!(
                "request {number} differs between the worlds at byte {at}: one world sent \
                 `{}` and the other `{}`",
                around(&one),
                around(&other)
            ));
        }
    }
    differences
}

/// Runs a scenario, in each of its worlds, against the harness of `driver`.
pub fn run(loaded: &Loaded, driver: &dyn Driver) -> Verdict {
    let world = |scenario: &Scenario, name: &str| -> Result<Ran, Verdict> {
        match run_world(scenario, driver) {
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
        return match world(&loaded.scenario, "") {
            Ok(_) => Verdict::Passed,
            Err(verdict) => verdict,
        };
    };
    let first = match world(&loaded.scenario, "in world a: ") {
        Ok(ran) => ran,
        Err(verdict) => return verdict,
    };
    let second = match world(&paired.scenario, "in world b: ") {
        Ok(ran) => ran,
        Err(verdict) => return verdict,
    };
    let differences = compare_worlds(&first, &second, paired.same_requests.as_deref());
    if differences.is_empty() {
        Verdict::Passed
    } else {
        Verdict::Failed(differences)
    }
}
