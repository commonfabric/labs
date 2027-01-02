use super::*;
use commonfabric_core_exec::{
    Reference,
    availability::Outcome,
    eval::{DerivationCounters, OutputRow},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::TimedLabel;

const CHILD: RelationId = RelationId(9);
const LINK: FieldId = FieldId(17);
const DETAIL: QueryId = QueryId(42);

#[derive(Clone, Copy, Debug)]
enum Form {
    Record,
    Direct,
    Reversed,
    Computed,
    Local,
    Linked,
    RefEq,
    Optional,
    Conjunction,
    GuardFirst,
    First,
    Constant,
    Inequality,
}

fn plan(form: Form) -> ExecutablePlan {
    let mut plan = fixture();
    add_filter(&mut plan, form, DETAIL);
    plan
}

fn add_filter(plan: &mut ExecutablePlan, form: Form, id: QueryId) {
    let boolean = plan_type(plan, TypeDef::Bool);
    let linked = matches!(
        form,
        Form::Linked | Form::RefEq | Form::Optional | Form::Conjunction | Form::GuardFirst
    );
    let optional = matches!(form, Form::Optional);
    let constant = matches!(form, Form::Constant);
    let relation = if linked { CHILD } else { REL };
    let ty = if linked {
        let mut child = plan.relations[&REL].clone();
        let mut link = child.fields.remove(&KEY).unwrap();
        link.ty = field(REF);
        child.fields.insert(LINK, link);
        let row_type = plan_type(
            plan,
            TypeDef::Row {
                fields: [(LINK, field(REF))].into(),
            },
        );
        child.row_type = row_type;
        plan.relations.insert(CHILD, child);
        plan_type(
            plan,
            TypeDef::Reference {
                kind: RefKind::RowRef { row_type },
            },
        )
    } else if matches!(form, Form::Record) {
        ROW
    } else {
        REF
    };
    let parameter = if matches!(form, Form::RefEq) {
        REF
    } else {
        INT
    };
    let mut body = PureBody::new(if constant {
        vec![ty]
    } else {
        vec![parameter, ty]
    });
    let row = ValueId(body.parameters.len() as u32 - 1);
    let needle = if constant {
        body.add(
            INT,
            Operation::Constant {
                constant: ConstantId(0),
            },
        )
    } else {
        ValueId(0)
    };
    let needle = if matches!(form, Form::Computed) {
        let offset = body.add(
            INT,
            Operation::Constant {
                constant: ConstantId(0),
            },
        );
        let sum = body.add(
            INT,
            Operation::IntArithmetic {
                op: Arithmetic::Add,
                left: needle,
                right: offset,
            },
        );
        body.add(
            INT,
            Operation::IntArithmetic {
                op: Arithmetic::Subtract,
                left: sum,
                right: offset,
            },
        )
    } else {
        needle
    };
    let source = if ty == ROW {
        row
    } else {
        body.add(ty, Operation::RowResolve { relation, row })
    };
    let target = if linked && !matches!(form, Form::RefEq) {
        let link = body.add(
            REF,
            Operation::RowGet {
                row: source,
                field: LINK,
            },
        );
        let target_ty = if optional {
            plan_type(plan, TypeDef::Optional { value: REF })
        } else {
            REF
        };
        body.add(
            target_ty,
            Operation::RowResolve {
                relation: REL,
                row: link,
            },
        )
    } else {
        source
    };
    let comparison = |left, right| Operation::IntCompare {
        op: if matches!(form, Form::Inequality) {
            Comparison::Less
        } else {
            Comparison::Equal
        },
        left,
        right,
    };
    let arm = |arguments, parameters, instructions, value| {
        Box::new(Arm {
            arguments,
            body: Block {
                parameters,
                result: Some(boolean),
                instructions,
                exit: Exit::Yield { value: Some(value) },
            },
        })
    };
    let result = if matches!(form, Form::RefEq) {
        let link = body.add(
            REF,
            Operation::RowGet {
                row: source,
                field: LINK,
            },
        );
        body.add(
            boolean,
            Operation::RefEq {
                left: needle,
                right: link,
            },
        )
    } else if optional {
        let test = body.add(boolean, Operation::OptionalIsSome { value: target });
        let opt = plan_type(plan, TypeDef::Optional { value: REF });
        body.add(
            boolean,
            Operation::If {
                condition: test,
                yes: arm(
                    vec![needle, target],
                    vec![INT, opt],
                    vec![
                        instruction(Some(REF), Operation::OptionalGet { value: ValueId(1) }),
                        instruction(
                            Some(INT),
                            Operation::RowGet {
                                row: ValueId(2),
                                field: KEY,
                            },
                        ),
                        instruction(Some(boolean), comparison(ValueId(0), ValueId(3))),
                    ],
                    ValueId(4),
                ),
                no: arm(vec![test], vec![boolean], vec![], ValueId(0)),
            },
        )
    } else {
        let mut field = body.add(
            INT,
            Operation::RowGet {
                row: target,
                field: KEY,
            },
        );
        if matches!(form, Form::Local) {
            body.instructions.push(instruction(
                None,
                Operation::LocalSet {
                    local: LocalId(0),
                    value: field,
                },
            ));
            body.instructions.push(instruction(
                Some(INT),
                Operation::LocalGet { local: LocalId(0) },
            ));
            field = ValueId(field.0 + 1);
        }
        let op = if matches!(form, Form::GuardFirst) {
            let constant = body.add(
                INT,
                Operation::Constant {
                    constant: ConstantId(0),
                },
            );
            comparison(constant, field)
        } else if matches!(form, Form::Reversed) {
            comparison(needle, field)
        } else {
            comparison(field, needle)
        };
        let eq = ValueId(
            body.parameters.len() as u32
                + body
                    .instructions
                    .iter()
                    .filter(|i| i.result.is_some())
                    .count() as u32,
        );
        body.instructions.push(instruction(Some(boolean), op));
        if matches!(form, Form::GuardFirst) {
            let yes = arm(
                vec![needle, field],
                vec![INT, INT],
                vec![instruction(
                    Some(boolean),
                    comparison(ValueId(1), ValueId(0)),
                )],
                ValueId(2),
            );
            let no = arm(vec![eq], vec![boolean], vec![], ValueId(0));
            body.add(
                boolean,
                Operation::If {
                    condition: eq,
                    yes,
                    no,
                },
            )
        } else if matches!(form, Form::Conjunction) {
            let yes = arm(
                vec![field],
                vec![INT],
                vec![
                    instruction(
                        Some(INT),
                        Operation::Constant {
                            constant: ConstantId(0),
                        },
                    ),
                    instruction(Some(boolean), comparison(ValueId(0), ValueId(1))),
                ],
                ValueId(2),
            );
            let no = arm(vec![eq], vec![boolean], vec![], ValueId(0));
            body.add(
                boolean,
                Operation::If {
                    condition: eq,
                    yes,
                    no,
                },
            )
        } else {
            eq
        }
    };
    let function = body.finish(plan, boolean, result);
    let f = &mut plan.functions[function.0 as usize];
    if matches!(form, Form::Local) {
        f.locals.push(INT);
    }
    f.effects.reads.relations.insert(REL);
    if ty != ROW {
        f.effects
            .reads
            .through_parameters
            .insert(ParameterId(row.0), [if linked { LINK } else { KEY }].into());
    }
    f.effects.reads.fields.insert(FieldUse {
        relation: REL,
        field: KEY,
    });
    let mut query = point_query();
    if linked {
        f.effects.reads.relations.insert(CHILD);
        f.effects.reads.fields.insert(FieldUse {
            relation: CHILD,
            field: LINK,
        });
        query.inputs.insert(ViewInput::Relation { relation: CHILD });
    }
    query.parameters[0].ty = parameter;
    let from = edge(0, ty);
    let operator = if constant {
        query.parameters.clear();
        Operator::Filter {
            from,
            predicate: function,
        }
    } else {
        Operator::Project {
            from,
            sources: vec![],
            arguments: vec![QueryArgument::Parameter { id: ParameterId(0) }],
            function,
            filter: true,
            first: matches!(form, Form::First),
        }
    };
    query.nodes = vec![
        QueryNode {
            row_type: ty,
            operator: Operator::Scan { relation },
        },
        QueryNode {
            row_type: ty,
            operator,
        },
    ];
    query.output = edge(1, ty);
    plan.queries.insert(id, query);
}

fn data(labels: &LabelDictionary, n: u64) -> World {
    let mut w = world(labels);
    let identity = SpaceIdentity::new(&[11; 32]);
    for i in 0..n {
        let parent = insert_ordered(
            &mut w,
            REL,
            &identity,
            labels,
            i,
            [(KEY, Value::Int(i as i64))],
        );
        insert_ordered(
            &mut w,
            CHILD,
            &identity,
            labels,
            i + n,
            [(LINK, Value::Reference(Reference::Row(parent)))],
        );
    }
    w
}

/// The label of the list, and each row with the label of why it is there.
type ResultRows = Outcome<(TimedLabel, Vec<(Id, Datum, TimedLabel)>)>;

fn run(
    e: &Evaluator<'_>,
    labels: &mut LabelDictionary,
    needle: i64,
    budget: u64,
) -> (ResultRows, EvalCounters, Option<Refusal>) {
    let mut counts = EvalCounters::default();
    let args = if e.plan().queries[&DETAIL].parameters.is_empty() {
        vec![]
    } else if e.plan().queries[&DETAIL].parameters[0].ty == REF {
        vec![Datum::new(
            Value::Reference(Reference::Row(key(e.identity, needle as u64))),
            labels.public(),
        )]
    } else {
        vec![Datum::new(Value::Int(needle), labels.public())]
    };
    let result = e
        .available_query(DETAIL, &args, labels, budget, &mut counts)
        .map(|out| {
            let row = |r: OutputRow| (r.id, r.record.clone(), r.existence().clone());
            (out.existence, out.rows.into_iter().map(row).collect())
        });
    let refusal = if result.is_err() {
        e.query(DETAIL, &args, labels, budget, &mut EvalCounters::default())
            .err()
    } else {
        None
    };
    (result, counts, refusal)
}

fn compare(
    plan: &ExecutablePlan,
    world: &World,
    labels: &mut LabelDictionary,
    needle: i64,
    budget: u64,
) -> (ResultRows, EvalCounters) {
    compare_for(
        plan,
        world,
        labels,
        needle,
        budget,
        session(labels, "reader", 0),
    )
}

fn compare_for(
    plan: &ExecutablePlan,
    world: &World,
    labels: &mut LabelDictionary,
    needle: i64,
    budget: u64,
    viewer: Session,
) -> (ResultRows, EvalCounters) {
    let verified = verify_plan(plan).unwrap();
    let identity = SpaceIdentity::new(&[11; 32]);
    let bindings = Default::default();
    let authority = Default::default();
    let mut e = Evaluator::new(&verified, world, &viewer, &identity, &bindings, &authority);
    let measured = DerivationCounters::default();
    e.derivations = Some(&measured);
    // Per-call derivation measurements force the ordinary interpreter.
    let (expected, scan, original_refusal) = run(&e, labels, needle, budget);
    e.derivations = None;
    let (actual, counts, refusal) = run(&e, labels, needle, budget);
    assert_eq!(actual, expected);
    assert_eq!(refusal, original_refusal);
    assert_eq!(counts.fuel_used, scan.fuel_used);
    assert_eq!(counts.function_steps, scan.function_steps);
    (actual, counts)
}

#[test]
fn equivalent_filters_preserve_observations_and_order() {
    let mut labels = LabelDictionary::new();
    let mut world = data(&labels, 43);
    let identity = SpaceIdentity::new(&[11; 32]);
    world
        .rows
        .get_mut(&key(&identity, 3))
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .value = std::rc::Rc::new(Value::Int(7));
    for form in [
        Form::Record,
        Form::Direct,
        Form::Reversed,
        Form::Computed,
        Form::Local,
        Form::Linked,
        Form::RefEq,
        Form::Optional,
        Form::Conjunction,
        Form::GuardFirst,
        Form::First,
        Form::Constant,
        Form::Inequality,
    ] {
        let plan = plan(form);
        for needle in [7, 0, 42, 99] {
            let (result, counts) = compare(&plan, &world, &mut labels, needle, 100_000);
            let rows = result.unwrap().1;
            if matches!(form, Form::Inequality) {
                assert_eq!(counts.rows_scanned, 43);
            } else {
                assert!(counts.rows_scanned <= rows.len() as u64 + 4, "{counts:?}");
            }
        }
    }
}

/// Each row has a label of its own kind, and the reason for a row that is left has the
/// labels of the answers: of all rows, or up to the first match.
#[test]
fn the_reason_for_a_row_has_the_labels_of_the_answers_that_a_filter_gave() {
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let identity = SpaceIdentity::new(&[11; 32]);
    let kinds = ["a", "b", "c"].map(|user| {
        let readers = ["reader", user].map(|name| Atom::User(name.into()));
        let label = Label {
            confidentiality: vec![readers.into()],
            ..Default::default()
        };
        labels.intern(label).unwrap()
    });
    let mut world = data(&labels, 43);
    for i in 0..43 {
        // Row 4 is the only one of the last kind.
        let kind = if i == 4 { 2 } else { i as usize % 2 };
        let row = world.rows.get_mut(&key(&identity, i)).unwrap();
        row.fields.get_mut(&KEY).unwrap().label = kinds[kind].clone();
    }
    for form in [
        Form::Direct,
        Form::Reversed,
        Form::Linked,
        Form::Optional,
        Form::First,
        Form::Constant,
    ] {
        let plan = plan(form);
        for (needle, first) in [(0, 1), (3, 2), (4, 3), (42, 3)] {
            let (result, counts) = compare(&plan, &world, &mut labels, needle, 100_000);
            let rows = result.unwrap().1;
            assert_eq!(rows.len(), 1, "{form:?} {needle}");
            assert!(counts.rows_scanned < 43, "{form:?} {needle}");
            let answers = if matches!(form, Form::First) {
                first
            } else {
                3
            };
            let expected = kinds[..answers].iter().fold(public.clone(), |all, kind| {
                labels.join_ids(&all, kind).unwrap()
            });
            assert_eq!(rows[0].2, expected, "{form:?} {needle}");
        }
        let (result, _) = compare(&plan, &world, &mut labels, 99, 100_000);
        let constant = matches!(form, Form::Constant);
        assert_eq!(result.unwrap().1.len(), usize::from(constant));
    }
}

/// The step after a filter makes one row of several, or takes the first one. What it
/// gives, and that it gives nothing, has the label of every row that the filter read,
/// also of one that it dropped.
#[test]
fn a_step_after_a_filter_keeps_the_labels_of_the_rows_that_it_read() {
    for form in [
        Form::Record,
        Form::Direct,
        Form::Reversed,
        Form::Linked,
        Form::Constant,
    ] {
        for step in ["distinct", "group", "first", "all"] {
            if step == "distinct" && !matches!(form, Form::Record) {
                continue;
            }
            let mut plan = plan(form);
            let of = plan.queries[&DETAIL].nodes[1].row_type;
            let mut constant = |ty, operation| {
                let mut body = PureBody::new(vec![of]);
                let value = body.add(ty, operation);
                body.finish(&mut plan, ty, value)
            };
            let number = Operation::Constant {
                constant: ConstantId(0),
            };
            let key = constant(INT, number);
            let boolean = plan_type(&mut plan, TypeDef::Bool);
            let from = edge(1, of);
            let site = SiteId([7; 32]);
            let (row_type, operator) = match step {
                "distinct" => (of, Operator::Distinct { from, key, site }),
                "group" => {
                    let count = Aggregate {
                        kind: AggregateKind::Count,
                        value: None,
                        predicate: None,
                        empty: None,
                    };
                    let fields = [(FieldId(1), field(INT)), (FieldId(2), field(INT))].into();
                    let row = plan_type(&mut plan, TypeDef::Row { fields });
                    let aggregates = [(FieldId(2), count)].into();
                    let group = Operator::Group {
                        from,
                        key,
                        aggregates,
                        site,
                    };
                    (row, group)
                }
                first => {
                    let mut body = PureBody::new(vec![of]);
                    let number = |id| Operation::Constant {
                        constant: ConstantId(id),
                    };
                    let left = body.add(INT, number(0));
                    let right = body.add(INT, number(0));
                    let op = Comparison::Equal;
                    let same = body.add(boolean, Operation::IntCompare { op, left, right });
                    let function = body.finish(&mut plan, boolean, same);
                    let project = Operator::Project {
                        from,
                        sources: vec![],
                        arguments: vec![],
                        function,
                        filter: true,
                        first: first == "first",
                    };
                    (of, project)
                }
            };
            let query = plan.queries.get_mut(&DETAIL).unwrap();
            query.nodes.push(QueryNode { row_type, operator });
            query.output = edge(2, row_type);
            query.identity = ElementIdentity::Untraced;

            let mut labels = LabelDictionary::new();
            let identity = SpaceIdentity::new(&[11; 32]);
            let mut world = data(&labels, 43);
            let reader = Label {
                confidentiality: vec![vec![Atom::User("reader".into())]],
                ..Default::default()
            };
            let private = labels.intern(reader).unwrap();
            for (value, needle) in [(0, 0), (5, 0), (5, 99)] {
                let row = world.rows.get_mut(&self::key(&identity, 5)).unwrap();
                let hidden = Datum::new(Value::Int(value), private.clone());
                row.fields.insert(KEY, hidden);
                let when = format!("{form:?} {step} {value} {needle}");
                let (result, _) = compare(&plan, &world, &mut labels, needle, 100_000);
                let (list, rows) = result.unwrap();
                let found = matches!(form, Form::Constant) || needle == 0;
                let several = step == "all" && value == 0 && !matches!(form, Form::Constant);
                assert_eq!(
                    rows.len(),
                    usize::from(found) + usize::from(several),
                    "{when}"
                );
                assert_eq!(list, private, "{when}");
                for (_, record, reason) in rows {
                    assert_eq!(reason, private, "{when}");
                    // Only a step for each row by itself leaves what it shows public.
                    assert!(step == "all" || record.label == private, "{when}");
                }
            }
        }
    }
}

/// A `map` that gives several rows for one gives no list if it fails for one row. So
/// each row that it makes is there because of all its answers. The compiler does not
/// make this step.
#[test]
fn a_row_that_a_map_makes_with_others_is_there_because_of_all_answers() {
    let mut plan = fixture();
    let list = plan_type(&mut plan, TypeDef::Array { element: INT });
    let mut body = PureBody::new(vec![ROW]);
    let row = ValueId(0);
    let value = body.add(INT, Operation::RowGet { row, field: KEY });
    let array = body.add(list, Operation::ArrayNew { elements: vec![] });
    let push = Operation::ArrayPush { array, value };
    body.add(INT, push);
    let function = body.finish(&mut plan, list, array);
    let reads = &mut plan.functions[function.0 as usize].effects.reads;
    reads.relations.insert(REL);
    let read = FieldUse {
        relation: REL,
        field: KEY,
    };
    reads.fields.insert(read);
    let key = PureBody::new(vec![INT]).finish(&mut plan, INT, ValueId(0));
    let site = SiteId([7; 32]);
    let mut query = point_query();
    query.parameters.clear();
    query.nodes = vec![
        QueryNode {
            row_type: ROW,
            operator: Operator::Scan { relation: REL },
        },
        QueryNode {
            row_type: INT,
            operator: Operator::Map {
                from: edge(0, ROW),
                function,
                sub_key: Some(SubKey { key, site }),
            },
        },
    ];
    query.identity = ElementIdentity::SubKey {
        from: NodeId(0),
        key,
        site,
    };
    query.output = edge(1, INT);
    plan.queries.insert(DETAIL, query);

    let mut labels = LabelDictionary::new();
    let mut world = data(&labels, 3);
    let reader = Label {
        confidentiality: vec![vec![Atom::User("reader".into())]],
        ..Default::default()
    };
    let private = labels.intern(reader).unwrap();
    let hidden = self::key(&SpaceIdentity::new(&[11; 32]), 2);
    let row = world.rows.get_mut(&hidden).unwrap();
    row.fields.get_mut(&KEY).unwrap().label = private.clone();
    let (rows, _) = compare(&plan, &world, &mut labels, 0, 100_000);
    let rows = rows.unwrap().1;
    assert_eq!(rows.len(), 3);
    for (id, record, reason) in rows {
        let public = labels.public();
        let own = if *record.value == Value::Int(2) {
            &private
        } else {
            &public
        };
        assert_eq!((&record.label, &reason), (own, &private), "{id:?}");
    }
}

#[test]
fn every_fuel_boundary_preserves_the_first_fault_and_label() {
    let mut labels = LabelDictionary::new();
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    let mut w = data(&labels, 4);
    let identity = SpaceIdentity::new(&[11; 32]);
    w.rows
        .get_mut(&key(&identity, 1))
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .label = private;
    let plan = plan(Form::Linked);
    let (_, counts) = compare(&plan, &w, &mut labels, 2, 10000);
    for budget in 0..=counts.fuel_used + 1 {
        let (result, cost) = compare(&plan, &w, &mut labels, 2, budget);
        assert_eq!(result.is_ok(), budget >= counts.fuel_used);
        if result.is_err() {
            assert_eq!(
                cost.limit,
                Some((commonfabric_core_exec::runtime::Limit::Fuel, budget))
            );
        }
    }
}

#[test]
fn changing_a_target_reindexes_its_sources_and_preserves_private_misses() {
    let mut labels = LabelDictionary::new();
    let hidden = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("other".into())]],
            ..Default::default()
        })
        .unwrap();
    let mut w = data(&labels, 32);
    let identity = SpaceIdentity::new(&[11; 32]);
    let plan = plan(Form::Optional);
    let target = key(&identity, 5);
    let (out, _) = compare(&plan, &w, &mut labels, 7, 10000);
    assert_eq!(out.unwrap().1.len(), 1);
    w.rows
        .get_mut(&target)
        .unwrap()
        .fields
        .insert(KEY, Datum::new(Value::Int(7), labels.public()));
    let (out, c) = compare(&plan, &w, &mut labels, 7, 10000);
    assert_eq!(out.unwrap().1.len(), 2);
    assert_eq!(c.index_rows, 1);
    let mut row = w.rows.remove(&target).unwrap();
    let (out, c) = compare(&plan, &w, &mut labels, 7, 10000);
    assert_eq!(out.unwrap().1.len(), 1);
    assert_eq!(c.index_rows, 1);
    row.fields.insert(KEY, Datum::new(Value::Int(9), hidden));
    w.rows.insert(target, row);
    for needle in [7, 9, 100] {
        let (out, _) = compare(&plan, &w, &mut labels, needle, 10000);
        assert!(out.is_err());
    }
}

