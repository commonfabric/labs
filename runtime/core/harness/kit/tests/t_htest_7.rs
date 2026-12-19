//! T-HTEST-7 checks the provenance of the scenario expectations.

#![cfg(not(target_arch = "wasm32"))]

use harness_kit::{
    coverage::{checkout, read_inputs},
    names::{NameTable, TODAY},
    scenario::{load_all, scenarios_directory},
};

#[test]
fn t_htest_7_each_scenario_not_marked_as_kept_names_a_requirement_that_changes_it() {
    let inputs = read_inputs(&checkout()).unwrap();
    let changed: Vec<_> = inputs
        .scenarios
        .iter()
        .filter(|scenario| !scenario.kept)
        .collect();
    assert!(!changed.is_empty());
    for scenario in changed {
        assert!(!scenario.changed_by.is_empty(), "{}", scenario.name);
        for requirement in &scenario.changed_by {
            assert!(
                inputs.requirements.contains(requirement),
                "`{}` names {requirement}, which modules 26 to 28 do not state",
                scenario.name
            );
        }
    }
}

#[test]
fn t_htest_7_retained_scenarios_use_current_tool_names() {
    let all = load_all(&scenarios_directory()).unwrap();
    for loaded in all.iter().filter(|loaded| loaded.scenario.today.kept) {
        let script = serde_json::to_string(&loaded.scenario.gateway).unwrap();
        let expect = serde_json::to_string(&loaded.scenario.expect).unwrap();
        for row in TODAY {
            let quoted = format!("\"{}\"", row.harness);
            assert!(
                !script.contains(&quoted) && !expect.contains(&quoted),
                "`{}` names `{}`; this design names the tool `{}` ({})",
                loaded.scenario.name,
                row.harness,
                NameTable::today().to_design(row.harness),
                row.requirement
            );
        }
    }
}
