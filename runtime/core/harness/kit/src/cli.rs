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

fn run_command(arguments: &[String]) -> Result<bool, String> {
    let mut driver: Option<Box<dyn Driver>> = None;
    let mut kept_only = false;
    let mut tier = 1;
    let mut names = Vec::new();
    let mut rest = arguments.iter();
    while let Some(argument) = rest.next() {
        match argument.as_str() {
            "--today" => {
                driver = Some(Box::new(Today::in_this_checkout()));
                kept_only = true;
            }
            "--binary" => {
                let path = rest.next().ok_or("`--binary` takes a path")?;
                driver = Some(Box::new(Binary {
                    path: PathBuf::from(path),
                }));
            }
            "--tier" => {
                tier = rest
                    .next()
                    .and_then(|tier| tier.parse().ok())
                    .ok_or("`--tier` takes 1, 2, or 3")?;
            }
            name if !name.starts_with('-') => names.push(name.to_owned()),
            other => return Err(format!("`{other}` is not an option of `run`")),
        }
    }
    let driver = driver.ok_or("`run` takes `--today` or `--binary PATH`")?;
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
