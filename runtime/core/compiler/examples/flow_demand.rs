//! Measure result claims on compiler artifacts supplied in installation order.
//! Only original bytes enter the import list. Each trial changes one claim in
//! a disposable copy and runs the independent verifier without installation.

#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_ir::plan::*;
#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_verify::{InstalledPlan, VerifiedPlan, verify_plan_with_imports};

#[cfg(not(target_arch = "wasm32"))]
fn join(parameters: impl Iterator<Item = u32>) -> LabelExpr {
    LabelExpr::Join {
        terms: parameters
            .map(|n| LabelExpr::Param {
                parameter: ParameterId(n),
            })
            .collect(),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn classification(plan: &VerifiedPlan, id: FunctionId) -> &'static str {
    if plan.executable().functions[id.0 as usize].result_label == LabelExpr::Dynamic {
        "dynamic"
    } else if plan.static_result(id).is_some() {
        "retained"
    } else {
        "fallback"
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn trial(
    original: &ExecutablePlan,
    imports: &[&InstalledPlan],
    id: FunctionId,
    candidate: LabelExpr,
) -> String {
    let mut copy = original.clone();
    copy.labels.insert(
        LabelTarget::FunctionResult { function: id },
        candidate.clone(),
    );
    copy.functions[id.0 as usize].result_label = candidate;
    match verify_plan_with_imports(&copy, imports) {
        Ok(plan) => classification(&plan, id).into(),
        Err(reason) => format!("rejected ({reason:?})"),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    let mut installed = vec![];
    println!("path\tfunction\tarity\tused\temitted\tdemand\tempty");
    for path in std::env::args().skip(1) {
        let bytes = std::fs::read(&path).expect("read a local .plan file");
        let (_, hash) = decode_hashed_executable(&bytes).expect("decode compiler output");
        let imports = installed.iter().collect::<Vec<_>>();
        let item = InstalledPlan::install_with_imports(&bytes, hash, &imports)
            .expect("verify the original with its imports");
        let verified = item.verified();
        let plan = verified.executable();
        for (i, f) in plan.functions.iter().enumerate() {
            let arity = f.body.parameters.len() as u32;
            if f.kind != FunctionKind::Pure || arity < 2 {
                continue;
            }
            let id = FunctionId(i as u32);
            let used = (0..arity)
                .filter(|&n| verified.reads_parameter(id, ParameterId(n)))
                .collect::<Vec<_>>();
            let emitted = classification(&verified, id);
            // Hold effects and every other label fixed. Forwarding a slot
            // into another block counts as a use, even if that block ignores it.
            let (demand, empty) =
                if f.effects == EffectSummary::default() && f.result_label == join(0..arity) {
                    (
                        trial(plan, &imports, id, join(used.iter().copied())),
                        trial(plan, &imports, id, join(0..0)),
                    )
                } else {
                    ("-".into(), "-".into())
                };
            println!("{path}\t{i}\t{arity}\t{used:?}\t{emitted}\t{demand}\t{empty}");
        }
        installed.push(item);
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {}
