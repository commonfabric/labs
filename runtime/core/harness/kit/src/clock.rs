//! The clock of HTEST-1: harness time is the elapsed time of a span, less
//! the time the harness spent waiting on something outside it.
//!
//! The kit takes each wait outside the harness. The scripted gateway and
//! the kit's tool endpoint record when a request arrived and when its
//! response left ([`crate::gateway::Gateway::waits`],
//! [`crate::endpoint::Endpoint::waits`]). A wrapper that the kit installs as
//! the configured `runsc` command records when it started and when it
//! exited ([`wrap`], [`RunscRecord`]). The row server records its requests
//! the same way once a driver can be given one. [`harness_time`] subtracts
//! the waits from a span, and a time during which the harness waited on two
//! things at once is subtracted once.
//!
//! Every time is a duration on the kit's clock, which starts when the kit's
//! process first reads it ([`now`]). The wrapper is another process, so it
//! writes the time of day, and [`RunscRecord::wait`] places that on the
//! kit's clock.

use std::{
    fs::OpenOptions,
    io::{self, Write},
    path::Path,
    process::Command,
    sync::OnceLock,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

/// The start of the kit's clock: one reading of the monotonic clock and of
/// the time of day, taken together.
fn origin() -> (Instant, SystemTime) {
    static ORIGIN: OnceLock<(Instant, SystemTime)> = OnceLock::new();
    *ORIGIN.get_or_init(|| (Instant::now(), SystemTime::now()))
}

/// The time on the kit's clock.
pub fn now() -> Duration {
    at(Instant::now())
}

/// A reading of the monotonic clock as a time on the kit's clock. A reading
/// from before the clock started is its start.
pub fn at(instant: Instant) -> Duration {
    instant.saturating_duration_since(origin().0)
}

/// A time of day, in nanoseconds since the Unix epoch, as a time on the
/// kit's clock. A time from before the clock started is its start.
pub fn at_time_of_day(unix_nanos: u128) -> Duration {
    let started = origin()
        .1
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let nanos = unix_nanos.saturating_sub(started);
    Duration::new(
        u64::try_from(nanos / 1_000_000_000).unwrap_or(u64::MAX),
        (nanos % 1_000_000_000) as u32,
    )
}

/// What a harness waited on (HTEST-1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitedOn {
    /// A model gateway.
    Gateway,
    /// A server of the engine.
    RowServer,
    /// A tool endpoint.
    Endpoint,
    /// A `runsc` command.
    Runsc,
}

/// One wait outside the harness, on the kit's clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wait {
    /// What the harness waited on.
    pub on: WaitedOn,
    /// When the wait began: a request arrived, or a command started.
    pub from: Duration,
    /// When the wait ended: the response left, or the command exited.
    /// Absent for a wait that had not ended when it was read, which lasts
    /// to the end of any span.
    pub to: Option<Duration>,
}

/// A span of the kit's clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    /// The span's start.
    pub from: Duration,
    /// The span's end.
    pub to: Duration,
}

/// The time of a span, divided between the harness and what it waited on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HarnessTime {
    /// The span's elapsed time.
    pub elapsed: Duration,
    /// The part of the span in which the harness waited on at least one
    /// thing outside it.
    pub waited: Duration,
    /// Harness time: the elapsed time less the time waited.
    pub harness: Duration,
}

/// Harness time for `span` (HTEST-1): its elapsed time, less the part of it
/// that some wait of `waits` covers. A wait counts only for the part of it
/// inside the span, and a time that several waits cover counts once.
pub fn harness_time(span: Span, waits: &[Wait]) -> HarnessTime {
    let elapsed = span.to.saturating_sub(span.from);
    let mut inside: Vec<(Duration, Duration)> = waits
        .iter()
        .map(|wait| {
            (
                wait.from.max(span.from),
                wait.to.unwrap_or(span.to).min(span.to),
            )
        })
        .filter(|(from, to)| from < to)
        .collect();
    inside.sort();
    let mut waited = Duration::ZERO;
    // The end of the time already counted.
    let mut counted = span.from;
    for (from, to) in inside {
        let from = from.max(counted);
        if from < to {
            waited += to - from;
            counted = to;
        }
    }
    HarnessTime {
        elapsed,
        waited,
        harness: elapsed.saturating_sub(waited),
    }
}

