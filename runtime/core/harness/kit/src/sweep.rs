//! The interruption sweep of HTEST-15: a scenario is run once with no
//! interruption, and then once for each event its store held, with the
//! harness's process ended at that event's boundary and started again.
//!
//! A harness cannot be killed at a stored event's boundary from outside its
//! process, since nothing outside it sees the moment an event is stored. So
//! the sweep needs a driver whose harness ends its own process once its
//! store holds a number of events ([`Driver::halts_after_events`],
//! [`crate::driver::Setup::halt_after_events`]). The runner starts such a
//! harness again whenever its process has ended and lets the run go on.
//!
//! After each interrupted run the sweep compares three things with the run
//! that was not interrupted: the events, the effects each tool of each tool
//! endpoint had, and the export. Identifiers and times are compared by the
//! order of their first appearance, as [`crate::worlds`] compares them.
//! AGENT-47 says: "A resume stores no event of its own, so the events of a
//! run that was resumed are those of a run that was not, apart from those
//! outcomes." So the events are compared for equality, and an outcome the
//! harness marks as interrupted may stand where the other run has the
//! outcome of the same call: the two records name the same call by its
//! identifier, its response, and its place there, and state the same tool,
//! provider, effect, and input. The rows of the engine's server are
//! compared once a driver can be given a row server.
//!
//! A scenario of two worlds is swept in each, and at each boundary the two
//! interrupted runs are compared with each other as two runs of the worlds
//! are (HTEST-12).

use std::time::Duration;

use serde_json::Value;

use crate::{
    driver::{Driver, DriverError},
    expect::Export,
    run::{Options, Places, RUN_DID_NOT_END, Ran, Verdict, compare_worlds, run_world_with},
    scenario::{Action, Loaded, Scenario},
    worlds::numbered,
};

/// What a sweep of one scenario found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// How many boundaries the harness was interrupted at: the number of
    /// events the run that was not interrupted stored, in the world that
    /// stored more.
    pub boundaries: usize,
    /// Each thing that did not hold, as a sentence.
    pub failures: Vec<String>,
}

/// What a sweep slows down, so that one of two things that race is the later
/// one at each boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pace {
    /// As [`Options::delay`].
    pub delay: Duration,
    /// As [`Options::pause`].
    pub pause: Duration,
}

/// Whether `event` is the outcome of a call that AGENT-47 marks as
/// interrupted: a failure of the class `interrupted`.
fn is_interrupted(event: &Value) -> bool {
    event["kind"] == "tool-call-outcome"
        && event
            .pointer("/body/record/outcome/disposition/class")
            .is_some_and(|class| class == "interrupted")
}

/// Where a record of the harness states a time, as a count of milliseconds,
/// from the start of the document: an event, a line of the transcript, a
/// terminal report, or a snapshot. Two runs differ in each, and two events of
/// one millisecond in one run can be of two in another, so a time is left out
/// of the comparison and not numbered. A member of one of these names
/// anywhere else, as in a tool's input, is no time of the harness's.
const TIMES: [&str; 10] = [
    "/time",
    "/started",
    "/ended",
    "/opened",
    "/body/started",
    "/body/ended",
    "/body/record/started",
    "/body/record/ended",
    "/body/report/started",
    "/body/report/ended",
];

/// `line` with each time of a record written as `<time>`. A line that is no
/// JSON is returned as it is.
fn timeless(line: &[u8]) -> Vec<u8> {
    match serde_json::from_slice::<Value>(line) {
        Ok(mut value) if value.is_object() => {
            for pointer in TIMES {
                if let Some(time) = value.pointer_mut(pointer)
                    && time.is_u64()
                {
                    *time = Value::from("<time>");
                }
            }
            value.to_string().into_bytes()
        }
        _ => line.to_vec(),
    }
}

/// The members of a call's record that say which call it is. The record of
/// an interrupted call shares them with the record of the call's outcome,
/// and may differ from it in the rest: the outcome, and what came with it.
const CALL_IDENTITY: [&str; 7] = [
    "call", "response", "ordinal", "tool", "provider", "effect", "input",
];

