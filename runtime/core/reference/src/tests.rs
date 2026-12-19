use super::*;
use commonfabric_core_ir::function::{Function, Instruction, Type};
use commonfabric_core_verify::verify;

struct TestLabels;

impl LabelKernel for TestLabels {
    type Label = u8;
    fn empty(&self) -> Self::Label {
        0
    }
    fn join(&self, left: &Self::Label, right: &Self::Label) -> Option<Self::Label> {
        Some(left | right)
    }
}

fn labeled(value: Value, label: u8) -> Labeled<Value, u8> {
    Labeled { value, label }
}

fn instruction(result: Type, operation: Operation) -> Instruction {
    Instruction { result, operation }
}

fn function(
    parameters: Vec<Type>,
    result: Type,
    instructions: Vec<Instruction>,
    exit: Exit,
) -> Function {
    Function {
        parameters: parameters.clone(),
        result,
        body: Block {
            parameters,
            instructions,
            exit,
        },
    }
}

fn run(function: &Function, input: &[Labeled<Value, u8>], fuel: u64) -> Observation<u8> {
    interpret(&verify(function).unwrap(), input, fuel, &TestLabels).unwrap()
}

#[test]
fn both_arms_use_typed_parameters_and_preserve_the_branch_label_after_yield() {
    let choose = |op| {
        Box::new(Arm {
            arguments: vec![ValueId(1), ValueId(2)],
            body: Block {
                parameters: vec![Type::Int, Type::Int],
                instructions: vec![instruction(
                    Type::Int,
                    Operation::IntArithmetic(op, ValueId(0), ValueId(1)),
                )],
                exit: Exit::Yield(ValueId(2)),
            },
        })
    };
    let function = function(
        vec![Type::Bool, Type::Int, Type::Int],
        Type::Int,
        vec![instruction(
            Type::Int,
            Operation::If {
                condition: ValueId(0),
                yes: choose(Arithmetic::Add),
                no: choose(Arithmetic::Subtract),
            },
        )],
        Exit::Return(ValueId(3)),
    );
    for (choice, expected) in [(true, 9), (false, 3)] {
        let out = run(
            &function,
            &[
                labeled(Value::Bool(choice), 1),
                labeled(Value::Int(6), 2),
                labeled(Value::Int(3), 4),
            ],
            100,
        );
        assert_eq!(out.result, Ok(labeled(Value::Int(expected), 7)));
        assert_eq!(
            out.fuel,
            Labeled {
                value: 22,
                label: 7
            }
        );
    }
}

#[test]
fn early_return_post_join_result_and_fault_and_fuel_keep_secrets() {
    let confidential = vec![Type::Bool, Type::String];
    let early = |exit| {
        Box::new(Arm {
            arguments: vec![ValueId(1)],
            body: Block {
                parameters: vec![Type::String],
                instructions: vec![instruction(Type::Int, Operation::Constant(Value::Int(5)))],
                exit,
            },
        })
    };
    let body = |exit| {
        function(
            confidential.clone(),
            Type::Int,
            vec![
                instruction(
                    Type::Int,
                    Operation::If {
                        condition: ValueId(0),
                        yes: early(exit),
                        no: Box::new(Arm {
                            arguments: vec![],
                            body: Block {
                                parameters: vec![],
                                instructions: vec![instruction(
                                    Type::Int,
                                    Operation::Constant(Value::Int(9)),
                                )],
                                exit: Exit::Yield(ValueId(0)),
                            },
                        }),
                    },
                ),
                instruction(Type::Int, Operation::Constant(Value::Int(20))),
            ],
            Exit::Return(ValueId(3)),
        )
    };

    let yes = [
        labeled(Value::Bool(true), 1),
        labeled(Value::String(vec![65]), 2),
    ];
    let no = [
        labeled(Value::Bool(false), 1),
        labeled(Value::String(vec![66]), 2),
    ];
    let cases = body(Exit::Return(ValueId(1)));
    assert_eq!(run(&cases, &yes, 100).result, Ok(labeled(Value::Int(5), 1)));
    assert_eq!(run(&cases, &no, 100).result, Ok(labeled(Value::Int(20), 1)));
    let fault = run(&body(Exit::Fault(ValueId(0))), &yes, 100);
    assert_eq!(
        fault.result,
        Err(Labeled {
            value: RunFault::FailedAssertion(vec![65]),
            label: 3
        })
    );
    assert_eq!(fault.fuel.label, 3);
    let exhausted = run(&cases, &yes, 2);
    assert_eq!(
        exhausted.result,
        Err(Labeled {
            value: RunFault::FuelExhausted,
            label: 1
        })
    );
    assert_eq!(exhausted.fuel, Labeled { value: 2, label: 3 });
}

