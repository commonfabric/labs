//! A requirement for integrity on an optional value and on a union. Only the
//! evidence of the value inside counts, and not that of what is around it.

use super::*;
use commonfabric_core_exec::eval::EventOrigin;
use commonfabric_core_kernel::{IntegrityAtom, IntegrityPattern};

const FLOOR: PolicyId = PolicyId(0);
const ARGUMENT: InputId = InputId(0);

#[derive(Clone, Copy, Debug)]
enum Wrapper {
    None,
    Optional,
    Union,
}

const WRAPPERS: [Wrapper; 3] = [Wrapper::None, Wrapper::Optional, Wrapper::Union];

impl Wrapper {
    fn ty(self, plan: &mut ExecutablePlan) -> TypeId {
        match self {
            Self::None => INT,
            Self::Optional => plan_type(plan, TypeDef::Optional { value: INT }),
            Self::Union => {
                let string = plan_type(plan, TypeDef::String);
                let cases = [(0, INT), (1, string)].into();
                plan_type(plan, TypeDef::Union { cases })
            }
        }
    }

    fn wrap(self, inner: Datum, own: TimedLabel) -> Datum {
        match self {
            Self::None => inner,
            Self::Optional => Datum::new(Value::Some(inner), own),
            Self::Union => {
                let value = Value::Union {
                    tag: 0,
                    payload: inner,
                };
                Datum::new(value, own)
            }
        }
    }
}

/// A plan whose policy `FLOOR` asks for the certificate "settings".
fn plan() -> ExecutablePlan {
    let mut plan = fixture();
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
    plan
}

fn certified_world(labels: &LabelDictionary) -> World {
    let mut world = world(labels);
    let required = [IntegrityPattern::PolicyCertified {
        policy_id: Some("settings".into()),
        enforcer: None,
    }];
    let floor = Clearance::new(&make_principal(0, &[]), &required, MemoPosition::default());
    world.integrity.insert(FLOOR, floor);
    world
}

/// The label of a public value.
fn public(labels: &LabelDictionary, certified: bool) -> TimedLabel {
    labels
        .intern(Label {
            integrity: certified.then(receipt).into_iter().collect(),
            ..Default::default()
        })
        .unwrap()
}

fn receipt() -> IntegrityAtom {
    IntegrityAtom::PolicyCertified {
        policy_id: "settings".into(),
        enforcer: None,
    }
}

/// The label of a value that only "reader" may read.
fn private(labels: &LabelDictionary, certified: bool) -> TimedLabel {
    labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            integrity: certified.then(receipt).into_iter().collect(),
        })
        .unwrap()
}

/// A part that shows its input, with the result of a test of the same floor.
fn part(wrapper: Wrapper) -> (ExecutablePlan, QueryId, FunctionId) {
    let mut plan = plan();
    let query = QueryId(1);
    let ty = wrapper.ty(&mut plan);
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    plan.inputs.insert(
        ARGUMENT,
        InputDef {
            wish: None,
            scope: None,
            ty,
            kind: InputKind::Value,
            default: None,
            requires_integrity: Some(FLOOR),
        },
    );
    let result = plan_type(
        &mut plan,
        TypeDef::Record {
            fields: [(0, field(ty)), (1, field(boolean))].into(),
        },
    );
    let results = plan_type(&mut plan, TypeDef::Array { element: result });
    let rows = plan_type(&mut plan, TypeDef::Array { element: ROW });
    let mut apply = PureBody::new(vec![rows, ty]);
    let meets = apply.add(
        boolean,
        Operation::LabelMeets {
            value: ValueId(1),
            requirement: FLOOR,
        },
    );
    let record = apply.add(
        result,
        Operation::RecordNew {
            fields: [ValueId(1), meets]
                .into_iter()
                .zip(0..)
                .map(|(value, field)| RecordEntry { field, value })
                .collect(),
        },
    );
    let output = apply.add(
        results,
        Operation::ArrayNew {
            elements: vec![record],
        },
    );
    let function = apply.finish(&mut plan, results, output);
    let parameter = ParameterId(1);
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![Parameter {
                id: parameter,
                ty,
                source: ParameterSource::Input { input: ARGUMENT },
            }],
            nodes: vec![
                QueryNode {
                    row_type: ROW,
                    operator: Operator::Scan { relation: REL },
                },
                QueryNode {
                    row_type: result,
                    operator: Operator::ApplyWithArguments {
                        sources: vec![edge(0, ROW)],
                        arguments: vec![QueryArgument::Parameter { id: parameter }],
                        function,
                        site: SiteId([32; 32]),
                    },
                },
            ],
            output: edge(1, result),
            viewer_dependent: false,
            inputs: [
                ViewInput::Relation { relation: REL },
                ViewInput::Binding { input: ARGUMENT },
            ]
            .into(),
            identity: ElementIdentity::Untraced,
            row_set_mode: RowSetMode::Strict,
            evaluation: Evaluation::Recompute,
            guards: vec![],
        },
    );
    let reader = query_reader(&mut plan, query);
    (plan, query, reader)
}

