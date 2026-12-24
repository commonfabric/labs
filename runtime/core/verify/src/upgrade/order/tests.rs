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
/// kind of nested block. `others` entries of each table precede its own, and
/// as many fields precede the one that it reads from a record.
fn plan(others: u32) -> ExecutablePlan {
    let ty = |n: u32| TypeId(others + n);
    let (number, row, reference, signature) = (ty(0), ty(1), ty(2), ty(3));
    let (record, point) = (ty(4), ty(5));
    let slot = others;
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
        TypeDef::Record {
            fields: (0..=slot).map(|n| (n, field(number))).collect(),
        },
        TypeDef::Record {
            fields: [(0, field(number))].into(),
        },
        TypeDef::Array { element: number },
        TypeDef::Set { element: number },
        TypeDef::Optional { value: number },
        TypeDef::Available { value: number },
        TypeDef::Map {
            key: number,
            value: number,
        },
        TypeDef::Union {
            cases: [(0, point), (1, number)].into(),
        },
        TypeDef::Vector {
            source: VectorSource::Effect { sink: EffectId(1) },
        },
    ]);
    let mut names: Vec<Text> = (0..slot).map(|n| format!("a{n}").as_str().into()).collect();
    names.push("read".into());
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
    // Shapes 7 to 13 each contain the one before, and 7 contains the scalar.
    let inside = |n: u32| ConstantId(others + n);
    let shapes = [
        JsonShape::Record {
            fields: vec![JsonField {
                name: "x".into(),
                shape: inside(5),
            }],
        },
        JsonShape::Array { element: inside(7) },
        JsonShape::Optional { value: inside(8) },
        JsonShape::Nullable { value: inside(9) },
        JsonShape::Tuple {
            elements: vec![inside(10)],
        },
        JsonShape::Union {
            cases: vec![inside(11)],
        },
        JsonShape::Tagged {
            tag: "kind".into(),
            cases: vec![inside(12)],
        },
    ];
    constants.extend(shapes.map(|shape| Constant::Json { ty: number, shape }));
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
            body: Box::new(body(vec![number], vec![library(13), library(6)])),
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
            requirement: PolicyId(others + 1),
        }),
        step(Operation::Library {
            op: LibraryOpId::member(LibraryOpId::MEMBER_VALUE, reference, ExportFieldId(1))
                .unwrap(),
            arguments: vec![VALUE],
            regex: None,
        }),
        Instruction {
            result: Some(record),
            operation: Operation::RecordNew {
                fields: vec![RecordEntry {
                    field: slot,
                    value: VALUE,
                }],
            },
        },
        // Two parameters and nine results precede the record.
        step(Operation::RecordGet {
            record: ValueId(11),
            field: slot,
        }),
    ];
    let function = |body: Block, calls: &[u32]| Function {
        signature,
        kind: FunctionKind::Pure,
        locals: (0..=12).filter(|n| *n != 3).map(ty).collect(),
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
        policies: [
            (PolicyId(others), policy.clone()),
            (PolicyId(others + 1), policy),
        ]
        .into(),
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
        interface: InterfaceDef {
            record_names: [(record, names), (point, vec!["x".into()])].into(),
            ..Default::default()
        },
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
    // A shape inside six others, and each of those.
    assert!(!same(|plan| {
        if let Constant::Json { shape, .. } = &mut plan.constants[7] {
            *shape = JsonShape::Literals { values: vec![] };
        }
    }));
    for n in 9..=15 {
        assert!(!same(|plan| {
            if let Constant::Json { shape, .. } = &mut plan.constants[n] {
                *shape = JsonShape::Scalar;
            }
        }));
    }
    assert!(!same(|plan| {
        if let Constant::Json {
            shape: JsonShape::Record { fields },
            ..
        } = &mut plan.constants[9]
        {
            fields[0].name = "y".into();
        }
    }));
    assert!(!same(|plan| {
        if let Constant::Regex { source, .. } = &mut plan.constants[8] {
            *source = "b".into();
        }
    }));
    assert!(!same(|plan| plan.constants.truncate(7)));
    // The type of a read, of a variable, and of a parameter.
    assert!(!same(|plan| {
        plan.functions[2].body.instructions[0].result = Some(TypeId(0));
    }));
    assert!(!same(|plan| plan.functions[2].locals[0] = TypeId(0)));
    // The types inside each kind of container.
    for (n, changed) in [
        (8, TypeDef::Array { element: TypeId(0) }),
        (9, TypeDef::Set { element: TypeId(0) }),
        (10, TypeDef::Optional { value: TypeId(0) }),
        (11, TypeDef::Available { value: TypeId(0) }),
        (
            12,
            TypeDef::Map {
                key: TypeId(2),
                value: TypeId(0),
            },
        ),
        (
            13,
            TypeDef::Union {
                cases: [(0, TypeId(7)), (1, TypeId(0))].into(),
            },
        ),
        (
            14,
            TypeDef::Vector {
                source: VectorSource::Effect { sink: EffectId(2) },
            },
        ),
    ] {
        assert!(!same(|plan| plan.types[n] = changed), "type {n}");
    }
    assert!(!same(|plan| plan.types.truncate(14)));
    // The name of a field in a case, and of the field that it reads.
    for ty in [6, 7] {
        assert!(!same(|plan| {
            let names = plan.interface.record_names.get_mut(&TypeId(ty)).unwrap();
            *names.last_mut().unwrap() = "other".into();
        }));
    }
    assert!(!same(|plan| {
        if let Operation::RecordGet { field, .. } = operation(plan, 10) {
            *field = 0;
        }
    }));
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

#[test]
fn plans_that_pair_their_functions_in_many_ways_are_refused() {
    // Each function calls the next one of a cycle. The cycles have no common
    // length, so the comparison would visit each pair of their functions.
    let cycle = |length: u32| {
        let mut plan = plan(0);
        let mut function = plan.functions[1].clone();
        let own = plan.functions.len() as u32;
        for n in 0..length {
            function.body.instructions[0].operation = Operation::Call {
                function: FunctionId(own + (n + 1) % length),
                arguments: vec![VALUE],
            };
            plan.functions.push(function.clone());
        }
        (plan, FunctionId(own))
    };
    let ((old, from), (new, to), (long, start)) = (cycle(2), cycle(3), cycle(101));
    let check = |a: &ExecutablePlan, x, b: &ExecutablePlan, y| {
        same_function(&PlanSchema::unchecked(a), x, &PlanSchema::unchecked(b), y)
    };
    assert!(check(&old, from, &new, to));
    let (other, second) = cycle(100);
    assert!(!check(&other, second, &long, start));
}

fn check(a: &ExecutablePlan, b: &ExecutablePlan) -> bool {
    let (a, b) = (PlanSchema::unchecked(a), PlanSchema::unchecked(b));
    same_function(&a, FunctionId(0), &b, FunctionId(0))
}

#[test]
fn a_policy_and_the_type_of_a_member_count_where_only_an_operation_names_them() {
    assert!(!same(|plan| {
        plan.policies.get_mut(&PolicyId(3)).unwrap().integrity = IntegrityExpr::Any {
            terms: Default::default(),
        };
    }));
    assert!(!same(|plan| {
        if let Operation::Library { op, .. } = operation(plan, 8) {
            let field = ExportFieldId(1);
            *op = LibraryOpId::member(LibraryOpId::MEMBER_VALUE, TypeId(2), field).unwrap();
        }
    }));
}

// XSPACE-38. A plan that states no names matches one that does by places.
#[test]
fn fields_are_compared_by_their_places_if_one_plan_states_no_names() {
    let unnamed = |others| {
        let mut plan = plan(others);
        plan.interface.record_names.clear();
        plan
    };
    assert!(check(&plan(0), &unnamed(0)));
    assert!(check(&unnamed(0), &plan(0)));
    let (old, new) = (plan(0), unnamed(2));
    let (old, new) = (PlanSchema::unchecked(&old), PlanSchema::unchecked(&new));
    assert!(!same_function(&old, FunctionId(0), &new, FunctionId(2)));
}

#[test]
fn a_function_that_reads_an_index_is_not_compared() {
    let mut plan = plan(0);
    plan.functions[0].body.instructions[0].operation = Operation::RowSeek {
        relation: RelationId(1),
        index: SearchIndexId(0),
        values: vec![],
        first: true,
    };
    assert!(!check(&plan, &plan.clone()));
}

#[test]
fn the_cases_of_an_enum_are_compared_by_their_names() {
    // The function tests for one case, and has a branch for another.
    let plan = |cases: &[&str], tested: u32, branch: u32| {
        let mut plan = plan(0);
        let ty = TypeId(plan.types.len() as u32);
        let cases = cases.iter().map(|name| Text::from(*name));
        plan.types.push(TypeDef::Enum {
            cases: (0..).zip(cases).collect(),
        });
        let constant = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty,
            value: Literal::Enum { tag: tested },
        });
        let step = |result, operation| Instruction {
            result: Some(result),
            operation,
        };
        let one = step(
            TypeId(0),
            Operation::Constant {
                constant: ConstantId(1),
            },
        );
        let arm = Arm {
            arguments: vec![],
            body: body(vec![], vec![one]),
        };
        plan.functions[0].body.instructions = vec![
            step(ty, Operation::Constant { constant }),
            step(
                TypeId(0),
                Operation::Switch {
                    value: ValueId(2),
                    arms: [(branch, arm.clone())].into(),
                    default: Some(Box::new(arm)),
                },
            ),
        ];
        plan
    };
    let old = plan(&["done", "open"], 0, 1);
    assert!(check(&old, &plan(&["blocked", "done", "open"], 1, 2)));
    assert!(!check(&old, &plan(&["blocked", "done", "open"], 0, 2)));
    assert!(!check(&old, &plan(&["blocked", "done", "open"], 1, 1)));
    assert!(!check(&old, &plan(&["done", "other"], 0, 1)));
    assert!(!check(&old, &plan(&["done", "open"], 7, 1)));
}

