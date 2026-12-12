//! Sends one closed bundle through the compiler's bounded subprocess protocol.

use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, SubprocessCompiler};
use commonfabric_core_ir::plan::{IntegrityExpr, atom_kind, decode_plan};
use std::{env, fs, io, time::Duration};

#[path = "local-editors.rs"]
mod editors;

fn main() -> Result<(), String> {
    let compiler = SubprocessCompiler::new(env::args_os().nth(1).ok_or("Missing compiler")?);
    let (entry, modules) = serde_json::from_reader(io::stdin()).map_err(|e| e.to_string())?;
    let request = CompileRequest {
        entry,
        modules,
        lock: None,
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let response = compiler
        .compile_isolated(&request, Duration::from_secs(30), 256 << 20)
        .map_err(|e| format!("Compiler subprocess failed: {e:?}"))?;
    let (name, plan) = match response {
        CompileResponse::Analyzed {
            analysis,
            executable: Some(plan),
            ..
        } => {
            let [name] = analysis[&request.entry].pattern_names.as_slice() else {
                return Err("Expected a single entry pattern".into());
            };
            (name.clone(), plan)
        }
        CompileResponse::Analyzed { .. } => return Err("No executable pattern".into()),
        CompileResponse::Rejected(errors) => {
            for e in errors {
                eprintln!(
                    "{}:{}:{} {}: {}",
                    e.file, e.line, e.column, e.rule, e.message
                );
            }
            return Err("Pattern compilation failed".into());
        }
    };
    // The server binds principal integrity floors from bare atoms. An All
    // with one atom denotes that exact floor. Keep the original executable
    // and debug frame intact and verify any separate server executable.
    let mut full = decode_plan(&plan.with_debug()).map_err(|e| format!("{e:?}"))?;
    let mut changed = false;
    for policy in full.executable.policies.values_mut() {
        if let IntegrityExpr::All { terms } = &policy.integrity
            && let [term @ IntegrityExpr::Atom { atom }] = terms.as_slice()
            && matches!(
                atom.kind,
                atom_kind::REPRESENTS_PRINCIPAL | atom_kind::AUTHORED_BY
            )
        {
            policy.integrity = term.clone();
            changed = true;
        }
    }
    let (file, hash) = if changed {
        let artifact = commonfabric_core_compiler::emit::emit(&full.executable)
            .map_err(|e| format!("{e:?}"))?;
        fs::write("server.plan", artifact.bytes).map_err(|e| e.to_string())?;
        eprintln!("Wrote server.plan with equivalent singleton integrity requirements");
        ("server.plan", artifact.hash.0)
    } else {
        ("instance.plan", plan.plan_hash)
    };
    let verified =
        commonfabric_core_verify::verify_plan(&full.executable).map_err(|e| format!("{e:?}"))?;
    if verified.hash().0 != hash {
        return Err("Executable hash mismatch".into());
    }
    let local = editors::local_editors(&verified, &plan.updated_lock);
    for e in plan.diagnostics {
        eprintln!(
            "{}:{}:{} {}: {}",
            e.file, e.line, e.column, e.rule, e.message
        );
    }
    let lock = plan.updated_lock.to_json().map_err(|e| format!("{e:?}"))?;
    fs::write("instance.plan", &plan.plan_bytes)
        .and_then(|_| fs::write("instance.debug", &plan.debug_frame))
        .and_then(|_| fs::write("instance.lock", lock))
        .map_err(|e| e.to_string())?;
    println!(
        "{}",
        serde_json::json!({ "name": name, "hash": hash, "file": file, "localEditors": local })
    );
    Ok(())
}
