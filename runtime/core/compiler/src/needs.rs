//! Reports what the bodies of functions read and call, for a count of what the
//! pages of compiled patterns need. A host must not read a function body itself.

use std::collections::BTreeSet;

use commonfabric_core_ir::plan::{ExecutablePlan, FunctionId, Operation, TypeDef};
pub use commonfabric_core_verify::{Needs, member_fields};

/// Reads the bodies of `functions` and of the functions that they call.
pub fn needs(plan: &ExecutablePlan, functions: impl IntoIterator<Item = FunctionId>) -> Needs {
    let mut found = Needs::default();
    let mut pending: Vec<_> = functions.into_iter().collect();
    let mut seen = BTreeSet::new();
    while let Some(id) = pending.pop() {
        if seen.insert(id) {
            let function = &plan.functions[id.0 as usize];
            pending.extend(&function.calls);
            let mut blocks = vec![&function.body];
            while let Some(block) = blocks.pop() {
                let mut types = block.parameters.clone();
                for instruction in &block.instructions {
                    let op = &instruction.operation;
                    op.push_blocks(&mut blocks);
                    // RowGet also extracts fields of a plain event record.
                    if let Operation::RowGet { row, .. } = op {
                        let ty = types[row.0 as usize];
                        found.row |= matches!(plan.types[ty.0 as usize], TypeDef::Reference { .. });
                    } else {
                        found.add(plan, op);
                    }
                    types.extend(instruction.result);
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests;