/// Whether a line of the interrupted run may stand where the other run has
/// `whole`: it is the same line, or it is an interrupted outcome of the
/// call whose outcome `whole` is.
fn stands_for(interrupted: &[u8], whole: &[u8]) -> bool {
    if interrupted == whole {
        return true;
    }
    let read = |line: &[u8]| serde_json::from_slice::<Value>(line).ok();
    let (Some(interrupted), Some(whole)) = (read(interrupted), read(whole)) else {
        return false;
    };
    let (Some(record), Some(other)) = (
        interrupted.pointer("/body/record"),
        whole.pointer("/body/record"),
    ) else {
        return false;
    };
    is_interrupted(&interrupted)
        && whole["kind"] == "tool-call-outcome"
        && record.get("call").is_some()
        && CALL_IDENTITY
            .iter()
            .all(|member| record.get(member) == other.get(member))
}

/// Compares the lines of one thing in the two runs, and returns the first
/// difference as a sentence.
fn compare_lines(what: &str, whole: &[Vec<u8>], interrupted: &[Vec<u8>]) -> Option<String> {
    let text = |line: Option<&Vec<u8>>| match line {
        Some(line) => String::from_utf8_lossy(line).into_owned(),
        None => "nothing".to_owned(),
    };
    let length = whole.len().max(interrupted.len());
    (0..length).find_map(|index| {
        let (first, second) = (whole.get(index), interrupted.get(index));
        let same = match (first, second) {
            (Some(first), Some(second)) => stands_for(second, first),
            _ => false,
        };
        (!same).then(|| {
            format!(
                "{what} differ at place {}: the run that was not interrupted has {}, and the \
                 interrupted run has {}",
                index + 1,
                text(first),
                text(second)
            )
        })
    })
}

fn event_lines(ran: &Ran) -> Vec<Vec<u8>> {
    let lines: Vec<Vec<u8>> = ran
        .observed
        .events
        .iter()
        .map(|event| timeless(event.to_string().as_bytes()))
        .collect();
    numbered(lines.iter().map(Vec::as_slice), &differing(ran))
}

/// What differs from run to run whatever the harness does: the identifiers
/// it minted, and the addresses the kit served its endpoints at.
fn differing(ran: &Ran) -> Vec<String> {
    ran.identifiers
        .iter()
        .chain(&ran.addresses)
        .cloned()
        .collect()
}

/// The lines of each file of an export, by the file's name, with each of
/// `identifiers` as the order of its first appearance and without a time:
/// what two runs of one scenario have in common (HTEST-15, T-RUN-1).
pub fn comparable(export: &Export, identifiers: &[String]) -> Vec<(String, Vec<Vec<u8>>)> {
    let mut lines: Vec<Vec<u8>> = Vec::new();
    let mut counts = Vec::new();
    for (name, bytes) in export {
        // HTEST-13 verifies the proof before comparison. It signs the
        // original times and identifiers and varies with each signature.
        if name == "seal.json" {
            continue;
        }
        let before = lines.len();
        // A file of one document is one line, so that the times in it are
        // found.
        let document = timeless(bytes);
        if document == *bytes {
            lines.extend(bytes.split(|byte| *byte == b'\n').map(timeless));
        } else {
            lines.push(document);
        }
        // The name of an output's file is the digest of its content, which
        // an identifier in the content changes.
        lines.push(name.as_bytes().to_vec());
        counts.push(lines.len() - before);
    }
    let mut numbered = numbered(lines.iter().map(Vec::as_slice), identifiers).into_iter();
    counts
        .into_iter()
        .map(|count| {
            let mut lines: Vec<Vec<u8>> = numbered.by_ref().take(count).collect();
            let name = lines.pop().unwrap_or_default();
            (String::from_utf8_lossy(&name).into_owned(), lines)
        })
        .collect()
}

/// Each tool that did not take effect as often in the interrupted run as in
/// the other, as a sentence.
fn compare_effects(whole: &Ran, interrupted: &Ran) -> Vec<String> {
    let mut differences = Vec::new();
    for endpoint in &whole.observed.endpoints {
        let other = interrupted
            .observed
            .endpoints
            .iter()
            .find(|other| other.name == endpoint.name);
        let tools = endpoint
            .effects
            .keys()
            .chain(other.iter().flat_map(|other| other.effects.keys()));
        let mut seen = Vec::new();
        for tool in tools {
            if seen.contains(&tool) {
                continue;
            }
            seen.push(tool);
            let count = |effects: Option<&std::collections::BTreeMap<String, usize>>| {
                effects
                    .and_then(|effects| effects.get(tool))
                    .copied()
                    .unwrap_or(0)
            };
            let (first, second) = (
                count(Some(&endpoint.effects)),
                count(other.map(|other| &other.effects)),
            );
            if first != second {
                differences.push(format!(
                    "the tool `{tool}` of the endpoint `{}` took effect {second} times in the \
                     interrupted run, and {first} times in the run that was not interrupted",
                    endpoint.name
                ));
            }
        }
    }
    differences
}