#[test]
fn generated_snapshots_preserve_ties_absences_and_edits() {
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[11; 32]);
    let plan = plan(Form::Optional);
    let mut w = data(&labels, 29);
    let mut seed = 42u64;
    let mut next = || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        seed >> 32
    };
    for step in 0..100 {
        let parent = key(&identity, next() % 29);
        let child = RowKey {
            relation: CHILD,
            ..key(&identity, 29 + next() % 29)
        };
        match step % 5 {
            0 => {
                w.rows.remove(&parent);
            }
            1 => {
                w.rows.insert(
                    parent,
                    Row {
                        existence: labels.public(),
                        fields: [(
                            KEY,
                            Datum::new(Value::Int((next() % 5) as i64), labels.public()),
                        )]
                        .into(),
                    },
                );
            }
            2 => {
                w.row_order.insert(child, (next() % 3, labels.public()));
            }
            3 => {
                w.rows.get_mut(&child).unwrap().fields.insert(
                    LINK,
                    Datum::new(Value::Reference(Reference::Row(parent)), labels.public()),
                );
            }
            _ => {}
        }
        let (result, counts) = compare(&plan, &w, &mut labels, (next() % 5) as i64, 100_000);
        assert!(counts.rows_scanned <= result.unwrap().1.len() as u64 + 3);
    }
}

