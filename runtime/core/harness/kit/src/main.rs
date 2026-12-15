//! The kit's command line.

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(harness_kit::cli::main(&arguments));
}

#[cfg(target_arch = "wasm32")]
fn main() {}
