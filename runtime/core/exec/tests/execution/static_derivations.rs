//! Replays the verifier's paired worlds as authenticated handlers and gestures.

use super::*;
use commonfabric_core_exec::eval::{DerivationCounters, ResultCounts};
use commonfabric_core_exec::runtime::{RunFault, Visible, VisibleRun};
use commonfabric_core_store::schema::Value as Stored;
use commonfabric_core_verify::InstalledPlan;

const ALICE: PolicyId = PolicyId(7);
const BOB: PolicyId = PolicyId(9);
const DATA: RelationId = RelationId(1);
const MAIN: FunctionId = FunctionId(1);
const REFS: TypeId = TypeId(9);
const BOOL: TypeId = TypeId(10);
const LINK: TypeId = TypeId(11);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Case {
    Read,
    Membership,
    Branch,
    Loop,
    Helper,
    Multiple,
    Write,
    Order,
}

fn declared(policy: PolicyId) -> LabelExpr {
    LabelExpr::Declared { policy }
}

fn policy(name: &str) -> PolicyDef {
    PolicyDef {
        confidentiality: Confidentiality {
            clauses: [PolicyClause {
                alternatives: [PolicyAtom {
                    kind: atom_kind::USER,
                    parameters: vec![AtomParameter::Principal { value: name.into() }],
                    guards: Default::default(),
                    evidence: Default::default(),
                }]
                .into(),
            }]
            .into(),
        },
        integrity: IntegrityExpr::None,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    }
}

