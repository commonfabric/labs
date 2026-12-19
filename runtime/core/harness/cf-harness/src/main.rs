//! The `cf-harness` binary. `harness_binary::commands` reads its command
//! line.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    harness_binary::commands::main(std::env::args_os().skip(1))
}

#[cfg(target_arch = "wasm32")]
fn main() {}