#[test]
fn checked_arithmetic_and_variable_width_opcode_use_oplib() {
    let divide = function(
        vec![Type::Int, Type::Int],
        Type::Int,
        vec![instruction(
            Type::Int,
            Operation::IntArithmetic(Arithmetic::Divide, ValueId(0), ValueId(1)),
        )],
        Exit::Return(ValueId(2)),
    );
    let numerator = labeled(Value::Int(i64::MIN), 0);
    assert_eq!(
        run(&divide, &[numerator, labeled(Value::Int(-1), 1)], 100).result,
        Err(Labeled {
            value: RunFault::IntegerOverflow,
            label: 1
        })
    );
    assert_eq!(
        run(
            &divide,
            &[labeled(Value::Int(4), 0), labeled(Value::Int(0), 1)],
            100
        )
        .result,
        Err(Labeled {
            value: RunFault::DivisionByZero,
            label: 1
        })
    );

    let length = function(
        vec![Type::String],
        Type::Int,
        vec![
            instruction(Type::Int, Operation::StringLength(ValueId(0))),
            instruction(Type::Int, Operation::Constant(Value::Int(10))),
        ],
        Exit::Return(ValueId(2)),
    );
    let input = [labeled(
        Value::String(vec![0x41, 0xd800, 0xdc00, 0xd800]),
        1,
    )];
    let enough = run(&length, &input, 100);
    assert_eq!(enough.result, Ok(labeled(Value::Int(10), 1)));
    assert_eq!(
        enough.fuel,
        Labeled {
            value: 12,
            label: 1
        }
    );
    assert_eq!(
        run(&length, &input, 5).result,
        Err(Labeled {
            value: RunFault::FuelExhausted,
            label: 1
        })
    );
}

#[test]
fn invalid_arguments_and_missing_kernel_join_fail_closed() {
    struct NoJoin;
    impl LabelKernel for NoJoin {
        type Label = u8;
        fn empty(&self) -> Self::Label {
            0
        }
        fn join(&self, _: &u8, _: &u8) -> Option<u8> {
            None
        }
    }

    let function = function(
        vec![Type::Number],
        Type::Number,
        vec![],
        Exit::Return(ValueId(0)),
    );
    let verified = verify(&function).unwrap();
    assert_eq!(
        interpret(&verified, &[labeled(Value::Int(0), 1)], 100, &TestLabels),
        Err(InterpretError::InvalidArguments)
    );
    assert_eq!(
        interpret(
            &verified,
            &[labeled(Value::Number(0x7ff8_0000_0000_0001), 1)],
            100,
            &TestLabels
        ),
        Err(InterpretError::InvalidArguments)
    );
    assert_eq!(
        interpret(&verified, &[labeled(Value::Number(0), 1)], 100, &NoJoin),
        Err(InterpretError::LabelJoin)
    );
}

#[test]
fn two_secret_worlds_have_the_same_public_observations_with_the_pinned_kernel() {
    use commonfabric_core_kernel::{Atom, Confidentiality, Label, can_access, make_principal};

    let choose = |result| {
        Box::new(Arm {
            arguments: vec![],
            body: Block {
                parameters: vec![],
                instructions: vec![instruction(
                    Type::Int,
                    Operation::Constant(Value::Int(result)),
                )],
                exit: Exit::Yield(ValueId(0)),
            },
        })
    };
    let function = function(
        vec![Type::Bool],
        Type::Int,
        vec![instruction(
            Type::Int,
            Operation::If {
                condition: ValueId(0),
                yes: choose(70),
                no: choose(20),
            },
        )],
        Exit::Return(ValueId(1)),
    );
    let program = verify(&function).unwrap();
    let owner = [Atom::User("owner".into())];
    let worlds = [true, false].map(|branch| {
        interpret(
            &program,
            &[Labeled {
                value: Value::Bool(branch),
                label: vec![owner.to_vec()],
            }],
            100,
            &ConfidentialityKernel,
        )
        .unwrap()
    });
    let present = |value: &Labeled<Value, Confidentiality>, facts| {
        let label = Label {
            confidentiality: value.label.clone(),
            integrity: vec![],
        };
        can_access(&make_principal(0, facts), &label).then(|| value.value.clone())
    };
    let first = worlds[0].result.as_ref().unwrap();
    let second = worlds[1].result.as_ref().unwrap();
    assert_eq!(present(first, &[]), None);
    assert_eq!(present(second, &[]), None);
    assert_eq!(present(first, &owner), Some(Value::Int(70)));
    assert_eq!(present(second, &owner), Some(Value::Int(20)));
    assert!(
        worlds
            .iter()
            .all(|world| world.fuel.label == vec![owner.to_vec()])
    );
}

