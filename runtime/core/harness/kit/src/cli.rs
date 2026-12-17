//! The kit's command line. `README.md` describes each command.

use std::{
    os::unix::process::ExitStatusExt,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::{
    binary::Binary,
    clock, coverage,
    driver::Driver,
    run::{Verdict, run},
    scenario::{Loaded, Tier, load_all, scenarios_directory},
    sweep::{self, Pace},
    today::Today,
};

const USAGE: &str = "\
usage:
  harness-kit list
      Lists each scenario with its tier and whether today's harness has the
      behavior.
  harness-kit run --today [NAME...]
      Runs the scenarios marked as kept against today's harness.
  harness-kit run --binary PATH [--fault FAULT] [NAME...]
      Runs the scenarios against the harness binary at PATH. `--fault` names
      a defect of a binary built with the feature `faults`.
  harness-kit sweep --binary PATH [--delay MS] [--pause MS] [NAME...]
      Runs each scenario with no interruption, and then once for each event
      its store held, with the harness ended after that event and started
      again, and compares what each run produced. `--delay` holds every reply
      of the kit's servers, and `--pause` waits before each action of a
      scenario, so that either can be made the later one.
  harness-kit wrap-runsc RECORD COMMAND [ARGUMENT...]
      Runs COMMAND and appends to RECORD one line with the times it started
      and exited.
  harness-kit floors [--samples N] [--quick]
      Measures the harness against the kit controls.
  harness-kit coverage
      Checks that each clause and requirement has a scenario, a stated other
      check, or an entry in the owed list.

A run takes the scenarios of the first tier. `--tier N` takes those of
another.";

/// The outcome of running some scenarios against one harness.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// The scenarios that passed.
    pub passed: Vec<String>,
    /// The scenarios that failed, each with what did not hold.
    pub failed: Vec<(String, Vec<String>)>,
    /// The scenarios the harness cannot be given, each with why.
    pub unsupported: Vec<(String, String)>,
}

/// Runs each of `scenarios` against the harness of `driver`, and writes one
/// line for each to the standard output.
pub fn run_all(scenarios: &[&Loaded], driver: &dyn Driver) -> Summary {
    all_with(scenarios, driver, run)
}

/// Sweeps each of `scenarios` against the harness of `driver` (HTEST-15),
/// and writes one line for each to the standard output.
pub fn sweep_all(scenarios: &[&Loaded], driver: &dyn Driver) -> Summary {
    sweep_all_at(scenarios, driver, Pace::default())
}

/// Sweeps each of `scenarios` as [`sweep_all`] does, at `pace`.
pub fn sweep_all_at(scenarios: &[&Loaded], driver: &dyn Driver, pace: Pace) -> Summary {
    all_with(scenarios, driver, |loaded, driver| {
        sweep::verdict(loaded, driver, pace)
    })
}

fn all_with(
    scenarios: &[&Loaded],
    driver: &dyn Driver,
    verdict: impl Fn(&Loaded, &dyn Driver) -> Verdict,
) -> Summary {
    let mut summary = Summary::default();
    for loaded in scenarios {
        let name = loaded.scenario.name.clone();
        match verdict(loaded, driver) {
            Verdict::Passed => {
                println!("passed       {name}");
                summary.passed.push(name);
            }
            Verdict::Failed(failures) => {
                println!("FAILED       {name}");
                for failure in &failures {
                    println!("    {failure}");
                }
                summary.failed.push((name, failures));
            }
            Verdict::Unsupported(why) => {
                println!("unsupported  {name}: {why}");
                summary.unsupported.push((name, why));
            }
        }
    }
    println!(
        "{}: {} passed, {} failed, {} unsupported",
        driver.name(),
        summary.passed.len(),
        summary.failed.len(),
        summary.unsupported.len()
    );
    summary
}

/// The harness a `run` command names.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Harness {
    Today,
    Binary(PathBuf),
}

/// The options of a `run` command.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RunOptions {
    harness: Harness,
    tier: u8,
    names: Vec<String>,
    faults: Vec<String>,
    pace: Pace,
}