/// One line of the file the `runsc` wrapper writes: one command it ran.
///
/// The file is JSON Lines, and the wrapper appends one line when a command
/// exits. Each time is the time of day in nanoseconds since the Unix epoch,
/// written as a decimal string, since a JSON number does not hold it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunscRecord {
    /// When the wrapper started.
    pub started: String,
    /// When the command the wrapper ran exited.
    pub exited: String,
    /// The command's exit status, or nothing for a command a signal ended.
    pub status: Option<i32>,
    /// The arguments the wrapper was given, which it passed on.
    pub arguments: Vec<String>,
}

impl RunscRecord {
    /// The wait this command was, on the kit's clock, or nothing for a
    /// record whose times are not numbers.
    pub fn wait(&self) -> Option<Wait> {
        let from = at_time_of_day(self.started.parse().ok()?);
        let to = at_time_of_day(self.exited.parse().ok()?);
        Some(Wait {
            on: WaitedOn::Runsc,
            from,
            to: Some(to),
        })
    }
}

/// Reads the file a wrapper wrote. A line that is no record is an error.
pub fn read_runsc_records(text: &str) -> Result<Vec<RunscRecord>, String> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
        .map(|(index, line)| {
            serde_json::from_str(line)
                .map_err(|error| format!("line {} is no record of a command: {error}", index + 1))
        })
        .collect()
}

fn time_of_day() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos())
        .to_string()
}

