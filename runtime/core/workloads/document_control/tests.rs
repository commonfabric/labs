#![cfg(not(target_arch = "wasm32"))]
use commonfabric_core_workloads::{document_control, fabrichat, home, mixed};
#[test]
fn verified_workloads() {
    for plan in [
        fabrichat::plan(),
        fabrichat::message_row(),
        fabrichat::thread_composer(),
        fabrichat::rich_body(),
        home::plan(),
        home::overview(),
        home::shelf(),
        home::directory(),
        mixed::board(),
        mixed::list(),
        mixed::member(10000),
    ] {
        for p in [&plan, &document_control::layout(&plan)] {
            commonfabric_core_verify::verify_plan(p).unwrap();
        }
    }
}
#[allow(dead_code)]
mod harness;
