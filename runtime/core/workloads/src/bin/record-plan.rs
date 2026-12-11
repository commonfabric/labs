//! Emits a canonical workload request for a host to record and replay.

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::io::{Write, stdout};

    use commonfabric_core_ir::plan::encode_flow_check;
    use commonfabric_core_workloads::{
        generated_plan, install_frame, sample_flow_check, sample_plan,
    };

    let mut output = stdout().lock();
    match std::env::args().nth(1).as_deref() {
        Some(mode @ ("flows" | "flows-unknown")) => {
            output.write_all(b"CRAB\x01")?;
            output.write_all(&encode_flow_check(&sample_flow_check(
                mode == "flows-unknown",
            ))?)?;
        }
        None => output.write_all(&install_frame(&sample_plan())?)?,
        Some(seed) => output.write_all(&install_frame(&generated_plan(seed.parse()?))?)?,
    };
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
