//! The coverage script (HTEST-11).
//!
//! It reads the clauses of the agent harness specifications, the
//! requirements of modules 26 to 28, the coverage table of module 29, and
//! the kit's scenarios, and fails when a clause or a requirement has none
//! of: a scenario that lists it, a stated other check, and an entry in the
//! owed list.
//!
//! The owed list, `owed.json`, names each clause and requirement for which
//! a work package of the harness lane still owes a scenario, with that
//! package. An entry can stand beside scenarios that check part of what it
//! names. The package that owes the scenario removes the entry when its
//! scenarios check the rest, and the gate of module 29 requires the list to
//! be empty at the cutover. A check in `other-checks.json` alongside a scenario
//! or an owed entry states which part it checks. The owed entry names the
//! rest and the report counts the identifier as owed.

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
    /// A part of it that the kit cannot state yet, with what the kit or the
    /// records crate lacks for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rest: Option<String>,
}

/// One stated other check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OtherCheck {
    /// The clause or requirement.
    pub id: String,
    /// The part it checks, where scenarios or an owed entry cover the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<String>,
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

/// What the script found. Each clause and requirement is counted once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Each thing that fails the script, as a sentence.
    pub failures: Vec<String>,
    /// How many a scenario lists and the owed list does not name.
    pub listed: usize,
    /// How many a scenario lists and the owed list names, by the work
    /// package that owes the rest.
    pub listed_and_owed: BTreeMap<String, usize>,
    /// How many the owed list names and no scenario lists, by work package.
    pub owed_only: BTreeMap<String, usize>,
    /// How many a scenario lists and a stated other check is for the rest of.
    /// They are among `listed`.
    pub listed_with_other: usize,
    /// How many have a stated other check alone.
    pub other: usize,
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
    deviations(&read(&modules.join("conformance-statement.md"))?)?;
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

/// AH-CFC-15 requires a named owner and a way to retire each deviation.
fn deviations(statement: &str) -> Result<(), String> {
    let section = statement
        .split_once("## Deviations and retirement")
        .ok_or("AH-CFC-15: missing deviations table")?
        .1;
    let mut rows = section
        .lines()
        .take_while(|line| !line.starts_with("## "))
        .filter(|line| line.starts_with('|'));
    let cells = |line: &str| {
        line.trim_matches('|')
            .split('|')
            .map(|c| c.trim().to_owned())
            .collect::<Vec<_>>()
    };
    if rows
        .next()
        .map(cells)
        .is_none_or(|header| header != ["Deviation", "Owner", "Retirement condition"])
    {
        return Err("AH-CFC-15: missing owner or retirement column".into());
    }
    if rows.next().map(cells).is_none_or(|fields| {
        fields.len() != 3
            || fields
                .iter()
                .any(|f| f.len() < 3 || !f.bytes().all(|b| b == b'-'))
    }) {
        return Err("AH-CFC-15: missing table separator".into());
    }
    let mut count = 0;
    for row in rows {
        let fields = cells(row);
        if fields.len() != 3
            || fields
                .iter()
                .any(|cell| cell.is_empty() || matches!(cell.as_str(), "—" | "-" | "TBD"))
        {
            return Err(format!("AH-CFC-15: incomplete deviation in {row}"));
        }
        count += 1;
    }
    if count == 0 {
        return Err("AH-CFC-15: empty table".into());
    }
    Ok(())
}

