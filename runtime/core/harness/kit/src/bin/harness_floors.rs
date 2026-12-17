//! H.0 controls and harness measurements. Build with
//! `cargo build --locked --release -p harness-binary --bin cf-harness --example harness_meter`
//! then run `cargo run --locked --release -p harness-kit --bin harness_floors`.
//! JSON goes to stdout and the Markdown comparison to stderr.

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
mod floors;
#[cfg(not(target_arch = "wasm32"))]
#[path = "../../../cf-harness/tests/support/mod.rs"]
mod support;

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    floors::run();
}

#[cfg(target_arch = "wasm32")]
fn main() {}