fn run_options(arguments: &[String]) -> Result<RunOptions, String> {
    let mut harness: Option<Harness> = None;
    let mut tier = 1;
    let mut names = Vec::new();
    let mut faults = Vec::new();
    let mut pace = Pace::default();
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let named = match argument.as_str() {
            "--today" => Harness::Today,
            "--binary" => {
                let path = rest.next().ok_or("`--binary` takes a path")?;
                Harness::Binary(PathBuf::from(path))
            }
            "--fault" => {
                faults.push(rest.next().ok_or("`--fault` takes a name")?.to_owned());
                continue;
            }
            "--delay" | "--pause" => {
                let time = rest
                    .next()
                    .and_then(|time| time.parse().ok())
                    .map(Duration::from_millis)
                    .ok_or_else(|| format!("`{argument}` takes a number of milliseconds"))?;
                if argument == "--delay" {
                    pace.delay = time;
                } else {
                    pace.pause = time;
                }
                continue;
            }
            "--tier" => {
                tier = rest
                    .next()
                    .and_then(|tier| tier.parse().ok())
                    .filter(|tier| (1..=3).contains(tier))
                    .ok_or("`--tier` takes 1, 2, or 3")?;
                continue;
            }
            name if !name.starts_with('-') => {
                names.push(name.to_owned());
                continue;
            }
            other => return Err(format!("`{other}` is not an option of `run`")),
        };
        if harness.replace(named).is_some() {
            return Err("`run` takes one of `--today` and `--binary PATH`, once".into());
        }
    }
    Ok(RunOptions {
        harness: harness.ok_or("`run` takes `--today` or `--binary PATH`")?,
        tier,
        names,
        faults,
        pace,
    })
}

fn run_command(arguments: &[String], sweeps: bool) -> Result<bool, String> {
    let RunOptions {
        harness,
        tier,
        names,
        faults,
        pace,
    } = run_options(arguments)?;
    if sweeps && harness == Harness::Today {
        // Nothing outside today's harness sees the moment it stores an
        // event, and it has no option that ends it at one.
        return Err("`sweep` takes `--binary PATH`".into());
    }
    if !sweeps && pace != Pace::default() {
        return Err("`--delay` and `--pause` are of `sweep`".into());
    }
    if harness == Harness::Today && !faults.is_empty() {
        return Err("`--fault` is of a harness of `--binary PATH`".into());
    }
    // Against today's harness, a run of a whole tier is of the scenarios
    // marked as kept (T-HTEST-7).
    let kept_only = harness == Harness::Today;
    let driver: Box<dyn Driver> = match harness {
        Harness::Today => Box::new(Today::in_this_checkout()),
        Harness::Binary(path) => Box::new(Binary { path, faults }),
    };
    let all = load_all(&scenarios_directory()).map_err(|error| error.to_string())?;
    for name in &names {
        if !all.iter().any(|loaded| &loaded.scenario.name == name) {
            return Err(format!("no scenario is named `{name}`"));
        }
    }
    let chosen: Vec<&Loaded> = all
        .iter()
        .filter(|loaded| {
            let scenario = &loaded.scenario;
            if names.is_empty() {
                scenario.tier.number() == tier && (!kept_only || scenario.today.kept)
            } else {
                names.contains(&scenario.name)
            }
        })
        .collect();
    let summary = if sweeps {
        sweep_all_at(&chosen, driver.as_ref(), pace)
    } else {
        run_all(&chosen, driver.as_ref())
    };
    Ok(summary.failed.is_empty() && summary.unsupported.is_empty())
}

/// Runs a command as the `runsc` wrapper, and returns its exit code. A
/// command a signal ended has no exit code, and the wrapper returns 128 and
/// the signal's number, as a shell does.
fn wrap_runsc(arguments: &[String]) -> Result<i32, String> {
    let [record, command, arguments @ ..] = arguments else {
        return Err("`wrap-runsc` takes a record file and a command".into());
    };
    let status = clock::wrap(Path::new(command), arguments, Path::new(record))
        .map_err(|error| format!("`{command}` could not be run and recorded: {error}"))?;
    Ok(status
        .code()
        .or_else(|| status.signal().map(|signal| 128 + signal))
        .expect("a command that has exited has an exit code or a signal"))
}

fn list() -> Result<bool, String> {
    let all = load_all(&scenarios_directory()).map_err(|error| error.to_string())?;
    for loaded in &all {
        let scenario = &loaded.scenario;
        let tier = match scenario.tier {
            Tier::First => 1,
            Tier::Second => 2,
            Tier::Third => 3,
        };
        let today = if scenario.today.kept {
            "kept".to_owned()
        } else {
            format!("changed by {}", scenario.today.changed_by.join(", "))
        };
        println!(
            "{}  tier {tier}  {today}\n    {}",
            scenario.name, scenario.title
        );
    }
    let kept = all
        .iter()
        .filter(|loaded| loaded.scenario.today.kept)
        .count();
    println!("{} scenarios, {kept} marked as kept", all.len());
    Ok(true)
}

