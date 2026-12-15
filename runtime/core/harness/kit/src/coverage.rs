//! The coverage script (HTEST-11).
//!
//! It reads the clauses of the agent harness specifications, the
//! requirements of modules 26 to 28, the coverage table of module 29, and
//! the kit's scenarios, and fails when a clause or a requirement has none
//! of: a scenario that lists it, a stated other check, and an entry in the
//! owed list.
//!
//! The owed list, `owed.json`, names for each clause and
//! requirement that has no scenario yet the work package of the harness
//! lane that owes it. An entry whose clause or requirement a scenario now
//! lists fails the script until the entry is removed, so the list only gets
//! shorter. `other-checks.json` states, for a clause or requirement
//! that no scenario can check, the check that does.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::scenario::{Loaded, load_all, scenarios_directory};

/// One entry of the owed list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owed {
    /// The clause or requirement.
    pub id: String,
    /// The work package of the harness lane that owes its scenario, as
    /// `H.5`.
    pub package: String,
    /// The tests of modules 26 to 29 the scenario is a part of.
    pub tests: Vec<String>,
}

/// One stated other check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OtherCheck {
    /// The clause or requirement.
    pub id: String,
    /// The check, as a sentence.
    pub check: String,
    /// The work package of the harness lane that builds the check.
    pub package: String,
}

/// What a scenario contributes to coverage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// The scenario's name.
    pub name: String,
    /// The clauses it lists.
    pub clauses: Vec<String>,
    /// The requirements it lists.
    pub requirements: Vec<String>,
    /// Whether it is marked as a behavior today's harness has.
    pub kept: bool,
    /// For a scenario that is not, the requirements that change it.
    pub changed_by: Vec<String>,
}

impl From<&Loaded> for Listed {
    fn from(loaded: &Loaded) -> Self {
        let scenario = &loaded.scenario;
        Self {
            name: scenario.name.clone(),
            clauses: scenario.checks.clauses.clone(),
            requirements: scenario.checks.requirements.clone(),
            kept: scenario.today.kept,
            changed_by: scenario.today.changed_by.clone(),
        }
    }
}

/// Everything the script reads.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inputs {
    /// The clauses of the agent harness specifications.
    pub clauses: BTreeSet<String>,
    /// The requirements of modules 26 to 28.
    pub requirements: BTreeSet<String>,
    /// The requirements of module 29, which a scenario may list and which
    /// the script does not require a scenario for.
    pub conformance: BTreeSet<String>,
    /// The clauses that have a row in the coverage table of module 29.
    pub table: BTreeSet<String>,
    /// The scenarios.
    pub scenarios: Vec<Listed>,
    /// The owed list.
    pub owed: Vec<Owed>,
    /// The stated other checks.
    pub other: Vec<OtherCheck>,
}

/// What the script found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Each thing that fails the script, as a sentence.
    pub failures: Vec<String>,
    /// How many clauses and requirements a scenario lists.
    pub covered: usize,
    /// How many have a stated other check and no scenario.
    pub other: usize,
    /// How many are owed, by work package.
    pub owed: BTreeMap<String, usize>,
}

/// Each identifier in `text` that starts a statement, written in bold with a
/// full stop, as `**AGENT-7.**`, whose name starts with one of `prefixes`.
fn stated(text: &str, prefixes: &[&str]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for (start, _) in text.match_indices("**") {
        let after = &text[start + 2..];
        let end = after
            .find(|character: char| !(character.is_ascii_alphanumeric() || character == '-'))
            .unwrap_or(after.len());
        let id = &after[..end];
        let numbered = prefixes.iter().any(|prefix| id.starts_with(prefix))
            && id.bytes().any(|byte| byte.is_ascii_digit());
        if numbered && after[end..].starts_with(".**") {
            found.insert(id.to_owned());
        }
    }
    found
}

/// The clauses that start a row of a table, as `| AH-INV-1 | ... |`.
fn table_rows(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|line| line.strip_prefix("| AH-"))
        .filter_map(|rest| rest.split(' ').next())
        .map(|rest| format!("AH-{rest}"))
        .collect()
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    serde_json::from_str(&read(path)?).map_err(|error| format!("{}: {error}", path.display()))
}

/// The root of the checkout this crate is in.
pub fn checkout() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..")
}

/// Reads the script's inputs from the checkout at `root`.
pub fn read_inputs(root: &Path) -> Result<Inputs, String> {
    let specs = root.join("docs/specs");
    let mut inputs = Inputs::default();
    for file in ["01-runtime-contract.md", "02-cfc-integration.md"] {
        let text = read(&specs.join("agent-harness").join(file))?;
        inputs.clauses.extend(stated(&text, &["AH-"]));
    }
    let modules = specs.join("compiled-row-runtime");
    for file in [
        "26-agent-harness.md",
        "27-tool-providers.md",
        "28-harness-runs-and-records.md",
    ] {
        let text = read(&modules.join(file))?;
        inputs
            .requirements
            .extend(stated(&text, &["AGENT-", "TOOL-", "RUN-"]));
    }
    let conformance = read(&modules.join("29-harness-targets-and-conformance.md"))?;
    inputs.conformance = stated(&conformance, &["HTEST-"]);
    inputs.table = table_rows(&conformance);
    let kit = Path::new(env!("CARGO_MANIFEST_DIR"));
    inputs.scenarios = load_all(&scenarios_directory())
        .map_err(|error| error.to_string())?
        .iter()
        .map(Listed::from)
        .collect();
    inputs.owed = read_json(&kit.join("owed.json"))?;
    inputs.other = read_json(&kit.join("other-checks.json"))?;
    Ok(inputs)
}

