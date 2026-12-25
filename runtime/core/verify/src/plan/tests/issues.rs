//! Calls that send an event: once, at a time or in each period.

use super::*;

const RULE: RuleId = RuleId(1);
const MARKER: RelationId = RelationId(RULE.0);
const ASK: QueryId = QueryId(1);
const SEND: HandlerId = HandlerId(2);
const VERB: VerbId = VerbId(1);

/// The types that only a plan with a call has.
struct Added {
    output: TypeId,
    optional_number: TypeId,
    optional_text: TypeId,
}

fn call(plan: &mut ExecutablePlan) -> &mut Operation {
    let function = plan.functions.last_mut().unwrap();
    &mut function.body.instructions[1].operation
}

fn options(plan: &mut ExecutablePlan) -> &mut IssueOptions {
    let Operation::Issue { options, .. } = call(plan) else {
        panic!("expected a call")
    };
    options
}

fn rule(plan: &mut ExecutablePlan) -> &mut RuleDef {
    plan.rules.get_mut(&RULE).unwrap()
}

/// Returns a plan with one call. Its event is the row that a filter reads, and
/// the filter keeps the rows whose event was not sent yet.
fn calls() -> (ExecutablePlan, Added) {
    let mut plan = query_fixture();
    let mut add = |ty| {
        plan.types.push(ty);
        TypeId(plan.types.len() as u32 - 1)
    };
    let optional = |ty| FieldType {
        optional: true,
        ..field(ty)
    };
    let output = add(TypeDef::Record {
        fields: PlanTable::from([
            (0, optional(STRING)),
            (1, field(BOOL)),
            (2, optional(STRING)),
        ]),
    });
    let bytes = add(TypeDef::Bytes);
    let types: PlanTable<_, _> = (0..12)
        .map(|slot| {
            let ty = match slot {
                3 | 4 | 6 | 8 | 9 => INT,
                11 => output,
                _ => bytes,
            };
            let ty = if slot >= 9 { optional(ty) } else { field(ty) };
            (FieldId(slot), ty)
        })
        .collect();
    let row = add(TypeDef::Row {
        fields: types.clone(),
    });
    let [optional_number, optional_text] =
        [NUMBER, STRING].map(|value| add(TypeDef::Optional { value }));
    let signature = add(TypeDef::Signature {
        parameters: vec![ROW],
        result: BOOL,
    });

    let mut marker = plan.relations[&RELATION].clone();
    let column = marker.fields[&FIELD].clone();
    marker.row_type = row;
    marker.fields = (types.into_iter())
        .map(|(id, ty)| {
            let column = FieldDef {
                ty,
                default: None,
                ..column.clone()
            };
            (id, column)
        })
        .collect();
    plan.relations.insert(MARKER, marker);

    let mut handler = plan.handlers[&RECEIVE].clone();
    handler.function = FunctionId(plan.functions.len() as u32);
    handler.bound = false;
    handler.exported_verb = Some(VERB);
    plan.interface.verbs.insert(
        VERB,
        ExportVerb {
            name: ExportName {
                current: "remind".into(),
                former: PlanKeys::new(),
            },
            handler: SEND,
            argument_row_type: ROW,
            result: UNIT,
            effects: handler.effects.clone(),
            caller_requirements: None,
            work: WorkCounts {
                rows_returned: false,
                changes_since_read: false,
                relations_scanned: Default::default(),
                reference_hops: 0,
                other_spaces: 0,
                first_result_round_trips: 0,
            },
        },
    );
    plan.handlers.insert(SEND, handler);
    let send = function(EVENT_SIG, vec![ROW], FunctionKind::Handler);
    plan.functions.push(send);

    let mut query = plan.queries[&QUERY].clone();
    query.nodes[1].operator = Operator::Filter {
        from: QueryEdge {
            node: NodeId(0),
            row_type: ROW,
        },
        predicate: FunctionId(plan.functions.len() as u32),
    };
    plan.queries.insert(ASK, query);
    plan.rules.insert(
        RULE,
        RuleDef {
            query: ASK,
            trigger: RuleTrigger::Change,
            handler: SEND,
            principal: RulePrincipal::Writer {
                site: SITE,
                scope: Scope::PerSpace,
                output,
                agent: false,
                ceiling: None,
            },
            mode: RuleMode::LatestState,
            budget: RuleBudget {
                fuel: 100,
                effects: 1,
                interval_seconds: 1,
            },
        },
    );

    // The parameter is value 0. Then come the key, the state and `pending`.
    let mut asks = function(signature, vec![ROW], FunctionKind::Pure);
    asks.effects.reads.relations.insert(RELATION);
    asks.effects.reads.fields.insert(FieldUse {
        relation: RELATION,
        field: FIELD,
    });
    asks.body.instructions = vec![
        instruction(
            Some(INT),
            Operation::RowGet {
                row: ValueId(0),
                field: FIELD,
            },
        ),
        instruction(
            Some(output),
            Operation::Issue {
                rule: RULE,
                event: ValueId(0),
                key: ValueId(1),
                options: IssueOptions {
                    owner: None,
                    at: None,
                },
            },
        ),
        instruction(
            Some(BOOL),
            Operation::RecordGet {
                record: ValueId(2),
                field: 1,
            },
        ),
    ];
    asks.body.exit = Exit::Return {
        value: Some(ValueId(3)),
    };
    plan.functions.push(asks);
    (
        plan,
        Added {
            output,
            optional_number,
            optional_text,
        },
    )
}

