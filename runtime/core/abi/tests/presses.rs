//! A press in the message format of the browser host.
#![cfg(all(feature = "tooling", not(target_arch = "wasm32")))]

#[path = "../../tests/browser/fixture.rs"]
mod fixture;

use commonfabric_core_abi::{Core, encode_first};
use commonfabric_core_exec::client::{release::*, *};
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::verify_plan;
use fixture::*;

const HEADER: &[u8] = b"CRAB\x01";

fn call(content: &[&[u8]]) -> Vec<u8> {
    [&[HEADER][..], content].concat().concat()
}

/// Presses the button of a page with `plan`, and returns the core and its reply.
fn pressed(plan: &ExecutablePlan) -> (Core, Vec<u8>) {
    let verified = verify_plan(plan).unwrap();
    let first = baseline(plan);
    let release = Release {
        plan: &verified,
        policy: &first.policy,
        session: &first.session,
    };
    let checked = release.first(&first, &[], &[], true).unwrap();
    let mut core = Core::default();
    core.deliver(&encode_first(&checked).unwrap());
    core.tick(&call(&[&1f64.to_le_bytes()]));
    let [none, one] = [0u32, 1].map(u32::to_le_bytes);
    let click: Vec<u8> = "click".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let reply = core.submit(&call(&[
        &2f64.to_le_bytes(),
        // The first instance of the page, and its first event.
        &[0],
        &one,
        &none,
        &5u32.to_le_bytes(),
        &click,
        // No handles and no payload, and nothing that this press waits for.
        &none,
        &none,
        &none,
        &none,
    ]));
    (core, reply)
}

#[test]
fn a_press_tells_why_the_page_did_not_compute_its_result() {
    let mut plan = fixture();
    let (core, reply) = pressed(&plan);
    assert_eq!(
        reply[HEADER.len()],
        0,
        "{}",
        String::from_utf8_lossy(&reply)
    );
    assert_eq!(core.unpredicted(), None);

    scan_template(&mut plan, REL, ROW).prediction = Prediction::ConfirmedOnly;
    let (core, reply) = pressed(&plan);
    assert_eq!(
        reply[HEADER.len()],
        0,
        "{}",
        String::from_utf8_lossy(&reply)
    );
    assert_eq!(core.unpredicted(), Some(Unpredicted::Server));
}
