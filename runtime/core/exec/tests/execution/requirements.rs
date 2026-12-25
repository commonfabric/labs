//! A requirement for integrity on an optional value and on a union. Only the
//! evidence of the value inside counts, and not that of what is around it.

use super::{
    authorship::{author, differential},
    *,
};
use commonfabric_core_exec::eval::EventOrigin;
use commonfabric_core_kernel::{IntegrityAtom, IntegrityPattern, TimedLabel};

const FLOOR: PolicyId = PolicyId(0);
const ARGUMENT: InputId = InputId(0);

#[derive(Clone, Copy, Debug)]
enum Wrapper {
    None,
    Optional,
    Union,
    /// An optional union.
    Both,
}

const WRAPPERS: [Wrapper; 4] = [
    Wrapper::None,
    Wrapper::Optional,
    Wrapper::Union,
    Wrapper::Both,
];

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
            Self::Both => {
                let value = Self::Union.ty(plan);
                plan_type(plan, TypeDef::Optional { value })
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
            Self::Both => {
                let value = Self::Union.wrap(inner, own.clone());
                Datum::new(Value::Some(value), own)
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
fn public(labels: &mut LabelDictionary, certified: bool) -> TimedLabel {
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
fn private(labels: &mut LabelDictionary, certified: bool) -> TimedLabel {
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
        let inner = Datum::new(Value::Int(17), private(&mut labels, true));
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

/// Who may know what the part with the input `value` gives for a viewer, as a
/// result or as a refusal.
fn outcome(
    wrapper: Wrapper,
    name: &str,
    value: impl FnOnce(&mut LabelDictionary) -> Datum,
) -> Result<Vec<Vec<Atom>>, Vec<Vec<Atom>>> {
    let (plan, query, reader) = part(wrapper);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, name, 0);
    let identity = SpaceIdentity::new(&[44; 32]);
    let mut world = certified_world(&labels);
    let value = value(&mut labels);
    let position = (query, ParameterId(1));
    world.query_parameters.insert(position, value);
    let (bindings, writers) = Default::default();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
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
    assert_eq!(found, expected, "{wrapper:?} {name}");
    found
}

/// Where there is no value, there is nothing to prove. That is not evidence: a
/// test of the same floor is false.
#[test]
fn an_absent_value_meets_a_requirement_and_has_no_evidence() {
    for wrapper in [Wrapper::Optional, Wrapper::Both] {
        let (plan, query, reader) = part(wrapper);
        let verified = verify_plan(&plan).unwrap();
        let mut labels = LabelDictionary::new();
        let viewer = session(&labels, "reader", 0);
        let identity = SpaceIdentity::new(&[44; 32]);
        let mut world = certified_world(&labels);
        let value = Datum::new(Value::Undefined, private(&mut labels, false));
        let position = (query, ParameterId(1));
        world.query_parameters.insert(position, value);
        let (bindings, writers) = Default::default();
        let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
        let output = assert_query_matches(&evaluator, query, reader, &[], &mut labels);
        assert_eq!(output.len(), 1, "{wrapper:?}");
        assert_eq!(*output[0].field(KEY).unwrap().value, Value::Undefined);
        let met = output[0].field(COUNT).unwrap();
        assert_eq!(*met.value, Value::Bool(false), "{wrapper:?}");
    }
}

/// Somebody who may not read an input does not learn that it is absent.
#[test]
fn the_absence_of_a_private_value_stays_private() {
    let secret = vec![vec![Atom::User("reader".into())]];
    for wrapper in [Wrapper::Optional, Wrapper::Both] {
        for name in ["reader", "outsider"] {
            let absent = outcome(wrapper, name, |labels| {
                Datum::new(Value::Undefined, private(labels, false))
            });
            let present = outcome(wrapper, name, |labels| {
                let inner = Datum::new(Value::Int(17), private(labels, true));
                wrapper.wrap(inner, private(labels, false))
            });
            assert_eq!(absent, present, "{wrapper:?} {name}");
            let (Ok(readers) | Err(readers)) = absent;
            assert_eq!(readers, secret, "{wrapper:?} {name}");
        }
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
            outcome(wrapper, name, |labels| {
                let inner = Datum::new(Value::Int(17), private(labels, certified));
                wrapper.wrap(inner, public(labels, around))
            })
        });
        let private = vec![vec![Atom::User("reader".into())]];
        if !certified {
            assert_eq!(refusals[0], Err(private), "{name}");
        }
        for (refusal, wrapper) in refusals.iter().zip(WRAPPERS) {
            assert_eq!(*refusal, refusals[0], "{wrapper:?} {certified} {name}");
        }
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
            let inner = Datum::new(Value::Int(17), private(&mut labels, certified));
            let value = wrapper.wrap(inner, public(&mut labels, around));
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

/// Runs a function in the engine and in the reference with the policy `FLOOR`.
fn compared(
    plan: &ExecutablePlan,
    function: FunctionId,
    args: Vec<Datum>,
    labels: &mut LabelDictionary,
) -> Datum {
    let verified = verify_plan(plan).unwrap();
    let viewer = session(labels, "reader", 0);
    let identity = SpaceIdentity::new(&[44; 32]);
    let world = certified_world(labels);
    let (bindings, writers) = Default::default();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &writers);
    let expected = oracle_run(&evaluator, function, &args, labels);
    let run = evaluator.function(function, args, labels, 1_000_000);
    let run = run.unwrap();
    assert_eq!(run.fuel_used, expected.fuel_used);
    let result = run.result.unwrap();
    assert_eq!(oracle_value(&result), expected.result.unwrap());
    result
}

/// A secret can decide which of two public values a union holds, before the
/// union becomes an optional value.
#[test]
fn an_answer_is_as_private_as_a_choice_between_the_wrappers() {
    for certified in [true, false] {
        let mut plan = plan();
        let ty = Wrapper::Both.ty(&mut plan);
        let boolean = plan_type(&mut plan, TypeDef::Bool);
        let mut body = PureBody::new(vec![ty]);
        let (value, requirement) = (ValueId(0), FLOOR);
        let meets = body.add(boolean, Operation::LabelMeets { value, requirement });
        let function = body.finish(&mut plan, boolean, meets);
        let mut labels = LabelDictionary::new();
        let inner = Datum::new(Value::Int(17), public(&mut labels, certified));
        let choice = Wrapper::Union.wrap(inner, private(&mut labels, false));
        let value = Wrapper::Optional.wrap(choice, labels.public());
        let answer = compared(&plan, function, vec![value], &mut labels);
        assert_eq!(*answer.value, Value::Bool(certified));
        let readers = labels.resolve(&answer.label).unwrap().confidentiality();
        assert_eq!(readers, [vec![Atom::User("reader".into())]], "{certified}");
    }
}

/// An optional value holds the list itself, and not a copy of it.
#[test]
fn a_list_that_changes_inside_an_optional_value_is_tested_as_it_is() {
    for certified in [true, false] {
        let mut plan = plan();
        let list = plan_type(&mut plan, TypeDef::Array { element: INT });
        let optional = plan_type(&mut plan, TypeDef::Optional { value: list });
        let boolean = plan_type(&mut plan, TypeDef::Bool);
        let mut body = PureBody::new(vec![INT, INT]);
        let elements = vec![ValueId(0)];
        let array = body.add(list, Operation::ArrayNew { elements });
        let value = body.add(optional, Operation::OptionalSome { value: array });
        let added = ValueId(1);
        body.add(
            INT,
            Operation::ArrayPush {
                array,
                value: added,
            },
        );
        let requirement = FLOOR;
        let meets = body.add(boolean, Operation::LabelMeets { value, requirement });
        let function = body.finish(&mut plan, boolean, meets);
        let mut labels = LabelDictionary::new();
        let args = [(1, true), (2, certified)].map(|(value, certified)| {
            Datum::new(Value::Int(value), public(&mut labels, certified))
        });
        let answer = compared(&plan, function, args.to_vec(), &mut labels);
        assert_eq!(*answer.value, Value::Bool(certified));
    }
}

/// `principalOf` names the author for whom a requirement is met, and nobody else.
/// The viewer is "alice".
#[test]
fn the_principal_of_an_optional_value_is_that_of_the_value_inside() {
    let mut plan = fixture();
    let string = plan_type(&mut plan, TypeDef::String);
    let optional = plan_type(&mut plan, TypeDef::Optional { value: string });
    let principal = plan_type(&mut plan, TypeDef::Principal);
    let result = plan_type(&mut plan, TypeDef::Optional { value: principal });
    let mut body = PureBody::new(vec![optional]);
    let found = body.add(
        result,
        Operation::PrincipalOf {
            values: vec![ValueId(0)],
            kind: atom_kind::AUTHORED_BY,
        },
    );
    let function = body.finish(&mut plan, result, found);
    for (inside, around, expected) in [
        (Some("alice"), None, Some("alice")),
        (Some("bob"), None, Some("bob")),
        (Some("bob"), Some("alice"), Some("bob")),
        (None, Some("alice"), None),
    ] {
        let mut labels = LabelDictionary::new();
        let [inside, around] = [inside, around].map(|name| {
            let integrity = name.map(author).into_iter().collect();
            let label = Label {
                integrity,
                ..Default::default()
            };
            labels.intern(label).unwrap()
        });
        let text = Datum::new(Value::Text("text".into()), inside);
        let value = Datum::new(Value::Some(text), around);
        let found = differential(&plan, function, vec![value], &mut labels).unwrap();
        let found = match &*found.value {
            Value::Some(found) => Some((*found.value).clone()),
            _ => None,
        };
        let expected = expected.map(|name| Value::Principal(name.into()));
        assert_eq!(found, expected);
    }
}
