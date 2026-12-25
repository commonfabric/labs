//! The units that the checks of a plan use (CORE-30).

use super::*;

/// Verifies a plan, and returns the units that its checks used.
fn units(name: &str, plan: &ExecutablePlan) -> usize {
    let budget = schema::Budget::default();
    let checked = check_sections(plan, vec![], &budget, false);
    assert_eq!(checked.map(|_| ()), Ok(()), "{name}");
    budget.used()
}

type Family = fn(uses: u32, entries: u32) -> ExecutablePlan;

/// Returns the units that grow with the product of two sizes, for 32 pairs.
/// Work that one use does alone, or that is done once for all, cancels out.
fn product(name: &str, plan: Family) -> usize {
    let (uses, entries) = (8, 64);
    let used = |a: u32, b: u32| units(name, &plan(a * uses, b * entries));
    (used(2, 2) + used(1, 1) - used(2, 1) - used(1, 2)) * 32 / (uses * entries) as usize
}

/// A scan by each use counts 1 for 32 entries. A fact that all uses share
/// counts nothing.
#[test]
fn uses_and_entries_multiply_only_for_a_scan_by_each_use() {
    let families: &[(&str, usize, Family)] = &[
        ("reviewed event, template node", 0, |events, nodes| {
            let (mut plan, button) = reviewed_fixture();
            let nodes = (0..nodes).map(|_| paragraph(PlanTable::new())).collect();
            set_buttons(&mut plan, &button, events, nodes);
            plan
        }),
        ("reviewed event, shown hole", 0, |events, holes| {
            let (mut plan, mut button) = reviewed_fixture();
            let shown = add_holes(&mut plan, holes);
            disclose(&mut button, [HoleId(0)]);
            set_buttons(&mut plan, &button, events, shown);
            plan
        }),
        // An event compares its 19 bytes of review text with each contract.
        ("reviewed event, contract", 19, |events, contracts| {
            let (mut plan, button) = reviewed_fixture();
            let other = (0..contracts).map(|id| reviewed_writer(&format!("Other {id}")));
            let policy = writer_policy(other.chain([reviewed_writer("Save")]));
            plan.policies.insert(PolicyId(1), policy);
            set_buttons(&mut plan, &button, events, vec![]);
            plan
        }),
        (
            "transformation, policy rule",
            0,
            |transformations, rules| {
                let mut plan = fixture();
                let module = [6; 32];
                for id in 0..transformations {
                    let symbol = Text::from(format!("count{id}").as_str());
                    let function = FunctionId(plan.functions.len() as u32);
                    plan.functions.push(plan.functions[2].clone());
                    let binding =
                        transformation_binding(&plan, function, &module, &symbol).unwrap();
                    let transformation = Transformation {
                        module,
                        symbol,
                        binding,
                    };
                    plan.interface
                        .transformations
                        .insert(function, transformation);
                }
                let rules = (0..transformations.max(rules)).map(|id| ExchangeRule {
                    name: format!("release{id}").as_str().into(),
                    guard: ExchangeGuard::Transformation {
                        chain: vec![WitnessStep::Export {
                            symbol: format!("count{id}").as_str().into(),
                        }],
                        to_seal: false,
                    },
                });
                let table = ModulePolicy {
                    module,
                    symbol: "rules".into(),
                    rules: rules.collect(),
                };
                let digest = table.digest().unwrap();
                plan.interface.module_policies.insert(digest, table);
                plan
            },
        ),
        ("reviewed event, written field", 0, |events, fields| {
            let (mut plan, button) = reviewed_fixture();
            let writes = wide_relation(&mut plan, fields);
            set_effects(&mut plan, |effects| effects.writes = writes.clone());
            set_buttons(&mut plan, &button, events, vec![]);
            plan
        }),
        (
            "event, field that its handler reads",
            0,
            |events, fields| {
                let mut plan = query_fixture();
                let reads = wide_relation(&mut plan, fields);
                set_effects(&mut plan, |effects| {
                    effects.reads.relations.insert(RelationId(7));
                    effects.reads.fields = reads.clone();
                });
                set_events(
                    &mut plan,
                    events,
                    EventBindingTarget::Handler { handler: RECEIVE },
                );
                plan
            },
        ),
        (
            "local event, field that its handler writes",
            0,
            |events, fields| {
                let mut plan = presence_fixture();
                let writes = wide_relation(&mut plan, fields);
                plan.relations.get_mut(&RelationId(7)).unwrap().scope = Scope::PerSession;
                set_effects(&mut plan, |effects| effects.writes = writes.clone());
                event_mut(&mut plan).prediction = Prediction::SessionLocal;
                set_events(
                    &mut plan,
                    events,
                    EventBindingTarget::Handler { handler: RECEIVE },
                );
                plan
            },
        ),
        ("rule, node of its query", 0, rules_over_query),
        // The signature compares two entries of each type.
        ("verb event, type", 2, |events, types| {
            let mut plan = query_fixture();
            plan.types.extend((0..types).map(|_| TypeDef::Unit));
            set_verb_events(&mut plan, events, None);
            plan
        }),
        // A captured value adds one search for its own type.
        ("verb event with a column, type", 3, |events, types| {
            let mut plan = query_fixture();
            plan.types.extend((0..types).map(|_| TypeDef::Unit));
            let TypeDef::Row { fields } = &mut plan.types[ROW.0 as usize] else {
                unreachable!()
            };
            let mut optional = field(INT);
            optional.optional = true;
            fields.insert(FieldId(1), optional.clone());
            let slots = &mut plan.relations.get_mut(&RELATION).unwrap().fields;
            let mut slot = slots[&FIELD].clone();
            slot.ty = optional;
            slot.default = None;
            slots.insert(FieldId(1), slot);
            let binding = Binding::Column { field: FieldId(1) };
            set_verb_events(
                &mut plan,
                events,
                Some((TypeDef::Optional { value: INT }, binding)),
            );
            plan
        }),
        ("verb event with a collection, type", 3, |events, types| {
            let mut plan = query_fixture();
            plan.types.extend((0..types).map(|_| TypeDef::Unit));
            let ty = TypeDef::Reference {
                kind: RefKind::Collection { row_type: ROW },
            };
            let binding = Binding::Collection { relation: RELATION };
            set_verb_events(&mut plan, events, Some((ty, binding)));
            plan
        }),
        (
            "bound handler with a writable parameter, relation",
            1,
            |handlers, relations| {
                let mut plan = query_fixture();
                let row_type = TypeId(plan.types.len() as u32);
                plan.types.push(plan.types[ROW.0 as usize].clone());
                let mut other = plan.relations[&RELATION].clone();
                other.row_type = row_type;
                let ids = (1..=relations).map(RelationId);
                plan.relations.extend(ids.map(|id| (id, other.clone())));
                let effects = &mut plan.functions[0].effects;
                effects.writes.insert(FieldUse {
                    relation: RELATION,
                    field: FIELD,
                });
                effects
                    .writes_through_parameters
                    .insert(FIELD_PARAM, [FIELD].into());
                let handler = plan.handlers.get_mut(&HANDLE).unwrap();
                handler.effects = effects.clone();
                let mut handler = handler.clone();
                handler.bound = true;
                let ids = (2..2 + handlers).map(HandlerId);
                plan.handlers
                    .extend(ids.clone().map(|id| (id, handler.clone())));
                let mut event = event_mut(&mut plan).clone();
                let buttons = ids.map(|handler| {
                    event.target = EventBindingTarget::Handler { handler };
                    event_button(event.clone())
                });
                let children = buttons.collect();
                let template = plan.templates.get_mut(&TEMPLATE).unwrap();
                template.root = TemplateNode::Fragment { children };
                plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
                plan
            },
        ),
        ("list, node of its query", 1, |lists, nodes| {
            let mut plan = query_fixture();
            extend_query(&mut plan, nodes);
            let list = TemplateNode::List {
                view: VIEW,
                window: Window {
                    order: vec![OrderKey {
                        column: OrderColumn::RowIdentity,
                        direction: Direction::Ascending,
                    }],
                    anchor: WindowAnchor::Start,
                    direction: Direction::Ascending,
                    offset: None,
                    count: QueryArgument::Constant { id: ConstantId(0) },
                },
                item: TEMPLATE,
                key: ElementIdentity::Input { from: NodeId(0) },
            };
            let template = plan.templates.get_mut(&TEMPLATE).unwrap();
            let mut children = vec![list; lists as usize];
            children.push(template.root.clone());
            template.root = TemplateNode::Fragment { children };
            plan
        }),
        ("query call, parameter", 1, |calls, parameters| {
            let mut plan = query_fixture();
            let query = plan.queries.get_mut(&QUERY).unwrap();
            query.parameters = (0..parameters)
                .map(|id| Parameter {
                    id: ParameterId(id),
                    ty: STRING,
                    source: ParameterSource::Locale,
                })
                .collect();
            let array = TypeId(plan.types.len() as u32);
            plan.types.push(TypeDef::Array { element: ROW });
            let call = Operation::Query {
                query: QUERY,
                arguments: vec![],
                cardinality: Cardinality::Many,
            };
            let body = &mut plan.functions[0].body;
            body.instructions = vec![instruction(Some(array), call); calls as usize];
            for effects in [
                &mut plan.functions[0].effects,
                &mut plan.handlers.get_mut(&HANDLE).unwrap().effects,
            ] {
                effects.reads.queries.insert(QUERY);
            }
            plan
        }),
        ("block, local", 4, |blocks, locals| {
            let mut plan = fixture();
            let function = &mut plan.functions[2];
            function.locals = vec![INT; locals as usize];
            let block = Operation::Block {
                arm: Box::new(Arm {
                    arguments: vec![],
                    body: Block {
                        parameters: vec![],
                        result: None,
                        instructions: vec![],
                        exit: Exit::Yield { value: None },
                    },
                }),
            };
            function.body.instructions = vec![instruction(None, block); blocks as usize];
            plan
        }),
        ("fill attribute, byte", 1, |uses, bytes| {
            text_uses("path", "fill", uses, bytes)
        }),
        ("title attribute, byte", 1, |uses, bytes| {
            text_uses("p", "title", uses, bytes)
        }),
        // The review grammar and the sink each read the text.
        ("review attribute, byte", 2, |uses, bytes| {
            text_uses("p", "data-ui-action", uses, bytes)
        }),
    ];
    for (name, expected, plan) in families {
        assert_eq!(product(name, *plan), *expected, "{name}");
    }
}

