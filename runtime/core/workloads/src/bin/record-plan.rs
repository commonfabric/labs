//! Emits a canonical workload install frame for a host to record and replay.

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Write, stdout};

    use commonfabric_core_workloads::{generated_plan, install_frame, sample_plan};

    let plan = match std::env::args().nth(1) {
        None => sample_plan(),
        Some(seed) => generated_plan(seed.parse()?),
    };
    stdout().lock().write_all(&install_frame(&plan)?)?;
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
