//! The kit's command line.

#![forbid(unsafe_code)]

#[cfg(unix)]
mod floors;
#[cfg(unix)]
#[path = "../../cf-harness/tests/support/mod.rs"]
mod support;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(unix)]
    if arguments.first().is_some_and(|arg| arg == "floors") {
        return floors::run();
    }
    std::process::exit(harness_kit::cli::main(&arguments));
}

#[cfg(target_arch = "wasm32")]
fn main() {}