/// The first rule walks the query. The others use its answer.
#[test]
fn a_query_is_charged_once_for_all_the_rules_that_run_it() {
    let used = |rules, nodes| units("rules", &rules_over_query(rules, nodes));
    let growth = |rules| used(rules, 128) - used(rules, 64);
    // Each filter is a node and a use of its function.
    assert_eq!(growth(1) - growth(0), 2 * 64);
    assert_eq!(growth(16), growth(1));
}

/// Returns a plan with rules that all run one long query.
fn rules_over_query(rules: u32, nodes: u32) -> ExecutablePlan {
    let mut plan = query_fixture();
    extend_query(&mut plan, nodes);
    let rule = RuleDef {
        query: QUERY,
        trigger: RuleTrigger::Change,
        handler: RECEIVE,
        principal: RulePrincipal::InstalledBy,
        mode: RuleMode::EveryOccurrence,
        budget: RuleBudget {
            fuel: 100,
            effects: 0,
            interval_seconds: 30,
        },
    };
    plan.rules = (0..rules).map(|id| (RuleId(id), rule.clone())).collect();
    plan
}

/// A plan of this size is plausible for a large pattern. Its units have to
/// leave room for other work.
#[test]
fn a_large_plan_with_many_reviewed_events_uses_a_small_part_of_the_budget() {
    let (events, handlers, relations, fields, types) = (1000, 200, 100, 30, 2000);
    let (mut plan, button) = reviewed_fixture();
    let slot = plan.relations[&RELATION].clone();
    for id in 1..=relations {
        let row_type = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Row {
            fields: (0..fields).map(|id| (FieldId(id), field(INT))).collect(),
        });
        let mut relation = slot.clone();
        relation.row_type = row_type;
        let mut column = slot.fields[&FIELD].clone();
        column.write_ceiling = Some(PolicyId(id));
        relation.fields = (0..fields)
            .map(|id| (FieldId(id), column.clone()))
            .collect();
        plan.relations.insert(RelationId(id), relation);
    }
    plan.types.resize(types, TypeDef::Unit);
    // Handlers `id` and `id + relations` write all fields of one relation.
    let mut writers = vec![vec![]; relations as usize];
    let mut buttons = Vec::new();
    let receive = plan.handlers[&RECEIVE].clone();
    let shown = add_holes(&mut plan, 5);
    plan.interface.reviewed_writers.clear();
    for index in 0..handlers {
        let id = HandlerId(2 + index);
        let relation = index % relations;
        let action = format!("Save {index}");
        let mut atom = reviewed_writer(&action);
        atom.parameters[0] = AtomParameter::Int { value: id.0.into() };
        writers[relation as usize].push(atom);
        let mut function = plan.functions[1].clone();
        function.effects.writes = (0..fields)
            .map(|field| FieldUse {
                relation: RelationId(1 + relation),
                field: FieldId(field),
            })
            .collect();
        let mut handler = receive.clone();
        handler.effects = function.effects.clone();
        handler.function = FunctionId(plan.functions.len() as u32);
        plan.functions.push(function);
        plan.handlers.insert(id, handler);
        plan.interface.reviewed_writers.insert(id);
        let mut button = button.clone();
        disclose(&mut button, (0..5).map(HoleId));
        let action = text_attribute(&mut plan, &action);
        let TemplateNode::Element {
            attributes, events, ..
        } = &mut button
        else {
            unreachable!()
        };
        attributes.insert("data-ui-action".into(), action);
        let target = &mut events.values_mut().next().unwrap().target;
        if let EventBindingTarget::Reviewed { handler, .. } = target {
            *handler = id;
        }
        buttons.push(button);
    }
    for (index, atoms) in writers.into_iter().enumerate() {
        plan.policies
            .insert(PolicyId(1 + index as u32), writer_policy(atoms));
    }
    plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
    let events = (0..events).map(|id| numbered(&buttons[(id % handlers) as usize], id));
    let children = events.chain(shown).collect();
    plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Fragment { children };
    assert_eq!(verify_plan(&plan).map(|_| ()), Ok(()));
    let used = units("large plan", &plan);
    assert!(used < 100_000, "{used}");
}