#[test]
fn unrelated_history_does_not_add_visits_to_warm_detail_reads() {
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[11; 32]);
    let viewer = session(&labels, "reader", 0);
    let mut plan = plan(Form::Linked);
    let second = QueryId(43);
    add_filter(&mut plan, Form::Direct, second);
    for id in [DETAIL, second] {
        let query = plan.queries.get_mut(&id).unwrap();
        let row_type = query.output.row_type;
        query.nodes.push(QueryNode {
            row_type,
            operator: Operator::Window {
                from: query.output.clone(),
                spec: Window {
                    order: [OrderColumn::InputOrder, OrderColumn::RowIdentity]
                        .map(|column| OrderKey {
                            column,
                            direction: Direction::Ascending,
                        })
                        .into(),
                    anchor: WindowAnchor::Start,
                    direction: Direction::Ascending,
                    offset: None,
                    count: QueryArgument::Constant { id: ConstantId(0) },
                },
            },
        });
        query.output = edge(2, row_type);
    }
    let verified = verify_plan(&plan).unwrap();
    let bindings = Default::default();
    let authority = Default::default();
    for n in [100, 1000, 4222, 10000] {
        let w = data(&labels, n);
        let mut e = Evaluator::new(&verified, &w, &viewer, &identity, &bindings, &authority);
        let measured = DerivationCounters::default();
        let args = [Datum::new(Value::Int(7), labels.public())];
        let mut times = [Vec::new(), Vec::new()];
        let mut visits = [0; 2];
        let mut cold = 0;
        let mut expected = None;
        let reps = if cfg!(debug_assertions) { 1 } else { 11 };
        for repeat in 0..=reps {
            for mode in 0..=1 {
                e.derivations = (mode == 0).then_some(&measured);
                let mut counts = EvalCounters::default();
                let start = std::time::Instant::now();
                let outputs = [second, DETAIL].map(|id| {
                    e.query(id, &args, &mut labels, 10_000_000, &mut counts)
                        .unwrap()
                });
                let elapsed = start.elapsed().as_nanos();
                let records = outputs.map(|o| {
                    assert_eq!(o.rows.len(), 1);
                    (o.existence, o.rows[0].id, o.rows[0].record.clone())
                });
                assert_eq!(
                    *expected.get_or_insert((records.clone(), counts.fuel_used)),
                    (records, counts.fuel_used)
                );
                if repeat > 0 {
                    assert_eq!(counts.index_rows, 0);
                    times[mode].push(elapsed);
                    visits[mode] = counts.rows_scanned;
                } else if mode == 1 {
                    assert_eq!(counts.index_rows, 2 * n);
                    cold = elapsed;
                }
            }
        }
        assert_eq!(visits, [2 * n, 4]);
        let median = times.map(|mut t| {
            t.sort_unstable();
            t[t.len() / 2]
        });
        eprintln!(
            "{n} per relation, visits {visits:?}, cold indexed {cold} ns, median {median:?} ns"
        );
    }
}

