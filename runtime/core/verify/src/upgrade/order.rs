//! Compares what two functions compute, for the order of a bound list.
//!
//! A plan numbers its types, constants, functions and policies by position, so
//! an edit elsewhere in the pattern gives them other numbers. Two functions are
//! compared by what those numbers stand for. Everything else in a function has
//! a permanent number or a position within the function.

use super::*;

#[cfg(test)]
mod tests;

/// What the numbers in a function that only its own plan can read stand for,
/// in the order of their places.
#[derive(Default)]
struct Local {
    types: Vec<TypeId>,
    constants: Vec<ConstantId>,
    functions: Vec<FunctionId>,
    policies: Vec<PolicyId>,
}

/// Moves each local number of `body` to `local` and leaves zero in its place.
fn take(body: &mut Block, local: &mut Local) {
    let mut pending = vec![body];
    while let Some(block) = pending.pop() {
        let Block {
            parameters,
            result,
            instructions,
            exit: _, // Values of the block.
        } = block;
        for ty in parameters.iter_mut().chain(result) {
            local.types.push(std::mem::replace(ty, TypeId(0)));
        }
        for Instruction { result, operation } in instructions {
            for ty in result.iter_mut() {
                local.types.push(std::mem::replace(ty, TypeId(0)));
            }
            match operation {
                Operation::Constant { constant }
                | Operation::Library {
                    regex: Some(constant),
                    ..
                } => local
                    .constants
                    .push(std::mem::replace(constant, ConstantId(0))),
                Operation::Call { function, .. }
                | Operation::ArraySort {
                    compare: function, ..
                } => local
                    .functions
                    .push(std::mem::replace(function, FunctionId(0))),
                Operation::LabelMeets { requirement, .. } => local
                    .policies
                    .push(std::mem::replace(requirement, PolicyId(0))),
                Operation::Block { arm } => pending.push(&mut arm.body),
                Operation::If { yes, no, .. } => pending.extend([&mut yes.body, &mut no.body]),
                Operation::Loop { body, .. } => pending.push(body),
                Operation::Switch { arms, default, .. } => {
                    let arms = arms.values_mut().chain(default.as_deref_mut());
                    pending.extend(arms.map(|arm| &mut arm.body));
                }
                _ => {}
            }
        }
    }
}

/// Reports whether two functions compute the same.
pub(super) fn same_function(
    old: &PlanSchema<'_>,
    from: FunctionId,
    new: &PlanSchema<'_>,
    to: FunctionId,
) -> bool {
    let mut seen = BTreeSet::new();
    let mut pending = vec![(from, to)];
    while let Some((from, to)) = pending.pop() {
        // A function that calls itself is the same if nothing else differs.
        if !seen.insert((from, to)) {
            continue;
        }
        let part = |plan: &ExecutablePlan, id: FunctionId| {
            let mut function = plan.functions.get(id.0 as usize)?.clone();
            let mut local = Local::default();
            take(&mut function.body, &mut local);
            local.types.append(&mut function.locals);
            // The verifier derives both from the body.
            function.signature = TypeId(0);
            function.calls = PlanKeys::new();
            let label = std::mem::replace(&mut function.result_label, LabelExpr::Dynamic);
            Some((function, local, label))
        };
        let (Some((a, x, label)), Some((b, y, other))) = (part(old, from), part(new, to)) else {
            return false;
        };
        // Equal bodies have their local numbers at the same places, and so as
        // many of each kind. The number of variables is part of `locals`.
        if a != b || x.types.len() != y.types.len() || !same_label(old, &label, new, &other) {
            return false;
        }
        let types = x.types.iter().zip(&y.types);
        let constants = x.constants.iter().zip(&y.constants);
        let policies = x.policies.iter().zip(&y.policies);
        if !types.into_iter().all(|(&x, &y)| same_type(old, x, new, y))
            || !constants
                .into_iter()
                .all(|(&x, &y)| same_constant(old, x, new, y))
            || !policies
                .into_iter()
                .all(|(x, y)| old.policies.get(x) == new.policies.get(y))
        {
            return false;
        }
        pending.extend(x.functions.into_iter().zip(y.functions));
    }
    true
}

// Fields that a function does not read can be added to a row or change. A read
// names its field and has a type of its own.
fn same_type(old: &PlanSchema<'_>, x: TypeId, new: &PlanSchema<'_>, y: TypeId) -> bool {
    let row = |plan: &ExecutablePlan, id: TypeId| match plan.types.get(id.0 as usize) {
        Some(TypeDef::Row { .. }) => Some(false),
        Some(TypeDef::Reference {
            kind: RefKind::RowRef { .. },
        }) => Some(true),
        _ => None,
    };
    match (row(old, x), row(new, y)) {
        (Some(x), Some(y)) => x == y,
        (None, None) => old.accepts_export(x, new, y) && new.accepts_export(y, old, x),
        _ => false,
    }
}

fn same_constant(old: &PlanSchema<'_>, x: ConstantId, new: &PlanSchema<'_>, y: ConstantId) -> bool {
    let (Some(a), Some(b)) = (
        old.constants.get(x.0 as usize),
        new.constants.get(y.0 as usize),
    ) else {
        return false;
    };
    match (a, b) {
        (Constant::Value { ty: x, value: v }, Constant::Value { ty: y, value: w }) => {
            v == w && same_type(old, *x, new, *y)
        }
        (Constant::Json { ty: x, shape: v }, Constant::Json { ty: y, shape: w }) => {
            v == w && same_type(old, *x, new, *y)
        }
        _ => a == b,
    }
}