#[test]
fn a_plan_above_the_budget_is_refused_for_its_size() {
    let plan = |uses| text_uses("path", "fill", uses, 1_000_000);
    assert_eq!(verify_plan(&plan(10)).map(|_| ()), Ok(()));
    assert_eq!(verify_plan(&plan(40)).map(|_| ()), Err(SizeLimit));
}

/// Returns a plan with elements that share one long constant attribute.
fn text_uses(tag: &str, name: &str, uses: u32, bytes: u32) -> ExecutablePlan {
    let mut plan = query_fixture();
    plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
    let attribute = text_attribute(&mut plan, &"a".repeat(bytes as usize));
    let element = |tag: &str, attributes, children| TemplateNode::Element {
        tag: tag.into(),
        attributes,
        events: PlanTable::new(),
        children,
    };
    let used = element(tag, [(name.into(), attribute)].into(), vec![]);
    let children = vec![used; uses as usize];
    plan.templates.get_mut(&TEMPLATE).unwrap().root = if tag == "path" {
        element("svg", PlanTable::new(), children)
    } else {
        TemplateNode::Fragment { children }
    };
    plan
}

/// Adds a text constant, and returns its attribute.
fn text_attribute(plan: &mut ExecutablePlan, text: &str) -> Attribute {
    let value = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: STRING,
        value: Literal::String { value: text.into() },
    });
    Attribute::Constant { value }
}

