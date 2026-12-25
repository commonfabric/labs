//! Runs a handler that lists a state input whose declaration requires an
//! integrity. Only the instruction that uses the input tests the requirement.

use super::*;
use commonfabric_core_kernel::{IntegrityAtom, IntegrityPattern};

const INPUT: InputId = InputId(5);
const FLOOR: PolicyId = PolicyId(0);
const FUEL: u64 = 256;

/// The state input in the handler's body.
const VALUE: ValueId = ValueId(1);

/// The first value that a test's own instructions make.
const NEXT: ValueId = ValueId(3);

/// The fixture's handler with the input as a second parameter. The handler
/// creates its row and then runs what `body` returns.
fn with_input(
    define: impl FnOnce(&mut ExecutablePlan) -> InputDef,
    body: impl FnOnce(&mut ExecutablePlan) -> Vec<Instruction>,
) -> ExecutablePlan {
    let mut plan = fixture();
    let def = define(&mut plan);
    let ty = def.ty;
    plan.policies.insert(
        FLOOR,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: Default::default(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    plan.inputs.insert(INPUT, def);
    let signature = plan_type(
        &mut plan,
        TypeDef::Signature {
            parameters: vec![ROW, ty],
            result: UNIT,
        },
    );
    let body = body(&mut plan);
    let handler = plan.handlers.get_mut(&HANDLER).unwrap();
    handler.state.insert(ParameterId(1), INPUT);
    let function = &mut plan.functions[handler.function.0 as usize];
    function.signature = signature;
    function.body.parameters.push(ty);
    function.body.instructions.extend(body);
    plan
}

/// Uses a number.
fn negate(value: ValueId) -> Instruction {
    instruction(Some(INT), Operation::IntNegate { value })
}

/// How the input gets to the place where the handler can use it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    Same,
    Arm {
        taken: bool,
    },
    Loop,
    Local,
    Call,
    /// A function that returns its argument.
    Return,
}

/// Hands the input on, and uses it at the end of the way if `used`.
fn reach(plan: &mut ExecutablePlan, way: Way, used: bool) -> Vec<Instruction> {
    let bool = plan_type(plan, TypeDef::Bool);
    let flag = |plan: &mut ExecutablePlan, value| {
        let constant = plan_constant(plan, bool, Literal::Bool { value });
        instruction(Some(bool), Operation::Constant { constant })
    };
    let uses = |value| used.then(|| negate(value));
    let block = |parameters, instructions, exit| Block {
        parameters,
        result: None,
        instructions,
        exit,
    };
    let function = plan.handlers[&HANDLER].function.0 as usize;
    match way {
        Way::Same => uses(VALUE).into_iter().collect(),
        Way::Arm { taken } => {
            let arm = |instructions| {
                Box::new(Arm {
                    arguments: vec![VALUE],
                    body: block(vec![INT], instructions, Exit::Yield { value: None }),
                })
            };
            let branch = Operation::If {
                condition: NEXT,
                yes: arm(uses(ValueId(0)).into_iter().collect()),
                no: arm(vec![]),
            };
            vec![flag(plan, taken), instruction(None, branch)]
        }
        // The first turn passes the input to the second, which leaves the loop.
        Way::Loop => {
            let to = |kind, arguments| Branch {
                depth: 0,
                kind,
                arguments,
            };
            let instructions = [flag(plan, false)].into_iter().chain(uses(ValueId(0)));
            let body = block(
                vec![INT, bool],
                instructions.collect(),
                Exit::BranchIf {
                    condition: ValueId(1),
                    yes: to(BranchKind::Continue, vec![ValueId(0), ValueId(2)]),
                    no: to(BranchKind::Leave, vec![]),
                },
            );
            let turns = Operation::Loop {
                initial: vec![VALUE, NEXT],
                body: Box::new(body),
            };
            vec![flag(plan, true), instruction(None, turns)]
        }
        Way::Local => {
            plan.functions[function].locals.push(INT);
            let local = LocalId(0);
            let set = Operation::LocalSet {
                local,
                value: VALUE,
            };
            let get = instruction(Some(INT), Operation::LocalGet { local });
            [instruction(None, set), get]
                .into_iter()
                .chain(uses(NEXT))
                .collect()
        }
        Way::Call | Way::Return => {
            let mut body = PureBody::new(vec![INT]);
            let constant = plan_constant(plan, INT, Literal::Int { value: 1 });
            let mut result = body.add(INT, Operation::Constant { constant });
            if way == Way::Return {
                result = ValueId(0);
            } else if used {
                let value = ValueId(0);
                result = body.add(INT, Operation::IntNegate { value });
            }
            let callee = body.finish(plan, INT, result);
            plan.functions[function].calls.insert(callee);
            let call = Operation::Call {
                function: callee,
                arguments: vec![VALUE],
            };
            vec![instruction(Some(INT), call)]
        }
    }
}

fn required(ty: TypeId) -> InputDef {
    InputDef {
        wish: None,
        scope: None,
        ty,
        kind: InputKind::Value,
        default: None,
        requires_integrity: Some(FLOOR),
    }
}

struct Case {
    plan: ExecutablePlan,
    world: World,
    labels: LabelDictionary,
    reviewed: commonfabric_core_kernel::TimedLabel,
}

impl Case {
    /// A handler that uses its input in the first instruction after the row.
    fn new(define: impl FnOnce(&mut ExecutablePlan) -> InputDef) -> Self {
        Self::with(define, |_| vec![negate(VALUE)])
    }

    fn with(
        define: impl FnOnce(&mut ExecutablePlan) -> InputDef,
        body: impl FnOnce(&mut ExecutablePlan) -> Vec<Instruction>,
    ) -> Self {
        let mut labels = LabelDictionary::new();
        let review = IntegrityPattern::PolicyCertified {
            policy_id: Some("review".into()),
            enforcer: None,
        };
        let mut world = world(&labels);
        world.integrity.insert(
            FLOOR,
            Clearance::new(&make_principal(0, &[]), &[review], MemoPosition::default()),
        );
        let reviewed = labels
            .intern(Label {
                integrity: vec![IntegrityAtom::PolicyCertified {
                    policy_id: "review".into(),
                    enforcer: None,
                }],
                ..Default::default()
            })
            .unwrap();
        Self {
            plan: with_input(define, body),
            world,
            labels,
            reviewed,
        }
    }

    /// Runs the handler over `value` with an instruction that the reference
    /// does not have.
    fn run_here(&mut self, value: Datum) -> Result<usize, RunFault> {
        let verified = verify_plan(&self.plan).unwrap();
        let viewer = session(&self.labels, "reader", 0);
        let identity = SpaceIdentity::new(&[7; 32]);
        let (bindings, authority) = Default::default();
        let evaluator = Evaluator::new(
            &verified,
            &self.world,
            &viewer,
            &identity,
            &bindings,
            &authority,
        );
        let public = self.labels.public();
        let event = Datum::new(
            Value::Record([(KEY.0, Datum::new(Value::Int(1), public.clone()))].into()),
            public,
        );
        let run = evaluator
            .trace_handler(HANDLER, vec![event, value], 1, &mut self.labels, FUEL)
            .unwrap();
        run.result
            .map(|_| run.changes.len())
            .map_err(|error| error.fault)
    }

    /// Runs the handler over `value` here and in the reference, and returns
    /// the number of changes or the fault.
    fn run(&mut self, value: Datum) -> Result<usize, RunFault> {
        let verified = verify_plan(&self.plan).unwrap();
        let viewer = session(&self.labels, "reader", 0);
        let identity = SpaceIdentity::new(&[7; 32]);
        let (bindings, authority) = Default::default();
        let evaluator = Evaluator::new(
            &verified,
            &self.world,
            &viewer,
            &identity,
            &bindings,
            &authority,
        );
        let public = self.labels.public();
        let event = Datum::new(
            Value::Record([(KEY.0, Datum::new(Value::Int(1), public.clone()))].into()),
            public.clone(),
        );
        let args = vec![event, value];
        let mut reference = oracle_world(&self.world);
        for destination in [
            oracle::Destination::Membership(REL),
            oracle::Destination::Field(REL, KEY),
        ] {
            reference.destinations.insert(
                destination,
                oracle::WritePolicy {
                    ceiling: public.clone(),
                    integrity: None,
                },
            );
        }
        if self.world.inputs.contains_key(&INPUT) {
            reference.inputs.insert(INPUT, oracle_value(&args[1]));
        }
        let expected = oracle::interpret_handler(
            &self.plan,
            HANDLER,
            args.iter().map(oracle_value).collect(),
            &Environment {
                delegate: None,
                origin: Default::default(),
                world: &reference,
                clearance: viewer.clearance(),
                reader: None,
                library: &BTreeMap::new(),
                identity: &identity,
                ingress: 1,
            },
            &mut self.labels,
            FUEL,
        )
        .unwrap();
        let run = evaluator
            .trace_handler(HANDLER, args.clone(), 1, &mut self.labels, FUEL)
            .unwrap();
        assert_eq!(
            format!("{:?}", run.result),
            format!("{:?}", expected.result)
        );
        assert_eq!(
            format!("{:?}", run.changes),
            format!("{:?}", expected.changes)
        );
        assert_eq!(run.fuel_used, expected.fuel_used);
        let admitted = evaluator.handler(HANDLER, args, 1, &mut self.labels, FUEL);
        assert_eq!(admitted.is_ok(), run.result.is_ok());
        run.result
            .map(|_| run.changes.len())
            .map_err(|error| error.fault)
    }
}

#[test]
fn a_handler_does_not_use_an_input_without_the_required_integrity() {
    let mut case = Case::new(|_| required(INT));
    let (public, reviewed) = (case.labels.public(), case.reviewed.clone());
    assert_eq!(
        case.run(Datum::new(Value::Int(3), public.clone())),
        Err(RunFault::ReadRefused)
    );
    assert_eq!(case.run(Datum::new(Value::Int(3), reviewed)), Ok(1));
    case.plan.inputs.get_mut(&INPUT).unwrap().requires_integrity = None;
    assert_eq!(case.run(Datum::new(Value::Int(3), public)), Ok(1));
}

/// CFC 8.10.3: a requirement counts only for an input that is consumed.
#[test]
fn an_input_that_no_instruction_uses_needs_no_integrity() {
    let run = |way, used| {
        let mut case = Case::with(|_| required(INT), |plan| reach(plan, way, used));
        [case.labels.public(), case.reviewed.clone()]
            .map(|label| case.run(Datum::new(Value::Int(3), label)))
    };
    let runs = [Ok(1), Ok(1)];
    let refused = [Err(RunFault::ReadRefused), Ok(1)];
    let arm = |taken| Way::Arm { taken };
    for way in [Way::Same, arm(true), Way::Loop, Way::Local, Way::Call] {
        assert_eq!(run(way, false), runs, "{way:?}");
        assert_eq!(run(way, true), refused, "{way:?}");
    }
    assert_eq!(run(arm(false), true), runs);
    assert_eq!(run(Way::Return, true), refused);
}

#[test]
fn an_absent_optional_input_needs_no_integrity() {
    let mut case = Case::with(
        |plan| required(plan_type(plan, TypeDef::Optional { value: INT })),
        |plan| {
            let present = Operation::OptionalIsSome { value: VALUE };
            vec![instruction(Some(plan_type(plan, TypeDef::Bool)), present)]
        },
    );
    let (public, reviewed) = (case.labels.public(), case.reviewed.clone());
    let some = |label: &commonfabric_core_kernel::TimedLabel| {
        let value = Datum::new(Value::Int(3), label.clone());
        Datum::new(Value::Some(value), label.clone())
    };
    assert_eq!(
        case.run(Datum::new(Value::Undefined, public.clone())),
        Ok(1)
    );
    assert_eq!(case.run(some(&public)), Err(RunFault::ReadRefused));
    assert_eq!(case.run(some(&reviewed)), Ok(1));
}

#[test]
fn a_wish_is_checked_here_only_when_the_instance_binds_it() {
    let mut case = Case::new(|_| InputDef {
        wish: Some(WishSpec {
            source: WishSource::Home,
            name: "count".into(),
        }),
        ..required(INT)
    });
    let (public, reviewed) = (case.labels.public(), case.reviewed.clone());
    // The value of an unbound wish was checked when the wish resolved.
    assert_eq!(case.run(Datum::new(Value::Int(3), public.clone())), Ok(1));
    let row = key(&SpaceIdentity::new(&[7; 32]), 9);
    case.world.inputs.insert(INPUT, (row, KEY));
    assert_eq!(
        case.run(Datum::new(Value::Int(3), public)),
        Err(RunFault::ReadRefused)
    );
    assert_eq!(case.run(Datum::new(Value::Int(3), reviewed)), Ok(1));
}

/// A handler that asks first can commit without an input that it cannot use.
#[test]
fn a_handler_asks_whether_an_input_has_the_required_integrity() {
    let mut case = Case::with(
        |_| required(INT),
        |plan| {
            let bool = plan_type(plan, TypeDef::Bool);
            let question = Operation::Library {
                op: LibraryOpId::UNAVAILABLE,
                arguments: vec![VALUE],
                regex: None,
            };
            let arm = |instructions| {
                Box::new(Arm {
                    arguments: vec![VALUE],
                    body: Block {
                        parameters: vec![INT],
                        result: None,
                        instructions,
                        exit: Exit::Yield { value: None },
                    },
                })
            };
            let branch = Operation::If {
                condition: NEXT,
                yes: arm(vec![]),
                no: arm(vec![negate(ValueId(0))]),
            };
            vec![instruction(Some(bool), question), instruction(None, branch)]
        },
    );
    for label in [case.labels.public(), case.reviewed.clone()] {
        let input = Datum::new(Value::Int(3), label);
        assert_eq!(case.run_here(input), Ok(1));
    }
}

#[test]
fn a_refused_input_labels_the_outcome() {
    let mut case = Case::new(|_| required(INT));
    let private = case
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    let verified = verify_plan(&case.plan).unwrap();
    let viewer = session(&case.labels, "reader", 0);
    let identity = SpaceIdentity::new(&[7; 32]);
    let (bindings, authority) = Default::default();
    let evaluator = Evaluator::new(
        &verified,
        &case.world,
        &viewer,
        &identity,
        &bindings,
        &authority,
    );
    let public = case.labels.public();
    let event = Datum::new(
        Value::Record([(KEY.0, Datum::new(Value::Int(1), public.clone()))].into()),
        public,
    );
    let run = evaluator
        .trace_handler(
            HANDLER,
            vec![event, Datum::new(Value::Int(3), private.clone())],
            1,
            &mut case.labels,
            64,
        )
        .unwrap();
    let error = run.result.unwrap_err();
    assert_eq!(error.fault, RunFault::ReadRefused);
    for (reader, allowed) in [("reader", true), ("other", false)] {
        let reader = session(&case.labels, reader, 0);
        assert_eq!(
            case.labels.can_access_id(reader.clearance(), &error.label),
            Ok(allowed)
        );
    }
}
