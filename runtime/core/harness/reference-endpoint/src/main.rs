//! A standalone tool endpoint, its conformance scenarios and the committed
//! schemas for programs that speak the two protocols.

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
mod endpoint;
#[cfg(not(target_arch = "wasm32"))]
mod scenarios;

#[cfg(not(target_arch = "wasm32"))]
use harness_kit::http::Address;

#[cfg(not(target_arch = "wasm32"))]
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[cfg(not(target_arch = "wasm32"))]
fn address(text: &str) -> Result<Address> {
    let path = std::path::Path::new(text.strip_prefix("unix://").unwrap_or(text));
    if path.is_absolute() {
        return Ok(Address::Unix(path.into()));
    }
    let socket: std::net::SocketAddr = text
        .strip_prefix("http://")
        .unwrap_or(text)
        .trim_end_matches('/')
        .parse()?;
    if !socket.ip().is_loopback() {
        return Err("Expected a loopback address.".into());
    }
    Ok(Address::Loopback(socket))
}

#[cfg(not(target_arch = "wasm32"))]
fn run(command: &str, target: &str) -> Result<()> {
    use harness_records::{BUNDLE_FILE, INDEX_FILE};
    if command == "schemas" {
        let directory = std::path::Path::new(target);
        std::fs::create_dir(directory)?;
        std::fs::write(
            directory.join(BUNDLE_FILE),
            include_bytes!("../../records/schemas/harness-records.schema.json"),
        )?;
        std::fs::write(
            directory.join(INDEX_FILE),
            include_bytes!("../../records/schemas/index.json"),
        )?;
        return Ok(());
    }
    let address = address(target)?;
    if command == "check" && matches!(&address, Address::Loopback(socket) if socket.port() == 0) {
        return Err("Expected a nonzero port for check.".into());
    }
    let secret = std::env::var("ENDPOINT_SECRET").unwrap_or_default();
    if secret.is_empty() || !secret.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("Set ENDPOINT_SECRET to a nonempty token of visible ASCII characters.".into());
    }
    match command {
        "serve" => endpoint::serve(address, secret),
        "check" => scenarios::check(address, &secret),
        _ => Err("Unknown command.".into()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    let args: Vec<_> = std::env::args().skip(1).collect();
    // The kit launches a separate harness process for each session and
    // restart. Ship its entry point in the same executable as the driver.
    if (matches!(args.first().map(String::as_str), Some("serve" | "describe"))
        && args.get(1).is_some_and(|arg| arg == "--home"))
        || args.first().map(String::as_str) == Some("audit")
    {
        return harness_binary::commands::main(std::env::args_os().skip(1));
    }
    let [command, target] = args.as_slice() else {
        eprintln!(
            "Usage: harness-reference-endpoint serve|check http://127.0.0.1:PORT|/absolute/socket\n       harness-reference-endpoint schemas NEW_DIRECTORY"
        );
        return ExitCode::from(2);
    };
    match run(command, target) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