/// A contract that lets the handler write after a click on `action`.
fn reviewed_writer(action: &str) -> PolicyAtom {
    let text = |value: &str| AtomParameter::Text {
        value: value.into(),
    };
    PolicyAtom {
        kind: atom_kind::REVIEWED_HANDLER,
        parameters: vec![
            AtomParameter::Int {
                value: RECEIVE.0.into(),
            },
            text(action),
            text("Surface"),
            AtomParameter::Tuple {
                values: vec![AtomParameter::certified(text("Rendered"))],
            },
        ],
        guards: PlanTable::new(),
        evidence: PlanTable::new(),
    }
}

fn writer_policy(alternatives: impl IntoIterator<Item = PolicyAtom>) -> PolicyDef {
    PolicyDef {
        confidentiality: Confidentiality {
            clauses: PlanKeys::new(),
        },
        integrity: IntegrityExpr::None,
        authorship: None,
        represented_principal: None,
        authorized_writers: Some(Confidentiality {
            clauses: [PolicyClause {
                alternatives: alternatives.into_iter().collect(),
            }]
            .into(),
        }),
    }
}

/// Returns a plan with one policy, and a button for its reviewed action.
fn reviewed_fixture() -> (ExecutablePlan, TemplateNode) {
    let mut plan = query_fixture();
    plan.policies
        .insert(PolicyId(1), writer_policy([reviewed_writer("Save")]));
    plan.interface.reviewed_writers.insert(RECEIVE);
    let review = [
        ("data-ui-action", "Save"),
        ("data-ui-pattern", "Surface"),
        ("data-ui-event-integrity", "Rendered"),
    ]
    .map(|(name, text)| (name.into(), text_attribute(&mut plan, text)));
    let event = event_mut(&mut plan);
    event.target = EventBindingTarget::Reviewed {
        handler: RECEIVE,
        node: 0,
        discloses: Default::default(),
    };
    event.arguments = [(
        FIELD,
        EventArgument::Constant {
            value: ConstantId(0),
        },
    )]
    .into();
    let root = &mut plan.templates.get_mut(&TEMPLATE).unwrap().root;
    let TemplateNode::Element { attributes, .. } = root else {
        unreachable!()
    };
    attributes.extend(review);
    let button = root.clone();
    (plan, button)
}

