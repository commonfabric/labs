//! Every scenario of the kit's first tier against the binary (HTEST-14).

#![cfg(not(target_arch = "wasm32"))]

use harness_kit::{
    binary::Binary,
    cli::run_all,
    scenario::{Loaded, Tier, load_all, scenarios_directory},
};

#[test]
fn htest_14_each_scenario_of_the_first_tier_passes_or_needs_a_provider_the_binary_has_not_got() {
    let binary = Binary::new(env!("CARGO_BIN_EXE_cf-harness"));
    let all = load_all(&scenarios_directory()).unwrap();
    let first: Vec<&Loaded> = all
        .iter()
        .filter(|loaded| loaded.scenario.tier == Tier::First)
        .collect();

    let summary = run_all(&first, &binary);

    assert_eq!(summary.failed, Vec::new());
    assert!(!summary.passed.is_empty());
    for (name, why) in summary.unsupported {
        assert!(why.starts_with("the built-in provider `"), "{name}: {why}");
    }
}
