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
//! call's outcome. The rows of the engine's server are
//! compared once a driver can be given a row server.

use serde_json::Value;

use crate::{
    driver::{Driver, DriverError},
    expect::Export,
    run::{Options, Places, Ran, Verdict, run_world_with},
    scenario::Scenario,
    worlds::numbered,
};

/// What a sweep of one scenario found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// How many boundaries the harness was interrupted at: the number of
    /// events the run that was not interrupted stored.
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

fn tool_of(event: &Value) -> Option<&Value> {
    (event["kind"] == "tool-call-outcome")
        .then(|| event.pointer("/body/record/tool"))
        .flatten()
}

/// Whether a line of the interrupted run may stand where the other run has
/// `whole`: it is the same line, or it is an interrupted outcome of the
/// call whose outcome `whole` is.
fn stands_for(interrupted: &[u8], whole: &[u8]) -> bool {
    if interrupted == whole {
        return true;
    }
    let read = |line: &[u8]| serde_json::from_slice::<Value>(line).ok();
    match (read(interrupted), read(whole)) {
        (Some(interrupted), Some(whole)) => {
            is_interrupted(&interrupted)
                && tool_of(&interrupted).is_some()
                && tool_of(&interrupted) == tool_of(&whole)
        }
        _ => false,
    }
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
        .map(|event| event.to_string().into_bytes())
        .collect();
    numbered(lines.iter().map(Vec::as_slice), &ran.identifiers)
}

/// The lines of each file of an export, by the file's name.
fn export_lines(export: &Export, identifiers: &[String]) -> Vec<(String, Vec<Vec<u8>>)> {
    let mut lines: Vec<&[u8]> = Vec::new();
    let mut counts = Vec::new();
    for (name, bytes) in export {
        let before = lines.len();
        lines.extend(bytes.split(|byte| *byte == b'\n'));
        counts.push((name.clone(), lines.len() - before));
    }
    let mut numbered = numbered(lines, identifiers).into_iter();
    counts
        .into_iter()
        .map(|(name, count)| (name, numbered.by_ref().take(count).collect()))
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
        export_lines(
            ran.observed.export.as_ref().unwrap_or(&empty),
            &ran.identifiers,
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

/// Sweeps `scenario` against the harness of `driver` (HTEST-15).
pub fn sweep(scenario: &Scenario, driver: &dyn Driver) -> Result<Swept, DriverError> {
    if !driver.halts_after_events() {
        return Err(DriverError::Unsupported(
            "ending its own process at a stored event's boundary".into(),
        ));
    }
    let places = Places::new()
        .map_err(|error| DriverError::Failed(format!("the run's directories: {error}")))?;
    let run = |halt_after_events| {
        let options = Options {
            halt_after_events,
            export: true,
            ..Options::default()
        };
        run_world_with(scenario, driver, &places, None, options)
    };
    let whole = run(None)?;
    if !whole.failures.is_empty() {
        return Ok(Swept {
            boundaries: 0,
            failures: whole
                .failures
                .iter()
                .map(|failure| format!("with no interruption: {failure}"))
                .collect(),
        });
    }
    let boundaries = whole.observed.events.len();
    let mut failures = Vec::new();
    for boundary in 1..=boundaries {
        let found = match run(Some(boundary)) {
            Ok(interrupted) => {
                let mut found = interrupted.failures.clone();
                if interrupted.restarts == 0 {
                    found.push("the harness did not end its process there".into());
                }
                found.extend(compare(&whole, &interrupted));
                found
            }
            Err(DriverError::Unsupported(what)) => return Err(DriverError::Unsupported(what)),
            Err(error) => vec![error.to_string()],
        };
        failures.extend(
            found
                .into_iter()
                .map(|failure| format!("interrupted after event {boundary}: {failure}")),
        );
    }
    Ok(Swept {
        boundaries,
        failures,
    })
}

/// Sweeps a scenario and gives the result as a verdict.
pub fn verdict(scenario: &Scenario, driver: &dyn Driver) -> Verdict {
    match sweep(scenario, driver) {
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

    fn outcome(tool: &str, disposition: Value) -> Value {
        json!({ "kind": "tool-call-outcome", "body": { "record": {
            "tool": tool, "outcome": { "disposition": disposition } } } })
    }

    #[test]
    fn htest_15_an_interrupted_outcome_stands_for_the_outcome_of_its_call() {
        let whole = lines(&[
            json!({ "kind": "turn-started", "body": {} }),
            outcome("list_flavors", json!({ "state": "ok" })),
            json!({ "kind": "run-completed", "body": {} }),
        ]);
        let interrupted = |tool: &str| {
            let disposition =
                json!({ "state": "failed", "class": "interrupted", "correctable": true });
            lines(&[
                json!({ "kind": "turn-started", "body": {} }),
                outcome(tool, disposition),
                json!({ "kind": "run-completed", "body": {} }),
            ])
        };
        assert_eq!(
            compare_lines("the events", &whole, &interrupted("list_flavors")),
            None
        );
        // An interrupted outcome of another call, and another failure of
        // the same call, are differences.
        assert!(compare_lines("the events", &whole, &interrupted("confirm_order")).is_some());
        let failed = lines(&[
            json!({ "kind": "turn-started", "body": {} }),
            outcome(
                "list_flavors",
                json!({ "state": "failed", "class": "timeout", "correctable": false }),
            ),
            json!({ "kind": "run-completed", "body": {} }),
        ]);
        assert!(compare_lines("the events", &whole, &failed).is_some());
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
