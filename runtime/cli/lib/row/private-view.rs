//! Builds the CLI's live fixture with a separate collection for each principal.

#[allow(dead_code)]
#[path = "../../../core/tests/browser/fixture.rs"]
mod fixture;

use commonfabric_core_ir::plan::{Exit, Scope, TypeDef, ValueId, VerbId, encode_executable};

fn main() {
    let mut plan = fixture::fixture();
    plan.relations.get_mut(&fixture::REL).unwrap().scope = Scope::PerUser;

    // Return the created reference so replay must recover the same mint.
    plan.types[6] = TypeDef::Signature {
        parameters: vec![fixture::ROW],
        result: fixture::REF,
    };
    plan.functions[1].body.exit = Exit::Return {
        value: Some(ValueId(1)),
    };
    plan.handlers.get_mut(&fixture::HANDLER).unwrap().result = fixture::REF;
    plan.interface.verbs.get_mut(&VerbId(0)).unwrap().result = fixture::REF;
    std::fs::write("root.plan", encode_executable(&plan).unwrap()).unwrap();
}