fn scenario(case: Case, strict: bool) -> ExecutablePlan {
    let mut plan = fixture();
    plan.policies = [(ALICE, policy("alice")), (BOB, policy("bob"))].into();
    plan.types.extend([
        TypeDef::Array { element: LINK },
        TypeDef::Bool,
        TypeDef::Reference {
            kind: RefKind::RowRef { row_type: GROUP },
        },
    ]);
    let mut data = plan.relations[&REL].clone();
    let mut public = policy("alice");
    public.confidentiality.clauses.clear();
    plan.policies.insert(PolicyId(1), public);
    let button = plan.relations.get_mut(&REL).unwrap();
    button.policies.existence = Some(PolicyId(1));
    button.fields.get_mut(&KEY).unwrap().floor = Some(PolicyId(1));
    data.policies.existence = Some(PolicyId(1));
    data.row_type = GROUP;
    let mut column = data.fields[&KEY].clone();
    for (field, policy) in [(KEY, ALICE), (COUNT, BOB)] {
        column.floor = Some(policy);
        column.write_ceiling = Some(policy);
        data.fields.insert(field, column.clone());
    }
    if matches!(case, Case::Membership | Case::Order) {
        data.policies.existence = Some(ALICE);
    }
    plan.relations.insert(DATA, data);
    plan.types[6] = TypeDef::Signature {
        parameters: vec![ROW],
        result: INT,
    };
    plan.constants.extend([0, 1].map(|value| Constant::Value {
        ty: INT,
        value: Literal::Int { value },
    }));
    let integer = |i: u32| {
        instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(i + 1),
            },
        )
    };
    let read = |field| {
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(3),
                field,
            },
        )
    };
    let mut effects = EffectSummary::default();
    effects.reads.relations.insert(DATA);
    let field = |field| FieldUse {
        relation: DATA,
        field,
    };
    let mut body = vec![instruction(
        Some(REFS),
        Operation::RowScan { relation: DATA },
    )];
    if case == Case::Membership {
        body.push(instruction(
            Some(INT),
            Operation::ArrayLen { array: ValueId(1) },
        ));
    } else {
        effects.reads.fields.insert(field(KEY));
        body.extend([
            integer(0),
            instruction(
                Some(LINK),
                Operation::ArrayGet {
                    array: ValueId(1),
                    index: ValueId(2),
                    out_of_range: OutOfRange::Fault,
                },
            ),
            read(KEY),
        ]);
    }
    match case {
        Case::Multiple => {
            effects.reads.fields.insert(field(COUNT));
            body.extend([
                read(COUNT),
                instruction(
                    Some(INT),
                    Operation::IntArithmetic {
                        op: Arithmetic::Add,
                        left: ValueId(4),
                        right: ValueId(5),
                    },
                ),
            ]);
        }
        Case::Branch | Case::Loop | Case::Write => {
            body.push(instruction(
                Some(BOOL),
                Operation::IntCompare {
                    op: Comparison::Equal,
                    left: ValueId(4),
                    right: ValueId(2),
                },
            ));
            let arm = |id| {
                Box::new(Arm {
                    arguments: vec![],
                    body: Block {
                        parameters: vec![],
                        result: Some(INT),
                        instructions: vec![integer(id)],
                        exit: Exit::Yield {
                            value: Some(ValueId(0)),
                        },
                    },
                })
            };
            let operation = if case == Case::Loop {
                Operation::Loop {
                    initial: vec![ValueId(5)],
                    body: Box::new(Block {
                        parameters: vec![BOOL],
                        result: Some(INT),
                        instructions: vec![integer(1)],
                        exit: Exit::BranchIf {
                            condition: ValueId(0),
                            yes: Branch {
                                depth: 0,
                                kind: BranchKind::Leave,
                                arguments: vec![ValueId(1)],
                            },
                            no: Branch {
                                depth: 0,
                                kind: BranchKind::Continue,
                                arguments: vec![ValueId(0)],
                            },
                        },
                    }),
                }
            } else {
                Operation::If {
                    condition: ValueId(5),
                    yes: arm(1),
                    no: arm(0),
                }
            };
            body.push(instruction(Some(INT), operation));
            if case == Case::Write {
                effects.writes.insert(field(KEY));
                let site = InstructionSite {
                    function: MAIN,
                    block_path: vec![],
                    instruction: body.len() as u32,
                };
                for target in [
                    LabelTarget::SinkValue { site: site.clone() },
                    LabelTarget::SinkDestination { site: site.clone() },
                    LabelTarget::SinkBranch { site },
                ] {
                    plan.labels.insert(target, declared(ALICE));
                }
                body.push(instruction(
                    None,
                    Operation::RowSet {
                        row: ValueId(3),
                        field: KEY,
                        value: ValueId(6),
                    },
                ));
            }
        }
        _ => {}
    }
    let mut result = body.iter().filter(|i| i.result.is_some()).count() as u32;
    if case == Case::Helper {
        let mut callee = plan.functions[1].clone();
        callee.signature = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Signature {
            parameters: vec![],
            result: INT,
        });
        callee.body.parameters.clear();
        callee.effects = effects.clone();
        callee.body.instructions = vec![
            instruction(Some(REFS), Operation::RowScan { relation: DATA }),
            integer(0),
            instruction(
                Some(LINK),
                Operation::ArrayGet {
                    array: ValueId(0),
                    index: ValueId(1),
                    out_of_range: OutOfRange::Fault,
                },
            ),
            instruction(
                Some(INT),
                Operation::RowGet {
                    row: ValueId(2),
                    field: KEY,
                },
            ),
        ];
        callee.body.exit = Exit::Return {
            value: Some(ValueId(3)),
        };
        plan.functions.push(callee);
        plan.functions[1].calls.insert(FunctionId(3));
        body = vec![instruction(
            Some(INT),
            Operation::Call {
                function: FunctionId(3),
                arguments: vec![],
            },
        )];
        result = 1;
    }
    let main = &mut plan.functions[1];
    main.body.instructions = body;
    main.body.exit = Exit::Return {
        value: Some(ValueId(result)),
    };
    main.result_label = if strict || case == Case::Multiple {
        LabelExpr::Join {
            terms: vec![declared(ALICE), declared(BOB)],
        }
    } else {
        declared(ALICE)
    };
    plan.views.get_mut(&VIEW).unwrap().label = main.result_label.clone();
    main.effects = effects.clone();
    // The authenticated entry has a dynamic event. Its callee reads only
    // fixed fields, so its result can use a verified bound.
    let mut entry = main.clone();
    entry.calls = [MAIN].into();
    entry.result_label = LabelExpr::Dynamic;
    entry.body.instructions = vec![instruction(
        Some(INT),
        Operation::Call {
            function: MAIN,
            arguments: vec![ValueId(0)],
        },
    )];
    entry.body.exit = Exit::Return {
        value: Some(ValueId(1)),
    };
    let handler = plan.handlers.get_mut(&HANDLER).unwrap();
    handler.function = FunctionId(plan.functions.len() as u32);
    plan.functions.push(entry);
    handler.effects = effects.clone();
    handler.result = INT;
    let verb = plan.interface.verbs.get_mut(&VerbId(0)).unwrap();
    verb.effects = effects;
    verb.result = INT;
    plan
}

