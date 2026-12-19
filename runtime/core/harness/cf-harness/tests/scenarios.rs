//! Every scenario of the kit's first tier against the binary (HTEST-14).

#![cfg(not(target_arch = "wasm32"))]

use harness_kit::{
    binary::Binary,
    cli::run_all,
    scenario::{Loaded, Tier, load_all, scenarios_directory},
};

#[test]
fn htest_14_each_scenario_of_the_first_tier_passes() {
    let binary = Binary::new(env!("CARGO_BIN_EXE_cf-harness"));
    let all = load_all(&scenarios_directory()).unwrap();
    let first: Vec<&Loaded> = all
        .iter()
        .filter(|loaded| loaded.scenario.tier == Tier::First)
        .collect();

    let summary = run_all(&first, &binary);

    assert_eq!(summary.failed, Vec::new());
    assert_eq!(summary.unsupported, Vec::new());
    assert_eq!(summary.passed.len(), first.len());
}
