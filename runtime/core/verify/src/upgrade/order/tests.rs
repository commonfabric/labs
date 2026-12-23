use super::*;

const VALUE: ValueId = ValueId(0);
const READ: FieldId = FieldId(3);
const OTHER: FieldId = FieldId(4);

fn field(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}

fn body(parameters: Vec<TypeId>, instructions: Vec<Instruction>) -> Block {
    Block {
        parameters,
        result: None,
        instructions,
        exit: Exit::Yield { value: None },
    }
}

/// A plan whose first function holds each kind of local number, also in every
/// kind of nested block. `others` entries of each table precede its own.
fn plan(others: u32) -> ExecutablePlan {
    let ty = |n: u32| TypeId(others + n);
    let (number, row, reference, signature) = (ty(0), ty(1), ty(2), ty(3));
    let mut types = vec![TypeDef::Bool; others as usize];
    types.extend([
        TypeDef::Number,
        TypeDef::Row {
            fields: [(READ, field(number))].into(),
        },
        TypeDef::Reference {
            kind: RefKind::RowRef { row_type: row },
        },
        TypeDef::Signature {
            parameters: vec![row, reference],
            result: number,
        },
    ]);
    let mut constants = vec![
        Constant::Value {
            ty: TypeId(0),
            value: Literal::Bool { value: true },
        };
        others as usize
    ];
    constants.extend((0..5).map(|n| Constant::Value {
        ty: number,
        value: Literal::Number {
            value: Number::new(n as f64),
        },
    }));
    constants.push(Constant::Json {
        ty: number,
        shape: JsonShape::Scalar,
    });
    constants.push(Constant::Regex {
        source: "a".into(),
        global: false,
        ignore_case: false,
        multiline: false,
        dot_all: false,
        unicode: false,
    });
    let constant = |n: u32| Instruction {
        result: Some(number),
        operation: Operation::Constant {
            constant: ConstantId(others + n),
        },
    };
    let step = |operation| Instruction {
        result: Some(number),
        operation,
    };
    let arm = |n: u32| {
        let arguments = vec![];
        let body = body(vec![], vec![constant(n)]);
        Box::new(Arm { arguments, body })
    };
    let library = |n: u32| {
        step(Operation::Library {
            op: LibraryOpId(1),
            arguments: vec![VALUE],
            regex: Some(ConstantId(others + n)),
        })
    };
    let (own, called, order) = (others, others + 1, others + 2);
    let instructions = vec![
        step(Operation::RowGet {
            row: VALUE,
            field: READ,
        }),
        step(Operation::Block { arm: arm(0) }),
        step(Operation::If {
            condition: VALUE,
            yes: arm(1),
            no: arm(2),
        }),
        step(Operation::Switch {
            value: VALUE,
            arms: [(0, *arm(3))].into(),
            default: Some(arm(4)),
        }),
        step(Operation::Loop {
            initial: vec![VALUE],
            body: Box::new(body(vec![number], vec![library(5), library(6)])),
        }),
        step(Operation::Call {
            function: FunctionId(called),
            arguments: vec![VALUE],
        }),
        step(Operation::ArraySort {
            array: VALUE,
            compare: FunctionId(order),
            captures: vec![],
        }),
        step(Operation::LabelMeets {
            value: VALUE,
            requirement: PolicyId(others),
        }),
    ];
    let function = |body: Block, calls: &[u32]| Function {
        signature,
        kind: FunctionKind::Pure,
        locals: vec![number],
        body,
        effects: EffectSummary::default(),
        calls: calls.iter().map(|&n| FunctionId(n)).collect(),
        result_label: LabelExpr::Declared {
            policy: PolicyId(others),
        },
    };
    // The called function calls the first one again.
    let back = step(Operation::Call {
        function: FunctionId(own),
        arguments: vec![VALUE],
    });
    let mut functions = vec![function(body(vec![], vec![]), &[]); others as usize];
    functions.extend([
        function(body(vec![row, reference], instructions), &[called, order]),
        function(body(vec![number], vec![back]), &[own]),
        function(body(vec![number], vec![constant(1)]), &[]),
    ]);
    let policy = PolicyDef {
        confidentiality: Confidentiality {
            clauses: Default::default(),
        },
        integrity: IntegrityExpr::None,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: crate::BOOTSTRAP_EXECUTION_PROFILE,
            lineage: LineageId([1; 32]),
        },
        types,
        constants,
        functions,
        policies: [(PolicyId(others), policy)].into(),
        relations: Default::default(),
        inputs: Default::default(),
        queries: Default::default(),
        views: Default::default(),
        handlers: Default::default(),
        rules: Default::default(),
        effects: Default::default(),
        templates: Default::default(),
        sub_plans: Default::default(),
        labels: Default::default(),
        interface: Default::default(),
    }
}

