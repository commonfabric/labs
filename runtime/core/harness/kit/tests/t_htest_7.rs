//! T-HTEST-7: each scenario marked as a behavior today's harness has passes
//! against today's harness through the adapter and the table of HTEST-16,
//! and each scenario not so marked names the requirement that changes it.
//!
//! The first test starts today's harness, which needs Deno, so it is
//! ignored in a plain `cargo test` and run with `-- --ignored` where Deno is
//! installed.

#![cfg(not(target_arch = "wasm32"))]

use harness_kit::{
    cli::run_all,
    coverage::{checkout, read_inputs},
    names::{NameTable, TODAY},
    scenario::{Loaded, Tier, load_all, scenarios_directory},
    today::Today,
};

#[test]
#[ignore = "starts today's harness, which needs Deno: run with `-- --ignored`"]
fn t_htest_7_each_scenario_marked_as_kept_passes_against_todays_harness() {
    let today = Today::in_this_checkout();
    assert!(
        today.available(),
        "`{}` cannot be run; set HARNESS_KIT_DENO to a Deno binary",
        today.deno.display()
    );
    let all = load_all(&scenarios_directory()).unwrap();
    let kept: Vec<&Loaded> = all
        .iter()
        .filter(|loaded| loaded.scenario.today.kept && loaded.scenario.tier == Tier::First)
        .collect();
    assert!(!kept.is_empty());
    let summary = run_all(&kept, &today);
    assert_eq!(summary.failed, Vec::new());
    assert_eq!(summary.unsupported, Vec::new());
    assert_eq!(summary.passed.len(), kept.len());
}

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
fn t_htest_7_a_scenario_marked_as_kept_names_no_tool_as_todays_harness_does() {
    // A scenario names tools as this design does (HTEST-16). A name of
    // today's harness in a scenario marked as kept would pass against
    // today's harness and fail against the binary.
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