/// Runs the command line with these arguments, and returns the process's
/// exit code.
pub fn main(arguments: &[String]) -> i32 {
    let result = match arguments.split_first() {
        Some((command, rest)) if command == "wrap-runsc" => {
            return wrap_runsc(rest).unwrap_or_else(|message| {
                eprintln!("{message}");
                2
            });
        }
        Some((command, rest)) if command == "run" => run_command(rest, false),
        Some((command, rest)) if command == "sweep" => run_command(rest, true),
        Some((command, [])) if command == "list" => list(),
        Some((command, [])) if command == "coverage" => coverage::command(),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(true) => 0,
        Ok(false) => 1,
        Err(message) => {
            eprintln!("{message}");
            2
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(arguments: &[&str]) -> Result<RunOptions, String> {
        let arguments: Vec<String> = arguments.iter().map(|text| (*text).to_owned()).collect();
        run_options(&arguments)
    }

    #[test]
    fn a_run_names_one_harness_a_tier_and_scenarios() {
        assert_eq!(
            options(&["--binary", "bin/harness", "--tier", "2", "a-scenario"]),
            Ok(RunOptions {
                harness: Harness::Binary("bin/harness".into()),
                tier: 2,
                names: vec!["a-scenario".into()],
                faults: Vec::new(),
                pace: Pace::default(),
            })
        );
        assert_eq!(options(&["--today"]).unwrap().tier, 1);
    }

    #[test]
    fn a_run_names_the_faults_of_a_harness_binary() {
        let named = options(&["--binary", "bin/harness", "--fault", "a", "--fault", "b"]);
        assert_eq!(named.unwrap().faults, ["a", "b"]);
        assert!(options(&["--binary", "bin/harness", "--fault"]).is_err());
        let today = run_command(&arguments(&["--today", "--fault", "a"]), false);
        assert!(today.unwrap_err().contains("`--fault`"));
    }

    #[test]
    fn a_sweep_names_what_it_slows_down() {
        let named = options(&["--binary", "b", "--delay", "20", "--pause", "30"]).unwrap();
        let (delay, pause) = (Duration::from_millis(20), Duration::from_millis(30));
        assert_eq!(named.pace, Pace { delay, pause });
        assert!(options(&["--binary", "b", "--pause", "soon"]).is_err());
        let run = run_command(&arguments(&["--binary", "b", "--pause", "30"]), false);
        assert!(run.unwrap_err().contains("`--pause`"));
    }

    #[test]
    fn a_run_that_names_two_harnesses_or_none_is_refused() {
        for arguments in [
            &["--today", "--binary", "bin/harness"][..],
            &["--binary", "bin/harness", "--today"],
            &["--today", "--today"],
        ] {
            assert!(options(arguments).unwrap_err().contains("one of"));
        }
        assert!(options(&["a-scenario"]).is_err());
    }

    #[test]
    fn a_tier_that_is_not_one_of_the_three_is_refused() {
        for tier in ["0", "4", "two", "-1"] {
            assert!(options(&["--today", "--tier", tier]).is_err(), "{tier}");
        }
        assert!(options(&["--today", "--tier"]).is_err());
    }

    fn arguments(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| (*text).to_owned()).collect()
    }

    #[test]
    fn a_sweep_is_of_a_harness_binary() {
        assert_eq!(
            run_command(&arguments(&["--today"]), true),
            Err("`sweep` takes `--binary PATH`".into())
        );
    }

    #[cfg(unix)]
    #[test]
    fn the_wrapper_returns_its_commands_exit_code_and_records_the_command() {
        let directory = crate::temp::TempDir::new("wrap").unwrap();
        let record = directory.path().join("runsc.jsonl");
        let record_text = record.to_str().unwrap();
        let code = wrap_runsc(&arguments(&[record_text, "/bin/sh", "-c", "exit 7"])).unwrap();
        assert_eq!(code, 7);
        let records =
            clock::read_runsc_records(&std::fs::read_to_string(&record).unwrap()).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].status, Some(7));
        assert_eq!(records[0].arguments, ["-c", "exit 7"]);
        assert!(wrap_runsc(&arguments(&[record_text])).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn the_wrapper_returns_128_and_the_signal_for_a_command_a_signal_ended() {
        let directory = crate::temp::TempDir::new("wrap").unwrap();
        let record = directory.path().join("runsc.jsonl");
        let record_text = record.to_str().unwrap();
        let code = wrap_runsc(&arguments(&[record_text, "/bin/sh", "-c", "kill -9 $$"])).unwrap();
        assert_eq!(code, 128 + 9);
        let records =
            clock::read_runsc_records(&std::fs::read_to_string(&record).unwrap()).unwrap();
        assert_eq!(records[0].status, None);
    }
}