/// Compares the function of a plan with the one of a plan that numbers
/// everything differently, after `change` to the second plan.
fn same(change: impl FnOnce(&mut ExecutablePlan)) -> bool {
    let (old, mut new) = (plan(0), plan(2));
    change(&mut new);
    let (old, new) = (PlanSchema::unchecked(&old), PlanSchema::unchecked(&new));
    let forth = same_function(&old, FunctionId(0), &new, FunctionId(2));
    let back = same_function(&new, FunctionId(2), &old, FunctionId(0));
    assert_eq!(forth, back);
    forth
}

fn operation(plan: &mut ExecutablePlan, at: usize) -> &mut Operation {
    &mut plan.functions[2].body.instructions[at].operation
}

#[test]
fn other_numbers_for_the_same_content_make_no_difference() {
    assert!(same(|_| ()));
    // The function reads neither the added field nor the one that changes.
    assert!(same(|plan| {
        let fields = [(READ, field(TypeId(2))), (OTHER, field(TypeId(0)))];
        plan.types[3] = TypeDef::Row {
            fields: fields.into(),
        };
    }));
}

#[test]
fn every_part_that_a_local_number_stands_for_counts() {
    // Each value constant, wherever it is nested, then the two others.
    for n in 0..5 {
        assert!(!same(|plan| {
            plan.constants[2 + n] = Constant::Value {
                ty: TypeId(2),
                value: Literal::Number {
                    value: Number::new(9.),
                },
            };
        }));
    }
    assert!(!same(|plan| {
        plan.constants[7] = Constant::Json {
            ty: TypeId(0),
            shape: JsonShape::Scalar,
        };
    }));
    assert!(!same(|plan| plan.constants.swap(7, 8)));
    assert!(!same(|plan| {
        if let Constant::Regex { source, .. } = &mut plan.constants[8] {
            *source = "b".into();
        }
    }));
    assert!(!same(|plan| plan.constants.truncate(8)));
    // The type of a read, of a variable, and of a parameter.
    assert!(!same(|plan| {
        plan.functions[2].body.instructions[0].result = Some(TypeId(0));
    }));
    assert!(!same(|plan| plan.functions[2].locals = vec![TypeId(0)]));
    assert!(!same(|plan| plan.functions[2].locals.clear()));
    for ty in [2, 4] {
        assert!(!same(|plan| {
            plan.functions[2].body.parameters[0] = TypeId(ty);
        }));
    }
    // The functions that it calls, and what they do.
    assert!(!same(|plan| {
        plan.functions[4].body.instructions.clear();
    }));
    assert!(!same(|plan| plan.functions.truncate(4)));
    // A requirement on a value, and the label of the result.
    assert!(!same(|plan| {
        plan.policies.get_mut(&PolicyId(2)).unwrap().integrity =
            IntegrityExpr::Any { terms: vec![] };
    }));
    assert!(!same(|plan| {
        plan.functions[2].result_label = LabelExpr::Dynamic;
    }));
    // Numbers that are permanent.
    assert!(!same(|plan| {
        *operation(plan, 0) = Operation::RowGet {
            row: VALUE,
            field: OTHER,
        };
    }));
}
