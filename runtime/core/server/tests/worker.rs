//! Run the signed stock fixture on the engine side of the process boundary.
//! The paired worker targets build cf-harness and exercise it over the wire.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "../../harness/cf-harness/tests/worker/command.rs"]
mod command;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[path = "support/press.rs"]
mod press;
#[path = "../../harness/cf-harness/tests/worker/requests.rs"]
mod requests;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;
#[path = "../../harness/cf-harness/tests/worker/stock.rs"]
mod stock;
#[path = "../../harness/cf-harness/tests/support/mod.rs"]
mod support;
