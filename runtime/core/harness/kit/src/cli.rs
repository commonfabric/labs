//! The kit's command line. `README.md` describes each command.

use std::path::PathBuf;

use crate::{
    binary::Binary,
    coverage,
    driver::Driver,
    run::{Verdict, run},
    scenario::{Loaded, Tier, load_all, scenarios_directory},
    today::Today,
};

const USAGE: &str = "\
usage:
  harness-kit list
      Lists each scenario with its tier and whether today's harness has the
      behavior.
  harness-kit run --today [NAME...]
      Runs the scenarios marked as kept against today's harness.
  harness-kit run --binary PATH [NAME...]
      Runs the scenarios against the harness binary at PATH.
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
    let mut summary = Summary::default();
    for loaded in scenarios {
        let name = loaded.scenario.name.clone();
        match run(loaded, driver) {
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
}

fn run_options(arguments: &[String]) -> Result<RunOptions, String> {
    let mut harness: Option<Harness> = None;
    let mut tier = 1;
    let mut names = Vec::new();
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        let named = match argument.as_str() {
            "--today" => Harness::Today,
            "--binary" => {
                let path = rest.next().ok_or("`--binary` takes a path")?;
                Harness::Binary(PathBuf::from(path))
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
    })
}

fn run_command(arguments: &[String]) -> Result<bool, String> {
    let RunOptions {
        harness,
        tier,
        names,
    } = run_options(arguments)?;
    // Against today's harness, a run of a whole tier is of the scenarios
    // marked as kept (T-HTEST-7).
    let kept_only = harness == Harness::Today;
    let driver: Box<dyn Driver> = match harness {
        Harness::Today => Box::new(Today::in_this_checkout()),
        Harness::Binary(path) => Box::new(Binary { path }),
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
    let summary = run_all(&chosen, driver.as_ref());
    Ok(summary.failed.is_empty() && summary.unsupported.is_empty())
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
        Some((command, rest)) if command == "run" => run_command(rest),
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
            })
        );
        assert_eq!(options(&["--today"]).unwrap().tier, 1);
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
}