#[test]
fn changing_order_membership_and_clearance_cannot_reuse_stale_hits() {
    let mut labels = LabelDictionary::new();
    let mut w = data(&labels, 20);
    let id = SpaceIdentity::new(&[11; 32]);
    let plan = plan(Form::Direct);
    let target = key(&id, 7);
    let replacement = key(&id, 8);
    let (out, _) = compare(&plan, &w, &mut labels, 7, 10000);
    assert_eq!(out.unwrap().1[0].0, target.id);
    w.rows
        .get_mut(&replacement)
        .unwrap()
        .fields
        .insert(KEY, Datum::new(Value::Int(7), labels.public()));
    w.row_order
        .insert(replacement.clone(), (0, labels.public()));
    let (out, _) = compare(&plan, &w, &mut labels, 7, 10000);
    assert_eq!(out.unwrap().1[0].0, replacement.id);
    let snapshot = w.clone();
    w.rows.remove(&target);
    let (out, _) = compare(&plan, &w, &mut labels, 7, 10000);
    assert_eq!(out.unwrap().1.len(), 1);
    let (out, _) = compare(&plan, &snapshot, &mut labels, 7, 10000);
    assert_eq!(out.unwrap().1.len(), 2);
    let hidden = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("other".into())]],
            ..Default::default()
        })
        .unwrap();
    let mut denied = w.clone();
    denied.existence.insert(REL, hidden.clone());
    let (out, counts) = compare(&plan, &denied, &mut labels, 7, 10000);
    assert!(out.is_err());
    assert_eq!((counts.index_rows, counts.rows_scanned), (0, 0));
    w.field_labels.insert((REL, KEY), hidden.clone());
    assert!(compare(&plan, &w, &mut labels, 7, 10000).0.is_err());
    w.field_labels.insert((REL, KEY), labels.public());
    w.rows.get_mut(&key(&id, 11)).unwrap().existence = hidden;
    assert!(compare(&plan, &w, &mut labels, 7, 10000).0.is_err());
}