/// Runs `command` with `arguments` as the `runsc` wrapper does: with the
/// wrapper's own standard input, output, and error, and one line appended to
/// the file at `record` when the command has exited. Returns the command's
/// exit status, or nothing for a command a signal ended.
pub fn wrap(command: &Path, arguments: &[String], record: &Path) -> io::Result<Option<i32>> {
    let started = time_of_day();
    let status = Command::new(command).args(arguments).status()?.code();
    let line = RunscRecord {
        started,
        exited: time_of_day(),
        status,
        arguments: arguments.to_vec(),
    };
    let mut text = serde_json::to_string(&line).map_err(io::Error::other)?;
    text.push('\n');
    // One write of one line to a file opened for appending, so that two
    // commands that exit together each leave a whole line.
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(record)?
        .write_all(text.as_bytes())?;
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::temp::TempDir;

    const fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    fn wait(on: WaitedOn, from: u64, to: u64) -> Wait {
        Wait {
            on,
            from: ms(from),
            to: Some(ms(to)),
        }
    }

    fn time(span: (u64, u64), waits: &[Wait]) -> (u64, u64) {
        let time = harness_time(
            Span {
                from: ms(span.0),
                to: ms(span.1),
            },
            waits,
        );
        assert_eq!(time.elapsed, ms(span.1 - span.0));
        assert_eq!(time.harness + time.waited, time.elapsed);
        (
            time.waited.as_millis() as u64,
            time.harness.as_millis() as u64,
        )
    }

    #[test]
    fn htest_1_a_span_with_no_wait_is_all_harness_time() {
        assert_eq!(time((100, 160), &[]), (0, 60));
    }

    #[test]
    fn htest_1_each_wait_is_subtracted() {
        let waits = [
            wait(WaitedOn::Gateway, 110, 120),
            wait(WaitedOn::Endpoint, 125, 130),
            wait(WaitedOn::Runsc, 140, 155),
            wait(WaitedOn::RowServer, 156, 158),
        ];
        assert_eq!(time((100, 160), &waits), (32, 28));
    }

    #[test]
    fn htest_1_waits_that_overlap_are_subtracted_once() {
        // The harness waited on the gateway from 10 to 30 and on an
        // endpoint from 20 to 40: it waited from 10 to 40.
        let overlapping = [
            wait(WaitedOn::Gateway, 10, 30),
            wait(WaitedOn::Endpoint, 20, 40),
        ];
        assert_eq!(time((0, 50), &overlapping), (30, 20));
        // One wait inside another, two that are the same, and two that
        // touch.
        let inside = [
            wait(WaitedOn::Gateway, 10, 40),
            wait(WaitedOn::Runsc, 15, 20),
        ];
        assert_eq!(time((0, 50), &inside), (30, 20));
        let same = [
            wait(WaitedOn::Endpoint, 10, 40),
            wait(WaitedOn::Endpoint, 10, 40),
        ];
        assert_eq!(time((0, 50), &same), (30, 20));
        let touching = [
            wait(WaitedOn::Gateway, 10, 25),
            wait(WaitedOn::Gateway, 25, 40),
        ];
        assert_eq!(time((0, 50), &touching), (30, 20));
        // Three, given out of order, where the third joins the first two.
        let chained = [
            wait(WaitedOn::Runsc, 30, 45),
            wait(WaitedOn::Gateway, 5, 15),
            wait(WaitedOn::Endpoint, 10, 35),
        ];
        assert_eq!(time((0, 50), &chained), (40, 10));
    }

    #[test]
    fn htest_1_a_wait_counts_for_the_part_of_it_inside_the_span() {
        let waits = [
            wait(WaitedOn::Gateway, 0, 20),
            wait(WaitedOn::Endpoint, 90, 150),
            wait(WaitedOn::Runsc, 200, 300),
            wait(WaitedOn::Gateway, 40, 40),
        ];
        assert_eq!(time((10, 100), &waits), (20, 70));
        // A wait that has not ended lasts to the end of the span.
        let open = Wait {
            on: WaitedOn::Endpoint,
            from: ms(70),
            to: None,
        };
        assert_eq!(time((10, 100), &[open]), (30, 60));
    }

    #[test]
    fn htest_1_a_delay_outside_the_harness_does_not_change_harness_time() {
        // A harness that works for 4 ms, asks the gateway, works for 3 ms,
        // calls a tool that runs a command, and works for 2 ms. `delay` is
        // how long the gateway, the endpoint, and the command each take, and
        // `sleep` is added to the harness's second piece of work.
        let run = |delay: u64, sleep: u64| {
            let gateway = (4, 4 + delay);
            let endpoint = (gateway.1 + 3 + sleep, gateway.1 + 3 + sleep + delay + delay);
            // The command runs inside the endpoint's call.
            let command = (endpoint.0, endpoint.0 + delay);
            let end = endpoint.1 + 2;
            let waits = [
                wait(WaitedOn::Gateway, gateway.0, gateway.1),
                wait(WaitedOn::Endpoint, endpoint.0, endpoint.1),
                wait(WaitedOn::Runsc, command.0, command.1),
            ];
            time((0, end), &waits).1
        };
        assert_eq!(run(0, 0), 9);
        assert_eq!(run(50, 0), 9);
        assert_eq!(run(700, 0), 9);
        // A harness built to sleep for 5 ms in a step is reported 5 ms
        // slower, with any delay.
        assert_eq!(run(0, 5), 14);
        assert_eq!(run(50, 5), 14);
    }

    #[test]
    fn the_wrapper_records_each_command_it_ran() {
        let directory = TempDir::new("clock").unwrap();
        let record = directory.path().join("runsc.jsonl");
        let before = now();
        let shell = Path::new("/bin/sh");
        let ran =
            |script: &str| wrap(shell, &["-c".to_owned(), script.to_owned()], &record).unwrap();
        assert_eq!(ran("exit 0"), Some(0));
        assert_eq!(ran("exit 3"), Some(3));
        let after = now();

        let records = read_runsc_records(&std::fs::read_to_string(&record).unwrap()).unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[1].status, Some(3));
        assert_eq!(records[1].arguments, ["-c", "exit 3"]);
        let waits: Vec<Wait> = records.iter().filter_map(RunscRecord::wait).collect();
        assert_eq!(waits.len(), 2);
        for wait in &waits {
            assert_eq!(wait.on, WaitedOn::Runsc);
            assert!(wait.from <= wait.to.unwrap());
        }
        // The time of day and the monotonic clock are two clocks, so the
        // wrapper's times are compared with the kit's own within a margin.
        let margin = Duration::from_secs(5);
        assert!(waits[0].from + margin >= before);
        assert!(waits[1].to.unwrap() <= after + margin);
        assert!(waits[0].to.unwrap() <= waits[1].from + margin);
    }

    #[test]
    fn a_line_that_is_no_record_is_refused() {
        assert_eq!(read_runsc_records("\n\n").unwrap(), []);
        let error = read_runsc_records("{\"started\":\"1\"}\n").unwrap_err();
        assert!(error.starts_with("line 1 is no record"), "{error}");
        let record = RunscRecord {
            started: "soon".into(),
            exited: "2".into(),
            status: None,
            arguments: Vec::new(),
        };
        assert_eq!(record.wait(), None);
    }
}