/// Compares an interrupted run with the run that was not interrupted
/// (HTEST-15), and returns each difference as a sentence.
pub fn compare(whole: &Ran, interrupted: &Ran) -> Vec<String> {
    let mut differences = Vec::new();
    differences.extend(compare_lines(
        "the events",
        &event_lines(whole),
        &event_lines(interrupted),
    ));
    differences.extend(compare_effects(whole, interrupted));
    let empty = Export::new();
    let files = |ran: &Ran| {
        comparable(
            ran.observed.export.as_ref().unwrap_or(&empty),
            &differing(ran),
        )
    };
    let (first, second) = (files(whole), files(interrupted));
    let names = |files: &[(String, Vec<Vec<u8>>)]| -> Vec<String> {
        files.iter().map(|(name, _)| name.clone()).collect()
    };
    if names(&first) != names(&second) {
        differences.push(format!(
            "the export of the interrupted run holds the files {:?}, and the export of the run \
             that was not interrupted holds {:?}",
            names(&second),
            names(&first)
        ));
    } else {
        for ((name, whole), (_, interrupted)) in first.iter().zip(&second) {
            differences.extend(compare_lines(
                &format!("the lines of the export's file `{name}`"),
                whole,
                interrupted,
            ));
        }
    }
    differences
}

fn is_end(event: &Value) -> bool {
    matches!(
        event["kind"].as_str(),
        Some("run-completed" | "run-failed" | "run-cancelled")
    )
}

/// The place of a caller's message that arrived while a model request was in
/// flight, where the first `stored` events of a run hold the message and no
/// attempt after it, and the run went on to the request's response. A run
/// that was canceled first never had one, so the interrupted run is the same
/// as it in full.
fn message_waited(whole: &Ran, stored: usize) -> Option<usize> {
    let held = whole.observed.events.get(..stored)?;
    let place = held.iter().rposition(|event| {
        event["kind"] == "turn-message" && event["body"]["source"] == "caller"
    })?;
    let next = whole.observed.events[place..].iter().find(|event| {
        is_end(event) || event["kind"] == "cancel-requested" || event["kind"] == "model-attempt"
    })?;
    (next["kind"] == "model-attempt"
        && held[place..]
            .iter()
            .all(|event| event["kind"] != "model-attempt"))
    .then_some(place)
}

/// Compares a run that was interrupted while a caller's message waited, the
/// event at `place`, with the run that was not (HTEST-15). The request that
/// was in flight did not hold the message. The one the resumed run sends in
/// its place holds it, so the one response is missing that the message
/// overtook, and everything before it and the run's end are the same.
fn compare_waited(whole: &Ran, interrupted: &Ran, place: usize) -> Vec<String> {
    let (first, second) = (event_lines(whole), event_lines(interrupted));
    let before = |lines: &[Vec<u8>]| lines[..lines.len().min(place + 1)].to_vec();
    let mut differences = Vec::new();
    differences.extend(compare_lines(
        "the events up to the message",
        &before(&first),
        &before(&second),
    ));
    let count = |ran: &Ran, kind: &str| {
        let events = ran.observed.events.iter();
        events.filter(|event| event["kind"] == kind).count()
    };
    let (whole_steps, steps) = (
        count(whole, "model-message"),
        count(interrupted, "model-message"),
    );
    if steps + 1 != whole_steps && steps != whole_steps {
        differences.push(format!(
            "the interrupted run has {steps} responses, and the run that was not interrupted has \
             {whole_steps}"
        ));
    }
    let end = |ran: &Ran| {
        let last = ran.observed.events.iter().rev().find(|event| is_end(event));
        last.map(|event| {
            (
                event["kind"].clone(),
                event["body"]["report"]["outcome"].clone(),
            )
        })
    };
    if end(whole) != end(interrupted) {
        differences.push(format!(
            "the interrupted run ended with {:?}, and the run that was not interrupted with {:?}",
            end(interrupted),
            end(whole)
        ));
    }
    differences.extend(compare_effects(whole, interrupted));
    differences
}

/// The events of a run's session and, from its export, those of each child,
/// a list for each session.
fn sessions_events(ran: &Ran) -> Vec<Vec<Value>> {
    let children = ran
        .observed
        .export
        .iter()
        .flatten()
        .filter(|(path, _)| path.starts_with("children/") && path.ends_with("events.jsonl"))
        .map(|(_, bytes)| {
            bytes
                .split(|byte| *byte == b'\n')
                .filter_map(|line| serde_json::from_slice(line).ok())
                .collect()
        });
    std::iter::once(ran.observed.events.clone())
        .chain(children)
        .collect()
}

