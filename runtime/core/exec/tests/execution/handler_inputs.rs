//! Runs a handler over a state input whose declaration requires an integrity.

use super::*;
use commonfabric_core_kernel::{IntegrityAtom, IntegrityPattern};

const INPUT: InputId = InputId(5);
const FLOOR: PolicyId = PolicyId(0);

/// The fixture's handler with a second parameter of type `ty`, which the body
/// does not read.
fn with_input(define: impl FnOnce(&mut ExecutablePlan) -> InputDef) -> ExecutablePlan {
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
    let handler = plan.handlers.get_mut(&HANDLER).unwrap();
    handler.state.insert(ParameterId(1), INPUT);
    let function = &mut plan.functions[handler.function.0 as usize];
    function.signature = signature;
    function.body.parameters.push(ty);
    plan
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
    fn new(define: impl FnOnce(&mut ExecutablePlan) -> InputDef) -> Self {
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
            plan: with_input(define),
            world,
            labels,
            reviewed,
        }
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
            64,
        )
        .unwrap();
        let run = evaluator
            .trace_handler(HANDLER, args.clone(), 1, &mut self.labels, 64)
            .unwrap();
        assert_eq!(
            format!("{:?}", run.result),
            format!("{:?}", expected.result)
        );
        assert_eq!(
            format!("{:?}", run.changes),
            format!("{:?}", expected.changes)
        );
        let admitted = evaluator.handler(HANDLER, args, 1, &mut self.labels, 64);
        assert_eq!(admitted.is_ok(), run.result.is_ok());
        run.result
            .map(|_| run.changes.len())
            .map_err(|error| error.fault)
    }
}

#[test]
fn a_handler_does_not_run_over_an_input_without_the_required_integrity() {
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

#[test]
fn an_absent_optional_input_needs_no_integrity() {
    let mut case = Case::new(|plan| required(plan_type(plan, TypeDef::Optional { value: INT })));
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
