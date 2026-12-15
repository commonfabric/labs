//! Builds a source-free root and the expected results of saving its source.
//! Only the browser's SavePattern request writes the bundle into the store.

use std::{fs, io};

use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_ir::{
    bundle::SourceManifest,
    plan::{InputKind, decode_plan},
};
use serde_json::json;

fn main() {
    let (entry, modules) = serde_json::from_reader(io::stdin()).unwrap();
    let request = CompileRequest {
        entry,
        modules,
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    };
    let CompileResponse::Analyzed {
        executable: Some(output),
        ..
    } = compile_in_process(&request)
    else {
        panic!("Expected a pattern executable");
    };
    let lock = output.updated_lock.to_json().unwrap();
    let manifest =
        SourceManifest::from_files(&request.entry, &request.modules, Some(lock.as_bytes()))
            .unwrap();
    let full = decode_plan(&[output.plan_bytes.as_slice(), &output.debug_frame].concat()).unwrap();
    let plan = full.executable;
    fs::write("instance.plan", output.plan_bytes).unwrap();

    // Bind the single state field using the native compiler's IDs.
    let (&relation, row) = plan.relations.first_key_value().unwrap();
    let (&field, _) = row.fields.first_key_value().unwrap();
    let (&input, _) = plan
        .inputs
        .iter()
        .find(|(_, def)| matches!(def.kind, InputKind::Value))
        .unwrap();
    println!(
        "{}",
        json!({
            "planHash": output.plan_hash,
            "bundleHash": manifest.hash().unwrap().0,
            "lock": lock,
            "debug": output.debug_frame,
            "compilerVersion": full.debug.unwrap().compiler_version,
            "export": output.root.strip_prefix("entry#").unwrap(),
            "bootstrap": {
                "inputs": [[input.0, relation.0, field.0]],
                "rows": [{"relation": relation.0, "fields": {(field.0.to_string()): "Title"}}]
            }
        })
    );
}
