//! Reports what the bodies of functions read and call, for a count of what the
//! pages of compiled patterns need. A host must not read a function body itself.

use std::collections::BTreeSet;

use commonfabric_core_ir::plan::{ExecutablePlan, FunctionId, LibraryOpId, Operation, TypeDef};
use commonfabric_core_verify::BootstrapLibraryOp;

/// What at least one of some functions does.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Needs {
    /// It reads a value, a role or the members of an instance or a space that a
    /// reference names.
    pub elsewhere: bool,
    /// It calls an operation that only the server has.
    pub server: bool,
    /// It finds rows by the value of a field.
    pub lookup: bool,
    /// It reads a whole list in another way.
    pub whole_list: bool,
    /// It reads, adds, moves or removes a row that it is given.
    pub row: bool,
}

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

impl Needs {
    fn add(&mut self, plan: &ExecutablePlan, operation: &Operation) {
        match operation {
            Operation::MyRole { reference, .. } => self.elsewhere |= reference.is_some(),
            Operation::Library { op, arguments, .. } => {
                self.server |= BootstrapLibraryOp::server_only(op.0);
                self.elsewhere |= match *op {
                    LibraryOpId::SPACE_MEMBERS => !arguments.is_empty(),
                    // The first argument is the viewer.
                    LibraryOpId::VIEWER_MEMBERS => arguments.len() > 1,
                    op => op.member_parts().is_some(),
                };
            }
            Operation::OutputRead { .. } => self.server = true,
            Operation::RowSeek { .. } => self.lookup = true,
            Operation::RowScan { .. }
            | Operation::CollectionRead { .. }
            | Operation::QueryRef { .. }
            | Operation::TextSearch { .. }
            | Operation::Nearest { .. }
            | Operation::SearchRanks { .. } => self.whole_list = true,
            Operation::Query { query, .. } => {
                self.whole_list |= !plan.queries[query].reads_presence();
            }
            Operation::CollectionPointRead { .. }
            | Operation::RowExists { .. }
            | Operation::RowCreate { .. }
            | Operation::RowSet { .. }
            | Operation::RowProbe { .. }
            | Operation::RowMoveAfter { .. }
            | Operation::RowResolve { .. }
            | Operation::RowRemove { .. }
            | Operation::CollectionAppend { .. }
            | Operation::CollectionInsert { .. }
            | Operation::CollectionMove { .. }
            | Operation::CollectionRemove { .. } => self.row = true,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