fn replay(
    plan: &ExecutablePlan,
    case: Case,
    bit: u8,
    depth: u8,
) -> (VisibleRun, VisibleRun, VisibleRun, Vec<Change>) {
    let mut first = baseline(plan);
    let installed = InstalledPlan::install(&first.plans[0].bytes, first.subscription.plan).unwrap();
    let verified = installed.verified();
    assert_eq!(
        verified.function_labels(MAIN),
        Some(plan.functions[1].result_label.clone()),
        "{case:?}"
    );
    assert_eq!(verified.view_label(VIEW), verified.function_labels(MAIN));
    let entry = plan.handlers[&HANDLER].function;
    if entry != MAIN {
        assert_eq!(verified.function_labels(entry), Some(LabelExpr::Dynamic));
    }
    // The handler's incoming control label still participates at writes.
    for target in plan.labels.keys() {
        assert_eq!(verified.site_label(target), Some(LabelExpr::Dynamic));
    }
    first.policy.access.facts = vec![Atom::User("alice".into()), Atom::User("bob".into())];
    first.policy.access.display = first.policy.access.facts.clone();
    let count = match case {
        Case::Membership => bit,
        Case::Order => 2,
        _ => 1,
    };
    for i in 0..count {
        let mut row = confirmed(i + 2, 1);
        row.relation = DATA;
        let value = if case == Case::Order { i } else { bit };
        row.row.fields = [
            (KEY.0, Stored::Int(value.into())),
            (COUNT.0, Stored::Int(1)),
        ]
        .into();
        row.row.field_labels = [(KEY.0, 1), (COUNT.0, 2)].into();
        if matches!(case, Case::Membership | Case::Order) {
            row.row.labels.existence = 1;
            row.row.occurrence = Some(u64::from(i ^ bit).to_be_bytes().to_vec());
        }
        first.rows.push(row);
    }
    let mut labels = LabelDictionary::new();
    let classes = [(1, "alice"), (2, "bob")].map(|(id, name)| {
        (
            id,
            Label {
                confidentiality: vec![vec![Atom::User(name.into())]],
                integrity: vec![],
            },
        )
    });
    let dictionary = classes
        .clone()
        .map(|(id, label)| (id, labels.intern(label).unwrap()))
        .into();
    let world = materialize(
        &first.policy,
        plan,
        first.rows.clone(),
        &mut labels,
        &dictionary,
    )
    .unwrap();
    let (reader, _) = first.policy.session(&first.session, 0, &labels).unwrap();
    let mut arg = Datum::new(
        Value::Record([(KEY.0, Datum::new(Value::Int(7), labels.public()))].into()),
        labels.public(),
    );
    let counters = DerivationCounters::default();
    let identity = SpaceIdentity::new(&[8; 32]);
    let bindings = Default::default();
    let authority = Default::default();
    let mut evaluator =
        Evaluator::new(&verified, &world, &reader, &identity, &bindings, &authority);
    evaluator.derivations = Some(&counters);
    let run = evaluator
        .trace_handler(HANDLER, vec![arg.clone()], 1, &mut labels, 128)
        .unwrap();
    let admitted = evaluator.run_handler(HANDLER, vec![arg.clone()], 1, &mut labels, 128);
    assert_eq!(run.changes.len(), usize::from(case == Case::Write));
    let exhausted = case == Case::Loop && bit == 1;
    let bound = verified.function_labels(MAIN).unwrap();
    let resolved = if exhausted || bound == LabelExpr::Dynamic {
        0
    } else {
        2
    };
    // The trusted trace resolves a bound, while only admission can reuse a check.
    let reused = u64::from(resolved != 0 && (bound == declared(ALICE) || case == Case::Multiple));
    for index in 0..plan.functions.len() {
        let function = FunctionId(index as u32);
        let expected = if function == MAIN {
            ResultCounts { resolved, reused }
        } else {
            ResultCounts::default()
        };
        assert_eq!(
            counters.function(function),
            expected,
            "{case:?} bit={bit}, {bound:?}, {function:?}"
        );
    }
    if exhausted {
        assert_eq!(admitted, Err(Refusal::Refused));
        assert_eq!(
            run.result.as_ref().unwrap_err().fault,
            RunFault::FuelExhausted
        );
        assert_eq!(run.fuel_used, 128);
    } else {
        assert_eq!(admitted.unwrap(), run);
        let expected = match case {
            Case::Write | Case::Branch | Case::Loop => 1 - bit,
            Case::Multiple => 1 + bit,
            _ => bit,
        };
        assert_eq!(
            *run.result.as_ref().unwrap().value,
            Value::Int(expected.into())
        );
    }
    let public = session(&labels, "public", 0);
    let low = run.visible_to(public.clearance(), &mut labels).unwrap();
    assert_eq!(low.outcome, Visible::Refused);
    assert_eq!(low.fuel, Visible::Refused);
    assert!(low.changes.is_empty());
    let alice = session(&labels, "alice", 0);
    let partial = run.visible_to(alice.clearance(), &mut labels).unwrap();
    let high = run.visible_to(reader.clearance(), &mut labels).unwrap();
    assert_eq!(
        partial,
        if case == Case::Multiple {
            low.clone()
        } else {
            high.clone()
        }
    );

    // Work done after a matched return can make the final fuel label stricter.
    if case == Case::Read && depth == 2 {
        let late = Datum::new(
            Value::Record(
                [(
                    KEY.0,
                    Datum::new(Value::Int(7), world.policies[&BOB].clone()),
                )]
                .into(),
            ),
            labels.public(),
        );
        let limited = Evaluator::new(&verified, &world, &alice, &identity, &bindings, &authority);
        assert_eq!(
            limited.run_handler(HANDLER, vec![late.clone()], 1, &mut labels, 128),
            Err(Refusal::Refused)
        );
        let private = evaluator
            .run_handler(HANDLER, vec![late], 1, &mut labels, 128)
            .unwrap();
        assert_ne!(private.fuel_label, run.fuel_label);
        assert_eq!(
            counters.function(MAIN),
            ResultCounts {
                resolved: resolved + u64::from(bound != LabelExpr::Dynamic),
                reused
            }
        );
    }
    // The forwarding call observes its argument even when the callee ignores it.
    if case == Case::Read && entry != MAIN && bound == declared(ALICE) {
        arg.label = world.policies[&BOB].clone();
        let private = evaluator
            .run_handler(HANDLER, vec![arg], 1, &mut labels, 128)
            .unwrap();
        assert_eq!(
            private.visible_to(alice.clearance(), &mut labels).unwrap(),
            low
        );
        assert_eq!(
            counters.function(MAIN),
            ResultCounts {
                resolved: if depth == 2 { 4 } else { 3 },
                reused: 1
            }
        );
    }
    // The button reads only public data. Removing the display grants
    // isolates the static view check from the handler's dynamic checks.
    let restricted = verified.view_label(VIEW).unwrap() != LabelExpr::Dynamic;
    let mut sub = request(&verified, reader.clone());
    sub.display = public.clearance().clone();
    let delivery = SubscriptionManager::default()
        .subscribe(
            1,
            sub,
            &Evaluator::new(
                &verified,
                &world,
                &reader,
                &SpaceIdentity::new(&[8; 32]),
                &Default::default(),
                &Default::default(),
            ),
            &mut labels,
            &mut Default::default(),
            65536,
        )
        .unwrap();
    assert_eq!(delivery.deltas == [Delta::Refused], restricted);
    let mut limited = first.clone();
    limited.policy.access.display.clear();
    let mut blocked = BrowserCore::default();
    blocked
        .first_with_labels(limited, classes.clone().into())
        .unwrap();
    let paint = blocked.tick(0.0).unwrap();
    assert_eq!(
        matches!(paint.changes.as_slice(), [Change::ViewRefused { subscription }] if *subscription == first.subscription.id),
        restricted
    );
    let mut browser = BrowserCore::default();
    browser.first_with_labels(first, classes.into()).unwrap();
    let instance = hole(&browser.tick(0.0).unwrap(), 1);
    let gesture = Gesture {
        instance: InstanceRef::Explicit(instance),
        binding: 0,
        event_type: "click".into(),
        handles: Default::default(),
        payload: Default::default(),
    };
    let submitted = browser.submit(gesture, 0.0).unwrap();
    if exhausted {
        assert!(submitted.event.is_none());
        let text = "The handler reached the fuel limit (1000000).".into();
        assert_eq!(submitted.render.changes, [Change::Threw { text }]);
    } else {
        assert_eq!(submitted.event.unwrap().handler, HANDLER);
    }
    (low, high, partial, submitted.render.changes)
}