/// Whether a call of the run, or of a child's, is marked as interrupted.
fn has_interrupted(ran: &Ran) -> bool {
    sessions_events(ran).iter().flatten().any(is_interrupted)
}

/// The outcomes of calls among the events of each session, in order.
fn outcomes(sessions: &[Vec<Value>]) -> Vec<Vec<&Value>> {
    sessions
        .iter()
        .map(|events| {
            events
                .iter()
                .filter(|event| event["kind"] == "tool-call-outcome")
                .collect()
        })
        .collect()
}

/// The identifiers, in the run `of`, of the calls that `interrupted` marks
/// as interrupted. Each run mints its own, so a call is found by its place.
fn interrupted_calls(of: &[Vec<Value>], interrupted: &[Vec<Value>]) -> Vec<Value> {
    outcomes(interrupted)
        .iter()
        .zip(outcomes(of))
        .flat_map(|(marked, outcomes)| {
            marked
                .iter()
                .zip(outcomes)
                .filter(|(marked, _)| is_interrupted(marked))
                .map(|(_, outcome)| outcome["body"]["record"]["call"].clone())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// A cancellation can itself leave an interrupted outcome (AGENT-18).
/// The order of the events distinguishes it from a call interrupted on
/// restart before the kit could cancel it (AGENT-47).
fn canceled_before(sessions: &[Vec<Value>], calls: &[Value]) -> bool {
    sessions.iter().any(|events| {
        events.iter().enumerate().any(|(index, event)| {
            is_interrupted(event)
                && calls.contains(&event["body"]["record"]["call"])
                && events[..index].iter().any(|earlier| {
                    earlier["kind"] == "cancel-requested" && earlier["run"] == event["run"]
                })
        })
    })
}

/// Compares a run with an interrupted outcome with the run that was not
/// interrupted, in its session and in each child's. A call that was
/// interrupted is not waited on, so the changes of status around its outcome
/// are absent. The loop wrote the text of its outcome, so no label of it is
/// tested either, and the outcome names no resource for the report to list.
/// The events after it have other positions. The events are compared without
/// all of these. The tool took effect at most as often (AGENT-47).
///
/// Where the call was canceled in the run that was not interrupted, the
/// interrupted call no longer keeps its run waiting, so the request to cancel
/// finds the run elsewhere, or ended. The two runs are then compared up to
/// the first event of either about the cancellation or the interrupted call,
/// and the run has to have ended.
fn compare_interrupted(whole: &Ran, interrupted: &Ran) -> Vec<String> {
    let marked = sessions_events(interrupted);
    let unmarked = sessions_events(whole);
    let of_whole = interrupted_calls(&unmarked, &marked);
    let missed_cancel = canceled_before(&unmarked, &of_whole)
        && !canceled_before(&marked, &interrupted_calls(&marked, &marked));
    let canceled = missed_cancel
        || of_whole.iter().any(|call| {
            unmarked.iter().flatten().any(|event| {
                event["body"]["record"]["call"] == *call
                    && event["body"]["record"]["outcome"]["disposition"]["class"] == "cancelled"
            })
        });
    let ended = interrupted.observed.events.iter().any(is_end);
    let mut differences = Vec::new();
    if canceled && !ended {
        differences.push("the resumed run did not end".to_owned());
    }
    let events = |ran: &Ran| -> Vec<Vec<Vec<u8>>> {
        let sessions = sessions_events(ran);
        let calls = interrupted_calls(&sessions, &marked);
        sessions
            .into_iter()
            .map(|mut events| {
                if canceled {
                    let apart = events.iter().position(|event| {
                        let record = &event["body"]["record"]["call"];
                        let subject = &event["body"]["subject"]["call"];
                        event["kind"] == "cancel-requested"
                            || calls.contains(record)
                            || calls.contains(subject)
                    });
                    events.truncate(apart.unwrap_or(events.len()));
                }
                events.retain(|event| {
                    event["kind"] != "status-changed"
                        && !(event["kind"] == "decision" && event["body"]["check"] == "ceiling")
                });
                for event in &mut events {
                    if let Some(members) = event.as_object_mut() {
                        members.remove("id");
                        members.remove("position");
                    }
                    let Some(report) = event
                        .pointer_mut("/body/report")
                        .and_then(Value::as_object_mut)
                    else {
                        continue;
                    };
                    if let Some(Value::Array(resources)) = report.get_mut("resources") {
                        resources.retain(|resource| !calls.contains(&resource["call"]));
                        if resources.is_empty() {
                            report.remove("resources");
                        }
                    }
                }
                let mut ran = ran.clone();
                ran.observed.events = events;
                event_lines(&ran)
            })
            .collect()
    };
    let (mut first, mut second) = (events(whole), events(interrupted));
    if canceled {
        // The request to cancel is of one of the two before the other has
        // come to the call.
        for (first, second) in first.iter_mut().zip(&mut second) {
            let length = first.len().min(second.len());
            first.truncate(length);
            second.truncate(length);
        }
    }
    if first.len() != second.len() {
        differences.push(format!(
            "the interrupted run has {} children, and the run that was not interrupted has {}",
            second.len() - 1,
            first.len() - 1
        ));
    }
    for (place, (first, second)) in first.iter().zip(&second).enumerate() {
        let what = match place {
            0 => "the events".to_owned(),
            child => format!("the events of child {child}"),
        };
        differences.extend(compare_lines(&what, first, second));
    }
    for (endpoint, other) in whole
        .observed
        .endpoints
        .iter()
        .zip(&interrupted.observed.endpoints)
    {
        for (tool, count) in &other.effects {
            if *count > endpoint.effects.get(tool).copied().unwrap_or(0) {
                differences.push(format!(
                    "the tool `{tool}` of the endpoint `{}` took effect {count} times in the \
                     interrupted run",
                    endpoint.name
                ));
            }
        }
    }
    differences
}

fn ends_the_process(scenario: &Scenario) -> bool {
    scenario
        .actions
        .iter()
        .any(|action| matches!(action, Action::Kill(_) | Action::Restart(_)))
}

/// How many events the store held at the end of a run: those of the session,
/// and those of its children, which the export alone shows.
fn stored_events(ran: &Ran) -> usize {
    let children: usize = ran
        .observed
        .export
        .iter()
        .flatten()
        .filter(|(path, _)| path.starts_with("children/") && path.ends_with("events.jsonl"))
        .map(|(_, bytes)| bytes.iter().filter(|byte| **byte == b'\n').count())
        .sum();
    ran.observed.events.len() + children
}

/// One world of a scenario as the sweep runs it.
struct World<'a> {
    scenario: &'a Scenario,
    /// The world's name in a sentence, empty for a scenario of one world.
    name: &'static str,
    places: Places,
    pace: Pace,
}

impl World<'_> {
    fn run(
        &self,
        driver: &dyn Driver,
        halt_after_events: Option<usize>,
    ) -> Result<Ran, DriverError> {
        let options = Options {
            halt_after_events,
            export: true,
            delay: self.pace.delay,
            pause: self.pace.pause,
            ..Options::default()
        };
        run_world_with(self.scenario, driver, &self.places, None, options)
    }
}

/// Sweeps `scenario`, a scenario of one world, against the harness of
/// `driver` (HTEST-15).
pub fn sweep(scenario: &Scenario, driver: &dyn Driver) -> Result<Swept, DriverError> {
    sweep_worlds(&[scenario], driver, Pace::default(), |_, _| Vec::new())
}

/// Sweeps a scenario in each of its worlds against the harness of `driver`
/// (HTEST-15). For a scenario of two worlds, the two runs at each boundary
/// are also compared with each other.
pub fn sweep_loaded(loaded: &Loaded, driver: &dyn Driver) -> Result<Swept, DriverError> {
    sweep_at(loaded, driver, Pace::default())
}

/// Sweeps a scenario as [`sweep_loaded`] does, at `pace`.
pub fn sweep_at(loaded: &Loaded, driver: &dyn Driver, pace: Pace) -> Result<Swept, DriverError> {
    match &loaded.paired {
        None => sweep_worlds(&[&loaded.scenario], driver, pace, |_, _| Vec::new()),
        Some(paired) => sweep_worlds(
            &[&loaded.scenario, &paired.scenario],
            driver,
            pace,
            |a, b| compare_worlds(paired, a, b),
        ),
    }
}

/// Sweeps the scenario of each world in `scenarios`. `paired` compares a
/// run in the first world with a run in the second at the same boundary.
fn sweep_worlds(
    scenarios: &[&Scenario],
    driver: &dyn Driver,
    pace: Pace,
    paired: impl Fn(&Ran, &Ran) -> Vec<String>,
) -> Result<Swept, DriverError> {
    if !driver.halts_after_events() {
        return Err(DriverError::Unsupported(
            "ending its own process at a stored event's boundary".into(),
        ));
    }
    let names: &[&str] = if scenarios.len() == 1 {
        &[""]
    } else {
        &["in world a: ", "in world b: "]
    };
    let mut worlds = Vec::new();
    for (scenario, name) in scenarios.iter().zip(names) {
        worlds.push(World {
            scenario,
            name,
            pace,
            places: Places::new()
                .map_err(|error| DriverError::Failed(format!("the run's directories: {error}")))?,
        });
    }

    let mut wholes = Vec::new();
    let mut failures = Vec::new();
    for world in &worlds {
        let whole = world.run(driver, None)?;
        failures.extend(
            whole
                .failures
                .iter()
                .map(|failure| format!("{}with no interruption: {failure}", world.name)),
        );
        wholes.push(whole);
    }
    if let [a, b] = &wholes[..] {
        failures.extend(
            paired(a, b)
                .into_iter()
                .map(|difference| format!("with no interruption: {difference}")),
        );
    }
    if !failures.is_empty() {
        return Ok(Swept {
            boundaries: 0,
            failures,
        });
    }

    let boundaries = wholes.iter().map(stored_events).max().unwrap_or(0);
    for boundary in 1..=boundaries {
        let mut interrupted = Vec::new();
        for (world, whole) in worlds.iter().zip(&wholes) {
            if boundary > stored_events(whole) {
                continue;
            }
            let found = match world.run(driver, Some(boundary)) {
                Ok(ran) => {
                    let mut found = ran.failures.clone();
                    // A scenario that ends the process itself ends the one
                    // that halts, and the events after that are of another.
                    if ran.restarts == 0 && !ends_the_process(world.scenario) {
                        found.push("the harness did not end its process there".into());
                    }
                    if has_interrupted(&ran) {
                        // What the scenario states of the call, and what its
                        // model was shown of it, are of the outcome that the
                        // interrupted one stands for.
                        found.retain(|failure| !ran.unmet.contains(failure));
                        found.extend(compare_interrupted(whole, &ran));
                    } else if let Some(place) =
                        message_waited(whole, ran.stored.unwrap_or(boundary))
                    {
                        // What the scenario states of its requests is of a
                        // run that sent one more.
                        found.retain(|failure| !ran.unmet.contains(failure));
                        found.extend(compare_waited(whole, &ran, place));
                    } else {
                        found.extend(compare(whole, &ran));
                    }
                    interrupted.push(ran);
                    found
                }
                Err(DriverError::Unsupported(what)) => return Err(DriverError::Unsupported(what)),
                Err(error) => vec![error.to_string()],
            };
            // Each wait of a harness that is stuck runs to its limit, and the
            // boundaries after this one would be stuck as well.
            let stuck = found.iter().any(|failure| failure == RUN_DID_NOT_END);
            failures.extend(found.into_iter().map(|failure| {
                format!(
                    "{}interrupted after event {boundary}: {failure}",
                    world.name
                )
            }));
            if stuck {
                failures.push("the later boundaries were not tried".into());
                return Ok(Swept {
                    boundaries: boundary,
                    failures,
                });
            }
        }
        if let [a, b] = &interrupted[..] {
            failures.extend(paired(a, b).into_iter().map(|difference| {
                format!("interrupted after event {boundary} in both worlds: {difference}")
            }));
        }
    }
    Ok(Swept {
        boundaries,
        failures,
    })
}

/// Sweeps a scenario in each of its worlds and gives the result as a
/// verdict.
pub fn verdict(loaded: &Loaded, driver: &dyn Driver, pace: Pace) -> Verdict {
    match sweep_at(loaded, driver, pace) {
        Ok(swept) if swept.failures.is_empty() => Verdict::Passed,
        Ok(swept) => Verdict::Failed(swept.failures),
        Err(DriverError::Unsupported(what)) => Verdict::Unsupported(what),
        Err(error) => Verdict::Failed(vec![error.to_string()]),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn lines(events: &[Value]) -> Vec<Vec<u8>> {
        events
            .iter()
            .map(|event| event.to_string().into_bytes())
            .collect()
    }

    fn outcome(call: &str, tool: &str, disposition: Value) -> Value {
        json!({ "kind": "tool-call-outcome", "body": { "record": {
            "call": call, "response": "<id:2>", "ordinal": 0, "tool": tool,
            "input": {}, "outcome": { "disposition": disposition } } } })
    }

    fn interrupted() -> Value {
        json!({ "state": "failed", "class": "interrupted", "correctable": false })
    }

    #[test]
    fn htest_15_an_interrupted_outcome_stands_for_the_outcome_of_its_call() {
        let whole = lines(&[
            json!({ "kind": "turn-started", "body": {} }),
            outcome("call_1", "list_flavors", json!({ "state": "ok" })),
            json!({ "kind": "run-completed", "body": {} }),
        ]);
        let resumed = |call: &str, tool: &str, disposition: Value| {
            lines(&[
                json!({ "kind": "turn-started", "body": {} }),
                outcome(call, tool, disposition),
                json!({ "kind": "run-completed", "body": {} }),
            ])
        };
        assert_eq!(
            compare_lines(
                "the events",
                &whole,
                &resumed("call_1", "list_flavors", interrupted())
            ),
            None
        );
        // An interrupted outcome of another tool, and another failure of
        // the same call, are differences.
        let other_tool = resumed("call_1", "confirm_order", interrupted());
        assert!(compare_lines("the events", &whole, &other_tool).is_some());
        let timeout = json!({ "state": "failed", "class": "timeout", "correctable": false });
        let failed = resumed("call_1", "list_flavors", timeout);
        assert!(compare_lines("the events", &whole, &failed).is_some());
        // A record that names no call says of no call that it was
        // interrupted.
        let unnamed = |disposition: Value| {
            let mut event = outcome("call_1", "list_flavors", disposition);
            event["body"]["record"]
                .as_object_mut()
                .unwrap()
                .remove("call");
            lines(&[event]).remove(0)
        };
        assert!(!stands_for(
            &unnamed(interrupted()),
            &unnamed(json!({ "state": "ok" }))
        ));
    }

    #[test]
    fn htest_15_an_interrupted_outcome_of_another_call_of_the_same_tool_is_a_difference() {
        // Two calls of one tool. The second was in flight at the
        // interruption, and a harness that marks the first as interrupted
        // in the second's place has the wrong call's outcome there.
        let whole = lines(&[
            outcome("call_1", "list_flavors", json!({ "state": "ok" })),
            outcome("call_2", "list_flavors", json!({ "state": "ok" })),
        ]);
        let right = lines(&[
            outcome("call_1", "list_flavors", json!({ "state": "ok" })),
            outcome("call_2", "list_flavors", interrupted()),
        ]);
        assert_eq!(compare_lines("the events", &whole, &right), None);
        let wrong = lines(&[
            outcome("call_1", "list_flavors", json!({ "state": "ok" })),
            outcome("call_1", "list_flavors", interrupted()),
        ]);
        let difference = compare_lines("the events", &whole, &wrong).unwrap();
        assert!(difference.contains("place 2"), "{difference}");
        // A call of another response, or at another place in it, is
        // another call.
        let mut elsewhere = outcome("call_2", "list_flavors", interrupted());
        elsewhere["body"]["record"]["ordinal"] = json!(1);
        let elsewhere = lines(&[
            outcome("call_1", "list_flavors", json!({ "state": "ok" })),
            elsewhere,
        ]);
        assert!(compare_lines("the events", &whole, &elsewhere).is_some());
    }

    #[test]
    fn htest_15_an_event_that_is_missing_or_added_is_a_difference() {
        let events = [
            json!({ "kind": "turn-started", "body": {} }),
            json!({ "kind": "run-completed", "body": {} }),
        ];
        let whole = lines(&events);
        let missing = compare_lines("the events", &whole, &lines(&events[..1])).unwrap();
        assert!(
            missing.contains("place 2") && missing.ends_with("has nothing"),
            "{missing}"
        );
        let added = compare_lines("the events", &lines(&events[..1]), &whole).unwrap();
        assert!(added.contains("has nothing, and"), "{added}");
        assert_eq!(compare_lines("the events", &whole, &whole), None);
    }

    /// A run with these events and no export.
    fn ran(events: Vec<Value>) -> Ran {
        Ran {
            observed: crate::expect::Observed {
                requests: Vec::new(),
                names: crate::names::NameTable::same(),
                events,
                endpoints: Vec::new(),
                export: None,
                cursors: std::collections::BTreeMap::new(),
                processes: None,
            },
            failures: Vec::new(),
            unmet: Vec::new(),
            identifiers: Vec::new(),
            addresses: Vec::new(),
            minted_headers: &[],
            errors: String::new(),
            time: crate::clock::harness_time(
                crate::clock::Span {
                    from: std::time::Duration::ZERO,
                    to: std::time::Duration::ZERO,
                },
                &[],
            ),
            span: crate::clock::Span {
                from: std::time::Duration::ZERO,
                to: std::time::Duration::ZERO,
            },
            restarts: 1,
            stored: None,
        }
    }

    fn of(kind: &str) -> Value {
        json!({ "kind": kind, "body": {} })
    }

    fn ended(message: &str) -> Value {
        json!({ "kind": "run-completed", "body": { "report": { "outcome": {
            "state": "completed", "message": message } } } })
    }

    #[test]
    fn htest_15_a_canceled_run_is_compared_up_to_its_interrupted_call() {
        let canceled = json!({ "state": "failed", "class": "cancelled", "correctable": false });
        let whole = ran(vec![
            of("turn-started"),
            of("model-message"),
            of("cancel-requested"),
            outcome("call_1", "confirm_order", canceled),
            of("run-cancelled"),
        ]);
        let resumed = |second: &str, last: Value| {
            ran(vec![
                of("turn-started"),
                of(second),
                outcome("call_1", "confirm_order", interrupted()),
                last,
            ])
        };
        let same = resumed("model-message", of("run-cancelled"));
        assert_eq!(compare_interrupted(&whole, &same), Vec::<String>::new());
        // What differs before the call is found, and so is a run that did
        // not end.
        let earlier = resumed("model-attempt", of("run-cancelled"));
        assert_eq!(compare_interrupted(&whole, &earlier).len(), 1);
        let open = resumed("model-message", of("model-attempt"));
        assert_eq!(compare_interrupted(&whole, &open).len(), 1);
    }

    #[test]
    fn htest_15_a_cancel_before_both_interruptions_requires_the_same_terminal_event() {
        let run = |canceled: bool, end: &str| {
            let mut events = vec![of("turn-started"), of("model-message")];
            if canceled {
                events.push(of("cancel-requested"));
            }
            events.push(outcome("call_1", "confirm_order", interrupted()));
            events.push(of(end));
            ran(events)
        };
        let whole = run(true, "run-cancelled");
        let early = run(false, "run-failed");
        assert!(compare_interrupted(&whole, &early).is_empty());
        let wrong = run(true, "run-failed");
        assert!(!compare_interrupted(&whole, &wrong).is_empty());
    }

    #[test]
    fn htest_15_a_run_whose_message_waited_differs_in_one_response_alone() {
        let message = json!({ "kind": "turn-message", "body": { "source": "caller" } });
        let steps = |count: usize, first: &str, last: &str| {
            let mut events = vec![of(first), message.clone()];
            for _ in 0..count {
                events.extend([of("model-attempt"), of("model-message")]);
            }
            events.push(ended(last));
            ran(events)
        };
        let whole = steps(2, "turn-started", "Done.");
        assert_eq!(message_waited(&whole, 2), Some(1));
        assert_eq!(message_waited(&whole, 3), None);
        for count in [1, 2] {
            let resumed = steps(count, "turn-started", "Done.");
            assert_eq!(compare_waited(&whole, &resumed, 1), Vec::<String>::new());
        }
        for other in [
            steps(3, "turn-started", "Done."),
            steps(1, "session-opened", "Done."),
            steps(1, "turn-started", "Nothing."),
        ] {
            assert_eq!(compare_waited(&whole, &other, 1).len(), 1);
        }
    }

    #[test]
    fn htest_15_a_canceled_run_whose_message_waited_is_compared_in_full() {
        let message = json!({ "kind": "turn-message", "body": { "source": "caller" } });
        let whole = ran(vec![
            of("turn-started"),
            message,
            of("cancel-requested"),
            of("run-cancelled"),
            of("turn-started"),
            of("model-attempt"),
            ended("Done."),
        ]);
        for stored in 2..=4 {
            assert_eq!(message_waited(&whole, stored), None);
        }
    }

    #[test]
    fn a_time_is_left_out_where_a_record_has_one_and_nowhere_else() {
        let event = json!({ "time": 1, "body": { "record": {
            "started": 2, "input": { "deadline": 3, "time": 4 } } } });
        let left = timeless(event.to_string().as_bytes());
        let left: Value = serde_json::from_slice(&left).unwrap();
        assert_eq!(
            left,
            json!({ "time": "<time>", "body": { "record": {
                "started": "<time>", "input": { "deadline": 3, "time": 4 } } } })
        );
    }
}
