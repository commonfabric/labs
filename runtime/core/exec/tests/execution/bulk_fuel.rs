//! Exercises the event allowance through a verified loop and real row creation.

use super::*;
use commonfabric_core_exec::runtime::{HANDLER_BASE_FUEL, HANDLER_FUEL_PER_BYTE, RunFault};

fn bulk_plan(store: bool) -> ExecutablePlan {
    let mut plan = fixture();
    plan.views.clear();
    plan.templates.clear();
    plan.queries.clear();
    plan.functions = vec![plan.functions.remove(1)];
    let bytes = plan_type(&mut plan, TypeDef::Bytes);
    plan.types[ROW.0 as usize] = TypeDef::Row {
        fields: [(KEY, field(bytes))].into(),
    };
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .ty = field(bytes);
    let array = plan_type(&mut plan, TypeDef::Array { element: ROW });
    let event = plan_type(
        &mut plan,
        TypeDef::Row {
            fields: [(KEY, field(array))].into(),
        },
    );
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let signature = plan_type(
        &mut plan,
        TypeDef::Signature {
            parameters: vec![event],
            result: UNIT,
        },
    );
    let handler = plan.handlers.get_mut(&HANDLER).unwrap();
    handler.argument_row_type = event;
    handler.function = FunctionId(0);
    handler.bound = false;
    plan.interface
        .verbs
        .get_mut(&VerbId(0))
        .unwrap()
        .argument_row_type = event;
    plan.constants = [0, 1]
        .map(|value| Constant::Value {
            ty: INT,
            value: Literal::Int { value },
        })
        .into();
    let mut outer = PureBody::new(vec![event]);
    let mut body = PureBody::new(vec![]);
    let mut initial = vec![];
    let again = |arguments| Branch {
        depth: 0,
        kind: BranchKind::Continue,
        arguments,
    };
    let exit = if store {
        let rows = outer.add(
            array,
            Operation::RowGet {
                row: ValueId(0),
                field: KEY,
            },
        );
        initial = vec![rows, outer.constant(INT, ConstantId(0))];
        body.parameters = vec![array, INT];
        let record = body.array_get(ROW, ValueId(0), ValueId(1));
        body.add(
            REF,
            Operation::RowCreate {
                relation: REL,
                site: SiteId([3; 32]),
                record,
            },
        );
        let one = body.constant(INT, ConstantId(1));
        let next = body.add(
            INT,
            Operation::IntArithmetic {
                op: Arithmetic::Add,
                left: ValueId(1),
                right: one,
            },
        );
        let length = body.add(INT, Operation::ArrayLen { array: ValueId(0) });
        let condition = body.add(
            boolean,
            Operation::IntCompare {
                op: Comparison::Less,
                left: next,
                right: length,
            },
        );
        Exit::BranchIf {
            condition,
            yes: again(vec![ValueId(0), next]),
            no: Branch {
                depth: 0,
                kind: BranchKind::Leave,
                arguments: vec![],
            },
        }
    } else {
        Exit::Branch {
            target: again(vec![]),
        }
    };
    outer.instructions.push(instruction(
        None,
        Operation::Loop {
            initial,
            body: Box::new(Block {
                parameters: body.parameters,
                instructions: body.instructions,
                result: None,
                exit,
            }),
        },
    ));
    let function = &mut plan.functions[0];
    function.signature = signature;
    function.body.parameters = outer.parameters;
    function.body.instructions = outer.instructions;
    plan
}

#[test]
fn t_core_19_only_admitted_storage_bytes_extend_handler_fuel() {
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "writer", 0);
    let identity = SpaceIdentity::new(&[9; 32]);
    let world = world(&labels);
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    for store in [true, false] {
        let mut plan = bulk_plan(store);
        if !store {
            let mut read = plan.functions[0].clone();
            read.kind = FunctionKind::Pure;
            read.effects = Default::default();
            plan.functions.push(read);
        }
        let verified = verify_plan(&plan).unwrap();
        let evaluator =
            Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        for (bytes, count) in [(1024, 1), (8 * 1024 * 1024, 1000)] {
            let public = |v| Datum::new(v, labels.public());
            let record = |v| public(Value::Record([(KEY.0, public(v))].into()));
            let rows = (0..count)
                .map(|i| {
                    let len = bytes / count + usize::from(i < bytes % count);
                    record(Value::Bytes(Bytes(vec![i as u8; len])))
                })
                .collect();
            let arg = record(Value::Array(rows));
            if !store {
                let read = evaluator
                    .function(
                        FunctionId(1),
                        vec![arg.clone()],
                        &mut labels,
                        HANDLER_BASE_FUEL,
                    )
                    .unwrap();
                assert_eq!(read.result.unwrap_err().fault, RunFault::FuelExhausted);
                assert_eq!(read.fuel_used, HANDLER_BASE_FUEL);
            }
            let run = evaluator
                .trace_handler(HANDLER, vec![arg], 1, &mut labels, HANDLER_BASE_FUEL)
                .unwrap();
            eprintln!("storage={store} bytes={bytes} fuel={}", run.fuel_used);
            if store {
                run.result.unwrap();
                assert_eq!(run.changes.len(), count);
                assert!(run.fuel_used >= bytes as u64);
                assert!(run.fuel_used <= HANDLER_BASE_FUEL + HANDLER_FUEL_PER_BYTE * bytes as u64);
            } else {
                assert_eq!(run.result.unwrap_err().fault, RunFault::FuelExhausted);
                assert_eq!(run.fuel_used, HANDLER_BASE_FUEL);
                assert!(run.changes.is_empty());
            }
        }
    }
}