/// A reviewed press sends a column only if its control discloses the column.
pub(super) fn a_reviewed_press_discloses_each_column_that_it_sends() {
    let (mut plan, mut button) = reviewed_fixture();
    let hole = add_holes(&mut plan, 1);
    let TemplateNode::Element { events, .. } = &mut button else {
        unreachable!()
    };
    let event = events.values_mut().next().unwrap();
    event.arguments = [(FIELD, EventArgument::Column { field: FIELD })].into();
    let hidden = button.clone();
    disclose(&mut button, [HoleId(0)]);
    set_buttons(&mut plan, &button, 1, hole.clone());
    verify_plan(&plan).unwrap();
    mutation(&plan, UndisclosedArgument(TEMPLATE, 0), |plan| {
        set_buttons(plan, &hidden, 1, hole);
    });
}

/// The list of commands names texts, and handlers that a reviewed press calls.
#[test]
fn a_command_names_a_reviewed_handler_and_a_text() {
    let (mut plan, button) = reviewed_fixture();
    set_buttons(&mut plan, &button, 1, vec![]);
    let (texts, numbers) = (RelationId(5), RelationId(6));
    for (id, ty) in [(texts, STRING), (numbers, INT)] {
        let mut relation = plan.relations[&RELATION].clone();
        // The query of the fixture reads every relation with its row type.
        relation.row_type = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Row {
            fields: [(FIELD, field(ty))].into(),
        });
        let column = relation.fields.get_mut(&FIELD).unwrap();
        (column.ty, column.default) = (field(ty), None);
        plan.relations.insert(id, relation);
    }
    let give = |plan: &mut ExecutablePlan, handler, relations: &[RelationId]| {
        let column = |&relation: &RelationId| FieldUse {
            relation,
            field: FIELD,
        };
        let control = CommandControl {
            handler,
            action: "Save".into(),
            surface: "Surface".into(),
            integrity: vec!["Rendered".into()],
        };
        let columns = relations.iter().map(column).collect();
        plan.interface.commands = [(control, columns)].into_iter().collect();
    };
    give(&mut plan, RECEIVE, &[texts]);
    assert_eq!(verify_plan(&plan).map(|_| ()), Ok(()));
    mutation(&plan, InvalidPolicy, |plan| give(plan, HANDLE, &[texts]));
    mutation(&plan, InvalidPolicy, |plan| give(plan, RECEIVE, &[numbers]));
    mutation(&plan, InvalidPolicy, |plan| give(plan, RECEIVE, &[]));
    let absent = RelationId(7);
    mutation(&plan, UnknownRelation(absent), |plan| {
        give(plan, RECEIVE, &[absent])
    });
}

