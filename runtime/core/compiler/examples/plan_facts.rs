//! Prints selected facts about compiled executables as a JSON array, for
//! scripts that check compiler output. Arguments are the paths of the plans.

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use commonfabric_core_ir::plan::*;
    use serde_json::{Map, Value, json};

    fn member_views(root: &TemplateNode) -> usize {
        match root {
            TemplateNode::MemberView { .. } => 1,
            TemplateNode::Element { children, .. }
            | TemplateNode::Component { children, .. }
            | TemplateNode::Fragment { children } => children.iter().map(member_views).sum(),
            _ => 0,
        }
    }

    fn member_sends(block: &Block) -> usize {
        block
            .instructions
            .iter()
            .map(|instruction| match &instruction.operation {
                Operation::SendMember { .. } => 1,
                Operation::Block { arm } => member_sends(&arm.body),
                Operation::If { yes, no, .. } => member_sends(&yes.body) + member_sends(&no.body),
                Operation::Loop { body, .. } => member_sends(body),
                Operation::Switch { arms, default, .. } => arms
                    .values()
                    .chain(default.iter().map(Box::as_ref))
                    .map(|arm| member_sends(&arm.body))
                    .sum(),
                _ => 0,
            })
            .sum()
    }

    /// Returns each clause as its alternatives, and each alternative as its
    /// parameters. A parameter other than an integer is null.
    fn clauses(expression: &Confidentiality) -> Value {
        let clauses = expression.clauses.iter().map(|clause| {
            let alternatives = clause.alternatives.iter().map(|atom| {
                let parameters = atom.parameters.iter().map(|parameter| match parameter {
                    AtomParameter::Int { value } => json!(value),
                    _ => Value::Null,
                });
                parameters.collect::<Value>()
            });
            alternatives.collect::<Value>()
        });
        clauses.collect()
    }

    pub fn facts(plan: &ExecutablePlan) -> Value {
        let handlers: Map<_, _> = plan
            .handlers
            .iter()
            .map(|(id, handler)| {
                // Tables iterate by ID, so inputs follow the parameter order.
                let state: Vec<_> = handler.state.values().map(|input| input.0).collect();
                let facts = json!({"bound": handler.bound, "state": state});
                (id.0.to_string(), facts)
            })
            .collect();
        let policies: Map<_, _> = plan
            .policies
            .iter()
            .map(|(id, policy)| {
                let writers = policy.authorized_writers.as_ref().map(clauses);
                (id.0.to_string(), json!({"authorizedWriters": writers}))
            })
            .collect();
        let views: usize = plan.templates.values().map(|t| member_views(&t.root)).sum();
        let sends: usize = plan.functions.iter().map(|f| member_sends(&f.body)).sum();
        let verbs: Vec<_> = plan.interface.verbs.keys().map(|id| id.0).collect();
        json!({
            "handlers": handlers,
            "memberSends": sends,
            "memberViews": views,
            "policies": policies,
            "verbs": verbs,
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use commonfabric_core_ir::plan::decode_executable;

    let mut facts = Vec::new();
    for path in std::env::args_os().skip(1) {
        facts.push(native::facts(&decode_executable(&std::fs::read(path)?)?));
    }
    println!("{}", serde_json::Value::from(facts));
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