#[test]
fn a_callee_cannot_drop_its_branch_at_the_return_boundary() {
    use commonfabric_core_ir::function::Program;
    use commonfabric_core_verify::verify_program;

    let dispatch = function(
        vec![Type::Bool],
        Type::Int,
        vec![
            instruction(
                Type::Int,
                Operation::Call {
                    function: FunctionId(1),
                    arguments: vec![ValueId(0)],
                },
            ),
            instruction(Type::Int, Operation::Constant(Value::Int(17))),
        ],
        Exit::Return(ValueId(2)),
    );
    let make_arm = |n| {
        Box::new(Arm {
            arguments: vec![],
            body: Block {
                parameters: vec![],
                instructions: vec![instruction(Type::Int, Operation::Constant(Value::Int(n)))],
                exit: Exit::Return(ValueId(0)),
            },
        })
    };
    let choose = function(
        vec![Type::Bool],
        Type::Int,
        vec![instruction(
            Type::Int,
            Operation::If {
                condition: ValueId(0),
                yes: make_arm(1),
                no: make_arm(2),
            },
        )],
        Exit::Return(ValueId(1)),
    );
    let program = Program {
        functions: vec![dispatch, choose],
    };
    let verified = verify_program(&program)
        .unwrap()
        .entry(FunctionId(0))
        .unwrap();
    for value in [true, false] {
        let observed = interpret(
            &verified,
            &[labeled(Value::Bool(value), 1)],
            100,
            &TestLabels,
        )
        .unwrap();
        assert_eq!(observed.result, Ok(labeled(Value::Int(17), 1)));
        assert_eq!(
            observed.fuel,
            Labeled {
                value: 10,
                label: 1
            }
        );
    }
}

#[test]
fn direct_recursion_faults_by_verified_fuel_and_depth_limits() {
    use commonfabric_core_ir::function::Program;
    use commonfabric_core_verify::verify_program;

    let recurse = function(
        vec![],
        Type::Unit,
        vec![instruction(
            Type::Unit,
            Operation::Call {
                function: FunctionId(0),
                arguments: vec![],
            },
        )],
        Exit::Return(ValueId(0)),
    );
    let program = Program {
        functions: vec![recurse],
    };
    let verified = verify_program(&program)
        .unwrap()
        .entry(FunctionId(0))
        .unwrap();
    let exhausted = interpret(&verified, &[], 4, &TestLabels).unwrap();
    assert_eq!(
        exhausted.result,
        Err(Labeled {
            value: RunFault::FuelExhausted,
            label: 0
        })
    );
    assert_eq!(exhausted.fuel.value, 4);
    let depth = interpret(&verified, &[], 10_000, &TestLabels).unwrap();
    assert_eq!(
        depth.result,
        Err(Labeled {
            value: RunFault::CallDepth,
            label: 0
        })
    );
    assert_eq!(depth.fuel.value, ((MAX_CALL_DEPTH + 1) * 3) as u64);
}

#[test]
fn loops_rebind_typed_values_and_keep_the_termination_label() {
    let body = Block {
        parameters: vec![Type::Int],
        instructions: vec![
            instruction(Type::Int, Operation::Constant(Value::Int(0))),
            instruction(
                Type::Bool,
                Operation::IntCompare(Comparison::Greater, ValueId(0), ValueId(1)),
            ),
            instruction(
                Type::Int,
                Operation::If {
                    condition: ValueId(2),
                    yes: Box::new(Arm {
                        arguments: vec![ValueId(0)],
                        body: Block {
                            parameters: vec![Type::Int],
                            instructions: vec![
                                instruction(Type::Int, Operation::Constant(Value::Int(1))),
                                instruction(
                                    Type::Int,
                                    Operation::IntArithmetic(
                                        Arithmetic::Subtract,
                                        ValueId(0),
                                        ValueId(1),
                                    ),
                                ),
                            ],
                            exit: Exit::Continue(vec![ValueId(2)]),
                        },
                    }),
                    no: Box::new(Arm {
                        arguments: vec![ValueId(0)],
                        body: Block {
                            parameters: vec![Type::Int],
                            instructions: vec![],
                            exit: Exit::Break(ValueId(0)),
                        },
                    }),
                },
            ),
        ],
        exit: Exit::Break(ValueId(3)),
    };
    let body = function(
        vec![Type::Int],
        Type::Int,
        vec![
            instruction(
                Type::Int,
                Operation::Loop {
                    initial: vec![ValueId(0)],
                    body: Box::new(body),
                },
            ),
            instruction(Type::Int, Operation::Constant(Value::Int(42))),
        ],
        Exit::Return(ValueId(2)),
    );
    let early = run(&body, &[labeled(Value::Int(0), 1)], 1000);
    let late = run(&body, &[labeled(Value::Int(3), 1)], 1000);
    assert_eq!(early.result, Ok(labeled(Value::Int(42), 1)));
    assert_eq!(late.result, early.result);
    assert!(late.fuel.value > early.fuel.value);
    assert_eq!(late.fuel.label, 1);
    let exhausted = run(&body, &[labeled(Value::Int(3), 1)], 32);
    assert_eq!(
        exhausted.result,
        Err(Labeled {
            value: RunFault::FuelExhausted,
            label: 1
        })
    );
}

