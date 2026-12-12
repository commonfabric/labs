//! Derives browser editor bindings from the CLI's verified executable and lock.

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::decode_executable;
use commonfabric_core_verify::verify_plan;
use std::fs;

#[path = "local-editors.rs"]
mod editors;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let plan = decode_executable(&fs::read("root.plan")?)?;
    let verified = verify_plan(&plan).map_err(|e| format!("{e:?}"))?;
    let lock = PlanLock::parse(&fs::read_to_string("root.lock")?).map_err(|e| format!("{e:?}"))?;
    let local = editors::local_editors(&verified, &lock);
    println!(
        "{}",
        serde_json::json!({ "hash": verified.hash().0, "localEditors": local })
    );
    Ok(())
}