#[test]
fn tied_occurrences_and_missing_order_entries_preserve_refresh_and_fallback() {
    let mut labels = LabelDictionary::new();
    let identity = SpaceIdentity::new(&[11; 32]);
    let mut w = data(&labels, 67);
    let plan = plan(Form::Direct);
    for i in 0..67 {
        w.row_order
            .insert(key(&identity, i), (i % 3, labels.public()));
    }
    // An order can outlive its row. It cannot shift the next live row's position.
    w.rows.remove(&key(&identity, 5));
    let (out, counts) = compare(&plan, &w, &mut labels, 7, 100_000);
    assert_eq!(out.unwrap().1.len(), 1);
    assert_eq!(counts.index_rows, 66);
    for i in [0, 18, 41, 66] {
        w.rows
            .get_mut(&key(&identity, i))
            .unwrap()
            .fields
            .insert(KEY, Datum::new(Value::Int(7), labels.public()));
    }
    let (out, counts) = compare(&plan, &w, &mut labels, 7, 100_000);
    assert_eq!(out.unwrap().1.len(), 5);
    assert_eq!(counts.index_rows, 4);
    w.row_order.remove(&key(&identity, 7));
    let (out, counts) = compare(&plan, &w, &mut labels, 7, 100_000);
    assert_eq!(out.unwrap().1.last().unwrap().0, key(&identity, 7).id);
    assert_eq!(counts.rows_scanned, 66);
}