#[test]
fn a_record_without_names_and_a_composed_constant_need_the_same_type() {
    // A tuple, or the record of an instance and its outputs.
    let unnamed = |fields: u32| {
        let mut plan = plan(0);
        plan.interface.record_names.clear();
        plan.types[4] = TypeDef::Record {
            fields: (0..fields).map(|n| (n, field(TypeId(0)))).collect(),
        };
        plan
    };
    assert!(check(&unnamed(1), &unnamed(1)));
    assert!(!check(&unnamed(1), &unnamed(2)));
    let composed = |value: f64, name: &str| {
        let mut plan = plan(0);
        let ty = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Record {
            fields: [(0, field(TypeId(0)))].into(),
        });
        plan.interface.record_names.insert(ty, vec![name.into()]);
        let value = Literal::Number {
            value: Number::new(value),
        };
        plan.constants[0] = Constant::Value {
            ty,
            value: Literal::Record {
                fields: vec![LiteralField { field: 0, value }],
            },
        };
        plan
    };
    let old = composed(1., "x");
    assert!(check(&old, &composed(1., "x")));
    assert!(!check(&old, &composed(2., "x")));
    assert!(!check(&old, &composed(1., "y")));
}

/// The shape of an enum and of a record with an optional field is the same as
/// the one of other cases and of a required field.
#[test]
fn json_is_compared_by_its_whole_type() {
    let json = |ty: TypeDef| {
        let mut plan = plan(0);
        let id = TypeId(plan.types.len() as u32);
        if matches!(ty, TypeDef::Record { .. }) {
            plan.interface.record_names.insert(id, vec!["v".into()]);
        }
        plan.types.push(ty);
        let Constant::Json { ty, .. } = &mut plan.constants[5] else {
            panic!("no scalar shape");
        };
        *ty = id;
        plan
    };
    let cases = |names: [&str; 2]| {
        let names = names.map(Text::from);
        json(TypeDef::Enum {
            cases: (0..).zip(names).collect(),
        })
    };
    assert!(check(&cases(["a", "b"]), &cases(["a", "b"])));
    assert!(!check(&cases(["a", "b"]), &cases(["a", "c"])));
    let record = |optional| {
        let field = FieldType {
            optional,
            ..field(TypeId(0))
        };
        json(TypeDef::Record {
            fields: [(0, field)].into(),
        })
    };
    assert!(check(&record(true), &record(true)));
    assert!(!check(&record(false), &record(true)));
}

