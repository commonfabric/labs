//! Admits CLI artifacts in dependency order and extracts browser metadata.

use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::InstalledPlan;
use serde_json::json;
use std::{fs, io};

#[path = "local-editors.rs"]
mod editors;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let lock = PlanLock::parse(&fs::read_to_string("root.lock")?).map_err(|e| format!("{e:?}"))?;
    let artifacts: Vec<(String, [u8; 32])> = serde_json::from_reader(io::stdin())?;
    let mut installed = Vec::new();
    let mut metadata = Vec::new();
    for (index, (root, hash)) in artifacts.iter().enumerate() {
        let root_plan = index + 1 == artifacts.len();
        let file = if root_plan {
            "root.plan".to_owned()
        } else {
            format!("link-{index}.plan")
        };
        let imports = installed.iter().collect::<Vec<_>>();
        let executable =
            InstalledPlan::install_with_imports(&fs::read(file)?, PlanHash(*hash), &imports)
                .map_err(|e| format!("{root}: {e:?}"))?;
        let verified = executable.verified();
        let plan = verified.executable();
        let view = lock.views.active.get(&format!("{root}.[UI]"));
        if root_plan && view.is_none() {
            return Err("Missing root UI view".into());
        }
        if let Some(&id) = view
            && plan
                .views
                .get(&ViewId(id))
                .and_then(|v| v.template)
                .is_none()
        {
            return Err(format!("Missing UI template for {root}").into());
        }
        let mut links = vec![];
        for (id, child) in &plan.sub_plans {
            if let SubPlanTarget::Plan { hash } = child.target {
                links.push((id.0, hash.0));
            }
        }
        let mut inputs = vec![];
        let mut wishes = vec![];
        let mut collections = vec![];
        for (name, &id) in &lock.relations.active {
            let Some(relation) = plan.relations.get(&RelationId(id)) else {
                continue;
            };
            let Some(prefix) = name.strip_suffix(&format!("/{:?}", relation.scope)) else {
                continue;
            };
            for (column, &field) in &lock.fields[&id].active {
                if !relation.fields.contains_key(&FieldId(field)) {
                    continue;
                }
                // A member collection has no singleton or writable alias.
                if let Some(&input) = lock.exports.active.get(&format!("input:{prefix}.{column}"))
                    && let Some(def) = plan.inputs.get(&InputId(input))
                    && let TypeDef::Reference {
                        kind: RefKind::Members { interface },
                    } = plan.types[def.ty.0 as usize]
                {
                    let contract = plan
                        .interface
                        .requires
                        .get(&interface)
                        .or_else(|| plan.interface.provides.get(&interface))
                        .ok_or("Missing member interface")?;
                    let order = contract
                        .outputs
                        .keys()
                        .next()
                        .ok_or("Missing collection order")?;
                    collections.push((input, order.0));
                    continue;
                }
                for kind in ["input", "state"] {
                    if let Some(&input) = lock
                        .exports
                        .active
                        .get(&format!("{kind}:{prefix}.{column}"))
                        && plan.inputs.contains_key(&InputId(input))
                    {
                        if plan.inputs[&InputId(input)].wish.is_some() {
                            wishes.push((id, field));
                        }
                        inputs.push((input, id, field));
                    }
                }
            }
        }
        metadata.push(json!({
            "rootViewId": view,
            "links": links,
            "inputs": inputs,
            "wishes": wishes,
            "collections": collections,
            "localEditors": editors::local_editors(&verified, &lock)
        }));
        installed.push(executable);
    }
    let path = std::path::PathBuf::from(std::env::args_os().nth(1).ok_or("Missing entry")?);
    let root = path.parent().ok_or("Missing parent")?.canonicalize()?;
    let entry = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("Invalid entry")?;
    let modules = commonfabric_core_compiler::collect_modules(entry, |name| {
        let file = root.join(name);
        if !file.is_file() {
            return Ok(None);
        }
        let file = file.canonicalize()?;
        if !file.starts_with(&root) {
            return Err(io::Error::other("Outside source directory"));
        }
        fs::read_to_string(file).map(Some)
    })
    .map_err(|d| format!("{d:?}"))?;
    println!(
        "{}",
        json!({"metadata":metadata,"source":{"entry":entry,"modules":modules}})
    );
    Ok(())
}
