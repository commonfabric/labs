//! Requests that a function computes, and the queries that read their replies.

use super::*;

const RULE: RuleId = RuleId(1);
const REPLIES: RelationId = RelationId(RULE.0);
const ASK: QueryId = QueryId(1);
const SEND: HandlerId = HandlerId(2);

fn ask(plan: &mut ExecutablePlan) -> &mut Function {
    plan.functions.last_mut().unwrap()
}

/// Returns a plan whose view leaves out rows, and whose filter asks for the
/// reply to each row. Policy lets the view leave out rows, but not replies.
fn requests() -> ExecutablePlan {
    let mut plan = query_fixture();
    let add = |plan: &mut ExecutablePlan, ty| {
        plan.types.push(ty);
        TypeId(plan.types.len() as u32 - 1)
    };
    let mut fields = PlanTable::from([(0, field(STRING)), (1, field(BOOL)), (2, field(STRING))]);
    for part in [0, 2] {
        fields.get_mut(&part).unwrap().optional = true;
    }
    let reply = add(&mut plan, TypeDef::Record { fields });
    let row = add(
        &mut plan,
        TypeDef::Row {
            fields: PlanTable::from([(ExecutablePlan::REPLY, field(reply))]),
        },
    );
    let mut replies = plan.relations[&RELATION].clone();
    let mut column = replies.fields[&FIELD].clone();
    column.ty = field(reply);
    column.default = None;
    replies.row_type = row;
    replies.fields = PlanTable::from([(ExecutablePlan::REPLY, column)]);
    plan.relations.insert(REPLIES, replies);
    plan.relations.get_mut(&RELATION).unwrap().allow_skip = true;

    let mut query = plan.queries[&QUERY].clone();
    query.parameters = vec![Parameter {
        id: ParameterId(0),
        ty: ROW_REF,
        source: ParameterSource::Caller,
    }];
    plan.queries.insert(ASK, query);
    plan.effects.get_mut(&EFFECT).unwrap().repeatable = true;
    let mut send = function(EVENT_SIG, vec![ROW], FunctionKind::Handler);
    send.effects.effects.insert(EFFECT);
    let mut handler = plan.handlers[&RECEIVE].clone();
    handler.function = FunctionId(plan.functions.len() as u32);
    handler.bound = false;
    handler.effects = send.effects.clone();
    plan.functions.push(send);
    plan.handlers.insert(SEND, handler);
    plan.rules.insert(
        RULE,
        RuleDef {
            query: ASK,
            trigger: RuleTrigger::Demand { view: VIEW },
            handler: SEND,
            principal: RulePrincipal::InstalledBy,
            mode: RuleMode::LatestState,
            budget: RuleBudget {
                fuel: 100,
                effects: 1,
                interval_seconds: 1,
            },
        },
    );

    let signature = add(
        &mut plan,
        TypeDef::Signature {
            parameters: vec![ROW_REF],
            result: reply,
        },
    );
    let mut asks = function(signature, vec![ROW_REF], FunctionKind::Pure);
    asks.effects.reads.relations.insert(REPLIES);
    asks.effects.reads.fields.insert(FieldUse {
        relation: REPLIES,
        field: ExecutablePlan::REPLY,
    });
    asks.effects.reads.queries.insert(ASK);
    asks.body.instructions = vec![instruction(
        Some(reply),
        Operation::Request {
            rule: RULE,
            arguments: vec![ValueId(0)],
            owner: Some(ValueId(0)),
        },
    )];
    asks.body.exit = Exit::Return {
        value: Some(ValueId(1)),
    };
    plan.functions.push(asks);
    plan
}

/// Makes the filter of the view read what the last function reads.
fn list(mut plan: ExecutablePlan) -> ExecutablePlan {
    let reads = ask(&mut plan).effects.reads.clone();
    let predicate = &mut plan.functions[3];
    predicate.effects.reads.relations.extend(reads.relations);
    predicate.effects.reads.fields.extend(reads.fields);
    let inputs = PlanKeys::from([
        ViewInput::Relation { relation: RELATION },
        ViewInput::Relation { relation: REPLIES },
    ]);
    for id in [QUERY, ASK] {
        plan.queries.get_mut(&id).unwrap().inputs = inputs.clone();
    }
    plan.views.get_mut(&VIEW).unwrap().inputs = inputs;
    plan.queries.get_mut(&QUERY).unwrap().row_set_mode = RowSetMode::Skip;
    plan
}

