//! Generated handlers and the functions they call.

use std::collections::BTreeMap;

use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::{PlanRejection, VerifiedPlan, verify_plan_with_imports};

use crate::{
    builder::{Builder, Helper},
    choices::Choices,
    coverage::each_block,
    schema::{MAIN, Schema},
};

/// The size and focus of a generated handler.
#[derive(Clone, Copy, Debug)]
pub struct Shape<'a> {
    /// The mean number of statements in the handler's own block.
    pub length: usize,
    /// An operation the handler's own block holds first.
    pub focus: Option<&'a str>,
}

impl Default for Shape<'_> {
    fn default() -> Self {
        Self {
            length: 12,
            focus: None,
        }
    }
}

/// Generates a plan whose `MAIN` handler and helper functions are new.
pub fn handler(choices: &mut Choices, shape: Shape<'_>) -> Schema {
    let mut schema = Schema::new();
    let t = schema.types;
    let mut helpers: Vec<Helper> = vec![];
    let scalars = [t.int, t.bool, t.number, t.text, t.ints, t.pair, t.maybe_int];
    let signatures = [
        (FunctionKind::Pure, scalars[..6].to_vec(), t.int),
        (FunctionKind::Pure, vec![t.item_ref, t.int], t.bool),
        (
            FunctionKind::Handler,
            vec![t.item_ref, t.int, t.bool, t.text, t.maybe_int],
            t.int,
        ),
        (FunctionKind::Handler, vec![t.item_ref, t.ints], t.unit),
    ];
    for (kind, parameters, result) in signatures {
        // The first helper always exists, so a call always has a target.
        if !helpers.is_empty() && !choices.chance(40) {
            continue;
        }
        let known = helpers.clone();
        let body = Builder::new(choices, &mut schema, kind, parameters, result, known, 3);
        helpers.push(body.finish(None));
    }
    let result = *choices.pick(&[t.int, t.unit, t.pair, t.ints, t.maybe_int]);
    let parameters = schema.parameters.clone();
    let main = Builder::new(
        choices,
        &mut schema,
        FunctionKind::Handler,
        parameters,
        result,
        helpers,
        shape.length,
    )
    .finish(shape.focus);
    let state: BTreeMap<_, _> = (1..).map(ParameterId).zip(schema.state.inputs()).collect();
    schema.plan.handlers.insert(
        MAIN,
        HandlerDef {
            function: main.id,
            argument_row_type: t.event,
            result,
            state,
            exported_verb: None,
            bound: false,
            effects: main.effects,
        },
    );
    schema
}

impl Schema {
    /// Runs the runtime's verifier on the plan.
    pub fn verify(&self) -> Result<VerifiedPlan<'_>, PlanRejection> {
        verify_plan_with_imports(&self.plan, &[&self.imported])
    }

    /// Lists the handler's function and every function it can call.
    pub fn reachable(&self) -> Vec<FunctionId> {
        let mut found = vec![self.plan.handlers[&MAIN].function];
        let mut next = 0;
        while next < found.len() {
            for call in &self.plan.functions[found[next].0 as usize].calls {
                if !found.contains(call) {
                    found.push(*call);
                }
            }
            next += 1;
        }
        found
    }

    /// Whether the handler can reach an instruction that `test` accepts.
    pub fn uses(&self, mut test: impl FnMut(&Instruction) -> bool) -> bool {
        let mut found = false;
        for id in self.reachable() {
            each_block(&self.plan.functions[id.0 as usize].body, &mut |block| {
                found |= block.instructions.iter().any(&mut test);
            });
        }
        found
    }
}