#[test]
fn paired_worlds_replay_verified_and_dynamic_handlers_and_browser_gestures() {
    for case in [
        Case::Read,
        Case::Membership,
        Case::Branch,
        Case::Loop,
        Case::Helper,
        Case::Multiple,
        Case::Write,
        Case::Order,
    ] {
        for depth in [0, 1, 2] {
            let build = |strict| {
                let mut plan = scenario(case, strict);
                if depth == 0 {
                    plan.handlers.get_mut(&HANDLER).unwrap().function = MAIN;
                    plan.functions.pop();
                } else if depth == 2 {
                    let handler = plan.handlers.get_mut(&HANDLER).unwrap();
                    let mut wrapper = plan.functions[handler.function.0 as usize].clone();
                    wrapper.calls = [handler.function].into();
                    wrapper.effects.reads.relations.insert(REL);
                    wrapper.effects.reads.fields.insert(FieldUse {
                        relation: REL,
                        field: KEY,
                    });
                    handler.effects = wrapper.effects.clone();
                    plan.interface.verbs.get_mut(&VerbId(0)).unwrap().effects =
                        wrapper.effects.clone();
                    wrapper.body.instructions = vec![
                        instruction(
                            Some(INT),
                            Operation::Call {
                                function: handler.function,
                                arguments: vec![ValueId(0)],
                            },
                        ),
                        instruction(
                            Some(INT),
                            Operation::RowGet {
                                row: ValueId(0),
                                field: KEY,
                            },
                        ),
                    ];
                    wrapper.body.exit = Exit::Return {
                        value: Some(ValueId(1)),
                    };
                    handler.function = FunctionId(plan.functions.len() as u32);
                    plan.functions.push(wrapper);
                }
                plan
            };
            let mut dynamic = build(false);
            dynamic.functions[1].result_label = LabelExpr::Dynamic;
            dynamic.labels.clear();
            dynamic.views.get_mut(&VIEW).unwrap().label = LabelExpr::Dynamic;
            let reference = [0, 1].map(|bit| replay(&dynamic, case, bit, depth));
            assert_eq!(reference[0].0, reference[1].0);
            assert_ne!(reference[0].1, reference[1].1);
            for strict in [false, true] {
                let plan = build(strict);
                assert_eq!(
                    [0, 1].map(|bit| replay(&plan, case, bit, depth)),
                    reference,
                    "{case:?}, strict={strict}, depth={depth}"
                );
            }
        }
    }
}