#[test]
fn a_request_declares_what_it_reads_and_names_a_rule_with_a_reply() {
    let plan = requests();
    mutation(&plan, InvalidRule, |plan| {
        let Operation::Request { rule, .. } = &mut ask(plan).body.instructions[0].operation else {
            panic!("expected a request")
        };
        *rule = RuleId(9);
    });
    mutation(&plan, InvalidRule, |plan| {
        plan.rules.get_mut(&RULE).unwrap().trigger = RuleTrigger::Change;
    });
    mutation(&plan, UndeclaredRead, |plan| {
        ask(plan).effects.reads.fields = PlanKeys::new();
    });
    mutation(&plan, UndeclaredRead, |plan| {
        ask(plan).effects.reads.queries = PlanKeys::new();
    });
    mutation(&plan, FunctionSignature, |plan| {
        let Operation::Request { arguments, .. } = &mut ask(plan).body.instructions[0].operation
        else {
            panic!("expected a request")
        };
        arguments.clear();
    });
    mutation(&plan, OperandType, |plan| {
        let body = &mut ask(plan).body;
        body.instructions.insert(
            0,
            instruction(
                Some(INT),
                Operation::Constant {
                    constant: ConstantId(0),
                },
            ),
        );
        let Operation::Request { owner, .. } = &mut body.instructions[1].operation else {
            panic!("expected a request")
        };
        *owner = Some(ValueId(1));
        body.exit = Exit::Return {
            value: Some(ValueId(2)),
        };
    });
}

/// A consumer names rows. It cannot supply a part of the prompt.
#[test]
fn the_caller_of_a_request_supplies_only_rows() {
    mutation(&requests(), InvalidRule, |plan| {
        plan.queries.get_mut(&ASK).unwrap().parameters[0].ty = STRING;
    });
}

/// The reply of a listed row is left out with that row. A list of the replies
/// themselves needs their own policy.
#[test]
fn a_list_can_leave_out_a_row_with_its_reply_but_not_a_reply() {
    let plan = list(requests());
    mutation(&plan, QueryRowSetMode, |plan| {
        plan.relations.get_mut(&RELATION).unwrap().allow_skip = false;
    });
    mutation(&plan, QueryRowSetMode, |plan| {
        let query = plan.queries.get_mut(&QUERY).unwrap();
        query.nodes.push(QueryNode {
            row_type: plan.relations[&REPLIES].row_type,
            operator: Operator::Scan { relation: REPLIES },
        });
    });
    mutation(&plan, QueryRowSetMode, |plan| {
        plan.rules.get_mut(&RULE).unwrap().trigger = RuleTrigger::Freshness { seconds: 1 };
        plan.functions.pop();
    });
}