#[test]
fn the_keys_of_a_window_are_compared_by_the_names_that_the_query_exports() {
    let name = |current: &str, former: &[&str]| ExportName {
        current: current.into(),
        former: former.iter().map(|name| Text::from(*name)).collect(),
    };
    let (at, title, moved) = (name("at", &[]), name("title", &[]), name("when", &["at"]));
    let key = |field, direction| OrderKey {
        column: OrderColumn::Field {
            field: FieldId(field),
        },
        direction,
    };
    let up = |field| [key(field, Direction::Ascending)];
    let columns = |names: [(u32, &ExportName); 2]| {
        let names = names.map(|(field, name)| (FieldId(field), name.clone()));
        Some(BTreeMap::from(names))
    };
    let old = || columns([(0, &at), (1, &title)]);
    let new = || columns([(1, &at), (2, &title)]);
    assert!(same_keys((&up(0), old()), (&up(1), new())));
    assert!(!same_keys((&up(1), old()), (&up(1), new())));
    // The new name states the former one.
    let renamed = Some(BTreeMap::from([(FieldId(0), moved)]));
    assert!(same_keys((&up(0), old()), (&up(0), renamed)));
    // A window before the last one orders stored rows by permanent numbers.
    assert!(same_keys((&up(4), None), (&up(4), None)));
    assert!(!same_keys((&up(4), None), (&up(5), None)));
    assert!(!same_keys((&up(0), old()), (&up(0), None)));
    let down = [key(0, Direction::Descending)];
    assert!(!same_keys((&up(0), None), (&down, None)));
    assert!(!same_keys((&up(0), None), (&[], None)));
}