/// Gives the call the result of `time` as its time.
fn at(plan: &mut ExecutablePlan, time: Instruction) {
    let body = &mut plan.functions.last_mut().unwrap().body;
    let [_, state, pending] = body.instructions.as_mut_slice() else {
        panic!("expected three instructions")
    };
    let (Operation::Issue { options, .. }, Operation::RecordGet { record, .. }) =
        (&mut state.operation, &mut pending.operation)
    else {
        panic!("expected a call and its state")
    };
    options.at = Some(ValueId(2));
    *record = ValueId(3);
    body.instructions.insert(1, time);
    body.exit = Exit::Return {
        value: Some(ValueId(4)),
    };
}

/// Gives the call a constant as its time.
fn at_constant(plan: &mut ExecutablePlan, ty: TypeId, value: Literal) {
    let constant = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value { ty, value });
    at(
        plan,
        instruction(Some(ty), Operation::Constant { constant }),
    );
}

#[test]
fn a_call_names_a_rule_that_sends_and_has_its_types() {
    let (plan, Added { output, .. }) = calls();
    mutation(&plan, InvalidRule, |plan| {
        let Operation::Issue { rule, .. } = call(plan) else {
            panic!("expected a call")
        };
        *rule = RuleId(9);
    });
    mutation(&plan, OperandType, |plan| {
        let Operation::Issue { event, .. } = call(plan) else {
            panic!("expected a call")
        };
        *event = ValueId(1);
    });
    mutation(&plan, OperandType, |plan| {
        options(plan).owner = Some(ValueId(1));
    });
    mutation(&plan, InvalidRule, |plan| {
        rule(plan).trigger = RuleTrigger::Freshness { seconds: 1 };
    });
    mutation(&plan, InvalidRule, |plan| {
        rule(plan).budget.effects = 0;
    });
    mutation(&plan, InvalidRule, |plan| {
        let marker = plan.relations.get_mut(&MARKER).unwrap();
        marker.scope = Scope::PerUser;
    });
    mutation(&plan, InvalidRule, |plan| {
        let TypeDef::Record { fields } = &mut plan.types[output.0 as usize] else {
            panic!("expected a record")
        };
        fields.remove(&0);
    });
}

#[test]
fn a_time_of_a_call_is_a_number_that_can_be_missing() {
    let (plan, added) = calls();
    let number = Literal::Number {
        value: Number::new(1.0),
    };
    for (ty, value) in [(INT, Literal::Int { value: 1 }), (NUMBER, number)] {
        let mut plan = plan.clone();
        at_constant(&mut plan, ty, value);
        verify_plan(&plan).unwrap();
    }
    let missing = |ty| instruction(Some(ty), Operation::OptionalNone);
    let mut never = plan.clone();
    at(&mut never, missing(added.optional_number));
    verify_plan(&never).unwrap();

    mutation(&plan, OperandType, |plan| {
        at(plan, missing(added.optional_text));
    });
    mutation(&plan, OperandType, |plan| {
        at_constant(plan, BOOL, Literal::Bool { value: true });
    });
    mutation(&plan, OperandType, |plan| {
        options(plan).at = Some(ValueId(0))
    });
}

#[test]
fn a_period_is_positive_and_belongs_to_the_space() {
    let (mut plan, _) = calls();
    rule(&mut plan).trigger = RuleTrigger::Schedule { minutes: 60 };
    // The longest period whose milliseconds are an exact number.
    let longest = (1 << 53) / 60_000;
    for minutes in [1, longest] {
        let mut plan = plan.clone();
        rule(&mut plan).trigger = RuleTrigger::Schedule { minutes };
        verify_plan(&plan).unwrap();
    }
    for minutes in [0, longest + 1, u64::MAX] {
        mutation(&plan, InvalidRule, |plan| {
            rule(plan).trigger = RuleTrigger::Schedule { minutes };
        });
    }
    mutation(&plan, InvalidRule, |plan| {
        options(plan).at = Some(ValueId(1));
    });
    mutation(&plan, InvalidRule, |plan| {
        options(plan).owner = Some(ValueId(1));
    });
    mutation(&plan, InvalidRule, |plan| {
        let RulePrincipal::Writer { scope, .. } = &mut rule(plan).principal else {
            panic!("expected a call")
        };
        *scope = Scope::PerUser;
        plan.relations.get_mut(&MARKER).unwrap().scope = Scope::PerUser;
    });
}
