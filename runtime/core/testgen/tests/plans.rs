//! Generated plans against the runtime's verifier.

use std::collections::BTreeSet;

use commonfabric_core_ir::plan::{Operation, ParameterId};
use commonfabric_core_testgen::{
    builder::{LEFT_OUT, OPERATIONS},
    choices::Choices,
    coverage::{Coverage, declared},
    handlers::{Shape, handler},
};

/// Rejects a plan with the seed that generates it.
fn accept(seed: u64, shape: Shape<'_>, coverage: &mut Coverage) {
    let schema = handler(&mut Choices::seeded(seed), shape);
    if let Err(rejection) = schema.verify() {
        panic!(
            "seed {seed}, {shape:?}: {rejection:?}\n{}",
            commonfabric_core_testgen::render::functions(&schema)
        );
    }
    coverage.plan(&schema.plan);
}

#[test]
fn t_verify_3_verified_plans_cover_every_operation_and_exit() {
    let mut coverage = Coverage::default();
    for seed in 0..300 {
        accept(seed, Shape::default(), &mut coverage);
    }
    for (name, _) in OPERATIONS {
        let shape = Shape {
            length: 0,
            focus: Some(name),
        };
        accept(0, shape, &mut coverage);
    }
    let left_out: BTreeSet<_> = LEFT_OUT
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect();
    let expected = &declared("Operation") - &left_out;
    assert_eq!(coverage.operations, expected);
    assert_eq!(coverage.exits, declared("Exit"));
}

/// The compiler declares a probe of a row parameter in both ways.
#[test]
fn a_probe_declares_the_parameter_it_reads_through() {
    let mut probes = 0;
    for seed in 0..20 {
        let shape = Shape {
            length: 0,
            focus: Some("RowProbe"),
        };
        let schema = handler(&mut Choices::seeded(seed), shape);
        for function in &schema.plan.functions {
            for instruction in &function.body.instructions {
                if let Operation::RowProbe { row, field, .. } = &instruction.operation
                    && (row.0 as usize) < function.body.parameters.len()
                {
                    let uses = &function.effects.reads.through_parameters;
                    let fields = uses.get(&ParameterId(row.0));
                    assert!(fields.is_some_and(|f| f.contains(field)), "seed {seed}");
                    probes += 1;
                }
            }
        }
    }
    assert!(probes > 0);
}

#[test]
fn a_seed_generates_the_same_plan_every_time() {
    let plan = |seed| handler(&mut Choices::seeded(seed), Shape::default()).plan;
    for seed in 0..5 {
        assert!(plan(seed) == plan(seed), "seed {seed}");
        assert!(plan(seed) != plan(seed + 1), "seed {seed}");
    }
}
