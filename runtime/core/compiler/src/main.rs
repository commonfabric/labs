//! Runs a framed compiler worker or an explicit local file compilation.

#[cfg(not(target_arch = "wasm32"))]
mod cli;

#[cfg(not(target_arch = "wasm32"))]
mod confinement;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), commonfabric_core_compiler::isolated::Failure> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next();
    if first.as_ref().is_some_and(|s| s == "--print-table") {
        println!(
            "{}",
            serde_json::to_string(&commonfabric_core_compiler::table::language())
                .expect("static language table")
        );
        return Ok(());
    }
    if first
        .as_ref()
        .is_some_and(|s| s.as_encoded_bytes().starts_with(b"--"))
    {
        if let Err(error) = cli::run(first.into_iter().chain(args)) {
            eprintln!("commonfabric-compiler: {error}");
            std::process::exit(1);
        }
        return Ok(());
    }
    let limit = first.map_or(256 << 20, |s| {
        s.to_str().and_then(|s| s.parse().ok()).unwrap_or(0)
    });
    worker::run(limit, args.next().is_some_and(|s| s == "--check-types"))
}

#[cfg(not(target_arch = "wasm32"))]
mod worker;

#[cfg(target_arch = "wasm32")]
fn main() {}