/// The rule receives a text and its digest. The consumer supplies only the
/// text and reads the vector from the bytes in the fixed response row.
#[test]
fn an_embedding_request_checks_the_text_the_bound_vector_and_the_response_row() {
    let mut plan = requests();
    let bytes = TypeId(plan.types.len() as u32);
    let vector = TypeId(bytes.0 + 1);
    let signature = TypeId(vector.0 + 1);
    let replies = plan.relations.get_mut(&REPLIES).unwrap();
    let row = replies.row_type;
    let column = replies.fields.remove(&ExecutablePlan::REPLY).unwrap();
    let reply = column.ty.ty;
    plan.types.extend([
        TypeDef::Bytes,
        TypeDef::Vector {
            source: VectorSource::Embedding {
                sink: "encoder".into(),
                repeatable: true,
            },
        },
        TypeDef::Signature {
            parameters: vec![row],
            result: UNIT,
        },
    ]);
    let TypeDef::Record { fields } = &mut plan.types[reply.0 as usize] else {
        unreachable!()
    };
    fields.get_mut(&2).unwrap().ty = vector;
    let TypeDef::Row { fields } = &mut plan.types[row.0 as usize] else {
        unreachable!()
    };
    fields.clear();
    for i in 0..11 {
        let ty = if matches!(i, 3 | 4 | 6 | 8 | 9) {
            INT
        } else {
            bytes
        };
        let ty = FieldType {
            optional: i >= 9,
            ..field(ty)
        };
        fields.insert(FieldId(i), ty.clone());
        replies.fields.insert(
            FieldId(i),
            FieldDef {
                ty,
                ..column.clone()
            },
        );
    }
    let receiver = HandlerId(3);
    let receive = FunctionId(plan.functions.len() as u32 - 1);
    plan.functions.insert(
        receive.0 as usize,
        function(signature, vec![row], FunctionKind::Handler),
    );
    plan.handlers.insert(
        receiver,
        HandlerDef {
            function: receive,
            argument_row_type: row,
            bound: false,
            ..plan.handlers[&RECEIVE].clone()
        },
    );
    plan.effects.insert(
        EffectId(RULE.0),
        EffectDef {
            response: row,
            receiver,
            sink: "encoder".into(),
            ..plan.effects[&EFFECT].clone()
        },
    );
    plan.queries.get_mut(&ASK).unwrap().parameters = [STRING, bytes]
        .into_iter()
        .enumerate()
        .map(|(i, ty)| Parameter {
            id: ParameterId(i as u32),
            ty,
            source: ParameterSource::Caller,
        })
        .collect();
    let constant = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: STRING,
        value: Literal::String {
            value: "needle".into(),
        },
    });
    let key = ask(&mut plan);
    key.effects.reads.fields = PlanKeys::from([FieldUse {
        relation: REPLIES,
        field: FieldId(10),
    }]);
    key.body.instructions = vec![
        instruction(Some(STRING), Operation::Constant { constant }),
        instruction(
            Some(reply),
            Operation::Request {
                rule: RULE,
                arguments: vec![ValueId(1)],
                owner: Some(ValueId(0)),
            },
        ),
    ];
    key.body.exit = Exit::Return {
        value: Some(ValueId(2)),
    };

    mutation(&plan, InvalidRule, |plan| {
        let Operation::Request { arguments, .. } = &mut ask(plan).body.instructions[1].operation
        else {
            unreachable!()
        };
        arguments.clear();
    });
    mutation(&plan, OperandType, |plan| {
        let Operation::Request { arguments, .. } = &mut ask(plan).body.instructions[1].operation
        else {
            unreachable!()
        };
        arguments[0] = ValueId(0);
    });
    mutation(&plan, ResultType, |plan| {
        plan.effects.get_mut(&EffectId(RULE.0)).unwrap().sink = "other".into();
    });
    mutation(&plan, InvalidRule, |plan| {
        let column = FieldId(10);
        let TypeDef::Row { fields } = &mut plan.types[row.0 as usize] else {
            unreachable!()
        };
        fields.get_mut(&column).unwrap().ty = INT;
        plan.relations
            .get_mut(&REPLIES)
            .unwrap()
            .fields
            .get_mut(&column)
            .unwrap()
            .ty
            .ty = INT;
    });
}

#[test]
fn an_agent_output_can_omit_the_class_but_cannot_change_its_meaning() {
    use commonfabric_core_ir::agent::AgentFailure;
    let mut plan = fixture();
    let progress = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Record {
        fields: [(0, field(STRING)), (1, field(NUMBER)), (2, field(NUMBER))].into(),
    });
    let class = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Enum {
        cases: AgentFailure::ALL
            .map(|c| (c as u32, Text::from(c.name())))
            .into(),
    });
    let optional = |ty| FieldType {
        optional: true,
        ..field(ty)
    };
    let output = TypeId(plan.types.len() as u32);
    let mut fields = PlanTable::from([
        (0, optional(STRING)),
        (1, field(BOOL)),
        (2, optional(progress)),
        (3, optional(STRING)),
    ]);
    let check = |plan: &ExecutablePlan, fields: &PlanTable<u32, FieldType>, agent| {
        let mut plan = plan.clone();
        plan.types.push(TypeDef::Record {
            fields: fields.clone(),
        });
        let budget = schema::Budget::default();
        let schema = Schema::new(&plan, vec![], &budget, false).unwrap();
        schema.rule_output(output, agent)
    };
    assert_eq!(check(&plan, &fields, true), Ok(()));
    fields.insert(4, optional(class));
    assert_eq!(check(&plan, &fields, true), Ok(()));
    assert_eq!(check(&plan, &fields, false), Err(InvalidRule));
    fields.insert(4, field(class));
    assert_eq!(check(&plan, &fields, true), Err(InvalidRule));
    fields.insert(4, optional(STRING));
    assert_eq!(check(&plan, &fields, true), Err(InvalidRule));
    fields.insert(4, optional(class));
    let TypeDef::Enum { cases } = &mut plan.types[class.0 as usize] else {
        unreachable!()
    };
    cases.insert(AgentFailure::Limit as u32, Text::from("retry"));
    assert_eq!(check(&plan, &fields, true), Err(InvalidRule));
}