#[test]
fn projected_filter_reuse_matches_recomputation_at_every_fuel_boundary() {
    let mut plan = fixture();
    let refs = plan_type(&mut plan, TypeDef::Array { element: REF });
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let mut f = PureBody::new(vec![refs, REF]);
    let seed = f.add(refs, Operation::ArrayNew { elements: vec![] });
    f.add(INT, Operation::ArrayLen { array: ValueId(0) });
    let index = f.constant(INT, ConstantId(0));
    let mut body = PureBody::new(vec![refs, refs, INT]);
    let item = body.array_get(REF, ValueId(0), ValueId(2));
    body.add(
        INT,
        Operation::ArrayPush {
            array: ValueId(1),
            value: item,
        },
    );
    let filtered = f.add(
        refs,
        Operation::Loop {
            initial: vec![ValueId(0), seed, index],
            body: Box::new(Block {
                parameters: body.parameters,
                instructions: body.instructions,
                result: Some(refs),
                exit: Exit::Branch {
                    target: Branch {
                        depth: 0,
                        kind: BranchKind::Leave,
                        arguments: vec![ValueId(1)],
                    },
                },
            }),
        },
    );
    // Mutating the returned alias must leave the next execution's seed alone.
    f.add(
        INT,
        Operation::ArrayPush {
            array: filtered,
            value: ValueId(1),
        },
    );
    let length = f.add(INT, Operation::ArrayLen { array: seed });
    let two = ConstantId(plan.constants.len() as u32);
    plan.constants.push(Constant::Value {
        ty: INT,
        value: Literal::Int { value: 2 },
    });
    let expected = f.constant(INT, two);
    let matches = f.add(
        boolean,
        Operation::IntCompare {
            op: Comparison::Equal,
            left: length,
            right: expected,
        },
    );
    let function = f.finish(&mut plan, boolean, matches);
    let mut query = point_query();
    query.parameters.clear();
    query.nodes = vec![
        QueryNode {
            row_type: REF,
            operator: Operator::Scan { relation: REL },
        },
        QueryNode {
            row_type: REF,
            operator: Operator::Project {
                from: edge(0, REF),
                sources: vec![edge(0, REF)],
                arguments: vec![],
                function,
                filter: true,
                first: false,
            },
        },
    ];
    query.output = edge(1, REF);
    plan.queries.insert(DETAIL, query);
    let mut labels = LabelDictionary::new();
    let mut w = data(&labels, 8);
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("reader".into())]],
            ..Default::default()
        })
        .unwrap();
    // The filter cannot see the projected row. Its control dependencies
    // can agree even when the rows name different authors.
    let identity = SpaceIdentity::new(&[11; 32]);
    for (i, sender) in [(0, "alice"), (1, "bob")] {
        let authored = labels
            .intern(Label {
                integrity: vec![commonfabric_core_kernel::IntegrityAtom::AuthoredBy {
                    sender: sender.into(),
                    message_id: None,
                }],
                ..Default::default()
            })
            .unwrap();
        w.rows.get_mut(&key(&identity, i)).unwrap().existence = authored;
    }
    w.existence.insert(REL, private.clone());
    let (result, counts) = compare(&plan, &w, &mut labels, 100, 10_000);
    let (label, rows) = result.unwrap();
    assert_eq!(rows.len(), 8);
    assert_eq!(label, private);
    for budget in 0..=counts.fuel_used {
        let _ = compare(&plan, &w, &mut labels, 100, budget);
    }
}

#[test]
fn misses_observe_exact_text_sources_and_tombstones() {
    let mut labels = LabelDictionary::new();
    let hidden = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("other".into())]],
            ..Default::default()
        })
        .unwrap();
    let mut w = data(&labels, 32);
    let identity = SpaceIdentity::new(&[11; 32]);
    let linked = plan(Form::Linked);
    let source = key(&identity, 91);
    let address = (source.clone(), KEY);
    let holder = (key(&identity, 8), KEY);
    let other = insert_ordered(&mut w, REL, &identity, &labels, 92, [(KEY, Value::Int(1))]);
    w.positions.insert((key(&identity, 7), KEY), (other, KEY));
    assert!(compare(&linked, &w, &mut labels, 99, 10000).0.is_ok());
    w.positions.insert(holder.clone(), address.clone());
    assert!(compare(&linked, &w, &mut labels, 99, 10000).0.is_err());
    insert_ordered(&mut w, REL, &identity, &labels, 91, [(KEY, Value::Int(1))]);
    assert!(compare(&linked, &w, &mut labels, 99, 10000).0.is_ok());
    w.rows.get_mut(&source).unwrap().existence = hidden.clone();
    assert!(compare(&linked, &w, &mut labels, 99, 10000).0.is_err());
    w.rows.get_mut(&source).unwrap().existence = labels.public();
    w.rows
        .get_mut(&source)
        .unwrap()
        .fields
        .get_mut(&address.1)
        .unwrap()
        .label = hidden.clone();
    assert!(compare(&linked, &w, &mut labels, 99, 10000).0.is_err());
    w.positions.clear();
    let optional = plan(Form::Optional);
    w.rows.remove(&holder.0);
    w.rows.remove(&key(&identity, 3));
    let absent = compare(&optional, &w, &mut labels, 99, 10000).0.unwrap();
    // This reader may not know of the row, and gets the same as without it.
    w.tombstones.insert(holder.0, hidden);
    let removed = compare(&optional, &w, &mut labels, 99, 10000).0;
    assert_eq!(removed.unwrap(), absent);
}

#[test]
fn policy_refresh_keeps_lookups_only_for_clock_changes() {
    use commonfabric_core_kernel::IntegrityPattern;
    let mut labels = LabelDictionary::new();
    let mut w = data(&labels, 32);
    let mut plan = plan(Form::Direct);
    let id = PolicyId(1);
    plan.policies.insert(
        id,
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
    confirm_click(&mut plan);
    plan.relations.get_mut(&REL).unwrap().policies.write_ceiling = Some(id);
    let mut policy = BrowserPolicy::default();
    policy.floors.insert(
        id,
        vec![IntegrityPattern::PolicyCertified {
            policy_id: None,
            enforcer: None,
        }],
    );
    // The expiring row misses the equality. Its read still matters.
    w.rows
        .get_mut(&key(&SpaceIdentity::new(&[11; 32]), 3))
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .label = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::Expires(10)]],
            ..Default::default()
        })
        .unwrap();
    let mut refresh = |policy: &BrowserPolicy| {
        labels.advance_positions(policy.position).unwrap();
        commonfabric_core_exec::cfc::resolve(
            &plan,
            policy,
            &Default::default(),
            &mut labels,
            &mut w,
        )
        .unwrap();
        let expected = Clearance::new(
            &make_principal(policy.time, &policy.access.facts),
            &policy.floors[&id],
            policy.position,
            None,
        );
        assert_eq!(w.integrity[&id], expected);
        assert_eq!(
            w.destinations[&Destination::Membership(REL)]
                .integrity
                .as_ref(),
            Some(&expected)
        );
        let viewer = Session::authenticated(
            "reader".into(),
            labels.public(),
            Clearance::new(
                &make_principal(policy.time, &[Atom::User("reader".into())]),
                &[],
                policy.position,
                None,
            ),
            vec![0],
            vec![],
            policy.time as i64,
        );
        let (outcome, counts) = compare_for(&plan, &w, &mut labels, 19, 10000, viewer);
        assert_eq!(outcome.is_ok(), policy.time <= 10);
        counts.index_rows
    };
    assert_eq!(refresh(&policy), 32);
    policy.time = 10;
    assert_eq!(refresh(&policy), 0);
    policy.time = 11;
    assert_eq!(refresh(&policy), 0);
    policy
        .floors
        .get_mut(&id)
        .unwrap()
        .push(IntegrityPattern::AuthoredBy {
            sender: None,
            message_id: None,
        });
    assert_eq!(refresh(&policy), 32);
    policy.position.grants += 1;
    assert_eq!(refresh(&policy), 32);
}

