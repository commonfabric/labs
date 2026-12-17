//! Runs compiled-row spaces with operator-configured public assets.

#![deny(unsafe_code)]

/// Limits per-thread arena retention before any runtime workers start.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[allow(unsafe_code)]
fn configure_allocator() {
    use commonfabric_core_store::allocator as libc;
    if std::env::var_os("MALLOC_ARENA_MAX").is_none() {
        // SAFETY: glibc receives a supported option and a positive arena count
        // while the process is still single-threaded.
        unsafe {
            libc::mallopt(libc::M_ARENA_MAX, 2);
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use commonfabric_core_server::{
        HostResult,
        compile::CompileMode,
        launch::{self, Options},
    };
    use std::{env, path::PathBuf};

    const USAGE: &str = "Usage: commonfabric-row-server [--compile-mode isolated|in-process] [--dev-origin ORIGIN]... CONFIG.json";

    pub async fn run() -> HostResult<()> {
        let mut args = env::args_os().skip(1);
        let mut config = None;
        let mut compile_mode = None;

        let mut dev_origins = Vec::new();
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--help" | "-h") => {
                    println!("{USAGE}");
                    return Ok(());
                }
                Some("--compile-mode") if compile_mode.is_none() => {
                    compile_mode = Some(match args.next().as_deref().and_then(|v| v.to_str()) {
                        Some("isolated") => CompileMode::Isolated,
                        Some("in-process") => CompileMode::InProcess,
                        _ => return Err(USAGE.into()),
                    });
                }
                Some("--dev-origin") => {
                    let origin = args
                        .next()
                        .and_then(|arg| arg.into_string().ok())
                        .filter(|arg| !arg.starts_with('-'))
                        .ok_or("--dev-origin requires an HTTP or HTTPS origin")?;
                    dev_origins.push(origin);
                }
                Some(flag) if flag.starts_with('-') => return Err(USAGE.into()),
                _ if config.is_none() => config = Some(PathBuf::from(arg)),
                _ => return Err(USAGE.into()),
            }
        }
        let path = config.ok_or(USAGE)?;
        launch::serve(
            path,
            Options {
                compile_mode,
                dev_origins,
                ..Default::default()
            },
            None,
        )
        .await
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> commonfabric_core_server::HostResult<()> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    configure_allocator();
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(native::run())
}
