//! Endorsements for explicitly selected plans on disposable test deployments.

use commonfabric_core_ir::plan::{
    EventArgument, EventBindingTarget, ExecutablePlan, executable_hash, template_hash,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Binds each fixture endorsement to the executable, template and event node.
pub fn reviewed_actions(plan: &ExecutablePlan) -> Vec<Value> {
    let mut actions = Vec::new();
    if plan.interface.reviewed_writers.is_empty() {
        return actions;
    }
    let digest = hex(&executable_hash(plan).unwrap().0);
    for template in plan.templates.values() {
        // The compiler numbers reviewed bindings consecutively within a template.
        for node in 0.. {
            let Some(event) = template.reviewed(node) else {
                break;
            };
            let EventBindingTarget::Reviewed { handler, .. } = event.target else {
                unreachable!()
            };
            let mut inputs = BTreeMap::new();
            for (field, argument) in &event.arguments {
                if let EventArgument::Payload { name } = argument {
                    inputs.insert(field.0, String::from_utf16(&name.to_utf16()).unwrap());
                }
            }
            actions.push(json!({
                "plan": digest,
                "kind": "template",
                "verb": handler.0,
                "template": hex(&template_hash(template).unwrap()),
                "action": node.to_string(),
                "purpose": "Test a reviewed template binding",
                "inputs": inputs,
            }));
        }
    }
    actions
}