/// Numbers the reviewed action of a button, and gives the button that text.
fn numbered(button: &TemplateNode, id: u32) -> TemplateNode {
    let mut button = button.clone();
    let TemplateNode::Element {
        events, children, ..
    } = &mut button
    else {
        unreachable!()
    };
    children.push(TemplateNode::Text {
        value: id.to_string().as_str().into(),
    });
    let target = &mut events.values_mut().next().unwrap().target;
    if let EventBindingTarget::Reviewed { node, .. } = target {
        *node = id;
    }
    button
}

fn paragraph(attributes: PlanTable<Text, Attribute>) -> TemplateNode {
    TemplateNode::Element {
        tag: "p".into(),
        attributes,
        events: PlanTable::new(),
        children: vec![],
    }
}

/// Replaces the template with a number of buttons, and other nodes after them.
fn set_buttons(
    plan: &mut ExecutablePlan,
    button: &TemplateNode,
    count: u32,
    others: Vec<TemplateNode>,
) {
    let mut children: Vec<_> = (0..count).map(|id| numbered(button, id)).collect();
    children.extend(others);
    plan.templates.get_mut(&TEMPLATE).unwrap().root = TemplateNode::Fragment { children };
}

/// Declares holes, and returns the nodes that show them.
fn add_holes(plan: &mut ExecutablePlan, count: u32) -> Vec<TemplateNode> {
    let holes = &mut plan.templates.get_mut(&TEMPLATE).unwrap().holes;
    holes.extend((0..count).map(|id| {
        let hole = Hole {
            field: FIELD,
            ty: INT,
            sink: SinkClass::Text,
        };
        (HoleId(id), hole)
    }));
    (0..count)
        .map(|id| TemplateNode::Hole { hole: HoleId(id) })
        .collect()
}

/// Lets the reviewed event of a button disclose holes.
fn disclose(button: &mut TemplateNode, holes: impl IntoIterator<Item = HoleId>) {
    let TemplateNode::Element { events, .. } = button else {
        unreachable!()
    };
    let target = &mut events.values_mut().next().unwrap().target;
    if let EventBindingTarget::Reviewed { discloses, .. } = target {
        discloses.extend(holes);
    }
}

/// Adds a relation with many fields, and returns the use of each field.
fn wide_relation(plan: &mut ExecutablePlan, fields: u32) -> PlanKeys<FieldUse> {
    let relation = RelationId(7);
    let row_type = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Row {
        fields: (0..fields).map(|id| (FieldId(id), field(INT))).collect(),
    });
    let mut def = plan.relations[&RELATION].clone();
    let slot = def.fields[&FIELD].clone();
    def.row_type = row_type;
    def.fields = (0..fields).map(|id| (FieldId(id), slot.clone())).collect();
    plan.relations.insert(relation, def);
    (0..fields)
        .map(|id| FieldUse {
            relation,
            field: FieldId(id),
        })
        .collect()
}

/// Changes the effects of the handler `RECEIVE` and of its function.
fn set_effects(plan: &mut ExecutablePlan, change: impl Fn(&mut EffectSummary)) {
    change(&mut plan.handlers.get_mut(&RECEIVE).unwrap().effects);
    change(&mut plan.functions[1].effects);
}

/// Adds filters to the query, each after the one before it.
fn extend_query(plan: &mut ExecutablePlan, count: u32) {
    let query = plan.queries.get_mut(&QUERY).unwrap();
    let next = query.nodes.len() as u32;
    query
        .nodes
        .extend((next..next + count).map(|index| QueryNode {
            row_type: ROW,
            operator: Operator::Filter {
                from: QueryEdge {
                    node: NodeId(index - 1),
                    row_type: ROW,
                },
                predicate: FunctionId(3),
            },
        }));
}

fn event_button(event: EventBinding) -> TemplateNode {
    TemplateNode::Element {
        tag: "button".into(),
        attributes: PlanTable::new(),
        events: [("click".into(), event)].into(),
        children: vec![],
    }
}

/// Gives the template buttons that each run the target.
fn set_events(plan: &mut ExecutablePlan, count: u32, target: EventBindingTarget) {
    let mut event = event_mut(plan).clone();
    event.target = target;
    set_buttons(plan, &event_button(event), count, vec![]);
}