fn is_package(text: &str) -> bool {
    text.strip_prefix("H.").is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// Checks the inputs.
pub fn check(inputs: &Inputs) -> Report {
    let mut failures = Vec::new();
    let known: BTreeSet<&String> = inputs.clauses.union(&inputs.requirements).collect();

    for clause in inputs.clauses.difference(&inputs.table) {
        failures.push(format!(
            "the coverage table of module 29 has no row for {clause}"
        ));
    }
    for clause in inputs.table.difference(&inputs.clauses) {
        failures.push(format!(
            "the coverage table of module 29 has a row for {clause}, which no specification states"
        ));
    }

    let mut listed: BTreeSet<&String> = BTreeSet::new();
    for scenario in &inputs.scenarios {
        for id in scenario
            .clauses
            .iter()
            .chain(&scenario.requirements)
            .chain(&scenario.changed_by)
        {
            if !known.contains(id) && !inputs.conformance.contains(id) {
                failures.push(format!(
                    "the scenario `{}` lists {id}, which no specification states",
                    scenario.name
                ));
            }
        }
        listed.extend(scenario.clauses.iter().chain(&scenario.requirements));
    }

    let mut owed: BTreeMap<&String, &Owed> = BTreeMap::new();
    for entry in &inputs.owed {
        if owed.insert(&entry.id, entry).is_some() {
            failures.push(format!("the owed list has two entries for {}", entry.id));
        }
        if !known.contains(&entry.id) {
            failures.push(format!(
                "the owed list has an entry for {}, which no specification states",
                entry.id
            ));
        }
        if !is_package(&entry.package) {
            failures.push(format!(
                "the owed entry for {} names `{}`, which is no work package",
                entry.id, entry.package
            ));
        }
        if entry.tests.is_empty() {
            failures.push(format!("the owed entry for {} names no test", entry.id));
        }
        if listed.contains(&entry.id) {
            failures.push(format!(
                "{} is in the owed list and a scenario now lists it: remove the entry",
                entry.id
            ));
        }
    }
    let mut other: BTreeMap<&String, &OtherCheck> = BTreeMap::new();
    for entry in &inputs.other {
        if other.insert(&entry.id, entry).is_some() {
            failures.push(format!("two other checks are stated for {}", entry.id));
        }
        if !known.contains(&entry.id) {
            failures.push(format!(
                "an other check is stated for {}, which no specification states",
                entry.id
            ));
        }
        if entry.check.trim().is_empty() || !is_package(&entry.package) {
            failures.push(format!(
                "the other check for {} states no check or no work package",
                entry.id
            ));
        }
        if owed.contains_key(&entry.id) {
            failures.push(format!(
                "{} has a stated other check and an entry in the owed list",
                entry.id
            ));
        }
    }

    let mut report = Report::default();
    for id in &known {
        if listed.contains(id) {
            report.covered += 1;
        } else if other.contains_key(id) {
            report.other += 1;
        } else if let Some(entry) = owed.get(id) {
            *report.owed.entry(entry.package.clone()).or_default() += 1;
        } else {
            failures.push(format!(
                "{id} has no scenario, no stated other check, and no entry in the owed list"
            ));
        }
    }
    report.failures = failures;
    report
}

/// Runs the script on this checkout and writes its report to the standard
/// output. Returns whether it passed.
pub fn command() -> Result<bool, String> {
    let inputs = read_inputs(&checkout())?;
    let report = check(&inputs);
    let kept = inputs
        .scenarios
        .iter()
        .filter(|scenario| scenario.kept)
        .count();
    println!(
        "{} clauses and {} requirements; {} scenarios, {kept} marked as kept",
        inputs.clauses.len(),
        inputs.requirements.len(),
        inputs.scenarios.len(),
    );
    println!("listed by a scenario: {}", report.covered);
    println!("stated other check:   {}", report.other);
    let owed: usize = report.owed.values().sum();
    println!("owed:                 {owed}");
    let mut packages: Vec<(&String, &usize)> = report.owed.iter().collect();
    packages.sort_by_key(|(package, _)| package[2..].parse::<u32>().unwrap_or(0));
    for (package, count) in packages {
        println!("    {package:<5} {count}");
    }
    println!("scenarios of behavior the design changes (T-HTEST-7):");
    for scenario in inputs.scenarios.iter().filter(|scenario| !scenario.kept) {
        println!("    {}: {}", scenario.name, scenario.changed_by.join(", "));
    }
    for failure in &report.failures {
        println!("FAILED: {failure}");
    }
    if report.failures.is_empty() {
        println!("coverage: passed");
    } else {
        println!("coverage: {} failures", report.failures.len());
    }
    Ok(report.failures.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[&str]) -> BTreeSet<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    fn owed(id: &str) -> Owed {
        Owed {
            id: id.into(),
            package: "H.5".into(),
            tests: vec!["T-AGENT-3".into()],
        }
    }

    /// Inputs in which each of three ids is accounted for in one of the
    /// three ways.
    fn inputs() -> Inputs {
        Inputs {
            clauses: set(&["AH-INV-1"]),
            requirements: set(&["AGENT-7", "AGENT-8"]),
            conformance: set(&["HTEST-12"]),
            table: set(&["AH-INV-1"]),
            scenarios: vec![Listed {
                name: "a-scenario".into(),
                clauses: vec!["AH-INV-1".into()],
                requirements: vec!["HTEST-12".into()],
                kept: true,
                changed_by: Vec::new(),
            }],
            owed: vec![owed("AGENT-7")],
            other: vec![OtherCheck {
                id: "AGENT-8".into(),
                check: "A reading of the source.".into(),
                package: "H.3".into(),
            }],
        }
    }

    fn failures(inputs: &Inputs) -> Vec<String> {
        check(inputs).failures
    }

    #[test]
    fn each_id_with_a_scenario_an_other_check_or_an_owed_entry_passes() {
        let report = check(&inputs());
        assert_eq!(report.failures, Vec::<String>::new());
        assert_eq!((report.covered, report.other), (1, 1));
        assert_eq!(report.owed, BTreeMap::from([("H.5".to_owned(), 1)]));
    }

    #[test]
    fn t_htest_11_an_id_with_none_of_the_three_fails() {
        let mut changed = inputs();
        changed.requirements.insert("AGENT-9".into());
        assert_eq!(
            failures(&changed),
            ["AGENT-9 has no scenario, no stated other check, and no entry in the owed list"]
        );
        let mut changed = inputs();
        changed.owed.clear();
        assert!(failures(&changed)[0].starts_with("AGENT-7 has no scenario"));
    }

    #[test]
    fn t_htest_11_an_owed_entry_a_scenario_now_lists_fails() {
        let mut changed = inputs();
        changed.scenarios[0].requirements.push("AGENT-7".into());
        assert_eq!(
            failures(&changed),
            ["AGENT-7 is in the owed list and a scenario now lists it: remove the entry"]
        );
    }

    #[test]
    fn an_entry_or_a_scenario_that_names_what_no_specification_states_fails() {
        let mut changed = inputs();
        changed.owed.push(owed("AGENT-99"));
        changed.scenarios[0].clauses.push("AH-INV-9".into());
        changed.other[0].id = "TOOL-99".into();
        let found = failures(&changed);
        assert!(found.iter().any(|failure| failure.contains("AGENT-99")));
        assert!(found.iter().any(|failure| failure.contains("AH-INV-9")));
        assert!(found.iter().any(|failure| failure.contains("TOOL-99")));
    }

    #[test]
    fn a_malformed_or_doubled_entry_fails() {
        let mut changed = inputs();
        changed.owed.push(owed("AGENT-7"));
        changed.owed[0].package = "later".into();
        changed.owed[0].tests.clear();
        changed.other.push(OtherCheck {
            id: "AGENT-7".into(),
            check: " ".into(),
            package: "H.3".into(),
        });
        let found = failures(&changed);
        assert_eq!(found.len(), 5, "{found:#?}");
    }

    #[test]
    fn a_clause_the_coverage_table_lacks_fails() {
        let mut changed = inputs();
        changed.table = set(&["AH-INV-2"]);
        assert_eq!(failures(&changed).len(), 2);
    }

    #[test]
    fn statements_and_table_rows_are_read_from_a_specification() {
        let text = "- **AGENT-7.** A session.\n  **AH-CFC-12a.** A child. See **AGENT-8** and\n\
                    - **T-AGENT-3. Before.** A test.\n| AH-INV-1 | AGENT-7 | T-AGENT-3 |\n\
                    | AH-CFC-12a | AGENT-39 | T-AGENT-10 |\n| Clause | Held by |";
        assert_eq!(stated(text, &["AGENT-", "TOOL-"]), set(&["AGENT-7"]));
        assert_eq!(stated(text, &["AH-"]), set(&["AH-CFC-12a"]));
        assert_eq!(table_rows(text), set(&["AH-CFC-12a", "AH-INV-1"]));
    }

    #[test]
    fn t_htest_11_this_checkout_passes() {
        let inputs = read_inputs(&checkout()).unwrap();
        assert_eq!(inputs.clauses.len(), 83);
        assert_eq!(failures(&inputs), Vec::<String>::new());
    }
}