fn is_package(text: &str) -> bool {
    text.strip_prefix("H.").is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// The number of the work package `H.N`, for the order of a report. A text
/// that names no work package has failed the check, and is ordered first.
fn package_number(text: &str) -> u32 {
    text.strip_prefix("H.")
        .and_then(|number| number.parse().ok())
        .unwrap_or(0)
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
        let part = entry.part.as_deref().map(str::trim);
        if let Some(remaining) = owed.get(&entry.id) {
            if part.is_none_or(str::is_empty)
                || remaining
                    .rest
                    .as_deref()
                    .is_none_or(|s| s.trim().is_empty())
            {
                failures.push(format!(
                    "{} needs both the part checked and the rest owed",
                    entry.id
                ));
            }
            continue;
        }
        match (listed.contains(&entry.id), part) {
            (true, None | Some("")) => failures.push(format!(
                "a scenario lists {}, and its other check does not say which part it checks",
                entry.id
            )),
            (false, Some(_)) => failures.push(format!(
                "the other check for {} is of a part, and no scenario lists the rest",
                entry.id
            )),
            _ => {}
        }
    }

    let mut report = Report::default();
    for id in &known {
        match (listed.contains(id), owed.get(id)) {
            (true, None) => {
                report.listed += 1;
                report.listed_with_other += usize::from(other.contains_key(id));
            }
            (true, Some(entry)) => {
                *report
                    .listed_and_owed
                    .entry(entry.package.clone())
                    .or_default() += 1;
            }
            (false, None) if other.contains_key(id) => report.other += 1,
            (false, Some(entry)) => {
                *report.owed_only.entry(entry.package.clone()).or_default() += 1;
            }
            (false, None) => failures.push(format!(
                "{id} has no scenario, no stated other check, and no entry in the owed list"
            )),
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
    let by_package = |counts: &BTreeMap<String, usize>| {
        let mut packages: Vec<(&String, &usize)> = counts.iter().collect();
        packages.sort_by_key(|(package, _)| package_number(package));
        for (package, count) in packages {
            println!("    {package:<5} {count}");
        }
    };
    let total = |counts: &BTreeMap<String, usize>| counts.values().sum::<usize>();
    println!("listed by a scenario and not owed: {}", report.listed);
    println!(
        "    with another check for a part: {}",
        report.listed_with_other
    );
    println!(
        "listed by a scenario and owed:     {}",
        total(&report.listed_and_owed)
    );
    by_package(&report.listed_and_owed);
    println!(
        "owed only:                         {}",
        total(&report.owed_only)
    );
    by_package(&report.owed_only);
    println!("stated other check:                {}", report.other);
    println!("owed entries with a part the kit cannot state yet:");
    for entry in inputs.owed.iter().filter(|entry| entry.rest.is_some()) {
        println!("    {}", entry.id);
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
            rest: None,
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
                part: None,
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
        assert_eq!((report.listed, report.other), (1, 1));
        assert_eq!(report.listed_and_owed, BTreeMap::new());
        assert_eq!(report.owed_only, BTreeMap::from([("H.5".to_owned(), 1)]));
    }

    #[test]
    fn htest_11_an_id_with_none_of_the_three_fails() {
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
    fn htest_11_an_owed_entry_stands_beside_a_scenario_that_checks_a_part() {
        let mut changed = inputs();
        changed.scenarios[0].requirements.push("AGENT-7".into());
        let report = check(&changed);
        assert_eq!(report.failures, Vec::<String>::new());
        assert_eq!(report.listed, 1);
        assert_eq!(
            report.listed_and_owed,
            BTreeMap::from([("H.5".to_owned(), 1)])
        );
        assert_eq!(report.owed_only, BTreeMap::new());
    }

    #[test]
    fn htest_11_an_other_check_beside_a_scenario_says_which_part_it_checks() {
        let mut changed = inputs();
        changed.scenarios[0].requirements.push("AGENT-8".into());
        for part in [None, Some(" ".to_owned())] {
            changed.other[0].part = part;
            let found = failures(&changed);
            assert_eq!(found.len(), 1, "{found:#?}");
            assert!(found[0].contains("does not say which part"));
        }
        changed.other[0].part = Some("A second connection.".into());
        let report = check(&changed);
        assert_eq!(report.failures, Vec::<String>::new());
        assert_eq!((report.listed, report.listed_with_other), (2, 1));
        assert_eq!(report.other, 0);

        // A part of what nothing else checks leaves the rest unchecked.
        changed.scenarios[0].requirements.pop();
        assert!(failures(&changed)[0].contains("no scenario lists the rest"));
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
            part: None,
            id: "AGENT-7".into(),
            check: " ".into(),
            package: "H.3".into(),
        });
        let found = failures(&changed);
        assert_eq!(found.len(), 5, "{found:#?}");
    }

    #[test]
    fn a_package_is_ordered_by_its_number_whatever_its_text() {
        let mut packages = ["H.10", "H", "H.2", "", "é", "H.x"];
        packages.sort_by_key(|package| package_number(package));
        assert_eq!(packages[4..], ["H.2", "H.10"]);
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
    fn partial_checks_keep_the_remaining_work_in_the_owed_counts() {
        let mut changed = inputs();
        changed.other[0].id = "AGENT-7".into();
        changed.requirements.remove("AGENT-8");
        changed.other[0].part = Some("The mediator boundary.".into());
        for listed in [false, true] {
            if listed {
                changed.scenarios[0].requirements.push("AGENT-7".into());
            }
            changed.owed[0].rest = None;
            assert!(!failures(&changed).is_empty());
            changed.owed[0].rest = Some("The sandbox boundary.".into());
            let report = check(&changed);
            assert!(report.failures.is_empty(), "{:?}", report.failures);
            assert_eq!(report.other, 0);
            let counts = if listed {
                report.listed_and_owed
            } else {
                report.owed_only
            };
            assert_eq!(counts["H.5"], 1);
            changed.other[0].part = None;
            assert!(!failures(&changed).is_empty());
            changed.other[0].part = Some("The mediator boundary.".into());
        }
    }

    #[test]
    fn a_deviation_requires_an_owner_and_a_retirement_condition() {
        let table = "## Deviations and retirement\n| Deviation | Owner | Retirement condition |\n|---|---|---|";
        for row in [
            "| Partial check | | Implement it |",
            "| Partial check | Harness | — |",
        ] {
            assert!(deviations(&format!("{table}\n{row}")).is_err());
        }
    }

    #[test]
    fn htest_11_this_checkout_passes() {
        let inputs = read_inputs(&checkout()).unwrap();
        assert_eq!(inputs.clauses.len(), 83);
        assert_eq!(inputs.owed.len(), 1);
        assert_eq!(inputs.owed[0].id, "AGENT-46");
        assert!(inputs.owed[0].rest.as_ref().unwrap().contains("100"));
        for id in ["AGENT-45", "AGENT-46", "AH-CFC-15"] {
            assert!(
                inputs
                    .other
                    .iter()
                    .any(|check| check.id == id && check.package == "H.15"),
                "{id}"
            );
        }
        let statement =
            read(&checkout().join("docs/specs/compiled-row-runtime/conformance-statement.md"))
                .unwrap();
        let table = statement
            .split_once("## Deviations and retirement")
            .unwrap()
            .1;
        let rows: Vec<_> = table
            .lines()
            .filter(|line| line.starts_with('|'))
            .skip(2)
            .collect();
        for pending in ["LABEL-101", "LABEL-102", "IDENT-26", "specs#131"] {
            assert!(rows.iter().any(|row| row.contains(pending)), "{pending}");
        }
        assert_eq!(failures(&inputs), Vec::<String>::new());
    }
}