/// Gives the template buttons that each run a verb reference. Its handler can
/// capture one value of the given type.
fn set_verb_events(plan: &mut ExecutablePlan, count: u32, captured: Option<(TypeDef, Binding)>) {
    plan.types.push(TypeDef::Reference {
        kind: RefKind::Verb {
            signature: EVENT_SIG,
        },
    });
    let mut handler = RECEIVE;
    let mut state = PlanMap::new();
    if let Some((def, binding)) = captured {
        let ty = TypeId(plan.types.len() as u32);
        let kind = if matches!(def, TypeDef::Reference { .. }) {
            InputKind::Reference {
                reads: PlanKeys::new(),
                writes: PlanKeys::new(),
            }
        } else {
            InputKind::Value
        };
        plan.types.push(def);
        let mut input = plan.inputs[&InputId(0)].clone();
        input.ty = ty;
        input.kind = kind;
        plan.inputs.insert(InputId(9), input);
        let signature = TypeId(plan.types.len() as u32);
        plan.types.push(TypeDef::Signature {
            parameters: vec![ROW, ty],
            result: UNIT,
        });
        let body = function(signature, vec![ROW, ty], FunctionKind::Handler);
        let mut def = plan.handlers[&RECEIVE].clone();
        def.function = FunctionId(plan.functions.len() as u32);
        def.state = [(REF_PARAM, InputId(9))].into();
        plan.functions.push(body);
        plan.handlers.get_mut(&RECEIVE).unwrap().bound = false;
        handler = HandlerId(9);
        plan.handlers.insert(handler, def);
        state.insert(REF_PARAM, binding);
    }
    let reference = Binding::Verb { handler, state };
    set_events(plan, count, EventBindingTarget::VerbRef { reference });
}

#[test]
fn a_policy_of_many_written_fields_is_read_once() {
    let (mut plan, _) = reviewed_fixture();
    let writes = wide_relation(&mut plan, 100);
    let mut action = reviewed_writer("Save");
    action.kind = atom_kind::UI_ACTION;
    action.parameters.remove(0);
    plan.policies.insert(PolicyId(2), writer_policy([action]));
    for slot in plan
        .relations
        .get_mut(&RelationId(7))
        .unwrap()
        .fields
        .values_mut()
    {
        slot.write_ceiling = Some(PolicyId(2));
    }
    plan.handlers.get_mut(&RECEIVE).unwrap().effects.writes = writes;
    assert_eq!(plan.field_actions(RECEIVE).count(), 1);
}

#[test]
fn each_query_is_walked_once_for_room_data() {
    let mut plan = query_fixture();
    let nodes = 20_000;
    let query = plan.queries[&QUERY].clone();
    let walked = |query: &QueryDef| query.dependencies(&plan).work;
    let small = walked(&query);
    let edge = |index| QueryEdge {
        node: NodeId(index),
        row_type: ROW,
    };
    let mut large = query.clone();
    large.nodes.extend((2..nodes).map(|index| QueryNode {
        row_type: ROW,
        operator: Operator::Filter {
            from: edge(index - 1),
            predicate: FunctionId(3),
        },
    }));
    assert!(walked(&large) >= nodes as usize && small < 10);
    // Forty queries cost more than the budget. One costs its size once.
    plan.queries = (0..40).map(|id| (QueryId(id), large.clone())).collect();
    let budget = Default::default();
    let schema = Schema::new(&plan, vec![], &budget, false).unwrap();
    for _ in 0..1000 {
        assert_eq!(schema.reads_room(QueryId(0)), Ok(false));
    }
    let refused = (0..40).find_map(|id| schema.reads_room(QueryId(id)).err());
    assert_eq!(refused, Some(SizeLimit));
    // A second call returns the same answer.
    let present = plan.queries.get_mut(&QUERY).unwrap();
    present.nodes[1].operator = Operator::Present {
        field: FieldUse {
            relation: RELATION,
            field: FIELD,
        },
    };
    let budget = Default::default();
    let schema = Schema::new(&plan, vec![], &budget, false).unwrap();
    for _ in 0..2 {
        assert_eq!(schema.reads_room(QUERY), Ok(true));
    }
}