#[test]
fn lookup_rebuilds_after_each_metadata_edit() {
    let mut labels = LabelDictionary::new();
    let mut w = data(&labels, 32);
    let plan = plan(Form::Direct);
    let identity = SpaceIdentity::new(&[11; 32]);
    let unrelated = key(&identity, 100);
    let count =
        |w: &World, labels: &mut LabelDictionary| compare(&plan, w, labels, 99, 10000).1.index_rows;
    assert_eq!(count(&w, &mut labels), 32);
    assert_eq!(count(&w, &mut labels), 0);
    w.tombstones.insert(unrelated.clone(), labels.public());
    assert_eq!(count(&w, &mut labels), 32);
    w.positions
        .insert((unrelated.clone(), KEY), (unrelated, KEY));
    assert_eq!(count(&w, &mut labels), 32);
    w.field_labels.insert((REL, KEY), labels.public());
    assert_eq!(count(&w, &mut labels), 32);
    w.existence.insert(REL, labels.public());
    assert_eq!(count(&w, &mut labels), 32);
    w.policies.insert(PolicyId(3), labels.public());
    assert_eq!(count(&w, &mut labels), 32);
    w.integrity.insert(
        PolicyId(3),
        Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default(), None),
    );
    assert_eq!(count(&w, &mut labels), 32);
    w.scoped_fields.insert(FieldUse {
        relation: CHILD,
        field: LINK,
    });
    assert_eq!(count(&w, &mut labels), 32);
}

#[test]
fn nested_collection_point_read_preserves_outer_scan_fuel() {
    use commonfabric_core_exec::eval::indexed;
    use commonfabric_core_store::{
        image,
        schema::{Index, RelationKey},
    };

    let mut plan = fixture();
    let boolean = plan_type(&mut plan, TypeDef::Bool);
    let predicate = |plan: &mut ExecutablePlan, ty, keep| {
        let mut body = PureBody::new(vec![ty]);
        let value = body.constant(
            boolean,
            plan_constant(plan, boolean, Literal::Bool { value: keep }),
        );
        body.finish(plan, boolean, value)
    };
    let filtered = |ty, function| {
        [
            QueryNode {
                row_type: ty,
                operator: Operator::Scan { relation: REL },
            },
            QueryNode {
                row_type: ty,
                operator: Operator::Project {
                    from: edge(0, ty),
                    sources: vec![],
                    arguments: vec![],
                    function,
                    filter: true,
                    first: false,
                },
            },
        ]
    };
    // Only the outer reference scan can skip its predicate. The nested
    // collection materializes records and must fall back to a full scan.
    let mut inner = point_query();
    inner.parameters.clear();
    inner.nodes = filtered(ROW, predicate(&mut plan, ROW, true)).into();
    inner.output = edge(1, ROW);
    plan.queries.insert(DETAIL, inner);
    let mut outer = point_query();
    outer.nodes = filtered(REF, predicate(&mut plan, REF, false)).into();
    outer.nodes.push(QueryNode {
        row_type: ROW,
        operator: Operator::CollectionPointRead {
            collection: CollectionSource::Query { query: DETAIL },
            reference: QueryArgument::Parameter { id: ParameterId(0) },
        },
    });
    let refs = plan_type(&mut plan, TypeDef::Array { element: REF });
    let project = PureBody::new(vec![refs, ROW]).finish(&mut plan, ROW, ValueId(1));
    outer.nodes.push(QueryNode {
        row_type: ROW,
        operator: Operator::Project {
            from: edge(2, ROW),
            sources: vec![edge(1, REF)],
            arguments: vec![],
            function: project,
            filter: false,
            first: false,
        },
    });
    outer.identity = ElementIdentity::Input { from: NodeId(2) };
    outer.output = edge(3, ROW);
    let query = QueryId(43);
    let view = ViewId(43);
    plan.views.insert(
        view,
        ViewDef {
            query,
            row_type: ROW,
            demand: Demand::Cold,
            inputs: outer.inputs.clone(),
            kept: None,
            template: None,
            label: LabelExpr::Dynamic,
        },
    );
    plan.queries.insert(query, outer);
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[11; 32]);
    let mut world = world(&labels);
    let relation = RelationKey {
        lineage: plan.header.lineage,
        relation: REL,
    };
    let rows = (1..=32).map(|n| {
        let mut row = confirmed(n, 1).row;
        row.visibility.insert(Index::Owner, 0);
        let key = insert_ordered(
            &mut world,
            REL,
            &identity,
            &labels,
            u64::from(n),
            [(KEY, Value::Int(7))],
        );
        row.id = *key.id.as_bytes();
        row
    });
    let mut columns = storage_columns(&plan, REL).unwrap();
    columns.indexes.insert(
        Index::Owner,
        vec![image::OrderKey {
            column: image::OrderColumn::Owner,
            descending: false,
        }],
    );
    let image = image::MemoryImage::new(Default::default())
        .accounting()
        .build_relation(relation, &columns, rows)
        .unwrap();
    let bindings = Default::default();
    let authority = Default::default();
    let evaluator = Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
    let args = [Datum::new(
        Value::Reference(Reference::Row(key(&identity, 1))),
        labels.public(),
    )];
    let access = indexed::Access {
        source: indexed::Source::Loaded(&image),
        classes: &[(0, labels.public())].into(),
    };
    let mut full = EvalCounters::default();
    evaluator
        .query(query, &args, &mut labels, 100_000, &mut full)
        .unwrap();
    let mut fast = EvalCounters::default();
    evaluator
        .read_view(view, &args, Some(access), &mut labels, 100_000, &mut fast)
        .unwrap();
    assert!(fast.rows_scanned < full.rows_scanned);
    for budget in [full.fuel_used - 1, full.fuel_used] {
        let expected = evaluator.query(
            query,
            &args,
            &mut labels,
            budget,
            &mut EvalCounters::default(),
        );
        let actual = evaluator.read_view(
            view,
            &args,
            Some(access),
            &mut labels,
            budget,
            &mut EvalCounters::default(),
        );
        assert_eq!(actual.err(), expected.err(), "budget {budget}");
    }
}

