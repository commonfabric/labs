use super::*;
use commonfabric_core_ir::function::{Function, Instruction, Program, codec};
use commonfabric_core_kernel::{Atom, make_principal};
use commonfabric_core_reference::interpret;
use commonfabric_core_verify::verify;

fn constant(value: i64) -> Instruction {
    Instruction {
        result: Type::Int,
        operation: Operation::Constant(Value::Int(value)),
    }
}

fn arm(
    arguments: Vec<ValueId>,
    parameters: Vec<Type>,
    instructions: Vec<Instruction>,
    exit: Exit,
) -> Box<Arm> {
    Box::new(Arm {
        arguments,
        body: Block {
            parameters,
            instructions,
            exit,
        },
    })
}

fn unchanged() -> Box<Arm> {
    arm(
        vec![ValueId(1)],
        vec![Type::Int],
        vec![],
        Exit::Yield(ValueId(0)),
    )
}

fn vote_gate(yes: Box<Arm>, after: Vec<Instruction>, exit: Exit) -> Function {
    let parameters = vec![Type::Bool, Type::Int, Type::String];
    let mut instructions = vec![Instruction {
        result: Type::Int,
        operation: Operation::If {
            condition: ValueId(0),
            yes,
            no: unchanged(),
        },
    }];
    instructions.extend(after);
    Function {
        parameters: parameters.clone(),
        result: Type::Int,
        body: Block {
            parameters,
            instructions,
            exit,
        },
    }
}

fn install(function: &Function) -> CompiledObservation {
    let program = Program {
        functions: vec![function.clone()],
    };
    CompiledObservation::compile(&codec::encode(&program).unwrap(), FunctionId(0)).unwrap()
}

#[test]
fn vote_observation_pairs_keep_return_assignment_assertion_and_fuel_private() {
    let early = vote_gate(
        arm(vec![], vec![], vec![constant(5)], Exit::Return(ValueId(0))),
        vec![constant(20)],
        Exit::Return(ValueId(4)),
    );
    let assignment = vote_gate(
        arm(vec![], vec![], vec![constant(9)], Exit::Yield(ValueId(0))),
        vec![],
        Exit::Return(ValueId(3)),
    );
    let assertion = vote_gate(
        arm(
            vec![ValueId(2)],
            vec![Type::String],
            vec![],
            Exit::Fault(ValueId(0)),
        ),
        vec![],
        Exit::Return(ValueId(3)),
    );
    let fuel = vote_gate(
        arm(
            vec![],
            vec![],
            vec![constant(1), constant(2), constant(3)],
            Exit::Yield(ValueId(2)),
        ),
        vec![],
        Exit::Return(ValueId(3)),
    );
    let reason: Vec<u16> = "assertion uses private eligibility"
        .encode_utf16()
        .collect();
    let cases = [
        (early, 99, [(Ok(Value::Int(20)), 6), (Ok(Value::Int(5)), 5)]),
        (
            assignment,
            99,
            [(Ok(Value::Int(7)), 5), (Ok(Value::Int(9)), 6)],
        ),
        (
            assertion,
            99,
            [
                (Ok(Value::Int(7)), 5),
                (Err(RunFault::FailedAssertion(reason.clone())), 4),
            ],
        ),
        (
            fuel.clone(),
            99,
            [(Ok(Value::Int(7)), 5), (Ok(Value::Int(3)), 8)],
        ),
        (
            fuel,
            5,
            [(Ok(Value::Int(7)), 5), (Err(RunFault::FuelExhausted), 5)],
        ),
    ];
    let facts = [Atom::User("owner".into())];
    let owner = make_principal(0, &facts);
    let voter_facts = [Atom::User("voter".into())];
    let voter = make_principal(0, &voter_facts);
    let label = vec![facts.to_vec()];
    for (function, budget, expected) in cases {
        let compiled = install(&function);
        let reference = verify(&function).unwrap();
        for (eligible, (result, fuel)) in [false, true].into_iter().zip(expected) {
            let arguments = [
                Labeled {
                    value: Value::Bool(eligible),
                    label: label.clone(),
                },
                Labeled {
                    value: Value::Int(7),
                    label: Vec::new(),
                },
                Labeled {
                    value: Value::String(reason.clone()),
                    label: Vec::new(),
                },
            ];
            let oracle = interpret(&reference, &arguments, budget, &ConfidentialityKernel).unwrap();
            assert_eq!(compiled.observe(&arguments, budget), Ok(oracle));
            let observed = compiled.observe(&arguments, budget).unwrap();
            assert_eq!(
                observed
                    .result
                    .as_ref()
                    .map(|value| &value.label)
                    .unwrap_or_else(|fault| &fault.label),
                &label
            );
            assert_eq!(observed.fuel.label, label);
            assert_eq!(
                compiled.run_for(&arguments, budget, &owner),
                Ok(Delivered {
                    result: Ok(result),
                    fuel: Some(fuel)
                })
            );
            assert_eq!(
                compiled.run_for(&arguments, budget, &voter),
                Ok(Delivered {
                    result: Err(Withheld),
                    fuel: None
                })
            );
        }
    }
}

#[test]
fn withholding_fuel_does_not_withhold_a_public_result() {
    let compiled = install(&vote_gate(
        arm(
            vec![ValueId(2)],
            vec![Type::String],
            vec![constant(9)],
            Exit::Yield(ValueId(1)),
        ),
        vec![],
        Exit::Return(ValueId(3)),
    ));
    let arguments = [
        Labeled {
            value: Value::Bool(true),
            label: Vec::new(),
        },
        Labeled {
            value: Value::Int(7),
            label: Vec::new(),
        },
        Labeled {
            value: Value::String(vec![65]),
            label: vec![vec![Atom::User("owner".into())]],
        },
    ];
    assert_eq!(
        compiled.run_for(&arguments, 99, &make_principal(0, &[])),
        Ok(Delivered {
            result: Ok(Ok(Value::Int(9))),
            fuel: None
        })
    );
}

#[test]
fn canonical_install_refuses_unsupported_and_ill_typed_functions() {
    let bytes = |operation| {
        codec::encode(&Program {
            functions: vec![Function {
                parameters: vec![Type::Bool],
                result: Type::Bool,
                body: Block {
                    parameters: vec![Type::Bool],
                    instructions: vec![Instruction {
                        result: Type::Bool,
                        operation,
                    }],
                    exit: Exit::Return(ValueId(1)),
                },
            }],
        })
        .unwrap()
    };
    assert!(matches!(
        CompiledObservation::compile(&bytes(Operation::Not(ValueId(0))), FunctionId(0)),
        Err(CompileError::UnsupportedOperation)
    ));
    assert!(matches!(
        CompiledObservation::compile(&bytes(Operation::Constant(Value::Int(3))), FunctionId(0)),
        Err(CompileError::InvalidModule(InstallError::Verification(_)))
    ));
}