#[test]
fn an_identity_is_compared_by_what_its_key_computes() {
    let (old, mut new) = (plan(0), plan(2));
    let (a, b) = (SiteId([1; 32]), SiteId([2; 32]));
    let (x, y) = (FunctionId(0), FunctionId(2));
    let kinds: [fn(FunctionId, SiteId) -> ElementIdentity; 3] = [
        |key, site| ElementIdentity::Group { key, site },
        |key, site| ElementIdentity::Distinct { key, site },
        |key, site| ElementIdentity::SubKey {
            from: NodeId(0),
            key,
            site,
        },
    ];
    let check = |new: &ExecutablePlan, x: &ElementIdentity, y: &ElementIdentity| {
        let (old, new) = (PlanSchema::unchecked(&old), PlanSchema::unchecked(new));
        same_identity(&old, x, &new, y)
    };
    for kind in kinds {
        assert!(check(&new, &kind(x, a), &kind(y, a)));
        assert!(!check(&new, &kind(x, a), &kind(y, b)));
        assert!(!check(&new, &kind(x, a), &ElementIdentity::Untraced));
    }
    let node = |n| ElementIdentity::Input { from: NodeId(n) };
    assert!(check(&new, &node(0), &node(0)) && !check(&new, &node(0), &node(1)));
    new.functions[2].body.instructions.clear();
    for kind in kinds {
        assert!(!check(&new, &kind(x, a), &kind(y, a)));
    }
}