/// A step that looks a row up in another query keeps what the steps before it
/// read, and does not take it into the labels of its own values.
#[test]
fn a_query_inside_a_query_keeps_the_labels_of_the_steps_apart() {
    let mut plan = fixture();
    let mut hidden = plan.relations[&REL].clone();
    let key_field = hidden.fields.remove(&KEY).unwrap();
    hidden.fields.insert(LINK, key_field.clone());
    let fields = [(LINK, key_field.ty)].into();
    let row_type = plan_type(&mut plan, TypeDef::Row { fields });
    hidden.row_type = row_type;
    plan.relations.insert(CHILD, hidden);
    let kind = RefKind::RowRef { row_type };
    let hidden = plan_type(&mut plan, TypeDef::Reference { kind });

    let scan = |row_type, relation| QueryNode {
        row_type,
        operator: Operator::Scan { relation },
    };
    let mut inner = point_query();
    inner.parameters.clear();
    inner.nodes = vec![scan(ROW, REL)];
    inner.output = edge(0, ROW);
    plan.queries.insert(DETAIL, inner);

    let lists = [hidden, ROW].map(|element| plan_type(&mut plan, TypeDef::Array { element }));
    let mut body = PureBody::new(vec![lists[0], lists[1], ROW]);
    let array = ValueId(1);
    let length = body.add(INT, Operation::ArrayLen { array });
    let function = body.finish(&mut plan, INT, length);
    let mut outer = point_query();
    let relation = CHILD;
    outer.inputs.insert(ViewInput::Relation { relation });
    outer.nodes = vec![
        scan(hidden, CHILD),
        QueryNode {
            row_type: ROW,
            operator: Operator::CollectionPointRead {
                collection: CollectionSource::Query { query: DETAIL },
                reference: QueryArgument::Parameter { id: ParameterId(0) },
            },
        },
        QueryNode {
            row_type: INT,
            operator: Operator::Project {
                from: edge(1, ROW),
                sources: vec![edge(0, hidden), edge(1, ROW)],
                arguments: vec![],
                function,
                filter: false,
                first: false,
            },
        },
    ];
    outer.identity = ElementIdentity::Input { from: NodeId(1) };
    outer.output = edge(2, INT);
    let query = QueryId(43);
    plan.queries.insert(query, outer);
    let verified = verify_plan(&plan).unwrap();

    let mut labels = LabelDictionary::new();
    let mut world = data(&labels, 3);
    let reader = vec![vec![Atom::User("reader".into())]];
    let private = Label {
        confidentiality: reader,
        ..Default::default()
    };
    let private = labels.intern(private).unwrap();
    let public = labels.public();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[11; 32]);
    let reference = Value::Reference(Reference::Row(key(&identity, 1)));
    let args = [Datum::new(reference, public.clone())];
    for existence in [public.clone(), private] {
        world.existence.insert(CHILD, existence.clone());
        let (bindings, authority) = Default::default();
        let evaluator =
            Evaluator::new(&verified, &world, &viewer, &identity, &bindings, &authority);
        let counts = &mut EvalCounters::default();
        let output = evaluator
            .query(query, &args, &mut labels, 100_000, counts)
            .unwrap();
        assert_eq!(output.existence, existence);
        assert_eq!(*output.rows[0].record.value, Value::Int(1));
        assert_eq!(output.rows[0].record.label, public);
    }
}

/// A point read observes the membership of the collection it searches (LABEL-80).
#[test]
fn a_point_read_does_not_observe_a_removal_in_another_collection() {
    let mut plan = fixture();
    // Keep only the point read. The grouping function of the fixture
    // declares a single source for its row argument.
    plan.templates.clear();
    plan.views.clear();
    plan.handlers.clear();
    plan.interface = Default::default();
    plan.functions.clear();
    plan.relations.insert(CHILD, plan.relations[&REL].clone());
    plan.queries = [(DETAIL, point_query())].into();
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "reader", 0);
    let identity = SpaceIdentity::new(&[11; 32]);
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("other".into())]],
            ..Default::default()
        })
        .unwrap();
    let mut w = world(&labels);
    let target = RowKey {
        relation: CHILD,
        ..key(&identity, 1)
    };
    w.existence.insert(CHILD, private.clone());
    w.tombstones.insert(target.clone(), private.clone());
    let read = |w: &World, labels: &mut LabelDictionary, target: RowKey| {
        let args = [Datum::new(
            Value::Reference(Reference::Row(target)),
            labels.public(),
        )];
        Evaluator::new(
            &verified,
            w,
            &viewer,
            &identity,
            &Default::default(),
            &Default::default(),
        )
        .query(DETAIL, &args, labels, 10000, &mut EvalCounters::default())
    };
    let cached = key(&identity, 2);
    w.rows.insert(
        cached.clone(),
        Row {
            existence: labels.public(),
            fields: [(KEY, Datum::new(Value::Int(7), labels.public()))].into(),
        },
    );
    let found = read(&w, &mut labels, cached.clone()).unwrap();
    assert_ne!(*found.rows[0].record.value, Value::Undefined);
    w.omitted.insert(cached.clone(), ());
    for row in [target, cached.clone()] {
        let result = read(&w, &mut labels, row).unwrap();
        assert_eq!(result.rows.len(), 1);
        assert_eq!(*result.rows[0].record.value, Value::Undefined);
        assert_eq!(result.existence, labels.public());
    }
    w.existence.insert(REL, private);
    assert!(matches!(
        read(&w, &mut labels, cached),
        Err(Refusal::Refused)
    ));
}