#[test]
fn predicate_reuses_only_an_installed_and_resolved_result() {
    predicate_replay(false);
}

#[test]
fn predicate_reuses_an_exact_nested_result_after_further_computation() {
    predicate_replay(true);
}

fn predicate_replay(nested: bool) {
    let mut plan = scenario(Case::Read, false);
    scan_template(&mut plan, REL, ROW);
    let predicate = FunctionId(plan.functions.len() as u32);
    let mut definition = plan.functions[0].clone();
    definition.signature = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Signature {
        parameters: vec![ROW],
        result: BOOL,
    });
    definition.effects = EffectSummary::default();
    definition.body.instructions = vec![
        instruction(
            Some(INT),
            Operation::Constant {
                constant: ConstantId(0),
            },
        ),
        instruction(
            Some(BOOL),
            Operation::IntCompare {
                op: Comparison::Equal,
                left: ValueId(1),
                right: ValueId(1),
            },
        ),
    ];
    definition.body.exit = Exit::Return {
        value: Some(ValueId(2)),
    };
    plan.functions.push(definition.clone());
    let entry = if nested {
        definition.calls = [predicate].into();
        definition.result_label = LabelExpr::Dynamic;
        definition.body.instructions = vec![
            instruction(
                Some(BOOL),
                Operation::Call {
                    function: predicate,
                    arguments: vec![ValueId(0)],
                },
            ),
            instruction(Some(BOOL), Operation::Not { value: ValueId(1) }),
            instruction(Some(BOOL), Operation::Not { value: ValueId(2) }),
        ];
        definition.body.exit = Exit::Return {
            value: Some(ValueId(3)),
        };
        let entry = FunctionId(plan.functions.len() as u32);
        plan.functions.push(definition);
        entry
    } else {
        predicate
    };
    let query = QueryId(1);
    let filter = plan.queries.get_mut(&query).unwrap();
    filter.nodes.push(QueryNode {
        row_type: ROW,
        operator: Operator::Filter {
            from: filter.output.clone(),
            predicate: entry,
        },
    });
    filter.output.node = NodeId(1);
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[6; 32]);
    let reader = session(&labels, "reader", 0);
    let mut data = world(&labels);
    let public = PolicyId(1);
    data.policies.insert(public, labels.public());
    data.policies.insert(
        BOB,
        labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("bob".into())]],
                integrity: vec![],
            })
            .unwrap(),
    );
    for i in 0..3 {
        insert_ordered(
            &mut data,
            REL,
            &identity,
            &labels,
            i,
            [(KEY, Value::Int(i as i64))],
        );
    }
    let mut evaluate = |expression, available: bool, expected| {
        plan.labels.insert(
            LabelTarget::FunctionResult {
                function: predicate,
            },
            expression,
        );
        let verified = verify_plan(&plan).unwrap();
        let bindings = Default::default();
        let authority = Default::default();
        let mut evaluator =
            Evaluator::new(&verified, &data, &reader, &identity, &bindings, &authority);
        let counters = DerivationCounters::default();
        evaluator.derivations = Some(&counters);
        if !available {
            evaluator.policies = None;
        }
        let mut work = EvalCounters::default();
        let output = evaluator
            .query(query, &[], &mut labels, 1024, &mut work)
            .unwrap();
        assert_eq!(output.rows.len(), 3);
        assert_eq!(counters.function(predicate), expected);
        let rows = output
            .rows
            .into_iter()
            .map(|row| (row.id, row.record))
            .collect::<Vec<_>>();
        (rows, output.existence, work)
    };
    let dynamic = evaluate(LabelExpr::Dynamic, true, ResultCounts::default());
    assert_eq!(
        evaluate(
            LabelExpr::Param {
                parameter: ParameterId(0)
            },
            true,
            ResultCounts::default()
        ),
        dynamic
    );
    assert_eq!(
        evaluate(
            declared(public),
            true,
            ResultCounts {
                resolved: 3,
                reused: 3
            }
        ),
        dynamic
    );
    assert_eq!(
        evaluate(
            declared(BOB),
            true,
            ResultCounts {
                resolved: 3,
                reused: 0
            }
        ),
        dynamic
    );
    assert_eq!(
        evaluate(declared(public), false, ResultCounts::default()),
        dynamic
    );
}
