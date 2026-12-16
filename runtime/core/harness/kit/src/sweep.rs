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

/// Whether `event` is the outcome of a call that AGENT-47 marks as
/// interrupted: a failure of the class `interrupted`.
fn is_interrupted(event: &Value) -> bool {
    event["kind"] == "tool-call-outcome"
        && event
            .pointer("/body/record/outcome/disposition/class")
            .is_some_and(|class| class == "interrupted")
}

/// The members in which a record of the harness states a time, as a count of
/// milliseconds. Two runs differ in each, and two events of one millisecond
/// in one run can be of two in another, so a time is left out of the
/// comparison and not numbered.
const TIMES: [&str; 5] = ["time", "started", "ended", "opened", "deadline"];

/// `line` with each time of a record written as `<time>`. A line that is no
/// JSON is returned as it is.
fn timeless(line: &[u8]) -> Vec<u8> {
    fn replace(value: &mut Value) {
        match value {
            Value::Array(items) => items.iter_mut().for_each(replace),
            Value::Object(members) => {
                for (name, member) in members {
                    if member.is_u64() && TIMES.contains(&name.as_str()) {
                        *member = Value::from("<time>");
                    } else {
                        replace(member);
                    }
                }
            }
            _ => {}
        }
    }
    match serde_json::from_slice::<Value>(line) {
        Ok(mut value) if value.is_object() => {
            replace(&mut value);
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

/// Compares an interrupted run with the run that was not interrupted
/// (HTEST-15), and returns each difference as a sentence.
pub fn compare(whole: &Ran, interrupted: &Ran) -> Vec<String> {
    let mut differences = Vec::new();
    differences.extend(compare_lines(
        "the events",
        &event_lines(whole),
        &event_lines(interrupted),
    ));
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

/// Whether the first `stored` events of a run end with a caller's message
/// that no attempt of a model request follows.
fn message_waited(whole: &Ran, stored: usize) -> bool {
    whole
        .observed
        .events
        .iter()
        .take(stored)
        .rev()
        .take_while(|event| event["kind"] != "model-attempt")
        .any(|event| event["kind"] == "turn-message" && event["body"]["source"] == "caller")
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

/// Compares a run with an interrupted outcome with the run that was not
/// interrupted, in its session and in each child's. A call that was
/// interrupted is not waited on, so the changes of status around its outcome
/// are absent. The loop wrote the text of its outcome, so no label of it is
/// tested either, and the outcome names no resource for the report to list.
/// The events after it have other positions. The events are compared without
/// all of these. The tool took effect at most as often (AGENT-47).
///
/// Where the call was canceled in the run that was not interrupted, the two
/// runs have nothing in common after it: the interrupted call no longer
/// keeps its run waiting, so the request to cancel finds the run elsewhere,
/// or ended. The run has to have ended.
fn compare_interrupted(whole: &Ran, interrupted: &Ran) -> Vec<String> {
    let marked = sessions_events(interrupted);
    let unmarked = sessions_events(whole);
    let canceled = interrupted_calls(&unmarked, &marked).iter().any(|call| {
        unmarked.iter().flatten().any(|event| {
            event["body"]["record"]["call"] == *call
                && event["body"]["record"]["outcome"]["disposition"]["class"] == "cancelled"
        })
    });
    if canceled {
        let ended = interrupted.observed.events.iter().any(is_end);
        return if ended {
            Vec::new()
        } else {
            vec!["the resumed run did not end".into()]
        };
    }
    let events = |ran: &Ran| -> Vec<Vec<Vec<u8>>> {
        let sessions = sessions_events(ran);
        let calls = interrupted_calls(&sessions, &marked);
        sessions
            .into_iter()
            .map(|mut events| {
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
    let (first, second) = (events(whole), events(interrupted));
    let mut differences = Vec::new();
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
            ..Options::default()
        };
        run_world_with(self.scenario, driver, &self.places, None, options)
    }
}

/// Sweeps `scenario`, a scenario of one world, against the harness of
/// `driver` (HTEST-15).
pub fn sweep(scenario: &Scenario, driver: &dyn Driver) -> Result<Swept, DriverError> {
    sweep_worlds(&[scenario], driver, |_, _| Vec::new())
}

/// Sweeps a scenario in each of its worlds against the harness of `driver`
/// (HTEST-15). For a scenario of two worlds, the two runs at each boundary
/// are also compared with each other.
pub fn sweep_loaded(loaded: &Loaded, driver: &dyn Driver) -> Result<Swept, DriverError> {
    match &loaded.paired {
        None => sweep(&loaded.scenario, driver),
        Some(paired) => sweep_worlds(&[&loaded.scenario, &paired.scenario], driver, |a, b| {
            compare_worlds(paired, a, b)
        }),
    }
}

/// Sweeps the scenario of each world in `scenarios`. `paired` compares a
/// run in the first world with a run in the second at the same boundary.
fn sweep_worlds(
    scenarios: &[&Scenario],
    driver: &dyn Driver,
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
                    } else if message_waited(whole, ran.stored.unwrap_or(boundary)) {
                        // The request that was in flight when the message
                        // arrived did not hold it. The one the resumed run
                        // sends is the next one, and holds it (RUN-7).
                        found.retain(|failure| !ran.unmet.contains(failure));
                        if !ran.observed.events.iter().any(is_end) {
                            found.push("the resumed run did not end".into());
                        }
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
pub fn verdict(loaded: &Loaded, driver: &dyn Driver) -> Verdict {
    match sweep_loaded(loaded, driver) {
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
}
