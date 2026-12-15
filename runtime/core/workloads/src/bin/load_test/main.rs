//! Measures signed row sessions against an isolated, prepopulated deployment.
#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
mod fixture;
#[cfg(not(target_arch = "wasm32"))]
mod run;
#[cfg(not(target_arch = "wasm32"))]
mod stats;
#[cfg(not(target_arch = "wasm32"))]
mod wire;

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> commonfabric_core_client::Result<()> {
    const USAGE: &str = "Usage: load_test seed NEW_DIR note|room|counter USERS SPACES
       load_test run FIXTURE.json WS_URL EVENTS SECONDS BURST";
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [cmd, root, pattern, users, spaces] if cmd == "seed" => {
            fixture::seed(root.as_ref(), pattern, users.parse()?, spaces.parse()?)
        }
        [cmd, path, url, events, seconds, burst] if cmd == "run" => {
            let load = run::Load::parse(events, seconds, burst)?;
            tokio::runtime::Runtime::new()?.block_on(run::run(path.as_ref(), url, load))
        }
        _ => Err(USAGE.into()),
    }
}
