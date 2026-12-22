//! The operations and exits a plan contains.

use std::collections::BTreeSet;

use commonfabric_core_ir::plan::{Block, ExecutablePlan, Operation};

/// Names of the operations and exits found in a set of plans.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Coverage {
    pub operations: BTreeSet<String>,
    pub exits: BTreeSet<String>,
}

/// Returns the name of an enum value's variant.
pub fn variant(value: &impl std::fmt::Debug) -> String {
    format!("{value:?}")
        .split([' ', '{', '('])
        .next()
        .expect("a variant name")
        .to_owned()
}

/// Lists the variants of an enum declared in the function representation.
///
/// The names come from the declaration, so an operation added to the
/// representation is missing from the coverage until the generator has it.
pub fn declared(name: &str) -> BTreeSet<String> {
    let source = include_str!("../../ir/src/plan/function.rs");
    let body = source
        .split_once(&format!("    {name} {{\n"))
        .expect("the enum's declaration")
        .1;
    body.split_once("\n    }")
        .expect("the declaration's end")
        .0
        .lines()
        .filter_map(|line| line.split_once(" => "))
        .map(|(_, variant)| {
            variant
                .split([' ', ','])
                .next()
                .expect("a variant name")
                .to_owned()
        })
        .collect()
}

impl Coverage {
    pub fn plan(&mut self, plan: &ExecutablePlan) {
        for function in &plan.functions {
            each_block(&function.body, &mut |block| {
                self.exits.insert(variant(&block.exit));
                for instruction in &block.instructions {
                    self.operations.insert(variant(&instruction.operation));
                }
            });
        }
    }
}

/// Visits a block and every block nested in it.
pub fn each_block<'a>(block: &'a Block, visit: &mut impl FnMut(&'a Block)) {
    visit(block);
    for instruction in &block.instructions {
        match &instruction.operation {
            Operation::Block { arm } => each_block(&arm.body, visit),
            Operation::If { yes, no, .. } => {
                each_block(&yes.body, visit);
                each_block(&no.body, visit);
            }
            Operation::Loop { body, .. } => each_block(body, visit),
            Operation::Switch { arms, default, .. } => {
                for arm in arms.values().chain(default.as_deref()) {
                    each_block(&arm.body, visit);
                }
            }
            _ => {}
        }
    }
}

/// Visits a block and every block nested in it, in the order of `each_block`.
pub fn each_block_mut(block: &mut Block, visit: &mut impl FnMut(&mut Block)) {
    visit(block);
    for instruction in &mut block.instructions {
        match &mut instruction.operation {
            Operation::Block { arm } => each_block_mut(&mut arm.body, visit),
            Operation::If { yes, no, .. } => {
                each_block_mut(&mut yes.body, visit);
                each_block_mut(&mut no.body, visit);
            }
            Operation::Loop { body, .. } => each_block_mut(body, visit),
            Operation::Switch { arms, default, .. } => {
                for arm in arms.values_mut().chain(default.as_deref_mut()) {
                    each_block_mut(&mut arm.body, visit);
                }
            }
            _ => {}
        }
    }
}