#[test]
fn an_unconditional_loop_still_charges_each_iteration() {
    let infinite = function(
        vec![],
        Type::Unit,
        vec![instruction(
            Type::Unit,
            Operation::Loop {
                initial: vec![],
                body: Box::new(Block {
                    parameters: vec![],
                    instructions: vec![],
                    exit: Exit::Continue(vec![]),
                }),
            },
        )],
        Exit::Return(ValueId(0)),
    );
    assert_eq!(
        run(&infinite, &[], 153).result,
        Err(Labeled {
            value: RunFault::FuelExhausted,
            label: 0
        })
    );
}

#[test]
fn installed_string_replace_validates_types_and_labels_result_and_fuel_fault() {
    use commonfabric_core_ir::function::{FunctionId, Program, codec};
    use commonfabric_core_verify::InstalledProgram;

    let mut program = Program {
        functions: vec![function(
            vec![Type::String; 3],
            Type::String,
            vec![instruction(
                Type::String,
                Operation::StringReplace {
                    source: ValueId(0),
                    needle: ValueId(1),
                    replacement: ValueId(2),
                    all: true,
                },
            )],
            Exit::Return(ValueId(3)),
        )],
    };
    let image = codec::encode(&program).unwrap();
    let installed = InstalledProgram::install(&image).unwrap();
    let verified = installed.entry(FunctionId(0)).unwrap();
    let input = [
        labeled(Value::String(vec![0xd800, 0, 0xd800]), 1),
        labeled(Value::String(vec![0xd800]), 2),
        labeled(Value::String("[$&]".encode_utf16().collect()), 4),
    ];
    let result = interpret(&verified, &input, 100, &TestLabels).unwrap();
    assert_eq!(
        result.result,
        Ok(labeled(
            Value::String(vec![91, 0xd800, 93, 0, 91, 0xd800, 93]),
            7,
        )),
    );
    assert_eq!(result.fuel.label, 7);
    let exhausted = interpret(&verified, &input, 12, &TestLabels).unwrap();
    assert_eq!(
        exhausted.result,
        Err(Labeled {
            value: RunFault::FuelExhausted,
            label: 7
        })
    );
    assert_eq!(exhausted.fuel.label, 7);

    program.functions[0].parameters[2] = Type::Bool;
    program.functions[0].body.parameters[2] = Type::Bool;
    assert!(InstalledProgram::install(&codec::encode(&program).unwrap()).is_err());
}

#[test]
fn string_replace_enforces_the_scalar_result_size_on_every_substitution() {
    let replace = function(
        vec![Type::String; 3],
        Type::String,
        vec![instruction(
            Type::String,
            Operation::StringReplace {
                source: ValueId(0),
                needle: ValueId(1),
                replacement: ValueId(2),
                all: true,
            },
        )],
        Exit::Return(ValueId(3)),
    );
    // The total arguments remain below the run budget in both cases.
    for (size, result) in [
        (
            MAX_STRING_UNITS,
            Ok(labeled(Value::String(vec![0xd800; MAX_STRING_UNITS]), 7)),
        ),
        (
            MAX_STRING_UNITS + 1,
            Err(Labeled {
                value: RunFault::StringLimit,
                label: 7,
            }),
        ),
    ] {
        let mut input = vec![97; size / 2];
        if size % 2 == 1 {
            input.push(98);
        }
        let args = [
            labeled(Value::String(input), 1),
            labeled(Value::String(vec![97]), 2),
            labeled(Value::String(vec![0xd800; 2]), 4),
        ];
        let observed = run(&replace, &args, 16_777_216);
        assert_eq!(observed.result, result);
        assert_eq!(observed.fuel.label, 7);
    }
}