#[test]
fn a_part_accepts_the_evidence_inside_an_optional_value_or_a_union() {
    for wrapper in WRAPPERS {
        let (plan, query, reader) = part(wrapper);
        let verified = verify_plan(&plan).unwrap();
        let mut labels = LabelDictionary::new();
        let viewer = session(&labels, "reader", 0);
        let identity = SpaceIdentity::new(&[44; 32]);
        let mut world = certified_world(&labels);
        let inner = Datum::new(Value::Int(17), private(&labels, true));
        let value = wrapper.wrap(inner, labels.public());
        let position = (query, ParameterId(1));
        world.query_parameters.insert(position, value.clone());
        let (bindings, writers) = Default::default();
        let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
        let output = assert_query_matches(&evaluator, query, reader, &[], &mut labels);
        assert_eq!(output.len(), 1, "{wrapper:?}");
        assert_eq!(*output[0].field(KEY).unwrap().value, *value.value);
        let met = output[0].field(COUNT).unwrap();
        assert_eq!(*met.value, Value::Bool(true), "{wrapper:?}");
        // The answer tells something about a private value.
        let secret = labels.resolve(&met.label).unwrap().confidentiality();
        assert_eq!(secret, [vec![Atom::User("reader".into())]], "{wrapper:?}");
    }
}

/// The refusal of a private value is as private as the value, whether or not
/// a public wrapper is around it. Evidence of the wrapper does not change it.
#[test]
fn a_wrapper_does_not_make_the_refusal_of_a_private_value_public() {
    for (certified, name, around) in [
        (true, "outsider", false),
        (false, "outsider", false),
        (false, "reader", false),
        (false, "reader", true),
    ] {
        let refusals = WRAPPERS.map(|wrapper| {
            let (plan, query, reader) = part(wrapper);
            let verified = verify_plan(&plan).unwrap();
            let mut labels = LabelDictionary::new();
            let viewer = session(&labels, name, 0);
            let identity = SpaceIdentity::new(&[44; 32]);
            let mut world = certified_world(&labels);
            let inner = Datum::new(Value::Int(17), private(&labels, certified));
            let value = wrapper.wrap(inner, public(&labels, around));
            let position = (query, ParameterId(1));
            world.query_parameters.insert(position, value);
            let (bindings, writers) = Default::default();
            let evaluator =
                Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
            let run = evaluator.function(reader, vec![], &mut labels, 1_000_000);
            let found = run.unwrap().result.map(|value| value.label);
            let expected = oracle_run(&evaluator, reader, &[], &mut labels);
            let expected = expected.result.map(|value| value.label);
            let readers = |label: &TimedLabel| {
                let label = labels.resolve(label).unwrap();
                label.confidentiality().to_vec()
            };
            let found = found
                .map(|label| readers(&label))
                .map_err(|failure| readers(&failure.label));
            let expected = expected
                .map(|label| readers(&label))
                .map_err(|failure| readers(&failure.label));
            assert_eq!(found, expected, "{wrapper:?} {certified} {name}");
            found
        });
        let private = vec![vec![Atom::User("reader".into())]];
        if !certified {
            assert_eq!(refusals[0], Err(private), "{name}");
        }
        assert_eq!(refusals[1], refusals[0], "{certified} {name}");
        assert_eq!(refusals[2], refusals[0], "{certified} {name}");
    }
}

#[test]
fn a_handler_accepts_an_event_with_the_evidence_inside_an_optional_value_or_a_union() {
    for wrapper in WRAPPERS {
        for (certified, around) in [(true, false), (false, false), (false, true)] {
            let mut plan = plan();
            let ty = wrapper.ty(&mut plan);
            let required = FieldType {
                requires_integrity: Some(FLOOR),
                ..field(ty)
            };
            let fields = [(KEY, required)].into();
            let event = plan_type(&mut plan, TypeDef::Row { fields });
            let mut handler = plan.handlers[&HANDLER].clone();
            let mut function = plan.functions[handler.function.0 as usize].clone();
            function.effects = Default::default();
            function.body.parameters = vec![event];
            function.body.instructions.clear();
            function.signature = plan_type(
                &mut plan,
                TypeDef::Signature {
                    parameters: vec![event],
                    result: UNIT,
                },
            );
            handler.exported_verb = None;
            handler.bound = false;
            handler.argument_row_type = event;
            handler.effects = Default::default();
            handler.state.clear();
            handler.function = FunctionId(plan.functions.len() as u32);
            plan.functions.push(function);
            let id = HandlerId(1);
            plan.handlers.insert(id, handler);

            let verified = verify_plan(&plan).unwrap();
            let mut labels = LabelDictionary::new();
            let viewer = session(&labels, "reader", 0);
            let identity = SpaceIdentity::new(&[1; 32]);
            let world = certified_world(&labels);
            let trigger = labels.public();
            let (bindings, writers) = Default::default();
            let mut evaluator =
                Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
            evaluator.origin = EventOrigin::Engine;
            evaluator.trigger = Some(&trigger);
            let inner = Datum::new(Value::Int(17), private(&labels, certified));
            let value = wrapper.wrap(inner, public(&labels, around));
            let event = Datum::new(Value::Record([(KEY.0, value)].into()), labels.public());
            let result = evaluator.handler(id, vec![event], 1, &mut labels, 65536);
            let expected = if certified {
                Ok(())
            } else {
                Err(Refusal::Refused)
            };
            assert_eq!(result.map(|_| ()), expected, "{wrapper:?} {certified}");
        }
    }
}
